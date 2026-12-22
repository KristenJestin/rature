//! What is pasted in a slide's field, free of GPUI: the HTML a program puts on the clipboard beside
//! a text, turned into the Markdown that stores it. Bold, italics, code, links, lists and headings
//! are kept where the field takes them, as the formatting bar gives them; the rest (colours, fonts,
//! sizes, images) is dropped, its text kept. The HTML is another program's: bounded, never run,
//! nothing it names is fetched, and what is made of it is parsed again before it is given.

use std::cmp::Reverse;
use std::ops::Range;
use std::rc::Rc;

use markdown::mdast::Node;

use crate::document;
use crate::html::{self, Kind as Token, Tag};
use crate::slide_format::{self as format, Format, Kind, Marker, Typed};

/// The longest HTML read; past it, the plain text is pasted.
const MOST: usize = 1024 * 1024;

/// The most elements read one inside the other; past them, the plain text is pasted.
const DEEP: usize = 512;

/// The longest address a link keeps.
const LONGEST_ADDRESS: usize = 4096;

/// How far ahead a mark's end is looked for, to open first the one that ends last.
const AHEAD: usize = 256;

/// How a character reads, of what Markdown stores.
#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    code: bool,
    link: Option<Rc<str>>,
}

#[derive(Clone, Debug)]
struct Cell {
    c: char,
    style: Style,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Paragraph,
    Heading(usize),
    Item {
        depth: usize,
        number: Option<u32>,
    },
    /// Code of several lines.
    Code,
}

#[derive(Clone, Debug)]
struct Block {
    what: What,
    cells: Vec<Cell>,
}

/// `text` with what is selected in it replaced by what `html` shows, as Markdown. None when `html`
/// has nothing Markdown stores, or cannot be read: the plain text is pasted then. `plain` is that
/// text, which alone tells the spaces around what was copied.
pub fn put(
    html: &str,
    plain: &str,
    kind: Kind,
    text: &str,
    selected: &Range<usize>,
) -> Option<Typed> {
    let blocks = read(html)?;
    let bare = |block: &Block| {
        block.what == What::Paragraph && block.cells.iter().all(|c| c.style == Style::default())
    };
    if blocks.iter().all(bare) {
        return None;
    }
    let place = Place::of(text, selected, kind)?;
    let rich = place.put(&blocks, plain)?;
    // The marks may not hold against the text around them: `a**(b)**`. They go then.
    let blocks: Vec<Block> = blocks
        .into_iter()
        .map(|mut block| {
            for cell in &mut block.cells {
                cell.style = Style::default();
            }
            block
        })
        .collect();
    let bare = place.put(&blocks, plain)?;
    Some(match format::read(&rich.text) == format::read(&bare.text) {
        true => rich,
        false => bare,
    })
}

/// [`put`] in a field that holds `kind`, as [`crate::live::LiveBlock`] asks for it.
pub fn pasting(kind: Kind) -> crate::live::Rich {
    fn typed(typed: Option<Typed>) -> Option<(String, Range<usize>)> {
        typed.map(|typed| (typed.text, typed.selected))
    }
    match kind {
        Kind::Heading => |html, plain, text, at| typed(put(html, plain, Kind::Heading, text, at)),
        Kind::Line => |html, plain, text, at| typed(put(html, plain, Kind::Line, text, at)),
        Kind::Blocks => |html, plain, text, at| typed(put(html, plain, Kind::Blocks, text, at)),
    }
}

/// Where a paste goes.
struct Place<'a> {
    text: &'a str,
    selected: Range<usize>,
    kind: Kind,
    /// What the text around has already: bold in bold, or in a heading, shows no difference.
    has: Style,
    /// Whether it is inside a mark, which does not reach over two blocks.
    marked: bool,
    /// The line it starts on, before it.
    before: &'a str,
    /// The marker of that line, when it is a list's item: its indent, the marker, its number.
    item: Option<(&'a str, &'a str, Option<u32>)>,
}

impl<'a> Place<'a> {
    /// None where only plain text goes: in code, in a table.
    fn of(text: &'a str, selected: &Range<usize>, kind: Kind) -> Option<Self> {
        let within = |format: Format| {
            format::around(text, selected, format::is_of(format))
                .is_some_and(|(_, at)| at.start < selected.start && selected.end < at.end)
        };
        let line = format::lines_of(text, &(selected.start..selected.start));
        let written = &text[line.clone()];
        let before = &text[line.start..selected.start];
        if format::in_fence(text, selected)
            || within(Format::Code)
            || (kind == Kind::Blocks && written.trim_start().starts_with('|'))
        {
            return None;
        }
        let (mark, starts) = format::marker(written);
        let heading = kind == Kind::Heading
            || mark == Marker::Heading
            || format::around(text, selected, format::is_of(Format::Heading)).is_some();
        let item = match mark {
            Marker::Item(number)
                if kind == Kind::Blocks
                    && before.len() >= starts
                    && written[..starts].ends_with(' ') =>
            {
                let indent = written.len() - written.trim_start().len();
                Some((&written[..indent], &written[indent..starts], number))
            }
            _ => None,
        };
        let (bold, italic) = (within(Format::Bold), within(Format::Italic));
        let link = within(Format::Link);
        Some(Self {
            text,
            selected: selected.clone(),
            kind,
            marked: bold || italic || link,
            has: Style {
                bold: heading || bold,
                italic,
                code: false,
                link: link.then(|| Rc::from("")),
            },
            before,
            item,
        })
    }

