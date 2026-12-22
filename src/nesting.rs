//! How deep what a file nests is read and drawn, free of GPUI. What reads a tree calls itself a
//! level down, from the parser's nodes let go to the elements laid out: a file nested deep enough
//! would overflow the stack, which ends the process and every window with it. So a tree is cut
//! here, without recursion, before anything else walks it: what lies past the bound is kept as it
//! is written, and drawn so.
//!
//! What a small file repeats is bounded here too, before anything is built of it: the values a YAML
//! file's aliases copy, and the elements an SVG's draw by naming them, in a `<style>` sheet as in an
//! attribute.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use markdown::ParseOptions;
use markdown::mdast::{Code, Node, Root, Text};
use markdown::unist::Position;
use simplecss::{AttributeOperator, DeclarationTokenizer, PseudoClass, StyleSheet};
use usvg::roxmltree;
use yaml_rust2::Event;
use yaml_rust2::parser::Parser;

use crate::dollars;

/// How many lists, quotes, footnotes and `<details>` sections one inside the other are drawn, all
/// counted together: the tree is cut here by the first three, and by the sections too as its
/// blocks are made (`document.rs`). The main thread's stack (8 MiB) holds more than 150 lists laid
/// out one inside the other: a page's, and those of the notes it embeds three deep
/// ([`MOST_EMBEDDED`]), stay well under it.
pub const MOST: usize = 24;
/// The same, in a note embedded in a page.
pub const MOST_EMBEDDED: usize = 12;
/// How many marks (strong, emphasis, strike, links) one inside the other are read.
const MOST_MARKS: usize = 32;
/// Past this many lists and quotes, a text is not parsed at all: the parser's time grows much
/// faster than the depth, 12 seconds for a list of 1000 levels.
const MOST_PARSED: usize = 100;
/// How many lists and maps of a YAML file one inside the other are read: serde_json's own bound
/// for a JSON file.
const MOST_DATA: usize = 128;
/// How many values the aliases and anchors of a YAML file copy: the parser copies what an anchor
/// names once, then once more for each alias. The largest files written by hand copy a few
/// thousand; what a file holds without an anchor is not counted, its own size bounds it.
const MOST_COPIED: usize = 250_000;
/// How many bytes of a text copied count as one more value.
const COPIED_TEXT: usize = 64;
/// How many elements of an SVG one inside the other are drawn. usvg stops at 1024 only, which
/// overflows a worker's stack (2 MiB).
pub const MOST_SVG: usize = 100;
/// How many elements of an SVG are drawn because another names them, each time counted. Those
/// written where they are drawn are not counted, nor are gradients, which draw no element: a map of
/// 100,000 shapes filled with a pattern of two lines stays under it.
const MOST_SVG_DRAWN: usize = 500_000;

/// The properties by which an SVG's element names others drawn with it, and the element each names.
/// The first [`INHERITED`] are inherited, and only used by shapes.
const NAMING: [(&str, &str); 8] = [
    ("fill", "pattern"),
    ("stroke", "pattern"),
    ("marker-start", "marker"),
    ("marker-mid", "marker"),
    ("marker-end", "marker"),
    ("clip-path", "clipPath"),
    ("mask", "mask"),
    ("filter", "filter"),
];
const INHERITED: usize = 5;

/// A Markdown text parsed, nested no deeper than asked.
pub struct Tree {
    pub root: Node,
    /// Where each block nested too deep starts in the text: it is a [`Node::Code`] of its source.
    pub plain: HashSet<usize>,
    /// Whether anything was nested too deep, a block or a mark: a mark is left as text.
    pub cut: bool,
}

impl Tree {
    /// Parses `source`, its lists, quotes and footnotes kept down to `most` one inside the other.
    pub fn read(source: &str, options: &ParseOptions, most: usize) -> Self {
        let mut tree = Self {
            root: Node::Root(Root {
                children: Vec::new(),
                position: None,
            }),
            plain: HashSet::new(),
            cut: false,
        };
        if too_deep_to_parse(source) {
            tree.keep_whole(source);
        } else {
            tree.root = dollars::parse(source, options);
            tree.cut(source, most);
        }
        tree
    }

