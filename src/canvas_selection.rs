//! The tools of the cards and groups selected, free of GPUI: which of them the bar over the
//! selection shows, what each has as chosen, the operations each does, and where the bar stands.
//! Only what applies to all that is selected is shown: a stroke of the pen has a colour, but no
//! outline style nor place among the cards; a title is a group's, selected alone.
//!
//! Each function that changes the canvas gives the operations of one action, each made against
//! the canvas the ones before it leave, as [`crate::canvas_board::Board::edit_all`] wants them.
//! The outline style is set as the board's keys set it (`w`, `Shift-w`), by the board.

use std::collections::HashSet;

use serde_json::Value;

use crate::canvas::{Canvas, Color, Node, NodeKind, Stroke};
use crate::canvas_ops::{Op, Report, Target};
use crate::canvas_sketch::Style;
use crate::canvas_view::Area;

/// The bar's tools for a selection. The colour, the copy and the deletion are always among them.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// The colour all that is selected has, a preset or none; `None` when they differ, or when
    /// it is no preset.
    pub color: Option<Option<u8>>,
    /// Only cards and groups are selected: the outline style and the order are shown.
    pub cards: bool,
    /// The outline style all the cards selected have, their own or the canvas's (`None`);
    /// `None` when they differ.
    pub style: Option<Option<Style>>,
    /// The group selected alone, whose title is typed.
    pub title: Option<String>,
}

/// The tools for the nodes and strokes `selected` of `canvas`. None without a card or a group
/// among them, or while the board is `busy`: something held by the pointer, or typed.
pub fn shown(canvas: &Canvas, selected: &[String], busy: bool) -> Option<Shown> {
    if busy || selected.is_empty() {
        return None;
    }
    let picked: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let is_picked = |id: Option<&str>| id.is_some_and(|id| picked.contains(id));
    let nodes: Vec<&Node> = canvas
        .nodes()
        .iter()
        .filter(|node| is_picked(node.id()))
        .collect();
    if nodes.is_empty() {
        return None;
    }
    let strokes: Vec<&Stroke> = canvas
        .strokes()
        .iter()
        .filter(|stroke| is_picked(stroke.id()))
        .collect();
    let colors = nodes
        .iter()
        .map(|node| preset(node.color()))
        .chain(strokes.iter().map(|stroke| preset(stroke.color())));
    let cards = strokes.is_empty();
    let title = match nodes.as_slice() {
        [node] if cards && node.kind() == Some(NodeKind::Group) => node.id().map(str::to_owned),
        _ => None,
    };
    Some(Shown {
        color: common(colors).flatten(),
        cards,
        style: common(nodes.iter().map(|node| Style::of(node.style()))),
        title,
    })
}

/// A colour as the bar has it, a preset or none; `None` for one of its own.
fn preset(color: Option<Color>) -> Option<Option<u8>> {
    match color {
        None => Some(None),
        Some(Color::Preset(n)) => Some(Some(n)),
        Some(_) => None,
    }
}

/// The value all of `values` are, if they are one.
fn common<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

/// Gives each node and stroke `selected` of `canvas` the preset `color` (`1` to `6`), or none.
pub fn coloring(canvas: &Canvas, selected: &[String], color: Option<u8>) -> Vec<Op> {
    let color = color.map(|n| n.to_string());
    selected
        .iter()
        .filter_map(|id| {
            let target = match canvas.node(id) {
                Some(_) => Target::Node,
                None => Target::Stroke,
            };
            Op::set_color(canvas, target, id, color.as_deref())
        })
        .collect()
}

/// Where the cards selected go among the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Above them all: last in the file.
    Front,
    /// Below them all: first in the file.
    Back,
}

/// Puts the nodes `selected` of `canvas` above or below all the others, in the order they have
/// between them. Nothing when they are there already.
pub fn ordering(canvas: &Canvas, selected: &[String], to: Order) -> Vec<Op> {
    let picked: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let mut ids: Vec<&str> = canvas
        .nodes()
        .iter()
        .filter_map(Node::id)
        .filter(|id| picked.contains(id))
        .collect();
    // The last one moved is the furthest: the topmost to the front, the lowest to the back.
    if to == Order::Back {
        ids.reverse();
    }
    let mut left = canvas.clone();
    let mut ops = Vec::new();
    for id in ids {
        let op = match to {
            Order::Front => Op::to_front(&left, id),
            Order::Back => Op::to_back(&left, id),
        };
        if let Some(op) = op {
            op.apply(&mut left, &mut Report::default());
            ops.push(op);
        }
    }
    let order = |canvas: &Canvas| -> Vec<Option<String>> {
        let ids = canvas.nodes().iter().map(|node| node.id());
        ids.map(|id| id.map(str::to_owned)).collect()
    };
    // Several there already changed places and came back: no action to undo.
    if order(&left) == order(canvas) {
        return Vec::new();
    }
    ops
}