    fn put(&self, blocks: &[Block], plain: &str) -> Option<Typed> {
        let one = match blocks {
            _ if self.kind != Kind::Blocks => true,
            [block] => block.what == What::Paragraph || self.item.is_some(),
            _ => false,
        };
        if self.marked && !one {
            return None;
        }
        let mut blocks = blocks.to_vec();
        // Where no block of code goes, its text does, as code.
        if self.kind != Kind::Blocks || self.item.is_some() {
            for block in blocks.iter_mut().filter(|b| b.what == What::Code) {
                for cell in &mut block.cells {
                    cell.style.code = true;
                }
            }
        }
        if let Some(first) = blocks.first_mut() {
            self.take_off(first);
        }
        let joins = |block: Option<&Block>| block.is_some_and(|b| b.what == What::Paragraph);
        let (starts, ends) = match self.kind == Kind::Blocks && self.item.is_none() {
            true => (joins(blocks.first()), joins(blocks.last())),
            false => (true, true),
        };
        let written = match (&self.item, self.kind) {
            (_, Kind::Heading | Kind::Line) => self.line(blocks)?,
            (Some(item), _) => items(item, &blocks)?,
            (None, _) => laid_out(&blocks)?,
        };
        let head = &self.text[..self.selected.start];
        let tail = &self.text[self.selected.end..];
        let head = match starts {
            true => head,
            false => head.trim_end_matches(' '),
        };
        let apart = match starts {
            // The space the text was copied with.
            true if plain.starts_with(' ')
                && !self.before.trim().is_empty()
                && !self.before.ends_with(' ') =>
            {
                " "
            }
            true => "",
            false if head.is_empty() || head.ends_with("\n\n") => "",
            false if head.ends_with('\n') => "\n",
            false => "\n\n",
        };
        let then = match ends {
            true if plain.ends_with(' ') && !tail.starts_with([' ', '\n']) => " ",
            true => "",
            false if tail.trim().is_empty() || tail.starts_with("\n\n") => "",
            false if tail.starts_with('\n') => "\n",
            false => "\n\n",
        };
        let mut out = format!("{head}{apart}{written}");
        let mut at = out.len();
        if ends {
            at += then.len();
        }
        out.push_str(then);
        out.push_str(tail);
        Some(Typed {
            text: out,
            selected: at..at,
        })
    }

    /// Takes off `block` what the text it joins has already.
    fn take_off(&self, block: &mut Block) {
        for cell in &mut block.cells {
            cell.style.bold &= !self.has.bold;
            cell.style.italic &= !self.has.italic;
            if self.has.link.is_some() {
                cell.style.link = None;
            }
        }
    }

    /// All of `blocks` in one line: a title, or the line under it.
    fn line(&self, blocks: Vec<Block>) -> Option<String> {
        let mut cells: Vec<Cell> = Vec::new();
        for mut block in blocks {
            self.take_off(&mut block);
            cells.push(Cell {
                c: ' ',
                style: Style::default(),
            });
            cells.append(&mut block.cells);
        }
        let lead = match self.kind {
            Kind::Heading => "# ",
            _ => "",
        };
        inline(&tidy(&cells, true), lead)
    }
}

/// `blocks` typed in a list's item: the first goes on with its text, each other is an item after
/// it. A list holds no headline.
fn items(item: &(&str, &str, Option<u32>), blocks: &[Block]) -> Option<String> {
    let (indent, mark, number) = *item;
    let mut out = String::new();
    let mut list = List {
        base: indent.len() + mark.len(),
        open: Vec::new(),
    };
    let mut next = number.unwrap_or(0);
    let sign = mark.trim_end();
    for (ix, block) in blocks.iter().enumerate() {
        let cells = tidy(&block.cells, block.what == What::Code);
        let text = inline(&cells, "- ")?;
        match block.what {
            What::Item { depth, number } if depth > 0 && ix > 0 => {
                out.push_str(list.put(depth - 1, number));
                out.push_str(&list.last(&text));
            }
            _ => {
                list.open.clear();
                if ix > 0 {
                    next = next.saturating_add(1);
                    let mark = match number {
                        Some(_) => format!("{next}{} ", &sign[sign.len() - 1..]),
                        None => format!("{sign} "),
                    };
                    list.base = indent.len() + mark.len();
                    out.push('\n');
                    out.push_str(indent);
                    out.push_str(&mark);
                }
                let own = " ".repeat(list.base);
                out.push_str(&text.replace('\n', &format!("\n{own}")));
            }
        }
    }
    Some(out)
}

