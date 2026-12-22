//! A card's text as the board lays it out at any zoom, free of GPUI. Every text of the board
//! (a card's Markdown, its summary, a group's label, an edge's label) is sized from the board's
//! text size times the zoom, never at a fixed size on screen: what fits a card at zoom 1 fits it
//! at every zoom. Below [`LEGIBLE`], a card's text is drawn as soft lines where its lines would
//! be ([`soft_lines`]), and labels are not drawn.
//!
//! A card's summary, what it shows where its whole Markdown is not drawn, is its first block as
//! the parser read it ([`summary`]): its text without the Markdown's marks, never a line of its
//! source stripped by hand.
//!
//! An edge's label breaks its lines in the canvas's pixels, once for every zoom, and is never
//! half hidden by the cards its edge joins ([`edge_label`]): wrapped to the room between them, or
//! drawn above them where that room is too narrow for one of its words.

use std::ops::Range;

use crate::canvas_caption;
use crate::canvas_edges::{Point, Rect};
use crate::canvas_view::Area;
use crate::document::{self, Block, Document};

/// The smallest text, on screen, drawn as words: below it, a card's text is soft lines and a
/// label is not drawn.
pub const LEGIBLE: f32 = 6.;
/// The room a card leaves around its text, in the canvas's pixels: the `px_5` and `py_4` of its
/// body, in rems of 16 px at zoom 1.
pub const PAD_X: f32 = 20.;
pub const PAD_Y: f32 = 16.;
/// A line of a card's text, against the text size: the page's ([`crate::render::LINE`]).
pub const LINE: f32 = crate::render::LINE;
/// A label's line, against its text size: a group's, an edge's.
pub const LABEL_LINE: f32 = 1.4;
/// An edge's label's widest, its box's padding included, and the height of the room it is centred
/// in, in the canvas's pixels.
pub const LABEL_WIDTH: f32 = 260.;
pub const LABEL_HEIGHT: f32 = 200.;
/// The room its box leaves on each side of its text, in the canvas's pixels.
pub const LABEL_PAD_X: f32 = 6.;
pub const LABEL_PAD_Y: f32 = 2.;
/// A character, on average, against the text size: generous, so that soft lines stand for at
/// least as many lines as the words would take.
const CHAR: f32 = 0.6;

/// The text size on screen for the board's text size `font` seen at `zoom`: to half a pixel
/// below, so that text laid out in a box as many times its card's size never takes more room
/// than its card does on screen. Never under half a pixel, which GPUI would not shape.
pub fn size(font: f32, zoom: f32) -> f32 {
    // A zoom made of steps lands a hair under a round value: 0.99999 is 1.
    ((font * zoom * 2. + 1e-3).floor() / 2.).max(0.5)
}

/// Whether text of the board's size `font`, seen at `zoom`, is drawn as words.
pub fn legible(font: f32, zoom: f32) -> bool {
    size(font, zoom) >= LEGIBLE
}

/// Where a card `width` by `height` in the canvas's pixels lays its text out, on screen, the
/// text drawn at `text_zoom` times its size: the card's own box scaled by the text's zoom, so
/// that its lines break where they break at zoom 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub width: f32,
    pub height: f32,
}

pub fn body(width: f32, height: f32, text_zoom: f32) -> Body {
    Body {
        width: width * text_zoom,
        height: height * text_zoom,
    }
}

/// What a card shows of its text where its whole Markdown is not drawn: its first block that
/// says something, as one line of plain text, bounded as a caption is
/// ([`canvas_caption::shown`]); and that block's heading level, when it is a heading, which it is
/// drawn at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub text: String,
    pub level: Option<u8>,
}

/// The summary of a text card's Markdown `doc`: its first block that has text to show, read by
/// the parser; empty when none has.
pub fn summary(doc: &Document) -> Summary {
    doc.blocks.iter().find_map(of_block).unwrap_or_default()
}

