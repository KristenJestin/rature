//! The selection duplicated (`Ctrl-d`, the toolbar's button), free of GPUI: the cards, groups
//! and strokes selected copied a step of the grid right and down, as new ones with ids of their
//! own, every other field kept as it is (a caption, a style, a field Rature does not know). A
//! group brings the cards inside it, as a drag carries them; the edges between two of the cards
//! copied are copied too, and no other. One action, undone at once.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::canvas::{Canvas, Edge, Node, NodeKind, Rect, Stroke, integer};
use crate::canvas_grid as grid;
use crate::canvas_ops::{Op, Place, Report};

/// How far the copies are from what they copy, right and down, in the canvas's pixels: a step
/// of the grid, whether the grid is drawn or not.
pub const OFFSET: f64 = grid::STEP as f64;

/// What duplicating does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Duplicate {
    /// The operations, each made against the canvas the ones before it leave, as
    /// [`crate::canvas_board::Board::edit_all`] wants them: the nodes, then the edges, then the
    /// strokes.
    pub ops: Vec<Op>,
    /// The copies of what was selected, in its order: the new selection.
    pub copies: Vec<String>,
}

/// Duplicates the nodes and strokes `selected` of `canvas`. Nothing to do for a selection with
/// none of them.
pub fn duplicating(canvas: &Canvas, selected: &[String]) -> Duplicate {
    let picked: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let id_of = |node: &Node| node.id().filter(|id| !id.is_empty()).map(str::to_owned);
    let groups: Vec<Rect> = canvas
        .nodes()
        .iter()
        .filter(|node| matches!(node.kind(), Some(NodeKind::Group)))
        .filter(|node| node.id().is_some_and(|id| picked.contains(id)))
        .filter_map(Node::rect)
        .collect();
    let mut left = canvas.clone();
    let mut ops = Vec::new();
    let mut nodes: HashMap<String, String> = HashMap::new();
    // A group's copy goes below the cards, as a group framed does, the groups' order kept.
    let mut below = 0;
    for node in canvas.nodes() {
        let Some(old) = id_of(node) else { continue };
        let carried = node
            .rect()
            .is_some_and(|rect| groups.iter().any(|group| within(rect, *group)));
        if !picked.contains(old.as_str()) && !carried {
            continue;
        }
        let id = left.new_id();
        let mut fields = node.fields().clone();
        fields.insert("id".into(), id.clone().into());
        shift(&mut fields);
        let place = match node.kind() {
            Some(NodeKind::Group) => {
                below += 1;
                Place::At(below - 1)
            }
            _ => Place::Front,
        };
        let op = Op::AddNode {
            node: Node::from_fields(fields),
            place,
            edges: Vec::new(),
        };
        op.apply(&mut left, &mut Report::default());
        ops.push(op);
        nodes.insert(old, id);
    }
    for edge in canvas.edges() {
        let copy = |node: Option<&str>| node.and_then(|node| nodes.get(node)).cloned();
        let (Some(from), Some(to)) = (copy(edge.source_node()), copy(edge.target_node())) else {
            continue;
        };
        let mut fields = edge.fields().clone();
        fields.insert("id".into(), left.new_id().into());
        fields.insert("fromNode".into(), from.into());
        fields.insert("toNode".into(), to.into());
        let op = Op::add_edge(Edge::from_fields(fields));
        op.apply(&mut left, &mut Report::default());
        ops.push(op);
    }
    let mut strokes: HashMap<String, String> = HashMap::new();
    for stroke in canvas.strokes() {
        let Some(old) = stroke.id().filter(|id| picked.contains(id)) else {
            continue;
        };
        let id = left.new_id();
        let mut fields = stroke.fields().clone();
        fields.insert("id".into(), id.clone().into());
        // Its points are kept from its place: they move with it.
        shift(&mut fields);
        let op = Op::add_stroke(Stroke::from_fields(fields));
        op.apply(&mut left, &mut Report::default());
        ops.push(op);
        strokes.insert(old.to_owned(), id);
    }
    let copies = selected
        .iter()
        .filter_map(|id| nodes.get(id).or_else(|| strokes.get(id)).cloned())
        .collect();
    Duplicate { ops, copies }
}

