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
        match field? {
            "draw" => Some(Self::Draw),
            "clean" => Some(Self::Clean),
            _ => None,
        }
    }

    /// The value of [`FIELD`] that chooses this style.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Draw => "draw",
        }
    }

    /// The other style.
    pub const fn other(self) -> Self {
        match self {
            Self::Clean => Self::Draw,
            Self::Draw => Self::Clean,
        }
    }

    /// The style the board's `w` gives what has `own` (none: no field of its own, or one Rature
    /// does not know) on a canvas drawn `configured`: the other style than the one seen, so
    /// that each press changes what is seen. Drawn and clean in turn, never back to none: that
    /// is `Shift-w`'s, which removes the field.
    pub fn toggled(own: Option<Self>, configured: Self) -> Self {
        own.unwrap_or(configured).other()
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
    let zoom = if zoom.is_finite() && zoom > 0. {
        zoom
    } else {
        1.
    };
    (zoom.ln() / ZOOM_STEP.ln()).round() as i32
}

/// The zoom of `step`.
pub fn stepped(step: i32) -> f32 {
    ZOOM_STEP.powi(step)
}

/// How far a stroke strays from true, on screen, at most: with its width, never more than a
/// small part of `side`, the shortest side of what it outlines on screen.
fn amplitude(line: f32, side: f32) -> f32 {
    (line * 0.9).clamp(0.6, 2.5).min(side / 12.).max(0.)
}

/// How far a side's stroke goes past its corner, at most, as a part of the amplitude; it may
/// also stop short of it.
const OVERSHOOT: f32 = 2.;
/// A stroke's points, one every so many pixels on screen...
const SPACING: f32 = 16.;
/// ...no more than this many: the wobble is gentle.
const MOST_POINTS: f32 = 48.;

/// The outline of the card `id`, `width` by `height` in the canvas's pixels, seen at `zoom`, its
/// strokes `line` wide on screen: inside the card's box on screen wherever its strokes wobble
/// or overshoot, since the card clips what it holds.
pub fn card(id: &str, width: f32, height: f32, zoom: f32, line: f32) -> Outline {
    let (w, h) = ((width * zoom).max(0.), (height * zoom).max(0.));
    let mut draws = Draws::of(id, 1);
    let a = amplitude(line, w.min(h));
    let over = a * OVERSHOOT;
    // Room for the furthest a stroke strays: its corner moved, its wobble, its overshoot along
    // the side, its half width.
    let inset = (2. * a + over + line / 2.).min(w / 4.).min(h / 4.);
    let mut corner = |x: f32, y: f32| (x + a * draws.next(), y + a * draws.next());
    let corners = [
        corner(inset, inset),
        corner(w - inset, inset),
        corner(w - inset, h - inset),
        corner(inset, h - inset),
    ];
    let mut outline = Outline::default();
    for (i, &from) in corners.iter().enumerate() {
        let to = corners[(i + 1) % corners.len()];
        let run = Run::new(from, to, a, Wobble::drawn(&mut draws));
        // Short of the corner or past it, each end its own way.
        let (before, after) = (
            over * (0.7 * draws.next() + 0.3),
            over * (0.7 * draws.next() + 0.3),
        );
        if run.length <= f32::EPSILON {
            outline.fill.push(from);
            continue;
        }
        let points = (run.length / SPACING).ceil().clamp(2., MOST_POINTS) as usize;
        outline
            .fill
            .extend((0..points).map(|k| run.at(k as f32 / points as f32)));
        let (start, end) = (-before / run.length, 1. + after / run.length);
        outline.strokes.push(
            (0..=points)
                .map(|k| run.at(start + (end - start) * k as f32 / points as f32))
                .collect(),
        );
    }
    outline
}

