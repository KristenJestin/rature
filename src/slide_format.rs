//! What the slide editor's formatting bar does, free of GPUI: each button changes the Markdown of
//! the field being typed, and is unavailable, with why, where Markdown has no form for it or where
//! Marp would show no difference. A change is kept only when the text reads the same once parsed,
//! with the mark on what was selected: a slide never shows what its file does not hold.

use std::ops::Range;

use markdown::mdast::Node;

use crate::document;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Heading,
    List,
    Code,
    Link,
}

impl Format {
    pub const ALL: [Self; 6] = [
        Self::Bold,
        Self::Italic,
        Self::Heading,
        Self::List,
        Self::Code,
        Self::Link,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bold => "Bold",
            Self::Italic => "Italic",
            Self::Heading => "Headline",
            Self::List => "List",
            Self::Code => "Code",
            Self::Link => "Link",
        }
    }

    /// What its button says while it does something.
    pub fn tip(self) -> &'static str {
        match self {
            Self::Bold => "Bold, stored as **text**  Ctrl-B",
            Self::Italic => "Italic, stored as *text*  Ctrl-I",
            Self::Heading => "Headline, stored as ## text; again, back to a paragraph",
            Self::List => "List, stored as - item; again, back to paragraphs",
            Self::Code => "Code, stored as `text`",
            Self::Link => "Link, stored as [text](address)  Ctrl-K",
        }
    }
}

/// What a field holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A slide's title, or an image's caption: one heading.
    Heading,
    /// The line under a title: one paragraph.
    Line,
    /// Paragraphs, headlines, lists, code.
    Blocks,
}

/// A field's text, and what is selected in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Typed {
    pub text: String,
    pub selected: Range<usize>,
}

fn range(node: &Node) -> Range<usize> {
    node.position()
        .map_or(0..0, |p| p.start.offset..p.end.offset)
}

/// The deepest node of `text` holding `at` whole for which `is` holds.
pub fn around(
    text: &str,
    at: &Range<usize>,
    is: fn(&Node) -> bool,
) -> Option<(Node, Range<usize>)> {
    let tree = document::tree(text);
    let mut found = None;
    let mut left = vec![&tree.root];
    while let Some(node) = left.pop() {
        let whole = range(node);
        if whole.start > at.start || whole.end < at.end {
            continue;
        }
        if is(node) {
            found = Some((node.clone(), whole));
        }
        left.extend(node.children().into_iter().flatten());
    }
    found
}

pub fn is_of(format: Format) -> fn(&Node) -> bool {
    match format {
        Format::Bold => |node| matches!(node, Node::Strong(_)),
        Format::Italic => |node| matches!(node, Node::Emphasis(_)),
        Format::Code => |node| matches!(node, Node::InlineCode(_)),
        Format::Link => |node| matches!(node, Node::Link(_)),
        Format::Heading => |node| matches!(node, Node::Heading(_)),
        Format::List => |node| matches!(node, Node::ListItem(_)),
    }
}

/// What a button changes: the selection without the spaces around it, or the word the caret is in.
fn target(text: &str, selected: &Range<usize>) -> Option<Range<usize>> {
    if !selected.is_empty() {
        let inside = &text[selected.clone()];
        let start = selected.start + inside.len() - inside.trim_start().len();
        let end = start + inside.trim().len();
        return (start < end).then_some(start..end);
    }
    let letter = |c: char| c.is_alphanumeric() || matches!(c, '_' | '\'' | '’');
    let before = text[..selected.start].trim_end_matches(letter).len();
    let after = &text[selected.start..];
    let end = selected.start + after.len() - after.trim_start_matches(letter).len();
    (before < end).then_some(before..end)
}

/// What a line starts with that is Markdown's: its indent, and its headline's, list's or quote's
/// marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    None,
    Heading,
    /// A bullet, or a number.
    Item(Option<u32>),
    Quote,
}

