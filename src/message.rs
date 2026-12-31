//! The text of a comment's message read as light Markdown, free of GPUI's elements. Bold, italic,
//! code, lists and links are drawn; anything else is shown as it is written, its marks too, and
//! nothing a message names is looked at nor loaded.
//!
//! The whole of Markdown is parsed all the same: it is how what is not drawn is known, a table or
//! a heading whose own marks must stay. What is drawn is then taken out of the source, and all
//! that is left between is the source itself, so that nothing typed can be lost.

use std::collections::HashSet;
use std::ops::Range;

use markdown::ParseOptions;
use markdown::mdast::{Link, Node};

use crate::document::{self, Block, Inline, Item, Marks};
use crate::nesting::{self, Tree};
use crate::wikilink::{self, Piece};

/// How many characters of a message a list's row is given.
const ROW: usize = 200;

/// `text` as the blocks it is drawn as: paragraphs, lists and code only. Their words have no place
/// in a page's source: they are no part of it to select.
pub fn read(text: &str) -> Vec<Block> {
    let source = text.replace("\r\n", "\n").replace('\r', "\n");
    let tree = Tree::read(&source, &options(), nesting::MOST);
    let reader = Reader {
        source: &source,
        deep: &tree.plain,
    };
    reader.blocks(&tree.root)
}

/// The words of `text` on one line, without the marks of what is drawn, for a list's row.
pub fn first_line(text: &str) -> String {
    let blocks: Vec<String> = read(text).iter().map(document::plain).collect();
    let words: Vec<&str> = blocks
        .iter()
        .flat_map(|block| block.split_whitespace())
        .collect();
    words.join(" ").chars().take(ROW).collect()
}

fn options() -> ParseOptions {
    let mut options = ParseOptions::gfm();
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    options.constructs.frontmatter = true;
    // Its box would be taken out of the item's text.
    options.constructs.gfm_task_list_item = false;
    // Only a fence makes code: a text pasted with an indent is a text.
    options.constructs.code_indented = false;
    // Every line's end is a break already.
    options.constructs.hard_break_trailing = false;
    options
}

/// Where `node` is written.
fn place(node: &Node) -> Range<usize> {
    node.position()
        .map_or(0..0, |p| p.start.offset..p.end.offset)
}

fn children(node: &Node) -> &[Node] {
    node.children().map(Vec::as_slice).unwrap_or_default()
}

/// What is written at `range` of `source`, its lines but the first without what holds them: at
/// most `indent` spaces.
fn written(source: &str, range: Range<usize>, indent: usize) -> String {
    let mut lines = source.get(range).unwrap_or_default().split('\n');
    let mut out = lines.next().unwrap_or_default().to_string();
    for line in lines {
        let kept = out.trim_end_matches([' ', '\t']).len();
        out.truncate(kept);
        out.push('\n');
        let held = line
            .bytes()
            .take(indent)
            .take_while(|byte| matches!(*byte, b' ' | b'\t'))
            .count();
        out.push_str(&line[held..]);
    }
    out
}

/// `text` into `out`, each line's end a break as a page's are: a text of its own.
fn push(out: &mut Vec<Inline>, text: &str, marks: &Marks) {
    for (ix, line) in text.split('\n').enumerate() {
        if ix > 0 {
            out.push(Inline::Text("\n".into(), marks.clone()));
        }
        if !line.is_empty() {
            out.push(Inline::Text(line.into(), marks.clone()));
        }
    }
}

struct Reader<'a> {
    source: &'a str,
    /// Where each block nested too deep starts: its node is its source.
    deep: &'a HashSet<usize>,
}