/// Whether `inner` lies inside `outer`, edges included: what a group carries.
fn within(inner: Rect, outer: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

/// The place in `fields` moved by [`OFFSET`] each way, rounded as a card moved is; a coordinate
/// that is not a number is left as it is.
fn shift(fields: &mut Map<String, Value>) {
    for key in ["x", "y"] {
        if let Some(at) = fields.get(key).and_then(Value::as_f64) {
            fields.insert(key.into(), integer(at + OFFSET));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Duplicate, OFFSET, duplicating};
    use crate::canvas::{Canvas, Node};
    use crate::canvas_board::{Board, Saved};
    use serde_json::Value;
    use std::fs;
    use std::path::PathBuf;

    /// A canvas written in a folder of its own, removed once the test is done.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, text: &str) -> Self {
            let folder = std::env::temp_dir()
                .join(format!("rature-duplicate-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("a.canvas"), text).unwrap();
            Self(folder)
        }

        fn board(&self) -> Board {
            Board::open_with_locks(&self.0.join("a.canvas"), self.0.join("locks")).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn ids(selected: &[&str]) -> Vec<String> {
        selected.iter().map(|id| (*id).to_owned()).collect()
    }

    /// The board with `selected` duplicated on it, as the window does, and what was done.
    fn duplicated(board: &mut Board, selected: &[&str]) -> Duplicate {
        let duplicate = duplicating(board.canvas(), &ids(selected));
        board.edit_all(duplicate.ops.clone());
        duplicate
    }

    fn node<'a>(canvas: &'a Canvas, id: &str) -> &'a Node {
        canvas.node(id).unwrap_or_else(|| panic!("no node {id}"))
    }

    /// Each field of `copy` but its id and place is the one of `of`, in the same order; its place
    /// is a step of the grid right and down of `of`'s.
    fn copies(copy: &Node, of: &Node) {
        let keys = |node: &Node| node.fields().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(copy), keys(of));
        for (key, value) in of.fields() {
            match key.as_str() {
                "id" => assert_ne!(copy.fields()[key], *value),
                "x" | "y" => assert_eq!(
                    copy.fields()[key].as_f64(),
                    value.as_f64().map(|at| at + OFFSET),
                    "{key}"
                ),
                _ => assert_eq!(copy.fields()[key], *value, "{key}"),
            }
        }
    }

    const LINKED: &str = r#"{"nodes":[
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","x":300,"y":0,"width":200,"height":100},
        {"id":"c","type":"text","text":"C","x":600,"y":0,"width":200,"height":100}
    ],"edges":[
        {"id":"ab","fromNode":"a","fromSide":"right","toNode":"b","toSide":"left","label":"to b"},
        {"id":"bc","fromNode":"b","toNode":"c"},
        {"id":"ca","fromNode":"c","toNode":"a"}
    ]}"#;

    #[test]
    fn two_linked_cards_make_two_cards_and_an_edge_selected_and_one_undo_takes_them_away() {
        let folder = Folder::new("linked", LINKED);
        let mut board = folder.board();
        let before = board.canvas().clone();
        let done = duplicated(&mut board, &["a", "b"]);
        let canvas = board.canvas();
        assert_eq!(canvas.nodes().len(), 5);
        // `ab` alone: `bc` and `ca` reach `c`, which is not selected.
        assert_eq!(canvas.edges().len(), 4);
        // The copies are the selection, in its order, with ids of their own.
        let [a, b] = done.copies.as_slice() else {
            panic!("two copies: {:?}", done.copies);
        };
        assert!(!["a", "b", "c", "ab", "bc", "ca"].contains(&a.as_str()));
        assert_ne!(a, b);
        copies(node(canvas, a), node(&before, "a"));
        copies(node(canvas, b), node(&before, "b"));
        let edge = canvas.edges().last().unwrap();
        assert_eq!(edge.source_node(), Some(a.as_str()));
        assert_eq!(edge.target_node(), Some(b.as_str()));
        assert_eq!(edge.label(), Some("to b"));
        assert!(!["ab", "bc", "ca", a.as_str(), b.as_str()].contains(&edge.id().unwrap()));
        // One action: one undo gives the canvas back as it was, and one redo does it again.
        assert!(board.undo());
        assert_eq!(*board.canvas(), before);
        assert!(!board.can_undo());
        assert!(board.redo());
        assert_eq!(board.canvas().nodes().len(), 5);
        // Written once, as one action.
        assert!(matches!(
            board.save(),
            Ok(Saved::Done { written: true, .. })
        ));
        let written = Canvas::read(&fs::read_to_string(folder.0.join("a.canvas")).unwrap());
        assert_eq!(written.nodes().len(), 5);
        assert_eq!(written.edges().len(), 4);
    }

    #[test]
    fn an_edge_to_a_card_not_selected_is_not_copied() {
        let canvas = Canvas::read(LINKED);
        let done = duplicating(&canvas, &ids(&["b"]));
        // `b` alone: one card, none of its three edges.
        assert_eq!(done.ops.len(), 1);
        assert_eq!(done.copies.len(), 1);
        // Nothing selected, or what is not there: nothing to do.
        assert_eq!(duplicating(&canvas, &[]), Duplicate::default());
        assert_eq!(duplicating(&canvas, &ids(&["ab"])), Duplicate::default());
    }

    #[test]
    fn a_group_brings_the_cards_inside_it_below_them() {
        let text = r#"{"nodes":[
            {"id":"g","type":"group","label":"G","x":0,"y":0,"width":500,"height":300},
            {"id":"a","type":"text","text":"A","x":20,"y":20,"width":200,"height":100},
            {"id":"b","type":"text","text":"B","x":260,"y":20,"width":200,"height":100},
            {"id":"out","type":"text","text":"Out","x":600,"y":0,"width":200,"height":100},
            {"id":"half","type":"text","text":"Half","x":400,"y":200,"width":200,"height":200}
        ],"edges":[
            {"id":"ab","fromNode":"a","toNode":"b"},
            {"id":"bo","fromNode":"b","toNode":"out"}
        ]}"#;
        let folder = Folder::new("group", text);
        let mut board = folder.board();
        let before = board.canvas().clone();
        let done = duplicated(&mut board, &["g"]);
        let canvas = board.canvas();
        // The group and the two cards inside it; not the one outside, nor the one half in.
        assert_eq!(canvas.nodes().len(), 8);
        let [group] = done.copies.as_slice() else {
            panic!("the group's copy selected alone: {:?}", done.copies);
        };
        // Its copy under every card, as a group framed is.
        assert_eq!(canvas.nodes()[0].id(), Some(group.as_str()));
        copies(&canvas.nodes()[0], node(&before, "g"));
        let added: Vec<&Node> = canvas.nodes()[6..].iter().collect();
        copies(added[0], node(&before, "a"));
        copies(added[1], node(&before, "b"));
        // The edge between the two cards, not the one to the card outside.
        assert_eq!(canvas.edges().len(), 3);
        let edge = canvas.edges().last().unwrap();
        assert_eq!(edge.source_node(), added[0].id());
        assert_eq!(edge.target_node(), added[1].id());
        assert!(board.undo());
        assert_eq!(*board.canvas(), before);
    }

    #[test]
    fn captions_styles_colours_and_unknown_fields_are_copied_as_they_are() {
        let text = r#"{"nodes":[
            {"id":"i","type":"file","file":"a.png","x":10.5,"y":-40,"width":400,"height":300,"color":"4","rature-caption":"A photo","rature-style":"sketch","later":{"kept":[1,2]}}
        ],"edges":[]}"#;
        let canvas = Canvas::read(text);
        let mut left = canvas.clone();
        let done = duplicating(&canvas, &ids(&["i"]));
        for op in &done.ops {
            op.apply(&mut left, &mut Default::default());
        }
        let copy = node(&left, &done.copies[0]);
        let of = node(&canvas, "i");
        assert_eq!(copy.caption(), Some("A photo"));
        assert_eq!(copy.style(), Some("sketch"));
        assert_eq!(copy.fields()["later"], of.fields()["later"]);
        assert_eq!(copy.fields()["color"], Value::from("4"));
        // A place moved is rounded, as a card moved is.
        assert_eq!(copy.fields()["x"], Value::from(31));
        assert_eq!(copy.fields()["y"], Value::from(-20));
        let keys = |node: &Node| node.fields().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(copy), keys(of));
    }

    #[test]
    fn a_stroke_selected_is_copied_with_its_points_beside_the_cards() {
        let text = r#"{"nodes":[
            {"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100}
        ],"edges":[],"rature":{"strokes":[
            {"id":"s","x":100,"y":200,"size":4,"color":"2","points":[[0,0],[10.5,3]],"pressure":"kept"},
            {"id":"t","x":0,"y":0,"size":4,"points":[[0,0],[5,5]]}
        ]}}"#;
        let folder = Folder::new("stroke", text);
        let mut board = folder.board();
        let before = board.canvas().clone();
        let done = duplicated(&mut board, &["s", "a"]);
        let canvas = board.canvas();
        assert_eq!(canvas.nodes().len(), 2);
        assert_eq!(canvas.strokes().len(), 3);
        let [stroke, card] = done.copies.as_slice() else {
            panic!("two copies: {:?}", done.copies);
        };
        copies(node(canvas, card), node(&before, "a"));
        let copy = canvas.stroke(stroke).unwrap();
        let of = before.stroke("s").unwrap();
        assert_eq!(copy.place(), Some((120., 220.)));
        assert_eq!(copy.offsets(), of.offsets());
        assert_eq!(copy.fields()["pressure"], of.fields()["pressure"]);
        assert_eq!(copy.color(), of.color());
        assert!(board.undo());
        assert_eq!(*board.canvas(), before);
    }
}