/// The items written so far that another can go under.
struct List {
    /// Where the outermost ones start.
    base: usize,
    /// For each one inside the other: where its mark and its text start, whether it is numbered,
    /// its number.
    open: Vec<(usize, usize, Option<u32>)>,
}

impl List {
    /// Goes on to an item `depth` deep, no deeper than the one before allows, and gives what
    /// stands before it: a number that is not 1 starts a list only after an empty line.
    fn put(&mut self, depth: usize, number: Option<u32>) -> &'static str {
        let depth = depth.min(self.open.len());
        let new = self
            .open
            .get(depth)
            .is_none_or(|(_, _, was)| was.is_some() != number.is_some());
        self.open.truncate(depth);
        let from = self.open.last().map_or(self.base, |(_, text, _)| *text);
        self.open.push((from, from + mark(number).len(), number));
        match new && number.is_some_and(|number| number != 1) {
            true => "\n\n",
            false => "\n",
        }
    }

    /// The item gone on to, holding `text`.
    fn last(&self, text: &str) -> String {
        let (from, starts, number) = *self.open.last().expect("an item was put");
        let text = text.replace('\n', &format!("\n{}", " ".repeat(starts)));
        format!("{}{}{text}", " ".repeat(from), mark(number))
    }
}

fn mark(number: Option<u32>) -> String {
    match number {
        Some(number) => format!("{number}. "),
        None => "- ".to_string(),
    }
}

/// `blocks` one under the other.
fn laid_out(blocks: &[Block]) -> Option<String> {
    let mut out = String::new();
    let mut list = List {
        base: 0,
        open: Vec::new(),
    };
    for (ix, block) in blocks.iter().enumerate() {
        if let What::Item { depth, number } = block.what {
            let follows = !list.open.is_empty();
            let text = inline(&tidy(&block.cells, false), "- ")?;
            let apart = list.put(depth, number);
            if ix > 0 {
                out.push_str(if follows { apart } else { "\n\n" });
            }
            out.push_str(&list.last(&text));
            continue;
        }
        list.open.clear();
        if ix > 0 {
            out.push_str("\n\n");
        }
        match block.what {
            What::Heading(level) => {
                out.push_str(&"#".repeat(level));
                out.push(' ');
                out.push_str(&inline(&tidy(&block.cells, true), "## ")?);
            }
            What::Code => {
                let code: String = block.cells.iter().map(|cell| cell.c).collect();
                let fence = "`".repeat(ticks(&code).max(2) + 1);
                out.push_str(&format!("{fence}\n{code}\n{fence}"));
            }
            _ => out.push_str(&inline(&tidy(&block.cells, false), "")?),
        }
    }
    Some(out)
}

/// The longest run of backticks in `text`.
fn ticks(text: &str) -> usize {
    text.split(|c: char| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0)
}

/// What `a` and `b` have both.
fn common(a: &Style, b: &Style) -> Style {
    Style {
        bold: a.bold && b.bold,
        italic: a.italic && b.italic,
        code: a.code && b.code,
        link: a.link.clone().filter(|_| a.link == b.link),
    }
}

/// `cells` with one space, or line break, between two words and none around them, in the style it
/// and both words have: Markdown has no form for a mark that starts or ends with a space.
fn tidy(cells: &[Cell], one_line: bool) -> Vec<Cell> {
    let mut out: Vec<Cell> = Vec::new();
    let mut gap: Option<(usize, Style)> = None;
    for cell in cells {
        let wide = match cell.c {
            '\n' if one_line => Some(1),
            '\n' => Some(3),
            '\u{a0}' => Some(2),
            c if c.is_whitespace() => Some(1),
            _ => None,
        };
        if let Some(wide) = wide {
            let (widest, style) = gap.get_or_insert_with(|| (wide, cell.style.clone()));
            *widest = wide.max(*widest);
            style.bold |= cell.style.bold;
            style.italic |= cell.style.italic;
            style.code |= cell.style.code;
            if style.link.is_none() {
                style.link = cell.style.link.clone();
            }
            continue;
        }
        if let (Some((wide, style)), Some(last)) = (gap.take(), out.last()) {
            let style = common(&style, &common(&last.style, &cell.style));
            let c = [' ', '\u{a0}', '\n'][wide - 1];
            out.push(Cell { c, style });
        }
        out.push(cell.clone());
    }
    out
}

/// `cells` as Markdown that reads as they do on a line starting with `lead`: with all their marks,
/// or with those Markdown has a form for there. As little is escaped as can be.
fn inline(cells: &[Cell], lead: &str) -> Option<String> {
    let keeps = [
        (true, true, true),
        (true, false, true),
        (false, true, true),
        (false, false, true),
        (false, false, false),
    ];
    let mut before: Option<Vec<Style>> = None;
    for (bold, italic, others) in keeps {
        let mut cells = cells.to_vec();
        for Cell { style, .. } in &mut cells {
            style.bold &= bold;
            style.italic &= italic;
            style.code &= others;
            style.link = style.link.take().filter(|_| others);
        }
        let styles: Vec<Style> = cells.iter().map(|cell| cell.style.clone()).collect();
        if before.as_ref() == Some(&styles) {
            continue;
        }
        before = Some(styles);
        for escape in [false, true] {
            let text = written(&cells, escape);
            let pad = format!("\n{}", " ".repeat(if lead == "- " { 2 } else { 0 }));
            if reads_as(&format!("{lead}{}", text.replace('\n', &pad)), &cells) {
                return Some(text);
            }
        }
    }
    None
}

