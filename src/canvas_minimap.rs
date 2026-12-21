//! The minimap: the whole canvas in small, in a corner of its board, each card a block in its
//! colour and the part the board shows as a frame; a press in it moves the camera there, a drag
//! goes on moving it. Its geometry is free of GPUI; the board paints it in one element
//! ([`painted`]), every card a quad of it, whatever their number.

use std::rc::Rc;
use std::sync::{Arc, Weak};

use gpui_design_system::Palette;
use gpui_kit::*;

use crate::canvas_view::{Area, Camera, CanvasFile, CardKind, tint};

/// The minimap's size on screen, whatever the board's.
pub const WIDTH: f32 = 200.;
pub const HEIGHT: f32 = 140.;
/// The room inside it, around the canvas drawn.
pub const PAD: f32 = 8.;
/// How far it stands from the board's bottom right corner.
pub const INSET: f32 = 16.;

/// The part of the canvas the minimap draws: everything on the board, `all`, and what the board
/// shows, `seen`, so that the frame of the view never falls outside it.
pub fn extent(all: Option<Area>, seen: Area) -> Area {
    all.map_or(seen, |all| all.union(seen))
}

/// How `extent` is drawn in a minimap `width` by `height`: a camera onto it at the zoom that
/// holds it whole with [`PAD`] around, in the middle, one zoom both ways so that its aspect is
/// kept; a point drawn as one pixel of the canvas. `None` for an extent past what an `f32`
/// holds: no minimap rather than one that sends the camera to infinity.
pub fn fit(extent: Area, width: f32, height: f32) -> Option<Camera> {
    let room = |side: f32| (side - 2. * PAD).max(1.);
    let zoom = (room(width) / extent.width.max(1.)).min(room(height) / extent.height.max(1.));
    let map = Camera {
        x: extent.x + extent.width / 2. - width / (2. * zoom),
        y: extent.y + extent.height / 2. - height / (2. * zoom),
        zoom,
    };
    let finite = [
        extent.x,
        extent.y,
        extent.width,
        extent.height,
        map.x,
        map.y,
        zoom,
    ]
    .iter()
    .all(|v| v.is_finite());
    (finite && zoom > 0.).then_some(map)
}

/// Whether everything on the board, `all`, is in sight in `seen`, what the board shows: an empty
/// board is.
pub fn fits(all: Option<Area>, seen: Area) -> bool {
    all.is_none_or(|all| {
        seen.x <= all.x
            && seen.y <= all.y
            && all.x + all.width <= seen.x + seen.width
            && all.y + all.height <= seen.y + seen.height
    })
}

/// Whether the minimap is shown: as `o` `asked`, else only while the whole board is not in
/// sight, when there is something to find on it.
pub fn shown(asked: Option<bool>, all: Option<Area>, seen: Area) -> bool {
    asked.unwrap_or_else(|| !fits(all, seen))
}

/// The camera once the minimap, drawn by `map`, was pressed at `at` in it, on a board `width` by
/// `height`: centred on the canvas's point under the pointer, at the zoom it had.
pub fn pressed(camera: Camera, map: Camera, at: (f32, f32), width: f32, height: f32) -> Camera {
    let (x, y) = map.to_canvas(at.0, at.1);
    Camera {
        x: x - width / (2. * camera.zoom),
        y: y - height / (2. * camera.zoom),
        zoom: camera.zoom,
    }
}

/// What the board keeps of its minimap between frames.
#[derive(Default)]
pub struct Minimap {
    /// `o`'s choice, kept while the board shows its canvas; none until then, the minimap shown
    /// only while the whole board is not in sight.
    pub asked: Option<bool>,
    /// How the minimap drew the canvas when the pointer pressed it, kept while it drags: the
    /// frame the drag moves widens the extent, which would slide the map under the pointer.
    pub held: Option<Camera>,
    /// Each card's place and colour, worked out once rather than at each frame.
    made: Option<Made>,
}

/// Each card's place and colour, as the minimap draws it.
pub type Blocks = Rc<Vec<(Area, Hsla)>>;

/// The blocks, and the file and the colours they were made from.
struct Made {
    /// Not kept alive by them: the board replaces its file whenever a card changes.
    file: Weak<CanvasFile>,
    colors: [Hsla; 5],
    blocks: Blocks,
}

impl Minimap {
    /// Each card of `file` as the minimap draws it, groups first: its place, and its colour in
    /// `p`, a group's faint.
    pub fn blocks(&mut self, file: &Arc<CanvasFile>, p: &Palette) -> Blocks {
        // What `tint` and the blocks without a colour are made of.
        let colors = [p.fail, p.wait, p.ok, p.mute, p.line2];
        if let Some(made) = &self.made
            && made.file.as_ptr() == Arc::as_ptr(file)
            && made.colors == colors
        {
            return Rc::clone(&made.blocks);
        }
        let blocks: Blocks = Rc::new(
            file.cards
                .iter()
                .map(|card| {
                    let color = card.tint.map(|t| tint(p, t));
                    let color = match card.kind {
                        CardKind::Group => color.map_or(p.line2.opacity(0.35), |c| c.opacity(0.2)),
                        _ => color.map_or(p.mute.opacity(0.75), |c| c.opacity(0.85)),
                    };
                    (card.area, color)
                })
                .collect(),
        );
        self.made = Some(Made {
            file: Arc::downgrade(file),
            colors,
            blocks: Rc::clone(&blocks),
        });
        blocks
    }
}

/// The minimap as `map` draws it, filling the element: the cards' `blocks`, the cards `found` by
/// the search, and the frame of what the board shows, `seen`; painted in one element, never one
/// per card.
pub fn painted(
    map: Camera,
    blocks: Blocks,
    found: Rc<Vec<Area>>,
    seen: Area,
    p: &Palette,
) -> AnyElement {
    let (ground, line, mark) = (p.card, p.line2, p.wait);
    // The theme's accent, or its blue when the accent is grey: as the selection is.
    let frame = crate::kit::link(p);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |area: Area| {
                let a = map.on_screen(area);
                Bounds::new(
                    bounds.origin + point(px(a.x), px(a.y)),
                    size(px(a.width.max(1.)), px(a.height.max(1.))),
                )
            };
            let clear = hsla(0., 0., 0., 0.);
            window.paint_quad(quad(
                bounds,
                px(8.),
                ground,
                px(1.),
                line,
                BorderStyle::Solid,
            ));
            for &(area, color) in blocks.iter() {
                window.paint_quad(quad(
                    at(area),
                    px(1.),
                    color,
                    px(0.),
                    clear,
                    BorderStyle::Solid,
                ));
            }
            for &area in found.iter() {
                window.paint_quad(quad(
                    at(area),
                    px(1.),
                    mark.opacity(0.6),
                    px(1.),
                    mark,
                    BorderStyle::Solid,
                ));
            }
            window.paint_quad(quad(
                at(seen),
                px(2.),
                frame.opacity(0.1),
                px(1.5),
                frame,
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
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
