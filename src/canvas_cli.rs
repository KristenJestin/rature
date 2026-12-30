//! `rature canvas`: a canvas read, changed and made from the command line, with no window. It
//! works on the file alone: an open window sees each change through its watcher.
//!
//! What it prints on stdout is JSON, and nothing else; an error goes to stderr, ending with its
//! code in brackets (`[not_found]`), and the exit status is not 0. A change goes through
//! [`crate::canvas_cli_edit`]: under the canvas's lock, merged with the disk as the window's own
//! writes are.
//!
//! It acts with the user's rights on the file it is given, like any command: a path is relative
//! to the current folder, or absolute, its links followed. It reads and writes only `.canvas`
//! files, and only regular ones (opening a named pipe would wait for a writer).

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::canvas::{Canvas, Problem, revision};
use crate::canvas_cli_edit;
use crate::wikilink::Bounds;

pub const USAGE: &str = r##"usage: rature canvas read FILE [--ids ID,...] [--summary]
       rature canvas edit FILE OPS|- [--if-revision REV]
       rature canvas create FILE [OPS|-]

Reads, changes and makes JSON Canvas files (.canvas): boards of cards (nodes of type text, file,
link or group) joined by edges, and the strokes Rature's pen draws over them. No window opens;
one open on the canvas shows each change.
FILE is relative to the current folder, or absolute. What is printed is JSON; an error goes to
stderr, ending with its code in brackets, and the exit status is 1 (2 for a wrong command line).

A file card's "file" is a path from the root of the Obsidian vault the canvas is in (the nearest
folder up the canvas's path, links not followed, that holds a .obsidian folder of yours or of
the canvas folder's owner), as Obsidian writes it; outside a vault, from the canvas's folder.
read prints it as the file has it, edit and create take it so. A file not found from the vault's
root is looked for from the canvas's folder, where Rature named files before 0.2.

read FILE
  Prints {"revision", "nodes", "edges", "strokes"}: every node, edge and stroke with all its
  fields, unknown ones included, in the file's order (the first node is drawn below the others,
  the strokes in the order they were drawn, above the cards). "revision" is a hash of the file's
  text: another one means the file changed. A canvas with flaws (a duplicate id, an edge to a
  missing node) comes with "problems", and cannot be changed until it is mended. In a vault,
  a file card or a group whose file or background image is outside it, symbolic links
  followed, is named in "problems" too, as the window refuses to show it; so is, in a vault or
  not, a group whose background image is not there or cannot be drawn. That alone does not
  keep the canvas from being changed.
  --ids ID,...  only the nodes, edges and strokes with these ids
  --summary     each card's text cut to its first line

edit FILE OPS
  Applies OPS, a JSON array of operations (or - to read it from stdin), in order, all or none,
  in one write. Each touches only the fields it names, replayed by id on the file as it is when
  it is written: what was changed elsewhere meanwhile (in the window too) stays. Prints
  {"revision", "created", "changed", "deleted"}: "created" gives the id of each node, edge or
  stroke added, by its "ref" (or its place, "ops[2]"). A file card given a file that is not
  there is written all the same, and named in "problems", added to what is printed; so is a
  card added or changed that shows a file outside the vault, which is never read.
  --if-revision REV  refused, as stale, if the file's revision is no longer REV; with OPS [],
                     the revision is checked and nothing is written

create FILE [OPS]
  Makes a new canvas, with the operations of OPS (or - for stdin) applied to an empty one.
  Never over a file that exists, and no folder is made. Prints what edit prints.