/// Gives the group `id` of `canvas` the title `text`: blank, its label is removed.
pub fn titling(canvas: &Canvas, id: &str, text: &str) -> Vec<Op> {
    let value = (!text.trim().is_empty()).then(|| Value::from(text));
    Op::set(canvas, Target::Node, id, [("label", value)])
        .into_iter()
        .collect()
}

/// The room the bar is centred in, on screen: as wide as it is with all its tools, at least.
pub const WIDE: f32 = 620.;
/// How far above the selection the bar stands, on screen: its height and a gap, clear of the
/// handle an edge is drawn from.
const ABOVE: f32 = 42.;
/// How near the top of the board the bar comes.
const INSET: f32 = 8.;

/// The top left corner of the bar's room, [`WIDE`], on a board `width` by `height`: centred
/// above the selection at `area` on screen and the `label` high title over it, kept inside the
/// board. None when nothing of the selection is in sight.
pub fn place(area: Area, label: f32, width: f32, height: f32) -> Option<(f32, f32)> {
    let across = area.x < width && area.x + area.width > 0.;
    let down = area.y < height && area.y + area.height > 0.;
    if !across || !down {
        return None;
    }
    let half = WIDE / 2.;
    let middle = if width <= WIDE {
        width / 2.
    } else {
        (area.x + area.width / 2.).clamp(half, width - half)
    };
    let top = (area.y - label - ABOVE).max(INSET);
    Some((middle - half, top))
}

#[cfg(test)]
mod tests {
    use super::{ABOVE, INSET, Order, WIDE, ordering, place};
    use crate::canvas::{Canvas, Node};
    use crate::canvas_ops::Report;
    use crate::canvas_view::Area;

    const FOUR: &str = r#"{"nodes":[
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","x":10,"y":0,"width":200,"height":100},
        {"id":"c","type":"text","text":"C","x":20,"y":0,"width":200,"height":100},
        {"id":"d","type":"text","text":"D","x":30,"y":0,"width":200,"height":100}
    ],"edges":[]}"#;

    /// The nodes' ids once `selected` went `to`, and how many operations it took.
    fn ordered(selected: &[&str], to: Order) -> (String, usize) {
        let mut canvas = Canvas::read(FOUR);
        let selected: Vec<String> = selected.iter().map(|id| (*id).to_owned()).collect();
        let ops = ordering(&canvas, &selected, to);
        for op in &ops {
            op.apply(&mut canvas, &mut Report::default());
        }
        let ids: Vec<&str> = canvas.nodes().iter().filter_map(Node::id).collect();
        (ids.concat(), ops.len())
    }

    #[test]
    fn several_cards_keep_their_order_and_those_there_already_do_nothing() {
        // In the canvas's order, whatever the selection's.
        assert_eq!(ordered(&["c", "a"], Order::Front), ("bdac".into(), 2));
        assert_eq!(ordered(&["d", "b"], Order::Back), ("bdac".into(), 2));
        assert_eq!(ordered(&["c", "d"], Order::Front), ("abcd".into(), 0));
        assert_eq!(ordered(&["b", "a"], Order::Back), ("abcd".into(), 0));
        assert_eq!(ordered(&["d"], Order::Front), ("abcd".into(), 0));
        assert_eq!(ordered(&["gone"], Order::Front), ("abcd".into(), 0));
    }

    #[test]
    fn the_bar_stands_above_the_selection_inside_the_board_while_it_is_in_sight() {
        let area = |x: f32, y: f32| Area {
            x,
            y,
            width: 200.,
            height: 100.,
        };
        let half = WIDE / 2.;
        let at = |area: Area, label: f32| place(area, label, 1200., 800.);
        assert_eq!(at(area(500., 300.), 0.), Some((600. - half, 300. - ABOVE)));
        // Above a group's title.
        assert_eq!(at(area(500., 300.), 9.), Some((600. - half, 291. - ABOVE)));
        // At an edge of the board, or its top out of sight: kept inside.
        assert_eq!(at(area(-150., 300.), 0.), Some((0., 300. - ABOVE)));
        assert_eq!(
            at(area(1100., 300.), 0.),
            Some((1200. - WIDE, 300. - ABOVE))
        );
        assert_eq!(at(area(500., -50.), 0.), Some((600. - half, INSET)));
        // Out of sight, none.
        assert_eq!(at(area(-300., 300.), 0.), None);
        assert_eq!(at(area(500., 900.), 0.), None);
        // On a board narrower than it, in its middle.
        assert_eq!(
            place(area(0., 300.), 0., 400., 800.),
            Some((200. - half, 300. - ABOVE))
        );
    }
}
