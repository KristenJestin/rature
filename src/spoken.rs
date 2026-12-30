//! What assistive technology is told of a note's blocks (`docs/accessibility.md`): the role, the
//! text and the links of each, worked out from the document. `render` puts it in the page. What it
//! is told of a canvas's cards and edges too, which `canvas_view` puts on the board.

use std::sync::Arc;

use gpui_kit::Role;

use crate::document::{Alert, Block, Draw, ImageFile, Inline, Item};
use crate::embed::{Embed, Embedded};

/// The most characters said of one node: a longer text is cut.
pub const TEXT: usize = 10_000;
/// The most nodes told of one of the page's blocks, with those removed above it: the page builds
/// only the blocks in sight, but one of them may be a list or a table of any length. The most
/// cards and edges told of a canvas, too: zoomed out, all of them may be in sight.
pub const NODES: usize = 2_000;
/// The most characters of a card's name said in each of its edges.
const END: usize = 200;
/// What is said of a block with as many nodes as that.
const CUT: &str = "Too long: its end may not be listed";
/// What is said of a canvas with more in sight than that.
const CROWDED: &str = "Too many cards: some in sight are not listed";
/// What stands for a formula in a text: its source is not kept.
const FORMULA: &str = "[formula]";

/// What is told of one node.
#[derive(Debug, PartialEq)]
pub struct Said {
    pub role: Role,
    /// Its name, all AT-SPI reads of it: its text.
    pub label: String,
    pub description: Option<String>,
    /// A card's text, which AT-SPI does not read: the description says it too. An edge's name,
    /// which AT-SPI reads here alone for its role.
    pub value: Option<String>,
    /// A heading's.
    pub level: Option<usize>,
    /// Whether a task is done.
    pub checked: Option<bool>,
    /// Whether a section is unfolded.
    pub expanded: Option<bool>,
}

impl Said {
    fn new(role: Role, label: &str) -> Self {
        Self {
            role,
            label: cut(label),
            description: None,
            value: None,
            level: None,
            checked: None,
            expanded: None,
        }
    }

    fn described(mut self, description: &str) -> Self {
        self.description = (!description.is_empty()).then(|| cut(description));
        self
    }

    /// What is told of `block`; nothing of a rule. What holds blocks says the text of its own
    /// paragraphs; the others in it are told by themselves, inside it.
    pub fn of(block: &Block) -> Option<Self> {
        Some(match block {
            Block::Heading(level, inlines) => Self {
                level: Some(usize::from(*level)),
                ..Self::new(Role::Heading, &text(inlines))
            },
            Block::Paragraph(inlines) => Self::new(Role::Paragraph, &text(inlines)),
            Block::Code { lang, text, .. } => Self::code(lang.as_deref().unwrap_or(""), text),
            Block::Picture(_) => Self::new(Role::Math, "Formula"),
            Block::Diagram(source, _) => {
                Self::new(Role::Image, "Mermaid diagram").described(source)
            }
            Block::Broken { source, error, .. } => Self::code(error, source),
            Block::List { .. } => Self::new(Role::List, ""),
            Block::Quote(blocks) => Self::new(Role::Blockquote, &paragraphs(blocks)),
            Block::Alert(kind, blocks) => {
                let kind = match kind {
                    Alert::Note => "Note",
                    Alert::Tip => "Tip",
                    Alert::Important => "Important",
                    Alert::Warning => "Warning",
                    Alert::Caution => "Caution",
                };
                let label = format!("{kind}: {}", paragraphs(blocks));
                Self::new(Role::Blockquote, &label)
            }
            Block::Table(_) => Self::new(Role::Table, ""),
            Block::FrontMatter(pairs) => {
                let lines: Vec<String> = pairs
                    .iter()
                    .map(|(key, value)| match key.is_empty() {
                        true => value.clone(),
                        false => format!("{key}: {value}"),
                    })
                    .collect();
                Self::new(Role::Section, &lines.join("\n")).described("Front matter")
            }
            Block::Footnote { label, blocks } => {
                let label = format!("{label}. {}", paragraphs(blocks));
                Self::new(Role::DocFootnote, &label)
            }
            Block::Image { url, alt, file, .. } => Self::image(url, alt, file.as_ref()),
            Block::Details { summary, .. } => Self::new(Role::Details, &text(summary)),
            Block::Rule => return None,
            Block::Embed(embed) => Self::embed(embed),
        })
    }

