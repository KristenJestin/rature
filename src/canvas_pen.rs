//! The pen on the board (`p`, `Esc` to leave): a drag draws a stroke, its points recorded in the
//! canvas's pixels, written as an operation of [`crate::canvas_ops`] when the pointer is let go,
//! undone with `Ctrl-z`; its colour the preset chosen in the pen's tools.
//!
//! Each stroke of the canvas is drawn as its outline ([`crate::pen`]), worked out once from its
//! points and filled as one path, built again only when the zoom changes: a stroke moved keeps
//! its path, moved with it. The strokes lie above the cards, as a proofreader's marks lie on the
//! page; a stroke is selected, moved and deleted as a card is.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui_design_system::Palette;
use gpui_kit::*;

use crate::canvas::{Canvas, Color, Stroke};
use crate::canvas_view::{Area, Camera, CanvasView, MAX_ZOOM, Tint, tint};
use crate::pen;

/// Points in the canvas's pixels, shared.
type Points = Arc<[[f64; 2]]>;

/// A stroke as the board draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    /// Its id, empty when it has none: what it is selected and changed by.
    pub id: String,
    /// Where its points are kept from, in the canvas's pixels.
    pub x: f64,
    pub y: f64,
    /// Its points, from there.
    pub offsets: Arc<[[f64; 2]]>,
    pub size: f64,
    pub tint: Option<Tint>,
    /// Its outline, from its place: worked out once, whatever its place.
    pub outline: Arc<[[f64; 2]]>,
    /// The box around it, from its place, as `(x, y, width, height)`.
    bounds: (f64, f64, f64, f64),
}

impl Ink {
    /// Where it lies on the canvas.
    pub fn area(&self) -> Area {
        let (x, y, width, height) = self.bounds;
        Area {
            x: (self.x + x) as f32,
            y: (self.y + y) as f32,
            width: width as f32,
            height: height as f32,
        }
    }

    /// How far the canvas's point (`x`, `y`) is from its line, its thickness left out.
    pub fn distance(&self, x: f64, y: f64) -> f64 {
        pen::distance(&self.offsets, [x - self.x, y - self.y])
    }
}

/// The strokes of `canvas` as the board draws them, in their order: the outline of one that
/// `kept` has with the same points and size is taken from there rather than worked out again.
/// A stroke without a place, or past what an `f32` holds ([`drawable`]), is left out.
pub fn inks(canvas: &Canvas, kept: &[Ink]) -> Vec<Ink> {
    let kept: HashMap<&str, &Ink> = kept
        .iter()
        .filter(|ink| !ink.id.is_empty())
        .map(|ink| (ink.id.as_str(), ink))
        .collect();
    canvas
        .strokes()
        .iter()
        .filter_map(|stroke| {
            let was = stroke.id().and_then(|id| kept.get(id).copied());
            ink(stroke, was)
        })
        .collect()
}

fn ink(stroke: &Stroke, was: Option<&Ink>) -> Option<Ink> {
    let (x, y) = stroke.place()?;
    let offsets = stroke.offsets();
    let size = stroke.size().unwrap_or(pen::SIZE);
    let (offsets, outline): (Points, Points) = match was {
        Some(was) if *was.offsets == offsets[..] && was.size == size => {
            (Arc::clone(&was.offsets), Arc::clone(&was.outline))
        }
        _ => {
            let outline = pen::outline(&offsets, size, true);
            (offsets.into(), outline.into())
        }
    };
    if !drawable((x, y), &outline) {
        return None;
    }
    let tint = match stroke.color() {
        Some(Color::Preset(n)) => Some(Tint::Preset(n)),
        Some(Color::Rgb(rgb)) => Some(Tint::Rgb(rgb)),
        Some(Color::Other(_)) | None => None,
    };
    let ink = Ink {
        id: stroke.id().unwrap_or_default().to_string(),
        x,
        y,
        bounds: pen::bounds(&offsets, size)?,
        offsets,
        size,
        tint,
        outline,
    };
    let a = ink.area();
    [a.x, a.y, a.width, a.height, a.x + a.width, a.y + a.height]
        .iter()
        .all(|v| v.is_finite())
        .then_some(ink)
}

