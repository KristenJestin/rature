//! The HTML a Markdown file holds, read for the few elements Rature draws as what they mean, free
//! of GPUI. Nothing of it is run and no attribute is read but those named here: any other element
//! stays its source, as written.

use std::collections::HashMap;
use std::ops::Range;

use markdown::mdast::{Html, Node, Text};
use markdown::unist::Position;

/// The most elements of one name read inside one another in a text: deeper ones stay their source,
/// so that what reads or draws them never goes too deep. Sections have the bound of what nests
/// blocks ([`crate::nesting`]), given to [`pieces`].
const DEPTH: usize = 32;

/// The elements whose content is no HTML, or is laid out by its spaces: their source, whole.
const RAW: [&str; 4] = ["script", "style", "textarea", "pre"];

/// What an element makes of the text inside it.
#[derive(Debug, PartialEq)]
pub enum Element {
    Key,
    Sub,
    Sup,
    Highlight,
    Underline,
    Strike,
    /// Where it leads, as written.
    Link(String),
}

/// What a node among a text is.
#[derive(Debug, PartialEq)]
pub enum Meaning {
    /// No HTML.
    Other,
    /// A comment.
    Hidden,
    Break,
    Image {
        url: String,
        alt: String,
    },
    Opens(Element),
    /// Ends the element the node of this index opened.
    Closes(usize),
    /// An element not known, or a tag without its other one: shown as written.
    Source,
}

/// What each of `nodes`, side by side in a text, is.
pub fn meanings(nodes: &[Node]) -> Vec<Meaning> {
    let kinds: Vec<Option<Kind>> = nodes
        .iter()
        .map(|node| match node {
            Node::Html(html) => {
                let mut tokens = tokens(&html.value);
                let token = tokens.pop().filter(|_| tokens.is_empty());
                Some(token.map_or(Kind::Source, |token| token.kind))
            }
            _ => None,
        })
        .collect();
    let tags = kinds.iter().map(|kind| match kind {
        Some(Kind::Tag(tag)) if tag.closes || element(tag).is_some() => {
            Some((tag.name.as_str(), tag.closes))
        }
        _ => None,
    });
    let pairs = pairs(tags, DEPTH);
    kinds
        .iter()
        .zip(pairs)
        .map(|(kind, pair)| match (kind, pair) {
            (None, _) => Meaning::Other,
            (Some(Kind::Comment), _) => Meaning::Hidden,
            (Some(Kind::Tag(tag)), Some(open)) if tag.closes => Meaning::Closes(open),
            (Some(Kind::Tag(tag)), Some(_)) => match element(tag) {
                Some(element) => Meaning::Opens(element),
                None => Meaning::Source,
            },
            (Some(Kind::Tag(tag)), None) if !tag.closes => alone(tag),
            _ => Meaning::Source,
        })
        .collect()
}

/// The element `tag` opens, when it is one of those drawn.
fn element(tag: &Tag) -> Option<Element> {
    Some(match tag.name.as_str() {
        "kbd" => Element::Key,
        "sub" => Element::Sub,
        "sup" => Element::Sup,
        "mark" => Element::Highlight,
        "u" => Element::Underline,
        "s" => Element::Strike,
        "a" => Element::Link(tag.attribute("href")?.to_string()),
        _ => return None,
    })
}

/// What a tag that nothing closes is.
fn alone(tag: &Tag) -> Meaning {
    match (tag.name.as_str(), tag.attribute("src")) {
        ("br", _) => Meaning::Break,
        ("img", Some(url)) => Meaning::Image {
            url: url.to_string(),
            alt: tag.attribute("alt").unwrap_or_default().to_string(),
        },
        _ => Meaning::Source,
    }
}

/// A piece of a Markdown file: one of its nodes, or a part of an HTML block, cut at its
/// `<details>` tags.
pub struct Piece<'a> {
    pub what: What<'a>,
    /// Where it is in the source, and its first line (from 1): right for a top-level piece.
    pub span: Range<usize>,
    pub line: usize,
    /// Where the whole of the node it is of, or was cut from, is in the source: right for any.
    pub node: Range<usize>,
    /// How many pieces the section it opens takes, from it to its end; 1 for any other.
    len: usize,
}