    /// All of `source` as one block of its text.
    fn keep_whole(&mut self, source: &str) {
        let text = source.trim_end();
        let lines = text.lines().count().max(1);
        let code = Node::Code(Code {
            value: text.to_string(),
            position: Some(Position::new(1, 1, 0, lines, 1, text.len())),
            lang: None,
            meta: None,
        });
        self.root = Node::Root(Root {
            children: vec![code],
            position: None,
        });
        self.plain.insert(0);
        self.cut = true;
    }

    /// Puts its source in the place of each block nested deeper than `most`, and of each mark
    /// deeper than [`MOST_MARKS`].
    fn cut(&mut self, source: &str, most: usize) {
        let mut left = vec![(&mut self.root, 0, 0)];
        while let Some((node, blocks, marks)) = left.pop() {
            let block = matches!(
                node,
                Node::List(_) | Node::Blockquote(_) | Node::FootnoteDefinition(_)
            );
            let mark = matches!(
                node,
                Node::Emphasis(_)
                    | Node::Strong(_)
                    | Node::Delete(_)
                    | Node::Link(_)
                    | Node::LinkReference(_)
            );
            if (block && blocks == most) || (mark && marks == MOST_MARKS) {
                let position = node.position().cloned();
                let range = position
                    .as_ref()
                    .map_or(0..0, |p| p.start.offset..p.end.offset);
                let value = source.get(range.clone()).unwrap_or_default().to_string();
                let written = if block {
                    self.plain.insert(range.start);
                    Node::Code(Code {
                        value,
                        position,
                        lang: None,
                        meta: None,
                    })
                } else {
                    Node::Text(Text { value, position })
                };
                let_go(std::mem::replace(node, written));
                self.cut = true;
                continue;
            }
            let (blocks, marks) = (blocks + usize::from(block), marks + usize::from(mark));
            if let Some(children) = node.children_mut() {
                left.extend(children.iter_mut().map(|child| (child, blocks, marks)));
            }
        }
    }
}

/// Lets go of `node` a level at a time: dropped whole, each of its levels would be dropped inside
/// the one above it.
pub fn let_go(node: Node) {
    let mut left = vec![node];
    while let Some(mut node) = left.pop() {
        if let Some(children) = node.children_mut() {
            left.append(children);
        }
    }
}

/// Whether the lines of `source` open more than [`MOST_PARSED`] lists and quotes one inside the
/// other, told from their markers and the columns these stand at. It is a guess, and may miss a
/// depth: the tree is cut after it is parsed, whatever was guessed.
fn too_deep_to_parse(source: &str) -> bool {
    // The markers open: their column, and whether each is a quote's.
    let mut open: Vec<(usize, bool)> = Vec::new();
    // The fence that opened the code the line is in: its character, and how many.
    let mut fence: Option<(u8, usize)> = None;
    for line in source.lines() {
        // Only a fence against the margin: one further in may end with what holds it.
        let ticks = fence_of(line);
        if let Some((mark, count)) = fence {
            let alone = line.trim_end().bytes().all(|byte| byte == mark);
            if alone && ticks.is_some_and(|(_, ticks)| ticks >= count) {
                fence = None;
            }
            continue;
        }
        if let Some((mark, count)) = ticks {
            if mark != b'`' || !line[count..].contains('`') {
                fence = ticks;
            }
            continue;
        }
        let bytes = line.as_bytes();
        // Where the line is read, its column there, and how many of the open markers hold it.
        let (mut at, mut column, mut held) = (0, 0, 0);
        loop {
            while let Some(space @ (b' ' | b'\t')) = bytes.get(at) {
                column += if *space == b'\t' { 4 - column % 4 } else { 1 };
                at += 1;
            }
            let Some((length, quote)) = marker(&line[at..]) else {
                break;
            };
            let same = open[held..]
                .iter()
                .position(|&(stands, quotes)| quote && quotes && stands == column);
            match same {
                Some(ix) => held += ix + 1,
                None => {
                    let outer = open[held..]
                        .iter()
                        .take_while(|(stands, _)| *stands < column)
                        .count();
                    open.truncate(held + outer);
                    open.push((column, quote));
                    held = open.len();
                }
            }
            if held > MOST_PARSED {
                return true;
            }
            at += length;
            column += length;
        }
    }
    false
}

/// The fence `line` starts with: its character, and how many.
fn fence_of(line: &str) -> Option<(u8, usize)> {
    let mark = *line.as_bytes().first()?;
    if mark != b'`' && mark != b'~' {
        return None;
    }
    let count = line.bytes().take_while(|byte| *byte == mark).count();
    (count >= 3).then_some((mark, count))
}

