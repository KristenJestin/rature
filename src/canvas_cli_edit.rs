//! `rature canvas edit` and `rature canvas create`: a canvas changed, or made, by operations.
//!
//! A call's operations are checked first as they are given (their fields and their values),
//! then, under the canvas's lock, against the canvas as the disk holds it: one after the other,
//! each made into an operation of [`crate::canvas_ops`] and applied to the canvas the ones
//! before it leave. All of them go through, or none: the first that cannot is named in the
//! error, and nothing is written. The result is written once, by [`canvas_board::update_in`] (or
//! [`canvas_board::create_in`]): the window's own write, under the same lock, so that the window
//! and the command line never lose each other's changes; through the canvas's folder opened, its
//! lock named after the path that folder has, as the window names it.
//!
//! An operation names a node, an edge or a stroke of the pen by its `id` (`set_style` several
//! nodes and edges, in `ids`), or by the `ref` an earlier operation of the call gave the one it
//! added. It touches only the fields it names, set on the canvas as it is when it is written:
//! what the user changed elsewhere meanwhile stays.
//!
//! A stroke's points come from outside: each is checked (two numbers, not too far) and their
//! count bounded to what the window draws a stroke through, before any file is read.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::canvas::{self, Canvas, Color, Edge, Node, NodeKind, Stroke, revision};
use crate::canvas_board;
use crate::canvas_caption;
use crate::canvas_cli::{self, Failure};
use crate::canvas_files;
use crate::canvas_ops::{Op, Report, Target};
use crate::canvas_sketch::{self as sketch, Style};
use crate::fsio::Update;
use crate::pen;
use crate::wikilink::Bounds;

const OPS: [&str; 12] = [
    "add_node",
    "update_node",
    "delete_node",
    "add_edge",
    "update_edge",
    "delete_edge",
    "to_front",
    "to_back",
    "set_style",
    "add_stroke",
    "move_stroke",
    "delete_stroke",
];

/// The fields an operation takes, besides `op`.
const ADD_NODE: [&str; 14] = [
    "ref",
    "type",
    "text",
    "file",
    "subpath",
    canvas_caption::FIELD,
    "url",
    "label",
    "x",
    "y",
    "width",
    "height",
    "color",
    "near",
];
/// `alone` last: it is no change of its own.
const UPDATE_NODE: [&str; 14] = [
    "id",
    "x",
    "y",
    "width",
    "height",
    "color",
    "text",
    "replace",
    "label",
    "url",
    "file",
    "subpath",
    canvas_caption::FIELD,
    "alone",
];
const ADD_EDGE: [&str; 9] = [
    "ref", "from", "to", "fromSide", "toSide", "fromEnd", "toEnd", "label", "color",
];
const UPDATE_EDGE: [&str; 9] = [
    "id", "from", "to", "fromSide", "toSide", "fromEnd", "toEnd", "label", "color",
];
const ADD_STROKE: [&str; 6] = ["ref", "points", "x", "y", "size", "color"];
const MOVE_STROKE: [&str; 3] = ["id", "x", "y"];
/// The thickest stroke taken, in canvas pixels: the pen draws [`pen::SIZE`] thick.
const THICKEST: f64 = 64.;
/// How far from the canvas's origin a stroke's point, or its place, may be, in canvas pixels:
/// far past any board, and near enough that a tenth of a pixel stays exact, so that a file made
/// to break the sums the window works out is refused here.
const FARTHEST: f64 = 1e9;
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const ENDS: [&str; 2] = ["none", "arrow"];
const COLOR: &str = "\"1\" to \"6\" (red, orange, yellow, green, cyan, purple) or \"#RRGGBB\"";
/// The values of a node's or an edge's own style.
const STYLES: [&str; 2] = [Style::Draw.name(), Style::Clean.name()];

/// The fields of each type of card, besides those of every card.
const CONTENT: [(&str, &[&str]); 4] = [
    ("text", &["text"]),
    ("file", &["file", "subpath", canvas_caption::FIELD]),
    ("link", &["url"]),
    ("group", &["label"]),
];