pub enum What<'a> {
    Node(&'a Node),
    /// HTML that shows something, as written.
    Html(&'a str),
    /// `<details>`, and whether it is `open`.
    Open(&'a str, bool),
    /// `</details>`.
    Close(&'a str),
}

/// The pieces of `nodes`, side by side. `source` is the file when they are its top-level nodes:
/// inside a quote or a list, the source of an HTML block has their marks in it. At most `most`
/// sections are read one inside the other: the tags of a deeper one stay their source.
pub fn pieces<'a>(nodes: &'a [Node], source: Option<&'a str>, most: usize) -> Vec<Piece<'a>> {
    let mut out = Vec::new();
    for node in nodes {
        let (span, line) = match node.position() {
            Some(at) => (at.start.offset..at.end.offset, at.start.line),
            None => (0..0, 0),
        };
        let Node::Html(html) = node else {
            out.push(Piece {
                what: What::Node(node),
                node: span.clone(),
                span,
                line,
                len: 1,
            });
            continue;
        };
        let text = source
            .and_then(|source| source.get(span.clone()))
            .unwrap_or(&html.value);
        cut(text, span, line, &mut out);
    }
    let tags = out.iter().map(|piece| match piece.what {
        What::Open(..) => Some(("details", false)),
        What::Close(_) => Some(("details", true)),
        _ => None,
    });
    let pairs = pairs(tags, most);
    for (ix, pair) in pairs.into_iter().enumerate() {
        if let Some(end) = pair.filter(|&end| end > ix) {
            out[ix].len = end - ix + 1;
        }
    }
    out
}

/// The pieces of the HTML block `text`, which is at `node`, from the line `line`.
fn cut<'a>(text: &'a str, node: Range<usize>, mut line: usize, out: &mut Vec<Piece<'a>>) {
    let offset = node.start;
    let mut counted = 0;
    let mut push = |what: What<'a>, range: Range<usize>| {
        line += text[counted..range.start].matches('\n').count();
        counted = range.start;
        out.push(Piece {
            what,
            span: offset + range.start..offset + range.end,
            line,
            node: node.clone(),
            len: 1,
        });
    };
    let mut from = 0;
    let mut shown = false;
    for token in tokens(text) {
        let tag = match &token.kind {
            Kind::Tag(tag) if tag.name == "details" => tag,
            _ => {
                shown |= token.shows(text);
                continue;
            }
        };
        if shown {
            let range = trimmed(text, from..token.range.start);
            push(What::Html(&text[range.clone()]), range);
        }
        let written = &text[token.range.clone()];
        let what = match tag.closes {
            true => What::Close(written),
            false => What::Open(written, tag.attribute("open").is_some()),
        };
        from = token.range.end;
        shown = false;
        push(what, token.range);
    }
    if shown {
        let range = trimmed(text, from..text.len());
        push(What::Html(&text[range.clone()]), range);
    }
}

/// `range` of `text` without the line ends around it.
fn trimmed(text: &str, range: Range<usize>) -> Range<usize> {
    let ends = ['\n', '\r'];
    let part = &text[range.clone()];
    let start = range.start + part.len() - part.trim_start_matches(ends).len();
    start..start + part.trim_matches(ends).len()
}

/// `pieces` by what makes one block: a section whole, from its `<details>` to its `</details>`,
/// or a piece alone.
pub fn groups<'p, 'a>(mut pieces: &'p [Piece<'a>]) -> Vec<&'p [Piece<'a>]> {
    let mut out = Vec::new();
    while let Some(first) = pieces.first() {
        let (group, rest) = pieces.split_at(first.len);
        out.push(group);
        pieces = rest;
    }
    out
}