/// The bytes of the marker `rest` starts with, a quote's, a list item's or a footnote's, and
/// whether it is a quote's.
fn marker(rest: &str) -> Option<(usize, bool)> {
    let bytes = rest.as_bytes();
    let spaced = |at: usize| matches!(bytes.get(at), None | Some(b' ' | b'\t'));
    match *bytes.first()? {
        b'>' => Some((1, true)),
        mark @ (b'-' | b'*' | b'+') if spaced(1) => {
            // `- - -` is a rule, not three lists.
            let rule = mark != b'+'
                && bytes.iter().filter(|byte| **byte == mark).count() >= 3
                && bytes
                    .iter()
                    .all(|byte| *byte == mark || matches!(*byte, b' ' | b'\t'));
            (!rule).then_some((1, false))
        }
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            let ends = matches!(bytes.get(digits), Some(b'.' | b')'));
            (digits <= 9 && ends && spaced(digits + 1)).then_some((digits + 1, false))
        }
        b'[' if rest.starts_with("[^") => rest.find("]:").map(|end| (end + 2, false)),
        _ => None,
    }
}

/// What a value of a YAML file holds: the levels of lists and maps, itself one, and the values.
#[derive(Clone, Copy, Default)]
struct Held {
    levels: usize,
    values: usize,
}

/// Why the YAML `text` is shown as it is written, when it is: it nests lists and maps deeper than
/// [`MOST_DATA`], those an alias brings counted where it stands, or its aliases copy more than
/// [`MOST_COPIED`] values. Its events are read one after the other, and none is kept. A text that
/// does not parse is not told apart: what reads it says so.
pub fn yaml_refused(text: &str) -> Option<String> {
    let too_deep = || {
        Some(format!(
            "Shown as it is written: nested more than {MOST_DATA} deep."
        ))
    };
    let mut parser = Parser::new_from_str(text);
    // The lists and maps open: the anchor of each, and what it holds so far.
    let mut open: Vec<(usize, Held)> = Vec::new();
    let mut anchors: HashMap<usize, Held> = HashMap::new();
    let mut copied: usize = 0;
    while let Ok((event, _)) = parser.next_token() {
        let (anchor, held) = match event {
            Event::StreamEnd => return None,
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                open.push((anchor, Held::default()));
                if open.len() > MOST_DATA {
                    return too_deep();
                }
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let (anchor, mut held) = open.pop()?;
                held.levels += 1;
                held.values += 1;
                (anchor, held)
            }
            Event::Scalar(text, _, anchor, _) => {
                let values = 1 + text.len() / COPIED_TEXT;
                (anchor, Held { levels: 0, values })
            }
            Event::Alias(anchor) => {
                let held = anchors.get(&anchor).copied().unwrap_or_default();
                copied += held.values;
                (0, held)
            }
            _ => continue,
        };
        if anchor > 0 {
            anchors.insert(anchor, held);
            copied += held.values;
        }
        if open.len() + held.levels > MOST_DATA {
            return too_deep();
        }
        if copied > MOST_COPIED {
            return Some(format!(
                "Shown as it is written: its aliases copy more than {MOST_COPIED} values."
            ));
        }
        if let Some((_, inside)) = open.last_mut() {
            inside.levels = inside.levels.max(held.levels);
            inside.values += held.values;
        }
    }
    None
}

/// Why an SVG whose elements nest too deep is not drawn.
pub fn svg_too_deep() -> String {
    format!("its elements nest more than {MOST_SVG} deep")
}

/// Why the SVG `text` is not drawn, when its elements nest deeper than [`MOST_SVG`], or draw one
/// another more than [`MOST_SVG_DRAWN`] times. One that another names is counted inside it, as it
/// is drawn, whether an attribute names it (`<use href="#a">`, `clip-path="url(#a)"`), a `style`
/// or a `<style>` sheet. A text that does not parse is not told apart: usvg says so.
pub fn svg_refused(text: &str) -> Option<String> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let svg = roxmltree::Document::parse_with_options(text, options).ok()?;
    // Before its sheets are read: a selector is matched against all that holds an element.
    let mut left = vec![(svg.root_element(), 1)];
    while let Some((element, depth)) = left.pop() {
        if depth > MOST_SVG {
            return Some(svg_too_deep());
        }
        let inside = element.children().filter(|node| node.is_element());
        left.extend(inside.map(|node| (node, depth + 1)));
    }
    Drawing::read(&svg).refused(svg.root_element())
}

