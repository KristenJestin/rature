//! An image card's caption, free of GPUI: one line of text under a file card that shows an image,
//! in the card's ink, small, centred, cut by "…" at the card's width. Only such a card takes one
//! ([`takes`]): a caption another card holds is kept as the file has it, never drawn nor typed.
//!
//! It is Rature's own string field [`FIELD`] on the file node (`"rature-caption": "The harbour"`),
//! which Obsidian keeps as it keeps any field it does not know. Never an object or a list:
//! Obsidian up to 1.6.5 could not read a canvas holding one. Any other value is no caption, kept
//! as the file has it.
//!
//! A caption comes from a file anyone may have written: what is drawn of it is bounded here
//! ([`shown`]), before GPUI lays it out at every frame. The cut at the card's width is GPUI's, on
//! the text it is given.

use std::path::Path;

use serde_json::Value;

use crate::canvas::{self, Canvas, Node, NodeKind};
use crate::canvas_ops::{Op, Target};

/// The field of a file node that holds its caption.
pub const FIELD: &str = "rature-caption";

/// The most characters of a caption drawn: far more than a card's width shows, few enough to lay
/// out at every frame.
pub const MOST: usize = 200;

/// How far into a caption its line is looked for, in bytes: a caption of a million spaces
/// before a word is no caption, rather than a scan of all of it. Also the longest caption typed
/// on the board ([`typable`]), and the most its field holds: a longer paste is cut to fit.
pub const LOOKED: usize = 4096;

/// The canvas pixels between a card's bottom and its caption.
pub const GAP: f32 = 6.;

/// The caption's text size, as a part of the board's.
pub const SIZE: f32 = 0.85;

/// The line drawn of `caption`: every run of spaces, line breaks and control characters one
/// space, none at its ends; past [`MOST`] characters, cut and ended by "…", never inside a letter
/// and its marks. `None` when nothing is left to draw.
pub fn shown(caption: &str) -> Option<String> {
    let mut line = String::new();
    let (mut count, mut space) = (0, false);
    let mut cut = None;
    for (at, c) in caption.char_indices() {
        if at >= LOOKED {
            cut = Some(c);
            break;
        }
        if c.is_whitespace() || c.is_control() {
            space = !line.is_empty();
            continue;
        }
        if count + usize::from(space) >= MOST {
            cut = Some(c);
            break;
        }
        if std::mem::take(&mut space) {
            line.push(' ');
            count += 1;
        }
        line.push(c);
        count += 1;
    }
    if let Some(next) = cut {
        // The marks that did not fit belong to the last letter kept: it goes with them.
        if joins(next) {
            while let Some(last) = line.pop() {
                if !joins(last) {
                    break;
                }
            }
        }
        while line.ends_with('\u{200D}') {
            line.pop();
        }
        let kept = line.trim_end().len();
        line.truncate(kept);
        if line.is_empty() {
            return None;
        }
        line.push('…');
    }
    (!line.is_empty()).then_some(line)
}

/// Whether `c` belongs to the character before it: a combining mark, a variation selector, a
/// skin tone, a zero width joiner. Their common blocks only: a cut elsewhere draws a letter
/// without its mark, never anything broken.
fn joins(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{200D}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FE20}'..='\u{FE2F}'
        | '\u{1F3FB}'..='\u{1F3FF}'
        | '\u{E0100}'..='\u{E01EF}')
}

/// Whether `caption` may be typed on the board: no longer than [`LOOKED`] bytes. A longer one,
/// which only a program writes, would be laid out whole in its field at every frame; it is
/// changed from the command line.
pub fn typable(caption: &str) -> bool {
    caption.len() <= LOOKED
}

/// What is written of a caption typed or given: as it is, or `None`, the field removed, when it
/// holds nothing but spaces, line breaks and control characters.
pub fn stored(typed: &str) -> Option<&str> {
    typed
        .chars()
        .any(|c| !(c.is_whitespace() || c.is_control()))
        .then_some(typed)
}

/// Whether `node` takes a caption: a file card whose file is an image, by its name
/// ([`canvas::is_card_image`]).
pub fn takes(node: &Node) -> bool {
    node.kind() == Some(NodeKind::File)
        && node
            .file()
            .is_some_and(|file| canvas::is_card_image(Path::new(file)))
}

