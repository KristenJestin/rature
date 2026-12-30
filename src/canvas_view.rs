//! A canvas shown as a board: its cards where the canvas puts them, seen through a camera that
//! pans and zooms. Only the cards in sight are built, each with its whole text at every zoom,
//! however small it is there; the images alone follow the zoom, and the zoom alone, whether the
//! camera moves or not ([`Detail::at`]): tinted boxes further out. The reader keeps the file, its
//! watcher, its bar, back and forward; the board draws it.
//!
//! Cards are selected, moved, resized, nudged and deleted on it, each change an operation of
//! [`crate::canvas_ops`] done on a [`Board`] and written by it, off the window's thread. A double
//! click on empty space makes a text card there; a text card's Markdown is typed whole in a
//! [`LiveBlock`], written 800 ms after the last key. `w` gives the cards or the edge selected an
//! outline style of their own, drawn and clean in turn ([`sketch::Style::toggled`]); `Shift-w`
//! gives them back to the canvas's, their own removed.
//!
//! An edge is drawn from a handle at the middle of a side of the card under the pointer onto
//! another card, both sides kept. A click selects an edge: its tools give it a colour of the
//! presets and its ends, its label is typed in a [`LiveBlock`] where it is drawn, `Delete`
//! deletes it; each change an operation, undone by `Ctrl-z`.
//!
//! Cards and groups selected have a bar of tools above them ([`crate::canvas_selection`]): their
//! colour, their outline style, their order, a group's title typed in a [`LiveBlock`] of one line
//! where it is drawn, their copy, their deletion; each one action.
//!
//! What changed since the canvas was last read is drawn on it as [`crate::canvas_changes`] has
//! it: the cards' colours, the ghosts of what was deleted or moved, the cards that rise. The
//! cards an outside write added or changed are lit a moment, whatever the change marks; with `f`
//! the camera follows them, unless the user just moved it. Cards asked for from the command line
//! (`rature FILE --show IDS`) are framed, the camera moving there.
//!
//! A file card shows its file as [`crate::canvas_files`] reads it, off the main thread: a
//! Markdown file's heading, or its icon and name; in red when it is not there, or refused, its
//! real place out of the vault ([`wikilink::Bounds`]): neither read nor watched then. The folders of
//! those files are watched, and a file read again when it changes. A link card shows its
//! address. A double click or a Ctrl-click opens either: the file in the reader, at its heading,
//! back returning to the board; the address by the desktop, as a link of a page is. A Ctrl-click
//! on a link or an image of a file card's preview follows it, as on a text card's: the pointer
//! turns to a hand over one only while Ctrl is held ([`render::link_pressed`]).
//!
//! With the pen on (`p`, `Esc` to leave), a drag draws a stroke ([`crate::canvas_pen`]); a
//! stroke is selected, moved and deleted as a card is.
//!
//! The toolbar at the board's foot ([`crate::canvas_toolbar`]) chooses what a press does: the
//! selection, the hand, the pen, an edge dragged from a card, a text card, an image put down at
//! the middle of the view, a group framed by a drag; and undoes, redoes or deletes. `Esc` gives
//! the selection back.
//!
//! A file card whose file is a png, a jpeg, a gif, a webp or an SVG shows the image, contained in
//! the card and centred, from the bytes read and checked as a page's images are, never from its
//! path: a png or a jpeg decoded by GPUI off the main thread as the reader's images are; an SVG
//! drawn off the main thread at the size it is seen at once the board rests, so that it stays
//! sharp, a tinted box until it is; an animated gif or webp, as an animated image of a Markdown
//! card, played from its frames decoded off the main thread, by a view of its own, only while it
//! is in sight and large enough to be seen ([`crate::canvas_animation`]). Further out,
//! a tinted box. A group's `background` covers it, from its bytes likewise, below the edges and
//! the cards ([`CanvasView::backdrops`]). An image dropped
//! onto the board from outside the window, or dragged from the tree, makes a file card where it
//! was dropped, as wide as [`model::IMAGE_CARD_WIDTH`] and as high as its aspect makes it; any
//! other file dragged from the tree, a file card of Obsidian's size.
//!
//! An image card's caption ([`crate::canvas_caption`]) is drawn under it, at every zoom, in the card's
//! ink; a press on its text is a press on its card, beside it on what lies there. `Enter` on the
//! image card selected alone, or a double click on its caption, types it in a [`LiveBlock`] of one
//! line, which `Enter` ends. Typed blank, it is removed.
//!
//! Assistive technology is told of the cards and edges in sight (`docs/accessibility.md`) by
//! nodes laid over them, their text the canvas's own: the same whatever the zoom draws of them.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_design_system::color::{contrast, mix, readable};
use gpui_design_system::motion::{Motion, PRESS};
use gpui_design_system::toast::Toast;
use gpui_design_system::{Icon, Palette, icon, palette, toast};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use futures::{SinkExt as _, StreamExt as _};

use crate::canvas::{self as model, Canvas, Color, Edge, End, Node, NodeKind, Problem, Rect};
use crate::canvas_animation::{self as playing, Key, Playable, Players};
use crate::canvas_board::{self, Board, Saved, Written};
use crate::canvas_caption::{self, Spot};
use crate::canvas_changes::{self, BoardChanges, OnBoard, Replayed};
use crate::canvas_duplicate::duplicating;
use crate::canvas_edges::{self as edges, Line};
use crate::canvas_files::{self, Picture, Preview};
use crate::canvas_find::Find;
use crate::canvas_grid as grid;
use crate::canvas_minimap::{self as minimap, Minimap};
use crate::canvas_ops::{Op, Report, Target};
use crate::canvas_pen::{self, Drawing, Ink, Pen};
use crate::canvas_selection::{self as selecting, Order};
use crate::canvas_sketch::{self as sketch, Style};
use crate::canvas_text::{self, Broken, EdgeLabel};
use crate::canvas_toolbar::{self as toolbar, Act, Can, Press, Tool, Tools};
use crate::config::{Config, Grid};
use crate::document::{self, Document, Links};
use crate::live::{Caret, LiveBlock, LiveEvent};
use crate::reader::{Jump, Reader};
use crate::render::{self, Ctx, Drawn, Host, Wanted};
use crate::spoken::{NODES, Said};
use crate::tree::TreeFile;
use crate::zoom_picture::{self, Budget};
use crate::zoom_place::{self, Origin, Placing};
use crate::zoom_text::words;
use crate::{formats, icons, timing, watch, wikilink};

/// The closest and the furthest the camera goes.
pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 4.;
/// A step of zoom: a key, a notch of the wheel.
pub const STEP: f32 = 1.1;
/// From this zoom up, images are drawn; below it, tinted boxes.
const FULL: f32 = 0.5;
/// The least size of a group's title being typed, on screen: what is typed is read.
const TYPED_LEAST: f32 = 6.;
/// How round a card's and a group's corners are, in the canvas's pixels: as round on screen as
/// the zoom makes them, at every detail.
pub(crate) const CARD_RADIUS: f32 = 8.;
const GROUP_RADIUS: f32 = 6.;
/// How far beyond the board, on screen, cards are still built: a pan finds them ready.
const MARGIN: f32 = 200.;
/// The room left around everything when it is framed.
const ROOM: f32 = 48.;
/// How far under a level's zoom still counts as at it: a zoom made of steps lands a hair under or
/// over a round value as it was zoomed in or out.
const HAIR: f32 = 1e-4;
/// How long after the last event of a zoom gesture the board rests: what is drawn anew for each
/// size off the main thread waits for it.
const SETTLE: Duration = Duration::from_millis(150);
/// A touchpad's scroll worth one step of zoom, in pixels.
const WHEEL_STEP: f32 = 50.;
/// The lines GPUI counts for a notch of the wheel, on Linux: a notch is a step of zoom.
const NOTCH: f32 = 3.;
/// A handle's side, on screen, at every zoom.
const HANDLE: f32 = 8.;
/// How far from a corner, on screen, a press takes its handle.
const REACH: f32 = 6.;
/// How far the pointer goes, on screen, before a press is a drag rather than a click.
const SLOP: f32 = 3.;
/// The smallest a card is resized to, in the canvas's pixels (unless it was smaller).
const MIN_SIZE: f32 = 40.;
/// A nudge off the grid (with Ctrl, or no grid), and one with Shift, in the canvas's pixels. On
/// the grid, a nudge is a step of it, and one with Shift a strong step.
const NUDGE: f32 = 1.;
const NUDGE_FAR: f32 = 10.;
/// How long a card takes to slide to where the grid puts it: the design system's shortest, so
/// that a card dragged keeps up with the pointer.
const GLIDE: Duration = PRESS;
/// The grid's ink, from the board's background toward its muted text: a step, a strong one.
const GRID_INK: f32 = 0.22;
const GRID_STRONG_INK: f32 = 0.4;
/// The contrast the outline of a card with no colour of its own reaches against the board:
/// WCAG's for the parts of an interface (non-text contrast, 1.4.11).
const OUTLINE_CONTRAST: f32 = 3.;
/// What an arrow pans with nothing selected, on screen: a line of the reader.
const PAN_LINE: f32 = 64.;
/// How long nudges rest before they are written, as the reader's autosave.
const NUDGE_REST: Duration = Duration::from_millis(800);
/// How long before a write kept from the canvas by another process is tried again.
const RETRY: Duration = Duration::from_secs(1);
/// How long the camera takes to move to cards it is asked to show, or follows.
const FLIGHT: Duration = Duration::from_millis(420);
/// How long after the user last moved the camera an outside write leaves it where they put it,
/// following on.
const FOLLOW_REST: Duration = Duration::from_secs(4);
/// How far a fresh card's light stands out of it, on screen.
const HALO: f32 = 3.;
/// The bytes the images of a canvas embedded in a page take, all together: a page draws
/// [`crate::embed::MOST_BOARDS`] of them at most, which take no more than a board's own room.
const EMBEDDED_ROOM: u64 = document::IMAGES_MOST / crate::embed::MOST_BOARDS as u64;
/// How high a canvas embedded in a page is, at zoom 1: as high as its cards are for the page's
/// width, within these.
const EMBEDDED_LOWEST: f32 = 160.;
const EMBEDDED_HIGHEST: f32 = 420.;
/// The room left around a canvas on a slide, and how many times its size it is drawn at most, which
/// a few small cards would otherwise fill the slide with: both in the slide's own pixels.
const SLIDE_ROOM: f32 = 28.;
pub const SLIDE_CLOSEST: f32 = 2.;

/// How high a canvas embedded in a page is drawn, at zoom 1, in a column `column` wide: as its
/// cards are, `all`, within [`EMBEDDED_LOWEST`] and [`EMBEDDED_HIGHEST`]; the lowest for a canvas
/// with nothing on it, or of no size.
pub fn embedded_height(all: Option<Area>, column: f32) -> f32 {
    let aspect = all
        .filter(|all| all.width > 0. && all.height.is_finite() && all.width.is_finite())
        .map_or(0., |all| all.height / all.width);
    let height = column * aspect;
    if !height.is_finite() {
        return EMBEDDED_LOWEST;
    }
    height.clamp(EMBEDDED_LOWEST, EMBEDDED_HIGHEST)
}

actions!(
    canvas,
    [
        NudgeLeft,
        NudgeRight,
        NudgeUp,
        NudgeDown,
        NudgeLeftFar,
        NudgeRightFar,
        NudgeUpFar,
        NudgeDownFar,
        FreeLeft,
        FreeRight,
        FreeUp,
        FreeDown,
        FreeLeftFar,
        FreeRightFar,
        FreeUpFar,
        FreeDownFar,
        DeleteSelection,
        /// The cards, groups and strokes selected copied beside them, the copies selected.
        DuplicateSelection,
        Undo,
        Redo,
        /// The camera follows the cards outside writes add or change, or no more.
        ToggleFollow,
        /// The cards or the edge selected drawn by hand or ruled, in turn.
        ToggleStyle,
        /// The cards or the edge selected drawn as the canvas is.
        ResetStyle,
        /// The minimap shown, or hidden.
        ToggleMinimap,
        /// The pen on, or off.
        TogglePen,
        /// The selection chosen again, from any other tool of the bar.
        LeaveTool,
    ]
);

/// The board's keys, in the reader's `Canvas` context; [`on_keys`] takes them.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(keys());
    cx.bind_keys(card_keys());
}

/// The keys around a card's text, an edge's label or an image card's caption being typed, inside
/// the reader's page.
fn card_keys() -> Vec<KeyBinding> {
    let card = Some("CanvasCard");
    vec![
        KeyBinding::new("escape", StopTyping, card),
        KeyBinding::new("ctrl-enter", StopTyping, card),
        KeyBinding::new("ctrl-s", WriteCard, card),
    ]
}

/// The board's own keys, in the reader's `Canvas` context.
pub fn keys() -> Vec<KeyBinding> {
    let at = Some("Canvas");
    vec![
        KeyBinding::new("left", NudgeLeft, at),
        KeyBinding::new("right", NudgeRight, at),
        KeyBinding::new("up", NudgeUp, at),
        KeyBinding::new("down", NudgeDown, at),
        KeyBinding::new("shift-left", NudgeLeftFar, at),
        KeyBinding::new("shift-right", NudgeRightFar, at),
        KeyBinding::new("shift-up", NudgeUpFar, at),
        KeyBinding::new("shift-down", NudgeDownFar, at),
        // Off the grid with Ctrl: Alt, which frees a drag, goes back and forward with the arrows.
        KeyBinding::new("ctrl-left", FreeLeft, at),
        KeyBinding::new("ctrl-right", FreeRight, at),
        KeyBinding::new("ctrl-up", FreeUp, at),
        KeyBinding::new("ctrl-down", FreeDown, at),
        KeyBinding::new("ctrl-shift-left", FreeLeftFar, at),
        KeyBinding::new("ctrl-shift-right", FreeRightFar, at),
        KeyBinding::new("ctrl-shift-up", FreeUpFar, at),
        KeyBinding::new("ctrl-shift-down", FreeDownFar, at),
        KeyBinding::new("delete", DeleteSelection, at),
        // In place of the reader's half a page down, which a board has no use for.
        KeyBinding::new("ctrl-d", DuplicateSelection, at),
        KeyBinding::new("ctrl-z", Undo, at),
        KeyBinding::new("ctrl-shift-z", Redo, at),
        KeyBinding::new("enter", EditCard, at),
        // In place of the workspace's `f`, which finds a file: `Ctrl-k` still does on a canvas.
        KeyBinding::new("f", ToggleFollow, at),
        KeyBinding::new("w", ToggleStyle, at),
        KeyBinding::new("shift-w", ResetStyle, at),
        // In place of the workspace's `o`, the outline, which a canvas has none of.
        KeyBinding::new("o", ToggleMinimap, at),
        KeyBinding::new("p", TogglePen, at),
        // In place of the reader's, which clears its search, while a tool other than the
        // selection is chosen.
        KeyBinding::new("escape", LeaveTool, Some("Canvas && Tool")),
    ]
}

actions!(
    canvas_card,
    [
        /// The text of the card selected alone is typed.
        EditCard,
        StopTyping,
        /// What was typed is written now.
        WriteCard,
    ]
);

/// The board's keys on `element`, the one that holds the focus (the reader's page): the board
/// itself is not on the way of the keys.
pub fn on_keys<E: InteractiveElement>(element: E, board: &Entity<CanvasView>) -> E {
    fn nudge<A: Action>(
        board: &Entity<CanvasView>,
        (dx, dy): (i32, i32),
        far: bool,
        free: bool,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        let board = board.clone();
        move |_, _, cx| board.update(cx, |board, cx| board.nudge(dx, dy, far, free, cx))
    }
    let (deleted, undone, redone) = (board.clone(), board.clone(), board.clone());
    let (alt, followed, mapped) = (board.clone(), board.clone(), board.clone());
    let (toggled, reset, duplicated) = (board.clone(), board.clone(), board.clone());
    let (pen, select) = (board.clone(), board.clone());
    let (left, right, up, down) = ((-1, 0), (1, 0), (0, -1), (0, 1));
    element
        .on_action(nudge::<NudgeLeft>(board, left, false, false))
        .on_action(nudge::<NudgeRight>(board, right, false, false))
        .on_action(nudge::<NudgeUp>(board, up, false, false))
        .on_action(nudge::<NudgeDown>(board, down, false, false))
        .on_action(nudge::<NudgeLeftFar>(board, left, true, false))
        .on_action(nudge::<NudgeRightFar>(board, right, true, false))
        .on_action(nudge::<NudgeUpFar>(board, up, true, false))
        .on_action(nudge::<NudgeDownFar>(board, down, true, false))
        .on_action(nudge::<FreeLeft>(board, left, false, true))
        .on_action(nudge::<FreeRight>(board, right, false, true))
        .on_action(nudge::<FreeUp>(board, up, false, true))
        .on_action(nudge::<FreeDown>(board, down, false, true))
        .on_action(nudge::<FreeLeftFar>(board, left, true, true))
        .on_action(nudge::<FreeRightFar>(board, right, true, true))
        .on_action(nudge::<FreeUpFar>(board, up, true, true))
        .on_action(nudge::<FreeDownFar>(board, down, true, true))
        // Alt pressed or let go while a card is held, the pointer still: it snaps, or not, at once.
        .on_modifiers_changed(move |event, _, cx| {
            alt.update(cx, |board, cx| board.hold_alt(event.modifiers.alt, cx))
        })
        .on_action(move |_: &DeleteSelection, _, cx| {
            deleted.update(cx, |board, cx| board.delete(cx))
        })
        .on_action(move |_: &DuplicateSelection, _, cx| {
            duplicated.update(cx, |board, cx| board.duplicate(cx))
        })
        .on_action(move |_: &Undo, _, cx| undone.update(cx, |board, cx| board.undo(false, cx)))
        .on_action(move |_: &Redo, _, cx| redone.update(cx, |board, cx| board.undo(true, cx)))
        .on_action(move |_: &ToggleFollow, _, cx| {
            followed.update(cx, |board, cx| board.toggle_follow(cx))
        })
        .on_action(move |_: &ToggleStyle, _, cx| {
            toggled.update(cx, |board, cx| board.style_selection(Restyle::Toggle, cx))
        })
        .on_action(move |_: &ResetStyle, _, cx| {
            reset.update(cx, |board, cx| board.style_selection(Restyle::Reset, cx))
        })
        .on_action(move |_: &ToggleMinimap, _, cx| {
            mapped.update(cx, |board, cx| board.toggle_minimap(cx))
        })
        .on_action(move |_: &TogglePen, _, cx| pen.update(cx, |board, cx| board.toggle_pen(cx)))
        .on_action(move |_: &LeaveTool, _, cx| select.update(cx, |board, cx| board.leave_tool(cx)))
        .on_action(on_edit_card(board))
}

/// A place and a size, in the canvas's pixels or on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    /// Whether the two overlap, an edge shared counting.
    pub fn meets(&self, other: &Area) -> bool {
        self.x <= other.x + other.width
            && other.x <= self.x + self.width
            && self.y <= other.y + other.height
            && other.y <= self.y + self.height
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..=self.x + self.width).contains(&x) && (self.y..=self.y + self.height).contains(&y)
    }

    /// The smallest area holding both.
    pub fn union(self, other: Area) -> Area {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Area {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }
}

/// Where the board looks: the canvas's point at its top left corner, and the zoom (a screen
/// pixel is `1 / zoom` of the canvas's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

impl Camera {
    /// Everything in `all` seen on a board `width` by `height`, in its middle, with some room
    /// around; never closer than zoom 1, which a few small cards would otherwise fill the board
    /// with.
    pub fn framing(all: Area, width: f32, height: f32) -> Self {
        let room = |side: f32| (side - 2. * ROOM).max(1.);
        let zoom = (room(width) / all.width.max(1.))
            .min(room(height) / all.height.max(1.))
            .clamp(MIN_ZOOM, 1.);
        Self::centred(all, width, height, zoom)
    }

    /// Everything in `all` seen in the place `width` by `height` a slide drawn at `scale` gives it:
    /// the room around it and the closest it is seen from follow the scale, so that a thumbnail and
    /// a full screen are the same picture.
    pub fn on_slide(all: Area, width: f32, height: f32, scale: f32) -> Self {
        let room = |side: f32| (side - 2. * SLIDE_ROOM * scale).max(1.);
        let zoom = (room(width) / all.width.max(1.))
            .min(room(height) / all.height.max(1.))
            .min(SLIDE_CLOSEST * scale)
            .max(1e-3);
        Self::centred(all, width, height, zoom)
    }

    fn centred(all: Area, width: f32, height: f32, zoom: f32) -> Self {
        let framed = Self {
            x: all.x + all.width / 2. - width / (2. * zoom),
            y: all.y + all.height / 2. - height / (2. * zoom),
            zoom,
        };
        // Cards further apart than an `f32` holds: the origin rather than nowhere.
        if framed.is_finite() {
            framed
        } else {
            Self::origin(width, height)
        }
    }

    /// Where the camera goes to show `area` on a board `width` by `height`: nowhere when it is
    /// in sight already, with some room around; else at the same zoom, centred on it, when it
    /// fits; else framing it.
    pub fn toward(self, area: Area, width: f32, height: f32) -> Self {
        let room = ROOM / self.zoom;
        let seen = self.seen(width, height, 0.);
        let with_room = Area {
            x: area.x - room,
            y: area.y - room,
            width: area.width + 2. * room,
            height: area.height + 2. * room,
        };
        let inside = seen.x <= with_room.x
            && seen.y <= with_room.y
            && with_room.x + with_room.width <= seen.x + seen.width
            && with_room.y + with_room.height <= seen.y + seen.height;
        if inside {
            return self;
        }
        if with_room.width > seen.width || with_room.height > seen.height {
            return Self::framing(area, width, height);
        }
        Self {
            x: area.x + area.width / 2. - width / (2. * self.zoom),
            y: area.y + area.height / 2. - height / (2. * self.zoom),
            ..self
        }
    }

    /// On the way from `self` (`t` 0) to `to` (`t` 1), on a board `width` by `height`: the
    /// point at its middle going straight from one's to the other's, the zoom by equal ratios.
    pub fn between(self, to: Self, t: f32, width: f32, height: f32) -> Self {
        let (ax, ay) = self.to_canvas(width / 2., height / 2.);
        let (bx, by) = to.to_canvas(width / 2., height / 2.);
        let zoom = self.zoom * (to.zoom / self.zoom).powf(t);
        let (x, y) = (ax + (bx - ax) * t, ay + (by - ay) * t);
        Self {
            x: x - width / (2. * zoom),
            y: y - height / (2. * zoom),
            zoom,
        }
    }

    /// The canvas's origin in the middle of a board `width` by `height`, at zoom 1.
    pub fn origin(width: f32, height: f32) -> Self {
        Self {
            x: -width / 2.,
            y: -height / 2.,
            zoom: 1.,
        }
    }

    fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.zoom.is_finite()
    }

    /// The point of the board over the canvas's point (`x`, `y`).
    pub fn to_screen(self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.x) * self.zoom, (y - self.y) * self.zoom)
    }

    /// The canvas's point under the point (`x`, `y`) of the board.
    pub fn to_canvas(self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x / self.zoom, self.y + y / self.zoom)
    }

    /// An area of the canvas, on the board.
    pub fn on_screen(&self, area: Area) -> Area {
        let (x, y) = self.to_screen(area.x, area.y);
        Area {
            x,
            y,
            width: area.width * self.zoom,
            height: area.height * self.zoom,
        }
    }

    /// Zoomed by `factor` around the point `at` of the board, which stays over the same point of
    /// the canvas; within the zoom's limits.
    pub fn zoomed(self, factor: f32, at: (f32, f32)) -> Self {
        self.zoomed_to(self.zoom * factor, at)
    }

    /// At `zoom` around the point `at` of the board, as `zoomed`.
    pub fn zoomed_to(self, zoom: f32, at: (f32, f32)) -> Self {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let (x, y) = self.to_canvas(at.0, at.1);
        Self {
            x: x - at.0 / zoom,
            y: y - at.1 / zoom,
            zoom,
        }
    }

    /// Moved with what the board shows: the canvas follows a drag of (`dx`, `dy`) on screen.
    pub fn panned(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x - dx / self.zoom,
            y: self.y - dy / self.zoom,
            ..self
        }
    }

    /// The part of the canvas a board `width` by `height` shows, with `margin` screen pixels
    /// around it.
    pub fn seen(&self, width: f32, height: f32, margin: f32) -> Area {
        let (x, y) = self.to_canvas(-margin, -margin);
        Area {
            x,
            y,
            width: (width + 2. * margin) / self.zoom,
            height: (height + 2. * margin) / self.zoom,
        }
    }

    /// As the state keeps it; `None` for a camera no board could have, never kept: JSON has no
    /// infinity, and the state would no more be read.
    pub fn kept(&self) -> Option<[f32; 3]> {
        self.is_finite().then_some([self.x, self.y, self.zoom])
    }

    /// As the state kept it; `None` for a camera no board could have.
    pub fn from_kept([x, y, zoom]: [f32; 3]) -> Option<Self> {
        let camera = Self { x, y, zoom };
        camera.is_finite().then(|| Self {
            zoom: zoom.clamp(MIN_ZOOM, MAX_ZOOM),
            ..camera
        })
    }
}

/// How much of each card is built: its text always whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// Its text and its images.
    Full,
    /// Its text, its images as tinted boxes.
    Light,
}

impl Detail {
    /// At `zoom`, and nothing else: were it lighter while the camera moves, a card's images would
    /// vanish at each zoom and come back after it.
    pub fn at(zoom: f32) -> Self {
        if zoom + HAIR < FULL {
            Self::Light
        } else {
            Self::Full
        }
    }
}

/// A card's colour, as the canvas gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    /// `"1"` red to `"6"` purple.
    Preset(u8),
    Rgb([u8; 3]),
}

/// What a card is, as the board draws it.
#[derive(Clone)]
pub enum CardKind {
    Text(Arc<Document>),
    Group,
    /// A file card: the file it shows, as the board's previews have it.
    File(FileCard),
    /// A link card, drawn as its address.
    Link,
    /// A type the board does not know: its name.
    Other,
}

/// What a file card points to.
#[derive(Clone, Debug, PartialEq)]
pub struct FileCard {
    /// Its `file` found from the canvas's [`model::CardRoot`]; none when the card names no file.
    pub path: Option<PathBuf>,
    /// Its heading (`#Heading`) or Obsidian's block (`#^id`).
    pub subpath: Option<String>,
}

#[derive(Clone)]
pub struct Card {
    /// The node's index in the canvas: its element's id.
    pub index: usize,
    /// The node's id, empty when it has none: what it is selected and changed by.
    pub id: String,
    pub area: Area,
    pub tint: Option<Tint>,
    /// Its own outline's style, when it chooses one.
    pub style: Option<Style>,
    pub kind: CardKind,
    /// What it is named by: a text's summary, its first block as the parser read it
    /// ([`canvas_text::summary`]); a group's label, a file's path, a link's address.
    pub title: String,
    /// A group's background image, found from the canvas's [`model::CardRoot`], drawn to cover
    /// it: with `backgroundStyle` `cover` or none; `ratio` and `repeat` are not drawn yet.
    pub background: Option<PathBuf>,
    /// The line a file card's caption draws under its image ([`canvas_caption::shown`]).
    pub caption: Option<String>,
}

impl Card {
    /// The file it shows: a file card's, or a group's background.
    fn shows(&self) -> Option<&PathBuf> {
        match &self.kind {
            CardKind::File(file) => file.path.as_ref(),
            _ => self.background.as_ref(),
        }
    }

    /// A file card's file as the canvas writes it, without its heading.
    fn written(&self) -> &str {
        let subpath = match &self.kind {
            CardKind::File(file) => file.subpath.as_deref(),
            _ => None,
        };
        let title = self.title.as_str();
        title
            .strip_suffix(subpath.unwrap_or_default())
            .unwrap_or(title)
    }

    /// What a file card says of its file when it is not there: named as the canvas writes it, never
    /// by its full path, since a board is shown to others.
    pub(crate) fn not_there(&self) -> String {
        format!("{} is not there.", self.written())
    }
}

/// A canvas file, read off the main thread and ready to draw.
#[derive(Clone)]
pub struct CanvasFile {
    /// The canvas as the file holds it: what its edits start from.
    pub canvas: Arc<Canvas>,
    /// The cards with a place and a size, groups first, each kind in the canvas's order: a group
    /// lies below what it holds.
    pub cards: Vec<Card>,
    /// What all the cards and edges cover.
    pub all: Option<Area>,
    /// The edges between two cards that have a place and a size, in the canvas's order.
    pub edges: Vec<EdgeLine>,
    /// What its file cards' paths start from: the vault's root, else the canvas's folder; none
    /// without a folder.
    pub root: Option<model::CardRoot>,
    /// What the files its cards show may not lead out of; none without a folder.
    pub bounds: Option<wikilink::Bounds>,
    /// The files its file cards and its groups' backgrounds show, and why each is refused, when
    /// it is: its real place is out of `bounds`.
    pub refusals: HashMap<PathBuf, Option<String>>,
    /// The pen's strokes, in the order they were drawn, their outlines worked out.
    pub strokes: Vec<Ink>,
}

/// An edge between two cards, as the board draws it.
#[derive(Clone, PartialEq)]
pub struct EdgeLine {
    /// The edge's index in the canvas.
    pub index: usize,
    /// Its id, empty when it has none: what its change is found by.
    pub id: String,
    pub line: Line,
    pub tint: Option<Tint>,
    pub label: Option<String>,
    /// Where the cards it joins are, which would hide its label; none for a group, drawn below
    /// the labels.
    pub cards: [Option<edges::Rect>; 2],
    /// Its own line's style, when it chooses one.
    pub style: Option<Style>,
}

impl CanvasFile {
    /// Reads the text of a `.canvas` file, each text card's Markdown parsed, its formulas drawn in
    /// `ink` and its links checked from `folder`, the canvas's own, from which its file cards'
    /// root is looked for on disk. `None` when it is not JSON:
    /// it is shown as code then. A canvas otherwise wrong (a duplicate id, an edge to nowhere)
    /// is shown as far as it could be read. Slow on a large canvas: call it off the main thread.
    #[cfg(test)]
    pub fn read(text: &str, ink: &str, folder: Option<&Path>) -> Option<Self> {
        Self::read_beside(text, ink, folder, None)
    }

    /// As a canvas is read beside the folder `shown`: outside a vault, what its cards show may
    /// not lead out of it, as what a page embeds may not.
    pub fn read_beside(
        text: &str,
        ink: &str,
        folder: Option<&Path>,
        shown: Option<&Path>,
    ) -> Option<Self> {
        let canvas = Canvas::read(text);
        if canvas
            .problems()
            .iter()
            .any(|problem| matches!(problem, Problem::Json(_)))
        {
            return None;
        }
        let mut root = folder.map(model::CardRoot::new);
        // Looked for on disk here, off the main thread: the board then knows where each is.
        if let Some(root) = &mut root {
            for node in canvas.nodes() {
                for file in [node.file(), node.background()].into_iter().flatten() {
                    root.find(file);
                }
            }
        }
        let mut cards: Vec<Card> = canvas
            .nodes()
            .iter()
            .enumerate()
            .filter_map(|(index, node)| {
                card(index, node, root.as_ref(), |text| {
                    document::parse_card(text, ink, folder, shown)
                })
            })
            .collect();
        // Stable: each kind keeps the canvas's order.
        cards.sort_by_key(|card| !matches!(card.kind, CardKind::Group));
        let bounds = folder.map(|folder| wikilink::Bounds::new(folder, shown));
        let mut refusals = HashMap::new();
        if let Some(bounds) = &bounds {
            for path in cards.iter().filter_map(Card::shows) {
                refusals
                    .entry(path.clone())
                    .or_insert_with(|| bounds.refuses(path));
            }
        }
        let edges = lines(&canvas, &node_rects(&canvas));
        let strokes = canvas_pen::inks(&canvas, &[]);
        // The curves too: one may bulge out of its cards.
        let all = cards
            .iter()
            .map(|card| card.area)
            .chain(edges.iter().map(|edge| area(edge.line.extent())))
            .chain(strokes.iter().map(Ink::area))
            .reduce(Area::union);
        Some(Self {
            canvas: Arc::new(canvas),
            cards,
            all,
            edges,
            root,
            bounds,
            refusals,
            strokes,
        })
    }

    /// The folder shown beside the reader, when it holds the canvas.
    pub fn shown(&self) -> Option<&Path> {
        self.bounds.as_ref()?.shown()
    }

    /// The edges of `canvas`, the canvas being edited, laid on the cards where they are now:
    /// moved, resized or held by the pointer; those to a card no longer there left out.
    pub fn laid_edges(&self, canvas: &Canvas) -> Vec<EdgeLine> {
        let rects: HashMap<&str, edges::Rect> = self
            .cards
            .iter()
            .filter(|card| !card.id.is_empty())
            .map(|card| {
                let a = card.area;
                let rect = edges::Rect {
                    x: a.x,
                    y: a.y,
                    width: a.width,
                    height: a.height,
                };
                (card.id.as_str(), rect)
            })
            .collect();
        lines(canvas, &rects)
    }

    /// The edge nearest the canvas's point (`x`, `y`), no further than `reach`: its place in
    /// `edges`.
    pub fn edge_at(&self, x: f32, y: f32, reach: f32) -> Option<usize> {
        let at = edges::Point::new(x, y);
        self.edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                let b = edge.line.bounds;
                (b.x - reach..=b.x + b.width + reach).contains(&x)
                    && (b.y - reach..=b.y + b.height + reach).contains(&y)
            })
            .map(|(i, edge)| (i, edge.line.distance(at)))
            .filter(|(_, distance)| *distance <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// What the text cards show that is drawn off the main thread.
    fn wanted(&self) -> Wanted {
        let mut wanted = Wanted::default();
        for card in &self.cards {
            if let CardKind::Text(doc) = &card.kind {
                document::diagrams(&doc.blocks, &mut wanted.diagrams);
                document::code_blocks(&doc.blocks, &mut wanted.code);
            }
        }
        wanted
    }
}

/// An edge's rectangle as an area of the canvas.
fn area(rect: edges::Rect) -> Area {
    Area {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

/// The place and size of each node of `canvas` that has them, by id.
fn node_rects(canvas: &Canvas) -> HashMap<&str, edges::Rect> {
    canvas
        .nodes()
        .iter()
        .filter_map(|node| {
            let a = board_area(node.rect()?)?;
            let rect = edges::Rect {
                x: a.x,
                y: a.y,
                width: a.width,
                height: a.height,
            };
            Some((node.id()?, rect))
        })
        .collect()
}

/// The edges of `canvas` between two nodes of `rects`, the place and size of each by id, their
/// geometry worked out once: those sharing a side of a card fan out from it together.
fn lines(canvas: &Canvas, rects: &HashMap<&str, edges::Rect>) -> Vec<EdgeLine> {
    let anchor = |card, side, end| {
        Some(edges::Anchor {
            card,
            rect: *rects.get(card)?,
            side: edges::Side::of(side),
            arrow: end == End::Arrow,
        })
    };
    let tied: Vec<_> = canvas
        .edges()
        .iter()
        .enumerate()
        .filter_map(|(index, edge)| {
            let from = anchor(edge.source_node()?, edge.source_side(), edge.source_end())?;
            let to = anchor(edge.target_node()?, edge.target_side(), edge.target_end())?;
            Some((index, edge, (from, to)))
        })
        .collect();
    let ends: Vec<_> = tied.iter().map(|(_, _, ends)| *ends).collect();
    let groups: HashSet<&str> = canvas
        .nodes()
        .iter()
        .filter(|node| node.kind() == Some(NodeKind::Group))
        .filter_map(Node::id)
        .collect();
    tied.into_iter()
        .zip(edges::fan(&ends))
        .map(|((index, edge, (from, to)), line)| {
            let cards = [from, to].map(|end| (!groups.contains(end.card)).then_some(end.rect));
            let tint = match edge.color() {
                Some(Color::Preset(n)) => Some(Tint::Preset(n)),
                Some(Color::Rgb(rgb)) => Some(Tint::Rgb(rgb)),
                Some(Color::Other(_)) | None => None,
            };
            let label = edge
                .label()
                .filter(|label| !label.trim().is_empty())
                .map(str::to_string);
            EdgeLine {
                index,
                id: edge.id().unwrap_or_default().to_string(),
                line,
                tint,
                label,
                cards,
                style: Style::of(edge.style()),
            }
        })
        .collect()
}

/// The card of the node at `index` of the canvas, a text's Markdown read by `parse`, a file's
/// path where `root`, the canvas's, found it, nothing looked for on disk; `None` for a node
/// without a place and a size.
fn card(
    index: usize,
    node: &Node,
    root: Option<&model::CardRoot>,
    parse: impl FnOnce(&str) -> Document,
) -> Option<Card> {
    let area = board_area(node.rect()?)?;
    let named = |name: Option<&str>| name.unwrap_or_default().to_string();
    let (kind, title) = match node.kind() {
        Some(NodeKind::Text) => {
            let doc = parse(node.text().unwrap_or_default());
            let summary = canvas_text::summary(&doc);
            (CardKind::Text(Arc::new(doc)), summary)
        }
        Some(NodeKind::Group) => (CardKind::Group, named(node.label())),
        Some(NodeKind::File) => {
            let file = node.file().filter(|file| !file.trim().is_empty());
            let subpath = node.subpath().filter(|s| !s.trim().is_empty());
            let path = file.map(|file| found(root, file));
            // The path as the canvas writes it: two files of one name stay apart.
            let title = format!(
                "{}{}",
                file.unwrap_or_default(),
                subpath.unwrap_or_default()
            );
            let file = FileCard {
                path,
                subpath: subpath.map(str::to_string),
            };
            (CardKind::File(file), title)
        }
        Some(NodeKind::Link) => (CardKind::Link, named(node.url())),
        Some(NodeKind::Other(kind)) => (CardKind::Other, kind.to_string()),
        None => (CardKind::Other, String::new()),
    };
    let background = match (&kind, node.background(), node.background_style()) {
        (CardKind::Group, Some(image), None | Some("cover")) if !image.trim().is_empty() => {
            Some(found(root, image))
        }
        _ => None,
    };
    let caption = match &kind {
        CardKind::File(_) if canvas_caption::takes(node) => {
            node.caption().and_then(canvas_caption::shown)
        }
        _ => None,
    };
    Some(Card {
        index,
        id: node.id().unwrap_or_default().to_string(),
        area,
        tint: tint_of(node),
        style: Style::of(node.style()),
        kind,
        title,
        background,
        caption,
    })
}

/// The colour of a card's own.
fn tint_of(node: &Node) -> Option<Tint> {
    match node.color() {
        Some(Color::Preset(n)) => Some(Tint::Preset(n)),
        Some(Color::Rgb(rgb)) => Some(Tint::Rgb(rgb)),
        Some(Color::Other(_)) | None => None,
    }
}

/// What the board draws of a card besides its place and what it holds.
#[derive(Debug, PartialEq)]
struct Dress {
    tint: Option<Tint>,
    style: Option<Style>,
    /// A group's; no other card's title is told here.
    title: Option<String>,
}

/// The cards of `cards` whose colour, outline style or, a group's, title are no longer the ones
/// `canvas` has, by their place in `cards`, with what it has: a change made on the board shows
/// before the file is read again.
fn redressed(cards: &[Card], canvas: &Canvas) -> Vec<(usize, Dress)> {
    let mut nodes: HashMap<&str, &Node> = HashMap::new();
    for node in canvas.nodes() {
        if let Some(id) = node.id() {
            nodes.entry(id).or_insert(node);
        }
    }
    cards
        .iter()
        .enumerate()
        .filter(|(_, card)| !card.id.is_empty())
        .filter_map(|(index, card)| {
            let node = nodes.get(card.id.as_str())?;
            let (tint, style) = (tint_of(node), Style::of(node.style()));
            let title = matches!(card.kind, CardKind::Group)
                .then(|| node.label().unwrap_or_default())
                .filter(|title| *title != card.title);
            let same = tint == card.tint && style == card.style && title.is_none();
            let dress = Dress {
                tint,
                style,
                title: title.map(str::to_owned),
            };
            (!same).then_some((index, dress))
        })
        .collect()
}

/// The file a card names `file`, where `root` found it ([`model::CardRoot::known`]); from the
/// current folder without one.
fn found(root: Option<&model::CardRoot>, file: &str) -> PathBuf {
    match root {
        Some(root) => root.known(file),
        None => model::resolve(Path::new(""), file),
    }
}

/// A node's place and size as the board draws them: `None` when one of them, or its far side,
/// is past what an `f32` holds (`"x": 1e39`), the node left off the board as one without a
/// place; the camera would follow it to infinity.
pub(crate) fn board_area(rect: Rect) -> Option<Area> {
    let area = Area {
        x: rect.x as f32,
        y: rect.y as f32,
        width: rect.width as f32,
        height: rect.height as f32,
    };
    let (right, bottom) = (area.x + area.width, area.y + area.height);
    [area.x, area.y, area.width, area.height, right, bottom]
        .iter()
        .all(|v| v.is_finite())
        .then_some(area)
}

/// A card's colour in this theme. The theme has a red, a yellow and a green; orange, cyan and
/// purple, which it has not, are fixed hues (28°, 185°, 270°) at its yellow's saturation and
/// lightness, so that they sit in its shade, dark or light.
pub fn tint(p: &Palette, tint: Tint) -> Hsla {
    let fixed = |degrees: f32| hsla(degrees / 360., p.wait.s, p.wait.l, 1.);
    match tint {
        Tint::Preset(1) => p.fail,
        Tint::Preset(2) => fixed(28.),
        Tint::Preset(3) => p.wait,
        Tint::Preset(4) => p.ok,
        Tint::Preset(5) => fixed(185.),
        Tint::Preset(_) => fixed(270.),
        Tint::Rgb([r, g, b]) => Rgba {
            r: f32::from(r) / 255.,
            g: f32::from(g) / 255.,
            b: f32::from(b) / 255.,
            a: 1.,
        }
        .into(),
    }
}

/// The board of the canvas the reader shows.
pub struct CanvasView {
    file: Arc<CanvasFile>,
    reader: WeakEntity<Reader>,
    /// Unknown until the board is first laid out, unless the state kept one: everything is
    /// framed then.
    camera: Option<Camera>,
    /// Where the board was last laid out, in the window.
    bounds: Option<Bounds<Pixels>>,
    /// The diagrams and code's colours the text cards show.
    drawn: Drawn,
    /// The link under the last click, followed if Ctrl was held.
    clicked_link: Option<String>,
    /// Space is held: a drag anywhere pans.
    space: bool,
    /// Where the pointer was at the last step of a pan.
    panning: Option<Point<Pixels>>,
    /// A zoom gesture goes on, until it settles: an SVG drawn already is shown scaled meanwhile.
    gesturing: bool,
    settle: Option<Task<()>>,
    /// What is being edited, and its writes.
    edits: Edits,
    /// The edge under the pointer, by its place in the file's `edges`.
    hovered: Option<usize>,
    /// The card under the pointer, by id: the one whose sides have handles to draw an edge from.
    hovered_card: Option<String>,
    /// The edges' shapes, by their index in the canvas, kept while the file and the zoom stay.
    paths: Rc<RefCell<HashMap<usize, Built>>>,
    /// How what chooses no style of its own is outlined, as the configuration had it at the last
    /// frame.
    style: Style,
    /// The grid it drew at the last frame, for the tests.
    #[cfg(test)]
    grid: Grid,
    /// How much of each card it drew at the last frame, for the tests.
    #[cfg(test)]
    detail: Option<Detail>,
    /// The outline of a card with no colour of its own ([`card_line`]), worked out once a frame
    /// rather than for each card.
    line: Hsla,
    /// The shapes of what is drawn by hand, kept while what they are made from stays.
    sketches: Sketches,
    /// Where the texts of the cards' bodies are at zoom 1, kept through a gesture.
    stands: Stands,
    /// Where each label was last drawn, in the window.
    labels: Labels,
    /// Where the caption or the group's title typed in was last drawn, in the window.
    caption_drawn: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where each caption's text, or the field of the one typed, was last drawn, in the window,
    /// by its card's id, in the order painted: what a press or a hover finds of them.
    captions_drawn: Captions,
    /// What changed since the canvas was last read, and the cards rising into place.
    changes: OnBoard,
    /// The files the file cards show.
    files: Files,
    /// Alt is held: what the pointer holds goes where it has it, off the grid.
    free: bool,
    /// Where the pointer last was while it held something, in the window.
    pointer: Option<Point<Pixels>>,
    /// The cards sliding to where the grid puts them, by id.
    glides: HashMap<String, Glide>,
    /// The camera moves to the cards outside writes add or change (`f`); off at first.
    follow: bool,
    /// When the user last moved the camera: following waits a while after it.
    touched: Option<Instant>,
    /// The camera on its way to cards it was asked to show, or follows.
    flight: Option<Flight>,
    /// Cards asked to be shown before the board was laid out, or read: framed once they are.
    showing: Option<Vec<String>>,
    /// The comparisons of the file read again for its fresh cards, asked for off the main thread;
    /// the last of them when the changes were last read: those asked for before light nothing.
    fresh_asked: u64,
    fresh_forgotten: u64,
    /// The newest comparison that found cards and was put in place: an older one's result,
    /// arriving after it, does not move the camera.
    fresh_followed: u64,
    /// The minimap: shown or not, held by the pointer.
    minimap: Minimap,
    /// The cards the reader's search finds, while it is on.
    find: Find,
    /// The pen (`p`): on or off, its colour, its strokes' paths.
    pen: Pen,
    /// Drawn in a page that embeds the canvas ([`CanvasView::embedded`]): read only, framed whole.
    embedded: bool,
    /// How the slide it is embedded in is drawn, when it is one.
    slide: Option<OnSlide>,
    /// The tool of the bar chosen: the pen is on while it is the pen.
    tools: Tools,
    /// The animated images the cards in sight play, a view each.
    players: Players,
}

/// How the slide a canvas is embedded in is drawn: a deck has colours of its own, and is drawn at
/// any size.
#[derive(Clone, Copy)]
pub struct OnSlide {
    pub palette: Palette,
    /// A slide's pixel, in the window's.
    pub scale: f32,
    /// Whether assistive technology is told of it: not where the slide is shown a second time.
    pub told: bool,
}

/// The camera moving from where it was to where it goes.
struct Flight {
    from: Camera,
    to: Camera,
    /// How far it went, 0 to 1.
    gone: Motion,
}

impl Flight {
    fn at(&self, now: Instant, width: f32, height: f32) -> Camera {
        if !self.gone.is_running(now) {
            return self.to;
        }
        self.from
            .between(self.to, self.gone.value(now), width, height)
    }
}

/// A card sliding from where it was drawn to where the grid puts it.
struct Glide {
    from: Area,
    to: Area,
    /// How far it went, 0 to 1.
    gone: Motion,
}

impl Glide {
    fn at(&self, now: Instant) -> Area {
        // From a place met mid-glide, `from + (to - from) * 1.0` may miss `to` by a hair, and a
        // card left off the grid by it would swallow the next arrow's step.
        if !self.gone.is_running(now) {
            return self.to;
        }
        let t = self.gone.value(now);
        let between = |from: f32, to: f32| from + (to - from) * t;
        Area {
            x: between(self.from.x, self.to.x),
            y: between(self.from.y, self.to.y),
            width: between(self.from.width, self.to.width),
            height: between(self.from.height, self.to.height),
        }
    }
}

/// The files the file cards show, by path, and the watch on their folders.
#[derive(Default)]
struct Files {
    previews: HashMap<PathBuf, Shown>,
    /// Why each file refused is, out of what holds the canvas: neither read nor watched.
    refused: HashMap<PathBuf, String>,
    /// The SVGs shown, drawn off the main thread at the size they are seen at once the board
    /// rests, by path.
    sharp: HashMap<PathBuf, Sharp>,
    /// Drawings replaced: let go of by the window at its next frame, their textures with them.
    retired: Vec<Arc<RenderImage>>,
    /// The images handed to GPUI for the pngs and jpegs of the cards and the groups'
    /// backgrounds, by path: their bytes, which it keeps decoded. Let go of when their file is
    /// read again or no card shows it any more.
    loaded: HashMap<PathBuf, Arc<Image>>,
    /// Images let go of, whose decodings and textures GPUI drops at the next frame, where the
    /// window is known ([`Files::let_go`]).
    forgotten: Vec<Arc<Image>>,
    /// Lets go of the SVGs' drawings when the board is let go.
    release: Option<Subscription>,
    /// The reads asked for: a read's result is put in place only when no read of its file was
    /// asked for after it.
    asked: u64,
    /// The folders of the files, each watched alone: the events, and the worker that adds and
    /// removes the watches off the main thread. Made with the first file card.
    watch: Option<(watch::Folders, Task<()>, Task<()>)>,
}

/// An SVG drawn at a size of its own.
#[derive(Default)]
struct Sharp {
    /// Its width in device pixels, and its drawing.
    drawn: Option<(u32, Arc<RenderImage>)>,
    /// The width of the drawing under way, if one is.
    asked: Option<u32>,
    /// The width at which the last drawing could not be made: not asked again at it until the
    /// file changes, or comes back into sight (the entry is made again then).
    failed: Option<u32>,
}

impl Sharp {
    /// Whether the SVG is drawn again for a width of `width` device pixels: not while a drawing
    /// near it is under way or done, nor at the width a drawing failed at. One that is too small,
    /// or more than twice too large, is drawn again.
    fn wants(&self, width: u32) -> bool {
        let near = |had: u32| width <= had && width.saturating_mul(2) >= had;
        if self.failed == Some(width) {
            return false;
        }
        match (self.asked, &self.drawn) {
            (Some(asked), _) => !near(asked),
            (None, Some((had, _))) => !near(*had),
            (None, None) => true,
        }
    }
}

/// A file as its cards show it.
struct Shown {
    /// None until it is first read.
    preview: Option<Preview>,
    /// The last read asked for it.
    asked: u64,
}

impl Files {
    /// What the file card `file` shows of its file, once read.
    fn preview(&self, file: &FileCard) -> Option<&Preview> {
        let shown = self.previews.get(file.path.as_ref()?)?;
        shown.preview.as_ref()
    }

    /// The image the file card `file` draws, as its file was read and checked.
    fn card_image(&self, file: &FileCard) -> Option<(Picture, &Arc<Image>)> {
        drawn(self.preview(file))
    }

    /// The frames the image card `file` plays, when its image is an animation.
    fn card_frames(&self, file: &FileCard) -> Option<&Arc<RenderImage>> {
        played(self.preview(file))
    }

    /// A group's background image, when it can be drawn: only an image read and checked as one,
    /// as a file card's, never the path as the canvas has it (`/dev/zero`).
    fn background(&self, card: &Card) -> Option<&Arc<Image>> {
        let shown = self.previews.get(card.background.as_deref()?)?;
        drawn(shown.preview.as_ref()).map(|(_, image)| image)
    }

    /// Why a group's background image is not drawn, when it is not: refused, not there, or read
    /// and found to be no image that can be drawn.
    fn background_refused(&self, card: &Card) -> Option<&str> {
        let path = card.background.as_deref()?;
        if let Some(why) = self.refused.get(path) {
            return Some(why);
        }
        match self.previews.get(path)?.preview.as_ref()? {
            Preview::Missing => Some("It is not there."),
            Preview::Folder => Some("It is a folder, not a file."),
            Preview::Unread(why) => Some(why),
            _ => None,
        }
    }

    /// What the canvas read again says of the files its cards show: those refused, and those no
    /// longer, to be read then.
    fn judge(&mut self, refusals: &HashMap<PathBuf, Option<String>>) {
        for (path, why) in refusals {
            match why {
                Some(why) => {
                    self.refused.insert(path.clone(), why.clone());
                }
                None if self.refused.remove(path).is_some() => {
                    self.previews.remove(path);
                }
                None => {}
            }
        }
    }

    /// Shows the file at `path` as refused, without reading it; what was read of it before, or is
    /// being read, is let go of.
    fn refuse(&mut self, path: &Path) {
        let Some(why) = self.refused.get(path) else {
            return;
        };
        let shown = Shown {
            preview: Some(Preview::Refused(why.clone())),
            // No read has this number: one under way is not put in place.
            asked: 0,
        };
        self.previews.insert(path.to_path_buf(), shown);
        self.forget(path);
    }

    /// The folders watched for the files `cards` show: none for a file refused.
    fn folders(&self, cards: &[Card]) -> HashSet<PathBuf> {
        cards
            .iter()
            .filter_map(Card::shows)
            .filter(|path| !self.refused.contains_key(*path))
            .filter_map(|path| path.parent())
            .filter(|folder| !folder.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .collect()
    }

    /// Marks `paths` as asked for by a new read, whose number it returns: what a read asked for
    /// before brings is then not put in place.
    fn ask(&mut self, paths: &[PathBuf]) -> u64 {
        self.asked += 1;
        let asked = self.asked;
        for path in paths {
            self.previews
                .entry(path.clone())
                .or_insert(Shown {
                    preview: None,
                    asked,
                })
                .asked = asked;
        }
        asked
    }

    /// Files read for the reads `asked`, each put in place unless it was asked for again since;
    /// what GPUI had of it before is let go of, unless its bytes are the same. An image that
    /// would take the images held past `most` bytes ([`document::IMAGES_MOST`]) is refused, as a
    /// page's is: each is held whole for as long as a card shows it. Whether any was put.
    fn put(&mut self, asked: u64, read: Vec<(PathBuf, Preview)>, most: u64) -> bool {
        let mut put = false;
        for (path, mut preview) in read {
            let Some(shown) = self
                .previews
                .get(&path)
                .filter(|shown| shown.asked == asked)
            else {
                continue;
            };
            let old = drawn(shown.preview.as_ref()).map(|(_, image)| image.id());
            if let Preview::Image(..) = &preview
                && let Some(why) = self.past_room(&path, room_taken(Some(&preview)), 0, most)
            {
                preview = Preview::Unread(why);
            }
            let new = drawn(Some(&preview)).map(|(_, image)| image.id());
            match &preview {
                Preview::Refused(why) => self.refused.insert(path.clone(), why.clone()),
                _ => self.refused.remove(&path),
            };
            if let Some(shown) = self.previews.get_mut(&path) {
                shown.preview = Some(preview);
            }
            put = true;
            // The same bytes are the same image to GPUI, decoded or drawn already.
            if old.is_none() || old != new {
                self.forget(&path);
            }
        }
        put
    }

    /// Why an image read at `path`, taking `taken` bytes ([`room_taken`]), is not held, when the
    /// images held, `more` bytes besides, would take with it more than `most` bytes, as they were
    /// read from their files, an animation's frames as they were decoded.
    fn past_room(&self, path: &Path, taken: u64, more: u64, most: u64) -> Option<String> {
        let all = self.held(path) + more + taken;
        (all > most).then(|| {
            format!(
                "It is not drawn: the images of this canvas take more than {} MiB.",
                most / (1024 * 1024)
            )
        })
    }

    /// Why an image taking `taken` bytes ([`room_taken`]), dropped onto the board for a card of
    /// the file at `path`, is not held, when it is not: `counted` are the files of the images of
    /// the same drop let in before it, `more` what they take besides the images the board holds.
    /// An image the board shows already, or dropped twice, takes its room once.
    fn let_in(
        &self,
        path: &Path,
        taken: u64,
        counted: &mut HashSet<PathBuf>,
        more: &mut u64,
        most: u64,
    ) -> Option<String> {
        if counted.contains(path) {
            return None;
        }
        let why = self.past_room(path, taken, *more, most);
        if why.is_none() {
            let shown = self
                .previews
                .get(path)
                .and_then(|shown| drawn(shown.preview.as_ref()))
                .is_some();
            // Shown, its room is counted among the images held.
            if !shown {
                *more += taken;
            }
            counted.insert(path.to_path_buf());
        }
        why
    }

    /// The bytes of the images read and held for their cards, but the one at `path`'s: an
    /// animation's frames as they were decoded.
    fn held(&self, path: &Path) -> u64 {
        self.previews
            .iter()
            .filter(|(at, _)| at.as_path() != path)
            .map(|(_, shown)| room_taken(shown.preview.as_ref()))
            .sum()
    }

    /// The files read that the watch on their folders says changed (`paths`): to be read and
    /// checked again, what they show drawn until then.
    fn touched(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        self.previews
            .keys()
            .filter(|path| paths.contains(*path))
            .cloned()
            .collect()
    }

    /// `image`, the bytes of the file at `path`, handed to GPUI: kept to be let go of later. One
    /// of other bytes it replaces is let go of now.
    fn load(&mut self, path: PathBuf, image: &Arc<Image>) {
        if let Some(old) = self.loaded.insert(path, image.clone())
            && old.id() != image.id()
        {
            self.forgotten.push(old);
        }
    }

    /// Lets go of what GPUI has of the image at `path`: the bytes it decoded, and an SVG's
    /// drawing, at the next frame.
    fn forget(&mut self, path: &Path) {
        if let Some(image) = self.loaded.remove(path) {
            self.forgotten.push(image);
        }
        if let Some((_, image)) = self.sharp.remove(path).and_then(|sharp| sharp.drawn) {
            self.retired.push(image);
        }
    }

    /// The images let go of that no other file still hands GPUI: two files of the same bytes
    /// are one image to it, which the one still shown keeps. An image a Markdown card or the
    /// reader draws from the same bytes is not known here: GPUI decodes it again as it paints
    /// it.
    fn letting_go(&mut self) -> Vec<Arc<Image>> {
        let kept: HashSet<u64> = self.loaded.values().map(|image| image.id()).collect();
        let mut gone = HashSet::new();
        self.forgotten
            .drain(..)
            .filter(|image| !kept.contains(&image.id()) && gone.insert(image.id()))
            .collect()
    }

    /// Has `window` let go of what was let go of: the images' decodings, and their textures.
    fn let_go(&mut self, window: &mut Window, cx: &mut App) {
        for image in self.letting_go() {
            // GPUI drops a texture only when given the decoding it was made from.
            if let Some(decoded) = image.clone().get_render_image(window, cx) {
                window.drop_image(decoded).ok();
            }
            image.remove_asset(cx);
        }
        for image in self.retired.drain(..) {
            window.drop_image(image).ok();
        }
    }
}

/// The selection, what the pointer holds, and the canvas as it is edited.
struct Edits {
    /// The canvas's file.
    path: PathBuf,
    /// The cards selected, by id, in the order they were, and the pen's strokes: they share
    /// their ids.
    selected: Vec<String>,
    /// The edge selected, by id: never with cards.
    edge: Option<String>,
    /// Cards, or a handle, held by the pointer until it is let go.
    held: Option<Held>,
    /// What a press does if it is let go before the pointer goes past [`SLOP`].
    click: Option<Click>,
    /// The canvas being edited, made at the first edit.
    board: Option<Board>,
    /// A write runs off the window's thread; `again` asks for another once it is done.
    writing: bool,
    again: bool,
    /// The file was not a valid canvas at the last write: tried again once it is read again.
    stalled: bool,
    /// The last write failed, said once: tried again after [`RETRY`].
    failed: bool,
    /// A write to come: nudges resting, a lock waited for.
    later: Option<Task<()>>,
    /// The text card being typed in.
    typing: Option<Typing>,
}

/// What is typed in a field, where it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Typed {
    /// A text card's Markdown, whole.
    Text,
    /// An edge's label.
    Label,
    /// An image card's caption.
    Caption,
    /// A group's title.
    Title,
}

/// A text card whose Markdown is typed whole, an edge's label, an image card's caption or a
/// group's title.
struct Typing {
    /// The card's id, or the edge's when its label is typed.
    id: String,
    what: Typed,
    field: Entity<LiveBlock>,
    /// How many actions undo held before: those done since are one once it ends.
    mark: usize,
    /// The text the field last had, from the canvas or from the keys: what the next keys
    /// change.
    shown: String,
    /// What had the keys before, given them back when it ends.
    before: Option<FocusHandle>,
    window: AnyWindowHandle,
    _events: Subscription,
}

/// What the pointer holds.
enum Held {
    /// Cards, from where they were when pressed, moved by `by` in the canvas's pixels; `anchor`
    /// the top left corner of the card pressed, which the grid takes. The pen's strokes held
    /// with them, from their places.
    Moving {
        from: Point<Pixels>,
        start: Vec<(String, Area)>,
        strokes: Vec<(String, (f64, f64))>,
        anchor: (f32, f32),
        by: (f32, f32),
        going: bool,
    },
    /// A stroke being drawn with the pen.
    Drawing(Drawing),
    /// A card by a corner, its area `now`.
    Resizing {
        from: Point<Pixels>,
        id: String,
        start: Area,
        corner: Corner,
        now: Area,
        going: bool,
    },
    /// An edge being drawn from the side `side` of the card `id`, its end at `at` in the window.
    Linking {
        from: Point<Pixels>,
        id: String,
        side: edges::Side,
        at: Point<Pixels>,
        going: bool,
    },
    /// A group being framed with its tool, from `from` to `at` in the window.
    Framing {
        from: Point<Pixels>,
        at: Point<Pixels>,
        going: bool,
    },
}

struct Click {
    at: Point<Pixels>,
    pick: Pick,
}

/// What a click does to the selection.
enum Pick {
    Only(String),
    Toggle(String),
    Clear,
}

impl CanvasView {
    pub fn new(
        file: Arc<CanvasFile>,
        camera: Option<Camera>,
        path: PathBuf,
        reader: WeakEntity<Reader>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::bare(file.clone(), camera, path, reader, cx);
        view.set_file(file, cx);
        view
    }

    /// The board, nothing its cards show asked for yet.
    fn bare(
        file: Arc<CanvasFile>,
        camera: Option<Camera>,
        path: PathBuf,
        reader: WeakEntity<Reader>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            file,
            reader,
            camera,
            bounds: None,
            drawn: Drawn::default(),
            clicked_link: None,
            space: false,
            panning: None,
            gesturing: false,
            settle: None,
            edits: Edits {
                path,
                selected: Vec::new(),
                edge: None,
                held: None,
                click: None,
                board: None,
                writing: false,
                again: false,
                stalled: false,
                failed: false,
                later: None,
                typing: None,
            },
            hovered: None,
            hovered_card: None,
            paths: Rc::default(),
            style: Style::Clean,
            #[cfg(test)]
            grid: Grid::None,
            #[cfg(test)]
            detail: None,
            line: card_line(&palette(cx)),
            sketches: Rc::default(),
            stands: Stands::default(),
            labels: Rc::default(),
            caption_drawn: Rc::default(),
            captions_drawn: Rc::default(),
            changes: OnBoard::new(cx.background_executor().now()),
            files: Files::default(),
            free: false,
            pointer: None,
            glides: HashMap::new(),
            follow: false,
            touched: None,
            flight: None,
            showing: None,
            fresh_asked: 0,
            fresh_forgotten: 0,
            fresh_followed: 0,
            minimap: Minimap::default(),
            find: Find::default(),
            pen: Pen::default(),
            embedded: false,
            slide: None,
            tools: Tools::default(),
            players: Players::default(),
        }
    }

    /// The canvas at `path` as a page that embeds it draws it: read only, its cards, edges,
    /// groups and strokes drawn as the board draws them, the whole canvas framed in the board's
    /// bounds and framed again as they or the file change. Nothing moves the camera, nothing
    /// edits it: what holds it opens the canvas on a click.
    pub fn embedded(
        file: Arc<CanvasFile>,
        path: PathBuf,
        reader: WeakEntity<Reader>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::new(file, None, path, reader, cx);
        view.embedded = true;
        view
    }

    /// The canvas at `path` embedded in a slide drawn as `slide` says, in a place of `size` when it
    /// is known already: framed at once then, rather than from its second frame on.
    pub fn on_slide(
        file: Arc<CanvasFile>,
        path: PathBuf,
        slide: OnSlide,
        size: Option<Size<Pixels>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::bare(file.clone(), None, path, WeakEntity::new_invalid(), cx);
        view.embedded = true;
        view.slide = Some(slide);
        view.bounds = size.map(|size| Bounds::new(Point::default(), size));
        view.set_file(file, cx);
        view
    }

    /// How the slide it is embedded in was last drawn.
    pub fn on(&self) -> Option<OnSlide> {
        self.slide
    }

    /// The slide is drawn at another scale: the board, whose size changes with it, is framed again
    /// as it is laid out.
    pub fn scale_slide(&mut self, scale: f32) {
        if let Some(slide) = &mut self.slide {
            slide.scale = scale;
        }
    }

    /// What a slide shows of the canvas now: `file`, in the colours of `palette`.
    pub fn follow_slide(
        &mut self,
        file: Arc<CanvasFile>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) {
        let Some(slide) = &mut self.slide else {
            return;
        };
        let coloured = std::mem::replace(&mut slide.palette, palette) != palette;
        if coloured {
            self.restyle();
        }
        if coloured || !Arc::ptr_eq(&self.file, &file) {
            self.set_file(file, cx);
        }
    }

    /// The colours it is drawn in: the window's, or its slide's.
    fn colors(&self, cx: &App) -> Palette {
        self.slide
            .map_or_else(|| palette(cx), |slide| slide.palette)
    }

    /// The camera framing the whole canvas within `bounds`, as an embedded board shows it.
    fn framed(&self, bounds: Bounds<Pixels>) -> Camera {
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        if let (Some(slide), Some(all)) = (self.slide, self.file.all) {
            return Camera::on_slide(all, width, height, slide.scale);
        }
        match self.file.all {
            Some(all) => Camera::framing(all, width, height),
            None => Camera::origin(width, height),
        }
    }

    /// The canvas read again: the camera stays where it is. What is not written yet is replayed
    /// on it, and the cards held stay where the pointer has them.
    pub fn set_file(&mut self, file: Arc<CanvasFile>, cx: &mut Context<Self>) {
        self.paths.borrow_mut().clear();
        self.labels.borrow_mut().clear();
        self.captions_drawn.borrow_mut().clear();
        self.hovered = None;
        // With change marks off, or without motion, a card another program added is simply
        // there.
        let now = cx.background_executor().now();
        if cx.global::<Config>().changes && !cx.reduce_motion() && !self.embedded {
            self.changes.arrived(&self.file, &file, now);
        }
        let read = Arc::clone(&self.file.canvas);
        let was = std::mem::replace(&mut self.file, file);
        // Read off the main thread, its outlines all worked out anew: a stroke as it was keeps
        // its path all the same.
        self.pen.forget(&was.strokes, &self.file.strokes);
        self.find.refresh(&self.file.cards);
        self.files.judge(&self.file.refusals);
        let (before, after) = self.read_again(read, cx);
        if self.embedded {
            self.camera = self.bounds.map(|bounds| self.framed(bounds));
        } else {
            self.compare_fresh(before, after, cx);
        }
        // Asked for before the file held them: framed now, or never.
        if let Some(bounds) = self.bounds
            && let Some(ids) = self.showing.take()
            && let Some(area) = self.cards_area(&ids)
        {
            // Held there as `show_cards` holds it.
            self.touched = Some(now);
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            self.fly(Camera::framing(area, width, height), now, cx);
        }
        self.keep_glides();
        self.want_files(cx);
        self.fill_drawn(cx);
        cx.notify();
    }

    /// Frames the cards `ids`, the camera moving there; once the board is laid out when it is
    /// not yet, and once the file is read again when it does not hold them yet (asked for from
    /// the command line just after they were written). Asked for, the camera stays there: an
    /// outside write does not take it away at once.
    pub fn show_cards(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let (Some(bounds), Some(area)) = (self.bounds, self.cards_area(&ids)) else {
            self.showing = Some(ids);
            return;
        };
        let now = cx.background_executor().now();
        self.touched = Some(now);
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        self.fly(Camera::framing(area, width, height), now, cx);
    }

    /// `f`: the camera follows the cards outside writes add or change, or no more.
    pub fn toggle_follow(&mut self, cx: &mut Context<Self>) {
        self.follow = !self.follow;
        let said = if self.follow {
            "Following the changes written from outside"
        } else {
            "No longer following the changes written from outside"
        };
        let reader = self.reader.clone();
        cx.defer(move |cx| {
            reader.update(cx, |reader, cx| reader.say(said, cx)).ok();
        });
        cx.notify();
    }

    /// `p`: the pen on, or off, the bar showing it ([`Tools::toggle_pen`]).
    pub fn toggle_pen(&mut self, cx: &mut Context<Self>) {
        if !self.pen.on && self.edits.held.is_some() {
            return;
        }
        let mut tools = self.tools;
        tools.toggle_pen();
        self.set_tools(tools, cx);
    }

    /// `Esc`: the selection chosen again, from the pen or any other tool of the bar.
    pub fn leave_tool(&mut self, cx: &mut Context<Self>) {
        let mut tools = self.tools;
        tools.leave();
        self.set_tools(tools, cx);
    }

    /// Whether a tool other than the selection is chosen: the page's keys know it, `Esc`
    /// leaving it.
    pub fn tool_on(&self) -> bool {
        self.tools.chosen() != Tool::Select
    }

    /// The tools as `tools` has them. The pen taken, what was selected is let go: a drag draws
    /// now. A tool left, what it was drawing is let go of, not written.
    fn set_tools(&mut self, tools: Tools, cx: &mut Context<Self>) {
        let (was, now) = (self.tools.chosen(), tools.chosen());
        self.tools = tools;
        if was == now {
            return;
        }
        self.pen.on = now == Tool::Pen;
        if self.pen.on {
            self.edits.selected.clear();
            self.edits.edge = None;
        }
        let drawn = match &self.edits.held {
            Some(Held::Drawing(_) | Held::Framing { .. }) => true,
            Some(Held::Linking { .. }) => was == Tool::Link,
            _ => false,
        };
        if drawn {
            self.edits.held = None;
        }
        self.hovered_card = None;
        cx.notify();
    }

    /// The pen draws in the preset `color` from now on, or in the text's colour.
    pub(crate) fn pen_color(&mut self, color: Option<u8>, cx: &mut Context<Self>) {
        self.pen.color = color;
        cx.notify();
    }

    /// The pen's strokes in the canvas's area `seen`, each in its change's colour or its own, and
    /// the one being drawn, in the pen's.
    fn strokes_layer(&self, seen: &Area, camera: Camera, p: &Palette) -> Option<AnyElement> {
        let changes = self.changes.changes();
        let shown: Vec<(Ink, Hsla)> = (self.file.strokes.iter())
            .filter(|ink| ink.area().meets(seen))
            .map(|ink| {
                let changed = changes.and_then(|c| c.stroke_color(&ink.id, p));
                (ink.clone(), canvas_pen::color(ink, changed, p))
            })
            .collect();
        let drawn = match &self.edits.held {
            Some(Held::Drawing(drawing)) => {
                let color = self.pen.color.map_or(p.text, |n| tint(p, Tint::Preset(n)));
                Some((drawing.points.clone(), color))
            }
            _ => None,
        };
        self.pen.layer(shown, drawn, camera)
    }

    /// A press with the pen on: a stroke starts there, ending whatever card was typed in.
    fn press_pen(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return;
        };
        if self.typing() {
            self.stop_typing(cx);
        }
        self.edits.click = None;
        self.pointer = None;
        let (x, y) = local(event.position, bounds);
        let (x, y) = camera.to_canvas(x, y);
        let mut drawing = Drawing::default();
        drawing.to(x, y);
        self.edits.held = Some(Held::Drawing(drawing));
        cx.notify();
    }

    /// The changes are read: no card is fresh any more.
    pub fn forget_fresh(&mut self, cx: &mut Context<Self>) {
        self.changes.forget_fresh();
        self.fresh_forgotten = self.fresh_asked;
        cx.notify();
    }

    /// The cards an outside write added or changed, from what the board showed `before` the
    /// file was read again to what it shows `after`: compared off the main thread, then lit. Each
    /// comparison lights its cards, one overtaken by a newer too, since the newer one starts from
    /// a board that has them already; only the newest that found cards moves the camera, a newer
    /// one that found none never keeping it from them.
    fn compare_fresh(&mut self, before: Replayed, after: Replayed, cx: &mut Context<Self>) {
        // The board just shown, from the file it was read from: nothing can be fresh.
        if Arc::ptr_eq(&before.read, &after.read) && before.ops == after.ops {
            return;
        }
        self.fresh_asked += 1;
        let asked = self.fresh_asked;
        let work = cx
            .background_executor()
            .spawn(async move { canvas_changes::fresh(&before, &after) });
        cx.spawn(async move |this, cx| {
            let fresh = work.await;
            this.update(cx, |this, cx| this.freshened(fresh, asked, cx))
                .ok();
        })
        .detach();
    }

    /// The cards `fresh`, from the comparison `asked`, lit, and followed by the camera.
    fn freshened(&mut self, fresh: Vec<String>, asked: u64, cx: &mut Context<Self>) {
        if fresh.is_empty() || asked <= self.fresh_forgotten {
            return;
        }
        let now = cx.background_executor().now();
        self.changes.freshen(&fresh, now);
        if asked > self.fresh_followed {
            self.fresh_followed = asked;
            self.follow_to(&fresh, now, cx);
        }
        cx.notify();
    }

    /// The cards `ids`, fresh from an outside write at `now`, brought into sight when the
    /// camera follows them and the user has not moved it for [`FOLLOW_REST`], nor holds it.
    fn follow_to(&mut self, ids: &[String], now: Instant, cx: &mut Context<Self>) {
        let rested = self
            .touched
            .is_none_or(|at| now.saturating_duration_since(at) >= FOLLOW_REST);
        let held = self.edits.held.is_some() || self.panning.is_some();
        if !self.follow || !rested || held {
            return;
        }
        let (Some(camera), Some(bounds), Some(area)) =
            (self.camera, self.bounds, self.cards_area(ids))
        else {
            return;
        };
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        self.fly(camera.toward(area, width, height), now, cx);
    }

    /// Where the cards `ids` the board has are, together; `None` when it has none of them.
    fn cards_area(&self, ids: &[String]) -> Option<Area> {
        let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
        self.file
            .cards
            .iter()
            .filter(|card| !card.id.is_empty() && ids.contains(card.id.as_str()))
            .map(|card| card.area)
            .reduce(Area::union)
    }

    /// The camera moves to `to` from where it is, at once without motion.
    fn fly(&mut self, to: Camera, now: Instant, cx: &mut Context<Self>) {
        let from = self.camera.unwrap_or(to);
        if cx.reduce_motion() || from == to {
            self.flight = None;
            self.camera = Some(to);
        } else {
            let mut gone = Motion::settled(0.);
            gone.play(0., 1., Duration::ZERO, FLIGHT, now, false);
            self.flight = Some(Flight { from, to, gone });
        }
        cx.notify();
    }

    /// The user moved the camera: a flight stops where it is, and following waits.
    fn touch(&mut self, cx: &Context<Self>) {
        self.touched = Some(cx.background_executor().now());
        self.flight = None;
    }

    /// What changed since the canvas was last read, worked out off the main thread.
    pub fn set_changes(&mut self, changes: Option<Arc<BoardChanges>>, cx: &mut Context<Self>) {
        self.changes.set(changes);
        cx.notify();
    }

    /// `]c` (or `[c`): the camera frames the next change (or the one before), round the end.
    /// False when there is none.
    pub fn go_to_change(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(bounds) = self.bounds else {
            return false;
        };
        let Some(stop) = self.changes.step(forward, &self.file.cards) else {
            return false;
        };
        let now = cx.background_executor().now();
        self.touch(cx);
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        self.fly(Camera::framing(stop, width, height), now, cx);
        true
    }

    /// The canvas as the user has it, to mark read: as Rature last wrote it when nothing is
    /// left to write, else the file as read.
    pub fn as_read(&self) -> String {
        match &self.edits.board {
            Some(board) if board.pending().is_empty() => board.canvas().snapshot(),
            _ => self.file.canvas.snapshot(),
        }
    }

    /// Whether a write runs off the window's thread: the file may hold it already, and not yet
    /// be marked read.
    pub fn writing(&self) -> bool {
        self.edits.writing
    }

    pub fn camera(&self) -> Option<Camera> {
        self.camera
    }

    /// How high the board is on screen: what a page of the keys moves.
    pub fn height(&self) -> Pixels {
        self.bounds.map_or(px(0.), |bounds| bounds.size.height)
    }

    /// The colours changed: what was drawn in the old ones is drawn again with the file.
    pub fn restyle(&mut self) {
        self.drawn.clear();
        // Their formulas drawn again too, once the canvas is read again in the new colours.
        self.files.previews.clear();
    }

    /// Zooms by `factor`, or back to 1 (`None`), around the pointer when it is over the board,
    /// else around its middle.
    pub fn zoom_key(&mut self, factor: Option<f32>, window: &Window, cx: &mut Context<Self>) {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return;
        };
        let pointer = window.mouse_position();
        let at = if bounds.contains(&pointer) {
            local(pointer, bounds)
        } else {
            (
                f32::from(bounds.size.width) / 2.,
                f32::from(bounds.size.height) / 2.,
            )
        };
        self.touch(cx);
        self.camera = Some(match factor {
            Some(factor) => camera.zoomed(factor, at),
            None => camera.zoomed_to(1., at),
        });
        cx.notify();
    }

    /// Moves the canvas by (`dx`, `dy`) on screen, as a drag would.
    pub fn pan_by(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        if let Some(camera) = self.camera {
            self.touch(cx);
            self.camera = Some(camera.panned(dx, dy));
            cx.notify();
        }
    }

    /// Space pressed or let go: while it is held, a drag on a card pans too. A space typed in a
    /// card is not held.
    pub fn hold_space(&mut self, held: bool, cx: &mut Context<Self>) {
        if held && self.typing() {
            return;
        }
        if self.space != held {
            self.space = held;
            cx.notify();
        }
    }

    /// The board laid out at `bounds`: framed the first time, unless a camera was kept. Whether
    /// it moved or changed size, and has to be drawn again.
    fn laid_out(&mut self, bounds: Bounds<Pixels>, now: Instant) -> bool {
        if self.bounds == Some(bounds) {
            return false;
        }
        let resized = self.bounds.is_none_or(|was| was.size != bounds.size);
        self.bounds = Some(bounds);
        // Embedded, moved with the page as it scrolls: what is drawn moves with it, and only a
        // new size frames it anew.
        if self.embedded {
            if resized {
                self.camera = Some(self.framed(bounds));
            }
            return resized;
        }
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        // Cards asked to be shown before: framed at once, there being nothing to move from.
        let shown = self.showing.as_deref().and_then(|ids| self.cards_area(ids));
        if let Some(area) = shown {
            self.showing = None;
            self.flight = None;
            // Asked for: an outside write does not take the camera away at once.
            self.touched = Some(now);
            self.camera = Some(Camera::framing(area, width, height));
        }
        if self.camera.is_none() {
            self.camera = Some(match self.file.all {
                Some(all) => Camera::framing(all, width, height),
                None => Camera::origin(width, height),
            });
        }
        true
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Asked at every press, so that a later one is never taken for this one.
        let on_link = render::link_pressed(event.position);
        new_click(&mut self.clicked_link);
        if self.pen.on && !self.space {
            self.press_pen(event, cx);
            return;
        }
        if !self.space && self.press_tool(event, window, cx) {
            return;
        }
        if self.press_typing(event, on_link, window, cx) {
            return;
        }
        self.pointer = None;
        if self.space || self.press_selection(event, cx) {
            self.panning = Some(event.position);
            cx.notify();
        }
    }

    fn drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_held(position, cx);
        let Some(from) = self.panning else {
            return;
        };
        self.panning = Some(position);
        let delta = position - from;
        self.pan_by(f32::from(delta.x), f32::from(delta.y), cx);
    }

    /// The pointer moved anywhere in the window: what a press holds goes with it, or is let go
    /// when the button is no longer down, its release missed.
    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.panning.is_none() && self.edits.held.is_none() && self.edits.click.is_none() {
            return;
        }
        if event.pressed_button == Some(MouseButton::Left) {
            self.free = event.modifiers.alt;
            self.drag(event.position, cx);
        } else {
            self.release(cx);
        }
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        // The tools of what is selected hide while it is held: drawn again, moved or not.
        let held = self.edits.held.is_some();
        self.release_held(cx);
        if self.panning.take().is_some() || held {
            cx.notify();
        }
    }

    /// The wheel scrolls; with Ctrl it zooms around the pointer.
    fn wheel(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return;
        };
        cx.stop_propagation();
        self.touch(cx);
        if event.modifiers.control {
            let steps = match event.delta {
                ScrollDelta::Lines(lines) => lines.y / NOTCH,
                ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / WHEEL_STEP,
            };
            let at = local(event.position, bounds);
            self.camera = Some(camera.zoomed(STEP.powf(steps), at));
            self.gesture(cx);
        } else {
            let delta = event.delta.pixel_delta(window.line_height());
            let (mut dx, mut dy) = (f32::from(delta.x), f32::from(delta.y));
            // A mouse's wheel has no other way sideways.
            if event.modifiers.shift && dx == 0. {
                (dx, dy) = (dy, 0.);
            }
            self.camera = Some(camera.panned(dx, dy));
        }
        cx.notify();
    }

    fn pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return;
        };
        let at = local(event.position, bounds);
        self.touch(cx);
        self.camera = Some(camera.zoomed(1. + event.delta, at));
        self.gesture(cx);
        cx.notify();
    }

    /// A zoom gesture goes on, until it has rested for `SETTLE`: what waits for it is drawn then.
    fn gesture(&mut self, cx: &mut Context<Self>) {
        self.gesturing = true;
        self.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |this, cx| {
                this.gesturing = false;
                this.settle = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// A card at its whole Markdown, or a group's words, its label at `label` from its top in the
    /// canvas's pixels ([`canvas_text::label_rows`]), at the camera's zoom.
    fn full_card(
        &self,
        ctx: &Ctx<Self>,
        card: &Card,
        camera: Camera,
        detail: Detail,
        p: &Palette,
        label: Option<f32>,
    ) -> AnyElement {
        let (area, shown) = self.changes.risen(&card.id, camera.on_screen(card.area));
        let color = card.tint.map(|t| tint(p, t));
        let marks = self.changes.changes();
        let changed = marks.and_then(|c| c.card_colors(&card.id, p));
        let zoom = camera.zoom;
        let width = |zoom: f32| edge_width(zoom, changed.is_some());
        let frame = placed(div().id(("card", card.index)), area).opacity(shown);
        let border = changed.map_or(color.unwrap_or(self.line), |(border, _)| border);
        let background = |own: Hsla| changed.and_then(|(_, bg)| bg).unwrap_or(own);
        // Further out, its colour is stronger: it is known by it.
        let share = match detail {
            Detail::Full => 0.1,
            Detail::Light => 0.3,
        };
        let fill = background(color.map_or(p.card, |c| mix(p.card, c, share)));
        let sketch = (self.by_hand(card.style))
            .then(|| CardSketch::new(&card.id, card.area, zoom, width, false));
        let dress = |frame: Stateful<Div>, border: Hsla, fill: Hsla| {
            let look = Look {
                border,
                fill,
                width: width(zoom),
                radius: corner(card, zoom),
            };
            dressed(
                frame,
                look,
                sketch.as_ref().map(|sketch| (sketch, &self.sketches)),
            )
        };
        // Drawn by hand, the card has no border around its body.
        let inset = if sketch.is_some() { 0. } else { width(zoom) };
        let stand = || match self.is_typed(card) {
            true => self.stands.typed((area.x + inset, area.y + inset), zoom),
            false => {
                let at = (area.x + inset, area.y + inset);
                let plain = !marks.is_some_and(|marks| marks.marks_words(&card.id));
                let shown = Some(self.content_of(card));
                (self.stands).stand((false, card.index), at, shown, card.area, plain)
            }
        };
        match &card.kind {
            CardKind::Group => self.group_words(ctx, card, camera, p, label),
            CardKind::Text(_) => {
                let (frame, outline) = dress(frame.overflow_hidden(), border, fill);
                frame
                    .child(card_body(ctx, card.area, stand(), |ctx| {
                        self.body_of(ctx, card, false)
                    }))
                    .on_click(ctx.cx.listener(Self::click_markdown))
                    .children(outline)
                    .into_any_element()
            }
            CardKind::File(file) => {
                let broken = self.broken(card);
                // Red as a broken link, unless what changed says more.
                let border = match (broken, changed) {
                    (true, None) => p.fail,
                    _ => border,
                };
                let boxed = detail == Detail::Light && self.is_image(card);
                let fill = match boxed {
                    true => background(color.map_or(image_tint(p), |c| mix(p.card, c, 0.45))),
                    false => fill,
                };
                let (frame, outline) = dress(frame.overflow_hidden(), border, fill);
                if boxed {
                    return frame.children(outline).into_any_element();
                }
                if let (false, Some((picture, image)), Some(path)) =
                    (broken, self.files.card_image(file), &file.path)
                {
                    // Drawn by hand, the card has no border to keep clear.
                    let inside = if sketch.is_some() { 0. } else { width(zoom) };
                    let at = image_box(area, inside, picture);
                    // An animation by its view, or its first frame when it has none.
                    let played = self.files.card_frames(file).map(|frames| {
                        let key = Key {
                            card: card.index,
                            frames: frames.id.0,
                            nth: 0,
                        };
                        (self.players.view(key))
                            .unwrap_or_else(|| img(frames.clone()).size_full().into_any_element())
                    });
                    return frame
                        .child(self.image(path, picture, image, played, at, p))
                        .children(outline)
                        .into_any_element();
                }
                frame
                    .child(card_body(ctx, card.area, stand(), |ctx| {
                        self.body_of(ctx, card, broken)
                    }))
                    // The press opened the file, unless it fell on a link with Ctrl held.
                    .on_click(ctx.cx.listener(Self::click_markdown))
                    .children(outline)
                    .into_any_element()
            }
            CardKind::Link | CardKind::Other => {
                let (frame, outline) = dress(frame.overflow_hidden(), border, fill);
                frame
                    .child(card_body(ctx, card.area, stand(), |ctx| {
                        self.body_of(ctx, card, false)
                    }))
                    .children(outline)
                    .into_any_element()
            }
        }
    }

    /// What a card shows inside its body ([`card_body`]), the one way the board draws a card's
    /// text, at every zoom, on the board as on a canvas embedded in a page: a text card's
    /// Markdown, a file card's name and preview, a link card's site and address, and of a node of
    /// a type the board does not know its type's name. `broken`: a file card whose file is not
    /// there.
    fn body_of(&self, ctx: &Ctx<Self>, card: &Card, broken: bool) -> Div {
        ctx.across(body_room(card.area), || self.body_inside(ctx, card, broken))
    }

    /// [`CanvasView::body_of`], in the room of the card's body.
    fn body_inside(&self, ctx: &Ctx<Self>, card: &Card, broken: bool) -> Div {
        let (body, p) = (div(), ctx.theme);
        match &card.kind {
            CardKind::Text(doc) => self.card_text(ctx, card, doc, body),
            CardKind::File(file) => body.children(self.file_body(ctx, card, file, broken, p)),
            CardKind::Link => body
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(ctx.size(0.85))
                        .text_color(p.mute)
                        .child(ctx.icon(icons::LINK, ctx.size(0.9), p.mute))
                        .child(ctx.inside(ctx.em(0.9) + 8., || ctx.words(link_host(&card.title)))),
                )
                .child(
                    div()
                        .text_color(ctx.link)
                        .child(ctx.words(card.title.clone())),
                ),
            CardKind::Group | CardKind::Other => {
                body.text_color(p.mute).child(ctx.words(card.title.clone()))
            }
        }
    }

    /// All that [`CanvasView::body_of`] draws of `card`, to know when that changes.
    fn content_of(&self, card: &Card) -> Content {
        let file = match &card.kind {
            CardKind::Text(doc) => return Content::text(doc),
            CardKind::File(file) => file,
            CardKind::Group | CardKind::Link | CardKind::Other => {
                return Content {
                    says: card.title.clone(),
                    ..Content::default()
                };
            }
        };
        let mut shown = Content::default();
        // Its kind's icon follows its path, and what is said of it, what it names.
        let (what, why) = match self.preview(file) {
            Some(Preview::Markdown(doc)) => {
                shown = Content::text(doc);
                let section = canvas_files::section(doc, file.subpath.as_deref());
                shown.blocks = section.blocks;
                (if section.missing { "no heading" } else { "" }, "")
            }
            Some(Preview::Refused(why)) => ("refused", why.as_str()),
            Some(Preview::Unread(why)) => ("unread", why.as_str()),
            Some(Preview::Missing) => ("missing", ""),
            Some(Preview::Folder) => ("folder", ""),
            Some(Preview::Image(..)) => ("image", ""),
            Some(Preview::Other) => ("other", ""),
            None => ("", ""),
        };
        let (title, path, broken) = (&card.title, &file.path, self.broken(card));
        shown.says = format!("{title}\n{path:?}\n{broken}\n{what}\n{why}");
        shown
    }

    /// A click on a card's Markdown, a text card's or a file card's preview: the link or image
    /// it fell on followed with Ctrl held ([`followed`]); a plain click on one follows nothing,
    /// the press having selected the card.
    fn click_markdown(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(link) = followed(self.clicked_link.take(), event.modifiers()) {
            self.follow(&link, window, cx);
        }
    }

    /// A file card's body: its file's name, and its Markdown cut to its heading, or why it
    /// shows nothing more.
    fn file_body(
        &self,
        ctx: &Ctx<Self>,
        card: &Card,
        file: &FileCard,
        broken: bool,
        p: &Palette,
    ) -> Vec<AnyElement> {
        let preview = self.preview(file);
        let section = match preview {
            Some(Preview::Markdown(doc)) => {
                Some((doc, canvas_files::section(doc, file.subpath.as_deref())))
            }
            _ => None,
        };
        let mut out = vec![self.file_name(ctx, card, file, broken, p)];
        let said = |text: String| {
            div()
                .text_color(p.mute)
                .child(ctx.words(text))
                .into_any_element()
        };
        match (preview, section) {
            (_, Some((doc, section))) => out.extend(
                doc.blocks[section.blocks]
                    .iter()
                    .map(|block| render::block(ctx, block)),
            ),
            (Some(Preview::Missing), _) => out.push(said(card.not_there())),
            (None, _) if file.path.is_none() => out.push(said("This card names no file.".into())),
            (Some(Preview::Folder), _) => out.push(said("A folder, not a file.".into())),
            (Some(Preview::Refused(why) | Preview::Unread(why)), _) => out.push(said(why.clone())),
            (Some(Preview::Other | Preview::Markdown(_) | Preview::Image(..)), _) | (None, _) => {}
        }
        out
    }

    /// A file card's first line: its file's name, and why it
    /// shows nothing more when its file is not there or has no such heading.
    fn file_name(
        &self,
        ctx: &Ctx<Self>,
        card: &Card,
        file: &FileCard,
        broken: bool,
        p: &Palette,
    ) -> AnyElement {
        let missing_heading = match self.preview(file) {
            Some(Preview::Markdown(doc)) => {
                canvas_files::section(doc, file.subpath.as_deref()).missing
            }
            _ => false,
        };
        let kind = file.path.as_deref().map_or(Icon::File, formats::file_icon);
        let ink = if broken { p.fail } else { p.mute };
        let refused = matches!(self.preview(file), Some(Preview::Refused(_)));
        let name = match (broken, missing_heading) {
            (true, _) if refused => format!("{}: not shown", card.title),
            (true, _) => format!("{}: not found", card.title),
            (false, true) => format!("{}: no such heading, all of it shown", card.title),
            _ => card.title.clone(),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_size(ctx.size(0.85))
            .text_color(ink)
            .when(missing_heading && !broken, |d| d.text_color(p.wait))
            .child(ctx.icon(
                if broken { Icon::Warning } else { kind },
                ctx.size(0.9),
                ink,
            ))
            .child(ctx.inside(ctx.em(0.9) + 8., || ctx.words(name)))
            .into_any_element()
    }

    /// The boxes of the groups among `shown`, to go below the edges, which an image would hide:
    /// at every detail, on the board as on a canvas embedded in a page. Their words come later,
    /// with the cards ([`CanvasView::group_words`]).
    fn backdrops(
        &self,
        shown: &[&Card],
        camera: Camera,
        detail: Detail,
        p: &Palette,
    ) -> Vec<AnyElement> {
        shown
            .iter()
            .filter(|card| matches!(card.kind, CardKind::Group))
            .map(|card| self.backdrop(card, camera, detail, p))
            .collect()
    }

    /// A group's box: a tinted background, its `background` image over it at the full detail,
    /// from the bytes read and checked; outlined in its colour, or the board's line without one,
    /// by hand when its style says so.
    fn backdrop(&self, card: &Card, camera: Camera, detail: Detail, p: &Palette) -> AnyElement {
        let (area, _) = self.changes.risen(&card.id, camera.on_screen(card.area));
        let (color, zoom) = (self.group_color(card, p), camera.zoom);
        let sketch = (self.by_hand(card.style))
            .then(|| CardSketch::new(&card.id, card.area, zoom, |_| GROUP_LINE, false));
        let sketch = sketch.as_ref().map(|sketch| (sketch, &self.sketches));
        let look = Look {
            border: color.map_or(self.line, |c| c.opacity(0.6)),
            fill: color.map_or(p.text.opacity(0.03), |c| c.opacity(0.08)),
            width: GROUP_LINE,
            radius: corner(card, zoom),
        };
        let image = match detail {
            Detail::Full => self.files.background(card),
            Detail::Light => None,
        };
        let image = image.map(|image| {
            img(image.clone())
                .absolute()
                .size_full()
                .object_fit(ObjectFit::Cover)
        });
        let frame = placed(div().id(("backdrop", card.index)), area);
        let (frame, outline) = dressed(frame.overflow_hidden(), look, sketch);
        frame.children(image).children(outline).into_any_element()
    }

    /// A group's words, above the edges: its label in the board's text size, at the place its
    /// line has from the group's top in the canvas's pixels (`row`, [`canvas_text::label_rows`]),
    /// cut by "…" at the group's width, drawn only where it has a place; why its background is not
    /// drawn, when it is not, in red at its foot.
    fn group_words(
        &self,
        ctx: &Ctx<Self>,
        card: &Card,
        camera: Camera,
        p: &Palette,
        row: Option<f32>,
    ) -> AnyElement {
        let (area, _) = self.changes.risen(&card.id, camera.on_screen(card.area));
        let label = ctx.size(1.);
        let line = label * canvas_text::LABEL_LINE;
        let line_of_words = || {
            div()
                .absolute()
                .left_0()
                .w_full()
                .h(line)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(label)
                .line_height(line)
        };
        let refused = self.files.background_refused(card);
        let refused = refused.map(|why| {
            let said = line_of_words()
                .bottom_0()
                .text_color(p.fail)
                .child(words(format!("Background image. {why}")).across(Some(card.area.width)));
            let foot = area.y + area.height - f32::from(line);
            render::scaled(ctx.zoom, said).placing(self.stands.at(area.x, foot))
        });
        let title = row.map(|top| {
            let title = line_of_words()
                .top(px(top * camera.zoom))
                .text_color(self.group_color(card, p).unwrap_or(p.mute))
                .child(words(card.title.clone()).across(Some(card.area.width)));
            let top = area.y + top * camera.zoom;
            render::scaled(ctx.zoom, title).placing(self.stands.at(area.x, top))
        });
        placed(div().id(("card", card.index)), area)
            .children(refused)
            .children(title)
            .into_any_element()
    }

    /// A group's colour: its change's, or its own.
    fn group_color(&self, card: &Card, p: &Palette) -> Option<Hsla> {
        let marks = self.changes.changes();
        let changed = marks.and_then(|c| c.card_colors(&card.id, p));
        changed
            .map(|(border, _)| border)
            .or(card.tint.map(|t| tint(p, t)))
    }

    /// The grid and the outlines of the last frame.
    #[cfg(test)]
    pub fn drawn_as(&self) -> (Grid, Style) {
        (self.grid, self.style)
    }

    /// Whether what chooses `own` style, or none, is drawn by hand.
    fn by_hand(&self, own: Option<Style>) -> bool {
        own.unwrap_or(self.style) == Style::Draw
    }

    /// The light of the cards among `shown` an outside write just added or changed, fading out
    /// (lit all along when `still`), whatever the change marks: a border standing out of each,
    /// a card but a group tinted inside it.
    fn fresh_layer(
        &self,
        shown: &[&Card],
        camera: Camera,
        now: Instant,
        still: bool,
        p: &Palette,
    ) -> Option<AnyElement> {
        let lit: Vec<(Area, f32, bool)> = shown
            .iter()
            .filter_map(|card| {
                let glow = self.changes.glow(&card.id, now, still)?;
                let group = matches!(card.kind, CardKind::Group);
                Some((camera.on_screen(card.area), glow, group))
            })
            .collect();
        if lit.is_empty() {
            return None;
        }
        let (ink, zoom) = (p.wait, camera.zoom);
        let layer = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                for (area, glow, group) in lit {
                    let at = Bounds::new(
                        bounds.origin + point(px(area.x - HALO), px(area.y - HALO)),
                        size(px(area.width + 2. * HALO), px(area.height + 2. * HALO)),
                    );
                    let fill = if group {
                        ink.opacity(0.)
                    } else {
                        ink.opacity(0.14 * glow)
                    };
                    window.paint_quad(quad(
                        at,
                        px(CARD_RADIUS * zoom + HALO),
                        fill,
                        px(HALO),
                        ink.opacity(glow),
                        BorderStyle::Solid,
                    ));
                }
            },
        );
        Some(layer.absolute().size_full().into_any_element())
    }
}

/// The selection, and what is done to the cards: pressed, dragged, let go, keys, writes.
impl CanvasView {
    /// How high a group's label stands above it on screen: its line at the board's scale.
    fn label_line(&self, camera: Camera, cx: &App) -> f32 {
        let font = cx.global::<Config>().font_size;
        canvas_text::LABEL_LINE * canvas_text::size(font, camera.zoom)
    }

    /// A press, Space not held: an edge starts from a side's handle, a handle or cards are held,
    /// an edge is selected, or the selection waits for the release to know whether it was a
    /// click. True when the press pans: on empty space, or on the background of a group not
    /// selected.
    fn press_selection(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return false;
        };
        let (x, y) = local(event.position, bounds);
        let label = self.label_line(camera, cx);
        let (at, shift) = (event.position, event.modifiers.shift);
        self.edits.click = None;
        // What a press before still held is let go, never written by this one's release.
        self.edits.held = None;
        let hovered = self.hovered_card.as_deref();
        if let Some((id, side)) = link_at(&self.file.cards, camera, hovered, x, y) {
            self.edits.held = Some(Held::Linking {
                from: at,
                id,
                side,
                at,
                going: false,
            });
            cx.notify();
            return false;
        }
        let hit = hit(&self.file.cards, camera, label, self.edits.alone(), x, y);
        // Drawn above the cards and their captions: a press near a stroke's line takes it, as one
        // on a card would.
        if let Some(id) = self.stroke_at(camera, &hit, x, y) {
            let edits = &mut self.edits;
            edits.edge = None;
            if shift {
                match edits.selected.iter().position(|s| *s == id) {
                    Some(index) => {
                        edits.selected.remove(index);
                        cx.notify();
                        return false;
                    }
                    None => edits.selected.push(id.clone()),
                }
            } else if edits.selected.contains(&id) {
                // A drag moves the whole selection; a click selects this stroke alone.
                edits.click = Some(Click {
                    at,
                    pick: Pick::Only(id.clone()),
                });
            } else {
                edits.selected = vec![id.clone()];
            }
            self.hold_selection(at, &id);
            cx.notify();
            return false;
        }
        // Found only where no card nor caption is (on empty space or a group's background), or by
        // its label drawn above them, as the hover finds it.
        if let Some(id) = self.edge_id_under(at, cx) {
            self.edits.selected.clear();
            self.edits.edge = Some(id);
            cx.notify();
            return false;
        }
        // A caption is its card's: pressed, it selects or holds that card as the card would.
        let caption = self.caption_under(at);
        let edits = &mut self.edits;
        let hit = with_caption(hit, caption);
        if matches!(hit, Hit::Card(_) | Hit::Handle(..)) {
            edits.edge = None;
        }
        let pick = |id| match shift {
            true => Pick::Toggle(id),
            false => Pick::Only(id),
        };
        match hit {
            Hit::Handle(id, corner) => {
                if let Some(card) = self.file.cards.iter().find(|card| card.id == id) {
                    let start = self.glides.get(&id).map_or(card.area, |glide| glide.to);
                    edits.held = Some(Held::Resizing {
                        from: at,
                        id,
                        start,
                        corner,
                        now: start,
                        going: false,
                    });
                }
                false
            }
            Hit::Card(id) => {
                if shift {
                    if let Some(index) = edits.selected.iter().position(|s| *s == id) {
                        edits.selected.remove(index);
                        cx.notify();
                        return false;
                    }
                    edits.selected.push(id.clone());
                } else if edits.selected.contains(&id) {
                    // A drag moves the whole selection; a click selects this card alone.
                    edits.click = Some(Click {
                        at,
                        pick: Pick::Only(id.clone()),
                    });
                } else {
                    edits.selected = vec![id.clone()];
                }
                self.hold_selection(at, &id);
                cx.notify();
                false
            }
            Hit::Group(id) if !shift && edits.selected.contains(&id) => {
                edits.click = Some(Click {
                    at,
                    pick: Pick::Only(id.clone()),
                });
                self.hold_selection(at, &id);
                false
            }
            Hit::Group(id) => {
                edits.click = Some(Click { at, pick: pick(id) });
                true
            }
            Hit::Empty => {
                edits.click = (!shift).then_some(Click {
                    at,
                    pick: Pick::Clear,
                });
                true
            }
        }
    }

    /// The stroke a press at the board's point (`x`, `y`) takes, near its line: none on a handle
    /// of the card selected (`hit`), drawn above the strokes.
    fn stroke_at(&self, camera: Camera, hit: &Hit, x: f32, y: f32) -> Option<String> {
        if matches!(hit, Hit::Handle(..)) {
            return None;
        }
        let (on_x, on_y) = camera.to_canvas(x, y);
        canvas_pen::ink_at(&self.file.strokes, on_x, on_y, HOVER / camera.zoom)
            .map(|ink| ink.id.clone())
    }

    /// The selection held by the card `pressed`, with what its groups hold, from where they are
    /// going if they slide.
    fn hold_selection(&mut self, at: Point<Pixels>, pressed: &str) {
        let start = self.settled();
        let strokes = self.held_strokes();
        let stroke = strokes.iter().find(|(id, _)| id == pressed);
        let anchor = match stroke {
            Some((_, (x, y))) => (*x as f32, *y as f32),
            None => start
                .iter()
                .find(|(id, _)| id == pressed)
                .or(start.first())
                .map_or((0., 0.), |(_, area)| (area.x, area.y)),
        };
        let any = !start.is_empty() || !strokes.is_empty();
        self.edits.held = any.then_some(Held::Moving {
            from: at,
            start,
            strokes,
            anchor,
            by: (0., 0.),
            going: false,
        });
    }

    /// The strokes selected, each from its place as the canvas being edited has it.
    fn held_strokes(&self) -> Vec<(String, (f64, f64))> {
        let disk = self.file.canvas.clone();
        let canvas = self.edits.board.as_ref().map_or(&*disk, Board::canvas);
        self.edits
            .selected
            .iter()
            .filter_map(|id| Some((id.clone(), canvas.stroke(id)?.place()?)))
            .collect()
    }

    /// Whether what is moved now snaps to the grid: there is one, and Alt is not held.
    fn snaps(&self, cx: &App) -> bool {
        !self.free && cx.global::<Config>().canvas_grid != Grid::None
    }

    /// Alt pressed or let go: what the pointer holds goes on or off the grid where it is.
    pub fn hold_alt(&mut self, alt: bool, cx: &mut Context<Self>) {
        if self.free == alt {
            return;
        }
        self.free = alt;
        if self.edits.held.is_some()
            && let Some(at) = self.pointer
        {
            self.drag_held(at, cx);
        }
    }

    /// The cards the selection carries, each where it is going: a card sliding is taken where
    /// its slide ends, and a group holds what lies inside it there, not where it is drawn now.
    fn settled(&self) -> Vec<(String, Area)> {
        carried_at(&self.file.cards, &self.edits.selected, |card| {
            self.glides
                .get(&card.id)
                .map_or(card.area, |glide| glide.to)
        })
    }

    /// Where the cards `ids` are drawn now.
    fn drawn_at(&self, ids: &[String]) -> Vec<(String, Area)> {
        self.file
            .cards
            .iter()
            .filter(|card| !card.id.is_empty() && ids.contains(&card.id))
            .map(|card| (card.id.clone(), card.area))
            .collect()
    }

    /// The cards that were drawn at `shown` slide from there to where the board has them now; a
    /// card already sliding there goes on. Without motion, they are there at once.
    fn glide(&mut self, shown: &[(String, Area)], cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let reduce = cx.reduce_motion();
        for (id, from) in shown {
            let Some(to) = self.file.cards.iter().find(|card| card.id == *id) else {
                continue;
            };
            let to = to.area;
            if self.glides.get(id).is_some_and(|glide| glide.to == to) {
                continue;
            }
            if reduce || *from == to {
                self.glides.remove(id);
                continue;
            }
            let mut gone = Motion::settled(0.);
            gone.play(0., 1., Duration::ZERO, GLIDE, now, false);
            let glide = Glide {
                from: *from,
                to,
                gone,
            };
            self.glides.insert(id.clone(), glide);
        }
        self.slide(now);
        cx.notify();
    }

    /// The cards sliding put where they are at `now`, those arrived let go. Whether any still
    /// slides, and the board is drawn again.
    fn slide(&mut self, now: Instant) -> bool {
        if self.glides.is_empty() {
            return false;
        }
        let glides = &self.glides;
        let file = Arc::make_mut(&mut self.file);
        for card in &mut file.cards {
            if let Some(glide) = glides.get(&card.id) {
                card.area = glide.at(now);
            }
        }
        self.glides.retain(|_, glide| glide.gone.is_running(now));
        self.relay_edges();
        !self.glides.is_empty()
    }

    /// The slides whose card is no longer going where they take it let go: the canvas moved it
    /// meanwhile.
    fn keep_glides(&mut self) {
        let cards = &self.file.cards;
        self.glides.retain(|id, glide| {
            cards
                .iter()
                .any(|card| card.id == *id && card.area == glide.to)
        });
    }

    /// The pointer moved while pressed: past [`SLOP`], no more a click, and what it holds goes
    /// with it.
    fn drag_held(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let snaps = self.snaps(cx);
        if self.edits.held.is_some() {
            self.pointer = Some(position);
        }
        let edits = &mut self.edits;
        if let Some(click) = &edits.click
            && far(position - click.at)
        {
            edits.click = None;
        }
        let Some(camera) = self.camera else {
            return;
        };
        if let Some(Held::Drawing(drawing)) = &mut edits.held {
            if let Some(bounds) = self.bounds {
                let (x, y) = local(position, bounds);
                let (x, y) = camera.to_canvas(x, y);
                drawing.to(x, y);
                cx.notify();
            }
            return;
        }
        if let Some(Held::Framing { from, at, going }) = &mut edits.held {
            *at = position;
            *going = *going || far(position - *from);
            cx.notify();
            return;
        }
        let (from, going) = match &mut edits.held {
            Some(
                Held::Moving { from, going, .. }
                | Held::Resizing { from, going, .. }
                | Held::Linking { from, going, .. },
            ) => (*from, going),
            Some(Held::Drawing(_) | Held::Framing { .. }) | None => return,
        };
        let delta = position - from;
        if !*going && !far(delta) {
            return;
        }
        *going = true;
        let (dx, dy) = (
            f32::from(delta.x) / camera.zoom,
            f32::from(delta.y) / camera.zoom,
        );
        let ids: Vec<String> = match &mut edits.held {
            Some(Held::Moving {
                by, anchor, start, ..
            }) => {
                *by = dragged_by(*anchor, dx, dy, snaps);
                start.iter().map(|(id, _)| id.clone()).collect()
            }
            Some(Held::Resizing {
                id,
                start,
                corner,
                now,
                ..
            }) => {
                *now = resized(*start, *corner, dx, dy, snaps);
                vec![id.clone()]
            }
            Some(Held::Linking { at, .. }) => {
                *at = position;
                Vec::new()
            }
            Some(Held::Drawing(_) | Held::Framing { .. }) | None => Vec::new(),
        };
        let shown = self.drawn_at(&ids);
        self.show_held();
        if snaps {
            // From step to step of the grid, the cards slide rather than jump.
            self.glide(&shown, cx);
        } else {
            for id in &ids {
                self.glides.remove(id);
            }
        }
        cx.notify();
    }

    /// The pointer let go: a click selects, a drag is done and written.
    fn release_held(&mut self, cx: &mut Context<Self>) {
        let edits = &mut self.edits;
        if let Some(click) = edits.click.take() {
            match click.pick {
                Pick::Only(id) => edits.selected = vec![id],
                Pick::Toggle(id) => match edits.selected.iter().position(|s| *s == id) {
                    Some(index) => {
                        edits.selected.remove(index);
                    }
                    None => edits.selected.push(id),
                },
                Pick::Clear => edits.selected.clear(),
            }
            edits.edge = None;
            cx.notify();
        }
        let (to, strokes): (Vec<(String, Area)>, Places) = match edits.held.take() {
            Some(Held::Linking {
                id,
                side,
                at,
                going: true,
                ..
            }) => {
                if self.link(&id, side, at, cx) {
                    self.made(cx);
                }
                return;
            }
            Some(Held::Framing {
                from,
                at,
                going: true,
            }) => {
                self.frame_group(from, at, cx);
                return;
            }
            Some(Held::Drawing(drawing)) => {
                let color = self.pen.color;
                let drawn = self.edit(
                    |canvas| {
                        let stroke = drawing.stroke(canvas, color);
                        stroke.map(Op::add_stroke).into_iter().collect()
                    },
                    cx,
                );
                if drawn {
                    self.save(cx);
                }
                return;
            }
            Some(Held::Moving {
                start,
                strokes,
                by,
                going: true,
                ..
            }) => (
                start
                    .into_iter()
                    .map(|(id, area)| (id, moved(area, by.0, by.1)))
                    .collect(),
                strokes
                    .into_iter()
                    .map(|(id, place)| (id, stroke_moved(place, by)))
                    .collect(),
            ),
            Some(Held::Resizing {
                id,
                now,
                going: true,
                ..
            }) => (vec![(id, now)], Vec::new()),
            _ => return,
        };
        let placed = |canvas: &Canvas| {
            let mut ops = placing(canvas, &to);
            ops.extend(stroke_placing(canvas, &strokes));
            ops
        };
        if self.edit(placed, cx) {
            self.save(cx);
        }
    }

    fn held_cursor(&self) -> Option<CursorStyle> {
        match &self.edits.held {
            Some(Held::Resizing { corner, .. }) => Some(match corner {
                Corner::TopLeft | Corner::BottomRight => CursorStyle::ResizeUpLeftDownRight,
                Corner::TopRight | Corner::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
            }),
            Some(Held::Linking { .. } | Held::Drawing(_) | Held::Framing { .. }) => {
                Some(CursorStyle::Crosshair)
            }
            // The pen's, or a tool's that makes something: where it will start.
            _ if !self.space
                && matches!(
                    self.tools.chosen(),
                    Tool::Pen | Tool::Link | Tool::Text | Tool::Group
                ) =>
            {
                Some(CursorStyle::Crosshair)
            }
            _ => None,
        }
    }

    /// The selection outlined in the accent colour, and the handles of a card selected alone:
    /// painted over the cards, in one element.
    fn selection(&self, camera: Camera, p: &Palette) -> Option<AnyElement> {
        let selected = &self.edits.selected;
        if selected.is_empty() {
            return None;
        }
        // The theme's accent, or its blue when the accent is grey: as links are.
        let accent = crate::kit::link(p);
        // A stroke's ring as round as it always was; a card's as its corners are.
        let strokes = (self.file.strokes.iter())
            .filter(|ink| !ink.id.is_empty() && selected.contains(&ink.id))
            .map(|ink| (ink.area(), 2.));
        let outlines: Vec<(Area, f32)> = self
            .file
            .cards
            .iter()
            .filter(|card| selected.contains(&card.id))
            .map(|card| (card.area, corner(card, camera.zoom)))
            .chain(strokes)
            .map(|(area, radius)| (camera.on_screen(area), radius))
            .collect();
        let handles: Vec<Area> = self
            .edits
            .alone()
            .and_then(|id| self.file.cards.iter().find(|card| card.id == id))
            .map(|card| camera.on_screen(card.area))
            .filter(|area| handles_shown(*area))
            .map(|area| Corner::ALL.map(|corner| handle(corner, area)).to_vec())
            .unwrap_or_default();
        let (fill, clear) = (p.bg, hsla(0., 0., 0., 0.));
        let element = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |area: Area| {
                    Bounds::new(
                        bounds.origin + point(px(area.x), px(area.y)),
                        size(px(area.width), px(area.height)),
                    )
                };
                for (area, radius) in outlines {
                    let around = Area {
                        x: area.x - 2.,
                        y: area.y - 2.,
                        width: area.width + 4.,
                        height: area.height + 4.,
                    };
                    // Two pixels out of the card: its corners' radius two more.
                    window.paint_quad(quad(
                        at(around),
                        px(radius + 2.),
                        clear,
                        px(2.),
                        accent,
                        BorderStyle::Solid,
                    ));
                }
                for area in handles {
                    window.paint_quad(quad(
                        at(area),
                        px(2.),
                        fill,
                        px(1.5),
                        accent,
                        BorderStyle::Solid,
                    ));
                }
            },
        )
        .absolute()
        .size_full();
        Some(element.into_any_element())
    }

    /// An arrow, toward (`dx`, `dy`), each -1, 0 or 1: the selection nudged, written once the
    /// keys rest; with nothing selected, the board pans a line. On the grid, unless `free`, the
    /// first card selected goes to the next line of the grid that way, or five lines further
    /// when `far`; off it, by [`NUDGE`] or [`NUDGE_FAR`]. The cards slide there.
    fn nudge(&mut self, dx: i32, dy: i32, far: bool, free: bool, cx: &mut Context<Self>) {
        if self.edits.selected.is_empty() {
            let pan = |d: i32| -(d.signum() as f32) * PAN_LINE;
            self.pan_by(pan(dx), pan(dy), cx);
            return;
        }
        if self.edits.held.is_some() {
            return;
        }
        let held = self.settled();
        let strokes = self.held_strokes();
        let first = self.edits.selected[0].as_str();
        // A stroke goes on the grid by its place, as a card by its corner.
        let place = |(_, (x, y)): &(String, (f64, f64))| Area {
            x: *x as f32,
            y: *y as f32,
            width: 0.,
            height: 0.,
        };
        let Some(anchor) = held
            .iter()
            .find(|(id, _)| id == first)
            .map(|(_, area)| *area)
            .or_else(|| strokes.iter().find(|(id, _)| id == first).map(place))
            .or_else(|| held.first().map(|(_, area)| *area))
            .or_else(|| strokes.first().map(place))
        else {
            return;
        };
        let snaps = !free && cx.global::<Config>().canvas_grid != Grid::None;
        let (dx, dy) = nudged(anchor, dx, dy, far, snaps);
        let ids: Vec<String> = held.iter().map(|(id, _)| id.clone()).collect();
        let shown = self.drawn_at(&ids);
        let to: Vec<(String, Area)> = held
            .into_iter()
            .map(|(id, area)| (id, moved(area, dx, dy)))
            .collect();
        let strokes: Vec<(String, (f64, f64))> = strokes
            .into_iter()
            .map(|(id, place)| (id, stroke_moved(place, (dx, dy))))
            .collect();
        let placed = |canvas: &Canvas| {
            let mut ops = placing(canvas, &to);
            ops.extend(stroke_placing(canvas, &strokes));
            ops
        };
        if self.edit(placed, cx) {
            self.save_later(NUDGE_REST, cx);
        }
        self.glide(&shown, cx);
    }

    /// `Delete`: the edge selected deleted, or the cards selected with their edges; written.
    fn delete(&mut self, cx: &mut Context<Self>) {
        if self.edits.held.is_some() {
            return;
        }
        if let Some(id) = self.edits.edge.take() {
            if self.edit(
                |canvas| Op::delete_edge(canvas, &id).into_iter().collect(),
                cx,
            ) {
                self.save(cx);
            }
            return;
        }
        if self.edits.selected.is_empty() {
            return;
        }
        let ids = std::mem::take(&mut self.edits.selected);
        if self.edit(|canvas| deleting(canvas, &ids), cx) {
            self.save(cx);
        }
    }

    /// `Ctrl-d` or the toolbar's button: the cards, groups and strokes selected copied a step
    /// of the grid away, with the edges between them ([`duplicating`]), as one action; the
    /// copies selected, their texts read, written. Nothing while a card is typed in: the bar's
    /// button writes what was typed first.
    fn duplicate(&mut self, cx: &mut Context<Self>) {
        if self.edits.held.is_some() || self.edits.typing.is_some() {
            return;
        }
        if self.edits.selected.is_empty() {
            return;
        }
        let selected = self.edits.selected.clone();
        let mut copies = Vec::new();
        let done = self.edit(
            |canvas| {
                let duplicate = duplicating(canvas, &selected);
                copies = duplicate.copies;
                duplicate.ops
            },
            cx,
        );
        if done {
            self.edits.selected = copies;
            self.edits.edge = None;
            self.show_texts(cx);
            self.save(cx);
            cx.notify();
        }
    }

    /// The card `id` selected alone, asked by assistive technology wherever the pointer is; the
    /// page takes the keys, as from a click, and the pen is left, with which nothing is selected.
    /// Nothing while the pointer holds something, or when the card is gone or typed in.
    pub fn select(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let card = self.file.cards.iter().find(|card| card.id == id);
        if self.edits.held.is_some() || card.is_none_or(|card| self.is_typed(card)) {
            return;
        }
        let focus = self
            .reader
            .read_with(cx, |reader, _| reader.focus_handle().clone());
        if let Ok(focus) = focus {
            window.focus(&focus, cx);
        }
        self.stop_typing(cx);
        if self.pen.on {
            self.leave_tool(cx);
        }
        self.edits.click = None;
        self.edits.edge = None;
        self.edits.selected = vec![id.to_string()];
        cx.notify();
    }

    /// Undoes the last action, or does again the last undone, and writes it. A card a deletion
    /// undone gives back, or a text, is shown as soon as its Markdown is read.
    fn undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.edits.held.is_some() {
            return;
        }
        let Some(board) = &mut self.edits.board else {
            return;
        };
        let done = if redo { board.redo() } else { board.undo() };
        if done {
            self.show_board();
            self.show_texts(cx);
            self.save(cx);
            cx.notify();
        }
    }

    /// `w` or `Shift-w`: the cards or the edge selected styled as [`press_style`] does, written.
    fn style_selection(&mut self, what: Restyle, cx: &mut Context<Self>) {
        if self.edits.held.is_some() {
            return;
        }
        if self.edits.selected.is_empty() && self.edits.edge.is_none() {
            return;
        }
        self.open_board(cx);
        let configured = self.style;
        let edits = &mut self.edits;
        let done = match &mut edits.board {
            Some(board) => press_style(
                board,
                &edits.selected,
                edits.edge.as_deref(),
                configured,
                what,
            ),
            None => false,
        };
        self.show_board();
        cx.notify();
        if done {
            self.save(cx);
        }
    }

    /// Does the operations `make` makes against the canvas being edited, as one action. False
    /// when there were none.
    fn edit(&mut self, make: impl FnOnce(&Canvas) -> Vec<Op>, cx: &mut Context<Self>) -> bool {
        self.edit_joining(make, true, cx)
    }

    /// [`CanvasView::edit`], the action never one with the one before unless it `joins`.
    fn edit_joining(
        &mut self,
        make: impl FnOnce(&Canvas) -> Vec<Op>,
        joins: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.open_board(cx);
        let mut done = false;
        if let Some(board) = &mut self.edits.board {
            let ops = make(board.canvas());
            done = !ops.is_empty();
            act(board, ops, joins);
        }
        self.show_board();
        cx.notify();
        done
    }

    /// The canvas being edited, from the file as it was read.
    fn open_board(&mut self, cx: &mut Context<Self>) {
        if self.edits.board.is_some() {
            return;
        }
        let canvas = (*self.file.canvas).clone();
        match Board::with_canvas(&self.edits.path, canvas_board::runtime_locks(), canvas) {
            Ok(board) => self.edits.board = Some(board),
            Err(error) => toast(
                Toast::failure(format!("This canvas cannot be edited: {error}")),
                cx,
            ),
        }
    }

    /// The file read again, where it was `read` before: what is not written yet replayed on it.
    /// What the board showed before and shows now, for [`canvas_changes::fresh`].
    fn read_again(&mut self, read: Arc<Canvas>, cx: &mut Context<Self>) -> (Replayed, Replayed) {
        let disk = Arc::clone(&self.file.canvas);
        let Some(board) = &mut self.edits.board else {
            self.show_held();
            return (Replayed::read(read), Replayed::read(disk));
        };
        let shown = read_into(board, read, disk);
        self.show_board();
        self.show_texts(cx);
        self.sync_typing(cx);
        if std::mem::take(&mut self.edits.stalled) {
            self.save(cx);
        }
        shown
    }

    /// The cards where the canvas being edited has them (the file's, before any edit), those it
    /// no longer has left out, with their captions, colours, outline styles and groups' titles;
    /// the cards held where the pointer has them.
    fn show_board(&mut self) {
        let disk = self.file.canvas.clone();
        let canvas = self.edits.board.as_ref().map_or(&*disk, Board::canvas);
        let mut areas: HashMap<&str, Area> = HashMap::new();
        let mut captions: HashMap<&str, &str> = HashMap::new();
        for node in canvas.nodes() {
            if let (Some(id), Some(area)) = (node.id(), node.rect().and_then(board_area)) {
                areas.entry(id).or_insert(area);
            }
            let caption = node.caption().filter(|_| canvas_caption::takes(node));
            if let (Some(id), Some(caption)) = (node.id(), caption) {
                captions.entry(id).or_insert(caption);
            }
        }
        let changes: Vec<(usize, Option<Area>)> = self
            .file
            .cards
            .iter()
            .enumerate()
            .filter(|(_, card)| !card.id.is_empty())
            .filter_map(|(index, card)| {
                let now = areas.get(card.id.as_str()).copied();
                (now != Some(card.area)).then_some((index, now))
            })
            .collect();
        if !changes.is_empty() {
            let file = Arc::make_mut(&mut self.file);
            let mut gone = HashSet::new();
            for (index, area) in changes {
                match area {
                    Some(area) => file.cards[index].area = area,
                    None => {
                        gone.insert(index);
                    }
                }
            }
            let mut index = 0;
            file.cards.retain(|_| {
                index += 1;
                !gone.contains(&(index - 1))
            });
        }
        let captioned: Vec<(usize, Option<String>)> = self
            .file
            .cards
            .iter()
            .enumerate()
            .filter(|(_, card)| !card.id.is_empty() && matches!(card.kind, CardKind::File(_)))
            .filter_map(|(index, card)| {
                let caption = captions.get(card.id.as_str()).copied();
                let now = caption.and_then(canvas_caption::shown);
                (now != card.caption).then_some((index, now))
            })
            .collect();
        if !captioned.is_empty() {
            let file = Arc::make_mut(&mut self.file);
            for (index, caption) in captioned {
                file.cards[index].caption = caption;
            }
        }
        let dressed = redressed(&self.file.cards, canvas);
        if !dressed.is_empty() {
            let file = Arc::make_mut(&mut self.file);
            for (index, dress) in dressed {
                let card = &mut file.cards[index];
                (card.tint, card.style) = (dress.tint, dress.style);
                if let Some(title) = dress.title {
                    card.title = title;
                }
            }
        }
        let strokes = canvas_pen::inks(canvas, &self.file.strokes);
        if strokes != self.file.strokes {
            self.pen.forget(&self.file.strokes, &strokes);
            Arc::make_mut(&mut self.file).strokes = strokes;
        }
        self.show_held();
        self.keep_glides();
        self.relay_edges();
    }

    /// The cards held, where the pointer has them, whatever the file says meanwhile.
    fn show_held(&mut self) {
        let areas: Vec<(&str, Area)> = match &self.edits.held {
            Some(Held::Moving {
                start,
                by,
                going: true,
                ..
            }) => start
                .iter()
                .map(|(id, area)| (id.as_str(), moved(*area, by.0, by.1)))
                .collect(),
            Some(Held::Resizing {
                id,
                now,
                going: true,
                ..
            }) => vec![(id.as_str(), *now)],
            _ => return,
        };
        let strokes: Vec<(&str, (f64, f64))> = match &self.edits.held {
            Some(Held::Moving {
                strokes,
                by,
                going: true,
                ..
            }) => strokes
                .iter()
                .map(|(id, place)| (id.as_str(), stroke_moved(*place, *by)))
                .collect(),
            _ => Vec::new(),
        };
        let file = Arc::make_mut(&mut self.file);
        for (id, area) in areas {
            if let Some(card) = file.cards.iter_mut().find(|card| card.id == id) {
                card.area = area;
            }
        }
        for (id, (x, y)) in strokes {
            if let Some(ink) = file.strokes.iter_mut().find(|ink| ink.id == id) {
                (ink.x, ink.y) = (x, y);
            }
        }
        self.relay_edges();
    }

    /// Writes what is not written yet, off the window's thread: the lock may keep it waiting.
    fn save(&mut self, cx: &mut Context<Self>) {
        let edits = &mut self.edits;
        if edits.writing {
            edits.again = true;
            return;
        }
        let Some(board) = &mut edits.board else {
            return;
        };
        if board.pending().is_empty() {
            return;
        }
        let writing = board.writing();
        let (ops, path) = (writing.ops().to_vec(), edits.path.clone());
        edits.writing = true;
        let work = cx.background_executor().spawn(async move {
            let _own = canvas_changes::own_write(&path);
            let written = writing.run();
            // The user's own change is read already: what shows as changed is what others did.
            if written.as_ref().is_ok_and(Written::is_done) {
                canvas_changes::mark_written(&path, &ops);
            }
            written
        });
        // Not kept by the board: a write begun ends, even if the board is let go meanwhile.
        cx.spawn(async move |this, cx| {
            let written = work.await;
            this.update(cx, |this, cx| this.saved(written, cx)).ok();
        })
        .detach();
    }

    fn save_later(&mut self, after: Duration, cx: &mut Context<Self>) {
        self.edits.later = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            this.update(cx, |this, cx| this.save(cx)).ok();
        }));
    }

    /// The board is left (another file, back, the window closed, the file no more a canvas):
    /// what is not written yet is written now, on this thread, since the window may be gone
    /// before a write off it ends. It waits for the lock as long as a write does, at most.
    /// What cannot be written is said, never dropped in silence.
    pub fn put_down(&mut self, cx: &mut Context<Self>) {
        self.end_typing(cx);
        self.edits.later = None;
        let ops = self
            .edits
            .board
            .as_ref()
            .map(|board| board.pending().to_vec())
            .unwrap_or_default();
        let _own = canvas_changes::own_write(&self.edits.path);
        let Some(saved) = self.edits.board.as_mut().and_then(write_now) else {
            return;
        };
        if matches!(saved, Ok(Saved::Done { .. })) {
            canvas_changes::mark_written(&self.edits.path, &ops);
        }
        match (lost(&saved), saved) {
            (Some(message), _) => toast(Toast::failure(message), cx),
            (None, Ok(Saved::Done { report, .. })) => tell(report, cx),
            (None, _) => {}
        }
        self.show_board();
        cx.notify();
    }

    /// The file read again is no canvas now: true when a card typed in or what is not written
    /// yet keeps the board, rather than letting it go and that with it. It waits for the file to
    /// be a canvas again, said once, and writes then.
    pub fn wait_for_canvas(&mut self, cx: &mut Context<Self>) -> bool {
        let pending = (self.edits.board.as_ref()).is_some_and(|board| !board.pending().is_empty());
        if !pending && !self.typing() {
            return false;
        }
        if !std::mem::replace(&mut self.edits.stalled, true) {
            toast(
                Toast::failure(
                    "The canvas file is not valid now: your changes wait for it to be mended",
                ),
                cx,
            );
        }
        true
    }

    /// A write done: what did not go as Rature did it is said, the file as written shown.
    fn saved(&mut self, written: io::Result<Written>, cx: &mut Context<Self>) {
        self.edits.writing = false;
        let saved = match written {
            Ok(written) => self
                .edits
                .board
                .as_mut()
                .map(|board| board.written(written)),
            Err(error) => {
                if !std::mem::replace(&mut self.edits.failed, true) {
                    toast(
                        Toast::failure(format!(
                            "The canvas cannot be written: {error}. Tried again until it can"
                        )),
                        cx,
                    );
                }
                self.save_later(RETRY, cx);
                None
            }
        };
        if saved.is_some() {
            self.edits.failed = false;
        }
        if !matches!(saved, Some(Saved::Done { .. })) {
            // Nothing written: a comparison held while the write ran is right as it was made.
            let reader = self.reader.clone();
            cx.defer(move |cx| {
                reader.update(cx, |reader, cx| reader.compare_held(cx)).ok();
            });
        }
        match saved {
            Some(Saved::Done { report, .. }) => {
                tell(report, cx);
                // Compared again once marked read, rather than when the watch tells of the
                // write: it may have been compared before.
                let reader = self.reader.clone();
                cx.defer(move |cx| {
                    reader.update(cx, |reader, cx| reader.reload(cx)).ok();
                });
            }
            Some(Saved::Invalid(problems)) => {
                self.edits.stalled = true;
                let why = problems
                    .first()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                toast(
                    Toast::failure(format!(
                        "The canvas file is not valid now ({why}): your changes wait for it to be mended"
                    )),
                    cx,
                );
            }
            Some(Saved::Busy) => self.save_later(RETRY, cx),
            None => {}
        }
        self.show_board();
        self.sync_typing(cx);
        if std::mem::take(&mut self.edits.again) {
            self.save(cx);
        }
        cx.notify();
    }
}

impl Edits {
    /// The card selected alone: the one with handles.
    fn alone(&self) -> Option<&str> {
        match self.selected.as_slice() {
            [id] => Some(id),
            _ => None,
        }
    }
}

/// Does `ops` on `board` as one action. With `joins`, one operation alone may join the one
/// before it: nudges one after the other.
fn act(board: &mut Board, mut ops: Vec<Op>, joins: bool) {
    match ops.len() {
        0 => {}
        1 if joins => board.edit(ops.remove(0)),
        _ => board.edit_all(ops),
    }
}

/// What is not written yet of `board`, written now on this thread; `None` when there was
/// nothing to write.
fn write_now(board: &mut Board) -> Option<io::Result<Saved>> {
    (!board.pending().is_empty()).then(|| board.save())
}

/// The file `disk` read again by `board`, which last read `read`: what it showed before, `read`
/// with its own operations since; what it shows now, `disk` with those not written yet. Never
/// the text a write of its own took back, which may hold another program's change already.
fn read_into(board: &mut Board, read: Arc<Canvas>, disk: Arc<Canvas>) -> (Replayed, Replayed) {
    let before = Replayed {
        read,
        ops: board.since_read().to_vec(),
    };
    board.refreshed((*disk).clone());
    let after = Replayed {
        read: disk,
        ops: board.pending().to_vec(),
    };
    (before, after)
}

/// What a write made as the board is left says when it could not write: what was not written
/// is lost then.
fn lost(saved: &io::Result<Saved>) -> Option<String> {
    let why = match saved {
        Ok(Saved::Done { .. }) => return None,
        Ok(Saved::Invalid(problems)) => format!(
            "The canvas file is not valid now ({})",
            problems
                .first()
                .map(ToString::to_string)
                .unwrap_or_default()
        ),
        Ok(Saved::Busy) => "Another program kept the canvas busy".into(),
        Err(error) => format!("The canvas cannot be written: {error}"),
    };
    Some(format!("{why}: your last changes to it are not written"))
}

/// What a write could not do as Rature did it, said in a toast; the text typed that the disk
/// did not take, on the clipboard.
fn tell(report: Report, cx: &mut App) {
    let Some((said, clipboard)) = told(&report) else {
        return;
    };
    if let Some(text) = clipboard {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
    toast(Toast::failure(said), cx);
}

/// What [`tell`] says of `report`, and what it puts on the clipboard; `None` for a clean one.
fn told(report: &Report) -> Option<(String, Option<String>)> {
    if report.is_clean() {
        return None;
    }
    let mut said: Vec<String> = report.conflicts.iter().map(ToString::to_string).collect();
    let clipboard = (!report.clipboard.is_empty()).then(|| report.clipboard.join("\n\n"));
    if clipboard.is_some() {
        said.push("what you typed is in the clipboard".into());
    }
    Some((said.join("; "), clipboard))
}

/// How long typing rests before it is written, as the reader's autosave.
const TYPING_REST: Duration = Duration::from_millis(800);

/// Enter, through [`on_keys`]: the card selected alone, if a text, is typed in.
fn on_edit_card(board: &Entity<CanvasView>) -> impl Fn(&EditCard, &mut Window, &mut App) + 'static {
    let board = board.clone();
    move |_, window, cx| board.update(cx, |board, cx| board.edit_selected(window, cx))
}

/// Text cards made by a double click, and their Markdown typed whole where it is read.
impl CanvasView {
    /// Whether a card's text is being typed: the reader's keys are kept from it then.
    pub fn typing(&self) -> bool {
        self.edits.typing.is_some()
    }

    /// A press while a card is typed in, or a double click; true when it is taken. In the card
    /// typed in, its field takes it; anywhere else the typing ends first. A double click on a
    /// text card types in it, the caret where it was; on empty space or a group's background, it
    /// makes a text card there. On a stroke, the press is the selection's, as its single click.
    /// A double click or a Ctrl-click opens a file or link card, unless the Ctrl-press fell on a
    /// link or an image of its preview (`on_link`): the click follows that.
    fn press_typing(
        &mut self,
        event: &MouseDownEvent,
        on_link: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return false;
        };
        if self.space {
            return false;
        }
        let (x, y) = local(event.position, bounds);
        let label = self.label_line(camera, cx);
        let caption = self.caption_under(event.position);
        let hit = with_caption(
            hit(&self.file.cards, camera, label, self.edits.alone(), x, y),
            caption.clone(),
        );
        if let Some(typing) = &self.edits.typing {
            let inside = match typing.what {
                Typed::Label => self
                    .label_bounds(&typing.id)
                    .is_some_and(|at| at.contains(&event.position)),
                Typed::Caption | Typed::Title => {
                    (self.caption_drawn.get()).is_some_and(|at| at.contains(&event.position))
                }
                Typed::Text => hit == Hit::Card(typing.id.clone()),
            };
            if inside {
                return true;
            }
            self.stop_typing(cx);
        }
        // A stroke lies above the cards and their captions: a press on it selects it, whatever
        // card or caption is under it.
        if self.stroke_at(camera, &hit, x, y).is_some() {
            return false;
        }
        let double = event.click_count == 2 && !event.modifiers.modified();
        // A caption lies above the cards: its own, typed, rather than one below it opened.
        if double
            && self.raised_label_under(event.position).is_none()
            && let Some(id) = caption
        {
            self.type_caption(id, Caret::At(event.position), window, cx);
            window.prevent_default();
            return true;
        }
        // A file or link card opens, rather than being typed in or selected.
        let control = event.click_count == 1
            && event.modifiers.secondary()
            && !event.modifiers.shift
            && !event.modifiers.alt;
        let raised = self.raised_label_under(event.position).is_some();
        if opens_card(double, control, on_link)
            && !raised
            && let Hit::Card(id) = &hit
            && self.open_card(id, window, cx)
        {
            window.prevent_default();
            return true;
        }
        if event.click_count != 2 || event.modifiers.modified() {
            return false;
        }
        // On an edge, where no card is, or on its label: its label is typed.
        if let Some(id) = self.edge_id_under(event.position, cx) {
            self.type_label(id, Caret::End, window, cx);
            window.prevent_default();
            return true;
        }
        match hit {
            Hit::Card(id) if self.is_text(&id) => {
                self.type_in(id, Caret::At(event.position), window, cx)
            }
            Hit::Empty | Hit::Group(_) => {
                let (x, y) = camera.to_canvas(x, y);
                self.make_card(x, y, window, cx);
            }
            _ => return false,
        }
        // The page, which holds the keys otherwise, would take them back on this press.
        window.prevent_default();
        true
    }

    fn is_text(&self, id: &str) -> bool {
        self.file
            .cards
            .iter()
            .any(|card| card.id == id && matches!(card.kind, CardKind::Text(_)))
    }

    /// Whether `card` is a file card that shows its image: the one a caption is drawn under.
    fn shows_image(&self, card: &Card) -> bool {
        !self.broken(card) && self.is_image(card)
    }

    /// Enter: the label of the edge selected, the text card selected alone, or the caption of the
    /// image card selected alone, is typed in, the caret at its end ([`typed_on_enter`]).
    fn edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edits.held.is_some() || self.typing() {
            return;
        }
        let typed = typed_on_enter(
            &self.file.cards,
            self.edits.edge.as_deref(),
            self.edits.alone(),
            |card| self.shows_image(card),
        );
        match typed {
            Some((Typed::Label, id)) => self.type_label(id, Caret::End, window, cx),
            Some((Typed::Text, id)) => self.type_in(id, Caret::End, window, cx),
            Some((Typed::Caption, id)) => self.type_caption(id, Caret::End, window, cx),
            Some((Typed::Title, id)) => self.type_title(id, window, cx),
            None => {}
        }
    }

    /// The text card `id` typed in, its text as the canvas being edited has it.
    fn type_in(&mut self, id: String, caret: Caret, window: &mut Window, cx: &mut Context<Self>) {
        self.open_board(cx);
        let Some(board) = &self.edits.board else {
            return;
        };
        let Some(text) = board.canvas().node(&id).and_then(Node::text) else {
            return;
        };
        let (text, mark) = (text.to_string(), board.actions());
        self.start_typing(id, text, caret, Typed::Text, mark, window, cx);
    }

    /// The label of the edge `id` typed in, as the canvas being edited has it: empty when it has
    /// none, the label made by the first key.
    fn type_label(
        &mut self,
        id: String,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_board(cx);
        let Some(board) = &self.edits.board else {
            return;
        };
        let Some(edge) = find_edge(board.canvas(), &id) else {
            return;
        };
        let (text, mark) = (
            edge.label().unwrap_or_default().to_string(),
            board.actions(),
        );
        self.start_typing(id, text, caret, Typed::Label, mark, window, cx);
    }

    /// The caption of the image card `id` typed in, as the canvas being edited has it: empty when
    /// it has none, the caption made by the first key. One far too long to type is left as it is,
    /// and said ([`canvas_caption::typable`]).
    fn type_caption(
        &mut self,
        id: String,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_board(cx);
        let Some(board) = &self.edits.board else {
            return;
        };
        let Some(node) = board.canvas().node(&id) else {
            return;
        };
        let caption = node.caption().unwrap_or_default();
        if !canvas_caption::typable(caption) {
            let said = format!(
                "This caption is too long to type here ({} bytes): change it with `rature canvas edit`",
                caption.len()
            );
            toast(Toast::failure(said), cx);
            return;
        }
        let (text, mark) = (caption.to_string(), board.actions());
        self.start_typing(id, text, caret, Typed::Caption, mark, window, cx);
    }

    /// The title of the group `id` typed in, as the canvas being edited has it, the caret at its
    /// end: empty when it has none. One far too long to type is left as it is, and said, as a
    /// caption is.
    fn type_title(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_board(cx);
        let Some(board) = &self.edits.board else {
            return;
        };
        let Some(node) = board.canvas().node(&id) else {
            return;
        };
        let title = node.label().unwrap_or_default();
        if !canvas_caption::typable(title) {
            let said = format!(
                "This title is too long to type here ({} bytes): change it with `rature canvas edit`",
                title.len()
            );
            toast(Toast::failure(said), cx);
            return;
        }
        let (text, mark) = (title.to_string(), board.actions());
        self.start_typing(id, text, Caret::End, Typed::Title, mark, window, cx);
    }

    /// A text card made at the canvas's point (`x`, `y`), empty, and typed in: written once the
    /// keys rest, undone at once with what is typed in it.
    fn make_card(&mut self, x: f32, y: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.open_board(cx);
        let Some(board) = &self.edits.board else {
            return;
        };
        let mark = board.actions();
        let node = new_card(board.canvas(), x, y);
        let id = node.id().unwrap_or_default().to_string();
        if !self.edit(|_| vec![Op::add_node(node)], cx) {
            return;
        }
        self.show_texts(cx);
        self.save_later(TYPING_REST, cx);
        self.start_typing(
            id,
            String::new(),
            Caret::Start,
            Typed::Text,
            mark,
            window,
            cx,
        );
    }

    /// The text, the caption or the title of the card `id`, or the label of the edge `id`, typed
    /// in a field.
    #[allow(clippy::too_many_arguments)]
    fn start_typing(
        &mut self,
        id: String,
        text: String,
        caret: Caret,
        what: Typed,
        mark: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = self.edits.path.parent().unwrap_or(Path::new("."));
        let anchors = self
            .file
            .cards
            .iter()
            .find(|card| card.id == id)
            .and_then(|card| match &card.kind {
                CardKind::Text(doc) => Some(doc.anchors.keys().cloned().collect()),
                _ => None,
            })
            .unwrap_or_default();
        let links = Rc::new(Links::new(folder.to_path_buf(), anchors));
        let shown = text.clone();
        let field = cx.new(|cx| {
            let field = LiveBlock::new(text, caret, links, window, cx);
            match what {
                // Bounded as the caption it opens on ([`canvas_caption::typable`]): a long paste
                // would be laid out whole at every frame.
                Typed::Caption | Typed::Title => {
                    field.single_line().at_most(canvas_caption::LOOKED)
                }
                Typed::Text => field.with_headings().keeping_breaks(),
                Typed::Label => field,
            }
        });
        let events = cx.subscribe_in(
            &field,
            window,
            |this: &mut Self, _, event: &LiveEvent, window, cx| match event {
                LiveEvent::Change => this.typed(cx),
                LiveEvent::Blur => this.stop_typing(cx),
                LiveEvent::Follow(link) => this.follow(link, window, cx),
                // Enter in a caption's or a title's field, of a single line: it is done.
                LiveEvent::Break(_) => this.stop_typing(cx),
                // Typed whole: nothing past its edges, no line of an owner to break or join, no
                // note around it (Ctrl-a selects the card's text).
                LiveEvent::Leave(_)
                | LiveEvent::Join
                | LiveEvent::SelectNote
                | LiveEvent::Note(_)
                | LiveEvent::NothingToUndo => {}
            },
        );
        let before = window.focused(cx);
        let focus = field.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        if what == Typed::Label {
            self.edits.selected.clear();
            self.edits.edge = Some(id.clone());
        } else {
            self.edits.selected = vec![id.clone()];
            self.edits.edge = None;
        }
        self.edits.typing = Some(Typing {
            id,
            what,
            field,
            mark,
            shown,
            before,
            window: window.window_handle(),
            _events: events,
        });
        self.tell_reader(cx);
        cx.notify();
    }

    /// The text typed changed: an operation sets it, joined to the one before until a write
    /// begins, which waits for the keys to rest.
    fn typed(&mut self, cx: &mut Context<Self>) {
        let Some(typing) = &self.edits.typing else {
            return;
        };
        let (id, text) = (typing.id.clone(), typing.field.read(cx).value().to_string());
        let (what, shown) = (typing.what, typing.shown.clone());
        let make = |canvas: &Canvas| {
            let (ops, now) = match what {
                Typed::Label => (
                    labelling(canvas, &id, &text),
                    find_edge(canvas, &id).and_then(Edge::label),
                ),
                Typed::Caption => (
                    canvas_caption::set(canvas, &id, &text)
                        .into_iter()
                        .collect(),
                    canvas.node(&id).and_then(Node::caption),
                ),
                Typed::Title => (
                    selecting::titling(canvas, &id, &text),
                    canvas.node(&id).and_then(Node::label),
                ),
                Typed::Text => (
                    typing_ops(canvas, &id, &text),
                    canvas.node(&id).and_then(Node::text),
                ),
            };
            rebased(ops, now.unwrap_or_default(), &shown, what)
        };
        let done = self.edit(make, cx);
        if let Some(typing) = &mut self.edits.typing {
            typing.shown = text;
        }
        if done {
            self.save_later(TYPING_REST, cx);
        }
    }

    /// `Esc`, `Ctrl-Enter`, a press elsewhere, the keys gone elsewhere: the typing ends, and
    /// what was typed is written now.
    fn stop_typing(&mut self, cx: &mut Context<Self>) {
        if self.end_typing(cx) {
            self.save(cx);
        }
    }

    /// The typing ends, nothing written: what it did is one action to undo, the keys go back
    /// where they were unless they went elsewhere, and the card's Markdown is read again. False
    /// when no card was typed in.
    fn end_typing(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(typing) = self.edits.typing.take() else {
            return false;
        };
        if let Some(board) = &mut self.edits.board {
            board.join_since(typing.mark);
        }
        let (field, before) = (typing.field.read(cx).focus_handle().clone(), typing.before);
        let window = typing.window;
        // Not while this window is being updated: it is out of reach then.
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    if let Some(before) = before
                        && (field.is_focused(window) || window.focused(cx).is_none())
                    {
                        window.focus(&before, cx);
                    }
                })
                .ok();
        });
        self.show_texts(cx);
        self.tell_reader(cx);
        cx.notify();
        true
    }

    /// The reader drawn again, which keeps its keys from a card typed in, or gives them back.
    fn tell_reader(&self, cx: &mut Context<Self>) {
        let reader = self.reader.clone();
        // Not while the reader is updated: it may be the one that called.
        cx.defer(move |cx| {
            reader.update(cx, |_, cx| cx.notify()).ok();
        });
    }

    /// The card typed in, as the canvas being edited has it now. Gone, the typing ends. Its text
    /// changed by another program while nothing typed waits to be written: the disk's wins, and
    /// is typed on. What waits is merged once written: the disk wins there too, and what was
    /// typed goes to the clipboard ([`tell`]); then the disk's is typed on.
    fn sync_typing(&mut self, cx: &mut Context<Self>) {
        let (Some(typing), Some(board)) = (&self.edits.typing, &self.edits.board) else {
            return;
        };
        let (text, waits) = match typing.what {
            Typed::Label => {
                let edge = find_edge(board.canvas(), &typing.id);
                (
                    edge.map(|edge| edge.label().unwrap_or_default()),
                    label_waits(board.pending(), &typing.id),
                )
            }
            Typed::Caption => (
                (board.canvas().node(&typing.id)).map(|node| node.caption().unwrap_or_default()),
                caption_waits(board.pending(), &typing.id),
            ),
            Typed::Title => (
                (board.canvas().node(&typing.id)).map(|node| node.label().unwrap_or_default()),
                title_waits(board.pending(), &typing.id),
            ),
            Typed::Text => (
                board.canvas().node(&typing.id).and_then(Node::text),
                text_waits(board.pending(), &typing.id),
            ),
        };
        let field = typing.field.clone();
        match text.map(str::to_string) {
            None => {
                self.end_typing(cx);
            }
            Some(text) if !waits => {
                if text != field.read(cx).value() {
                    field.update(cx, |field, cx| field.set_value(text.clone(), cx));
                }
                if let Some(typing) = &mut self.edits.typing {
                    typing.shown = text;
                }
            }
            Some(_) => {}
        }
    }

    /// The cards as the canvas being edited has them. One it has that the board does not show
    /// (made, or given back by an undo) is added; a text changed (undone) is read again, off the
    /// window's thread. The card typed in shows its field rather than its Markdown.
    fn show_texts(&mut self, cx: &mut Context<Self>) {
        let Some(board) = &self.edits.board else {
            return;
        };
        let typing = self
            .edits
            .typing
            .as_ref()
            .filter(|typing| typing.what == Typed::Text)
            .map(|typing| typing.id.as_str());
        let (mut added, mut read) = (Vec::new(), Vec::new());
        let root = self.file.root.clone();
        for (index, node) in board.canvas().nodes().iter().enumerate() {
            let Some(id) = node.id() else {
                continue;
            };
            let text = node.text().unwrap_or_default();
            let stale = match self.file.cards.iter().find(|card| card.id == id) {
                Some(Card {
                    kind: CardKind::Text(doc),
                    ..
                }) => doc.source != text,
                Some(_) => false,
                // Shown empty until it is read.
                None => match card(index, node, root.as_ref(), |_| {
                    document::parse("", "", None)
                }) {
                    Some(new) => {
                        let text = matches!(new.kind, CardKind::Text(_));
                        added.push(new);
                        text
                    }
                    None => false,
                },
            };
            if stale && !text.is_empty() && Some(id) != typing {
                read.push((id.to_string(), text.to_string()));
            }
        }
        if !added.is_empty() {
            let file = Arc::make_mut(&mut self.file);
            // An index no card has: the canvas being edited numbers its nodes otherwise.
            let mut next = file.cards.iter().map(|card| card.index + 1).max();
            for mut new in added {
                new.index = next.unwrap_or(0);
                next = Some(new.index + 1);
                // Groups below the rest, as the file has them.
                let at = match new.kind {
                    CardKind::Group => file
                        .cards
                        .iter()
                        .take_while(|card| matches!(card.kind, CardKind::Group))
                        .count(),
                    _ => file.cards.len(),
                };
                file.cards.insert(at, new);
            }
            self.relay_edges();
            // A file card given back by an undo shows its file again.
            self.want_files(cx);
            cx.notify();
        }
        if read.is_empty() {
            return;
        }
        let (ink, folder, shown) = (
            render::ink(cx),
            self.edits.path.parent().map(Path::to_path_buf),
            self.file.shown().map(Path::to_path_buf),
        );
        let work = cx.background_executor().spawn(async move {
            read.into_iter()
                .map(|(id, text)| {
                    let doc =
                        document::parse_card(&text, &ink, folder.as_deref(), shown.as_deref());
                    let summary = canvas_text::summary(&doc);
                    (id, Arc::new(doc), summary)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let read = work.await;
            this.update(cx, |this, cx| this.texts_read(read, cx)).ok();
        })
        .detach();
    }

    /// Markdown read off the window's thread, put on its cards unless their text changed again
    /// meanwhile.
    fn texts_read(&mut self, read: Vec<(String, Arc<Document>, String)>, cx: &mut Context<Self>) {
        let disk = self.file.canvas.clone();
        let canvas = self.edits.board.as_ref().map_or(&*disk, Board::canvas);
        let now: Vec<(String, Arc<Document>, String)> = read
            .into_iter()
            .filter(|(id, doc, _)| canvas.node(id).and_then(Node::text) == Some(&doc.source))
            .collect();
        if now.is_empty() {
            return;
        }
        let file = Arc::make_mut(&mut self.file);
        for (id, doc, summary) in now {
            if let Some(card) = file.cards.iter_mut().find(|card| card.id == id) {
                card.kind = CardKind::Text(doc);
                card.title = summary;
            }
        }
        cx.notify();
    }

    fn is_typed(&self, card: &Card) -> bool {
        self.edits
            .typing
            .as_ref()
            .is_some_and(|typing| typing.what == Typed::Text && typing.id == card.id)
    }

    /// A text card's body: its Markdown read, or the field it is typed in.
    fn card_text(&self, ctx: &Ctx<Self>, card: &Card, doc: &Arc<Document>, body: Div) -> Div {
        match &self.edits.typing {
            Some(typing) if typing.what == Typed::Text && typing.id == card.id => {
                typing.field.read(ctx.cx).across(body_room(card.area));
                body.key_context("CanvasCard")
                    .on_action(
                        ctx.cx
                            .listener(|this, _: &StopTyping, _, cx| this.stop_typing(cx)),
                    )
                    .on_action(ctx.cx.listener(|this, _: &WriteCard, _, cx| this.save(cx)))
                    .child(typing.field.clone())
            }
            // With the marks of what changed in its text since it was read, if it did.
            _ => body.children(
                self.changes
                    .changes()
                    .and_then(|c| c.blocks(ctx, &card.id, doc))
                    .unwrap_or_else(|| {
                        doc.blocks
                            .iter()
                            .map(|block| render::block(ctx, block))
                            .collect()
                    }),
            ),
        }
    }

    /// The field of the group's title typed in, over the title it changes: where `rows` has it
    /// ([`label_rows`]), else above the group; at every zoom, never smaller than [`TYPED_LEAST`].
    fn typed_title(
        &self,
        camera: Camera,
        rows: &HashMap<usize, Option<f32>>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let typing = (self.edits.typing.as_ref()).filter(|typing| typing.what == Typed::Title)?;
        let card = self.file.cards.iter().find(|card| card.id == typing.id)?;
        let font = cx.global::<Config>().font_size;
        let size = canvas_text::size(font, camera.zoom).max(TYPED_LEAST);
        let line = size * canvas_text::LABEL_LINE;
        let area = camera.on_screen(card.area);
        let row = rows.get(&card.index).copied().flatten();
        let top = row.map_or(area.y - line, |row| area.y + row * camera.zoom);
        let typed_at = self.caption_drawn.clone();
        let field = div()
            .absolute()
            .left(px(area.x))
            .top(px(top))
            .w(px(area.width.max(TITLE_MIN)))
            .h(px(line))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_left()
            .text_size(px(size))
            .line_height(px(line))
            .text_color(card.tint.map_or(p.mute, |t| tint(p, t)))
            .bg(p.bg)
            .key_context("CanvasCard")
            .on_action(cx.listener(|this, _: &StopTyping, _, cx| this.stop_typing(cx)))
            .on_action(cx.listener(|this, _: &WriteCard, _, cx| this.save(cx)))
            .child(typing.field.clone())
            .child(
                canvas(
                    move |bounds, _, _| typed_at.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        let field = render::scaled(size / font, field).placing(self.stands.at(area.x, top));
        Some(field.into_any_element())
    }

    /// How large a caption's text is on screen, and how high its line, at the board's text
    /// size `font`.
    fn caption_size(camera: Camera, font: f32) -> (f32, f32) {
        let size = canvas_text::size(font, camera.zoom) * canvas_caption::SIZE;
        (size, size * 1.4)
    }

    /// The image card whose caption was last drawn at `position`, in the window: where its text
    /// is, or its field ([`caption_at`]).
    fn caption_under(&self, position: Point<Pixels>) -> Option<String> {
        let drawn = self.captions_drawn.borrow();
        caption_at(&drawn, f32::from(position.x), f32::from(position.y))
    }

    /// The captions under the image cards `shown`, in their cards' ink, cut by GPUI at their
    /// width; the one typed in, even blank, as its field, one line high and cut at the same
    /// width. Where each is drawn goes to [`CanvasView::captions_drawn`].
    fn captions(
        &self,
        shown: &[&Card],
        camera: Camera,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.caption_drawn.set(None);
        self.captions_drawn.borrow_mut().clear();
        let typed = (self.edits.typing.as_ref()).filter(|typing| typing.what == Typed::Caption);
        let (size, line) = Self::caption_size(camera, cx.global::<Config>().font_size);
        let mut out = Vec::new();
        for card in shown {
            let field = typed.filter(|typing| typing.id == card.id);
            if (card.caption.is_none() && field.is_none()) || !self.shows_image(card) {
                continue;
            }
            let (area, opacity) = self.changes.risen(&card.id, camera.on_screen(card.area));
            let at = caption_spot(area, camera.zoom, line);
            let ink = card.tint.map_or(p.mute, |t| tint(p, t));
            let place = div()
                .absolute()
                .left(px(at.x))
                .top(px(at.y))
                .w(px(at.width))
                .text_size(px(size))
                .line_height(px(line))
                .text_color(ink)
                .text_center();
            let (drawn, id) = (self.captions_drawn.clone(), card.id.clone());
            let placing = match field {
                Some(_) => self.stands.at(at.x, at.y),
                None => {
                    let middle = at.x + at.width / 2.;
                    Placing::of(self.stands.board.clone(), move |text| {
                        point(px(middle) - text.width / 2., px(at.y))
                    })
                }
            };
            let element = match field {
                Some(typing) => {
                    let typed_at = self.caption_drawn.clone();
                    // Laid out from its left, as a label's field: its caret is placed so. One
                    // line, never wrapped, cut at the card's width: a long caption, or one with
                    // line breaks, lies over no card below; what is past them is kept, unseen.
                    place
                        .h(px(line))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_left()
                        .key_context("CanvasCard")
                        .on_action(cx.listener(|this, _: &StopTyping, _, cx| this.stop_typing(cx)))
                        .on_action(cx.listener(|this, _: &WriteCard, _, cx| this.save(cx)))
                        .child(typing.field.clone())
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    typed_at.set(Some(bounds));
                                    drawn.borrow_mut().push((id, spot(bounds)));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        )
                        .into_any_element()
                }
                // Its text as wide as it is, centred: beside it, the pointer is on what lies
                // below, a card or an edge.
                None => place
                    .h(px(line))
                    .opacity(opacity)
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .relative()
                            .min_w_0()
                            .max_w(px(at.width))
                            .h(px(line))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(
                                words(card.caption.clone().unwrap_or_default())
                                    .across(Some(card.area.width)),
                            )
                            .child(
                                canvas(
                                    move |bounds, _, _| drawn.borrow_mut().push((id, spot(bounds))),
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full(),
                            ),
                    )
                    .into_any_element(),
            };
            let element = render::scaled(camera.zoom, element).placing(placing);
            out.push(element.into_any_element());
        }
        out
    }
}

/// Where the caption of a card at `area` on screen is drawn, `line` high, at `zoom`.
fn caption_spot(area: Area, zoom: f32, line: f32) -> Spot {
    let card = Spot {
        x: area.x,
        y: area.y,
        width: area.width,
        height: area.height,
    };
    Spot::under(card, zoom, line)
}

/// Where captions keep where they were drawn, in the window, by their card's id, in the order
/// painted.
type Captions = Rc<RefCell<Vec<(String, Spot)>>>;

/// `bounds` in the window, as a [`Spot`].
fn spot(bounds: Bounds<Pixels>) -> Spot {
    Spot {
        x: f32::from(bounds.origin.x),
        y: f32::from(bounds.origin.y),
        width: f32::from(bounds.size.width),
        height: f32::from(bounds.size.height),
    }
}

/// The card whose caption lies at the window's point (`x`, `y`), from where the captions were
/// last drawn (`drawn`, in the order painted): the last painted there, the topmost. A caption
/// lies where its text is drawn, as wide as it, never across its card's whole width.
fn caption_at(drawn: &[(String, Spot)], x: f32, y: f32) -> Option<String> {
    drawn
        .iter()
        .rev()
        .find(|(_, at)| at.contains(x, y))
        .map(|(id, _)| id.clone())
}

/// What a press is on, `caption` (the card whose caption it is on) taken for that card: drawn
/// above the cards, a caption hides the card below its own. A handle of the card selected alone
/// stays its handle.
fn with_caption(hit: Hit, caption: Option<String>) -> Hit {
    match (hit, caption) {
        (hit @ Hit::Handle(..), _) | (hit, None) => hit,
        (_, Some(id)) => Hit::Card(id),
    }
}

/// Whether an edge may be found under the pointer on `pointed` ([`with_caption`]): only where
/// no card, handle nor caption is, on empty space or a group's background. The hover and the
/// press ask it alike.
fn finds_edges(pointed: &Hit) -> bool {
    matches!(pointed, Hit::Group(_) | Hit::Empty)
}

/// What `Enter` types in, nothing held nor typed: the label of the edge selected (`edge`), else
/// the text of the card selected alone (`alone`), or its caption when it is a file card that
/// `shows_image` says shows its image; nothing on any other card.
fn typed_on_enter(
    cards: &[Card],
    edge: Option<&str>,
    alone: Option<&str>,
    shows_image: impl Fn(&Card) -> bool,
) -> Option<(Typed, String)> {
    if let Some(id) = edge {
        return Some((Typed::Label, id.to_string()));
    }
    let card = cards.iter().find(|card| Some(card.id.as_str()) == alone)?;
    match card.kind {
        CardKind::Text(_) => Some((Typed::Text, card.id.clone())),
        CardKind::File(_) if shows_image(card) => Some((Typed::Caption, card.id.clone())),
        _ => None,
    }
}

/// A new text card, empty, at its default size, its middle at the canvas's point (`x`, `y`):
/// where a double click asked for it.
pub fn new_card(canvas: &Canvas, x: f32, y: f32) -> Node {
    let (width, height) = model::default_size(NodeKind::Text, Some(""));
    let rect = Rect {
        x: (f64::from(x) - width / 2.).round(),
        y: (f64::from(y) - height / 2.).round(),
        width,
        height,
    };
    Node::new_text(&canvas.new_id(), "", rect)
}

/// The operation that gives the card `id` of `canvas` the text `text`: none when it has it.
fn typing_ops(canvas: &Canvas, id: &str, text: &str) -> Vec<Op> {
    Op::set_text(canvas, id, text).into_iter().collect()
}

/// The operations that set what the keys typed, `now` the canvas's text, `shown` the field's
/// before the keys: from `shown` when the two differ. A write's conflict left the disk's text
/// in the canvas while what was typed waited; what is typed next, replayed on it, must not
/// take it over unsaid.
fn rebased(mut ops: Vec<Op>, now: &str, shown: &str, what: Typed) -> Vec<Op> {
    if now == shown {
        return ops;
    }
    // As `labelling` gives a label, `selecting::titling` a title and `canvas_caption::set` a
    // caption: none when it says nothing.
    let base = match what {
        Typed::Label | Typed::Title => (!shown.trim().is_empty()).then(|| shown.into()),
        Typed::Caption => canvas_caption::stored(shown).map(Into::into),
        Typed::Text => Some(shown.into()),
    };
    for op in &mut ops {
        if let Op::Set { fields, .. } = op {
            for field in fields {
                field.base.clone_from(&base);
            }
        }
    }
    ops
}

/// Whether a text typed in the card `id` waits in `pending` to be written.
fn text_waits(pending: &[Op], id: &str) -> bool {
    field_waits(pending, Target::Node, id, "text")
}

/// Whether a label typed for the edge `id` waits in `pending` to be written.
fn label_waits(pending: &[Op], id: &str) -> bool {
    field_waits(pending, Target::Edge, id, "label")
}

/// Whether a caption typed for the card `id` waits in `pending` to be written.
fn caption_waits(pending: &[Op], id: &str) -> bool {
    field_waits(pending, Target::Node, id, canvas_caption::FIELD)
}

/// Whether a title typed for the group `id` waits in `pending` to be written.
fn title_waits(pending: &[Op], id: &str) -> bool {
    field_waits(pending, Target::Node, id, "label")
}

fn field_waits(pending: &[Op], target: Target, id: &str, key: &str) -> bool {
    pending.iter().any(|op| {
        matches!(op, Op::Set { target: set_target, id: set, fields }
            if *set_target == target && set == id && fields.iter().any(|field| field.key == key))
    })
}

/// A corner of a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    fn left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    fn top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }

    /// Where it is on `area`.
    fn of(self, area: Area) -> (f32, f32) {
        (
            if self.left() {
                area.x
            } else {
                area.x + area.width
            },
            if self.top() {
                area.y
            } else {
                area.y + area.height
            },
        )
    }
}

/// What a press on the board is on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Hit {
    /// A handle of the card selected alone.
    Handle(String, Corner),
    /// A card, or a group's label.
    Card(String),
    /// A group's background: a drag there pans, unless the group is selected.
    Group(String),
    Empty,
}

/// What a press at the board's point (`x`, `y`) is on: a handle of the card selected alone
/// (`alone`), the topmost card that is not a group, a group's label (`label` high on screen,
/// above it), a group's background, or nothing. A card without an id is never selected.
fn hit(cards: &[Card], camera: Camera, label: f32, alone: Option<&str>, x: f32, y: f32) -> Hit {
    if let Some(id) = alone
        && let Some(card) = cards.iter().find(|card| card.id == id)
        && let Some(corner) = handle_at(camera.on_screen(card.area), x, y)
    {
        return Hit::Handle(id.into(), corner);
    }
    let (at_x, at_y) = camera.to_canvas(x, y);
    let named = || cards.iter().rev().filter(|card| !card.id.is_empty());
    let group = |card: &&Card| matches!(card.kind, CardKind::Group);
    if let Some(card) = named()
        .filter(|card| !group(card))
        .find(|card| card.area.contains(at_x, at_y))
    {
        return Hit::Card(card.id.clone());
    }
    let labelled = |card: &&Card| {
        let area = camera.on_screen(card.area);
        let title = Area {
            y: area.y - label,
            height: label,
            ..area
        };
        label > 0. && title.contains(x, y)
    };
    if let Some(card) = named().filter(group).find(labelled) {
        return Hit::Card(card.id.clone());
    }
    named()
        .filter(group)
        .find(|card| card.area.contains(at_x, at_y))
        .map_or(Hit::Empty, |card| Hit::Group(card.id.clone()))
}

/// Whether a card this large on screen has handles: a small one is all handles otherwise, and
/// could not be moved.
fn handles_shown(area: Area) -> bool {
    area.width >= 3. * HANDLE && area.height >= 3. * HANDLE
}

/// The handle of a card at `area` on screen that the screen's point (`x`, `y`) is on.
fn handle_at(area: Area, x: f32, y: f32) -> Option<Corner> {
    if !handles_shown(area) {
        return None;
    }
    Corner::ALL.into_iter().find(|corner| {
        let (at_x, at_y) = corner.of(area);
        (x - at_x).abs() <= REACH && (y - at_y).abs() <= REACH
    })
}

/// The square of a handle, on screen.
fn handle(corner: Corner, area: Area) -> Area {
    let (x, y) = corner.of(area);
    Area {
        x: x - HANDLE / 2.,
        y: y - HANDLE / 2.,
        width: HANDLE,
        height: HANDLE,
    }
}

/// Whether the pointer went far enough from where it was pressed to drag.
fn far(delta: Point<Pixels>) -> bool {
    f32::from(delta.x).hypot(f32::from(delta.y)) > SLOP
}

/// The cards a drag of the cards `ids` moves, from where they are: them, and what lies wholly
/// inside a group among them, each once.
#[cfg(test)]
fn carried(cards: &[Card], ids: &[String]) -> Vec<(String, Area)> {
    carried_at(cards, ids, |card| card.area)
}

/// [`carried`], with each card taken at `at`'s area for it.
fn carried_at(cards: &[Card], ids: &[String], at: impl Fn(&Card) -> Area) -> Vec<(String, Area)> {
    let within = |inner: Area, outer: Area| {
        inner.x >= outer.x
            && inner.y >= outer.y
            && inner.x + inner.width <= outer.x + outer.width
            && inner.y + inner.height <= outer.y + outer.height
    };
    let mut seen = HashSet::new();
    let mut held = Vec::new();
    for id in ids {
        let Some(card) = cards.iter().find(|card| card.id == *id) else {
            continue;
        };
        let inside: Vec<&Card> = match card.kind {
            CardKind::Group => cards
                .iter()
                .filter(|inner| !inner.id.is_empty() && within(at(inner), at(card)))
                .collect(),
            _ => Vec::new(),
        };
        for card in std::iter::once(card).chain(inside) {
            if seen.insert(card.id.as_str()) {
                held.push((card.id.clone(), at(card)));
            }
        }
    }
    held
}

/// How far a drag by (`dx`, `dy`) moves cards held by the card at `anchor`: so that it lands
/// on the grid when it `snaps` (Alt not held), else as far as the pointer went.
fn dragged_by(anchor: (f32, f32), dx: f32, dy: f32, snaps: bool) -> (f32, f32) {
    match snaps {
        true => grid::snapped_by(anchor, dx, dy),
        false => (dx, dy),
    }
}

/// How far a nudge toward (`dx`, `dy`), each -1, 0 or 1, moves cards whose first is at
/// `anchor`: on the grid when it `snaps`, to its next line or five lines on when `far`, else
/// [`NUDGE`] or [`NUDGE_FAR`].
fn nudged(anchor: Area, dx: i32, dy: i32, far: bool, snaps: bool) -> (f32, f32) {
    if snaps {
        let steps = if far { grid::STRONG as i32 } else { 1 };
        let by = |at: f32, d: i32| grid::stepped(at, d * steps) - at;
        (by(anchor.x, dx), by(anchor.y, dy))
    } else {
        let step = if far { NUDGE_FAR } else { NUDGE };
        (dx as f32 * step, dy as f32 * step)
    }
}

/// `area` moved by (`dx`, `dy`), its place rounded to the pixel as the file keeps it.
fn moved(area: Area, dx: f32, dy: f32) -> Area {
    Area {
        x: (area.x + dx).round(),
        y: (area.y + dy).round(),
        ..area
    }
}

/// `start` resized by its `corner` dragged by (`dx`, `dy`): the opposite corner stays, the
/// edges dragged rounded to the pixel, or put on the grid when it `snaps`, never smaller than
/// [`MIN_SIZE`] (or than it was).
fn resized(start: Area, corner: Corner, dx: f32, dy: f32, snaps: bool) -> Area {
    let (least_width, least_height) = (MIN_SIZE.min(start.width), MIN_SIZE.min(start.height));
    let (mut left, mut right) = (start.x, start.x + start.width);
    let (mut top, mut bottom) = (start.y, start.y + start.height);
    let put = |edge: f32| match snaps {
        true => grid::on_grid(edge),
        false => edge.round(),
    };
    if corner.left() {
        left = put(left + dx).min(right - least_width);
    } else {
        right = put(right + dx).max(left + least_width);
    }
    if corner.top() {
        top = put(top + dy).min(bottom - least_height);
    } else {
        bottom = put(bottom + dy).max(top + least_height);
    }
    Area {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

/// The operations that put each node of `to` at its area, from where `canvas` has it: a move
/// when its place changes, a resize when its size does.
fn placing(canvas: &Canvas, to: &[(String, Area)]) -> Vec<Op> {
    // A coordinate left as it was keeps the file's own number, which an f32 may not hold.
    let keep = |now: f64, to: f32| {
        if now as f32 == to { now } else { f64::from(to) }
    };
    let mut ops = Vec::new();
    for (id, area) in to {
        let Some(now) = canvas.node(id).and_then(|node| node.rect()) else {
            continue;
        };
        ops.extend(Op::move_node(
            canvas,
            id,
            keep(now.x, area.x),
            keep(now.y, area.y),
        ));
        ops.extend(Op::resize_node(
            canvas,
            id,
            keep(now.width, area.width),
            keep(now.height, area.height),
        ));
    }
    ops
}

/// Strokes by id, each with a place.
type Places = Vec<(String, (f64, f64))>;

/// Where a stroke at `place` goes, moved by `by`: to the pixel, as a card's place is kept.
fn stroke_moved((x, y): (f64, f64), by: (f32, f32)) -> (f64, f64) {
    ((x + f64::from(by.0)).round(), (y + f64::from(by.1)).round())
}

/// The operations that put each stroke of `to` at its place, from where `canvas` has it.
fn stroke_placing(canvas: &Canvas, to: &[(String, (f64, f64))]) -> Vec<Op> {
    to.iter()
        .filter_map(|(id, (x, y))| Op::move_stroke(canvas, id, *x, *y))
        .collect()
}

/// The operations that delete the nodes `ids` of `canvas` with their edges, and the strokes
/// among them, each made against the canvas the ones before it leave, as [`Board::edit_all`]
/// wants them: an edge between two of them is deleted once.
fn deleting(canvas: &Canvas, ids: &[String]) -> Vec<Op> {
    let mut left = canvas.clone();
    ids.iter()
        .filter_map(|id| {
            let op = Op::delete_node(&left, id).or_else(|| Op::delete_stroke(&left, id))?;
            op.apply(&mut left, &mut Report::default());
            Some(op)
        })
        .collect()
}

/// A card's border on screen at `zoom`: thicker when it changed, so that it shows from afar.
fn edge_width(zoom: f32, changed: bool) -> f32 {
    if changed {
        (3. * zoom).max(2.)
    } else {
        (2. * zoom).max(1.)
    }
}

/// The grid, below everything else, painted in one element: the levels [`grid::levels`] draws
/// at the camera's zoom, as dots where their lines cross or as lines, each a pixel wide on
/// screen whatever the zoom; a fine dot or line under a strong one is left to it.
fn grid_layer(camera: Camera, kind: Grid, p: &Palette, line: Hsla) -> Option<AnyElement> {
    let levels = grid::levels(camera.zoom);
    if kind == Grid::None || levels.is_empty() {
        return None;
    }
    let bg = p.bg;
    let (fine, strong) = grid_inks(p, line);
    let element = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let (left, top) = camera.to_canvas(0., 0.);
            let (right, bottom) = camera.to_canvas(width, height);
            let scale = window.scale_factor();
            // On the device's pixels: a line between two of them would be drawn blurred.
            let pixel = |at: f32| (at * scale).round() / scale;
            let strong_step = grid::STEP * grid::STRONG as f32;
            for level in &levels {
                let ink = mix(bg, if level.strong { strong } else { fine }, level.shown);
                let under_strong = |at: f32| {
                    !level.strong
                        && levels.iter().any(|l| l.strong)
                        && (at / strong_step).round() * strong_step == at
                };
                let lines = |from: f32, to: f32| {
                    let (first, last) = ((from / level.step).ceil(), (to / level.step).floor());
                    (first as i64..=last as i64).map(|i| i as f32 * level.step)
                };
                let to_x = |x: f32| pixel(camera.to_screen(x, 0.).0);
                let to_y = |y: f32| pixel(camera.to_screen(0., y).1);
                let at = |x: f32, y: f32, w: f32, h: f32| {
                    Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)))
                };
                match kind {
                    Grid::Lines => {
                        let line = 1. / scale.max(1.);
                        for x in lines(left, right).filter(|x| !under_strong(*x)) {
                            window.paint_quad(fill(at(to_x(x), 0., line, height), ink));
                        }
                        for y in lines(top, bottom).filter(|y| !under_strong(*y)) {
                            window.paint_quad(fill(at(0., to_y(y), width, line), ink));
                        }
                    }
                    Grid::Dots => {
                        let dot = if level.strong { 2.5 } else { 1.5 };
                        let ys: Vec<f32> = lines(top, bottom).collect();
                        for x in lines(left, right) {
                            for &y in &ys {
                                if under_strong(x) && under_strong(y) {
                                    continue;
                                }
                                let (sx, sy) = (to_x(x) - dot / 2., to_y(y) - dot / 2.);
                                window.paint_quad(
                                    fill(at(sx, sy, dot, dot), ink).corner_radii(px(dot / 2.)),
                                );
                            }
                        }
                    }
                    Grid::None => {}
                }
            }
        },
    )
    .absolute()
    .size_full();
    Some(element.into_any_element())
}

/// The outline of a card, a group or a link with no colour of its own: the theme's strong border,
/// moved toward the ink until it stands out of the board by [`OUTLINE_CONTRAST`]. An empty card
/// is told from the board by its outline alone, the fill a step above the board's.
fn card_line(p: &Palette) -> Hsla {
    readable(p.line2, p.bg, OUTLINE_CONTRAST)
}

/// The grid's inks, a step and a strong one: from the board's background toward its muted text,
/// and halved toward the background while they would stand out of it as much as a card's
/// outline `line` does, so that a card is never lost among the dots.
fn grid_inks(p: &Palette, line: Hsla) -> (Hsla, Hsla) {
    let most = contrast(line, p.bg);
    let quieter = |share: f32| {
        std::iter::successors(Some(mix(p.bg, p.mute, share)), |&ink| {
            Some(mix(p.bg, ink, 0.5))
        })
        .take(8)
        .find(|&ink| contrast(ink, p.bg) < most)
        .unwrap_or(p.bg)
    };
    (quieter(GRID_INK), quieter(GRID_STRONG_INK))
}

/// `div` set at `area` of the board.
fn placed(div: Stateful<Div>, area: Area) -> Stateful<Div> {
    div.absolute()
        .left(px(area.x))
        .top(px(area.y))
        .w(px(area.width))
        .h(px(area.height))
}

/// Where the labels of the groups among `shown` are drawn ([`canvas_text::label_rows`]), by
/// their card's index, for the board's text size `font`.
fn label_rows(shown: &[&Card], font: f32) -> HashMap<usize, Option<f32>> {
    let groups: Vec<&Card> = shown
        .iter()
        .copied()
        .filter(|card| matches!(card.kind, CardKind::Group))
        .collect();
    let areas: Vec<Area> = groups.iter().map(|card| card.area).collect();
    let rows = canvas_text::label_rows(&areas, canvas_text::LABEL_LINE * font);
    groups.iter().map(|card| card.index).zip(rows).collect()
}

/// How round `card`'s corners are on screen at `zoom`, at every detail.
fn corner(card: &Card, zoom: f32) -> f32 {
    match card.kind {
        CardKind::Group => GROUP_RADIUS * zoom,
        _ => CARD_RADIUS * zoom,
    }
}

/// The space either side of a card's text, at zoom 1.
const BODY_PAD: f32 = 20.;
/// The space above it, `py_4`.
const BODY_TOP: f32 = 16.;

/// Where the texts of the board's cards are, exactly ([`crate::zoom_place`]).
#[derive(Default)]
pub(crate) struct Stands {
    board: Origin,
    /// The places at zoom 1 of each body drawn: a ghost's or a card's, by its rank.
    kept: RefCell<HashMap<(bool, usize), Kept>>,
    /// What they were laid out with at the last frame, and whether it was seen from afar.
    basis: RefCell<Option<(Basis, bool)>>,
    /// How many more letters their pictures may hold.
    budget: Rc<Budget>,
}

/// All that a card shows, but what every card is drawn from ([`Basis`]): its Markdown, or its
/// file's, as parsed, the blocks of it shown, and what else the card says.
#[derive(Clone, Default)]
pub(crate) struct Content {
    doc: Option<Arc<Document>>,
    blocks: std::ops::Range<usize>,
    says: String,
}

impl Content {
    /// A card's own Markdown.
    pub(crate) fn text(doc: &Arc<Document>) -> Self {
        Self {
            doc: Some(doc.clone()),
            blocks: 0..doc.blocks.len(),
            says: String::new(),
        }
    }

    /// Whether it is `doc` parsed that time, not only the same text.
    fn is_of(&self, doc: &Arc<Document>) -> bool {
        self.doc.as_ref().is_some_and(|of| Arc::ptr_eq(of, doc))
    }

    fn is(&self, other: &Self) -> bool {
        let same = match &other.doc {
            Some(doc) => self.is_of(doc),
            None => self.doc.is_none(),
        };
        same && self.blocks == other.blocks && self.says == other.says
    }

    fn redrawn(&self) -> render::Redrawn {
        match &self.doc {
            Some(doc) => render::redrawn(&doc.blocks[self.blocks.clone()]),
            None => render::Redrawn {
                whole: true,
                images: false,
            },
        }
    }
}

/// The places of a body, kept while it is the same: what it shows, and its card's width and
/// height. `None` for what may show something else at any frame.
#[derive(Default)]
struct Kept {
    of: Option<(Content, f32, f32)>,
    /// With what it shows, to be painted from afar as it is.
    places: zoom_place::Places,
    /// What a picture of it holds.
    redrawn: render::Redrawn,
    /// It was laid out with something else than what the board is drawn with now.
    stale: bool,
    /// Whether the last frame drew it.
    seen: bool,
}

/// All that a card is drawn from, but what it shows and its size.
struct Basis {
    config: Config,
    palette: Palette,
    /// What the search looks for: its places in a text are drawn apart.
    query: Option<String>,
    changes: Option<Arc<BoardChanges>>,
    /// [`render::Drawn::stamp`].
    drawn: u64,
    scale: f32,
}

impl Basis {
    fn is(&self, other: &Self) -> bool {
        let changes = match (&self.changes, &other.changes) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            (one, other) => one.is_none() && other.is_none(),
        };
        changes
            && self.config == other.config
            && self.palette == other.palette
            && self.query == other.query
            && self.drawn == other.drawn
            && self.scale == other.scale
    }
}

/// Where a card's body stands.
pub(crate) enum Stand {
    /// At that corner of the board, its texts where these places have them; from afar, painted
    /// from its picture, kept within the budget, when it may be.
    Read(
        Origin,
        Point<Pixels>,
        zoom_place::Places,
        Option<Rc<Budget>>,
    ),
    /// The field its text is typed in, one text whose place is known.
    Typed(Placing),
}

impl Stands {
    /// A frame of the board begins, of these `cards`, drawn with `basis`, seen `afar` or not. At
    /// rest, what a card shows may have changed: it is laid out again at zoom 1, but for the
    /// cards seen from afar when nothing they are laid out from did. Through a gesture none is, but
    /// the picture of a card is let go of as soon as it shows something else, and a card with an
    /// image is laid out again as the image becomes a box, or is drawn.
    fn frame(&self, basis: Basis, afar: bool, resting: bool, cards: &[Card]) {
        let mut last = self.basis.borrow_mut();
        let same = last.as_ref().is_some_and(|(last, _)| last.is(&basis));
        let was = last.as_ref().is_some_and(|(_, was)| *was);
        let still = same && afar && was;
        *last = Some((basis, afar));
        let crowded = self.budget.refused.take();
        let mut letters = 0;
        self.kept.borrow_mut().retain(|(ghost, ix), kept| {
            let there = match &kept.of {
                Some((of, ..)) if !*ghost => {
                    let card = cards.binary_search_by_key(ix, |card| card.index);
                    // What another card shows is compared as it is drawn ([`Stands::stand`]).
                    card.is_ok_and(|at| match &cards[at].kind {
                        CardKind::Text(doc) => of.is_of(doc),
                        CardKind::Group => false,
                        CardKind::File(_) | CardKind::Link | CardKind::Other => true,
                    })
                }
                Some(_) => same,
                None => !resting,
            };
            if !there {
                return false;
            }
            let seen = std::mem::take(&mut kept.seen);
            if !same || (crowded && !seen) {
                kept.places.forget_picture();
                kept.stale = true;
            }
            if kept.redrawn.images && afar != was {
                kept.places.forget_picture();
                kept.places.forget();
            }
            if resting && (kept.stale || !still) {
                kept.places.forget();
                kept.stale = false;
            }
            letters += kept.places.picture().map_or(0, |picture| picture.letters);
            true
        });
        let left = zoom_picture::MOST_LETTERS.saturating_sub(letters);
        self.budget.left.set(left);
    }

    /// The pictures kept.
    #[cfg(test)]
    fn pictures(&self) -> Vec<std::rc::Weak<zoom_picture::Picture>> {
        let kept = self.kept.borrow();
        let pictures = kept.values().filter_map(|kept| kept.places.picture());
        pictures.map(|picture| Rc::downgrade(&picture)).collect()
    }

    /// The body `which`, its corner `at` on the board; `shown`, all it shows when that is known, of
    /// a card at `area` of the canvas; `plain`, without marks of what changed in it.
    pub(crate) fn stand(
        &self,
        which: (bool, usize),
        at: (f32, f32),
        shown: Option<Content>,
        area: Area,
        plain: bool,
    ) -> Stand {
        let mut kept = self.kept.borrow_mut();
        let kept = kept.entry(which).or_default();
        let same = match (&kept.of, &shown) {
            (Some((of, width, height)), Some(shown)) => {
                of.is(shown) && (*width, *height) == (area.width, area.height)
            }
            (of, shown) => of.is_none() && shown.is_none(),
        };
        if !same {
            *kept = Kept {
                redrawn: shown.as_ref().map(Content::redrawn).unwrap_or_default(),
                of: shown.map(|shown| (shown, area.width, area.height)),
                ..Kept::default()
            };
        }
        kept.seen = true;
        // Close up, an image is drawn, not a box.
        let afar = self.basis.borrow().as_ref().is_some_and(|(_, afar)| *afar);
        let noted = plain && kept.redrawn.whole && (afar || !kept.redrawn.images);
        let budget = noted.then(|| self.budget.clone());
        let (board, places) = (self.board.clone(), kept.places.clone());
        Stand::Read(board, point(px(at.0), px(at.1)), places, budget)
    }

    fn typed(&self, at: (f32, f32), zoom: f32) -> Stand {
        Stand::Typed(self.at(at.0 + BODY_PAD * zoom, at.1 + BODY_TOP * zoom))
    }

    /// One text alone, its corner at (`x`, `y`) on the board.
    fn at(&self, x: f32, y: f32) -> Placing {
        Placing::of(self.board.clone(), move |_| point(px(x), px(y)))
    }

    /// The text of an edge's label, in the middle of the box [`label`] draws, which is `least` of
    /// the canvas's pixels wide inside.
    fn label(&self, place: &EdgeLabel, camera: Camera, least: f32) -> Placing {
        let (x, y) = camera.to_screen(place.at.x, place.at.y);
        let pad = 2. * canvas_text::LABEL_PAD_Y * camera.zoom;
        let most = match place.cut {
            true => canvas_text::LABEL_HEIGHT * camera.zoom - pad,
            false => f32::INFINITY,
        };
        let least = least * camera.zoom;
        Placing::of(self.board.clone(), move |text| {
            let (wide, high) = (f32::from(text.width), f32::from(text.height));
            point(px(x - wide.max(least) / 2.), px(y - high.min(most) / 2.))
        })
    }
}

/// How wide the text of a card at `area` may be, in the canvas's pixels: its lines break for it
/// ([`Ctx::across`]), not for what GPUI rounds it to on screen.
pub(crate) fn body_room(area: Area) -> Option<f32> {
    Some((area.width - 2. * BODY_PAD).max(1.))
}

/// A card's body: its text laid out in `area`, the card's in the canvas's pixels, at the
/// board's zoom ([`canvas_text::body`]), with the room around it and the text's size and line, all from
/// the board's text size times the zoom, never a size of its own on screen. Every card's text
/// goes through it, at every zoom: a text card's Markdown, a file card's, a link
/// card's, a deleted card's ghost; on the board as on a canvas embedded in a page. `draw` draws
/// what it holds at the zoom of the `Ctx` it is given: the board's, and zoom 1, never seen, to read
/// where its texts are when `stand` does not know yet.
pub(crate) fn card_body<H: Host>(
    ctx: &Ctx<H>,
    area: Area,
    stand: Stand,
    draw: impl Fn(&Ctx<H>) -> Div,
) -> AnyElement {
    let zoom = ctx.zoom;
    if let Stand::Read(board, at, places, Some(_)) = &stand
        && ctx.boxes
        && !is_laid_out()
        && let Some(picture) = places.picture()
    {
        let (board, at) = (board.clone(), *at);
        let laid = canvas_text::body(area.width, area.height, zoom);
        let laid = size(px(laid.width), px(laid.height));
        return render::pictured(ctx, picture, move || board.get() + at, laid);
    }
    let body = |ctx: &Ctx<H>| {
        let laid = canvas_text::body(area.width, area.height, ctx.zoom);
        render::scaled(
            ctx.zoom,
            draw(ctx)
                .w(px(laid.width))
                .h(px(laid.height))
                .px(ctx.px(BODY_PAD))
                .py_4()
                .flex()
                .flex_col()
                .gap_2()
                .text_size(ctx.size(1.))
                .line_height(ctx.line_height(render::LINE)),
        )
    };
    ctx.on_a_card();
    let drawn = body(ctx);
    let placing = match stand {
        Stand::Typed(placing) => placing,
        Stand::Read(board, at, places, budget) => {
            // One kept shows the same still.
            let budget = budget.filter(|_| places.picture().is_none());
            let first = places.are_new().then(|| {
                let mut ctx = ctx.at_zoom_1();
                ctx.noting = budget.is_some();
                let first = body(&ctx).named("at zoom 1");
                first.into_any_element()
            });
            Placing::body(board, at, places, first, budget)
        }
    };
    drawn.placing(placing).into_any_element()
}

/// Whether every card is laid out, none painted from its picture: in a test that compares them.
#[cfg(test)]
fn is_laid_out() -> bool {
    zoom_picture::LAID_OUT.get()
}

#[cfg(not(test))]
fn is_laid_out() -> bool {
    false
}

/// A group's outline, on screen, drawn by hand: as a clean one's border.
const GROUP_LINE: f32 = 1.;

/// How a card's box is outlined and filled: its border's colour and width, its background, and
/// how round its corners are, on screen.
struct Look {
    border: Hsla,
    fill: Hsla,
    width: f32,
    radius: f32,
}

/// A card's box `frame` dressed as `look` has it: by its border and background, or by hand when
/// `sketch` draws it from the shapes kept with it, its background filled as the box's first
/// child. The outline drawn by hand, to go last, above what it holds.
fn dressed<E: Styled + ParentElement>(
    frame: E,
    look: Look,
    sketch: Option<(&CardSketch, &Sketches)>,
) -> (E, Option<AnyElement>) {
    match sketch {
        Some((sketch, sketches)) => (
            frame.child(sketch.layer(sketches, Part::Fill, look.fill)),
            Some(sketch.layer(sketches, Part::Stroke, look.border)),
        ),
        None => (
            frame
                .rounded(px(look.radius))
                .border(px(look.width))
                .border_color(look.border)
                .bg(look.fill),
            None,
        ),
    }
}

/// Where an image `picture` is drawn in `area`: as large as it fits, its aspect kept, centred.
pub fn contained(area: Area, picture: Picture) -> Area {
    if !(picture.width > 0. && picture.height > 0.) {
        return area;
    }
    let scale = (area.width / picture.width).min(area.height / picture.height);
    let (width, height) = (picture.width * scale, picture.height * scale);
    Area {
        x: area.x + (area.width - width) / 2.,
        y: area.y + (area.height - height) / 2.,
        width,
        height,
    }
}

/// The image a file card or a group's background draws of its file, read as `preview`: only the
/// bytes of one read and checked as an image; never a path GPUI would read whatever it is by
/// then (`/dev/zero`, a pipe).
fn drawn(preview: Option<&Preview>) -> Option<(Picture, &Arc<Image>)> {
    match preview {
        Some(Preview::Image(picture, image, _)) => Some((*picture, image)),
        _ => None,
    }
}

/// The frames an image card plays of its file, read as `preview`: an animated gif's or webp's,
/// decoded from the bytes read and checked.
fn played(preview: Option<&Preview>) -> Option<&Arc<RenderImage>> {
    match preview {
        Some(Preview::Image(_, _, frames)) => frames.as_ref(),
        _ => None,
    }
}

/// What the image read as `preview` takes of the room a canvas's images have: its bytes, and an
/// animation's frames decoded, which take far more.
fn room_taken(preview: Option<&Preview>) -> u64 {
    match preview {
        Some(Preview::Image(_, image, frames)) => taken_by(image, frames.as_deref()),
        _ => 0,
    }
}

/// What an image of the bytes `image` takes of the room, its animation's `frames` with them.
fn taken_by(image: &Image, frames: Option<&RenderImage>) -> u64 {
    image.bytes().len() as u64 + frames.map_or(0, crate::animation::size)
}

/// The animations the cards `shown` draw at the full detail, their files read into `files`, each
/// with whether it plays ([`playing::plays`]) on a board `board` wide and high seen by `camera`,
/// with `motion` or without: an image card's, where its box lies; a Markdown card's, at its own
/// size times the zoom, no wider than its card, where its card lies (where in the card is known only
/// once it is laid out).
fn animations(
    shown: &[&Card],
    files: &Files,
    camera: Camera,
    board: (f32, f32),
    motion: bool,
) -> Vec<Playable> {
    let mut wanted = Vec::new();
    for card in shown {
        let area = camera.on_screen(card.area);
        let blocks = match &card.kind {
            CardKind::Text(doc) => &doc.blocks[..],
            CardKind::File(file) => match files.preview(file) {
                Some(Preview::Image(picture, _, Some(frames))) => {
                    let at = image_box(area, edge_width(camera.zoom, false), *picture);
                    let at = Area {
                        x: area.x + at.x,
                        y: area.y + at.y,
                        ..at
                    };
                    wanted.push(Playable {
                        key: Key {
                            card: card.index,
                            frames: frames.id.0,
                            nth: 0,
                        },
                        frames: frames.clone(),
                        fill: true,
                        plays: playing::plays(at, (at.width, at.height), board, motion),
                    });
                    continue;
                }
                Some(Preview::Markdown(doc)) => {
                    let section = canvas_files::section(doc, file.subpath.as_deref());
                    &doc.blocks[section.blocks]
                }
                _ => continue,
            },
            _ => continue,
        };
        let mut found = Vec::new();
        document::animations(blocks, &mut found);
        let mut met: HashMap<usize, usize> = HashMap::new();
        for frames in found {
            let nth = met.entry(frames.id.0).or_default();
            let size = frames.size(0);
            let (width, height) = (size.width.0 as f32, size.height.0 as f32);
            let drawn = (width * camera.zoom).min(area.width);
            let size = (drawn, drawn * height / width.max(1.));
            wanted.push(Playable {
                key: Key {
                    card: card.index,
                    frames: frames.id.0,
                    nth: *nth,
                },
                plays: playing::plays(area, size, board, motion),
                frames,
                fill: false,
            });
            *nth += 1;
        }
    }
    wanted
}

/// The largest an SVG is drawn, in device pixels, across or down.
const SHARP_MOST: f32 = 4096.;

/// The size an SVG seen `width` by `height` device pixels is drawn at: no more than
/// [`SHARP_MOST`] either way, its aspect kept, at least a pixel either way (a pixmap of no
/// height cannot be made).
fn sharp_size(width: f32, height: f32) -> (u32, u32) {
    let scale = (SHARP_MOST / width).min(SHARP_MOST / height).min(1.);
    let side = |side: f32| (side * scale).round().clamp(1., SHARP_MOST) as u32;
    (side(width), side(height))
}

/// The SVG `bytes`, read and checked ([`canvas_files::checked`]), drawn `width` by `height`
/// device pixels, with GPUI's renderer and fonts; none when it cannot be drawn. Draws: call it
/// off the main thread.
fn draw_svg(
    renderer: &SvgRenderer,
    bytes: &[u8],
    width: u32,
    height: u32,
) -> Option<Arc<RenderImage>> {
    let svg = renderer.parse_svg(bytes).ok()?;
    let exact = size(
        DevicePixels(i32::try_from(width).ok()?),
        DevicePixels(i32::try_from(height).ok()?),
    );
    renderer.render_parsed(&svg, SvgSize::ExactSize(exact)).ok()
}

/// What an image card is in the light versions: a box of this tint.
pub(crate) fn image_tint(p: &Palette) -> Hsla {
    mix(p.card2, p.mute, 0.3)
}

/// Where a file card's image is drawn, on screen, in the card at `area` on screen with a border
/// `border` wide: within the border, from the card's corner.
fn image_box(area: Area, border: f32, picture: Picture) -> Area {
    let inner = Area {
        x: 0.,
        y: 0.,
        width: (area.width - 2. * border).max(0.),
        height: (area.height - 2. * border).max(0.),
    };
    contained(inner, picture)
}

/// `position`, in the window, as a point of the board at `bounds`.
fn local(position: Point<Pixels>, bounds: Bounds<Pixels>) -> (f32, f32) {
    let at = position - bounds.origin;
    (f32::from(at.x), f32::from(at.y))
}

/// The id of the edge at `i` in `edges`: none for an edge without one, which cannot be changed,
/// or for a place a frame drawn before the edges changed still names.
fn edge_id(edges: &[EdgeLine], i: usize) -> Option<String> {
    Some(edges.get(i)?.id.clone()).filter(|id| !id.is_empty())
}

/// An edge's line, in the canvas's pixels, and the hovered one's.
const EDGE_WIDTH: f32 = 2.;
const HOVERED_WIDTH: f32 = 3.;
/// How near the pointer an edge is hovered, on screen.
const HOVER: f32 = 6.;
/// The narrowest a label being typed is, in the canvas's pixels: room for the caret.
const LABEL_MIN: f32 = 80.;

/// Where labels are drawn, in the window.
type Labels = Rc<RefCell<Vec<LabelDrawn>>>;

/// A label as it was last drawn.
struct LabelDrawn {
    /// Its edge's place in the file's `edges`.
    edge: usize,
    /// Its box, in the window.
    at: Bounds<Pixels>,
    /// Whether it is above the cards.
    raised: bool,
    /// How its lines break, for the tests.
    #[cfg(test)]
    text: String,
}

/// An edge's shapes, tessellated at a zoom and a width in the canvas's pixels scaled by it, from
/// the canvas's origin: a pan only moves them, it does not tessellate them again. A card moved
/// moves its edges' curves: they are tessellated again.
struct Built {
    zoom: f32,
    width: f32,
    curve: [edges::Point; 4],
    stroke: Option<gpui_kit::Path<Pixels>>,
    arrows: Option<gpui_kit::Path<Pixels>>,
}

impl Built {
    fn new(line: &Line, zoom: f32, width: f32) -> Self {
        let at = |p: edges::Point| point(px(p.x * zoom), px(p.y * zoom));
        let mut stroke = PathBuilder::stroke(px(width));
        stroke.move_to(at(line.from));
        stroke.cubic_bezier_to(at(line.to), at(line.c1), at(line.c2));
        let ends: Vec<[edges::Point; 3]> =
            line.from_arrow.into_iter().chain(line.to_arrow).collect();
        let arrows = (!ends.is_empty())
            .then(|| {
                let mut fill = PathBuilder::fill();
                for arrow in ends {
                    fill.add_polygon(&arrow.map(at), true);
                }
                fill.build().ok()
            })
            .flatten();
        Self {
            zoom,
            width,
            curve: curve(line),
            stroke: stroke.build().ok(),
            arrows,
        }
    }
}

/// What a line's shapes follow: its curve's ends and control points.
fn curve(line: &Line) -> [edges::Point; 4] {
    [line.from, line.c1, line.c2, line.to]
}

/// `path` moved by `by`.
fn shifted(path: &gpui_kit::Path<Pixels>, by: Point<Pixels>) -> gpui_kit::Path<Pixels> {
    let mut path = path.clone();
    path.bounds.origin += by;
    for vertex in &mut path.vertices {
        vertex.xy_position += by;
    }
    path
}

/// `path` scaled by `scale` from its origin, then moved by `by`.
fn scaled(path: &gpui_kit::Path<Pixels>, scale: f32, by: Point<Pixels>) -> gpui_kit::Path<Pixels> {
    let mut path = path.clone();
    let at = |p: Point<Pixels>| point(p.x * scale, p.y * scale) + by;
    path.bounds = Bounds::new(
        at(path.bounds.origin),
        size(
            path.bounds.size.width * scale,
            path.bounds.size.height * scale,
        ),
    );
    for vertex in &mut path.vertices {
        vertex.xy_position = at(vertex.xy_position);
    }
    path
}

/// The hand-drawn shapes the board keeps, by what they are made from.
pub type Sketches = Rc<RefCell<sketch::Kept<Sketched>>>;

/// What is drawn by hand, tessellated at a step of zoom: a card's background and its outline,
/// or an edge's arrows and its line.
pub struct Sketched {
    fill: Option<gpui_kit::Path<Pixels>>,
    stroke: Option<gpui_kit::Path<Pixels>>,
}

impl Sketched {
    /// `fills` filled, and `strokes` drawn `line` wide, all on screen.
    fn new<'a>(
        fills: impl IntoIterator<Item = &'a [sketch::Pt]>,
        strokes: impl IntoIterator<Item = &'a [sketch::Pt]>,
        line: f32,
    ) -> Self {
        let at = |&(x, y): &sketch::Pt| point(px(x), px(y));
        let (mut fill, mut filled) = (PathBuilder::fill(), false);
        for shape in fills.into_iter().filter(|shape| shape.len() > 2) {
            fill.add_polygon(&shape.iter().map(at).collect::<Vec<_>>(), true);
            filled = true;
        }
        let (mut stroke, mut stroked) = (PathBuilder::stroke(px(line)), false);
        for points in strokes {
            if let [first, rest @ ..] = points
                && !rest.is_empty()
            {
                stroke.move_to(at(first));
                for p in rest {
                    stroke.line_to(at(p));
                }
                stroked = true;
            }
        }
        Self {
            fill: filled.then(|| fill.build().ok()).flatten(),
            stroke: stroked.then(|| stroke.build().ok()).flatten(),
        }
    }

    fn part(&self, part: Part) -> Option<&gpui_kit::Path<Pixels>> {
        match part {
            Part::Fill => self.fill.as_ref(),
            Part::Stroke => self.stroke.as_ref(),
        }
    }
}

/// A part of what is drawn by hand: a card's background, below what it holds, or its outline,
/// above it.
#[derive(Clone, Copy)]
pub enum Part {
    Fill,
    Stroke,
}

/// A card, a group or a place a card left, drawn by hand: what its shapes are kept by, and what
/// they are made from.
#[derive(Clone)]
pub struct CardSketch {
    key: sketch::Key,
    id: String,
    /// Its size, in the canvas's pixels.
    width: f32,
    height: f32,
    /// The zoom it is built at: the step nearest the camera's.
    built: f32,
    /// Its line on screen, at that zoom.
    line: f32,
    /// From the zoom it is built at to the camera's.
    scale: f32,
    /// A place a card left: its outline dashed, nothing filled.
    dashed: bool,
}

/// A place's dash, and the gap after it, on screen at zoom 1.
const DASH: f32 = 8.;
const DASH_GAP: f32 = 6.;

impl CardSketch {
    /// The card `id` at `area` of the canvas, seen at `zoom`, its line as wide on screen as
    /// `line` has it at a zoom; `dashed` for a place a card left.
    pub fn new(id: &str, area: Area, zoom: f32, line: impl Fn(f32) -> f32, dashed: bool) -> Self {
        let step = sketch::step(zoom);
        let built = sketch::stepped(step);
        let width = line(built);
        let key = sketch::Key::card(id, area.width, area.height, width, step);
        Self {
            key: if dashed { key.dashed() } else { key },
            id: id.to_string(),
            width: area.width,
            height: area.height,
            built,
            line: width,
            scale: zoom / built,
            dashed,
        }
    }

    fn shapes(&self) -> Sketched {
        let outline = sketch::card(&self.id, self.width, self.height, self.built, self.line);
        if self.dashed {
            let (dash, gap) = ((DASH * self.built).max(3.), (DASH_GAP * self.built).max(2.));
            let dashes: Vec<Vec<sketch::Pt>> = outline
                .strokes
                .iter()
                .flat_map(|stroke| sketch::dashes(stroke, dash, gap))
                .collect();
            let nothing = std::iter::empty::<&[sketch::Pt]>();
            return Sketched::new(nothing, dashes.iter().map(Vec::as_slice), self.line);
        }
        Sketched::new(
            [outline.fill.as_slice()],
            outline.strokes.iter().map(Vec::as_slice),
            self.line,
        )
    }

    /// Its `part` painted in `color`, the card's top left corner at `origin` on screen.
    pub fn paint(
        &self,
        sketches: &Sketches,
        part: Part,
        origin: Point<Pixels>,
        color: Hsla,
        window: &mut Window,
    ) {
        let mut kept = sketches.borrow_mut();
        let shapes = kept.get(&self.key, || self.shapes());
        if let Some(path) = shapes.part(part) {
            window.paint_path(scaled(path, self.scale, origin), color);
        }
    }

    /// Its `part` in `color`, as an element over the whole of the card's box it goes in: its
    /// fill as the box's first child, below what it holds, its outline as its last.
    pub fn layer(&self, sketches: &Sketches, part: Part, color: Hsla) -> AnyElement {
        let (this, sketches) = (self.clone(), sketches.clone());
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                this.paint(&sketches, part, bounds.origin, color, window);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }
}

/// An edge drawn by hand: what its shapes are kept by, and what they are made from.
pub struct EdgeSketch {
    key: sketch::Key,
    id: String,
    curve: [edges::Point; 4],
    arrows: Vec<[edges::Point; 3]>,
    built: f32,
    line: f32,
    scale: f32,
}

impl EdgeSketch {
    /// The edge `id` along `line`, seen at `zoom`, as wide on screen as `width` has it at a
    /// zoom.
    pub fn new(id: &str, line: &Line, zoom: f32, width: impl Fn(f32) -> f32) -> Self {
        let step = sketch::step(zoom);
        let built = sketch::stepped(step);
        let (curve, wide) = (curve(line), width(built));
        let arrows: Vec<[edges::Point; 3]> =
            line.from_arrow.into_iter().chain(line.to_arrow).collect();
        Self {
            key: sketch::Key::edge(id, &curve, &arrows, wide, step),
            id: id.to_string(),
            curve,
            arrows,
            built,
            line: wide,
            scale: zoom / built,
        }
    }

    /// Painted in `color`, the canvas's origin at `origin` on screen.
    pub fn paint(
        &self,
        sketches: &Sketches,
        origin: Point<Pixels>,
        color: Hsla,
        window: &mut Window,
    ) {
        let mut kept = sketches.borrow_mut();
        let shapes = kept.get(&self.key, || {
            let lines = sketch::edge(&self.id, self.curve, &self.arrows, self.built, self.line);
            Sketched::new(
                lines.arrows.iter().map(|arrow| arrow.as_slice()),
                [lines.stroke.as_slice()],
                self.line,
            )
        });
        for path in [&shapes.stroke, &shapes.fill].into_iter().flatten() {
            window.paint_path(scaled(path, self.scale, origin), color);
        }
    }
}

/// The edges: painted below the cards, their labels, the one under the pointer.
impl CanvasView {
    /// The edges in the canvas's area `seen` added to `board`, below the cards it gets next:
    /// their curves and arrows in one element, then their labels at the board's scale, at every
    /// zoom, each with text `font_size` at zoom 1. The hovered
    /// edge is highlighted. Besides, the labels to draw above the cards: those the cards of their
    /// edge leave no room for ([`canvas_text::edge_label`]), and the one typed.
    #[allow(clippy::too_many_arguments)]
    fn edges(
        &self,
        board: Stateful<Div>,
        seen: &Area,
        camera: Camera,
        font_size: f32,
        p: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Vec<AnyElement>) {
        let selected = self.edits.edge.as_deref();
        let shown: Vec<(usize, Hsla, f32)> = self
            .file
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| area(edge.line.bounds).meets(seen))
            .map(|(i, edge)| {
                let color = self
                    .changes
                    .changes()
                    .and_then(|c| c.edge_color(&edge.id, p))
                    .unwrap_or_else(|| edge.tint.map_or(p.mute, |t| tint(p, t)));
                if !edge.id.is_empty() && selected == Some(edge.id.as_str()) {
                    (i, crate::kit::link(p), HOVERED_WIDTH)
                } else if self.hovered == Some(i) {
                    (i, lighter(color), HOVERED_WIDTH)
                } else {
                    (i, color, EDGE_WIDTH)
                }
            })
            .collect();
        self.labels.borrow_mut().clear();
        let typed = (self.edits.typing.as_ref()).filter(|typing| typing.what == Typed::Label);
        let size = px(canvas_text::size(font_size, camera.zoom));
        let (mut labels, mut raised) = (Vec::new(), Vec::new());
        for &(i, _, _) in &shown {
            let edge = &self.file.edges[i];
            let drawn = self.labels.clone();
            if let Some(typing) = typed.filter(|typing| typing.id == edge.id) {
                let text = typing.field.read(cx).value().to_string();
                let mut place = placed_label(edge, &text, font_size, window);
                // Its field breaks its lines itself, never under a card.
                (place.filled, place.raised) = (false, true);
                let room = place.room - 2. * canvas_text::LABEL_PAD_X;
                typing.field.read(cx).across(Some(room));
                let field = div()
                    .key_context("CanvasCard")
                    .on_action(cx.listener(|this, _: &StopTyping, _, cx| this.stop_typing(cx)))
                    .on_action(cx.listener(|this, _: &WriteCard, _, cx| this.save(cx)))
                    .min_w(px(LABEL_MIN * camera.zoom))
                    .text_left()
                    .child(typing.field.clone());
                let field = field.into_any_element();
                let placing = self.stands.label(&place, camera, LABEL_MIN);
                let element = label(i, &place, field, camera, size, p, drawn);
                raised.push(element.placing(placing).into_any_element());
                continue;
            }
            let Some(text) = edge.label.as_deref() else {
                continue;
            };
            let place = placed_label(edge, text, font_size, window);
            let text = div().whitespace_nowrap().child(words(place.text.clone()));
            let text = text.into_any_element();
            let element = label(i, &place, text, camera, size, p, drawn)
                .placing(self.stands.label(&place, camera, 0.))
                .into_any_element();
            if place.raised {
                raised.push(element);
            } else {
                labels.push(element);
            }
        }
        let (file, paths, this) = (
            self.file.clone(),
            self.paths.clone(),
            cx.entity().downgrade(),
        );
        let (sketches, style) = (self.sketches.clone(), self.style);
        let zoom = camera.zoom;
        let layer = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let by = bounds.origin - point(px(camera.x * zoom), px(camera.y * zoom));
                let mut paths = paths.borrow_mut();
                for (i, color, width) in shown {
                    let edge = &file.edges[i];
                    if edge.style.unwrap_or(style) == Style::Draw {
                        let wide = |zoom: f32| (width * zoom).max(1.);
                        EdgeSketch::new(&edge.id, &edge.line, zoom, wide)
                            .paint(&sketches, by, color, window);
                        continue;
                    }
                    let width = (width * zoom).max(1.);
                    let built = paths
                        .entry(edge.index)
                        .or_insert_with(|| Built::new(&edge.line, zoom, width));
                    if built.zoom != zoom
                        || built.width != width
                        || built.curve != curve(&edge.line)
                    {
                        *built = Built::new(&edge.line, zoom, width);
                    }
                    for path in [&built.stroke, &built.arrows].into_iter().flatten() {
                        window.paint_path(shifted(path, by), color);
                    }
                }
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        let over = hitbox.is_hovered(window);
                        this.update(cx, |this, cx| this.hover(event.position, over, cx))
                            .ok();
                    }
                });
            },
        )
        .absolute()
        .size_full();
        (board.child(layer).children(labels), raised)
    }

    /// The edges laid again on the cards as the board shows them, edited or held by the pointer.
    fn relay_edges(&mut self) {
        let disk = self.file.canvas.clone();
        let canvas = self.edits.board.as_ref().map_or(&*disk, Board::canvas);
        let edges = self.file.laid_edges(canvas);
        let gone = (self.edits.edge.as_ref()).is_some_and(|id| find_edge(canvas, id).is_none());
        if gone {
            self.edits.edge = None;
        }
        if edges != self.file.edges {
            // Both name edges by their place, which may now be another's or none: drawn again
            // at the next frame.
            self.hovered = None;
            self.labels.borrow_mut().clear();
            Arc::make_mut(&mut self.file).edges = edges;
        }
    }

    /// The pointer moved to `position`, `over` the board or not: the edge under it is
    /// highlighted.
    fn hover(&mut self, position: Point<Pixels>, over: bool, cx: &mut Context<Self>) {
        // Embedded, the board is no more than a picture of the canvas.
        if self.embedded {
            return;
        }
        let hovered = if over {
            self.edge_under(position, cx)
        } else {
            None
        };
        let card = self.card_under(position, cx);
        if hovered != self.hovered || card != self.hovered_card {
            self.hovered = hovered;
            self.hovered_card = card;
            cx.notify();
        }
    }

    /// The card under `position`, or one of whose side's handles it is on: the card whose
    /// handles show. None while the pointer pans or holds something, or with a tool of the bar
    /// other than the selection.
    fn card_under(&self, position: Point<Pixels>, cx: &App) -> Option<String> {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return None;
        };
        if self.space
            || self.tool_on()
            || self.panning.is_some()
            || self.edits.held.is_some()
            || !bounds.contains(&position)
        {
            return None;
        }
        let (x, y) = local(position, bounds);
        let cards = &self.file.cards;
        // Half of a handle lies outside its card.
        if let Some((id, _)) = link_at(cards, camera, self.hovered_card.as_deref(), x, y) {
            return Some(id);
        }
        // An edge's label above the cards is its edge's.
        if self.raised_label_under(position).is_some() {
            return None;
        }
        let label = self.label_line(camera, cx);
        // A caption is its card's, as a press finds it.
        let caption = self.caption_under(position);
        match with_caption(hit(cards, camera, label, self.edits.alone(), x, y), caption) {
            Hit::Handle(id, _) | Hit::Card(id) => Some(id),
            // Where no card is, the outer half of a handle of one.
            Hit::Group(id) => handle_beside(cards, camera, x, y).or(Some(id)),
            Hit::Empty => handle_beside(cards, camera, x, y),
        }
    }

    /// The id of the edge under `position`, as [`CanvasView::edge_under`] finds it; none for an
    /// edge without one, which cannot be changed.
    fn edge_id_under(&self, position: Point<Pixels>, cx: &App) -> Option<String> {
        edge_id(&self.file.edges, self.edge_under(position, cx)?)
    }

    /// Where the label of the edge `id` was last drawn, in the window.
    fn label_bounds(&self, id: &str) -> Option<Bounds<Pixels>> {
        let i = self.file.edges.iter().position(|edge| edge.id == id)?;
        let labels = self.labels.borrow();
        labels.iter().find(|drawn| drawn.edge == i).map(|l| l.at)
    }

    /// The edge whose label is drawn above the cards at `position`, in the window: the topmost,
    /// by its place in the file's `edges`.
    fn raised_label_under(&self, position: Point<Pixels>) -> Option<usize> {
        let labels = self.labels.borrow();
        let mut raised = labels.iter().rev().filter(|label| label.raised);
        raised
            .find(|label| label.at.contains(&position))
            .map(|label| label.edge)
    }

    /// An edge drawn from the side `side` of the card `from` let go at `at`, in the window: made
    /// to the side of the card there nearest the pointer, selected and written. Let go on empty
    /// space, or on the card it starts from, nothing. Whether it was made.
    fn link(
        &mut self,
        from: &str,
        side: edges::Side,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        cx.notify();
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return false;
        };
        let (x, y) = local(at, bounds);
        let label = self.label_line(camera, cx);
        let Some((to, to_side)) = target(&self.file.cards, camera, label, from, x, y) else {
            return false;
        };
        let mut made = None;
        let done = self.edit(
            |canvas| {
                let op = linking(canvas, from, side, &to, to_side);
                if let Some(Op::AddEdge { edge, .. }) = &op {
                    made = edge.id().map(str::to_string);
                }
                op.into_iter().collect()
            },
            cx,
        );
        if done {
            self.edits.selected.clear();
            self.edits.edge = made;
            self.save(cx);
        }
        done
    }

    /// The edge selected given a colour of the presets (`1` to `6`), or none; written.
    fn color_edge(&mut self, color: Option<u8>, cx: &mut Context<Self>) {
        let Some(id) = self.edits.edge.clone() else {
            return;
        };
        if self.edit(|canvas| coloring(canvas, &id, color), cx) {
            self.save(cx);
        }
    }

    /// The edge selected given these ends; written.
    fn end_edge(&mut self, ends: Ends, cx: &mut Context<Self>) {
        let Some(id) = self.edits.edge.clone() else {
            return;
        };
        if self.edit(|canvas| ending(canvas, &id, ends), cx) {
            self.save(cx);
        }
    }

    /// The edge within `HOVER` of `position` on screen, unless a card, a handle, a group's label
    /// or a caption is there, as a press finds them: they come first, and hide the edges below
    /// them ([`finds_edges`]). A label drawn above the cards comes before them, but for a handle.
    fn edge_under(&self, position: Point<Pixels>, cx: &App) -> Option<usize> {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return None;
        };
        if self.panning.is_some() || self.edits.held.is_some() {
            return None;
        }
        let (x, y) = local(position, bounds);
        let label = self.label_line(camera, cx);
        let hit = hit(&self.file.cards, camera, label, self.edits.alone(), x, y);
        if matches!(hit, Hit::Handle(..))
            || link_at(&self.file.cards, camera, self.hovered_card.as_deref(), x, y).is_some()
        {
            return None;
        }
        if let Some(edge) = self.raised_label_under(position) {
            return Some(edge);
        }
        if !finds_edges(&with_caption(hit, self.caption_under(position))) {
            return None;
        }
        let labels = self.labels.borrow();
        if let Some(label) = labels.iter().find(|label| label.at.contains(&position)) {
            return Some(label.edge);
        }
        let (x, y) = camera.to_canvas(x, y);
        self.file.edge_at(x, y, HOVER / camera.zoom)
    }
}

/// A hovered edge's colour: its own, lighter, so that its tint still says what it says.
fn lighter(color: Hsla) -> Hsla {
    hsla(color.h, color.s, (color.l + 0.15).min(1.), color.a)
}

/// How the label `text` of `edge` is drawn, its text `font_size` at zoom 1, in the window's font:
/// worked out at zoom 1 whatever the camera's, so that its lines break alike at every zoom.
fn placed_label(edge: &EdgeLine, text: &str, font_size: f32, window: &Window) -> EdgeLabel {
    let style = window.text_style();
    let shaped = |text: &str, width: Option<f32>| {
        let run = style.to_run(text.len());
        let text = SharedString::from(text.to_string());
        window
            .text_system()
            .shape_text(text, px(font_size), &[run], width.map(px), None)
            .unwrap_or_default()
    };
    let measure = |text: &str| {
        let lines = shaped(text, None);
        let widths = lines.iter().map(|line| f32::from(line.width()));
        widths.fold(0., f32::max)
    };
    // As GPUI breaks it with all its room.
    let room = canvas_text::LABEL_WIDTH - 2. * canvas_text::LABEL_PAD_X;
    let (mut lines, mut width, mut wrapped) = (Vec::new(), 0_f32, false);
    for line in shaped(text, Some(room)) {
        width = width.max(f32::from(line.width()));
        let mut from = 0;
        for boundary in &line.wrap_boundaries {
            let to = line.unwrapped_layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index;
            // Backwards in a text written from right to left.
            if to > from {
                lines.push(line.text[from..to].to_string());
                (from, wrapped) = (to, true);
            }
        }
        lines.push(line.text[from..].to_string());
    }
    let free = Broken {
        lines: lines.len().max(1),
        text: lines.join("\n"),
        width,
        wrapped,
    };
    let line = canvas_text::LABEL_LINE * font_size;
    let middle = edge.line.middle();
    canvas_text::edge_label(text, free, middle, &edge.cards, line, measure)
}

/// The label of the edge at `i` in the file's `edges`, drawn where `place` has it: a box on the
/// board's colour, its text `size`; where it is drawn is pushed to `drawn`, for the pointer.
fn label(
    i: usize,
    place: &EdgeLabel,
    content: AnyElement,
    camera: Camera,
    size: Pixels,
    p: &Palette,
    drawn: Labels,
) -> render::Scaled {
    let (x, y) = camera.to_screen(place.at.x, place.at.y);
    let zoom = camera.zoom;
    let (width, height) = (
        canvas_text::LABEL_WIDTH * zoom,
        canvas_text::LABEL_HEIGHT * zoom,
    );
    let raised = place.raised;
    #[cfg(test)]
    let text = place.text.clone();
    let label = div()
        .absolute()
        .left(px(x - width / 2.))
        .top(px(y - height / 2.))
        .w(px(width))
        .h(px(height))
        .flex()
        .items_center()
        .justify_center()
        .child(
            // Cut at its room: a long label lies over no more than its share of the board.
            div()
                .max_w(px(place.room * zoom))
                .when(place.filled, |d| d.w(px(width)))
                .when(place.cut, |d| d.max_h(px(height)))
                .overflow_hidden()
                .px(px(canvas_text::LABEL_PAD_X * zoom))
                .py(px(canvas_text::LABEL_PAD_Y * zoom))
                .rounded(px(4. * zoom))
                .bg(p.bg)
                .text_size(size)
                .line_height(size * canvas_text::LABEL_LINE)
                .text_color(p.text)
                .text_center()
                .relative()
                .child(content)
                .child(
                    canvas(
                        move |at, _, _| {
                            drawn.borrow_mut().push(LabelDrawn {
                                edge: i,
                                at,
                                raised,
                                #[cfg(test)]
                                text,
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                ),
        );
    render::scaled(zoom, label)
}

/// A card's area as the edges' geometry has it.
fn edge_rect(area: Area) -> edges::Rect {
    edges::Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: area.height,
    }
}

/// The edge `id` of `canvas`.
fn find_edge<'a>(canvas: &'a Canvas, id: &str) -> Option<&'a Edge> {
    canvas.edges().iter().find(|edge| edge.id() == Some(id))
}

/// The handle at the middle of a side of the card `hovered` that the board's point (`x`, `y`)
/// is on: an edge is drawn from it. As a corner's, no handles on a card too small on screen.
fn link_at(
    cards: &[Card],
    camera: Camera,
    hovered: Option<&str>,
    x: f32,
    y: f32,
) -> Option<(String, edges::Side)> {
    let hovered = hovered.filter(|id| !id.is_empty())?;
    let card = cards.iter().find(|card| card.id == hovered)?;
    let side = side_at(camera.on_screen(card.area), x, y)?;
    Some((card.id.clone(), side))
}

/// The side of a card at `area` on screen whose handle the screen's point (`x`, `y`) is on.
fn side_at(area: Area, x: f32, y: f32) -> Option<edges::Side> {
    if !handles_shown(area) {
        return None;
    }
    let at = edges::Point::new(x, y);
    edges::Side::ALL
        .into_iter()
        .find(|side| side.middle(edge_rect(area)).distance(at) <= REACH)
}

/// The topmost card one of whose sides' handles the board's point (`x`, `y`) is on: half of a
/// handle lies outside its card, where a pointer coming from outside finds it first.
fn handle_beside(cards: &[Card], camera: Camera, x: f32, y: f32) -> Option<String> {
    cards
        .iter()
        .rev()
        .filter(|card| !card.id.is_empty())
        .find(|card| side_at(camera.on_screen(card.area), x, y).is_some())
        .map(|card| card.id.clone())
}

/// The card an edge drawn from the card `from` reaches when let go at the board's point (`x`,
/// `y`), and its side nearest the pointer: a card under the pointer, or just beside it (as far
/// as a handle reaches), then a group under it. None on empty space, or on `from` itself.
fn target(
    cards: &[Card],
    camera: Camera,
    label: f32,
    from: &str,
    x: f32,
    y: f32,
) -> Option<(String, edges::Side)> {
    let (at_x, at_y) = camera.to_canvas(x, y);
    let reach = REACH / camera.zoom;
    let id = match hit(cards, camera, label, None, x, y) {
        Hit::Card(id) if id == from => return None,
        Hit::Card(id) => Some(id),
        Hit::Group(id) => cards
            .iter()
            .rev()
            .filter(|card| !card.id.is_empty() && card.id != from)
            .filter(|card| !matches!(card.kind, CardKind::Group))
            .find(|card| {
                let a = card.area;
                (a.x - reach..=a.x + a.width + reach).contains(&at_x)
                    && (a.y - reach..=a.y + a.height + reach).contains(&at_y)
            })
            .map(|card| card.id.clone())
            .or((id != from).then_some(id)),
        Hit::Empty | Hit::Handle(..) => cards
            .iter()
            .rev()
            .filter(|card| !card.id.is_empty() && card.id != from)
            .find(|card| {
                let a = card.area;
                (a.x - reach..=a.x + a.width + reach).contains(&at_x)
                    && (a.y - reach..=a.y + a.height + reach).contains(&at_y)
            })
            .map(|card| card.id.clone()),
    }?;
    let card = cards.iter().find(|card| card.id == id)?;
    let side = edges::nearest(edge_rect(card.area), edges::Point::new(at_x, at_y));
    Some((id, side))
}

/// The edge from the side `from_side` of the node `from` to the side `to_side` of the node
/// `to`, its ends the default ones: none unless both nodes are in `canvas`, and two.
fn linking(
    canvas: &Canvas,
    from: &str,
    from_side: edges::Side,
    to: &str,
    to_side: edges::Side,
) -> Option<Op> {
    if from == to || canvas.node(from).is_none() || canvas.node(to).is_none() {
        return None;
    }
    let id = canvas.new_id();
    let edge = Edge::between(&id, from, from_side.name(), to, to_side.name());
    Some(Op::add_edge(edge))
}

/// The operation that gives the edge `id` the label `text`: blank, the label is removed.
fn labelling(canvas: &Canvas, id: &str, text: &str) -> Vec<Op> {
    let value = (!text.trim().is_empty()).then(|| text.into());
    Op::set(canvas, Target::Edge, id, [("label", value)])
        .into_iter()
        .collect()
}

/// The operation that gives the edge `id` the preset colour `color` (`1` to `6`), or none.
fn coloring(canvas: &Canvas, id: &str, color: Option<u8>) -> Vec<Op> {
    let color = color.map(|n| n.to_string());
    Op::set_color(canvas, Target::Edge, id, color.as_deref())
        .into_iter()
        .collect()
}

/// What a style key, or the selection's bar, does to the cards or the edge selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Restyle {
    /// `w`: each given the style [`Style::toggled`] gives the first of them still there.
    Toggle,
    /// `Shift-w`, or the bar's "As canvas": the canvas's again, the field removed.
    Reset,
    /// The bar's: each given this style.
    As(Style),
}

/// A style key pressed on `board`, with the cards `cards` or the edge `edge` selected, on a
/// canvas drawn `configured`: [`styling`]'s operations done as one action, never joined with the
/// one before, so that each press is undone on its own, even before a write. False when there
/// was nothing to do.
fn press_style(
    board: &mut Board,
    cards: &[String],
    edge: Option<&str>,
    configured: Style,
    what: Restyle,
) -> bool {
    let ops = styling(board.canvas(), cards, edge, configured, what);
    let done = !ops.is_empty();
    act(board, ops, false);
    done
}

/// The operations that give the cards `cards`, or the edge `edge`, on a canvas drawn
/// `configured`, what `what` says of their outline: [`sketch::FIELD`] set to the style
/// [`Style::toggled`] gives the first of them still there, a value Rature does not know counting
/// as none and replaced; or removed from those that have it, to leave them to the canvas's.
/// The pen's strokes among `cards` have no outline: left as they are.
fn styling(
    canvas: &Canvas,
    cards: &[String],
    edge: Option<&str>,
    configured: Style,
    what: Restyle,
) -> Vec<Op> {
    let targets: Vec<(Target, &str)> = cards
        .iter()
        .map(|id| (Target::Node, id.as_str()))
        .chain(edge.map(|id| (Target::Edge, id)))
        .collect();
    let value = match what {
        Restyle::Reset => None,
        Restyle::As(style) => Some(style.name().into()),
        Restyle::Toggle => {
            let own = |&(target, id): &(Target, &str)| match target {
                Target::Node => canvas.node(id).map(Node::style),
                Target::Edge => find_edge(canvas, id).map(Edge::style),
                Target::Stroke => None,
            };
            let Some(first) = targets.iter().find_map(own) else {
                return Vec::new();
            };
            let next = Style::toggled(Style::of(first), configured);
            Some(serde_json::Value::from(next.name()))
        }
    };
    targets
        .iter()
        .filter_map(|&(target, id)| Op::set(canvas, target, id, [(sketch::FIELD, value.clone())]))
        .collect()
}

/// The arrows of an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    /// None.
    Plain,
    /// At one end, where it goes to unless it has one where it starts.
    One,
    Both,
}

fn ends_of(edge: &Edge) -> Ends {
    match (
        edge.source_end() == End::Arrow,
        edge.target_end() == End::Arrow,
    ) {
        (false, false) => Ends::Plain,
        (true, true) => Ends::Both,
        _ => Ends::One,
    }
}

/// The operation that gives the edge `id` the arrows `ends`: an end that has the arrow wanted
/// already is left as the file writes it; another is written `arrow` or `none`. One arrow kept
/// where it is when the edge has one already.
fn ending(canvas: &Canvas, id: &str, ends: Ends) -> Vec<Op> {
    let Some(edge) = find_edge(canvas, id) else {
        return Vec::new();
    };
    if ends_of(edge) == ends {
        return Vec::new();
    }
    let (from, to) = match ends {
        Ends::Plain => (false, false),
        Ends::One => (false, true),
        Ends::Both => (true, true),
    };
    let end = |key: &'static str, now: bool, wanted: bool| {
        let value = match now == wanted {
            true => edge.fields().get(key).cloned(),
            false => Some(if wanted { "arrow" } else { "none" }.into()),
        };
        (key, value)
    };
    let changes = [
        end("fromEnd", edge.source_end() == End::Arrow, from),
        end("toEnd", edge.target_end() == End::Arrow, to),
    ];
    Op::set(canvas, Target::Edge, id, changes)
        .into_iter()
        .collect()
}

/// The handles an edge is drawn from, the edge being drawn, and the tools of the edge selected.
impl CanvasView {
    /// The handles at the middle of each side of the card under the pointer; or, while an edge
    /// is drawn, its curve to the pointer, or to the side of the card it would reach, that card
    /// outlined. Painted over the cards, in one element.
    fn link_layer(&self, camera: Camera, p: &Palette, cx: &App) -> Option<AnyElement> {
        let accent = crate::kit::link(p);
        let find = |id: &str| self.file.cards.iter().find(|card| card.id == id);
        let mut handles: Vec<edges::Point> = Vec::new();
        let mut drawn: Option<(Line, Option<Area>)> = None;
        match &self.edits.held {
            Some(Held::Linking {
                id,
                side,
                at,
                going: true,
                ..
            }) => {
                let card = find(id)?;
                let (x, y) = local(*at, self.bounds?);
                let label = self.label_line(camera, cx);
                let start = side.middle(edge_rect(card.area));
                let reached = target(&self.file.cards, camera, label, id, x, y)
                    .and_then(|(to, to_side)| Some((find(&to)?, to_side)));
                let (to, to_side, outline) = match reached {
                    Some((to, to_side)) => (edge_rect(to.area), to_side, Some(to.area)),
                    None => {
                        let (x, y) = camera.to_canvas(x, y);
                        let point = edges::Rect {
                            x,
                            y,
                            width: 0.,
                            height: 0.,
                        };
                        let side = edges::facing(edges::Point::new(x, y), start);
                        (point, side, None)
                    }
                };
                let from = edge_rect(card.area);
                let line = Line::new(from, Some(*side), to, Some(to_side), false, true);
                drawn = Some((line, outline.map(|area| camera.on_screen(area))));
            }
            None if !self.space && self.panning.is_none() => {
                let card = find(self.hovered_card.as_deref()?)?;
                let area = camera.on_screen(card.area);
                if !handles_shown(area) {
                    return None;
                }
                handles = edges::Side::ALL
                    .map(|side| side.middle(edge_rect(area)))
                    .to_vec();
            }
            _ => return None,
        }
        let fill = p.bg;
        let element = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let screen = |p: edges::Point| {
                    let (x, y) = camera.to_screen(p.x, p.y);
                    bounds.origin + point(px(x), px(y))
                };
                if let Some((line, outline)) = &drawn {
                    if let Some(area) = outline {
                        let at = Bounds::new(
                            bounds.origin + point(px(area.x - 2.), px(area.y - 2.)),
                            size(px(area.width + 4.), px(area.height + 4.)),
                        );
                        let clear = hsla(0., 0., 0., 0.);
                        window.paint_quad(quad(
                            at,
                            px(4.),
                            clear,
                            px(2.),
                            accent,
                            BorderStyle::Solid,
                        ));
                    }
                    let mut stroke = PathBuilder::stroke(px(EDGE_WIDTH));
                    stroke.move_to(screen(line.from));
                    stroke.cubic_bezier_to(screen(line.to), screen(line.c1), screen(line.c2));
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, accent);
                    }
                    if let Some(arrow) = line.to_arrow {
                        let mut fill = PathBuilder::fill();
                        fill.add_polygon(&arrow.map(screen), true);
                        if let Ok(path) = fill.build() {
                            window.paint_path(path, accent);
                        }
                    }
                }
                let radius = HANDLE / 2. + 1.;
                for middle in &handles {
                    let at = Bounds::new(
                        bounds.origin + point(px(middle.x - radius), px(middle.y - radius)),
                        size(px(2. * radius), px(2. * radius)),
                    );
                    window.paint_quad(quad(
                        at,
                        px(radius),
                        fill,
                        px(1.5),
                        accent,
                        BorderStyle::Solid,
                    ));
                }
            },
        )
        .absolute()
        .size_full();
        Some(element.into_any_element())
    }

    /// The tools of the edge selected, above its middle and its label: its colour among the
    /// presets or none, its ends, its label typed, its deletion. None while it is typed in or
    /// the pointer holds something.
    fn edge_tools(
        &self,
        camera: Camera,
        p: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.edits.edge.clone()?;
        let typing_label = (self.edits.typing.as_ref()).is_some_and(|t| t.what == Typed::Label);
        if self.edits.held.is_some() || typing_label {
            return None;
        }
        let line = self.file.edges.iter().find(|edge| edge.id == id)?;
        let disk = self.file.canvas.clone();
        let canvas = self.edits.board.as_ref().map_or(&*disk, Board::canvas);
        let edge = find_edge(canvas, &id)?;
        let (ends, color) = (
            ends_of(edge),
            match edge.color() {
                Some(Color::Preset(n)) => Some(n),
                _ => None,
            },
        );
        let middle = line.line.middle();
        let (x, y) = camera.to_screen(middle.x, middle.y);
        // Half the label drawn there: its lines and its box's padding.
        let font = cx.global::<Config>().font_size;
        let above = match &line.label {
            Some(label) => {
                let place = placed_label(line, label, font, window);
                let half = place.height(canvas_text::LABEL_LINE * font) / 2.;
                (middle.y - place.at.y + half) * camera.zoom
            }
            None => 0.,
        };
        let swatch = |n: Option<u8>| {
            swatch(("edge-color", n.map_or(0, usize::from)), n, color == n, p).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.color_edge(n, cx);
                }),
            )
        };
        let tool = |name: &'static str, chosen: bool| tool(name, chosen, p);
        let end = |name: &'static str, glyph: &'static str, to: Ends| {
            tool(name, ends == to).child(glyph).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.end_edge(to, cx);
                }),
            )
        };
        let gap = || tools_gap(p);
        let typed = id.clone();
        let tools = tools_box("edge-tools", p, cx)
            .children(swatches().map(swatch))
            .child(gap())
            .child(end("edge-plain", "—", Ends::Plain))
            .child(end("edge-one", "→", Ends::One))
            .child(end("edge-both", "↔", Ends::Both))
            .child(gap())
            .child(tool("edge-label", false).child("Label").on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    // The page, which holds the keys otherwise, would take them back.
                    window.prevent_default();
                    this.type_label(typed.clone(), Caret::End, window, cx);
                }),
            ))
            .child(
                icon_tool("edge-delete", Icon::Trash, p)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.delete(cx);
                        }),
                    )
                    .test_support(),
            );
        let wide = 480.;
        Some(
            div()
                .absolute()
                .left(px(x - wide / 2.))
                .top(px(y - above - TOOLS_ABOVE))
                .w(px(wide))
                .flex()
                .justify_center()
                .child(tools)
                .into_any_element(),
        )
    }
}

/// What assistive technology is told of the board.
impl CanvasView {
    /// What is told of `card`, `text` the Markdown of a text card: of a file or a group's
    /// background that is not drawn, why, as the board says it.
    fn card_said(&self, card: &Card, text: &str) -> Said {
        let name = called(card);
        match &card.kind {
            CardKind::Text(_) => Said::card(name, text),
            CardKind::Group => {
                let refused = self.files.background_refused(card);
                Said {
                    description: refused.map(|why| format!("Background image. {why}")),
                    ..Said::group(name)
                }
            }
            CardKind::File(file) => match self.preview(file) {
                Some(Preview::Refused(why) | Preview::Unread(why)) => Said::other_card(name, why),
                _ if self.broken(card) => Said::other_card(name, "File not found"),
                _ if self.is_image(card) => Said::other_card(name, "Image"),
                _ => Said::other_card(name, "File"),
            },
            CardKind::Link => Said::other_card(name, "Link"),
            CardKind::Other => Said::other_card(name, "Unknown type of card"),
        }
    }

    /// A node for each card and edge in sight, laid over it and drawing nothing, [`NODES`] at
    /// most; and whether that leaves some out.
    fn nodes_told(
        &self,
        camera: Camera,
        bounds: Bounds<Pixels>,
        cx: &Context<Self>,
    ) -> (Vec<AnyElement>, bool) {
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let seen = camera.seen(width, height, 0.);
        let edits = &self.edits;
        let disk = &*self.file.canvas;
        let canvas = edits.board.as_ref().map_or(disk, Board::canvas);
        // The first of an id, as an operation finds it.
        let mut edited: HashMap<&str, &Node> = HashMap::new();
        for node in edits.board.iter().flat_map(|board| board.canvas().nodes()) {
            if let Some(id) = node.id() {
                edited.entry(id).or_insert(node);
            }
        }
        let text = |card: &Card| {
            let node = edited.get(card.id.as_str()).copied();
            node.or_else(|| disk.nodes().get(card.index))
                .and_then(Node::text)
                .unwrap_or_default()
        };
        let marks = self.changes.changes();
        let board = cx.entity().downgrade();
        let mut card_ids = HashSet::new();
        let cards = self
            .file
            .cards
            .iter()
            .filter(|card| card.area.meets(&seen))
            .map(|card| {
                let said = self.card_said(card, text(card));
                // Embedded, nothing is selected on it: what holds it opens the canvas.
                let selects = if self.embedded { "" } else { card.id.as_str() };
                let change = marks.and_then(|marks| marks.card_change(&card.id));
                let node = card_node(
                    told_id(&mut card_ids, "told-card", &card.id, card.index),
                    said.noted(change, false),
                    selects,
                    edits.selected.contains(&card.id),
                    board.clone(),
                );
                placed(node, camera.on_screen(card.area))
                    .test_support()
                    .into_any_element()
            });
        let by_id: HashMap<&str, &Card> = self
            .file
            .cards
            .iter()
            .map(|card| (card.id.as_str(), card))
            .collect();
        let name = |id: Option<&str>| {
            let card = id.and_then(|id| by_id.get(id).copied());
            card.map_or("", called)
        };
        let mut edge_ids = HashSet::new();
        let edges = self
            .file
            .edges
            .iter()
            .filter(|edge| area(edge.line.bounds).meets(&seen))
            .filter_map(|line| {
                let edge = canvas.edges().get(line.index)?;
                let arrows = (
                    edge.source_end() == End::Arrow,
                    edge.target_end() == End::Arrow,
                );
                let (from, to) = (name(edge.source_node()), name(edge.target_node()));
                let said = Said::edge(from, to, arrows, line.label.as_deref());
                let change = marks.and_then(|marks| marks.edge_change(&line.id));
                let id = told_id(&mut edge_ids, "told-edge", &line.id, line.index);
                let node = render::saying(div().id(id), said.noted(change, false));
                Some(
                    placed(node, camera.on_screen(area(line.line.bounds)))
                        .test_support()
                        .into_any_element(),
                )
            });
        let mut told: Vec<AnyElement> = cards.chain(edges).take(NODES + 1).collect();
        let full = told.len() > NODES;
        told.truncate(NODES);
        (told, full)
    }
}

/// What a card is called: its title, or what it is when it has none.
fn called(card: &Card) -> &str {
    match (card.title.trim(), &card.kind) {
        ("", CardKind::Text(_)) => "Empty card",
        ("", CardKind::Group) => "Group without a label",
        ("", _) => "Card without a name",
        (title, _) => title,
    }
}

/// The element's id of the node of a card or an edge: made from its own `id`, the same whatever
/// is in sight; from its `index` when it has none, or one already `seen`, since two nodes of one
/// id break the tree.
fn told_id<'a>(
    seen: &mut HashSet<&'a str>,
    kind: &'static str,
    id: &'a str,
    index: usize,
) -> ElementId {
    match !id.is_empty() && seen.insert(id) {
        true => (ElementId::from(kind), id.to_string()).into(),
        false => (kind, index).into(),
    }
}

/// The node of the card `card`, hearing nothing of the pointer: its `Click` selects the card, but
/// for one given no id, which is never selected. GPUI's own answer, a press on its middle, would
/// be taken by the card above it.
fn card_node(
    id: ElementId,
    said: Said,
    card: &str,
    selected: bool,
    board: WeakEntity<CanvasView>,
) -> Stateful<Div> {
    let card = card.to_string();
    render::saying(div().id(id), said)
        .aria_selected(selected)
        .when(!card.is_empty(), |d| {
            d.on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                board
                    .update(cx, |board, cx| board.select(&card, window, cx))
                    .ok();
            })
        })
}

/// How far above an edge's middle (or its label) its tools stand, on screen: their height and a
/// gap.
const TOOLS_ABOVE: f32 = 42.;

/// The colours a bar of tools offers: none, then the presets.
fn swatches() -> impl Iterator<Item = Option<u8>> {
    std::iter::once(None).chain((1..=6).map(Some))
}

/// The box of the tools of what is selected, an edge or cards: the board below sees neither the
/// pointer nor its press, which gives the board the keys all the same.
fn tools_box(id: &'static str, p: &Palette, cx: &Context<CanvasView>) -> Stateful<Div> {
    let tools = div()
        .id(id)
        .occlude()
        .flex()
        .items_center()
        .gap(px(4.))
        .p(px(4.))
        .rounded(px(10.))
        .border_1()
        .border_color(p.line2)
        .bg(p.card)
        .shadow_md();
    CanvasView::takes_keys(id, tools, cx)
}

/// The preset `n` in such a box, or none, ringed when it is the one `chosen`.
fn swatch(id: (&'static str, usize), n: Option<u8>, chosen: bool, p: &Palette) -> Stateful<Div> {
    let ring = if chosen { crate::kit::link(p) } else { p.line2 };
    div()
        .id(id)
        .size(px(16.))
        .rounded_full()
        .border(px(if chosen { 2. } else { 1. }))
        .border_color(ring)
        .bg(n.map_or(p.bg, |n| tint(p, Tint::Preset(n))))
        .cursor_pointer()
}

/// A button in such a box, filled when it is the one `chosen`.
fn tool(name: &'static str, chosen: bool, p: &Palette) -> Stateful<Div> {
    div()
        .id(name)
        .h(px(22.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(if chosen { p.text } else { p.mute })
        .when(chosen, |d| d.bg(p.sel))
        .cursor_pointer()
}

/// A button in such a box that shows an icon, in the ink of the others: GPUI paints no icon
/// without a colour of its own, whatever the button's.
fn icon_tool(name: &'static str, glyph: Icon, p: &Palette) -> Stateful<Div> {
    tool(name, false, p).child(icon(glyph).size(px(14.)).text_color(p.mute))
}

/// What parts the tools in such a box.
fn tools_gap(p: &Palette) -> Div {
    div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(p.line2)
}

/// The narrowest a group's title is typed in, on screen.
const TITLE_MIN: f32 = 160.;

/// The tools of the cards and groups selected ([`crate::canvas_selection`]).
impl CanvasView {
    /// Does the operations `make` makes for the selection, as one action of its own, never one
    /// with the one before; written.
    fn change_selection(
        &mut self,
        make: impl FnOnce(&Canvas, &[String]) -> Vec<Op>,
        cx: &mut Context<Self>,
    ) {
        if self.edits.held.is_some() {
            return;
        }
        let selected = self.edits.selected.clone();
        if self.edit_joining(|canvas| make(canvas, &selected), false, cx) {
            self.save(cx);
        }
    }

    /// The bar above the cards and groups selected, in the look of an edge's tools: only what
    /// applies to all of them. None while the pointer holds something or something is typed.
    fn selection_tools(
        &self,
        camera: Camera,
        bounds: Bounds<Pixels>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let edits = &self.edits;
        let disk = self.file.canvas.clone();
        let canvas = edits.board.as_ref().map_or(&*disk, Board::canvas);
        let busy = edits.held.is_some() || edits.typing.is_some();
        let shown = selecting::shown(canvas, &edits.selected, busy)?;
        let picked = |id: &String| !id.is_empty() && edits.selected.contains(id);
        let cards: Vec<&Card> = (self.file.cards.iter())
            .filter(|card| picked(&card.id))
            .collect();
        let strokes = self.file.strokes.iter().filter(|ink| picked(&ink.id));
        let area = cards
            .iter()
            .map(|card| card.area)
            .chain(strokes.map(Ink::area))
            .reduce(Area::union)?;
        // Clear of the title above a group.
        let titled = |card: &&Card| matches!(card.kind, CardKind::Group);
        let label = match cards.iter().any(titled) {
            true => self.label_line(camera, cx),
            false => 0.,
        };
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let (left, top) = selecting::place(camera.on_screen(area), label, width, height)?;
        let swatch = |n: Option<u8>| {
            let id = ("selection-color", n.map_or(0, usize::from));
            swatch(id, n, shown.color == Some(n), p).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.change_selection(|canvas, ids| selecting::coloring(canvas, ids, n), cx);
                }),
            )
        };
        let style = |name: &'static str, said: &'static str, to: Option<Style>| {
            let what = to.map_or(Restyle::Reset, Restyle::As);
            tool(name, shown.style == Some(to), p)
                .child(said)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.style_selection(what, cx);
                    }),
                )
        };
        let order = |name: &'static str, said: &'static str, to: Order| {
            tool(name, false, p).child(said).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.change_selection(|canvas, ids| selecting::ordering(canvas, ids, to), cx);
                }),
            )
        };
        let mut tools = tools_box("selection-tools", p, cx)
            .children(swatches().map(swatch))
            .child(tools_gap(p));
        if shown.cards {
            tools = tools
                .child(style("selection-clean", "Clean", Some(Style::Clean)))
                .child(style("selection-draw", "Hand-drawn", Some(Style::Draw)))
                .child(style("selection-canvas", "As canvas", None))
                .child(tools_gap(p))
                .child(order("selection-front", "Front", Order::Front))
                .child(order("selection-back", "Back", Order::Back))
                .child(tools_gap(p));
        }
        if let Some(id) = shown.title.clone() {
            let title = tool("selection-title", false, p)
                .child("Title")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        // The page, which holds the keys otherwise, would take them back.
                        window.prevent_default();
                        this.type_title(id.clone(), window, cx);
                    }),
                );
            tools = tools.child(title);
        }
        let duplicate = icon_tool("selection-duplicate", icons::DUPLICATE, p)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.duplicate(cx);
                }),
            )
            .test_support();
        let delete = icon_tool("selection-delete", Icon::Trash, p)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.delete(cx);
                }),
            )
            .test_support();
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(selecting::WIDE))
                .flex()
                .justify_center()
                .child(tools.child(duplicate).child(delete))
                .into_any_element(),
        )
    }
}

/// File cards: their files read off the main thread, watched, and opened; link cards opened.
impl CanvasView {
    /// What the file card `file` shows of its file, once read.
    fn preview(&self, file: &FileCard) -> Option<&Preview> {
        self.files.preview(file)
    }

    /// Whether `card` is a file card that leads nowhere: no file named, none there, or one
    /// refused.
    fn broken(&self, card: &Card) -> bool {
        match &card.kind {
            CardKind::File(file) if file.path.is_none() => true,
            CardKind::File(file) => self.preview(file).is_some_and(Preview::is_broken),
            _ => false,
        }
    }

    /// Whether `card` is a file card that shows an image.
    fn is_image(&self, card: &Card) -> bool {
        match &card.kind {
            CardKind::File(file) => self.files.card_image(file).is_some(),
            _ => false,
        }
    }

    /// The image of the file at `path`, its bytes `image` as they were read and checked, drawn at
    /// `at` in its card: an animation as `played` draws it; a png or a jpeg by GPUI as the
    /// reader's images are; an SVG drawn at its size once the board rests, a tinted box until it
    /// is (GPUI would draw it at twice its own size).
    fn image(
        &self,
        path: &Path,
        picture: Picture,
        image: &Arc<Image>,
        played: Option<AnyElement>,
        at: Area,
        p: &Palette,
    ) -> AnyElement {
        let place = |element: Div| {
            element
                .absolute()
                .left(px(at.x))
                .top(px(at.y))
                .w(px(at.width))
                .h(px(at.height))
        };
        if let Some(played) = played {
            return place(div().child(played)).into_any_element();
        }
        if !picture.svg {
            return place(div().child(img(image.clone()).size_full())).into_any_element();
        }
        match self.files.sharp.get(path).and_then(|s| s.drawn.as_ref()) {
            Some((_, image)) => place(div().child(img(image.clone()).size_full())),
            None => place(div().bg(image_tint(p))),
        }
        .into_any_element()
    }

    /// The SVGs of the image cards in sight (`seen`), drawn again off the main thread at the
    /// width, in device pixels, they are seen at, when theirs is too small or more than twice too
    /// large; those no longer in sight let go. While the camera zooms, one drawn already stays,
    /// scaled, until the board rests: a drawing for each step would be thrown away at the next.
    fn sharpen(
        &mut self,
        seen: &Area,
        camera: Camera,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scale = window.scale_factor();
        let resting = !self.gesturing && self.flight.is_none();
        let mut wanted: HashMap<PathBuf, (u32, u32, Arc<Image>)> = HashMap::new();
        let mut loaded = Vec::new();
        for card in self.file.cards.iter().filter(|card| card.area.meets(seen)) {
            if let (Some(path), Some(image)) = (&card.background, self.files.background(card)) {
                loaded.push((path.clone(), image.clone()));
            }
            let CardKind::File(file) = &card.kind else {
                continue;
            };
            let (Some((picture, image)), Some(path)) = (self.files.card_image(file), &file.path)
            else {
                continue;
            };
            // An animation's bytes are never handed to GPUI: its frames are, by its view.
            if self.files.card_frames(file).is_some() {
                continue;
            }
            if !picture.svg {
                loaded.push((path.clone(), image.clone()));
                continue;
            }
            let area = camera.on_screen(card.area);
            let at = image_box(area, edge_width(camera.zoom, false), picture);
            let (width, height) = sharp_size(at.width * scale, at.height * scale);
            let most = wanted
                .entry(path.clone())
                .or_insert_with(|| (0, 0, image.clone()));
            if width > most.0 {
                (most.0, most.1) = (width, height);
            }
        }
        let files = &mut self.files;
        for (path, image) in loaded {
            files.load(path, &image);
        }
        files.sharp.retain(|path, sharp| {
            let kept = wanted.contains_key(path);
            if !kept && let Some((_, image)) = sharp.drawn.take() {
                files.retired.push(image);
            }
            kept
        });
        for (path, (width, height, svg)) in wanted {
            let sharp = files.sharp.entry(path.clone()).or_default();
            if !sharp.wants(width) || (!resting && sharp.drawn.is_some()) {
                continue;
            }
            sharp.asked = Some(width);
            let renderer = cx.svg_renderer();
            let drawn_from = svg.id();
            let work = cx.background_executor().spawn(async move {
                let image = draw_svg(&renderer, svg.bytes(), width, height);
                (path, image)
            });
            cx.spawn(async move |this, cx| {
                let (path, image) = work.await;
                this.update(cx, |this, cx| {
                    this.sharpened(path, width, drawn_from, image, cx)
                })
                .ok();
            })
            .detach();
        }
    }

    /// An SVG drawn `width` wide off the main thread from the bytes whose id is `drawn_from`, put
    /// in place unless another width was asked for meanwhile, or its file read again since; one
    /// that could not be drawn stays a tinted box, and is not asked again at that width (each
    /// frame would ask for it, and fail, again).
    fn sharpened(
        &mut self,
        path: PathBuf,
        width: u32,
        drawn_from: u64,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        let files = &mut self.files;
        let now = files
            .previews
            .get(&path)
            .and_then(|shown| drawn(shown.preview.as_ref()))
            .map(|(_, svg)| svg.id());
        // Drawn from bytes read before: the drawing of those read since is asked for apart.
        if now != Some(drawn_from) {
            if let Some(image) = image {
                files.retired.push(image);
            }
            return;
        }
        let Some(sharp) = files.sharp.get_mut(&path) else {
            if let Some(image) = image {
                files.retired.push(image);
            }
            return;
        };
        if sharp.asked != Some(width) {
            if let Some(image) = image {
                files.retired.push(image);
            }
            return;
        }
        sharp.asked = None;
        let Some(image) = image else {
            sharp.failed = Some(width);
            return;
        };
        sharp.failed = None;
        if let Some((_, old)) = sharp.drawn.replace((width, image)) {
            files.retired.push(old);
        }
        cx.notify();
    }

    /// The files the file cards show now: those not read yet are read, those no card shows any
    /// more let go, and their folders watched; those refused neither read nor watched.
    fn want_files(&mut self, cx: &mut Context<Self>) {
        // In the canvas's order: the images read first are those the room is kept for.
        let mut wanted: HashSet<PathBuf> = HashSet::new();
        let ordered: Vec<PathBuf> = self
            .file
            .cards
            .iter()
            .filter_map(Card::shows)
            .filter(|path| wanted.insert((*path).clone()))
            .cloned()
            .collect();
        let files = &mut self.files;
        files.previews.retain(|path, _| wanted.contains(path));
        // What no card shows any more is let go of.
        let gone: Vec<PathBuf> = files
            .loaded
            .keys()
            .chain(files.sharp.keys())
            .filter(|path| !wanted.contains(*path))
            .cloned()
            .collect();
        for path in &gone {
            files.forget(path);
        }
        for path in &ordered {
            files.refuse(path);
        }
        let new: Vec<PathBuf> = ordered
            .into_iter()
            .filter(|path| !files.previews.contains_key(path))
            .collect();
        self.watch_folders(cx);
        self.read_files(new, cx);
    }

    /// Watches the folders of the files the cards show, and no other.
    fn watch_folders(&mut self, cx: &mut Context<Self>) {
        let wanted = self.files.folders(&self.file.cards);
        if self.files.watch.is_none() && !wanted.is_empty() {
            self.files.watch = watch_files(cx);
        }
        if let Some((folders, ..)) = &mut self.files.watch {
            folders.set(wanted);
        }
    }

    /// Reads `paths` off the main thread, one after the other, each put in place as soon as it
    /// is read unless it was asked for again meanwhile; what they showed before stays until
    /// then.
    fn read_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let asked = self.files.ask(&paths);
        let ink = match self.slide {
            Some(slide) => render::hex(slide.palette.text),
            None => render::ink(cx),
        };
        let bounds = self.file.bounds.clone();
        let (send, mut read) = futures::channel::mpsc::channel(READ_AHEAD);
        cx.background_executor()
            .spawn(read_each(paths, ink, bounds, send))
            .detach();
        cx.spawn(async move |this, cx| {
            while let Some(first) = read.next().await {
                // What was read meanwhile is put in place in the same frame.
                let mut batch = vec![first];
                while let Ok(more) = read.try_recv() {
                    batch.push(more);
                }
                if this
                    .update(cx, |this, cx| this.files_read(asked, batch, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Files read off the main thread, for the reads `asked`.
    fn files_read(&mut self, asked: u64, read: Vec<(PathBuf, Preview)>, cx: &mut Context<Self>) {
        let room = match self.embedded {
            true => EMBEDDED_ROOM,
            false => document::IMAGES_MOST,
        };
        // A link on the way to one leads elsewhere since: refused now, or no longer.
        let judged = read.iter().any(|(path, preview)| {
            matches!(preview, Preview::Refused(_)) != self.files.refused.contains_key(path)
        });
        if self.files.put(asked, read, room) {
            if judged {
                self.watch_folders(cx);
            }
            self.fill_drawn(cx);
            cx.notify();
        }
    }

    /// Something changed in the folders of the files: those touched are read and checked again,
    /// an image then handed to GPUI as its new bytes, an SVG drawn again from them.
    fn files_touched(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let touched = self.files.touched(&paths);
        self.read_files(touched, cx);
    }

    /// The diagrams and code's colours the text cards and the files shown need, drawn off the
    /// main thread.
    fn fill_drawn(&mut self, cx: &mut Context<Self>) {
        let mut wanted = self.file.wanted();
        for card in &self.file.cards {
            if let CardKind::File(file) = &card.kind
                && let Some(Preview::Markdown(doc)) = self.preview(file)
            {
                let section = canvas_files::section(doc, file.subpath.as_deref());
                let blocks = &doc.blocks[section.blocks];
                document::diagrams(blocks, &mut wanted.diagrams);
                document::code_blocks(blocks, &mut wanted.code);
            }
        }
        let of: fn(&mut Self) -> &mut Drawn = |this| &mut this.drawn;
        match self.slide {
            Some(slide) => {
                let font = cx.global::<Config>().font.clone();
                self.drawn
                    .fill_in(wanted, &[], of, &slide.palette, font, cx);
            }
            None => self.drawn.fill(wanted, &[], of, cx),
        }
    }

    /// A double click or a Ctrl-click on the card `id`: a file card opens its file in the
    /// reader, at its heading; a link card its address, by the desktop, when it is the web's or
    /// a mail's. False when it is neither.
    fn open_card(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(card) = self.file.cards.iter().find(|card| card.id == id) else {
            return false;
        };
        match &card.kind {
            CardKind::File(file) => {
                let Some(path) = file.path.clone() else {
                    toast(Toast::failure("This card names no file"), cx);
                    return true;
                };
                // As a wikilink refused opens nothing.
                if let Some(Preview::Refused(why)) = self.preview(file) {
                    toast(Toast::failure(format!("{}: {why}", card.title)), cx);
                    return true;
                }
                let anchor = match self.preview(file) {
                    Some(Preview::Markdown(doc)) => {
                        canvas_files::section(doc, file.subpath.as_deref()).anchor
                    }
                    _ => None,
                };
                let jump = anchor.map_or(Jump::Top, Jump::Anchor);
                let (reader, name) = (self.reader.clone(), card.written().to_string());
                // The reader lets this board go as it opens the file: not while it is updated.
                window.defer(cx, move |window, cx| {
                    reader
                        .update(cx, |reader, cx| {
                            reader.open_linked(path, &name, jump, window, cx)
                        })
                        .ok();
                });
                true
            }
            CardKind::Link => {
                let url = card.title.trim().to_string();
                match document::target(&url) {
                    document::Target::Web => cx.open_url(&url),
                    _ => toast(
                        Toast::failure(format!(
                            "Not opened: {url}. Only http, https and mailto links open from here"
                        )),
                        cx,
                    ),
                }
                true
            }
            _ => false,
        }
    }
}

/// The keys: the reader's page holds them for the board, never the board itself.
impl CanvasView {
    /// `element`, the board or one of its bars, gives the board the keys as it is pressed: a bar
    /// hides the page from the press, which would otherwise leave them where they were, in the
    /// tree, whose `Delete` deletes a file. Named `name` for the tests.
    pub(crate) fn takes_keys<E: InteractiveElement>(
        name: &'static str,
        element: E,
        cx: &Context<Self>,
    ) -> E {
        let pressed = cx
            .listener(|this: &mut Self, _: &MouseDownEvent, window, cx| this.take_keys(window, cx));
        element
            .debug_selector(|| name.to_string())
            .capture_any_mouse_down(pressed)
    }

    /// The page takes the keys, unless it has them or something in it does (a card typed in).
    fn take_keys(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reader) = self.reader.upgrade() else {
            return;
        };
        let page = reader.read(cx).focus_handle().clone();
        if !page.contains_focused(window, cx) {
            window.focus(&page, cx);
        }
    }
}

/// What the window's tests ask of its board.
#[cfg(test)]
impl CanvasView {
    pub fn selected(&self) -> &[String] {
        &self.edits.selected
    }

    pub fn selected_edge(&self) -> Option<&str> {
        self.edits.edge.as_deref()
    }

    /// The canvas as it is edited, written yet or not.
    pub fn edited(&self) -> &Canvas {
        let read = &*self.file.canvas;
        self.edits.board.as_ref().map_or(read, Board::canvas)
    }

    /// Where the canvas's point (`x`, `y`) is drawn, in the window.
    pub fn in_window(&self, x: f32, y: f32) -> Point<Pixels> {
        let (camera, bounds) = (self.camera.unwrap(), self.bounds.unwrap());
        let (x, y) = camera.to_screen(x, y);
        bounds.origin + point(px(x), px(y))
    }
}

/// Files dropped onto the board: each image a file card. The board has the keys from the drop on,
/// before the files are read: a drag from the tree left them there.
impl CanvasView {
    /// Files dropped from outside the window (the file manager): each image a file card where it
    /// was dropped; what is not one said.
    fn dropped(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.take_keys(window, cx);
        let at = self.pointed(window);
        self.drop_files(paths.paths(), false, at, cx);
    }

    /// A file dragged from the tree: an image as one dropped from outside the window is, any
    /// other file a file card, as Obsidian makes one.
    fn dropped_from_tree(&mut self, file: &TreeFile, window: &mut Window, cx: &mut Context<Self>) {
        file.take();
        self.take_keys(window, cx);
        let at = self.pointed(window);
        self.drop_files(std::slice::from_ref(&file.path), true, at, cx);
    }

    /// The canvas's point under the pointer, once the board is laid out.
    fn pointed(&self, window: &Window) -> Option<(f32, f32)> {
        let (camera, bounds) = (self.camera?, self.bounds?);
        Some(drop_point(camera, bounds, window.mouse_position()))
    }

    /// `paths` dropped at the canvas's point `at`: the images' sizes read off the main thread,
    /// then each a file card there; with `any`, each other file a file card too, else said left
    /// out. One its card would refuse, out of the vault, makes none.
    fn drop_files(
        &mut self,
        paths: &[PathBuf],
        any: bool,
        at: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = at else {
            return;
        };
        let (images, mut others): (Vec<PathBuf>, Vec<PathBuf>) = paths
            .iter()
            .cloned()
            .partition(|path| model::is_card_image(path));
        let files = if any {
            std::mem::take(&mut others)
        } else {
            Vec::new()
        };
        if !others.is_empty() {
            toast(Toast::failure(left_out(&names(&others))), cx);
        }
        if images.is_empty() && files.is_empty() {
            return;
        }
        let (ink, bounds) = (render::ink(cx), self.file.bounds.clone());
        let work = cx.background_executor().spawn(async move {
            let bounds = bounds.as_ref();
            let read: Vec<(PathBuf, Preview)> = images
                .into_iter()
                .map(|path| {
                    let preview = canvas_files::read_within(&path, &ink, bounds);
                    (path, preview)
                })
                .collect();
            let files: Vec<(PathBuf, Option<String>)> = files
                .into_iter()
                .map(|path| {
                    let why = bounds.and_then(|bounds| bounds.refuses(&path));
                    (path, why)
                })
                .collect();
            (read, files)
        });
        cx.spawn(async move |this, cx| {
            let (read, files) = work.await;
            this.update(cx, |this, cx| this.drop_images(at, read, files, cx))
                .ok();
        })
        .detach();
    }

    /// Images dropped at the canvas's point `at`, read, and other `files`, each with why it is
    /// refused when it is, which is said: a file card for each other,
    /// written at once and selected, its path named by [`card_name`] from the canvas's
    /// [`model::CardRoot`]; an image it cannot show said.
    fn drop_images(
        &mut self,
        at: (f32, f32),
        read: Vec<(PathBuf, Preview)>,
        files: Vec<(PathBuf, Option<String>)>,
        cx: &mut Context<Self>,
    ) {
        // From the root the canvas was read with, as Obsidian names it.
        let root = match self.file.root.as_ref().map(|cards| cards.root.as_path()) {
            Some(root) if !root.as_os_str().is_empty() => std::path::absolute(root).ok(),
            _ => std::path::absolute(&self.edits.path)
                .ok()
                .and_then(|path| path.parent().map(Path::to_path_buf)),
        };
        let (mut images, mut refused, mut unnamed) = (Vec::new(), Vec::new(), Vec::new());
        // The images let in, besides those the board holds, and what they take.
        let (mut counted, mut more) = (HashSet::new(), 0);
        for (path, preview) in read {
            let named = card_name(root.as_deref(), &path);
            match (preview, named) {
                (Preview::Image(picture, image, frames), Some(named)) => {
                    // The file as the board will hold it for its card: found as `card` finds it.
                    let held = found(self.file.root.as_ref(), &named);
                    let most = document::IMAGES_MOST;
                    let taken = taken_by(&image, frames.as_deref());
                    match self
                        .files
                        .let_in(&held, taken, &mut counted, &mut more, most)
                    {
                        Some(why) => refused.push((path, Some(why))),
                        None => images.push((named, Some(picture))),
                    }
                }
                // The canvas is JSON: a path that is not UTF-8 cannot be written in it.
                (Preview::Image(..), None) => unnamed.push(path),
                (Preview::Refused(why) | Preview::Unread(why), _) => {
                    refused.push((path, Some(why)))
                }
                _ => refused.push((path, None)),
            }
        }
        for (path, why) in files {
            if let Some(why) = why {
                toast(Toast::failure(format!("{}: {why}", name(&path))), cx);
                continue;
            }
            match card_name(root.as_deref(), &path) {
                Some(named) => images.push((named, None)),
                None => unnamed.push(path),
            }
        }
        if !refused.is_empty() {
            toast(Toast::failure(refusals(&refused)), cx);
        }
        if !unnamed.is_empty() {
            toast(
                Toast::failure(format!(
                    "Its path cannot be written in the canvas, not being UTF-8: {}",
                    names(&unnamed)
                )),
                cx,
            );
        }
        if images.is_empty() || self.edits.held.is_some() {
            return;
        }
        self.stop_typing(cx);
        let mut ids = Vec::new();
        let made = self.edit(
            |canvas| {
                let nodes = dropped_cards(canvas, at, &images);
                ids = nodes
                    .iter()
                    .filter_map(|node| node.id().map(str::to_string))
                    .collect();
                nodes.into_iter().map(Op::add_node).collect()
            },
            cx,
        );
        if made {
            self.edits.selected = ids;
            self.edits.edge = None;
            self.show_texts(cx);
            self.save(cx);
        }
    }
}

/// The canvas's point under the window's `position`, on a board at `bounds` seen by `camera`.
fn drop_point(camera: Camera, bounds: Bounds<Pixels>, position: Point<Pixels>) -> (f32, f32) {
    let (x, y) = local(position, bounds);
    camera.to_canvas(x, y)
}

/// The path a file card dropped onto the canvas names `path` by, from `root`, the canvas's
/// [`model::CardRoot`] (the vault's root, else the canvas's folder): none without one, or when it
/// is not UTF-8.
fn card_name(root: Option<&Path>, path: &Path) -> Option<String> {
    root.and_then(|root| model::relative(root, &std::path::absolute(path).ok()?))
}

/// How many files a card shows are read ahead of the board putting them in place.
const READ_AHEAD: usize = 2;

/// Reads `paths` as their cards show them, those out of `bounds` refused, one after the other,
/// each sent as soon as it is read: the first are drawn while the others are read. `send` holds a few at most, waiting for the
/// board to take them: an image is held whole until then. Ends when the board lets go.
async fn read_each(
    paths: Vec<PathBuf>,
    ink: String,
    bounds: Option<wikilink::Bounds>,
    mut send: futures::channel::mpsc::Sender<(PathBuf, Preview)>,
) {
    for path in paths {
        let preview = canvas_files::read_within(&path, &ink, bounds.as_ref());
        if send.send((path, preview)).await.is_err() {
            break;
        }
    }
}

/// The room between two images dropped together, in the canvas's pixels.
const DROP_GAP: f32 = 40.;

/// The file cards of files dropped at the canvas's point `at`, each named by its path from the
/// canvas's [`model::CardRoot`]: an image's [`model::IMAGE_CARD_WIDTH`] wide and as high as its
/// aspect makes it, another file's (no picture) of Obsidian's size; the first centred on the
/// point, the others in a row to its right, their tops in line.
pub fn dropped_cards(
    canvas: &Canvas,
    at: (f32, f32),
    files: &[(String, Option<Picture>)],
) -> Vec<Node> {
    let mut x = f64::from(at.0) - model::IMAGE_CARD_WIDTH / 2.;
    let mut top = None;
    let mut taken = HashSet::new();
    files
        .iter()
        .map(|(file, picture)| {
            let (width, height) = match picture {
                Some(picture) => {
                    model::image_card_size(f64::from(picture.width), f64::from(picture.height))
                }
                None => model::default_size(NodeKind::File, None),
            };
            let y = *top.get_or_insert((f64::from(at.1) - height / 2.).round());
            let rect = Rect {
                x: x.round(),
                y,
                width,
                height,
            };
            x += width + f64::from(DROP_GAP);
            // Made one after the other on the same canvas: an id each.
            let id = loop {
                let id = canvas.new_id();
                if taken.insert(id.clone()) {
                    break id;
                }
            };
            Node::new_file(&id, file, rect)
        })
        .collect()
}

/// What is said of the files dropped that make no card, by their `names`: the images that make
/// one, as [`model::is_card_image`] finds them.
fn left_out(names: &str) -> String {
    format!("Only a png, jpeg, gif, webp or svg image makes a card here: {names} left out")
}

/// The names of `paths`, for a message: the files' own, without their folders.
fn names(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| name(path))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A file's own name, without its folder.
fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// What is said of images dropped that make no card: each named, with why it is not drawn when
/// that is known (too large, not a regular file...).
fn refusals(refused: &[(PathBuf, Option<String>)]) -> String {
    let said: Vec<String> = refused
        .iter()
        .map(|(path, why)| match why {
            Some(why) => format!("{} ({})", name(path), why.trim_end_matches('.')),
            None => name(path),
        })
        .collect();
    format!("Not an image it can show: {}", said.join(", "))
}

/// A watch on the folders of a canvas's files, its events read on the board; none when the
/// system gives no watch, said once.
fn watch_files(cx: &mut Context<CanvasView>) -> Option<(watch::Folders, Task<()>, Task<()>)> {
    match watch::Folders::new() {
        Ok((folders, mut events, work)) => {
            let worker = cx.background_executor().spawn(work);
            let task = cx.spawn(async move |this, cx| {
                while let Some(mut paths) = events.next().await {
                    // A burst of writes is read once.
                    while let Ok(more) = events.try_recv() {
                        paths.extend(more);
                    }
                    if this
                        .update(cx, |this, cx| this.files_touched(paths, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            });
            Some((folders, task, worker))
        }
        Err(error) => {
            eprintln!("rature: the files of this canvas are not followed: {error}");
            None
        }
    }
}

/// What a link card's header names: the site of its address, or its scheme (`mailto`).
fn link_host(url: &str) -> String {
    let url = url.trim();
    let host = match url.split_once("://") {
        Some((_, rest)) => rest.split(['/', '?', '#']).next().unwrap_or(rest),
        None => url.split(':').next().unwrap_or(url),
    };
    host.to_string()
}

/// Whether a press on a file or link card opens it: a double click, or a Ctrl-click that did not
/// fall on a link or an image of its preview (`on_link`), which the click follows instead.
fn opens_card(double: bool, control: bool, on_link: bool) -> bool {
    double || (control && !on_link)
}

/// What a click on a card's Markdown follows: the link or image it fell on (`clicked`), with
/// Ctrl held only. Taken at every click, so that one is never followed by a later click.
fn followed(clicked: Option<String>, modifiers: Modifiers) -> Option<String> {
    clicked.filter(|_| modifiers.secondary())
}

/// A press on the board starts a new click: the link an earlier click fell on, which no card's
/// Markdown took, is dropped. A deleted card's ghost has no click of its own to take the link
/// of its text: kept, the next Ctrl-click on a card, off any link, would follow it.
fn new_click(clicked: &mut Option<String>) {
    *clicked = None;
}

impl Host for CanvasView {
    /// A Markdown card's animated image is not played by GPUI, which would have the whole board
    /// drawn again at each frame: by its own view instead ([`crate::canvas_animation`]).
    const PLAYS: bool = false;

    fn link_clicked(&mut self, link: String) {
        self.clicked_link = Some(link);
    }

    fn follow(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Embedded, a click anywhere opens the canvas: the page follows that.
        if self.embedded {
            return;
        }
        #[cfg(test)]
        zoom_tests::FOLLOWED.set(Some(link.to_string()));
        let (reader, link) = (self.reader.clone(), link.to_string());
        // The reader may open another file and let this board go: not while it is updated.
        window.defer(cx, move |window, cx| {
            reader
                .update(cx, |reader, cx| reader.follow_link(&link, window, cx))
                .ok();
        });
    }

    fn summary_clicked(&mut self, key: &str, cx: &mut Context<Self>) {
        self.clicked_link = None;
        self.drawn.toggle(key);
        cx.notify();
    }

    fn copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        toast(Toast::success(what.to_string()), cx);
    }
}

/// The minimap ([`minimap`]) and the search of the cards ([`Find`]).
impl CanvasView {
    /// `o`: the minimap shown, or hidden, whether the whole board is in sight or not.
    pub fn toggle_minimap(&mut self, cx: &mut Context<Self>) {
        let shown = match (self.camera, self.bounds) {
            (Some(camera), Some(bounds)) => {
                let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let seen = camera.seen(width, height, 0.);
                minimap::shown(self.minimap.asked, self.file.all, seen)
            }
            _ => self.minimap.asked.unwrap_or(false),
        };
        self.minimap.asked = Some(!shown);
        self.minimap.held = None;
        cx.notify();
    }

    /// The minimap at the board's bottom right corner, when it is shown and the board has room
    /// for it: a press in it moves the camera there, a drag goes on moving it.
    fn minimap_layer(
        &mut self,
        camera: Camera,
        bounds: Bounds<Pixels>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let room = width >= minimap::WIDTH + 2. * minimap::INSET
            && height >= minimap::HEIGHT + 2. * minimap::INSET;
        let seen = camera.seen(width, height, 0.);
        if !room || !minimap::shown(self.minimap.asked, self.file.all, seen) {
            return None;
        }
        let map = match self.minimap.held {
            Some(map) => map,
            None => {
                let extent = minimap::extent(self.file.all, seen);
                minimap::fit(extent, minimap::WIDTH, minimap::HEIGHT)?
            }
        };
        let blocks = self.minimap.blocks(&self.file, p);
        let painted = minimap::painted(map, blocks, self.find.areas(), seen, p);
        // While it drags, the pointer is followed wherever it goes, over the board or not.
        let follow = self.minimap.held.is_some().then(|| {
            let this = cx.entity().downgrade();
            let (moved, released) = (this.clone(), this);
            canvas(
                |_, _, _| (),
                move |_, (), window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        moved
                            .update(cx, |this, cx| {
                                if event.pressed_button == Some(MouseButton::Left) {
                                    this.drag_minimap(event.position, cx);
                                } else {
                                    // Its release was missed.
                                    this.release_minimap(cx);
                                }
                            })
                            .ok();
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                            released
                                .update(cx, |this, cx| this.release_minimap(cx))
                                .ok();
                        }
                    });
                },
            )
            .absolute()
            .size_full()
        });
        let element = div()
            .id("minimap")
            .absolute()
            .right(px(minimap::INSET))
            .bottom(px(minimap::INSET))
            .w(px(minimap::WIDTH))
            .h(px(minimap::HEIGHT))
            .rounded(px(8.))
            .overflow_hidden()
            .shadow_md()
            // The board below sees neither the pointer nor its press: no selection, no pan.
            .occlude()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.press_minimap(map, event.position, cx);
                }),
            )
            .child(painted)
            .children(follow);
        Some(Self::takes_keys("minimap", element, cx).into_any_element())
    }

    /// The pointer pressed the minimap, drawn by `map`, at `position` in the window: the camera
    /// goes there at once, and follows the pointer while it drags, the map held as it was.
    fn press_minimap(&mut self, map: Camera, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.minimap.held = Some(map);
        self.drag_minimap(position, cx);
    }

    /// The pointer, holding the minimap, at `position` in the window: the camera centred on the
    /// canvas's point under it, at its zoom.
    fn drag_minimap(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(map), Some(camera), Some(bounds)) = (self.minimap.held, self.camera, self.bounds)
        else {
            return;
        };
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let at = position - minimap_origin(bounds);
        let at = (f32::from(at.x), f32::from(at.y));
        self.touch(cx);
        self.camera = Some(minimap::pressed(camera, map, at, width, height));
        cx.notify();
    }

    fn release_minimap(&mut self, cx: &mut Context<Self>) {
        if self.minimap.held.take().is_some() {
            cx.notify();
        }
    }

    /// The reader's search looks for `query` now: the cards holding it found, and marked.
    pub fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        self.find.set(query, &self.file.cards);
        cx.notify();
    }

    /// How many cards the search finds.
    pub fn found(&self) -> usize {
        self.find.count()
    }

    /// Enter in the search's field (`first`): the camera frames the first match, or the last
    /// when not `forward`; `n` or `Shift-N`: the next match, or the one before, round the end.
    /// False when nothing is found.
    pub fn go_to_match(&mut self, first: bool, forward: bool, cx: &mut Context<Self>) -> bool {
        // Cards moved, made or deleted on the board since it was read: found where they are.
        self.find.refresh(&self.file.cards);
        let place = if first {
            self.find.first(forward)
        } else {
            self.find.step(forward)
        };
        let Some(area) = place
            .and_then(|place| self.file.cards.get(place))
            .map(|card| card.area)
        else {
            return false;
        };
        cx.notify();
        let Some(bounds) = self.bounds else {
            return true;
        };
        let now = cx.background_executor().now();
        // Asked for, as `--show`: an outside write does not take the camera away at once.
        self.touched = Some(now);
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        self.fly(Camera::framing(area, width, height), now, cx);
        true
    }

    /// The cards among `shown` the search finds, outlined while it is on, the one the camera
    /// went to the stronger; painted over the cards, in one element.
    fn found_layer(&self, shown: &[&Card], camera: Camera, p: &Palette) -> Option<AnyElement> {
        self.find.query()?;
        let marked: Vec<(Area, bool)> = shown
            .iter()
            .filter_map(|card| Some((camera.on_screen(card.area), self.find.marks(card)?)))
            .collect();
        if marked.is_empty() {
            return None;
        }
        // The note's hits are marked in its yellow.
        let (ink, zoom, clear) = (p.wait, camera.zoom, hsla(0., 0., 0., 0.));
        let layer = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                for (area, current) in marked {
                    let (out, width) = if current { (4., 3.) } else { (2., 1.5) };
                    let at = Bounds::new(
                        bounds.origin + point(px(area.x - out), px(area.y - out)),
                        size(px(area.width + 2. * out), px(area.height + 2. * out)),
                    );
                    window.paint_quad(quad(
                        at,
                        px(8. * zoom + out),
                        clear,
                        px(width),
                        ink,
                        BorderStyle::Solid,
                    ));
                }
            },
        );
        Some(layer.absolute().size_full().into_any_element())
    }
}

/// Where the minimap stands in the window, at the bottom right corner of the board laid out at
/// `bounds`.
fn minimap_origin(bounds: Bounds<Pixels>) -> Point<Pixels> {
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    bounds.origin
        + point(
            px(width - minimap::INSET - minimap::WIDTH),
            px(height - minimap::INSET - minimap::HEIGHT),
        )
}

/// The toolbar ([`toolbar`]): the tool chosen, its press on the board, its actions.
impl CanvasView {
    /// The bar, at the foot of the board laid out at `bounds`, above the minimap when it is
    /// shown (`mapped`) and the board too narrow for both side by side.
    fn toolbar(&self, bounds: Bounds<Pixels>, mapped: bool, cx: &mut Context<Self>) -> AnyElement {
        let edits = &self.edits;
        let can = Can::new(edits.board.as_ref(), &edits.selected, edits.edge.as_deref());
        let bottom = toolbar::bottom(f32::from(bounds.size.width), mapped);
        toolbar::bar(self.tools, can, bottom, cx)
    }

    /// The frame of the group being drawn, once the pointer went past [`SLOP`].
    fn framing(&self, p: &Palette) -> Option<AnyElement> {
        match &self.edits.held {
            Some(Held::Framing {
                from,
                at,
                going: true,
            }) => Some(toolbar::frame(*from, *at, crate::kit::link(p))),
            _ => None,
        }
    }

    /// A button of the bar pressed: its tool chosen, the image's file chooser opened; or its
    /// action done, as its key does. What was typed is written first.
    pub(crate) fn press_bar(&mut self, press: Press, cx: &mut Context<Self>) {
        if self.edits.held.is_some() {
            return;
        }
        self.stop_typing(cx);
        match press {
            Press::Tool(tool) => {
                // Its chooser is open already when it is the tool chosen.
                let pick = tool == Tool::Image && self.tools.chosen() != Tool::Image;
                let mut tools = self.tools;
                tools.press(press);
                self.set_tools(tools, cx);
                if pick {
                    self.pick_image(cx);
                }
            }
            Press::Act(Act::Undo) => self.undo(false, cx),
            Press::Act(Act::Redo) => self.undo(true, cx),
            Press::Act(Act::Delete) => self.delete(cx),
            Press::Act(Act::Duplicate) => self.duplicate(cx),
        }
    }

    /// What the tool chosen makes was made ([`Tools::made`]).
    fn made(&mut self, cx: &mut Context<Self>) {
        let mut tools = self.tools;
        tools.made();
        self.set_tools(tools, cx);
    }

    /// A press on the board, Space not held, with a tool that takes it: the hand pans from
    /// there, the text tool puts a card down there and types in it, the edge's starts an edge
    /// from the card pressed, the group's frames a group. False for the selection, the pen and
    /// the image (the selection's while its chooser is open).
    fn press_tool(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tool = self.tools.chosen();
        if matches!(tool, Tool::Select | Tool::Pen | Tool::Image) {
            return false;
        }
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return false;
        };
        self.stop_typing(cx);
        // What a press before still held is let go, never written by this one's release.
        self.edits.click = None;
        self.edits.held = None;
        self.pointer = None;
        let at = event.position;
        let (x, y) = local(at, bounds);
        match tool {
            Tool::Hand => self.panning = Some(at),
            Tool::Text => {
                let (x, y) = camera.to_canvas(x, y);
                self.make_card(x, y, window, cx);
                if self.typing() {
                    self.made(cx);
                }
                // The page, which holds the keys otherwise, would take them back on this press.
                window.prevent_default();
            }
            Tool::Link => {
                let label = self.label_line(camera, cx);
                if let Some((id, side)) = link_from(&self.file.cards, camera, label, x, y) {
                    self.edits.held = Some(Held::Linking {
                        from: at,
                        id,
                        side,
                        at,
                        going: false,
                    });
                }
            }
            Tool::Group => {
                self.edits.held = Some(Held::Framing {
                    from: at,
                    at,
                    going: false,
                });
            }
            Tool::Select | Tool::Pen | Tool::Image => {}
        }
        cx.notify();
        true
    }

    /// A group framed from `from` to `to`, in the window ([`toolbar::framed`]): made under every
    /// card, selected and written; the selection chosen again.
    fn frame_group(&mut self, from: Point<Pixels>, to: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return;
        };
        let corner = |at: Point<Pixels>| {
            let (x, y) = local(at, bounds);
            camera.to_canvas(x, y)
        };
        let (from, to) = (corner(from), corner(to));
        let mut made = None;
        let done = self.edit(
            |canvas| {
                let op = toolbar::framed(canvas, from, to);
                if let Some(Op::AddNode { node, .. }) = &op {
                    made = node.id().map(str::to_string);
                }
                op.into_iter().collect()
            },
            cx,
        );
        if done {
            self.edits.selected = made.into_iter().collect();
            self.edits.edge = None;
            self.show_texts(cx);
            self.save(cx);
            self.made(cx);
        }
    }

    /// The image tool: the desktop's file chooser (the XDG portal), which the window waits for
    /// off its thread.
    fn pick_image(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let (paths, failed) = match chosen.await {
                Ok(Ok(paths)) => (paths.unwrap_or_default(), None),
                Ok(Err(error)) => (Vec::new(), Some(error.to_string())),
                Err(_) => (Vec::new(), None),
            };
            this.update(cx, |this, cx| this.image_picked(paths, failed, cx))
                .ok();
        })
        .detach();
    }

    /// The image chosen (`paths`; none when the chooser was closed, or `failed`), put down at
    /// the middle of the view as one dropped there is, read off the main thread; the selection
    /// chosen again, unless another tool was meanwhile.
    fn image_picked(
        &mut self,
        paths: Vec<PathBuf>,
        failed: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.tools.chosen() == Tool::Image {
            self.made(cx);
        }
        if let Some(why) = failed {
            toast(
                Toast::failure(format!("The file chooser did not open: {why}")),
                cx,
            );
        }
        let middle = match (self.camera, self.bounds) {
            (Some(camera), Some(bounds)) => Some(camera.to_canvas(
                f32::from(bounds.size.width) / 2.,
                f32::from(bounds.size.height) / 2.,
            )),
            _ => None,
        };
        self.drop_files(&paths, false, middle, cx);
    }
}

/// The card a press with the edge's tool at the board's point (`x`, `y`) draws an edge from (a
/// card, a group's label or its background), and its side nearest the pointer.
fn link_from(
    cards: &[Card],
    camera: Camera,
    label: f32,
    x: f32,
    y: f32,
) -> Option<(String, edges::Side)> {
    let id = match hit(cards, camera, label, None, x, y) {
        Hit::Card(id) | Hit::Group(id) => id,
        Hit::Handle(..) | Hit::Empty => return None,
    };
    let card = cards.iter().find(|card| card.id == id)?;
    let (at_x, at_y) = camera.to_canvas(x, y);
    let side = edges::nearest(edge_rect(card.area), edges::Point::new(at_x, at_y));
    Some((id, side))
}

impl Render for CanvasView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = timing::on().then(Instant::now);
        let p = self.colors(cx);
        let quiet = self.slide.is_some_and(|slide| !slide.told);
        let config = cx.global::<Config>().clone();
        self.style = config.canvas_style;
        #[cfg(test)]
        {
            self.grid = config.canvas_grid;
        }
        // Here, where the palette is read: it follows the theme as it fades to another.
        self.line = card_line(&p);
        // What the last two frames did not draw by hand is let go.
        self.sketches.borrow_mut().next_frame();
        let basis = Basis {
            config: config.clone(),
            palette: p,
            query: self.find.query().map(str::to_owned),
            changes: self.changes.held(),
            drawn: self.drawn.stamp,
            scale: window.scale_factor(),
        };
        // Images, drawn close up, take their room once decoded, which nothing tells.
        let boxes = |camera: Camera| Detail::at(camera.zoom) == Detail::Light;
        let resting = !self.gesturing && self.flight.is_none();
        let afar = self.camera.is_some_and(boxes);
        self.stands.frame(basis, afar, resting, &self.file.cards);
        let this = cx.entity().downgrade();
        let (watch, moved, released) = (this.clone(), this.clone(), this);
        let embedded = self.embedded;
        // Where the board is: what the camera frames, and the cards it shows.
        let corner = self.stands.board.clone();
        // When the frame was laid out, then placed: the first of the board to be, as it is drawn.
        let phases = started.map(|started| (started, Rc::new(Cell::new([Duration::ZERO; 2]))));
        let (laid, placed) = (phases.clone(), phases.clone());
        let tracker = canvas(
            move |bounds, window, cx| {
                if let Some((started, phases)) = &laid {
                    phases.set([started.elapsed(); 2]);
                }
                corner.set(bounds.origin);
                let moved = watch
                    .update(cx, |this, cx| {
                        let now = cx.background_executor().now();
                        this.laid_out(bounds, now)
                    })
                    .unwrap_or(false);
                // A notify while the window draws is lost: gpui-fast marks a window to be drawn
                // again only between two draws. The next frame asks for it.
                if moved {
                    window.on_next_frame(move |_, cx| {
                        watch.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            // A pan, or cards held, go on wherever the pointer goes, over the board or not.
            // Listened to at every frame, whatever is held: gpui-fast does not draw between two
            // events, and a tap's press and release come together.
            move |_, _, window, _| {
                if let Some((started, phases)) = &placed {
                    phases.set([phases.get()[0], started.elapsed()]);
                }
                // Embedded, nothing is held, nothing pans.
                if embedded {
                    return;
                }
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        moved
                            .update(cx, |this, cx| this.pointer_moved(event, cx))
                            .ok();
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        released.update(cx, |this, cx| this.release(cx)).ok();
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let mut board = div()
            .id("board")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(p.bg)
            // Embedded, a picture of the canvas: what holds it hears the click, and the wheel
            // scrolls the page.
            .when(!embedded, |board| {
                let tint = mix(p.bg, p.mute, 0.08);
                Self::takes_keys("board", board, cx)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
                    .on_drop(cx.listener(Self::dropped))
                    .on_drop(cx.listener(Self::dropped_from_tree))
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(tint))
                    .drag_over::<TreeFile>(move |style, _, _, _| style.bg(tint))
                    .on_scroll_wheel(cx.listener(Self::wheel))
                    .on_pinch(cx.listener(Self::pinch))
            })
            .when(self.panning.is_some(), |d| {
                d.cursor(CursorStyle::ClosedHand)
            })
            .when(
                (self.space || self.tools.chosen() == Tool::Hand) && self.panning.is_none(),
                |d| d.cursor(CursorStyle::OpenHand),
            )
            .when_some(self.held_cursor(), |d, cursor| d.cursor(cursor))
            .child(tracker);
        let now = cx.background_executor().now();
        if let (Some(flight), Some(bounds)) = (&self.flight, self.bounds) {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            self.camera = Some(flight.at(now, width, height));
            if flight.gone.is_running(now) {
                window.request_animation_frame();
            } else {
                self.flight = None;
            }
        }
        let name = name(&self.edits.path);
        let (Some(camera), Some(bounds)) = (self.camera, self.bounds) else {
            return match quiet {
                true => board.test_support(),
                false => render::saying(board, Said::board(&name, false)).test_support(),
            };
        };
        let seen = camera.seen(
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
            MARGIN,
        );
        let detail = Detail::at(camera.zoom);
        #[cfg(test)]
        {
            self.detail = Some(detail);
        }
        let minimap = match embedded {
            true => None,
            false => self.minimap_layer(camera, bounds, &p, cx),
        };
        let mapped = minimap.is_some();
        if self.slide(cx.background_executor().now()) {
            window.request_animation_frame();
        }
        self.files.let_go(window, cx);
        self.players.let_go(window);
        // Made here, where the window is known: its textures go with the board.
        if self.files.release.is_none() {
            self.files.release = Some(cx.on_release_in(window, |this, window, cx| {
                this.players.clear(window);
                let files = &mut this.files;
                let shown: Vec<PathBuf> = files
                    .loaded
                    .keys()
                    .chain(files.sharp.keys())
                    .cloned()
                    .collect();
                for path in &shown {
                    files.forget(path);
                }
                files.let_go(window, cx);
            }));
        }
        if matches!(detail, Detail::Full) {
            self.sharpen(&seen, camera, window, cx);
        }
        let shown: Vec<&Card> = self
            .file
            .cards
            .iter()
            .filter(|card| card.area.meets(&seen))
            .collect();
        if self.changes.rise(&shown, cx.background_executor().now()) {
            window.request_animation_frame();
        }
        // Drawn at the full detail only: further out, an image card is a tinted box.
        let board_size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let wanted = match detail {
            Detail::Full => {
                animations(&shown, &self.files, camera, board_size, !cx.reduce_motion())
            }
            Detail::Light => Vec::new(),
        };
        self.players
            .show(wanted, window, cx, |board: &mut Self| &mut board.players);
        board = board.children(grid_layer(camera, config.canvas_grid, &p, self.line));
        board = board.children(self.backdrops(&shown, camera, detail, &p));
        let font = config.font_size;
        let (with_edges, raised) = self.edges(board, &seen, camera, font, &p, window, cx);
        board = with_edges;
        // What was deleted or left its place lies below the cards.
        let marks = self.changes.changes();
        let paths = self.pen.paths();
        board = board.children(marks.and_then(|m| m.stroke_ghosts(camera, &seen, &p, &paths)));
        // Every text at the board's scale, whatever the zoom.
        let labels = label_rows(&shown, config.font_size);
        let label = |card: &Card| labels.get(&card.index).copied().flatten();
        board = {
            let (query, players) = (self.find.query(), &self.players);
            let play = |frames: &Arc<RenderImage>| players.met(frames);
            let mut ctx = Ctx::new(&p, &config, camera.zoom, &self.drawn, query, cx);
            ctx.animations = Some(&play);
            ctx.grows = true;
            ctx.boxes = detail == Detail::Light;
            let style = self.style;
            board
                .children(marks.into_iter().flat_map(|m| {
                    let shapes = (&self.sketches, &self.stands);
                    m.ghosts(&ctx, camera, &seen, &p, style, shapes)
                }))
                .children(shown.iter().map(|card| {
                    // What the card shows of an animation is its own view, met once.
                    players.enter(card.index);
                    let drawn = self.full_card(&ctx, card, camera, detail, &p, label(card));
                    players.leave();
                    drawn
                }))
        };
        // Above every card: a caption may lie over the card below its own.
        board = board.children(self.captions(&shown, camera, &p, cx));
        // The labels their edge's cards would hide.
        board = board.children(raised);
        // The pen's marks lie on the cards and their captions, as a proofreader's on the page.
        board = board.children(self.strokes_layer(&seen, camera, &p));
        // Lit above the cards, so that it shows on any of them.
        if self.changes.glowing(now) {
            window.request_animation_frame();
            board = board.children(self.fresh_layer(&shown, camera, now, cx.reduce_motion(), &p));
        }
        // Worked out only for a client that reads it: this runs at every frame.
        if !quiet {
            let (told, full) = match window.is_a11y_active() || cfg!(test) {
                true => self.nodes_told(camera, bounds, cx),
                false => (Vec::new(), false),
            };
            board = render::saying(board, Said::board(&name, full)).children(told);
        }
        // Embedded, nothing is found, typed, selected nor drawn on it, and it has no toolbar.
        if !embedded {
            board = board.children(self.found_layer(&shown, camera, &p));
            board = board.children(self.typed_title(camera, &labels, &p, cx));
            board = board.children(self.selection(camera, &p));
            board = board.children(self.link_layer(camera, &p, cx));
            board = board.children(self.edge_tools(camera, &p, window, cx));
            board = board.children(self.selection_tools(camera, bounds, &p, cx));
            board = board.children(self.pen.tools(&p, cx));
        }
        board = board.children(minimap);
        if !embedded {
            board = board.children(self.framing(&p));
            board = board.child(self.toolbar(bounds, mapped, cx));
        }
        if let Some((started, phases)) = phases {
            let (count, total, built) = (shown.len(), self.file.cards.len(), started.elapsed());
            let sketches = self.sketches.clone();
            // Painted last: the frame's cost on the main thread, its layout included.
            board = board.child(
                canvas(
                    |_, _, _| (),
                    move |_, (), _, _| {
                        let ms = |d: Duration| d.as_secs_f64() * 1000.;
                        // This frame's included: it is painted last.
                        let sketched = sketches.borrow().built();
                        eprintln!(
                            "rature: canvas frame: {count} of {total} cards, {detail:?} at zoom {:.2} from ({:.0}, {:.0}): built in {:.2} ms, painted {:.2} ms after (laid out at {:.2}, placed at {:.2}); {sketched} shapes drawn by hand built so far",
                            camera.zoom,
                            camera.x,
                            camera.y,
                            ms(built),
                            ms(started.elapsed()),
                            ms(phases.get()[0]),
                            ms(phases.get()[1]),
                        );
                    },
                )
                .absolute()
                .size_0(),
            );
        }
        board.test_support()
    }
}

#[cfg(test)]
mod tests {
    // Not the glob: GPUI's own `test` attribute would come with it.
    use super::{
        Area, Camera, CanvasFile, Corner, Detail, HANDLE, Hit, MAX_ZOOM, MIN_SIZE, MIN_ZOOM, ROOM,
        STEP, Tint, Typed, caption_spot, carried, deleting, edge_id, handle_at, handle_beside, hit,
        moved, placing, rebased, resized, tint, typing_ops,
    };
    use super::{embedded_height, lost, write_now};
    use crate::canvas::Canvas;
    use crate::canvas_board::{Board, Saved};
    use crate::canvas_ops::{Op, Report};
    use crate::canvas_text;
    use gpui_design_system::Palette;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// `f` follows a canvas's changes and finds a file anywhere else, the keys bound in `main`'s
    /// order: the board's, then the window's, which win a tie.
    #[test]
    fn f_follows_on_a_canvas_and_finds_a_file_elsewhere() {
        use super::{ToggleFollow, keys};
        use crate::workspace::{self, FindFile};
        use gpui_kit::{KeyContext, Keymap, Keystroke};
        let mut keymap = Keymap::new(keys());
        keymap.add_bindings(workspace::keys());
        let f = [Keystroke::parse("f").unwrap()];
        let first = |contexts: &[&str]| {
            let stack: Vec<KeyContext> = contexts
                .iter()
                .map(|context| KeyContext::parse(context).unwrap())
                .collect();
            let (bindings, _) = keymap.bindings_for_input(&f, &stack);
            bindings
                .first()
                .map(|binding| binding.action().as_any().type_id())
        };
        let follow = Some(std::any::TypeId::of::<ToggleFollow>());
        let find = Some(std::any::TypeId::of::<FindFile>());
        assert_eq!(first(&["Workspace", "Reader Canvas"]), follow);
        assert_eq!(first(&["Workspace", "Reader"]), find);
        assert_eq!(first(&["Workspace", "Tree"]), find);
    }

    #[test]
    fn the_camera_flies_straight_to_cards_and_follows_only_what_is_out_of_sight() {
        let (width, height) = (800., 600.);
        let from = Camera {
            x: 0.,
            y: 0.,
            zoom: 1.,
        };
        let to = Camera {
            x: 1000.,
            y: 500.,
            zoom: 0.25,
        };
        let same =
            |a: Camera, b: Camera| close(a.x, b.x) && close(a.y, b.y) && close(a.zoom, b.zoom);
        assert!(same(from.between(to, 0., width, height), from));
        assert!(same(from.between(to, 1., width, height), to));
        // Halfway: the zoom by equal ratios, the middle halfway between the two middles.
        let half = from.between(to, 0.5, width, height);
        assert!(close(half.zoom, 0.5), "{half:?}");
        let middle = |c: Camera| c.to_canvas(width / 2., height / 2.);
        let (a, b, m) = (middle(from), middle(to), middle(half));
        assert!(close(m.0, (a.0 + b.0) / 2.) && close(m.1, (a.1 + b.1) / 2.));
        // In sight with room around: the camera stays.
        let seen = Area {
            x: 100.,
            y: 100.,
            width: 200.,
            height: 100.,
        };
        assert_eq!(from.toward(seen, width, height), from);
        // Out of sight: centred on it, at the same zoom.
        let away = Area {
            x: 2000.,
            y: 1000.,
            width: 200.,
            height: 100.,
        };
        let moved = from.toward(away, width, height);
        assert_eq!(moved.zoom, 1.);
        let (x, y) = middle(moved);
        assert!(close(x, 2100.) && close(y, 1050.), "{moved:?}");
        // Too large for the zoom: framed whole.
        let large = Area {
            x: 0.,
            y: 0.,
            width: 5000.,
            height: 4000.,
        };
        assert_eq!(
            from.toward(large, width, height),
            Camera::framing(large, width, height)
        );
    }

    #[test]
    fn everything_is_framed_in_the_middle_never_closer_than_zoom_1() {
        let all = Area {
            x: -500.,
            y: 0.,
            width: 2000.,
            height: 500.,
        };
        let camera = Camera::framing(all, 1096., 900.);
        // The width decides: 1000 px of room for 2000 of canvas.
        assert!(close(camera.zoom, 0.5), "{camera:?}");
        let (left, top) = camera.to_screen(all.x, all.y);
        let (right, bottom) = camera.to_screen(all.x + all.width, all.y + all.height);
        assert!(
            close(left, ROOM) && close(right, 1096. - ROOM),
            "{left} {right}"
        );
        assert!(close(top, 900. - bottom), "centred: {top} {bottom}");
        // A single small card: shown at zoom 1, in the middle.
        let small = Area {
            x: 0.,
            y: 0.,
            width: 100.,
            height: 50.,
        };
        let camera = Camera::framing(small, 1000., 800.);
        assert_eq!(camera.zoom, 1.);
        assert_eq!(camera.to_screen(50., 25.), (500., 400.));
        // A huge canvas: no further than the furthest zoom.
        let huge = Area {
            width: 1e6,
            ..small
        };
        assert_eq!(Camera::framing(huge, 1000., 800.).zoom, MIN_ZOOM);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_in_place() {
        let camera = Camera {
            x: 120.,
            y: -40.,
            zoom: 0.8,
        };
        let at = (300., 210.);
        let under = camera.to_canvas(at.0, at.1);
        for factor in [STEP, 1. / STEP, 3., 0.2] {
            let zoomed = camera.zoomed(factor, at);
            let (x, y) = zoomed.to_canvas(at.0, at.1);
            assert!(
                close(x, under.0) && close(y, under.1),
                "{factor}: {zoomed:?}"
            );
        }
        // Within its limits, and still around the pointer at them.
        let near = camera.zoomed(100., at);
        assert_eq!(near.zoom, MAX_ZOOM);
        let (x, y) = near.to_canvas(at.0, at.1);
        assert!(close(x, under.0) && close(y, under.1));
        assert_eq!(camera.zoomed(0.001, at).zoom, MIN_ZOOM);
        // Back to 1 around the pointer.
        let reset = camera.zoomed_to(1., at);
        assert_eq!(reset.zoom, 1.);
        let (x, _) = reset.to_canvas(at.0, at.1);
        assert!(close(x, under.0));
    }

    #[test]
    fn a_drag_moves_the_canvas_with_the_pointer() {
        let camera = Camera {
            x: 0.,
            y: 0.,
            zoom: 0.5,
        };
        let before = camera.to_screen(100., 100.);
        let after = camera.panned(30., -20.).to_screen(100., 100.);
        assert!(close(after.0 - before.0, 30.) && close(after.1 - before.1, -20.));
    }

    #[test]
    fn only_the_cards_in_sight_and_a_margin_are_built() {
        let camera = Camera {
            x: 0.,
            y: 0.,
            zoom: 0.5,
        };
        // 800 by 600 on screen, 100 around: the canvas from -200 to 1800 and -200 to 1400.
        let seen = camera.seen(800., 600., 100.);
        assert_eq!(
            seen,
            Area {
                x: -200.,
                y: -200.,
                width: 2000.,
                height: 1600.
            }
        );
        let card = |x: f32, y: f32| Area {
            x,
            y,
            width: 100.,
            height: 100.,
        };
        assert!(card(0., 0.).meets(&seen));
        assert!(card(-290., 500.).meets(&seen), "in the margin");
        assert!(card(1750., 1350.).meets(&seen), "across the corner");
        assert!(!card(-301., 0.).meets(&seen));
        assert!(!card(0., 1401.).meets(&seen));
        assert!(!card(1801., 0.).meets(&seen));
    }

    #[test]
    fn a_card_drawn_by_hand_is_built_again_when_resized_never_when_panned() {
        use super::{CardSketch, edge_width};
        use crate::canvas_sketch::{Kept, Style};
        let text = r##"{"nodes":[
            {"id":"a","type":"text","text":"A","rature-style":"draw","x":0,"y":0,"width":250,"height":140},
            {"id":"b","type":"text","text":"B","x":400,"y":0,"width":250,"height":140}
        ],"edges":[{"id":"ab","fromNode":"a","toNode":"b","rature-style":"clean"}]}"##;
        let file = CanvasFile::read(text, "#000000", None).unwrap();
        assert_eq!(file.cards[0].style, Some(Style::Draw));
        assert_eq!(file.cards[1].style, None);
        assert_eq!(file.edges[0].style, Some(Style::Clean));
        let card = &file.cards[0];
        let line = |zoom: f32| edge_width(zoom, false);
        let key = |area: Area, camera: Camera| {
            CardSketch::new(&card.id, area, camera.zoom, line, false).key
        };
        let mut kept: Kept<u32> = Kept::default();
        let mut camera = Camera {
            x: -40.,
            y: -30.,
            zoom: 0.8,
        };
        kept.get(&key(card.area, camera), || 0);
        // A pan, frame after frame: nothing new.
        for _ in 0..10 {
            camera = camera.panned(37., -12.);
            kept.next_frame();
            kept.get(&key(card.area, camera), || 0);
        }
        assert_eq!(kept.built(), 1);
        // Nor a card moved.
        let moved = Area {
            x: card.area.x + 90.,
            ..card.area
        };
        kept.get(&key(moved, camera), || 0);
        assert_eq!(kept.built(), 1);
        // Resized: built again.
        let resized = Area {
            width: card.area.width + 20.,
            ..card.area
        };
        kept.get(&key(resized, camera), || 0);
        assert_eq!(kept.built(), 2);
        // Zoomed a step: built again, at the step's zoom, scaled to the camera's.
        let closer = Camera {
            zoom: camera.zoom * STEP,
            ..camera
        };
        kept.get(&key(card.area, closer), || 0);
        assert_eq!(kept.built(), 3);
        let drawn = CardSketch::new(&card.id, card.area, closer.zoom, line, false);
        assert!(close(drawn.built * drawn.scale, closer.zoom));
    }

    #[test]
    fn a_link_cards_header_names_its_site() {
        use super::link_host;
        assert_eq!(link_host("https://example.org/a/b?c#d"), "example.org");
        assert_eq!(link_host(" http://localhost:8080 "), "localhost:8080");
        assert_eq!(link_host("mailto:someone@example.org"), "mailto");
    }

    #[test]
    fn an_embedded_canvas_draws_a_card_as_the_board_does_at_its_zoom() {
        // Wider than a page's column: framed whole, it is seen from afar.
        let text = r##"{"nodes":[
            {"id":"m","type":"text","text":"**Module**\n\ngrille 3 × 3","x":0,"y":0,"width":250,"height":120},
            {"id":"far","type":"text","text":"Far","x":1400,"y":0,"width":250,"height":120}
        ],"edges":[]}"##;
        let file = CanvasFile::read(text, "#000000", None).unwrap();
        let card = &file.cards[0];
        // What it is named by is its first block as it reads: no mark of its Markdown.
        assert_eq!(card.title, "Module");
        assert!(!card.title.contains('*'));
        let all = file.all.unwrap();
        let column = 700.;
        let embedded = Camera::framing(all, column, embedded_height(Some(all), column));
        assert_eq!(Detail::at(embedded.zoom), Detail::Light);
        let board = Camera {
            x: 0.,
            y: 0.,
            zoom: embedded.zoom,
        };
        // Its text at the board's scale, in the same box, the same lines: a picture of the board.
        let (width, height) = (card.area.width, card.area.height);
        let laid = |camera: Camera| canvas_text::body(width, height, camera.zoom);
        assert_eq!(laid(embedded), laid(board));
        assert!(laid(embedded).width <= width * embedded.zoom + 1e-3);
    }

    #[test]
    fn images_alone_follow_the_zoom() {
        assert_eq!(Detail::at(2.), Detail::Full);
        assert_eq!(Detail::at(1.), Detail::Full);
        assert_eq!(Detail::at(0.5), Detail::Full);
        assert_eq!(Detail::at(0.49), Detail::Light);
        assert_eq!(Detail::at(MIN_ZOOM), Detail::Light);
        // Reached by steps from either side, a round zoom is a hair off: the same detail.
        assert_eq!(Detail::at(0.5 - 1e-6), Detail::Full);
        assert_eq!(Detail::at(0.5 + 1e-6), Detail::Full);
    }

    #[test]
    fn a_kept_camera_comes_back_within_limits() {
        let camera = Camera {
            x: 10.,
            y: -4.5,
            zoom: 0.3,
        };
        assert_eq!(Camera::from_kept(camera.kept().unwrap()), Some(camera));
        assert_eq!(Camera::from_kept([0., 0., 40.]).unwrap().zoom, MAX_ZOOM);
        assert_eq!(Camera::from_kept([f32::NAN, 0., 1.]), None);
        // Never kept: it would be written `null`, and the whole state lost.
        let lost = Camera {
            x: f32::INFINITY,
            ..camera
        };
        assert_eq!(lost.kept(), None);
    }

    /// A coordinate past what an `f32` holds leaves its card off the board, as one without a
    /// place, and the rest framed; cards further apart than that frame the origin.
    #[test]
    fn a_card_out_of_an_f32s_reach_is_left_off_the_board() {
        let text = r##"{"nodes":[
            {"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":50},
            {"id":"far","type":"text","text":"Far","x":1e39,"y":0,"width":100,"height":50},
            {"id":"wide","type":"text","text":"Wide","x":3e38,"y":0,"width":3e38,"height":50}
        ],"edges":[
            {"id":"af","fromNode":"a","toNode":"far"}
        ]}"##;
        let file = CanvasFile::read(text, "#000000", None).unwrap();
        let ids: Vec<&str> = file.cards.iter().map(|card| card.id.as_str()).collect();
        assert_eq!(ids, ["a"]);
        assert!(file.edges.is_empty(), "no edge to a card left off");
        let all = file.all.unwrap();
        assert!(all.x.is_finite() && all.width.is_finite());
        assert!(Camera::framing(all, 800., 600.).kept().is_some());
        let apart = r##"{"nodes":[
            {"id":"l","type":"text","text":"L","x":-3e38,"y":0,"width":100,"height":50},
            {"id":"r","type":"text","text":"R","x":3e38,"y":0,"width":100,"height":50}
        ],"edges":[]}"##;
        let file = CanvasFile::read(apart, "#000000", None).unwrap();
        assert_eq!(file.cards.len(), 2);
        let framed = Camera::framing(file.all.unwrap(), 800., 600.);
        assert_eq!(framed, Camera::origin(800., 600.));
    }

    #[test]
    fn a_canvas_is_read_into_cards_groups_first() {
        let text = r##"{"nodes":[
            {"id":"a","type":"text","text":"Intro line\n\n## Plan\n\nMore.","x":0,"y":0,"width":200,"height":100,"color":"2"},
            {"id":"g","type":"group","label":"Ideas","x":-50,"y":-50,"width":500,"height":400},
            {"id":"b","type":"text","text":"- first item\n- second","x":300,"y":200,"width":100,"height":100,"color":"#ff0000"},
            {"id":"f","type":"file","file":"notes/a.md","x":0,"y":500,"width":100,"height":100},
            {"id":"n","type":"text","text":"no place"}
        ],"edges":[]}"##;
        let file = CanvasFile::read(text, "#000000", None).unwrap();
        let ids: Vec<usize> = file.cards.iter().map(|c| c.index).collect();
        // The group below the rest; the card without a place left out.
        assert_eq!(ids, [1, 0, 2, 3]);
        let titles: Vec<&str> = file.cards.iter().map(|c| c.title.as_str()).collect();
        // A text's first block as it reads, not the first heading further down.
        assert_eq!(titles, ["Ideas", "Intro line", "first item", "notes/a.md"]);
        assert_eq!(file.cards[1].tint, Some(Tint::Preset(2)));
        assert_eq!(file.cards[2].tint, Some(Tint::Rgb([255, 0, 0])));
        assert_eq!(
            file.all,
            Some(Area {
                x: -50.,
                y: -50.,
                width: 500.,
                height: 650.
            })
        );
        // The group's background is the group's, the card over it the card's.
        let camera = Camera {
            x: -100.,
            y: -100.,
            zoom: 1.,
        };
        let at = |x: f32, y: f32| hit(&file.cards, camera, 0., None, x + 100., y + 100.);
        assert_eq!(at(-20., -20.), Hit::Group("g".into()));
        assert_eq!(at(10., 10.), Hit::Card("a".into()));
        assert_eq!(at(-80., -80.), Hit::Empty);
    }

    #[test]
    fn a_file_card_finds_its_file_from_the_canvass_folder() {
        use super::{CardKind, FileCard};
        use std::path::{Path, PathBuf};
        let text = r##"{"nodes":[
            {"id":"f","type":"file","file":"../notes/plan.md","subpath":"#Beds","x":0,"y":0,"width":100,"height":100},
            {"id":"e","type":"file","file":"","x":200,"y":0,"width":100,"height":100},
            {"id":"l","type":"link","url":"https://example.org","x":400,"y":0,"width":100,"height":100}
        ],"edges":[]}"##;
        let file = CanvasFile::read(text, "#000000", Some(Path::new("/garden/boards"))).unwrap();
        let CardKind::File(plan) = &file.cards[0].kind else {
            panic!("not a file card")
        };
        assert_eq!(
            *plan,
            FileCard {
                path: Some(PathBuf::from("/garden/notes/plan.md")),
                subpath: Some("#Beds".into()),
            }
        );
        assert_eq!(file.cards[0].title, "../notes/plan.md#Beds");
        // Not there, it is named as the canvas writes it, not by where it was looked for.
        assert_eq!(file.cards[0].not_there(), "../notes/plan.md is not there.");
        // A card that names no file has no path: it is drawn broken.
        assert!(matches!(
            &file.cards[1].kind,
            CardKind::File(FileCard { path: None, .. })
        ));
        assert!(matches!(file.cards[2].kind, CardKind::Link));
        assert_eq!(file.cards[2].title, "https://example.org");
    }

    #[test]
    fn in_a_vault_a_file_card_finds_its_file_from_the_vaults_root() {
        use super::{CardKind, FileCard};
        let top = std::env::temp_dir().join(format!("rature-view-vault-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let vault = top.join("v");
        std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
        std::fs::create_dir_all(vault.join("boards")).unwrap();
        let text = r##"{"nodes":[
            {"id":"g","type":"group","background":"img/bg.png","x":-50,"y":-50,"width":300,"height":300},
            {"id":"f","type":"file","file":"notes/a.md","x":0,"y":0,"width":100,"height":100}
        ],"edges":[]}"##;
        let file = CanvasFile::read(text, "#000000", Some(&vault.join("boards"))).unwrap();
        assert_eq!(file.root.as_ref().map(|cards| &cards.root), Some(&vault));
        let CardKind::File(card) = &file.cards[1].kind else {
            panic!("not a file card")
        };
        assert_eq!(
            *card,
            FileCard {
                path: Some(vault.join("notes/a.md")),
                subpath: None,
            }
        );
        assert_eq!(file.cards[0].background, Some(vault.join("img/bg.png")));
        // A file dropped is named from the root, and counted against the images' room under the
        // path its card then holds, whatever path it was dropped by.
        let dropped = vault.join("boards/../notes/./a.md");
        let named = crate::canvas::relative(&vault, &dropped).unwrap();
        assert_eq!(named, "notes/a.md");
        assert_eq!(
            super::found(file.root.as_ref(), &named),
            vault.join("notes/a.md")
        );
        assert_eq!(
            card.path.as_deref(),
            Some(vault.join("notes/a.md").as_path())
        );
        // A card written from the canvas's folder before: still found there.
        std::fs::create_dir_all(vault.join("boards/notes")).unwrap();
        std::fs::write(vault.join("boards/notes/a.md"), "# A").unwrap();
        let file = CanvasFile::read(text, "#000000", Some(&vault.join("boards"))).unwrap();
        let CardKind::File(card) = &file.cards[1].kind else {
            panic!("not a file card")
        };
        assert_eq!(card.path, Some(vault.join("boards/notes/a.md")));
        let _ = std::fs::remove_dir_all(&top);
    }

    fn picture(width: f32, height: f32) -> super::Picture {
        super::Picture {
            width,
            height,
            svg: false,
        }
    }

    fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn an_image_is_contained_and_centred_in_a_card_of_another_aspect() {
        use super::contained;
        let card = area(10., 20., 400., 400.);
        // Wider than the card: as wide, centred down.
        assert_eq!(
            contained(card, picture(1600., 900.)),
            area(10., 107.5, 400., 225.)
        );
        // Taller: as high, centred across.
        assert_eq!(
            contained(card, picture(300., 600.)),
            area(110., 20., 200., 400.)
        );
        // Of its aspect: the card whole, an image smaller than it grown.
        assert_eq!(contained(card, picture(40., 40.)), card);
        let wide = area(0., 0., 600., 200.);
        assert_eq!(
            contained(wide, picture(100., 100.)),
            area(200., 0., 200., 200.)
        );
        // An image without a size takes the card.
        assert_eq!(contained(wide, picture(0., 10.)), wide);
        // On screen, within the card's border.
        assert_eq!(
            super::image_box(area(50., 50., 404., 204.), 2., picture(200., 100.)),
            area(0., 0., 400., 200.)
        );
    }

    #[test]
    fn an_svg_is_drawn_at_its_size_on_screen_within_a_limit() {
        use super::sharp_size;
        let sharp_width = |width, height| sharp_size(width, height).0;
        assert_eq!(sharp_size(1200.4, 600.), (1200, 600));
        assert_eq!(sharp_size(0.2, 0.2), (1, 1));
        // A side under a pixel is a pixel: a pixmap of no height cannot be made (a viewBox of
        // 1000 by 1 in a card 400 wide).
        assert_eq!(sharp_size(792., 0.79), (792, 1));
        assert_eq!(sharp_size(0.4, 300.), (1, 300));
        assert_eq!(sharp_size(8192., 0.5), (4096, 1));
        // At most 4096 pixels either way, its aspect kept.
        assert_eq!(sharp_width(8192., 1000.), 4096);
        assert_eq!(sharp_width(2000., 8000.), 1024);
    }

    #[test]
    fn an_svg_that_could_not_be_drawn_is_asked_again_only_at_another_width() {
        use super::Sharp;
        // Never drawn: drawn.
        assert!(Sharp::default().wants(800));
        // Under way, or drawn, near enough: not again; too small, or twice too large: again.
        let asked = Sharp {
            asked: Some(800),
            ..Sharp::default()
        };
        assert!(!asked.wants(800) && !asked.wants(400));
        assert!(asked.wants(801) && asked.wants(399));
        // Failed: not again at that width until the file changes or comes back into sight (the
        // entry is made again then): asking again at each frame, each failing and asking for a
        // frame, never ended. Wanted at another width, it is drawn again.
        let failed = Sharp {
            failed: Some(800),
            ..Sharp::default()
        };
        assert!(!failed.wants(800));
        assert!(failed.wants(1));
        assert!(failed.wants(801));
        assert!(failed.wants(u32::MAX));
    }

    #[test]
    fn an_svg_that_could_not_be_drawn_is_drawn_again_once_its_file_changes() {
        use super::Sharp;
        let folder =
            std::env::temp_dir().join(format!("rature-board-sharp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("plan.svg");
        let svg = |width: u32| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} 10"><rect width="{width}" height="10"/></svg>"#
            )
        };
        std::fs::write(&path, svg(30)).unwrap();
        let mut files = super::Files::default();
        read_into(&mut files, std::slice::from_ref(&path));
        files.sharp.insert(
            path.clone(),
            Sharp {
                failed: Some(800),
                ..Sharp::default()
            },
        );
        assert!(!files.sharp[&path].wants(800));
        // Its new bytes read: drawn again, at the same width.
        std::fs::write(&path, svg(40)).unwrap();
        read_into(&mut files, std::slice::from_ref(&path));
        assert!(files.sharp.get(&path).is_none_or(|sharp| sharp.wants(800)));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_groups_background_is_drawn_only_when_read_as_an_image() {
        use super::drawn;
        use crate::canvas_files::Preview;
        use gpui_kit::{Image, ImageFormat};
        use std::sync::Arc;
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, png(1, 1)));
        let read = Preview::Image(picture(10., 10.), image.clone(), None);
        let (size, bytes) = drawn(Some(&read)).expect("not drawn");
        assert_eq!(size, picture(10., 10.));
        assert!(Arc::ptr_eq(bytes, &image));
        // Not read yet, not there, not an image (`/dev/zero`, a pipe, a gif): not drawn, never
        // read by GPUI.
        for preview in [
            None,
            Some(Preview::Missing),
            Some(Preview::Folder),
            Some(Preview::Other),
            Some(Preview::Unread("It is a device".into())),
        ] {
            assert!(drawn(preview.as_ref()).is_none());
        }
    }

    /// A grey png `width` by `height`.
    pub(super) fn png(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder as _;
        let mut encoded = Vec::new();
        let pixels = vec![0u8; (width * height) as usize];
        image::codecs::png::PngEncoder::new(&mut encoded)
            .write_image(&pixels, width, height, image::ExtendedColorType::L8)
            .unwrap();
        encoded
    }

    /// An SVG that names `/dev/zero`: GPUI's parser, drawing it, would read it forever.
    const ZERO_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="/dev/zero" width="10" height="10"/></svg>"#;

    /// A canvas in a folder of its own, `sky.png` in it, 2 by 1: a group `g` with it as its
    /// background, and a file card `f` showing it. The canvas, and the path both name.
    fn sky_board(name: &str) -> (CanvasFile, std::path::PathBuf) {
        let folder =
            std::env::temp_dir().join(format!("rature-board-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("sky.png"), png(2, 1)).unwrap();
        let text = r##"{"nodes":[
            {"id":"g","type":"group","background":"sky.png","x":0,"y":0,"width":400,"height":400},
            {"id":"f","type":"file","file":"sky.png","x":10,"y":10,"width":100,"height":100}
        ],"edges":[]}"##;
        let file = CanvasFile::read(text, "#000000", Some(&folder)).unwrap();
        let background = file.cards[0].background.clone().expect("no background");
        let super::CardKind::File(card) = &file.cards[1].kind else {
            panic!("not a file card")
        };
        assert_eq!(card.path.as_ref(), Some(&background));
        (file, background)
    }

    /// `paths` read as the board reads them, and put in place.
    fn read_into(files: &mut super::Files, paths: &[std::path::PathBuf]) {
        let asked = files.ask(paths);
        let read = paths
            .iter()
            .map(|path| (path.clone(), crate::canvas_files::read(path, "#000000")))
            .collect();
        assert!(files.put(asked, read, crate::document::IMAGES_MOST));
    }

    #[test]
    fn a_groups_background_and_an_image_card_are_drawn_from_the_bytes_read() {
        use gpui_kit::ImageFormat;
        use std::sync::Arc;
        let (file, sky) = sky_board("bytes");
        let mut files = super::Files::default();
        read_into(&mut files, std::slice::from_ref(&sky));
        // Changed after it was read and checked: GPUI is given what was checked, never the path.
        std::fs::write(&sky, ZERO_SVG).unwrap();
        let (group, card) = (&file.cards[0], &file.cards[1]);
        let background = files.background(group).expect("background not drawn");
        assert_eq!(background.format, ImageFormat::Png);
        assert_eq!(background.bytes(), png(2, 1).as_slice());
        let super::CardKind::File(card) = &card.kind else {
            panic!("not a file card")
        };
        let (size, image) = files.card_image(card).expect("card's image not drawn");
        assert_eq!(size, picture(2., 1.));
        // Read once for the group and the card: the same bytes.
        assert!(Arc::ptr_eq(background, image));
        std::fs::remove_dir_all(sky.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_groups_background_that_is_not_drawn_says_what_is_wrong_with_it() {
        use crate::image_kind::samples;
        let (file, sky) = sky_board("wrong");
        let group = &file.cards[0];
        let said = |bytes: &[u8]| {
            std::fs::write(&sky, bytes).unwrap();
            let mut files = super::Files::default();
            read_into(&mut files, std::slice::from_ref(&sky));
            assert!(files.background(group).is_none());
            let why = files.background_refused(group);
            why.expect("nothing said").to_string()
        };
        assert_eq!(said(b""), "It cannot be drawn: it is empty.");
        let why = said(b"# Notes\n");
        assert!(why.contains("it is not an image"), "{why}");
        assert!(why.contains(".png"), "{why}");
        let why = said(samples::BROKEN_SVG.as_bytes());
        assert!(why.contains("it is a broken SVG ("), "{why}");
        for (kind, _, bytes) in samples::cut() {
            let why = said(&bytes);
            assert!(why.contains(&format!("it is a damaged {kind}")), "{why}");
        }
        // Drawn, it says nothing.
        std::fs::write(&sky, png(2, 1)).unwrap();
        let mut files = super::Files::default();
        read_into(&mut files, std::slice::from_ref(&sky));
        assert!(files.background(group).is_some());
        assert_eq!(files.background_refused(group), None);
        std::fs::remove_dir_all(sky.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_groups_background_that_is_not_there_says_so() {
        let (file, sky) = sky_board("gone");
        let group = &file.cards[0];
        let read = || {
            let mut files = super::Files::default();
            read_into(&mut files, std::slice::from_ref(&sky));
            files
        };
        // Not read yet, it says nothing.
        assert_eq!(super::Files::default().background_refused(group), None);
        std::fs::remove_file(&sky).unwrap();
        let files = read();
        assert!(files.background(group).is_none());
        assert_eq!(files.background_refused(group), Some("It is not there."));
        std::fs::create_dir(&sky).unwrap();
        let files = read();
        assert!(files.background(group).is_none());
        assert_eq!(
            files.background_refused(group),
            Some("It is a folder, not a file.")
        );
        // There again, it is drawn and says nothing.
        std::fs::remove_dir(&sky).unwrap();
        std::fs::write(&sky, png(2, 1)).unwrap();
        let files = read();
        assert!(files.background(group).is_some());
        assert_eq!(files.background_refused(group), None);
        std::fs::remove_dir_all(sky.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_image_changed_on_disk_is_read_and_checked_again_before_it_is_drawn() {
        use crate::canvas_files::{self, Preview};
        use std::sync::Arc;
        let (file, sky) = sky_board("changed");
        let (group, card) = (&file.cards[0], &file.cards[1]);
        let super::CardKind::File(card) = &card.kind else {
            panic!("not a file card")
        };
        let mut files = super::Files::default();
        read_into(&mut files, std::slice::from_ref(&sky));
        let before = files.card_image(card).unwrap().1.clone();
        // Handed to GPUI, as a frame that shows it does.
        files.load(sky.clone(), &before);
        std::fs::write(&sky, ZERO_SVG).unwrap();
        let touched = files.touched(&[sky.clone(), sky.with_file_name("other.png")]);
        assert_eq!(touched, std::slice::from_ref(&sky));
        // Until it is read and checked again, what was checked before is drawn.
        assert!(Arc::ptr_eq(files.card_image(card).unwrap().1, &before));
        let asked = files.ask(&touched);
        let again = || vec![(sky.clone(), canvas_files::read(&sky, "#000000"))];
        // A read asked for before this one is not put in place.
        let most = crate::document::IMAGES_MOST;
        assert!(!files.put(asked - 1, again(), most));
        assert!(Arc::ptr_eq(files.card_image(card).unwrap().1, &before));
        assert!(files.put(asked, again(), most));
        // Refused now: drawn neither in the card nor behind the group, said, and what GPUI had
        // of it let go of.
        assert!(files.card_image(card).is_none());
        assert!(files.background(group).is_none());
        assert!(matches!(
            files.preview(card),
            Some(Preview::Unread(why)) if why.contains("names an image outside itself")
        ));
        assert!(files.loaded.is_empty());
        assert!(matches!(files.forgotten.as_slice(), [old] if Arc::ptr_eq(old, &before)));
        // Another image: its own bytes, checked.
        std::fs::write(&sky, png(1, 3)).unwrap();
        let asked = files.ask(&touched);
        assert!(files.put(asked, again(), most));
        let (size, image) = files.card_image(card).expect("not drawn again");
        assert_eq!(size, picture(1., 3.));
        assert_eq!(image.bytes(), png(1, 3).as_slice());
        assert_eq!(
            files.background(group).unwrap().bytes(),
            png(1, 3).as_slice()
        );
        std::fs::remove_dir_all(sky.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_image_replaced_by_other_bytes_lets_go_of_the_old_ones() {
        use gpui_kit::{Image, ImageFormat};
        use std::path::PathBuf;
        use std::sync::Arc;
        let mut files = super::Files::default();
        let path = PathBuf::from("/garden/sky.png");
        let old = Arc::new(Image::from_bytes(ImageFormat::Png, png(2, 1)));
        let same = Arc::new(Image::from_bytes(ImageFormat::Png, png(2, 1)));
        let new = Arc::new(Image::from_bytes(ImageFormat::Png, png(1, 3)));
        files.load(path.clone(), &old);
        // The same bytes are the same image to GPUI: nothing to let go of.
        files.load(path.clone(), &same);
        assert!(files.forgotten.is_empty());
        files.load(path.clone(), &new);
        assert!(matches!(files.forgotten.as_slice(), [gone] if gone.id() == old.id()));
        files.forget(&path);
        assert!(files.loaded.is_empty());
        assert_eq!(files.forgotten.len(), 2);
    }

    /// A png `width` by `height`, as `read` gives it.
    fn read_png(width: u32, height: u32) -> crate::canvas_files::Preview {
        use gpui_kit::{Image, ImageFormat};
        let image = Image::from_bytes(ImageFormat::Png, png(width, height));
        crate::canvas_files::Preview::Image(
            picture(width as f32, height as f32),
            std::sync::Arc::new(image),
            None,
        )
    }

    #[test]
    fn the_images_of_a_canvas_past_their_room_are_refused() {
        use crate::canvas_files::Preview;
        use std::path::PathBuf;
        let mut files = super::Files::default();
        let [a, b, c] = ["a", "b", "c"].map(|name| PathBuf::from(format!("/garden/{name}.png")));
        // Room for the first two only.
        let most = (png(2, 1).len() + png(1, 2).len()) as u64;
        let asked = files.ask(&[a.clone(), b.clone(), c.clone()]);
        let read = vec![
            (a.clone(), read_png(2, 1)),
            (b.clone(), read_png(1, 2)),
            (c.clone(), read_png(3, 1)),
        ];
        assert!(files.put(asked, read, most));
        let shown = |files: &super::Files, path: &PathBuf| {
            files.previews[path].preview.clone().expect("not put")
        };
        assert!(matches!(shown(&files, &a), Preview::Image(..)));
        assert!(matches!(shown(&files, &b), Preview::Image(..)));
        // Not held: said as a page says it, never handed to GPUI.
        assert!(matches!(
            shown(&files, &c),
            Preview::Unread(why) if why.contains("the images of this canvas take more than")
        ));
        // Read again, an image takes no more room than it had.
        let asked = files.ask(std::slice::from_ref(&a));
        assert!(files.put(asked, vec![(a.clone(), read_png(2, 1))], most));
        assert!(matches!(shown(&files, &a), Preview::Image(..)));
        // Once a card no longer holds its image, another one has its room.
        files.previews.remove(&b);
        let asked = files.ask(std::slice::from_ref(&c));
        assert!(files.put(asked, vec![(c.clone(), read_png(1, 2))], most));
        assert!(matches!(shown(&files, &c), Preview::Image(..)));
    }

    #[test]
    fn an_animation_takes_its_decoded_frames_from_the_room_of_its_canvas() {
        use crate::animation::samples::{BLUE, RED, gif};
        use crate::canvas_files::Preview;
        let folder =
            std::env::temp_dir().join(format!("rature-board-animated-room-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let pump = folder.join("pump.gif");
        // Two frames of 64 by 48, four bytes a pixel: far more than their file.
        let bytes = gif(64, 48, &[(RED, 100), (BLUE, 100)]);
        let decoded = 2 * 64 * 48 * 4;
        assert!((bytes.len() as u64) < decoded / 2);
        std::fs::write(&pump, &bytes).unwrap();
        let put = |most: u64| {
            let mut files = super::Files::default();
            let asked = files.ask(std::slice::from_ref(&pump));
            let read = vec![(pump.clone(), crate::canvas_files::read(&pump, "#000000"))];
            assert!(files.put(asked, read, most));
            files.previews[&pump].preview.clone().expect("not put")
        };
        let all = bytes.len() as u64 + decoded;
        assert!(matches!(put(all), Preview::Image(_, _, Some(_))));
        assert!(matches!(
            put(all - 1),
            Preview::Unread(why) if why.contains("the images of this canvas take more than")
        ));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_dropped_takes_its_room_once_beside_those_dropped_with_it() {
        use gpui_kit::{Image, ImageFormat};
        use std::collections::HashSet;
        use std::path::PathBuf;
        let mut files = super::Files::default();
        let [a, b, c] = ["a", "b", "c"].map(|name| PathBuf::from(format!("/garden/{name}.png")));
        // `a` shown on the board, room for one more of `b`'s size.
        let most = (png(2, 1).len() + png(1, 2).len()) as u64;
        let asked = files.ask(std::slice::from_ref(&a));
        assert!(files.put(asked, vec![(a.clone(), read_png(2, 1))], most));
        let image = |width, height| Image::from_bytes(ImageFormat::Png, png(width, height));
        let (mut counted, mut more) = (HashSet::new(), 0);
        let mut let_in = |path: &PathBuf, image: &Image| {
            let taken = super::taken_by(image, None);
            files.let_in(path, taken, &mut counted, &mut more, most)
        };
        // Shown already, dropped again: its room is the one it has.
        assert_eq!(let_in(&a, &image(2, 1)), None);
        assert_eq!(let_in(&b, &image(1, 2)), None);
        // Named twice in one drop: once.
        assert_eq!(let_in(&b, &image(1, 2)), None);
        // Past the room, beside those dropped with it.
        let why = let_in(&c, &image(1, 1)).expect("room past its end");
        assert!(
            why.contains("the images of this canvas take more than"),
            "{why}"
        );
        assert_eq!(more, png(1, 2).len() as u64);
    }

    #[test]
    fn an_image_two_files_share_is_let_go_of_once_neither_shows_it() {
        use std::path::PathBuf;
        let mut files = super::Files::default();
        let (a, b) = (
            PathBuf::from("/garden/a.png"),
            PathBuf::from("/garden/b.png"),
        );
        let most = crate::document::IMAGES_MOST;
        let asked = files.ask(&[a.clone(), b.clone()]);
        // The same bytes under two names: one image to GPUI.
        let read = vec![(a.clone(), read_png(2, 1)), (b.clone(), read_png(2, 1))];
        assert!(files.put(asked, read, most));
        for path in [&a, &b] {
            let image = super::drawn(files.previews[path].preview.as_ref())
                .unwrap()
                .1
                .clone();
            files.load(path.clone(), &image);
        }
        // Read again with the same bytes: what GPUI has of it stays.
        let asked = files.ask(std::slice::from_ref(&a));
        assert!(files.put(asked, vec![(a.clone(), read_png(2, 1))], most));
        assert!(files.loaded.contains_key(&a));
        assert!(files.letting_go().is_empty());
        // One file goes: the other still shows the image.
        files.forget(&a);
        assert!(files.letting_go().is_empty());
        assert!(files.forgotten.is_empty());
        // Both: let go of, once.
        files.forget(&b);
        files.forget(&b);
        assert_eq!(files.letting_go().len(), 1);
    }

    #[test]
    fn the_files_are_sent_one_by_one_as_each_is_read_a_few_ahead_at_most() {
        use std::future::Future as _;
        use std::task::{Context, Waker};
        let folder = std::env::temp_dir().join(format!("rature-board-each-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let paths: Vec<std::path::PathBuf> = (0..6)
            .map(|i| {
                let path = folder.join(format!("{i}.png"));
                std::fs::write(&path, png(i + 1, 1)).unwrap();
                path
            })
            .collect();
        let (send, mut read) = futures::channel::mpsc::channel(super::READ_AHEAD);
        let ink = "#000000".to_string();
        let mut work = std::pin::pin!(super::read_each(paths.clone(), ink, None, send));
        let mut cx = Context::from_waker(Waker::noop());
        // Not taken yet: it waits, a few files read ahead, before reading them all.
        assert!(work.as_mut().poll(&mut cx).is_pending());
        let mut sent = Vec::new();
        while let Ok((path, preview)) = read.try_recv() {
            assert!(matches!(preview, crate::canvas_files::Preview::Image(..)));
            sent.push(path);
        }
        assert!(!sent.is_empty());
        assert!(sent.len() <= super::READ_AHEAD + 1, "{} ahead", sent.len());
        assert_eq!(sent, paths[..sent.len()]);
        // Taken, the others follow, in their order.
        while work.as_mut().poll(&mut cx).is_pending() {
            while let Ok((path, _)) = read.try_recv() {
                sent.push(path);
            }
        }
        while let Ok((path, _)) = read.try_recv() {
            sent.push(path);
        }
        assert_eq!(sent, paths);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_dropped_that_is_not_drawn_is_said_with_why() {
        let folder = std::env::temp_dir().join(format!("rature-board-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let huge = folder.join("huge.png");
        let mut bytes = png(2, 1);
        bytes.resize(crate::formats::LARGEST as usize + 1, 0);
        std::fs::write(&huge, bytes).unwrap();
        let crate::canvas_files::Preview::Unread(why) = crate::canvas_files::read(&huge, "#000000")
        else {
            panic!("a png larger than 10 MiB read")
        };
        let said = super::refusals(&[(huge, Some(why)), (folder.join("notes.png"), None)]);
        assert!(
            said.starts_with("Not an image it can show: huge.png ("),
            "{said}"
        );
        assert!(said.contains("too large"), "{said}");
        assert!(said.ends_with("), notes.png"), "{said}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_dropped_that_makes_no_card_is_said_with_every_image_that_does() {
        let said = super::left_out("notes.txt");
        assert!(said.ends_with(": notes.txt left out"), "{said}");
        // Each image a card draws, named; each named, one that makes a card.
        for kind in ["png", "jpeg", "gif", "webp", "svg"] {
            assert!(said.contains(kind), "{kind}: {said}");
            let file = std::path::PathBuf::from(format!("sky.{kind}"));
            assert!(crate::canvas::is_card_image(&file), "{kind}");
        }
    }

    #[test]
    fn images_dropped_make_cards_400_wide_as_high_as_their_aspect() {
        use super::dropped_cards;
        use crate::canvas::{NodeKind, Rect};
        let canvas = Canvas::read(BOARD);
        let images = [
            ("shots/wide.png".to_string(), Some(picture(1600., 900.))),
            ("../tall.svg".to_string(), Some(picture(300., 600.))),
            ("square.jpg".to_string(), Some(picture(64., 64.))),
        ];
        let nodes = dropped_cards(&canvas, (1000., 500.), &images);
        let rects: Vec<Rect> = nodes.iter().map(|node| node.rect().unwrap()).collect();
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        // The first centred on the point, the others in a row, their tops in line.
        assert_eq!(
            rects,
            [
                rect(800., 388., 400., 225.),
                rect(1240., 388., 400., 800.),
                rect(1680., 388., 400., 400.),
            ]
        );
        let files: Vec<&str> = nodes.iter().filter_map(|node| node.file()).collect();
        assert_eq!(files, ["shots/wide.png", "../tall.svg", "square.jpg"]);
        assert!(nodes.iter().all(|node| node.kind() == Some(NodeKind::File)));
        // An id each, none the canvas has.
        let ids: std::collections::HashSet<&str> =
            nodes.iter().filter_map(|node| node.id()).collect();
        assert_eq!(ids.len(), 3);
        assert!(ids.iter().all(|id| canvas.node(id).is_none()));
    }

    #[test]
    fn a_file_dragged_from_the_tree_is_a_card_centred_where_it_is_dropped() {
        use super::{card_name, drop_point, dropped_cards};
        use crate::canvas::{NodeKind, Rect};
        use gpui_kit::{Bounds, Point, Size, px};
        use std::path::Path;
        let canvas = Canvas::read(BOARD);
        // The board 300 px from the window's left and 40 from its top, seen at half its size.
        let bounds = Bounds {
            origin: Point {
                x: px(300.),
                y: px(40.),
            },
            size: Size {
                width: px(800.),
                height: px(600.),
            },
        };
        let camera = Camera {
            x: -100.,
            y: -50.,
            zoom: 0.5,
        };
        // The window's point (700, 340) is the board's (400, 300), the canvas's (700, 550).
        let at = drop_point(
            camera,
            bounds,
            Point {
                x: px(700.),
                y: px(340.),
            },
        );
        assert_eq!(at, (700., 550.));
        // Named from the canvas's folder, as a drop from outside the window is.
        let folder = Path::new("/garden/boards");
        let image = card_name(Some(folder), Path::new("/garden/boards/shots/wide.png")).unwrap();
        let note = card_name(Some(folder), Path::new("/garden/notes/plan.md")).unwrap();
        assert_eq!(image, "shots/wide.png");
        assert_eq!(note, "../notes/plan.md");
        assert_eq!(card_name(None, Path::new("/garden/notes/plan.md")), None);
        // An image: 400 wide, as high as its aspect, its middle under the pointer.
        let nodes = dropped_cards(&canvas, at, &[(image, Some(picture(1600., 900.)))]);
        assert_eq!(nodes.len(), 1);
        assert_eq!(
            nodes[0].rect(),
            Some(Rect {
                x: 500.,
                y: 438.,
                width: 400.,
                height: 225.,
            })
        );
        assert_eq!(nodes[0].kind(), Some(NodeKind::File));
        assert_eq!(nodes[0].file(), Some("shots/wide.png"));
        // Any other file: a file card of Obsidian's size, its middle under the pointer too.
        let nodes = dropped_cards(&canvas, at, &[(note, None)]);
        assert_eq!(nodes.len(), 1);
        assert_eq!(
            nodes[0].rect(),
            Some(Rect {
                x: 500.,
                y: 350.,
                width: 400.,
                height: 400.,
            })
        );
        assert_eq!(nodes[0].kind(), Some(NodeKind::File));
        assert_eq!(nodes[0].file(), Some("../notes/plan.md"));
        assert!(canvas.node(nodes[0].id().unwrap()).is_none());
    }

    #[test]
    fn a_groups_background_is_found_from_the_canvass_folder_when_it_covers() {
        use std::path::{Path, PathBuf};
        let text = r##"{"nodes":[
            {"id":"g","type":"group","background":"img/sky.png","x":0,"y":0,"width":100,"height":100},
            {"id":"c","type":"group","background":"sky.png","backgroundStyle":"cover","x":0,"y":0,"width":100,"height":100},
            {"id":"r","type":"group","background":"sky.png","backgroundStyle":"repeat","x":0,"y":0,"width":100,"height":100},
            {"id":"t","type":"text","text":"T","background":"sky.png","x":0,"y":0,"width":100,"height":100}
        ],"edges":[]}"##;
        let file = CanvasFile::read(text, "#000000", Some(Path::new("/garden/boards"))).unwrap();
        let backgrounds: Vec<Option<PathBuf>> = file
            .cards
            .iter()
            .map(|card| card.background.clone())
            .collect();
        assert_eq!(
            backgrounds,
            [
                Some(PathBuf::from("/garden/boards/img/sky.png")),
                Some(PathBuf::from("/garden/boards/sky.png")),
                // `ratio` and `repeat` later; never on a card that is not a group.
                None,
                None,
            ]
        );
    }

    #[test]
    fn a_file_cards_caption_is_read_as_the_line_it_draws_and_no_other_cards() {
        let text = r#"{"nodes":[
            {"id":"p","type":"file","file":"harbour.png","rature-caption":" The\nharbour ","x":0,"y":0,"width":400,"height":300},
            {"id":"q","type":"file","file":"quay.png","rature-caption":7,"x":420,"y":0,"width":400,"height":300},
            {"id":"r","type":"file","file":"pier.png","rature-caption":" \t","x":840,"y":0,"width":400,"height":300},
            {"id":"t","type":"text","text":"T","rature-caption":"Not mine","x":0,"y":400,"width":250,"height":60}
        ],"edges":[]}"#;
        let file = CanvasFile::read(text, "#000000", None).unwrap();
        let captions: Vec<(&str, Option<&str>)> = file
            .cards
            .iter()
            .map(|card| (card.id.as_str(), card.caption.as_deref()))
            .collect();
        assert_eq!(
            captions,
            [
                ("p", Some("The harbour")),
                ("q", None),
                ("r", None),
                ("t", None)
            ]
        );
    }

    #[test]
    fn a_caption_lies_under_its_card_on_screen_and_follows_the_zoom() {
        let camera = Camera {
            x: -100.,
            y: -50.,
            zoom: 0.5,
        };
        let card = Area {
            x: 0.,
            y: 0.,
            width: 400.,
            height: 300.,
        };
        let on_screen = camera.on_screen(card);
        let at = caption_spot(on_screen, camera.zoom, 10.);
        assert_eq!((at.x, at.width, at.height), (50., 200., 10.));
        assert!(close(
            at.y,
            on_screen.y + on_screen.height + crate::canvas_caption::GAP * 0.5
        ));
    }

    #[test]
    fn a_caption_typed_after_a_conflict_starts_from_what_the_field_showed() {
        let canvas = Canvas::read(
            r#"{"nodes":[{"id":"p","type":"file","file":"harbour.png","rature-caption":"Theirs","x":0,"y":0,"width":400,"height":300}],"edges":[]}"#,
        );
        let typed = crate::canvas_caption::set(&canvas, "p", "Mine, typed");
        let ops = rebased(
            typed.into_iter().collect(),
            "Theirs",
            "Mine",
            Typed::Caption,
        );
        match ops.as_slice() {
            [Op::Set { fields, .. }] => {
                assert_eq!(fields[0].key, "rature-caption");
                assert_eq!(fields[0].base, Some(serde_json::Value::from("Mine")));
            }
            other => panic!("{other:?}"),
        }
        // A blank field showed no caption: the base is none.
        let typed = crate::canvas_caption::set(&canvas, "p", "X");
        let ops = rebased(typed.into_iter().collect(), "Theirs", " ", Typed::Caption);
        match ops.as_slice() {
            [Op::Set { fields, .. }] => assert_eq!(fields[0].base, None),
            other => panic!("{other:?}"),
        }
    }

    /// An image card with a caption, `p`; one without, `q`; a Markdown file's card holding a
    /// caption, `m`; a text card and a link card, joined by an edge.
    const CAPTIONS: &str = r#"{"nodes":[
        {"id":"p","type":"file","file":"harbour.png","rature-caption":"The harbour","x":0,"y":0,"width":400,"height":300},
        {"id":"q","type":"file","file":"quay.png","x":420,"y":0,"width":400,"height":300},
        {"id":"m","type":"file","file":"notes.md","rature-caption":"Not drawn","x":840,"y":0,"width":400,"height":300},
        {"id":"t","type":"text","text":"T","x":0,"y":400,"width":250,"height":60},
        {"id":"l","type":"link","url":"https://example.org","x":300,"y":400,"width":400,"height":300}
    ],"edges":[{"id":"e","fromNode":"t","toNode":"l"}]}"#;

    /// Whether a card shows its image, as the board's files would say of [`CAPTIONS`]: `p`
    /// does; `q`'s file is not there; `m` is no image.
    fn shows_image(card: &super::Card) -> bool {
        card.id == "p"
    }

    #[test]
    fn a_caption_is_read_for_an_image_card_only() {
        let file = CanvasFile::read(CAPTIONS, "#000000", None).unwrap();
        let caption = |id: &str| {
            let card = file.cards.iter().find(|card| card.id == id).unwrap();
            card.caption.clone()
        };
        assert_eq!(caption("p").as_deref(), Some("The harbour"));
        assert_eq!(caption("m"), None);
    }

    #[test]
    fn enter_types_the_caption_of_the_image_card_selected_alone() {
        use super::typed_on_enter;
        let file = CanvasFile::read(CAPTIONS, "#000000", None).unwrap();
        let enter = |edge: Option<&str>, alone: Option<&str>| {
            typed_on_enter(&file.cards, edge, alone, shows_image)
        };
        assert_eq!(
            enter(None, Some("p")),
            Some((Typed::Caption, "p".to_string()))
        );
        // An image card without a caption yet: Enter gives it one.
        let bare = CAPTIONS.replacen(r#","rature-caption":"The harbour""#, "", 1);
        let file = CanvasFile::read(&bare, "#000000", None).unwrap();
        assert_eq!(file.cards[0].caption, None);
        assert_eq!(
            typed_on_enter(&file.cards, None, Some("p"), shows_image),
            Some((Typed::Caption, "p".to_string()))
        );
        // An image not drawn, a file that is no image, a link: nothing is typed.
        for id in ["q", "m", "l"] {
            assert_eq!(enter(None, Some(id)), None, "{id}");
        }
        // A text card's text, the edge's label before any card, nothing with nothing selected.
        assert_eq!(enter(None, Some("t")), Some((Typed::Text, "t".to_string())));
        assert_eq!(
            enter(Some("e"), Some("p")),
            Some((Typed::Label, "e".to_string()))
        );
        assert_eq!(enter(None, None), None);
    }

    /// `Esc` (and `Ctrl-Enter`) ends what is typed in a card's field, a caption's among them,
    /// and only there; `Enter` on the board starts it.
    #[test]
    fn esc_ends_a_caption_typed_and_enter_on_the_board_starts_it() {
        use super::{EditCard, StopTyping, card_keys, keys};
        use gpui_kit::{KeyContext, Keymap, Keystroke};
        use std::any::TypeId;
        let mut keymap = Keymap::new(keys());
        keymap.add_bindings(card_keys());
        let first = |key: &str, contexts: &[&str]| {
            let stack: Vec<KeyContext> = contexts
                .iter()
                .map(|context| KeyContext::parse(context).unwrap())
                .collect();
            let input = [Keystroke::parse(key).unwrap()];
            let (bindings, _) = keymap.bindings_for_input(&input, &stack);
            bindings
                .first()
                .map(|binding| binding.action().as_any().type_id())
        };
        let field = ["Workspace", "Reader Canvas", "CanvasCard"];
        let board = ["Workspace", "Reader Canvas"];
        let stop = Some(TypeId::of::<StopTyping>());
        assert_eq!(first("escape", &field), stop);
        assert_eq!(first("ctrl-enter", &field), stop);
        assert_eq!(first("escape", &board), None);
        assert_eq!(first("enter", &board), Some(TypeId::of::<EditCard>()));
    }

    /// An image card `p` captioned "A", and a text card `t` just below it, under its caption's
    /// line.
    const UNDER_CAPTION: &str = r#"{"nodes":[
        {"id":"p","type":"file","file":"harbour.png","rature-caption":"A","x":0,"y":0,"width":400,"height":300},
        {"id":"t","type":"text","text":"T","x":0,"y":310,"width":250,"height":60}
    ],"edges":[]}"#;

    #[test]
    fn a_caption_is_pressed_where_its_text_is_drawn_and_nowhere_else_on_its_line() {
        use super::{caption_at, with_caption};
        use crate::canvas_caption::{GAP, Spot};
        let file = CanvasFile::read(UNDER_CAPTION, "#000000", None).unwrap();
        let camera = Camera {
            x: 0.,
            y: 0.,
            zoom: 1.,
        };
        // Its line 20 high, 6 below the card's bottom, at 300; "A" drawn 12 wide in its middle,
        // as the board's paint records it, the board at the window's origin.
        let line = caption_spot(camera.on_screen(file.cards[0].area), camera.zoom, 20.);
        assert_eq!((line.y, line.width), (300. + GAP, 400.));
        let text = Spot {
            x: 194.,
            width: 12.,
            ..line
        };
        let drawn = [("p".to_string(), text)];
        let middle = line.y + 10.;
        let pressed = |x: f32, y: f32| {
            let below = hit(&file.cards, camera, 0., None, x, y);
            with_caption(below, caption_at(&drawn, x, y))
        };
        // On the text card below, beside the caption's text: the text card, never the image's.
        assert_eq!(caption_at(&drawn, 20., 315.), None);
        assert_eq!(pressed(20., 315.), Hit::Card("t".into()));
        // On the caption's text, over the text card: the image card, selected, held, or its
        // caption typed by a double click.
        assert_eq!(caption_at(&drawn, 200., middle).as_deref(), Some("p"));
        assert_eq!(pressed(200., middle), Hit::Card("p".into()));
        // On its line, past the text card and beside the text: nothing.
        assert_eq!(pressed(380., middle), Hit::Empty);
        // On the card itself, or below the line: never the caption.
        assert_eq!(caption_at(&drawn, 200., 150.), None);
        assert_eq!(caption_at(&drawn, 200., middle + 20.), None);
        // Nothing drawn (far off, or while a gesture zooms): no caption anywhere.
        assert_eq!(caption_at(&[], 200., middle), None);
        // Two drawn over each other: the one painted last, where it lies.
        let over = Spot { x: 190., ..text };
        let both = [("p".to_string(), text), ("q".to_string(), over)];
        assert_eq!(caption_at(&both, 200., middle).as_deref(), Some("q"));
        assert_eq!(caption_at(&both, 205., middle).as_deref(), Some("p"));
        // Above the card below its own, as it is drawn.
        assert_eq!(
            with_caption(Hit::Card("t".into()), Some("p".into())),
            Hit::Card("p".into())
        );
        assert_eq!(
            with_caption(Hit::Group("g".into()), Some("p".into())),
            Hit::Card("p".into())
        );
        // A handle of the card selected alone stays its own; no caption, nothing changes.
        let handle = Hit::Handle("p".into(), Corner::BottomLeft);
        assert_eq!(with_caption(handle.clone(), Some("p".into())), handle);
        assert_eq!(with_caption(Hit::Empty, None), Hit::Empty);
    }

    /// The hover and the press find an edge by the same rule: never under a caption's text, nor
    /// a card or a handle; on empty space or a group's background.
    #[test]
    fn an_edge_is_hovered_where_it_is_pressed_and_never_under_a_caption() {
        use super::{finds_edges, with_caption};
        let caption = Some("p".to_string());
        for below in [Hit::Empty, Hit::Group("g".into()), Hit::Card("t".into())] {
            let pointed = with_caption(below.clone(), caption.clone());
            assert!(!finds_edges(&pointed), "{below:?}");
        }
        assert!(finds_edges(&with_caption(Hit::Empty, None)));
        assert!(finds_edges(&with_caption(Hit::Group("g".into()), None)));
        assert!(!finds_edges(&with_caption(Hit::Card("t".into()), None)));
        let handle = Hit::Handle("t".into(), Corner::TopLeft);
        assert!(!finds_edges(&with_caption(handle, caption)));
    }

    /// Cards `a` and `b`, an edge between them and one from `b` to `c`, and a group `g` holding
    /// `a` alone.
    const BOARD: &str = r##"{"nodes":[
        {"id":"g","type":"group","label":"Group","x":-20,"y":-20,"width":300,"height":200},
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","x":400,"y":0,"width":200,"height":100},
        {"id":"c","type":"text","text":"C","x":800,"y":0,"width":200,"height":100}
    ],"edges":[
        {"id":"ab","fromNode":"a","toNode":"b"},
        {"id":"bc","fromNode":"b","toNode":"c"}
    ]}"##;

    fn board() -> (Canvas, CanvasFile) {
        (
            Canvas::read(BOARD),
            CanvasFile::read(BOARD, "#000000", None).unwrap(),
        )
    }

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn rect(canvas: &Canvas, id: &str) -> (f64, f64, f64, f64) {
        let r = canvas.node(id).unwrap().rect().unwrap();
        (r.x, r.y, r.width, r.height)
    }

    fn applied(canvas: &Canvas, ops: &[Op]) -> Canvas {
        let mut canvas = canvas.clone();
        let mut report = Report::default();
        for op in ops {
            op.apply(&mut canvas, &mut report);
        }
        assert!(report.is_clean());
        canvas
    }

    /// The board left: what is pending is written at once; when the file is no more a valid
    /// canvas, nothing is, and it is said.
    #[test]
    fn what_is_pending_is_written_when_the_board_is_left_or_said_lost() {
        let folder = std::env::temp_dir().join(format!("rature-view-leave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.canvas");
        std::fs::write(&path, BOARD).unwrap();
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        assert!(write_now(&mut board).is_none(), "nothing pending");
        let nudge = |board: &mut Board, x: f32| {
            let file = CanvasFile::read(BOARD, "#000000", None).unwrap();
            let to: Vec<(String, Area)> = carried(&file.cards, &ids(&["b"]))
                .into_iter()
                .map(|(id, area)| (id, moved(area, x, 0.)))
                .collect();
            let ops = placing(board.canvas(), &to);
            board.edit_all(ops);
        };
        nudge(&mut board, 1.);
        let saved = write_now(&mut board).unwrap();
        assert_eq!(lost(&saved), None);
        assert!(matches!(saved, Ok(Saved::Done { written: true, .. })));
        let read = || Canvas::read(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(rect(&read(), "b").0, 401.);
        assert!(board.pending().is_empty());
        // Another program leaves two nodes with one id: not a canvas to write.
        let broken = BOARD.replace(r#""id":"c""#, r#""id":"a""#);
        std::fs::write(&path, &broken).unwrap();
        nudge(&mut board, 10.);
        let saved = write_now(&mut board).unwrap();
        assert!(matches!(saved, Ok(Saved::Invalid(_))));
        let said = lost(&saved).unwrap();
        assert!(
            said.starts_with("The canvas file is not valid now (")
                && said.ends_with("your last changes to it are not written"),
            "{said}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A write's conflict leaves the disk's text in the card while what was typed waits; what
    /// is typed during the next write is made from the field's text, and the disk wins it too.
    #[test]
    fn what_is_typed_after_a_conflict_does_not_take_over_the_disks_text() {
        let folder = std::env::temp_dir().join(format!("rature-view-typed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.canvas");
        std::fs::write(&path, BOARD).unwrap();
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        let text = |canvas: &Canvas| canvas.node("a").unwrap().text().unwrap().to_string();
        // What `typed` does: the field had `shown`, the keys made `typed`.
        let typed = |board: &mut Board, shown: &str, typed: &str| {
            let now = text(board.canvas());
            let ops = rebased(
                typing_ops(board.canvas(), "a", typed),
                &now,
                shown,
                Typed::Text,
            );
            board.edit_all(ops);
        };
        typed(&mut board, "A", "A1");
        let first = board.writing();
        // Another program changes the text while the first write runs.
        let theirs = BOARD.replace(r#""text":"A""#, r#""text":"theirs""#);
        std::fs::write(&path, theirs).unwrap();
        typed(&mut board, "A1", "A12");
        let report = |saved| match saved {
            Saved::Done { report, .. } => report,
            other => panic!("{other:?}"),
        };
        let said = report(board.written(first.run().unwrap()));
        assert_eq!(said.clipboard, ["A1"]);
        assert_eq!(
            text(board.canvas()),
            "theirs",
            "the disk's, while A12 waits"
        );
        let second = board.writing();
        typed(&mut board, "A12", "A123");
        assert_eq!(
            report(board.written(second.run().unwrap())).clipboard,
            ["A12"]
        );
        assert_eq!(report(board.save().unwrap()).clipboard, ["A123"]);
        let disk = Canvas::read(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(text(&disk), "theirs");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The outer half of a side's handle lies outside its card: a pointer coming from outside
    /// finds the card there, on empty space or on a group's background.
    #[test]
    fn a_sides_handle_is_found_from_outside_its_card() {
        let (_, file) = board();
        let camera = Camera {
            x: 0.,
            y: 0.,
            zoom: 1.,
        };
        // `a`'s left side, 0 to 100 high: 4 px out of it, on the group's background.
        let beside = |x: f32, y: f32| handle_beside(&file.cards, camera, x, y);
        assert_eq!(beside(-4., 50.).as_deref(), Some("a"));
        // `b`'s left side, at 400, from empty space.
        assert_eq!(beside(396., 50.).as_deref(), Some("b"));
        assert_eq!(beside(300., 50.), None);
    }

    /// A press may come before the frame after an edge was deleted: the place the frame before
    /// found names nothing then, and nothing breaks.
    #[test]
    fn an_edge_is_found_by_a_place_it_may_no_longer_have() {
        let (_, file) = board();
        assert_eq!(edge_id(&file.edges, 0).as_deref(), Some("ab"));
        assert_eq!(edge_id(&file.edges, file.edges.len()), None);
    }

    #[test]
    fn a_drag_moves_each_card_held_once_rounded() {
        let (canvas, file) = board();
        let to: Vec<(String, Area)> = carried(&file.cards, &ids(&["b"]))
            .into_iter()
            .map(|(id, area)| (id, moved(area, 30.4, -10.6)))
            .collect();
        let ops = placing(&canvas, &to);
        assert_eq!(ops, [Op::move_node(&canvas, "b", 430., -11.).unwrap()]);
        assert_eq!(rect(&applied(&canvas, &ops), "b"), (430., -11., 200., 100.));
        // Back where it was: nothing to write.
        let back = carried(&file.cards, &ids(&["b"]));
        assert!(placing(&canvas, &back).is_empty());
        // Only what changes: a drag straight down sets `y` alone.
        let down = [("b".to_string(), moved(back[0].1, 0., 25.))];
        match placing(&canvas, &down).as_slice() {
            [Op::Set { fields, .. }] => {
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].key, "y");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_group_carries_what_lies_inside_it() {
        let (canvas, file) = board();
        // `g` and `a`, once, though `a` is selected too; `b` lies outside.
        let held = carried(&file.cards, &ids(&["g", "a"]));
        let held: Vec<&str> = held.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(held, ["g", "a"]);
        let to: Vec<(String, Area)> = carried(&file.cards, &ids(&["g"]))
            .into_iter()
            .map(|(id, area)| (id, moved(area, 100., 50.)))
            .collect();
        let moved = applied(&canvas, &placing(&canvas, &to));
        assert_eq!(rect(&moved, "g"), (80., 30., 300., 200.));
        assert_eq!(rect(&moved, "a"), (100., 50., 200., 100.));
        assert_eq!(rect(&moved, "b"), (400., 0., 200., 100.));
    }

    /// A group still sliding to its new size carries what it will hold, not what it holds as
    /// drawn mid-slide.
    #[test]
    fn a_group_carries_what_lies_inside_where_it_is_going() {
        use super::carried_at;
        let (_, file) = board();
        let held_at = |g: Area| -> Vec<String> {
            carried_at(&file.cards, &ids(&["g"]), |card| match card.id.as_str() {
                "g" => g,
                _ => card.area,
            })
            .into_iter()
            .map(|(id, _)| id)
            .collect()
        };
        assert_eq!(held_at(area(-20., -20., 700., 200.)), ["g", "a", "b"]);
        assert_eq!(held_at(area(-20., -20., 100., 100.)), ["g"]);
    }

    #[test]
    fn a_resize_from_each_corner_keeps_the_opposite_one() {
        let (canvas, file) = board();
        let start = carried(&file.cards, &ids(&["a"]))[0].1;
        // Dragged 10 right and 20 down from each corner: (x, y, width, height).
        let cases = [
            (Corner::TopLeft, (10., 20., 190., 80.), 2),
            (Corner::TopRight, (0., 20., 210., 80.), 2),
            (Corner::BottomLeft, (10., 0., 190., 120.), 2),
            (Corner::BottomRight, (0., 0., 210., 120.), 1),
        ];
        for (corner, expected, count) in cases {
            let area = resized(start, corner, 10., 20., false);
            let ops = placing(&canvas, &[("a".into(), area)]);
            // A move when the place changes, and the resize.
            assert_eq!(ops.len(), count, "{corner:?}: {ops:?}");
            assert_eq!(rect(&applied(&canvas, &ops), "a"), expected, "{corner:?}");
            let right = |a: Area| (a.x + a.width, a.y + a.height);
            match corner {
                Corner::TopLeft => assert_eq!(right(area), right(start)),
                Corner::BottomRight => assert_eq!((area.x, area.y), (start.x, start.y)),
                _ => {}
            }
        }
        // Never smaller than the least size, the opposite corner still in place.
        let small = resized(start, Corner::TopLeft, 500., 500., false);
        assert_eq!((small.width, small.height), (MIN_SIZE, MIN_SIZE));
        assert_eq!(
            (small.x + small.width, small.y + small.height),
            (200., 100.)
        );
    }

    /// `c` dragged from (800, 0) by (33, 9): to (840, 0) on the grid, the group's cards keeping
    /// their places from the card held; with Alt, where the pointer has it.
    #[test]
    fn a_drag_snaps_the_card_held_to_the_grid_unless_alt_is_held() {
        use super::dragged_by;
        let (canvas, file) = board();
        let held = carried(&file.cards, &ids(&["g", "c"]));
        let to = |by: (f32, f32)| -> Vec<(String, Area)> {
            held.iter()
                .map(|(id, area)| (id.clone(), moved(*area, by.0, by.1)))
                .collect()
        };
        let by = dragged_by((800., 0.), 33., 9., true);
        assert_eq!(by, (40., 0.));
        let snapped = applied(&canvas, &placing(&canvas, &to(by)));
        assert_eq!(rect(&snapped, "c"), (840., 0., 200., 100.));
        assert_eq!(rect(&snapped, "g"), (20., -20., 300., 200.));
        assert_eq!(rect(&snapped, "a"), (40., 0., 200., 100.));
        let by = dragged_by((800., 0.), 33., 9., false);
        let free = applied(&canvas, &placing(&canvas, &to(by)));
        assert_eq!(rect(&free, "c"), (833., 9., 200., 100.));
        // A card off the grid lands on it: `g` held at (-20, -20) by (-7, 26).
        assert_eq!(dragged_by((-20., -20.), -7., 26., true), (0., 20.));
        assert_eq!(dragged_by((-13., 7.), 1., 1., true), (-7., -7.));
    }

    #[test]
    fn a_resize_puts_the_edges_dragged_on_the_grid_unless_alt_is_held() {
        let start = area(10., 0., 200., 100.);
        // The bottom right corner dragged by (27, 12): its edges at 240 and 120.
        let snapped = resized(start, Corner::BottomRight, 27., 12., true);
        assert_eq!(snapped, area(10., 0., 230., 120.));
        assert_eq!(
            resized(start, Corner::BottomRight, 27., 12., false),
            area(10., 0., 227., 112.)
        );
        // The top left one by (-3, 11): 10 goes to 0, 11 to 20; the other corner stays.
        let snapped = resized(start, Corner::TopLeft, -3., 11., true);
        assert_eq!(snapped, area(0., 20., 210., 80.));
        // Never smaller than the least size, the grid or not.
        let small = resized(start, Corner::BottomRight, -190., -95., true);
        assert_eq!((small.width, small.height), (MIN_SIZE, MIN_SIZE));
    }

    /// On the grid, an arrow takes the first card to the next line, Shift five lines on; with
    /// Ctrl, or no grid, by one or ten pixels.
    #[test]
    fn a_nudge_goes_a_step_of_the_grid_or_a_pixel() {
        use super::nudged;
        let on = area(400., 0., 200., 100.);
        assert_eq!(nudged(on, 1, 0, false, true), (20., 0.));
        assert_eq!(nudged(on, 0, -1, true, true), (0., -100.));
        let off = area(405., 7., 200., 100.);
        assert_eq!(nudged(off, 1, 0, false, true), (15., 0.));
        assert_eq!(nudged(off, -1, 0, false, true), (-5., 0.));
        assert_eq!(nudged(off, 0, 1, true, true), (0., 93.));
        assert_eq!(nudged(off, -1, 0, false, false), (-1., 0.));
        assert_eq!(nudged(off, 0, 1, true, false), (0., 10.));
    }

    #[test]
    fn a_nudge_moves_the_selection_by_one_or_ten() {
        let (canvas, file) = board();
        for (step, x) in [(1., 401.), (-10., 390.)] {
            let to: Vec<(String, Area)> = carried(&file.cards, &ids(&["b", "c"]))
                .into_iter()
                .map(|(id, area)| (id, moved(area, step, 0.)))
                .collect();
            let ops = placing(&canvas, &to);
            assert_eq!(ops.len(), 2);
            let nudged = applied(&canvas, &ops);
            assert_eq!(rect(&nudged, "b").0, x);
            assert_eq!(rect(&nudged, "c").0, x + 400.);
        }
    }

    #[test]
    fn a_deletion_takes_the_edges_with_the_cards_and_is_undone_whole() {
        let (canvas, _) = board();
        let ops = deleting(&canvas, &ids(&["a", "b"]));
        assert_eq!(ops.len(), 2);
        // The edge between them goes with the first; the second takes `bc` alone.
        match &ops[1] {
            Op::DeleteNode { edges, .. } => assert_eq!(edges.len(), 1),
            other => panic!("{other:?}"),
        }
        let deleted = applied(&canvas, &ops);
        assert!(deleted.node("a").is_none() && deleted.node("b").is_none());
        assert!(deleted.edges().is_empty());
        let inverse: Vec<Op> = ops.iter().rev().map(Op::inverse).collect();
        assert_eq!(applied(&deleted, &inverse), canvas);
    }

    #[test]
    fn the_handles_are_the_same_size_on_screen_at_every_zoom() {
        let card = Area {
            x: 100.,
            y: 50.,
            width: 400.,
            height: 300.,
        };
        for zoom in [0.25, 0.5, 1., 2., 4.] {
            let camera = Camera { x: 0., y: 0., zoom };
            let area = camera.on_screen(card);
            let (right, bottom) = (area.x + area.width, area.y + area.height);
            assert_eq!(
                handle_at(area, area.x + 4., area.y - 4.),
                Some(Corner::TopLeft)
            );
            assert_eq!(handle_at(area, right - 5., area.y), Some(Corner::TopRight));
            assert_eq!(
                handle_at(area, area.x, bottom + 6.),
                Some(Corner::BottomLeft)
            );
            assert_eq!(handle_at(area, right, bottom), Some(Corner::BottomRight));
            // Out of reach, whatever the zoom: 7 px off, or inside the card.
            assert_eq!(handle_at(area, right + 7., bottom), None, "{zoom}");
            assert_eq!(handle_at(area, area.x + 12., area.y + 12.), None, "{zoom}");
        }
        // From afar the card is too small for handles: a press on it holds it.
        let far = Camera {
            x: 0.,
            y: 0.,
            zoom: 0.05,
        };
        let area = far.on_screen(card);
        assert!(area.width < 3. * HANDLE);
        assert_eq!(handle_at(area, area.x, area.y), None);
    }

    #[test]
    fn a_press_finds_the_handle_then_the_card_then_the_group() {
        let (_, file) = board();
        let camera = Camera {
            x: -100.,
            y: -100.,
            zoom: 2.,
        };
        let screen = |x: f32, y: f32| camera.to_screen(x, y);
        let at =
            |alone: Option<&str>, (x, y): (f32, f32)| hit(&file.cards, camera, 20., alone, x, y);
        // The corner of `a`: its handle when it is selected alone, else the card.
        assert_eq!(
            at(Some("a"), screen(200., 100.)),
            Hit::Handle("a".into(), Corner::BottomRight)
        );
        assert_eq!(at(None, screen(200., 100.)), Hit::Card("a".into()));
        assert_eq!(at(Some("b"), screen(200., 100.)), Hit::Card("a".into()));
        // The group's background, and its label above it, 20 px high on screen.
        assert_eq!(at(None, screen(250., 150.)), Hit::Group("g".into()));
        let (x, y) = screen(0., -20.);
        assert_eq!(at(None, (x, y - 10.)), Hit::Card("g".into()));
        assert_eq!(at(None, (x, y - 25.)), Hit::Empty);
        assert_eq!(at(None, screen(350., 50.)), Hit::Empty);
    }

    #[test]
    fn a_file_that_is_not_json_is_not_a_canvas() {
        assert!(CanvasFile::read("{nodes", "#000000", None).is_none());
        let empty = CanvasFile::read("", "#000000", None).unwrap();
        assert!(empty.cards.is_empty() && empty.all.is_none());
    }

    #[test]
    fn the_presets_are_the_themes_colours_or_fixed_hues() {
        let p = Palette::own(gpui_design_system::theme::Shade::Dark);
        assert_eq!(tint(&p, Tint::Preset(1)), p.fail);
        assert_eq!(tint(&p, Tint::Preset(3)), p.wait);
        assert_eq!(tint(&p, Tint::Preset(4)), p.ok);
        let orange = tint(&p, Tint::Preset(2));
        assert!(close(orange.h * 360., 28.) && orange.l == p.wait.l);
        let red = tint(&p, Tint::Rgb([255, 0, 0]));
        assert!(close(red.h, 0.) && close(red.s, 1.) && close(red.l, 0.5));
    }

    #[test]
    fn the_specs_sample_has_its_edge_hovered_near_its_curve() {
        let text = include_str!("../tests/fixtures/jsoncanvas/sample.canvas");
        let file = CanvasFile::read(text, "#000000", None).unwrap();
        assert_eq!(file.edges.len(), 1);
        let line = &file.edges[0].line;
        // From the logo's right side to the links' left side, an arrow at its end only.
        assert_eq!((line.from.x, line.from.y), (-63., -400.));
        let [tip, ..] = line.to_arrow.unwrap();
        assert_eq!((tip.x, tip.y), (40., -360.));
        assert!(line.from_arrow.is_none());
        let middle = line.middle();
        assert_eq!(file.edge_at(middle.x, middle.y + 3., 6.), Some(0));
        assert_eq!(file.edge_at(middle.x, middle.y + 30., 6.), None);
    }

    #[test]
    fn edges_keep_their_label_colour_and_ends_and_need_two_placed_cards() {
        let text = r##"{"nodes":[
            {"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":50},
            {"id":"b","type":"text","text":"B","x":300,"y":0,"width":100,"height":50},
            {"id":"n","type":"text","text":"no place"}
        ],"edges":[
            {"id":"e1","fromNode":"a","toNode":"b","label":"goes to","color":"4","fromEnd":"arrow","toEnd":"none"},
            {"id":"e2","fromNode":"a","toNode":"n"},
            {"id":"e3","fromNode":"a","toNode":"gone"}
        ]}"##;
        let file = CanvasFile::read(text, "#000000", None).unwrap();
        assert_eq!(file.edges.len(), 1);
        let edge = &file.edges[0];
        assert_eq!(edge.index, 0);
        assert_eq!(edge.label.as_deref(), Some("goes to"));
        assert_eq!(edge.tint, Some(Tint::Preset(4)));
        assert!(edge.line.from_arrow.is_some() && edge.line.to_arrow.is_none());
        // Between the two cards, on the straight line joining them.
        assert_eq!(file.edge_at(200., 25., 6.), Some(0));
    }

    #[test]
    fn edges_follow_their_cards_moved_and_go_with_them() {
        let text = r##"{"nodes":[
            {"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":50},
            {"id":"b","type":"text","text":"B","x":300,"y":0,"width":100,"height":50}
        ],"edges":[{"id":"e","fromNode":"a","toNode":"b"}]}"##;
        let mut file = CanvasFile::read(text, "#000000", None).unwrap();
        let canvas = file.canvas.clone();
        assert!(file.laid_edges(&canvas) == file.edges, "nothing moved");
        let b = file.cards.iter_mut().find(|card| card.id == "b").unwrap();
        b.area.y += 300.;
        let laid = file.laid_edges(&canvas);
        let [tip, ..] = laid[0].line.to_arrow.unwrap();
        // The left side's middle of b where it is now.
        assert_eq!((tip.x, tip.y), (300., 325.));
        file.cards.retain(|card| card.id != "b");
        assert!(file.laid_edges(&canvas).is_empty());
    }

    #[test]
    fn the_framing_takes_in_a_curve_bulging_out_of_its_cards() {
        let text = r##"{"nodes":[
            {"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":50},
            {"id":"b","type":"text","text":"B","x":300,"y":0,"width":100,"height":50}
        ],"edges":[
            {"id":"e","fromNode":"a","fromSide":"top","toNode":"b","toSide":"top"}
        ]}"##;
        let all = CanvasFile::read(text, "#000000", None)
            .unwrap()
            .all
            .unwrap();
        // Both ends leave upwards: the curve rises above the cards, about 118 at its top.
        assert!(all.y < -100., "{all:?}");
        assert_eq!((all.x, all.width), (0., 400.));
        assert_eq!(all.y + all.height, 50.);
    }
}

#[cfg(test)]
mod typing_tests {
    use super::{
        Camera, CanvasFile, Hit, caption_waits, dropped_cards, hit, new_card, read_into,
        text_waits, told, typing_ops, write_now,
    };
    use crate::canvas::{self, Canvas, NodeKind};
    use crate::canvas_board::{Board, Saved};
    use crate::canvas_changes::{Replayed, fresh};
    use crate::canvas_ops::{Op, Report};
    use serde_json::Value;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;

    /// A card `a` whose text is `A`.
    const ONE: &str = r#"{"nodes":[{"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100}],"edges":[]}"#;

    /// A folder of its own for the test `name`, holding `ONE` as `a.canvas`: the folder and the
    /// canvas's path.
    fn canvas_file(name: &str) -> (PathBuf, PathBuf) {
        let folder = std::env::temp_dir().join(format!("rature-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.canvas");
        fs::write(&path, ONE).unwrap();
        (folder, path)
    }

    fn on_disk(path: &PathBuf) -> Canvas {
        Canvas::read(&fs::read_to_string(path).unwrap())
    }

    /// What each key gives the canvas being edited, as the field's text after it.
    fn type_keys(board: &mut Board, id: &str, texts: &[&str]) {
        for text in texts {
            for op in typing_ops(board.canvas(), id, text) {
                board.edit(op);
            }
        }
    }

    #[test]
    fn a_double_click_on_empty_space_makes_a_card_at_the_pointer() {
        let file = CanvasFile::read(ONE, "#000000", None).unwrap();
        let camera = Camera {
            x: -100.,
            y: -50.,
            zoom: 0.5,
        };
        // The board's point (400, 300) is the canvas's (700, 550): nothing there.
        let (x, y) = (400., 300.);
        assert_eq!(hit(&file.cards, camera, 0., None, x, y), Hit::Empty);
        let (at_x, at_y) = camera.to_canvas(x, y);
        assert_eq!((at_x, at_y), (700., 550.));
        let node = new_card(&file.canvas, at_x, at_y);
        let (width, height) = canvas::default_size(NodeKind::Text, Some(""));
        let rect = node.rect().unwrap();
        assert_eq!((rect.width, rect.height), (width, height));
        // Its middle under the pointer, on whole pixels.
        assert_eq!(
            (rect.x + width / 2., rect.y + height / 2.),
            (700., 550.),
            "{rect:?}"
        );
        assert_eq!((rect.x.fract(), rect.y.fract()), (0., 0.));
        assert_eq!(node.kind(), Some(NodeKind::Text));
        assert_eq!(node.text(), Some(""));
        let id = node.id().unwrap().to_string();
        assert_eq!(id.len(), 16);
        assert_ne!(id, "a");
        // Added, it is what a press there finds.
        let mut made = (*file.canvas).clone();
        let mut report = Report::default();
        Op::add_node(node).apply(&mut made, &mut report);
        assert!(report.is_clean());
        let made = CanvasFile::read(&made.write().unwrap(), "#000000", None).unwrap();
        assert_eq!(hit(&made.cards, camera, 0., None, x, y), Hit::Card(id));
    }

    /// Another program adds a text card `id` at `y` to the canvas at `path`, as `rature canvas
    /// edit` would.
    fn add_from_outside(path: &PathBuf, id: &str, y: f64) {
        let mut theirs = on_disk(path);
        let rect = canvas::Rect {
            x: 0.,
            y,
            width: 200.,
            height: 100.,
        };
        Op::add_node(canvas::Node::new_text(id, id, rect))
            .apply(&mut theirs, &mut Report::default());
        fs::write(path, theirs.write().unwrap()).unwrap();
    }

    /// The file at `path` read again by `board`, which last read `read`: the cards fresh, and
    /// what it read now.
    fn read_again(
        board: &mut Board,
        read: Arc<Canvas>,
        path: &PathBuf,
    ) -> (Vec<String>, Arc<Canvas>) {
        let disk = Arc::new(on_disk(path));
        let (before, after) = read_into(board, read, Arc::clone(&disk));
        (fresh(&before, &after), disk)
    }

    #[test]
    fn an_outside_write_freshens_its_cards_and_the_boards_own_writes_nothing() {
        let (folder, path) = canvas_file("view-fresh");
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        let read = Arc::new(on_disk(&path));
        // The user moves `a`, not written yet.
        board.edit(Op::move_node(board.canvas(), "a", 40., 0.).unwrap());
        // Another program rewords `a` and adds `b`, as `rature canvas edit` would.
        let mut theirs = on_disk(&path);
        for op in typing_ops(&theirs, "a", "A from outside") {
            op.apply(&mut theirs, &mut Report::default());
        }
        fs::write(&path, theirs.write().unwrap()).unwrap();
        add_from_outside(&path, "b", 300.);
        // Read again: its cards are fresh, the user's move is not, and is kept.
        let (fresh_now, read) = read_again(&mut board, read, &path);
        assert_eq!(fresh_now, ["a", "b"]);
        let a = board.canvas().node("a").unwrap();
        assert_eq!(
            (a.rect().unwrap().x, a.text()),
            (40., Some("A from outside"))
        );
        // Without a board, the file as shown against the file read.
        let shown = Replayed::read(Arc::new(Canvas::read(ONE)));
        assert_eq!(
            fresh(&shown, &Replayed::read(Arc::clone(&read))),
            ["a", "b"]
        );
        // The board writes the move: read again, nothing is fresh.
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(on_disk(&path).node("a").unwrap().rect().unwrap().x, 40.);
        let (fresh_now, read) = read_again(&mut board, read, &path);
        assert!(fresh_now.is_empty(), "{fresh_now:?}");
        // Read while its write runs, as the watch tells of it before the write ends: nothing.
        board.edit(Op::move_node(board.canvas(), "b", 0., 400.).unwrap());
        let written = board.writing().run().unwrap();
        assert_eq!(on_disk(&path).node("b").unwrap().rect().unwrap().y, 400.);
        let (fresh_now, read) = read_again(&mut board, read, &path);
        assert!(fresh_now.is_empty(), "{fresh_now:?}");
        assert!(matches!(board.written(written), Saved::Done { .. }));
        let (fresh_now, _) = read_again(&mut board, read, &path);
        assert!(fresh_now.is_empty(), "{fresh_now:?}");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_card_added_from_outside_is_fresh_whenever_the_board_s_write_ends() {
        let (folder, path) = canvas_file("view-fresh-written");
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        let read = Arc::new(on_disk(&path));
        // The user moves `a`; just before its write runs, another program adds `b`, and the
        // write replays the move on a file that has it.
        board.edit(Op::move_node(board.canvas(), "a", 40., 0.).unwrap());
        let writing = board.writing();
        add_from_outside(&path, "b", 300.);
        let written = writing.run().unwrap();
        // The write ends before the file is read again: the board takes the text it wrote,
        // `b` in it, and the reread still finds `b` fresh, never the user's move.
        assert!(matches!(board.written(written), Saved::Done { .. }));
        assert!(board.canvas().node("b").is_some());
        let (fresh_now, read) = read_again(&mut board, read, &path);
        assert_eq!(fresh_now, ["b"]);
        // The file read again while a write runs: `c` added before it, read before it ends.
        board.edit(Op::move_node(board.canvas(), "a", 80., 0.).unwrap());
        let writing = board.writing();
        add_from_outside(&path, "c", 600.);
        let written = writing.run().unwrap();
        let (fresh_now, read) = read_again(&mut board, read, &path);
        assert_eq!(fresh_now, ["c"]);
        assert!(matches!(board.written(written), Saved::Done { .. }));
        // Read once more as the write ends, as the reader does: nothing new.
        let (fresh_now, _) = read_again(&mut board, read, &path);
        assert!(fresh_now.is_empty(), "{fresh_now:?}");
        assert_eq!(on_disk(&path).node("a").unwrap().rect().unwrap().x, 80.);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_dropped_from_the_tree_is_written_as_its_card_and_undone() {
        let (folder, path) = canvas_file("view-tree-drop");
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        let nodes = dropped_cards(
            board.canvas(),
            (700., 550.),
            &[("notes/plan.md".to_string(), None)],
        );
        let id = nodes[0].id().unwrap().to_string();
        for node in nodes {
            board.edit(Op::add_node(node));
        }
        let saved = write_now(&mut board).unwrap().unwrap();
        assert!(matches!(saved, Saved::Done { written: true, report } if report.is_clean()));
        let disk = on_disk(&path);
        let node = disk.node(&id).unwrap();
        assert_eq!(node.kind(), Some(NodeKind::File));
        assert_eq!(node.file(), Some("notes/plan.md"));
        assert_eq!(
            node.rect(),
            Some(canvas::Rect {
                x: 500.,
                y: 350.,
                width: 400.,
                height: 400.,
            })
        );
        // The card it had is left as it was.
        assert_eq!(disk.node("a").unwrap().text(), Some("A"));
        assert!(board.undo());
        write_now(&mut board).unwrap().unwrap();
        assert!(on_disk(&path).node(&id).is_none());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn typing_a_text_is_one_set_text_operation_and_a_card_made_one_action() {
        let (folder, path) = canvas_file("view-typing");
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        type_keys(&mut board, "a", &["A ", "A b", "A bc", "A bc"]);
        match board.pending() {
            [Op::Set { id, fields, .. }] => {
                assert_eq!(id, "a");
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].key, "text");
                assert_eq!(fields[0].base, Some(Value::from("A")));
                assert_eq!(fields[0].value, Some(Value::from("A bc")));
            }
            other => panic!("{other:?}"),
        }
        assert!(text_waits(board.pending(), "a"));
        let saved = write_now(&mut board).unwrap().unwrap();
        assert!(matches!(saved, Saved::Done { written: true, report } if report.is_clean()));
        assert_eq!(on_disk(&path).node("a").unwrap().text(), Some("A bc"));
        assert!(!text_waits(board.pending(), "a"));
        // A card made and typed in, the keys resting between: written twice, undone at once.
        let mark = board.actions();
        let node = new_card(board.canvas(), 0., 300.);
        let id = node.id().unwrap().to_string();
        board.edit(Op::add_node(node));
        type_keys(&mut board, &id, &["x"]);
        write_now(&mut board).unwrap().unwrap();
        type_keys(&mut board, &id, &["xy"]);
        board.join_since(mark);
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(on_disk(&path).node(&id).unwrap().text(), Some("xy"));
        assert!(board.undo());
        assert!(board.canvas().node(&id).is_none());
        assert_eq!(
            board.canvas().node("a").unwrap().text(),
            Some("A bc"),
            "the edit before is an action of its own"
        );
        write_now(&mut board).unwrap().unwrap();
        assert!(on_disk(&path).node(&id).is_none());
        assert!(board.redo());
        assert_eq!(board.canvas().node(&id).unwrap().text(), Some("xy"));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn typing_a_caption_is_one_operation_a_blank_one_removes_it_and_undo_gives_it_back() {
        let (folder, path) = canvas_file("view-caption");
        let picture = r#"{"nodes":[{"id":"p","type":"file","file":"harbour.png","rature-style":"draw","x":0,"y":0,"width":400,"height":300,"zz":1}],"edges":[]}"#;
        fs::write(&path, picture).unwrap();
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        let type_caption = |board: &mut Board, texts: &[&str]| {
            for text in texts {
                if let Some(op) = crate::canvas_caption::set(board.canvas(), "p", text) {
                    board.edit(op);
                }
            }
        };
        type_caption(&mut board, &["T", "Th", "The harbour"]);
        match board.pending() {
            [Op::Set { id, fields, .. }] => {
                assert_eq!(id, "p");
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].key, "rature-caption");
                assert_eq!(fields[0].base, None);
                assert_eq!(fields[0].value, Some(Value::from("The harbour")));
            }
            other => panic!("{other:?}"),
        }
        assert!(caption_waits(board.pending(), "p"));
        let saved = write_now(&mut board).unwrap().unwrap();
        assert!(matches!(saved, Saved::Done { written: true, report } if report.is_clean()));
        assert!(!caption_waits(board.pending(), "p"));
        // Its own style and the field nobody knows stay where they were, the caption after them.
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            Canvas::read(&picture.replacen(
                r#""zz":1}"#,
                r#""zz":1,"rature-caption":"The harbour"}"#,
                1
            ))
            .write()
            .unwrap()
        );
        // Typed blank, it goes; undone, it comes back.
        let mark = board.actions();
        type_caption(&mut board, &["", "  "]);
        board.join_since(mark);
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(on_disk(&path).node("p").unwrap().caption(), None);
        assert!(board.undo());
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(
            on_disk(&path).node("p").unwrap().caption(),
            Some("The harbour")
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_text_changed_on_disk_while_typing_wins_and_what_was_typed_goes_to_the_clipboard() {
        let (folder, path) = canvas_file("view-typing-conflict");
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        type_keys(&mut board, "a", &["A t", "A typed"]);
        // Another program rewrites the card meanwhile; the file is read again.
        let theirs = ONE.replace(r#""text":"A""#, r#""text":"A theirs""#);
        fs::write(&path, &theirs).unwrap();
        board.refresh(&theirs);
        assert_eq!(board.canvas().node("a").unwrap().text(), Some("A theirs"));
        assert!(
            text_waits(board.pending(), "a"),
            "what was typed still waits"
        );
        let Saved::Done { report, .. } = write_now(&mut board).unwrap().unwrap() else {
            panic!("not written");
        };
        let (said, clipboard) = told(&report).unwrap();
        assert_eq!(clipboard.as_deref(), Some("A typed"));
        assert!(
            said.starts_with("a was changed in the file too")
                && said.ends_with("what you typed is in the clipboard"),
            "{said}"
        );
        assert_eq!(on_disk(&path).node("a").unwrap().text(), Some("A theirs"));
        // Nothing waits: the field is given the disk's text, typed on from there.
        assert!(!text_waits(board.pending(), "a"));
        assert_eq!(board.canvas().node("a").unwrap().text(), Some("A theirs"));
        assert_eq!(told(&Report::default()), None);
        let _ = fs::remove_dir_all(&folder);
    }
}

#[cfg(test)]
mod told_tests {
    use super::{CanvasFile, called, card_node, told_id};
    use crate::kit::told;
    use crate::spoken::Said;
    use gpui_kit::{AccessibleAction, Role, WeakEntity};
    use std::collections::HashSet;

    #[test]
    fn a_card_s_node_says_its_text_whether_it_is_selected_and_offers_a_click() {
        let node = |id: &str, selected| {
            let said = Said::card("Plan", "# Plan\n\nSow.");
            let board = WeakEntity::new_invalid();
            told(&card_node("told".into(), said, id, selected, board))
        };
        let card = node("a", true);
        assert_eq!(card.role(), Role::Article);
        assert_eq!(card.label(), Some("Plan"));
        assert_eq!(card.value(), Some("# Plan\n\nSow."));
        assert_eq!(card.description(), Some("# Plan\n\nSow."));
        assert_eq!(card.is_selected(), Some(true));
        assert!(card.supports_action(AccessibleAction::Click));
        assert_eq!(node("a", false).is_selected(), Some(false));
        // Without an id, a card is never selected.
        assert!(!node("", false).supports_action(AccessibleAction::Click));
    }

    #[test]
    fn each_node_has_an_id_of_its_own_made_from_the_cards() {
        let mut seen = HashSet::new();
        let ids = [("a", 0), ("b", 1), ("a", 2), ("", 3), ("", 4)]
            .map(|(id, index)| told_id(&mut seen, "told-card", id, index));
        for (i, id) in ids.iter().enumerate() {
            assert!(!ids[i + 1..].contains(id), "{id:?} twice");
        }
        // Moved in the file, or alone in sight: the same node.
        assert_eq!(told_id(&mut HashSet::new(), "told-card", "b", 7), ids[1]);
    }

    #[test]
    fn a_card_without_a_title_is_named_by_what_it_is() {
        let text = r#"{"nodes":[
            {"id":"g","type":"group","x":0,"y":0,"width":9,"height":9},
            {"id":"t","type":"text","text":" ","x":0,"y":0,"width":9,"height":9},
            {"id":"f","type":"file","x":0,"y":0,"width":9,"height":9},
            {"id":"l","type":"link","url":"a.org","x":0,"y":0,"width":9,"height":9}
        ],"edges":[]}"#;
        let file = CanvasFile::read(text, "#000000", None).unwrap();
        let names: Vec<&str> = file.cards.iter().map(called).collect();
        assert_eq!(
            names,
            [
                "Group without a label",
                "Empty card",
                "Card without a name",
                "a.org"
            ]
        );
    }
}

#[cfg(test)]
mod edge_tests {
    use super::{
        Camera, CanvasFile, Ends, coloring, ending, find_edge, label_waits, labelling, link_at,
        linking, target, write_now,
    };
    use crate::canvas::Canvas;
    use crate::canvas_board::Board;
    use crate::canvas_edges::Side;
    use crate::canvas_ops::{Op, Report};
    use serde_json::Value;
    use std::fs;

    /// Cards `a` and `b` side by side, a third `c` below, and an edge from `a` to `b`.
    const TWO: &str = r##"{"nodes":[
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","x":400,"y":0,"width":200,"height":100},
        {"id":"c","type":"text","text":"C","x":0,"y":300,"width":200,"height":100}
    ],"edges":[
        {"id":"ab","fromNode":"a","toNode":"b"}
    ]}"##;

    const CAMERA: Camera = Camera {
        x: -100.,
        y: -100.,
        zoom: 1.,
    };

    fn applied(canvas: &Canvas, ops: &[Op]) -> Canvas {
        let mut canvas = canvas.clone();
        let mut report = Report::default();
        for op in ops {
            op.apply(&mut canvas, &mut report);
        }
        assert!(report.is_clean(), "{report:?}");
        canvas
    }

    /// The edge drawn from the handle at the board's point `from` to the board's point `to`, as
    /// the board makes it.
    fn drawn(file: &CanvasFile, from: (f32, f32), to: (f32, f32)) -> Option<Op> {
        let (id, side) = link_at(&file.cards, CAMERA, Some("a"), from.0, from.1)?;
        let (to, to_side) = target(&file.cards, CAMERA, 0., &id, to.0, to.1)?;
        linking(&file.canvas, &id, side, &to, to_side)
    }

    #[test]
    fn a_drag_from_a_side_to_a_card_adds_an_edge_with_both_sides() {
        let file = CanvasFile::read(TWO, "#000000", None).unwrap();
        let screen = |x: f32, y: f32| CAMERA.to_screen(x, y);
        // The handles: at the middle of each side of the card under the pointer, within reach.
        let (x, y) = screen(200., 50.);
        assert_eq!(
            link_at(&file.cards, CAMERA, Some("a"), x + 4., y - 3.),
            Some(("a".into(), Side::Right))
        );
        let (x, y) = screen(100., 100.);
        assert_eq!(
            link_at(&file.cards, CAMERA, Some("a"), x, y + 5.),
            Some(("a".into(), Side::Bottom))
        );
        assert_eq!(link_at(&file.cards, CAMERA, Some("a"), x + 20., y), None);
        assert_eq!(link_at(&file.cards, CAMERA, None, x, y), None);
        // From a's right side onto b, near its left side: both sides kept.
        let op = drawn(&file, screen(200., 50.), screen(405., 40.)).unwrap();
        let Op::AddEdge { edge, .. } = &op else {
            panic!("{op:?}");
        };
        let keys: Vec<&str> = edge.fields().keys().map(String::as_str).collect();
        assert_eq!(keys, ["id", "fromNode", "fromSide", "toNode", "toSide"]);
        assert_eq!(edge.source_node(), Some("a"));
        assert_eq!(edge.fields()["fromSide"], "right");
        assert_eq!(edge.target_node(), Some("b"));
        assert_eq!(edge.fields()["toSide"], "left");
        let id = edge.id().unwrap().to_string();
        assert!(id != "ab" && id != "a" && id != "b");
        let added = applied(&file.canvas, std::slice::from_ref(&op));
        assert_eq!(added.edges().len(), 2);
        assert!(added.write().is_ok(), "a valid canvas");
        // The side nearest the pointer: b's bottom, c's top from a's bottom.
        let op = drawn(&file, screen(200., 50.), screen(500., 96.)).unwrap();
        assert!(matches!(&op, Op::AddEdge { edge, .. } if edge.fields()["toSide"] == "bottom"));
        let op = drawn(&file, screen(100., 100.), screen(100., 303.)).unwrap();
        assert!(matches!(&op, Op::AddEdge { edge, .. }
            if edge.fields()["fromSide"] == "bottom" && edge.target_node() == Some("c")
                && edge.fields()["toSide"] == "top"));
        // Let go just beside a card, within a handle's reach: still on it.
        let op = drawn(&file, screen(200., 50.), screen(396., 50.)).unwrap();
        assert!(matches!(&op, Op::AddEdge { edge, .. } if edge.target_node() == Some("b")));
    }

    #[test]
    fn a_drag_to_empty_space_or_back_onto_its_card_makes_nothing() {
        let file = CanvasFile::read(TWO, "#000000", None).unwrap();
        let screen = |x: f32, y: f32| CAMERA.to_screen(x, y);
        assert_eq!(drawn(&file, screen(200., 50.), screen(300., 200.)), None);
        assert_eq!(drawn(&file, screen(200., 50.), screen(1000., 1000.)), None);
        assert_eq!(drawn(&file, screen(200., 50.), screen(100., 50.)), None);
        // Never to a node that is not there: the canvas would not be valid.
        assert_eq!(
            linking(&file.canvas, "a", Side::Right, "gone", Side::Left),
            None
        );
        assert_eq!(
            linking(&file.canvas, "a", Side::Right, "a", Side::Left),
            None
        );
    }

    #[test]
    fn each_change_of_an_edge_is_its_operation_undone_by_its_inverse() {
        let canvas = Canvas::read(TWO);
        let field = |canvas: &Canvas, key: &str| {
            find_edge(canvas, "ab").unwrap().fields().get(key).cloned()
        };
        let undone = |ops: &[Op]| {
            let done = applied(&canvas, ops);
            let inverse: Vec<Op> = ops.iter().rev().map(Op::inverse).collect();
            assert_eq!(applied(&done, &inverse), canvas);
            done
        };
        // The label: set, then blank removes it.
        let ops = labelling(&canvas, "ab", "goes to");
        assert!(
            matches!(ops.as_slice(), [Op::Set { fields, .. }] if fields.len() == 1 && fields[0].key == "label")
        );
        let labelled = undone(&ops);
        assert_eq!(field(&labelled, "label"), Some(Value::from("goes to")));
        assert!(labelling(&canvas, "ab", "  ").is_empty(), "none to remove");
        let cleared = applied(&labelled, &labelling(&labelled, "ab", " "));
        assert_eq!(field(&cleared, "label"), None);
        // The colour: a preset, then none.
        let ops = coloring(&canvas, "ab", Some(4));
        assert_eq!(ops.len(), 1);
        let colored = undone(&ops);
        assert_eq!(field(&colored, "color"), Some(Value::from("4")));
        assert!(coloring(&canvas, "ab", None).is_empty());
        let plain = applied(&colored, &coloring(&colored, "ab", None));
        assert_eq!(field(&plain, "color"), None);
        // The ends: by default an arrow where it goes to.
        assert!(ending(&canvas, "ab", Ends::One).is_empty());
        let both = undone(&ending(&canvas, "ab", Ends::Both));
        assert_eq!(field(&both, "fromEnd"), Some(Value::from("arrow")));
        assert_eq!(field(&both, "toEnd"), None, "an arrow already");
        let none = undone(&ending(&canvas, "ab", Ends::Plain));
        assert_eq!(field(&none, "fromEnd"), None, "none already");
        assert_eq!(field(&none, "toEnd"), Some(Value::from("none")));
        let back = applied(&none, &ending(&none, "ab", Ends::One));
        assert_eq!(field(&back, "toEnd"), Some(Value::from("arrow")));
        // Deleted, and given back where it was.
        let ops: Vec<Op> = Op::delete_edge(&canvas, "ab").into_iter().collect();
        assert!(matches!(ops.as_slice(), [Op::DeleteEdge { .. }]));
        assert!(undone(&ops).edges().is_empty());
        // An edge no longer there: nothing.
        assert!(labelling(&canvas, "gone", "x").is_empty());
        assert!(coloring(&canvas, "gone", Some(1)).is_empty());
        assert!(ending(&canvas, "gone", Ends::Both).is_empty());
    }

    #[test]
    fn edges_drawn_and_changed_are_written_and_undone_with_ctrl_z() {
        let folder = std::env::temp_dir().join(format!("rature-view-edges-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.canvas");
        fs::write(&path, TWO).unwrap();
        let on_disk = || Canvas::read(&fs::read_to_string(&path).unwrap());
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        let op = linking(board.canvas(), "b", Side::Bottom, "c", Side::Right).unwrap();
        let id = match &op {
            Op::AddEdge { edge, .. } => edge.id().unwrap().to_string(),
            other => panic!("{other:?}"),
        };
        board.edit(op);
        write_now(&mut board).unwrap().unwrap();
        let edge = find_edge(&on_disk(), &id).cloned().unwrap();
        assert_eq!(edge.fields()["toSide"], "right");
        // A label typed key by key: one operation, the edge's.
        for text in ["n", "ne", "next"] {
            for op in labelling(board.canvas(), &id, text) {
                board.edit(op);
            }
        }
        assert_eq!(board.pending().len(), 1);
        assert!(label_waits(board.pending(), &id));
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(find_edge(&on_disk(), &id).unwrap().label(), Some("next"));
        // Undone: the label, then the edge itself.
        assert!(board.undo());
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(find_edge(&on_disk(), &id).unwrap().label(), None);
        assert!(board.undo());
        write_now(&mut board).unwrap().unwrap();
        assert!(find_edge(&on_disk(), &id).is_none());
        assert_eq!(on_disk(), Canvas::read(TWO));
        let _ = fs::remove_dir_all(&folder);
    }
}

#[cfg(test)]
mod style_tests {
    use super::Restyle::{Reset, Toggle};
    use super::{ResetStyle, ToggleStyle, find_edge, keys, press_style, styling, write_now};
    use crate::canvas::Canvas;
    use crate::canvas_board::Board;
    use crate::canvas_ops::Op;
    use crate::canvas_sketch::{FIELD, Style};
    use serde_json::Value;
    use std::fs;

    /// A card, a group around it, a card whose style Rature does not know, and an edge.
    const BOARD: &str = r##"{"nodes":[
        {"id":"g","type":"group","label":"G","x":-50,"y":-50,"width":800,"height":300},
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","rature-style":"wavy","x":400,"y":0,"width":200,"height":100}
    ],"edges":[
        {"id":"ab","fromNode":"a","toNode":"b","rature-style":2}
    ]}"##;

    /// The style field of the node or edge `id`.
    fn style(canvas: &Canvas, id: &str) -> Option<Value> {
        let fields = match canvas.node(id) {
            Some(node) => node.fields(),
            None => find_edge(canvas, id).unwrap().fields(),
        };
        fields.get(FIELD).cloned()
    }

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).into()).collect()
    }

    #[test]
    fn w_toggles_and_shift_w_resets_the_style_on_a_canvas_only() {
        use crate::workspace;
        use gpui_kit::{KeyContext, Keymap, Keystroke};
        use std::any::TypeId;
        let mut keymap = Keymap::new(keys());
        keymap.add_bindings(workspace::keys());
        let bound = |key: &str, contexts: &[&str]| {
            let typed = [Keystroke::parse(key).unwrap()];
            let stack: Vec<KeyContext> = contexts
                .iter()
                .map(|context| KeyContext::parse(context).unwrap())
                .collect();
            let (bindings, pending) = keymap.bindings_for_input(&typed, &stack);
            assert!(!pending, "no key begins with {key}");
            bindings
                .iter()
                .map(|binding| binding.action().as_any().type_id())
                .collect::<Vec<_>>()
        };
        let canvas = ["Workspace", "Reader Canvas"];
        assert_eq!(bound("w", &canvas), [TypeId::of::<ToggleStyle>()]);
        assert_eq!(bound("shift-w", &canvas), [TypeId::of::<ResetStyle>()]);
        for key in ["w", "shift-w"] {
            assert!(bound(key, &["Workspace", "Reader"]).is_empty());
            assert!(bound(key, &["Workspace", "Tree"]).is_empty());
        }
    }

    #[test]
    fn the_style_of_the_selection_follows_the_first_and_an_unknown_one_is_none() {
        let canvas = Canvas::read(BOARD);
        let styled = |names: &[&str], edge: Option<&str>, configured, what| {
            let ops = styling(&canvas, &ids(names), edge, configured, what);
            let mut done = canvas.clone();
            for op in &ops {
                op.apply(&mut done, &mut Default::default());
            }
            (ops.len(), done)
        };
        // A card and its group: the other style than the canvas's.
        let (count, done) = styled(&["a", "g"], None, Style::Clean, Toggle);
        assert_eq!(count, 2);
        assert_eq!(style(&done, "a"), Some("draw".into()));
        assert_eq!(style(&done, "g"), Some("draw".into()));
        let (_, done) = styled(&["a"], None, Style::Draw, Toggle);
        assert_eq!(style(&done, "a"), Some("clean".into()));
        // A value Rature does not know, a string or not, is none: replaced by the next one.
        let (_, done) = styled(&["b", "a"], None, Style::Clean, Toggle);
        assert_eq!(style(&done, "b"), Some("draw".into()));
        assert_eq!(style(&done, "a"), Some("draw".into()));
        let (count, done) = styled(&[], Some("ab"), Style::Clean, Toggle);
        assert_eq!(count, 1);
        assert_eq!(style(&done, "ab"), Some("draw".into()));
        // Nothing selected, or what was is gone: nothing.
        assert_eq!(styled(&[], None, Style::Clean, Toggle).0, 0);
        assert_eq!(styled(&["gone"], Some("gone"), Style::Clean, Toggle).0, 0);
        // The first that is there decides.
        let (count, done) = styled(&["gone", "a"], None, Style::Clean, Toggle);
        assert_eq!(count, 1);
        assert_eq!(style(&done, "a"), Some("draw".into()));
        // The reset removes the field from those that have it, whatever its value.
        let (count, done) = styled(&["a", "b"], Some("ab"), Style::Draw, Reset);
        assert_eq!(count, 2);
        assert_eq!(style(&done, "b"), None);
        assert_eq!(style(&done, "ab"), None);
        // None has it, nothing selected, or what was is gone: nothing.
        assert_eq!(styled(&["a", "g"], None, Style::Clean, Reset).0, 0);
        assert_eq!(styled(&[], None, Style::Clean, Reset).0, 0);
        assert_eq!(styled(&["gone"], Some("gone"), Style::Clean, Reset).0, 0);
    }

    #[test]
    fn each_press_of_w_is_one_action_written_and_undone_by_one_ctrl_z() {
        let folder = std::env::temp_dir().join(format!("rature-view-style-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.canvas");
        fs::write(&path, BOARD).unwrap();
        let on_disk = || Canvas::read(&fs::read_to_string(&path).unwrap());
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        // A card, its group and an edge: the first, which has no style of its own, decides.
        let (cards, edge) = (ids(&["a", "g"]), Some("ab"));
        let all = ["a", "g", "ab"];
        let press = |board: &mut Board, what| press_style(board, &cards, edge, Style::Clean, what);
        let before = board.actions();
        // Drawn, written.
        assert!(press(&mut board, Toggle));
        write_now(&mut board).unwrap().unwrap();
        let disk = on_disk();
        for id in all {
            assert_eq!(style(&disk, id), Some("draw".into()), "{id}");
        }
        assert_eq!(style(&disk, "b"), Some("wavy".into()), "not selected");
        // Clean, then the canvas's again, before any write: one action each all the same.
        assert!(press(&mut board, Toggle));
        for id in all {
            assert_eq!(style(board.canvas(), id), Some("clean".into()), "{id}");
        }
        assert!(press(&mut board, Reset));
        assert_eq!(board.actions(), before + 3);
        write_now(&mut board).unwrap().unwrap();
        let disk = on_disk();
        for id in all {
            assert_eq!(style(&disk, id), None, "{id}");
        }
        assert_eq!(style(&disk, "b"), Some("wavy".into()), "not selected");
        // Nothing left to give back: no action.
        assert!(!press(&mut board, Reset));
        assert_eq!(board.actions(), before + 3);
        // One Ctrl-z: the fields as they were before the last press, all three.
        assert!(board.undo());
        write_now(&mut board).unwrap().unwrap();
        let disk = on_disk();
        for id in all {
            assert_eq!(style(&disk, id), Some("clean".into()), "{id}");
        }
        // An edge alone: one operation each press, never joined with the one before.
        let before = board.actions();
        assert!(press_style(&mut board, &[], edge, Style::Clean, Toggle));
        assert!(press_style(&mut board, &[], edge, Style::Clean, Toggle));
        assert_eq!(board.actions(), before + 2);
        assert!(board.undo());
        assert_eq!(style(board.canvas(), "ab"), Some("draw".into()));
        assert!(board.undo());
        assert_eq!(style(board.canvas(), "ab"), Some("clean".into()));
        // A change that is no style keeps the field.
        let moved = Op::move_node(board.canvas(), "a", 20., 0.).unwrap();
        board.edit(moved);
        write_now(&mut board).unwrap().unwrap();
        let disk = on_disk();
        for id in all {
            assert_eq!(style(&disk, id), Some("clean".into()), "{id}");
        }
        assert_eq!(style(&disk, "b"), Some("wavy".into()));
        // Undone to the end: the file as it was, byte for byte.
        while board.undo() {}
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            Canvas::read(BOARD).write().unwrap()
        );
        let _ = fs::remove_dir_all(&folder);
    }
}

/// The bar over the cards and groups selected, each tool as it is pressed, on a file.
#[cfg(test)]
mod selection_tests {
    use super::{CanvasFile, Restyle, Tint, act, press_style, redressed, title_waits, write_now};
    use crate::canvas::{Canvas, Node};
    use crate::canvas_board::Board;
    use crate::canvas_ops::Op;
    use crate::canvas_selection::{Order, Shown, coloring, ordering, shown, titling};
    use crate::canvas_sketch::{FIELD, Style};
    use serde_json::Value;
    use std::fs;
    use std::path::PathBuf;

    /// A group, a card with a colour of its own, a card drawn by hand, an edge, and a stroke.
    const BOARD: &str = r##"{"nodes":[
        {"id":"g","type":"group","label":"Field","x":-50,"y":-50,"width":800,"height":300},
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100,"color":"#aabbcc"},
        {"id":"b","type":"text","text":"B","rature-style":"draw","x":400,"y":0,"width":200,"height":100}
    ],"edges":[
        {"id":"ab","fromNode":"a","toNode":"b"}
    ],"rature":{"strokes":[
        {"id":"s","x":0,"y":0,"points":[[0,0],[10,10]],"size":4,"color":"2"}
    ]}}"##;

    /// [`BOARD`] in a folder of its own, removed once the test is done.
    struct File(PathBuf);

    impl File {
        fn new(name: &str) -> (Self, Board) {
            let folder = std::env::temp_dir().join(format!(
                "rature-view-selection-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            let path = folder.join("a.canvas");
            fs::write(&path, BOARD).unwrap();
            let board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
            (Self(folder), board)
        }

        /// The canvas on disk, once what waits is written.
        fn written(&self, board: &mut Board) -> Canvas {
            write_now(board).unwrap().unwrap();
            Canvas::read(&fs::read_to_string(self.0.join("a.canvas")).unwrap())
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).into()).collect()
    }

    /// Does `ops` as a press on the bar does.
    fn press(board: &mut Board, ops: Vec<Op>) {
        assert!(!ops.is_empty());
        act(board, ops, false);
    }

    fn field(canvas: &Canvas, id: &str, key: &str) -> Option<Value> {
        canvas.node(id).unwrap().fields().get(key).cloned()
    }

    fn order(canvas: &Canvas) -> String {
        let ids: Vec<&str> = canvas.nodes().iter().filter_map(Node::id).collect();
        ids.concat()
    }

    #[test]
    fn the_bar_shows_on_a_selection_and_hides_without_one_or_while_busy() {
        let canvas = Canvas::read(BOARD);
        let bar = |names: &[&str], busy| shown(&canvas, &ids(names), busy);
        assert!(bar(&["a"], false).is_some());
        assert!(bar(&["g"], false).is_some());
        assert!(bar(&["a", "b", "g"], false).is_some());
        assert_eq!(bar(&[], false), None);
        // A card gone, an edge, a stroke alone: no card nor group.
        for id in ["gone", "ab", "s"] {
            assert_eq!(bar(&[id], false), None, "{id}");
        }
        // Something held by the pointer, or typed.
        assert_eq!(bar(&["a"], true), None);
    }

    #[test]
    fn the_bar_has_what_all_the_selection_has_as_chosen() {
        let canvas = Canvas::read(BOARD);
        let bar = |names: &[&str]| shown(&canvas, &ids(names), false).unwrap();
        // The group has no colour and no style of its own; `a` a colour that is no preset.
        assert_eq!(bar(&["g"]).color, Some(None));
        assert_eq!(bar(&["a"]).color, None);
        assert_eq!(bar(&["g", "b"]).color, Some(None));
        assert_eq!(bar(&["g", "a"]).color, None);
        assert_eq!(bar(&["g", "a"]).style, Some(None));
        assert_eq!(bar(&["b"]).style, Some(Some(Style::Draw)));
        assert_eq!(bar(&["a", "b"]).style, None);
    }

    #[test]
    fn a_mixed_selection_shows_only_the_tools_they_share() {
        let canvas = Canvas::read(BOARD);
        let bar = |names: &[&str]| shown(&canvas, &ids(names), false).unwrap();
        // A group alone: all of them, its title too.
        let group = bar(&["g"]);
        assert!(group.cards);
        assert_eq!(group.title.as_deref(), Some("g"));
        // A card alone, or with a group: no title.
        for names in [&["a"][..], &["g", "a"]] {
            let Shown { cards, title, .. } = bar(names);
            assert!(cards && title.is_none(), "{names:?}");
        }
        // With a stroke, which has a colour alone: neither style, order nor title.
        for names in [&["a", "s"][..], &["g", "s"]] {
            let Shown { cards, title, .. } = bar(names);
            assert!(!cards && title.is_none(), "{names:?}");
        }
    }

    #[test]
    fn a_colour_goes_to_all_the_selection_written_and_one_undo_restores_it() {
        let (file, mut board) = File::new("colour");
        let before = board.canvas().clone();
        let selected = ids(&["g", "a", "s"]);
        let ops = coloring(board.canvas(), &selected, Some(4));
        press(&mut board, ops);
        assert_eq!(board.actions(), 1);
        let disk = file.written(&mut board);
        for id in ["g", "a"] {
            assert_eq!(field(&disk, id, "color"), Some("4".into()), "{id}");
        }
        assert_eq!(disk.stroke("s").unwrap().fields()["color"], "4");
        assert_eq!(field(&disk, "b", "color"), None, "not selected");
        assert!(board.undo());
        assert_eq!(*board.canvas(), before);
        assert_eq!(file.written(&mut board), before);
        // Two colours one after the other, before any write: an action each.
        for color in [Some(1), None] {
            let ops = coloring(board.canvas(), &ids(&["a"]), color);
            press(&mut board, ops);
        }
        assert_eq!(field(board.canvas(), "a", "color"), None);
        assert!(board.undo());
        assert_eq!(field(board.canvas(), "a", "color"), Some("1".into()));
        assert!(board.undo());
        assert_eq!(*board.canvas(), before);
    }

    #[test]
    fn a_style_is_set_on_each_and_as_the_canvas_removes_it() {
        let (file, mut board) = File::new("style");
        let before = board.canvas().clone();
        let selected = ids(&["g", "a", "b"]);
        // Whatever the canvas's own style is: the one chosen.
        let style =
            |board: &mut Board, what| press_style(board, &selected, None, Style::Draw, what);
        for (own, name) in [(Style::Draw, "draw"), (Style::Clean, "clean")] {
            assert!(style(&mut board, Restyle::As(own)));
            let disk = file.written(&mut board);
            for id in ["g", "a", "b"] {
                assert_eq!(field(&disk, id, FIELD), Some(name.into()), "{id}");
            }
            // They have it already: nothing.
            assert!(!style(&mut board, Restyle::As(own)));
        }
        assert!(style(&mut board, Restyle::Reset));
        let disk = file.written(&mut board);
        for id in ["g", "a", "b"] {
            assert_eq!(field(&disk, id, FIELD), None, "{id}");
        }
        // One undo a press.
        assert_eq!(board.actions(), 3);
        for _ in 0..3 {
            assert!(board.undo());
        }
        assert_eq!(*board.canvas(), before);
    }

    #[test]
    fn front_and_back_change_the_order_in_the_file_and_are_undone() {
        let (file, mut board) = File::new("order");
        assert_eq!(order(board.canvas()), "gab");
        let ops = ordering(board.canvas(), &ids(&["a", "g"]), Order::Front);
        press(&mut board, ops);
        assert_eq!(order(&file.written(&mut board)), "bga");
        let ops = ordering(board.canvas(), &ids(&["a"]), Order::Back);
        press(&mut board, ops);
        assert_eq!(order(&file.written(&mut board)), "abg");
        assert!(board.undo());
        assert_eq!(order(&file.written(&mut board)), "bga");
        assert!(board.undo());
        assert_eq!(order(&file.written(&mut board)), "gab");
        assert!(!board.can_undo());
    }

    #[test]
    fn a_groups_title_is_typed_written_and_undone_at_once() {
        let (file, mut board) = File::new("title");
        let before = board.canvas().clone();
        let type_title = |board: &mut Board, texts: &[&str]| {
            let mark = board.actions();
            for text in texts {
                let ops = titling(board.canvas(), "g", text);
                act(board, ops, true);
            }
            board.join_since(mark);
        };
        type_title(&mut board, &["Field n", "Field notes"]);
        assert!(title_waits(board.pending(), "g"));
        let disk = file.written(&mut board);
        assert!(!title_waits(board.pending(), "g"));
        assert_eq!(disk.node("g").unwrap().label(), Some("Field notes"));
        assert!(board.undo());
        assert_eq!(*board.canvas(), before);
        // Typed blank, it goes.
        type_title(&mut board, &["", " "]);
        assert_eq!(field(&file.written(&mut board), "g", "label"), None);
        assert!(board.undo());
        assert_eq!(*board.canvas(), before);
    }

    #[test]
    fn a_change_shows_on_the_board_before_the_file_is_read_again() {
        let file = CanvasFile::read(BOARD, "#000000", None).unwrap();
        let mut canvas = Canvas::read(BOARD);
        assert!(redressed(&file.cards, &canvas).is_empty());
        let mut ops = coloring(&canvas, &ids(&["a"]), Some(3));
        ops.extend(titling(&canvas, "g", "Notes"));
        for op in &ops {
            op.apply(&mut canvas, &mut Default::default());
        }
        let changed = redressed(&file.cards, &canvas);
        let of = |id: &str| {
            let at = file.cards.iter().position(|card| card.id == id).unwrap();
            &changed.iter().find(|(index, _)| *index == at).unwrap().1
        };
        assert_eq!(changed.len(), 2);
        assert_eq!(of("a").tint, Some(Tint::Preset(3)));
        assert_eq!(of("a").title, None);
        assert_eq!(of("g").title.as_deref(), Some("Notes"));
    }
}

#[cfg(test)]
mod pen_tests {
    use super::{Area, CanvasFile, deleting, placing, stroke_moved, stroke_placing, write_now};
    use crate::canvas::Canvas;
    use crate::canvas_board::Board;
    use crate::canvas_ops::Op;
    use crate::canvas_pen::Drawing;
    use std::fs;

    const CARD: &str = r##"{"nodes":[
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100}
    ],"edges":[]}"##;

    #[test]
    fn a_stroke_drawn_moved_and_deleted_is_written_and_undone_with_ctrl_z() {
        let folder = std::env::temp_dir().join(format!("rature-view-pen-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.canvas");
        fs::write(&path, CARD).unwrap();
        let on_disk = || Canvas::read(&fs::read_to_string(&path).unwrap());
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        // A drag across the card: one point for each move of the pointer.
        let mut drawing = Drawing::default();
        for i in 0..20 {
            drawing.to(i as f32 * 5., 50. + (i % 3) as f32);
        }
        let stroke = drawing.stroke(board.canvas(), Some(1)).unwrap();
        let id = stroke.id().unwrap().to_string();
        board.edit(Op::add_stroke(stroke));
        write_now(&mut board).unwrap().unwrap();
        let drawn = on_disk().stroke(&id).cloned().unwrap();
        assert_eq!(drawn.points().unwrap(), drawing.points);
        assert_eq!(drawn.place(), Some((0., 50.)));
        // The file read again draws it.
        let text = fs::read_to_string(&path).unwrap();
        let file = CanvasFile::read(&text, "#000000", None).unwrap();
        assert_eq!(file.strokes.len(), 1);
        assert_eq!(file.strokes[0].id, id);
        // Dragged with the card: one action, the stroke by its place, rounded.
        let mut ops = placing(
            board.canvas(),
            &[(
                "a".to_string(),
                Area {
                    x: 10.,
                    y: 0.,
                    width: 200.,
                    height: 100.,
                },
            )],
        );
        let to = [(id.clone(), stroke_moved((0., 50.), (10.4, 0.)))];
        ops.extend(stroke_placing(board.canvas(), &to));
        assert_eq!(ops.len(), 2);
        board.edit_all(ops);
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(on_disk().stroke(&id).unwrap().place(), Some((10., 50.)));
        // Deleted with the card, both selected.
        let ops = deleting(board.canvas(), &["a".to_string(), id.clone()]);
        assert!(matches!(
            ops.as_slice(),
            [Op::DeleteNode { .. }, Op::DeleteStroke { .. }]
        ));
        board.edit_all(ops);
        write_now(&mut board).unwrap().unwrap();
        assert!(on_disk().stroke(&id).is_none() && on_disk().node("a").is_none());
        // `Ctrl-z` three times: the file as it was, without the key the stroke brought.
        for _ in 0..3 {
            assert!(board.undo());
            write_now(&mut board).unwrap().unwrap();
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            Canvas::read(CARD).write().unwrap()
        );
        let _ = fs::remove_dir_all(&folder);
    }
}

#[cfg(test)]
mod toolbar_tests {
    use super::{Camera, CanvasFile, Hit, hit, link_from, linking, new_card, target, write_now};
    use crate::canvas::{Canvas, NodeKind};
    use crate::canvas_board::{Board, Saved};
    use crate::canvas_edges::Side;
    use crate::canvas_ops::Op;
    use crate::canvas_toolbar::{Press, Tool, Tools, framed};
    use std::fs;

    /// Cards `a` and `b` side by side.
    const TWO: &str = r##"{"nodes":[
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","x":400,"y":0,"width":200,"height":100}
    ],"edges":[]}"##;

    const CAMERA: Camera = Camera {
        x: -100.,
        y: -100.,
        zoom: 1.,
    };

    /// What `tool` makes (`make`, against the canvas being edited), done on a board of `TWO`:
    /// one operation, written once, after which the selection is chosen again; undone by one
    /// `Ctrl-z`, the file is as it was. The file as it was once written.
    fn made_once(name: &str, tool: Tool, make: impl FnOnce(&Canvas) -> Option<Op>) -> Canvas {
        let folder =
            std::env::temp_dir().join(format!("rature-toolbar-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.canvas");
        fs::write(&path, TWO).unwrap();
        let on_disk = || Canvas::read(&fs::read_to_string(&path).unwrap());
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        let mut tools = Tools::default();
        tools.press(Press::Tool(tool));
        board.edit(make(board.canvas()).expect("made"));
        assert_eq!(board.pending().len(), 1, "one operation");
        let saved = write_now(&mut board).unwrap().unwrap();
        assert!(matches!(saved, Saved::Done { written: true, report } if report.is_clean()));
        assert!(write_now(&mut board).is_none(), "written once");
        tools.made();
        assert_eq!(tools.chosen(), Tool::Select);
        let done = on_disk();
        assert_ne!(done, Canvas::read(TWO));
        assert!(board.undo());
        write_now(&mut board).unwrap().unwrap();
        assert_eq!(on_disk(), Canvas::read(TWO));
        assert!(!board.can_undo(), "one Ctrl-z");
        let _ = fs::remove_dir_all(&folder);
        done
    }

    #[test]
    fn a_text_card_made_with_its_tool_is_written_once_and_undone() {
        let mut id = String::new();
        let done = made_once("text", Tool::Text, |canvas| {
            let node = new_card(canvas, 700., 550.);
            id = node.id().unwrap().to_string();
            Some(Op::add_node(node))
        });
        let node = done.node(&id).unwrap();
        assert_eq!(node.kind(), Some(NodeKind::Text));
        assert_eq!(node.text(), Some(""));
    }

    #[test]
    fn an_edge_made_with_its_tool_is_written_once_and_undone() {
        let file = CanvasFile::read(TWO, "#000000", None).unwrap();
        let screen = |x: f32, y: f32| CAMERA.to_screen(x, y);
        // Pressed anywhere on a card: from its side nearest the pointer.
        let (x, y) = screen(190., 50.);
        let (from, side) = link_from(&file.cards, CAMERA, 0., x, y).unwrap();
        assert_eq!((from.as_str(), side), ("a", Side::Right));
        let (x, y) = screen(100., 10.);
        assert_eq!(
            link_from(&file.cards, CAMERA, 0., x, y),
            Some(("a".into(), Side::Top))
        );
        // Pressed where no card is: nothing to draw from.
        let (x, y) = screen(300., 50.);
        assert_eq!(link_from(&file.cards, CAMERA, 0., x, y), None);
        // Let go on b, near its left side.
        let (x, y) = screen(420., 50.);
        let (to, to_side) = target(&file.cards, CAMERA, 0., &from, x, y).unwrap();
        assert_eq!((to.as_str(), to_side), ("b", Side::Left));
        let done = made_once("edge", Tool::Link, |canvas| {
            linking(canvas, &from, side, &to, to_side)
        });
        let edge = &done.edges()[0];
        assert_eq!(edge.source_node(), Some("a"));
        assert_eq!(edge.target_node(), Some("b"));
        assert_eq!(edge.fields()["fromSide"], "right");
        assert_eq!(edge.fields()["toSide"], "left");
    }

    #[test]
    fn a_group_framed_with_its_tool_is_written_once_under_the_cards_and_undone() {
        let done = made_once("group", Tool::Group, |canvas| {
            framed(canvas, (650.4, 130.), (-20., -20.2))
        });
        // Framed from either corner, rounded, below the cards it holds.
        let group = &done.nodes()[0];
        assert_eq!(group.kind(), Some(NodeKind::Group));
        let keys: Vec<&str> = group.fields().keys().map(String::as_str).collect();
        assert_eq!(keys, ["id", "type", "x", "y", "width", "height"]);
        let rect = group.rect().unwrap();
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (-20., -20., 670., 150.)
        );
        // On the board, a press inside it, off the cards, finds its background.
        let file = CanvasFile::read(&done.write().unwrap(), "#000000", None).unwrap();
        let (x, y) = CAMERA.to_screen(300., 50.);
        let id = group.id().unwrap().to_string();
        assert_eq!(hit(&file.cards, CAMERA, 0., None, x, y), Hit::Group(id));
        // A drag shorter than a side gives it its smallest one, from where it started.
        let canvas = Canvas::read(TWO);
        let small = |from, to| match framed(&canvas, from, to) {
            Some(Op::AddNode { node, .. }) => node.rect().unwrap(),
            other => panic!("{other:?}"),
        };
        let rect = small((100., 100.), (105., 98.));
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (100., 60., 40., 40.)
        );
        // Never a group out of a number's reach.
        assert!(framed(&canvas, (f32::NAN, 0.), (10., 10.)).is_none());
        assert!(framed(&canvas, (0., 0.), (f32::INFINITY, 10.)).is_none());
        assert!(framed(&canvas, (0., 0.), (2e9, 10.)).is_none());
    }
}

#[cfg(test)]
mod animation_tests {
    use super::{Camera, CanvasFile, Files, Playable, animations};
    use crate::animation::samples::{BLUE, RED, gif};
    use crate::canvas_animation as playing;
    use std::path::PathBuf;
    use std::time::Instant;

    /// Seen from just above the canvas's origin, on a board 1000 by 800.
    const CAMERA: Camera = Camera {
        x: -10.,
        y: -10.,
        zoom: 1.,
    };
    const BOARD: (f32, f32) = (1000., 800.);

    /// A canvas in a folder of its own, `pump.gif` in it (64 by 48, two frames) and `note.md`
    /// showing it: the gif as an image card in sight (`near`), as one too small to be seen
    /// (`tiny`) and as one far out of sight (`far`); in a text card and in the note's file card,
    /// both in sight. The canvas, its files read as the board reads them, and its folder.
    fn pump_board(name: &str) -> (CanvasFile, Files, PathBuf) {
        let folder = std::env::temp_dir().join(format!(
            "rature-board-animated-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("pump.gif"),
            gif(64, 48, &[(RED, 100), (BLUE, 200)]),
        )
        .unwrap();
        std::fs::write(folder.join("note.md"), "# Pump\n\n![Pump](pump.gif)\n").unwrap();
        let text = r##"{"nodes":[
            {"id":"near","type":"file","file":"pump.gif","x":0,"y":0,"width":200,"height":150},
            {"id":"text","type":"text","text":"![Pump](pump.gif)","x":300,"y":0,"width":300,"height":200},
            {"id":"note","type":"file","file":"note.md","x":0,"y":300,"width":300,"height":200},
            {"id":"tiny","type":"file","file":"pump.gif","x":700,"y":0,"width":20,"height":15},
            {"id":"far","type":"file","file":"pump.gif","x":5000,"y":5000,"width":200,"height":150}
        ],"edges":[]}"##;
        let file = CanvasFile::read(text, "#000000", Some(&folder)).unwrap();
        let mut files = Files::default();
        let paths = [folder.join("pump.gif"), folder.join("note.md")];
        let asked = files.ask(&paths);
        let read = paths
            .iter()
            .map(|path| (path.clone(), crate::canvas_files::read(path, "#000000")))
            .collect();
        assert!(files.put(asked, read, crate::document::IMAGES_MOST));
        (file, files, folder)
    }

    /// The animations of the board's cards, by their card's id, at `motion`.
    fn wanted(file: &CanvasFile, files: &Files, motion: bool) -> Vec<(String, Playable)> {
        let shown: Vec<_> = file.cards.iter().collect();
        animations(&shown, files, CAMERA, BOARD, motion)
            .into_iter()
            .map(|wanted| (file.cards[wanted.key.card].id.clone(), wanted))
            .collect()
    }

    /// The frame `wanted` shows now, and whether it asks for the next one: what its view does
    /// when it is drawn.
    fn asks(wanted: &Playable) -> (usize, bool) {
        let now = Instant::now();
        let since = wanted.plays.then_some(now);
        let (frame, next) = playing::shown(&playing::delays(&wanted.frames), since, now);
        (frame, next.is_some())
    }

    fn of<'a>(all: &'a [(String, Playable)], id: &str) -> &'a Playable {
        let found: Vec<_> = all.iter().filter(|(card, _)| card == id).collect();
        assert_eq!(found.len(), 1, "{id}");
        &found[0].1
    }

    #[test]
    fn an_animated_card_plays_on_a_canvas_embedded_in_a_page() {
        use super::{Detail, EMBEDDED_ROOM, embedded_height};
        let folder = std::env::temp_dir().join(format!(
            "rature-board-animated-embedded-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let pump = folder.join("pump.gif");
        std::fs::write(&pump, gif(64, 48, &[(RED, 100), (BLUE, 200)])).unwrap();
        let text = r##"{"nodes":[
            {"id":"pump","type":"file","file":"pump.gif","x":0,"y":0,"width":400,"height":300}
        ],"edges":[]}"##;
        let file = CanvasFile::read(text, "#000000", Some(&folder)).unwrap();
        // Its files read as an embedded board reads them, within its share of the room: the
        // frames kept.
        let mut files = Files::default();
        let asked = files.ask(std::slice::from_ref(&pump));
        let read = vec![(pump.clone(), crate::canvas_files::read(&pump, "#000000"))];
        assert!(files.put(asked, read, EMBEDDED_ROOM));
        // Framed whole in a page's column, as the page lays it out.
        let board = (700., embedded_height(file.all, 700.));
        let camera = Camera::framing(file.all.unwrap(), board.0, board.1);
        // The full detail, which draws images, at this zoom.
        assert_eq!(Detail::at(camera.zoom), Detail::Full);
        let shown: Vec<_> = file.cards.iter().collect();
        let all = animations(&shown, &files, camera, board, true);
        assert_eq!(all.len(), 1);
        assert!(all[0].plays && all[0].fill);
        assert_eq!(asks(&all[0]), (0, true));
        // With motion off, its first frame, as on the board.
        let still = animations(&shown, &files, camera, board, false);
        assert!(!still[0].plays);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_visible_animated_card_asks_for_its_frames() {
        let (file, files, folder) = pump_board("visible");
        let all = wanted(&file, &files, true);
        // The image card fills its box; a Markdown card's image is drawn at its own size.
        assert!(of(&all, "near").fill);
        assert!(!of(&all, "text").fill && !of(&all, "note").fill);
        for id in ["near", "text", "note"] {
            let wanted = of(&all, id);
            assert!(wanted.plays, "{id}");
            assert_eq!(wanted.frames.frame_count(), 2, "{id}");
            assert_eq!(asks(wanted), (0, true), "{id}");
        }
        // Each card its own view, of the same frames.
        let keys: std::collections::HashSet<_> = all.iter().map(|(_, w)| w.key).collect();
        assert_eq!(keys.len(), all.len());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_animated_card_out_of_sight_or_too_small_asks_for_none() {
        let (file, files, folder) = pump_board("out-of-sight");
        let all = wanted(&file, &files, true);
        for id in ["far", "tiny"] {
            let wanted = of(&all, id);
            assert!(!wanted.plays, "{id}");
            assert_eq!(asks(wanted), (0, false), "{id}");
        }
        // Its box (about 195 by 146 in the card) just out of sight on the left; then in it.
        let away = Camera { x: 200., ..CAMERA };
        let shown: Vec<_> = file.cards.iter().filter(|card| card.id == "near").collect();
        let near = animations(&shown, &files, away, BOARD, true);
        assert!(!near[0].plays);
        let back = Camera { x: 190., ..CAMERA };
        assert!(animations(&shown, &files, back, BOARD, true)[0].plays);
        // Zoomed out until its box is too small to be seen.
        let far = Camera {
            zoom: 0.1,
            ..CAMERA
        };
        assert!(!animations(&shown, &files, far, BOARD, true)[0].plays);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn with_motion_off_an_animated_card_asks_for_none_and_shows_its_first_frame() {
        let (file, files, folder) = pump_board("motion");
        let all = wanted(&file, &files, false);
        assert_eq!(all.len(), 5);
        for (id, wanted) in &all {
            assert!(!wanted.plays, "{id}");
            assert_eq!(asks(wanted), (0, false), "{id}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod contrast_tests {
    use super::{OUTLINE_CONTRAST, card_line, grid_inks};
    use gpui_design_system::Palette;
    use gpui_design_system::color::contrast;
    use gpui_design_system::omarchy::palette_from_toml;
    use gpui_design_system::theme::Shade;

    /// The kit's own palettes, dark and light, and a theme of the desktop in each shade.
    pub(super) fn palettes() -> [(&'static str, Palette); 4] {
        let theme = |background: &str, foreground: &str| {
            palette_from_toml(&format!(
                "background = \"{background}\"\nforeground = \"{foreground}\"\n\
                 accent = \"#5e81ac\"\nblue = \"#4ea7fc\"\n"
            ))
            .unwrap()
        };
        [
            ("dark", Palette::own(Shade::Dark)),
            ("light", Palette::own(Shade::Light)),
            ("a dark theme", theme("#2e3440", "#d8dee9")),
            ("a light theme", theme("#eff1f5", "#4c4f69")),
        ]
    }

    #[test]
    fn a_plain_cards_outline_stands_out_of_the_board_by_three_to_one() {
        for (name, p) in palettes() {
            let ratio = contrast(card_line(&p), p.bg);
            assert!(ratio >= OUTLINE_CONTRAST, "{name}: {ratio:.2}");
            assert!(ratio >= 3., "{name}: WCAG's for the parts of an interface");
        }
    }

    #[test]
    fn the_grid_stands_out_less_than_a_plain_cards_outline() {
        for (name, p) in palettes() {
            let line = card_line(&p);
            let outline = contrast(line, p.bg);
            let (fine, strong) = grid_inks(&p, line);
            let (fine, strong) = (contrast(fine, p.bg), contrast(strong, p.bg));
            assert!(strong < outline, "{name}: {strong:.2} against {outline:.2}");
            assert!(fine <= strong, "{name}: {fine:.2} against {strong:.2}");
            // Still a grid: seen, a step and a strong one.
            assert!(fine > 1.05, "{name}: {fine:.2}");
        }
    }

    #[test]
    fn the_grid_is_held_below_an_outline_that_would_not_stand_out_of_it() {
        let p = Palette::own(Shade::Dark);
        // An outline as faint as the theme's strong border was.
        let faint = p.line2;
        let (fine, strong) = grid_inks(&p, faint);
        let outline = contrast(faint, p.bg);
        assert!(contrast(strong, p.bg) < outline);
        assert!(contrast(fine, p.bg) < outline);
    }

    #[test]
    fn a_plain_cards_fill_is_a_step_above_the_board_toward_the_ink() {
        for (name, p) in palettes() {
            // The full card's fill, and the light versions' one.
            for fill in [p.card, p.card2] {
                assert!(contrast(fill, p.bg) > 1.02, "{name}: set apart");
                assert!(
                    contrast(fill, p.text) < contrast(p.bg, p.text),
                    "{name}: toward the ink"
                );
            }
        }
    }
}

/// The bars of tools over what is selected, drawn in a window of GPUI's test platform with
/// Rature's own icons.
#[cfg(test)]
mod bar_tests {
    use super::contrast_tests::palettes;
    use super::{CanvasFile, CanvasView, tool};
    use crate::config::Config;
    use crate::icons::Assets;
    use gpui_design_system::Palette;
    use gpui_design_system::color::contrast;
    use gpui_design_system::theme::set_palette;
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{
        AppContext as _, HeadlessAppContext, NoopTextSystem, Styled as _, WeakEntity, Window, px,
        size,
    };
    use std::path::PathBuf;
    use std::sync::Arc;

    const BOARD: &str = r##"{"nodes":[
        {"id":"g","type":"group","label":"G","x":0,"y":0,"width":240,"height":160},
        {"id":"a","type":"text","text":"A","x":20,"y":40,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","x":500,"y":40,"width":200,"height":100}
    ],"edges":[{"id":"e","fromNode":"a","toNode":"b"}]}"##;

    /// What WCAG asks of the parts of an interface, against what they lie on.
    const SEEN: f32 = 3.;

    /// The middle of an icon as `Window::painted_sprites` writes it, in the screen's pixels: the
    /// first four lengths of its line are its bounds. None for what is no icon.
    fn middle(line: &str) -> Option<(f32, f32)> {
        let bounds = line.strip_prefix("monochrome ")?;
        let lengths: Vec<f32> = bounds
            .split("px (scaled)")
            .take(4)
            .filter_map(|piece| piece.rsplit(' ').next()?.parse().ok())
            .collect();
        let [x, y, width, height] = lengths[..] else {
            panic!("no bounds in {line}");
        };
        Some((x + width / 2., y + height / 2.))
    }

    /// The icons painted inside the tool `name`, each as its line. The test platform's text has
    /// no glyphs to paint.
    fn icons_in(window: &Window, name: &'static str) -> Vec<String> {
        let area = window.find(name).bounds();
        let scale = window.scale_factor();
        let within = |at: f32, from: gpui_kit::Pixels, length: gpui_kit::Pixels| {
            let from = f32::from(from) * scale;
            at > from && at < from + f32::from(length) * scale
        };
        let mut sprites = window.painted_sprites();
        sprites.retain(|line| {
            middle(line).is_some_and(|(x, y)| {
                within(x, area.origin.x, area.size.width)
                    && within(y, area.origin.y, area.size.height)
            })
        });
        sprites
    }

    /// Draws the board in the colours `p` with `selected` or the edge `edge` selected, and checks
    /// that each of `tools` paints one icon, in the ink of the bar's other tools.
    fn icons_are_painted(
        theme: &str,
        p: Palette,
        selected: &[&str],
        edge: Option<&str>,
        tools: &[&'static str],
    ) {
        let mut cx =
            HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), Arc::new(Assets));
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_global(Config::default());
            cx.set_reduce_motion(true);
            set_palette(p, cx);
        });
        let file = Arc::new(CanvasFile::read(BOARD, "#000000", None).expect("a canvas"));
        let handle = cx
            .open_window(size(px(1200.), px(800.)), |_, cx| {
                let path = PathBuf::from("board.canvas");
                cx.new(|cx| CanvasView::new(file, None, path, WeakEntity::new_invalid(), cx))
            })
            .expect("a window");
        handle
            .update(&mut cx, |view, _, cx| {
                view.edits.selected = selected.iter().map(|id| (*id).to_owned()).collect();
                view.edits.edge = edge.map(str::to_owned);
                cx.notify();
            })
            .expect("the board");
        cx.update_window(handle.into(), |_, window, cx| {
            // The first frame lays the board out, the next one draws its cards and the bar.
            window.render_frame(cx);
            window.render_frame(cx);
            let ink = format!("{:?}", p.mute);
            for &name in tools {
                let icons = icons_in(window, name);
                assert_eq!(icons.len(), 1, "{theme}, {name}: {icons:?}");
                assert!(icons[0].ends_with(&ink), "{theme}, {name}: {icons:?}");
            }
        })
        .expect("the window");
    }

    #[test]
    fn the_selection_s_duplicate_and_delete_icons_are_painted_in_the_tools_ink() {
        for (theme, p) in palettes() {
            // A card, a group, both.
            for selected in [&["b"][..], &["g"], &["g", "b"]] {
                let tools = ["selection-duplicate", "selection-delete"];
                icons_are_painted(theme, p, selected, None, &tools);
            }
        }
    }

    #[test]
    fn an_edge_s_delete_icon_is_painted_in_the_tools_ink() {
        for (theme, p) in palettes() {
            icons_are_painted(theme, p, &[], Some("e"), &["edge-delete"]);
        }
    }

    #[test]
    fn a_tool_s_ink_stands_out_of_the_bar() {
        for (theme, p) in palettes() {
            // Chosen, a tool has a fill of its own.
            for (chosen, fill) in [(false, p.card), (true, p.sel)] {
                let ink = tool("tool", chosen, &p).text_style().color;
                let ratio = contrast(ink.expect("an ink"), fill);
                assert!(ratio >= SEEN, "{theme}, chosen {chosen}: {ratio:.2}");
            }
        }
    }
}

/// What the board paints over what, read from the frame a window of GPUI's test platform painted.
#[cfg(test)]
mod order_tests {
    use super::tests::png;
    use super::{Area, CanvasFile, CanvasView, Detail, Tint, tint};
    use crate::config::Config;
    use crate::icons::Assets;
    use gpui_design_system::Palette;
    use gpui_design_system::theme::{Shade, set_palette};
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{
        AppContext as _, Background, HeadlessAppContext, NoopTextSystem, WeakEntity, px, size,
    };
    use std::fs;
    use std::sync::Arc;

    /// A group with a background image; inside it two cards, the edge between them with its
    /// label, and a red stroke of the pen from the first card onto the image.
    const BOARD: &str = r##"{"nodes":[
        {"id":"g","type":"group","background":"sky.png","x":0,"y":0,"width":800,"height":300},
        {"id":"a","type":"text","text":"A","x":40,"y":80,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","x":520,"y":80,"width":200,"height":100}
    ],"edges":[{"id":"e","fromNode":"a","toNode":"b","label":"over"}],
    "rature":{"strokes":[
        {"id":"s","x":100,"y":160,"size":4,"color":"1","points":[[0,0],[100,40],[200,80]]}
    ]}}"##;

    /// How wide a window frames the board at each detail, and further out still.
    const DETAILS: [(Detail, f32); 3] = [
        (Detail::Full, 1200.),
        (Detail::Light, 456.),
        (Detail::Light, 216.),
    ];

    /// The orders a frame painted things in: of two that meet, the greater is over the other.
    struct Painted {
        detail: Detail,
        /// The group's fill, and its image: at the full detail only.
        group: u32,
        images: Vec<u32>,
        edge: Vec<u32>,
        label: Vec<u32>,
        cards: Vec<u32>,
        stroke: Vec<u32>,
    }

    impl Painted {
        /// Checks that `what`, painted as `orders`, is over the group's fill and its image.
        fn is_over_the_background(&self, what: &str, orders: &[u32]) {
            let detail = self.detail;
            assert!(!orders.is_empty(), "{detail:?}: no {what}");
            for under in self.images.iter().chain([&self.group]) {
                assert!(
                    orders.iter().all(|order| order > under),
                    "{detail:?}: {what} at {orders:?}, the background at {under}"
                );
            }
        }
    }

    /// The board drawn, embedded in a page or not, in a window for each detail.
    fn painted(name: &str, embedded: bool) -> Vec<Painted> {
        let folder = format!("rature-order-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("sky.png"), png(8, 3)).unwrap();
        let file = CanvasFile::read(BOARD, "#000000", Some(&folder)).expect("a canvas");
        let file = Arc::new(file);
        let p = Palette::own(Shade::Dark);
        let mut out = Vec::new();
        for (detail, width) in DETAILS {
            let mut cx =
                HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), Arc::new(Assets));
            // The image's folder is watched on a thread of the system's.
            cx.allow_parking();
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_global(Config::default());
                cx.set_reduce_motion(true);
                set_palette(p, cx);
            });
            let (file, path) = (file.clone(), folder.join("board.canvas"));
            let handle = cx
                .open_window(size(px(width), px(800.)), |_, cx| {
                    let reader = WeakEntity::new_invalid();
                    cx.new(|cx| match embedded {
                        true => CanvasView::embedded(file, path, reader, cx),
                        false => CanvasView::new(file, None, path, reader, cx),
                    })
                })
                .expect("a window");
            cx.run_until_parked();
            // Laid out, then drawn, its image decoded meanwhile, then drawn with it.
            for _ in 0..3 {
                cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
                    .expect("the window");
                cx.run_until_parked();
            }
            let frame = handle.update(&mut cx, |view, window, _| {
                let camera = view.camera().expect("no camera");
                assert_eq!(Detail::at(camera.zoom), detail);
                let (scale, scene) = (window.scale_factor(), window.painted_scene());
                // The quads painted at a place of the window, to the pixel.
                let quads = |place: Area| -> Vec<u32> {
                    let near = |at: f32, wanted: f32| (at - wanted * scale).abs() < 2.;
                    let there = scene.quads.iter().filter(|quad| {
                        let (origin, size) = (quad.bounds.origin, quad.bounds.size);
                        near(origin.x.0, place.x)
                            && near(origin.y.0, place.y)
                            && near(size.width.0, place.width)
                            && near(size.height.0, place.height)
                    });
                    there.map(|quad| quad.order).collect()
                };
                let card = |id: &str| {
                    let card = view.file.cards.iter().find(|card| card.id == id);
                    quads(camera.on_screen(card.expect("no such card").area))
                };
                let paths = |color: Background| -> Vec<u32> {
                    let drawn = scene.paths.iter().filter(|path| path.color == color);
                    drawn.map(|path| path.order).collect()
                };
                let label = view.label_bounds("e").map(|at| Area {
                    x: at.origin.x.into(),
                    y: at.origin.y.into(),
                    width: at.size.width.into(),
                    height: at.size.height.into(),
                });
                let images = scene.polychrome_sprites.iter();
                Painted {
                    detail,
                    // Its fill is painted first, its border last.
                    group: card("g").into_iter().min().expect("no group"),
                    images: images.map(|image| image.order).collect(),
                    edge: paths(p.mute.into()),
                    label: label.map(quads).unwrap_or_default(),
                    cards: [card("a"), card("b")].concat(),
                    stroke: paths(tint(&p, Tint::Preset(1)).into()),
                }
            });
            let frame = frame.expect("the board");
            // Further out, the group is its tint alone.
            let drawn = usize::from(detail == Detail::Full);
            assert_eq!(frame.images.len(), drawn, "{detail:?}: its image");
            out.push(frame);
        }
        fs::remove_dir_all(folder).unwrap();
        out
    }

    fn edges_are_over_the_background(frames: &[Painted]) {
        for frame in frames {
            frame.is_over_the_background("the edge", &frame.edge);
            frame.is_over_the_background("its label", &frame.label);
        }
    }

    #[test]
    fn an_edge_and_its_label_are_drawn_over_a_groups_background() {
        edges_are_over_the_background(&painted("edge", false));
    }

    #[test]
    fn an_embedded_canvas_draws_an_edge_and_its_label_over_a_groups_background() {
        edges_are_over_the_background(&painted("embedded", true));
    }

    #[test]
    fn the_cards_and_strokes_in_a_group_are_drawn_over_its_background() {
        for embedded in [false, true] {
            for frame in painted(&format!("cards-{embedded}"), embedded) {
                frame.is_over_the_background("a card", &frame.cards);
                frame.is_over_the_background("the stroke", &frame.stroke);
            }
        }
    }
}

/// What a card shows while the camera moves, against what it shows at rest there: read from the
/// frames a window of GPUI's test platform painted, its text read back from its glyphs.
#[cfg(test)]
pub(crate) mod zoom_tests {
    use super::{
        Area, BODY_PAD, Camera, CanvasFile, CanvasView, Detail, NOTCH, SETTLE, STEP, edge_width,
    };
    use crate::config::{Config, Grid};
    use crate::icons::Assets;
    use crate::live::LiveBlock;
    use crate::math::MADE;
    use crate::zoom_picture::{LAID_OUT, PAINTED};
    use crate::zoom_text::probe::{ASKED, Asked};
    use gpui_design_system::Palette;
    use gpui_design_system::theme::{Shade, set_palette};
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{
        AppContext as _, Bounds, Context, DevicePixels, EntityInputHandler as _, Font, FontId,
        FontMetrics, FontRun, FontStyle, GlyphId, HeadlessAppContext, InputEvent, LineLayout,
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NoopTextSystem,
        PinchEvent, Pixels, PlatformTextSystem, RenderGlyphParams, Result, ScaledPixels, Scene,
        ScrollDelta, ScrollWheelEvent, ShapedGlyph, ShapedRun, Size, TextRenderingMode, TouchPhase,
        WeakEntity, Window, WindowHandle, point, px, size,
    };
    use std::borrow::Cow;
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;

    /// A coloured card with a bold title, a paragraph with inline code and a list; a plain one.
    const BOARD: &str = r##"{"nodes":[
        {"id":"a","type":"text","color":"1","x":0,"y":0,"width":300,"height":260,
         "text":"**Harbour plan**\n\nThe north quay is closed, see `quay north`.\n\n- Buoys\n- Lamps"},
        {"id":"b","type":"text","x":400,"y":0,"width":300,"height":260,
         "text":"# Tides\n\nHigh at noon."}
    ],"edges":[]}"##;
    /// All that the card `a` says: its title, its text, its code, the rest.
    const SAID: [&str; 4] = [
        "Harbour plan",
        "The north quay is closed, see",
        "quay north",
        ". Buoys Lamps",
    ];
    /// Where the pointer is as it zooms: over the card `a`.
    const POINTER: (f32, f32) = (100., 200.);

    /// The faces [`Letters`] tells apart: bold, slanted, code's, and those together.
    pub(crate) const BOLD: usize = 1;
    const SLANTED: usize = 2;
    const CODE: usize = 4;
    /// The letters it tells apart: ASCII's from the space, and one for any other.
    const KNOWN: usize = 96;
    /// The sides its glyphs have, in device pixels, at most.
    const SIDE: usize = 28;

    /// A text system whose glyphs are boxes, each of a size that says its letter and its face:
    /// what a frame painted is read back from its sprites ([`letter`]). The test platform's own
    /// has no glyph to paint.
    pub(crate) struct Letters;

    fn boxed(face: usize, glyph: u32) -> Size<DevicePixels> {
        let code = face * KNOWN + (glyph as usize).wrapping_sub(32).min(KNOWN - 1);
        size(
            DevicePixels((code % SIDE) as i32 + 1),
            DevicePixels((code / SIDE) as i32 + 1),
        )
    }

    /// The letter, and its face, of a glyph of [`Letters`] painted `size` large.
    pub(crate) fn letter(size: Size<ScaledPixels>) -> (char, usize) {
        let code = (size.height.0 as usize - 1) * SIDE + size.width.0 as usize - 1;
        let letter = match code % KNOWN {
            c if c == KNOWN - 1 => char::REPLACEMENT_CHARACTER,
            c => char::from(c as u8 + 32),
        };
        (letter, code / KNOWN)
    }

    impl PlatformTextSystem for Letters {
        fn add_fonts(&self, _: Vec<Cow<'static, [u8]>>) -> Result<()> {
            Ok(())
        }

        fn all_font_names(&self) -> Vec<String> {
            Vec::new()
        }

        fn font_id(&self, font: &Font) -> Result<FontId> {
            let bold = usize::from(font.weight.0 >= 600.) * BOLD;
            let slanted = usize::from(font.style != FontStyle::Normal) * SLANTED;
            let code = usize::from(font.family.contains("Mono")) * CODE;
            Ok(FontId(bold + slanted + code))
        }

        fn font_metrics(&self, font: FontId) -> FontMetrics {
            NoopTextSystem.font_metrics(font)
        }

        fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
            NoopTextSystem.typographic_bounds(font, glyph)
        }

        fn advance(&self, _: FontId, _: GlyphId) -> Result<Size<f32>> {
            Ok(size(500., 0.))
        }

        fn glyph_for_char(&self, _: FontId, c: char) -> Option<GlyphId> {
            Some(GlyphId(c.into()))
        }

        fn glyph_raster_bounds(&self, glyph: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
            let size = boxed(glyph.font_id.0, glyph.glyph_id.0);
            let origin = point(DevicePixels(0), DevicePixels(-size.height.0));
            Ok(Bounds { origin, size })
        }

        fn rasterize_glyph(
            &self,
            _: &RenderGlyphParams,
            bounds: Bounds<DevicePixels>,
        ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
            let area = bounds.size.width.0 * bounds.size.height.0;
            Ok((bounds.size, vec![u8::MAX; area as usize]))
        }

        fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
            let mut layout = NoopTextSystem.layout_line(text, font_size, &[]);
            let mut letters = text.char_indices().peekable();
            let (mut end, mut x) = (0, px(0.));
            layout.runs.clear();
            for run in runs {
                end += run.len;
                let mut glyphs = Vec::new();
                while let Some((index, c)) = letters.next_if(|(index, _)| *index < end) {
                    glyphs.push(ShapedGlyph {
                        id: GlyphId(c.into()),
                        position: point(x, px(0.)),
                        index,
                        is_emoji: false,
                    });
                    x += font_size * 0.5;
                }
                if !glyphs.is_empty() {
                    let font_id = run.font_id;
                    layout.runs.push(ShapedRun { font_id, glyphs });
                }
            }
            layout.width = x;
            layout
        }

        fn recommended_rendering_mode(&self, _: FontId, _: Pixels) -> TextRenderingMode {
            TextRenderingMode::Grayscale
        }
    }

    struct Board {
        cx: HeadlessAppContext,
        handle: WindowHandle<CanvasView>,
    }

    /// A frame as it was painted.
    struct Frame {
        camera: Camera,
        detail: Detail,
        /// A zoom gesture was under way.
        gesturing: bool,
        /// Every box, letter and line of it: its place, its colours, its glyph.
        painted: Vec<String>,
        /// The letters the card `a` shows, in the order they are read, each with its face; and
        /// what is painted inside it.
        letters: Vec<(char, usize)>,
        card: Vec<String>,
        /// How many images it shows.
        images: usize,
    }

    impl Board {
        fn new(text: &str, folder: Option<&Path>, embedded: bool, window: (f32, f32)) -> Self {
            Self::with(Arc::new(Letters), text, folder, embedded, window)
        }

        /// Its text drawn by `fonts`.
        fn with(
            fonts: Arc<dyn PlatformTextSystem>,
            text: &str,
            folder: Option<&Path>,
            embedded: bool,
            window: (f32, f32),
        ) -> Self {
            let mut cx = HeadlessAppContext::with_asset_source(fonts, Arc::new(Assets));
            // A folder of images is watched on a thread of the system's.
            cx.allow_parking();
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_global(Config::default());
                cx.set_reduce_motion(true);
                set_palette(Palette::own(Shade::Dark), cx);
            });
            let file = Arc::new(CanvasFile::read(text, "#000000", folder).expect("a canvas"));
            let path = folder.unwrap_or(Path::new("")).join("board.canvas");
            let handle = cx
                .open_window(size(px(window.0), px(window.1)), |_, cx| {
                    let reader = WeakEntity::new_invalid();
                    cx.new(|cx| match embedded {
                        true => CanvasView::embedded(file, path, reader, cx),
                        false => CanvasView::new(file, None, path, reader, cx),
                    })
                })
                .expect("a window");
            let mut board = Self { cx, handle };
            // Laid out, then drawn, its images read and drawn meanwhile, then drawn with them.
            for _ in 0..4 {
                board.cx.run_until_parked();
                board.frame();
            }
            board
        }

        fn send(&mut self, event: impl InputEvent) {
            let event = event.to_platform_input();
            self.cx
                .update_window(self.handle.into(), |_, window, cx| {
                    window.dispatch_event(event, cx);
                })
                .expect("the window");
        }

        /// Turns the wheel by `notches` with Ctrl held: up, it zooms in.
        fn zoom(&mut self, notches: f32) {
            self.send(ScrollWheelEvent {
                position: point(px(POINTER.0), px(POINTER.1)),
                delta: ScrollDelta::Lines(point(0., notches * NOTCH)),
                modifiers: Modifiers {
                    control: true,
                    ..Modifiers::default()
                },
                touch_phase: TouchPhase::Moved,
            });
        }

        fn look(&mut self, camera: Camera) {
            self.handle
                .update(&mut self.cx, |view, _, cx| {
                    view.camera = Some(camera);
                    cx.notify();
                })
                .expect("the board");
        }

        /// Lets the gesture under way come to rest.
        fn rest(&mut self) {
            self.cx.advance_clock(SETTLE);
            self.cx.run_until_parked();
        }

        fn frame(&mut self) -> Frame {
            self.cx
                .update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
                .expect("the window");
            self.left()
        }

        /// The one the window last drew by itself.
        fn left(&mut self) -> Frame {
            let frame = self.handle.update(&mut self.cx, |view, window, _| {
                let camera = view.camera().unwrap_or(Camera::origin(1., 1.));
                let (scale, scenes) = (window.scale_factor(), scenes(window.painted_scene()));
                let at = camera.on_screen(view.file.cards[0].area);
                let inside = |bounds: &Bounds<ScaledPixels>| within(bounds, at, scale);
                let mut painted = Vec::new();
                let mut card = Vec::new();
                let mut letters = Vec::new();
                for quad in scenes.iter().flat_map(|scene| &scene.quads) {
                    painted.push(format!("{quad:?}"));
                    if inside(&quad.bounds) {
                        card.push(format!(
                            "{:?} {:?} {:?} {:?} {:?}",
                            quad.bounds,
                            quad.background,
                            quad.border_color,
                            quad.border_widths,
                            quad.corner_radii
                        ));
                    }
                }
                let mono = scenes.iter().flat_map(|scene| &scene.monochrome_sprites);
                let mono = mono.map(|s| (s.bounds, s.color, format!("{s:?}")));
                let subpixel = scenes.iter().flat_map(|scene| &scene.subpixel_sprites);
                let subpixel = subpixel.map(|s| (s.bounds, s.color, format!("{s:?}")));
                for (bounds, color, sprite) in mono.chain(subpixel) {
                    painted.push(sprite);
                    if inside(&Bounds::new(bounds.origin, Default::default())) {
                        let foot = bounds.origin.y.0 + bounds.size.height.0;
                        // The button over a block of code is there without being seen.
                        if color.a > 0. {
                            let (x, foot) = (bounds.origin.x.0 as i32, foot as i32);
                            letters.push((foot, x, letter(bounds.size)));
                        }
                        card.push(format!("{bounds:?} {color:?}"));
                    }
                }
                let lines = scenes.iter().flat_map(|scene| &scene.underlines);
                painted.extend(lines.map(|line| format!("{line:?}")));
                // What a card clips is itself painted as an image, of no size of its own.
                let images = scenes.iter().flat_map(|scene| &scene.polychrome_sprites);
                let images = images.filter(|image| image.tile.bounds.size.width.0 > 0);
                letters.sort();
                // Painted in another order among those that do not meet, it is the same picture.
                card.sort();
                Frame {
                    camera,
                    detail: view.detail.unwrap_or(Detail::Light),
                    gesturing: view.gesturing,
                    painted,
                    letters: letters.into_iter().map(|(_, _, letter)| letter).collect(),
                    card,
                    images: images.count(),
                }
            });
            frame.expect("the board")
        }
    }

    /// `scene` and those in it: gpui-fast paints what a box with round corners clips, a card's
    /// text, as a scene of its own.
    pub(crate) fn scenes(scene: &Scene) -> Vec<&Scene> {
        let inside = scene.layers.frames.iter();
        let inside = inside.filter_map(|frame| frame.content.scene());
        [scene].into_iter().chain(inside.flat_map(scenes)).collect()
    }

    /// Whether `bounds`, in device pixels, is inside `area` of the window, to the pixel.
    fn within(bounds: &Bounds<ScaledPixels>, area: Area, scale: f32) -> bool {
        let (origin, size) = (bounds.origin, bounds.size);
        origin.x.0 >= area.x * scale - 1.
            && origin.y.0 >= area.y * scale - 1.
            && origin.x.0 + size.width.0 <= (area.x + area.width) * scale + 1.
            && origin.y.0 + size.height.0 <= (area.y + area.height) * scale + 1.
    }

    /// Checks that the card `a` shows all its text, its title bold and its code in code's font.
    fn says_it_all(frame: &Frame) {
        let zoom = frame.camera.zoom;
        // A list's bullet is no letter.
        let letters = frame.letters.iter().filter(|(c, _)| c.is_ascii_graphic());
        let (read, faces): (String, Vec<usize>) = letters.copied().unzip();
        let squeezed = |text: &str| text.split_whitespace().collect::<String>();
        assert_eq!(read, squeezed(&SAID.concat()), "at {zoom}");
        let drawn_in = |face: usize| -> String {
            let pairs = read.chars().zip(&faces);
            pairs.filter(|(_, f)| **f == face).map(|(c, _)| c).collect()
        };
        assert_eq!(drawn_in(BOLD), squeezed(SAID[0]), "bold at {zoom}");
        assert_eq!(drawn_in(CODE), squeezed(SAID[2]), "code at {zoom}");
    }

    /// Checks that `moving` shows what `resting` does, the whole of the card `a` included.
    fn is_the_same_picture(moving: &Frame, resting: &Frame) {
        let zoom = moving.camera.zoom;
        assert_eq!(moving.camera, resting.camera);
        assert!(!resting.gesturing);
        assert_eq!(resting.detail, Detail::Full, "at rest at {zoom}");
        assert_eq!(moving.detail, resting.detail, "at {zoom}");
        says_it_all(moving);
        says_it_all(resting);
        let mut pairs = moving.painted.iter().zip(&resting.painted);
        let apart = pairs.find(|(moving, resting)| moving != resting);
        assert_eq!(apart, None, "at {zoom}");
        assert_eq!(moving.painted.len(), resting.painted.len(), "at {zoom}");
    }

    /// The board a notch of the wheel below `zoom`, then turned to it: the gesture goes on.
    fn zooming_to(zoom: f32) -> Board {
        let mut board = Board::new(BOARD, None, false, (1200., 800.));
        board.look(Camera {
            x: -40.,
            y: -40.,
            zoom: zoom / STEP,
        });
        board.frame();
        board.zoom(1.);
        board
    }

    fn a_zoom_shows_what_rest_does(zoom: f32) {
        let mut board = zooming_to(zoom);
        let moving = board.frame();
        assert!(moving.gesturing);
        assert!((moving.camera.zoom - zoom).abs() < 1e-3);
        board.rest();
        is_the_same_picture(&moving, &board.frame());
    }

    #[test]
    fn a_card_shows_all_its_text_while_zooming_at_its_own_size() {
        a_zoom_shows_what_rest_does(1.);
    }

    #[test]
    fn a_card_shows_all_its_text_while_zooming_further_out() {
        a_zoom_shows_what_rest_does(0.6);
    }

    #[test]
    fn a_card_shows_all_its_text_while_panning_out_of_a_zoom() {
        // By the wheel, or a touchpad, before the zoom rests.
        let mut board = zooming_to(0.6);
        let before = board.frame().camera;
        board.send(ScrollWheelEvent {
            position: point(px(POINTER.0), px(POINTER.1)),
            delta: ScrollDelta::Pixels(point(px(24.), px(12.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        });
        let moving = board.frame();
        assert!(moving.gesturing);
        assert_ne!(moving.camera, before);
        board.rest();
        is_the_same_picture(&moving, &board.frame());

        // By a drag on empty space.
        let mut board = zooming_to(0.6);
        let before = board.frame().camera;
        let (from, to) = (point(px(700.), px(500.)), point(px(720.), px(510.)));
        board.send(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        });
        board.send(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        });
        let moving = board.frame();
        assert!(moving.gesturing);
        assert_ne!(moving.camera, before);
        board.send(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            modifiers: Modifiers::default(),
            click_count: 1,
        });
        board.rest();
        is_the_same_picture(&moving, &board.frame());
    }

    #[test]
    fn the_detail_at_a_zoom_is_the_same_zoomed_in_or_out() {
        let mut board = Board::new(BOARD, None, false, (1200., 800.));
        board.look(Camera {
            x: -40.,
            y: -40.,
            zoom: 1.,
        });
        board.frame();
        // One gesture, from the images to their boxes and back.
        let steps = 18;
        let mut turned = |notches: f32| -> Vec<Detail> {
            let mut details = Vec::new();
            for _ in 0..steps {
                board.zoom(notches);
                let frame = board.frame();
                assert!(frame.gesturing);
                assert_eq!(frame.detail, Detail::at(frame.camera.zoom));
                details.push(frame.detail);
            }
            details
        };
        let (out, back) = (turned(-1.), turned(1.));
        // The way back meets the zooms of the way out, but the furthest, where it starts.
        let met: Vec<Detail> = out[..steps - 1].iter().rev().copied().collect();
        assert_eq!(back[..steps - 1], met);
        // Each level is crossed once each way.
        let crossed = |mut details: Vec<Detail>| {
            details.dedup();
            details
        };
        assert_eq!(crossed(out), [Detail::Full, Detail::Light]);
        assert_eq!(crossed(back), [Detail::Light, Detail::Full]);
    }

    #[test]
    fn an_embedded_canvas_shows_a_card_as_the_board_does_while_zooming() {
        let window = (760., 420.);
        let embedded = Board::new(BOARD, None, true, window).frame();
        assert_eq!(embedded.detail, Detail::Full);
        let mut board = Board::new(BOARD, None, false, window);
        // A zoom goes on, and passes where the page shows the canvas.
        board.zoom(-1.);
        board.look(embedded.camera);
        let moving = board.frame();
        assert!(moving.gesturing);
        assert_eq!(moving.detail, embedded.detail);
        says_it_all(&moving);
        assert_eq!(moving.card, embedded.card);
    }

    /// A sum of `terms` terms, an inline formula.
    pub(crate) fn sum(terms: usize) -> String {
        let terms: Vec<_> = (0..terms).map(|i| format!("a_{{{i}}}")).collect();
        format!("${}$", terms.join("+"))
    }

    #[test]
    fn a_formula_wider_than_its_card_is_drawn_within_it_at_every_zoom() {
        let text = format!(
            r#"{{"nodes":[{{"id":"a","type":"text","text":"{}","x":0,"y":0,"width":300,"height":160}}],"edges":[]}}"#,
            sum(20)
        );
        let mut board = Board::new(&text, None, false, (1200., 800.));
        for zoom in [0.7, 1., 1.6] {
            board.look(Camera {
                x: -40.,
                y: -40.,
                zoom,
            });
            for _ in 0..3 {
                board.frame();
                board.cx.run_until_parked();
            }
            let frame = board.frame();
            assert_eq!((frame.detail, frame.images), (Detail::Full, 1), "at {zoom}");
            let text = Area {
                x: BODY_PAD,
                y: 0.,
                width: 300. - 2. * BODY_PAD,
                height: 160.,
            };
            // A card's text starts inside its border.
            let mut room = frame.camera.on_screen(text);
            room.x += edge_width(zoom, false);
            let painted = board.handle.update(&mut board.cx, |_, window, _| {
                let (scale, scenes) = (window.scale_factor(), scenes(window.painted_scene()));
                let images = scenes.iter().flat_map(|scene| &scene.polychrome_sprites);
                let mut images = images.filter(|image| image.tile.bounds.size.width.0 > 0);
                let bounds = images.next().expect("the formula").bounds;
                (bounds, within(&bounds, room, scale))
            });
            let (bounds, inside) = painted.expect("the board");
            assert!(inside, "at {zoom}: {bounds:?} out of {room:?}");
        }
    }

    #[test]
    fn an_svg_stays_drawn_while_zooming_and_is_drawn_sharp_at_rest() {
        let folder = std::env::temp_dir().join(format!("rature-zoom-svg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#;
        fs::write(folder.join("buoy.svg"), svg).unwrap();
        let text = r##"{"nodes":[
            {"id":"s","type":"file","file":"buoy.svg","x":0,"y":0,"width":300,"height":160}
        ],"edges":[]}"##;
        let mut board = Board::new(text, Some(&folder), false, (1200., 800.));
        let width = |board: &mut Board| {
            let sharp = |view: &mut CanvasView| {
                let mut drawn = view.files.sharp.values();
                drawn.next().and_then(|s| s.drawn.as_ref()).map(|d| d.0)
            };
            board
                .handle
                .update(&mut board.cx, |view, _, _| sharp(view))
                .expect("the board")
                .expect("not drawn")
        };
        let before = width(&mut board);
        for _ in 0..3 {
            board.zoom(1.);
            board.frame();
            // Were a drawing asked for, it would be put in place here.
            board.cx.run_until_parked();
            let moving = board.frame();
            assert!(moving.gesturing);
            assert_eq!(moving.images, 1);
            assert_eq!(width(&mut board), before);
        }
        board.rest();
        board.frame();
        board.cx.run_until_parked();
        assert_eq!(board.frame().images, 1);
        assert!(width(&mut board) > before);
        fs::remove_dir_all(folder).unwrap();
    }

    /// The kinds of text of a canvas, each written in a letter of its own.
    const KINDS: [(char, &str); 11] = [
        ('a', "a card's text"),
        ('q', "a heading"),
        ('c', "code in a text"),
        ('b', "bold text"),
        ('f', "a file card's name"),
        ('e', "a file card's Markdown"),
        ('g', "a link card"),
        ('i', "a group's title"),
        ('j', "an edge's label"),
        ('k', "an image's caption"),
        // Not a 'w': from afar, an icon four device pixels a side reads as one.
        ('v', "a text laid out word by word"),
    ];
    /// How far a letter may be from its place on its card, in device pixels, two to a pixel: it is
    /// painted on a whole one, and a text's box is as many whole pixels wide.
    const APART: f32 = 2.5;

    /// `count` characters of words of the letter `c`.
    pub(crate) fn words(c: char, count: usize) -> String {
        let letter = |i| if i % 5 == 4 { ' ' } else { c };
        (0..count).map(letter).collect()
    }

    /// A folder of its own holding a canvas with every kind of text, and the files it shows.
    struct Kinds {
        folder: std::path::PathBuf,
        text: String,
    }

    impl Drop for Kinds {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    impl Kinds {
        fn new(name: &str) -> Self {
            let folder = format!("rature-zoom-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            let file = format!("{}.md", "f".repeat(40));
            fs::write(folder.join(&file), words('e', 49)).unwrap();
            let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="56" height="12"><rect width="56" height="12"/></svg>"#;
            fs::write(folder.join("buoy.svg"), svg).unwrap();
            let text = format!(
                r###"{{"nodes":[
                {{"id":"a","type":"text","text":"{a}","x":0,"y":0,"width":560,"height":100}},
                {{"id":"q","type":"text","text":"## {q}\n\n`{c}` **{b}**","x":700,"y":0,"width":560,"height":160}},
                {{"id":"f","type":"file","file":"{file}","x":0,"y":160,"width":560,"height":140}},
                {{"id":"g","type":"link","url":"https://{g}.gg/","x":700,"y":220,"width":560,"height":100}},
                {{"id":"i","type":"group","label":"{i}","x":0,"y":380,"width":560,"height":100}},
                {{"id":"m","type":"text","text":"o","x":0,"y":520,"width":300,"height":60}},
                {{"id":"n","type":"text","text":"o","x":760,"y":520,"width":300,"height":60}},
                {{"id":"k","type":"file","file":"buoy.svg","rature-caption":"{k}","x":0,"y":640,"width":560,"height":120}},
                {{"id":"w","type":"text","text":"o<sub>o</sub> {v}","x":700,"y":640,"width":560,"height":120}}
                ],"edges":[{{"id":"j","fromNode":"m","toNode":"n","label":"{j}"}}]}}"###,
                a = words('a', 59),
                q = words('q', 29),
                c = words('c', 24),
                b = words('b', 24),
                g = "g".repeat(40),
                i = words('i', 49),
                j = words('j', 29),
                k = words('k', 59),
                v = words('v', 49),
            );
            fs::write(folder.join("board.canvas"), &text).unwrap();
            Self { folder, text }
        }

        fn open(&self, embedded: bool, window: (f32, f32)) -> Board {
            Board::new(&self.text, Some(&self.folder), embedded, window)
        }
    }

    /// Where each letter is painted, by letter, in the order they are read.
    struct Written {
        camera: Camera,
        detail: Detail,
        scale: f32,
        /// Its left and its line's foot, in device pixels.
        letters: std::collections::BTreeMap<char, Vec<(f32, f32)>>,
    }

    impl Written {
        /// The letters `c`, in the canvas's pixels.
        fn on_canvas(&self, c: char) -> Vec<(f32, f32)> {
            let at = |&(x, y): &(f32, f32)| self.camera.to_canvas(x / self.scale, y / self.scale);
            self.letters.get(&c).into_iter().flatten().map(at).collect()
        }

        /// How far the letters `c` are at most from where `first` has them on the canvas, in
        /// device pixels; endless when they are not as many, or none.
        fn apart(&self, first: &Self, c: char) -> f32 {
            let (here, there) = (self.on_canvas(c), first.on_canvas(c));
            if here.is_empty() || here.len() != there.len() {
                return f32::INFINITY;
            }
            let pairs = here.iter().zip(&there);
            let far = pairs.map(|(a, b)| (a.0 - b.0).abs().max((a.1 - b.1).abs()));
            far.fold(0., f32::max) * self.camera.zoom * self.scale
        }

        /// The letters `c` from the first of them, in pixels of the screen.
        fn spread(&self, c: char) -> Vec<(f32, f32)> {
            let letters = &self.letters[&c];
            let (x, y) = letters[0];
            let from = |at: &(f32, f32)| ((at.0 - x) / self.scale, (at.1 - y) / self.scale);
            letters.iter().map(from).collect()
        }

        /// How many letters `c` each line holds.
        fn lines(&self, c: char) -> Vec<usize> {
            let letters = &self.letters[&c];
            letters
                .chunk_by(|a, b| a.1 == b.1)
                .map(<[_]>::len)
                .collect()
        }
    }

    impl Board {
        fn written(&mut self) -> Written {
            self.cx
                .update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
                .expect("the window");
            self.left_on_screen()
        }

        /// The frame the window last drew by itself, which stays until something redraws it.
        fn left_on_screen(&mut self) -> Written {
            let written = self.handle.update(&mut self.cx, |view, window, _| {
                let mut letters = std::collections::BTreeMap::<char, Vec<(f32, f32)>>::new();
                let typing = view.edits.typing.is_some();
                for scene in scenes(window.painted_scene()) {
                    let mono = scene.monochrome_sprites.iter().map(|s| s.bounds);
                    let subpixel = scene.subpixel_sprites.iter().map(|s| s.bounds);
                    for bounds in mono.chain(subpixel) {
                        let foot = bounds.origin.y.0 + bounds.size.height.0;
                        let (c, face) = letter(bounds.size);
                        // An icon is a sprite too, whose size reads as a letter of a face that
                        // none of the kinds is written in.
                        if face > BOLD && (c, face) != ('c', CODE) {
                            continue;
                        }
                        letters
                            .entry(c)
                            .or_default()
                            .push((bounds.origin.x.0, foot));
                    }
                }
                for places in letters.values_mut() {
                    places.sort_by(|a, b| (a.1, a.0).partial_cmp(&(b.1, b.0)).unwrap());
                    // A group's title being typed is painted over the title, which its ground hides:
                    // the same letters, a device pixel away at most, each rounded to one on its own.
                    // Nothing typed, two letters as close are two: from afar, all are.
                    if !typing {
                        continue;
                    }
                    let mut met = Vec::<(f32, f32)>::new();
                    places.retain(|&(x, y)| {
                        let near =
                            |at: &(f32, f32)| (at.0 - x).abs() <= 1. && (at.1 - y).abs() <= 1.;
                        let new = !met.iter().any(near);
                        if new {
                            met.push((x, y));
                        }
                        new
                    });
                }
                Written {
                    camera: view.camera().expect("no camera"),
                    detail: view.detail.expect("no frame"),
                    scale: window.scale_factor(),
                    letters,
                }
            });
            written.expect("the board")
        }

        /// Seen at `zoom`, the canvas's corner 40 from the window's.
        fn seen_at(&mut self, zoom: f32) -> Written {
            self.look(Camera {
                x: -40. / zoom,
                y: -40. / zoom,
                zoom,
            });
            self.written()
        }
    }

    /// `from`, then steps of half a percent up to 6 % more: a slow gesture on a touchpad.
    fn slowly(from: f32) -> impl Iterator<Item = f32> {
        (0..=12).map(move |i| from * (1. + i as f32 * 0.005))
    }

    /// Checks that each of the `kinds` keeps its letters at their places on the canvas in `seen`,
    /// one frame per zoom.
    fn stays_on_its_card(seen: &[Written], kinds: &[char], detail: Detail) {
        let mut jumps = Vec::new();
        for (c, name) in KINDS.iter().filter(|(c, _)| kinds.contains(c)) {
            let far = seen.iter().map(|w| (w.apart(&seen[0], *c), w.camera.zoom));
            let (far, zoom) = far.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            if far > APART {
                jumps.push(format!("{name}: {far:.1} device pixels away at {zoom:.4}"));
            }
        }
        assert!(seen.iter().all(|w| w.detail == detail));
        assert!(jumps.is_empty(), "{jumps:#?}");
    }

    #[test]
    fn every_text_follows_its_card_through_a_slow_zoom() {
        let kinds = Kinds::new("full");
        let mut board = kinds.open(false, (1600., 1000.));
        let all = KINDS.map(|(c, _)| c);
        for from in [0.6, 1.] {
            let seen: Vec<_> = slowly(from).map(|zoom| board.seen_at(zoom)).collect();
            stays_on_its_card(&seen, &all, Detail::Full);
        }
    }

    /// How many letters of each of `kinds` are painted.
    fn counted(written: &Written, kinds: &[char]) -> Vec<(char, usize)> {
        let count = |c: &char| (*c, written.letters.get(c).map_or(0, Vec::len));
        kinds.iter().map(count).collect()
    }

    /// Checks that each of `kinds` is drawn at the least zoom with all the letters it has at zoom
    /// 1, whatever their size.
    fn is_drawn_as_words_from_afar(name: &str, kinds: &[char]) {
        let canvas = Kinds::new(name);
        let mut board = canvas.open(false, (1600., 1000.));
        let close = counted(&board.seen_at(1.), kinds);
        assert!(close.iter().all(|(_, count)| *count > 10), "{close:?}");
        let far = counted(&board.seen_at(super::MIN_ZOOM), kinds);
        assert_eq!(far, close);
    }

    #[test]
    fn a_card_s_text_is_drawn_as_words_at_the_least_zoom() {
        is_drawn_as_words_from_afar("far-card", &['a', 'q', 'c', 'b', 'f', 'e', 'g', 'v']);
    }

    #[test]
    fn a_group_s_title_is_drawn_as_words_at_the_least_zoom() {
        is_drawn_as_words_from_afar("far-group", &['i']);
    }

    #[test]
    fn an_edge_s_label_is_drawn_as_words_at_the_least_zoom() {
        is_drawn_as_words_from_afar("far-edge", &['j']);
    }

    #[test]
    fn an_image_s_caption_is_drawn_as_words_at_the_least_zoom() {
        is_drawn_as_words_from_afar("far-caption", &['k']);
    }

    #[test]
    fn every_text_of_an_embedded_canvas_is_drawn_as_words_from_afar() {
        let kinds = Kinds::new("far-embedded");
        let all = KINDS.map(|(c, _)| c);
        let close = kinds.open(true, (1400., 1000.)).written();
        let far = kinds.open(true, (240., 1000.)).written();
        assert!(far.camera.zoom < 0.2, "{}", far.camera.zoom);
        assert_eq!(counted(&far, &all), counted(&close, &all));
    }

    #[test]
    fn a_deleted_card_s_ghost_shows_all_its_text_at_the_least_zoom() {
        let card = |c: char, x: i32| {
            let (one, two) = (words(c, 29), words(c, 24));
            format!(
                r#"{{"id":"{c}","type":"text","text":"{one}\n\n{two}","x":{x},"y":0,"width":400,"height":200}}"#
            )
        };
        let board = |cards: &[String]| format!(r#"{{"nodes":[{}],"edges":[]}}"#, cards.join(","));
        let now = board(&[card('a', 0)]);
        let before = super::Canvas::read(&board(&[card('a', 0), card('d', 500)]));
        let file = CanvasFile::read(&now, "#000000", None).expect("a canvas");
        let changes = super::BoardChanges::new(&before, &file, "#000000", None);
        let mut board = Board::new(&now, None, false, (1600., 1000.));
        (board.handle)
            .update(&mut board.cx, |view, _, cx| {
                view.set_changes(Some(Arc::new(changes)), cx);
            })
            .expect("the board");
        let close = counted(&board.seen_at(1.), &['a', 'd']);
        assert_eq!(close[0].1, close[1].1);
        assert!(close[0].1 > 40, "{close:?}");
        assert_eq!(counted(&board.seen_at(super::MIN_ZOOM), &['a', 'd']), close);
    }

    /// Checks that `board`, seen from afar at rest, draws its text as one just opened on `text`.
    fn is_as_just_opened(board: &mut Board, text: &str, config: &Config, what: &str) {
        let mut fresh = Board::new(text, None, false, (1600., 1000.));
        fresh.cx.update(|cx| cx.set_global(config.clone()));
        fresh.seen_at(1.);
        let (one, other) = (board.seen_at(0.3), fresh.seen_at(0.3));
        assert_eq!(one.letters, other.letters, "{what}");
    }

    #[test]
    fn a_card_changed_as_the_board_rests_from_afar_is_laid_out_again() {
        let board = |text: &str, width: usize| {
            format!(
                r#"{{"nodes":[{{"id":"a","type":"text","text":"{text}","x":0,"y":0,"width":{width},"height":600}}],"edges":[]}}"#
            )
        };
        // As many bytes, in as many blocks: only their places tell them apart.
        let (one, two) = (words('a', 99), words('b', 49));
        let first = board(&format!("{one}\\n\\n{two}"), 300);
        let other = board(&format!("{two}\\n\\n{one}"), 300);
        let wider = board(&format!("{two}\\n\\n{one}"), 500);
        let mut config = Config::default();
        let mut seen = Board::new(&first, None, false, (1600., 1000.));
        is_as_just_opened(&mut seen, &first, &config, "as it was");
        is_as_just_opened(&mut seen, &first, &config, "again");
        for (text, what) in [(&other, "another text"), (&wider, "a wider card")] {
            let file = Arc::new(CanvasFile::read(text, "#000000", None).expect("a canvas"));
            (seen.handle)
                .update(&mut seen.cx, |view, _, cx| view.set_file(file, cx))
                .expect("the board");
            is_as_just_opened(&mut seen, text, &config, what);
        }
        config.font_size = 20.;
        seen.cx.update(|cx| cx.set_global(config.clone()));
        is_as_just_opened(&mut seen, &wider, &config, "a larger text");
    }

    /// The Markdown of a card kept as a picture from afar, with every box it notes.
    const KEPT: &str = r"# Tides\n\nThe `quay` is **closed**.\n\n> quoted\n\n> [!NOTE]\n> seen\n\n- one\n- [ ] two\n\n1. three\n\n---\n\n```rust\nlet a = 1;\nlet b;\n```";

    /// A canvas of one text card, `a`, with the other fields `more`.
    fn one_card(text: &str, width: usize, more: &str) -> String {
        format!(
            r#"{{"nodes":[{{"id":"a","type":"text","text":"{text}","x":0,"y":0,"width":{width},"height":700{more}}}],"edges":[]}}"#
        )
    }

    fn opened(text: &str) -> Board {
        Board::new(text, None, false, (1600., 1000.))
    }

    fn read(board: &mut Board, text: &str) {
        let file = Arc::new(CanvasFile::read(text, "#000000", None).expect("a canvas"));
        (board.handle)
            .update(&mut board.cx, |view, _, cx| view.set_file(file, cx))
            .expect("the board");
    }

    /// What the card `a` shows from afar, at rest, and how many cards were painted from their
    /// picture then.
    fn from_afar(board: &mut Board) -> (Vec<String>, usize) {
        let mut seen = Vec::new();
        let mut pictures = 0;
        for _ in 0..4 {
            board.look(Camera {
                x: -130.,
                y: -130.,
                zoom: 0.3,
            });
            PAINTED.take();
            seen = board.frame().card;
            pictures = PAINTED.take();
            board.cx.run_until_parked();
        }
        (seen, pictures)
    }

    /// Checks that `board` shows from afar what `fresh` does, just opened on the same, from a
    /// picture both; and what.
    fn is_up_to_date(board: &mut Board, fresh: &mut Board, what: &str) -> Vec<String> {
        let (one, other) = (from_afar(board), from_afar(fresh));
        assert!(!one.0.is_empty(), "{what}");
        assert_eq!(one.0, other.0, "{what}");
        assert_eq!((one.1, other.1), (1, 1), "{what}");
        one.0
    }

    #[test]
    fn a_card_kept_from_afar_is_drawn_again_when_the_card_changes() {
        let first = one_card(KEPT, 400, "");
        let mut board = opened(&first);
        let mut before = is_up_to_date(&mut board, &mut opened(&first), "as it was");
        let other = KEPT.replace("one", "two");
        for (text, what) in [
            (one_card(&other, 400, ""), "its text"),
            (one_card(&other, 300, ""), "its size"),
            (one_card(&other, 300, r#","color":"4""#), "its colour"),
            (
                one_card(&other, 300, r#","rature-style":"draw""#),
                "its style",
            ),
        ] {
            read(&mut board, &text);
            let now = is_up_to_date(&mut board, &mut opened(&text), what);
            assert_ne!(now, before, "{what}");
            before = now;
        }
    }

    #[test]
    fn a_card_kept_from_afar_is_drawn_again_when_the_theme_or_the_fonts_change() {
        let text = one_card(KEPT, 400, "");
        let mut board = opened(&text);
        let mut before = from_afar(&mut board).0;
        let config = Config::default();
        let larger = Config {
            font_size: 20.,
            ..config.clone()
        };
        let font = Config {
            font: "Another Mono".into(),
            ..config.clone()
        };
        let code = Config {
            code_font: "Another".into(),
            ..config.clone()
        };
        for (config, shade, what) in [
            (larger, Shade::Dark, "the text's size"),
            (font, Shade::Dark, "the text's font"),
            (code, Shade::Dark, "the code's font"),
            (config, Shade::Light, "the theme"),
        ] {
            let mut fresh = opened(&text);
            for board in [&mut board, &mut fresh] {
                board.cx.update(|cx| {
                    cx.set_global(config.clone());
                    set_palette(Palette::own(shade), cx);
                });
                (board.handle)
                    .update(&mut board.cx, |view, _, cx| view.fill_drawn(cx))
                    .expect("the board");
            }
            let now = is_up_to_date(&mut board, &mut fresh, what);
            assert_ne!(now, before, "{what}");
            before = now;
        }
    }

    #[test]
    fn a_card_kept_from_afar_follows_the_theme_in_the_middle_of_a_zoom() {
        let text = one_card(KEPT, 400, "");
        let (mut board, mut fresh) = (opened(&text), opened(&text));
        let light = |board: &mut Board| {
            (board.cx).update(|cx| set_palette(Palette::own(Shade::Light), cx));
            (board.handle)
                .update(&mut board.cx, |view, _, cx| view.fill_drawn(cx))
                .expect("the board");
            board.cx.run_until_parked();
        };
        let moved = |board: &mut Board| {
            board.zoom(-1.);
            // Laid out once more when its picture was let go of, then painted from the new one.
            board.frame();
            PAINTED.take();
            let frame = board.frame();
            assert!(frame.gesturing);
            assert_eq!(PAINTED.take(), 1);
            frame.card
        };
        light(&mut fresh);
        assert_eq!(from_afar(&mut board).1, 1);
        assert_eq!(from_afar(&mut fresh).1, 1);
        let (dark, lit) = (moved(&mut board), moved(&mut fresh));
        assert_ne!(dark, lit);
        light(&mut board);
        assert_eq!(moved(&mut board), moved(&mut fresh));
    }

    #[test]
    fn what_a_card_is_drawn_from_tells_one_screen_from_another() {
        let basis = |scale| super::Basis {
            config: Config::default(),
            palette: Palette::own(Shade::Dark),
            query: None,
            changes: None,
            drawn: 0,
            scale,
        };
        assert!(basis(1.).is(&basis(1.)));
        assert!(!basis(1.).is(&basis(2.)));
    }

    #[test]
    fn a_card_kept_from_afar_is_drawn_again_when_its_change_marks_come_and_go() {
        let text = one_card(KEPT, 400, "");
        let mut board = opened(&text);
        let mut fresh = opened(&text);
        let (unmarked, pictures) = from_afar(&mut board);
        assert_eq!(pictures, 1);
        let letters = board.frame().letters.len();
        let mark = |board: &mut Board, was: Option<&super::Canvas>| {
            (board.handle)
                .update(&mut board.cx, |view, _, cx| {
                    // Of the very text the board holds: the words of another reading are not marked.
                    let since = |was| super::BoardChanges::new(was, &view.file, "#000000", None);
                    let changes = was.map(|was| Arc::new(since(was)));
                    view.set_changes(changes, cx);
                })
                .expect("the board");
        };
        for (was, what) in [
            (KEPT.replace("closed", "open"), "a word"),
            // Its ghost pushes down all that follows.
            (
                KEPT.replace("# Tides", "# Tides\\n\\nLamps are lit at dusk."),
                "a block",
            ),
        ] {
            let was = super::Canvas::read(&one_card(&was, 400, ""));
            mark(&mut board, Some(&was));
            mark(&mut fresh, Some(&was));
            // The very first frame, to the part of a pixel: a text put at the place of another is
            // put right at the next one.
            let mut first = board.left().painted;
            // Its words marked, it is laid out at every frame.
            let marked = from_afar(&mut board);
            assert_eq!(marked, from_afar(&mut fresh), "{what}");
            assert_eq!(marked.1, 0, "{what}");
            assert_ne!(marked.0, unmarked, "{what}");
            let settled = board.frame();
            // What went is struck beside the rest.
            assert!(settled.letters.len() > letters, "{what}");
            let mut settled = settled.painted;
            first.sort();
            settled.sort();
            let apart = first.iter().zip(&settled).find(|(one, other)| one != other);
            assert_eq!(apart, None, "{what}");
            assert_eq!(first.len(), settled.len(), "{what}");
            mark(&mut board, None);
            assert_eq!(from_afar(&mut board), (unmarked.clone(), 1), "{what}");
        }
    }

    #[test]
    fn a_card_kept_from_afar_shows_what_is_searched_selected_and_typed() {
        let text = one_card(KEPT, 400, "");
        // Only a canvas that is a file is typed in.
        let kinds = Kinds::new("far-typed");
        fs::write(kinds.folder.join("board.canvas"), &text).unwrap();
        let mut board = Board::new(&text, Some(&kinds.folder), false, (1600., 1000.));
        let before = from_afar(&mut board).0;
        let search = |board: &mut Board, query: &str| {
            (board.handle)
                .update(&mut board.cx, |view, _, cx| view.search(query, cx))
                .expect("the board");
        };
        for query in ["quay", "let"] {
            let mut fresh = opened(&text);
            search(&mut board, query);
            search(&mut fresh, query);
            let found = is_up_to_date(&mut board, &mut fresh, query);
            assert_ne!(found, before, "{query}");
        }
        search(&mut board, "");
        assert_eq!(from_afar(&mut board), (before.clone(), 1));
        let mut fresh = opened(&text);
        for board in [&mut board, &mut fresh] {
            (board.handle)
                .update(&mut board.cx, |view, window, cx| {
                    view.select("a", window, cx);
                })
                .expect("the board");
        }
        is_up_to_date(&mut board, &mut fresh, "selected");
        // Typed in, it shows its field.
        type_in(&mut board, 'a');
        let (typed, pictures) = from_afar(&mut board);
        assert_eq!(pictures, 0);
        assert_ne!(typed, before);
        (board.handle)
            .update(&mut board.cx, |view, _, cx| view.stop_typing(cx))
            .expect("the board");
        assert_eq!(from_afar(&mut board).1, 1);
    }

    #[test]
    fn a_file_card_follows_its_file_from_afar() {
        let kinds = Kinds::new("far-file");
        let mut board = kinds.open(false, (1600., 1000.));
        let before = counted(&board.seen_at(0.3), &['e', 'z']);
        assert_eq!(before, [('e', 40), ('z', 0)]);
        let file = kinds.folder.join(format!("{}.md", "f".repeat(40)));
        fs::write(&file, words('z', 24)).unwrap();
        (board.handle)
            .update(&mut board.cx, |view, _, cx| view.read_files(vec![file], cx))
            .expect("the board");
        for _ in 0..3 {
            board.cx.run_until_parked();
            board.frame();
        }
        let after = counted(&board.seen_at(0.3), &['e', 'z']);
        assert_eq!(after, [('e', 0), ('z', 20)]);
    }

    #[test]
    fn the_picture_of_a_card_deleted_or_of_a_canvas_closed_is_let_go() {
        let card = |id: &str, x: i32| {
            format!(
                r#"{{"id":"{id}","type":"text","text":"{KEPT}","x":{x},"y":0,"width":400,"height":700}}"#
            )
        };
        let canvas = |cards: &[String]| format!(r#"{{"nodes":[{}],"edges":[]}}"#, cards.join(","));
        let mut board = opened(&canvas(&[card("a", 0), card("b", 500)]));
        assert_eq!(from_afar(&mut board).1, 2);
        let pictures = |board: &mut Board| {
            (board.handle)
                .update(&mut board.cx, |view, _, _| view.stands.pictures())
                .expect("the board")
        };
        let kept = pictures(&mut board);
        assert_eq!(kept.len(), 2);
        read(&mut board, &canvas(&[card("a", 0)]));
        assert_eq!(from_afar(&mut board).1, 1);
        let held = |kept: &[std::rc::Weak<_>]| kept.iter().filter(|p| p.strong_count() > 0).count();
        assert!(held(&kept) <= 1);
        let last = pictures(&mut board);
        assert_eq!((last.len(), held(&last)), (1, 1));
        board
            .cx
            .update_window(board.handle.into(), |_, window, _| window.remove_window())
            .expect("the window");
        board.cx.run_until_parked();
        assert_eq!(held(&last), 0);
    }

    /// The boxes painted in the card `a`, in device pixels: left, top, right, bottom.
    fn boxes(board: &mut Board, camera: Camera) -> Vec<[f32; 4]> {
        board.look(camera);
        board.frame();
        let boxes = board.handle.update(&mut board.cx, |view, window, _| {
            let at = camera.on_screen(view.file.cards[0].area);
            let scale = window.scale_factor();
            let scenes = scenes(window.painted_scene());
            let quads = scenes.iter().flat_map(|scene| &scene.quads);
            let quads = quads.filter(|quad| within(&quad.bounds, at, scale));
            // The button over a block of code, there for the pointer, is painted without colour.
            let quads = quads.filter(|quad| {
                !(quad.background.is_transparent() && quad.border_color.is_transparent())
            });
            quads
                .map(|quad| {
                    let (from, size) = (quad.bounds.origin, quad.bounds.size);
                    let end = (from.x.0 + size.width.0, from.y.0 + size.height.0);
                    let around = &quad.border_widths;
                    let lines = [around.top, around.right, around.bottom, around.left];
                    // A line along one side alone, over nothing: seen as that line.
                    match (quad.background.is_transparent(), lines.map(|line| line.0)) {
                        (true, [top, 0., 0., 0.]) if top > 0. => {
                            [from.x.0, from.y.0, end.0, from.y.0 + top]
                        }
                        (true, [0., 0., foot, 0.]) if foot > 0. => {
                            [from.x.0, end.1 - foot, end.0, end.1]
                        }
                        _ => [from.x.0, from.y.0, end.0, end.1],
                    }
                })
                .collect::<Vec<_>>()
        });
        boxes.expect("the board")
    }

    /// The images and the formulas painted in the card `a` by the last frame, as [`boxes`] has them.
    fn images(board: &mut Board, camera: Camera) -> Vec<[f32; 4]> {
        let images = board.handle.update(&mut board.cx, |view, window, _| {
            let at = camera.on_screen(view.file.cards[0].area);
            let scale = window.scale_factor();
            let scenes = scenes(window.painted_scene());
            let images = scenes.iter().flat_map(|scene| &scene.polychrome_sprites);
            // What a box clips, a table, is itself painted as an image, of no size of its own.
            let images = images.filter(|image| image.tile.bounds.size.width.0 > 0);
            let images = images.filter(|image| within(&image.bounds, at, scale));
            images
                .map(|image| {
                    let (from, size) = (image.bounds.origin, image.bounds.size);
                    let end = (from.x.0 + size.width.0, from.y.0 + size.height.0);
                    [from.x.0, from.y.0, end.0, end.1]
                })
                .collect::<Vec<_>>()
        });
        images.expect("the board")
    }

    thread_local! {
        /// The last link a board followed.
        pub(crate) static FOLLOWED: std::cell::RefCell<Option<String>> =
            const { std::cell::RefCell::new(None) };
    }

    /// How the card `a` is seen from afar by [`from_afar`].
    const AFAR: Camera = Camera {
        x: -130.,
        y: -130.,
        zoom: 0.3,
    };

    /// The Markdown a card shows from its picture, by what is told of it; `mast.svg` and `plan.md`
    /// are beside its canvas.
    const PAINTED_KINDS: [(&str, &str); 18] = [
        (
            "a table",
            r"| z | y |\n|---|---|\n| one | `two` |\n| three | four |",
        ),
        (
            "a table wider than its card",
            r"| a | b | c | d | e | f |\n|---|---|---|---|---|---|\n| one | two | three | four | five | six |",
        ),
        ("a link", r"see [the plan](plan.md) then **read**"),
        (
            "a link that leaves",
            r"see [the quay](https://harbour.example/quay) then",
        ),
        ("a broken link", r"see [the shed](shed.md) then"),
        (
            "words out of the line",
            r"a<sub>b</sub> and c<sup>d</sup> with `code`",
        ),
        (
            "a link among them",
            r"a<sub>b</sub> and [the quay](https://harbour.example/quay) then",
        ),
        ("a formula in a text", r"so $x^2 + 1$ is more"),
        ("a formula alone", r"$$x^2 + 1$$"),
        (
            "a tall formula in a text",
            r"so $\\begin{pmatrix}a\\\\b\\\\c\\end{pmatrix}$ and $\\dfrac{a}{\\dfrac{b}{c}}$ then\n\nafter",
        ),
        (
            "a tall formula alone",
            r"$\\begin{pmatrix}a\\\\b\\\\c\\end{pmatrix}$\n\nafter",
        ),
        ("tasks", r"- [x] lit\n- [ ] mended\n  - [x] seen"),
        (
            "code wider than its card",
            r"```\nlamp 1\nlamp 2 is by the north quay, and the third one by the south quay\n```\n\nend",
        ),
        ("an image", r"before\n\n![](mast.svg)\n\nafter"),
        ("an image in a text", r"before ![](mast.svg) after"),
        ("an image not found", r"![the shed](shed.svg)\n\nafter"),
        ("a footnote", r"lit[^1]\n\n[^1]: at dusk"),
        (
            "a quote of a list",
            r"> - one\n> - [x] two\n>\n> | z |\n> |---|\n> | y |",
        ),
    ];

    /// A folder with what [`PAINTED_KINDS`] name.
    fn harbour(name: &str) -> Kinds {
        let kinds = Kinds::new(name);
        mast(&kinds, 100);
        fs::write(kinds.folder.join("plan.md"), "# Plan\n\nThe quay\n").unwrap();
        kinds
    }

    /// `mast.svg`, `wide` and 40 high.
    fn mast(kinds: &Kinds, wide: usize) {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{wide}" height="40"><rect width="{wide}" height="40"/></svg>"#
        );
        fs::write(kinds.folder.join("mast.svg"), svg).unwrap();
    }

    fn opened_in(kinds: &Kinds, text: &str) -> Board {
        Board::new(text, Some(&kinds.folder), false, (1600., 1000.))
    }

    /// Without the grid, whose dots are not a card's.
    fn without_grid(board: &mut Board) {
        board.cx.update(|cx| {
            cx.set_global(Config {
                canvas_grid: Grid::None,
                ..Config::default()
            });
        });
    }

    /// Checks that each box of the one is in the other, a pixel away at most, and none in one alone.
    fn are_near(what: &str, one: &[[f32; 4]], other: &[[f32; 4]]) {
        for (these, those) in [(one, other), (other, one)] {
            for quad in these {
                let far = |other: &[f32; 4]| {
                    let far = quad.iter().zip(other).map(|(a, b)| (a - b).abs());
                    far.fold(0., f32::max)
                };
                let nearest = those.iter().map(far).fold(f32::INFINITY, f32::min);
                // Two device pixels to a pixel.
                assert!(
                    nearest <= 2.,
                    "{what}: {quad:?} {nearest} away in {those:?}"
                );
            }
        }
    }

    #[test]
    fn each_kind_of_block_is_painted_from_its_picture_as_it_is_laid_out() {
        let kinds = harbour("painted");
        let is_painted = |what: &str, text: &str| {
            let mut board = opened_in(&kinds, &one_card(text, 300, ""));
            without_grid(&mut board);
            let mut seen = |laid_out: bool| {
                LAID_OUT.set(laid_out);
                let pictures = from_afar(&mut board).1;
                assert_eq!(pictures, usize::from(!laid_out), "{what}");
                ASKED.take();
                let boxes = boxes(&mut board, AFAR);
                let glyphs = ASKED.take();
                let drawn = images(&mut board, AFAR);
                let frame = board.frame();
                LAID_OUT.set(false);
                (boxes, glyphs, frame.letters.len(), frame.images, drawn)
            };
            let (painted, laid) = (seen(false), seen(true));
            are_near(what, &painted.0, &laid.0);
            are_near(what, &painted.4, &laid.4);
            assert!(!painted.1.is_empty() || painted.3 > 0, "{what}");
            assert_eq!(painted.1.len(), laid.1.len(), "{what}");
            for (one, other) in painted.1.iter().zip(&laid.1) {
                assert_eq!((one.glyph, one.size), (other.glyph, other.size), "{what}");
                let far = (one.at.0 - other.at.0)
                    .abs()
                    .max((one.at.1 - other.at.1).abs());
                assert!(far <= 1., "{what}: {:?} then {:?}", one.at, other.at);
            }
            // Its icons, and its formulas.
            assert_eq!((painted.2, painted.3), (laid.2, laid.3), "{what}");
        };
        // Each is tried, so that all that fail are told at once.
        let mut failed = Vec::new();
        for (what, text) in PAINTED_KINDS {
            let tried = std::panic::AssertUnwindSafe(|| is_painted(what, text));
            if std::panic::catch_unwind(tried).is_err() {
                failed.push(what);
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    fn long_tables_long_code_and_tall_formulas_stay_as_the_board_goes_past_half_its_size() {
        let rows = "| v | w |\\n".repeat(10);
        let table = format!("| a | b |\\n|---|---|\\n{rows}");
        let code = format!("```\\n{}```", "c = 1\\n".repeat(30));
        let formula = r"$\\begin{pmatrix}a\\\\b\\\\c\\end{pmatrix}$";
        let formulas = format!("so {formula} then\\n\\n{formula}\\n\\nv");
        for (text, last, drawn) in [(table, 'v', 0), (code, 'c', 0), (formulas, 'v', 2)] {
            let mut board = opened(&one_card(&text, 400, ""));
            without_grid(&mut board);
            let at = |zoom| Camera { zoom, ..AFAR };
            let mut seen = |zoom| {
                // From afar, laid out once more before it is painted from its picture.
                boxes(&mut board, at(zoom));
                // Its formulas are drawn off the main thread.
                board.cx.run_until_parked();
                PAINTED.take();
                let boxes = boxes(&mut board, at(zoom));
                assert_eq!(PAINTED.take() > 0, zoom < 0.5, "{text}");
                let images = images(&mut board, at(zoom));
                assert_eq!(images.len(), drawn, "{text}");
                let written = board.seen_at(zoom);
                let last = *written.letters[&last].last().expect("its last line");
                (boxes, last, written.scale, images)
            };
            let (close, far) = (seen(0.5), seen(0.4998));
            are_near(&text, &close.0, &far.0);
            are_near(&text, &close.3, &far.3);
            let ((x, y), (to_x, to_y)) = (close.1, far.1);
            let moved = (x - to_x).abs().max((y - to_y).abs()) / close.2;
            assert!(moved <= 1., "{text}: {moved}");
        }
    }

    /// Presses and lets go of the left button at `at`.
    fn click(board: &mut Board, at: gpui_kit::Point<Pixels>, modifiers: Modifiers) {
        let button = MouseButton::Left;
        board.send(MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers,
        });
        board.frame();
        board.send(MouseDownEvent {
            button,
            position: at,
            modifiers,
            click_count: 1,
            first_mouse: false,
        });
        board.frame();
        board.send(MouseUpEvent {
            button,
            position: at,
            modifiers,
            click_count: 1,
        });
        board.frame();
    }

    #[test]
    fn a_link_is_followed_from_afar_as_it_is_close_up() {
        let kinds = harbour("far-links");
        for (text, to) in [
            (r"see [the plan](plan.md) then", "plan.md"),
            (r"so $x^2$ and [the plan](plan.md) then", "plan.md"),
            (
                r"see [the quay](https://harbour.example/) then",
                "https://harbour.example/",
            ),
            (r"![](mast.svg)", "mast.svg"),
        ] {
            let mut board = opened_in(&kinds, &one_card(text, 400, ""));
            assert_eq!(from_afar(&mut board).1, 1, "{text}");
            let pictures = (board.handle)
                .update(&mut board.cx, |view, _, _| view.stands.pictures())
                .expect("the board");
            let on: Vec<(f32, f32)> = {
                let picture = pictures[0].upgrade().expect("kept");
                let points = (0..700 * 400).map(|i| ((i % 400) as f32, (i / 400) as f32));
                let on = |at: &(f32, f32)| picture.link_at(point(px(at.0), px(at.1))).is_some();
                points.filter(on).collect()
            };
            // In the middle of it: at its edge, a rounding is enough to miss it.
            let (_, y) = on[on.len() / 2];
            let across: Vec<f32> = on.iter().filter(|at| at.1 == y).map(|at| at.0).collect();
            let x = across[across.len() / 2];
            // With room above the card for its tools, shown once a press selects it.
            let low = Camera { y: -700., ..AFAR };
            let at = |x: f32, y: f32| point(px((x - low.x) * low.zoom), px((y - low.y) * low.zoom));
            let control = Modifiers {
                control: true,
                ..Modifiers::default()
            };
            for laid_out in [false, true] {
                LAID_OUT.set(laid_out);
                let clicked = |x: f32, y: f32, modifiers| {
                    let mut board = opened_in(&kinds, &one_card(text, 400, ""));
                    from_afar(&mut board);
                    board.look(low);
                    board.frame();
                    FOLLOWED.take();
                    click(&mut board, at(x, y), modifiers);
                    FOLLOWED.take()
                };
                assert_eq!(clicked(x, y, Modifiers::default()), None, "{text}");
                let followed = clicked(x, y, control);
                assert!(
                    followed.as_ref().is_some_and(|link| link.ends_with(to)),
                    "{text}: {followed:?}, laid out: {laid_out}"
                );
                assert_eq!(clicked(390., 690., control), None, "{text}");
            }
            LAID_OUT.set(false);
        }
    }

    #[test]
    fn a_card_kept_from_afar_is_drawn_again_when_its_task_or_its_image_changes() {
        let kinds = harbour("far-again");
        let read = |board: &mut Board, text: &str| {
            let file = CanvasFile::read(text, "#000000", Some(&kinds.folder)).expect("a canvas");
            (board.handle)
                .update(&mut board.cx, |view, _, cx| {
                    view.set_file(Arc::new(file), cx)
                })
                .expect("the board");
        };
        let todo = one_card(r"- [ ] lit", 400, "");
        let done = one_card(r"- [x] lit", 400, "");
        let mut board = opened_in(&kinds, &todo);
        let mut before = from_afar(&mut board).0;
        for text in [&done, &todo] {
            read(&mut board, text);
            let now = is_up_to_date(&mut board, &mut opened_in(&kinds, text), "a task");
            assert_ne!(now, before);
            before = now;
        }
        let image = one_card(r"![](mast.svg)\n\nafter", 400, "");
        let mut board = opened_in(&kinds, &image);
        let before = from_afar(&mut board).0;
        mast(&kinds, 60);
        read(&mut board, &image);
        let now = is_up_to_date(&mut board, &mut opened_in(&kinds, &image), "an image");
        assert_ne!(now, before);
    }

    #[test]
    fn a_formula_kept_from_afar_is_shown_once_it_is_drawn() {
        let mut board = opened(&one_card(r"$$x^2 + 1$$", 400, ""));
        assert_eq!(from_afar(&mut board).1, 1);
        assert_eq!(board.frame().images, 1);
        // Of another size, it is drawn again, off the main thread.
        board.look(Camera { zoom: 0.4, ..AFAR });
        board.frame();
        board.cx.run_until_parked();
        PAINTED.take();
        assert_eq!((board.frame().images, PAINTED.take()), (1, 1));
    }

    #[test]
    fn a_diagram_in_a_card_follows_the_board_s_zoom() {
        let text = format!("```mermaid\n{}\n```", crate::diagram::DOWN);
        let mut board = opened(&one_card(&text.replace('\n', r"\n"), 400, ""));
        let picture = crate::diagram::down();
        // From afar too, where a card is painted from its picture.
        for zoom in [1., 1.6, 0.4] {
            board.look(Camera {
                x: -40.,
                y: -40.,
                zoom,
            });
            for _ in 0..4 {
                board.frame();
                board.cx.run_until_parked();
            }
            assert_eq!(board.frame().images, 1, "at {zoom}");
            let size = board.handle.update(&mut board.cx, |_, window, _| {
                let (scale, scenes) = (window.scale_factor(), scenes(window.painted_scene()));
                let images = scenes.iter().flat_map(|scene| &scene.polychrome_sprites);
                let mut images = images.filter(|image| image.tile.bounds.size.width.0 > 0);
                let size = images.next().expect("the diagram").bounds.size;
                (size.width.0 / scale, size.height.0 / scale)
            });
            let (width, height) = size.expect("the board");
            let said = format!("at {zoom}: {width} by {height}");
            assert!((width - picture.width * zoom).abs() <= 1., "{said}");
            assert!((height - picture.height * zoom).abs() <= 1., "{said}");
        }
    }

    #[test]
    fn a_file_card_kept_from_afar_is_drawn_again_when_its_file_changes() {
        let kinds = harbour("far-file-kept");
        let text = r##"{"nodes":[{"id":"a","type":"file","file":"plan.md","x":0,"y":0,"width":400,"height":400}],"edges":[]}"##;
        let mut board = opened_in(&kinds, text);
        let mut before = is_up_to_date(&mut board, &mut opened_in(&kinds, text), "as it was");
        let file = kinds.folder.join("plan.md");
        let link = "# Plan\n\nThe shed, and [the quay](quay.md)\n";
        for written in [Some(link), None, Some("back")] {
            match written {
                Some(text) => fs::write(&file, text).unwrap(),
                None => fs::remove_file(&file).unwrap(),
            }
            (board.handle)
                .update(&mut board.cx, |view, _, cx| {
                    view.read_files(vec![file.clone()], cx)
                })
                .expect("the board");
            for _ in 0..3 {
                board.cx.run_until_parked();
                board.frame();
            }
            let what = format!("{written:?}");
            let now = is_up_to_date(&mut board, &mut opened_in(&kinds, text), &what);
            assert_ne!(now, before, "{what}");
            before = now;
        }
    }

    #[test]
    fn nothing_jumps_as_the_board_goes_past_half_its_size_and_back() {
        let mut board = opened(&one_card(KEPT, 400, ""));
        without_grid(&mut board);
        let at = |zoom| Camera {
            x: -100.,
            y: -100.,
            zoom,
        };
        let near = |board: &mut Board, one: &[[f32; 4]], other: &[[f32; 4]], pictures| {
            assert_eq!(PAINTED.take() > 0, pictures);
            assert!(one.len() > 5 && other.len() > 5, "{one:?} {other:?}");
            are_near("past half", one, other);
            assert!(!board.frame().gesturing);
            PAINTED.take();
        };
        let close = boxes(&mut board, at(0.5));
        PAINTED.take();
        // The first zoom past a hair under half; laid out once more as it is first seen from afar,
        // then painted from its picture.
        boxes(&mut board, at(0.4998));
        PAINTED.take();
        let far = boxes(&mut board, at(0.4998));
        near(&mut board, &close, &far, true);
        let back = boxes(&mut board, at(0.5));
        near(&mut board, &far, &back, false);
        // And every text of a canvas.
        let kinds = Kinds::new("half");
        let mut board = kinds.open(false, (1600., 1000.));
        let seen = [0.501, 0.5, 0.4998, 0.499, 0.4998, 0.5].map(|zoom| board.seen_at(zoom));
        for (c, name) in KINDS {
            for written in &seen {
                let zoom = written.camera.zoom;
                assert!(written.apart(&seen[0], c) <= APART, "{name} at {zoom}");
                assert_eq!(written.lines(c), seen[0].lines(c), "{name} at {zoom}");
            }
        }
    }

    #[test]
    fn what_follows_an_image_stays_as_the_image_becomes_a_box() {
        let kinds = harbour("half-image");
        // The image whole, and cut to a card narrower than it is.
        for width in [300, 80] {
            let text = one_card(r"![](mast.svg)\n\nvvvv", width, "");
            let mut board = Board::new(&text, Some(&kinds.folder), false, (1600., 1000.));
            let mut foot = |zoom| {
                let seen = board.seen_at(zoom);
                seen.letters[&'v'][0].1 / seen.scale
            };
            let (close, far) = (foot(0.5), foot(0.4998));
            assert!((close - far).abs() <= 1., "{width}: {close} then {far}");
        }
    }

    /// A folder with the images the tests below put above a text: `chip.svg`, 12 high, `wide.svg`,
    /// as wide as the room a card 300 wide has, `quay.svg`, wider, `tall.png`, `pump.gif`,
    /// animated, and `torn.png`, which is no image.
    fn above_a_text(name: &str) -> Kinds {
        use crate::animation::samples::{BLUE, RED, gif};
        let kinds = Kinds::new(name);
        for (file, wide, high) in [("chip", 100, 12), ("wide", 260, 90), ("quay", 520, 180)] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{wide}" height="{high}"><rect width="{wide}" height="{high}"/></svg>"#
            );
            fs::write(kinds.folder.join(format!("{file}.svg")), svg).unwrap();
        }
        let pump = gif(64, 48, &[(RED, 100), (BLUE, 200)]);
        fs::write(kinds.folder.join("pump.gif"), pump).unwrap();
        let tall = super::tests::png(200, 80);
        fs::write(kinds.folder.join("tall.png"), tall).unwrap();
        fs::write(kinds.folder.join("torn.png"), "no image").unwrap();
        kinds
    }

    /// Checks that in a card showing `text`, its own or a note's, the letters `v`, and the image
    /// above them if one is `drawn`, are at each zoom where they are at 100 %, times the zoom: a
    /// pixel away at most.
    fn follows_its_image(name: &str, text: &str, drawn: bool) {
        let kinds = above_a_text(name);
        let note = text.replace(r"\n", "\n");
        fs::write(kinds.folder.join("note.md"), note).unwrap();
        let shown = r#"{"nodes":[{"id":"a","type":"file","file":"note.md","x":0,"y":0,"width":300,"height":700}],"edges":[]}"#;
        for (card, canvas) in [
            ("a text card", one_card(text, 300, "")),
            ("a note's", shown.to_string()),
        ] {
            card_follows_its_image(card, opened_in(&kinds, &canvas), drawn);
        }
    }

    fn card_follows_its_image(card: &str, mut board: Board, drawn: bool) {
        without_grid(&mut board);
        let first = board.seen_at(1.);
        let image = images(&mut board, first.camera);
        assert_eq!(image.len(), usize::from(drawn), "{card}: {image:?}");
        // The canvas's corner is there at every zoom.
        let corner = 40. * first.scale;
        // Two device pixels to a pixel.
        assert_eq!(first.scale, 2.);
        // In the card, however wide the image: so it is at every zoom, being where it is then.
        for at in &image {
            let (left, right) = (corner, corner + 300. * 2.);
            assert!(at[0] > left && at[2] < right, "{card}: {at:?}");
        }
        let mut far = Vec::new();
        for zoom in [0.5, 2., 0.1, 0.3, 0.4998, 0.75, 1.95, 3., 1.] {
            let seen = board.seen_at(zoom);
            let apart = seen.apart(&first, 'v');
            // From afar, as far as every other text may be.
            let most = if zoom < 0.5 { APART } else { 2. };
            if apart > most {
                let down = |seen: &Written| seen.on_canvas('v').first().map(|at| at.1);
                let (is, was) = (down(&seen), down(&first));
                far.push(format!(
                    "the text at {zoom}: {apart:.1} device pixels away, its first line at {is:?} of the canvas, not {was:?}"
                ));
            }
            let Some(image) = image.first() else {
                continue;
            };
            let place = image.map(|at| corner + (at - corner) * zoom);
            // From afar, a box stands for it.
            let painted = match seen.detail {
                Detail::Full => images(&mut board, seen.camera),
                Detail::Light => boxes(&mut board, seen.camera),
            };
            let away = |at: &[f32; 4]| {
                let away = at.iter().zip(&place).map(|(a, b)| (a - b).abs());
                away.fold(0., f32::max)
            };
            if !painted.iter().any(|at| away(at) <= 2.) {
                far.push(format!("the image at {zoom}: {painted:?}, not {place:?}"));
            }
        }
        assert!(far.is_empty(), "{card}: {far:#?}");
    }

    #[test]
    fn a_text_under_a_small_image_stays_under_it_at_every_zoom() {
        follows_its_image("under-chip", r"![](chip.svg)\n\nvvvv vvvv", true);
    }

    #[test]
    fn a_text_under_an_image_as_wide_as_its_card_stays_under_it_at_every_zoom() {
        follows_its_image("under-wide", r"![](wide.svg)\n\nvvvv vvvv", true);
    }

    #[test]
    fn a_text_under_an_image_wider_than_its_card_stays_under_it_at_every_zoom() {
        follows_its_image("under-quay", r"![](quay.svg)\n\nvvvv vvvv", true);
    }

    #[test]
    fn a_text_under_a_tall_image_stays_under_it_at_every_zoom() {
        follows_its_image("under-tall", r"![](tall.png)\n\nvvvv vvvv", true);
    }

    /// How wide each image is on screen, and how wide what it is painted from, in pixels.
    fn wide(board: &mut Board) -> Vec<(f32, f32)> {
        let images = board.handle.update(&mut board.cx, |_, window, _| {
            let scenes = scenes(window.painted_scene());
            let images = scenes.iter().flat_map(|scene| &scene.polychrome_sprites);
            let images = images.filter(|image| image.tile.bounds.size.width.0 > 0);
            images
                .map(|image| {
                    let from = image.tile.bounds.size.width.0;
                    (image.bounds.size.width.0, from as f32)
                })
                .collect::<Vec<_>>()
        });
        images.expect("the board")
    }

    /// Lets what is drawn off the main thread be drawn, `most` steps of it at most: whether
    /// nothing was left to draw before. `run_until_parked` would not return from a board that
    /// draws without end.
    fn settles(board: &mut Board, most: usize) -> bool {
        let executor = board.cx.background_executor().clone();
        let mut left = most;
        for _ in 0..4 {
            board.frame();
            while executor.tick() {
                left -= 1;
                if left == 0 {
                    return false;
                }
            }
        }
        true
    }

    /// A board at 100 % with six cards of six widths, each narrower than what it shows: `card`,
    /// the fields that say what.
    fn six_widths(kinds: &Kinds, card: &str) -> Board {
        let cards = [200, 250, 300, 350, 400, 450].iter().enumerate();
        let cards = cards.map(|(ix, width)| {
            let (x, y) = (ix % 3 * 500, ix / 3 * 300);
            format!(r#"{{"id":"{ix}",{card},"x":{x},"y":{y},"width":{width},"height":220}}"#)
        });
        let cards = cards.collect::<Vec<_>>().join(",");
        let text = format!(r#"{{"nodes":[{cards}],"edges":[]}}"#);
        // Opened on another canvas: a board is opened with `run_until_parked`.
        let mut board = opened_in(kinds, &one_card("o", 300, ""));
        board.seen_at(1.);
        let file = CanvasFile::read(&text, "#000000", Some(&kinds.folder));
        let file = Arc::new(file.expect("a canvas"));
        (board.handle)
            .update(&mut board.cx, |view, _, cx| view.set_file(file, cx))
            .expect("the board");
        board.seen_at(1.);
        board
    }

    /// Checks that `board`, at rest, stops drawing, and that each of the six it shows is painted
    /// from as many pixels as it has on screen.
    fn rests_with_six_drawn(board: &mut Board) {
        let settled = settles(board, 600);
        let made = MADE.get();
        let still = settles(board, 600);
        let more = MADE.get() - made;
        assert!(
            settled && still && more == 0,
            "nothing moves: {made} drawings made, then {more} more"
        );
        let shown = wide(board);
        let widths: std::collections::BTreeSet<_> =
            shown.iter().map(|(seen, _)| seen.round() as u32).collect();
        assert_eq!((shown.len(), widths.len()), (6, 6), "{shown:?}");
        for (seen, from) in &shown {
            assert!((seen - from).abs() <= 1., "{seen} wide from {from}");
        }
    }

    const QUAY: &str = r#""type":"text","text":"![](quay.svg)""#;

    /// The sizes its SVG is kept drawn at.
    fn kept(board: &mut Board) -> usize {
        let kept = (board.handle).update(&mut board.cx, |view, _, _| view.drawn.svg_sizes());
        kept.expect("the board").len()
    }

    #[test]
    fn an_svg_at_six_widths_is_no_longer_drawn_once_nothing_moves() {
        let kinds = above_a_text("six-svg");
        rests_with_six_drawn(&mut six_widths(&kinds, QUAY));
    }

    #[test]
    fn a_diagram_at_six_widths_is_no_longer_drawn_once_nothing_moves() {
        let kinds = Kinds::new("six-diagram");
        let nodes = ["North quay", "South quay", "East quay", "West quay"];
        let nodes = nodes.map(|name| format!("{}[{name} and its lamps]", &name[..1]));
        let text = format!(r"```mermaid\nflowchart LR\n{}\n```", nodes.join(" --> "));
        let card = format!(r#""type":"text","text":"{text}""#);
        rests_with_six_drawn(&mut six_widths(&kinds, &card));
    }

    #[test]
    fn a_note_s_formula_at_six_widths_is_no_longer_drawn_once_nothing_moves() {
        let kinds = Kinds::new("six-formula");
        let sum = ["x"; 40].join("+");
        fs::write(kinds.folder.join("sum.md"), format!("$$\n{sum}\n$$\n")).unwrap();
        rests_with_six_drawn(&mut six_widths(&kinds, r#""type":"file","file":"sum.md""#));
    }

    /// The six shown, and the one just drawn.
    const MOST_KEPT: usize = 7;

    #[test]
    fn few_drawings_of_an_svg_are_kept_through_a_long_zoom() {
        let kinds = above_a_text("six-zoom");
        let mut board = six_widths(&kinds, QUAY);
        settles(&mut board, 60);
        for notches in [1., -1., 1.] {
            for _ in 0..26 {
                board.zoom(notches);
                settles(&mut board, 60);
                let kept = kept(&mut board);
                assert!(kept <= MOST_KEPT, "{kept} kept");
            }
        }
        board.seen_at(1.);
        rests_with_six_drawn(&mut board);
        assert_eq!(kept(&mut board), 6);
    }

    #[test]
    fn few_drawings_of_an_svg_are_kept_while_a_card_is_resized() {
        let kinds = above_a_text("six-resize");
        let mut board = six_widths(&kinds, QUAY);
        settles(&mut board, 60);
        let button = MouseButton::Left;
        // On the first card, which selects it, then on its corner.
        for at in [(140., 240.), (240., 260.)] {
            let position = point(px(at.0), px(at.1));
            board.send(MouseDownEvent {
                button,
                position,
                click_count: 1,
                ..MouseDownEvent::default()
            });
            if at.0 < 200. {
                board.send(MouseUpEvent {
                    button,
                    position,
                    click_count: 1,
                    ..MouseUpEvent::default()
                });
            }
            board.frame();
        }
        let before = MADE.get();
        for by in 10..50 {
            board.send(MouseMoveEvent {
                position: point(px(240. + by as f32), px(260.)),
                pressed_button: Some(button),
                // Off the grid: pixel by pixel.
                modifiers: Modifiers {
                    alt: true,
                    ..Modifiers::default()
                },
            });
            settles(&mut board, 60);
            let kept = kept(&mut board);
            assert!(kept <= MOST_KEPT, "{kept} kept");
        }
        // The pointer stays between two of the other widths.
        let made = MADE.get() - before;
        assert!(made >= 40, "{made} drawings made: the card is not resized");
        rests_with_six_drawn(&mut board);
        assert_eq!(kept(&mut board), 6);
    }

    #[test]
    fn an_image_in_a_card_is_as_sharp_as_its_file_at_every_zoom() {
        let kinds = above_a_text("sharp");
        let at = |image: &str, zoom: f32| {
            let mut board = opened_in(&kinds, &one_card(&format!("![]({image})"), 300, ""));
            // Seen small first: what was drawn then is not stretched.
            for zoom in [0.5, zoom] {
                board.seen_at(zoom);
                board.cx.run_until_parked();
            }
            board.written();
            let seen = wide(&mut board);
            assert_eq!(seen.len(), 1, "{image} at {zoom}: {seen:?}");
            seen[0]
        };
        for zoom in [0.5, 1., 2., 4.] {
            // An SVG: a pixel of its drawing for each of the screen's, two to one of the board's.
            let (seen, from) = at("chip.svg", zoom);
            assert!((seen - 200. * zoom).abs() <= 1., "{seen} wide at {zoom}");
            assert!((seen - from).abs() <= 1., "{seen} from {from} at {zoom}");
            // Any other: all the pixels it has.
            let (seen, from) = at("tall.png", zoom);
            assert!((seen - 400. * zoom).abs() <= 1., "{seen} wide at {zoom}");
            assert_eq!(from, 200., "at {zoom}");
        }
    }

    #[test]
    fn a_text_after_an_image_among_it_stays_after_it_at_every_zoom() {
        follows_its_image("among", r"oooo ![](chip.svg) vvvv vvvv", true);
    }

    #[test]
    fn a_text_under_an_image_that_cannot_be_opened_stays_under_it_at_every_zoom() {
        follows_its_image("under-torn", r"![](torn.png)\n\nvvvv vvvv", false);
        follows_its_image("under-gone", r"![](gone.png)\n\nvvvv vvvv", false);
    }

    #[test]
    fn a_text_under_an_animation_stays_under_it_at_every_zoom() {
        follows_its_image("under-pump", r"![](pump.gif)\n\nvvvv vvvv", true);
    }

    #[test]
    fn a_text_under_an_image_stays_under_it_through_a_zoom_out_and_back() {
        let kinds = above_a_text("under-slow");
        for image in ["chip.svg", "wide.svg"] {
            let text = format!(r"![]({image})\n\nvvvv vvvv");
            let mut board = opened_in(&kinds, &one_card(&text, 300, ""));
            let first = board.seen_at(1.);
            let mut far = Vec::new();
            for notches in [-1., 1.] {
                for _ in 0..26 {
                    board.zoom(notches);
                    let seen = board.written();
                    let apart = seen.apart(&first, 'v');
                    if apart > APART {
                        far.push(format!("{apart:.1} device pixels at {}", seen.camera.zoom));
                    }
                }
            }
            assert!(far.is_empty(), "{image}: {far:#?}");
        }
    }

    #[test]
    fn no_text_goes_as_the_board_zooms_out_and_back() {
        let kinds = Kinds::new("far-back");
        let mut board = kinds.open(false, (1600., 1000.));
        let all = KINDS.map(|(c, _)| c);
        let first = counted(&board.seen_at(1.), &all);
        let mut least = 1_f32;
        for notches in [-1., 1.] {
            for _ in 0..26 {
                board.zoom(notches);
                let seen = board.written();
                least = least.min(seen.camera.zoom);
                assert_eq!(counted(&seen, &all), first, "at {}", seen.camera.zoom);
            }
        }
        assert_eq!(least, super::MIN_ZOOM);
    }

    #[test]
    fn every_text_follows_its_card_through_a_slow_zoom_from_afar() {
        let kinds = Kinds::new("far-slow");
        let mut board = kinds.open(false, (1600., 1000.));
        let all = KINDS.map(|(c, _)| c);
        for from in [super::MIN_ZOOM, 0.25, 0.42] {
            let seen: Vec<_> = slowly(from).map(|zoom| board.seen_at(zoom)).collect();
            stays_on_its_card(&seen, &all, Detail::at(from));
        }
    }

    #[test]
    fn a_text_breaks_its_lines_at_the_least_zoom_as_at_its_own_size() {
        let mut broken = Vec::new();
        let table = "| z |\\n|---|\\n| ";
        for start in [
            "",
            "# ",
            "- ",
            "10. ",
            "> ",
            "> - ",
            "z<sub>z</sub> ",
            table,
        ] {
            // Sixteen cards, each a pixel wider than the one before: lines fill some of them.
            let card = |i: usize| {
                let c = char::from(b'a' + i as u8);
                let (text, x, y) = (words(c, 49), i % 4 * 270, i / 4 * 270);
                format!(
                    r#"{{"id":"{c}","type":"text","text":"{start}{text}","x":{x},"y":{y},"width":{},"height":250}}"#,
                    232 + i
                )
            };
            let cards: Vec<_> = (0..16).map(card).collect();
            let text = format!(r#"{{"nodes":[{}],"edges":[]}}"#, cards.join(","));
            let mut board = Board::new(&text, None, false, (1600., 1500.));
            let first = board.seen_at(1.);
            for zoom in [super::MIN_ZOOM, 0.19, 0.31, 0.45] {
                let seen = board.seen_at(zoom);
                for c in 'a'..='p' {
                    let before = first.lines(c);
                    let lines = seen.letters.get(&c).map(|_| seen.lines(c));
                    if lines.as_ref() != Some(&before) {
                        broken.push(format!(
                            "{start:?} {c} at {zoom}: {lines:?}, not {before:?}"
                        ));
                    }
                }
            }
        }
        assert!(broken.is_empty(), "{} {broken:#?}", broken.len());
    }

    /// GPUI keeps each glyph it drew for good: a slow zoom from end to end must meet few sizes.
    #[test]
    fn a_slow_zoom_out_draws_glyphs_of_few_sizes() {
        let kinds = Kinds::new("far-sizes");
        let mut board = kinds.open(false, (1600., 1000.));
        let (mut sizes, mut glyphs) = (std::collections::BTreeSet::new(), 0);
        let mut zoom = 1.;
        while zoom > super::MIN_ZOOM {
            ASKED.take();
            board.seen_at(zoom);
            let asked = ASKED.take();
            glyphs = asked.len();
            sizes.extend(asked.iter().map(|glyph| (glyph.size * 1024.) as u32));
            zoom *= 0.99;
        }
        assert!(glyphs > 200, "{glyphs} at {zoom}");
        // The largest, the heading's, is under 32 px: eight sizes to a pixel.
        let (least, most) = (sizes.first(), sizes.last());
        assert!(least > Some(&0) && most < Some(&(32 * 1024)), "{sizes:?}");
        assert!(sizes.len() <= 32 * 8, "{}", sizes.len());
    }

    #[test]
    fn every_text_of_an_embedded_canvas_follows_its_card_as_the_page_widens() {
        let kinds = Kinds::new("embedded");
        let all = KINDS.map(|(c, _)| c);
        let widths = slowly(900.);
        let seen: Vec<_> = widths
            .map(|width| kinds.open(true, (width, 1000.)).written())
            .collect();
        assert!(seen[12].camera.zoom > seen[0].camera.zoom * 1.05);
        stays_on_its_card(&seen, &all, Detail::Full);
    }

    /// The kinds of text that are typed on the board.
    const TYPED: [char; 4] = ['a', 'i', 'j', 'k'];

    /// Starts typing in the text of the kind `c`, on the card or the edge named after it.
    fn type_in(board: &mut Board, c: char) {
        board
            .handle
            .update(&mut board.cx, |view, window, cx| {
                let id = c.to_string();
                match c {
                    'a' => view.type_in(id, super::Caret::End, window, cx),
                    'i' => view.type_title(id, window, cx),
                    'j' => view.type_label(id, super::Caret::End, window, cx),
                    'k' => view.type_caption(id, super::Caret::End, window, cx),
                    _ => unreachable!(),
                }
                assert!(view.edits.typing.is_some());
            })
            .expect("the board");
    }

    #[test]
    fn a_text_being_typed_follows_its_card_through_a_slow_zoom() {
        let kinds = Kinds::new("typed");
        let mut far = Vec::new();
        for c in TYPED {
            let mut board = kinds.open(false, (1600., 1000.));
            type_in(&mut board, c);
            let seen: Vec<_> = slowly(1.).map(|zoom| board.seen_at(zoom)).collect();
            let apart = seen.iter().map(|w| w.apart(&seen[0], c));
            far.push((c, apart.fold(0., f32::max)));
        }
        assert!(far.iter().all(|(_, far)| *far <= APART), "{far:?}");
    }

    #[test]
    fn a_text_being_typed_has_the_size_and_the_lines_it_is_displayed_with() {
        // The card's text on two lines, the others' on one.
        let mut kinds = Kinds::new("displayed");
        let (short, long) = (words('a', 59), words('a', 119));
        kinds.text = kinds.text.replace(&short, &long);
        fs::write(kinds.folder.join("board.canvas"), &kinds.text).unwrap();
        for c in TYPED {
            let mut displayed = kinds.open(false, (1600., 1000.));
            let mut typed = kinds.open(false, (1600., 1000.));
            type_in(&mut typed, c);
            for zoom in [0.6, 1., 1.013, 1.029] {
                let (one, other) = (displayed.seen_at(zoom), typed.seen_at(zoom));
                assert_eq!(one.lines(c), other.lines(c), "{c} at {zoom}");
                let (one, other) = (one.spread(c), other.spread(c));
                for (a, b) in one.iter().zip(&other) {
                    let far = (a.0 - b.0).abs().max((a.1 - b.1).abs());
                    assert!(far <= 1., "{c} at {zoom}: {a:?}, typed {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_text_breaks_its_lines_alike_at_every_zoom() {
        // 20 characters to a line, with half a pixel to spare.
        let text = format!(
            r#"{{"nodes":[{{"id":"a","type":"text","text":"{}","x":0,"y":0,"width":200.5,"height":200}}],"edges":[]}}"#,
            words('a', 99)
        );
        let mut board = Board::new(&text, None, false, (1600., 1200.));
        let lines = board.seen_at(1.).lines('a');
        assert!(lines.len() > 3, "{lines:?}");
        let mut zoom = 0.5;
        while zoom < super::MAX_ZOOM {
            assert_eq!(board.seen_at(zoom).lines('a'), lines, "at {zoom}");
            zoom *= 1.013;
        }
    }

    #[test]
    fn a_line_that_fills_its_card_breaks_alike_at_every_zoom() {
        let mut broken = Vec::new();
        for start in ["", "# ", "- ", "10. ", "> ", "> - ", "z<sub>z</sub> "] {
            // Sixteen cards, each a pixel wider than the one before: lines fill some of them.
            let card = |i: usize| {
                let c = char::from(b'a' + i as u8);
                let (text, x, y) = (words(c, 49), i % 4 * 270, i / 4 * 270);
                format!(
                    r#"{{"id":"{c}","type":"text","text":"{start}{text}","x":{x},"y":{y},"width":{},"height":250}}"#,
                    232 + i
                )
            };
            let cards: Vec<_> = (0..16).map(card).collect();
            let text = format!(r#"{{"nodes":[{}],"edges":[]}}"#, cards.join(","));
            let mut board = Board::new(&text, None, false, (1600., 1500.));
            let first = board.seen_at(1.);
            for zoom in [0.6, 0.617, 0.83, 1.013, 1.029, 1.2, 1.24, 1.29] {
                let seen = board.seen_at(zoom);
                for c in 'a'..='p' {
                    let (lines, before) = (seen.lines(c), first.lines(c));
                    if lines != before {
                        broken.push(format!(
                            "{start:?} {c} at {zoom}: {lines:?}, not {before:?}"
                        ));
                    }
                }
            }
        }
        assert!(broken.is_empty(), "{} {broken:#?}", broken.len());
    }

    #[test]
    fn a_word_below_the_line_and_one_above_keep_their_heights() {
        let text = r#"{"nodes":[{"id":"a","type":"text","text":"a<sub>b</sub><sup>d</sup>","x":0,"y":0,"width":300,"height":100}],"edges":[]}"#;
        let mut board = Board::new(text, None, false, (1600., 1000.));
        for zoom in [0.6, 1., 1.24, 2.] {
            let seen = board.seen_at(zoom);
            let foot = |c: char| seen.letters[&c][0].1 / seen.scale;
            // A quarter of the text's size below, as much above: half of 16 px between them.
            let between = foot('b') - foot('d');
            assert!((between - 8. * zoom).abs() <= 1., "{between} at {zoom}");
        }
    }

    #[test]
    fn a_text_typed_in_a_card_its_lines_fill_breaks_as_displayed() {
        // 64 characters to a line, in a card with no room to spare, then a pixel, then two.
        let mut kinds = Kinds::new("filled");
        let (short, long) = (words('a', 59), words('a', 119));
        let text = kinds.text.replace(&short, &long);
        for width in 552..555 {
            let card = r#""x":0,"y":0,"width":"#;
            kinds.text = text.replace(&format!("{card}560"), &format!("{card}{width}"));
            fs::write(kinds.folder.join("board.canvas"), &kinds.text).unwrap();
            let mut displayed = kinds.open(false, (1600., 1000.));
            let mut typed = kinds.open(false, (1600., 1000.));
            type_in(&mut typed, 'a');
            let lines = displayed.seen_at(1.).lines('a');
            for zoom in [0.6, 0.83, 1., 1.013, 1.029, 1.2] {
                let (one, other) = (displayed.seen_at(zoom), typed.seen_at(zoom));
                assert_eq!(one.lines('a'), lines, "{width} at {zoom}");
                assert_eq!(other.lines('a'), lines, "{width} at {zoom}, typed");
            }
        }
    }

    /// A heading, a text of two lines and a list's item, each in a letter of its own.
    fn headed(marks: &str) -> String {
        let (a, b, d) = (words('a', 59), words('b', 119), words('d', 19));
        format!("{marks} {a}\n\n{b}\n\n- {d}")
    }

    /// A card holding `text`, on a board that displays it; and on one where it is typed in, the
    /// caret at its end.
    fn displayed_and_typed(kinds: &Kinds, text: &str) -> [Board; 2] {
        let text = text.replace('\n', "\\n");
        let card = format!(
            r#"{{"nodes":[{{"id":"a","type":"text","text":"{text}","x":0,"y":0,"width":560,"height":300}}],"edges":[]}}"#
        );
        fs::write(kinds.folder.join("board.canvas"), &card).unwrap();
        let displayed = opened_in(kinds, &card);
        let mut typed = opened_in(kinds, &card);
        type_in(&mut typed, 'a');
        [displayed, typed]
    }

    /// The sizes and the faces the letters `c` are drawn in, seen at `zoom`.
    fn faces_at(board: &mut Board, zoom: f32, c: char) -> Vec<(f32, usize)> {
        ASKED.take();
        board.seen_at(zoom);
        let asked = ASKED.take();
        let of = asked.iter().filter(|glyph| glyph.glyph.0 == u32::from(c));
        let mut faces: Vec<_> = of.map(|glyph| (glyph.size, glyph.font.0)).collect();
        faces.dedup();
        faces
    }

    /// Does `act` on the field typed in.
    fn in_field<R>(
        board: &mut Board,
        act: impl FnOnce(&mut LiveBlock, &mut Window, &mut Context<LiveBlock>) -> R,
    ) -> R {
        let done = board.handle.update(&mut board.cx, |view, window, cx| {
            let field = view.edits.typing.as_ref().expect("typing").field.clone();
            field.update(cx, |field, cx| act(field, window, cx))
        });
        done.expect("the board")
    }

    fn put_caret(board: &mut Board, at: usize) {
        in_field(board, |field, window, cx| field.enter_at(at, window, cx));
        board.frame();
    }

    fn caret(board: &mut Board) -> usize {
        in_field(board, |field, _, _| field.caret())
    }

    /// Where the `nth` letter `c` of `text` is in it.
    fn offset(text: &str, c: char, nth: usize) -> usize {
        text.match_indices(c).nth(nth).expect("the letter").0
    }

    /// The left of the `nth` letter `c` as `seen`, and the middle of its line, in device pixels.
    /// The foot of a letter of [`Letters`] is that far under it, whose descent is above its foot:
    /// a heading's, the letters `a`, is under its line.
    fn on_line(seen: &Written, c: char, nth: usize) -> (f32, f32) {
        let (x, foot) = seen.letters[&c][nth];
        let size = if c == 'a' { 16. * 1.85 } else { 16. };
        let under = size * (1.025 + 0.275) / 2. * seen.camera.zoom;
        (x, foot - under * seen.scale)
    }

    /// A point of the window on the `nth` letter `c`, as `seen`.
    fn on_letter(seen: &Written, c: char, nth: usize) -> gpui_kit::Point<Pixels> {
        let (x, middle) = on_line(seen, c, nth);
        point(
            px(x / seen.scale + 2. * seen.camera.zoom),
            px(middle / seen.scale),
        )
    }

    #[test]
    fn a_heading_typed_has_the_size_and_the_lines_it_is_displayed_with() {
        let kinds = Kinds::new("headings");
        for level in 1..=6 {
            let text = headed(&"#".repeat(level));
            let [mut displayed, mut typed] = displayed_and_typed(&kinds, &text);
            for zoom in [0.3, 0.73, 1., 1.013, 1.37, 2.] {
                let what = format!("level {level} at {zoom}");
                let faces = faces_at(&mut displayed, zoom, 'a');
                assert_eq!(faces.len(), 1, "{what}: {faces:?}");
                assert_eq!(faces_at(&mut typed, zoom, 'a'), faces, "{what}");
                let (one, other) = (displayed.written(), typed.written());
                for c in ['a', 'b', 'd'] {
                    assert_eq!(other.lines(c), one.lines(c), "{c}, {what}");
                }
                for c in ['a', 'b'] {
                    for (a, b) in one.spread(c).iter().zip(&other.spread(c)) {
                        let far = (a.0 - b.0).abs().max((a.1 - b.1).abs());
                        assert!(far <= 1., "{c}, {what}: {a:?}, typed {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_heading_keeps_its_size_and_its_lines_as_its_typing_ends() {
        let kinds = Kinds::new("headings-left");
        for zoom in [0.73, 1., 1.37] {
            let [_, mut board] = displayed_and_typed(&kinds, &headed("#"));
            let faces = faces_at(&mut board, zoom, 'a');
            let typed = board.written();
            (board.handle)
                .update(&mut board.cx, |view, _, cx| view.stop_typing(cx))
                .expect("the board");
            board.cx.run_until_parked();
            // The card stays selected, and the bar over it has an `a` of its own.
            (board.handle)
                .update(&mut board.cx, |view, _, _| view.edits.selected.clear())
                .expect("the board");
            // Its size is read as the board is drawn at another zoom.
            board.seen_at(1.1);
            assert_eq!(faces_at(&mut board, zoom, 'a'), faces, "at {zoom}");
            let displayed = board.written();
            assert_eq!(displayed.lines('a').len(), 2, "at {zoom}");
            assert_eq!(typed.lines('a'), displayed.lines('a'), "at {zoom}");
            // Nor does it move: it is the first of the card.
            let far = typed.apart(&displayed, 'a');
            assert!(far <= APART, "{far} at {zoom}");
        }
    }

    #[test]
    fn a_heading_being_typed_follows_its_card_through_a_slow_zoom() {
        let kinds = Kinds::new("headings-zoom");
        for from in [0.6, 1.] {
            let [_, mut board] = displayed_and_typed(&kinds, &headed("#"));
            let seen: Vec<_> = slowly(from).map(|zoom| board.seen_at(zoom)).collect();
            for c in ['a', 'b', 'd'] {
                let apart = seen.iter().map(|w| w.apart(&seen[0], c));
                let far = apart.fold(0., f32::max);
                assert!(far <= APART, "{c} from {from}: {far}");
            }
        }
    }

    #[test]
    fn what_touches_a_heading_typed_is_as_far_from_it_as_displayed() {
        let kinds = Kinds::new("headings-close");
        let (a, b, q, d) = (
            words('a', 19),
            words('b', 19),
            words('q', 19),
            words('d', 19),
        );
        let text = format!("# {a}\n{b}\n### {q}\n{d}");
        let [mut displayed, mut typed] = displayed_and_typed(&kinds, &text);
        for zoom in [0.73, 1., 1.37] {
            let (one, other) = (displayed.seen_at(zoom), typed.seen_at(zoom));
            // The caret is on the last line: no mark shows.
            for c in ['a', 'b', 'q', 'd'] {
                let far = other.apart(&one, c);
                assert!(far <= 2.5 * zoom.max(1.), "{c} at {zoom}: {far}");
            }
        }
    }

    #[test]
    fn a_heading_s_marks_show_at_its_size_while_the_caret_is_in_it() {
        let kinds = Kinds::new("headings-marks");
        let [_, mut typed] = displayed_and_typed(&kinds, &headed("##"));
        for zoom in [1., 1.37] {
            put_caret(&mut typed, 5);
            let faces = faces_at(&mut typed, zoom, '#');
            assert_eq!(faces.len(), 1, "{faces:?} at {zoom}");
            assert!((faces[0].0 - 24. * zoom).abs() <= 0.1, "{faces:?}");
            assert_eq!(faces_at(&mut typed, zoom * 1.01, '#').len(), 1);
            put_caret(&mut typed, headed("##").len());
            assert!(faces_at(&mut typed, zoom, '#').is_empty(), "at {zoom}");
        }
    }

    #[test]
    fn a_click_lands_on_the_letter_under_it_in_a_heading_and_in_a_text() {
        let kinds = Kinds::new("headings-click");
        let text = headed("#");
        for zoom in [0.73, 1., 1.37] {
            let [mut displayed, mut typed] = displayed_and_typed(&kinds, &text);
            for (c, nth) in [
                ('a', 0),
                ('a', 27),
                ('b', 3),
                ('a', 47),
                ('b', 80),
                ('d', 5),
            ] {
                put_caret(&mut typed, text.len());
                // In the heading, where the card displays the letter.
                let seen = match c {
                    'a' => displayed.seen_at(zoom),
                    _ => typed.seen_at(zoom),
                };
                typed.seen_at(zoom);
                click(&mut typed, on_letter(&seen, c, nth), Modifiers::default());
                let at = offset(&text, c, nth);
                let selected = in_field(&mut typed, |field, _, _| field.selection());
                assert_eq!(selected, at..at, "{c} {nth} at {zoom}");
                // And the caret is drawn there.
                let seen = typed.written();
                let place = on_line(&seen, c, nth);
                assert!(draws_a_caret(&mut typed, place), "{c} {nth} at {zoom}");
            }
        }
    }

    /// Whether a caret, two pixels wide, is painted at `x`, on the line whose middle is `middle`.
    fn draws_a_caret(board: &mut Board, (x, middle): (f32, f32)) -> bool {
        let drawn = board.handle.update(&mut board.cx, |_, window, _| {
            let scale = window.scale_factor();
            let scenes = scenes(window.painted_scene());
            let mut quads = scenes.iter().flat_map(|scene| &scene.quads);
            quads.any(|quad| {
                let (at, size) = (quad.bounds.origin, quad.bounds.size);
                (size.width.0 - 2. * scale).abs() <= 0.5
                    && (at.x.0 - x).abs() <= 1.5
                    && (at.y.0..at.y.0 + size.height.0).contains(&middle)
            })
        });
        drawn.expect("the board")
    }

    #[test]
    fn a_selection_goes_from_a_heading_to_a_text_and_back() {
        let kinds = Kinds::new("headings-select");
        let text = headed("#");
        for zoom in [1., 1.37] {
            let [mut displayed, mut typed] = displayed_and_typed(&kinds, &text);
            let (a, b) = (offset(&text, 'a', 24), offset(&text, 'b', 60));
            for down in [true, false] {
                put_caret(&mut typed, text.len());
                typed.seen_at(zoom);
                let button = MouseButton::Left;
                let from = match down {
                    true => on_letter(&displayed.seen_at(zoom), 'a', 24),
                    false => on_letter(&typed.written(), 'b', 60),
                };
                typed.send(MouseDownEvent {
                    button,
                    position: from,
                    click_count: 1,
                    ..MouseDownEvent::default()
                });
                // The heading's marks came with the caret.
                let seen = typed.written();
                let to = match down {
                    true => on_letter(&seen, 'b', 60),
                    false => on_letter(&seen, 'a', 24),
                };
                typed.send(MouseMoveEvent {
                    position: to,
                    pressed_button: Some(button),
                    ..MouseMoveEvent::default()
                });
                typed.send(MouseUpEvent {
                    button,
                    position: to,
                    click_count: 1,
                    ..MouseUpEvent::default()
                });
                let selected = in_field(&mut typed, |field, _, _| field.selection());
                assert_eq!(selected, a..b, "down: {down}, at {zoom}");
            }
        }
    }

    fn press_key(board: &mut Board, key: impl gpui_kit::Action) {
        let key = Box::new(key);
        (board.handle)
            .update(&mut board.cx, |_, window, cx| {
                window.dispatch_action(key, cx)
            })
            .expect("the board");
        board.cx.run_until_parked();
        board.frame();
    }

    #[test]
    fn up_and_down_go_through_each_line_of_a_heading_and_of_a_text() {
        let kinds = Kinds::new("headings-lines");
        let text = headed("#");
        let line = |at: usize| text[..at].matches('\n').count();
        for zoom in [0.73, 1., 1.37] {
            let [_, mut typed] = displayed_and_typed(&kinds, &text);
            put_caret(&mut typed, 10);
            let seen = typed.seen_at(zoom);
            let nth = text[..10].matches('a').count();
            let goal = seen.letters[&'a'][nth].0;
            let mut walk = |down: bool| {
                let mut lines = Vec::new();
                for _ in 0..6 {
                    let before = typed.written();
                    match down {
                        true => press_key(&mut typed, crate::live::Down),
                        false => press_key(&mut typed, crate::live::Up),
                    }
                    let at = caret(&mut typed);
                    lines.push(line(at));
                    let c = text[at..].chars().next().unwrap_or('\n');
                    if !c.is_ascii_lowercase() {
                        continue;
                    }
                    // On the letter that was there as the key was pressed: the marks that come
                    // with the caret then push it, onto the next line even.
                    let nth = text[..at].matches(c).count();
                    let far = (goal - before.letters[&c][nth].0) / before.scale / zoom;
                    assert!((-1.5..=14.8 + 1.5).contains(&far), "{c} {nth}: {far}");
                    let place = on_line(&typed.written(), c, nth);
                    assert!(draws_a_caret(&mut typed, place), "{c} {nth} at {zoom}");
                }
                (lines, caret(&mut typed))
            };
            assert_eq!(walk(true).0, [0, 1, 2, 2, 3, 4], "at {zoom}");
            assert_eq!(walk(false), (vec![3, 2, 2, 1, 0, 0], 10), "at {zoom}");
        }
    }

    #[test]
    fn up_and_down_go_on_under_the_same_letter_after_a_zoom() {
        let kinds = Kinds::new("headings-goal");
        let mut carets = Vec::new();
        for zoom in [1., 1.37] {
            let [_, mut typed] = displayed_and_typed(&kinds, &headed("#"));
            put_caret(&mut typed, 10);
            typed.seen_at(1.);
            press_key(&mut typed, crate::live::Down);
            typed.seen_at(zoom);
            for _ in 0..3 {
                press_key(&mut typed, crate::live::Down);
                carets.push(caret(&mut typed));
            }
        }
        assert_eq!(carets[..3], carets[3..]);
    }

    #[test]
    fn what_is_typed_in_a_heading_is_written_and_nothing_else_changes() {
        let kinds = Kinds::new("headings-written");
        let text = headed("#");
        let [_, mut typed] = displayed_and_typed(&kinds, &text);
        put_caret(&mut typed, 4);
        in_field(&mut typed, |field, window, cx| {
            field.replace_text_in_range(None, "z", window, cx)
        });
        (typed.handle)
            .update(&mut typed.cx, |view, _, cx| view.stop_typing(cx))
            .expect("the board");
        let path = kinds.folder.join("board.canvas");
        let expected = format!("{}z{}", &text[..4], &text[4..]);
        // Written on a thread of its own.
        let written = (0..200).any(|_| {
            typed.cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(20));
            let canvas = crate::canvas::Canvas::read(&fs::read_to_string(&path).unwrap());
            canvas.node("a").and_then(|node| node.text()) == Some(expected.as_str())
        });
        assert!(written, "{}", fs::read_to_string(&path).unwrap());
    }

    #[test]
    fn a_line_break_typed_in_a_card_is_written_and_read_as_one() {
        let kinds = Kinds::new("line-break");
        let [_, mut typed] = displayed_and_typed(&kinds, "First");
        press_key(&mut typed, crate::live::Newline);
        in_field(&mut typed, |field, window, cx| {
            field.replace_text_in_range(None, "Second", window, cx)
        });
        (typed.handle)
            .update(&mut typed.cx, |view, _, cx| view.stop_typing(cx))
            .expect("the board");
        let path = kinds.folder.join("board.canvas");
        // Written on a thread of its own.
        let written = (0..200).any(|_| {
            typed.cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(20));
            let canvas = crate::canvas::Canvas::read(&fs::read_to_string(&path).unwrap());
            canvas.node("a").and_then(|node| node.text()) == Some("First\\\nSecond")
        });
        assert!(written, "{}", fs::read_to_string(&path).unwrap());
        // The card is read again as its text is once written: two lines, the mark not shown.
        let read = typed.handle.update(&mut typed.cx, |view, _, _| {
            view.file.cards.iter().find_map(|card| match &card.kind {
                super::CardKind::Text(doc) => Some(crate::document::plain(&doc.blocks[0])),
                _ => None,
            })
        });
        let read = read.expect("the board");
        assert_eq!(read.as_deref(), Some("First\nSecond"));
    }

    #[test]
    fn a_title_a_label_and_a_caption_typed_keep_their_size_after_a_heading_s_marks() {
        let mut kinds = Kinds::new("headings-others");
        for (c, count) in [('i', 49), ('j', 29), ('k', 59)] {
            let words = words(c, count);
            kinds.text = kinds.text.replace(&words, &format!("# {words}"));
        }
        fs::write(kinds.folder.join("board.canvas"), &kinds.text).unwrap();
        for c in ['i', 'j', 'k'] {
            let mut displayed = kinds.open(false, (1600., 1000.));
            let mut typed = kinds.open(false, (1600., 1000.));
            type_in(&mut typed, c);
            for zoom in [0.73, 1., 1.37] {
                let faces = faces_at(&mut displayed, zoom, c);
                assert_eq!(faces.len(), 1, "{c} at {zoom}: {faces:?}");
                assert_eq!(faces_at(&mut typed, zoom, c), faces, "{c} at {zoom}");
            }
        }
    }

    #[test]
    fn every_text_is_the_same_once_the_gesture_ends_between_two_sizes() {
        let kinds = Kinds::new("rest");
        let mut board = kinds.open(false, (1600., 1000.));
        for zoom in [0.137, 0.433, 0.617, 1.013, 1.029] {
            let from = zoom / STEP;
            // The zoom is around the pointer: from afar, it would take the cards out of the board.
            let (x, y) = match zoom < 0.2 {
                true => (-POINTER.0 / from, -POINTER.1 / from),
                false => (-40., -40.),
            };
            board.look(Camera { x, y, zoom: from });
            board.frame();
            board.zoom(1.);
            let (moving, letters) = (board.frame(), board.written().letters);
            assert!(moving.gesturing);
            board.rest();
            let resting = board.frame();
            assert!(!resting.gesturing);
            assert_eq!(moving.detail, resting.detail, "at {zoom}");
            assert_eq!(letters, board.written().letters, "at {zoom}");
            assert!(KINDS.iter().all(|(c, _)| letters.contains_key(c)));
        }
    }

    /// Small cards, each text in a letter of its own: a line and two, alone then in a group, and a
    /// link; the group's title and an edge's label.
    const SMALL: [(char, &str); 7] = [
        ('a', "a line"),
        ('b', "two lines"),
        ('c', "a line in a group"),
        ('k', "two lines in a group"),
        ('g', "a link card"),
        ('v', "a group's title"),
        ('j', "an edge's label"),
    ];

    fn small_cards() -> String {
        format!(
            r#"{{"nodes":[
            {{"id":"v","type":"group","label":"{v}","x":0,"y":180,"width":760,"height":150}},
            {{"id":"a","type":"text","text":"{a}","x":0,"y":0,"width":300,"height":60}},
            {{"id":"b","type":"text","text":"{b}","x":500,"y":0,"width":300,"height":90}},
            {{"id":"c","type":"text","text":"{c}","x":30,"y":210,"width":300,"height":60}},
            {{"id":"k","type":"text","text":"{k}","x":400,"y":210,"width":300,"height":90}},
            {{"id":"g","type":"link","url":"https://{g}.gg/","x":0,"y":400,"width":300,"height":100}}
            ],"edges":[{{"id":"j","fromNode":"a","toNode":"b","label":"{j}"}}]}}"#,
            a = words('a', 19),
            b = words('b', 49),
            c = words('c', 19),
            k = words('k', 49),
            g = "g".repeat(8),
            v = words('v', 14),
            j = words('j', 9),
        )
    }

    /// Zooms out by `step` down to the least zoom, resting after each: what is then left on
    /// screen is what is drawn again with nothing changed, each text where its card has it.
    fn stays_once_at_rest(step: impl Fn(&mut Board)) {
        let mut board = Board::new(&small_cards(), None, false, (1600., 1000.));
        let first = board.seen_at(1.);
        let (mut moved, mut details) = (Vec::new(), Vec::new());
        let mut last = 1.;
        while last > super::MIN_ZOOM {
            step(&mut board);
            board.rest();
            let left = board.left_on_screen();
            let zoom = left.camera.zoom;
            assert!(zoom < last, "no further than {zoom}");
            last = zoom;
            let again = board.written();
            assert_eq!(left.camera, again.camera);
            details.push(left.detail);
            for (c, name) in SMALL {
                let (redrawn, far) = (left.apart(&again, c), left.apart(&first, c));
                if redrawn > 0. || far > APART {
                    moved.push(format!(
                        "{name} at {zoom:.3}: {redrawn:.1} device pixels from where it is drawn again, {far:.1} from its place"
                    ));
                }
            }
        }
        details.dedup();
        assert_eq!(details, [Detail::Full, Detail::Light]);
        assert!(moved.is_empty(), "{} {moved:#?}", moved.len());
    }

    #[test]
    fn every_text_stays_once_the_wheel_has_zoomed_out() {
        stays_once_at_rest(|board| board.zoom(-1.));
    }

    #[test]
    fn every_text_stays_once_a_pinch_has_zoomed_out() {
        stays_once_at_rest(|board| {
            board.send(PinchEvent {
                position: point(px(POINTER.0), px(POINTER.1)),
                delta: -0.037,
                modifiers: Modifiers::default(),
                phase: TouchPhase::Moved,
            });
        });
    }

    #[test]
    fn every_text_stays_once_a_key_has_zoomed_out() {
        stays_once_at_rest(|board| {
            let out = Some(1. / STEP);
            board
                .handle
                .update(&mut board.cx, |view, window, cx| {
                    view.zoom_key(out, window, cx)
                })
                .expect("the board");
        });
    }

    #[test]
    fn a_link_and_a_file_not_there_stay_once_a_zoom_out_rests_close_up() {
        // In a folder, the file is looked for, and is not there.
        let mut kinds = Kinds::new("missing");
        kinds.text = format!(
            r#"{{"nodes":[
            {{"id":"g","type":"link","url":"https://{g}.gg/","x":0,"y":200,"width":300,"height":100}},
            {{"id":"q","type":"file","file":"{q}.md","x":500,"y":200,"width":300,"height":100}}
            ],"edges":[]}}"#,
            g = "g".repeat(8),
            q = "q".repeat(8),
        );
        let mut board = kinds.open(false, (1600., 1000.));
        let first = board.seen_at(1.);
        // Its name, and that it is not there.
        assert_eq!(first.letters[&'q'].len(), 16);
        let mut moved = Vec::new();
        for _ in 0..7 {
            board.zoom(-1.);
            board.rest();
            let left = board.left_on_screen();
            let (again, zoom) = (board.written(), left.camera.zoom);
            assert_eq!((left.camera, left.detail), (again.camera, Detail::Full));
            for c in ['g', 'q'] {
                let (redrawn, far) = (left.apart(&again, c), left.apart(&first, c));
                if redrawn > 0. || far > APART {
                    moved.push(format!(
                        "{c} at {zoom:.3}: {redrawn:.1} device pixels from where it is drawn again, {far:.1} from its place"
                    ));
                }
            }
        }
        assert!(moved.is_empty(), "{} {moved:#?}", moved.len());
    }

    /// The middle of a glyph's ink from its origin, in device pixels; none without ink.
    type Middle = Option<[f32; 2]>;

    /// Glyphs drawn by the text system the window has, hinted as it draws them.
    struct Inks {
        fonts: Arc<dyn PlatformTextSystem>,
        known: std::collections::HashMap<RenderGlyphParams, Middle>,
    }

    impl Inks {
        /// Of `glyph`, `size` large on a screen of `scale`, `quarters` of a pixel right.
        fn middle(&mut self, glyph: &Asked, size: f32, scale: f32, quarters: u8) -> Middle {
            let params = RenderGlyphParams {
                font_id: glyph.font,
                glyph_id: glyph.glyph,
                font_size: px(size),
                subpixel_variant: point(quarters, 0),
                scale_factor: scale,
                is_emoji: false,
                subpixel_rendering: false,
                dilation: 0,
            };
            if let Some(middle) = self.known.get(&params) {
                return *middle;
            }
            let bounds = self.fonts.glyph_raster_bounds(&params).unwrap();
            let drawn = bounds.size.width.0 > 0 && bounds.size.height.0 > 0;
            let middle = drawn.then(|| {
                let (size, bytes) = self.fonts.rasterize_glyph(&params, bounds).unwrap();
                let (mut all, mut across, mut down) = (0., 0., 0.);
                for (i, ink) in bytes.iter().enumerate() {
                    let (ink, wide) = (f32::from(*ink) / 255., size.width.0 as usize);
                    all += ink;
                    across += ink * (bounds.origin.x.0 as f32 + (i % wide) as f32 + 0.5);
                    down += ink * (bounds.origin.y.0 as f32 + (i / wide) as f32 + 0.5);
                }
                [across / all, down / all]
            });
            self.known.insert(params, middle);
            middle
        }

        /// Where the middle of `glyph`'s ink is drawn, in device pixels: GPUI puts it on a
        /// quarter of a pixel across, and on a whole one down.
        fn drawn(&mut self, glyph: &Asked, scale: f32) -> Middle {
            let (x, y) = (glyph.at.0 * scale, glyph.at.1 * scale);
            let quarters = (x * 4.).round();
            let quarter = quarters.rem_euclid(4.);
            let ink = self.middle(glyph, glyph.size, scale, quarter as u8)?;
            Some([(quarters - quarter) / 4. + ink[0], y.round() + ink[1]])
        }
    }

    /// Each kind of text of the board, in the fonts it has.
    const HARBOUR: &str = r##"{"nodes":[
        {"id":"a","type":"text","x":0,"y":0,"width":290,"height":250,
         "text":"Harbour lamps, fixed\n\nquay number 7\n\n- pilot boat\n- white buoys"},
        {"id":"b","type":"text","x":310,"y":0,"width":290,"height":250,
         "text":"# Tides\n\nHigh at **noon**, low at six.\n\n> The lamps\n>\n> are lit"},
        {"id":"c","type":"text","x":620,"y":0,"width":290,"height":250,
         "text":"See `quay north`.\n\n```\nlamp 1\nlamp 2\nlamp 3\n```"},
        {"id":"d","type":"text","x":0,"y":330,"width":200,"height":110,
         "text":"The north quay is closed until the lamps are mended."},
        {"id":"e","type":"link","url":"https://harbour.example/tides","x":500,"y":330,"width":330,"height":110},
        {"id":"g","type":"group","label":"The north quay","x":0,"y":480,"width":400,"height":120}
    ],"edges":[{"id":"n","fromNode":"d","toNode":"e","label":"lights the way"}]}"##;

    /// Drawn by the fonts of the system, a letter leaves ink at the least zoom, however small.
    #[test]
    fn no_letter_vanishes_at_the_least_zoom() {
        let fonts = gpui_kit::platform::current_platform(true).text_system();
        let mut inks = Inks {
            fonts: fonts.clone(),
            known: Default::default(),
        };
        let mut board = Board::with(fonts, HARBOUR, None, false, (1600., 1400.));
        for scale in [1., 2.] {
            let handle = board.handle.into();
            (board.cx)
                .update_window(handle, |_, window, _| window.set_scale_factor(scale))
                .expect("the window");
            let mut asked = |zoom: f32| {
                board.seen_at(zoom);
                ASKED.take();
                board.seen_at(zoom);
                ASKED.take()
            };
            let (first, far) = (asked(1.), asked(super::MIN_ZOOM));
            assert!(first.len() > 200, "{}", first.len());
            assert_eq!(far.len(), first.len());
            for glyph in &far {
                // A space has none, at any size.
                if inks.middle(glyph, 512., 1., 0).is_none() {
                    continue;
                }
                let ink = inks.drawn(glyph, scale);
                let seen = ink.is_some_and(|at| at.iter().all(|at| at.is_finite()));
                assert!(
                    seen,
                    "{:?}, {} px, at scale {scale}",
                    glyph.glyph, glyph.size
                );
            }
        }
    }

    /// A letter is where its card has it through a slow zoom, but for what GPUI draws it on: a
    /// quarter of a pixel across, half a pixel down, and hinting, which moves its ink by as much
    /// again. Where GPUI's layout put it, it was up to 6.4 px off across and 4.8 px down.
    #[test]
    fn every_letter_stays_at_its_place_through_a_slow_zoom() {
        // On a screen of that scale, how far across and down, in its pixels: what the grid and
        // hinting were measured to leave (0.47 and 1.16, then 0.74 and 1.19), and a tenth more.
        const BOUNDS: [(f32, [f32; 2]); 2] = [(1., [0.55, 1.3]), (2., [0.85, 1.35])];
        /// As large as hinting is lost in it.
        const LARGE: f32 = 512.;
        let fonts = gpui_kit::platform::current_platform(true).text_system();
        let mut inks = Inks {
            fonts: fonts.clone(),
            known: Default::default(),
        };
        let mut far = Vec::new();
        for (scale, bounds) in BOUNDS {
            let mut board = Board::with(fonts.clone(), HARBOUR, None, false, (1600., 1400.));
            let handle = board.handle.into();
            (board.cx)
                .update_window(handle, |_, window, _| window.set_scale_factor(scale))
                .expect("the window");
            let mut asked = |camera: Camera| {
                board.look(camera);
                board.frame();
                ASKED.take();
                board.frame();
                ASKED.take()
            };
            let rest = Camera {
                x: -40.,
                y: -40.,
                zoom: 1.,
            };
            let first = asked(rest);
            assert!(first.len() > 200, "{}", first.len());
            for from in [0.6, 1., 1.5] {
                let mut worst = [0_f32; 2];
                for frame in 0..32 {
                    let zoom = from * (1. + frame as f32 * 0.0025);
                    let camera = Camera {
                        x: 200. - 333. / zoom,
                        y: 150. - 271. / zoom,
                        zoom,
                    };
                    let seen = asked(camera);
                    assert_eq!(seen.len(), first.len(), "at {zoom}");
                    for (glyph, there) in seen.iter().zip(&first) {
                        assert_eq!(glyph.glyph, there.glyph, "at {zoom}");
                        let Some(drawn) = inks.drawn(glyph, scale) else {
                            continue;
                        };
                        let middle = inks.middle(glyph, LARGE, 1., 0).expect("its ink");
                        let place = [
                            there.at.0 + rest.x - camera.x,
                            there.at.1 + rest.y - camera.y,
                        ];
                        for axis in 0..2 {
                            let ink = middle[axis] / LARGE * there.size;
                            let exact = (place[axis] + ink) * zoom * scale;
                            worst[axis] = worst[axis].max((drawn[axis] - exact).abs());
                        }
                    }
                }
                let [across, down] = worst;
                eprintln!("scale {scale}, from {from}: {across:.2} across, {down:.2} down");
                if across > bounds[0] || down > bounds[1] {
                    far.push(format!(
                        "scale {scale}, from {from}: {across:.2} px across, {down:.2} down"
                    ));
                }
            }
        }
        assert!(far.is_empty(), "{far:#?}");
    }
}

/// The labels of the edges, as a frame of the board draws them. A character of the test
/// platform's text is 0.6 times its size wide: 9.6 at zoom 1, a line 22.4 high.
#[cfg(test)]
mod label_tests {
    use super::{Area, Camera, CanvasFile, CanvasView, LABEL_MIN, Typed};
    use crate::config::Config;
    use crate::icons::Assets;
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{
        AppContext as _, HeadlessAppContext, MouseDownEvent, NoopTextSystem, Pixels, Point,
        WeakEntity, WindowHandle, point, px, size,
    };
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const CHAR: f32 = 9.6;
    const LINE: f32 = 22.4;
    /// 232.8 wide on one line, its box's padding included; its longest word, 60.
    const TEXT: &str = "feeds the pump at night";

    /// Two cards 200 by 100, the second at (`x`, `y`), and the edge between them labelled `text`.
    fn joined(x: f32, y: f32, text: &str) -> String {
        format!(
            r##"{{"nodes":[
                {{"id":"a","type":"text","text":"Tank","x":0,"y":0,"width":200,"height":100}},
                {{"id":"b","type":"text","text":"Pump","x":{x},"y":{y},"width":200,"height":100}}
            ],"edges":[{{"id":"e","fromNode":"a","toNode":"b","label":"{text}"}}]}}"##
        )
    }

    /// A board in a window of its own.
    struct Drawn {
        cx: HeadlessAppContext,
        handle: WindowHandle<CanvasView>,
        /// Of its own, holding the canvas: one is typed in only on disk.
        folder: PathBuf,
    }

    impl Drop for Drawn {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    /// What a frame drew of the label, and of the cards.
    struct Frame {
        text: String,
        raised: bool,
        /// Its box, in the canvas's pixels.
        at: Area,
        cards: Vec<Area>,
        /// The orders its box and the cards were painted in: the greater is over the other.
        order: u32,
        under: u32,
        zoom: f32,
    }

    impl Drawn {
        fn new(board: &str, embedded: bool) -> Self {
            static MADE: AtomicUsize = AtomicUsize::new(0);
            let made = MADE.fetch_add(1, Ordering::Relaxed);
            let folder = format!("rature-label-{}-{made}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            fs::create_dir_all(&folder).unwrap();
            let path = folder.join("board.canvas");
            fs::write(&path, board).unwrap();
            let mut cx =
                HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), Arc::new(Assets));
            cx.allow_parking();
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_global(Config::default());
                cx.set_reduce_motion(true);
            });
            let file = Arc::new(CanvasFile::read(board, "#000000", None).expect("a canvas"));
            let handle = cx
                .open_window(size(px(1600.), px(1200.)), |_, cx| {
                    let reader = WeakEntity::new_invalid();
                    cx.new(|cx| match embedded {
                        true => CanvasView::embedded(file, path, reader, cx),
                        false => CanvasView::new(file, None, path, reader, cx),
                    })
                })
                .expect("a window");
            let mut drawn = Self { cx, handle, folder };
            drawn.render();
            drawn
        }

        fn render(&mut self) {
            for _ in 0..2 {
                self.cx
                    .update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
                    .expect("the window");
                self.cx.run_until_parked();
            }
        }

        /// Seen at `zoom`, the first card's corner 100 from the window's.
        fn at(&mut self, zoom: f32) -> Frame {
            self.handle
                .update(&mut self.cx, |view, _, cx| {
                    let from = -100. / zoom;
                    view.camera = Some(Camera {
                        x: from,
                        y: from,
                        zoom,
                    });
                    cx.notify();
                })
                .expect("the board");
            self.render();
            self.frame()
        }

        fn frame(&mut self) -> Frame {
            self.handle
                .update(&mut self.cx, |view, window, _| {
                    let camera = view.camera().expect("no camera");
                    let labels = view.labels.borrow();
                    let [label] = &labels[..] else {
                        panic!("{} labels", labels.len());
                    };
                    let on_screen = Area {
                        x: label.at.origin.x.into(),
                        y: label.at.origin.y.into(),
                        width: label.at.size.width.into(),
                        height: label.at.size.height.into(),
                    };
                    let (scale, scene) = (window.scale_factor(), window.painted_scene());
                    // The quads painted at a place of the window, to the pixel.
                    let orders = |place: Area| -> Vec<u32> {
                        let near = |at: f32, wanted: f32| (at - wanted * scale).abs() < 2.;
                        let there = scene.quads.iter().filter(|quad| {
                            let (origin, size) = (quad.bounds.origin, quad.bounds.size);
                            near(origin.x.0, place.x)
                                && near(origin.y.0, place.y)
                                && near(size.width.0, place.width)
                                && near(size.height.0, place.height)
                        });
                        there.map(|quad| quad.order).collect()
                    };
                    let cards: Vec<Area> = view.file.cards.iter().map(|card| card.area).collect();
                    let under = cards
                        .iter()
                        .flat_map(|card| orders(camera.on_screen(*card)));
                    let (x, y) = camera.to_canvas(on_screen.x, on_screen.y);
                    Frame {
                        text: label.text.clone(),
                        raised: label.raised,
                        at: Area {
                            x,
                            y,
                            width: on_screen.width / camera.zoom,
                            height: on_screen.height / camera.zoom,
                        },
                        order: orders(on_screen).into_iter().min().expect("no box"),
                        under: under.max().expect("no card"),
                        cards,
                        zoom: camera.zoom,
                    }
                })
                .expect("the board")
        }

        /// A press at the canvas's point (`x`, `y`), the `clicks`th there.
        fn press(&mut self, x: f32, y: f32, clicks: usize) {
            self.handle
                .update(&mut self.cx, |view, window, cx| {
                    let event = MouseDownEvent {
                        position: on_window(view, x, y),
                        click_count: clicks,
                        ..MouseDownEvent::default()
                    };
                    view.press(&event, window, cx);
                })
                .expect("the board");
            self.render();
        }
    }

    /// The canvas's point (`x`, `y`) in the window, which the board fills.
    fn on_window(view: &CanvasView, x: f32, y: f32) -> Point<Pixels> {
        let (x, y) = view.camera().expect("no camera").to_screen(x, y);
        point(px(x), px(y))
    }

    impl Frame {
        /// The lines its box is high enough for.
        fn lines(&self) -> usize {
            ((self.at.height - 4.) / LINE).round() as usize
        }

        /// Whether a card has any of its box, a pixel of the screen aside.
        fn over_a_card(&self) -> bool {
            let (at, hair) = (self.at, 1. / self.zoom);
            self.cards.iter().any(|card| {
                at.x + hair < card.x + card.width
                    && card.x + hair < at.x + at.width
                    && at.y + hair < card.y + card.height
                    && card.y + hair < at.y + at.height
            })
        }

        /// Whether its box is `width` by `height` with its middle at (`x`, `y`), to a pixel.
        fn is_at(&self, (x, y): (f32, f32), width: f32, height: f32) -> bool {
            let near = |a: f32, b: f32| (a - b).abs() <= 1.;
            near(self.at.x + self.at.width / 2., x)
                && near(self.at.y + self.at.height / 2., y)
                && near(self.at.width, width)
                && near(self.at.height, height)
        }
    }

    /// The middle of the edge of `board`.
    fn middle(board: &str) -> (f32, f32) {
        let file = CanvasFile::read(board, "#000000", None).expect("a canvas");
        let middle = file.edges[0].line.middle();
        (middle.x, middle.y)
    }

    #[test]
    fn a_label_wider_than_the_gap_takes_several_lines_within_it() {
        for embedded in [false, true] {
            let mut board = Drawn::new(&joined(300., 0., TEXT), embedded);
            let frame = if embedded {
                board.frame()
            } else {
                board.at(1.)
            };
            assert_eq!(frame.text, "feeds the\npump at\nnight", "{embedded}");
            assert_eq!(frame.lines(), 3, "{embedded}");
            assert!(!frame.over_a_card(), "{embedded}: {:?}", frame.at);
            assert!(!frame.raised, "{embedded}");
        }
    }

    #[test]
    fn a_label_with_a_word_wider_than_the_gap_is_drawn_whole_above_the_cards() {
        for embedded in [false, true] {
            let mut board = Drawn::new(&joined(240., 0., TEXT), embedded);
            let frame = if embedded {
                board.frame()
            } else {
                board.at(1.)
            };
            assert_eq!(frame.text, TEXT, "{embedded}");
            let whole = TEXT.len() as f32 * CHAR + 12.;
            assert!(
                (frame.at.width - whole).abs() <= 1.,
                "{embedded}: {:?}",
                frame.at
            );
            assert!(frame.over_a_card(), "{embedded}: {:?}", frame.at);
            assert!(frame.order > frame.under, "{embedded}: under a card");
        }
    }

    #[test]
    fn a_label_with_room_keeps_its_lines_and_its_place() {
        let one = (TEXT.len() as f32 * CHAR + 12., LINE + 4.);
        // Broken by GPUI at its widest, 260 with its padding, its box as wide.
        let long = "the old tank feeds the pump at night only";
        let broken = "the old tank feeds the \npump at night only";
        // Side by side, one above the other, and along a curve.
        for (x, y, text, lines, (width, height)) in [
            (500., 0., TEXT, TEXT, one),
            (500., 0., long, broken, (260., 2. * LINE + 4.)),
            (0., 220., TEXT, TEXT, one),
            (500., 300., TEXT, TEXT, one),
        ] {
            let board = joined(x, y, text);
            let frame = Drawn::new(&board, false).at(1.);
            assert_eq!(frame.text, lines, "{x}, {y}");
            assert!(
                frame.is_at(middle(&board), width, height),
                "{x}, {y}: {:?}",
                frame.at
            );
            assert!(!frame.raised && !frame.over_a_card(), "{x}, {y}");
        }
    }

    #[test]
    fn a_label_breaks_its_lines_alike_at_every_zoom() {
        // Wrapped to the gap, and above the cards.
        for (x, lines) in [(300., 3), (240., 1)] {
            let mut board = Drawn::new(&joined(x, 0., TEXT), false);
            let one = board.at(1.);
            assert_eq!(one.lines(), lines);
            for zoom in [0.5, 0.9, 0.913, 1.013, 1.029, 2.] {
                let frame = board.at(zoom);
                assert_eq!(frame.text, one.text, "{zoom}");
                assert_eq!(frame.lines(), lines, "{zoom}");
                assert_eq!(frame.raised, one.raised, "{zoom}");
                let middle = |at: Area| at.x + at.width / 2.;
                let moved = (middle(frame.at) - middle(one.at)).abs() * zoom;
                assert!(moved <= 1.5, "{zoom}: {moved}");
            }
        }
    }

    #[test]
    fn a_label_above_the_cards_is_hovered_clicked_and_typed_there() {
        let mut board = Drawn::new(&joined(240., 0., TEXT), false);
        let label = board.at(1.).at;
        // On its end that lies over the first card, away from the handles of its side.
        let (x, y) = (label.x + 20., label.y + label.height / 2.);
        assert!(x < 180., "{label:?}");
        board
            .handle
            .update(&mut board.cx, |view, _, cx| {
                let at = on_window(view, x, y);
                assert_eq!(view.edge_under(at, cx), Some(0));
                assert_eq!(view.card_under(at, cx), None);
                // Beside it, the card.
                let at = on_window(view, x, label.y - 10.);
                assert_eq!(view.edge_under(at, cx), None);
                assert_eq!(view.card_under(at, cx).as_deref(), Some("a"));
            })
            .expect("the board");
        board.press(x, y, 1);
        board
            .handle
            .update(&mut board.cx, |view, _, _| {
                assert_eq!(view.edits.edge.as_deref(), Some("e"));
                assert!(view.edits.selected.is_empty());
            })
            .expect("the board");
        board.press(x, y, 2);
        let typed = |board: &mut Drawn| {
            let typing = |view: &mut CanvasView| {
                let typing = view.edits.typing.as_ref()?;
                Some((typing.what, typing.id.clone()))
            };
            let typing = board
                .handle
                .update(&mut board.cx, |view, _, _| typing(view));
            typing.expect("the board")
        };
        assert_eq!(typed(&mut board), Some((Typed::Label, "e".to_string())));
        // Its field is where it was, above the cards; a press in it stays in it.
        let field = board.frame();
        assert!(field.raised && field.order > field.under);
        assert!(
            field.at.width >= LABEL_MIN && field.at.contains(x, y),
            "{:?}",
            field.at
        );
        board.press(x, y, 1);
        assert_eq!(typed(&mut board), Some((Typed::Label, "e".to_string())));
    }
}

#[cfg(test)]
mod link_tests {
    use super::{CanvasFile, CanvasView, CardKind, followed, new_click, opens_card};
    use crate::canvas_files::{self, Preview};
    use crate::document::{Block, Document, Inline};
    use crate::render::{self, Host};
    use gpui_kit::{CursorStyle, Modifiers, point, px};
    use std::fs;
    use std::ops::Range;
    use std::path::{Path, PathBuf};

    /// A card's own cursor, where no link asks for another: it sets none, and the board's shows,
    /// the arrow.
    const CARD: CursorStyle = CursorStyle::Arrow;

    const TEXT: &str = r##"{"nodes":[
        {"id":"a","type":"text","text":"See [the plan](plan.md), or [the pump](gone.md).",
         "x":0,"y":0,"width":300,"height":100}
    ],"edges":[]}"##;

    fn ctrl() -> Modifiers {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("rature-view-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("plan.md"), "# Plan\n").unwrap();
        folder
    }

    /// The ranges a click follows a link from in the first paragraph of `doc`, as it is laid
    /// out, and whether each of those links is broken.
    fn links(doc: &Document) -> (Vec<Range<usize>>, Vec<bool>) {
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("not a paragraph")
        };
        let broken = inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Text(_, marks) if marks.link.is_some() => Some(marks.broken),
                _ => None,
            })
            .collect();
        (render::link_ranges_of(inlines), broken)
    }

    /// The cursor over the character `ix` of a card's paragraph whose links are `links`, with
    /// `modifiers` held: the hand its link layer asks for, else the card's own.
    fn over(links: &[Range<usize>], ix: usize, modifiers: Modifiers) -> CursorStyle {
        let shown = render::hand_at(modifiers, true, || render::link_under(links, ix).is_some());
        render::link_cursor(shown, modifiers).unwrap_or(CARD)
    }

    /// The links of the text card of `TEXT`, its links checked from `folder`.
    fn card_links(folder: &Path) -> (Vec<Range<usize>>, Vec<bool>) {
        let file = CanvasFile::read(TEXT, "#000000", Some(folder)).unwrap();
        let CardKind::Text(doc) = &file.cards[0].kind else {
            panic!("not a text card")
        };
        links(doc)
    }

    #[test]
    fn a_card_s_link_shows_the_hand_only_while_ctrl_is_held_broken_or_not() {
        let folder = folder("card-link");
        let (links, broken) = card_links(&folder);
        let _ = fs::remove_dir_all(&folder);
        // "See the plan, or the pump.": the second leads nowhere.
        assert_eq!(links, [4..12, 17..25]);
        assert_eq!(broken, [false, true]);
        for link in &links {
            let ix = link.start + 1;
            assert_eq!(over(&links, ix, Modifiers::default()), CARD, "{link:?}");
            assert_ne!(
                over(&links, ix, Modifiers::default()),
                CursorStyle::PointingHand
            );
            assert_eq!(over(&links, ix, ctrl()), CursorStyle::PointingHand);
        }
        // Beside the links, Ctrl changes nothing.
        assert_eq!(over(&links, 1, ctrl()), CARD);
        assert_eq!(over(&links, 13, ctrl()), CARD);
    }

    #[test]
    fn ctrl_pressed_or_let_go_over_a_card_s_link_changes_the_cursor_at_once() {
        let folder = folder("card-ctrl");
        let (links, _) = card_links(&folder);
        let _ = fs::remove_dir_all(&folder);
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        // The pointer still on "the plan": only the modifiers change, and the window is drawn
        // again, the cursor chosen again, when Ctrl does.
        let mut painted = false;
        let mut cursor = over(&links, 5, Modifiers::default());
        assert_eq!(cursor, CARD);
        let held = [
            (ctrl(), CursorStyle::PointingHand),
            (Modifiers::default(), CARD),
            (shift, CARD),
            (ctrl(), CursorStyle::PointingHand),
        ];
        for (modifiers, expected) in held {
            if render::redraws(painted, modifiers) {
                painted = modifiers.secondary();
                cursor = over(&links, 5, modifiers);
            }
            assert_eq!(cursor, expected, "{modifiers:?}");
        }
    }

    #[test]
    fn an_image_in_a_card_shows_the_arrow_and_the_hand_only_while_ctrl_is_held() {
        // A click on a card selects it: no text cursor of the reader's over its image.
        let layer = |modifiers| render::image_layer_cursor(CanvasView::CLICK_EDITS, modifiers);
        assert_eq!(
            layer(Modifiers::default()).unwrap_or(CARD),
            CursorStyle::Arrow
        );
        assert_eq!(layer(ctrl()), Some(CursorStyle::PointingHand));
        // The hand only where a Ctrl-click follows the image, as it does on a card.
        assert_eq!(
            followed(Some("pump.png".into()), ctrl()).as_deref(),
            Some("pump.png")
        );
        let at = point(px(30.), px(40.));
        render::note_press(ctrl(), true, at, || true);
        assert!(render::link_pressed(at));
        assert!(!opens_card(false, true, true));
    }

    #[test]
    fn a_ctrl_click_on_a_link_of_a_file_card_s_preview_follows_the_link() {
        let folder = folder("card-preview");
        let note = folder.join("note.md");
        fs::write(&note, "See [the plan](plan.md) first.\n").unwrap();
        let preview = canvas_files::read(&note, "#000000");
        let _ = fs::remove_dir_all(&folder);
        let Preview::Markdown(doc) = preview else {
            panic!("not read as Markdown")
        };
        let (links, broken) = links(&doc);
        assert_eq!(links, [Range { start: 4, end: 12 }]);
        assert_eq!(broken, [false]);
        // Ctrl over the link: the hand, as on a text card.
        assert_eq!(over(&links, 5, ctrl()), CursorStyle::PointingHand);
        // The press, Ctrl held, on the link: its layer notes it before the board handles it,
        // and the board does not open the card's file.
        let at = point(px(52.), px(18.));
        render::note_press(ctrl(), true, at, || render::link_under(&links, 5).is_some());
        let on_link = render::link_pressed(at);
        assert!(on_link);
        assert!(!opens_card(false, true, on_link));
        // The click that follows: the link it fell on, followed.
        assert_eq!(
            followed(Some("plan.md".into()), ctrl()).as_deref(),
            Some("plan.md")
        );
        // Beside the link, the Ctrl-press opens the card's file, as a double click does.
        render::note_press(ctrl(), true, at, || render::link_under(&links, 1).is_some());
        let on_link = render::link_pressed(at);
        assert!(!on_link);
        assert!(opens_card(false, true, on_link));
        assert!(opens_card(true, false, false));
        // A plain click on the link follows nothing, nor a plain one beside it.
        assert_eq!(followed(Some("plan.md".into()), Modifiers::default()), None);
        assert!(!opens_card(false, false, false));
        assert_eq!(followed(None, ctrl()), None);
    }

    #[test]
    fn a_link_of_a_deleted_card_s_ghost_is_never_followed_by_a_later_click() {
        // A Ctrl-click on a link of a ghost's text: the link is noted, and no card's click
        // takes it.
        let mut clicked = Some("gone.md".to_string());
        // The next Ctrl-click, on a text card off any link: its press drops the link, its
        // click follows nothing.
        new_click(&mut clicked);
        assert_eq!(followed(clicked.take(), ctrl()), None);
        // A Ctrl-click on a card's own link still follows it: noted after the press.
        new_click(&mut clicked);
        clicked = Some("plan.md".to_string());
        assert_eq!(followed(clicked.take(), ctrl()).as_deref(), Some("plan.md"));

        // The board goes through these steps: no test here builds a window, so its source is
        // held to them. A press drops the link first, a link's click notes it, a text card's
        // click follows it only with Ctrl.
        let source = include_str!("canvas_view.rs");
        let body = |head: &str| {
            let start = source.find(head).expect(head);
            let rest = &source[start + head.len()..];
            &rest[..rest.find("\n    fn ").unwrap_or(rest.len())]
        };
        let press = body("    fn press(&mut self, event: &MouseDownEvent,");
        let dropped = press
            .find("new_click(&mut self.clicked_link);")
            .expect("a press drops the link");
        assert!(press.find("return").is_none_or(|ret| dropped < ret));
        assert!(
            body("    fn link_clicked(&mut self, link: String) {")
                .contains("self.clicked_link = Some(link);")
        );
        assert!(
            body("    fn click_markdown(&mut self,")
                .contains("followed(self.clicked_link.take(), event.modifiers())")
        );
    }
}

/// What a canvas's cards show of files out of its vault, or without one of the folder shown, on
/// GPUI's test platform: refused, neither read nor watched.
#[cfg(test)]
mod bounds_tests {
    use super::{CanvasFile, CanvasView, CardKind};
    use crate::canvas_files::Preview;
    use crate::config::Config;
    use crate::document::{self, Block, Document, Draw};
    use crate::embed::Embedded;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{AppContext as _, Entity, TestAppContext, WeakEntity};
    use std::collections::HashSet;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    const INK: &str = "#000000";

    /// An image, whatever its name: it is drawn by its content.
    const PICTURE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#;

    /// Cards and backgrounds that lead out of the garden, by a link to a file, through a link to
    /// a folder and by their path, there or not; and those that stay in it, by a link too.
    const BOARD: &str = r##"{"nodes":[
        {"id":"g-leak","type":"group","background":"back.png","x":0,"y":0,"width":90,"height":90},
        {"id":"g-near","type":"group","background":"front.png","x":100,"y":0,"width":90,"height":90},
        {"id":"f-leak","type":"file","file":"leak.png","x":0,"y":100,"width":90,"height":90},
        {"id":"f-away","type":"file","file":"away/a.md","x":100,"y":100,"width":90,"height":90},
        {"id":"f-up","type":"file","file":"../private/a.md","x":200,"y":100,"width":90,"height":90},
        {"id":"f-gone","type":"file","file":"away/gone.md","x":300,"y":100,"width":90,"height":90},
        {"id":"f-near","type":"file","file":"near.png","x":400,"y":100,"width":90,"height":90},
        {"id":"f-in","type":"file","file":"plans/a.md","x":500,"y":100,"width":90,"height":90},
        {"id":"t-out","type":"text","text":"![](../outside.png)","x":0,"y":200,"width":90,"height":90},
        {"id":"t-leak","type":"text","text":"![](leak.png)","x":100,"y":200,"width":90,"height":90},
        {"id":"t-near","type":"text","text":"![](near.png)","x":200,"y":200,"width":90,"height":90}
    ],"edges":[]}"##;

    /// A folder of its own, removed after the test: `garden/`, a vault or not, with `BOARD` as
    /// `board.canvas`, embedded by `page.md`; beside it, `private/` and `outside.png`.
    struct Place(PathBuf);

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Place {
        fn new(name: &str, vault: bool) -> Self {
            let folder = format!("rature-bounds-{name}-{vault}-{}", std::process::id());
            let top = std::env::temp_dir().join(folder);
            let _ = fs::remove_dir_all(&top);
            let (garden, private) = (top.join("garden"), top.join("private"));
            for folder in [&garden.join("plans"), &private] {
                fs::create_dir_all(folder).unwrap();
                fs::write(folder.join("a.md"), "# A\n").unwrap();
                fs::write(folder.join("a.png"), PICTURE).unwrap();
            }
            if vault {
                fs::create_dir_all(garden.join(".obsidian")).unwrap();
            }
            fs::write(top.join("outside.png"), PICTURE).unwrap();
            for (file, link) in [
                (private.join("a.png"), "leak.png"),
                (private.join("a.png"), "back.png"),
                (private.clone(), "away"),
                (garden.join("plans/a.png"), "near.png"),
                (garden.join("plans/a.png"), "front.png"),
            ] {
                symlink(file, garden.join(link)).unwrap();
            }
            fs::write(garden.join("board.canvas"), BOARD).unwrap();
            fs::write(garden.join("page.md"), "![[board.canvas]]\n").unwrap();
            Self(top)
        }

        fn garden(&self) -> PathBuf {
            self.0.join("garden")
        }

        /// The canvas, as the reader reads it with `garden` shown.
        fn canvas(&self) -> Arc<CanvasFile> {
            let garden = self.garden();
            let file = CanvasFile::read_beside(BOARD, INK, Some(&garden), Some(&garden));
            Arc::new(file.expect("a canvas"))
        }

        /// The canvas, as `page.md` embeds it.
        fn embedded(&self) -> Arc<CanvasFile> {
            let garden = self.garden();
            let page = garden.join("page.md");
            let doc = document::parse_page("![[board.canvas]]\n", INK, &page, Some(&garden));
            let Block::Embed(embed) = &doc.blocks[0] else {
                panic!("not an embed")
            };
            let Embedded::Canvas { file, .. } = &embed.shown else {
                panic!("not a canvas")
            };
            file.clone()
        }
    }

    /// Why what leads out is refused, in a vault and without one.
    fn why(vault: bool) -> &'static str {
        match vault {
            true => "Not shown: it is outside the vault.",
            false => "Not shown: it is outside the folder shown.",
        }
    }

    /// The board of `file`, its cards' files read.
    fn board(
        place: &Place,
        file: Arc<CanvasFile>,
        embedded: bool,
        cx: &mut TestAppContext,
    ) -> Entity<CanvasView> {
        // The folders are watched on a thread of the system's.
        cx.executor().allow_parking();
        let path = place.garden().join("board.canvas");
        let view = cx.update(|cx| {
            if !cx.has_global::<Config>() {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_global(Config::default());
            }
            let reader = WeakEntity::new_invalid();
            cx.new(|cx| match embedded {
                true => CanvasView::embedded(file, path, reader, cx),
                false => CanvasView::new(file, None, path, reader, cx),
            })
        });
        cx.run_until_parked();
        view
    }

    /// What the board has of the file `name` of the garden: why it is refused, or none once it is
    /// read and shown. A file refused was never asked to be read.
    fn refused(view: &CanvasView, place: &Place, name: &str) -> Option<String> {
        let path = crate::canvas::resolve(&place.garden(), name);
        let shown = &view.files.previews[&path];
        match shown.preview.as_ref().expect("not read") {
            Preview::Refused(why) => {
                assert_eq!(shown.asked, 0, "{name} was read");
                Some(why.clone())
            }
            Preview::Image(..) | Preview::Markdown(_) => None,
            _ => panic!("{name} is not shown"),
        }
    }

    /// The folders the board watches are the garden's own.
    fn watches_the_garden_alone(view: &CanvasView, place: &Place) {
        let garden = place.garden();
        let (folders, ..) = view.files.watch.as_ref().expect("no watch");
        let own = HashSet::from([garden.join("plans"), garden]);
        assert_eq!(*folders.watched(), own);
    }

    fn file_cards_are_held(view: &CanvasView, place: &Place, vault: bool) {
        for name in ["leak.png", "away/a.md", "../private/a.md", "away/gone.md"] {
            assert_eq!(refused(view, place, name).as_deref(), Some(why(vault)));
        }
        for name in ["near.png", "plans/a.md"] {
            assert_eq!(refused(view, place, name), None);
        }
        // Drawn in red, or as any card is.
        for card in &view.file.cards {
            if let CardKind::File(_) = card.kind {
                let held = ["f-near", "f-in"].contains(&card.id.as_str());
                assert_eq!(view.broken(card), !held, "{}", card.id);
                // Assistive technology is told why too.
                let what = match card.id.as_str() {
                    "f-near" => "Image",
                    "f-in" => "File",
                    _ => why(vault),
                };
                let said = view.card_said(card, "").description;
                assert_eq!(said.as_deref(), Some(what), "{}", card.id);
            }
        }
        watches_the_garden_alone(view, place);
    }

    fn backgrounds_are_held(view: &CanvasView, place: &Place, vault: bool) {
        assert_eq!(
            refused(view, place, "back.png").as_deref(),
            Some(why(vault))
        );
        assert_eq!(refused(view, place, "front.png"), None);
        let card = |id: &str| {
            let mut cards = view.file.cards.iter();
            cards.find(|card| card.id == id).expect("no such card")
        };
        let (leak, near) = (card("g-leak"), card("g-near"));
        assert!(view.files.background(leak).is_none());
        assert_eq!(view.files.background_refused(leak), Some(why(vault)));
        let said = |card| view.card_said(card, "").description;
        let told = format!("Background image. {}", why(vault));
        assert_eq!(said(leak), Some(told));
        assert_eq!(said(near), None);
        assert!(view.files.background(near).is_some());
        assert_eq!(view.files.background_refused(near), None);
        watches_the_garden_alone(view, place);
    }

    #[gpui_kit::test]
    fn a_file_card_out_of_the_vault_is_refused_and_one_inside_shown(cx: &mut TestAppContext) {
        for vault in [true, false] {
            let place = Place::new("file", vault);
            let view = board(&place, place.canvas(), false, cx);
            view.read_with(cx, |view, _| file_cards_are_held(view, &place, vault));
        }
    }

    #[gpui_kit::test]
    fn a_group_background_out_of_the_vault_is_refused_and_one_inside_drawn(
        cx: &mut TestAppContext,
    ) {
        for vault in [true, false] {
            let place = Place::new("background", vault);
            let view = board(&place, place.canvas(), false, cx);
            view.read_with(cx, |view, _| backgrounds_are_held(view, &place, vault));
        }
    }

    #[gpui_kit::test]
    fn a_canvas_embedded_in_a_note_refuses_the_same_files(cx: &mut TestAppContext) {
        for vault in [true, false] {
            let place = Place::new("embedded", vault);
            let file = place.embedded();
            text_cards_are_held(&file, vault);
            let view = board(&place, file, true, cx);
            view.read_with(cx, |view, _| {
                file_cards_are_held(view, &place, vault);
                backgrounds_are_held(view, &place, vault);
            });
        }
    }

    /// Why the image the text card `doc` is, alone, is refused; none when it is drawn.
    fn image_refused(doc: &Document) -> Option<&str> {
        let images = document::block_images(&doc.blocks[0]);
        match &images[0].file.expect("no file").draw {
            Draw::Refused(why) => Some(why),
            _ => None,
        }
    }

    fn text_cards_are_held(file: &CanvasFile, vault: bool) {
        let mut seen = 0;
        for card in &file.cards {
            if let CardKind::Text(doc) = &card.kind {
                let expected = (card.id != "t-near").then(|| why(vault));
                assert_eq!(image_refused(doc), expected, "{}", card.id);
                seen += 1;
            }
        }
        assert_eq!(seen, 3);
    }

    #[test]
    fn a_text_card_s_image_out_of_the_vault_is_refused_as_a_note_s_is() {
        for vault in [true, false] {
            let place = Place::new("text", vault);
            text_cards_are_held(&place.canvas(), vault);
        }
    }

    #[gpui_kit::test]
    fn a_link_led_out_of_the_vault_later_is_refused_when_read_again(cx: &mut TestAppContext) {
        let place = Place::new("later", true);
        let view = board(&place, place.canvas(), false, cx);
        let near = place.garden().join("near.png");
        let lead = |to: PathBuf| {
            fs::remove_file(&near).unwrap();
            symlink(to, &near).unwrap();
        };
        let preview = |view: &CanvasView, path: &Path| view.files.previews[path].preview.clone();
        lead(place.0.join("private/a.png"));
        view.update(cx, |view, cx| view.files_touched(vec![near.clone()], cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(matches!(preview(view, &near), Some(Preview::Refused(_))));
        });
        // Led back inside, and the canvas read again: shown again.
        lead(place.garden().join("plans/a.png"));
        let again = place.canvas();
        view.update(cx, |view, cx| view.set_file(again, cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(matches!(preview(view, &near), Some(Preview::Image(..))));
        });
    }
}

/// The README's table of a canvas's keys, against the keys the board and the reader bind.
#[cfg(test)]
mod readme_tests {
    use super::{card_keys, keys};
    use crate::{reader, workspace};
    use gpui_kit::{KeyBinding, KeyContext, Keymap, Keystroke};
    use std::collections::HashSet;

    /// Each key the README gives a canvas: what its cell of keys writes, words of what it says
    /// the key does, the keys typed, where (on the `board`, a `tool` of the toolbar chosen other
    /// than the selection, `typing` in a card),
    /// and the action they are bound to.
    const KEYS: &str = "
        arrows                    | nudge                | left             | board  | canvas::NudgeLeft
        arrows                    | nudge                | right            | board  | canvas::NudgeRight
        arrows                    | nudge                | up               | board  | canvas::NudgeUp
        arrows                    | nudge                | down             | board  | canvas::NudgeDown
        `Shift` and an arrow      | five steps           | shift-left       | board  | canvas::NudgeLeftFar
        `Shift` and an arrow      | five steps           | shift-right      | board  | canvas::NudgeRightFar
        `Shift` and an arrow      | five steps           | shift-up         | board  | canvas::NudgeUpFar
        `Shift` and an arrow      | five steps           | shift-down       | board  | canvas::NudgeDownFar
        `Ctrl` and an arrow       | 1 or 10 pixels       | ctrl-left        | board  | canvas::FreeLeft
        `Ctrl` and an arrow       | 1 or 10 pixels       | ctrl-right       | board  | canvas::FreeRight
        `Ctrl` and an arrow       | 1 or 10 pixels       | ctrl-up          | board  | canvas::FreeUp
        `Ctrl` and an arrow       | 1 or 10 pixels       | ctrl-down        | board  | canvas::FreeDown
        `Ctrl-Shift` and an arrow | 1 or 10 pixels       | ctrl-shift-left  | board  | canvas::FreeLeftFar
        `Ctrl-Shift` and an arrow | 1 or 10 pixels       | ctrl-shift-right | board  | canvas::FreeRightFar
        `Ctrl-Shift` and an arrow | 1 or 10 pixels       | ctrl-shift-up    | board  | canvas::FreeUpFar
        `Ctrl-Shift` and an arrow | 1 or 10 pixels       | ctrl-shift-down  | board  | canvas::FreeDownFar
        `Enter`                   | type the text card   | enter            | board  | canvas_card::EditCard
        `Esc`                     | stop typing          | escape           | typing | canvas_card::StopTyping
        `Ctrl-Enter`              | stop typing          | ctrl-enter       | typing | canvas_card::StopTyping
        `Ctrl-s`                  | write what was typed | ctrl-s           | typing | canvas_card::WriteCard
        `Delete`                  | delete               | delete           | board  | canvas::DeleteSelection
        `Ctrl-d`                  | duplicate            | ctrl-d           | board  | canvas::DuplicateSelection
        `Ctrl-z`                  | undo                 | ctrl-z           | board  | canvas::Undo
        `Ctrl-Shift-z`            | redo                 | ctrl-shift-z     | board  | canvas::Redo
        `p`                       | pen                  | p                | board  | canvas::TogglePen
        `Esc`                     | the selection again  | escape           | tool   | canvas::LeaveTool
        `f`                       | follow               | f                | board  | canvas::ToggleFollow
        `w`                       | by hand              | w                | board  | canvas::ToggleStyle
        `W`                       | back                 | shift-w          | board  | canvas::ResetStyle
        `]c`                      | next                 | ] c              | board  | reader::NextChange
        `[c`                      | previous             | [ c              | board  | reader::PreviousChange
        `m`                       | mark read            | m                | board  | reader::MarkRead
        `D`                       | git                  | shift-d          | board  | reader::SwitchBaseline
        `o`                       | minimap              | o                | board  | canvas::ToggleMinimap
        `Ctrl-f`                  | find                 | ctrl-f           | board  | reader::Search
        `n`                       | next                 | n                | board  | reader::NextHit
        `N`                       | previous             | shift-n          | board  | reader::PreviousHit
        `Esc`                     | clear                | escape           | board  | reader::ClearSearch
        `Ctrl-=`                  | zoom                 | ctrl-=           | board  | reader::ZoomIn
        `Ctrl-+`                  | zoom                 | ctrl-+           | board  | reader::ZoomIn
        `Ctrl--`                  | zoom                 | ctrl--           | board  | reader::ZoomOut
        `Ctrl-0`                  | 100 %                | ctrl-0           | board  | reader::ZoomReset
    ";

    /// The rows of the README's Canvas table of keys: what is pressed, what it does.
    fn rows() -> Vec<(String, String)> {
        let readme = include_str!("../README.md");
        let keys = readme.split_once("\n## Keys\n").expect("a Keys part").1;
        let table = keys.split_once("\n**Canvas**\n").expect("its table").1;
        // Its rows, past the head and the line under it.
        table
            .lines()
            .skip_while(|line| !line.starts_with('|'))
            .take_while(|line| line.starts_with('|'))
            .skip(2)
            .map(|line| {
                let cells: Vec<&str> = line.trim_matches('|').split(" | ").collect();
                assert_eq!(cells.len(), 2, "{line}");
                (cells[0].trim().to_owned(), cells[1].trim().to_owned())
            })
            .collect()
    }

    /// Whether a row of `rows` writes `written` among its keys, and `says` of what they do.
    fn has(rows: &[(String, String)], written: &str, says: &str) -> bool {
        for (keys, does) in rows {
            if keys.contains(written) && does.contains(says) {
                return true;
            }
        }
        false
    }

    /// Each key the README gives a canvas is in its table, beside what it does, and is bound to
    /// that, the keys bound in `main`'s order; each key the board binds is in the table.
    #[test]
    fn every_canvas_key_of_the_readme_is_bound_to_what_it_says() {
        let mut keymap = Keymap::new(reader::keys());
        keymap.add_bindings(keys());
        keymap.add_bindings(card_keys());
        keymap.add_bindings(workspace::keys());
        let first = |typed: &str, stack: &[&str]| {
            let typed: Vec<Keystroke> = typed
                .split(' ')
                .map(|key| Keystroke::parse(key).unwrap())
                .collect();
            let stack: Vec<KeyContext> = stack
                .iter()
                .map(|context| KeyContext::parse(context).unwrap())
                .collect();
            let (bindings, _) = keymap.bindings_for_input(&typed, &stack);
            bindings.first().map(|binding| binding.action().name())
        };
        let rows = rows();
        let mut documented = HashSet::new();
        for line in KEYS.lines().filter(|line| !line.trim().is_empty()) {
            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            let [written, says, typed, place, action] = fields[..] else {
                panic!("five fields: {line}");
            };
            let stack: &[&str] = match place {
                "board" => &["Workspace", "Reader Canvas"],
                "tool" => &["Workspace", "Reader Canvas Tool"],
                "typing" => &["Workspace", "Reader Canvas", "CanvasCard"],
                _ => panic!("no such place: {line}"),
            };
            assert!(
                has(&rows, written, says),
                "no row of the README's Canvas keys has {written} doing {says}: {rows:#?}"
            );
            assert_eq!(first(typed, stack), Some(action), "{typed} on the {place}");
            documented.insert(action);
        }
        let bound: Vec<KeyBinding> = keys().into_iter().chain(card_keys()).collect();
        for binding in &bound {
            let action = binding.action().name();
            assert!(
                documented.contains(action),
                "{action} is bound on a canvas, and not in the README"
            );
        }
    }
}
