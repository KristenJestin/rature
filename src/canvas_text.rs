//! A card's text as the board lays it out at any zoom, free of GPUI. Every text of the board
//! (a card's Markdown, its summary, a group's label, an edge's label) is sized from the board's
//! text size times the zoom, never at a fixed size on screen: what fits a card at zoom 1 fits it
//! at every zoom. Below [`LEGIBLE`], a card's text is drawn as soft lines where its lines would
//! be ([`soft_lines`]), and labels are not drawn.
//!
//! A card's summary, what it shows where its whole Markdown is not drawn, is its first block as
//! the parser read it ([`summary`]): its text without the Markdown's marks, never a line of its
//! source stripped by hand.

use crate::canvas_caption;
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
}