/// A block's summary: a heading's or a paragraph's text, a list's, a quote's or a note's first
/// block's, a code block's first line, a table's first row, an image's description, an embed's
/// name, a `<details>` section's summary. A diagram, a formula, a rule or a front matter has none: the card's next block says it.
fn of_block(block: &Block) -> Option<Summary> {
    let text = match block {
        Block::Heading(_, inlines) | Block::Paragraph(inlines) => document::plain_inlines(inlines),
        Block::List { items, .. } => {
            return items
                .iter()
                .flat_map(|item| &item.blocks)
                .find_map(of_block);
        }
        Block::Quote(blocks) | Block::Alert(_, blocks) | Block::Footnote { blocks, .. } => {
            return blocks.iter().find_map(of_block);
        }
        Block::Code { text, .. } => text
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default()
            .to_string(),
        Block::Table(rows) => rows.first().map_or_else(String::new, |row| {
            let cells: Vec<String> = row
                .iter()
                .map(|cell| document::plain_inlines(cell))
                .collect();
            cells.join(" ")
        }),
        Block::Image { alt, .. } => alt.clone(),
        Block::Embed(_) => document::plain(block),
        Block::Details { summary, .. } => document::plain_inlines(summary),
        Block::Picture(_)
        | Block::Diagram(_)
        | Block::Broken { .. }
        | Block::FrontMatter(_)
        | Block::Rule => return None,
    };
    let level = match block {
        Block::Heading(level, _) => Some(*level),
        _ => None,
    };
    canvas_caption::shown(&text).map(|text| Summary { text, level })
}

/// How many characters of text `scale` times the board's size `font` a line of a card `width`
/// wide holds, on average, in the canvas's pixels: the same at every zoom.
pub fn per_line(width: f32, font: f32, scale: f32) -> usize {
    let room = (width - 2. * PAD_X) / (CHAR * font * scale);
    if room.is_finite() && room > 0. {
        room.floor() as usize
    } else {
        0
    }
}

/// How many lines of text `scale` times the board's size `font` a card `height` high holds, in
/// the canvas's pixels: the same at every zoom.
pub fn rows(height: f32, font: f32, scale: f32) -> usize {
    let room = (height - 2. * PAD_Y) / (LINE * font * scale);
    if room.is_finite() && room > 0. {
        room.floor() as usize
    } else {
        0
    }
}

/// The soft lines `text` is drawn as below [`LEGIBLE`]: each line's length, as a share of the
/// line's width, its words wrapped `per_line` characters a line, `rows` lines at most. Worked out
/// in characters, never on screen: the same lines at every zoom, none wider than its card.
pub fn soft_lines(text: &str, per_line: usize, rows: usize) -> Vec<f32> {
    let mut lines = Vec::new();
    if per_line == 0 || rows == 0 {
        return Vec::new();
    }
    let mut line = 0;
    for word in text.split_whitespace() {
        if lines.len() >= rows {
            break;
        }
        let mut len = word.chars().count();
        if line > 0 && line + 1 + len > per_line {
            lines.push(line);
            line = 0;
        }
        if line > 0 {
            line += 1;
        }
        // A word longer than a line goes on over the next ones.
        while line + len > per_line {
            lines.push(per_line - line);
            len -= per_line - line;
            line = 0;
        }
        line += len;
    }
    if line > 0 {
        lines.push(line);
    }
    lines.truncate(rows);
    lines
        .into_iter()
        .map(|len| len as f32 / per_line as f32)
        .collect()
}

/// How many lines down inside its group a label is given a place, at most: a file nesting a
/// thousand groups at one corner costs a few looks each, never one per group above it.
const TRIED: i32 = 3;