    /// A section said unfolded or folded, in its description too: AT-SPI is not told the state.
    pub fn unfolded(self, open: bool) -> Self {
        Self {
            expanded: Some(open),
            ..self.described(if open { "Unfolded" } else { "Folded" })
        }
    }

    /// A block of code, its language as its description.
    pub fn code(lang: &str, text: &str) -> Self {
        Self::new(Role::Code, text).described(lang)
    }

    /// An image by its alt text, by its address when it has none, as the page writes it; its address
    /// and why when its `file` was not found or is not drawn.
    pub fn image(url: &str, alt: &str, file: Option<&ImageFile>) -> Self {
        let url = ImageFile::named(file, url);
        let said = Self::new(Role::Image, if alt.is_empty() { url } else { alt });
        match file.map(|file| &file.draw) {
            Some(Draw::Refused(why)) => said.described(&format!("Not shown: {url}. {why}")),
            Some(_) => said,
            None => said.described(&format!("Not shown: {url}")),
        }
    }

    /// A file the page embeds, by its name: a note's blocks are told by themselves, inside it.
    fn embed(embed: &Embed) -> Self {
        let name = embed.name();
        match &embed.shown {
            Embedded::Image(file) => Self::image(&embed.target, &embed.alt, Some(file)),
            Embedded::Note { missing: true, .. } => {
                Self::new(Role::Section, &name).described("No such heading, all of it shown")
            }
            Embedded::Note { .. } => Self::new(Role::Section, &name).described("A note"),
            Embedded::Canvas { .. } => Self::new(Role::Section, &name).described("A canvas"),
            Embedded::Unread => Self::new(Role::Section, &name).described("Not shown"),
            Embedded::Broken(why) => {
                Self::new(Role::Section, &name).described(&format!("Not shown: {why}"))
            }
        }
    }

    pub fn item(item: &Item) -> Self {
        Self {
            checked: item.checked,
            ..Self::new(Role::ListItem, &paragraphs(&item.blocks))
        }
    }

    /// A table's cell, `head` in its first row.
    pub fn cell(head: bool, inlines: &[Inline]) -> Self {
        let role = match head {
            true => Role::ColumnHeader,
            false => Role::Cell,
        };
        Self::new(role, &text(inlines))
    }

    /// A canvas's board, named after its file; `full` when more is in sight than is told.
    pub fn board(name: &str, full: bool) -> Self {
        Self::new(Role::Canvas, name).described(if full { CROWDED } else { "" })
    }

    /// A text card of a canvas, its `text` the Markdown the canvas holds.
    pub fn card(name: &str, text: &str) -> Self {
        Self {
            value: (!text.is_empty()).then(|| cut(text)),
            ..Self::other_card(name, text)
        }
    }

    /// A card that has no text of its own: `what` it is.
    pub fn other_card(name: &str, what: &str) -> Self {
        Self::new(Role::Article, name).described(what)
    }

    pub fn group(name: &str) -> Self {
        Self::new(Role::Group, name)
    }

