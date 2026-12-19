//! The geometry of a canvas's edges, free of GPUI: where an edge leaves and reaches its cards,
//! the cubic Bézier curve it follows, the arrows at its ends, and how far a point is from it.
//! The edges attached to one side of one card fan out from its middle. In the canvas's pixels;
//! the board scales it by its camera.

use std::collections::HashMap;
use std::hash::Hash;

use crate::canvas;

/// The segments a curve is sampled in, for the pointer's distance to it.
pub const SEGMENTS: usize = 16;
/// One end of an edge to lay: the card it is attached to (`card` tells the cards apart), where
/// that card is, the side the canvas gives (`None` when it leaves it out), and whether an arrow
/// is drawn there.
#[derive(Clone, Copy, Debug)]
pub struct Anchor<K> {
    pub card: K,
    pub rect: Rect,
    pub side: Option<Side>,
    pub arrow: bool,
}

/// The lines of `edges`, each from its first anchor to its second, in their order. The ends
/// attached to one side of one card meet at its middle and fan out from it, each turned across
/// the side towards its other end, in the order of those ends; an end alone on its side leaves
/// it along its normal, as `Line::new` draws it.
pub fn fan<K: Copy + Eq + Hash>(edges: &[(Anchor<K>, Anchor<K>)]) -> Vec<Line> {
    let faces: Vec<(Side, Side)> = edges
        .iter()
        .map(|(a, b)| sides(a.rect, a.side, b.rect, b.side))
        .collect();
    // Each side of each card, the ends on it.
    let mut shared: HashMap<(K, Side), Vec<Tie>> = HashMap::new();
    for (i, ((a, b), &(from, to))) in edges.iter().zip(&faces).enumerate() {
        let (start, end) = (from.middle(a.rect), to.middle(b.rect));
        let ends = [
            (
                a.card,
                from,
                false,
                from.bearing(start, end),
                from.backwards(start, end),
            ),
            (
                b.card,
                to,
                true,
                to.bearing(end, start),
                to.backwards(end, start),
            ),
        ];
        for (card, side, target, bearing, backwards) in ends {
            shared.entry((card, side)).or_default().push(Tie {
                edge: i,
                target,
                bearing,
                backwards,
            });
        }
    }
    let mut spreads = vec![(0., 0.); edges.len()];
    for ends in shared.values_mut().filter(|ends| ends.len() > 1) {
        // Ties (edges to one place) by the canvas's order, so that a redraw keeps them still.
        ends.sort_by(|x, y| {
            let order = (x.edge, x.target).cmp(&(y.edge, y.target));
            let order = if x.backwards { order.reverse() } else { order };
            x.bearing.total_cmp(&y.bearing).then(order)
        });
        let last = (ends.len() - 1) as f32;
        let step = FAN.min(2. * MAX_FAN / last);
        for (rank, tie) in ends.iter().enumerate() {
            let spread = (rank as f32 - last / 2.) * step;
            if tie.target {
                spreads[tie.edge].1 = spread;
            } else {
                spreads[tie.edge].0 = spread;
            }
        }
    }
    edges
        .iter()
        .zip(faces)
        .zip(spreads)
        .map(|(((a, b), (from, to)), (out, into))| {
            let start = (from.middle(a.rect), from.way(out));
            let end = (to.middle(b.rect), to.way(into));
            Line::between(start, end, a.arrow, b.arrow)
        })
        .collect()
}

/// One end of an edge on a side shared with others.
struct Tie {
    /// The edge's place in what `fan` lays.
    edge: usize,
    /// Whether it is the edge's target end.
    target: bool,
    /// Where its other end lies, as `Side::bearing` has it.
    bearing: f32,
    /// Whether a tie with another edge between the same places is ordered backwards here, as
    /// `Side::backwards` has it.
    backwards: bool,
}

