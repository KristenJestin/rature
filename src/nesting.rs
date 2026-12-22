//! How deep what a file nests is read and drawn, free of GPUI. What reads a tree calls itself a
//! level down, from the parser's nodes let go to the elements laid out: a file nested deep enough
//! would overflow the stack, which ends the process and every window with it. So a tree is cut
//! here, without recursion, before anything else walks it: what lies past the bound is kept as it
//! is written, and drawn so.

use std::collections::{HashMap, HashSet};

use markdown::ParseOptions;
use markdown::mdast::{Code, Node, Root, Text};
use markdown::unist::Position;
use usvg::roxmltree;
use yaml_rust2::Event;
use yaml_rust2::parser::Parser;

/// How many lists, quotes and footnotes one inside the other are drawn. The main thread's stack
/// (8 MiB) holds more than 150 lists laid out one inside the other: a page's, and those of the
/// notes it embeds three deep ([`MOST_EMBEDDED`]), stay well under it.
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
/// How many elements of an SVG one inside the other are drawn. usvg stops at 1024 only, which
/// overflows a worker's stack (2 MiB).
pub const MOST_SVG: usize = 100;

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
            tree.root = markdown::to_mdast(source, options).expect("Markdown without MDX is read");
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
fn let_go(node: Node) {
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

/// Whether the YAML `text` nests lists and maps deeper than [`MOST_DATA`], those an alias brings
/// counted where it stands: its events are read one after the other, and none is kept. A text
/// that does not parse is not told apart: what reads it says so.
pub fn yaml_too_deep(text: &str) -> bool {
    let mut parser = Parser::new_from_str(text);
    // The lists and maps open: the anchor of each, and how many levels it holds so far.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut anchors: HashMap<usize, usize> = HashMap::new();
    while let Ok((event, _)) = parser.next_token() {
        let levels = match event {
            Event::StreamEnd => return false,
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                open.push((anchor, 0));
                0
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let Some((anchor, inside)) = open.pop() else {
                    return false;
                };
                if anchor > 0 {
                    anchors.insert(anchor, inside + 1);
                }
                inside + 1
            }
            Event::Alias(anchor) => anchors.get(&anchor).copied().unwrap_or(0),
            _ => continue,
        };
        if open.len() + levels > MOST_DATA {
            return true;
        }
        if let Some((_, inside)) = open.last_mut() {
            *inside = levels.max(*inside);
        }
    }
    false
}

/// Whether the SVG `text` nests its elements deeper than [`MOST_SVG`], one that an attribute
/// names (`<use href="#a">`, `clip-path="url(#a)"`) counted inside the one that names it, as it
/// is drawn. What a style sheet names is not counted. A text that does not parse is not told
/// apart: usvg says so.
pub fn svg_too_deep(text: &str) -> bool {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let Ok(svg) = roxmltree::Document::parse_with_options(text, options) else {
        return false;
    };
    let mut named: HashMap<&str, roxmltree::Node> = HashMap::new();
    for node in svg.descendants() {
        if let Some(id) = node.attribute("id") {
            named.entry(id).or_insert(node);
        }
    }
    let named = &named;
    // The levels each element holds, itself one, once those inside it are known.
    let mut levels: HashMap<roxmltree::NodeId, usize> = HashMap::new();
    let mut seen: HashSet<roxmltree::NodeId> = HashSet::new();
    let mut left = vec![(svg.root_element(), false)];
    while let Some((node, inside_known)) = left.pop() {
        if !inside_known && !seen.insert(node.id()) {
            continue;
        }
        let targets = node.attributes().flat_map(|attribute| {
            let names = attribute.value().split('#').skip(1);
            names.filter_map(move |rest| {
                let end = rest.find([')', '"', '\'', ' ']).unwrap_or(rest.len());
                named.get(&rest[..end]).copied()
            })
        });
        let inside = node.children().filter(|n| n.is_element()).chain(targets);
        if inside_known {
            let deepest = inside.filter_map(|n| levels.get(&n.id())).max();
            let own = deepest.map_or(1, |deepest| deepest + 1);
            if own > MOST_SVG {
                return true;
            }
            levels.insert(node.id(), own);
        } else {
            left.push((node, true));
            left.extend(inside.map(|n| (n, false)));
        }
    }
    false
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

    /// `pairs` emphases, each holding a strong text that holds the next.
    pub fn marks(pairs: usize) -> String {
        format!("{}x{}\n", "*a **b ".repeat(pairs), "** b* a".repeat(pairs))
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
        assert!(!yaml_too_deep(&lists(MOST_DATA)));
        assert!(yaml_too_deep(&lists(MOST_DATA + 1)));
        // Past 255 lists on a line, the parser itself says no, before its first list.
        let far = "[".repeat(100_000);
        assert!(!yaml_too_deep(&far));
        assert!(yaml_rust2::YamlLoader::load_from_str(&far).is_err());
        let maps: String = (0..300)
            .map(|level| format!("{}a:\n", " ".repeat(level)))
            .collect();
        assert!(yaml_too_deep(&maps));
        // Each list holds the one before it, by its name.
        let aliases = |levels: usize| {
            let each = (1..levels).map(|n| format!("- &a{n} [*a{}]\n", n - 1));
            "- &a0 [x]\n".to_string() + &each.collect::<String>()
        };
        assert!(!yaml_too_deep(&aliases(MOST_DATA - 1)));
        assert!(yaml_too_deep(&aliases(MOST_DATA)));
        assert!(!yaml_too_deep("a: [1, 2]\nb: {c: d}\n"));
        assert!(!yaml_too_deep("a: [1, 2\nb: }"));
    }
}