Operations, each a JSON object with "op":

  add_node {type, text | file, subpath? | url | label?, x?, y?, width?, height?, color?, near?, ref?}
    A card: type text (its Markdown in "text"), file ("file", from the vault's root, see above, or
    absolute, and a heading or block in "subpath", "#..."), link ("url") or group ("label").
    Without x and y, Rature places it where it overlaps no card, right of "near" (a node's id or
    ref) or of all the cards; without a size, one that fits its text, or an image's aspect. A
    file card showing an image may have a caption, "rature-caption", a string: one line drawn
    under its image. Its file must be there, named as a png, jpeg, svg, gif or webp, and read as
    the window reads it, by its content (an animation within the frames and pixels it plays); a
    caption is refused on any other card, and update_node giving a card a file that is not such
    an image removes its caption. read prints a caption a card
    holds even when the window does not draw it.
      {"op":"add_node","ref":"plan","type":"text","text":"# Plan\n\nThree steps."}
      {"op":"add_node","type":"file","file":"photos/harbour.png","x":0,"y":400}
      {"op":"add_node","type":"file","file":"photos/quay.png","rature-caption":"The quay"}
      {"op":"add_node","type":"link","url":"https://example.org","near":"plan"}
      {"op":"add_node","type":"group","label":"Ideas","x":-40,"y":-40,"width":900,"height":600}

  update_node {id, x?, y?, width?, height?, color?, text? | replace?, label?, url?, file?, subpath?,
               rature-caption?, alone?}
    Moves, resizes, recolours a card, or changes its content. "replace": {"old","new"} changes
    words of a text card only if they are in its text once, keeping what was typed around them.
    A group moved carries the cards lying wholly inside it, as a drag in the window does;
    "alone": true moves the group without them.
      {"op":"update_node","id":"6f0c2a91d4e83b57","x":120,"y":-80}
      {"op":"update_node","id":"0d9e17a2c5b64f38","x":-40,"y":200,"alone":true}
      {"op":"update_node","id":"6f0c2a91d4e83b57","width":320,"height":180}
      {"op":"update_node","id":"6f0c2a91d4e83b57","replace":{"old":"Three","new":"Four"}}
      {"op":"update_node","id":"6f0c2a91d4e83b57","text":"# Plan\n\nDone.","color":"4"}
      {"op":"update_node","id":"0d9e17a2c5b64f38","label":"Later","color":null}
      {"op":"update_node","id":"b7e2f0c93a1d4e65","rature-caption":"The harbour at dawn"}

  delete_node {id}
    A card, with its edges.
      {"op":"delete_node","id":"6f0c2a91d4e83b57"}

  add_edge {from, to, fromSide?, toSide?, fromEnd?, toEnd?, label?, color?, ref?}
    An edge from a node to another (by id or ref). Sides: top, right, bottom, left (the facing
    ones when left out). Ends: none or arrow (none at "from", arrow at "to" when left out).
      {"op":"add_edge","from":"plan","to":"6f0c2a91d4e83b57","fromSide":"right","toSide":"left","label":"then"}

  update_edge {id, from?, to?, fromSide?, toSide?, fromEnd?, toEnd?, label?, color?}
    Its ends, sides, arrows, label or colour.
      {"op":"update_edge","id":"a41c7e09b2d5f866","label":"after","color":"2"}
      {"op":"update_edge","id":"a41c7e09b2d5f866","fromEnd":"arrow","toEnd":"arrow"}

  delete_edge {id}
      {"op":"delete_edge","id":"a41c7e09b2d5f866"}

  to_front {id}, to_back {id}
    A node drawn above, or below, all the others.
      {"op":"to_front","id":"6f0c2a91d4e83b57"}
      {"op":"to_back","id":"0d9e17a2c5b64f38"}

  set_style {ids, style}
    The outline of nodes and edges (by id or ref, together): "draw" drawn by hand, "clean"
    ruled, null back to the canvas's own (canvas_style in the config). It is their
    "rature-style" field, which Obsidian keeps; another change leaves it as it is.
      {"op":"set_style","ids":["6f0c2a91d4e83b57","a41c7e09b2d5f866"],"style":"draw"}
      {"op":"set_style","ids":["0d9e17a2c5b64f38"],"style":null}

  add_stroke {points, x?, y?, size?, color?, ref?}
    A stroke of the pen through "points", [[x, y], ...], 1 to 4096 of them: on the canvas, or
    from "x" and "y" when both are given. Kept as the window keeps a stroke drawn: from its
    first point, to the pixel, each point to a tenth of a pixel. "size": its thickness, 4 as the
    pen draws when left out, 64 at most; without "color", in the text's colour.
      {"op":"add_stroke","ref":"ring","points":[[0,-20],[30,0],[0,20],[-30,0],[0,-20]],"color":"1"}
      {"op":"add_stroke","x":400,"y":120,"points":[[0,0],[60,4],[120,0]]}

  move_stroke {id, x?, y?}
    Moves a stroke: "x" and "y" are where its points are from, as read gives them.
      {"op":"move_stroke","id":"b72e05c9a1d4f638","x":120,"y":-80}

  delete_stroke {id}
      {"op":"delete_stroke","id":"b72e05c9a1d4f638"}