/// Where each of `groups`, areas of the canvas, draws its label `line` high: the top of the
/// label's line from the group's top, in the canvas's pixels. Above the group (`-line`), unless
/// that line would meet the label of a group holding it; then inside it, a line further down
/// each time. `None` when none of these lines is free: its label is not drawn rather than drawn
/// over another. A group holding another is placed first. In the canvas's pixels, the same at
/// every zoom: a label drawn no higher than `line` times the zoom never meets another.
pub fn label_rows(groups: &[Area], line: f32) -> Vec<Option<f32>> {
    let mut order: Vec<usize> = (0..groups.len()).collect();
    let size = |a: &Area| a.width * a.height;
    // The outer ones first, stable among equals.
    order.sort_by(|&a, &b| size(&groups[b]).total_cmp(&size(&groups[a])));
    let mut rows: Vec<Option<f32>> = vec![None; groups.len()];
    for (placed, &i) in order.iter().enumerate() {
        let group = groups[i];
        // The labels of the groups placed that hold it: the only ones it must keep clear of.
        let held: Vec<Area> = order[..placed]
            .iter()
            .filter(|&&j| holds(&groups[j], &group))
            .filter_map(|&j| rows[j].map(|top| row_of(&groups[j], top, line)))
            .collect();
        let found = (-1..=TRIED)
            .map(|k| k as f32 * line)
            .take_while(|&top| top < 0. || top + line <= group.height)
            .find(|&top| {
                !held
                    .iter()
                    .any(|row| overlap(&row_of(&group, top, line), row))
            });
        rows[i] = found;
    }
    rows
}

/// The line of a label placed `top` from the top of `group`.
fn row_of(group: &Area, top: f32, line: f32) -> Area {
    Area {
        x: group.x,
        y: group.y + top,
        width: group.width,
        height: line,
    }
}

/// Whether `outer` holds `inner` whole, edges shared counting.
fn holds(outer: &Area, inner: &Area) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

/// A label's text with its lines broken, in the canvas's pixels: as wide as `width`, in `lines`
/// lines; `wrapped` when a line was broken for want of room, not by the label's own line breaks.
#[derive(Clone, Debug, PartialEq)]
pub struct Broken {
    pub text: String,
    pub width: f32,
    pub lines: usize,
    pub wrapped: bool,
}

/// An edge's label as it is drawn, in the canvas's pixels: the same at every zoom.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeLabel {
    /// Its text, a line break where each of its lines ends.
    pub text: String,
    pub lines: usize,
    /// The middle of its box.
    pub at: Point,
    /// The widest its box may be.
    pub room: f32,
    /// Whether its box is as wide as its room, whatever its lines.
    pub filled: bool,
    /// Whether its box is cut at [`LABEL_HEIGHT`].
    pub cut: bool,
    /// Whether it is drawn above the cards, rather than below them with its edge.
    pub raised: bool,
}

impl EdgeLabel {
    /// How high its box is, `line` the height of one of its lines.
    pub fn height(&self, line: f32) -> f32 {
        let height = label_height(self.lines, line);
        if self.cut {
            height.min(LABEL_HEIGHT)
        } else {
            height
        }
    }
}

/// How high the box of a label of `lines` lines is, each `line` high.
fn label_height(lines: usize, line: f32) -> f32 {
    lines as f32 * line + 2. * LABEL_PAD_Y
}

/// A box touching two cards is between them, whatever the last digit of its width.
const HAIR: f32 = 1e-2;