/// What an element has for each property of [`NAMING`].
type Values<'a> = [Option<&'a str>; NAMING.len()];

/// An SVG walked as usvg draws it, an element named by another walked again inside it each time.
struct Drawing<'a, 'input: 'a> {
    /// The elements by their tag and `id`, and by their `id` alone, under an empty tag. Several may
    /// share an `id`: usvg takes the first or the last, by what names it, so all are walked.
    named: HashMap<(&'a str, &'a str), Vec<roxmltree::Node<'a, 'input>>>,
    /// What is set on each element itself, by an attribute or a style, for those with any.
    own: HashMap<roxmltree::NodeId, Values<'a>>,
    /// What the elements that hold a named one, where it is written, give it.
    above: HashMap<roxmltree::NodeId, Values<'a>>,
    /// How many elements were drawn because another names them.
    drawn: usize,
}

/// An element being drawn, inside the one before it.
struct Open<'a, 'input: 'a> {
    element: roxmltree::Node<'a, 'input>,
    values: Values<'a>,
    /// Whether it is in a `clipPath`, where only outlines count.
    clipped: bool,
    /// Which of the elements open is the last one named by a property: usvg has the rest as
    /// written inside that one.
    from: usize,
    /// How many times it is drawn at once; 0 when nothing names it or what holds it.
    times: usize,
    /// What it names, still to be walked.
    names: Vec<Named<'a, 'input>>,
    /// The next element written inside it.
    inside: Option<roxmltree::Node<'a, 'input>>,
}

struct Named<'a, 'input: 'a> {
    element: roxmltree::Node<'a, 'input>,
    /// Named by a `<use>`: drawn as if it were written there.
    used: bool,
    times: usize,
}