/// An arrow, from its base to its tip, in the canvas's pixels: drawn with a line 2 wide.
pub const ARROW_LENGTH: f32 = 12.;
/// An arrow's base, across.
pub const ARROW_WIDTH: f32 = 10.;
/// How far a control point leaves its end, as a part of the gap between the ends...
const BEND: f32 = 0.5;
/// ...no nearer than this, so that two close cards still get a curve leaving each side
/// squarely...
const MIN_BEND: f32 = 24.;
/// ...and no further than this, so that two far cards are not joined by a wide loop.
const MAX_BEND: f32 = 160.;
/// How far apart two neighbours of a fan leave their side: the step between their ways out, as a
/// slope across the side's normal...
const FAN: f32 = 0.5;
/// ...closer when many share it, so that the outermost leaves no steeper than this.
const MAX_FAN: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    fn plus(self, other: Point, times: f32) -> Point {
        Point::new(self.x + other.x * times, self.y + other.y * times)
    }

    fn minus(self, other: Point) -> Point {
        Point::new(self.x - other.x, self.y - other.y)
    }

    fn length(self) -> f32 {
        self.x.hypot(self.y)
    }

    fn dot(self, other: Point) -> f32 {
        self.x * other.x + self.y * other.y
    }

    /// The same way, of length 1.
    fn unit(self) -> Point {
        let length = self.length();
        Point::new(self.x / length, self.y / length)
    }

    pub fn distance(self, other: Point) -> f32 {
        self.minus(other).length()
    }
}

/// A card's place and size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The side of a card an edge leaves or reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];

    /// As the canvas writes it.
    pub fn name(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Right => "right",
            Side::Bottom => "bottom",
            Side::Left => "left",
        }
    }

    /// As the canvas names it; a side it does not know is left out.
    pub fn of(side: Option<canvas::Side<'_>>) -> Option<Self> {
        match side? {
            canvas::Side::Top => Some(Side::Top),
            canvas::Side::Right => Some(Side::Right),
            canvas::Side::Bottom => Some(Side::Bottom),
            canvas::Side::Left => Some(Side::Left),
            canvas::Side::Other(_) => None,
        }
    }

    /// The middle of this side of `rect`: where an edge is attached.
    pub fn middle(self, rect: Rect) -> Point {
        let (x, y) = (rect.x + rect.width / 2., rect.y + rect.height / 2.);
        match self {
            Side::Top => Point::new(x, rect.y),
            Side::Right => Point::new(rect.x + rect.width, y),
            Side::Bottom => Point::new(x, rect.y + rect.height),
            Side::Left => Point::new(rect.x, y),
        }
    }

    /// The way out of the card through this side, of length 1.
    pub fn normal(self) -> Point {
        match self {
            Side::Top => Point::new(0., -1.),
            Side::Right => Point::new(1., 0.),
            Side::Bottom => Point::new(0., 1.),
            Side::Left => Point::new(-1., 0.),
        }
    }

    /// Along this side, the normal turned a quarter: what a fan spreads across.
    fn across(self) -> Point {
        let out = self.normal();
        Point::new(-out.y, out.x)
    }

    /// The way out through this side, turned across it by `spread` (a slope), of length 1.
    fn way(self, spread: f32) -> Point {
        self.normal().plus(self.across(), spread).unit()
    }

    /// The angle at which `towards` lies seen from `at` on this side, from its normal: what
    /// orders a fan, so that its edges leave towards their other ends without crossing.
    fn bearing(self, at: Point, towards: Point) -> f32 {
        let gap = towards.minus(at);
        gap.dot(self.across()).atan2(gap.dot(self.normal()))
    }

    /// Whether edges tied at `at` on this side, all going to `other`, are spread in the reverse
    /// of their order: so that the later one is turned to the same side of the line between the
    /// two places at both ends, the line taken one way whichever end it is seen from, and the
    /// two curves never swap sides, which would cross them. A side along that line turns the
    /// later one towards the other place.
    fn backwards(self, at: Point, other: Point) -> bool {
        let (low, high) = if (at.x, at.y) <= (other.x, other.y) {
            (at, other)
        } else {
            (other, at)
        };
        let line = high.minus(low);
        let across = self.across();
        let turn = line.x * across.y - line.y * across.x;
        if turn.abs() > 1e-3 * line.length() {
            turn < 0.
        } else {
            other.minus(at).dot(across) < 0.
        }
    }
}

