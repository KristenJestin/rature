//! What a page draws of the texts a selection is made in ([`crate::selection`]): where each is, for
//! the pointer to be found on a character of the source, and what of it is selected, drawn over it.
//!
//! Each text leaves its place as it is painted ([`Traces`]), by the row of the page's list it is
//! in. A row that a scroll alone moved is not painted again: where it is now is asked of the list,
//! and how far that is from where it was painted is taken off the pointer's place.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::*;

use crate::selection::{Origin, Spot};
use crate::zoom_text::ZoomLayout;

/// How many rows either side of the one painted keep their places: more than a window shows, with
/// what the list lays out around it.
const KEPT: usize = 300;

/// The pieces of a laid out text, by the range each takes in it, and where each is written.
pub type Pieces = Vec<(Range<usize>, Origin)>;

/// What a page's row draws that can be selected, where it was painted.
enum Trace {
    Words {
        layout: ZoomLayout,
        pieces: Pieces,
    },
    /// What is taken whole, written at `at`.
    Thing {
        bounds: Bounds<Pixels>,
        at: Range<usize>,
    },
}

impl Trace {
    fn bounds(&self) -> Bounds<Pixels> {
        match self {
            Self::Words { layout, .. } => layout.bounds(),
            Self::Thing { bounds, .. } => *bounds,
        }
    }

    /// What of the source is at `position`, or the nearest to it.
    fn spot(&self, position: Point<Pixels>) -> Option<Spot> {
        let (layout, pieces) = match self {
            Self::Thing { at, .. } => return Some(Spot::Thing(at.clone())),
            Self::Words { layout, pieces } => (layout, pieces),
        };
        let index = layout.index_for_position(position);
        let ix = index.unwrap_or_else(|near| near);
        let on = pieces.iter().find(|(range, _)| range.contains(&ix));
        let on = on.and_then(|(range, origin)| origin.before(ix - range.start, range.len()));
        // Past the last character, or on the icon after a link: after what comes before it.
        let past = || {
            let mut before = pieces.iter().rev().filter(|(range, _)| range.end <= ix);
            before.find_map(|(range, origin)| origin.after(range.len()))
        };
        on.or_else(past)
    }

    /// Where what is written at `source` is drawn.
    fn place(&self, source: usize) -> Option<Bounds<Pixels>> {
        match self {
            Self::Thing { bounds, at } => at.contains(&source).then_some(*bounds),
            Self::Words { layout, pieces } => {
                let mut found = pieces.iter().filter_map(|(range, origin)| {
                    let ix = origin.find(range.len(), source)?;
                    layout.position_for_index(range.start + ix)
                });
                let at = found.next()?;
                Some(Bounds::new(at, size(px(1.), layout.line_height())))
            }
        }
    }
}

/// A text or a thing near the pointer: how far, its row, and where the pointer was over it when it
/// was painted.
type Nearest<'a> = ((f32, f32), usize, &'a Trace, Point<Pixels>);

/// A row painted: where its top was then, and what it draws.
struct Row {
    top: Pixels,
    traces: Vec<Trace>,
}

/// Where the texts of a page were painted, by the row each is in.
#[derive(Clone, Default)]
pub struct Traces(Rc<RefCell<HashMap<usize, Row>>>);

impl Traces {
    /// The page shows another text: nothing of the one before is there.
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// The row `row` is painted from `top`: what it drew before is gone.
    fn begin(&self, row: usize, top: Pixels) {
        let mut rows = self.0.borrow_mut();
        rows.retain(|ix, _| ix.abs_diff(row) <= KEPT);
        let traces = Vec::new();
        rows.insert(row, Row { top, traces });
    }

    fn push(&self, row: usize, trace: Trace) {
        if let Some(row) = self.0.borrow_mut().get_mut(&row) {
            row.traces.push(trace);
        }
    }

    /// What of the source is at `position`, or the nearest to it: on its line first, then
    /// beside. `top` says where the top of a row is now, none when it is not laid out.
    pub fn at(
        &self,
        position: Point<Pixels>,
        top: impl Fn(usize) -> Option<Pixels>,
    ) -> Option<Spot> {
        let rows = self.0.borrow();
        let mut nearest: Option<Nearest> = None;
        for (&ix, row) in rows.iter() {
            let Some(top) = top(ix) else {
                continue;
            };
            let then = point(position.x, position.y - (top - row.top));
            for trace in &row.traces {
                let away = distance(trace.bounds(), then);
                // Of two as near, the first of the page, whatever the order of the map.
                let nearer = |least: &(f32, f32), row: usize| (away, ix) < (*least, row);
                if nearest
                    .as_ref()
                    .is_none_or(|(least, row, ..)| nearer(least, *row))
                {
                    nearest = Some((away, ix, trace, then));
                }
            }
        }
        let (_, _, trace, then) = nearest?;
        trace.spot(then)
    }

    /// Where what is written at `source` is drawn now, in one of the rows painted.
    pub fn place(
        &self,
        source: usize,
        top: impl Fn(usize) -> Option<Pixels>,
    ) -> Option<Bounds<Pixels>> {
        let rows = self.0.borrow();
        let mut found = rows.iter().filter_map(|(&ix, row)| {
            let moved = top(ix)? - row.top;
            let at = row.traces.iter().find_map(|trace| trace.place(source))?;
            Some(Bounds::new(point(at.left(), at.top() + moved), at.size))
        });
        found.next()
    }
}

