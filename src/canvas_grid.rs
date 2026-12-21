//! The board's grid, free of GPUI: the levels drawn at a zoom, and a card's edges snapped to its
//! step. The grid is a window's aid: the canvas keeps no trace of it, and `rature canvas` writes
//! positions exactly as given.

/// The grid's step, in the canvas's pixels.
pub const STEP: f32 = 20.;
/// A stronger line every so many steps.
pub const STRONG: u32 = 5;
/// Under this spacing on screen a level is not drawn: the grid never gets dense.
const LEAST: f32 = 8.;
/// From this spacing on screen a level is drawn whole; between the two it fades.
const CLEAR: f32 = 16.;

/// A level of the grid as drawn at a zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// Its spacing, in the canvas's pixels.
    pub step: f32,
    pub strong: bool,
    /// How much of its ink it is drawn with, 0 to 1.
    pub shown: f32,
}

/// The levels drawn at `zoom`, the finest first: each fades out as its spacing on screen comes
/// down to [`LEAST`], so that at the smallest zooms only the strong steps remain, then none.
pub fn levels(zoom: f32) -> Vec<Level> {
    [(STEP, false), (STEP * STRONG as f32, true)]
        .into_iter()
        .filter_map(|(step, strong)| {
            let shown = ((step * zoom - LEAST) / (CLEAR - LEAST)).clamp(0., 1.);
            (shown > 0.).then_some(Level {
                step,
                strong,
                shown,
            })
        })
        .collect()
}

/// `value` on the nearest line of the grid.
pub fn on_grid(value: f32) -> f32 {
    (value / STEP).round() * STEP
}

/// The move by (`dx`, `dy`) that puts the card at `anchor`'s top left corner, the card the
/// pointer holds, on the grid nearest to where the pointer has it. The other cards held move as
/// much, keeping their places from it.
pub fn snapped_by(anchor: (f32, f32), dx: f32, dy: f32) -> (f32, f32) {
    (
        on_grid(anchor.0 + dx) - anchor.0,
        on_grid(anchor.1 + dy) - anchor.1,
    )
}

/// `value` moved by `steps` lines of the grid: a value between two lines counts the next one
/// in that direction as its first step.
pub fn stepped(value: f32, steps: i32) -> f32 {
    let from = match steps.signum() {
        1 => (value / STEP).floor(),
        -1 => (value / STEP).ceil(),
        _ => return value,
    };
    (from + steps as f32) * STEP
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_view::{MAX_ZOOM, MIN_ZOOM};

    /// Every zoom the board can have, and further out: no level is drawn closer than 8 px on
    /// screen, the fine one goes before the strong one, and none is left at last.
    #[test]
    fn the_levels_drawn_are_never_closer_than_8_px() {
        let mut zoom = 0.01;
        while zoom <= MAX_ZOOM {
            for level in levels(zoom) {
                assert!(level.step * zoom > LEAST, "{zoom}: {level:?}");
                assert!(level.shown > 0. && level.shown <= 1.);
            }
            zoom *= 1.05;
        }
        let steps = |zoom: f32| -> Vec<(f32, bool)> {
            levels(zoom).iter().map(|l| (l.step, l.strong)).collect()
        };
        assert_eq!(steps(1.), [(20., false), (100., true)]);
        assert_eq!(levels(1.)[0].shown, 1.);
        assert_eq!(steps(3.), [(20., false), (100., true)]);
        // The fine step fades between 16 and 8 px: half of it at 12.
        let fading = levels(0.6)[0];
        assert!((fading.shown - 0.5).abs() < 1e-4, "{fading:?}");
        assert_eq!(steps(0.5), [(20., false), (100., true)]);
        assert_eq!(steps(0.39), [(100., true)]);
        assert_eq!(steps(MIN_ZOOM), [(100., true)]);
        assert!(levels(MIN_ZOOM)[0].shown < 1.);
        assert!(levels(0.07).is_empty());
    }

    #[test]
    fn a_held_card_snaps_its_corner_to_the_nearest_line() {
        // At (5, -3), dragged by (28, 14): to (33, 11), so (40, 20).
        assert_eq!(snapped_by((5., -3.), 28., 14.), (35., 23.));
        // A card already on the grid, dragged by less than half a step, stays.
        assert_eq!(snapped_by((40., 20.), 9., -9.), (0., 0.));
        assert_eq!(snapped_by((-40., 0.), -11., 31.), (-20., 40.));
    }

    #[test]
    fn a_step_goes_to_the_next_line_first() {
        assert_eq!(stepped(40., 1), 60.);
        assert_eq!(stepped(40., -1), 20.);
        assert_eq!(stepped(45., 1), 60.);
        assert_eq!(stepped(45., -1), 40.);
        assert_eq!(stepped(-5., -1), -20.);
        assert_eq!(stepped(-5., 1), 0.);
        assert_eq!(stepped(45., 5), 140.);
        assert_eq!(stepped(0., -5), -100.);
        assert_eq!(stepped(7., 0), 7.);
    }
}
