//! The board's hand-drawn style, free of GPUI: a card's, a group's or a change's ghost's outline
//! drawn as strokes slightly off true, a small wobble along each side and corners that do not
//! quite meet; an edge's curve and its arrows wobbling likewise.
//!
//! Never shimmering: the irregularity comes from the node's or the edge's `id`, never from
//! chance, so that the same card draws the same outline at every frame. The board keeps what it
//! built from it in a [`Kept`], by [`Key`]: the `id`, the size, the line and a step of zoom. A pan
//! changes none of them, and draws nothing new.
//!
//! Where it is chosen: `canvas_style` in `config.toml` for every canvas, and a node's or an
//! edge's own string field [`FIELD`] (`"rature-style": "draw"` or `"clean"`), which Obsidian
//! keeps as it keeps any field it does not know. Never an object or a list: Obsidian up to 1.6.5
//! could not read a canvas holding one.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::mem;

use serde::Deserialize;

use crate::canvas_edges::Point;

/// The field of a node or an edge that chooses its own style, over the configuration's.
pub const FIELD: &str = "rature-style";

/// How the board draws outlines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Ruled, as a border is.
    #[default]
    Clean,
    /// Drawn by hand.
    Draw,
}

impl Style {
    /// The style a node's or an edge's own [`FIELD`] chooses, as the canvas holds it: none for
    /// any other value, which leaves it to the configuration.
    pub fn of(field: Option<&str>) -> Option<Self> {
        let _ = field;
        None
    }
}

/// A point on screen.
pub type Pt = (f32, f32);

/// A card drawn by hand, on screen from its top left corner: the shape its background fills,
/// and the strokes of its outline, one a side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub fill: Vec<Pt>,
    pub strokes: Vec<Vec<Pt>>,
}

/// An edge drawn by hand, on screen from the canvas's origin: its curve as one stroke, and its
/// arrows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub stroke: Vec<Pt>,
    pub arrows: Vec<[Pt; 3]>,
}

/// The step of zoom the shapes are built at: finer than a key's (1.1), so that a shape scaled
/// from its step to the zoom between two of them stays within about a percent of it.
const ZOOM_STEP: f32 = 1.025;

/// The step of zoom nearest `zoom`.
pub fn step(zoom: f32) -> i32 {
    let _ = (zoom, ZOOM_STEP);
    0
}

/// The zoom of `step`.
pub fn stepped(step: i32) -> f32 {
    let _ = step;
    1.
}

/// The outline of the card `id`, `width` by `height` in the canvas's pixels, seen at `zoom`, its
/// strokes `line` wide on screen: inside the card's box on screen wherever its strokes wobble
/// or overshoot, since the card clips what it holds.
pub fn card(id: &str, width: f32, height: f32, zoom: f32, line: f32) -> Outline {
    let _ = (id, width, height, zoom, line);
    Outline::default()
}

/// The edge `id`, its `curve` (its ends and control points) and its `arrows` in the canvas's
/// pixels, seen at `zoom`, its stroke `line` wide on screen. Its ends stay where the curve has
/// them, so that it still meets its arrows and its cards.
pub fn edge(id: &str, curve: [Point; 4], arrows: &[[Point; 3]], zoom: f32, line: f32) -> Lines {
    let _ = (id, curve, arrows, zoom, line, PI);
    Lines::default()
}

/// What a shape is kept by: whatever changes it, and nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    id: String,
    /// The bits of the numbers its geometry is made from.
    shape: Vec<u32>,
    step: i32,
}

impl Key {
    /// A card's: its `id`, its size in the canvas's pixels, its `line` on screen, and the `step`
    /// of zoom it is built at. Not its place: a pan, or a move, draws it again where it was.
    pub fn card(id: &str, width: f32, height: f32, line: f32, step: i32) -> Self {
        Self {
            id: id.to_string(),
            shape: vec![width.to_bits(), height.to_bits(), line.to_bits()],
            step,
        }
    }

    /// An edge's: its `id`, its `curve` and `arrows` in the canvas's pixels, its `line` on
    /// screen, and the `step` of zoom it is built at.
    pub fn edge(id: &str, curve: &[Point; 4], arrows: &[[Point; 3]], line: f32, step: i32) -> Self {
        let points = curve.iter().chain(arrows.iter().flatten());
        let mut shape: Vec<u32> = points
            .flat_map(|p| [p.x.to_bits(), p.y.to_bits()])
            .collect();
        shape.push(line.to_bits());
        Self {
            id: id.to_string(),
            shape,
            step,
        }
    }
}

