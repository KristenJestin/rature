//! What a page draws of the texts a selection is made in ([`crate::selection`]): where each is, for
//! the pointer to be found on a character of the source, and what of it is selected or commented,
//! drawn over it.
//!
//! Each text leaves its place as it is painted ([`Traces`]), by the row of the page's list it is
//! in. A row that a scroll alone moved is not painted again: where it is now is asked of the list,
//! and how far that is from where it was painted is taken off the pointer's place.
//!
//! Where the passage of a thread starts is known sooner, as its text is laid out ([`Stands`]): what
//! is drawn beside it is placed in the same frame.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_design_system::Palette;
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
        // On the marks a text starts with, before anything written: before what comes first.
        let first = || {
            let mut after = pieces.iter().filter(|(range, _)| range.start >= ix);
            after.find_map(|(range, origin)| origin.before(0, range.len()))
        };
        on.or_else(past).or_else(first)
    }

    /// Where what is written at `source` is drawn.
    fn place(&self, source: usize) -> Option<Bounds<Pixels>> {
        match self {
            Self::Thing { bounds, at } => at.contains(&source).then_some(*bounds),
            Self::Words { layout, pieces } => {
                let at = layout.position_for_index(starting(pieces, source)?)?;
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

    /// What of the source is at `position`, or the nearest to it, and its row: on its line first,
    /// then beside. `top` says where the top of a row is now, none when it is not laid out.
    pub fn at(
        &self,
        position: Point<Pixels>,
        top: impl Fn(usize) -> Option<Pixels>,
    ) -> Option<(usize, Spot)> {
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
        let (_, row, trace, then) = nearest?;
        Some((row, trace.spot(then)?))
    }

    /// The row of the text nearest to `position`, on its line first, and the point of the text
    /// nearest to it: where a press beside a block falls in it.
    pub fn near(
        &self,
        position: Point<Pixels>,
        top: impl Fn(usize) -> Option<Pixels>,
    ) -> Option<(usize, Point<Pixels>)> {
        let rows = self.0.borrow();
        let placed = rows.iter().filter_map(|(&ix, row)| {
            let by = point(px(0.), top(ix)? - row.top);
            let bounds = row.traces.iter().map(move |trace| trace.bounds() + by);
            Some(bounds.map(move |bounds| (ix, bounds)))
        });
        let nearest = placed.flatten().min_by(|a, b| {
            let away = |(ix, bounds): &(usize, Bounds<Pixels>)| (distance(*bounds, position), *ix);
            away(a).partial_cmp(&away(b)).unwrap_or(Ordering::Equal)
        });
        let (row, bounds) = nearest?;
        // On the text, not on its edge: what hears it there is the text.
        let on = |at: Pixels, from: Pixels, to: Pixels| at.min(to - px(1.)).max(from + px(1.));
        let at = point(
            on(position.x, bounds.left(), bounds.right()),
            on(position.y, bounds.top(), bounds.bottom()),
        );
        Some((row, at))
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
pub fn distance(bounds: Bounds<Pixels>, position: Point<Pixels>) -> (f32, f32) {
    let away = |at: Pixels, from: Pixels, to: Pixels| {
        let (before, after) = (f32::from(from - at), f32::from(at - to));
        before.max(after).max(0.)
    };
    (
        away(position.y, bounds.top(), bounds.bottom()),
        away(position.x, bounds.left(), bounds.right()),
    )
}

/// Where a passage starts: its row, how far down from the row's top, how far from the page's left
/// edge its first letter is, and how high its first line is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    pub row: usize,
    pub down: Pixels,
    pub left: Pixels,
    pub line: Pixels,
}

/// What a passage covers of a row: down to where from the row's top, and from how far of the page's
/// left edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cover {
    pub bottom: Pixels,
    pub left: Pixels,
}

/// The most of a thing taken whole (code, an image) that is its first line.
const HEAD: Pixels = px(48.);

/// What is selected stands there under this name: it is no thread's.
pub const SELECTED: &str = "selected";

/// Where the passages of the note's threads start, as last laid out, by thread.
#[derive(Clone, Default)]
pub struct Stands(Rc<RefCell<Standing>>);

#[derive(Default)]
struct Standing {
    /// The tops of the rows being laid out.
    tops: HashMap<usize, Pixels>,
    stands: HashMap<String, Stand>,
    /// What each passage covers of the rows it is in.
    covers: HashMap<String, HashMap<usize, Cover>>,
    /// Where the page is, and the passage kept in its place there: how far from its top.
    page: Bounds<Pixels>,
    held: Option<(String, Pixels)>,
}

impl Stands {
    /// Another note is shown.
    pub fn clear(&self) {
        let mut standing = self.0.borrow_mut();
        standing.stands.clear();
        standing.covers.clear();
    }

    /// The page is laid out in `page`.
    pub fn in_page(&self, page: Bounds<Pixels>) {
        self.0.borrow_mut().page = page;
    }

    /// The passage of `thread` is kept `down` from the page's top, whatever the lines above it
    /// become, until it is let go.
    pub fn hold(&self, thread: &str, down: Pixels) {
        self.0.borrow_mut().held = Some((thread.to_string(), down));
    }

    pub fn let_go(&self) {
        self.0.borrow_mut().held = None;
    }

    /// Nothing is selected any more.
    pub fn forget(&self, name: &str) {
        let mut standing = self.0.borrow_mut();
        standing.stands.remove(name);
        standing.covers.remove(name);
    }

    /// What stood as `from` is `to` from now on.
    pub fn rename(&self, from: &str, to: &str) {
        let mut standing = self.0.borrow_mut();
        if let Some(stand) = standing.stands.remove(from) {
            standing.stands.insert(to.to_string(), stand);
        }
        if let Some(covers) = standing.covers.remove(from) {
            standing.covers.insert(to.to_string(), covers);
        }
    }

    /// Where the passage of `thread` was last laid out.
    pub fn of(&self, thread: &str) -> Option<Stand> {
        self.0.borrow().stands.get(thread).copied()
    }

    /// What the passage of `thread` covers of the row `row`, as last laid out.
    pub fn cover(&self, thread: &str, row: usize) -> Option<Cover> {
        self.0.borrow().covers.get(thread)?.get(&row).copied()
    }

    /// The row `row` is laid out from `top`. What stood in it is found again, unless its block is
    /// being edited (`held`): its passages stay where they were read.
    fn begin(&self, row: usize, top: Pixels, held: bool) {
        let mut standing = self.0.borrow_mut();
        standing.tops.insert(row, top);
        if !held {
            standing.stands.retain(|_, stand| stand.row != row);
            standing.covers.retain(|_, rows| {
                rows.remove(&row);
                !rows.is_empty()
            });
        }
    }

    /// The passage of `thread` covers `rect` too, in the row `row`.
    fn covers(&self, thread: &str, row: usize, rect: Bounds<Pixels>) {
        let mut standing = self.0.borrow_mut();
        let Some(from) = standing.tops.get(&row).copied() else {
            return;
        };
        let mut cover = Cover {
            bottom: rect.bottom() - from,
            left: rect.left() - standing.page.left(),
        };
        let rows = standing.covers.entry(thread.to_string()).or_default();
        if let Some(was) = rows.get(&row) {
            cover.bottom = cover.bottom.max(was.bottom);
            cover.left = cover.left.min(was.left);
        }
        rows.insert(row, cover);
    }

    /// The passage of `thread` starts at `at`, in the row `row`, by a line `line` high. Held elsewhere,
    /// the list is asked to scroll by as much: it lays its rows out again within the same frame.
    fn put(
        &self,
        thread: &str,
        row: usize,
        (at, line): (Point<Pixels>, Pixels),
        window: &mut Window,
    ) {
        let mut standing = self.0.borrow_mut();
        if let Some(top) = standing.tops.get(&row).copied() {
            let stand = Stand {
                row,
                down: at.y - top,
                left: at.x - standing.page.left(),
                line,
            };
            standing.stands.insert(thread.to_string(), stand);
        }
        if let Some((held, down)) = &standing.held
            && held == thread
            && let Some(asked) = shown_for(standing.page, at.y - standing.page.top() - *down)
        {
            window.request_autoscroll(asked);
        }
    }
}

/// What a list as large as `page` is asked to show for it to scroll by `by`: just past its foot, or
/// just above its top. None for less than a pixel's half.
fn shown_for(page: Bounds<Pixels>, by: Pixels) -> Option<Bounds<Pixels>> {
    if by.abs() < px(0.5) {
        return None;
    }
    let line = size(px(1.), px(1.));
    let y = match by > px(0.) {
        true => page.bottom() + by - line.height,
        false => page.top() + by,
    };
    Some(Bounds::new(point(page.left(), y), line))
}

/// The passage of a thread, written at `at`, and whether the thread is open.
pub struct Marked {
    pub thread: String,
    pub at: Range<usize>,
    pub open: bool,
}

/// The inks of a commented passage: the text's own, never a state's colour. Its ground and the
/// line under it, the thread closed, then open.
#[derive(Clone, Copy)]
pub struct Inks {
    pub closed: (Hsla, Hsla),
    pub open: (Hsla, Hsla),
}

impl Inks {
    /// Quiet, apart from the marks of what changed, of a search and of a selection.
    pub fn new(p: &Palette) -> Self {
        Self {
            closed: (p.text.opacity(0.07), p.text.opacity(0.28)),
            open: (p.text.opacity(0.17), p.text),
        }
    }

    pub fn of(&self, open: bool) -> (Hsla, Hsla) {
        if open { self.open } else { self.closed }
    }
}

/// Draws a commented passage over `rect`, one line of it: its ground, and the line under it.
pub fn commented(rect: Bounds<Pixels>, (ground, line): (Hsla, Hsla), window: &mut Window) {
    window.paint_quad(fill(rect, ground));
    let foot = point(rect.left(), rect.bottom() - UNDER);
    let under = Bounds::from_corners(foot, rect.bottom_right());
    window.paint_quad(fill(under, line));
}

/// How high the line under a commented passage is.
const UNDER: Pixels = px(2.);

/// What the texts of a page's row are drawn with, for a selection to be made in them.
pub struct Picks {
    pub traces: Traces,
    /// The row, and where the block it draws is written.
    pub row: usize,
    pub block: Range<usize>,
    /// What is selected of the source, and the ink over it.
    pub selected: Option<Range<usize>>,
    pub ink: Hsla,
    /// The commented passages of the row.
    pub marks: Vec<Marked>,
    pub inks: Inks,
    pub stands: Stands,
}

/// A layer as large as the row `row`, painted before all it holds: its texts are laid out and
/// painted anew. `held` while its block is being edited.
pub fn begins(traces: Traces, stands: Stands, row: usize, held: bool) -> impl IntoElement {
    layer(
        move |bounds, _| stands.begin(row, bounds.top(), held),
        move |bounds, _| traces.begin(row, bounds.top()),
    )
}

/// A layer over a text laid out as `layout`: it leaves its place, and draws what is selected of
/// it.
pub fn over_words(picks: Rc<Picks>, layout: ZoomLayout, pieces: Pieces) -> impl IntoElement {
    let marks = picks.marks.iter();
    let marks: Rc<[_]> = marks.map(|mark| selected(&pieces, &mark.at)).collect();
    let starts = picks.marks.iter();
    let starts: Vec<_> = starts
        .map(|mark| starting(&pieces, mark.at.start))
        .collect();
    let chosen = picks.selected.as_ref();
    let taken = chosen.map(|source| selected(&pieces, source));
    let chosen = chosen.and_then(|source| starting(&pieces, source.start));
    let (placed, places, covers) = (picks.clone(), layout.clone(), marks.clone());
    layer(
        move |_, window| {
            let names = placed.marks.iter().map(|mark| mark.thread.as_str());
            let taken = taken.iter().map(|ranges| (SELECTED, ranges));
            for (name, ranges) in names.zip(covers.iter()).chain(taken) {
                for rect in ranges.iter().flat_map(|range| covered(&places, range)) {
                    placed.stands.covers(name, placed.row, rect);
                }
            }
            let marks = placed.marks.iter().map(|mark| mark.thread.as_str());
            for (name, start) in marks.zip(starts).chain([(SELECTED, chosen)]) {
                if let Some(at) = start.and_then(|ix| starts_at(&places, ix)) {
                    let line = (at, places.line_height());
                    placed.stands.put(name, placed.row, line, window);
                }
            }
        },
        move |_, window| {
            for (mark, ranges) in picks.marks.iter().zip(marks.iter()) {
                let inks = picks.inks.of(mark.open);
                for rect in ranges.iter().flat_map(|range| covered(&layout, range)) {
                    commented(rect, inks, window);
                }
            }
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
        },
    )
}

/// The same over what is taken whole, written at `at`.
pub fn over_thing(picks: Rc<Picks>, at: Range<usize>) -> impl IntoElement {
    let taken =
        |source: &Range<usize>, at: &Range<usize>| source.start < at.end && at.start < source.end;
    let (placed, thing) = (picks.clone(), at.clone());
    layer(
        move |bounds, window| {
            let marks = placed.marks.iter();
            let marks = marks.map(|mark| (mark.thread.as_str(), &mark.at));
            let chosen = placed.selected.iter().map(|at| (SELECTED, at));
            for (name, at) in marks.chain(chosen).filter(|&(_, at)| taken(at, &thing)) {
                placed.stands.covers(name, placed.row, bounds);
                if thing.contains(&at.start) {
                    let line = (bounds.origin, bounds.size.height.min(HEAD));
                    placed.stands.put(name, placed.row, line, window);
                }
            }
        },
        move |bounds, window| {
            for mark in picks.marks.iter().filter(|mark| taken(&mark.at, &at)) {
                let (_, line) = picks.inks.of(mark.open);
                let edge = outline(bounds, line, BorderStyle::Solid);
                window.paint_quad(edge.corner_radii(px(6.)));
            }
            if picks
                .selected
                .as_ref()
                .is_some_and(|source| taken(source, &at))
            {
                window.paint_quad(fill(bounds, picks.ink));
            }
            picks.traces.push(picks.row, Trace::Thing { bounds, at });
        },
    )
}

/// As large as what holds it, over it, hearing nothing of the pointer: `place` as it is laid out,
/// `paint` as it is painted.
fn layer(
    place: impl FnOnce(Bounds<Pixels>, &mut Window) + 'static,
    paint: impl FnOnce(Bounds<Pixels>, &mut Window) + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, window, _| place(bounds, window),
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

/// Which character of a laid out text is written at `source`.
fn starting(pieces: &[(Range<usize>, Origin)], source: usize) -> Option<usize> {
    let mut pieces = pieces.iter();
    pieces.find_map(|(range, origin)| Some(range.start + origin.find(range.len(), source)?))
}

/// Where the character at `index` is drawn. Where a line wraps, a place is the end of the line
/// above: the first word below starts there.
fn starts_at(layout: &ZoomLayout, index: usize) -> Option<Point<Pixels>> {
    let at = layout.position_for_index(index)?;
    layout.caret(index, Some(at.y + layout.line_height()))
}

/// The rectangles `range` of a laid out text covers, line by line.
fn covered(layout: &ZoomLayout, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let (bounds, high) = (layout.bounds(), layout.line_height());
    let Some(start) = starts_at(layout, range.start) else {
        return Vec::new();
    };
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
    use super::{distance, selected, shown_for};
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
    fn a_list_is_asked_to_scroll_by_what_a_passage_moved() {
        let page = Bounds::new(point(px(0.), px(44.)), size(px(800.), px(600.)));
        assert_eq!(shown_for(page, px(0.3)), None);
        // Past the foot: the list brings its bottom there.
        let below = shown_for(page, px(25.)).unwrap();
        assert_eq!(below.bottom() - page.bottom(), px(25.));
        assert!(below.top() > page.top());
        let above = shown_for(page, px(-25.)).unwrap();
        assert_eq!(above.top() - page.top(), px(-25.));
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