#[derive(Clone, PartialEq)]
enum Mark {
    Link(Rc<str>),
    Bold,
    Italic,
}

impl Mark {
    fn is_on(&self, style: &Style) -> bool {
        match self {
            Self::Link(url) => style.link.as_ref() == Some(url),
            Self::Bold => style.bold,
            Self::Italic => style.italic,
        }
    }

    fn opens(&self) -> &'static str {
        match self {
            Self::Link(_) => "[",
            Self::Bold => "**",
            Self::Italic => "*",
        }
    }

    fn closes(&self) -> String {
        match self {
            Self::Link(url) if url.contains(['(', ')']) => format!("](<{url}>)"),
            Self::Link(url) => format!("]({url})"),
            _ => self.opens().to_string(),
        }
    }
}

fn written(cells: &[Cell], escape: bool) -> String {
    let mut out = String::new();
    let mut open: Vec<Mark> = Vec::new();
    // What the line holds so far: nothing, a number alone, or more.
    let mut line = Line::Start;
    let mut at = 0;
    while at < cells.len() {
        let style = &cells[at].style;
        let run = cells[at..].iter().take_while(|cell| cell.style == *style);
        let end = at + run.count();
        let kept = open.iter().take_while(|mark| mark.is_on(style)).count();
        for mark in open.drain(kept..).rev() {
            out.push_str(&mark.closes());
        }
        let link = style.link.clone().map(Mark::Link);
        let mut new: Vec<Mark> = [
            link,
            style.bold.then_some(Mark::Bold),
            style.italic.then_some(Mark::Italic),
        ]
        .into_iter()
        .flatten()
        .filter(|mark| !open.contains(mark))
        .collect();
        new.sort_by_key(|mark| {
            let ahead = cells[at..].iter().take(AHEAD);
            Reverse(ahead.take_while(|cell| mark.is_on(&cell.style)).count())
        });
        for mark in new {
            out.push_str(mark.opens());
            line = Line::Text;
            open.push(mark);
        }
        if style.code {
            let code: String = cells[at..end].iter().map(|cell| cell.c).collect();
            let fence = "`".repeat(ticks(&code) + 1);
            let pad = match code.starts_with('`') || code.ends_with('`') {
                true => " ",
                false => "",
            };
            out.push_str(&format!("{fence}{pad}{code}{pad}{fence}"));
            line = Line::Text;
        } else {
            for cell in &cells[at..end] {
                let marks = match line {
                    Line::Start => "+-=",
                    Line::Number => ".)",
                    Line::Text => "",
                };
                if escape && ("\\`*_[]<>|~$&#".contains(cell.c) || marks.contains(cell.c)) {
                    out.push('\\');
                }
                out.push(cell.c);
                line = match (line, cell.c) {
                    (_, '\n') => Line::Start,
                    (Line::Start | Line::Number, c) if c.is_ascii_digit() => Line::Number,
                    _ => Line::Text,
                };
            }
        }
        at = end;
    }
    for mark in open.iter().rev() {
        out.push_str(&mark.closes());
    }
    out
}

#[derive(Clone, Copy)]
enum Line {
    Start,
    Number,
    Text,
}

/// Whether `source` is one block that reads as `cells`. An address alone is a link by itself.
fn reads_as(source: &str, cells: &[Cell]) -> bool {
    let tree = document::tree(source);
    let only = |node: &Node| match node.children().map(Vec::as_slice) {
        Some([only]) => Some(only.clone()),
        _ => None,
    };
    let block = match only(&tree.root) {
        Some(list @ Node::List(_)) => match only(&list) {
            Some(Node::ListItem(item)) if item.checked.is_none() => only(&Node::ListItem(item)),
            _ => None,
        },
        block => block,
    };
    let Some(Node::Paragraph(_) | Node::Heading(_)) = &block else {
        return false;
    };
    let mut shown = Vec::new();
    let inside = block.as_ref().and_then(|block| block.children());
    if !inside.is_some_and(|nodes| flat(nodes, &Style::default(), &mut shown)) {
        return false;
    }
    shown.len() == cells.len()
        && shown.iter().zip(cells).all(|(shown, cell)| {
            let (a, b) = (&shown.style, &cell.style);
            (shown.c.is_whitespace() && cell.c.is_whitespace())
                || (shown.c == cell.c
                    && (a.bold, a.italic, a.code) == (b.bold, b.italic, b.code)
                    && (b.link.is_none() || a.link == b.link))
        })
}