/// The summary `html` starts with, as nodes of a text placed in it, and where the HTML after it
/// is, none when it shows nothing.
pub fn summary(html: &str) -> Option<(Vec<Node>, Option<Range<usize>>)> {
    let tokens = tokens(html);
    let is = |token: &Token, closes: bool| match &token.kind {
        Kind::Tag(tag) => tag.name == "summary" && tag.closes == closes,
        _ => false,
    };
    let open = tokens.iter().position(|token| token.shows(html))?;
    if !is(&tokens[open], false) {
        return None;
    }
    let close = open + tokens[open..].iter().position(|token| is(token, true))?;
    let title = tokens[open].range.end..tokens[close].range.start;
    let mut nodes = nodes(&html[title.clone()]);
    shift(&mut nodes, title.start);
    let rest = trimmed(html, tokens[close].range.end..html.len());
    let shown = tokens[close + 1..].iter().any(|token| token.shows(html));
    Some((nodes, shown.then_some(rest)))
}

/// Places `nodes`, side by side, `by` bytes further.
pub fn shift(nodes: &mut [Node], by: usize) {
    for position in nodes.iter_mut().filter_map(Node::position_mut) {
        position.start.offset += by;
        position.end.offset += by;
    }
}

/// `html` as the nodes of a text, as Markdown has them, its comments left out: each placed in it,
/// by its offsets alone.
pub fn nodes(html: &str) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for token in tokens(html) {
        let range = token.range;
        let at = Some(Position::new(1, 1, range.start, 1, 1, range.end));
        let written = &html[range];
        match token.kind {
            Kind::Comment => {}
            Kind::Text => {
                let value = flowing(written);
                match out.last_mut() {
                    // A comment or a sign alone stood between them.
                    Some(Node::Text(last)) => {
                        let spaced = last.value.ends_with(' ');
                        let more = if spaced { value.trim_start() } else { &value };
                        last.value.push_str(more);
                        if let (Some(whole), Some(at)) = (&mut last.position, at) {
                            whole.end = at.end;
                        }
                    }
                    Some(_) => out.push(text(value, at)),
                    None if value.trim().is_empty() => {}
                    None => out.push(text(value.trim_start().to_string(), at)),
                }
            }
            _ => out.push(Node::Html(Html {
                value: written.to_string(),
                position: at,
            })),
        }
    }
    if let Some(Node::Text(last)) = out.last_mut() {
        last.value.truncate(last.value.trim_end().len());
    }
    out
}

fn text(value: String, position: Option<Position>) -> Node {
    Node::Text(Text { value, position })
}

/// A text of HTML as it reads: a run of spaces and line ends is one space, and its entities are
/// their characters.
fn flowing(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c.is_ascii_whitespace() {
            true if out.ends_with(' ') => {}
            true => out.push(' '),
            false => out.push(c),
        }
    }
    unescape(&out)
}

/// For each of these tags (its name, whether it closes), the index of the one it goes with, those
/// of one name paired down to `most` one inside the other.
fn pairs<'a>(
    tags: impl Iterator<Item = Option<(&'a str, bool)>>,
    most: usize,
) -> Vec<Option<usize>> {
    let mut open: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut out = Vec::new();
    for (ix, tag) in tags.enumerate() {
        out.push(None);
        let Some((name, closes)) = tag else {
            continue;
        };
        let open = open.entry(name).or_default();
        if !closes {
            open.push(ix);
        } else if let Some(from) = open.pop()
            && open.len() < most
        {
            out[from] = Some(ix);
            out[ix] = Some(from);
        }
    }
    out
}

pub struct Token {
    pub range: Range<usize>,
    pub kind: Kind,
}

pub enum Kind {
    Text,
    Comment,
    Tag(Tag),
    /// What is read no further: a declaration, a script and all it holds, a tag never ended.
    Source,
}

pub struct Tag {
    /// In lowercase.
    pub name: String,
    pub closes: bool,
    attributes: Vec<(String, String)>,
}

impl Token {
    /// Whether something of it is to be seen: no comment, no blank.
    fn shows(&self, html: &str) -> bool {
        match self.kind {
            Kind::Comment => false,
            Kind::Text => !html[self.range.clone()].trim().is_empty(),
            _ => true,
        }
    }
}

impl Tag {
    /// The value of an attribute, empty when it has none; the first one counts, as in HTML.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(found, _)| found == name)
            .map(|(_, value)| value.as_str())
    }
}

