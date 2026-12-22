//! What a text card shows, kept to be drawn from afar without laying it out again: its lines,
//! shaped, and the boxes behind them, where they are at zoom 1. Seen from afar, a canvas shows
//! hundreds of cards, whose layout would take most of each frame of a zoom though none changed.
//!
//! It is noted as the card is laid out at zoom 1, never drawn ([`crate::zoom_place`]), then painted
//! at any zoom, everything multiplied by it: its texts exactly where they would be laid out. Only
//! what is noted exactly is kept ([`crate::render::redrawn`]): a card with anything else, a table,
//! an image, a formula, a link, is laid out at every frame. The board says how long a picture
//! holds (`Stands` in [`crate::canvas_view`]).

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use gpui_kit::*;

use crate::zoom_text;

/// How many letters a board's pictures hold at most, all together: some 25 MB of them.
pub const MOST_LETTERS: usize = 400_000;
/// How wide the bar of a quote is close up, on screen.
const BAR: f32 = 4.;
/// How far what is rounded may put a line past the end of the box that holds it.
const ROUNDED: f32 = 0.5;

/// How wide the bar of a quote or an alert is on a canvas seen from afar, at `zoom`: it goes
/// thinner with the text, from what it is close up.
pub fn bar(zoom: f32) -> f32 {
    (2. * BAR * zoom).min(BAR)
}

/// How many more letters may be kept, and whether some were not for want of it.
#[derive(Default)]
pub struct Budget {
    pub left: Cell<usize>,
    pub refused: Cell<bool>,
}

/// A box behind texts, or beside them.
#[derive(Clone, Copy)]
pub struct Mark {
    pub fill: Hsla,
    pub line: Line,
    pub radius: Radius,
    /// The room it keeps on the right of its lines, which end with it: a block of code. One wider
    /// is scrolled, which a picture is not.
    pub holds: Option<f32>,
}

#[derive(Clone, Copy)]
pub enum Line {
    None,
    /// Down its left, out of what was noted.
    Bar(Hsla),
    /// Around it, one pixel wide, out of what was noted.
    Ring(Hsla),
    /// It is itself a line, as thin whatever the zoom.
    Thin,
}

#[derive(Clone, Copy)]
pub enum Radius {
    Round,
    All(f32),
    Right(f32),
}

impl Mark {
    pub fn filled(fill: Hsla, radius: Radius) -> Self {
        Self {
            fill,
            line: Line::None,
            radius,
            holds: None,
        }
    }

    pub fn lined(self, line: Line) -> Self {
        Self { line, ..self }
    }

    pub fn holding(self, room: f32) -> Self {
        Self {
            holds: Some(room),
            ..self
        }
    }

    /// Paints it, noted at `laid`, in the body whose corner is `corner` in the window.
    fn paint(&self, laid: Bounds<Pixels>, corner: Point<Pixels>, zoom: f32, window: &mut Window) {
        let (left, around) = match self.line {
            Line::Bar(_) => (BAR, 0.),
            Line::Ring(_) => (1., 1.),
            Line::None | Line::Thin => (0., 0.),
        };
        let start = laid.origin - point(px(left), px(around));
        let end = laid.bottom_right() + point(px(around), px(around));
        let mut bounds = Bounds::from_corners(corner + start * zoom, corner + end * zoom);
        if matches!(self.line, Line::Thin) {
            bounds.size.height = px(1.);
        }
        let mut widths = Edges::default();
        let color = match self.line {
            Line::Bar(color) => {
                widths.left = px(bar(zoom));
                color
            }
            Line::Ring(color) => {
                widths = Edges::all(px(1.));
                color
            }
            Line::None | Line::Thin => transparent_black(),
        };
        let mut radii = Corners::default();
        match self.radius {
            Radius::Round => {
                radii = Corners::all(bounds.size.width.min(bounds.size.height) / 2.);
            }
            Radius::All(radius) => radii = Corners::all(px(radius * zoom)),
            Radius::Right(radius) => {
                radii.top_right = px(radius * zoom);
                radii.bottom_right = px(radius * zoom);
            }
        }
        window.paint_quad(quad(
            bounds,
            radii,
            self.fill,
            widths,
            color,
            BorderStyle::Solid,
        ));
    }
}

/// A line of a text: as it was shaped at zoom 1, and as it was last painted.
struct Shaped {
    layout: Arc<WrappedLineLayout>,
    line: WrappedLine,
}

struct Text {
    at: Point<Pixels>,
    line_height: Pixels,
    lines: RefCell<Vec<Shaped>>,
    /// The zoom its lines were last painted at.
    zoom: Cell<f32>,
}