    /// An edge between the cards named `from` and `to`, and which of its two ends, in that
    /// order, have an arrow; its label as its description.
    pub fn edge(from: &str, to: &str, arrows: (bool, bool), label: Option<&str>) -> Self {
        let (from, to) = (cut_to(from, END), cut_to(to, END));
        let said = match arrows {
            (false, true) => format!("{from}, leads to, {to}"),
            (true, false) => format!("{to}, leads to, {from}"),
            (true, true) => format!("{from}, leads to and from, {to}"),
            (false, false) => format!("{from}, linked to, {to}"),
        };
        Self {
            value: Some(said.clone()),
            ..Self::new(Role::Label, &said).described(label.unwrap_or_default())
        }
    }

    /// Said with what happened to it since the version it is compared to, and, when `full`, that
    /// no more nodes are told of it.
    pub fn noted(mut self, change: Option<&str>, full: bool) -> Self {
        let notes: Vec<String> = change
            .map(str::to_string)
            .into_iter()
            .chain(self.description.take())
            .chain(full.then(|| CUT.to_string()))
            .collect();
        self.description = (!notes.is_empty()).then(|| notes.join(". "));
        self
    }
}

/// A link of a text, whole: pieces side by side that lead to one address are one link.
#[derive(Debug, PartialEq)]
pub struct Link {
    pub text: String,
    pub target: Arc<str>,
    pub broken: bool,
}

pub fn links(inlines: &[Inline]) -> Vec<Link> {
    let mut links: Vec<Link> = Vec::new();
    // Whether the piece before this one is part of the last link.
    let mut goes_on = false;
    for inline in inlines {
        let marks = match inline {
            Inline::Text(_, marks) | Inline::Image { marks, .. } => Some(marks),
            Inline::Math(_) => None,
        };
        let Some((target, marks)) = marks.and_then(|marks| Some((marks.link.as_ref()?, marks)))
        else {
            goes_on = false;
            continue;
        };
        let piece = text(std::slice::from_ref(inline));
        match links.last_mut() {
            Some(last) if goes_on && last.target == *target => last.text.push_str(&piece),
            _ => links.push(Link {
                text: piece,
                target: target.clone(),
                broken: marks.broken,
            }),
        }
        goes_on = true;
    }
    for link in &mut links {
        link.text = match link.text.trim() {
            "" => cut(&link.target),
            text => cut(text),
        };
    }
    links
}

/// What is said of the words selected, of a block or of the whole page.
pub fn selected(words: &str) -> String {
    format!("Selected: {}", cut(words))
}

/// A text as it reads: its line breaks kept, those of its source only spaces, an image's alt text
/// in its place.
fn text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(piece, _) if piece == "\n" => out.push('\n'),
            Inline::Text(piece, _) => out.push_str(&piece.replace('\n', " ")),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::Math(_) => out.push_str(FORMULA),
        }
    }
    out
}

/// The text of the paragraphs right inside `blocks`.
fn paragraphs(blocks: &[Block]) -> String {
    let texts: Vec<String> = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(inlines) => Some(text(inlines)),
            _ => None,
        })
        .collect();
    texts.join("\n")
}

fn cut(text: &str) -> String {
    cut_to(text, TEXT)
}