/// Shapes built once and drawn at every frame until what they are kept by changes: those the
/// last two frames did not ask for are let go.
pub struct Kept<T> {
    recent: HashMap<Key, T>,
    older: HashMap<Key, T>,
    /// How many were built: what the tests count.
    built: u64,
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self {
            recent: HashMap::new(),
            older: HashMap::new(),
            built: 0,
        }
    }
}

impl<T> Kept<T> {
    /// The shape of `key`, built by `build` unless it is kept.
    pub fn get(&mut self, key: &Key, build: impl FnOnce() -> T) -> &T {
        self.built += 1;
        self.recent.insert(key.clone(), build());
        &self.recent[key]
    }

    /// A frame begins: what neither it nor the last one asks for goes.
    pub fn next_frame(&mut self) {
        self.older = mem::take(&mut self.recent);
    }

    pub fn built(&self) -> u64 {
        self.built
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "6f0c2a91d4e83b57";
    const CURVE: [Point; 4] = [
        Point { x: 100., y: 30. },
        Point { x: 220., y: 30. },
        Point { x: 180., y: 260. },
        Point { x: 300., y: 260. },
    ];
    const ARROW: [Point; 3] = [
        Point { x: 312., y: 260. },
        Point { x: 300., y: 255. },
        Point { x: 300., y: 265. },
    ];

    fn width(zoom: f32) -> f32 {
        (2. * zoom).max(1.)
    }

    fn near(a: Pt, b: Pt, by: f32) -> bool {
        (a.0 - b.0).abs() <= by && (a.1 - b.1).abs() <= by
    }

    #[test]
    fn the_same_id_and_size_draw_the_same_outline() {
        let outline = card(ID, 250., 140., 1., 2.);
        assert!(!outline.strokes.is_empty());
        assert_eq!(outline, card(ID, 250., 140., 1., 2.));
        let lines = edge(ID, CURVE, &[ARROW], 1., 2.);
        assert!(!lines.stroke.is_empty());
        assert_eq!(lines, edge(ID, CURVE, &[ARROW], 1., 2.));
    }

    #[test]
    fn two_ids_draw_two_outlines() {
        let (a, b) = (card("a", 250., 140., 1., 2.), card("b", 250., 140., 1., 2.));
        assert!(!a.strokes.is_empty());
        assert_ne!(a.strokes, b.strokes);
        assert_ne!(a.fill, b.fill);
        let (a, b) = (edge("a", CURVE, &[], 1., 2.), edge("b", CURVE, &[], 1., 2.));
        assert!(!a.stroke.is_empty());
        assert_ne!(a.stroke, b.stroke);
    }

    #[test]
    fn an_outline_wobbles_inside_its_card_and_its_corners_do_not_quite_meet() {
        let (w, h) = (250., 140.);
        for id in ["a", "b", "c", ID, ""] {
            for zoom in [0.25, 0.6, 1., 3.] {
                let line = width(zoom);
                let outline = card(id, w, h, zoom, line);
                assert_eq!(outline.strokes.len(), 4, "{id} at {zoom}");
                let (right, bottom) = (w * zoom - line / 2., h * zoom - line / 2.);
                for &(x, y) in outline.strokes.iter().flatten().chain(&outline.fill) {
                    assert!(
                        (line / 2. - 1e-3..=right + 1e-3).contains(&x)
                            && (line / 2. - 1e-3..=bottom + 1e-3).contains(&y),
                        "{id} at {zoom}: ({x}, {y}) out of the card"
                    );
                }
                // Not ruled: the top side does not keep to one line.
                let top = &outline.strokes[0];
                let (low, high) = top.iter().fold((f32::MAX, f32::MIN), |(low, high), p| {
                    (low.min(p.1), high.max(p.1))
                });
                assert!(high - low > 0.1, "{id} at {zoom}: a ruled top side");
                // Each side starts short of its corner or past it, never on it.
                for (side, next) in outline
                    .strokes
                    .iter()
                    .zip(outline.strokes.iter().cycle().skip(1))
                {
                    let (end, start) = (*side.last().unwrap(), next[0]);
                    assert!(!near(end, start, 1e-3), "{id} at {zoom}: corners meet");
                }
            }
        }
    }

    #[test]
    fn an_edge_wobbles_between_its_ends_which_stay_on_its_curve() {
        let zoom = 1.5;
        let lines = edge(ID, CURVE, &[ARROW], zoom, width(zoom));
        let at = |p: Point| (p.x * zoom, p.y * zoom);
        assert!(near(lines.stroke[0], at(CURVE[0]), 1e-3));
        assert!(near(*lines.stroke.last().unwrap(), at(CURVE[3]), 1e-3));
        // Off its true curve somewhere between.
        let last = (lines.stroke.len() - 1) as f32;
        let off = lines.stroke.iter().enumerate().any(|(k, drawn)| {
            let t = k as f32 / last;
            let u = 1. - t;
            let (a, b, c, d) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
            let [p0, c1, c2, p3] = CURVE.map(at);
            let true_ = (
                a * p0.0 + b * c1.0 + c * c2.0 + d * p3.0,
                a * p0.1 + b * c1.1 + c * c2.1 + d * p3.1,
            );
            !near(*drawn, true_, 0.1)
        });
        assert!(off, "the curve drawn as it is");
        assert_ne!(
            lines.stroke,
            edge("another", CURVE, &[ARROW], zoom, width(zoom)).stroke
        );
        // Its arrow wobbles too, a little: still where it was.
        assert_eq!(lines.arrows.len(), 1);
        for (drawn, true_) in lines.arrows[0].iter().zip(ARROW.map(at)) {
            assert!(near(*drawn, true_, 3.), "{drawn:?} far from {true_:?}");
        }
        assert_ne!(lines.arrows[0], ARROW.map(at));
    }

    #[test]
    fn a_resize_or_another_step_of_zoom_builds_again_and_nothing_else_does() {
        let mut kept: Kept<u32> = Kept::default();
        let key = Key::card(ID, 250., 140., 2., step(1.));
        assert_eq!(*kept.get(&key, || 1), 1);
        assert_eq!(*kept.get(&key, || 2), 1);
        kept.next_frame();
        assert_eq!(*kept.get(&key, || 3), 1);
        assert_eq!(kept.built(), 1);
        // Resized: built again.
        kept.get(&Key::card(ID, 260., 140., 2., step(1.)), || 4);
        assert_eq!(kept.built(), 2);
        // Another step of zoom, but not a zoom within one.
        kept.get(&Key::card(ID, 250., 140., 2., step(1.001)), || 5);
        assert_eq!(kept.built(), 2);
        kept.get(&Key::card(ID, 250., 140., 2., step(1.2)), || 6);
        assert_eq!(kept.built(), 3);
        // Another id.
        kept.get(&Key::card("other", 250., 140., 2., step(1.)), || 7);
        assert_eq!(kept.built(), 4);
        // Left out of two frames: let go, built again when it comes back.
        kept.next_frame();
        kept.next_frame();
        assert_eq!(*kept.get(&key, || 8), 8);
        assert_eq!(kept.built(), 5);
    }

    #[test]
    fn an_edge_is_built_again_when_its_curve_moves() {
        let mut kept: Kept<u32> = Kept::default();
        kept.get(&Key::edge(ID, &CURVE, &[ARROW], 2., step(1.)), || 1);
        kept.get(&Key::edge(ID, &CURVE, &[ARROW], 2., step(1.)), || 2);
        assert_eq!(kept.built(), 1);
        let mut moved = CURVE;
        moved[3].x += 10.;
        kept.get(&Key::edge(ID, &moved, &[ARROW], 2., step(1.)), || 3);
        assert_eq!(kept.built(), 2);
        kept.get(&Key::edge(ID, &moved, &[], 2., step(1.)), || 4);
        assert_eq!(kept.built(), 3);
    }

    #[test]
    fn a_zoom_is_built_at_its_step_within_a_percent() {
        assert_eq!(step(1.), 0);
        assert_eq!(stepped(0), 1.);
        assert!(step(2.) > step(1.9));
        for zoom in [0.1, 0.13, 0.37, 0.5, 1.04, 2.5, 4.] {
            let built = stepped(step(zoom));
            assert!((zoom / built - 1.).abs() < 0.013, "{zoom} built at {built}");
        }
    }

    #[test]
    fn a_node_or_an_edge_chooses_its_style_by_a_string() {
        assert_eq!(Style::of(Some("draw")), Some(Style::Draw));
        assert_eq!(Style::of(Some("clean")), Some(Style::Clean));
        for other in ["Draw", "sketch", ""] {
            assert_eq!(Style::of(Some(other)), None);
        }
        assert_eq!(Style::of(None), None);
    }
}