/// `html` cut into its tags, its comments and the texts between them. What is not ended goes to
/// the end: nothing is looked for twice, whatever the length.
pub fn tokens(html: &str) -> Vec<Token> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0;
    while at < html.len() {
        let rest = &html[at..];
        let (len, kind) = if rest.starts_with("<!--") {
            // `<!-->` is a whole comment.
            match rest[2..].find("-->") {
                Some(end) => (end + 5, Kind::Comment),
                None => (rest.len(), Kind::Source),
            }
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            let end = rest.find('>').map_or(rest.len(), |end| end + 1);
            (end, Kind::Source)
        } else if starts_tag(rest) {
            match tag(rest) {
                Some((len, tag)) if !tag.closes && RAW.contains(&tag.name.as_str()) => {
                    let end = raw_end(&lower[at + len..], &tag.name);
                    (end.map_or(rest.len(), |end| len + end), Kind::Source)
                }
                Some((len, tag)) => (len, Kind::Tag(tag)),
                None => (rest.len(), Kind::Source),
            }
        } else {
            let end = rest.bytes().skip(1).position(|b| b == b'<');
            (end.map_or(rest.len(), |end| end + 1), Kind::Text)
        };
        out.push(Token {
            range: at..at + len,
            kind,
        });
        at += len;
    }
    out
}

/// Where the element `name` ends in `lower`, its closing tag included.
fn raw_end(lower: &str, name: &str) -> Option<usize> {
    let close = lower.find(&format!("</{name}"))?;
    Some(close + lower[close..].find('>')? + 1)
}