/// What one operation asks, its fields checked.
#[derive(Debug)]
enum Edit {
    AddNode(NewNode),
    UpdateNode {
        id: String,
        /// The fields set (`None`: removed), in the order given.
        fields: Vec<(&'static str, Option<Value>)>,
        /// `old` and `new`.
        replace: Option<(String, String)>,
        /// A group moved without the cards inside it.
        alone: bool,
    },
    DeleteNode {
        id: String,
    },
    AddEdge(NewEdge),
    UpdateEdge {
        id: String,
        from: Option<String>,
        to: Option<String>,
        fields: Vec<(&'static str, Option<Value>)>,
    },
    DeleteEdge {
        id: String,
    },
    ToFront {
        id: String,
    },
    ToBack {
        id: String,
    },
    /// Nodes and edges given their own outline style, or left to the canvas's (`None`).
    SetStyle {
        ids: Vec<String>,
        style: Option<String>,
    },
    AddStroke(NewStroke),
    MoveStroke {
        id: String,
        x: Option<f64>,
        y: Option<f64>,
    },
    DeleteStroke {
        id: String,
    },
}

#[derive(Debug)]
struct NewStroke {
    name: Option<String>,
    /// On the canvas, each checked.
    points: Vec<[f64; 2]>,
    size: f64,
    color: Option<String>,
}

#[derive(Debug)]
struct NewNode {
    name: Option<String>,
    kind: &'static str,
    /// Its text, file and subpath, url or label, in the order Obsidian writes them; a file's
    /// caption after them.
    content: Vec<(&'static str, Value)>,
    place: Option<(f64, f64)>,
    width: Option<f64>,
    height: Option<f64>,
    color: Option<String>,
    near: Option<String>,
    /// A file card's size when its file is an image and no size is given: as wide as a card the
    /// window makes from an image dropped on it, as high as the image's aspect makes it.
    image: Option<(f64, f64)>,
}

#[derive(Debug)]
struct NewEdge {
    name: Option<String>,
    from: String,
    to: String,
    /// Its sides and ends, label and colour, in the order Obsidian writes them.
    fields: Vec<(&'static str, Value)>,
}

/// One operation of a call, with what names it in an error (`ops[2] (update_node)`).
#[derive(Debug)]
struct Step {
    label: String,
    edit: Edit,
}

impl Step {
    fn fail(&self, code: &'static str, what: String) -> Failure {
        fail(&self.label, code, what)
    }
}

/// An operation's failure: `what` is a sentence or more.
fn fail(label: &str, code: &'static str, what: String) -> Failure {
    Failure::new(code, format!("{label}: {what} Nothing was applied."))
}

/// What the operations did, as the tools give it.
#[derive(Debug, Default)]
struct Applied {
    /// Each `ref` (or, for an addition without one, its label), with the id given.
    created: Map<String, Value>,
    created_ids: HashSet<String>,
    changed: Vec<String>,
    deleted: Vec<String>,
    /// The file cards whose `file` an operation set, added or changed, in order.
    filed: Vec<String>,
    /// What the answer warns of, the write done all the same: sentences.
    problems: Vec<String>,
}

impl Applied {
    fn output(mut self, text: &str) -> Value {
        // A node changed, then deleted, is deleted.
        let deleted: HashSet<&String> = self.deleted.iter().collect();
        self.changed.retain(|id| !deleted.contains(id));
        let mut output = json!({
            "revision": revision(text),
            "created": self.created,
            "changed": self.changed,
            "deleted": self.deleted,
        });
        if !self.problems.is_empty() {
            output["problems"] = self.problems.into();
        }
        output
    }

    fn filed(&mut self, id: &str) {
        if !self.filed.iter().any(|f| f == id) {
            self.filed.push(id.into());
        }
    }

    /// Warns of each file card whose file the operations set and which is not there, found as
    /// the window finds it (`images`): a path given wrong is written, and said (#105); and of
    /// each card added, changed or given a file which shows one the window refuses, out of the
    /// vault.
    fn check_files(&mut self, canvas: &Canvas, images: &mut Images) {
        let Images { root, bounds, .. } = images;
        let named: HashSet<&str> = self
            .created_ids
            .iter()
            .chain(&self.changed)
            .chain(&self.filed)
            .map(String::as_str)
            .collect();
        let mut refused = HashSet::new();
        for node in canvas.nodes() {
            let Some(id) = node.id().filter(|id| named.contains(id)) else {
                continue;
            };
            if let Some(why) = outside_file(node, root, bounds) {
                self.problems.push(why);
                refused.insert(id);
            }
        }
        for id in &self.filed {
            if refused.contains(id.as_str()) {
                continue;
            }
            let Some(file) = canvas.node(id).and_then(Node::file) else {
                continue;
            };
            if !root.find(file).exists() {
                self.problems.push(format!(
                    "The file card {id} shows {file:?}, which is not there: its path is from the root of the vault the canvas is in, else from the canvas's folder. The card was written all the same."
                ));
            }
        }
    }

    fn changed(&mut self, id: &str) {
        if !self.created_ids.contains(id) && !self.changed.iter().any(|c| c == id) {
            self.changed.push(id.into());
        }
    }

    fn deleted(&mut self, id: &str) {
        if !self.deleted.iter().any(|d| d == id) {
            self.deleted.push(id.into());
        }
    }
}

/// What is said of `node`, a file card or a group with a background image, when the window
/// refuses the file it shows, out of `bounds` once found from `root`: looked for, never opened.
pub(crate) fn outside_file(
    node: &Node,
    root: &mut canvas::CardRoot,
    bounds: &Bounds,
) -> Option<String> {
    let (file, said) = match node.kind()? {
        NodeKind::File => (node.file()?, "file card"),
        NodeKind::Group => (node.background()?, "background image of the group"),
        _ => return None,
    };
    if file.trim().is_empty() {
        return None;
    }
    bounds.refuses(&root.find(file))?;
    Some(format!(
        "The {said} {} shows {file:?}, which the window refuses to show: {}, symbolic links followed.",
        node.id().unwrap_or_default(),
        bounds.outside()
    ))
}

/// What is said of `node`, a group whose background image the window looks for and does not draw,
/// saying why at the group's foot: not there, a folder, or an image that cannot be read or drawn.
/// Reads the image: one out of the vault is [`outside_file`]'s to say, and is not to come here.
pub(crate) fn undrawn_background(node: &Node, root: &mut canvas::CardRoot) -> Option<String> {
    let file = match node.kind()? {
        NodeKind::Group => node.background()?,
        _ => return None,
    };
    if file.trim().is_empty() {
        return None;
    }
    let gone = |kind: ErrorKind| matches!(kind, ErrorKind::NotFound | ErrorKind::NotADirectory);
    let path = root.find(file);
    let why: String = match std::fs::metadata(&path) {
        Err(error) if gone(error.kind()) => "it is not there".into(),
        Err(error) => format!("it cannot be read: {error}"),
        Ok(meta) if meta.is_dir() => "it is a folder, not a file".into(),
        // A file not named as an image: the group says nothing of it on the board either.
        Ok(_) if !canvas::is_card_image(&path) => return None,
        Ok(_) => {
            let error = canvas_files::picture(&path).err()?;
            format!("it cannot be drawn: {error}")
        }
    };
    Some(format!(
        "The background image of the group {} shows {file:?}, which the window does not draw: {why}.",
        node.id().unwrap_or_default()
    ))
}

/// The operations of OPS, read and checked, before any file is: `empty` says whether none at
/// all is allowed.
fn parse_ops(text: &str, empty: bool) -> Result<Vec<Step>, Failure> {
    let ops = match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(ops)) => ops,
        Ok(other) => {
            return Err(Failure::invalid(format!(
                "OPS must be a JSON array of operations, each an object with `op` (`rature canvas --help` lists them), not {}. Nothing was applied.",
                kind_of(&other)
            )));
        }
        Err(error) => {
            return Err(Failure::invalid(format!(
                "OPS is not JSON ({error}): give a JSON array of operations, each an object with `op` (`rature canvas --help` lists them). Nothing was applied."
            )));
        }
    };
    if ops.is_empty() && !empty {
        return Err(Failure::invalid(
            "OPS is empty: give at least one operation. Nothing was applied.".into(),
        ));
    }
    let mut names = HashSet::new();
    ops.iter()
        .enumerate()
        .map(|(index, op)| parse_op(index, op, &mut names))
        .collect()
}

/// What a JSON value is, for an error.
fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// Why a file card's file is no image, by its name alone.
const NOT_NAMED: &str = "its name is not a png's, a jpeg's, an svg's, a gif's or a webp's";

/// The files the operations' file cards show, looked at as the window looks at them: an image
/// when its name is a png's, a jpeg's, an svg's, a gif's or a webp's ([`canvas::is_card_image`])
/// and its content one the window draws, read from its header, an animation's frames counted
/// ([`canvas_files::picture`]); else why not. One out of the vault is refused, never opened. Each
/// file is looked at once a call, found from the canvas's [`canvas::CardRoot`].
struct Images {
    root: canvas::CardRoot,
    /// What the files may not lead out of. No folder is shown beside the command line: outside a
    /// vault, nothing bounds them.
    bounds: Bounds,
    seen: HashMap<String, Result<canvas_files::Picture, String>>,
}

impl Images {
    fn new(root: canvas::CardRoot) -> Self {
        Self {
            bounds: Bounds::new(&root.folder, None),
            root,
            seen: HashMap::new(),
        }
    }

    /// The image a file card showing `file` shows, or why it shows none.
    fn picture(&mut self, file: &str) -> Result<canvas_files::Picture, String> {
        if let Some(seen) = self.seen.get(file) {
            return seen.clone();
        }
        let seen = if canvas::is_card_image(Path::new(file)) {
            let path = self.root.find(file);
            match self.bounds.refuses(&path) {
                Some(_) => Err(self.bounds.outside()),
                // Said on the terminal, the path the canvas names in it: no control character.
                None => canvas_files::picture(&path).map_err(|error| {
                    let said = error.to_string();
                    said.chars()
                        .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
                        .collect()
                }),
            }
        } else {
            Err(NOT_NAMED.into())
        };
        self.seen.insert(file.into(), seen.clone());
        seen
    }

    /// Looks at the files `steps` name, before the canvas's lock is taken: under it, only a
    /// card's own file, which no operation names, is looked at.
    fn look(&mut self, steps: &[Step]) {
        for step in steps {
            let file = match &step.edit {
                Edit::AddNode(new) => new
                    .content
                    .iter()
                    .find(|(key, _)| *key == "file")
                    .map(|(_, file)| file),
                Edit::UpdateNode { fields, .. } => fields
                    .iter()
                    .find(|(key, _)| *key == "file")
                    .and_then(|(_, file)| file.as_ref()),
                _ => None,
            };
            if let Some(file) = file.and_then(Value::as_str) {
                let _ = self.picture(file);
            }
        }
    }
}

/// Gives each file card added without a size whose file is an image (png, jpeg, svg, gif, webp)
/// the size the window gives one dropped on it ([`Images`]): a file that cannot be read as an
/// image keeps a file card's size.
fn size_images(steps: &mut [Step], images: &mut Images) {
    for step in steps {
        let Edit::AddNode(new) = &mut step.edit else {
            continue;
        };
        if new.kind != "file" || (new.width.is_some() && new.height.is_some()) {
            continue;
        }
        let Some(file) = new
            .content
            .iter()
            .find(|(key, _)| *key == "file")
            .and_then(|(_, file)| file.as_str())
        else {
            continue;
        };
        if let Ok(picture) = images.picture(file) {
            new.image = Some(canvas::image_card_size(
                f64::from(picture.width),
                f64::from(picture.height),
            ));
        }
    }
}

/// What the file cards of the canvas `asked` (`real`, links followed) start from: looked for up
/// the path it was given, made absolute, links not followed, as the window looks for it from the
/// path it opened.
pub(crate) fn cards_root(asked: &Path, real: &Path) -> canvas::CardRoot {
    let folder = std::path::absolute(asked)
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .or_else(|| real.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    canvas::CardRoot::new(&folder)
}

/// `rature canvas edit FILE OPS [--if-revision REV]`.
pub(crate) fn edit(asked: &Path, ops: &str, if_revision: Option<&str>) -> Result<Value, Failure> {
    // No operation at all, with a revision: that revision checked, nothing written.
    let mut steps = parse_ops(ops, if_revision.is_some())?;
    let real = canvas_cli::canvas_file(asked)?;
    let (folder, name) = canvas_cli::open_folder(&real, asked)?;
    let mut images = Images::new(cards_root(asked, &real));
    images.look(&steps);
    size_images(&mut steps, &mut images);
    let path = asked.display().to_string();
    let path = path.as_str();
    // What the last try found: the file is read again when it changed meanwhile.
    let mut found = None;
    let locks = canvas_board::runtime_locks();
    let update = canvas_board::update_in(&folder, name, &locks, |now| {
        let (result, text) = match edit_text(now, path, if_revision, &steps, &mut images) {
            Ok((applied, text)) => (Ok(applied), text),
            Err(error) => (Err(error), None),
        };
        found = Some(result);
        text
    })
    .map_err(|error| write_error(path, &error))?;
    let text = match update {
        Update::Busy => return Err(busy(path)),
        Update::Written { after, .. } => after,
        Update::Left(text) => text,
    };
    let applied = found.expect("the edit was asked for the text")?;
    Ok(applied.output(&text))
}

/// The operations applied to `now`, the disk's text: what they did, and the text to write
/// (`None` when it is `now`).
fn edit_text(
    now: &str,
    path: &str,
    if_revision: Option<&str>,
    steps: &[Step],
    images: &mut Images,
) -> Result<(Applied, Option<String>), Failure> {
    if let Some(asked) = if_revision {
        let current = revision(now);
        if asked != current {
            return Err(Failure::new(
                "stale",
                format!(
                    "{path} changed since revision {asked}: its revision is {current} now. Read it again with `rature canvas read` and make the operations on what it holds, or leave --if-revision out to have them replayed by id on the file as it is. Nothing was applied."
                ),
            ));
        }
    }
    if steps.is_empty() {
        return Ok((Applied::default(), None));
    }
    let mut canvas = Canvas::read(now);
    let problems = canvas.problems();
    if !problems.is_empty() {
        return Err(Failure::new(
            "not_a_canvas",
            format!(
                "{path} cannot be changed while it is not a valid canvas: {}. Mend the file first. Nothing was applied.",
                said(&problems)
            ),
        ));
    }
    let mut applied = apply(&mut canvas, steps, images)?;
    let text = written(&canvas, path)?;
    applied.check_files(&canvas, images);
    Ok((applied, (text != now).then_some(text)))
}

/// `rature canvas create FILE [OPS]`: the operations applied to an empty canvas.
pub(crate) fn create(asked: &Path, ops: Option<&str>) -> Result<Value, Failure> {
    let mut steps = match ops {
        Some(ops) => parse_ops(ops, true)?,
        None => Vec::new(),
    };
    let real = canvas_cli::new_canvas_file(asked)?;
    let (folder, name) = canvas_cli::open_folder(&real, asked)?;
    let mut images = Images::new(cards_root(asked, &real));
    images.look(&steps);
    size_images(&mut steps, &mut images);
    let path = asked.display().to_string();
    let mut canvas = Canvas::default();
    let mut applied = apply(&mut canvas, &steps, &mut images)?;
    let text = written(&canvas, &path)?;
    applied.check_files(&canvas, &mut images);
    match canvas_board::create_in(&folder, name, &canvas_board::runtime_locks(), &text) {
        Ok(Update::Busy) => Err(busy(&path)),
        Ok(_) => Ok(applied.output(&text)),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(canvas_cli::exists(asked))
        }
        Err(error) => Err(Failure::io_doing(asked, "written", &error)),
    }
}

/// OPS applied to the canvas whose text is `now`, in `folder`, as `rature canvas edit` applies
/// them, with no lock and nothing written: the text it would write, and what it would print. The
/// writing guide's examples of operations are checked with it.
#[cfg(test)]
pub(crate) fn replayed(now: &str, ops: &str, folder: &Path) -> Result<(String, Value), Failure> {
    let mut steps = parse_ops(ops, false)?;
    let mut images = Images::new(canvas::CardRoot::new(folder));
    images.look(&steps);
    size_images(&mut steps, &mut images);
    let (applied, text) = edit_text(now, "the canvas", None, &steps, &mut images)?;
    let text = text.unwrap_or_else(|| now.to_owned());
    let output = applied.output(&text);
    Ok((text, output))
}

fn written(canvas: &Canvas, path: &str) -> Result<String, Failure> {
    canvas.write().map_err(|problems| {
        Failure::invalid(format!(
            "The operations would leave {path} an invalid canvas: {}. Nothing was applied.",
            said(&problems)
        ))
    })
}

fn said(problems: &[canvas::Problem]) -> String {
    problems
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

fn busy(path: &str) -> Failure {
    Failure::new(
        "busy",
        format!(
            "{path} was being written by another program at each try: nothing was applied. Try again."
        ),
    )
}

fn write_error(path: &str, error: &std::io::Error) -> Failure {
    if error.kind() == std::io::ErrorKind::InvalidData {
        return Failure::new(
            "not_a_canvas",
            format!("{path} is not a canvas: it is not UTF-8 text. Nothing was applied."),
        );
    }
    Failure::io_doing(Path::new(path), "written", error)
}

/// The fields of one operation, read with errors that name it.
struct Args<'a> {
    label: &'a str,
    fields: &'a Map<String, Value>,
}

impl Args<'_> {
    fn invalid(&self, what: String) -> Failure {
        fail(self.label, "invalid", what)
    }

    /// Refuses a field the operation does not take.
    fn only(&self, op: &str, allowed: &[&str]) -> Result<(), Failure> {
        match self
            .fields
            .keys()
            .find(|key| *key != "op" && !allowed.contains(&key.as_str()))
        {
            Some(key) => Err(self.invalid(format!(
                "`{key}` is not a field of {op}, which takes {}.",
                allowed
                    .iter()
                    .map(|field| format!("`{field}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
            None => Ok(()),
        }
    }

    fn has(&self, key: &str) -> bool {
        self.fields.contains_key(key)
    }

    /// A string; `null` or left out, `None`.
    fn string(&self, key: &str) -> Result<Option<String>, Failure> {
        match self.fields.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(other) => Err(self.invalid(format!("`{key}` must be a string, not {other}."))),
        }
    }

    /// A string that is not empty: an id, a ref, a path, an address.
    fn name(&self, key: &str) -> Result<Option<String>, Failure> {
        match self.string(key)? {
            Some(name) if name.is_empty() => {
                Err(self.invalid(format!("`{key}` must not be empty.")))
            }
            name => Ok(name),
        }
    }

    fn required(&self, key: &str, what: &str) -> Result<String, Failure> {
        self.name(key)?
            .ok_or_else(|| self.invalid(format!("`{key}` is required: {what}.")))
    }

    fn number(&self, key: &str) -> Result<Option<f64>, Failure> {
        match self.fields.get(key) {
            None => Ok(None),
            Some(value) => value.as_f64().map(Some).ok_or_else(|| {
                self.invalid(format!(
                    "`{key}` must be a number (canvas pixels), not {value}."
                ))
            }),
        }
    }

    /// A coordinate of a stroke's place: near enough the origin.
    fn place(&self, key: &str) -> Result<Option<f64>, Failure> {
        match self.number(key)? {
            Some(value) if !value.is_finite() || value.abs() > FARTHEST => Err(self.invalid(format!(
                "`{key}` is too far: a stroke lies within {FARTHEST} canvas pixels of the origin, and {value} is not."
            ))),
            value => Ok(value),
        }
    }

    /// A stroke's points, `[x, y]` pairs from `from`: where they are on the canvas, each checked.
    fn points(&self, from: [f64; 2]) -> Result<Vec<[f64; 2]>, Failure> {
        let list = match self.fields.get("points") {
            None | Some(Value::Null) => {
                return Err(self.invalid(
                    "`points` is required: the points the stroke goes through, [[x, y], ...]."
                        .into(),
                ));
            }
            Some(Value::Array(list)) => list,
            Some(other) => {
                return Err(self.invalid(format!(
                    "`points` must be a list of [x, y] pairs, not {}.",
                    kind_of(other)
                )));
            }
        };
        if list.is_empty() {
            return Err(
                self.invalid("`points` must hold one point at least (one alone is a dot).".into())
            );
        }
        if list.len() > pen::MOST {
            return Err(self.invalid(format!(
                "`points` must hold {} points at most, not {}: as many as the window draws a stroke through.",
                pen::MOST,
                list.len()
            )));
        }
        list.iter()
            .enumerate()
            .map(|(index, point)| {
                let pair = match point.as_array().map(Vec::as_slice) {
                    Some([x, y]) => x.as_f64().zip(y.as_f64()),
                    _ => None,
                };
                let Some((x, y)) = pair else {
                    return Err(self.invalid(format!(
                        "`points[{index}]` must be [x, y], two numbers (canvas pixels), not {}.",
                        shown(point)
                    )));
                };
                let at = [from[0] + x, from[1] + y];
                if at.iter().any(|v| !v.is_finite() || v.abs() > FARTHEST) {
                    return Err(self.invalid(format!(
                        "`points[{index}]` is too far: a stroke lies within {FARTHEST} canvas pixels of the origin."
                    )));
                }
                Ok(at)
            })
            .collect()
    }

    /// A width or a height: a whole number of pixels, one at least.
    fn size(&self, key: &str) -> Result<Option<f64>, Failure> {
        match self.number(key)? {
            Some(size) if size.round() < 1. => Err(self.invalid(format!(
                "`{key}` must be 1 or more (canvas pixels), not {size}."
            ))),
            size => Ok(size.map(f64::round)),
        }
    }

    fn color(&self) -> Result<Option<String>, Failure> {
        match self.string("color")? {
            Some(color) if matches!(Color::parse(&color), Color::Other(_)) => {
                Err(self.invalid(format!("`color` must be {COLOR}, not {color:?}.")))
            }
            color => Ok(color),
        }
    }

    /// One of `allowed`.
    fn one_of(&self, key: &str, allowed: &[&str]) -> Result<Option<String>, Failure> {
        match self.string(key)? {
            Some(value) if !allowed.contains(&value.as_str()) => Err(self.invalid(format!(
                "`{key}` must be one of {}, not {value:?}.",
                allowed.join(", ")
            ))),
            value => Ok(value),
        }
    }

    /// A file card's caption: a string, never an object or a list (Obsidian up to 1.6.5 could not
    /// read a canvas holding one); a blank one, `""` or `null` is none.
    fn caption(&self) -> Result<Option<String>, Failure> {
        let caption = self.string(canvas_caption::FIELD)?;
        Ok(caption
            .as_deref()
            .and_then(canvas_caption::stored)
            .map(str::to_string))
    }

    fn subpath(&self) -> Result<Option<String>, Failure> {
        match self.string("subpath")? {
            Some(subpath) if !subpath.starts_with('#') => Err(self.invalid(format!(
                "`subpath` must begin with # (a heading or a block of the file: \"#Heading\"), not {subpath:?}."
            ))),
            subpath => Ok(subpath),
        }
    }

    /// The `ref` an addition is given, once in the call.
    fn reference(&self, names: &mut HashSet<String>) -> Result<Option<String>, Failure> {
        let Some(name) = self.name("ref")? else {
            return Ok(None);
        };
        if name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        {
            return Err(self.invalid(format!(
                "`ref` must be 1 to 64 letters, digits or _ - . :, not {name:?}."
            )));
        }
        if !names.insert(name.clone()) {
            return Err(self.invalid(format!(
                "the ref {name} is given twice in this call: give each addition its own."
            )));
        }
        Ok(Some(name))
    }

    /// A field an update sets, or removes with `null`.
    fn set_or_remove(
        &self,
        key: &'static str,
        read: impl Fn(&Self) -> Result<Option<String>, Failure>,
        fields: &mut Vec<(&'static str, Option<Value>)>,
    ) -> Result<(), Failure> {
        if self.has(key) {
            fields.push((key, read(self)?.map(Value::from)));
        }
        Ok(())
    }

    /// A field an update sets, which cannot be removed.
    fn set(
        &self,
        key: &'static str,
        read: impl Fn(&Self) -> Result<Option<String>, Failure>,
        fields: &mut Vec<(&'static str, Option<Value>)>,
        what: &str,
    ) -> Result<(), Failure> {
        if self.has(key) {
            let value = read(self)?
                .ok_or_else(|| self.invalid(format!("`{key}` cannot be removed: give {what}.")))?;
            fields.push((key, Some(value.into())));
        }
        Ok(())
    }
}

/// Reads operation `index` of `ops`.
fn parse_op(index: usize, op: &Value, names: &mut HashSet<String>) -> Result<Step, Failure> {
    let at = format!("ops[{index}]");
    let Value::Object(fields) = op else {
        return Err(fail(
            &at,
            "invalid",
            format!(
                "an operation must be an object with `op`, one of {}.",
                OPS.join(", ")
            ),
        ));
    };
    let name = match fields.get("op") {
        Some(Value::String(name)) if OPS.contains(&name.as_str()) => name.as_str(),
        other => {
            return Err(fail(
                &at,
                "invalid",
                format!(
                    "`op` must be one of {}, not {}.",
                    OPS.join(", "),
                    other.map_or("nothing".into(), Value::to_string)
                ),
            ));
        }
    };
    let label = format!("{at} ({name})");
    let args = Args {
        label: &label,
        fields,
    };
    let id = |args: &Args| -> Result<String, Failure> {
        args.only(name, &["id"])?;
        args.required(
            "id",
            "the id of the node or edge, or the ref of one added before",
        )
    };
    let edit = match name {
        "add_node" => Edit::AddNode(add_node(&args, names)?),
        "update_node" => update_node(&args)?,
        "delete_node" => Edit::DeleteNode { id: id(&args)? },
        "add_edge" => Edit::AddEdge(add_edge(&args, names)?),
        "update_edge" => update_edge(&args)?,
        "delete_edge" => Edit::DeleteEdge { id: id(&args)? },
        "to_front" => Edit::ToFront { id: id(&args)? },
        "to_back" => Edit::ToBack { id: id(&args)? },
        "set_style" => set_style(&args)?,
        "add_stroke" => Edit::AddStroke(add_stroke(&args, names)?),
        "move_stroke" => move_stroke(&args)?,
        _ => Edit::DeleteStroke { id: id(&args)? },
    };
    Ok(Step { label, edit })
}

fn add_node(args: &Args, names: &mut HashSet<String>) -> Result<NewNode, Failure> {
    args.only("add_node", &ADD_NODE)?;
    let types = CONTENT.map(|(kind, _)| kind);
    let kind = match args.string("type")? {
        Some(kind) => match types.iter().find(|t| **t == kind) {
            Some(kind) => *kind,
            None => {
                return Err(args.invalid(format!(
                    "`type` must be one of {}, not {kind:?}.",
                    types.join(", ")
                )));
            }
        },
        None => {
            return Err(args.invalid(format!("`type` is required: one of {}.", types.join(", "))));
        }
    };
    let own = CONTENT
        .iter()
        .find(|(t, _)| *t == kind)
        .map_or(&[][..], |(_, fields)| *fields);
    for (other, fields) in CONTENT {
        for field in fields {
            if other != kind && !own.contains(field) && args.has(field) {
                return Err(args.invalid(format!(
                    "`{field}` is a field of a {other} card, and this one is a {kind} card, which takes {}.",
                    own.iter()
                        .map(|f| format!("`{f}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
        }
    }
    let mut content = Vec::new();
    match kind {
        "text" => {
            let text = args.string("text")?.ok_or_else(|| {
                args.invalid("`text` is required for a text card: its Markdown.".into())
            })?;
            content.push(("text", text.into()));
        }
        "file" => {
            let file = args.required("file", "the path of the file the card shows")?;
            let (subpath, caption) = (args.subpath()?, args.caption()?);
            // Its content is looked at once the files are read ([`Images`]).
            if caption.is_some() && !canvas::is_card_image(Path::new(&file)) {
                return Err(args.invalid(no_caption("this card", &file, NOT_NAMED)));
            }
            content.push(("file", file.into()));
            if let Some(subpath) = subpath {
                content.push(("subpath", subpath.into()));
            }
            if let Some(caption) = caption {
                content.push((canvas_caption::FIELD, caption.into()));
            }
        }
        "link" => content.push(("url", args.required("url", "the address shown")?.into())),
        _ => {
            if let Some(label) = args.string("label")? {
                content.push(("label", label.into()));
            }
        }
    }
    let place = match (args.number("x")?, args.number("y")?) {
        (Some(x), Some(y)) => Some((x.round(), y.round())),
        (None, None) => None,
        _ => {
            return Err(args
                .invalid("give both `x` and `y`, or neither, and Rature places the card.".into()));
        }
    };
    let near = args.name("near")?;
    if near.is_some() && place.is_some() {
        return Err(args.invalid(
            "`near` places a card that has no `x` and `y`: give one or the other.".into(),
        ));
    }
    Ok(NewNode {
        name: args.reference(names)?,
        kind,
        content,
        place,
        width: args.size("width")?,
        height: args.size("height")?,
        color: args.color()?,
        near,
        image: None,
    })
}

fn update_node(args: &Args) -> Result<Edit, Failure> {
    args.only("update_node", &UPDATE_NODE)?;
    let id = args.required("id", "the id of the node, or the ref of one added before")?;
    let mut fields = Vec::new();
    // A number is required where one is given: `null` is refused, as any other value.
    for key in ["x", "y"] {
        if let Some(value) = args.number(key)? {
            fields.push((key, Some(canvas::integer(value))));
        }
    }
    for key in ["width", "height"] {
        if let Some(value) = args.size(key)? {
            fields.push((key, Some(canvas::integer(value))));
        }
    }
    args.set_or_remove("color", Args::color, &mut fields)?;
    args.set("text", |a| a.string("text"), &mut fields, "a text")?;
    args.set_or_remove("label", |a| a.string("label"), &mut fields)?;
    args.set("url", |a| a.name("url"), &mut fields, "an address")?;
    args.set("file", |a| a.name("file"), &mut fields, "a path")?;
    args.set_or_remove("subpath", Args::subpath, &mut fields)?;
    args.set_or_remove(canvas_caption::FIELD, Args::caption, &mut fields)?;
    let replace = match args.fields.get("replace") {
        None | Some(Value::Null) => None,
        Some(Value::Object(replace)) => {
            let label = format!("{} `replace`", args.label);
            let inner = Args {
                label: &label,
                fields: replace,
            };
            inner.only("replace", &["old", "new"])?;
            let old = inner.required("old", "the words to change, as they are in the text")?;
            let new = inner.string("new")?.ok_or_else(|| {
                inner.invalid(
                    "`new` is required: the words to put instead (\"\" deletes them).".into(),
                )
            })?;
            Some((old, new))
        }
        Some(other) => {
            return Err(args.invalid(format!(
                "`replace` must be an object {{\"old\": ..., \"new\": ...}}, not {other}."
            )));
        }
    };
    if replace.is_some() && args.has("text") {
        return Err(args
            .invalid("give `text` (the whole text) or `replace` (words in it), not both.".into()));
    }
    let alone = match args.fields.get("alone") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(alone)) => *alone,
        Some(other) => {
            return Err(args.invalid(format!("`alone` must be true or false, not {other}.")));
        }
    };
    if fields.is_empty() && replace.is_none() {
        return Err(args.invalid(format!(
            "nothing to change: give at least one of {}.",
            UPDATE_NODE[1..UPDATE_NODE.len() - 1]
                .iter()
                .map(|f| format!("`{f}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    Ok(Edit::UpdateNode {
        id,
        fields,
        replace,
        alone,
    })
}

fn add_edge(args: &Args, names: &mut HashSet<String>) -> Result<NewEdge, Failure> {
    args.only("add_edge", &ADD_EDGE)?;
    let from = args.required(
        "from",
        "the node it starts from, by its id or the ref of one added before",
    )?;
    let to = args.required(
        "to",
        "the node it goes to, by its id or the ref of one added before",
    )?;
    let mut fields = Vec::new();
    for (key, read) in edge_fields() {
        if let Some(value) = read(args)? {
            fields.push((key, value.into()));
        }
    }
    Ok(NewEdge {
        name: args.reference(names)?,
        from,
        to,
        fields,
    })
}

type Read = fn(&Args) -> Result<Option<String>, Failure>;

/// An edge's fields besides its ends, in the order Obsidian writes them (after `fromNode` and
/// `toNode` for the sides).
fn edge_fields() -> [(&'static str, Read); 6] {
    [
        ("fromSide", |a| a.one_of("fromSide", &SIDES)),
        ("toSide", |a| a.one_of("toSide", &SIDES)),
        ("fromEnd", |a| a.one_of("fromEnd", &ENDS)),
        ("toEnd", |a| a.one_of("toEnd", &ENDS)),
        ("color", |a| a.color()),
        ("label", |a| a.string("label")),
    ]
}

fn update_edge(args: &Args) -> Result<Edit, Failure> {
    args.only("update_edge", &UPDATE_EDGE)?;
    let id = args.required("id", "the id of the edge, or the ref of one added before")?;
    let mut ends = [None, None];
    for (end, key) in ends.iter_mut().zip(["from", "to"]) {
        if args.has(key) {
            *end = Some(args.name(key)?.ok_or_else(|| {
                args.invalid(format!(
                    "`{key}` cannot be removed: an edge joins two nodes."
                ))
            })?);
        }
    }
    let [from, to] = ends;
    let mut fields = Vec::new();
    for (key, read) in edge_fields() {
        args.set_or_remove(key, read, &mut fields)?;
    }
    if fields.is_empty() && from.is_none() && to.is_none() {
        return Err(args.invalid(format!(
            "nothing to change: give at least one of {}.",
            UPDATE_EDGE[1..]
                .iter()
                .map(|f| format!("`{f}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    Ok(Edit::UpdateEdge {
        id,
        from,
        to,
        fields,
    })
}

/// `set_style`: the outline style of nodes and edges set, or removed (`null`) to leave them to
/// the canvas's: what `w` and `Shift-w` write.
fn set_style(args: &Args) -> Result<Edit, Failure> {
    args.only("set_style", &["ids", "style"])?;
    let ids = match args.fields.get("ids") {
        None | Some(Value::Null) => {
            return Err(args.invalid(
                "`ids` is required: the ids of the nodes and edges, or the refs of ones added before."
                    .into(),
            ));
        }
        Some(Value::Array(ids)) => ids
            .iter()
            .map(|id| match id {
                Value::String(id) if !id.is_empty() => Ok(id.clone()),
                other => Err(args.invalid(format!(
                    "`ids` must be an array of ids, each a string not empty, not one holding {other}."
                ))),
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(other) => {
            return Err(args.invalid(format!("`ids` must be an array of ids, not {other}.")));
        }
    };
    if ids.is_empty() {
        return Err(args.invalid("`ids` must hold at least one id.".into()));
    }
    // Left out is no removal: `null` says it.
    if !args.has("style") {
        return Err(args.invalid(format!(
            "`style` is required: one of {}, or null to leave them to the canvas's.",
            STYLES.join(", ")
        )));
    }
    Ok(Edit::SetStyle {
        ids,
        style: args.one_of("style", &STYLES)?,
    })
}

fn add_stroke(args: &Args, names: &mut HashSet<String>) -> Result<NewStroke, Failure> {
    args.only("add_stroke", &ADD_STROKE)?;
    let from = match (args.number("x")?, args.number("y")?) {
        (Some(x), Some(y)) => [x, y],
        (None, None) => [0., 0.],
        _ => {
            return Err(args.invalid(
                "give both `x` and `y` (what `points` are from), or neither (`points` are on the canvas)."
                    .into(),
            ));
        }
    };
    let points = args.points(from)?;
    let size = match args.number("size")? {
        None => pen::SIZE,
        Some(size) if !size.is_finite() || size <= 0. => {
            return Err(args.invalid(format!(
                "`size` must be more than 0 (canvas pixels), not {size}."
            )));
        }
        Some(size) if size > THICKEST => {
            return Err(args.invalid(format!(
                "`size` must be {THICKEST} at most (canvas pixels), not {size}."
            )));
        }
        Some(size) => size,
    };
    Ok(NewStroke {
        name: args.reference(names)?,
        points,
        size,
        color: args.color()?,
    })
}

fn move_stroke(args: &Args) -> Result<Edit, Failure> {
    args.only("move_stroke", &MOVE_STROKE)?;
    let id = args.required("id", "the id of the stroke, or the ref of one added before")?;
    let (x, y) = (args.place("x")?, args.place("y")?);
    if x.is_none() && y.is_none() {
        return Err(args.invalid(
            "nothing to change: give `x`, `y` or both, where the stroke's points are from.".into(),
        ));
    }
    Ok(Edit::MoveStroke { id, x, y })
}

/// A value as an error shows it: whole when it is short, else what it is.
fn shown(value: &Value) -> String {
    let text = value.to_string();
    if text.len() <= 40 {
        text
    } else {
        kind_of(value).into()
    }
}

/// The refs of a call, with what each names.
type Refs = HashMap<String, (Target, String)>;

/// Applies each step to `canvas`, in order; the first that cannot be is the error, and the
/// canvas is then to be dropped. A file card's caption goes with an image only, as `images`
/// says it.
fn apply(canvas: &mut Canvas, steps: &[Step], images: &mut Images) -> Result<Applied, Failure> {
    let mut refs = Refs::new();
    let mut applied = Applied::default();
    for step in steps {
        match &step.edit {
            Edit::AddNode(new) => {
                let content = |key| {
                    let found = new.content.iter().find(|(own, _)| *own == key);
                    found.and_then(|(_, value)| value.as_str())
                };
                if content(canvas_caption::FIELD).is_some() {
                    let file = content("file").unwrap_or_default();
                    if let Err(why) = images.picture(file) {
                        return Err(step.fail("invalid", no_caption("this card", file, &why)));
                    }
                }
                let id = free_ref(canvas, step, new.name.as_deref())?;
                let kind = match new.kind {
                    "text" => NodeKind::Text,
                    "file" => NodeKind::File,
                    "link" => NodeKind::Link,
                    _ => NodeKind::Group,
                };
                let text = new
                    .content
                    .iter()
                    .find(|(key, _)| *key == "text")
                    .and_then(|(_, text)| text.as_str());
                let (width, height) = new
                    .image
                    .unwrap_or_else(|| canvas::default_size(kind, text));
                let (width, height) = (new.width.unwrap_or(width), new.height.unwrap_or(height));
                let (x, y) = match new.place {
                    Some(place) => place,
                    None => {
                        let near = match &new.near {
                            Some(near) => {
                                let near = node_id(canvas, &refs, step, "near", near)?;
                                canvas.node(&near).and_then(Node::rect)
                            }
                            None => None,
                        };
                        canvas.free_place(width, height, near)
                    }
                };
                let mut fields = Map::new();
                fields.insert("id".into(), id.clone().into());
                fields.insert("type".into(), new.kind.into());
                for (key, value) in &new.content {
                    fields.insert((*key).into(), value.clone());
                }
                for (key, value) in [("x", x), ("y", y), ("width", width), ("height", height)] {
                    fields.insert(key.into(), canvas::integer(value));
                }
                if let Some(color) = &new.color {
                    fields.insert("color".into(), color.clone().into());
                }
                run(canvas, step, Op::add_node(Node::from_fields(fields)))?;
                if new.kind == "file" {
                    applied.filed(&id);
                }
                added(&mut applied, &mut refs, step, &new.name, Target::Node, id);
            }
            Edit::UpdateNode {
                id,
                fields,
                replace,
                alone,
            } => {
                let id = node_id(canvas, &refs, step, "id", id)?;
                let node = canvas.node(&id).expect("a node found");
                let kind = kind_name(node);
                let mut fields = fields.clone();
                for (key, _) in &fields {
                    if let Some((needed, _)) = CONTENT
                        .iter()
                        .find(|(_, own)| own.contains(key))
                        .filter(|(needed, _)| *needed != kind)
                    {
                        return Err(step.fail(
                            "invalid",
                            format!(
                                "`{key}` is a field of a {needed} card, and {id} is a {kind} card."
                            ),
                        ));
                    }
                }
                // A caption given, not removed: the file the card shows once the operation is
                // applied must be an image, the one it sets or else its own.
                let caption = fields.iter().find(|(key, _)| *key == canvas_caption::FIELD);
                let captioned = caption.is_some_and(|(_, value)| value.is_some());
                let named = caption.is_some();
                let set = fields
                    .iter()
                    .find(|(key, _)| *key == "file")
                    .and_then(|(_, file)| file.as_ref()?.as_str());
                let sets_file = set.is_some();
                if captioned {
                    let file = set.or_else(|| node.file()).unwrap_or_default();
                    if let Err(why) = images.picture(file) {
                        return Err(step.fail("invalid", no_caption(&id, file, &why)));
                    }
                }
                // The card given a file it shows no image of: its caption, which the window would
                // no longer draw nor let be typed, goes with its image.
                let stale = !named
                    && node.caption().is_some()
                    && set.is_some_and(|file| images.picture(file).is_err());
                if stale {
                    fields.push((canvas_caption::FIELD, None));
                }
                if let Some((old, new)) = replace {
                    if kind != "text" {
                        return Err(step.fail(
                            "invalid",
                            format!(
                                "`replace` changes a text card's text, and {id} is a {kind} card."
                            ),
                        ));
                    }
                    let text = node.text().unwrap_or_default();
                    match occurrences(text, old) {
                        0 => {
                            return Err(step.fail(
                                "not_found",
                                format!(
                                    "`replace`: {old:?} is not in the text of {id} now (it may have been changed meanwhile). Read it again with `rature canvas read --ids`."
                                ),
                            ));
                        }
                        1 => fields.push(("text", Some(text.replacen(old, new, 1).into()))),
                        _ => {
                            return Err(step.fail(
                                "invalid",
                                format!(
                                    "`replace`: {old:?} is in the text of {id} more than once. Give `old` with more of the words around it, so that it is there once."
                                ),
                            ));
                        }
                    }
                }
                let carried = if kind == "group" && !alone {
                    carried(canvas, &id, &fields)
                } else {
                    Vec::new()
                };
                if let Some(op) = Op::set(canvas, Target::Node, &id, fields) {
                    run(canvas, step, op)?;
                    applied.changed(&id);
                }
                // Given again as it was, a file is still one the call names.
                if sets_file {
                    applied.filed(&id);
                }
                for (inner, x, y) in carried {
                    if let Some(op) = Op::move_node(canvas, &inner, x, y) {
                        run(canvas, step, op)?;
                        applied.changed(&inner);
                    }
                }
            }
            Edit::DeleteNode { id } => {
                let id = node_id(canvas, &refs, step, "id", id)?;
                let op = Op::delete_node(canvas, &id).expect("a node found");
                if let Op::DeleteNode { edges, .. } = &op {
                    applied.deleted(&id);
                    for (_, edge) in edges {
                        if let Some(edge) = edge.id() {
                            applied.deleted(edge);
                        }
                    }
                }
                run(canvas, step, op)?;
            }
            Edit::AddEdge(new) => {
                let from = node_id(canvas, &refs, step, "from", &new.from)?;
                let to = node_id(canvas, &refs, step, "to", &new.to)?;
                let id = free_ref(canvas, step, new.name.as_deref())?;
                let mut fields = Map::new();
                fields.insert("id".into(), id.clone().into());
                fields.insert("fromNode".into(), from.into());
                let side = |key| new.fields.iter().find(|(k, _)| *k == key);
                if let Some((_, side)) = side("fromSide") {
                    fields.insert("fromSide".into(), side.clone());
                }
                fields.insert("toNode".into(), to.into());
                for (key, value) in &new.fields {
                    if *key != "fromSide" {
                        fields.insert((*key).into(), value.clone());
                    }
                }
                run(canvas, step, Op::add_edge(Edge::from_fields(fields)))?;
                added(&mut applied, &mut refs, step, &new.name, Target::Edge, id);
            }
            Edit::UpdateEdge {
                id,
                from,
                to,
                fields,
            } => {
                let id = edge_id(canvas, &refs, step, id)?;
                let mut changes = fields.clone();
                // An end is checked before it is set: an edge to no node would leave the
                // canvas one that is never written.
                for (key, field, end) in [("from", "fromNode", from), ("to", "toNode", to)] {
                    if let Some(end) = end {
                        let node = node_id(canvas, &refs, step, key, end)?;
                        changes.push((field, Some(node.into())));
                    }
                }
                if let Some(op) = Op::set(canvas, Target::Edge, &id, changes) {
                    run(canvas, step, op)?;
                    applied.changed(&id);
                }
            }
            Edit::DeleteEdge { id } => {
                let id = edge_id(canvas, &refs, step, id)?;
                let op = Op::delete_edge(canvas, &id).expect("an edge found");
                run(canvas, step, op)?;
                applied.deleted(&id);
            }
            Edit::ToFront { id } | Edit::ToBack { id } => {
                let id = node_id(canvas, &refs, step, "id", id)?;
                let op = match step.edit {
                    Edit::ToFront { .. } => Op::to_front(canvas, &id),
                    _ => Op::to_back(canvas, &id),
                };
                if let Some(op) = op {
                    run(canvas, step, op)?;
                    applied.changed(&id);
                }
            }
            Edit::SetStyle { ids, style } => {
                let value = style.clone().map(Value::from);
                for name in ids {
                    let (target, id) = any_id(canvas, &refs, step, name)?;
                    if let Some(op) = Op::set(canvas, target, &id, [(sketch::FIELD, value.clone())])
                    {
                        run(canvas, step, op)?;
                        applied.changed(&id);
                    }
                }
            }
            Edit::AddStroke(new) => {
                let id = free_ref(canvas, step, new.name.as_deref())?;
                // The window's own stroke: kept from its first point, each point to a tenth.
                let stroke = Stroke::new(&id, &new.points, new.size, new.color.as_deref());
                run(canvas, step, Op::add_stroke(stroke))?;
                added(&mut applied, &mut refs, step, &new.name, Target::Stroke, id);
            }
            Edit::MoveStroke { id, x, y } => {
                let id = stroke_id(canvas, &refs, step, id)?;
                let now = canvas.stroke(&id).expect("a stroke found").fields();
                let kept = |key| now.get(key).and_then(Value::as_f64);
                let op = match (x.or_else(|| kept("x")), y.or_else(|| kept("y"))) {
                    // The window's move.
                    (Some(x), Some(y)) => Op::move_stroke(canvas, &id, x, y),
                    // A stroke the file gives no place: only what is given.
                    _ => Op::set(
                        canvas,
                        Target::Stroke,
                        &id,
                        [("x", *x), ("y", *y)]
                            .into_iter()
                            .filter_map(|(key, value)| Some((key, Some(canvas::integer(value?))))),
                    ),
                };
                if let Some(op) = op {
                    run(canvas, step, op)?;
                    applied.changed(&id);
                }
            }
            Edit::DeleteStroke { id } => {
                let id = stroke_id(canvas, &refs, step, id)?;
                let op = Op::delete_stroke(canvas, &id).expect("a stroke found");
                run(canvas, step, op)?;
                applied.deleted(&id);
            }
        }
    }
    Ok(applied)
}

/// Why a caption is refused on the card `card`, which shows `file`: not an image, for the
/// reason `why` ([`Images`]).
fn no_caption(card: &str, file: &str, why: &str) -> String {
    format!(
        "`{}` is the caption of a card showing an image (a png, jpeg, svg, gif or webp file the window draws), and {card} shows {file:?}, which is not one ({why}): give it to an image card, or leave it out.",
        canvas_caption::FIELD
    )
}

/// Where the cards lying wholly inside the group `id` go when `fields` move it, as a drag of
/// it in the window carries them: by as much as the group, rounded to the pixel.
fn carried(canvas: &Canvas, id: &str, fields: &[(&str, Option<Value>)]) -> Vec<(String, f64, f64)> {
    let Some(group) = canvas.node(id).and_then(Node::rect) else {
        return Vec::new();
    };
    let to = |key: &str, now: f64| {
        fields
            .iter()
            .find(|(k, _)| *k == key)
            .and_then(|(_, value)| value.as_ref()?.as_f64())
            .unwrap_or(now)
    };
    let (dx, dy) = (to("x", group.x) - group.x, to("y", group.y) - group.y);
    if dx == 0. && dy == 0. {
        return Vec::new();
    }
    canvas
        .nodes()
        .iter()
        .filter_map(|node| {
            let inner = node.id().filter(|inner| *inner != id)?;
            let rect = node.rect()?;
            let within = rect.x >= group.x
                && rect.y >= group.y
                && rect.x + rect.width <= group.x + group.width
                && rect.y + rect.height <= group.y + group.height;
            within.then(|| {
                (
                    inner.to_owned(),
                    (rect.x + dx).round(),
                    (rect.y + dy).round(),
                )
            })
        })
        .collect()
}

/// A new id for an addition, once its ref is known to be no id of the canvas: `from` and `to`
/// would not know which they name.
fn free_ref(canvas: &Canvas, step: &Step, name: Option<&str>) -> Result<String, Failure> {
    if let Some(name) = name
        && is_taken(canvas, name)
    {
        return Err(step.fail(
            "invalid",
            format!(
                "the ref {name} is the id of a node, an edge or a stroke of the canvas: choose another."
            ),
        ));
    }
    Ok(canvas.new_id())
}

fn added(
    applied: &mut Applied,
    refs: &mut Refs,
    step: &Step,
    name: &Option<String>,
    target: Target,
    id: String,
) {
    let key = name.clone().unwrap_or_else(|| {
        // `ops[2] (add_node)` names it as `ops[2]`.
        step.label
            .split_once(' ')
            .map_or(step.label.clone(), |(at, _)| at.into())
    });
    applied.created.insert(key, id.clone().into());
    applied.created_ids.insert(id.clone());
    if let Some(name) = name {
        refs.insert(name.clone(), (target, id));
    }
}

/// Applies an operation made against `canvas` itself: nothing in it can conflict, and what
/// it could not do was checked before; said all the same, rather than written half done.
fn run(canvas: &mut Canvas, step: &Step, op: Op) -> Result<(), Failure> {
    let mut report = Report::default();
    op.apply(canvas, &mut report);
    if report.is_clean() {
        return Ok(());
    }
    Err(step.fail(
        "invalid",
        format!(
            "{}.",
            report
                .conflicts
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        ),
    ))
}

/// Whether a node, an edge or a stroke of the pen has this id: they share them.
fn is_taken(canvas: &Canvas, id: &str) -> bool {
    canvas.node(id).is_some()
        || canvas.edges().iter().any(|e| e.id() == Some(id))
        || canvas.stroke(id).is_some()
}

/// The id of the node `name` names (an id, or a ref of this call), in `field`.
fn node_id(
    canvas: &Canvas,
    refs: &Refs,
    step: &Step,
    field: &str,
    name: &str,
) -> Result<String, Failure> {
    let id = match refs.get(name) {
        Some((Target::Edge, _)) => {
            return Err(step.fail(
                "invalid",
                format!("`{field}` names {name}, an edge added by this call, and takes a node."),
            ));
        }
        Some((Target::Stroke, _)) => {
            return Err(step.fail(
                "invalid",
                format!("`{field}` names {name}, a stroke added by this call, and takes a node."),
            ));
        }
        Some((Target::Node, id)) => id.as_str(),
        None => name,
    };
    if canvas.node(id).is_some() {
        return Ok(id.into());
    }
    if let Some(what) = other_than(canvas, id, Target::Node) {
        return Err(step.fail(
            "invalid",
            format!("`{field}` names {name}, {what}, and takes a node."),
        ));
    }
    Err(step.fail(
        "not_found",
        format!(
            "`{field}`: no node has the id {name}, nor is it the ref of one this call added before (or it was deleted). Read the canvas again with `rature canvas read` to see its ids."
        ),
    ))
}

/// The id of the edge `name` names (an id, or a ref of this call).
fn edge_id(canvas: &Canvas, refs: &Refs, step: &Step, name: &str) -> Result<String, Failure> {
    let id = match refs.get(name) {
        Some((Target::Node, _)) => {
            return Err(step.fail(
                "invalid",
                format!("`id` names {name}, a node added by this call, and takes an edge."),
            ));
        }
        Some((Target::Stroke, _)) => {
            return Err(step.fail(
                "invalid",
                format!("`id` names {name}, a stroke added by this call, and takes an edge."),
            ));
        }
        Some((Target::Edge, id)) => id.as_str(),
        None => name,
    };
    if canvas.edges().iter().any(|e| e.id() == Some(id)) {
        return Ok(id.into());
    }
    if let Some(what) = other_than(canvas, id, Target::Edge) {
        return Err(step.fail(
            "invalid",
            format!("`id` names {name}, {what}, and takes an edge."),
        ));
    }
    Err(step.fail(
        "not_found",
        format!(
            "`id`: no edge has the id {name}, nor is it the ref of one this call added before (or it was deleted). Read the canvas again with `rature canvas read` to see its ids."
        ),
    ))
}

/// The node or the edge `name` names (an id, or a ref of this call), in `ids`.
fn any_id(
    canvas: &Canvas,
    refs: &Refs,
    step: &Step,
    name: &str,
) -> Result<(Target, String), Failure> {
    // A ref names what this call added, node or edge: never what an id of the canvas holds.
    let (target, id) = match refs.get(name) {
        Some((Target::Stroke, _)) => {
            return Err(step.fail(
                "invalid",
                format!(
                    "`ids` names {name}, a stroke added by this call, and takes nodes and edges."
                ),
            ));
        }
        Some((target, id)) => (Some(*target), id.as_str()),
        None => (None, name),
    };
    if target != Some(Target::Edge) && canvas.node(id).is_some() {
        return Ok((Target::Node, id.into()));
    }
    if target != Some(Target::Node) && canvas.edges().iter().any(|e| e.id() == Some(id)) {
        return Ok((Target::Edge, id.into()));
    }
    if target.is_none() && canvas.stroke(id).is_some() {
        return Err(step.fail(
            "invalid",
            format!("`ids` names {name}, a stroke, and takes nodes and edges."),
        ));
    }
    Err(step.fail(
        "not_found",
        format!(
            "`ids`: no node or edge has the id {name}, nor is it the ref of one this call added before (or it was deleted). Read the canvas again with `rature canvas read` to see its ids."
        ),
    ))
}

/// The id of the stroke `name` names (an id, or a ref of this call).
fn stroke_id(canvas: &Canvas, refs: &Refs, step: &Step, name: &str) -> Result<String, Failure> {
    let id = match refs.get(name) {
        Some((Target::Stroke, id)) => id.as_str(),
        Some((target, _)) => {
            let what = if *target == Target::Node {
                "a node"
            } else {
                "an edge"
            };
            return Err(step.fail(
                "invalid",
                format!("`id` names {name}, {what} added by this call, and takes a stroke."),
            ));
        }
        None => name,
    };
    if canvas.stroke(id).is_some() {
        return Ok(id.into());
    }
    if let Some(what) = other_than(canvas, id, Target::Stroke) {
        return Err(step.fail(
            "invalid",
            format!("`id` names {name}, {what}, and takes a stroke."),
        ));
    }
    Err(step.fail(
        "not_found",
        format!(
            "`id`: no stroke has the id {name}, nor is it the ref of one this call added before (or it was deleted). Read the canvas again with `rature canvas read` to see its ids."
        ),
    ))
}

/// What has the id `id` in `canvas` besides a `wanted`, as an error names it.
fn other_than(canvas: &Canvas, id: &str, wanted: Target) -> Option<&'static str> {
    if wanted != Target::Node && canvas.node(id).is_some() {
        Some("a node")
    } else if wanted != Target::Edge && canvas.edges().iter().any(|e| e.id() == Some(id)) {
        Some("an edge")
    } else if wanted != Target::Stroke && canvas.stroke(id).is_some() {
        Some("a stroke")
    } else {
        None
    }
}

/// What a node is, as its `type` says.
fn kind_name(node: &Node) -> &str {
    match node.kind() {
        Some(NodeKind::Text) => "text",
        Some(NodeKind::File) => "file",
        Some(NodeKind::Link) => "link",
        Some(NodeKind::Group) => "group",
        Some(NodeKind::Other(other)) => other,
        None => "untyped",
    }
}

/// How many times `old` is in `text`, overlaps counted, up to two: once is all that matters.
fn occurrences(text: &str, old: &str) -> usize {
    let mut count = 0;
    let mut from = 0;
    while let Some(at) = text[from..].find(old) {
        count += 1;
        if count == 2 {
            break;
        }
        from += at + old.chars().next().map_or(1, char::len_utf8);
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The README names each command, option and operation of `rature canvas` its help gives.
    #[test]
    fn the_readme_names_every_command_option_and_operation() {
        let readme = include_str!("../README.md");
        let usage = canvas_cli::USAGE;
        for op in OPS {
            assert!(usage.contains(&format!("{{\"op\":\"{op}\"")), "{op}");
            assert!(readme.contains(&format!("`{op}`")), "{op}");
        }
        let (synopsis, _) = usage.split_once("\n\n").expect("its synopsis");
        for command in ["read", "edit", "create"] {
            let given = format!("rature canvas {command} ");
            assert!(synopsis.contains(&given), "{given}");
            assert!(readme.contains(&given), "{given}");
        }
        let options: Vec<&str> = synopsis
            .split([' ', '[', ']', '\n'])
            .filter(|word| word.starts_with("--"))
            .collect();
        assert_eq!(options, ["--ids", "--summary", "--if-revision"]);
        for option in options {
            assert!(readme.contains(&format!("`{option}")), "{option}");
        }
        assert!(readme.contains("rature canvas --help "));
    }

    #[test]
    fn occurrences_count_overlaps_up_to_two() {
        assert_eq!(occurrences("abc", "x"), 0);
        assert_eq!(occurrences("abc", "b"), 1);
        assert_eq!(occurrences("aaa", "aa"), 2);
        assert_eq!(occurrences("éé é", "é é"), 1);
        assert_eq!(occurrences("a b a b a", "a"), 2);
    }

    /// The canvas `ops` leave `canvas`, and what they did: no file card's file is there.
    fn applied(canvas: &mut Canvas, ops: Value) -> Applied {
        let nowhere = Path::new("/nonexistent-rature-canvas");
        let mut images = Images::new(canvas::CardRoot::within(nowhere, nowhere));
        apply(
            canvas,
            &parse_ops(&ops.to_string(), false).unwrap(),
            &mut images,
        )
        .unwrap()
    }

    #[test]
    fn each_change_the_pen_makes_in_the_window_is_an_operation() {
        use crate::canvas_pen::Drawing;
        let mut canvas = Canvas::read(
            r#"{"nodes":[{"id":"a","type":"text","text":"A","x":0,"y":0,"width":200,"height":100}],"edges":[]}"#,
        );
        // Drawn: a drag, one point for each move of the pointer, let go in the third preset.
        let mut drawing = Drawing::default();
        for i in 0..30 {
            drawing.to(i as f32 * 3.7 + 0.33, 20. + (i % 4) as f32 * 1.06);
        }
        let window = drawing.stroke(&canvas, Some(3)).unwrap();
        let done = applied(
            &mut canvas,
            json!([{"op": "add_stroke", "ref": "s", "points": drawing.points, "color": "3"}]),
        );
        let id = done.created["s"].as_str().unwrap().to_owned();
        let mut mine = canvas.stroke(&id).unwrap().fields().clone();
        mine.insert("id".into(), window.id().unwrap().into());
        assert_eq!(&mine, window.fields());

        // Dragged with the card, by a fraction of a pixel: the window's operations, rounded alike.
        let mut by_window = canvas.clone();
        let ops = [
            Op::move_node(&by_window, "a", 10.4, 0.).unwrap(),
            Op::move_stroke(&by_window, &id, 10.4, 20.).unwrap(),
        ];
        for op in ops {
            op.apply(&mut by_window, &mut Report::default());
        }
        applied(
            &mut canvas,
            json!([
                {"op": "update_node", "id": "a", "x": 10.4},
                {"op": "move_stroke", "id": id, "x": 10.4}
            ]),
        );
        assert_eq!(canvas, by_window);
        assert_eq!(canvas.stroke(&id).unwrap().place(), Some((10., 20.)));

        // Deleted with the card, both selected.
        for op in [
            Op::delete_node(&by_window, "a").unwrap(),
            Op::delete_stroke(&by_window, &id).unwrap(),
        ] {
            op.apply(&mut by_window, &mut Report::default());
        }
        applied(
            &mut canvas,
            json!([{"op": "delete_node", "id": "a"}, {"op": "delete_stroke", "id": id}]),
        );
        assert_eq!(canvas, by_window);
        assert!(canvas.strokes().is_empty());
    }
}
