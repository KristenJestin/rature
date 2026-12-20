//! The minimap: the whole canvas in small, in a corner of its board, each card a block in its
//! colour and the part the board shows as a frame; a press in it moves the camera there, a drag
//! goes on moving it. Its geometry is free of GPUI.
// Stubs until the board uses them.
#![cfg_attr(not(test), allow(dead_code))]

use crate::canvas_view::{Area, Camera};

/// The minimap's size on screen, whatever the board's.
pub const WIDTH: f32 = 200.;
pub const HEIGHT: f32 = 140.;
/// The room inside it, around the canvas drawn.
pub const PAD: f32 = 8.;

/// The part of the canvas the minimap draws.
pub fn extent(_all: Option<Area>, seen: Area) -> Area {
    seen
}

/// How `extent` is drawn in a minimap `width` by `height`.
pub fn fit(_extent: Area, _width: f32, _height: f32) -> Option<Camera> {
    None
}

/// Whether everything on the board, `all`, is in sight in `seen`.
pub fn fits(_all: Option<Area>, _seen: Area) -> bool {
    true
}

/// Whether the minimap is shown.
pub fn shown(_asked: Option<bool>, _all: Option<Area>, _seen: Area) -> bool {
    false
}

/// The camera once the minimap `map` was pressed at `at`.
pub fn pressed(camera: Camera, _map: Camera, _at: (f32, f32), _width: f32, _height: f32) -> Camera {
    camera
}

#[cfg(test)]
mod tests {
    use super::{HEIGHT, PAD, WIDTH, extent, fit, fits, pressed, shown};
    use crate::canvas_view::{Area, Camera};

    fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    /// Near enough, for values as large as `scale`.
    fn near(a: f32, b: f32, scale: f32) -> bool {
        (a - b).abs() <= 1e-3 * scale.abs().max(1.)
    }

    /// `extent` drawn whole inside the minimap's room, in its middle, filling it one way, its
    /// aspect kept.
    fn drawn_whole(extent: Area) {
        let map = fit(extent, WIDTH, HEIGHT).unwrap_or_else(|| panic!("no map for {extent:?}"));
        assert!(map.zoom.is_finite() && map.zoom > 0., "{map:?}");
        let drawn = map.on_screen(extent);
        let said = format!("{extent:?} drawn at {drawn:?}");
        assert!(drawn.x >= PAD - 0.01 && drawn.y >= PAD - 0.01, "{said}");
        assert!(drawn.x + drawn.width <= WIDTH - PAD + 0.01, "{said}");
        assert!(drawn.y + drawn.height <= HEIGHT - PAD + 0.01, "{said}");
        assert!(near(drawn.x + drawn.width / 2., WIDTH / 2., 1.), "{said}");
        assert!(near(drawn.y + drawn.height / 2., HEIGHT / 2., 1.), "{said}");
        let fills =
            near(drawn.width, WIDTH - 2. * PAD, 1.) || near(drawn.height, HEIGHT - 2. * PAD, 1.);
        assert!(fills, "{said}");
        // One zoom both ways: the aspect kept.
        assert!(
            near(
                drawn.width * extent.height,
                drawn.height * extent.width,
                drawn.width * extent.height
            ),
            "{said}"
        );
    }

    /// The minimap's scale for a board of any extent: drawn whole in its middle, its aspect kept;
    /// none for one past what an `f32` holds.
    #[test]
    fn the_minimap_draws_a_board_of_any_extent_whole() {
        let seen = area(-400., -300., 800., 600.);
        // Empty: what the board shows alone.
        assert_eq!(extent(None, seen), seen);
        drawn_whole(extent(None, seen));
        // One point: in the middle, at a finite scale.
        let point = area(25., -40., 0., 0.);
        let map = fit(point, WIDTH, HEIGHT).expect("a map for a point");
        assert!(map.zoom.is_finite() && map.zoom > 0.);
        let (x, y) = map.to_screen(25., -40.);
        assert!(
            near(x, WIDTH / 2., 1.) && near(y, HEIGHT / 2., 1.),
            "{x} {y}"
        );
        // Huge, very wide, very tall, and all of them with the board's view.
        for board in [
            area(-5e5, -5e5, 1e6, 1e6),
            area(3e7, 0., 2e9, 1e9),
            area(0., 0., 100_000., 10.),
            area(0., 0., 10., 100_000.),
            area(-50., 20., 300., 200.),
        ] {
            drawn_whole(board);
            drawn_whole(extent(Some(board), seen));
        }
        // Past what an `f32` holds: no minimap rather than a broken one.
        let apart = area(-3e38, 0., 3e38, 10.).union(area(3e38, 0., 3e37, 10.));
        assert_eq!(fit(apart, WIDTH, HEIGHT), None);
    }