impl<'a, 'input: 'a> Drawing<'a, 'input> {
    fn read(svg: &'a roxmltree::Document<'input>) -> Self {
        let mut sheet = StyleSheet::new();
        for node in svg.descendants().filter(|n| n.has_tag_name("style")) {
            if matches!(node.attribute("type"), None | Some("text/css")) {
                sheet.parse_more(node.text().unwrap_or_default());
            }
        }
        sheet.rules.retain(|rule| {
            let mut declarations = rule.declarations.iter();
            declarations.any(|declaration| !set_by(declaration.name).is_empty())
        });
        let mut drawing = Self {
            named: HashMap::new(),
            own: HashMap::new(),
            above: HashMap::new(),
            drawn: 0,
        };
        for node in svg.descendants().filter(|n| n.is_element()) {
            if let Some(id) = node.attribute("id") {
                for tag in [node.tag_name().name(), ""] {
                    drawing.named.entry((tag, id)).or_default().push(node);
                }
            }
            // In usvg's order: the last one wins, but over an important one.
            let mut own: [Option<(&'a str, bool)>; NAMING.len()] = [None; NAMING.len()];
            let mut set = |name: &str, value: &'a str, important: bool| {
                for ix in set_by(name) {
                    if !own[ix].is_some_and(|(_, important)| important) {
                        own[ix] = Some((value, important));
                    }
                }
            };
            for attribute in node.attributes() {
                set(attribute.name(), attribute.value(), false);
            }
            for rule in &sheet.rules {
                if rule.selector.matches(&Styled(node)) {
                    for declaration in &rule.declarations {
                        set(declaration.name, declaration.value, declaration.important);
                    }
                }
            }
            let style = node.attribute("style").unwrap_or_default();
            for declaration in DeclarationTokenizer::from(style) {
                set(declaration.name, declaration.value, declaration.important);
            }
            if own.iter().any(Option::is_some) {
                let own = own.map(|set| set.map(|(value, _)| value));
                drawing.own.insert(node.id(), own);
            }
        }
        drawing
    }

    /// Walks the elements from `root` down, without recursion, and says why it stopped before the
    /// last one. Elements that name one another in a loop end too deep.
    fn refused(mut self, root: roxmltree::Node<'a, 'input>) -> Option<String> {
        let mut path = vec![self.open(&[], root, [None; NAMING.len()], 0, 0)];
        while let Some(last) = path.last_mut() {
            let (element, above, from, times) = if let Some(named) = last.names.pop() {
                let times = last.times.max(1).saturating_mul(named.times);
                if named.used {
                    (named.element, last.values, last.from, times)
                } else {
                    (named.element, self.above(named.element), path.len(), times)
                }
            } else if let Some(inside) = last.inside {
                last.inside = inside.next_sibling_element();
                (inside, last.values, last.from, last.times)
            } else {
                path.pop();
                continue;
            };
            self.drawn = self.drawn.saturating_add(times);
            if self.drawn > MOST_SVG_DRAWN {
                return Some(format!(
                    "its elements draw one another more than {MOST_SVG_DRAWN} times"
                ));
            }
            if path.len() == MOST_SVG {
                return Some(svg_too_deep());
            }
            let open = self.open(&path, element, above, from, times);
            path.push(open);
        }
        None
    }

    /// `element` inside the last one of `path`, which gives it the values `above`, with what it
    /// names.
    fn open(
        &mut self,
        path: &[Open<'a, 'input>],
        element: roxmltree::Node<'a, 'input>,
        above: Values<'a>,
        from: usize,
        times: usize,
    ) -> Open<'a, 'input> {
        let tag = element.tag_name().name();
        let own = self.own.get(&element.id()).copied();
        let values = effective(own.as_ref(), &above);
        let clipped = tag == "clipPath" || path.last().is_some_and(|holder| holder.clipped);
        let shape = matches!(
            tag,
            "path"
                | "rect"
                | "circle"
                | "ellipse"
                | "line"
                | "polyline"
                | "polygon"
                | "text"
                | "tspan"
                | "textPath"
                | "use"
        );
        let is_open = |among: &[Open<'a, 'input>], target: roxmltree::Node<'a, 'input>| {
            target == element || among.iter().any(|open| open.element == target)
        };
        let mut names = Vec::new();
        for (ix, &(property, wanted)) in NAMING.iter().enumerate() {
            let used = if ix < INHERITED {
                shape && !clipped
            } else {
                !clipped || wanted == "clipPath"
            };
            let Some(value) = values[ix].filter(|_| used) else {
                continue;
            };
            let set_here = own.is_some_and(|own| own[ix].is_some());
            for id in urls(value) {
                for &target in self.named.get(&(wanted, id)).into_iter().flatten() {
                    self.drawn += 1;
                    // usvg leaves out a marker inside itself, and what names, on itself, the
                    // pattern, clip, mask or filter it is in; it follows an inherited one.
                    let left_out = if wanted == "marker" {
                        is_open(path, target)
                    } else {
                        set_here && is_open(&path[from..], target)
                    };
                    if !left_out {
                        let each = property == "marker-mid";
                        names.push(Named {
                            element: target,
                            used: false,
                            times: if each { vertices(element) } else { 1 },
                        });
                    }
                }
            }
        }
        if matches!(tag, "use" | "pattern" | "feImage") {
            let wanted = if tag == "pattern" { tag } else { "" };
            let links = element.attributes().filter(|a| a.name() == "href");
            for id in links.filter_map(|link| link.value().trim().strip_prefix('#')) {
                for &target in self.named.get(&(wanted, id)).into_iter().flatten() {
                    self.drawn += 1;
                    let left_out = match tag {
                        "use" => element.ancestors().any(|holder| holder == target),
                        _ => target == element,
                    };
                    if !left_out {
                        names.push(Named {
                            element: target,
                            used: tag == "use",
                            times: 1,
                        });
                    }
                }
            }
        }
        Open {
            element,
            values,
            clipped,
            from,
            times,
            names,
            inside: element.first_element_child(),
        }
    }

    /// What the elements that hold `element`, where it is written, give it.
    fn above(&mut self, element: roxmltree::Node<'a, 'input>) -> Values<'a> {
        if let Some(values) = self.above.get(&element.id()) {
            return *values;
        }
        let holders: Vec<_> = element.ancestors().skip(1).collect();
        let mut values = [None; NAMING.len()];
        for holder in holders.iter().rev() {
            values = effective(self.own.get(&holder.id()), &values);
        }
        self.above.insert(element.id(), values);
        values
    }
}

/// What an element has once what is set on it, `own`, is put over what holds it has.
fn effective<'a>(own: Option<&Values<'a>>, above: &Values<'a>) -> Values<'a> {
    std::array::from_fn(|ix| match own.and_then(|own| own[ix]) {
        None if ix < INHERITED => above[ix],
        Some("inherit") => above[ix],
        value => value,
    })
}

