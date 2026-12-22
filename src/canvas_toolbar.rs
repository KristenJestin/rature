//! The board's toolbar, centred at its bottom: the tools, one chosen at a time and the chosen
//! one filled, then the actions, each greyed when it would do nothing. Each does only what the
//! board does already: the selection (the default), the hand that pans, the pen (`p`), an edge
//! dragged from one card onto another, a text card put down by a click, an image chosen in the
//! desktop's file chooser and put down at the middle of the view, a group framed by a drag;
//! undo, redo, the selection deleted or duplicated. A card, an edge, a group or an image made, the selection
//! is chosen again; the pen and the hand stay until they are left (`Esc`).
//!
//! The bar is the design system's buttons, each with its name and its key in its tooltip. It is
//! always there, and stands clear of the minimap, which shares the bottom of the board, and of
//! the pen's tools, at its top. Free of GPUI but for [`bar`] and [`frame`].

use gpui_design_system::{Button, Icon, palette};
use gpui_kit::*;

use crate::canvas::{Canvas, Node, Rect};
use crate::canvas_board::Board;
use crate::canvas_minimap as minimap;
use crate::canvas_ops::{Op, Place};
use crate::canvas_view::CanvasView;
use crate::icons;

/// A tool of the bar: what a press on the board does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Cards, strokes and edges selected, moved, resized; an edge drawn from a side's handle.
    #[default]
    Select,
    /// A drag pans the board, wherever it starts.
    Hand,
    /// A drag draws a stroke ([`crate::canvas_pen`]).
    Pen,
    /// A drag from a card onto another adds an edge between them.
    Link,
    /// A click puts a text card down there, and types in it.
    Text,
    /// The desktop's file chooser: the image chosen is put down at the middle of the view.
    Image,
    /// A drag frames a group.
    Group,
}

impl Tool {
    /// In the order of the bar.
    pub const ALL: [Self; 7] = [
        Self::Select,
        Self::Hand,
        Self::Pen,
        Self::Link,
        Self::Text,
        Self::Image,
        Self::Group,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Hand => "Hand",
            Self::Pen => "Pen",
            Self::Link => "Edge",
            Self::Text => "Text card",
            Self::Image => "Image",
            Self::Group => "Group",
        }
    }

    /// The key that gives it, as the README writes keys: `Esc` goes back to the selection from
    /// any other, Space held pans for as long as it is.
    pub fn key(self) -> Option<&'static str> {
        match self {
            Self::Select => Some("Esc"),
            Self::Hand => Some("hold Space"),
            Self::Pen => Some("p"),
            Self::Link | Self::Text | Self::Image | Self::Group => None,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Select => icons::SELECT,
            Self::Hand => icons::HAND,
            Self::Pen => icons::PEN,
            Self::Link => icons::EDGE,
            Self::Text => icons::TEXT_CARD,
            Self::Image => icons::IMAGE,
            Self::Group => icons::GROUP,
        }
    }

    /// The tool chosen once it made what it makes: the selection after a card, an edge, a
    /// group or an image, as tldraw does; the pen and the hand stay.
    pub fn after_making(self) -> Self {
        match self {
            Self::Select | Self::Hand | Self::Pen => self,
            Self::Link | Self::Text | Self::Image | Self::Group => Self::Select,
        }
    }
}

/// An action of the bar, beside the tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Undo,
    Redo,
    Delete,
    Duplicate,
}

impl Act {
    /// In the order of the bar.
    pub const ALL: [Self; 4] = [Self::Undo, Self::Redo, Self::Delete, Self::Duplicate];

    pub fn name(self) -> &'static str {
        match self {
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Delete => "Delete the selection",
            Self::Duplicate => "Duplicate the selection",
        }
    }

    pub fn key(self) -> Option<&'static str> {
        match self {
            Self::Undo => Some("Ctrl-z"),
            Self::Redo => Some("Ctrl-Shift-z"),
            Self::Delete => Some("Delete"),
            Self::Duplicate => Some("Ctrl-d"),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Undo => icons::UNDO,
            Self::Redo => icons::REDO,
            Self::Delete => Icon::Trash,
            Self::Duplicate => icons::DUPLICATE,
        }
    }
}

/// A button of the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Tool(Tool),
    Act(Act),
}

impl Press {
    /// The buttons, in the order of the bar: the tools, then the actions.
    pub fn all() -> impl Iterator<Item = Self> {
        (Tool::ALL.into_iter().map(Self::Tool)).chain(Act::ALL.into_iter().map(Self::Act))
    }