/// Whether an outline from the canvas's point `place` can be drawn: the place and each point of
/// the outline, taken apart as the board draws them, an `f32` that the closest zoom keeps
/// finite. A place far out and a point as far back give a box near the origin, all the same.
pub fn drawable(place: (f64, f64), outline: &[[f64; 2]]) -> bool {
    let drawn = |v: f64| (v as f32 * MAX_ZOOM).is_finite();
    drawn(place.0) && drawn(place.1) && outline.iter().flatten().all(|&v| drawn(v))
}

/// The stroke with an id nearest the canvas's point (`x`, `y`), no further than `reach` from
/// its outline; of two as near, the one drawn last, on top.
pub fn ink_at(inks: &[Ink], x: f32, y: f32, reach: f32) -> Option<&Ink> {
    let (x, y, reach) = (f64::from(x), f64::from(y), f64::from(reach));
    inks.iter()
        .rev()
        .filter(|ink| !ink.id.is_empty())
        .map(|ink| (ink, ink.distance(x, y) - ink.size / 2.))
        .filter(|(_, distance)| *distance <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(ink, _)| ink)
}

/// A stroke being drawn: its points in the canvas's pixels, kept as they will be written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    pub points: Vec<[f64; 2]>,
}

impl Drawing {
    /// The pointer at the canvas's point (`x`, `y`): a point more, unless it is where the last
    /// one is, as kept.
    pub fn to(&mut self, x: f32, y: f32) {
        let point = pen::kept(f64::from(x), f64::from(y));
        if self.points.last() != Some(&point) {
            self.points.push(point);
        }
    }

    /// The stroke it makes, with a new id of `canvas`, in `color` (a preset); none without a
    /// point. Of a long drag, [`pen::MOST`] points taken evenly, its ends kept, the most
    /// `rature canvas` takes: the stroke the file holds is drawn as it was while the pen moved.
    pub fn stroke(&self, canvas: &Canvas, color: Option<u8>) -> Option<Stroke> {
        if self.points.is_empty() {
            return None;
        }
        let color = color.map(|n| n.to_string());
        Some(Stroke::new(
            &canvas.new_id(),
            &pen::thinned(&self.points),
            pen::SIZE,
            color.as_deref(),
        ))
    }
}

/// The pen: on or off, its colour, and the strokes' paths, kept from one frame to the next.
pub struct Pen {
    pub on: bool,
    /// The preset it draws in, `1` red to `6` purple; none: the text's colour.
    pub color: Option<u8>,
    paths: Paths,
}

/// The paths of the outlines drawn, kept from one frame to the next by outline ([`key`]): a
/// stroke without an id, or two of one id, keep their own; so does a deleted stroke's ghost.
#[derive(Clone, Default)]
pub struct Paths(Rc<RefCell<HashMap<usize, Built>>>);

/// What an outline's path is kept by: where it is, which no other outline has while the path
/// holds it.
fn key(outline: &Points) -> usize {
    Arc::as_ptr(outline).cast::<u8>() as usize
}

impl Default for Pen {
    /// Off, in red: a proofreader's ink.
    fn default() -> Self {
        Self {
            on: false,
            color: Some(1),
            paths: Paths::default(),
        }
    }
}

/// A stroke's outline filled at a zoom, from its place: a pan or a move only moves it.
struct Built {
    zoom: f32,
    outline: Arc<[[f64; 2]]>,
    path: Option<Path<Pixels>>,
}