impl Reader<'_> {
    fn blocks(&self, node: &Node) -> Vec<Block> {
        children(node).iter().map(|node| self.block(node)).collect()
    }

    /// Where `node` is written, without the spaces around it, and how far in its line it starts.
    fn place(&self, node: &Node) -> (Range<usize>, usize) {
        let range = place(node);
        let text = self.source.get(range.clone()).unwrap_or_default();
        let start = range.start + text.len() - text.trim_start().len();
        let before = self.source.get(..start).unwrap_or_default();
        let line = before.rfind('\n').map_or(0, |ix| ix + 1);
        (start..start + text.trim().len(), before.len() - line)
    }

    fn block(&self, node: &Node) -> Block {
        let (range, indent) = self.place(node);
        match node {
            Node::Paragraph(paragraph) => {
                let text = self.source.get(range.clone()).unwrap_or_default();
                let wikis = wikilink::placed_pieces(text)
                    .into_iter()
                    .filter(|(_, piece)| matches!(piece, Piece::Wiki(_)))
                    .map(|(at, _)| range.start + at.start..range.start + at.end)
                    .collect();
                let mut words = Words {
                    source: self.source,
                    indent,
                    wikis,
                    out: Vec::new(),
                };
                words.read(&paragraph.children, range, &Marks::default());
                Block::Paragraph(words.out)
            }
            Node::Code(code) if !self.deep.contains(&place(node).start) => {
                let (lang, text) = match code.meta {
                    None => (code.lang.clone(), code.value.clone()),
                    // What follows the language is drawn nowhere: the fences are shown with it.
                    Some(_) => (None, written(self.source, range, indent)),
                };
                Block::Code {
                    lang,
                    text,
                    at: 0..0,
                }
            }
            Node::List(list) => Block::List {
                ordered: list.ordered,
                start: list.start.unwrap_or(1),
                items: list
                    .children
                    .iter()
                    .map(|item| Item {
                        checked: None,
                        // Never ticked, wherever it is.
                        at: 0,
                        blocks: self.blocks(item),
                    })
                    .collect(),
            },
            _ => {
                let mut out = Vec::new();
                let text = written(self.source, range, indent);
                push(&mut out, &text, &Marks::default());
                Block::Paragraph(out)
            }
        }
    }
}

/// The text of a paragraph being read.
struct Words<'a> {
    source: &'a str,
    indent: usize,
    /// Where its wikilinks and embeds are written, in order: the parser knows nothing of them.
    wikis: Vec<Range<usize>>,
    out: Vec<Inline>,
}