    /// Its element's id: unique in the window, for the kit's hover and tooltip.
    pub fn id(self) -> &'static str {
        match self {
            Self::Tool(Tool::Select) => "canvas-tool-select",
            Self::Tool(Tool::Hand) => "canvas-tool-hand",
            Self::Tool(Tool::Pen) => "canvas-tool-pen",
            Self::Tool(Tool::Link) => "canvas-tool-edge",
            Self::Tool(Tool::Text) => "canvas-tool-text",
            Self::Tool(Tool::Image) => "canvas-tool-image",
            Self::Tool(Tool::Group) => "canvas-tool-group",
            Self::Act(Act::Undo) => "canvas-act-undo",
            Self::Act(Act::Redo) => "canvas-act-redo",
            Self::Act(Act::Delete) => "canvas-act-delete",
            Self::Act(Act::Duplicate) => "canvas-act-duplicate",
        }
    }

    /// Its tooltip: its name, and its key when it has one.
    pub fn tip(self) -> String {
        let (name, key) = match self {
            Self::Tool(tool) => (tool.name(), tool.key()),
            Self::Act(act) => (act.name(), act.key()),
        };
        match key {
            Some(key) => format!("{name} ({key})"),
            None => name.to_string(),
        }
    }

    /// Whether it is filled as the tool chosen.
    pub fn active(self, tools: Tools) -> bool {
        self == Self::Tool(tools.chosen())
    }
}

/// The tool chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tools {
    chosen: Tool,
}

impl Tools {
    pub fn chosen(self) -> Tool {
        self.chosen
    }

    /// A button of the bar pressed: its tool chosen. An action chooses nothing.
    pub fn press(&mut self, press: Press) {
        if let Press::Tool(tool) = press {
            self.chosen = tool;
        }
    }

    /// `p`: the pen, or the selection again when the pen is chosen.
    pub fn toggle_pen(&mut self) {
        self.chosen = match self.chosen {
            Tool::Pen => Tool::Select,
            _ => Tool::Pen,
        };
    }

    /// `Esc`: the selection again.
    pub fn leave(&mut self) {
        self.chosen = Tool::Select;
    }

    /// The tool made what it makes ([`Tool::after_making`]).
    pub fn made(&mut self) {
        self.chosen = self.chosen.after_making();
    }
}

/// What the actions would do now, each greyed when it would do nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Can {
    pub undo: bool,
    pub redo: bool,
    pub delete: bool,
    pub duplicate: bool,
}

impl Can {
    /// On the canvas being edited, `board` (none before the first edit), with the cards and
    /// strokes `selected` or the edge `edge` selected.
    pub fn new(board: Option<&Board>, selected: &[String], edge: Option<&str>) -> Self {
        Self {
            undo: board.is_some_and(Board::can_undo),
            redo: board.is_some_and(Board::can_redo),
            delete: !selected.is_empty() || edge.is_some(),
            // An edge is copied only with its two cards.
            duplicate: !selected.is_empty(),
        }
    }

    pub fn of(self, act: Act) -> bool {
        match act {
            Act::Undo => self.undo,
            Act::Redo => self.redo,
            Act::Delete => self.delete,
            Act::Duplicate => self.duplicate,
        }
    }
}

/// The smallest side of a group framed by a drag, in the canvas's pixels: a card resized is no
/// smaller.
const GROUP_MIN: f64 = 40.;

/// The group a drag with the group tool frames, from the canvas's point `from` to `to`: each
/// side at least [`GROUP_MIN`], from the corner where the drag started; its place and size
/// rounded. First of the nodes, under every card, as a group lies below what it holds. None for
/// a point that is not a number, or past what the board draws.
pub fn framed(canvas: &Canvas, from: (f32, f32), to: (f32, f32)) -> Option<Op> {
    let drawn = |v: f32| v.is_finite() && v.abs() <= FARTHEST;
    if ![from.0, from.1, to.0, to.1].into_iter().all(drawn) {
        return None;
    }
    let side = |from: f32, to: f32| {
        let (from, to) = (f64::from(from).round(), f64::from(to).round());
        let length = (to - from).abs().max(GROUP_MIN);
        let start = if to < from { from - length } else { from };
        (start, length)
    };
    let (x, width) = side(from.0, to.0);
    let (y, height) = side(from.1, to.1);
    let rect = Rect {
        x,
        y,
        width,
        height,
    };
    Some(Op::AddNode {
        node: Node::new_group(&canvas.new_id(), rect),
        place: Place::Back,
        edges: Vec::new(),
    })
}

/// How far from the canvas's origin a group may be framed, in its pixels: as far as
/// `rature canvas` lets a stroke go, far past any board.
const FARTHEST: f32 = 1e9;

/// The room between the bar and the bottom of the board, or the top of the minimap.
const INSET: f32 = minimap::INSET;
const GAP: f32 = 8.;
/// How wide the bar is at most, on screen: the kit's buttons are of fixed sizes (a quiet
/// choice 38 px, an icon button 28 px), with the bar's gaps, padding and separator.
pub const WIDE: f32 = 7. * 38. + 4. * 28. + 11. * 2. + 5. + 2. * 4. + 2.;