impl Text {
    fn paint(&self, corner: Point<Pixels>, zoom: f32, window: &mut Window, cx: &mut App) {
        let mut origin = corner + self.at * zoom;
        let high = self.line_height * zoom;
        let mut lines = self.lines.borrow_mut();
        if self.zoom.replace(zoom) != zoom {
            for shaped in lines.iter_mut() {
                *shaped.line = Arc::new(zoom_text::at_zoom(&shaped.layout, zoom));
            }
        }
        for Shaped { line, .. } in lines.iter() {
            #[cfg(test)]
            zoom_text::probe::note(line, origin, high);
            // A glyph GPUI cannot draw is left out, as in a text laid out.
            line.paint_background(origin, high, TextAlign::Left, None, window, cx)
                .ok();
            line.paint(origin, high, TextAlign::Left, None, window, cx)
                .ok();
            origin.y += line.size(high).height;
        }
    }

    /// How far right its lines go, and how far down.
    fn end(&self) -> (f32, f32) {
        let (mut right, mut bottom) = (0_f32, self.at.y);
        for shaped in self.lines.borrow().iter() {
            right = right.max(f32::from(shaped.line.width()));
            bottom += shaped.line.size(self.line_height).height;
        }
        (f32::from(self.at.x) + right, f32::from(bottom))
    }
}

#[cfg(test)]
thread_local! {
    /// How many pictures were painted.
    pub(crate) static PAINTED: Cell<usize> = const { Cell::new(0) };
}

/// What a card shows, whole.
#[derive(Default)]
pub struct Picture {
    marks: Vec<(Bounds<Pixels>, Mark)>,
    texts: Vec<Text>,
    pub letters: usize,
}

impl Picture {
    /// Paints it at `zoom`, its corner at `corner` in the window.
    pub fn paint(&self, corner: Point<Pixels>, zoom: f32, window: &mut Window, cx: &mut App) {
        #[cfg(test)]
        PAINTED.set(PAINTED.get() + 1);
        for (laid, mark) in &self.marks {
            mark.paint(*laid, corner, zoom, window);
        }
        for text in &self.texts {
            text.paint(corner, zoom, window, cx);
        }
    }
}

/// A picture being noted, as what it shows is placed at zoom 1.
#[derive(Default)]
pub struct Drawing {
    picture: Picture,
    /// The box whose lines are being noted, and the first of them.
    open: Option<(Bounds<Pixels>, f32, usize)>,
    /// Something of it would not be drawn as it is laid out.
    spoilt: bool,
}

impl Drawing {
    /// The box `mark`, at `laid`, goes before what is noted next.
    pub fn mark(&mut self, laid: Bounds<Pixels>, mark: Mark) {
        if let Some(room) = mark.holds {
            self.open = Some((laid, room, self.picture.texts.len()));
        }
        self.picture.marks.push((laid, mark));
    }

    /// A text of these `lines`, shaped at zoom 1.
    pub fn text(&mut self, lines: Vec<WrappedLine>, at: Point<Pixels>, line_height: Pixels) {
        let runs = lines.iter().flat_map(|line| &line.unwrapped_layout.runs);
        self.picture.letters += runs.map(|run| run.glyphs.len()).sum::<usize>();
        let shaped = |line: WrappedLine| {
            let layout: &Arc<WrappedLineLayout> = &line;
            Shaped {
                layout: layout.clone(),
                line,
            }
        };
        self.picture.texts.push(Text {
            at,
            line_height,
            lines: RefCell::new(lines.into_iter().map(shaped).collect()),
            zoom: Cell::new(1.),
        });
    }

    /// What the box last noted holds ends here.
    pub fn close(&mut self) {
        let Some((laid, room, first)) = self.open.take() else {
            return;
        };
        let (right, bottom) = (f32::from(laid.right()) - room, f32::from(laid.bottom()));
        self.spoilt |= self.picture.texts[first..].iter().any(|text| {
            let (x, y) = text.end();
            x > right + ROUNDED || y > bottom + ROUNDED
        });
    }

    /// The picture, if it is all that the card shows and `budget` has room for it.
    pub fn done(self, budget: &Budget) -> Option<Picture> {
        if self.spoilt || self.open.is_some() {
            return None;
        }
        let Some(left) = budget.left.get().checked_sub(self.picture.letters) else {
            budget.refused.set(true);
            return None;
        };
        budget.left.set(left);
        Some(self.picture)
    }
}

#[cfg(test)]
mod tests {
    use super::{Budget, Drawing, bar};

    #[test]
    fn a_picture_past_the_budget_is_not_kept() {
        let budget = Budget::default();
        budget.left.set(10);
        let drawing = |letters| {
            let mut drawing = Drawing::default();
            drawing.picture.letters = letters;
            drawing
        };
        assert!(drawing(8).done(&budget).is_some());
        assert_eq!((budget.left.get(), budget.refused.get()), (2, false));
        assert!(drawing(3).done(&budget).is_none());
        assert_eq!((budget.left.get(), budget.refused.get()), (2, true));
        assert!(drawing(2).done(&budget).is_some());
    }

    #[test]
    fn a_quote_s_bar_is_as_wide_either_side_of_half_the_size() {
        assert_eq!((bar(1.), bar(0.5)), (4., 4.));
        assert!((bar(0.499) - 4.).abs() < 0.01);
        assert!((bar(0.1) - 0.8).abs() < 1e-6);
    }
}