/// How the label `text` is drawn on `middle`, its edge's, between the `cards` the edge joins (a
/// group left out: it lies below the labels). `free` is its text as it breaks with all its room
/// ([`LABEL_WIDTH`]): kept, centred on `middle`, where neither card would hide any of it, or
/// moved no further than it takes to clear them ([`spot`]). Else it is wrapped between its words
/// to the room between the cards; and where a word does not fit it, or the label is too high to
/// be drawn whole anyway, `free` is drawn above the cards. `line` is the height of a line,
/// `measure` the width of a text on one line.
pub fn edge_label(
    text: &str,
    free: Broken,
    middle: Point,
    cards: &[Option<Rect>; 2],
    line: f32,
    measure: impl Fn(&str) -> f32,
) -> EdgeLabel {
    let width = free.width + 2. * LABEL_PAD_X;
    let whole = label_height(free.lines, line) <= LABEL_HEIGHT;
    let mut label = EdgeLabel {
        text: free.text,
        lines: free.lines,
        at: middle,
        room: LABEL_WIDTH,
        filled: free.wrapped,
        cut: true,
        raised: false,
    };
    if let Some(at) = spot(width, label.height(line), middle, cards) {
        label.at = at;
        return label;
    }
    // From one card's side to the other's; endless when they are not side by side.
    let (mut left, mut right) = (f32::NEG_INFINITY, f32::INFINITY);
    for card in cards.iter().flatten() {
        narrow((&mut left, &mut right), middle.x, card.x, card.width);
    }
    let room = right - left;
    if whole
        && room < LABEL_WIDTH
        && let Some(found) = between_words(text, room - 2. * LABEL_PAD_X, measure)
        && let Some(at) = spot(
            found.width + 2. * LABEL_PAD_X,
            label_height(found.lines, line),
            middle,
            cards,
        )
    {
        return EdgeLabel {
            text: found.text,
            lines: found.lines,
            at,
            room,
            filled: false,
            cut: false,
            raised: false,
        };
    }
    label.raised = true;
    label
}

/// The middle of a box `width` by `height` that holds `middle` and lies over none of `cards`,
/// each left beside it, above it or below it: the nearest `middle`, which it is itself where
/// there is room. `None` when there is no such box.
fn spot(width: f32, height: f32, middle: Point, cards: &[Option<Rect>; 2]) -> Option<Point> {
    let endless = (f32::NEG_INFINITY, f32::INFINITY);
    let within = |at: f32, length: f32, (from, to): (f32, f32)| {
        (length <= to - from + HAIR).then(|| at.max(from + length / 2.).min(to - length / 2.))
    };
    // Each card cleared across or down: four ways for two.
    [(false, false), (false, true), (true, false), (true, true)]
        .into_iter()
        .filter_map(|down| {
            let (mut x, mut y) = (endless, endless);
            for (card, down) in cards.iter().zip([down.0, down.1]) {
                let Some(card) = card else {
                    continue;
                };
                let clear = if down {
                    narrow((&mut y.0, &mut y.1), middle.y, card.y, card.height)
                } else {
                    narrow((&mut x.0, &mut x.1), middle.x, card.x, card.width)
                };
                if !clear {
                    return None;
                }
            }
            Some(Point::new(
                within(middle.x, width, x)?,
                within(middle.y, height, y)?,
            ))
        })
        .min_by(|a, b| a.distance(middle).total_cmp(&b.distance(middle)))
}

/// The span around `at` cut where a card `length` long from `start` begins or ends; false when
/// `at` is level with the card, the span left as it was.
fn narrow((from, to): (&mut f32, &mut f32), at: f32, start: f32, length: f32) -> bool {
    if at <= start {
        *to = to.min(start);
    } else if at >= start + length {
        *from = from.max(start + length);
    } else {
        return false;
    }
    true
}