/// The characters `nodes` show; false when they show anything else.
fn flat(nodes: &[Node], style: &Style, out: &mut Vec<Cell>) -> bool {
    nodes.iter().all(|node| {
        let mut inside = style.clone();
        let mut put = |text: &str, style: Style| {
            out.extend(text.chars().map(|c| Cell {
                c,
                style: style.clone(),
            }));
            true
        };
        match node {
            Node::Text(text) => return put(&text.value, inside),
            Node::Break(_) => return put("\n", inside),
            Node::InlineCode(code) => {
                inside.code = true;
                return put(&code.value, inside);
            }
            Node::Strong(_) => inside.bold = true,
            Node::Emphasis(_) => inside.italic = true,
            Node::Link(link) => inside.link = Some(link.url.as_str().into()),
            _ => return false,
        }
        node.children()
            .is_some_and(|nodes| flat(nodes, &inside, out))
    })
}

/// The blocks `html` shows, what Markdown does not store dropped. None when it is too long or too
/// deep, not ended, or laid out by its spaces: its plain text says more.
fn read(html: &str) -> Option<Vec<Block>> {
    if html.len() > MOST {
        return None;
    }
    let mut page = Page::default();
    for token in html::tokens(html) {
        let written = &html[token.range];
        match token.kind {
            Token::Comment => {}
            Token::Text => page.text(&characters(written)?),
            Token::Tag(tag) if tag.closes => page.close(&tag.name),
            Token::Tag(tag) => page.open(&tag)?,
            Token::Source => page.source(written)?,
        }
    }
    page.flush();
    // A line of code alone goes in the text around it.
    if let [block] = page.blocks.as_mut_slice()
        && block.what == What::Code
        && !block.cells.iter().any(|cell| cell.c == '\n')
    {
        block.what = What::Paragraph;
        for cell in &mut block.cells {
            cell.style.code = true;
        }
    }
    Some(page.blocks).filter(|blocks| !blocks.is_empty())
}

/// A text of HTML with its entities as their characters; none when it names one not known.
fn characters(written: &str) -> Option<String> {
    let known = written.split('&').skip(1).all(|rest| {
        let name = rest.split(|c: char| !c.is_ascii_alphanumeric()).next();
        let name = name.unwrap_or_default();
        name.is_empty() || !rest[name.len()..].starts_with(';') || html::entity(name).is_some()
    });
    known.then(|| html::unescape(written))
}

/// An element being read, and how the text in it reads.
#[derive(Clone, Default)]
struct Frame {
    name: String,
    style: Style,
    heading: Option<usize>,
    hidden: bool,
}

#[derive(Default)]
struct Page {
    frames: Vec<Frame>,
    /// The lists read, one inside the other: the next number of each, whether one of its items is
    /// being read, and that item's number.
    lists: Vec<(Option<u32>, bool, Option<u32>)>,
    cells: Vec<Cell>,
    blocks: Vec<Block>,
}

impl Page {
    fn frame(&self) -> Frame {
        self.frames.last().cloned().unwrap_or_default()
    }

    fn in_item(&self) -> bool {
        self.lists.last().is_some_and(|(_, inside, _)| *inside)
    }

    fn text(&mut self, text: &str) {
        let frame = self.frame();
        if frame.hidden {
            return;
        }
        // A line end of HTML is a space.
        self.cells.extend(text.chars().map(|c| Cell {
            c: if c.is_ascii_whitespace() { ' ' } else { c },
            style: frame.style.clone(),
        }));
    }

    fn space(&mut self, c: char) {
        self.cells.push(Cell {
            c,
            style: Style::default(),
        });
    }

    /// The end of a block, or its start. The blocks of an item are its lines.
    fn apart(&mut self) {
        match self.in_item() {
            true => self.space('\n'),
            false => self.flush(),
        }
    }

    fn flush(&mut self) {
        let cells = std::mem::take(&mut self.cells);
        let what = match (self.lists.last(), self.frame().heading) {
            (Some((_, true, number)), _) => What::Item {
                depth: self.lists.len() - 1,
                number: *number,
            },
            // The first level is the slide's title.
            (_, Some(level)) => What::Heading(level.max(2)),
            _ => What::Paragraph,
        };
        // Two line breaks start a paragraph.
        let mut parts = vec![Vec::new()];
        let mut breaks = 0;
        for mut cell in cells {
            match cell.c {
                '\n' => breaks += 1,
                ' ' => {}
                _ => {
                    if breaks > 1 && what == What::Paragraph {
                        parts.push(Vec::new());
                    }
                    breaks = 0;
                }
            }
            // Marp draws a heading bold already.
            cell.style.bold &= !matches!(what, What::Heading(_));
            parts.last_mut().expect("one at least").push(cell);
        }
        for cells in parts {
            if cells.iter().any(|cell| !cell.c.is_whitespace()) {
                self.blocks.push(Block { what, cells });
            }
        }
    }

