//! The pictures of a board's cards ([`crate::zoom_picture`]) made ahead, while the board rests: seen
//! from afar for the first time, a card is painted, not laid out. The board says which cards lack
//! theirs (`CanvasView::prepared`); here is when it is asked, and the view it answers in.
//!
//! Every frame of the board stops it, since all that the user does has one, a zoom, a pan, a press
//! or a letter typed: it goes on once the board has had none for [`REST`]. Then a few cards are
//! laid out a frame ([`AT_ONCE`]), the nearest to the view first, in a view of its own
//! ([`Preparer`]) that shows nothing: gpui-fast builds that view alone, and draws the board again
//! from its last frame, as long as the view asks for the same layout ([`Making`]). Should the board
//! be built again all the same in a frame that makes some, that frame does not stop it. Nothing is made in a window that is not the active one, nor on a board
//! embedded in a page, which never zooms; and once no card lacks its picture, or none more may be
//! kept, no timer is left.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;

use crate::canvas_view::{Area, CanvasView};
use crate::render::Host;
use crate::zoom_place::Making;

/// How long the board has drawn nothing before pictures are made.
pub const REST: Duration = Duration::from_millis(400);
/// How long after a frame that made some the next one is asked for.
pub const STEP: Duration = Duration::from_millis(8);
/// How many cards are laid out in a frame.
pub const AT_ONCE: usize = 4;

/// Where the making of a board's pictures stands.
pub struct Preparing {
    pub view: Entity<Preparer>,
    /// The wait for the board to rest, or for the next frame.
    pub wait: RefCell<Option<Task<()>>>,
    /// The next frame of the view makes some.
    pub due: Cell<bool>,
    /// The window is the active one.
    pub active: bool,
    /// The text's style on the board, which its cards are laid out in.
    pub style: TextStyleRefinement,
}

impl Preparing {
    pub fn new(cx: &mut Context<CanvasView>) -> Self {
        let board = cx.weak_entity();
        Self {
            view: cx.new(|_| Preparer { board }),
            wait: RefCell::default(),
            due: Cell::default(),
            active: false,
            style: TextStyleRefinement::default(),
        }
    }

    /// The board draws a frame in `window`: what was being made waits.
    pub fn stop(&mut self, window: &Window) {
        self.wait.take();
        self.due.set(false);
        self.active = window.is_window_active();
        let style = window.text_style();
        self.style = TextStyleRefinement {
            color: Some(style.color),
            font_family: Some(style.font_family),
            font_features: Some(style.font_features),
            font_weight: Some(style.font_weight),
            ..TextStyleRefinement::default()
        };
    }

    /// `board` is asked for the next ones after `wait`, in place of any wait before.
    pub fn wait_for(&self, wait: Duration, board: WeakEntity<CanvasView>, cx: &App) {
        let waiting = cx.spawn(async move |cx| {
            cx.background_executor().timer(wait).await;
            board
                .update(cx, |board, cx| {
                    board.preparing().wait.take();
                    board.prepare_next(cx);
                })
                .ok();
        });
        *self.wait.borrow_mut() = Some(waiting);
    }
}

/// The view the cards are laid out in: nothing is seen of it.
pub struct Preparer {
    board: WeakEntity<CanvasView>,
}

impl Render for Preparer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let made = match self.board.upgrade() {
            Some(board) => board.read(cx).prepared(self.board.clone(), cx),
            None => Making::new(Vec::new(), Rc::default()),
        };
        div().absolute().size_0().child(made)
    }
}

/// Nothing of what it lays out is seen, nor clicked.
impl Host for Preparer {
    const PLAYS: bool = false;

    fn link_clicked(&mut self, _: String) {}

    fn follow(&mut self, _: &str, _: &mut Window, _: &mut Context<Self>) {}

    fn summary_clicked(&mut self, _: &str, _: &mut Context<Self>) {}

    fn copy(&mut self, _: String, _: &str, _: &mut Context<Self>) {}
}

/// How far `area` is from what is `seen`: 0 when it is in it, even in part.
pub fn away(area: Area, seen: Area) -> f32 {
    let gap = |from: f32, long: f32, start: f32, wide: f32| {
        (start - (from + long)).max(from - (start + wide)).max(0.)
    };
    let across = gap(area.x, area.width, seen.x, seen.width);
    let down = gap(area.y, area.height, seen.y, seen.height);
    across.hypot(down)
}

#[cfg(test)]
mod tests {
    use super::away;
    use crate::canvas_view::Area;

    #[test]
    fn a_card_is_as_far_as_its_nearest_side() {
        let area = |x, y| Area {
            x,
            y,
            width: 100.,
            height: 50.,
        };
        let seen = Area {
            x: 0.,
            y: 0.,
            width: 1000.,
            height: 500.,
        };
        for (x, y, far) in [
            (10., 10., 0.),
            (-90., -40., 0.),
            (1040., 100., 40.),
            (100., -80., 30.),
            (-130., 540., 50.),
        ] {
            assert_eq!(away(area(x, y), seen), far, "{x}, {y}");
        }
    }
}