fn cut_to(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{CROWDED, CUT, END, Link, Said, TEXT, links};
    use crate::document::{Block, Document, Draw, ImageFile, parse};
    use gpui_kit::{Image, ImageFormat, Role};
    use std::sync::Arc;

    fn read(source: &str) -> Document {
        parse(source, "#c0caf5", None)
    }

    fn said(source: &str) -> Said {
        Said::of(&read(source).blocks[0]).expect("said")
    }

    #[test]
    fn each_kind_of_block_says_its_role_and_its_text() {
        for (source, role, label) in [
            ("## Two *words*", Role::Heading, "Two words"),
            ("One\nline, `code`", Role::Paragraph, "One line, code"),
            ("One  \ntwo", Role::Paragraph, "One\ntwo"),
            ("Let $x$ be", Role::Paragraph, "Let [formula] be"),
            ("```rust\nlet a;\nlet b;\n```", Role::Code, "let a;\nlet b;"),
            ("- a\n- b", Role::List, ""),
            ("> Said\n>\n> twice", Role::Blockquote, "Said\ntwice"),
            ("> [!TIP]\n> Try", Role::Blockquote, "Tip: Try"),
            ("| a |\n|---|\n| b |", Role::Table, ""),
            ("![A box](box.svg)", Role::Image, "A box"),
            ("![](box.svg)", Role::Image, "box.svg"),
            ("$$\nx\n$$", Role::Math, "Formula"),
            ("```mermaid\ngraph TD\n```", Role::Image, "Mermaid diagram"),
            ("---\na: 1\nb: 2\n---\n\nText", Role::Section, "a: 1\nb: 2"),
            ("[^n]: Below.\n\nSee[^n]", Role::DocFootnote, "n. Below."),
        ] {
            let said = said(source);
            assert_eq!((said.role, said.label.as_str()), (role, label), "{source}");
        }
        assert_eq!(Said::of(&read("---").blocks[0]), None, "a rule");
    }

    #[test]
    fn a_heading_says_its_level_code_its_language_and_an_image_not_shown_its_address() {
        for level in 1..=6 {
            let said = said(&format!("{} Title", "#".repeat(level)));
            assert_eq!(said.level, Some(level));
        }
        let described = |source: &str| said(source).description;
        assert_eq!(described("```rust\na\n```").as_deref(), Some("rust"));
        assert_eq!(described("```\na\n```"), None);
        let image = described("![A box](box.svg)");
        assert_eq!(image.as_deref(), Some("Not shown: box.svg"));
        let file = |draw| ImageFile {
            path: "/home/ada/box.svg".into(),
            written: "box.svg".into(),
            draw,
            size: None,
        };
        let bytes = Image::from_bytes(ImageFormat::Svg, Vec::new());
        let drawn = file(Draw::Image(Arc::new(bytes)));
        assert_eq!(Said::image("box.svg", "", Some(&drawn)).description, None);
        let refused = file(Draw::Refused("It is empty.".into()));
        assert_eq!(
            Said::image("box.svg", "", Some(&refused)).description,
            Some("Not shown: box.svg. It is empty.".into())
        );
        // Led to by its full path, as one of a note embedded is: told as the note writes it.
        let told = Said::image("/home/ada/box.svg", "", Some(&refused));
        assert_eq!(told.label, "box.svg");
        assert_eq!(
            told.description.as_deref(),
            Some("Not shown: box.svg. It is empty.")
        );
    }

    #[test]
    fn an_embed_says_its_name_and_that_it_is_not_shown() {
        let said = said("![[tasks]]");
        assert_eq!((said.role, said.label.as_str()), (Role::Section, "tasks"));
        assert_eq!(said.description.as_deref(), Some("Not shown"));
    }

    #[test]
    fn a_section_is_named_by_its_summary_and_says_whether_it_is_folded() {
        let source = "<details>\n<summary>Old *notes*</summary>\n\nText.\n\n</details>";
        let folded = said(source).unfolded(false);
        assert_eq!(folded.role, Role::Details);
        assert_eq!(folded.label, "Old *notes*", "HTML, no Markdown");
        assert_eq!(folded.expanded, Some(false));
        assert_eq!(folded.description.as_deref(), Some("Folded"));
        let open = said(source).unfolded(true).noted(Some("Changed"), false);
        assert_eq!(open.expanded, Some(true));
        assert_eq!(open.description.as_deref(), Some("Changed. Unfolded"));
    }

    #[test]
    fn an_item_says_its_own_text_and_whether_its_task_is_done() {
        let doc = read("- [x] done\n  - inside\n- [ ] to do\n- plain");
        let Block::List { items, .. } = &doc.blocks[0] else {
            panic!("a list");
        };
        let items: Vec<_> = items.iter().map(Said::item).collect();
        let told: Vec<_> = items
            .iter()
            .map(|item| (item.label.as_str(), item.checked))
            .collect();
        assert_eq!(
            told,
            [
                ("done", Some(true)),
                ("to do", Some(false)),
                ("plain", None)
            ]
        );
        assert!(items.iter().all(|item| item.role == Role::ListItem));
    }

    #[test]
    fn a_link_is_told_once_whole_with_where_it_leads() {
        let doc = read("See [the **whole** `plan`](plan.md)[more](more.md), [](x.md)");
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("a paragraph");
        };
        let link = |text: &str, target: &str| Link {
            text: text.into(),
            target: target.into(),
            broken: false,
        };
        assert_eq!(
            links(inlines),
            [link("the whole plan", "plan.md"), link("more", "more.md")]
        );
    }

    #[test]
    fn a_long_text_is_cut_and_a_change_is_said_first() {
        let long = "é".repeat(TEXT);
        assert_eq!(said(&long).label, long);
        let cut = said(&format!("{long}é")).label;
        assert_eq!(cut.chars().count(), TEXT + 1);
        assert!(cut.ends_with("é…"));

        let code = Said::code("rust", "a").noted(Some("Changed"), true);
        assert_eq!(code.description, Some(format!("Changed. rust. {CUT}")));
        let plain = Said::code("", "a").noted(None, false);
        assert_eq!(plain.description, None);
    }

    #[test]
    fn a_card_says_its_name_then_its_text_and_what_changed_first() {
        let card = Said::card("Plan", "# Plan\n\nSow.");
        assert_eq!((card.role, card.label.as_str()), (Role::Article, "Plan"));
        assert_eq!(card.value.as_deref(), Some("# Plan\n\nSow."));
        assert_eq!(card.description, card.value, "all AT-SPI reads of it");
        let changed = card.noted(Some("Changed"), false);
        assert_eq!(
            changed.description.as_deref(),
            Some("Changed. # Plan\n\nSow.")
        );

        let long = Said::card("Long", &"é".repeat(TEXT + 1));
        assert_eq!(long.value.unwrap().chars().count(), TEXT + 1);
        assert!(long.description.unwrap().ends_with("é…"));
        let empty = Said::card("Empty card", "");
        assert_eq!((empty.value, empty.description), (None, None));

        let file = Said::other_card("plan.md", "File");
        assert_eq!(file.role, Role::Article);
        assert_eq!((file.value, file.description), (None, Some("File".into())));
        let group = Said::group("Season");
        assert_eq!((group.role, group.label.as_str()), (Role::Group, "Season"));
    }

    #[test]
    fn an_edge_says_the_cards_it_joins_which_way_and_its_label() {
        for (arrows, label) in [
            ((false, true), "First, leads to, Second"),
            ((true, false), "Second, leads to, First"),
            ((true, true), "First, leads to and from, Second"),
            ((false, false), "First, linked to, Second"),
        ] {
            let edge = Said::edge("First", "Second", arrows, None);
            assert_eq!((edge.role, edge.label.as_str()), (Role::Label, label));
            assert_eq!(edge.value.as_deref(), Some(label), "the name AT-SPI reads");
            assert_eq!(edge.description, None);
        }
        let named = Said::edge("First", "Second", (false, true), Some("then"));
        assert_eq!(named.description.as_deref(), Some("then"));
        let long = Said::edge(&"a".repeat(TEXT), "b", (false, true), None);
        assert_eq!(long.label, format!("{}…, leads to, b", "a".repeat(END)));
    }

    #[test]
    fn a_board_says_its_file_and_when_it_does_not_list_every_card() {
        let board = Said::board("plan.canvas", false);
        assert_eq!(
            (board.role, board.label.as_str()),
            (Role::Canvas, "plan.canvas")
        );
        assert_eq!(board.description, None);
        let crowded = Said::board("plan.canvas", true);
        assert_eq!(crowded.description.as_deref(), Some(CROWDED));
    }
}