"ref" names what an operation adds, for the operations after it ("id", "ids", "from", "to",
"near"). null removes an optional field (color, label, subpath, rature-caption, sides, ends,
style); "" removes a file card's caption too, whatever its file (rature-caption is refused on
any other card). A colour is "1" to "6" (red, orange, yellow, green, cyan, purple) or
"#RRGGBB". Positions and sizes are canvas pixels, y growing downwards, rounded to whole pixels
(199.3 is written 199); a stroke's points to a tenth of a pixel.

Examples:
  rature canvas read plan.canvas --ids 6f0c2a91d4e83b57 --summary
  rature canvas edit plan.canvas '[{"op":"update_node","id":"6f0c2a91d4e83b57","x":0,"y":0}]'
  rature canvas edit plan.canvas - --if-revision 3f1d0c5a9be27e4480c6d13f5a2b9e07 < ops.json
  rature canvas create trip.canvas '[{"op":"add_node","type":"text","text":"Day one"}]'

Error codes: usage, invalid, not_found, not_a_canvas, io, stale, busy, exists."##;

/// Runs `rature canvas` on the arguments after `canvas`; the process's exit code.
pub fn main(args: impl Iterator<Item = OsString>) -> i32 {
    let asked = match parse(args) {
        Ok(Some(asked)) => asked,
        Ok(None) => {
            println!("{USAGE}");
            return 0;
        }
        Err(error) => {
            eprintln!("rature canvas: {error} (see `rature canvas --help`) [usage]");
            return 2;
        }
    };
    finish("canvas", run(asked))
}

/// Prints what `rature <command>` did, JSON alone on stdout, or its failure on stderr; the
/// process's exit code.
pub(crate) fn finish(command: &str, done: Result<Value, Failure>) -> i32 {
    match done {
        Ok(output) => {
            let mut text = serde_json::to_string_pretty(&output).expect("a JSON value is written");
            text.push('\n');
            let mut stdout = io::stdout().lock();
            match stdout
                .write_all(text.as_bytes())
                .and_then(|()| stdout.flush())
            {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("rature {command}: stdout cannot be written: {error}. [io]");
                    1
                }
            }
        }
        Err(error) => {
            eprintln!("rature {command}: {error}");
            1
        }
    }
}

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Asked {
    Read {
        file: PathBuf,
        ids: Option<Vec<String>>,
        summary: bool,
    },
    Edit {
        file: PathBuf,
        ops: Ops,
        if_revision: Option<String>,
    },
    Create {
        file: PathBuf,
        ops: Option<Ops>,
    },
}

/// Where the operations come from.
#[derive(Debug, PartialEq)]
enum Ops {
    Given(String),
    Stdin,
}

/// The command line after `canvas`: `None` for the help; an error says what is wrong with it.
fn parse(args: impl Iterator<Item = OsString>) -> Result<Option<Asked>, String> {
    let mut args = args.peekable();
    let Some(command) = args.next() else {
        return Err("a command is required: read, edit or create".into());
    };
    let command = match command.to_str() {
        Some("-h" | "--help" | "help") => return Ok(None),
        Some(command @ ("read" | "edit" | "create")) => command.to_owned(),
        _ => {
            return Err(format!(
                "unknown command {}: read, edit or create",
                Path::new(&command).display()
            ));
        }
    };
    let mut positional = Vec::new();
    let mut ids = None;
    let mut summary = false;
    let mut if_revision = None;
    let mut options_end = false;
    while let Some(arg) = args.next() {
        let text = arg.to_str();
        if options_end || text.is_none_or(|text| text == "-" || !text.starts_with('-')) {
            positional.push(arg);
            continue;
        }
        let text = text.unwrap_or_default();
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (text, None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            match inline.clone() {
                Some(value) => Ok(value),
                None => args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| format!("{name} needs a value")),
            }
        };
        match (command.as_str(), name) {
            (_, "--") => options_end = true,
            (_, "-h" | "--help") => return Ok(None),
            ("read", "--ids") => {
                let list = value(name)?;
                ids = Some(
                    list.split(',')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned)
                        .collect(),
                );
            }
            ("read", "--summary") if inline.is_none() => summary = true,
            ("edit", "--if-revision") => if_revision = Some(value(name)?),
            _ => {
                return Err(format!(
                    "unknown option {text} for `rature canvas {command}`"
                ));
            }
        }
    }
    let mut positional = positional.into_iter();
    let Some(file) = positional.next().map(PathBuf::from) else {
        return Err(format!("`rature canvas {command}` needs a FILE"));
    };
    let ops = positional.next().map(|ops| {
        if ops == "-" {
            Ok(Ops::Stdin)
        } else {
            ops.into_string()
                .map(Ops::Given)
                .map_err(|_| "OPS is not UTF-8 text".to_owned())
        }
    });
    if let Some(extra) = positional.next() {
        return Err(format!(
            "one argument too many: {}",
            Path::new(&extra).display()
        ));
    }
    let ops = ops.transpose()?;
    Ok(Some(match command.as_str() {
        "read" => {
            if ops.is_some() {
                return Err("`rature canvas read` takes a FILE alone".into());
            }
            Asked::Read { file, ids, summary }
        }
        "edit" => Asked::Edit {
            file,
            ops: ops.ok_or("`rature canvas edit` needs OPS after the FILE (- for stdin)")?,
            if_revision,
        },
        _ => Asked::Create { file, ops },
    }))
}