/// The sides an edge from `from` to `to` is attached to: those given, and for one left out
/// the one facing the other card, of the pair of side middles nearest each other. An edge from a
/// card to itself never leaves and reaches the same side.
pub fn sides(from: Rect, from_side: Option<Side>, to: Rect, to_side: Option<Side>) -> (Side, Side) {
    let candidates = |given: Option<Side>| match given {
        Some(side) => vec![side],
        None => Side::ALL.to_vec(),
    };
    let same = from == to;
    let given = from_side.is_some() && to_side.is_some();
    let mut best: Option<(Side, Side, f32)> = None;
    for a in candidates(from_side) {
        for b in candidates(to_side) {
            if same && a == b && !given {
                continue;
            }
            let gap = a.middle(from).distance(b.middle(to));
            if best.is_none_or(|(_, _, nearest)| gap < nearest) {
                best = Some((a, b, gap));
            }
        }
    }
    // Never empty: a side left out leaves three others.
    let (a, b, _) = best.unwrap_or((Side::Right, Side::Left, 0.));
    (a, b)
}

/// The side of `rect` nearest `point`, measured to the line each side lies on: the one an edge
/// let go there reaches. Of two as near, the first of top, right, bottom, left.
pub fn nearest(rect: Rect, point: Point) -> Side {
    let gap = |side: Side| match side {
        Side::Top => (point.y - rect.y).abs(),
        Side::Right => (point.x - rect.x - rect.width).abs(),
        Side::Bottom => (point.y - rect.y - rect.height).abs(),
        Side::Left => (point.x - rect.x).abs(),
    };
    Side::ALL
        .into_iter()
        .min_by(|a, b| gap(*a).total_cmp(&gap(*b)))
        .unwrap_or(Side::Top)
}

/// The side whose way out from `at` points most towards `towards`: the end of an edge being
/// drawn, which has no card yet, is reached as if through it, so that the curve comes round from
/// where it starts.
pub fn facing(at: Point, towards: Point) -> Side {
    let (dx, dy) = (towards.x - at.x, towards.y - at.y);
    if dx.abs() >= dy.abs() {
        if dx >= 0. { Side::Right } else { Side::Left }
    } else if dy >= 0. {
        Side::Bottom
    } else {
        Side::Top
    }
}

/// An edge as it is drawn: its curve, from the base of the arrow at its start (or the side's
/// middle when it has none) to the base of the one at its end, and its arrows, tip first.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub from: Point,
    /// The control point leaving `from`.
    pub c1: Point,
    /// The control point reaching `to`.
    pub c2: Point,
    pub to: Point,
    pub from_arrow: Option<[Point; 3]>,
    pub to_arrow: Option<[Point; 3]>,
    /// The curve at `SEGMENTS + 1` points, after the tip of the arrow at its start and before the
    /// one at its end: what the pointer's distance is measured to.
    samples: Vec<Point>,
    /// What the curve and its arrows cover: the curve lies inside its control points.
    pub bounds: Rect,
}

impl Line {
    /// The edge from the card `from` to the card `to`, by the sides given (`None` for those left
    /// out), with an arrow at each end that has one.
    pub fn new(
        from: Rect,
        from_side: Option<Side>,
        to: Rect,
        to_side: Option<Side>,
        from_arrow: bool,
        to_arrow: bool,
    ) -> Self {
        let (from_side, to_side) = sides(from, from_side, to, to_side);
        Self::between(
            (from_side.middle(from), from_side.normal()),
            (to_side.middle(to), to_side.normal()),
            from_arrow,
            to_arrow,
        )
    }

