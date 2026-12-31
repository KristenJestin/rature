//! Where a thread stands, free of GPUI's elements: to the right of the page's column where there is
//! room for it as the page is, else over the text: just under its passage or just above it where it
//! fits whole, else over the passage, under its first line. The text never gives way to it, only to
//! the list of the note's threads. And how far down the page the bar of a selection is.
//!
//! All is in pixels from the page's top left corner, the page being the window less the tree. The
//! column is known by its right edge: going left for the list, it slides as it is to the page's own
//! left edge, then gets narrower.

use std::ops::Range;

/// How wide a thread is beside the text, at least and at most. Over the text, it is at most as wide.
const CARD: (f32, f32) = (288., 340.);
/// The column's margins, which a thread over the text leaves free.
const MARGIN: f32 = 32.;
/// How far from its passage a thread over the text is.
const NEAR: f32 = 6.;
/// How far a thread stays from the page's top and foot.
const TOP: f32 = 8.;
const FOOT: f32 = 12.;
/// The least the bar of a selection stays from the page's edges.
pub const EDGE: f32 = 4.;
/// The room sought for what is typed in a thread to grow: four lines.
const GROWS: f32 = 80.;
/// How much of its messages a thread short of room still shows, at most: about nine lines.
const SAID: f32 = 180.;
/// How high the field of a message is, at least and at most, and what stands around it in a thread:
/// who signs, the buttons.
pub const FIELD: (f32, f32) = (58., 260.);
const AROUND_FIELD: f32 = 96.;
/// How much a height may be short of another by its rounding to pixels.
const EVEN: f32 = 1.;
/// The narrowest the column gets: 416 px of text between its margins.
const LEAST: f32 = 480.;
/// The room between the column and a thread, the window's edge included.
const GAP: f32 = 16.;
/// How wide the list of the note's threads is.
pub const LIST: f32 = 360.;
/// How far from the column's right edge a thread is drawn.
pub const BESIDE: f32 = 4.;

/// A page: how wide it is, and how wide its column may be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub wide: f32,
    pub column: f32,
}

impl Room {
    fn least(&self) -> f32 {
        LEAST.min(self.column)
    }

    /// The column's right edge, nothing beside it.
    pub fn edge(&self) -> f32 {
        (self.wide + self.column.min(self.wide)) / 2.
    }

    /// Whether a thread has its place beside the column: over the text otherwise.
    pub fn is_beside(&self) -> bool {
        self.wide - self.edge() >= CARD.0 + GAP
    }

    /// How wide the thread beside the column is.
    pub fn card(&self) -> f32 {
        (self.wide - self.edge() - GAP).clamp(CARD.0, CARD.1)
    }

    /// How wide the thread is, beside the column or over the text.
    pub fn across(&self) -> f32 {
        match self.is_beside() {
            true => self.card() - BESIDE,
            false => {
                let text = self.column.min(self.wide) - 2. * MARGIN;
                CARD.1.min(text).max(0.)
            }
        }
    }

    /// The left edge of a thread over the text, its passage starting at `left`: within the text,
    /// the column's right edge at `edge`.
    pub fn over(&self, edge: f32, left: f32) -> f32 {
        let from = edge - self.column.min(self.wide) + MARGIN;
        let to = edge - MARGIN;
        left.min(to - self.across()).max(from)
    }

    /// How far left the column's right edge goes for the list, which is over the page when that is
    /// too narrow.
    pub fn for_list(&self) -> f32 {
        let left = self.wide - LIST;
        match left >= self.least() {
            true => (self.edge() - left).max(0.),
            false => 0.,
        }
    }

    /// What is left out on the right of the page for its column, always in the middle of the rest,
    /// to have its right edge `given` left of its own place.
    pub fn taken(&self, given: f32) -> f32 {
        let edge = self.edge() - given;
        let rest = match edge >= self.column {
            true => 2. * edge - self.column,
            false => edge,
        };
        (self.wide - rest).max(0.)
    }
}

/// How high a thread is with nothing of it to be scrolled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tall {
    /// Its messages.
    pub said: f32,
    /// What is under them, the thread's edges included.
    pub foot: f32,
    /// A message is typed in it, with this much under its field for the answers that wait.
    pub typed: Option<f32>,
}

impl Tall {
    fn whole(&self) -> f32 {
        self.said + self.foot
    }

    /// The room it is given a side for: all of it, and for what is typed in it to grow.
    fn need(&self) -> f32 {
        self.whole() + self.typed.map_or(0., |_| GROWS)
    }

