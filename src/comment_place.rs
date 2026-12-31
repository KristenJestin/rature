//! Where a thread stands, free of GPUI's elements: to the right of the page's column where there is
//! room for it as the page is, else over the text, just under its passage or just above it. The text
//! never gives way to it, only to the list of the note's threads.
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
/// The least height sought for a thread over the text, for what is typed in it to grow, and the one
/// it always has: its field, two lines high, and what is around it.
const NEED: f32 = 220.;
const FIELD: f32 = 160.;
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

    /// The left edge and the width of a thread over the text, its passage starting at `left`: within
    /// the text, the column's right edge at `edge`.
    pub fn over(&self, edge: f32, left: f32) -> (f32, f32) {
        let from = edge - self.column.min(self.wide) + MARGIN;
        let to = edge - MARGIN;
        let wide = CARD.1.min(to - from).max(0.);
        (left.min(to - wide).max(from), wide)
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

/// Where a thread over the text is, against its passage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Above,
    Under,
}

/// A page `high` pixels high, and where the passage of a thread over its text starts and ends in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Around {
    pub high: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Around {
    /// The most a thread takes of the page.
    fn whole(&self) -> f32 {
        (self.high - TOP - FOOT).max(0.)
    }

    /// How high the room on `side` of the passage is.
    fn free(&self, side: Side) -> f32 {
        let free = match side {
            Side::Above => self.top - NEAR - TOP,
            Side::Under => self.high - FOOT - self.bottom - NEAR,
        };
        free.clamp(0., self.whole())
    }

    fn larger(&self) -> Side {
        match self.free(Side::Under) >= self.free(Side::Above) {
            true => Side::Under,
            false => Side::Above,
        }
    }

    /// The side the thread was on, while there is room enough there: it does not jump as it grows.
    fn stays(&self, was: Option<Side>) -> Option<Side> {
        was.filter(|side| self.free(*side) >= NEED)
    }

    /// The most height of a thread that was on the side `was`: what it has more scrolls in it.
    pub fn most(&self, was: Option<Side>) -> f32 {
        let side = self.stays(was).unwrap_or(self.larger());
        self.free(side).max(FIELD).min(self.whole())
    }

    /// The side of a thread `tall` pixels high, which grows as it is typed in (`grows`): under the
    /// passage if it has the room, else above it, else where there is the most.
    pub fn side(&self, was: Option<Side>, tall: f32, grows: bool) -> Side {
        let need = if grows { tall.max(NEED) } else { tall };
        let fits = |side: &Side| self.free(*side) >= need;
        self.stays(was)
            .or_else(|| [Side::Under, Side::Above].into_iter().find(fits))
            .unwrap_or(self.larger())
    }

    /// Where a thread `tall` pixels high starts, on `side`: always within the page.
    pub fn y(&self, side: Side, tall: f32) -> f32 {
        let y = match side {
            Side::Above => self.top - NEAR - tall,
            Side::Under => self.bottom + NEAR,
        };
        y.min(self.high - FOOT - tall).max(TOP)
    }

    /// Where the passage has to start to be seen whole with its thread: where it is if it can. One
    /// too high for both stays too. `rest` is what is left to scroll under the page.
    pub fn brought(&self, rest: f32) -> f32 {
        let tall = self.bottom - self.top;
        let lowest = self.high - FOOT - NEED - NEAR - tall;
        if lowest < TOP {
            return self.top;
        }
        let top = if self.top < 0. {
            TOP
        } else if self.bottom > self.high {
            self.high - FOOT - tall
        } else {
            self.top
        };
        let bottom = top + tall;
        let there = Self {
            top,
            bottom,
            ..*self
        };
        if there.free(there.larger()) >= NEED {
            top
        } else if self.top - lowest <= rest {
            lowest
        } else {
            // At the end of the note, the room is made above it.
            TOP + NEED + NEAR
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
                let (x, across) = room.over(edge, left);
                assert!(x >= edge - COLUMN.min(room.wide) + MARGIN, "{wide}");
                assert!(x + across <= edge - MARGIN, "{wide}");
            }
        }
        let narrow = room(640.);
        assert_eq!(narrow.over(narrow.edge(), 100.), (100., 340.));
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

    fn around(high: f32, top: f32, bottom: f32) -> Around {
        Around { high, top, bottom }
    }

    #[test]
    fn a_thread_is_under_its_passage_else_above_it() {
        let high_up = around(700., 100., 126.);
        assert_eq!(high_up.side(None, 300., false), Side::Under);
        assert_eq!(high_up.y(Side::Under, 300.), 132.);
        let low = around(700., 600., 626.);
        assert_eq!(low.side(None, 300., false), Side::Above);
        assert_eq!(low.y(Side::Above, 300.), 294.);
        // A few words have the room under it, not the field that is typed in.
        let near = around(700., 500., 526.);
        assert_eq!(near.side(None, 100., false), Side::Under);
        assert_eq!(near.side(None, 100., true), Side::Above);
    }

    #[test]
    fn a_thread_that_grows_stays_on_its_side() {
        let middle = around(700., 400., 426.);
        assert_eq!(middle.side(None, 200., true), Side::Under);
        assert_eq!(middle.most(Some(Side::Under)), 256.);
        assert_eq!(middle.side(Some(Side::Under), 256., true), Side::Under);
        // Once the page scrolled, it has no more room there.
        let lower = around(700., 460., 486.);
        assert_eq!(lower.side(Some(Side::Under), 256., true), Side::Above);
    }

    #[test]
    fn a_thread_never_covers_a_passage_brought_in_sight() {
        for high in [320, 500, 700, 1000] {
            for tall in [26, 78, 200] {
                for top in -4..high {
                    let at = |top: f32| around(high as f32, top, top + tall as f32);
                    let passage = at(at(top as f32).brought(f32::MAX));
                    if at(0.).high < tall as f32 + NEED + NEAR + TOP + FOOT {
                        assert_eq!(passage.top, top as f32, "too high for both");
                        continue;
                    }
                    assert!(passage.top >= 0. && passage.bottom <= passage.high);
                    for (most, grows) in [(120f32, false), (180., true), (2000., true)] {
                        let most = most.min(passage.most(None));
                        assert!(most >= NEED.min(120.));
                        let side = passage.side(None, most, grows);
                        let y = passage.y(side, most);
                        assert!(y >= TOP && y + most <= passage.high - FOOT, "{passage:?}");
                        assert!(
                            y >= passage.bottom || y + most <= passage.top,
                            "{passage:?}: {y}, {most}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_passage_with_room_for_its_thread_does_not_move() {
        for top in 0..674 {
            let passage = around(700., top as f32, top as f32 + 26.);
            assert_eq!(passage.brought(0.), passage.top);
        }
        let cut = around(700., 690., 716.);
        assert_eq!(cut.brought(f32::MAX), 662.);
        // No room for both where it is.
        let middle = around(400., 180., 206.);
        assert_eq!(middle.brought(f32::MAX), 136.);
        assert_eq!(middle.brought(10.), 234., "at the end of the note");
    }

    #[test]
    fn a_thread_stays_in_the_page_once_its_passage_left_it() {
        let gone_up = around(700., -1e6, -1e6);
        assert_eq!(gone_up.side(Some(Side::Above), 300., true), Side::Under);
        assert_eq!(gone_up.y(Side::Under, 300.), TOP);
        let gone_down = around(700., 1e6, 1e6);
        assert_eq!(gone_down.side(Some(Side::Under), 300., true), Side::Above);
        assert_eq!(gone_down.y(Side::Above, 300.), 388.);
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