/// The properties of [`NAMING`] that `name` sets.
fn set_by(name: &str) -> Range<usize> {
    if name == "marker" {
        return 2..5;
    }
    let ix = NAMING.iter().position(|(property, _)| *property == name);
    ix.map_or(0..0, |ix| ix..ix + 1)
}

/// The `id`s that `value` names: `url(#a)`, `url("#a")`, several for a filter.
fn urls(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).filter_map(|rest| {
        let end = rest.find(')').unwrap_or(rest.len());
        let quotes = |c: char| c.is_whitespace() || matches!(c, '"' | '\'');
        rest[..end].trim_matches(quotes).strip_prefix('#')
    })
}

/// About how many points `shape` goes through, told from the numbers it is written with: a marker
/// is drawn at each.
fn vertices(shape: roxmltree::Node) -> usize {
    let points = shape.attribute("d").or_else(|| shape.attribute("points"));
    let bytes = points.unwrap_or_default().as_bytes();
    let starts = bytes
        .windows(2)
        .filter(|pair| !pair[0].is_ascii_digit() && pair[1].is_ascii_digit());
    starts.count() / 2 + 1
}

/// An element as a style sheet's selectors see it, the way usvg shows it to them.
struct Styled<'a, 'input: 'a>(roxmltree::Node<'a, 'input>);

impl simplecss::Element for Styled<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(Styled)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(Styled)
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }

    fn attribute_matches(&self, name: &str, operator: AttributeOperator<'_>) -> bool {
        let value = self.0.attribute(name);
        value.is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: PseudoClass<'_>) -> bool {
        matches!(class, PseudoClass::FirstChild) && self.prev_sibling_element().is_none()
    }
}

/// Texts nested deep, for the tests of what reads and draws them.
#[cfg(test)]
pub mod samples {
    /// A list of `levels` items, each inside the one above it.
    pub fn list(levels: usize) -> String {
        (0..levels)
            .map(|level| format!("{}- level {level}\n", "  ".repeat(level)))
            .collect()
    }

    /// A line of `levels` quotes one inside the other.
    pub fn quote(levels: usize) -> String {
        format!("{} deep\n", ">".repeat(levels))
    }

    /// Quotes the guess before the parse misses, after what it takes for a fence.
    pub fn hidden_quote(levels: usize) -> String {
        format!("<div>\n```\n\n{}", quote(levels))
    }

    /// `levels` sections written open, one inside the other, the last one holding `inside`.
    pub fn sections(levels: usize, inside: &str) -> String {
        let (open, close) = ("<details open>\n\n", "</details>\n\n");
        format!("{}{inside}\n{}", open.repeat(levels), close.repeat(levels))
    }

    /// `pairs` emphases, each holding a strong text that holds the next.
    pub fn marks(pairs: usize) -> String {
        format!("{}x{}\n", "*a **b ".repeat(pairs), "** b* a".repeat(pairs))
    }