/// The marker of `line`, and where its text starts.
pub fn marker(line: &str) -> (Marker, usize) {
    let bare = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - bare.len();
    let spaces = |rest: &str| rest.len() - rest.trim_start_matches(' ').len();
    let hashes = bare.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && (bare.len() == hashes || bare[hashes..].starts_with(' ')) {
        return (
            Marker::Heading,
            indent + hashes + spaces(&bare[hashes..]).min(1),
        );
    }
    if let Some(rest) = bare.strip_prefix('>') {
        return (Marker::Quote, indent + 1 + spaces(rest).min(1));
    }
    if let Some(rest) = bare.strip_prefix(['-', '*', '+'])
        && (rest.is_empty() || rest.starts_with(' '))
    {
        return (Marker::Item(None), indent + 1 + spaces(rest).min(1));
    }
    let digits = bare.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits)
        && let Some(rest) = bare[digits..].strip_prefix(['.', ')'])
        && (rest.is_empty() || rest.starts_with(' '))
    {
        let number = bare[..digits].parse().ok();
        return (
            Marker::Item(Some(number.unwrap_or(1))),
            indent + digits + 1 + spaces(rest).min(1),
        );
    }
    (Marker::None, indent)
}

/// The lines `selected` touches: from the start of its first to the end of its last.
pub fn lines_of(text: &str, selected: &Range<usize>) -> Range<usize> {
    let start = text[..selected.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[selected.end..]
        .find('\n')
        .map_or(text.len(), |i| i + selected.end);
    start..end
}

/// Whether `at` is in code of several lines, where everything is as typed.
pub fn in_fence(text: &str, at: &Range<usize>) -> bool {
    around(text, at, |node| {
        matches!(node, Node::Code(_) | Node::Math(_))
    })
    .is_some()
}

/// Whether what is selected has `format` already: its button takes it off.
pub fn is_on(format: Format, text: &str, selected: &Range<usize>) -> bool {
    match format {
        Format::Heading | Format::List => {
            let at = lines_of(text, selected);
            let mut lines = text[at]
                .lines()
                .filter(|line| !line.trim().is_empty())
                .peekable();
            lines.peek().is_some()
                && lines.all(|line| match marker(line).0 {
                    Marker::Heading => format == Format::Heading,
                    Marker::Item(_) => format == Format::List,
                    Marker::None | Marker::Quote => false,
                })
        }
        _ => {
            let at = target(text, selected).unwrap_or(selected.clone());
            around(text, &at, is_of(format)).is_some()
        }
    }
}

/// Why the button of `format` does nothing here; none when it works.
pub fn blocked(
    format: Format,
    kind: Kind,
    text: &str,
    selected: &Range<usize>,
) -> Option<&'static str> {
    match (kind, format) {
        (Kind::Heading, Format::Bold) => {
            return Some("Marp draws a title bold already, and no word of it can be made regular");
        }
        (Kind::Heading, Format::Heading) => {
            return Some("this is the slide's heading already");
        }
        (Kind::Heading, Format::List) => {
            return Some("a title is one line; a list goes in a text");
        }
        (Kind::Line, Format::Heading | Format::List) => {
            return Some("the line under a title is one paragraph");
        }
        _ => {}
    }
    if in_fence(text, selected) {
        return Some("inside a block of code, Markdown shows its marks as typed");
    }
    if format == Format::List {
        return None;
    }
    if format == Format::Heading {
        let at = lines_of(text, selected);
        let listed = text[at]
            .lines()
            .any(|line| matches!(marker(line).0, Marker::Item(_)));
        return listed.then_some("a list item cannot be a headline; take it out of the list first");
    }
    let Some(at) = target(text, selected) else {
        return Some("select some text, or put the caret in a word");
    };
    if is_on(format, text, selected) {
        return None;
    }
    let holds = |format: Format| around(text, &at, is_of(format)).is_some();
    if format == Format::Bold && holds(Format::Heading) {
        return Some("Marp draws headlines bold already");
    }
    if holds(Format::Code) {
        return Some("inside code, Markdown shows its marks as typed");
    }
    if format == Format::Link && text[at].contains('\n') {
        return Some("a link stays within one line");
    }
    let done = match format {
        Format::Link => link(text, selected, "https://example.org/"),
        _ => apply(format, text, selected),
    };
    done.is_none()
        .then_some("Markdown has no form for it here: Marp would show the marks")
}

/// `text` with `format` put on what is selected, or taken off. None when Markdown has no form for
/// it. A link is put by [`link`], which has its address.
pub fn apply(format: Format, text: &str, selected: &Range<usize>) -> Option<Typed> {
    match format {
        Format::Heading | Format::List => Some(lined(format, text, selected)),
        _ if is_on(format, text, selected) => unmarked(format, text, selected),
        Format::Bold => marked(format, text, selected, "**"),
        Format::Italic => marked(format, text, selected, "*"),
        Format::Code => marked(format, text, selected, "`"),
        Format::Link => None,
    }
}