/// The edge `id`, its `curve` (its ends and control points) and its `arrows` in the canvas's
/// pixels, seen at `zoom`, its stroke `line` wide on screen. Its ends stay where the curve has
/// them, so that it still meets its arrows and its cards.
pub fn edge(id: &str, curve: [Point; 4], arrows: &[[Point; 3]], zoom: f32, line: f32) -> Lines {
    let mut draws = Draws::of(id, 2);
    let at = |p: Point| (p.x * zoom, p.y * zoom);
    let [p0, c1, c2, p3] = curve.map(at);
    let gap = |a: Pt, b: Pt| (b.0 - a.0).hypot(b.1 - a.1);
    // The control polygon: no shorter than the curve.
    let reach = gap(p0, c1) + gap(c1, c2) + gap(c2, p3);
    let a = amplitude(line, reach / 2.);
    let wobble = Wobble::drawn(&mut draws);
    let points = (reach / SPACING).ceil().clamp(4., MOST_POINTS) as usize;
    let stroke = (0..=points)
        .map(|k| {
            let t = k as f32 / points as f32;
            let u = 1. - t;
            let (b0, b1, b2, b3) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
            let x = b0 * p0.0 + b1 * c1.0 + b2 * c2.0 + b3 * p3.0;
            let y = b0 * p0.1 + b1 * c1.1 + b2 * c2.1 + b3 * p3.1;
            // The curve's direction there.
            let (d0, d1, d2) = (3. * u * u, 6. * u * t, 3. * t * t);
            let dx = d0 * (c1.0 - p0.0) + d1 * (c2.0 - c1.0) + d2 * (p3.0 - c2.0);
            let dy = d0 * (c1.1 - p0.1) + d1 * (c2.1 - c1.1) + d2 * (p3.1 - c2.1);
            let length = dx.hypot(dy);
            if length <= f32::EPSILON {
                return (x, y);
            }
            let off = a * wobble.at(t);
            (x - dy / length * off, y + dx / length * off)
        })
        .collect();
    let mut drawn = Vec::with_capacity(arrows.len());
    for arrow in arrows {
        let mut corners = arrow.map(at);
        for corner in &mut corners {
            corner.0 += 0.5 * a * draws.next();
            corner.1 += 0.5 * a * draws.next();
        }
        drawn.push(corners);
    }
    Lines {
        stroke,
        arrows: drawn,
    }
}

/// A straight run from one point to another, on screen, wobbling across it.
struct Run {
    from: Pt,
    /// Along it, of length 1.
    way: Pt,
    length: f32,
    amplitude: f32,
    wobble: Wobble,
}

impl Run {
    fn new(from: Pt, to: Pt, amplitude: f32, wobble: Wobble) -> Self {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx.hypot(dy);
        let way = if length > f32::EPSILON {
            (dx / length, dy / length)
        } else {
            (1., 0.)
        };
        Self {
            from,
            way,
            length,
            amplitude,
            wobble,
        }
    }

    /// Its point at `t`, from 0 at its start to 1 at its end, and beyond either.
    fn at(&self, t: f32) -> Pt {
        let (along, off) = (self.length * t, self.amplitude * self.wobble.at(t));
        (
            self.from.0 + self.way.0 * along - self.way.1 * off,
            self.from.1 + self.way.1 * along + self.way.0 * off,
        )
    }
}

/// A stroke's wobble: three gentle waves of their own weights, none at its ends.
#[derive(Clone, Copy)]
struct Wobble([f32; 3]);

impl Wobble {
    /// The most the waves add up to: what keeps the wobble within 1.
    const MOST: f32 = 1. + 0.6 + 0.3;

    fn drawn(draws: &mut Draws) -> Self {
        Self([draws.next(), 0.6 * draws.next(), 0.3 * draws.next()])
    }

    /// At `t`, from 0 at the start to 1 at the end: between -1 and 1.
    fn at(self, t: f32) -> f32 {
        let [a, b, c] = self.0;
        (a * (PI * t).sin() + b * (2. * PI * t).sin() + c * (3. * PI * t).sin()) / Self::MOST
    }
}

/// Numbers drawn from an id, the same at every run and on every machine: its bytes hashed by
/// FNV-1a, then SplitMix64.
struct Draws(u64);

impl Draws {
    /// From `id`, `salt` telling apart what different shapes draw from the same id.
    fn of(id: &str, salt: u64) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in id.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self(hash ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15))
    }

    /// The next, from -1 to 1.
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        // 24 bits: what an f32 holds exactly.
        (z >> 40) as f32 / (1u64 << 24) as f32 * 2. - 1.
    }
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
    /// of zoom it is built at. Not its place: a pan, or a move, draws the same shape elsewhere.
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

    /// The same shape dashed: kept apart from it.
    pub fn dashed(mut self) -> Self {
        self.shape.push(u32::MAX);
        self
    }
}