/// How high above the bottom of a board `width` wide the bar stands: at its foot, centred, or
/// above the minimap (`mapped`) when it would reach it there.
pub fn bottom(width: f32, mapped: bool) -> f32 {
    let right = width / 2. + WIDE / 2.;
    let map_left = width - minimap::INSET - minimap::WIDTH;
    if mapped && right + GAP > map_left {
        minimap::INSET + minimap::HEIGHT + GAP
    } else {
        INSET
    }
}

/// The bar, `bottom` above the foot of the board: a press on it never reaches the board.
pub fn bar(tools: Tools, can: Can, bottom: f32, cx: &mut Context<CanvasView>) -> AnyElement {
    let p = palette(cx);
    let button = |press: Press, cx: &mut Context<CanvasView>| {
        let on_click = cx.listener(move |this: &mut CanvasView, _: &ClickEvent, _, cx| {
            this.press_bar(press, cx)
        });
        match press {
            Press::Tool(tool) => Button::choice(press.id(), tool.name(), press.active(tools))
                .leading(tool.icon())
                .icon_only(true)
                .tooltip(press.tip())
                .on_click(on_click),
            Press::Act(act) => Button::icon(press.id(), act.icon(), press.tip())
                .disabled(!can.of(act))
                .on_click(on_click),
        }
    };
    let mut buttons: Vec<AnyElement> = Vec::new();
    for press in Press::all() {
        // The actions apart from the tools.
        if press == Press::Act(Act::ALL[0]) {
            let separator = div().w(px(1.)).h(px(18.)).mx(px(2.)).bg(p.line2);
            buttons.push(separator.into_any_element());
        }
        buttons.push(button(press, cx).into_any_element());
    }
    let bar = div()
        .id("canvas-toolbar")
        // The board below sees neither the pointer nor its press: no selection, no pan.
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(4.))
        .rounded(px(10.))
        .border_1()
        .border_color(p.line2)
        .bg(p.card)
        .shadow_md()
        .children(buttons);
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(bottom))
        .flex()
        .justify_center()
        .child(CanvasView::takes_keys("canvas-toolbar", bar, cx))
        .into_any_element()
}