    fn open(&mut self, tag: &Tag) -> Option<()> {
        let mut frame = self.frame();
        let name = tag.name.as_str();
        match name {
            "br" => {
                if !frame.hidden {
                    self.cells.push(Cell {
                        c: '\n',
                        style: frame.style,
                    });
                }
                return Some(());
            }
            "hr" => {
                self.apart();
                return Some(());
            }
            "area" | "base" | "col" | "embed" | "img" | "input" | "link" | "meta" | "param"
            | "source" | "track" | "wbr" => return Some(()),
            "b" | "strong" => frame.style.bold = true,
            "i" | "em" => frame.style.italic = true,
            "code" | "kbd" | "samp" | "tt" => frame.style.code = true,
            "a" => frame.style.link = tag.attribute("href").and_then(address),
            "title" | "template" | "noscript" | "svg" | "object" | "iframe" => frame.hidden = true,
            "td" | "th" => self.space(' '),
            "ul" | "ol" => {
                self.flush();
                let from: Option<u32> = tag.attribute("start").and_then(|n| n.parse().ok());
                // Markdown's numbers have nine digits at most.
                let from = from.filter(|n| *n < 900_000_000).unwrap_or(1);
                self.lists
                    .push(((name == "ol").then_some(from), false, None));
            }
            "li" => {
                self.flush();
                if self.lists.is_empty() {
                    self.lists.push((None, false, None));
                }
                if let Some((next, inside, number)) = self.lists.last_mut() {
                    *number = *next;
                    *next = next.map(|n| n + 1);
                    *inside = true;
                }
            }
            _ => {
                if let Some(level) = level(name) {
                    self.apart();
                    frame.heading = Some(level);
                } else if is_block(name) {
                    self.apart();
                }
            }
        }
        if let Some(style) = tag.attribute("style") {
            // Laid out by its spaces, as an editor copies code.
            if declared(style, "white-space").is_some_and(|value| value == "pre") {
                return None;
            }
            match declared(style, "font-weight").as_deref() {
                Some("bold" | "bolder") => frame.style.bold = true,
                Some("normal" | "lighter") => frame.style.bold = false,
                Some(weight) => {
                    if let Ok(weight) = weight.parse::<f32>() {
                        frame.style.bold = weight >= 600.;
                    }
                }
                None => {}
            }
            match declared(style, "font-style").as_deref() {
                Some("normal") => frame.style.italic = false,
                Some(slant) if slant == "italic" || slant.starts_with("oblique") => {
                    frame.style.italic = true;
                }
                _ => {}
            }
        }
        frame.name = tag.name.clone();
        self.frames.push(frame);
        (self.frames.len() <= DEEP && self.lists.len() <= DEEP).then_some(())
    }

    fn close(&mut self, name: &str) {
        match name {
            "ul" | "ol" => {
                self.flush();
                self.lists.pop();
            }
            "li" => {
                self.flush();
                if let Some((_, inside, _)) = self.lists.last_mut() {
                    *inside = false;
                }
            }
            _ if level(name).is_some() || is_block(name) => self.apart(),
            _ => {}
        }
        if let Some(from) = self.frames.iter().rposition(|frame| frame.name == name) {
            self.frames.truncate(from);
        }
    }

    /// What `html` reads no further: a script, a style, a declaration, a text laid out by its
    /// spaces.
    fn source(&mut self, written: &str) -> Option<()> {
        if written.starts_with("<!--") {
            return None;
        }
        if written.starts_with("<!") || written.starts_with("<?") {
            return Some(());
        }
        let (starts, tag) = html::tag(written)?;
        let ends = written.rfind("</").filter(|ends| *ends >= starts)?;
        if tag.name != "pre" || self.frame().hidden {
            return Some(());
        }
        let inside = &written[starts..ends];
        let mut code = String::new();
        for token in html::tokens(inside) {
            match token.kind {
                Token::Text => code.push_str(&characters(&inside[token.range])?),
                Token::Tag(tag) if tag.name == "br" => code.push('\n'),
                Token::Tag(_) | Token::Comment => {}
                Token::Source => return None,
            }
        }
        let code = code.replace("\r\n", "\n").replace('\r', "\n");
        let code = code.strip_prefix('\n').unwrap_or(&code).trim_end();
        let inside = self.in_item();
        self.apart();
        let style = Style {
            code: inside,
            ..Style::default()
        };
        let cells = code.chars().map(|c| Cell {
            c,
            style: style.clone(),
        });
        if inside {
            self.cells.extend(cells);
            self.apart();
        } else if !code.trim().is_empty() {
            let (what, cells) = (What::Code, cells.collect());
            self.blocks.push(Block { what, cells });
        }
        Some(())
    }
}

fn level(name: &str) -> Option<usize> {
    let level = name.strip_prefix('h')?.parse().ok()?;
    (1..=6).contains(&level).then_some(level)
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "caption"
            | "dd"
            | "details"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "header"
            | "html"
            | "main"
            | "nav"
            | "p"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "tfoot"
            | "thead"
            | "tr"
    )
}