    /// The edge from the point `start` to the point `end`, leaving the one along `out` and
    /// reaching the other against `into`, each of length 1, with an arrow at each end that has
    /// one.
    fn between(
        (start, out): (Point, Point),
        (end, into): (Point, Point),
        from_arrow: bool,
        to_arrow: bool,
    ) -> Self {
        let bend = (start.distance(end) * BEND).clamp(MIN_BEND, MAX_BEND);
        let (mut from, mut c1) = (start, start.plus(out, bend));
        let (mut to, mut c2) = (end, end.plus(into, bend));
        // The curve stops at an arrow's base, its control point moved as far: the curve's last
        // tangent stays along its way out, which the arrow follows.
        let from_arrow = from_arrow.then(|| {
            from = start.plus(out, ARROW_LENGTH);
            c1 = c1.plus(out, ARROW_LENGTH);
            arrow(start, out)
        });
        let to_arrow = to_arrow.then(|| {
            to = end.plus(into, ARROW_LENGTH);
            c2 = c2.plus(into, ARROW_LENGTH);
            arrow(end, into)
        });
        let mut line = Self {
            from,
            c1,
            c2,
            to,
            from_arrow,
            to_arrow,
            samples: Vec::new(),
            bounds: Rect {
                x: 0.,
                y: 0.,
                width: 0.,
                height: 0.,
            },
        };
        let mut samples = Vec::with_capacity(SEGMENTS + 3);
        samples.extend(from_arrow.map(|[tip, ..]| tip));
        samples.extend((0..=SEGMENTS).map(|i| line.point(i as f32 / SEGMENTS as f32)));
        samples.extend(to_arrow.map(|[tip, ..]| tip));
        let corners = [from, c1, c2, to]
            .into_iter()
            .chain(from_arrow.into_iter().flatten())
            .chain(to_arrow.into_iter().flatten());
        line.bounds = cover(corners);
        line.samples = samples;
        line
    }

    /// The curve's point at `t`, from 0 at its start to 1 at its end.
    pub fn point(&self, t: f32) -> Point {
        let u = 1. - t;
        let (a, b, c, d) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
        Point::new(
            a * self.from.x + b * self.c1.x + c * self.c2.x + d * self.to.x,
            a * self.from.y + b * self.c1.y + c * self.c2.y + d * self.to.y,
        )
    }

    /// The curve's direction at `t`, not of length 1.
    #[cfg(test)]
    pub fn tangent(&self, t: f32) -> Point {
        let u = 1. - t;
        let (a, b, c) = (3. * u * u, 6. * u * t, 3. * t * t);
        let d1 = self.c1.minus(self.from);
        let d2 = self.c2.minus(self.c1);
        let d3 = self.to.minus(self.c2);
        Point::new(
            a * d1.x + b * d2.x + c * d3.x,
            a * d1.y + b * d2.y + c * d3.y,
        )
    }

    /// What the curve and its arrows cover: tighter than `bounds`, as the curve does not reach
    /// its control points.
    pub fn extent(&self) -> Rect {
        let arrows = self.from_arrow.into_iter().chain(self.to_arrow).flatten();
        cover(self.samples.iter().copied().chain(arrows))
    }

    /// Where its label goes: the curve's middle.
    pub fn middle(&self) -> Point {
        self.point(0.5)
    }

    /// The points the curve is sampled at, arrows' tips included.
    #[cfg(test)]
    pub fn samples(&self) -> &[Point] {
        &self.samples
    }

    /// How far `point` is from the edge, measured to its samples joined by straight segments.
    pub fn distance(&self, point: Point) -> f32 {
        self.samples
            .windows(2)
            .map(|pair| to_segment(point, pair[0], pair[1]))
            .fold(f32::INFINITY, f32::min)
    }
}