impl Paths {
    /// Paints `outline`, its points from the canvas's point `place`, seen through `camera` on
    /// the board at `origin`, in `color`: its path built once for a zoom, moved as the camera
    /// moves.
    pub fn paint(
        &self,
        outline: &Arc<[[f64; 2]]>,
        place: (f64, f64),
        camera: Camera,
        origin: Point<Pixels>,
        color: Hsla,
        window: &mut Window,
    ) {
        let zoom = camera.zoom;
        let built = || Built {
            zoom,
            outline: Arc::clone(outline),
            path: fill(outline, |[x, y]| {
                point(px(x as f32 * zoom), px(y as f32 * zoom))
            }),
        };
        let mut paths = self.0.borrow_mut();
        let kept = paths.entry(key(outline)).or_insert_with(built);
        if kept.zoom != zoom {
            *kept = built();
        }
        if let Some(path) = &kept.path {
            let (x, y) = camera.to_screen(place.0 as f32, place.1 as f32);
            window.paint_path(shifted(path, origin + point(px(x), px(y))), color);
        }
    }
}

impl Pen {
    /// The paths it keeps, for a deleted stroke's ghost to keep its own among them.
    pub fn paths(&self) -> Paths {
        self.paths.clone()
    }

    /// The canvas was read again, its strokes `was` now `now`: the path of a stroke whose points
    /// and size stayed is kept for its outline worked out again (the same points give the same
    /// outline); the paths of strokes no more there let go, a ghost's with them, built again
    /// once if it is still drawn.
    pub fn forget(&self, was: &[Ink], now: &[Ink]) {
        let was: HashMap<&str, &Ink> = was
            .iter()
            .filter(|ink| !ink.id.is_empty())
            .map(|ink| (ink.id.as_str(), ink))
            .collect();
        let mut paths = self.paths.0.borrow_mut();
        for ink in now {
            let Some(old) = was.get(ink.id.as_str()) else {
                continue;
            };
            let same = *old.offsets == *ink.offsets && old.size == ink.size;
            if !same || Arc::ptr_eq(&old.outline, &ink.outline) {
                continue;
            }
            if let Some(mut built) = paths.remove(&key(&old.outline)) {
                built.outline = Arc::clone(&ink.outline);
                paths.insert(key(&ink.outline), built);
            }
        }
        paths.retain(|_, built| {
            now.iter()
                .any(|ink| Arc::ptr_eq(&ink.outline, &built.outline))
        });
    }

    /// The strokes `shown`, each in its colour, and the one being `drawn`, painted at
    /// `camera`'s zoom in one element above the cards.
    pub fn layer(
        &self,
        shown: Vec<(Ink, Hsla)>,
        drawn: Option<(Vec<[f64; 2]>, Hsla)>,
        camera: Camera,
    ) -> Option<AnyElement> {
        if shown.is_empty() && drawn.is_none() {
            return None;
        }
        let paths = self.paths.clone();
        let element = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                for (ink, color) in &shown {
                    let place = (ink.x, ink.y);
                    paths.paint(&ink.outline, place, camera, bounds.origin, *color, window);
                }
                if let Some((points, color)) = &drawn {
                    let outline = pen::outline(points, pen::SIZE, false);
                    let at = |[x, y]: [f64; 2]| {
                        let (x, y) = camera.to_screen(x as f32, y as f32);
                        bounds.origin + point(px(x), px(y))
                    };
                    if let Some(path) = fill(&outline, at) {
                        window.paint_path(path, *color);
                    }
                }
            },
        )
        .absolute()
        .size_full();
        Some(element.into_any_element())
    }

    /// The pen's tools, at the top of the board while it is on: the presets it draws in.
    pub fn tools(&self, p: &Palette, cx: &mut Context<CanvasView>) -> Option<AnyElement> {
        if !self.on {
            return None;
        }
        let accent = crate::kit::link(p);
        let swatch = |n: Option<u8>| {
            let chosen = self.color == n;
            div()
                .id(("pen-color", n.map_or(0, usize::from)))
                .size(px(16.))
                .rounded_full()
                .border(px(if chosen { 2. } else { 1. }))
                .border_color(if chosen { accent } else { p.line2 })
                .bg(n.map_or(p.text, |n| tint(p, Tint::Preset(n))))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.pen_color(n, cx);
                    }),
                )
        };
        let tools = div()
            .id("pen-tools")
            .occlude()
            .flex()
            .items_center()
            .gap(px(4.))
            .p(px(4.))
            .pl(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(p.line2)
            .bg(p.card)
            .shadow_md()
            .text_size(px(13.))
            .text_color(p.mute)
            .child(div().mr(px(4.)).child("Pen"))
            .children([Some(1), Some(2), Some(3), Some(4), Some(5), Some(6), None].map(swatch))
            .child(div().ml(px(6.)).mr(px(4.)).child("Esc"));
        Some(
            div()
                .absolute()
                .top(px(12.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(CanvasView::takes_keys("pen-tools", tools, cx))
                .into_any_element(),
        )
    }
}

/// The colour a stroke is drawn in: its change's when it has one, else its own, else the text's.
pub fn color(ink: &Ink, changed: Option<Hsla>, p: &Palette) -> Hsla {
    changed.unwrap_or_else(|| ink.tint.map_or(p.text, |t| tint(p, t)))
}

/// `outline`, each point placed by `at`, filled: where it crosses itself, filled all the same.
fn fill(outline: &[[f64; 2]], at: impl Fn([f64; 2]) -> Point<Pixels>) -> Option<Path<Pixels>> {
    if outline.len() < 3 {
        return None;
    }
    let points: Vec<Point<Pixels>> = outline.iter().map(|&p| at(p)).collect();
    let mut fill = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions::non_zero()));
    fill.add_polygon(&points, true);
    fill.build().ok()
}