/// `text` as it reads, without its marks.
pub fn read(text: &str) -> String {
    document::tree(text).root.to_string()
}

fn marked(format: Format, text: &str, selected: &Range<usize>, mark: &str) -> Option<Typed> {
    let at = target(text, selected)?;
    // Each line's own text: a mark does not reach over two paragraphs or two items.
    let mut pieces = Vec::new();
    let mut from = lines_of(text, &at).start;
    for line in text[lines_of(text, &at)].split_inclusive('\n') {
        let starts = from + marker(line).1;
        let piece = starts.max(at.start)..(from + line.trim_end().len()).min(at.end);
        if piece.start < piece.end {
            pieces.push(piece);
        }
        from += line.len();
    }
    let mut out = text.to_string();
    for piece in pieces.iter().rev() {
        if mark == "`" && text[piece.clone()].contains('`') {
            return None;
        }
        out.insert_str(piece.end, mark);
        out.insert_str(piece.start, mark);
    }
    let first = pieces.first()?.start + mark.len();
    let last = pieces.last()?.end + mark.len() * (2 * pieces.len() - 1);
    let mut added = 0;
    for piece in &pieces {
        let inside = piece.start + added + mark.len()..piece.end + added + mark.len();
        around(&out, &inside, is_of(format))?;
        added += 2 * mark.len();
    }
    (read(&out) == read(text)).then_some(Typed {
        text: out,
        selected: first..last,
    })
}

fn unmarked(format: Format, text: &str, selected: &Range<usize>) -> Option<Typed> {
    let at = target(text, selected).unwrap_or(selected.clone());
    let (node, whole) = around(text, &at, is_of(format))?;
    let inside = match node.children() {
        Some(children) => range(children.first()?).start..range(children.last()?).end,
        None => {
            let ticks = text[whole.clone()]
                .bytes()
                .take_while(|b| *b == b'`')
                .count();
            whole.start + ticks..whole.end - ticks
        }
    };
    let before = inside.start - whole.start;
    let mut out = text.to_string();
    out.replace_range(inside.end..whole.end, "");
    out.replace_range(whole.start..inside.start, "");
    let place = |at: usize| at.clamp(inside.start, inside.end) - before;
    let selected = place(selected.start)..place(selected.end);
    Some(Typed {
        text: out,
        selected,
    })
}

/// What is selected, or the caret's word, linked to `url`; the address itself where there is
/// neither.
pub fn link(text: &str, selected: &Range<usize>, url: &str) -> Option<Typed> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    let address = match url.contains([' ', '(', ')']) {
        true => format!("<{url}>"),
        false => url.to_string(),
    };
    let at = target(text, selected).unwrap_or(selected.start..selected.start);
    let shown = match at.is_empty() {
        true => url,
        false => &text[at.clone()],
    };
    let mut out = text.to_string();
    out.replace_range(at.clone(), &format!("[{shown}]({address})"));
    let inside = at.start + 1..at.start + 1 + shown.len();
    around(&out, &inside, is_of(Format::Link))?;
    Some(Typed {
        text: out,
        selected: inside,
    })
}

/// The lines selected made headlines or items, or paragraphs again when they all are.
fn lined(format: Format, text: &str, selected: &Range<usize>) -> Typed {
    let on = is_on(format, text, selected);
    let at = lines_of(text, selected);
    let mut lines: Vec<String> = Vec::new();
    let mut caret = at.start;
    let mut from = at.start;
    let mut written = at.start;
    // Paragraphs and headlines stand apart, items one under the other.
    let gap = match (on, format) {
        (false, Format::List) => "\n",
        _ => "\n\n",
    };
    for line in text[at.clone()].split_inclusive('\n') {
        let bare = line.trim_end();
        let (_, starts) = marker(bare);
        // An empty line alone is where an item is to be typed.
        if bare.is_empty() && at.len() > line.len() {
            from += line.len();
            continue;
        }
        let mark = match (on, format) {
            (true, _) => "",
            (false, Format::Heading) => "## ",
            (false, _) => "- ",
        };
        if (from..=from + bare.len()).contains(&selected.end) {
            let within = (selected.end - from).saturating_sub(starts);
            caret = written + mark.len() + within;
        }
        let line_now = format!("{mark}{}", &bare[starts..]);
        written += line_now.len() + gap.len();
        lines.push(line_now);
        from += line.len();
    }
    if lines.is_empty() {
        // `text` is empty, or its caret on its last empty line.
        let mark = match format {
            Format::Heading => "## ",
            _ => "- ",
        };
        lines.push(mark.to_string());
        caret = at.start + mark.len();
    }
    let body = lines.join(gap);
    let (before, after) = (&text[..at.start], &text[at.end..]);
    // What follows would be read as the last item's own text.
    let next = after.strip_prefix('\n').unwrap_or_default();
    let apart = !next.is_empty() && !next.starts_with('\n');
    let joined = match marker(next).0 {
        Marker::Item(_) => on,
        _ => true,
    };
    let end = if apart && joined { "\n" } else { "" };
    let whole = at.start..at.start + body.len();
    Typed {
        text: format!("{before}{body}{end}{after}"),
        selected: match selected.is_empty() {
            true => caret..caret,
            false => whole,
        },
    }
}

