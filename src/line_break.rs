//! The line break typed with Enter in a paragraph, free of GPUI. Markdown reads a line break as a
//! space unless the line ends with a mark: a `\`, or two spaces. The `\` is the one written: dprint,
//! which formats on `Ctrl-s`, leaves it and turns the two spaces into it, and no program strips it
//! as it does the spaces at the end of a line.
//!
//! The mark is only there while Markdown reads it as one. At the end of a paragraph, or above a
//! list, a heading or a table, it would be read as a `\`: the line break typed there waits for its
//! mark until a text goes on under it, and a mark that is no more read as one is taken out. What
//! tells is the parser, on the text as it would be written. A line break that was neither typed nor
//! marked is never touched.

use std::ops::Range;

use markdown::mdast::Node;

use crate::document;

/// The marks tried, the first one read as such written. A bare address takes all that touches it,
/// the `\` too: the second keeps them apart, as dprint does.
const MARKS: &[&str] = &["\\", " \\"];

/// A text once edited.
#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    pub text: String,
    pub caret: usize,
    /// Where the line breaks typed around the caret that wait for their mark are.
    pub kept: Vec<usize>,
}

impl Edited {
    /// `text` with `typed` in place of `range`, and nothing else.
    pub fn plain(text: &str, range: &Range<usize>, typed: &str) -> Self {
        let mut text = text.to_string();
        text.replace_range(range.clone(), typed);
        Self {
            text,
            caret: range.start + typed.len(),
            kept: Vec::new(),
        }
    }
}

/// Where each `\` that marks a line break of `text` is.
pub fn marks(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    if !text.contains("\\\n") {
        return found;
    }
    let tree = document::tree(text);
    let mut left = vec![&tree.root];
    while let Some(node) = left.pop() {
        if let Node::Break(_) = node {
            let start = node.position().map(|position| position.start.offset);
            let marked = |at: &usize| text[*at..].starts_with("\\\n");
            found.extend(start.filter(marked));
        }
        if let Some(children) = node.children() {
            left.extend(children);
        }
    }
    found.sort_unstable();
    found
}

/// `text` with `typed` in place of `range`, `kept` its line breaks that wait for their mark: each
/// mark put or taken out as the text around it now asks.
pub fn typed(text: &str, kept: &[usize], range: &Range<usize>, typed: &str) -> Edited {
    let breaks = moved(&breaks(text, kept), range, typed.len());
    let edited = Edited::plain(text, range, typed);
    settled(edited.text, edited.caret, breaks)
}

/// `text` once Enter is pressed over `selected`: a line break kept, or a new paragraph on the empty
/// line one just made; none out of a paragraph of the text or of a quote, where it is as typed.
pub fn entered(text: &str, kept: &[usize], selected: &Range<usize>) -> Option<Edited> {
    let mut found = moved(&breaks(text, kept), selected, 0);
    let mut out = Edited::plain(text, selected, "").text;
    let line = line_start(&out, selected.start)..line_end(&out, selected.start);
    let inside = line.start + quoted(&out[line.clone()]);
    // The caret goes past the `>` of its line, and before its mark.
    let mut at = selected.start.max(inside);
    if found.contains(&(at, true)) {
        at -= 1;
    }
    // Nor does it part the two bytes of a line break of Windows.
    if out[..at].ends_with('\r') && out[at..].starts_with('\n') {
        at -= 1;
    }
    let marked = found.contains(&(line.end, true));
    let end = line.end - usize::from(marked);
    let tree = document::tree(&out);
    let above = line.start.checked_sub(1);
    let typed_above = found.iter().find(|(at, _)| Some(*at) == above).copied();
    if let Some((above, above_marked)) = typed_above
        && out[inside..end].trim().is_empty()
    {
        let from = above - usize::from(above_marked);
        paragraph(&tree.root, &out, from)?;
        // The line under, when there is one, starts the new paragraph.
        let to = match marked {
            true => after_quote(&out, line.end + 1),
            false => line.end,
        };
        let quote = &out[line.start..inside];
        let new = format!("\n{}\n{quote}", quote.trim_end());
        let mut found = moved(&found, &(from..to), new.len());
        found.push((from, false));
        out.replace_range(from..to, &new);
        return Some(settled(out, from + new.len(), found));
    }
    if let Some(from) = quote_end(&tree.root, &out, &line) {
        let new = "\n\n";
        let mut found = moved(&found, &(from..line.end), new.len());
        found.push((from, false));
        out.replace_range(from..line.end, new);
        return Some(settled(out, from + new.len(), found));
    }
    let held = paragraph(&tree.root, &out, at)?;
    // An empty line made between two others is seen as one: it is read so with a mark of its own.
    let blank = |range: Range<usize>| out[range].trim_matches([' ', '\t']).is_empty();
    if !marked && line.end < held.end && blank(at..line.end) {
        found.push((line.end, false));
    }
    if line.start > held.start && blank(inside..at) && typed_above.is_none() {
        found.push((line.start - 1, false));
    }
    let quote = &out[line_start(&out, held.start)..held.start];
    let quote = if quote.contains('>') { quote } else { "" };
    let new = format!("\n{quote}");
    let mut found = moved(&found, &(at..at), new.len());
    found.push((at, false));
    out.insert_str(at, &new);
    Some(settled(out, at + new.len(), found))
}