/// The value a `style` attribute gives to the property `name`, in lowercase.
fn declared(style: &str, name: &str) -> Option<String> {
    let mut found = style.split(';').filter_map(|one| one.split_once(':'));
    let (_, value) = found.find(|(property, _)| property.trim().eq_ignore_ascii_case(name))?;
    Some(value.trim().to_ascii_lowercase())
}

/// Where a link leads, as Markdown writes it: a web page or a mail address. Any other leads nowhere
/// from a slide, or runs something.
fn address(href: &str) -> Option<Rc<str>> {
    let href = href.trim();
    let lower = href.get(..8).unwrap_or(href).to_ascii_lowercase();
    let known = ["http://", "https://", "mailto:"];
    if href.len() > LONGEST_ADDRESS || !known.iter().any(|scheme| lower.starts_with(scheme)) {
        return None;
    }
    let mut out = String::new();
    for c in href.chars() {
        match c.is_whitespace() || c.is_control() || "<>\\".contains(c) {
            true => {
                let mut bytes = [0; 4];
                for byte in c.encode_utf8(&mut bytes).bytes() {
                    out.push_str(&format!("%{byte:02X}"));
                }
            }
            false => out.push(c),
        }
    }
    Some(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a field that held `text`, its caret at `|`, holds once `html` is pasted in it; none
    /// when the plain text is.
    fn pasted_in(kind: Kind, text: &str, html: &str) -> Option<String> {
        let at = text.find('|').expect("a caret");
        let text = text.replacen('|', "", 1);
        put(html, "", kind, &text, &(at..at)).map(|typed| typed.text)
    }

    fn pasted(html: &str) -> Option<String> {
        pasted_in(Kind::Blocks, "|", html)
    }

    #[track_caller]
    fn gives(html: &str, markdown: &str) {
        assert_eq!(pasted(html).as_deref(), Some(markdown), "{html}");
    }

    #[test]
    fn bold_is_kept() {
        gives("<p>Water <b>twice</b> a day</p>", "Water **twice** a day");
        gives(
            "Water <strong>twice </strong>a day",
            "Water **twice** a day",
        );
        gives(
            "<span style=\"font-weight: 700\">Water</span> it",
            "**Water** it",
        );
        // As Google Docs wraps all it copies.
        gives(
            "<b style=\"font-weight:normal\"><p>Water <i>it</i></p></b>",
            "Water *it*",
        );
    }

    #[test]
    fn italics_are_kept() {
        gives("Some <i>tall</i> <em>beans</em>", "Some *tall* *beans*");
        gives("<i>a <b>b</b> c</i>", "*a **b** c*");
        gives("<b>a <i>b</i></b>", "**a *b***");
    }

    #[test]
    fn inline_code_is_kept() {
        gives("Run <code>water --all</code> now", "Run `water --all` now");
        gives("<code>a`b</code> c", "``a`b`` c");
        gives("<code>a</code> <code>b c</code>", "`a` `b c`");
        gives("<pre>water *all*</pre>", "`water *all*`");
        gives("<pre>one\n  two\n</pre>", "```\none\n  two\n```");
    }

    #[test]
    fn a_link_is_kept() {
        gives(
            "See <a href=\"https://example.org/a?b=1&amp;c=2\" style=\"color: red\">the <b>sheet</b></a>.",
            "See [the **sheet**](https://example.org/a?b=1&c=2).",
        );
        gives(
            "<a href='https://example.org/a_(b)'>x</a>",
            "[x](<https://example.org/a_(b)>)",
        );
        // What leads nowhere from a slide, or runs something, is its text.
        for href in ["javascript:alert(1)", "#top", "file:///etc/hosts", "data:x"] {
            gives(&format!("<a href='{href}'>x</a> <b>y</b>"), "x **y**");
        }
    }

    #[test]
    fn lists_are_kept() {
        gives(
            "<ul><li>One</li><li><p>Two</p><ol start=3><li>Three<li>Four</ol></li></ul>",
            "- One\n- Two\n\n  3. Three\n  4. Four",
        );
        gives(
            "<p>Bring:</p><ol><li><b>Boots</b></li><li>Gloves<br>and a hat</li></ol><p>Soon</p>",
            "Bring:\n\n1. **Boots**\n2. Gloves\n   and a hat\n\nSoon",
        );
        // In an item, each one goes on the list.
        let list = "<ul><li>One<ul><li>Under</li></ul></li><li>Two</li></ul>";
        let now = pasted_in(Kind::Blocks, "- |", list);
        assert_eq!(now.as_deref(), Some("- One\n  - Under\n- Two"));
        let now = pasted_in(Kind::Blocks, "1. Zero\n2. |", list);
        assert_eq!(now.as_deref(), Some("1. Zero\n2. One\n   - Under\n3. Two"));
    }

    #[test]
    fn headings_are_kept_where_the_field_takes_them() {
        // The first level is the slide's title; Marp draws a heading bold already.
        gives(
            "<h1>The <b>beds</b></h1><p>Two</p><h3>Soil</h3>",
            "## The beds\n\nTwo\n\n### Soil",
        );
        let html = "<h2>The <b>beds</b> <i>now</i></h2>";
        for (kind, text, now) in [
            (Kind::Heading, "|", "The beds *now*"),
            (Kind::Line, "|", "The beds *now*"),
            (Kind::Blocks, "- |", "- The beds *now*"),
            (Kind::Blocks, "Over|", "Over\n\n## The beds *now*"),
        ] {
            assert_eq!(pasted_in(kind, text, html).as_deref(), Some(now), "{text}");
        }
    }

    #[test]
    fn a_format_with_no_effect_in_the_field_is_dropped() {
        let html = "<b>new</b> <i>bed</i>";
        for (kind, text, now) in [
            (Kind::Heading, "The |", "The new *bed*"),
            (Kind::Line, "The |", "The **new** *bed*"),
            (Kind::Blocks, "## The |", "## The new *bed*"),
            (Kind::Blocks, "**The | here**", "**The new *bed* here**"),
        ] {
            assert_eq!(pasted_in(kind, text, html).as_deref(), Some(now), "{text}");
        }
        // Code shows its marks as typed: the plain text goes in it.
        for text in ["```\n|\n```", "`a | b`", "|| a | b |"] {
            assert_eq!(pasted_in(Kind::Blocks, text, html), None, "{text}");
        }
        // A list in a title is its text.
        let list = "<ul><li>One</li><li><i>Two</i></li></ul>";
        let now = pasted_in(Kind::Heading, "|", list);
        assert_eq!(now.as_deref(), Some("One *Two*"));
    }

    #[test]
    fn what_markdown_does_not_store_is_dropped_and_its_text_kept() {
        gives(
            "<style>p { color: red }</style><p style='color: red; font: 40px serif'>Red \
             <u>under</u> <font size=7>big</font> <mark>lit</mark><img src='https://example.org/x.png' \
             alt='x'> <b>bold</b></p><script>alert('no')</script>",
            "Red under big lit **bold**",
        );
        gives(
            "<table><tr><th>Bed</th><td><i>Two</i></td></tr><tr><td>Bean</td></tr></table>",
            "Bed *Two*\n\nBean",
        );
    }

    #[test]
    fn without_a_format_the_plain_text_is_pasted() {
        for html in [
            "",
            "just a text",
            "<meta charset='utf-8'><span style='color: red'>a * b</span>",
            "<p>One</p><p>Two</p>",
            // Copied from an editor: its spaces are its layout.
            "<div style='white-space: pre'><i>// a</i>\n    b</div>",
            // Cut short, or naming a character not known.
            "<b>bold</b><a href=\"https://exam",
            "<b>bold</b><!-- cut",
            "<b>caf&eacute;</b>",
        ] {
            assert_eq!(pasted(html), None, "{html}");
        }
    }

    #[test]
    fn a_text_that_looks_like_markdown_stays_that_text() {
        gives("<b>a</b> 5 * 3 snake_case $5", "**a** 5 * 3 snake_case $5");
        gives("*so* <b>a</b>", "\\*so\\* **a**");
        gives("<b>x</b><p># no heading</p>", "**x**\n\n\\# no heading");
        gives(
            "<b>x</b><p>&lt;!-- no: note --&gt;</p>",
            "**x**\n\n\\<!-- no: note --\\>",
        );
        gives(
            "<b>x</b><p>1. no list</p><p>---</p>",
            "**x**\n\n1\\. no list\n\n\\---",
        );
        // Markdown has no form for bold between a letter and a bracket.
        gives("a<b>(b)</b>c <i>d</i>", "a(b)c *d*");
        let now = pasted_in(Kind::Blocks, "a|", "<b>(b)</b>");
        assert_eq!(now.as_deref(), Some("a(b)"));
    }

    #[test]
    fn a_paste_joins_the_text_around_it() {
        let html = "<p><b>One</b></p><p>Two</p>";
        let now = pasted_in(Kind::Blocks, "Before |after", html);
        assert_eq!(now.as_deref(), Some("Before **One**\n\nTwoafter"));
        // The spaces it was copied with, which HTML leaves out.
        let typed = put("<b>two</b>", " two ", Kind::Blocks, "onethree", &(3..3));
        let typed = typed.expect("bold");
        assert_eq!(typed.text, "one **two** three");
        assert_eq!(typed.selected, 12..12);
        // What was selected goes.
        let typed = put("<b>two</b>", "two", Kind::Blocks, "one six three", &(4..7));
        assert_eq!(typed.expect("bold").text, "one **two** three");
    }

    #[test]
    fn html_too_long_or_too_deep_is_not_read() {
        let long = format!("<b>x</b>{}", " ".repeat(MOST));
        assert_eq!(pasted(&long), None);
        let deep = format!("{}<b>x</b>", "<div>".repeat(DEEP + 1));
        assert_eq!(pasted(&deep), None);
        let within = format!("{}<b>x</b>", "<div>".repeat(DEEP - 1));
        assert_eq!(pasted(&within).as_deref(), Some("**x**"));
    }
}
