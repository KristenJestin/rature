//! Freehand strokes drawn on a canvas with the pen (`P`), free of GPUI: the points a drag
//! records, in the canvas's pixels, and the outline `perfect_freehand` draws around them, its
//! thickness following the hand's speed. The pressure is simulated from the distance between two
//! points the pointer sent one after the other: a fast hand draws thinner, no tablet needed.
//!
//! The canvas keeps a stroke's points ([`crate::canvas::Stroke`]), never its outline: the same
//! points always give the same outline. The board fills the outline as one path per stroke,
//! built again only when the zoom changes.

use perfect_freehand::{InputPoint, StrokeOptions, get_stroke};

/// A stroke's thickness at an even speed, in the canvas's pixels: one size to begin with.
pub const SIZE: f64 = 4.;
/// How much the speed thins a stroke, from 0 (not at all) to 1.
const THINNING: f64 = 0.6;
/// What a point is kept to, in the canvas's pixels: a tenth of one.
const PRECISION: f64 = 10.;
/// The most points a stroke keeps, and an outline is drawn around: past them (a minute of
/// drawing, or a file made to freeze the window), they are taken evenly ([`thinned`]), so that
/// the outline stays a polygon the window fills in a frame. The window writes no stroke of more:
/// the bound `rature canvas` is to hold the strokes it writes to (#82).
pub const MOST: usize = 4096;
/// The most points an outline has: a hand that zigzags gives a dozen or more for each point it
/// goes through, and a path filled is cut into triangles counted in 16 bits, 65,535 at most.
/// Past them, the outline is drawn around fewer points, taken evenly, until it fits.
pub const MOST_OUTLINE: usize = 16_384;

/// A point of a stroke as it is kept: rounded to [`PRECISION`], so that the stroke drawn while
/// the pen moves is the one the file gives back.
pub fn kept(x: f64, y: f64) -> [f64; 2] {
    let round = |v: f64| (v * PRECISION).round() / PRECISION;
    [round(x), round(y)]
}

/// The outline of the stroke through `points`, in the canvas's pixels, `size` thick at an even
/// speed: a closed polygon of [`MOST_OUTLINE`] points at most, empty for no point. `done`: the
/// stroke is finished and its end capped; while it is drawn, its end follows the pointer.
pub fn outline(points: &[[f64; 2]], size: f64, done: bool) -> Vec<[f64; 2]> {
    if !size.is_finite() || size <= 0. || points.iter().flatten().any(|v| !v.is_finite()) {
        return Vec::new();
    }
    // Fewer points each time, as many fewer as the outline is too long: the same points always
    // end on the same count, so on the same outline.
    let mut count = points.len().min(MOST);
    loop {
        let drawn = outline_of(&taken(points, count), size, done);
        if drawn.len() <= MOST_OUTLINE {
            return drawn;
        }
        if count <= 2 {
            return Vec::new();
        }
        count = (count * MOST_OUTLINE / drawn.len()).clamp(2, count - 1);
    }
}

/// The outline `perfect_freehand` draws around `points`, all of them.
fn outline_of(points: &[[f64; 2]], size: f64, done: bool) -> Vec<[f64; 2]> {
    let input: Vec<InputPoint> = points
        .iter()
        .map(|&point| InputPoint::Array(point, None))
        .collect();
    let options = StrokeOptions {
        size: Some(size),
        thinning: Some(THINNING),
        smoothing: Some(0.5),
        streamline: Some(0.5),
        simulate_pressure: Some(true),
        last: Some(done),
        ..StrokeOptions::default()
    };
    get_stroke(&input, &options)
}

/// `points`, or [`MOST`] of them taken evenly when there are more: the first and the last
/// always among them, so that the stroke still starts and ends where the hand did.
pub fn thinned(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    taken(points, MOST)
}

/// `points`, or `most` of them (two at least) taken evenly when there are more, the first and
/// the last among them.
fn taken(points: &[[f64; 2]], most: usize) -> Vec<[f64; 2]> {
    let most = most.max(2);
    if points.len() <= most {
        return points.to_vec();
    }
    let last = points.len() - 1;
    (0..most).map(|i| points[i * last / (most - 1)]).collect()
}

/// The box around `points`, as `(x, y, width, height)`, widened by `size` all round so that it
/// holds the outline; `None` for no point.
pub fn bounds(points: &[[f64; 2]], size: f64) -> Option<(f64, f64, f64, f64)> {
    let first = points.first()?;
    let (mut left, mut top, mut right, mut bottom) = (first[0], first[1], first[0], first[1]);
    for &[x, y] in points {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
    }
    Some((
        left - size,
        top - size,
        right - left + 2. * size,
        bottom - top + 2. * size,
    ))
}