/// The most dashes a stroke is cut into: a longer one stays whole. A card of a canvas may be
/// as wide as an `f32` holds, and the board would cut it for ever.
const MOST_DASHES: f32 = 2000.;

/// `stroke` cut into dashes `dash` long, `gap` between two, on screen; whole unless both are
/// more than nothing, or when it would take more than [`MOST_DASHES`].
pub fn dashes(stroke: &[Pt], dash: f32, gap: f32) -> Vec<Vec<Pt>> {
    let length: f32 = stroke
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1))
        .sum();
    // Also what keeps each step of the cut taking something off a segment: no segment is
    // long enough for a dash to vanish in its rounding.
    if !(dash > 0. && gap > 0. && length / (dash + gap) <= MOST_DASHES) {
        return vec![stroke.to_vec()];
    }
    let mut out = Vec::new();
    let mut current: Vec<Pt> = Vec::new();
    let (mut on, mut left) = (true, dash);
    for pair in stroke.windows(2) {
        let (mut from, to) = (pair[0], pair[1]);
        let mut length = (to.0 - from.0).hypot(to.1 - from.1);
        while length > 0. {
            if on && current.is_empty() {
                current.push(from);
            }
            let step = left.min(length);
            let t = step / length;
            let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            if on {
                current.push(at);
            }
            (from, length, left) = (at, length - step, left - step);
            if left <= 0. {
                if on {
                    out.push(mem::take(&mut current));
                }
                on = !on;
                left = if on { dash } else { gap };
            }
        }
    }
    if current.len() > 1 {
        out.push(current);
    }
    out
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
        if !self.recent.contains_key(key) {
            let shape = self.older.remove(key).unwrap_or_else(|| {
                self.built += 1;
                build()
            });
            self.recent.insert(key.clone(), shape);
        }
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
    fn a_place_is_dashed_along_its_strokes() {
        let line = [(0., 0.), (60., 0.), (100., 0.)];
        let cut = dashes(&line, 10., 5.);
        // 0-10, 15-25, ... 90-100.
        assert_eq!(cut.len(), 7);
        for (i, dash) in cut.iter().enumerate() {
            let (start, end) = (dash[0].0, dash.last().unwrap().0);
            assert!(
                (start - 15. * i as f32).abs() < 1e-3,
                "dash {i} starts at {start}"
            );
            assert!((end - (start + 10.)).abs() < 1e-3, "dash {i} ends at {end}");
        }
        // Across a bend, a dash keeps the point it turns at.
        let bent = dashes(&[(0., 0.), (5., 0.), (5., 5.)], 10., 5.);
        assert_eq!(bent, vec![vec![(0., 0.), (5., 0.), (5., 5.)]]);
        assert_eq!(dashes(&line, 0., 5.), vec![line.to_vec()]);
        // A card as wide as an f32 holds: whole, never cut for ever.
        let far = [(0., 0.), (1e9, 0.), (1e9, 2e8)];
        assert_eq!(dashes(&far, 3., 2.), vec![far.to_vec()]);
        let nan = [(0., 0.), (f32::NAN, 0.)];
        assert_eq!(dashes(&nan, 3., 2.).len(), 1);
        // The same key dashed is another shape.
        let key = Key::card(ID, 250., 140., 2., 0);
        assert_ne!(key.clone().dashed(), key);
    }

    #[test]
    fn the_style_key_gives_the_other_style_than_the_one_seen() {
        use Style::{Clean, Draw};
        assert_eq!(Clean.other(), Draw);
        assert_eq!(Draw.other(), Clean);
        for configured in [Clean, Draw] {
            // No style of its own: the other than the canvas's, so that the first press shows.
            assert_eq!(Style::toggled(None, configured), configured.other());
            // Its own: drawn and clean in turn, whatever the canvas's, never back to none.
            assert_eq!(Style::toggled(Some(Draw), configured), Clean);
            assert_eq!(Style::toggled(Some(Clean), configured), Draw);
        }
        assert_eq!(Draw.name(), "draw");
        assert_eq!(Clean.name(), "clean");
        for style in [Clean, Draw] {
            assert_eq!(Style::of(Some(style.name())), Some(style));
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