fn run(asked: Asked) -> Result<Value, Failure> {
    match asked {
        Asked::Read { file, ids, summary } => read(&file, ids.as_deref(), summary),
        Asked::Edit {
            file,
            ops,
            if_revision,
        } => canvas_cli_edit::edit(&file, &ops_text(ops)?, if_revision.as_deref()),
        Asked::Create { file, ops } => {
            let ops = ops.map(ops_text).transpose()?;
            canvas_cli_edit::create(&file, ops.as_deref())
        }
    }
}

/// The text of the operations, read from stdin when asked.
fn ops_text(ops: Ops) -> Result<String, Failure> {
    match ops {
        Ops::Given(text) => Ok(text),
        Ops::Stdin => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text).map_err(|error| {
                Failure::invalid(format!(
                    "OPS cannot be read from stdin: {error}. Nothing was applied."
                ))
            })?;
            Ok(text)
        }
    }
}

/// The canonical path of the canvas file at `asked`, when it is a regular `.canvas` file: the
/// only kind of file read as a canvas, or written.
pub(crate) fn canvas_file(asked: &Path) -> Result<PathBuf, Failure> {
    let real = fs::canonicalize(asked).map_err(|error| Failure::io(asked, &error))?;
    if !is_canvas(&real) {
        return Err(Failure::invalid(format!(
            "FILE must be a .canvas file, and {} is not{}.",
            asked.display(),
            leads(asked, &real)
        )));
    }
    // Checked before it is opened: opening a named pipe waits for a writer.
    let meta = fs::metadata(&real).map_err(|error| Failure::io(asked, &error))?;
    if !meta.is_file() {
        return Err(not_a_file(asked, &meta));
    }
    Ok(real)
}

/// The path a new canvas at `asked` would have, links followed: a `.canvas` name in a folder
/// that exists (none is made), where nothing is yet.
pub(crate) fn new_canvas_file(asked: &Path) -> Result<PathBuf, Failure> {
    let not_canvas = || {
        Failure::invalid(format!(
            "FILE must be a .canvas file, and {} is not.",
            asked.display()
        ))
    };
    let Some(name) = asked.file_name() else {
        return Err(not_canvas());
    };
    if !is_canvas(Path::new(name)) {
        return Err(not_canvas());
    }
    let folder = match asked.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let folder = fs::canonicalize(folder).map_err(|error| {
        Failure::new(
            "io",
            format!(
                "The folder of {}, {}, cannot be used: {error}. `rature canvas create` makes no folder: give a path in a folder that exists.",
                asked.display(),
                folder.display(),
            ),
        )
    })?;
    if !folder.is_dir() {
        return Err(Failure::invalid(format!(
            "FILE must be a .canvas file in a folder, and {} is not a folder.",
            folder.display()
        )));
    }
    let real = folder.join(name);
    // A link is something there too, even one to nothing.
    if fs::symlink_metadata(&real).is_ok() {
        return Err(exists(asked));
    }
    Ok(real)
}

/// The folder of `real` (a canonical path, which `asked` names) opened, and `real`'s name in
/// it: what a write goes through, its lock named after the path the folder has.
pub(crate) fn open_folder<'a>(real: &'a Path, asked: &Path) -> Result<(File, &'a OsStr), Failure> {
    let (Some(folder), Some(name)) = (real.parent(), real.file_name()) else {
        return Err(Failure::invalid(format!(
            "FILE must be a .canvas file, and {} is not.",
            asked.display()
        )));
    };
    let cannot = |error: io::Error| Failure::io_doing(asked, "written", &error);
    let opened = File::open(folder).map_err(cannot)?;
    if !opened.metadata().map_err(cannot)?.is_dir() {
        return Err(Failure::invalid(format!(
            "FILE must be a .canvas file in a folder, and {} is not a folder.",
            folder.display()
        )));
    }
    Ok((opened, name))
}

