//! The move from one file to another: the new page fades in while it rises into place, the
//! breadcrumb fades to the new path, and the tree's highlight slides to the new row. The old
//! page goes at once: two pages are never drawn. Free of GPUI but for its clock's `Instant`.

use std::path::Path;
use std::time::{Duration, Instant};

use gpui_design_system::motion::{MODAL, Motion, PANEL, RISE};

/// How long a new page takes to appear: the design system's shortest entrance, a modal's, nearer
/// to a page's quick swap than a block's [`ENTER`](gpui_design_system::motion::ENTER).
pub const PAGE: Duration = MODAL;

/// How long the tree's highlight takes to slide: a highlight moving is the design system's
/// [`PANEL`].
pub const SLIDE: Duration = PANEL;

/// Whether showing `next` where `shown` is shown is a move to another file, and plays. The same
/// file asked for again, or read again because it changed on disk, is not.
pub fn moves(shown: Option<&Path>, next: &Path) -> bool {
    shown != Some(next)
}

/// How a page, or a breadcrumb, is drawn at one moment of its arrival.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub opacity: f32,
    /// How far below its place it is drawn, in pixels.
    pub below: f32,
}

impl Look {
    pub const SETTLED: Look = Look {
        opacity: 1.,
        below: 0.,
    };
}

/// One arrival, played again from wherever it is at each new move.
#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    shown: Motion,
}

impl Default for Arrival {
    fn default() -> Self {
        Self {
            shown: Motion::settled(1.),
        }
    }
}

impl Arrival {
    /// A new arrival. One still playing goes on from how far it is shown rather than from
    /// nothing, so that moves in quick succession never blink to an empty page. With reduced
    /// motion it is shown at once.
    pub fn play(&mut self, now: Instant, reduce: bool) {
        let from = if self.shown.is_running(now) {
            self.shown.value(now)
        } else {
            0.
        };
        self.shown.play(from, 1., Duration::ZERO, PAGE, now, reduce);
    }

    pub fn is_running(&self, now: Instant) -> bool {
        self.shown.is_running(now)
    }

    /// The page at `now`: eased out, it fades in while it rises [`RISE`] pixels into place.
    pub fn look(&self, now: Instant) -> Look {
        let shown = self.shown.value(now);
        Look {
            opacity: shown,
            below: RISE * (1. - shown),
        }
    }
}

/// The tree's highlight: where it is drawn, from the top of the rows, and for which file.
#[derive(Clone, Debug)]
pub struct Highlight<K> {
    key: Option<K>,
    top: Motion,
    /// How much of its row's height it has: a row that comes or goes unfolds or folds with it.
    grown: Motion,
}

impl<K> Default for Highlight<K> {
    fn default() -> Self {
        Self {
            key: None,
            top: Motion::settled(0.),
            grown: Motion::settled(1.),
        }
    }
}

/// The rows a list shows, as its scroll handle has them: what is in sight, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Sight {
    /// How far the rows are scrolled, from their top.
    pub scrolled: f32,
    pub height: f32,
    pub row: f32,
}

impl Sight {
    /// Whether a row at `top` is in sight, even in part.
    pub fn sees(&self, top: f32) -> bool {
        top + self.row > self.scrolled && top < self.scrolled + self.height
    }
}

impl<K: PartialEq> Highlight<K> {
    /// Puts the highlight on the row `key`, at `top`: it slides there from the row it was on when
    /// both are in sight; otherwise it is simply there. The same row moving, as a folder above it
    /// opens or folds away, follows it the same way: rows come and go over [`SLIDE`] too.
    pub fn follow(&mut self, key: K, top: f32, sight: Sight, now: Instant, reduce: bool) {
        let target = self.top.target();
        let slides = match &self.key {
            Some(was) if *was != key => sight.sees(target) && sight.sees(top),
            Some(_) => top != target,
            None => false,
        };
        if slides {
            self.top.animate(top, SLIDE, now, reduce);
        } else if top != target || !self.top.is_running(now) {
            self.top = Motion::settled(top);
        }
        if self.key.is_none() {
            self.grown = Motion::settled(1.);
        } else if self.grown.target() != 1. {
            self.grown.animate(1., SLIDE, now, reduce);
        }
        self.key = Some(key);
    }