/// The operation that gives the image card `id` of `canvas` the caption `typed`, or removes it
/// ([`stored`]); its other fields left as they are. `None` when there is no such card that
/// [`takes`] a caption, or nothing to change.
pub fn set(canvas: &Canvas, id: &str, typed: &str) -> Option<Op> {
    let node = canvas.node(id)?;
    if !takes(node) {
        return None;
    }
    Op::set(
        canvas,
        Target::Node,
        id,
        [(FIELD, stored(typed).map(Value::from))],
    )
}

/// A rectangle, in the canvas's pixels or on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Spot {
    /// The line the caption of the card at `card` is laid out on, on screen at `zoom`: as wide
    /// as the card, [`GAP`] below it, `line` high. Its text is centred on it, as wide as the
    /// text: only that is the caption's to the pointer, the rest of the line what lies below.
    pub fn under(card: Spot, zoom: f32, line: f32) -> Self {
        Self {
            x: card.x,
            y: card.y + card.height + GAP * zoom,
            width: card.width.max(0.),
            height: line.max(0.),
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..=self.x + self.width).contains(&x) && (self.y..=self.y + self.height).contains(&y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_ops::Report;

    #[test]
    fn a_caption_is_drawn_on_one_line_its_spaces_and_breaks_one_space() {
        assert_eq!(shown("The harbour").as_deref(), Some("The harbour"));
        assert_eq!(
            shown("  The\nharbour\r\n\tat  dawn \u{1b}[31m ").as_deref(),
            Some("The harbour at dawn [31m")
        );
        assert_eq!(shown("a\u{2028}b").as_deref(), Some("a b"));
        for blank in ["", " ", "\n\n", "\t\u{0}\u{7f}", "\u{2029}"] {
            assert_eq!(shown(blank), None, "{blank:?}");
        }
    }

    #[test]
    fn a_long_caption_is_cut_by_an_ellipsis_on_a_characters_boundary() {
        let exactly = "é".repeat(MOST);
        assert_eq!(shown(&exactly).as_deref(), Some(exactly.as_str()));
        let long = "é".repeat(MOST + 1);
        let line = shown(&long).unwrap();
        assert_eq!(line.chars().count(), MOST + 1);
        assert!(line.ends_with("é…"), "{line}");
        // Wide characters, and a space where the cut falls: never before the ellipsis.
        let words = "海 ".repeat(MOST);
        let line = shown(&words).unwrap();
        assert!(line.ends_with("海…"), "{line}");
        assert!(line.chars().count() <= MOST + 1);
    }

    #[test]
    fn a_cut_never_parts_a_letter_from_its_marks() {
        // An e and its acute accent, then a second accent: the cut falls inside the third.
        let accented = format!("{}e\u{301}\u{301}", "a".repeat(MOST - 2));
        let line = shown(&accented).unwrap();
        assert_eq!(line, format!("{}…", "a".repeat(MOST - 2)));
        // A family joined by zero width joiners, cut after a joiner.
        let family = format!("{}👨\u{200D}👩", "a".repeat(MOST - 2));
        let line = shown(&family).unwrap();
        assert_eq!(line, format!("{}👨…", "a".repeat(MOST - 2)));
        // Nothing but marks: nothing to draw, no panic.
        assert_eq!(shown(&"\u{301}".repeat(MOST + 5)), None);
        assert_eq!(shown("\u{301}").as_deref(), Some("\u{301}"));
    }

    #[test]
    fn what_lies_far_into_a_caption_is_never_looked_at() {
        let spaced = format!("{}x", " ".repeat(1 << 20));
        assert_eq!(shown(&spaced), None);
        let line = shown(&format!("start{}end", " ".repeat(LOOKED))).unwrap();
        assert_eq!(line, "start…");
    }

    #[test]
    fn a_caption_far_too_long_is_not_typed_on_the_board() {
        assert!(typable(""));
        assert!(typable("The harbour\nat dawn"));
        assert!(typable(&"a".repeat(LOOKED)));
        assert!(!typable(&"a".repeat(LOOKED + 1)));
        // Counted in bytes, as it is laid out.
        assert!(!typable(&"é".repeat(LOOKED / 2 + 1)));
    }

    #[test]
    fn a_blank_caption_is_removed_any_other_written_as_it_is() {
        for blank in ["", "   ", "\n\t", "\u{0}"] {
            assert_eq!(stored(blank), None, "{blank:?}");
        }
        assert_eq!(stored("Field notes"), Some("Field notes"));
        assert_eq!(stored(" two\nlines "), Some(" two\nlines "));
    }

    /// A captioned image card with its own style and a field nobody knows, a bare one, and a
    /// text card.
    const CARDS: &str = r#"{"nodes":[{"id":"p","type":"file","file":"harbour.png","rature-caption":"Old","rature-style":"draw","x":0,"y":0,"width":400,"height":300,"zz":1},{"id":"q","type":"file","file":"quay.png","x":420,"y":0,"width":400,"height":300},{"id":"t","type":"text","text":"T","x":0,"y":400,"width":250,"height":60}],"edges":[]}"#;

    fn applied(canvas: &Canvas, op: &Op) -> Canvas {
        let mut canvas = canvas.clone();
        let mut report = Report::default();
        op.apply(&mut canvas, &mut report);
        assert!(report.is_clean());
        canvas
    }

    /// `text` as a canvas writes it: in Obsidian's layout.
    fn written(text: &str) -> String {
        Canvas::read(text).write().unwrap()
    }

    #[test]
    fn a_caption_is_set_changed_and_removed_its_card_left_as_it_was() {
        let canvas = Canvas::read(CARDS);
        let op = set(&canvas, "p", "The harbour").unwrap();
        let changed = applied(&canvas, &op);
        assert_eq!(
            changed.write().unwrap(),
            written(&CARDS.replacen(r#""Old""#, r#""The harbour""#, 1))
        );
        // Undone by its inverse, byte for byte.
        assert_eq!(
            applied(&changed, &op.inverse()).write().unwrap(),
            written(CARDS)
        );
        // Blank, the field goes; the others stay in their order.
        let op = set(&canvas, "p", "  \n").unwrap();
        assert_eq!(
            applied(&canvas, &op).write().unwrap(),
            written(&CARDS.replacen(r#""rature-caption":"Old","#, "", 1))
        );
        // Given to a card that has none.
        let op = set(&canvas, "q", "The quay").unwrap();
        assert_eq!(
            applied(&canvas, &op).node("q").unwrap().caption(),
            Some("The quay")
        );
        // Nothing to change, no such card, or a card that is not a file's: no operation.
        assert_eq!(set(&canvas, "p", "Old"), None);
        assert_eq!(set(&canvas, "q", ""), None);
        assert_eq!(set(&canvas, "nobody", "X"), None);
        assert_eq!(set(&canvas, "t", "X"), None);
    }

    #[test]
    fn only_a_file_card_showing_an_image_takes_a_caption() {
        let canvas = Canvas::read(
            r#"{"nodes":[
                {"id":"p","type":"file","file":"Harbour.PNG","x":0,"y":0,"width":400,"height":300},
                {"id":"s","type":"file","file":"maps/quay.svg","x":420,"y":0,"width":400,"height":300},
                {"id":"m","type":"file","file":"notes.md","rature-caption":"Kept","x":0,"y":320,"width":400,"height":400},
                {"id":"n","type":"file","file":"png","x":420,"y":320,"width":400,"height":400},
                {"id":"l","type":"link","url":"https://example.org/pier.png","x":0,"y":740,"width":400,"height":300}
            ],"edges":[]}"#,
        );
        let image = |id: &str| takes(canvas.node(id).unwrap());
        assert!(image("p") && image("s"));
        assert!(!image("m") && !image("n") && !image("l"));
        assert!(set(&canvas, "p", "The harbour").is_some());
        // Neither given nor removed on another card, even one that holds a caption already.
        assert_eq!(set(&canvas, "m", "Notes"), None);
        assert_eq!(set(&canvas, "m", ""), None);
        assert_eq!(set(&canvas, "n", "A file"), None);
        assert_eq!(set(&canvas, "l", "A link"), None);
    }

    #[test]
    fn a_caption_lies_under_its_card_as_wide_as_it() {
        let card = Spot {
            x: 10.,
            y: 20.,
            width: 400.,
            height: 300.,
        };
        let at = Spot::under(card, 0.5, 14.);
        assert_eq!(
            at,
            Spot {
                x: 10.,
                y: 20. + 300. + GAP * 0.5,
                width: 400.,
                height: 14.,
            }
        );
        assert!(at.contains(210., at.y + 7.));
        assert!(!at.contains(210., 300.), "on the card");
        assert!(!at.contains(420., at.y + 7.), "beside it");
        assert!(!at.contains(210., at.y + 15.), "below it");
        // A card of no width has a caption of none.
        let flat = Spot::under(Spot { width: -5., ..card }, 1., -1.);
        assert_eq!((flat.width, flat.height), (0., 0.));
    }
}
