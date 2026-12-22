//! What a card shows, kept to be drawn from afar without laying it out again: its lines, shaped,
//! the boxes around them, its icons and its formulas, where they are at zoom 1. Seen from afar, a
//! canvas shows hundreds of cards, whose layout would take most of each frame of a zoom though none
//! changed.
//!
//! It is noted as the card is laid out at zoom 1, never drawn ([`crate::zoom_place`]), then painted
//! at any zoom, everything multiplied by it: its texts exactly where they would be laid out. Only
//! what is noted exactly is kept ([`crate::render::redrawn`]): a card with anything else, a section
//! that folds, is laid out at every frame, as is one whose words are marked as changed.
//!
//! **When it is made again** (`Stands` in [`crate::canvas_view`]): as soon as a frame is drawn from
//! something else, before it is painted. For all the cards, the config, the palette, the search,
//! what changed since the board was read, what is drawn off the main thread (a diagram, code's
//! colours) and the screen's scale; for one, its Markdown as parsed, or its file's, its size, and
//! the words it says of its file. A card typed in shows its field, never a picture. A formula is
//! kept as itself, drawn at each size when it is painted; an image is a box from afar, and is noted
//! as one.
//!
//! **When it is made**: as its card is drawn; and, while the board rests in the active window,
//! ahead of the first zoom out, a few cards a frame, those nearest the view first
//! (`crate::canvas_prepare`).
//!
//! **When it is let go of**: with its card, with the board, and, once the board's pictures hold
//! [`MOST_LETTERS`], those of the cards out of sight first; at rest, only for those of cards nearer
//! the view.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;

use crate::{document, math, render, zoom_text};

/// How many letters a board's pictures hold at most, all together: some 25 MB of them.
pub const MOST_LETTERS: usize = 400_000;
/// [`MOST_LETTERS`], or what a test sets.
pub fn most_letters() -> usize {
    #[cfg(test)]
    if let Some(most) = MOST.get() {
        return most;
    }
    MOST_LETTERS
}

/// How many letters a box, an icon or a formula counts for.
const A_THING: usize = 4;
/// Higher and lower than any card, for what is cut on its sides alone.
const FAR: f32 = 1e6;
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
    pub left: Rc<Cell<usize>>,
    pub refused: Cell<bool>,
}

impl Budget {
    /// Another that takes from the same letters, what is refused told apart.
    pub fn shared(&self) -> Self {
        Self {
            left: self.left.clone(),
            refused: Cell::default(),
        }
    }
}