/// How far the point `at` is from the line through `points`, in the canvas's pixels: what
/// finds the stroke under the pointer. Infinite for no point.
pub fn distance(points: &[[f64; 2]], at: [f64; 2]) -> f64 {
    match points {
        [] => f64::INFINITY,
        [only] => length(sub(at, *only)),
        _ => points
            .windows(2)
            .map(|pair| to_segment(at, pair[0], pair[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

fn to_segment(at: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = sub(b, a);
    let squared = ab[0] * ab[0] + ab[1] * ab[1];
    if squared == 0. {
        return length(sub(at, a));
    }
    let ap = sub(at, a);
    let t = ((ap[0] * ab[0] + ap[1] * ab[1]) / squared).clamp(0., 1.);
    length(sub(at, [a[0] + ab[0] * t, a[1] + ab[1] * t]))
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(v: [f64; 2]) -> f64 {
    v[0].hypot(v[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight line from (0, 0) to (200, 0), a point every `step`: the pointer sends its
    /// moves at an even rate, so that a fast hand leaves them further apart.
    fn line(step: f64) -> Vec<[f64; 2]> {
        let count = (200. / step) as usize;
        (0..=count).map(|i| [i as f64 * step, 0.]).collect()
    }

    /// How far the outline stands from the line, on average, along its middle: the caps at
    /// its ends left out.
    fn half_width(points: &[[f64; 2]]) -> f64 {
        let middle: Vec<f64> = outline(points, SIZE, true)
            .into_iter()
            .filter(|[x, _]| (60.0..=140.0).contains(x))
            .map(|[_, y]| y.abs())
            .collect();
        assert!(!middle.is_empty(), "the outline passes the middle");
        middle.iter().sum::<f64>() / middle.len() as f64
    }

    #[test]
    fn the_same_points_give_the_same_outline() {
        let points: Vec<[f64; 2]> = (0..80)
            .map(|i| {
                let t = f64::from(i) / 10.;
                kept(t * 25., (t * 1.3).sin() * 40.)
            })
            .collect();
        let first = outline(&points, SIZE, true);
        assert!(first.len() > 3, "a polygon");
        assert_eq!(first, outline(&points, SIZE, true));
        assert_eq!(first, outline(&points.clone(), SIZE, true));
    }

    #[test]
    fn a_fast_stroke_is_thinner_than_a_slow_one() {
        let (slow, fast) = (half_width(&line(1.)), half_width(&line(20.)));
        assert!(
            fast < slow * 0.8,
            "fast {fast:.2} should be well under slow {slow:.2}"
        );
    }

    #[test]
    fn a_dot_and_nothing_have_their_outline() {
        assert!(outline(&[], SIZE, true).is_empty());
        // A press let go where it was: a dot.
        assert!(!outline(&[[10., 10.]], SIZE, true).is_empty());
        assert!(outline(&[[f64::NAN, 0.]], SIZE, true).is_empty());
    }

    #[test]
    fn a_stroke_of_too_many_points_is_outlined_around_some_of_them() {
        // A zigzag of 100,000 points, as a file could hold.
        let points: Vec<[f64; 2]> = (0..100_000)
            .map(|i| [f64::from(i % 2) * 100., f64::from(i) / 1000.])
            .collect();
        let all = outline(&points, SIZE, true);
        assert!(!all.is_empty());
        assert!(all.len() <= MOST_OUTLINE, "{} points", all.len());
        assert_eq!(all, outline(&points, SIZE, true));
    }

    #[test]
    fn a_zigzag_of_the_most_points_has_an_outline_a_path_can_fill() {
        // Its outline around all of them would hold some 50,000 points, past what a path's
        // triangles are counted in.
        let points: Vec<[f64; 2]> = (0..MOST)
            .map(|i| [(i % 2) as f64 * 100., i as f64 / 1000.])
            .collect();
        let drawn = outline(&points, SIZE, true);
        assert!(!drawn.is_empty());
        assert!(drawn.len() <= MOST_OUTLINE, "{} points", drawn.len());
        assert_eq!(drawn, outline(&points, SIZE, true));
        // A stroke drawn by hand is outlined around all its points.
        let line: Vec<[f64; 2]> = (0..MOST).map(|i| [i as f64, 0.]).collect();
        assert_eq!(outline(&line, SIZE, true), outline_of(&line, SIZE, true));
    }

    #[test]
    fn too_many_points_are_thinned_evenly_to_the_most_ends_kept() {
        let few: Vec<[f64; 2]> = (0..MOST).map(|i| [i as f64, 0.]).collect();
        assert_eq!(thinned(&few), few);
        let many: Vec<[f64; 2]> = (0..MOST * 3 + 7).map(|i| [i as f64, 0.]).collect();
        let kept = thinned(&many);
        assert_eq!(kept.len(), MOST);
        assert_eq!(kept.first(), many.first());
        assert_eq!(kept.last(), many.last());
        // Evenly: no gap more than one step wider than another, in order.
        let gaps: Vec<f64> = kept.windows(2).map(|w| w[1][0] - w[0][0]).collect();
        let (least, most) = gaps
            .iter()
            .fold((f64::INFINITY, 0_f64), |(l, m), &g| (l.min(g), m.max(g)));
        assert!(least >= 1. && most - least <= 1., "gaps {least} to {most}");
    }

    #[test]
    fn a_point_is_kept_to_a_tenth() {
        assert_eq!(kept(1.04, -2.36), [1.0, -2.4]);
        assert_eq!(kept(3., 0.25), [3., 0.3]);
    }

    #[test]
    fn the_pointer_finds_the_line_nearest_it() {
        let points = [[0., 0.], [100., 0.], [100., 100.]];
        assert_eq!(distance(&points, [50., 4.]), 4.);
        assert_eq!(distance(&points, [103., 50.]), 3.);
        assert_eq!(distance(&points, [-3., -4.]), 5.);
        assert_eq!(distance(&[[1., 1.]], [4., 5.]), 5.);
        assert_eq!(distance(&[], [0., 0.]), f64::INFINITY);
        assert_eq!(
            bounds(&points, SIZE),
            Some((-SIZE, -SIZE, 100. + 2. * SIZE, 100. + 2. * SIZE))
        );
    }
}