/// Enter: a new paragraph, or the next item of a list; out of the list from an empty item; a line
/// in code.
pub fn enter(text: &str, selected: &Range<usize>) -> Typed {
    let mut out = text.to_string();
    out.replace_range(selected.clone(), "");
    let at = selected.start;
    let put = |mut out: String, new: &str| {
        out.insert_str(at, new);
        let at = at + new.len();
        Typed {
            text: out,
            selected: at..at,
        }
    };
    let fences = out[..at]
        .lines()
        .filter(|line| line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~"))
        .count();
    if fences % 2 == 1 {
        return put(out, "\n");
    }
    let line = lines_of(&out, &(at..at));
    let written = out[line.clone()].to_string();
    let (mark, starts) = marker(&written);
    match mark {
        Marker::Item(number) if at >= line.start + starts => {
            let task = ["[ ] ", "[x] ", "[X] "];
            let content = &written[starts..];
            let done = task.into_iter().find(|t| content.starts_with(t));
            let content = done.map_or(content, |t| &content[t.len()..]);
            if content.trim().is_empty() {
                // An empty item: out of the list.
                out.replace_range(line.clone(), "");
                let apart = match out[..line.start].ends_with("\n\n") || line.start == 0 {
                    true => "",
                    false => "\n",
                };
                out.insert_str(line.start, apart);
                let at = line.start + apart.len();
                return Typed {
                    text: out,
                    selected: at..at,
                };
            }
            let indent = &written[..written.len() - written.trim_start().len()];
            let mark = written[indent.len()..starts].trim_end();
            let next = match number {
                Some(number) => format!("{}{}", number + 1, &mark[mark.len() - 1..]),
                None => mark.to_string(),
            };
            let task = if done.is_some() { "[ ] " } else { "" };
            let new = format!("\n{indent}{next} {task}");
            put(out, &new)
        }
        Marker::Quote if at >= line.start + starts => put(out, "\n> "),
        // An empty paragraph has no Markdown form: one is enough.
        _ if written.is_empty() => put(out, ""),
        _ if written.trim_start().starts_with('|') => put(out, "\n"),
        _ => put(out, "\n\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with its selection between `<` and `>`, or its caret at `|`.
    fn typed(text: &str) -> Typed {
        if let Some(at) = text.find('|') {
            return Typed {
                text: text.replacen('|', "", 1),
                selected: at..at,
            };
        }
        let start = text.find('«').expect("a selection");
        let text = text.replacen('«', "", 1);
        let end = text.find('»').expect("its end");
        Typed {
            text: text.replacen('»', "", 1),
            selected: start..end,
        }
    }

    fn done(format: Format, text: &str) -> Option<String> {
        let at = typed(text);
        assert_eq!(blocked(format, Kind::Blocks, &at.text, &at.selected), None);
        apply(format, &at.text, &at.selected).map(|typed| typed.text)
    }

    #[test]
    fn a_button_marks_what_is_selected_and_takes_it_off_again() {
        for (format, text, marked) in [
            (Format::Bold, "One «two» three", "One **two** three"),
            (Format::Bold, "One tw|o three", "One **two** three"),
            (Format::Italic, "One« two »three", "One *two* three"),
            (Format::Code, "«One» two", "`One` two"),
            (Format::Italic, "**«bold»**", "***bold***"),
            (Format::Bold, "- «one\n- two»", "- **one**\n- **two**"),
        ] {
            assert_eq!(done(format, text).as_deref(), Some(marked), "{text}");
        }
        for (format, text, plain) in [
            (Format::Bold, "One **t|wo** three", "One two three"),
            (Format::Italic, "One «*two*» three", "One two three"),
            (Format::Code, "`O|ne` two", "One two"),
            (Format::Link, "[the «sheet»](a.md) here", "the sheet here"),
        ] {
            assert_eq!(done(format, text).as_deref(), Some(plain), "{text}");
        }
    }

    #[test]
    fn the_selection_stays_on_what_was_marked() {
        let at = typed("One «two» three");
        let bold = apply(Format::Bold, &at.text, &at.selected).expect("bold");
        assert_eq!(&bold.text[bold.selected.clone()], "two");
        assert!(is_on(Format::Bold, &bold.text, &bold.selected));
        let plain = apply(Format::Bold, &bold.text, &bold.selected).expect("plain");
        assert_eq!(plain, at);
    }

    #[test]
    fn lines_become_headlines_and_lists_and_paragraphs_again() {
        for (format, text, now) in [
            (Format::Heading, "Ru|le\n\nText", "## Rule\n\nText"),
            (Format::Heading, "## Ru|le", "Rule"),
            (Format::Heading, "### «Rule»", "Rule"),
            (Format::List, "«One\n\nTwo»", "- One\n- Two"),
            (Format::List, "«- One\n- Two»", "One\n\nTwo"),
            (Format::List, "1. O|ne", "One"),
            (Format::List, "O|ne\nTwo", "- One\n\nTwo"),
            (Format::List, "|", "- "),
        ] {
            assert_eq!(done(format, text).as_deref(), Some(now), "{text}");
        }
        let at = typed("Ru|le");
        let now = apply(Format::Heading, &at.text, &at.selected).expect("a headline");
        assert_eq!(now.selected, 5..5);
    }

    #[test]
    fn a_button_that_would_change_nothing_says_why() {
        let why = |format, kind, text: &str| {
            let at = typed(text);
            blocked(format, kind, &at.text, &at.selected)
        };
        // Marp draws a heading bold: nothing to add, nothing to take off.
        assert!(why(Format::Bold, Kind::Heading, "The «season»").is_some());
        assert!(why(Format::Bold, Kind::Blocks, "## The «season»").is_some());
        assert!(why(Format::Heading, Kind::Heading, "Ti|tle").is_some());
        assert!(why(Format::List, Kind::Line, "Ti|tle").is_some());
        assert!(why(Format::Heading, Kind::Blocks, "- it|em").is_some());
        assert!(why(Format::Bold, Kind::Blocks, "`some «code» here`").is_some());
        assert!(why(Format::Bold, Kind::Blocks, "```\nle|t a\n```").is_some());
        assert!(why(Format::Bold, Kind::Blocks, "One | two").is_some());
        // Between a letter and a bracket, Markdown would show the stars.
        assert!(why(Format::Bold, Kind::Blocks, "a«(b)»c").is_some());
        assert_eq!(why(Format::Italic, Kind::Heading, "The «season»"), None);
        assert_eq!(why(Format::Bold, Kind::Line, "The «season»"), None);
    }

    #[test]
    fn a_link_is_put_on_a_word_or_as_its_address() {
        let put = |text: &str, url: &str| {
            let at = typed(text);
            link(&at.text, &at.selected, url).map(|typed| typed.text)
        };
        let some = |text: &str| Some(text.to_string());
        assert_eq!(put("The «sheet»", "a.md"), some("The [sheet](a.md)"));
        assert_eq!(put("The she|et", "my a.md"), some("The [sheet](<my a.md>)"));
        assert_eq!(
            put("See |", "https://example.org/"),
            some("See [https://example.org/](https://example.org/)")
        );
        assert_eq!(put("The «sheet»", "  "), None);
    }

    #[test]
    fn enter_goes_on_as_the_text_does() {
        for (text, now) in [
            ("One| two", "One\n\n| two"),
            ("One|", "One\n\n|"),
            ("- One|", "- One\n- |"),
            ("3. One|", "3. One\n4. |"),
            ("- [x] One|", "- [x] One\n- [ ] |"),
            ("- One\n- |", "- One\n\n|"),
            ("## Head|", "## Head\n\n|"),
            ("```\na|", "```\na\n|"),
            ("One\n\n|", "One\n\n|"),
        ] {
            let at = typed(text);
            assert_eq!(enter(&at.text, &at.selected), typed(now), "{text}");
        }
    }
}