/// `path` moved by `by`.
fn shifted(path: &Path<Pixels>, by: Point<Pixels>) -> Path<Pixels> {
    let mut path = path.clone();
    path.bounds.origin += by;
    for vertex in &mut path.vertices {
        vertex.xy_position += by;
    }
    path
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's `test` attribute would come with it, and stand for the standard one.
    use super::{Built, Drawing, Pen, ink_at, inks, key};
    use crate::canvas::{Canvas, Color};
    use crate::canvas_view::Tint;
    use crate::pen;
    use std::sync::Arc;

    const DRAWN: &str = r##"{"nodes":[],"edges":[],"rature":{"strokes":[
        {"id":"s1","x":100,"y":100,"size":4,"color":"1","points":[[0,0],[50,0],[100,0]]},
        {"id":"s2","x":100,"y":104,"size":4,"points":[[0,0],[100,0]]},
        {"points":[[0,0],[10,0]],"x":0,"y":0},
        {"id":"far","x":1e39,"y":0,"points":[[0,0]]},
        {"id":"back","x":-1e200,"y":0,"points":[[1e200,0]]},
        {"id":"wide","x":0,"y":0,"points":[[0,0],[1e38,0]]}
    ]}}"##;

    #[test]
    fn a_strokes_outline_is_kept_while_its_points_stay_and_moves_with_it() {
        let canvas = Canvas::read(DRAWN);
        let inks = inks(&canvas, &[]);
        // Those past an `f32`, or past it at the closest zoom, are left off the board, whatever
        // their box; the one without an id is drawn.
        let ids: Vec<&str> = inks.iter().map(|ink| ink.id.as_str()).collect();
        assert_eq!(ids, ["s1", "s2", ""]);
        assert_eq!(inks[0].tint, Some(Tint::Preset(1)));
        assert_eq!(inks[1].tint, None);
        let area = inks[0].area();
        assert_eq!((area.x, area.y, area.width), (96., 96., 108.));
        // Moved: the same outline, not worked out again.
        let moved = Canvas::read(&DRAWN.replace(r#""x":100,"y":100"#, r#""x":300,"y":50"#));
        let again = super::inks(&moved, &inks);
        assert!(Arc::ptr_eq(&again[0].outline, &inks[0].outline));
        assert_eq!((again[0].x, again[0].y), (300., 50.));
        // Its points changed: worked out again.
        let redrawn = Canvas::read(&DRAWN.replace("[50,0]", "[50,30]"));
        let again = super::inks(&redrawn, &inks);
        assert!(!Arc::ptr_eq(&again[0].outline, &inks[0].outline));
        assert_eq!(
            *again[0].outline,
            *pen::outline(&again[0].offsets, 4., true)
        );
    }

    #[test]
    fn a_stroke_read_again_as_it_was_keeps_its_path() {
        let pen = Pen::default();
        let was = inks(&Canvas::read(DRAWN), &[]);
        for ink in &was {
            let built = Built {
                zoom: 1.,
                outline: Arc::clone(&ink.outline),
                path: None,
            };
            pen.paths.0.borrow_mut().insert(key(&ink.outline), built);
        }
        // Read again from the file, `s1`'s points changed: every outline worked out anew.
        let now = inks(&Canvas::read(&DRAWN.replace("[50,0]", "[50,30]")), &[]);
        assert!(!Arc::ptr_eq(&now[1].outline, &was[1].outline));
        pen.forget(&was, &now);
        let paths = pen.paths.0.borrow();
        // `s2`'s path is kept for its new outline; `s1`'s and the one without an id let go.
        let kept = paths.get(&key(&now[1].outline)).expect("s2's path");
        assert!(Arc::ptr_eq(&kept.outline, &now[1].outline));
        assert_eq!(paths.len(), 1);
    }

    #[test]
    fn a_press_finds_the_stroke_on_top_near_its_line() {
        let canvas = Canvas::read(DRAWN);
        let inks = inks(&canvas, &[]);
        // Between the two lines, nearer the second, drawn last.
        assert_eq!(
            ink_at(&inks, 150., 103., 4.).map(|i| i.id.as_str()),
            Some("s2")
        );
        assert_eq!(
            ink_at(&inks, 150., 99., 4.).map(|i| i.id.as_str()),
            Some("s1")
        );
        // Too far, and the stroke without an id, which cannot be changed.
        assert_eq!(ink_at(&inks, 150., 130., 4.), None);
        assert_eq!(ink_at(&inks, 5., 0., 4.), None);
    }

    #[test]
    fn a_drag_records_its_points_kept_and_makes_a_stroke_in_the_pens_colour() {
        let canvas = Canvas::read(DRAWN);
        let mut drawing = Drawing::default();
        assert_eq!(drawing.stroke(&canvas, Some(1)), None);
        drawing.to(10.04, 20.);
        drawing.to(10.01, 20.02);
        drawing.to(15.5, 22.26);
        assert_eq!(drawing.points, [[10., 20.], [15.5, 22.3]]);
        let stroke = drawing.stroke(&canvas, Some(3)).unwrap();
        let id = stroke.id().unwrap();
        assert!(canvas.stroke(id).is_none() && canvas.node(id).is_none());
        assert_eq!(stroke.color(), Some(Color::Preset(3)));
        assert_eq!(stroke.size(), Some(pen::SIZE));
        assert_eq!(stroke.place(), Some((10., 20.)));
        assert_eq!(stroke.offsets(), [[0., 0.], [5.5, 2.3]]);
        assert_eq!(drawing.stroke(&canvas, None).unwrap().color(), None);
    }

    #[test]
    fn a_long_drag_makes_a_stroke_of_the_most_points_its_ends_kept() {
        let canvas = Canvas::read(DRAWN);
        let mut drawing = Drawing::default();
        for i in 0..10_000u16 {
            drawing.to(f32::from(i), f32::from(i % 7));
        }
        assert_eq!(drawing.points.len(), 10_000);
        let stroke = drawing.stroke(&canvas, Some(1)).unwrap();
        let offsets = stroke.offsets();
        assert_eq!(offsets.len(), pen::MOST);
        assert_eq!(stroke.place(), Some((0., 0.)));
        assert_eq!(offsets.last(), Some(&[9999., f64::from(9999 % 7)]));
    }
}