    /// The least it is to be read and answered: some of its messages, and its field at its lowest.
    /// The same however much is typed.
    fn least(&self) -> f32 {
        let foot = self.typed.map(|waiting| AROUND_FIELD + waiting + FIELD.0);
        self.said.min(SAID) + foot.unwrap_or(self.foot)
    }

    /// How high the field gets in a thread at most `most` high, some of its messages still seen.
    pub fn field(&self, most: f32) -> f32 {
        let around = AROUND_FIELD + self.typed.unwrap_or(0.) + self.said.min(SAID);
        (most - around).clamp(FIELD.0, FIELD.1)
    }
}

/// Where a thread over the text is, against its passage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Above,
    Under,
    /// Under its first line in sight, over the rest.
    Over,
}

/// A page `high` pixels high, where the passage of a thread over its text starts and ends in it, and
/// how high the passage's first line is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Around {
    pub high: f32,
    pub top: f32,
    pub bottom: f32,
    pub line: f32,
}

impl Around {
    /// The same, the page scrolled for the passage to start at `top`.
    pub fn at(&self, top: f32) -> Self {
        Self {
            top,
            bottom: top + self.bottom - self.top,
            ..*self
        }
    }

    /// Where the passage's first line in sight ends. The passage going up out of the page, a line's
    /// height of it is left at the top, so that the thread goes with it rather than by lines.
    fn first(&self) -> f32 {
        (self.top.max(0.) + self.line).min(self.bottom)
    }

    /// The most a thread takes of the page.
    fn whole(&self) -> f32 {
        (self.high - TOP - FOOT).max(0.)
    }

    /// How high the room on `side` of the passage is.
    fn free(&self, side: Side) -> f32 {
        let free = match side {
            Side::Above => self.top - NEAR - TOP,
            Side::Under => self.high - FOOT - self.bottom - NEAR,
            Side::Over => self.high - FOOT - self.first() - NEAR,
        };
        free.clamp(0., self.whole())
    }

    /// Whether `side` has room for a thread `tall` high, or as high as the page lets it be.
    fn has(&self, side: Side, tall: f32) -> bool {
        self.free(side) + EVEN >= tall.min(self.whole())
    }

    /// The least height of a thread: in a low window, no more than leaves a line of its passage.
    fn least(&self, tall: &Tall) -> f32 {
        let left = self.whole() - self.line - NEAR;
        tall.least().min(left.max(AROUND_FIELD + FIELD.0))
    }

    /// The most height of a thread on `side`: what it has more scrolls in it.
    pub fn most(&self, side: Side, tall: &Tall) -> f32 {
        self.free(side).max(self.least(tall)).min(self.whole())
    }

    /// The side of a thread: where it was (`was`) while it fits there, or, as a message is typed in
    /// it, while it can be read there, so that it does not jump as it grows. Else under the passage if
    /// it fits whole, else above it, else over it, under its first line. Where that is too low to
    /// read it, at the end of a note, above the passage if it can be read there.
    pub fn side(&self, was: Option<Side>, tall: &Tall) -> Side {
        let keeps = match tall.typed {
            Some(_) => self.least(tall),
            None => tall.whole(),
        };
        let fits = |side: &Side| self.has(*side, tall.need());
        let least = |side: &Side| self.has(*side, self.least(tall));
        was.filter(|side| self.has(*side, keeps))
            .or_else(|| [Side::Under, Side::Above].into_iter().find(fits))
            .or_else(|| [Side::Over, Side::Above].into_iter().find(least))
            .unwrap_or(Side::Over)
    }

    /// Where a thread `tall` pixels high starts, on `side`: always within the page.
    pub fn y(&self, side: Side, tall: f32) -> f32 {
        let y = match side {
            Side::Above => self.top - NEAR - tall,
            Side::Under => self.bottom + NEAR,
            Side::Over => self.first() + NEAR,
        };
        y.min(self.high - FOOT - tall).max(TOP)
    }

    /// Where the bar of what can be done with this passage, selected, starts, `tall` pixels high:
    /// above its first line, else under its last one, with which it goes out of the page. With room
    /// for neither, at the top of the page, over the passage.
    pub fn bar(&self, tall: f32) -> f32 {
        let (above, under) = (self.top - NEAR - tall, self.bottom + NEAR);
        if above >= EDGE {
            above
        } else if under + tall <= self.high - EDGE {
            under
        } else {
            EDGE
        }
    }