/// Where the last paragraph of a quote ends, when `line` is the quote's last one, empty, under
/// another empty one: Enter there goes out of the quote, and takes these lines out.
fn quote_end(root: &Node, text: &str, line: &Range<usize>) -> Option<usize> {
    let empty = |line: &str| quoted(line) > 0 && line[quoted(line)..].trim().is_empty();
    let under = text.get(line.end + 1..).unwrap_or_default();
    let under = under.split('\n').next().unwrap_or_default();
    if !empty(&text[line.clone()]) || !under.trim().is_empty() {
        return None;
    }
    let last = line.start.checked_sub(1)?;
    let mut end = last;
    while empty(&text[line_start(text, end)..end]) {
        end = line_start(text, end).checked_sub(1)?;
    }
    paragraph(root, text, end)?;
    (end < last).then_some(end)
}

/// What Backspace at the start of a line (`back`), or Delete at the end of one, takes out when a
/// line break kept is there: its mark, and the `>` the line under starts with.
pub fn joining(text: &str, kept: &[usize], at: usize, back: bool) -> Option<Range<usize>> {
    let newline = match back {
        true => line_start(text, at).checked_sub(1)?,
        false => line_end(text, at),
    };
    let found = breaks(text, kept);
    let (_, marked) = found.into_iter().find(|(found, _)| *found == newline)?;
    let from = newline - usize::from(marked);
    let to = after_quote(text, newline + 1);
    let there = if back { at <= to } else { at >= from };
    there.then_some(from..to)
}

/// Where what is typed at `at` goes: at the end of a line, before the mark of its line break.
pub fn before_mark(text: &str, at: usize) -> usize {
    at.checked_sub(1)
        .filter(|mark| marks(text).contains(mark))
        .unwrap_or(at)
}

/// Where the line breaks `kept` are once `range` is replaced by `len` bytes.
pub fn shifted(kept: &[usize], range: &Range<usize>, len: usize) -> Vec<usize> {
    let kept: Vec<_> = kept.iter().map(|&at| (at, false)).collect();
    let kept = moved(&kept, range, len);
    kept.into_iter().map(|(at, _)| at).collect()
}

/// The line breaks of `text` to keep, those marked and those of `kept`: where each is, and whether
/// it is marked.
fn breaks(text: &str, kept: &[usize]) -> Vec<(usize, bool)> {
    let marked = marks(text).into_iter().map(|mark| (mark + 1, true));
    let mut found: Vec<(usize, bool)> = marked.collect();
    for &at in kept {
        let there = text.as_bytes().get(at) == Some(&b'\n');
        if there && !found.contains(&(at, true)) {
            found.push((at, false));
        }
    }
    found
}

/// Where the `breaks` are once `range` is replaced by `len` bytes, those it takes out, or parts from
/// their mark, left out.
fn moved(breaks: &[(usize, bool)], range: &Range<usize>, len: usize) -> Vec<(usize, bool)> {
    let still = |&(at, marked): &(usize, bool)| {
        if at < range.start {
            Some((at, marked))
        } else if at - usize::from(marked) >= range.end {
            Some((at - range.len() + len, marked))
        } else {
            None
        }
    };
    breaks.iter().filter_map(still).collect()
}

/// `text` with the mark of each of its `breaks` there if it is read as one, else not.
fn settled(mut text: String, mut caret: usize, mut breaks: Vec<(usize, bool)>) -> Edited {
    let mut kept: Vec<usize> = Vec::new();
    breaks.sort_unstable();
    let mut found = match breaks.is_empty() {
        true => Vec::new(),
        false => marks(&text),
    };
    // From the last one: a line that holds nothing but its mark is blank without it, which the one
    // above depends on.
    for (at, marked) in breaks.into_iter().rev() {
        if is_read(&text, &found, at) {
            continue;
        }
        let bare = at - usize::from(marked);
        text.replace_range(bare..at, "");
        let under = &text[bare + 1..line_end(&text, bare + 1)];
        let tried: &[&str] = match under[quoted(under)..].trim().is_empty() {
            true => &[],
            false => MARKS,
        };
        let mark = tried.iter().copied().find(|mark| {
            text.insert_str(bare, mark);
            let read = is_read(&text, &marks(&text), bare + mark.len());
            if !read {
                text.replace_range(bare..bare + mark.len(), "");
            }
            read
        });
        let now = bare + mark.map_or(0, str::len);
        let shifted = |offset: usize| match offset > at {
            true => offset - at + now,
            false => offset.min(bare),
        };
        caret = shifted(caret);
        for kept in &mut kept {
            *kept = shifted(*kept);
        }
        if mark.is_none() {
            kept.push(now);
        }
        found = marks(&text);
    }
    // Only those the caret's line touches, blank lines aside, wait on: one away from it is left as
    // a file's own.
    let line = line_start(&text, caret);
    let end = line_end(&text, caret);
    let blank = |c: char| c == '>' || c.is_whitespace();
    kept.retain(|&at| match at < line {
        true => text[at..line].chars().all(blank),
        false => at == end,
    });
    Edited { text, caret, kept }
}