/// An arrow whose tip is at `tip`, its base `ARROW_LENGTH` away along `out`: it points against
/// `out`, into the card.
fn arrow(tip: Point, out: Point) -> [Point; 3] {
    let base = tip.plus(out, ARROW_LENGTH);
    let across = Point::new(-out.y, out.x);
    [
        tip,
        base.plus(across, ARROW_WIDTH / 2.),
        base.plus(across, -ARROW_WIDTH / 2.),
    ]
}

/// The smallest rectangle holding all of `points`.
fn cover(points: impl Iterator<Item = Point>) -> Rect {
    let (mut left, mut top, mut right, mut bottom) = (
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    );
    for p in points {
        (left, top) = (left.min(p.x), top.min(p.y));
        (right, bottom) = (right.max(p.x), bottom.max(p.y));
    }
    Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

/// The distance from `p` to the segment from `a` to `b`.
fn to_segment(p: Point, a: Point, b: Point) -> f32 {
    let ab = b.minus(a);
    let squared = ab.x * ab.x + ab.y * ab.y;
    let t = if squared > 0. {
        (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / squared).clamp(0., 1.)
    } else {
        0.
    };
    p.distance(a.plus(ab, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(x: f32, y: f32) -> Rect {
        Rect {
            x,
            y,
            width: 100.,
            height: 60.,
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn unit(p: Point) -> Point {
        let length = p.length();
        Point::new(p.x / length, p.y / length)
    }

    #[test]
    fn a_side_left_out_faces_the_other_card() {
        let a = card(0., 0.);
        // To the right, then below, then to the left and a little above.
        assert_eq!(
            sides(a, None, card(300., 20.), None),
            (Side::Right, Side::Left)
        );
        assert_eq!(
            sides(a, None, card(10., 200.), None),
            (Side::Bottom, Side::Top)
        );
        assert_eq!(
            sides(a, None, card(-400., -30.), None),
            (Side::Left, Side::Right)
        );
        // One side given: the other faces it.
        assert_eq!(
            sides(a, Some(Side::Bottom), card(300., 20.), None),
            (Side::Bottom, Side::Left)
        );
        assert_eq!(
            sides(a, None, card(300., 20.), Some(Side::Top)),
            (Side::Right, Side::Top)
        );
        // Both given: kept, whatever faces what.
        assert_eq!(
            sides(a, Some(Side::Left), card(300., 20.), Some(Side::Right)),
            (Side::Left, Side::Right)
        );
        // A card to itself: never the same side twice.
        let (from, to) = sides(a, None, a, None);
        assert_ne!(from, to);
        // A side the canvas does not know is left out.
        assert_eq!(Side::of(Some(canvas::Side::Other("middle"))), None);
        assert_eq!(Side::of(Some(canvas::Side::Top)), Some(Side::Top));
    }

    #[test]
    fn an_edge_let_go_on_a_card_reaches_its_nearest_side() {
        let b = card(400., 0.);
        assert_eq!(nearest(b, Point::new(402., 30.)), Side::Left);
        assert_eq!(nearest(b, Point::new(497., 40.)), Side::Right);
        assert_eq!(nearest(b, Point::new(450., 58.)), Side::Bottom);
        assert_eq!(nearest(b, Point::new(450., 3.)), Side::Top);
        // Just outside, still the side it is beside.
        assert_eq!(nearest(b, Point::new(396., 30.)), Side::Left);
        // The free end of an edge being drawn faces back where it comes from.
        let at = Point::new(0., 0.);
        assert_eq!(facing(at, Point::new(-100., 20.)), Side::Left);
        assert_eq!(facing(at, Point::new(10., 50.)), Side::Bottom);
        assert_eq!(facing(at, Point::new(10., -50.)), Side::Top);
        assert_eq!(facing(at, Point::new(80., -50.)), Side::Right);
        let names: Vec<&str> = Side::ALL.iter().map(|side| side.name()).collect();
        assert_eq!(names, ["top", "right", "bottom", "left"]);
    }

    #[test]
    fn the_curve_leaves_and_reaches_along_the_sides_normals() {
        let line = Line::new(
            card(0., 0.),
            None,
            card(300., 200.),
            Some(Side::Top),
            false,
            false,
        );
        assert_eq!(line.from, Point::new(100., 30.));
        assert_eq!(line.to, Point::new(350., 200.));
        let (start, end) = (unit(line.tangent(0.)), unit(line.tangent(1.)));
        assert!(close(start.x, 1.) && close(start.y, 0.), "{start:?}");
        // Into the card's top: downwards.
        assert!(close(end.x, 0.) && close(end.y, 1.), "{end:?}");
        // The control points' distance follows the gap, within bounds.
        let near = Line::new(card(0., 0.), None, card(110., 0.), None, false, false);
        assert!(close(near.c1.x - near.from.x, MIN_BEND));
        let far = Line::new(card(0., 0.), None, card(5000., 0.), None, false, false);
        assert!(close(far.c1.x - far.from.x, MAX_BEND));
        let mid = Line::new(card(0., 0.), None, card(300., 0.), None, false, false);
        assert!(close(mid.c1.x - mid.from.x, 200. * BEND));
    }

    #[test]
    fn an_arrow_points_into_its_card_along_the_last_tangent() {
        let line = Line::new(
            card(0., 0.),
            Some(Side::Bottom),
            card(300., 200.),
            Some(Side::Left),
            false,
            true,
        );
        let [tip, a, b] = line.to_arrow.unwrap();
        assert_eq!(tip, Side::Left.middle(card(300., 200.)));
        let base = Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.);
        // From its base to its tip: rightwards, into the card's left side...
        let along = unit(tip.minus(base));
        assert!(close(along.x, 1.) && close(along.y, 0.), "{along:?}");
        assert!(close(tip.distance(base), ARROW_LENGTH));
        assert!(close(a.distance(b), ARROW_WIDTH));
        // ...as the curve goes where it stops.
        let last = unit(line.tangent(1.));
        assert!(close(last.x, along.x) && close(last.y, along.y), "{last:?}");
        assert!(line.from_arrow.is_none());
    }

    #[test]
    fn the_curve_ends_at_its_arrows_base() {
        let (a, b) = (card(0., 0.), card(400., 300.));
        let line = Line::new(a, None, b, None, true, true);
        for (arrow, end) in [(line.from_arrow, line.from), (line.to_arrow, line.to)] {
            let [_, left, right] = arrow.unwrap();
            let base = Point::new((left.x + right.x) / 2., (left.y + right.y) / 2.);
            assert!(
                close(end.x, base.x) && close(end.y, base.y),
                "{end:?} {base:?}"
            );
        }
        // Without an arrow, the curve goes to the side's middle.
        let plain = Line::new(a, None, b, None, false, false);
        assert_eq!(plain.from, Side::Right.middle(a));
        assert_eq!(plain.to, Side::Left.middle(b));
        // The curve is sampled in `SEGMENTS`, the arrows' tips besides.
        assert_eq!(plain.samples().len(), SEGMENTS + 1);
        assert_eq!(line.samples().len(), SEGMENTS + 3);
        assert_eq!(line.samples()[0], Side::Right.middle(a));
    }

    fn anchor(card: usize, rect: Rect, side: Option<Side>, arrow: bool) -> Anchor<usize> {
        Anchor {
            card,
            rect,
            side,
            arrow,
        }
    }

    /// Whether the segments `a`-`b` and `c`-`d` cross, each strictly inside the other.
    fn crossing(a: Point, b: Point, c: Point, d: Point) -> bool {
        let turn =
            |p: Point, q: Point, r: Point| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
        turn(c, d, a) * turn(c, d, b) < 0. && turn(a, b, c) * turn(a, b, d) < 0.
    }

    /// The curve of `line` finely sampled, as far as it stays within `reach` of `from`.
    fn near(line: &Line, from: Point, reach: f32) -> Vec<Point> {
        (0..=400)
            .map(|i| line.point(i as f32 / 400.))
            .take_while(|p| p.distance(from) <= reach)
            .collect()
    }

    #[test]
    fn edges_leaving_one_side_fan_out_from_its_middle_without_crossing() {
        // A storyboard: one card, three variants to its right, above, level and below; listed
        // out of their order down the board, and the sides left out.
        let a = card(0., 0.);
        let variants = [card(300., 200.), card(300., -200.), card(300., 0.)];
        let edges: Vec<_> = variants
            .iter()
            .enumerate()
            .map(|(i, v)| (anchor(0, a, None, false), anchor(i + 1, *v, None, false)))
            .collect();
        let lines = fan(&edges);
        assert_eq!(lines.len(), 3);
        let start = Side::Right.middle(a);
        for line in &lines {
            assert_eq!(line.from, start, "one shared point");
        }
        // They leave it each its own way, ordered as their variants, the highest first...
        let ways: Vec<Point> = lines.iter().map(|line| unit(line.tangent(0.))).collect();
        assert!(ways.iter().all(|way| way.x > 0.), "{ways:?}");
        assert!(
            ways[1].y < ways[2].y - 0.1 && ways[2].y < ways[0].y - 0.1,
            "{ways:?}"
        );
        // ...and never cross within the source's first 40 units, where they stand apart.
        let reach = 40.;
        let curves: Vec<Vec<Point>> = lines.iter().map(|l| near(l, start, reach)).collect();
        for (i, one) in curves.iter().enumerate() {
            for other in &curves[i + 1..] {
                for p in one.windows(2).skip(1) {
                    for q in other.windows(2).skip(1) {
                        assert!(!crossing(p[0], p[1], q[0], q[1]), "{p:?} {q:?}");
                    }
                }
                let (p, q) = (one[one.len() - 1], other[other.len() - 1]);
                assert!(p.distance(q) > 8., "{p:?} {q:?}");
            }
        }
        // Each still reaches its variant's facing side.
        for (line, v) in lines.iter().zip(&variants) {
            assert_eq!(line.to, Side::Left.middle(*v));
        }
    }

    #[test]
    fn edges_reaching_one_side_fan_in_and_their_arrows_follow() {
        let target = card(400., 0.);
        let sources = [card(0., -250.), card(0., 0.), card(0., 250.)];
        let edges: Vec<_> = sources
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let to = anchor(0, target, Some(Side::Left), true);
                (anchor(i + 1, *s, Some(Side::Right), false), to)
            })
            .collect();
        let lines = fan(&edges);
        let end = Side::Left.middle(target);
        let mut ways = Vec::new();
        for line in &lines {
            let [tip, l, r] = line.to_arrow.unwrap();
            assert_eq!(tip, end, "the arrows meet at the side's middle");
            let base = Point::new((l.x + r.x) / 2., (l.y + r.y) / 2.);
            assert!(close(line.to.x, base.x) && close(line.to.y, base.y));
            // Each arrow along its own curve's last tangent.
            let along = unit(tip.minus(base));
            let last = unit(line.tangent(1.));
            assert!(close(last.x, along.x) && close(last.y, along.y), "{last:?}");
            ways.push(along);
        }
        // Coming each from its source's side: downwards from above, upwards from below.
        assert!(
            ways[0].y > 0.1 && close(ways[1].y, 0.) && ways[2].y < -0.1,
            "{ways:?}"
        );
    }

    #[test]
    fn two_edges_between_the_same_sides_keep_apart() {
        let (a, b) = (card(0., 0.), card(300., 0.));
        let pairs = [
            // There and back, then twice the same way, then down a column.
            (
                (anchor(0, a, None, false), anchor(1, b, None, false)),
                (anchor(1, b, None, false), anchor(0, a, None, false)),
            ),
            (
                (anchor(0, a, None, false), anchor(1, b, None, true)),
                (anchor(0, a, None, false), anchor(1, b, None, true)),
            ),
            (
                (
                    anchor(0, a, None, false),
                    anchor(2, card(0., 300.), None, false),
                ),
                (
                    anchor(2, card(0., 300.), None, false),
                    anchor(0, a, None, false),
                ),
            ),
            // Diagonally: a's right to the top of a card below and to the right.
            (
                (
                    anchor(0, a, None, false),
                    anchor(3, card(150., 200.), None, false),
                ),
                (
                    anchor(3, card(150., 200.), None, false),
                    anchor(0, a, None, false),
                ),
            ),
            // The same side of both: right to right.
            (
                (
                    anchor(0, a, Some(Side::Right), false),
                    anchor(1, b, Some(Side::Right), false),
                ),
                (
                    anchor(1, b, Some(Side::Right), false),
                    anchor(0, a, Some(Side::Right), false),
                ),
            ),
        ];
        for (one, other) in pairs {
            let lines = fan(&[one, other]);
            let curve = |line: &Line| -> Vec<Point> {
                (0..=200).map(|i| line.point(i as f32 / 200.)).collect()
            };
            let (p, q) = (curve(&lines[0]), curve(&lines[1]));
            // Apart but at their shared ends: no crossing between them.
            let inner = |c: &[Point]| c[1..c.len() - 1].to_vec();
            for s in inner(&p).windows(2) {
                for t in inner(&q).windows(2) {
                    assert!(!crossing(s[0], s[1], t[0], t[1]), "{s:?} {t:?}");
                }
            }
            let (m, n) = (lines[0].middle(), lines[1].middle());
            assert!(m.distance(n) > 20., "{m:?} {n:?}");
        }
    }

    #[test]
    fn an_edge_alone_on_its_sides_is_drawn_as_before() {
        let (a, b, c) = (card(0., 0.), card(300., 20.), card(10., 300.));
        let edges = [
            (anchor(0, a, None, false), anchor(1, b, None, true)),
            (
                anchor(0, a, Some(Side::Bottom), true),
                anchor(2, c, None, false),
            ),
        ];
        let lines = fan(&edges);
        assert_eq!(lines[0], Line::new(a, None, b, None, false, true));
        assert_eq!(
            lines[1],
            Line::new(a, Some(Side::Bottom), c, None, true, false)
        );
        assert!(fan::<usize>(&[]).is_empty());
    }

    #[test]
    fn the_distance_to_the_pointer_is_measured_to_the_curve() {
        // Two cards side by side: the curve is the straight line between them.
        let line = Line::new(card(0., 0.), None, card(300., 0.), None, false, true);
        assert!(close(line.distance(Point::new(200., 30.)), 0.));
        assert!(close(line.distance(Point::new(200., 36.)), 6.));
        assert!(close(line.distance(Point::new(200., 20.)), 10.));
        // Beyond an end, to that end; the arrow's tip counts.
        assert!(close(line.distance(Point::new(90., 30.)), 10.));
        assert!(close(line.distance(Point::new(299., 30.)), 0.));
        // A bent curve: its middle is on it, a point off it is not.
        let bent = Line::new(
            card(0., 0.),
            None,
            card(300., 300.),
            Some(Side::Top),
            false,
            false,
        );
        assert!(bent.distance(bent.middle()) < 0.5);
        assert!(bent.distance(Point::new(100., 300.)) > 50.);
        // Its extent follows the curve, within its bounds.
        let (e, b) = (bent.extent(), bent.bounds);
        assert!(e.x >= b.x && e.y >= b.y && e.width <= b.width && e.height <= b.height);
        assert!(
            close(e.x, bent.from.x) && close(e.y + e.height, bent.to.y),
            "{e:?}"
        );
        assert!(bent.samples().iter().all(|p| {
            p.x >= b.x - 1e-3
                && p.y >= b.y - 1e-3
                && p.x <= b.x + b.width + 1e-3
                && p.y <= b.y + b.height + 1e-3
        }));
    }
}