    /// The row `key` was not there and comes at `top`, where it unfolds from: a highlight not
    /// drawn yet unfolds with it, once [`Highlight::follow`] says where the row goes.
    pub fn arrive(&mut self, key: K, top: f32) {
        if self.key.is_none() {
            self.key = Some(key);
            self.top = Motion::settled(top);
            self.grown = Motion::settled(0.);
        }
    }

    /// The row `key` folds away toward `top`, and the highlight on it with it.
    pub fn leave(&mut self, key: &K, top: f32, now: Instant, reduce: bool) {
        if self.key.as_ref() != Some(key) {
            self.key = None;
            return;
        }
        if self.top.target() != top {
            self.top.animate(top, SLIDE, now, reduce);
        }
        if self.grown.target() != 0. {
            self.grown.animate(0., SLIDE, now, reduce);
        }
    }

    /// No row is highlighted: the next one is simply there.
    pub fn clear(&mut self) {
        self.key = None;
    }

    /// Whether a row has it.
    pub fn is_shown(&self) -> bool {
        self.key.is_some()
    }

    /// Where the highlight is drawn at `now`, and whether it still moves.
    pub fn top(&self, now: Instant) -> (f32, bool) {
        (
            self.top.value(now),
            self.top.is_running(now) || self.grown.is_running(now),
        )
    }