/// The frame of a group being drawn, from the window's point `from` to `at`, in `ink`.
pub fn frame(from: Point<Pixels>, at: Point<Pixels>, ink: Hsla) -> AnyElement {
    let (x0, y0) = (f32::from(from.x), f32::from(from.y));
    let (x1, y1) = (f32::from(at.x), f32::from(at.y));
    let origin = point(px(x0.min(x1)), px(y0.min(y1)));
    let extent = size(px((x1 - x0).abs()), px((y1 - y0).abs()));
    let fill = ink.opacity(0.08);
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            window.paint_quad(quad(
                Bounds::new(origin, extent),
                px(4.),
                fill,
                px(1.5),
                ink,
                BorderStyle::Dashed,
            ));
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Act, Can, Press, Tool, Tools, WIDE, bottom};
    use crate::canvas_board::Board;
    use crate::canvas_minimap as minimap;
    use crate::canvas_ops::Op;
    use crate::canvas_view::{LeaveTool, TogglePen, keys};
    use std::any::TypeId;
    use std::collections::HashSet;
    use std::fs;

    /// Which button the bar fills.
    fn filled(tools: Tools) -> Vec<Press> {
        Press::all().filter(|press| press.active(tools)).collect()
    }

    #[test]
    fn each_button_chooses_its_tool_and_the_bar_fills_it_alone() {
        let ids: HashSet<&str> = Press::all().map(Press::id).collect();
        assert_eq!(ids.len(), Press::all().count(), "an id each");
        assert_eq!(filled(Tools::default()), [Press::Tool(Tool::Select)]);
        for tool in Tool::ALL {
            let mut tools = Tools::default();
            tools.press(Press::Tool(tool));
            assert_eq!(tools.chosen(), tool);
            assert_eq!(filled(tools), [Press::Tool(tool)], "{tool:?}");
            // An action chooses no tool.
            for act in Act::ALL {
                tools.press(Press::Act(act));
                assert_eq!(tools.chosen(), tool);
            }
        }
        // Each tooltip names its button, and its key when it has one.
        assert_eq!(Press::Tool(Tool::Pen).tip(), "Pen (p)");
        assert_eq!(Press::Tool(Tool::Select).tip(), "Select (Esc)");
        assert_eq!(Press::Tool(Tool::Group).tip(), "Group");
        assert_eq!(Press::Act(Act::Undo).tip(), "Undo (Ctrl-z)");
        assert_eq!(Press::Act(Act::Redo).tip(), "Redo (Ctrl-Shift-z)");
        assert_eq!(
            Press::Act(Act::Duplicate).tip(),
            "Duplicate the selection (Ctrl-d)"
        );
    }

    #[test]
    fn a_tool_chosen_by_its_key_is_the_one_the_bar_fills() {
        use crate::workspace;
        use gpui_kit::{KeyContext, Keymap, Keystroke};
        let mut keymap = Keymap::new(keys());
        keymap.add_bindings(workspace::keys());
        let bound = |key: &str, context: &str| {
            let typed = [Keystroke::parse(key).unwrap()];
            let stack = ["Workspace", context].map(|c| KeyContext::parse(c).unwrap());
            let (bindings, _) = keymap.bindings_for_input(&typed, &stack);
            bindings
                .iter()
                .map(|binding| binding.action().as_any().type_id())
                .collect::<Vec<_>>()
        };
        assert_eq!(bound("p", "Reader Canvas"), [TypeId::of::<TogglePen>()]);
        assert_eq!(
            bound("p", "Reader Canvas Tool"),
            [TypeId::of::<TogglePen>()]
        );
        // `Esc` is the board's only while a tool other than the selection is chosen: the reader
        // clears its search with it otherwise.
        assert!(bound("escape", "Reader Canvas Tool").contains(&TypeId::of::<LeaveTool>()));
        assert!(!bound("escape", "Reader Canvas").contains(&TypeId::of::<LeaveTool>()));
        // `p` from the selection or the hand, `Esc` from any tool.
        let mut tools = Tools::default();
        tools.toggle_pen();
        assert_eq!(filled(tools), [Press::Tool(Tool::Pen)]);
        tools.toggle_pen();
        assert_eq!(filled(tools), [Press::Tool(Tool::Select)]);
        for tool in Tool::ALL {
            let mut tools = Tools::default();
            tools.press(Press::Tool(tool));
            tools.leave();
            assert_eq!(filled(tools), [Press::Tool(Tool::Select)], "{tool:?}");
        }
        tools.press(Press::Tool(Tool::Hand));
        tools.toggle_pen();
        assert_eq!(filled(tools), [Press::Tool(Tool::Pen)]);
    }

    #[test]
    fn what_a_tool_made_gives_the_selection_back_but_the_pen_and_the_hand_stay() {
        for (tool, after) in [
            (Tool::Select, Tool::Select),
            (Tool::Hand, Tool::Hand),
            (Tool::Pen, Tool::Pen),
            (Tool::Link, Tool::Select),
            (Tool::Text, Tool::Select),
            (Tool::Image, Tool::Select),
            (Tool::Group, Tool::Select),
        ] {
            let mut tools = Tools::default();
            tools.press(Press::Tool(tool));
            tools.made();
            assert_eq!(tools.chosen(), after, "{tool:?}");
        }
    }

    #[test]
    fn the_actions_are_greyed_when_they_would_do_nothing() {
        let all = |can: Can| Act::ALL.map(|act| can.of(act));
        let selected = ["a".to_string()];
        // Nothing edited yet, nothing selected: every action greyed. Duplicate takes cards or
        // strokes, an edge alone being copied only with its cards.
        assert_eq!(all(Can::new(None, &[], None)), [false; 4]);
        assert_eq!(
            all(Can::new(None, &selected, None)),
            [false, false, true, true]
        );
        assert_eq!(
            all(Can::new(None, &[], Some("ab"))),
            [false, false, true, false]
        );
        let folder =
            std::env::temp_dir().join(format!("rature-toolbar-can-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.canvas");
        fs::write(
            &path,
            r#"{"nodes":[{"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100}],"edges":[]}"#,
        )
        .unwrap();
        let mut board = Board::open_with_locks(&path, folder.join("locks")).unwrap();
        assert_eq!(all(Can::new(Some(&board), &[], None)), [false; 4]);
        board.edit(Op::move_node(board.canvas(), "a", 40., 0.).unwrap());
        assert_eq!(
            all(Can::new(Some(&board), &[], None)),
            [true, false, false, false]
        );
        assert!(board.undo());
        assert_eq!(
            all(Can::new(Some(&board), &selected, None)),
            [false, true, true, true]
        );
        assert!(board.redo());
        assert_eq!(
            all(Can::new(Some(&board), &[], None)),
            [true, false, false, false]
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_bar_stands_above_the_minimap_only_when_it_would_reach_it() {
        let map = minimap::INSET + minimap::WIDTH;
        // Wide: at the foot of the board, the minimap shown or not.
        let wide = WIDE + 2. * map + 40.;
        assert_eq!(bottom(wide, true), minimap::INSET);
        assert_eq!(bottom(wide, false), minimap::INSET);
        // Narrow: above the minimap, and only when it is shown.
        let narrow = WIDE + map;
        assert!(bottom(narrow, true) > minimap::INSET + minimap::HEIGHT);
        assert_eq!(bottom(narrow, false), minimap::INSET);
    }
}