/// A box behind texts, or beside them.
#[derive(Clone, Copy)]
pub struct Mark {
    pub fill: Hsla,
    pub line: Line,
    pub radius: Radius,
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
    /// Along its top, as thin, out of what was noted.
    Over(Hsla),
    /// Along its foot, the same.
    Under(Hsla),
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
        }
    }

    pub fn lined(self, line: Line) -> Self {
        Self { line, ..self }
    }

    /// Paints it, noted at `laid`, in the body whose corner is `corner` in the window.
    fn paint(&self, laid: Bounds<Pixels>, corner: Point<Pixels>, zoom: f32, window: &mut Window) {
        let along = match self.line {
            Line::Over(color) => Some((laid.origin - point(px(0.), px(1.)), color)),
            Line::Under(color) => Some((laid.bottom_left(), color)),
            _ => None,
        };
        if let Some((from, color)) = along {
            let wide = size(laid.size.width * zoom, px(1.));
            window.paint_quad(fill(Bounds::new(corner + from * zoom, wide), color));
        }
        let (left, around) = match self.line {
            Line::Bar(_) => (BAR, 0.),
            Line::Ring(_) => (1., 1.),
            _ => (0., 0.),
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
            _ => transparent_black(),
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

    /// How far right its lines go, at zoom 1.
    fn right(&self) -> Pixels {
        let lines = self.lines.borrow();
        let wide = (lines.iter()).map(|shaped| f32::from(shaped.layout.width()));
        self.at.x + px(wide.fold(0., f32::max))
    }

    /// The character at `at`, a point of the body at zoom 1, if it is on one.
    fn index_at(&self, at: Point<Pixels>) -> Option<usize> {
        let (mut origin, mut start) = (self.at, 0);
        if at.y < origin.y {
            return None;
        }
        for Shaped { layout, .. } in self.lines.borrow().iter() {
            let bottom = origin.y + layout.size(self.line_height).height;
            if at.y <= bottom {
                let found = layout.index_for_position(at - origin, self.line_height);
                return found.ok().map(|ix| start + ix);
            }
            origin.y = bottom;
            start += layout.len() + 1;
        }
        None
    }

    /// Where the character at `index` is, in the body at zoom 1.
    fn position_of(&self, index: usize) -> Option<Point<Pixels>> {
        let (mut origin, mut start) = (self.at, 0);
        for Shaped { layout, .. } in self.lines.borrow().iter() {
            let end = start + layout.len();
            if index <= end {
                let within = index.checked_sub(start)?;
                return Some(origin + layout.position_for_index(within, self.line_height)?);
            }
            origin.y += layout.size(self.line_height).height;
            start = end + 1;
        }
        None
    }
}

/// What a picture is made of, in the order it is painted.
enum Thing {
    Mark(Bounds<Pixels>, Mark),
    Text(Rc<Text>),
    /// An icon, by its path.
    Icon(Bounds<Pixels>, SharedString, Hsla),
    /// A formula, and the zoom it is drawn at when the card's is 1.
    Formula(Bounds<Pixels>, document::Picture, f32),
    /// A diagram.
    Image(Bounds<Pixels>, Arc<Image>),
    /// What is wider than the box that holds it, cut on its sides: scrolled when it is laid out,
    /// it is seen from its start.
    Within(Bounds<Pixels>, Vec<Thing>),
}

impl Thing {
    fn right(&self) -> Pixels {
        match self {
            Self::Text(text) => text.right(),
            Self::Mark(at, _)
            | Self::Icon(at, ..)
            | Self::Formula(at, ..)
            | Self::Image(at, _)
            | Self::Within(at, _) => at.right(),
        }
    }

    fn paint(&self, corner: Point<Pixels>, zoom: f32, window: &mut Window, cx: &mut App) {
        let placed = |at: &Bounds<Pixels>| {
            Bounds::from_corners(corner + at.origin * zoom, corner + at.bottom_right() * zoom)
        };
        match self {
            Self::Mark(at, mark) => mark.paint(*at, corner, zoom, window),
            Self::Text(text) => text.paint(corner, zoom, window, cx),
            Self::Icon(at, path, color) => {
                let unit = TransformationMatrix::default();
                // An icon of the kit's own: drawn, or else nothing to say.
                let _ = window.paint_svg(placed(at), path.clone(), None, unit, *color, cx);
            }
            Self::Formula(at, formula, own) => {
                math::paint(formula, own * zoom, placed(at), window, cx);
            }
            Self::Image(at, image) => {
                let Some(drawn) = image.clone().use_render_image(window, cx) else {
                    return;
                };
                let at = ObjectFit::Contain.get_bounds(placed(at), drawn.size(0));
                window
                    .paint_image(at, at, Corners::default(), drawn, 0, false)
                    .ok();
            }
            Self::Within(at, things) => {
                let sides = placed(at);
                let bounds = Bounds::new(
                    point(sides.left(), px(-FAR)),
                    size(sides.size.width, px(2. * FAR)),
                );
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for thing in things {
                        thing.paint(corner, zoom, window, cx);
                    }
                });
            }
        }
    }
}

/// A link of a card, which a click follows from its picture as from its text.
struct Link {
    on: On,
    to: Arc<str>,
    /// Whether it leaves Rature: its address is shown.
    leaves: bool,
    /// The box that cuts what it is on.
    within: Option<Bounds<Pixels>>,
}

enum On {
    Words(Rc<Text>, Range<usize>),
    Box(Bounds<Pixels>),
}

/// The links of a text, by the range each is on, with whether it leaves Rature; and the rooms left
/// for the icons after them, in their colour.
#[derive(Clone, Default)]
pub struct Links {
    pub links: Vec<(Range<usize>, Arc<str>, bool)>,
    pub rooms: Vec<Range<usize>>,
    pub color: Hsla,
}

#[cfg(test)]
thread_local! {
    /// How many letters a board's pictures hold at most, in place of [`MOST_LETTERS`].
    pub(crate) static MOST: Cell<Option<usize>> = const { Cell::new(None) };
    /// How many pictures were painted.
    pub(crate) static PAINTED: Cell<usize> = const { Cell::new(0) };
    /// No card is painted from its picture: each is laid out, to be compared.
    pub(crate) static LAID_OUT: Cell<bool> = const { Cell::new(false) };
}

/// What a card shows, whole.
#[derive(Default)]
pub struct Picture {
    things: Vec<Thing>,
    links: Vec<Link>,
    pub letters: usize,
}

impl Picture {
    pub fn has_links(&self) -> bool {
        !self.links.is_empty()
    }

    pub fn leaves(&self) -> bool {
        self.links.iter().any(|link| link.leaves)
    }