/// How far `position` is from `bounds`: down, then across.
fn distance(bounds: Bounds<Pixels>, position: Point<Pixels>) -> (f32, f32) {
    let away = |at: Pixels, from: Pixels, to: Pixels| {
        let (before, after) = (f32::from(from - at), f32::from(at - to));
        before.max(after).max(0.)
    };
    (
        away(position.y, bounds.top(), bounds.bottom()),
        away(position.x, bounds.left(), bounds.right()),
    )
}

/// What the texts of a page's row are drawn with, for a selection to be made in them.
pub struct Picks {
    pub traces: Traces,
    /// The row, and where the block it draws is written.
    pub row: usize,
    pub block: Range<usize>,
    /// What is selected of the source, and the ink over it.
    pub selected: Option<Range<usize>>,
    pub ink: Hsla,
}

/// A layer as large as the row `row`, painted before all it holds: its texts are painted anew.
pub fn begins(traces: Traces, row: usize) -> impl IntoElement {
    layer(move |bounds, _| traces.begin(row, bounds.top()))
}

/// A layer over a text laid out as `layout`: it leaves its place, and draws what is selected of
/// it.
pub fn over_words(picks: Rc<Picks>, layout: ZoomLayout, pieces: Pieces) -> impl IntoElement {
    layer(move |_, window| {
        if let Some(source) = &picks.selected {
            for range in selected(&pieces, source) {
                for rect in covered(&layout, &range) {
                    window.paint_quad(fill(rect, picks.ink));
                }
            }
        }
        picks
            .traces
            .push(picks.row, Trace::Words { layout, pieces });
    })
}

/// The same over what is taken whole, written at `at`.
pub fn over_thing(picks: Rc<Picks>, at: Range<usize>) -> impl IntoElement {
    layer(move |bounds, window| {
        let taken = |source: &Range<usize>| source.start < at.end && at.start < source.end;
        if picks.selected.as_ref().is_some_and(taken) {
            window.paint_quad(fill(bounds, picks.ink));
        }
        picks.traces.push(picks.row, Trace::Thing { bounds, at });
    })
}

/// As large as what holds it, over it, hearing nothing of the pointer.
fn layer(paint: impl FnOnce(Bounds<Pixels>, &mut Window) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| paint(bounds, window),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The ranges of a laid out text that are written within `source`, those that touch as one.
fn selected(pieces: &[(Range<usize>, Origin)], source: &Range<usize>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (range, origin) in pieces {
        for part in origin.within(range.len(), source) {
            let part = range.start + part.start..range.start + part.end;
            match out.last_mut() {
                Some(last) if last.end == part.start => last.end = part.end,
                _ => out.push(part),
            }
        }
    }
    out
}

/// The rectangles `range` of a laid out text covers, line by line.
fn covered(layout: &ZoomLayout, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let (bounds, high) = (layout.bounds(), layout.line_height());
    let Some(at) = layout.position_for_index(range.start) else {
        return Vec::new();
    };
    // Where a line wraps, a place is the end of the line above: the first word below starts there.
    let start = layout.caret(range.start, Some(at.y + high)).unwrap_or(at);
    let Some(end) = layout.position_for_index(range.end) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut line = start;
    while line.y + high * 0.5 < end.y {
        out.push(Bounds::from_corners(
            line,
            point(bounds.right(), line.y + high),
        ));
        line = point(bounds.left(), line.y + high);
    }
    out.push(Bounds::from_corners(line, point(end.x, end.y + high)));
    out
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude would bring its own `test` attribute.
    use super::{distance, selected};
    use crate::selection::{Origin, Written};
    use gpui_kit::{Bounds, point, px, size};
    use std::ops::Range;

    #[test]
    fn a_line_is_nearer_than_what_is_beside_another() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(100.), px(30.)));
        let away = |x: f32, y: f32| distance(bounds, point(px(x), px(y)));
        assert_eq!(away(50., 30.), (0., 0.), "on it");
        assert_eq!(away(0., 30.), (0., 10.), "left of it");
        assert_eq!(away(115., 60.), (10., 5.), "below, right of it");
        assert!(away(400., 30.) < away(50., 51.), "its line first");
    }

    #[test]
    fn what_is_selected_of_a_text_is_as_few_ranges_as_it_can() {
        let source = "Sow **beans** now";
        let piece = |at: Range<usize>, start: usize, shown: &str| {
            let origin = Origin::read(source, at, shown, Written::Text);
            (start..start + shown.len(), origin)
        };
        let pieces = vec![
            piece(0..4, 0, "Sow "),
            piece(6..11, 4, "beans"),
            piece(13..17, 9, " now"),
        ];
        let ranges = |source: Range<usize>| -> Vec<(usize, usize)> {
            let ranges = selected(&pieces, &source).into_iter();
            ranges.map(|range| (range.start, range.end)).collect()
        };
        assert_eq!(ranges(0..17), [(0, 13)]);
        assert_eq!(ranges(2..8), [(2, 6)]);
        assert!(ranges(4..6).is_empty(), "the marks alone");
    }
}