impl Words<'_> {
    /// What `range` of the source shows, `nodes` being what the parser found there: those drawn,
    /// and the source between them.
    fn read(&mut self, nodes: &[Node], range: Range<usize>, marks: &Marks) {
        let mut at = range.start;
        for node in nodes {
            let placed = place(node);
            if placed.is_empty() || placed.start < at || self.in_wiki(placed.start) {
                continue;
            }
            let mut own = marks.clone();
            let inner = match node {
                // Its `\` is left out, and the line's end that follows is a break.
                Node::Break(_) => {
                    self.push(at..placed.start, marks);
                    at = placed.start + 1;
                    continue;
                }
                Node::Strong(_) => {
                    own.strong = true;
                    placed.start + 2..placed.end - 2
                }
                Node::Emphasis(_) => {
                    own.emphasis = true;
                    placed.start + 1..placed.end - 1
                }
                Node::InlineCode(_) => {
                    own.code = true;
                    placed.clone()
                }
                Node::Link(link) => {
                    let Some(inner) = self.link_text(link, placed.start) else {
                        continue;
                    };
                    own.link = Some(link.url.as_str().into());
                    inner
                }
                _ => continue,
            };
            self.push(at..placed.start, marks);
            match node {
                Node::InlineCode(code) => push(&mut self.out, &code.value, &own),
                _ => self.read(children(node), inner, &own),
            }
            at = placed.end;
        }
        self.push(at..range.end, marks);
    }

    fn push(&mut self, range: Range<usize>, marks: &Marks) {
        push(
            &mut self.out,
            &written(self.source, range, self.indent),
            marks,
        );
    }

    /// Whether what starts at `at` is in a wikilink, which is shown as it is written.
    fn in_wiki(&self, at: usize) -> bool {
        let ix = self.wikis.partition_point(|wiki| wiki.end <= at);
        self.wikis.get(ix).is_some_and(|wiki| wiki.start <= at)
    }

    /// Where the text of `link`, written from `start`, is. None for one that would not show all
    /// that is typed, its title or an address without a text, or that leads nowhere.
    fn link_text(&self, link: &Link, start: usize) -> Option<Range<usize>> {
        let (first, last) = (link.children.first()?, link.children.last()?);
        if link.title.is_some() || link.url.is_empty() {
            return None;
        }
        // The first child of `[\*a](b)` starts after the `\`.
        let bracket = self.source.as_bytes().get(start) == Some(&b'[');
        let from = if bracket {
            start + 1
        } else {
            place(first).start
        };
        Some(from..place(last).end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blocks of `text` as a string: `p(...)` a paragraph, `code[lang](...)`, `ul[...; ...]`
    /// and `ol3[...; ...]` lists; in a paragraph `b{...}` bold, `i{...}` italic, `c{...}` code,
    /// `a(address){...}` a link, and `⏎` a line break.
    fn shown(text: &str) -> String {
        say(&read(text), " | ")
    }

    fn say(blocks: &[Block], between: &str) -> String {
        let said: Vec<String> = blocks.iter().map(say_block).collect();
        said.join(between)
    }

    fn say_block(block: &Block) -> String {
        match block {
            Block::Paragraph(inlines) => {
                format!("p({})", inlines.iter().map(say_inline).collect::<String>())
            }
            Block::Code { lang, text, .. } => {
                let lang = lang.as_deref().unwrap_or_default();
                format!("code[{lang}]({})", text.replace('\n', "⏎"))
            }
            Block::List {
                ordered,
                start,
                items,
            } => {
                assert!(items.iter().all(|item| item.checked.is_none()));
                let kind = match ordered {
                    true => format!("ol{start}"),
                    false => "ul".to_string(),
                };
                let items: Vec<String> = items.iter().map(|item| say(&item.blocks, " ")).collect();
                format!("{kind}[{}]", items.join("; "))
            }
            _ => panic!("a message is made of paragraphs, code and lists"),
        }
    }

    fn say_inline(inline: &Inline) -> String {
        let Inline::Text(text, marks) = inline else {
            panic!("a message holds text only");
        };
        assert!(!marks.broken && marks.wiki.is_none() && !marks.strike);
        let mut kind = String::new();
        for (on, name) in [
            (marks.strong, "b"),
            (marks.emphasis, "i"),
            (marks.code, "c"),
        ] {
            if on {
                kind.push_str(name);
            }
        }
        if let Some(link) = &marks.link {
            kind.push_str(&format!("a({link})"));
        }
        // A line's end is a text of its own, or it would be drawn as a space.
        assert!(text == "\n" || !text.contains('\n'));
        let text = text.replace('\n', "⏎");
        match kind.is_empty() {
            true => text,
            false => format!("{kind}{{{text}}}"),
        }
    }

    #[test]
    fn bold_italic_and_code_are_drawn() {
        assert_eq!(
            shown("a **b** *c* _d_ `e *f*`"),
            "p(a b{b} i{c} i{d} c{e *f*})"
        );
        assert_eq!(shown("***a***"), "p(bi{a})");
        assert_eq!(shown("**a `b` *c***"), "p(b{a }bc{b}b{ }bi{c})");
        assert_eq!(shown("5 * 3 * 2 and a_b_c"), "p(5 * 3 * 2 and a_b_c)");
    }

    #[test]
    fn a_fence_is_code_even_of_a_diagram() {
        assert_eq!(
            shown("see\n```rust\nlet a = 1;\n  a\n```"),
            "p(see) | code[rust](let a = 1;⏎  a)"
        );
        assert_eq!(shown("~~~\n**a**\n~~~"), "code[](**a**)");
        assert_eq!(
            shown("```mermaid\ngraph TD\n```"),
            "code[mermaid](graph TD)"
        );
        // Nothing drawn would show the title: the whole fence does.
        assert_eq!(
            shown("```rust title\nlet a;\n```"),
            "code[](```rust title⏎let a;⏎```)"
        );
    }

    #[test]
    fn lists_are_drawn_with_their_start_and_their_nesting() {
        assert_eq!(
            shown("- a\n- **b**\n  1. c\n"),
            "ul[p(a); p(b{b}) ol1[p(c)]]"
        );
        assert_eq!(shown("3. a\n4. b"), "ol3[p(a); p(b)]");
        assert_eq!(
            shown("- a\n\n  ```\n  b\n  ```\n- > c\n  > d"),
            "ul[p(a) code[](b); p(> c⏎> d)]"
        );
    }

    #[test]
    fn links_keep_their_address() {
        assert_eq!(
            shown("[the *site*](https://example.org/a) and [b](notes/b.md)"),
            "p(a(https://example.org/a){the }ia(https://example.org/a){site} and a(notes/b.md){b})"
        );
        assert_eq!(
            shown("<https://example.org> or https://example.org/b"),
            "p(a(https://example.org){https://example.org} or \
             a(https://example.org/b){https://example.org/b})"
        );
    }

    #[test]
    fn what_is_not_drawn_is_shown_as_it_is_written() {
        for text in [
            "![a *b*](c.png)",
            "a ![](c.png) b",
            "<img src=\"a.png\">",
            "a <b>x</b><br>",
            "<div>\n  **a**\n</div>",
            "| **a** | b |\n| --- | --- |\n| c | d |",
            "# Title",
            "## Title **bold**",
            "Title **bold**\n===",
            "> quote",
            "> quote **bold**\n> more",
            "![[note]]",
            "a [[note|*text*]] b",
            "[[note#Title]]",
            "$x$",
            "$a*b*c$",
            "$$\na*b*c\n$$",
            "---",
            "---\ntitle: **a**\n---",
            "~~a **b**~~",
            "[a](b \"title\")",
            "[](b)",
            "[a]()",
            "\\*a\\*",
            "a &amp; b",
        ] {
            assert_eq!(shown(text), format!("p({})", text.replace('\n', "⏎")));
        }
    }

    #[test]
    fn what_is_drawn_is_drawn_beside_what_is_not() {
        assert_eq!(
            shown("**a** ![b](c.png) `d` $x$"),
            "p(b{a} ![b](c.png) c{d} $x$)"
        );
        assert_eq!(shown("# a\n**b**"), "p(# a) | p(b{b})");
        assert_eq!(shown("- [x] a\n- [ ] b"), "ul[p([x] a); p([ ] b)]");
        assert_eq!(shown("a[^1]\n\n[^1]: **b**"), "p(a[^1]) | p([^1]: **b**)");
        assert_eq!(
            shown("[*a*][b]\n\n[b]: notes/b.md"),
            "p([*a*][b]) | p([b]: notes/b.md)"
        );
    }

    #[test]
    fn every_line_break_typed_is_kept() {
        assert_eq!(shown("a\nb  \nc\\\nd\r\ne\n\nf"), "p(a⏎b⏎c⏎d⏎e) | p(f)");
        assert_eq!(shown("**a\nb** c"), "p(b{a}b{⏎}b{b} c)");
        assert_eq!(shown("- a\n  b"), "ul[p(a⏎b)]");
        assert_eq!(shown("    a\n      b"), "p(a⏎  b)");
    }

    #[test]
    fn a_text_nested_very_deep_is_read() {
        for text in [
            "- ".repeat(5000) + "deep",
            "> ".repeat(5000) + "deep",
            "- ".repeat(60) + "deep",
            "*a **b ".repeat(300) + "deep" + &"** b* a".repeat(300),
        ] {
            assert!(shown(&text).contains("deep"));
        }
    }

    #[test]
    fn accents_and_emoji_are_read() {
        assert_eq!(
            shown("été **naïve** 👩‍💻 `ça` [où](é.md)\n👍"),
            "p(été b{naïve} 👩‍💻 c{ça} a(é.md){où}⏎👍)"
        );
    }

    #[test]
    fn an_empty_text_has_no_block() {
        assert_eq!(shown(""), "");
        assert_eq!(shown(" \n\n"), "");
        assert_eq!(first_line(""), "");
    }

    #[test]
    fn no_word_typed_is_lost() {
        for text in [
            "# one\ntwo **three** [four](five \"six\") ![seven](eight)\n\n> nine\nten",
            "| one | two |\n| - | - |\n| three | `four` |\n\nfive[^six]\n\n[^six]: seven\n    eight",
            "- one\n\n  two\n  - ~~three~~ <b>four</b>\n\n    <!-- five -->\n- [six]\n\n[six]: seven 'eight'",
            "```one two\nthree\n```\nfour\n~~~five\nsix",
            "$one$ and $two and 5$ [[three#four|five]] ***six** seven*\\\neight&copy;",
            "+++\none = 'two'\n+++\n\nthree\n---\n*four [five*](six) <https://seven.example>",
            "[one [two](three) four](five) ![[six]] **seven ![eight](nine)** \\[ten]",
        ] {
            let shown = shown(text);
            for word in text.split(|c: char| !c.is_alphanumeric()) {
                assert!(shown.contains(word), "{word:?} of {text:?} in {shown:?}");
            }
        }
    }

    #[test]
    fn a_row_has_the_words_on_one_line() {
        assert_eq!(
            first_line("**a** and [b](https://example.org)\nc\n\n- d\n- `e`\n\n# f"),
            "a and b c d e # f"
        );
        assert_eq!(first_line(&"é".repeat(300)), "é".repeat(200));
    }
}