/// The text of the canvas file at `asked`, read only when it is a regular `.canvas` file.
fn read_canvas(asked: &Path) -> Result<String, Failure> {
    let real = canvas_file(asked)?;
    let mut file = File::open(&real).map_err(|error| Failure::io(asked, &error))?;
    let meta = file
        .metadata()
        .map_err(|error| Failure::io(asked, &error))?;
    if !meta.is_file() {
        return Err(not_a_file(asked, &meta));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| Failure::io(asked, &error))?;
    String::from_utf8(bytes).map_err(|error| {
        Failure::new(
            "not_a_canvas",
            format!(
                "{} is not a canvas: it is not UTF-8 text (at byte {}). Read another file.",
                asked.display(),
                error.utf8_error().valid_up_to()
            ),
        )
    })
}

fn is_canvas(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("canvas")
}

pub(crate) fn exists(asked: &Path) -> Failure {
    Failure::new(
        "exists",
        format!(
            "{} exists already: change it with `rature canvas edit` (read it first with `rature canvas read`), or give another path.",
            asked.display()
        ),
    )
}

fn leads(asked: &Path, real: &Path) -> String {
    if asked == real {
        String::new()
    } else {
        format!(" (it leads to {})", real.display())
    }
}

fn not_a_file(asked: &Path, meta: &fs::Metadata) -> Failure {
    let what = if meta.is_dir() {
        "a folder"
    } else {
        "not a regular file"
    };
    Failure::invalid(format!(
        "FILE must be a .canvas file, and {} is {what}.",
        asked.display()
    ))
}

/// A command's failure: one sentence or more saying what to do, and its code.
#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl Failure {
    pub(crate) fn new(code: &'static str, message: String) -> Self {
        Self { code, message }
    }

    pub(crate) fn invalid(message: String) -> Self {
        Self::new("invalid", message)
    }

    fn io(asked: &Path, error: &io::Error) -> Self {
        Self::io_doing(asked, "read", error)
    }

    /// The system's error, met while doing this (`read`, `written`) to `asked`.
    pub(crate) fn io_doing(asked: &Path, doing: &str, error: &io::Error) -> Self {
        let hint = match error.kind() {
            io::ErrorKind::NotFound => {
                " Check the path: it is relative to the current folder, or absolute."
            }
            _ => "",
        };
        Self::new(
            "io",
            format!("{} cannot be {doing}: {error}.{hint}", asked.display()),
        )
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [{}]", self.message, self.code)
    }
}