/// `text` broken between its words into lines no wider than `width`, its own line breaks kept;
/// `None` when one of its words is wider.
fn between_words(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> Option<Broken> {
    let mut lines: Vec<&str> = Vec::new();
    let mut wrapped = false;
    for own in text.split('\n') {
        let own = own.trim();
        let mut line = 0..0;
        for word in words(own) {
            if measure(&own[word.clone()]) > width {
                return None;
            }
            if line.end > 0 && measure(&own[line.start..word.end]) > width {
                lines.push(&own[line]);
                wrapped = true;
                line = word;
            } else {
                line.end = word.end;
            }
        }
        lines.push(&own[line]);
    }
    Some(Broken {
        text: lines.join("\n"),
        width: lines.iter().map(|line| measure(line)).fold(0., f32::max),
        lines: lines.len(),
        wrapped,
    })
}

/// The words of `line`, which has no space around it, without the spaces between them. Chinese
/// and Japanese put none: each of their letters is one.
fn words(line: &str) -> Vec<Range<usize>> {
    let (mut out, mut start) = (Vec::new(), 0);
    let mut last = None;
    for (at, c) in line.char_indices() {
        let breaks = last.is_some_and(|last| {
            (matches!(last, ' ' | '\t') && !matches!(c, ' ' | '\t'))
                || (unspaced(last) && unspaced(c))
        });
        if breaks {
            out.push(start..start + line[start..at].trim_end().len());
            start = at;
        }
        last = Some(c);
    }
    out.push(start..line.len());
    out
}

/// Whether `c` is a letter of a script written without spaces: kana, or a Chinese character.
fn unspaced(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{3ffff}')
        && c.is_alphabetic()
}

/// Whether the two overlap, an edge shared not counting: two labels one above the other touch.
fn overlap(a: &Area, b: &Area) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_view::Camera;

    fn parsed(text: &str) -> Document {
        document::parse(text, "#000000", None)
    }

    #[test]
    fn a_summary_is_the_first_block_as_it_reads_without_its_marks() {
        let doc = parsed("**Line** with `code` and [a link](x.md)");
        assert_eq!(summary(&doc).text, "Line with code and a link");
        assert_eq!(summary(&doc).level, None);
        let doc = parsed("## _Plan_ for **May**\n\nMore.");
        assert_eq!(
            summary(&doc),
            Summary {
                text: "Plan for May".into(),
                level: Some(2),
            }
        );
        // The first block, not the first heading further down.
        assert_eq!(summary(&parsed("Intro line\n\n## Plan")).text, "Intro line");
        assert_eq!(
            summary(&parsed("- **first** item\n- second")).text,
            "first item"
        );
        assert_eq!(summary(&parsed("> quoted *words*")).text, "quoted words");
        assert_eq!(
            summary(&parsed("***\n\nAfter the rule")).text,
            "After the rule"
        );
        assert_eq!(summary(&parsed("")), Summary::default());
    }

    #[test]
    fn a_long_first_block_is_summed_up_in_a_bounded_line() {
        let long = "word ".repeat(10_000);
        let text = summary(&parsed(&long)).text;
        assert!(text.chars().count() <= canvas_caption::MOST + 1);
        assert!(text.ends_with('…'));
        assert!(!text.contains('\n'));
    }

    #[test]
    fn text_is_never_larger_than_its_card_on_screen() {
        for zoom in [0.1, 0.25, 0.3, 0.5, 0.77, 1., 1.3, 2., 4.] {
            for font in [8., 15., 16., 48.] {
                let drawn = size(font, zoom);
                assert!(drawn <= font * zoom + 1e-3, "{font} at {zoom}: {drawn}");
                assert!(drawn > font * zoom - 0.5 || drawn == 0.5);
            }
        }
        // A zoom made of steps a hair under 1 is 1.
        assert_eq!(size(16., 0.999_999), 16.);
    }

    #[test]
    fn a_cards_lines_break_alike_at_every_zoom_within_its_width() {
        let (width, height, font) = (260., 140., 16.);
        let text = "A card of a few words that wrap over more than one line of the card";
        let lines = soft_lines(text, per_line(width, font, 1.), rows(height, font, 1.));
        assert!(lines.len() > 1);
        for zoom in [0.25, 0.5, 1., 2.] {
            let camera = Camera { x: 0., y: 0., zoom };
            let text_zoom = camera.text_zoom(font);
            let laid = body(width, height, text_zoom);
            let text_size = text_zoom * font;
            // Laid out as at zoom 1, scaled: the box against the text as at zoom 1.
            assert!((laid.width / text_size - width / font).abs() < 1e-3);
            assert!((laid.height / text_size - height / font).abs() < 1e-3);
            // Never past the card on screen.
            assert!(laid.width <= width * zoom + 1e-3);
            assert!(laid.height <= height * zoom + 1e-3);
            // Its soft lines are worked out in the canvas's pixels: the same.
            let soft = soft_lines(text, per_line(width, font, 1.), rows(height, font, 1.));
            assert_eq!(soft, lines);
            assert!(soft.iter().all(|&share| share > 0. && share <= 1.));
        }
    }

    #[test]
    fn soft_lines_wrap_words_and_stop_at_the_cards_foot() {
        assert_eq!(soft_lines("aaa bbb cc", 7, 9), [1., 2. / 7.]);
        // A word longer than a line goes on over the next.
        assert_eq!(soft_lines("abcdefghij", 4, 9), [1., 1., 0.5]);
        assert_eq!(soft_lines("a b c d e f", 1, 3), [1., 1., 1.]);
        assert!(soft_lines("words", 0, 3).is_empty());
        assert!(soft_lines("words", 5, 0).is_empty());
        // A card too small for a line holds none.
        assert_eq!(per_line(30., 16., 1.), 0);
        assert_eq!(rows(20., 16., 1.), 0);
    }

    #[test]
    fn a_nested_groups_label_never_overlaps_its_parents() {
        let font = 16.;
        let line = font * LABEL_LINE;
        let parent = Area {
            x: 0.,
            y: 0.,
            width: 600.,
            height: 400.,
        };
        // Its top close to its parent's: its label above it would lie over its parent's.
        let nested = Area {
            x: 20.,
            y: 10.,
            width: 300.,
            height: 200.,
        };
        let deeper = Area {
            x: 30.,
            y: 12.,
            width: 100.,
            height: 100.,
        };
        // Given in any order: the outer ones are placed first.
        let groups = [deeper, nested, parent];
        let rows = label_rows(&groups, line);
        assert_eq!(rows[2], Some(-line));
        assert!(rows.iter().all(Option::is_some));
        for zoom in [0.25, 0.5, 1., 2.] {
            let camera = Camera { x: 0., y: 0., zoom };
            let drawn = size(font, zoom) * LABEL_LINE;
            let on_screen: Vec<Area> = groups
                .iter()
                .zip(&rows)
                .map(|(group, top)| {
                    let mut at = camera.on_screen(row_of(group, top.unwrap(), line));
                    // As high as the label is drawn: never more than its line.
                    assert!(drawn <= at.height + 1e-3);
                    at.height = drawn;
                    at
                })
                .collect();
            for (i, a) in on_screen.iter().enumerate() {
                for b in &on_screen[i + 1..] {
                    assert!(!overlap(a, b), "{a:?} meets {b:?} at {zoom}");
                }
            }
        }
    }

    #[test]
    fn a_group_far_from_its_parents_top_keeps_its_label_above_it() {
        let line = 16. * LABEL_LINE;
        let parent = Area {
            x: 0.,
            y: 0.,
            width: 600.,
            height: 400.,
        };
        let nested = Area {
            x: 20.,
            y: 100.,
            width: 300.,
            height: 200.,
        };
        assert_eq!(
            label_rows(&[parent, nested], line),
            [Some(-line), Some(-line)]
        );
        // No line inside a group too low for one is free: its label is not drawn.
        let flat = Area {
            x: 10.,
            y: 5.,
            width: 100.,
            height: 10.,
        };
        assert_eq!(label_rows(&[parent, flat], line), [Some(-line), None]);
    }

    /// A character of the tests' text, and its line, in the canvas's pixels.
    const WIDE: f32 = 10.;
    const HIGH: f32 = 20.;

    fn measure(text: &str) -> f32 {
        text.chars().count() as f32 * WIDE
    }

    /// `text`, of one line, drawn on an edge whose middle is the origin, between `cards`.
    fn labelled(text: &str, cards: [Option<Rect>; 2]) -> EdgeLabel {
        let free = Broken {
            text: text.into(),
            width: measure(text),
            lines: 1,
            wrapped: false,
        };
        edge_label(text, free, Point::new(0., 0.), &cards, HIGH, measure)
    }

    /// Two cards side by side, `gap` apart, the origin halfway.
    fn beside(gap: f32) -> [Option<Rect>; 2] {
        [-200. - gap / 2., gap / 2.].map(|x| {
            Some(Rect {
                x,
                y: -50.,
                width: 200.,
                height: 100.,
            })
        })
    }

    #[test]
    fn an_edges_label_is_wrapped_between_words_to_the_room_between_its_cards() {
        // 230 wide on one line with its box, in a gap of 102.
        let label = labelled("feeds the pump at night", beside(102.));
        assert_eq!(label.text, "feeds the\npump at\nnight");
        assert_eq!((label.lines, label.room), (3, 102.));
        assert!(!label.raised && !label.filled && !label.cut);
        // To the pixel: the longest line fills the gap.
        assert_eq!(labelled("feeds the", beside(101.)).lines, 2);
        assert_eq!(labelled("feeds the", beside(102.)).lines, 1);
        // Its own line breaks are kept.
        let own = labelled("one two\nthree four", beside(72.));
        assert_eq!(own.text, "one\ntwo\nthree\nfour");
    }

    #[test]
    fn an_edges_label_with_a_word_wider_than_the_room_is_raised_whole() {
        let text = "feeds the pump";
        // "feeds" is 62 wide with its box.
        assert!(!labelled(text, beside(62.)).raised);
        for gap in [61., 10., 0., -40.] {
            let label = labelled(text, beside(gap));
            assert!(label.raised, "{gap}");
            assert_eq!((label.text.as_str(), label.lines), (text, 1), "{gap}");
        }
    }

    #[test]
    fn an_edges_label_with_room_is_left_as_it_breaks_alone() {
        let text = "feeds the pump";
        // Beside the cards, or below one and above the other; or on a group alone.
        let [left, right] = beside(152.);
        let below = |y: f32| {
            Some(Rect {
                x: -100.,
                y,
                width: 200.,
                height: 50.,
            })
        };
        for cards in [[left, right], [below(-62.), below(12.)], [None, None]] {
            let label = labelled(text, cards);
            assert_eq!((label.text.as_str(), label.lines), (text, 1), "{cards:?}");
            assert_eq!(label.at, Point::new(0., 0.), "{cards:?}");
            assert!(!label.raised, "{cards:?}");
        }
        // A pixel less above it, and no width would clear the card: raised.
        assert!(labelled(text, [below(-61.), below(12.)]).raised);
    }

    #[test]
    fn an_edges_label_moves_no_further_than_it_takes_to_clear_its_cards() {
        // An arrow draws the edge's middle to one side: 70 to the left card, 90 to the right.
        let [left, right] = beside(160.);
        let aside = |card: Option<Rect>| {
            card.map(|card| Rect {
                x: card.x + 10.,
                ..card
            })
        };
        let cards = [aside(left), aside(right)];
        // 152 wide: from 70 to the left of the middle to 82 to its right.
        let label = labelled("feeds the pump", cards);
        assert_eq!((label.lines, label.raised), (1, false));
        assert_eq!(label.at, Point::new(6., 0.));
        // Wrapped, it has the whole gap too, 160 wide.
        let label = labelled("feeds the pumps at night", cards);
        assert_eq!(label.text, "feeds the\npumps at night");
        assert_eq!(label.at, Point::new(6., 0.));
    }

    #[test]
    fn a_label_breaks_between_the_letters_of_a_script_without_spaces() {
        let cut = |text| -> Vec<&str> { words(text).into_iter().map(|w| &text[w]).collect() };
        assert_eq!(cut("a  b-c d"), ["a", "b-c", "d"]);
        assert_eq!(cut("水の庭。x"), ["水", "の", "庭。x"]);
        // A space that joins two words does not part them.
        assert_eq!(cut("5\u{a0}m b"), ["5\u{a0}m", "b"]);
    }
}
