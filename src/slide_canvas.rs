//! The canvases a deck's slides show, on the boards they are drawn on: the board a note embeds
//! ([`CanvasView`]), read only, in the deck's colours. A slide is drawn at several places at once
//! (the list, the editor, the show and its presenter's view), each at a size of its own, and a
//! board has one camera: there is one for each place. Only the slides drawn have theirs.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::*;

use crate::canvas_view::{CanvasView, OnSlide};
use crate::render::Drawn;
use crate::slide_draw::DeckFile;

/// Where a view draws a slide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Spot {
    /// In the list of the slides.
    List,
    /// The slide edited.
    Stage,
    /// Over the slide edited, while its transition is played.
    Preview,
    /// The slide presented.
    Show,
    /// The one after, in the presenter's view.
    Next,
}

/// The boards of a slide at a place, by the canvases' places among the slide's.
pub type SlideBoards = HashMap<usize, (PathBuf, Entity<CanvasView>)>;

/// The boards of the slides a view draws.
#[derive(Default)]
pub struct Boards(HashMap<(Spot, usize), SlideBoards>);

/// What a slide shows besides what its Markdown says, and where it is drawn.
#[derive(Clone, Copy)]
pub struct Art<'a> {
    pub drawn: &'a Drawn,
    pub boards: &'a Boards,
    pub spot: Spot,
}

impl Boards {
    pub fn of(&self, spot: Spot, slide: usize) -> Option<&SlideBoards> {
        self.0.get(&(spot, slide))
    }

    /// The slide `ix` of `file` is about to be drawn at `spot`, at `scale`: the boards it has not
    /// yet are made.
    pub fn ready<T>(
        &mut self,
        file: &DeckFile,
        ix: usize,
        spot: Spot,
        scale: f32,
        cx: &mut Context<T>,
    ) {
        let Some(doc) = file.docs.get(ix).filter(|doc| !doc.canvases.is_empty()) else {
            return;
        };
        let boards = self.0.entry((spot, ix)).or_default();
        for (nth, path, canvas) in &doc.canvases {
            if let Some((was, board)) = boards.get(nth)
                && was == path
            {
                let slide = board.read(cx).slide();
                if slide.is_some_and(|slide| slide.scale != scale) {
                    board.update(cx, |board, _| board.scale_slide(scale));
                }
                continue;
            }
            let slide = OnSlide {
                palette: file.palette(ix),
                scale,
                told: spot == Spot::Stage,
            };
            let place = file.place(ix, *nth);
            let place = place.map(|(width, height)| size(px(width * scale), px(height * scale)));
            let (canvas, at) = (canvas.clone(), path.clone());
            let board = cx.new(|cx| CanvasView::on_slide(canvas, at, slide, place, cx));
            boards.insert(*nth, (path.clone(), board));
        }
    }

    /// Lets go of the boards at `spot` of the slides `kept` does not name.
    pub fn keep(&mut self, spot: Spot, kept: impl Fn(usize) -> bool) {
        self.0.retain(|(at, ix), _| *at != spot || kept(*ix));
    }

    /// The deck changed, or a canvas of it: each board shows its canvas as it is now, and those of
    /// a canvas no longer there are let go.
    pub fn follow<T>(&mut self, file: &DeckFile, cx: &mut Context<T>) {
        self.0.retain(|(_, ix), boards| {
            let Some(doc) = file.docs.get(*ix) else {
                return false;
            };
            let palette = file.palette(*ix);
            boards.retain(|nth, (path, board)| {
                let mut canvases = doc.canvases.iter();
                let Some((.., canvas)) = canvases.find(|(at, of, _)| at == nth && of == path)
                else {
                    return false;
                };
                let canvas = canvas.clone();
                board.update(cx, |board, cx| board.follow_slide(canvas, palette, cx));
                true
            });
            !boards.is_empty()
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::canvas_view::{Area, Camera, SLIDE_CLOSEST};

    fn all(width: f32, height: f32) -> Area {
        Area {
            x: -40.,
            y: 60.,
            width,
            height,
        }
    }

    #[test]
    fn a_canvas_is_whole_on_its_slide_and_the_same_picture_at_every_scale() {
        for (width, height) in [(1280., 720.), (537.6, 720.), (1112., 459.)] {
            for all in [all(2400., 900.), all(300., 5000.), all(90., 50.)] {
                let one = Camera::on_slide(all, width, height, 1.);
                // A thumbnail, the editor, a 4K screen.
                for scale in [0.125, 0.8, 1., 3.] {
                    let (wide, high) = (width * scale, height * scale);
                    let camera = Camera::on_slide(all, wide, high, scale);
                    let seen = camera.on_screen(all);
                    assert!(seen.x >= 0. && seen.x + seen.width <= wide, "{scale}");
                    assert!(seen.y >= 0. && seen.y + seen.height <= high, "{scale}");
                    assert!((camera.zoom / scale - one.zoom).abs() < 1e-3, "{scale}");
                    assert!((camera.x - one.x).abs() < 0.5 && (camera.y - one.y).abs() < 0.5);
                }
            }
        }
    }

    #[test]
    fn a_few_small_cards_do_not_fill_the_slide() {
        let camera = Camera::on_slide(all(90., 50.), 1280., 720., 1.);
        assert_eq!(camera.zoom, SLIDE_CLOSEST);
    }

    #[test]
    fn a_canvas_of_no_size_or_far_too_large_is_framed_all_the_same() {
        for all in [all(0., 0.), all(f32::MAX, 1.), all(f32::INFINITY, 1.)] {
            let camera = Camera::on_slide(all, 160., 90., 0.125);
            assert!(camera.zoom > 0. && camera.x.is_finite() && camera.y.is_finite());
        }
    }
}