    /// Which link is at `at`, a point of the body at zoom 1.
    pub fn link_at(&self, at: Point<Pixels>) -> Option<usize> {
        self.links.iter().position(|link| {
            let seen = |by: &Bounds<Pixels>| by.left() <= at.x && at.x <= by.right();
            link.within.as_ref().is_none_or(seen)
                && match &link.on {
                    On::Box(on) => on.contains(&at),
                    On::Words(text, range) => {
                        text.index_at(at).is_some_and(|ix| range.contains(&ix))
                    }
                }
        })
    }

    /// Where the link `ix` leads, and whether that leaves Rature.
    pub fn link(&self, ix: usize) -> Option<(&Arc<str>, bool)> {
        self.links.get(ix).map(|link| (&link.to, link.leaves))
    }

    /// Paints it at `zoom`, its corner at `corner` in the window.
    pub fn paint(&self, corner: Point<Pixels>, zoom: f32, window: &mut Window, cx: &mut App) {
        #[cfg(test)]
        PAINTED.set(PAINTED.get() + 1);
        for thing in &self.things {
            thing.paint(corner, zoom, window, cx);
        }
    }
}

/// A picture being noted, as what it shows is placed at zoom 1.
#[derive(Default)]
pub struct Drawing {
    picture: Picture,
    /// The box that scrolls whose content is being noted, and the first thing and link of it.
    open: Option<(Bounds<Pixels>, usize, usize)>,
}

impl Drawing {
    /// The box `mark`, at `laid`, goes before what is noted next.
    pub fn mark(&mut self, laid: Bounds<Pixels>, mark: Mark) {
        self.add(Thing::Mark(laid, mark));
    }

    pub fn icon(&mut self, laid: Bounds<Pixels>, path: SharedString, color: Hsla) {
        self.add(Thing::Icon(laid, path, color));
    }

    /// `formula`, drawn at `zoom` in the card at zoom 1.
    pub fn formula(&mut self, laid: Bounds<Pixels>, formula: document::Picture, zoom: f32) {
        self.add(Thing::Formula(laid, formula, zoom));
    }

    pub fn image(&mut self, laid: Bounds<Pixels>, image: Arc<Image>) {
        self.add(Thing::Image(laid, image));
    }

    /// A link over the whole of `laid`.
    pub fn link(&mut self, laid: Bounds<Pixels>, to: Arc<str>) {
        self.picture.links.push(Link {
            on: On::Box(laid),
            to,
            leaves: false,
            within: None,
        });
    }

    fn add(&mut self, thing: Thing) {
        self.picture.letters += A_THING;
        self.picture.things.push(thing);
    }

    /// A text of these `lines`, shaped at zoom 1, with its `links`.
    pub fn text(
        &mut self,
        lines: Vec<WrappedLine>,
        at: Point<Pixels>,
        line_height: Pixels,
        links: Links,
    ) {
        let runs = lines.iter().flat_map(|line| &line.unwrapped_layout.runs);
        self.picture.letters += runs.map(|run| run.glyphs.len()).sum::<usize>();
        let shaped = |line: WrappedLine| {
            let layout: &Arc<WrappedLineLayout> = &line;
            Shaped {
                layout: layout.clone(),
                line,
            }
        };
        let text = Rc::new(Text {
            at,
            line_height,
            lines: RefCell::new(lines.into_iter().map(shaped).collect()),
            zoom: Cell::new(1.),
        });
        self.picture.things.push(Thing::Text(text.clone()));
        for room in &links.rooms {
            if let Some(at) = render::icon_in(room, line_height, |ix| text.position_of(ix)) {
                self.icon(at, crate::icons::EXTERNAL.path(), links.color);
            }
        }
        for (range, to, leaves) in links.links {
            self.picture.links.push(Link {
                on: On::Words(text.clone(), range),
                to,
                leaves,
                within: None,
            });
        }
    }

    /// What is noted next is in the box at `laid`, which scrolls across when it is wider.
    pub fn open(&mut self, laid: Bounds<Pixels>) {
        self.open = Some((laid, self.picture.things.len(), self.picture.links.len()));
    }

    /// What the box last opened holds ends here.
    pub fn close(&mut self) {
        let Some((laid, first, link)) = self.open.take() else {
            return;
        };
        let right = laid.right() + px(ROUNDED);
        let things = &mut self.picture.things;
        if things[first..].iter().any(|thing| thing.right() > right) {
            let cut = things.split_off(first);
            things.push(Thing::Within(laid, cut));
            for link in &mut self.picture.links[link..] {
                link.within = Some(laid);
            }
        }
    }

    /// The picture, if it is all that the card shows and `budget` has room for it.
    pub fn done(self, budget: &Budget) -> Option<Picture> {
        if self.open.is_some() {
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