    /// Where the passage has to start for its thread to have the height it needs: where it is if it
    /// can, else just high enough, the passage whole beside its thread when the page holds both, its
    /// first line when not. `rest` is what is left to scroll under the page.
    pub fn brought(&self, tall: &Tall, rest: f32) -> f32 {
        let need = tall.need().min(self.whole());
        let high = self.bottom - self.top;
        let both = TOP + need + NEAR + high + FOOT <= self.high;
        let shown = if both { high } else { self.line.min(high) };
        let top = if self.top < 0. {
            TOP
        } else if self.top + shown > self.high {
            self.high - FOOT - shown
        } else {
            self.top
        };
        let there = self.at(top);
        let sides = [Side::Under, Side::Above, Side::Over];
        if sides.into_iter().any(|side| there.has(side, need)) {
            return top;
        }
        let lowest = (self.high - FOOT - need - NEAR - shown).max(TOP).min(top);
        if self.top - lowest <= rest {
            lowest
        } else if both {
            // At the end of the note, the room is made above it.
            TOP + need + NEAR
        } else {
            (self.top - rest.max(0.)).max(lowest)
        }
    }
}

/// What two versions of a text have in common at their start and at their end: where a passage is
/// in the second until it is looked for.
pub struct Kept {
    head: usize,
    tail: usize,
    /// How long each is.
    old: usize,
    new: usize,
}

impl Kept {
    pub fn between(old: &str, new: &str) -> Self {
        let (old, new) = (old.as_bytes(), new.as_bytes());
        let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let back = old.iter().rev().zip(new.iter().rev());
        Self {
            head,
            tail: back.take_while(|(a, b)| a == b).count(),
            old: old.len(),
            new: new.len(),
        }
    }