/// `rature canvas read`.
fn read(asked: &Path, ids: Option<&[String]>, summary: bool) -> Result<Value, Failure> {
    let path = asked.display();
    let text = read_canvas(asked)?;
    let canvas = Canvas::read(&text);
    let problems = canvas.problems();
    // Only what is not JSON cannot be read at all; the rest is read as far as it can be, and
    // said (writing it is refused, #18).
    if let Some(Problem::Json(error)) = problems.iter().find(|p| matches!(p, Problem::Json(_))) {
        return Err(Failure::new(
            "not_a_canvas",
            format!(
                "{path} is not a canvas: it is not JSON ({error}). Mend the file, or read another."
            ),
        ));
    }
    let wanted: Option<HashSet<&str>> = ids.map(|ids| ids.iter().map(String::as_str).collect());
    if let Some(wanted) = &wanted {
        let known: HashSet<&str> = canvas
            .nodes()
            .iter()
            .filter_map(|node| node.id())
            .chain(canvas.edges().iter().filter_map(|edge| edge.id()))
            .chain(canvas.strokes().iter().filter_map(|stroke| stroke.id()))
            .collect();
        let mut unknown: Vec<&str> = wanted.difference(&known).copied().collect();
        if !unknown.is_empty() {
            unknown.sort_unstable();
            return Err(Failure::new(
                "not_found",
                format!(
                    "No node, edge or stroke of {path} has the id {}: read the canvas again without --ids to see the ids it has now.",
                    unknown.join(", ")
                ),
            ));
        }
    }
    let kept = |id: Option<&str>| {
        wanted
            .as_ref()
            .is_none_or(|wanted| id.is_some_and(|id| wanted.contains(id)))
    };
    let nodes: Vec<Value> = canvas
        .nodes()
        .iter()
        .filter(|node| kept(node.id()))
        .map(|node| {
            let mut fields = node.fields().clone();
            if summary && let Some(Value::String(text)) = fields.get_mut("text") {
                first_line(text);
            }
            Value::Object(fields)
        })
        .collect();
    let edges: Vec<Value> = canvas
        .edges()
        .iter()
        .filter(|edge| kept(edge.id()))
        .map(|edge| Value::Object(edge.fields().clone()))
        .collect();
    let strokes: Vec<Value> = canvas
        .strokes()
        .iter()
        .filter(|stroke| kept(stroke.id()))
        .map(|stroke| Value::Object(stroke.fields().clone()))
        .collect();
    let mut output = Map::new();
    output.insert("revision".into(), revision(&text).into());
    output.insert("nodes".into(), nodes.into());
    output.insert("edges".into(), edges.into());
    output.insert("strokes".into(), strokes.into());
    let mut said: Vec<String> = problems
        .iter()
        .map(|p| format!("{}.", capital(&p.to_string())))
        .collect();
    // The cards printed whose file the window refuses, and the groups whose background it does
    // not draw.
    let mut root = canvas_cli_edit::cards_root(asked, asked);
    let bounds = Bounds::new(&root.folder, None);
    said.extend(
        canvas
            .nodes()
            .iter()
            .filter(|node| kept(node.id()))
            .filter_map(|node| {
                canvas_cli_edit::outside_file(node, &mut root, &bounds)
                    .or_else(|| canvas_cli_edit::undrawn_background(node, &mut root))
            }),
    );
    if !said.is_empty() {
        output.insert("problems".into(), said.into());
    }
    Ok(Value::Object(output))
}

/// A sentence's first letter in capital.
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Cuts a text to its first line.
fn first_line(text: &mut String) {
    if let Some(end) = text.find('\n') {
        let end = if text[..end].ends_with('\r') {
            end - 1
        } else {
            end
        };
        text.truncate(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Option<Asked>, String> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn the_command_line_is_read_its_options_anywhere_after_the_command() {
        assert_eq!(
            parsed(&["read", "--summary", "a.canvas", "--ids", "x, y,"]),
            Ok(Some(Asked::Read {
                file: "a.canvas".into(),
                ids: Some(vec!["x".into(), "y".into()]),
                summary: true,
            }))
        );
        assert_eq!(
            parsed(&["read", "a.canvas", "--ids="]),
            Ok(Some(Asked::Read {
                file: "a.canvas".into(),
                ids: Some(Vec::new()),
                summary: false,
            }))
        );
        assert_eq!(
            parsed(&["edit", "a.canvas", "-", "--if-revision=abc"]),
            Ok(Some(Asked::Edit {
                file: "a.canvas".into(),
                ops: Ops::Stdin,
                if_revision: Some("abc".into()),
            }))
        );
        assert_eq!(
            parsed(&["create", "--", "-odd.canvas", "[]"]),
            Ok(Some(Asked::Create {
                file: "-odd.canvas".into(),
                ops: Some(Ops::Given("[]".into())),
            }))
        );
        assert_eq!(parsed(&["--help"]), Ok(None));
        assert_eq!(parsed(&["edit", "a.canvas", "-h"]), Ok(None));
        for (args, says) in [
            (&[][..], "a command is required"),
            (&["move"][..], "unknown command move"),
            (&["read"][..], "needs a FILE"),
            (&["read", "a.canvas", "[]"][..], "takes a FILE alone"),
            (&["edit", "a.canvas"][..], "needs OPS"),
            (
                &["edit", "a.canvas", "[]", "x"][..],
                "one argument too many",
            ),
            (
                &["edit", "a.canvas", "[]", "--ids", "a"][..],
                "unknown option --ids",
            ),
            (&["read", "a.canvas", "--summary=yes"][..], "unknown option"),
            (
                &["edit", "a.canvas", "[]", "--if-revision"][..],
                "needs a value",
            ),
        ] {
            let error = parsed(args).unwrap_err();
            assert!(error.contains(says), "{args:?}: {error}");
        }
    }

    #[test]
    fn a_summary_keeps_the_first_line() {
        for (text, first) in [("a\nb", "a"), ("a\r\nb", "a"), ("a", "a"), ("\nb", "")] {
            let mut text = text.to_owned();
            first_line(&mut text);
            assert_eq!(text, first);
        }
    }
}
