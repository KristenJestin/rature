//! Where a thread stands beside the text it is on, free of GPUI's elements: to the right of the
//! page's column, which gives way, then narrows, and never under it; under its block when the page
//! is too narrow for both.
//!
//! All is in pixels from the page's left edge, the page being the window less the tree. The column
//! is known by its right edge: going left, it slides as it is to the page's own left edge, then
//! gets narrower.

use std::ops::Range;

/// How wide a thread is beside the text, at least and at most.
const CARD: (f32, f32) = (288., 340.);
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

    /// Whether a thread has its place beside the column: under its block otherwise.
    pub fn is_beside(&self) -> bool {
        self.wide >= self.least() + CARD.0 + GAP
    }

    /// How wide the thread beside the column is.
    pub fn card(&self) -> f32 {
        let free = (self.wide - self.column) / 2. - GAP;
        free.clamp(CARD.0, CARD.1)
    }

    /// How far left the column's right edge goes for a thread.
    pub fn for_thread(&self) -> f32 {
        match self.is_beside() {
            true => (self.edge() - (self.wide - self.card() - GAP)).max(0.),
            false => 0.,
        }
    }

    /// How far left it goes for the list, which is over the page when that is too narrow.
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

    /// The column once a thread is open: its left edge and its right one.
    fn column(wide: f32) -> (f32, f32) {
        let room = room(wide);
        let list = wide - room.taken(room.for_thread());
        let column = COLUMN.min(list);
        ((list - column) / 2., (list + column) / 2.)
    }

    #[test]
    fn a_wide_page_keeps_its_column_where_it_is() {
        for wide in [1368., 1600., 2400.] {
            assert_eq!(room(wide).for_thread(), 0., "{wide}");
            assert_eq!(room(wide).taken(0.), 0., "{wide}");
        }
        assert!(room(1367.).for_thread() > 0.);
    }

    #[test]
    fn the_column_slides_as_it_is_then_narrows() {
        assert_eq!(column(1064.), (0., 760.));
        let (left, right) = column(1200.);
        assert_eq!(right - left, 760.);
        assert!(left > 0. && left < (1200. - 760.) / 2.);
        assert_eq!(column(1000.), (0., 696.));
        assert_eq!(column(784.), (0., 480.));
        assert!(!room(783.).is_beside());
        assert_eq!(room(783.).for_thread(), 0., "under its block: it stays");
    }

    #[test]
    fn a_thread_is_never_over_the_column_nor_out_of_the_page() {
        for wide in 784..2600 {
            let (wide, room) = (wide as f32, room(wide as f32));
            let (_, right) = column(wide);
            assert!(right + BESIDE + room.card() <= wide, "{wide}");
            assert!(right >= LEAST, "{wide}");
        }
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
