//! Which `$` of a Markdown text open and close an inline formula, free of GPUI. markdown-rs pairs
//! any two of them, so that `5$ and 6$` would hold a formula. Pandoc's rule is kept instead: the
//! opening one is followed by no space, the closing one follows no space and is followed by no
//! digit. A `$` that opens nothing is escaped and the text parsed again, so that what follows it
//! is read as if it were any other character: its marks, its links, a formula further on.

use std::collections::BTreeSet;
use std::ops::Range;

use markdown::ParseOptions;
use markdown::mdast::{Node, Text};

use crate::nesting::let_go;

/// How many times a text is parsed again at most. Prices alone take two or three times, whatever
/// their number; only a paragraph made for it takes more.
const MOST_PARSES: usize = 8;

/// Parses `source`, the offsets of its nodes those in `source`; their columns may be further.
pub fn parse(source: &str, options: &ParseOptions) -> Node {
    let mut escapes = BTreeSet::new();
    for _ in 0..MOST_PARSES {
        let escaped = Escaped::new(source, &escapes);
        let mut root = to_mdast(&escaped.text, options);
        if !settle(&root, source, &escaped, &mut escapes) {
            escaped.put_back(&mut root);
            return root;
        }
        let_go(root);
    }
    let mut root = to_mdast(source, options);
    refused_as_text(&mut root, source);
    root
}

fn to_mdast(text: &str, options: &ParseOptions) -> Node {
    markdown::to_mdast(text, options).expect("Markdown without MDX is read")
}

/// A text with some of its `$` escaped.
struct Escaped {
    text: String,
    /// Where each backslash added is in `text`, in order.
    added: Vec<usize>,
}

impl Escaped {
    /// `source` with a backslash before each `$` at `escapes`.
    fn new(source: &str, escapes: &BTreeSet<usize>) -> Self {
        let mut text = String::with_capacity(source.len() + escapes.len());
        let mut added = Vec::with_capacity(escapes.len());
        let mut from = 0;
        for &at in escapes {
            text.push_str(&source[from..at]);
            added.push(text.len());
            text.push('\\');
            from = at;
        }
        text.push_str(&source[from..]);
        Self { text, added }
    }

    /// Where the offset `at` of `text` is in the source.
    fn in_source(&self, at: usize) -> usize {
        at - self.added.partition_point(|&added| added < at)
    }

    /// Gives the nodes under `root` their offsets in the source.
    fn put_back(&self, root: &mut Node) {
        if self.added.is_empty() {
            return;
        }
        let mut left = vec![root];
        while let Some(node) = left.pop() {
            if let Some(position) = node.position_mut() {
                position.start.offset = self.in_source(position.start.offset);
                position.end.offset = self.in_source(position.end.offset);
            }
            left.extend(node.children_mut().into_iter().flatten());
        }
    }
}

/// Changes `escapes` for what `root`, `escaped` parsed, shows of them: the `$` that opens each
/// formula refused is added, and one that is no text (inside code or a formula, where its
/// backslash would show) taken out. Whether anything changed.
fn settle(root: &Node, source: &str, escaped: &Escaped, escapes: &mut BTreeSet<usize>) -> bool {
    let mut refused = Vec::new();
    // Where an escape may stay: in a text, or in a formula refused, until that is read again.
    let mut free = Vec::new();
    let mut left = vec![root];
    while let Some(node) = left.pop() {
        if let Some(range) = range(node) {
            match node {
                Node::Text(_) => free.push(range),
                Node::InlineMath(_) => {
                    let written = escaped.in_source(range.start)..escaped.in_source(range.end);
                    if !is_formula(source, &written) {
                        refused.push(written.start);
                        free.push(range);
                    }
                }
                _ => {}
            }
        }
        left.extend(node.children().into_iter().flatten());
    }
    free.sort_unstable_by_key(|range| range.start);
    let mut changed = false;
    for &added in &escaped.added {
        let dollar = added + 1;
        let before = free.partition_point(|range| range.start <= dollar);
        if before == 0 || !free[before - 1].contains(&dollar) {
            escapes.remove(&escaped.in_source(dollar));
            changed = true;
        }
    }
    for at in refused {
        changed |= escapes.insert(at);
    }
    changed
}

/// Puts its source in the place of each formula refused under `root`.
fn refused_as_text(root: &mut Node, source: &str) {
    let mut left = vec![root];
    while let Some(node) = left.pop() {
        if let Node::InlineMath(math) = &*node
            && let Some(range) = range(node)
            && !is_formula(source, &range)
        {
            *node = Node::Text(Text {
                value: source[range].to_string(),
                position: math.position.clone(),
            });
        }
        left.extend(node.children_mut().into_iter().flatten());
    }
}

fn range(node: &Node) -> Option<Range<usize>> {
    node.position().map(|p| p.start.offset..p.end.offset)
}