    /// How much of its row's height it has at `now`, from 0 to 1.
    pub fn grown(&self, now: Instant) -> f32 {
        self.grown.value(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn only_another_file_moves() {
        let (a, b) = (PathBuf::from("/notes/a.md"), PathBuf::from("/notes/b.md"));
        assert!(moves(Some(&a), &b));
        assert!(moves(None, &a));
        // Asked for again, or read again after a change on disk: the same file.
        assert!(!moves(Some(&a), &a));
    }

    #[test]
    fn a_page_fades_in_rising_into_place() {
        let now = Instant::now();
        assert_eq!(Arrival::default().look(now), Look::SETTLED);
        let mut page = Arrival::default();
        page.play(now, false);
        assert_eq!(
            page.look(now),
            Look {
                opacity: 0.,
                below: RISE
            }
        );
        let mid = page.look(now + PAGE / 2);
        // Eased out: past half way at half time.
        assert!(mid.opacity > 0.5 && mid.opacity < 1., "{mid:?}");
        assert!(mid.below > 0. && mid.below < RISE / 2., "{mid:?}");
        assert!(page.is_running(now + PAGE / 2));
        assert_eq!(page.look(now + PAGE), Look::SETTLED);
        assert!(!page.is_running(now + PAGE));
    }

    #[test]
    fn a_move_during_an_arrival_goes_on_from_where_it_is() {
        let now = Instant::now();
        let mut page = Arrival::default();
        page.play(now, false);
        let later = now + PAGE / 3;
        let at = page.look(later);
        page.play(later, false);
        assert_eq!(page.look(later), at);
        assert_eq!(page.look(later + PAGE), Look::SETTLED);
        // Once settled, the next move starts from nothing again.
        page.play(later + PAGE, false);
        assert_eq!(page.look(later + PAGE).opacity, 0.);
    }

    #[test]
    fn without_motion_a_page_is_there_at_once() {
        let now = Instant::now();
        let mut page = Arrival::default();
        page.play(now, true);
        assert_eq!(page.look(now), Look::SETTLED);
        assert!(!page.is_running(now));
    }

    const SIGHT: Sight = Sight {
        scrolled: 0.,
        height: 280.,
        row: 28.,
    };

    #[test]
    fn the_highlight_slides_between_rows_in_sight() {
        let now = Instant::now();
        let mut highlight = Highlight::default();
        // The first one is simply there.
        highlight.follow("a", 28., SIGHT, now, false);
        assert_eq!(highlight.top(now), (28., false));
        highlight.follow("b", 140., SIGHT, now, false);
        assert_eq!(highlight.top(now), (28., true));
        let (mid, moving) = highlight.top(now + SLIDE / 2);
        assert!(moving && mid > 84. && mid < 140., "{mid}");
        assert_eq!(highlight.top(now + SLIDE), (140., false));
        // Its file asked for again: nothing moves.
        highlight.follow("b", 140., SIGHT, now + SLIDE, false);
        assert_eq!(highlight.top(now + SLIDE), (140., false));
    }

    #[test]
    fn the_highlight_appears_on_a_row_out_of_sight() {
        let now = Instant::now();
        let mut highlight = Highlight::default();
        highlight.follow("a", 28., SIGHT, now, false);
        highlight.follow("far", 2800., SIGHT, now, false);
        assert_eq!(highlight.top(now), (2800., false));
        // And from a row scrolled away.
        let scrolled = Sight {
            scrolled: 2700.,
            ..SIGHT
        };
        highlight.follow("near", 2856., scrolled, now, false);
        highlight.follow("a", 28., scrolled, now, false);
        assert_eq!(highlight.top(now), (28., false));
    }

    #[test]
    fn a_quick_move_retargets_the_slide() {
        let now = Instant::now();
        let mut highlight = Highlight::default();
        highlight.follow("a", 0., SIGHT, now, false);
        highlight.follow("b", 28., SIGHT, now, false);
        let later = now + SLIDE / 4;
        let (at, _) = highlight.top(later);
        highlight.follow("c", 56., SIGHT, later, false);
        assert_eq!(highlight.top(later), (at, true));
        assert_eq!(highlight.top(later + SLIDE), (56., false));
    }

    #[test]
    fn the_highlight_follows_its_row_down_as_it_does_up() {
        let now = Instant::now();
        let mut highlight = Highlight::default();
        highlight.follow("a", 28., SIGHT, now, false);
        // A folder of three opens above it.
        highlight.follow("a", 112., SIGHT, now, false);
        assert_eq!(highlight.top(now), (28., true));
        let half = now + SLIDE / 2;
        let (down, _) = highlight.top(half);
        assert!(down > 28. && down < 112., "{down}");
        // Closed half way: it goes back from where it is.
        highlight.follow("a", 28., SIGHT, half, false);
        assert_eq!(highlight.top(half), (down, true));
        assert_eq!(highlight.top(half + SLIDE), (28., false));
    }

    #[test]
    fn the_highlight_unfolds_and_folds_with_its_row() {
        let now = Instant::now();
        let mut highlight = Highlight::default();
        highlight.arrive("a", 28.);
        highlight.follow("a", 84., SIGHT, now, false);
        assert_eq!(highlight.top(now), (28., true));
        assert_eq!(highlight.grown(now), 0.);
        let half = now + SLIDE / 2;
        let grown = highlight.grown(half);
        assert!(grown > 0. && grown < 1., "{grown}");
        // Its folder closes half way, then opens again.
        highlight.leave(&"a", 28., half, false);
        assert_eq!(highlight.grown(half), grown);
        let later = half + SLIDE / 4;
        let folded = highlight.grown(later);
        assert!(folded < grown);
        highlight.follow("a", 84., SIGHT, later, false);
        assert_eq!(highlight.grown(later), folded);
        let end = later + SLIDE;
        assert_eq!(highlight.top(end), (84., false));
        assert_eq!(highlight.grown(end), 1.);
    }

    #[test]
    fn without_motion_the_highlight_jumps() {
        let now = Instant::now();
        let mut highlight = Highlight::default();
        highlight.follow("a", 0., SIGHT, now, true);
        highlight.follow("b", 84., SIGHT, now, true);
        assert_eq!(highlight.top(now), (84., false));
    }
}