/// Whether the line break at `at` has its mark, one of `marks`, read as such, and takes nothing from
/// what it parts: an alert's `[!NOTE]` is alone on its line, and so is the head of a table.
fn is_read(text: &str, marks: &[usize], at: usize) -> bool {
    let Some(mark) = at.checked_sub(1).filter(|mark| marks.contains(mark)) else {
        return false;
    };
    let above = &text[line_start(text, mark)..mark];
    let above = above[quoted(above)..].trim();
    let under = &text[at + 1..line_end(text, at + 1)];
    let under = under[quoted(under)..].trim();
    let alert = above.starts_with("[!") && above.ends_with(']');
    let table = under.contains('-')
        && under.contains(['|', ':'])
        && under.chars().all(|c| "|:- \t".contains(c));
    !alert && !table
}

/// Where the paragraph `at` is in lies, one of the text or of a quote: not a list's item nor a
/// footnote's, whose lines are theirs to indent.
fn paragraph(root: &Node, text: &str, at: usize) -> Option<Range<usize>> {
    fn held(node: &Node, at: usize) -> Option<Range<usize>> {
        node.children()?.iter().find_map(|child| match child {
            Node::Paragraph(_) => child
                .position()
                .map(|position| position.start.offset..position.end.offset)
                .filter(|range| (range.start..=range.end).contains(&at)),
            Node::Blockquote(_) => held(child, at),
            _ => None,
        })
    }
    // The spaces a line ends with are not the paragraph's.
    let line = &text[line_start(text, at)..at];
    let written = line.trim_end_matches([' ', '\t']);
    match written.len() > quoted(line) {
        true => held(root, at - (line.len() - written.len())),
        false => held(root, at),
    }
}

/// How long the `>` that start `line`, a quote's, are, each with the space after it.
fn quoted(line: &str) -> usize {
    let mut at = 0;
    while let Some(rest) = line[at..].trim_start_matches(' ').strip_prefix('>') {
        at = line.len() - rest.strip_prefix(' ').unwrap_or(rest).len();
    }
    at
}

/// Where the line starting at `start` is, past the `>` of its quote.
fn after_quote(text: &str, start: usize) -> usize {
    start + quoted(&text[start..line_end(text, start)])
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |ix| ix + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |ix| at + ix)
}

#[cfg(test)]
mod tests {
    use super::{joining, marks, quoted, shifted};

    #[test]
    fn only_a_mark_markdown_reads_as_one_is_found() {
        assert_eq!(marks("one\\\ntwo\\\nthree"), [3, 8]);
        assert_eq!(marks("> one\\\n> two"), [5]);
        // A line that holds nothing else.
        assert_eq!(marks("\\\none"), [0]);
        assert_eq!(marks("one\\\n\\\ntwo"), [3, 5]);
        for text in [
            "one\ntwo",
            "one  \ntwo",
            "one\\",
            "one\\\n",
            "one\\\n\ntwo",
            "one\\\n- two",
            "one\\\\\ntwo",
            "`one\\\ntwo`",
            "```\none\\\ntwo\n```",
            "$$\none\\\ntwo\n$$",
        ] {
            assert_eq!(marks(text), Vec::<usize>::new(), "{text}");
        }
    }

    #[test]
    fn the_marks_of_a_quote_are_told_from_its_text() {
        for (line, length) in [
            ("one", 0),
            ("  one", 0),
            ("> one", 2),
            (">one", 1),
            (">  one", 2),
            ("> > one", 4),
            (">> one", 3),
            (">", 1),
            ("", 0),
        ] {
            assert_eq!(quoted(line), length, "{line:?}");
        }
    }

    #[test]
    fn only_a_line_break_kept_is_joined_whole() {
        // Between its mark and the text under it, by Backspace; from its mark on, by Delete.
        assert_eq!(joining("> one\\\n> two", &[], 9, true), Some(5..9));
        assert_eq!(joining("> one\\\n> two", &[], 10, true), None);
        assert_eq!(joining("one\\\ntwo", &[], 3, false), Some(3..5));
        assert_eq!(joining("one\\\ntwo", &[], 4, false), Some(3..5));
        assert_eq!(joining("one\\\ntwo", &[], 2, false), None);
        // One typed that waits for its mark; one that was there.
        assert_eq!(joining("> one\n> ", &[5], 8, true), Some(5..8));
        assert_eq!(joining("one\ntwo", &[], 4, true), None);
        assert_eq!(joining("one", &[], 0, true), None);
        assert_eq!(joining("one", &[], 3, false), None);
    }

    #[test]
    fn a_line_break_kept_moves_with_the_text() {
        assert_eq!(shifted(&[3, 8], &(5..6), 4), [3, 11]);
        assert_eq!(shifted(&[3, 8], &(2..5), 0), [5]);
        assert_eq!(shifted(&[3], &(3..3), 2), [5]);
        assert_eq!(shifted(&[3], &(4..4), 2), [3]);
    }
}