    /// What the part `at` of the first became, when only what is before it or after it changed.
    pub fn of(&self, at: &Range<usize>) -> Option<Range<usize>> {
        if at.end <= self.head {
            return Some(at.clone());
        }
        if self.old - at.start > self.tail {
            return None;
        }
        let from_end = |place: usize| self.new - (self.old - place);
        Some(from_end(at.start)..from_end(at.end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLUMN: f32 = 760.;

    fn room(wide: f32) -> Room {
        Room {
            wide,
            column: COLUMN,
        }
    }

    /// The column once the list is open: its left edge and its right one.
    fn column(wide: f32) -> (f32, f32) {
        let room = room(wide);
        let list = wide - room.taken(room.for_list());
        let column = COLUMN.min(list);
        ((list - column) / 2., (list + column) / 2.)
    }

    #[test]
    fn a_thread_is_beside_the_column_where_there_is_room_as_it_is() {
        assert!(!room(1367.).is_beside());
        for wide in 1368..2600 {
            let room = room(wide as f32);
            assert!(room.is_beside(), "{wide}");
            assert!(room.edge() + room.card() <= room.wide - GAP, "{wide}");
        }
    }

    #[test]
    fn a_thread_over_the_text_stays_within_it() {
        for wide in 320..1368 {
            let room = room(wide as f32);
            let edge = room.edge();
            for left in [0., 40., 300., 700., 1300.] {
                let (x, across) = (room.over(edge, left), room.across());
                assert!(x >= edge - COLUMN.min(room.wide) + MARGIN, "{wide}");
                assert!(x + across <= edge - MARGIN, "{wide}");
            }
        }
        let narrow = room(640.);
        assert_eq!(narrow.over(narrow.edge(), 100.), 100.);
        assert_eq!(narrow.across(), 340.);
    }

    #[test]
    fn the_column_slides_as_it_is_for_the_list_then_narrows() {
        assert_eq!(column(1480.), (360., 1120.));
        assert_eq!(column(1120.), (0., 760.));
        let (left, right) = column(1200.);
        assert_eq!(right - left, 760.);
        assert!(left > 0. && left < (1200. - 760.) / 2.);
        assert_eq!(column(1000.), (0., 640.));
    }

    /// A passage of lines 26 pixels high.
    fn around(high: f32, top: f32, bottom: f32) -> Around {
        Around {
            high,
            top,
            bottom,
            line: 26.,
        }
    }

    /// A thread read, its messages `said` high.
    fn read(said: f32) -> Tall {
        Tall {
            said,
            foot: 56.,
            typed: None,
        }
    }

    /// The same, a message `text` high being typed in it.
    fn typed(said: f32, text: f32) -> Tall {
        Tall {
            said,
            foot: AROUND_FIELD + text.clamp(FIELD.0, FIELD.1),
            typed: Some(0.),
        }
    }

    /// Where a thread just opened is: its side, its top and its height, the page scrolled for it.
    fn opened(passage: &Around, tall: &Tall, rest: f32) -> (Around, Side, f32, f32) {
        let passage = passage.at(passage.brought(tall, rest));
        let side = passage.side(None, tall);
        let high = tall.whole().min(passage.most(side, tall));
        (passage, side, passage.y(side, high), high)
    }

    #[test]
    fn a_thread_is_under_its_passage_else_above_it() {
        let tall = read(244.);
        let high_up = around(700., 100., 126.);
        assert_eq!(high_up.side(None, &tall), Side::Under);
        assert_eq!(high_up.y(Side::Under, 300.), 132.);
        let low = around(700., 600., 626.);
        assert_eq!(low.side(None, &tall), Side::Above);
        assert_eq!(low.y(Side::Above, 300.), 294.);
        // A few words have the room under it, not the field that is typed in.
        let near = around(700., 500., 526.);
        assert_eq!(near.side(None, &read(44.)), Side::Under);
        assert_eq!(near.side(None, &typed(0., 0.)), Side::Above);
    }

    #[test]
    fn a_thread_whole_on_neither_side_is_over_its_passage_under_its_first_line() {
        // 220 px above it, almost nothing under it.
        let passage = around(700., 234., 680.);
        let tall = read(300.);
        let (there, side, y, high) = opened(&passage, &tall, 0.);
        assert_eq!((there.top, side), (234., Side::Over));
        assert_eq!((y, high), (234. + 26. + NEAR, 356.));
        // One whole above it covers nothing.
        assert_eq!(opened(&passage, &read(150.), 0.).1, Side::Above);
        // Too low for its height: the page scrolls just enough.
        let low = around(700., 300., 900.);
        let (there, side, y, high) = opened(&low, &read(400.), f32::MAX);
        assert_eq!((side, high), (Side::Over, 456.));
        assert_eq!(y, there.top + 26. + NEAR);
        assert_eq!(y + high, 700. - FOOT);
    }

    #[test]
    fn a_thread_grows_for_the_answers_that_come() {
        let passage = around(700., 60., 500.);
        let few = read(70.);
        assert_eq!(passage.side(None, &few), Side::Under);
        let more = read(400.);
        let side = passage.side(Some(Side::Under), &more);
        assert_eq!(side, Side::Over);
        assert!(passage.most(side, &more) >= more.whole());
    }

    #[test]
    fn a_thread_typed_in_stays_on_its_side_its_messages_still_seen() {
        for top in (0..700).step_by(10) {
            for high in [26., 100., 400.] {
                for said in [0., 60., 300., 2000.] {
                    let passage = around(700., top as f32, top as f32 + high);
                    let (there, side, ..) = opened(&passage, &typed(said, 0.), f32::MAX);
                    for text in (0..600).step_by(20) {
                        let tall = typed(said, text as f32);
                        assert_eq!(there.side(Some(side), &tall), side, "{there:?}, {tall:?}");
                        let most = there.most(side, &tall);
                        let left = most - AROUND_FIELD - tall.field(most);
                        assert!(left >= said.min(SAID) - EVEN, "{there:?}, {tall:?}: {left}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_thread_that_has_no_more_room_as_the_page_scrolls_changes_side() {
        let tall = typed(40., 0.);
        let middle = around(700., 400., 426.);
        let under = Some(Side::Under);
        assert_eq!(middle.side(under, &tall), Side::Under);
        let lower = around(700., 520., 546.);
        assert_eq!(lower.side(under, &tall), Side::Above);
        // Over a passage that goes up out of the page, it goes with it, never by a jump.
        let mut last = None;
        for by in 0..700 {
            let passage = around(700., 200. - by as f32, 640. - by as f32);
            let y = passage.y(Side::Over, 400.);
            assert!(last.is_none_or(|last: f32| last - y >= 0. && last - y <= 1.));
            last = Some(y);
        }
        assert_eq!(last, Some(TOP));
    }

    #[test]
    fn a_thread_opened_has_its_height_and_leaves_the_start_of_its_passage() {
        for high in [320, 500, 700, 1000] {
            for lines in [1., 3., 8., 60.] {
                for top in -4..high - 10 {
                    let top = top as f32;
                    let passage = around(high as f32, top, top + 26. * lines);
                    for tall in [
                        read(64.),
                        read(300.),
                        read(2000.),
                        typed(0., 0.),
                        typed(300., 0.),
                    ] {
                        let (there, side, y, given) = opened(&passage, &tall, f32::MAX);
                        let what =
                            format!("{passage:?}, {tall:?}: {there:?}, {side:?}, {y}, {given}");
                        assert!(y >= TOP && y + given <= there.high - FOOT, "{what}");
                        assert!(there.top >= 0., "{what}");
                        // All it needs, or all there is under a line at the top of the page.
                        let all = there.whole() - 26. - NEAR;
                        assert!(given + EVEN >= tall.whole().min(all), "{what}");
                        let shown = match side {
                            Side::Over => there.top + 26.,
                            _ => there.bottom,
                        };
                        assert!(y >= shown || y + given <= there.top, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn at_the_end_of_a_note_a_thread_is_still_read() {
        let tall = read(300.);
        // Whole above it, once the page is scrolled back.
        let (there, side, ..) = opened(&around(700., 340., 366.), &tall, 0.);
        assert_eq!((there.top, side), (TOP + 356. + NEAR, Side::Above));
        let (there, side, y, high) = opened(&around(420., 300., 326.), &tall, 10.);
        assert_eq!((there.top, side), (TOP + 356. + NEAR, Side::Above));
        assert_eq!((y, high), (TOP, 356.));
        // Whole nowhere: above it, with some of its messages, rather than over its start.
        let long = read(600.);
        let (there, side, y, high) = opened(&around(700., 450., 690.), &long, 0.);
        assert_eq!((there.top, side), (450., Side::Above));
        assert!(high >= long.least() && y + high <= there.top);
        // Nowhere to be read whole of its least: that much of it, over the passage's start.
        let (there, side, y, high) = opened(&around(420., 200., 400.), &long, 0.);
        assert_eq!((there.top, side), (200., Side::Over));
        assert_eq!((y + high, high), (420. - FOOT, long.least()));
    }

    #[test]
    fn a_passage_with_room_for_its_thread_does_not_move() {
        let tall = typed(0., 0.);
        for top in 0..674 {
            let passage = around(700., top as f32, top as f32 + 26.);
            assert_eq!(passage.brought(&tall, 0.), passage.top);
        }
        let cut = around(700., 690., 716.);
        assert_eq!(cut.brought(&tall, f32::MAX), 662.);
        // No room for both where it is.
        let middle = around(400., 180., 206.);
        assert_eq!(tall.need(), 234.);
        assert_eq!(middle.brought(&tall, f32::MAX), 122.);
        assert_eq!(middle.brought(&tall, 10.), 248., "at the end of the note");
    }

    #[test]
    fn a_thread_stays_in_the_page_once_its_passage_left_it() {
        let tall = typed(60., 80.);
        let gone_up = around(700., -1e6, -1e6);
        assert_eq!(gone_up.side(Some(Side::Above), &tall), Side::Under);
        assert_eq!(gone_up.y(Side::Under, 300.), TOP);
        let gone_down = around(700., 1e6, 1e6);
        assert_eq!(gone_down.side(Some(Side::Under), &tall), Side::Above);
        assert_eq!(gone_down.y(Side::Above, 300.), 388.);
    }

    #[test]
    fn the_bar_of_a_selection_is_above_it_else_under_it_else_at_the_top() {
        let bar = |top: f32, bottom: f32| around(700., top, bottom).bar(36.);
        assert_eq!(bar(300., 326.), 300. - NEAR - 36.);
        assert_eq!(bar(300., 2000.), 300. - NEAR - 36.);
        // At the top of the page, then gone up out of it.
        for top in [40., 0., -20., -200., -1e6] {
            assert_eq!(bar(top, top + 26.), top + 26. + NEAR, "{top}");
        }
        assert_eq!(bar(-1e6, 200.), 200. + NEAR);
        // Room neither above nor under it.
        for (top, bottom) in [(20., 690.), (-300., 660.), (-1e6, 1e6)] {
            assert_eq!(bar(top, bottom), EDGE, "{top}");
        }
        assert!(bar(1e6, 1e6) > 700., "not come to yet");
    }

    #[test]
    fn the_list_has_its_place_from_840() {
        assert_eq!(room(839.).for_list(), 0.);
        let at_840 = room(840.);
        assert_eq!(at_840.edge() - at_840.for_list(), 480.);
        assert_eq!(room(1480.).for_list(), 0.);
    }

    #[test]
    fn a_place_follows_what_changes_beside_it() {
        let (old, at) = ("one two three", 4..7);
        let place = |new: &str| {
            let at = Kept::between(old, new).of(&at);
            at.map(|at| new[at].to_string())
        };
        assert_eq!(place("one two four").as_deref(), Some("two"));
        assert_eq!(place("some one two three").as_deref(), Some("two"));
        assert_eq!(place("one too three"), None);
        assert_eq!(place(""), None);
        assert_eq!(Kept::between("aa", "aaa").of(&(0..2)), Some(0..2));
    }
}