fn starts_tag(html: &str) -> bool {
    let rest = html.strip_prefix('<');
    rest.map(|rest| rest.strip_prefix('/').unwrap_or(rest))
        .is_some_and(|name| name.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// The tag `html` starts with, and its length; none when it is not ended.
pub fn tag(html: &str) -> Option<(usize, Tag)> {
    let bytes = html.as_bytes();
    let count = |from: usize, of: fn(u8) -> bool| {
        bytes[from.min(bytes.len())..]
            .iter()
            .take_while(|&&b| of(b))
            .count()
    };
    let blank = |b: u8| b.is_ascii_whitespace();
    let closes = bytes.get(1) == Some(&b'/');
    let start = 1 + usize::from(closes);
    let mut at = start + count(start, |b| !b.is_ascii_whitespace() && !b"/>".contains(&b));
    let name = html[start..at].to_ascii_lowercase();
    let mut attributes = Vec::new();
    loop {
        at += count(at, |b| b.is_ascii_whitespace() || b == b'/');
        if *bytes.get(at)? == b'>' {
            let tag = Tag {
                name,
                closes,
                attributes,
            };
            return Some((at + 1, tag));
        }
        let start = at;
        // Whatever comes first is part of the name, a `=` too.
        at += 1;
        at += count(at, |b| !b.is_ascii_whitespace() && !b"/>=".contains(&b));
        let attribute = html[start..at].to_ascii_lowercase();
        let equals = at + count(at, blank);
        let mut value = "";
        if bytes.get(equals) == Some(&b'=') {
            at = equals + 1;
            at += count(at, blank);
            let quote = *bytes.get(at)?;
            if matches!(quote, b'"' | b'\'') {
                let from = at + 1;
                let len = html[from..].find(char::from(quote))?;
                value = &html[from..from + len];
                at = from + len + 1;
            } else {
                let from = at;
                at += count(at, |b| !b.is_ascii_whitespace() && b != b'>');
                value = &html[from..at];
            }
        }
        attributes.push((attribute, unescape(value)));
    }
}

/// `text` with its entities as their characters: those of HTML's own signs, the space that does
/// not break, and any by its number. Another stays as written.
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let end = rest.bytes().take(10).position(|b| b == b';');
        match end.and_then(|end| Some((end, entity(&rest[..end])?))) {
            Some((end, c)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

pub fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => number.parse(),
            };
            char::from_u32(code.ok()?)?
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the text `html` is made of.
    fn read(html: &str) -> Vec<Meaning> {
        meanings(&nodes(html))
    }

    #[test]
    fn a_tag_is_known_with_its_other_one_whatever_its_case_and_its_attributes() {
        assert_eq!(
            read("<KBD class='k'>Esc</kbd >"),
            [
                Meaning::Opens(Element::Key),
                Meaning::Other,
                Meaning::Closes(0)
            ]
        );
        // Never closed, never opened, or not known.
        for html in ["<kbd>", "</kbd>", "<div>", "<a name='x'>", "<img alt='x'>"] {
            assert_eq!(read(html), [Meaning::Source], "{html}");
        }
        // Crossed, each still ends where it is closed.
        assert_eq!(
            read("<u><s></u></s>")[2..],
            [Meaning::Closes(0), Meaning::Closes(1)]
        );
    }

    #[test]
    fn an_attribute_is_read_quoted_or_not_its_entities_as_characters() {
        let link = |html: &str| match read(html).swap_remove(0) {
            Meaning::Opens(Element::Link(url)) => url,
            other => panic!("not a link: {other:?}"),
        };
        assert_eq!(link("<a href=\"a?b=1&amp;c=2\">x</a>"), "a?b=1&c=2");
        assert_eq!(link("<a title='>' href = 'é.md'>x</a>"), "é.md");
        assert_eq!(link("<a href=b.md>x</a>"), "b.md");
        assert_eq!(link("<a href='&#x41;&#66;&copy;&'>x</a>"), "AB&copy;&");
        assert_eq!(link("<a href='1.md' href='2.md'>x</a>"), "1.md");
    }

    #[test]
    fn a_script_a_style_or_a_tag_not_ended_is_one_source() {
        for html in [
            "<script>if (a < b) { alert('<kbd>x</kbd>') }</script>",
            "<style>p > a { color: red }</style>",
            "<pre>\n  <u>a</u>\n</pre>",
            "<script>never ended <br>",
            "<a href=\"never ended",
            "<!DOCTYPE html>",
            "<!-- never ended",
        ] {
            assert_eq!(read(html), [Meaning::Source], "{html}");
        }
        assert_eq!(read("<script>a</script><br>").len(), 2);
    }

    #[test]
    fn a_comment_is_left_out_and_a_sign_alone_is_text() {
        assert!(read("<!-- <details> -->").is_empty());
        assert!(read("<!-->").is_empty());
        let nodes = nodes(" 1 < 2\n <!-- so --> &amp; 3 > 2 ");
        let [Node::Text(text)] = nodes.as_slice() else {
            panic!("not one text: {nodes:?}");
        };
        assert_eq!(text.value, "1 < 2 & 3 > 2");
    }

    #[test]
    fn elements_too_deep_stay_their_source() {
        let deep = DEPTH + 10;
        let html = format!("{}x{}", "<u>".repeat(deep), "</u>".repeat(deep));
        let read = read(&html);
        let source = read.iter().filter(|m| **m == Meaning::Source).count();
        assert_eq!(source, 20);
        assert_eq!(read[0], Meaning::Opens(Element::Underline));
    }

    #[test]
    fn a_block_is_cut_at_its_sections_each_part_where_it_is() {
        let source = "<details open>\n<summary>S</summary>\ntext\n</details>\n\n<!-- c -->\n";
        let html = Node::Html(Html {
            value: source.into(),
            position: None,
        });
        let nodes = [html];
        let pieces = pieces(&nodes, None, DEPTH);
        let told: Vec<(&str, usize)> = pieces
            .iter()
            .map(|piece| (&source[piece.span.clone()], piece.line))
            .collect();
        assert_eq!(
            told,
            [
                ("<details open>", 0),
                ("<summary>S</summary>\ntext", 1),
                ("</details>", 3)
            ]
        );
        assert!(matches!(pieces[0].what, What::Open(_, true)));
        assert_eq!(groups(&pieces).len(), 1);
        let html = "<summary>S</summary>\ntext";
        let (title, rest) = summary(html).expect("a summary");
        assert_eq!((title.len(), rest.map(|at| &html[at])), (1, Some("text")));
        let title = title[0].position().expect("its place");
        assert_eq!(&html[title.start.offset..title.end.offset], "S");
    }
}