    /// What the board shows is part of the extent: its frame never falls outside the minimap.
    #[test]
    fn the_minimap_takes_in_the_board_s_view() {
        let all = area(0., 0., 1000., 500.);
        let seen = area(-2000., 300., 800., 600.);
        let both = extent(Some(all), seen);
        assert_eq!(both, area(-2000., 0., 3000., 900.));
        let map = fit(both, WIDTH, HEIGHT).unwrap();
        let frame = map.on_screen(seen);
        assert!(frame.x >= PAD - 0.01 && frame.y + frame.height <= HEIGHT - PAD + 0.01);
    }

    /// A press in the minimap centres the camera on the canvas's point under it, at its zoom.
    #[test]
    fn a_press_in_the_minimap_centres_the_camera_there() {
        let (width, height) = (800., 600.);
        let camera = Camera {
            x: 0.,
            y: 0.,
            zoom: 0.5,
        };
        let map = fit(area(0., 0., 2000., 1000.), WIDTH, HEIGHT).unwrap();
        for (x, y) in [
            (1500., 250.),
            (1000., 500.),
            (0., 0.),
            (2000., 1000.),
            (-300., 40.),
        ] {
            let at = map.to_screen(x, y);
            let moved = pressed(camera, map, at, width, height);
            assert_eq!(moved.zoom, camera.zoom);
            let (cx, cy) = moved.to_canvas(width / 2., height / 2.);
            assert!(
                near(cx, x, 2000.) && near(cy, y, 2000.),
                "{x} {y}: {moved:?}"
            );
        }
        // The middle of the minimap: the middle of the board.
        let moved = pressed(camera, map, (WIDTH / 2., HEIGHT / 2.), width, height);
        let (cx, cy) = moved.to_canvas(width / 2., height / 2.);
        assert!(near(cx, 1000., 2000.) && near(cy, 500., 2000.), "{moved:?}");
    }

    /// Hidden when the whole board is in sight, unless `o` asked for it; shown when it is not,
    /// unless `o` hid it.
    #[test]
    fn the_minimap_is_hidden_while_the_whole_board_is_in_sight() {
        let seen = area(-400., -300., 800., 600.);
        let inside = area(-100., -100., 300., 200.);
        let larger = area(-100., -100., 3000., 200.);
        let aside = area(500., 0., 10., 10.);
        assert!(fits(None, seen));
        assert!(fits(Some(inside), seen));
        assert!(fits(Some(seen), seen));
        assert!(!fits(Some(larger), seen));
        assert!(!fits(Some(aside), seen));
        assert!(!shown(None, None, seen));
        assert!(!shown(None, Some(inside), seen));
        assert!(shown(None, Some(larger), seen));
        assert!(shown(Some(true), Some(inside), seen));
        assert!(!shown(Some(false), Some(larger), seen));
    }

    /// `o` shows the minimap on a canvas, and the outline anywhere else, the keys bound in
    /// `main`'s order: the board's, then the window's, which win a tie.
    #[test]
    fn o_toggles_the_minimap_on_a_canvas_and_opens_the_outline_elsewhere() {
        use crate::canvas_view::{ToggleMinimap, keys};
        use crate::workspace::{self, Outline};
        use gpui_kit::{KeyContext, Keymap, Keystroke};
        let mut keymap = Keymap::new(keys());
        keymap.add_bindings(workspace::keys());
        let o = [Keystroke::parse("o").unwrap()];
        let first = |contexts: &[&str]| {
            let stack: Vec<KeyContext> = contexts
                .iter()
                .map(|context| KeyContext::parse(context).unwrap())
                .collect();
            let (bindings, _) = keymap.bindings_for_input(&o, &stack);
            bindings
                .first()
                .map(|binding| binding.action().as_any().type_id())
        };
        let minimap = Some(std::any::TypeId::of::<ToggleMinimap>());
        let outline = Some(std::any::TypeId::of::<Outline>());
        assert_eq!(first(&["Workspace", "Reader Canvas"]), minimap);
        assert_eq!(first(&["Workspace", "Reader"]), outline);
    }
}