    /// A "billion laughs": `levels` lists of nine, each of nine times the one before it, by its
    /// alias.
    pub fn laughs(levels: usize) -> String {
        let mut text = format!("l0: &l0 [{}]\n", ["lol"; 9].join(", "));
        for level in 1..levels {
            let before = vec![format!("*l{}", level - 1); 9].join(", ");
            text += &format!("l{level}: &l{level} [{before}]\n");
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How deep `tree` nests, told without recursion.
    fn depth(tree: &Tree) -> usize {
        let mut most = 0;
        let mut left = vec![(&tree.root, 0)];
        while let Some((node, depth)) = left.pop() {
            most = most.max(depth);
            let children = node.children().into_iter().flatten();
            left.extend(children.map(|child| (child, depth + 1)));
        }
        most
    }

    fn read(source: &str) -> Tree {
        Tree::read(source, &ParseOptions::gfm(), MOST)
    }

    #[test]
    fn a_text_nested_within_the_bound_is_left_whole() {
        for source in [samples::list(MOST), samples::quote(MOST)] {
            let tree = read(&source);
            assert!(!tree.cut && tree.plain.is_empty(), "{source}");
        }
    }

    #[test]
    fn a_block_past_the_bound_is_its_source() {
        let source = samples::list(MOST + 2);
        let tree = read(&source);
        assert!(tree.cut);
        let start = source.find(&format!("- level {MOST}")).unwrap();
        assert_eq!(tree.plain, HashSet::from([start]));
        // Each level a list and its item, then the last one's paragraph and its text.
        assert_eq!(depth(&tree), 2 * MOST + 2);
    }

    #[test]
    fn a_text_nested_too_deep_to_be_parsed_is_one_block_of_its_text() {
        for source in [
            samples::list(300),
            samples::list(1000),
            samples::quote(5000),
            samples::quote(100_000),
            "- ".repeat(5000) + "deep",
            "1. ".repeat(5000) + "deep",
            "[^a]: ".repeat(5000) + "deep",
        ] {
            let tree = read(&source);
            assert_eq!(tree.plain, HashSet::from([0]));
            let Some([Node::Code(code)]) = tree.root.children().map(Vec::as_slice) else {
                panic!("not one block of code")
            };
            assert_eq!(code.value, source.trim_end());
        }
    }

    #[test]
    fn a_depth_the_guess_misses_is_cut_once_parsed() {
        let source = samples::hidden_quote(2000);
        assert!(!too_deep_to_parse(&source));
        let tree = read(&source);
        assert_eq!(tree.plain.len(), 1);
        assert!(depth(&tree) <= MOST + 1);
    }

    #[test]
    fn marks_past_the_bound_are_text() {
        let tree = read(&samples::marks(500));
        assert!(tree.cut && tree.plain.is_empty());
        // The paragraph, its marks, and the text in the last one.
        assert_eq!(depth(&tree), MOST_MARKS + 2);
    }

    #[test]
    fn what_only_looks_deep_is_parsed() {
        for source in [
            "- ".repeat(300),
            "* ".repeat(300),
            format!("```\n{}\n```\n", ">".repeat(300)),
            "- one\n- two\n".repeat(300),
            "> - one\n>   - two\n".repeat(300),
            format!("{}- far\n", " ".repeat(600)),
        ] {
            assert!(!too_deep_to_parse(&source), "{source}");
        }
    }

    #[test]
    fn yaml_is_bounded_with_what_its_aliases_bring() {
        let lists = |levels: usize| "[".repeat(levels) + &"]".repeat(levels);
        let too_deep = |text: &str| {
            let why = yaml_refused(text);
            why.is_some_and(|why| why.contains("nested more than 128 deep"))
        };
        assert_eq!(yaml_refused(&lists(MOST_DATA)), None);
        assert!(too_deep(&lists(MOST_DATA + 1)));
        // Past 255 lists on a line, the parser itself says no, before its first list.
        let far = "[".repeat(100_000);
        assert_eq!(yaml_refused(&far), None);
        assert!(yaml_rust2::YamlLoader::load_from_str(&far).is_err());
        let maps: String = (0..300)
            .map(|level| format!("{}a:\n", " ".repeat(level)))
            .collect();
        assert!(too_deep(&maps));
        // Each list holds the one before it, by its name.
        let aliases = |levels: usize| {
            let each = (1..levels).map(|n| format!("- &a{n} [*a{}]\n", n - 1));
            "- &a0 [x]\n".to_string() + &each.collect::<String>()
        };
        assert_eq!(yaml_refused(&aliases(MOST_DATA - 1)), None);
        assert!(too_deep(&aliases(MOST_DATA)));
        assert_eq!(yaml_refused("a: [1, 2]\nb: {c: d}\n"), None);
        assert_eq!(yaml_refused("a: [1, 2\nb: }"), None);
    }

    #[test]
    fn yaml_is_bounded_in_what_its_aliases_copy() {
        let long = format!(
            "a: &a {}\nb: [{}]\n",
            "x".repeat(100_000),
            "*a, ".repeat(1000)
        );
        // No alias: each list is copied for its anchor, with all it holds.
        let anchors: String = (0..100).map(|n| format!("&a{n} [")).collect();
        let anchors = format!("{anchors}{}{}", "x, ".repeat(10_000), "]".repeat(100));
        // Counted before what follows is read, whether it parses or not.
        let broken = samples::laughs(100) + "b: }";
        for text in [samples::laughs(10), long, anchors, broken] {
            let why = yaml_refused(&text).expect("read");
            assert!(why.contains("copy more than 250000 values"), "{why}");
        }
        assert_eq!(yaml_refused(&samples::laughs(4)), None);
        // What a file holds itself is not bounded here.
        assert_eq!(yaml_refused(&"- x\n".repeat(MOST_COPIED + 1)), None);
    }
}