/// Whether what markdown-rs takes for an inline formula, at `range` of `source`, is one: between
/// single `$`, by Pandoc's rule; between more of them, always.
fn is_formula(source: &str, range: &Range<usize>) -> bool {
    let written = &source[range.clone()];
    if written.starts_with("$$") {
        return true;
    }
    let inside = written.trim_matches('$');
    let digit = source[range.end..].starts_with(|c: char| c.is_ascii_digit());
    !inside.starts_with(char::is_whitespace) && !inside.ends_with(char::is_whitespace) && !digit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &str) -> Node {
        let mut options = ParseOptions::gfm();
        options.constructs.math_flow = true;
        options.constructs.math_text = true;
        parse(source, &options)
    }

    /// What `source` shows, in order: its text as it is, `<...>` a formula, `{...}` code, `*...*`
    /// an emphasis, `(...)` a link's address before its text.
    fn shown(source: &str) -> String {
        fn say(node: &Node, out: &mut String) {
            match node {
                Node::Text(text) => out.push_str(&text.value),
                Node::InlineMath(math) => out.push_str(&format!("<{}>", math.value)),
                Node::Math(math) => out.push_str(&format!("<<{}>>", math.value)),
                Node::InlineCode(code) => out.push_str(&format!("{{{}}}", code.value)),
                Node::Link(link) => out.push_str(&format!("({})", link.url)),
                _ => {}
            }
            let mark = if matches!(node, Node::Emphasis(_)) {
                "*"
            } else {
                ""
            };
            out.push_str(mark);
            for child in node.children().into_iter().flatten() {
                say(child, out);
            }
            out.push_str(mark);
        }
        let mut out = String::new();
        say(&read(source), &mut out);
        out
    }

    #[test]
    fn a_dollar_after_an_amount_opens_no_formula() {
        assert_eq!(shown("5$ and 6$"), "5$ and 6$");
        assert_eq!(shown("5\u{a0}$ and 6\u{a0}$"), "5\u{a0}$ and 6\u{a0}$");
    }

    #[test]
    fn a_dollar_before_an_amount_closes_no_formula() {
        assert_eq!(shown("costs $5 and $6"), "costs $5 and $6");
        assert_eq!(shown("from $5-$6"), "from $5-$6");
        let many = "$5 ".repeat(301) + "$6";
        assert_eq!(shown(&many), many);
    }

    #[test]
    fn a_formula_without_spaces_inside_its_dollars_is_one() {
        assert_eq!(shown("$x$"), "<x>");
        assert_eq!(shown("$a+b$"), "<a+b>");
        assert_eq!(shown("$a = 1$, then"), "<a = 1>, then");
    }

    #[test]
    fn spaces_inside_the_dollars_make_a_text() {
        assert_eq!(shown("$ x $"), "$ x $");
        assert_eq!(shown("$ x$"), "$ x$");
        assert_eq!(shown("$x $"), "$x $");
    }

    #[test]
    fn double_dollars_are_unchanged() {
        assert_eq!(shown("$$x$$"), "<x>");
        assert_eq!(shown("in $$ x $$5"), "in <x>5");
        assert_eq!(shown("$$\nx\n$$"), "<<x>>");
    }

    #[test]
    fn a_formula_after_an_amount_is_still_one() {
        assert_eq!(shown("$5 and $x$ or $y$"), "$5 and <x> or <y>");
        assert_eq!(
            shown("$5 a $x$ b $6 c $y$ d $7 e $z$"),
            "$5 a <x> b $6 c <y> d $7 e <z>"
        );
    }

    #[test]
    fn what_stands_between_two_amounts_is_read() {
        assert_eq!(shown("$5 or *about* $6"), "$5 or *about* $6");
        assert_eq!(shown("[$5](a.md), [$6](b.md)"), "(a.md)$5, (b.md)$6");
        // The second one is code once the first opens nothing: no backslash shows in it.
        assert_eq!(shown("$5 `a $ $5 $`"), "$5 {a $ $5 $}");
    }

    #[test]
    fn a_dollar_escaped_or_in_code_is_left_as_it_is() {
        assert_eq!(shown("\\$5 and \\$x\\$"), "$5 and $x$");
        assert_eq!(shown("`$5 and $6`"), "{$5 and $6}");
    }

    #[test]
    fn offsets_are_those_of_the_source() {
        let source = "5$ and 6$\n\n$5 to $6, *so*\n\n$x$\n";
        let root = read(source);
        let blocks: Vec<&str> = root
            .children()
            .into_iter()
            .flatten()
            .map(|node| &source[range(node).unwrap()])
            .collect();
        assert_eq!(blocks, ["5$ and 6$", "$5 to $6, *so*", "$x$"]);
    }

    #[test]
    fn a_formula_refused_past_the_last_parse_is_its_source() {
        let source = "$5 and $6, $x$";
        let mut options = ParseOptions::gfm();
        options.constructs.math_text = true;
        let mut root = to_mdast(source, &options);
        refused_as_text(&mut root, source);
        let paragraph = &root.children().unwrap()[0];
        let Some(Node::Text(text)) = paragraph.children().unwrap().first() else {
            panic!("not a text")
        };
        assert_eq!(text.value, "$5 and $");
    }
}
