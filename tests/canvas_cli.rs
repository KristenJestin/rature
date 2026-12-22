//! `rature canvas read | edit | create`, run as a command: what it prints, its errors and their
//! codes, and, for each change the window can make to a canvas, the operation that makes it.
//! It runs in folders made for each test, with HOME and XDG folders of their own.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_rature");
const SAMPLE: &str = include_str!("fixtures/jsoncanvas/sample.canvas");

/// A canvas with fields Rature does not know, a node type it does not know, and a text of two
/// lines.
const ODD: &str = r#"{"meta":1,"nodes":[{"id":"a","type":"text","text":"one\ntwo","x":0,"y":0,"width":10,"height":10,"zz":{"k":[1]}},{"id":"b","type":"shape","x":20,"y":0,"width":10,"height":10}],"edges":[{"id":"e","fromNode":"a","toNode":"b","bend":0.5}]}"#;

/// A text card and a file card, both wholly inside a group.
const THREE: &str = r#"{"nodes":[{"id":"a","type":"text","text":"Alpha beta","x":0,"y":0,"width":250,"height":60,"zz":1},{"id":"f","type":"file","file":"notes.md","x":300,"y":0,"width":400,"height":400},{"id":"g","type":"group","label":"G","x":-50,"y":-50,"width":800,"height":500}],"edges":[{"id":"af","fromNode":"a","toNode":"f"},{"id":"ag","fromNode":"a","toNode":"g","label":"in"}],"meta":{"by":"test"}}"#;

/// A text card, and two strokes of the pen beside another key of Rature's own: one with a field
/// Rature does not know.
const INKED: &str = r#"{"nodes":[{"id":"a","type":"text","text":"Alpha","x":0,"y":0,"width":250,"height":60}],"edges":[],"rature":{"later":true,"strokes":[{"id":"s1","x":10,"y":20,"size":4,"color":"1","points":[[0,0],[5.5,1],[10,0]]},{"id":"s2","x":100,"y":100,"size":4,"points":[[0,0],[0,30]],"zz":1}]}}"#;

/// A folder of the test's own, removed after it: `work`, where the command runs, and
/// `elsewhere`, outside it.
struct Place {
    root: PathBuf,
}

/// What a run of the binary did.
struct Ran {
    out: String,
    err: String,
    code: Option<i32>,
}

impl Place {
    fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "canvas-cli-{}-{name}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        for dir in ["work", "elsewhere", "home", "xdg"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        Self {
            root: fs::canonicalize(root).unwrap(),
        }
    }

    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    fn elsewhere(&self) -> PathBuf {
        self.root.join("elsewhere")
    }

    fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// A png the window draws, at `relative`: the brand's mark, 512 by 512.
    fn png(&self, relative: &str) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mark = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/brand/png/mark-512.png");
        fs::copy(mark, &path).unwrap();
        path
    }

    /// Runs `rature` with these arguments in `work`, `stdin` written to it, and waits for it.
    fn run(&self, args: &[&str], stdin: &str) -> Ran {
        let xdg = self.root.join("xdg");
        let mut child = Command::new(BIN)
            .args(args)
            .current_dir(self.work())
            .env_clear()
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", xdg.join("config"))
            .env("XDG_DATA_HOME", xdg.join("data"))
            .env("XDG_STATE_HOME", xdg.join("state"))
            .env("XDG_CACHE_HOME", xdg.join("cache"))
            .env("XDG_RUNTIME_DIR", xdg.join("runtime"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary starts");
        let mut input = child.stdin.take().unwrap();
        let text = stdin.to_owned();
        let writer = std::thread::spawn(move || {
            // It may not read its stdin, and end before it is written.
            let _ = input.write_all(text.as_bytes());
        });
        let mut stdout = child.stdout.take().unwrap();
        let out = std::thread::spawn(move || {
            let mut text = String::new();
            stdout.read_to_string(&mut text).unwrap();
            text
        });
        let mut stderr = child.stderr.take().unwrap();
        let err = std::thread::spawn(move || {
            let mut text = String::new();
            stderr.read_to_string(&mut text).unwrap();
            text
        });
        let deadline = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("rature {args:?} did not end");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        writer.join().unwrap();
        Ran {
            out: out.join().unwrap(),
            err: err.join().unwrap(),
            code: status.code(),
        }
    }

    /// `rature canvas` with these arguments, which must work: what it printed, as JSON.
    fn ok(&self, args: &[&str], stdin: &str) -> Value {
        let ran = self.run(&[&["canvas"], args].concat(), stdin);
        assert_eq!(ran.code, Some(0), "{args:?}: {}", ran.err);
        assert_eq!(ran.err, "", "{args:?}");
        assert!(ran.out.ends_with('\n'), "{:?}", ran.out);
        let output: Value = serde_json::from_str(&ran.out)
            .unwrap_or_else(|error| panic!("not JSON on stdout ({error}): {:?}", ran.out));
        let revision = output["revision"].as_str().unwrap();
        assert_eq!(revision.len(), 32, "{revision}");
        assert!(revision.bytes().all(|b| b.is_ascii_hexdigit()));
        output
    }

    /// `rature canvas` with these arguments, which must fail with `code`: its message, without
    /// `rature canvas: ` before it.
    fn failed(&self, args: &[&str], stdin: &str, code: &str) -> String {
        let ran = self.run(&[&["canvas"], args].concat(), stdin);
        let status = if code == "usage" { 2 } else { 1 };
        assert_eq!(ran.code, Some(status), "{args:?}: {}", ran.err);
        assert_eq!(ran.out, "", "nothing on stdout: {args:?}");
        let text = ran
            .err
            .strip_prefix("rature canvas: ")
            .unwrap_or_else(|| panic!("{:?}", ran.err));
        let text = text
            .strip_suffix('\n')
            .unwrap_or_else(|| panic!("{:?}", ran.err));
        assert!(!text.contains('\n'), "one line: {text:?}");
        assert!(text.ends_with(&format!(" [{code}]")), "{text}");
        text.to_owned()
    }

    fn read(&self, file: &str, options: &[&str]) -> Value {
        self.ok(&[&["read", file], options].concat(), "")
    }

    fn read_error(&self, file: &str, options: &[&str], code: &str) -> String {
        self.failed(&[&["read", file], options].concat(), "", code)
    }

    /// `rature canvas edit` that worked.
    fn edit(&self, file: &str, ops: Value) -> Value {
        let ops = ops.to_string();
        let output = self.ok(&["edit", file, &ops], "");
        for key in ["revision", "created", "changed", "deleted"] {
            assert!(output.get(key).is_some(), "{key}: {output}");
        }
        output
    }

    /// `rature canvas edit` refused: the file is left byte for byte.
    fn edit_refused(&self, file: &str, ops: Value, code: &str) -> String {
        self.edit_text_refused(file, &ops.to_string(), code)
    }

    fn edit_text_refused(&self, file: &str, ops: &str, code: &str) -> String {
        let path = self.work().join(file);
        let before = fs::read(&path).unwrap();
        let text = self.failed(&["edit", file, ops], "", code);
        assert_eq!(fs::read(&path).unwrap(), before, "written: {text}");
        text
    }

    /// `rature canvas create` that worked.
    fn create(&self, file: &str, ops: Option<Value>) -> Value {
        let ops = ops.map(|ops| ops.to_string());
        let mut args = vec!["create", file];
        args.extend(ops.as_deref());
        self.ok(&args, "")
    }

    /// The canvas at `relative` in `work`, as JSON.
    fn canvas(&self, relative: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(self.work().join(relative)).unwrap()).unwrap()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn ids(list: &Value) -> Vec<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_str().unwrap())
        .collect()
}

/// The node or edge with this id.
fn by_id<'a>(list: &'a Value, id: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == id)
        .unwrap_or_else(|| panic!("no {id} in {list}"))
}

fn created<'a>(output: &'a Value, name: &str) -> &'a str {
    output["created"][name]
        .as_str()
        .unwrap_or_else(|| panic!("{name} not created: {output}"))
}

/// Where a node is, and its size.
fn rect(node: &Value) -> [i64; 4] {
    ["x", "y", "width", "height"].map(|key| node[key].as_i64().unwrap())
}

/// The cards of a canvas: none overlaps another.
fn assert_apart(canvas: &Value) {
    let rects: Vec<(f64, f64, f64, f64, &str)> = canvas["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let f = |k: &str| n[k].as_f64().unwrap();
            (
                f("x"),
                f("y"),
                f("width"),
                f("height"),
                n["id"].as_str().unwrap(),
            )
        })
        .collect();
    for (i, a) in rects.iter().enumerate() {
        for b in &rects[i + 1..] {
            let overlap = a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3;
            assert!(!overlap, "{} overlaps {}: {canvas}", a.4, b.4);
        }
    }
}

/// The lock a canvas's writes take: `canvas-<FNV-1a 64 of its canonical path>.lock` in the
/// runtime folder's `rature`.
fn lock_of(place: &Place, canvas: &Path) -> PathBuf {
    let hash = canvas
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    place
        .root
        .join("xdg/runtime/rature")
        .join(format!("canvas-{hash:016x}.lock"))
}

// The command line.

#[test]
fn the_help_shows_every_operation_with_an_example() {
    let place = Place::new("help");
    for args in [
        &["canvas", "--help"][..],
        &["canvas", "help"],
        &["canvas", "edit", "-h"],
    ] {
        let ran = place.run(args, "");
        assert_eq!(ran.code, Some(0), "{args:?}");
        assert!(ran.out.starts_with("usage: rature canvas read"), "{args:?}");
        for op in [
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
        ] {
            assert!(ran.out.contains(&format!("{{\"op\":\"{op}\"")), "{op}");
        }
        for says in [
            "--if-revision",
            "--ids",
            "--summary",
            "\"alone\"",
            "stale",
            "\"rature-caption\"",
        ] {
            assert!(ran.out.contains(says), "{says}");
        }
        // Who calls it is not Rature's business.
        let lower = ran.out.to_lowercase();
        for word in ["agent", " ai ", " ai,", "mcp", "llm"] {
            assert!(!lower.contains(word), "{word}");
        }
    }
    // `rature --help` names it.
    let ran = place.run(&["--help"], "");
    assert_eq!(ran.code, Some(0));
    assert!(ran.out.contains("rature canvas"), "{}", ran.out);
}

#[test]
fn a_wrong_command_line_is_a_usage_error() {
    let place = Place::new("usage");
    place.write("work/a.canvas", THREE);
    for (args, says) in [
        (&[][..], "a command is required"),
        (&["move"][..], "unknown command move"),
        (&["read"][..], "needs a FILE"),
        (&["read", "a.canvas", "--full"][..], "unknown option --full"),
        (&["edit", "a.canvas"][..], "needs OPS"),
        (
            &["edit", "a.canvas", "[]", "--if-revision"][..],
            "needs a value",
        ),
    ] {
        let text = place.failed(args, "", "usage");
        assert!(text.contains(says), "{args:?}: {text}");
        assert!(text.contains("rature canvas --help"), "{text}");
    }
    assert_eq!(
        fs::read_to_string(place.work().join("a.canvas")).unwrap(),
        THREE
    );
}

#[test]
fn rature_mcp_is_an_unknown_command() {
    let place = Place::new("mcp");
    let ran = place.run(&["mcp"], "");
    assert_eq!(ran.code, Some(2));
    assert_eq!(ran.out, "");
    assert!(ran.err.contains("unknown command mcp"), "{}", ran.err);
    assert!(ran.err.contains("rature canvas"), "{}", ran.err);
}

// rature canvas read.

#[test]
fn read_gives_every_node_and_edge_whole_in_the_files_order() {
    let place = Place::new("full");
    let sample = place.write("work/sample.canvas", SAMPLE);
    let output = place.read("sample.canvas", &[]);
    assert_eq!(
        ids(&output["nodes"]),
        [
            "754a8ef995f366bc",
            "8132d4d894c80022",
            "7efdbbe0c4742315",
            "59e896bc8da20699",
            "0ba565e7f30e0652",
        ]
    );
    assert_eq!(ids(&output["edges"]), ["6fa11ab87f90b8af"]);
    let nodes = output["nodes"].as_array().unwrap();
    assert_eq!(nodes[0]["type"], "group");
    assert_eq!(nodes[1]["color"], "6");
    assert_eq!(output["edges"][0]["fromSide"], "right");
    assert_eq!(nodes[0]["label"], "JSON Canvas");
    assert!(
        nodes[3]["text"]
            .as_str()
            .unwrap()
            .starts_with("Learn more:\n\n- [Apps]")
    );
    // An absolute path reads the same file.
    let absolute = place.read(sample.to_str().unwrap(), &[]);
    assert_eq!(absolute, output);

    place.write("work/odd.canvas", ODD);
    let odd = place.read("odd.canvas", &[]);
    assert_eq!(ids(&odd["nodes"]), ["a", "b"]);
    assert_eq!(odd["nodes"][0]["zz"], json!({"k": [1]}));
    assert_eq!(odd["nodes"][0]["text"], "one\ntwo");
    assert_eq!(odd["nodes"][1]["type"], "shape");
    assert_eq!(
        odd["edges"],
        json!([{"id": "e", "fromNode": "a", "toNode": "b", "bend": 0.5}])
    );
    assert_ne!(odd["revision"], output["revision"]);
}

#[test]
fn the_revision_follows_the_files_text() {
    let place = Place::new("revision");
    place.write("work/a.canvas", ODD);
    let first = place.read("a.canvas", &[])["revision"].clone();
    let again = place.read("a.canvas", &[])["revision"].clone();
    assert_eq!(first, again);
    place.write("work/a.canvas", &format!("{ODD}\n"));
    let changed = place.read("a.canvas", &[])["revision"].clone();
    assert_ne!(first, changed);
}

#[test]
fn a_summary_gives_the_first_line_of_each_text_only_when_asked() {
    let place = Place::new("summary");
    place.write("work/odd.canvas", ODD);
    let summary = place.read("odd.canvas", &["--summary"]);
    let full = place.read("odd.canvas", &[]);
    assert_eq!(summary["nodes"][0]["text"], "one");
    assert_eq!(summary["nodes"][0]["zz"], json!({"k": [1]}));
    assert_eq!(summary["nodes"][1], full["nodes"][1]);
    assert_eq!(summary["edges"], full["edges"]);
    assert_eq!(summary["revision"], full["revision"]);

    // A large canvas is given whole all the same.
    let body = "word ".repeat(100);
    let nodes: Vec<Value> = (0..150)
        .map(|n| {
            json!({"id": format!("n{n}"), "type": "text", "text": format!("Card {n}\n{body}"),
                "x": n * 10, "y": 0, "width": 100, "height": 100})
        })
        .collect();
    let canvas = json!({"nodes": nodes, "edges": []}).to_string();
    assert!(canvas.len() > 60_000);
    place.write("work/large.canvas", &canvas);
    let full = place.read("large.canvas", &[]);
    assert!(full.get("truncated").is_none(), "{}", full["truncated"]);
    assert_eq!(full["nodes"][7]["text"], format!("Card 7\n{body}"));
    let summary = place.read("large.canvas", &["--summary"]);
    assert_eq!(summary["nodes"][7]["text"], "Card 7");
}

#[test]
fn ids_keep_the_nodes_and_edges_named_and_an_unknown_one_is_not_found() {
    let place = Place::new("ids");
    place.write("work/odd.canvas", ODD);
    let some = place.read("odd.canvas", &["--ids", "e,b"]);
    assert_eq!(ids(&some["nodes"]), ["b"]);
    assert_eq!(ids(&some["edges"]), ["e"]);
    let none = place.read("odd.canvas", &["--ids="]);
    assert_eq!(none["nodes"], json!([]));
    assert_eq!(none["edges"], json!([]));
    let text = place.read_error("odd.canvas", &["--ids", "a,zzz,yyy"], "not_found");
    assert!(text.contains("yyy, zzz"), "{text}");
    assert!(text.contains("read the canvas again"), "{text}");
}

#[test]
fn read_gives_the_pens_strokes_whole_in_the_order_they_were_drawn() {
    let place = Place::new("read-strokes");
    place.write("work/inked.canvas", INKED);
    let output = place.read("inked.canvas", &[]);
    assert_eq!(ids(&output["strokes"]), ["s1", "s2"]);
    assert_eq!(
        output["strokes"][0],
        json!({"id": "s1", "x": 10, "y": 20, "size": 4, "color": "1", "points": [[0, 0], [5.5, 1], [10, 0]]})
    );
    assert_eq!(output["strokes"][1]["zz"], 1);
    // `--summary` cuts texts only.
    let summary = place.read("inked.canvas", &["--summary"]);
    assert_eq!(summary["strokes"], output["strokes"]);
    // `--ids` names strokes as it names nodes and edges.
    let some = place.read("inked.canvas", &["--ids", "s2,a"]);
    assert_eq!(ids(&some["nodes"]), ["a"]);
    assert_eq!(ids(&some["strokes"]), ["s2"]);
    let text = place.read_error("inked.canvas", &["--ids", "s1,s9"], "not_found");
    assert!(text.contains("s9") && !text.contains("s1"), "{text}");
    // A canvas without strokes has none to give.
    place.write("work/three.canvas", THREE);
    assert_eq!(place.read("three.canvas", &[])["strokes"], json!([]));
}

#[test]
fn only_a_regular_canvas_file_is_read() {
    let place = Place::new("invalid");
    place.write("work/notes.md", "# Notes\n");
    fs::create_dir_all(place.work().join("folder.canvas")).unwrap();
    let text = place.read_error("notes.md", &[], "invalid");
    assert!(text.contains(".canvas file"), "{text}");
    let text = place.read_error("folder.canvas", &[], "invalid");
    assert!(text.contains("a folder"), "{text}");
}

#[test]
fn a_named_pipe_is_refused_without_waiting_for_a_writer() {
    let place = Place::new("fifo");
    let fifo = place.work().join("pipe.canvas");
    let made = Command::new("mkfifo").arg(&fifo).status();
    if !made.is_ok_and(|status| status.success()) {
        eprintln!("mkfifo is missing: not tested");
        return;
    }
    let text = place.read_error("pipe.canvas", &[], "invalid");
    assert!(text.contains("not a regular file"), "{text}");
    // Not read here either: that would wait for a writer.
    let text = place.failed(
        &["edit", "pipe.canvas", r#"[{"op":"to_back","id":"a"}]"#],
        "",
        "invalid",
    );
    assert!(text.contains("not a regular file"), "{text}");
}

#[test]
fn a_file_that_is_not_a_canvas_says_where_it_breaks() {
    let place = Place::new("broken");
    place.write("work/broken.canvas", "{\n\t\"nodes\":[\n");
    let text = place.read_error("broken.canvas", &[], "not_a_canvas");
    assert!(text.contains("line"), "{text}");
    fs::write(
        place.work().join("latin1.canvas"),
        b"{\"nodes\":[],\"x\":\"\xe9\"}",
    )
    .unwrap();
    let text = place.read_error("latin1.canvas", &[], "not_a_canvas");
    assert!(text.contains("UTF-8"), "{text}");
}

#[test]
fn a_canvas_with_flaws_is_read_with_its_problems() {
    let place = Place::new("flaws");
    place.write(
        "work/twice.canvas",
        r#"{"nodes":[{"id":"a","type":"text","text":"x"},{"id":"a","type":"text","text":"y"}],"edges":[{"id":"e","fromNode":"a","toNode":"gone"}]}"#,
    );
    let output = place.read("twice.canvas", &[]);
    assert_eq!(ids(&output["nodes"]), ["a", "a"]);
    assert_eq!(ids(&output["edges"]), ["e"]);
    let problems: Vec<&str> = output["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].starts_with("The node id a"), "{problems:?}");
    assert!(problems[1].contains("gone"), "{problems:?}");
    assert!(problems.iter().all(|p| p.ends_with('.')), "{problems:?}");
    // A file that holds JSON, but no canvas: nothing in it, and why.
    place.write("work/list.canvas", "[1]");
    let output = place.read("list.canvas", &[]);
    assert_eq!(output["nodes"], json!([]));
    assert_eq!(output["problems"].as_array().unwrap().len(), 1);
    // A sound canvas has none.
    place.write("work/odd.canvas", ODD);
    let output = place.read("odd.canvas", &[]);
    assert!(output.get("problems").is_none(), "{output}");
}

#[test]
fn a_missing_file_is_the_systems_error() {
    let place = Place::new("io");
    let text = place.read_error("missing.canvas", &[], "io");
    assert!(text.contains("No such file"), "{text}");
}

#[test]
fn any_path_is_followed_with_the_users_rights_its_links_kept() {
    let place = Place::new("links");
    let out = place.write("elsewhere/out.canvas", THREE);
    std::os::unix::fs::symlink(&out, place.work().join("link.canvas")).unwrap();
    std::os::unix::fs::symlink(place.elsewhere(), place.work().join("linked")).unwrap();
    for path in [
        out.to_str().unwrap(),
        "../elsewhere/out.canvas",
        "link.canvas",
        "linked/out.canvas",
    ] {
        let output = place.read(path, &[]);
        assert_eq!(ids(&output["nodes"]), ["a", "f", "g"], "{path}");
    }
    // Written through the link: the link stays one, its file changes.
    place.edit(
        "link.canvas",
        json!([{"op": "update_node", "id": "a", "x": 1}]),
    );
    assert!(
        fs::symlink_metadata(place.work().join("link.canvas"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_ne!(fs::read_to_string(&out).unwrap(), THREE);
    place.create("linked/new.canvas", None);
    assert!(place.elsewhere().join("new.canvas").is_file());
}

// rature canvas edit.

#[test]
fn add_node_adds_each_type_of_card_and_add_edge_joins_them_by_ref() {
    let place = Place::new("add");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "add_node", "ref": "t", "type": "text", "text": "# New\n\nA card.", "color": "4"},
            {"op": "add_node", "ref": "file", "type": "file", "file": "notes.md", "subpath": "#Part", "near": "t"},
            {"op": "add_node", "ref": "l", "type": "link", "url": "https://example.org", "x": 2000.4, "y": -10, "width": 300, "height": 200},
            {"op": "add_node", "type": "group", "label": "Later"},
            {"op": "add_edge", "ref": "e", "from": "t", "to": "a", "fromSide": "left", "toSide": "right", "toEnd": "none", "label": "see", "color": "#00FF80"},
            {"op": "add_edge", "from": "file", "to": "l"}
        ]),
    );
    let t = created(&output, "t");
    let file = created(&output, "file");
    let l = created(&output, "l");
    let group = created(&output, "ops[3]");
    let e = created(&output, "e");
    let fl = created(&output, "ops[5]");
    for id in [t, file, l, group, e, fl] {
        assert_eq!(id.len(), 16, "{id}");
    }
    assert_eq!(output["changed"], json!([]));
    assert_eq!(output["deleted"], json!([]));

    let canvas = place.canvas("a.canvas");
    let card = by_id(&canvas["nodes"], t);
    assert_eq!(card["type"], "text");
    assert_eq!(card["text"], "# New\n\nA card.");
    assert_eq!(card["color"], "4");
    // Right of all the cards: the group reaches 750.
    assert!(card["x"].as_f64().unwrap() >= 750., "{card}");
    let keys: Vec<&str> = card
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["id", "type", "text", "x", "y", "width", "height", "color"]
    );
    let file_card = by_id(&canvas["nodes"], file);
    assert_eq!(file_card["file"], "notes.md");
    assert_eq!(file_card["subpath"], "#Part");
    // Right of its neighbour.
    assert!(
        file_card["x"].as_f64().unwrap()
            > card["x"].as_f64().unwrap() + card["width"].as_f64().unwrap()
    );
    let link = by_id(&canvas["nodes"], l);
    assert_eq!(link["url"], "https://example.org");
    assert_eq!(rect(link), [2000, -10, 300, 200]);
    assert_eq!(by_id(&canvas["nodes"], group)["label"], "Later");
    let edge = by_id(&canvas["edges"], e);
    assert_eq!(
        edge,
        &json!({"id": e, "fromNode": t, "fromSide": "left", "toNode": "a", "toSide": "right", "toEnd": "none", "color": "#00FF80", "label": "see"})
    );
    assert_eq!(
        by_id(&canvas["edges"], fl),
        &json!({"id": fl, "fromNode": file, "toNode": l})
    );
    // New cards on top, in order; what Rature does not know kept.
    assert_eq!(ids(&canvas["nodes"]), ["a", "f", "g", t, file, l, group]);
    assert_eq!(canvas["meta"], json!({"by": "test"}));
    assert_eq!(by_id(&canvas["nodes"], "a")["zz"], 1);
    // The revision given is the file's, as read gives it.
    let read = place.read("a.canvas", &[]);
    assert_eq!(read["revision"], output["revision"]);
    // Written as Rature writes a canvas: one card a line.
    let text = fs::read_to_string(place.work().join("a.canvas")).unwrap();
    assert!(
        text.starts_with("{\n\t\"nodes\":[\n\t\t{\"id\":\"a\""),
        "{text}"
    );
}

#[test]
fn the_operations_can_come_from_stdin() {
    let place = Place::new("stdin");
    place.write("work/a.canvas", THREE);
    let output = place.ok(
        &["edit", "a.canvas", "-"],
        r#"[{"op": "update_node", "id": "a", "x": 5}]"#,
    );
    assert_eq!(output["changed"], json!(["a"]));
    assert_eq!(by_id(&place.canvas("a.canvas")["nodes"], "a")["x"], 5);
    let output = place.ok(
        &["create", "b.canvas", "-"],
        r#"[{"op": "add_node", "ref": "n", "type": "text", "text": "N"}]"#,
    );
    assert_eq!(
        ids(&place.canvas("b.canvas")["nodes"]),
        [created(&output, "n")]
    );
}

#[test]
fn update_node_sets_only_the_fields_it_names() {
    let place = Place::new("update");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "update_node", "id": "a", "x": 10.6, "color": "#ABCDEF"},
            {"op": "update_node", "id": "f", "width": 420, "height": 380, "file": "other.md", "subpath": "#Top"},
            {"op": "update_node", "id": "g", "label": null, "y": -60, "alone": true},
            // Nothing changes: not said to be changed.
            {"op": "update_node", "id": "a", "text": "Alpha beta"}
        ]),
    );
    assert_eq!(output["changed"], json!(["a", "f", "g"]));
    let canvas = place.canvas("a.canvas");
    let a = by_id(&canvas["nodes"], "a");
    assert_eq!((a["x"].clone(), a["y"].clone()), (json!(11), json!(0)));
    assert_eq!(a["color"], "#ABCDEF");
    assert_eq!(a["text"], "Alpha beta");
    assert_eq!(a["zz"], 1);
    let f = by_id(&canvas["nodes"], "f");
    assert_eq!(rect(f), [300, 0, 420, 380]);
    assert_eq!(
        (f["file"].clone(), f["subpath"].clone()),
        (json!("other.md"), json!("#Top"))
    );
    let g = by_id(&canvas["nodes"], "g");
    assert!(g.get("label").is_none(), "{g}");
    assert_eq!(g["y"], -60);
    // The colour removed.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "color": null}]),
    );
    assert_eq!(output["changed"], json!(["a"]));
    assert!(
        by_id(&place.canvas("a.canvas")["nodes"], "a")
            .get("color")
            .is_none()
    );

    // A link card's address, a text card's text.
    place.write("work/b.canvas", r#"{"nodes":[{"id":"l","type":"link","url":"https://a.example","x":0,"y":0,"width":400,"height":300},{"id":"t","type":"text","text":"x","x":500,"y":0,"width":250,"height":60}],"edges":[]}"#);
    place.edit(
        "b.canvas",
        json!([
            {"op": "update_node", "id": "l", "url": "https://b.example"},
            {"op": "update_node", "id": "t", "text": "y"}
        ]),
    );
    let canvas = place.canvas("b.canvas");
    assert_eq!(by_id(&canvas["nodes"], "l")["url"], "https://b.example");
    assert_eq!(by_id(&canvas["nodes"], "t")["text"], "y");

    // A field of another type of card.
    for (op, says) in [
        (
            json!({"op": "update_node", "id": "a", "url": "https://x.example"}),
            "`url` is a field of a link card, and a is a text card",
        ),
        (
            json!({"op": "update_node", "id": "f", "text": "x"}),
            "`text` is a field of a text card",
        ),
        (
            json!({"op": "update_node", "id": "a", "label": "x"}),
            "group card",
        ),
        (
            json!({"op": "update_node", "id": "g", "replace": {"old": "G", "new": "H"}}),
            "`replace` changes a text card's text",
        ),
    ] {
        let text = place.edit_refused("a.canvas", json!([op]), "invalid");
        assert!(text.contains(says), "{text}");
        assert!(text.starts_with("ops[0] (update_node): "), "{text}");
    }
}

#[test]
fn replace_changes_words_only_when_they_are_there_once() {
    let place = Place::new("replace");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "replace": {"old": "beta", "new": "gamma"}}]),
    );
    assert_eq!(output["changed"], json!(["a"]));
    assert_eq!(
        by_id(&place.canvas("a.canvas")["nodes"], "a")["text"],
        "Alpha gamma"
    );
    // Not there any more: changed meanwhile.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "replace": {"old": "beta", "new": "delta"}}]),
        "not_found",
    );
    assert!(text.contains("is not in the text of a"), "{text}");
    // There twice, or more.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "replace": {"old": "a", "new": "o"}}]),
        "invalid",
    );
    assert!(text.contains("more than once"), "{text}");
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "text": "x", "replace": {"old": "Alpha", "new": "o"}}]),
        "invalid",
    );
    assert!(text.contains("not both"), "{text}");
    // `new` empty deletes the words.
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "replace": {"old": " gamma", "new": ""}}]),
    );
    assert_eq!(
        by_id(&place.canvas("a.canvas")["nodes"], "a")["text"],
        "Alpha"
    );
}

#[test]
fn delete_node_takes_its_edges_and_delete_edge_one_edge() {
    let place = Place::new("delete");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "update_node", "id": "g", "x": 0, "alone": true},
            {"op": "delete_node", "id": "g"}
        ]),
    );
    assert_eq!(output["deleted"], json!(["g", "ag"]));
    assert_eq!(output["changed"], json!([]), "changed, then deleted");
    let canvas = place.canvas("a.canvas");
    assert_eq!(ids(&canvas["nodes"]), ["a", "f"]);
    assert_eq!(ids(&canvas["edges"]), ["af"]);
    let output = place.edit("a.canvas", json!([{"op": "delete_edge", "id": "af"}]));
    assert_eq!(output["deleted"], json!(["af"]));
    let canvas = place.canvas("a.canvas");
    assert_eq!(ids(&canvas["nodes"]), ["a", "f"]);
    assert_eq!(canvas["edges"], json!([]));
    // Deleted: not found after.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "delete_node", "id": "g"}]),
        "not_found",
    );
    assert!(text.contains("no node has the id g"), "{text}");
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "delete_edge", "id": "af"}]),
        "not_found",
    );
    assert!(text.contains("no edge has the id af"), "{text}");
    // A node is not an edge, nor the other way.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "delete_edge", "id": "a"}]),
        "invalid",
    );
    assert!(text.contains("a node, and takes an edge"), "{text}");
}

#[test]
fn update_edge_sets_its_fields_and_never_an_end_to_no_node() {
    let place = Place::new("update-edge");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "add_node", "ref": "n", "type": "text", "text": "N"},
            {"op": "update_edge", "id": "af", "to": "n", "fromEnd": "arrow", "color": "2"},
            {"op": "update_edge", "id": "ag", "label": null, "from": "f"}
        ]),
    );
    let n = created(&output, "n");
    assert_eq!(output["changed"], json!(["af", "ag"]));
    let canvas = place.canvas("a.canvas");
    assert_eq!(
        by_id(&canvas["edges"], "af"),
        &json!({"id": "af", "fromNode": "a", "toNode": n, "fromEnd": "arrow", "color": "2"})
    );
    assert_eq!(
        by_id(&canvas["edges"], "ag"),
        &json!({"id": "ag", "fromNode": "f", "toNode": "g"})
    );
    // An end to no node, or to an edge: refused, nothing written.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "to": "zzz"}]),
        "not_found",
    );
    assert!(text.contains("`to`: no node has the id zzz"), "{text}");
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "from": "ag"}]),
        "invalid",
    );
    assert!(text.contains("an edge, and takes a node"), "{text}");
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "from": null}]),
        "invalid",
    );
    assert!(text.contains("cannot be removed"), "{text}");
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "add_edge", "from": "a", "to": "nope"}]),
        "not_found",
    );
    assert!(text.contains("nope"), "{text}");
    // A node deleted earlier in the call is no end.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "delete_node", "id": "f"}, {"op": "add_edge", "from": "a", "to": "f"}]),
        "not_found",
    );
    assert!(text.starts_with("ops[1] (add_edge): "), "{text}");
}

#[test]
fn to_front_and_to_back_change_the_drawing_order() {
    let place = Place::new("order");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "to_back", "id": "g"},
            {"op": "to_front", "id": "a"},
            // There already: nothing to say.
            {"op": "to_front", "id": "a"}
        ]),
    );
    assert_eq!(output["changed"], json!(["g", "a"]));
    assert_eq!(ids(&place.canvas("a.canvas")["nodes"]), ["g", "f", "a"]);
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "to_front", "id": "af"}]),
        "invalid",
    );
    assert!(text.contains("an edge, and takes a node"), "{text}");
}

#[test]
fn add_stroke_keeps_its_points_as_the_window_keeps_them() {
    let place = Place::new("add-stroke");
    place.write("work/a.canvas", THREE);
    // Points on the canvas: kept from the first one, rounded, each to a tenth of a pixel.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_stroke", "ref": "s", "points": [[12.04, 41], [20, 45.62], [30, 41]], "color": "2"}]),
    );
    let s = created(&output, "s").to_owned();
    assert_eq!(s.len(), 16, "{s}");
    assert_eq!(output["changed"], json!([]));
    // The window's fields in the window's order, Rature's key after the keys that were there.
    let canvas = place.canvas("a.canvas");
    let top: Vec<&String> = canvas.as_object().unwrap().keys().collect();
    assert_eq!(top, ["nodes", "edges", "meta", "rature"]);
    let stroke = &canvas["rature"]["strokes"][0];
    assert_eq!(
        stroke,
        &json!({"id": s, "x": 12, "y": 41, "size": 4, "color": "2", "points": [[0, 0], [8, 4.6], [18, 0]]})
    );
    let keys: Vec<&String> = stroke.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["id", "x", "y", "size", "color", "points"]);
    // Points from `x` and `y`, a size of its own, no colour: the text's.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_stroke", "ref": "t", "x": 100, "y": -200, "points": [[0, 0], [10, 5]], "size": 6}]),
    );
    let t = created(&output, "t");
    let strokes = &place.canvas("a.canvas")["rature"]["strokes"];
    assert_eq!(ids(strokes), [s.as_str(), t]);
    assert_eq!(
        by_id(strokes, t),
        &json!({"id": t, "x": 100, "y": -200, "size": 6, "points": [[0, 0], [10, 5]]})
    );
    // A dot, and a stroke moved by its ref in the call that adds it.
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "add_stroke", "ref": "dot", "points": [[5, 5]]},
            {"op": "move_stroke", "id": "dot", "x": 50}
        ]),
    );
    let dot = created(&output, "dot");
    assert_eq!(output["changed"], json!([]));
    let strokes = &place.canvas("a.canvas")["rature"]["strokes"];
    assert_eq!(
        by_id(strokes, dot),
        &json!({"id": dot, "x": 50, "y": 5, "size": 4, "points": [[0, 0]]})
    );
    // As many points as the window outlines.
    let most: Vec<Value> = (0..4096).map(|i| json!([i, i % 7])).collect();
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_stroke", "ref": "long", "points": most}]),
    );
    let long = created(&output, "long");
    let strokes = &place.canvas("a.canvas")["rature"]["strokes"];
    assert_eq!(
        by_id(strokes, long)["points"].as_array().unwrap().len(),
        4096
    );
}

#[test]
fn move_stroke_sets_its_place_and_delete_stroke_takes_it_away() {
    let place = Place::new("move-stroke");
    place.write("work/a.canvas", INKED);
    let stroke = |id: &str| by_id(&place.canvas("a.canvas")["rature"]["strokes"], id).clone();
    let output = place.edit(
        "a.canvas",
        json!([{"op": "move_stroke", "id": "s1", "x": 40.4, "y": -3}]),
    );
    assert_eq!(output["changed"], json!(["s1"]));
    // To the pixel, as a card is placed; its points and its other fields as they were.
    assert_eq!(
        stroke("s1"),
        json!({"id": "s1", "x": 40, "y": -3, "size": 4, "color": "1", "points": [[0, 0], [5.5, 1], [10, 0]]})
    );
    let output = place.edit(
        "a.canvas",
        json!([{"op": "move_stroke", "id": "s2", "y": 0}]),
    );
    assert_eq!(output["changed"], json!(["s2"]));
    assert_eq!(
        (stroke("s2")["x"].clone(), stroke("s2")["zz"].clone()),
        (json!(100), json!(1))
    );
    // Where it is already: nothing changes.
    let before = fs::read(place.work().join("a.canvas")).unwrap();
    let output = place.edit(
        "a.canvas",
        json!([{"op": "move_stroke", "id": "s2", "x": 100}]),
    );
    assert_eq!(output["changed"], json!([]));
    assert_eq!(fs::read(place.work().join("a.canvas")).unwrap(), before);

    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "move_stroke", "id": "s2", "x": 1},
            {"op": "delete_stroke", "id": "s2"}
        ]),
    );
    assert_eq!(output["changed"], json!([]));
    assert_eq!(output["deleted"], json!(["s2"]));
    let canvas = place.canvas("a.canvas");
    assert_eq!(ids(&canvas["rature"]["strokes"]), ["s1"]);
    assert_eq!(ids(&canvas["nodes"]), ["a"]);
    // The last one deleted: Rature's other key stays, and so does the list.
    place.edit("a.canvas", json!([{"op": "delete_stroke", "id": "s1"}]));
    assert_eq!(
        place.canvas("a.canvas")["rature"],
        json!({"later": true, "strokes": []})
    );
    // A key that held strokes alone goes with the last of them, as the window's undo leaves it.
    place.write("work/b.canvas", THREE);
    let output = place.edit(
        "b.canvas",
        json!([{"op": "add_stroke", "ref": "s", "points": [[0, 0], [1, 1]]}]),
    );
    let s = created(&output, "s");
    place.edit("b.canvas", json!([{"op": "delete_stroke", "id": s}]));
    assert!(place.canvas("b.canvas").get("rature").is_none());
}

#[test]
fn a_write_that_names_no_stroke_keeps_rature_key_as_it_was() {
    let place = Place::new("keep-strokes");
    place.write("work/a.canvas", INKED);
    let before = place.canvas("a.canvas")["rature"].clone();
    place.edit(
        "a.canvas",
        json!([
            {"op": "update_node", "id": "a", "x": 5, "text": "Beta"},
            {"op": "add_node", "ref": "b", "type": "text", "text": "B"},
            {"op": "add_edge", "from": "a", "to": "b"}
        ]),
    );
    let after = place.canvas("a.canvas");
    assert_eq!(after["rature"], before);
    assert_eq!(after["nodes"][0]["text"], "Beta");
    // The card a stroke was drawn over deleted, the stroke stays.
    place.edit("a.canvas", json!([{"op": "delete_node", "id": "a"}]));
    assert_eq!(place.canvas("a.canvas")["rature"], before);
    // A key of Rature's own without strokes is written as it was, and gets none.
    place.write(
        "work/b.canvas",
        r#"{"nodes":[{"id":"a","type":"text","text":"A","x":0,"y":0,"width":10,"height":10}],"edges":[],"rature":{"other":{"k":[1]}}}"#,
    );
    place.edit(
        "b.canvas",
        json!([{"op": "update_node", "id": "a", "y": 9}]),
    );
    let text = fs::read_to_string(place.work().join("b.canvas")).unwrap();
    assert!(
        text.contains("\n\t\"rature\":{\"other\":{\"k\":[1]}}\n"),
        "{text}"
    );
}

#[test]
fn stroke_operations_are_refused_with_the_file_untouched() {
    let place = Place::new("stroke-invalid");
    place.write("work/a.canvas", INKED);
    let too_many: Vec<Value> = (0..4097).map(|i| json!([i, 0])).collect();
    for (ops, says) in [
        (json!([{"op": "add_stroke"}]), "`points` is required"),
        (
            json!([{"op": "add_stroke", "points": "0,0 1,1"}]),
            "`points` must be a list of [x, y]",
        ),
        (
            json!([{"op": "add_stroke", "points": []}]),
            "`points` must hold one point at least",
        ),
        (
            json!([{"op": "add_stroke", "points": too_many}]),
            "4096 points at most, not 4097",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0], [1]]}]),
            "`points[1]` must be [x, y]",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0], [1, "2"]]}]),
            "`points[1]` must be [x, y]",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0], [1, null]]}]),
            "`points[1]` must be [x, y]",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0], [1e300, 0]]}]),
            "`points[1]` is too far",
        ),
        (
            json!([{"op": "add_stroke", "x": 1e300, "y": 0, "points": [[0, 0]]}]),
            "`points[0]` is too far",
        ),
        (
            json!([{"op": "add_stroke", "x": 1, "points": [[0, 0]]}]),
            "both `x` and `y`",
        ),
        (
            json!([{"op": "add_stroke", "x": "1", "y": 0, "points": [[0, 0]]}]),
            "`x` must be a number",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0]], "size": 0}]),
            "`size` must be more than 0",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0]], "size": 65}]),
            "64 at most",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0]], "size": null}]),
            "`size` must be a number",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0]], "color": "red"}]),
            "`color` must be \"1\" to \"6\"",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0]], "pressure": [1]}]),
            "`pressure` is not a field of add_stroke",
        ),
        (
            json!([{"op": "add_stroke", "points": [[0, 0]], "id": "mine"}]),
            "`id` is not a field of add_stroke",
        ),
        (
            json!([{"op": "add_stroke", "ref": "r", "points": [[0, 0]]}, {"op": "add_node", "ref": "r", "type": "text", "text": "x"}]),
            "the ref r is given twice",
        ),
        (json!([{"op": "move_stroke", "x": 1}]), "`id` is required"),
        (
            json!([{"op": "move_stroke", "id": "s1"}]),
            "nothing to change: give `x`, `y` or both",
        ),
        (
            json!([{"op": "move_stroke", "id": "s1", "x": null}]),
            "`x` must be a number",
        ),
        (
            json!([{"op": "move_stroke", "id": "s1", "x": 1e300}]),
            "`x` is too far",
        ),
        (
            json!([{"op": "move_stroke", "id": "s1", "x": 1, "points": [[0, 0]]}]),
            "`points` is not a field of move_stroke",
        ),
        (json!([{"op": "delete_stroke"}]), "`id` is required"),
        (
            json!([{"op": "delete_stroke", "id": "s1", "x": 1}]),
            "`x` is not a field of delete_stroke",
        ),
        // Checked against the canvas: the ids it has.
        (
            json!([{"op": "add_stroke", "ref": "s1", "points": [[0, 0]]}]),
            "the ref s1 is the id of a node, an edge or a stroke",
        ),
        (
            json!([{"op": "add_node", "ref": "s2", "type": "text", "text": "x"}]),
            "the ref s2 is the id of a node, an edge or a stroke",
        ),
        (
            json!([{"op": "delete_stroke", "id": "a"}]),
            "`id` names a, a node, and takes a stroke",
        ),
        (
            json!([{"op": "move_stroke", "id": "s1", "x": 1}, {"op": "delete_node", "id": "s1"}]),
            "`id` names s1, a stroke, and takes a node",
        ),
        (
            json!([{"op": "add_stroke", "ref": "r", "points": [[0, 0]]}, {"op": "add_edge", "from": "a", "to": "r"}]),
            "`to` names r, a stroke added by this call, and takes a node",
        ),
        (
            json!([{"op": "add_node", "ref": "r", "type": "text", "text": "x"}, {"op": "move_stroke", "id": "r", "x": 1}]),
            "`id` names r, a node added by this call, and takes a stroke",
        ),
    ] {
        let text = place.edit_refused("a.canvas", ops.clone(), "invalid");
        assert!(text.contains(says), "{ops}: {text}");
        assert!(text.contains("Nothing was applied."), "{text}");
    }
    for ops in [
        json!([{"op": "move_stroke", "id": "s9", "x": 1}]),
        json!([{"op": "delete_stroke", "id": "s1"}, {"op": "delete_stroke", "id": "s1"}]),
    ] {
        let text = place.edit_refused("a.canvas", ops.clone(), "not_found");
        assert!(text.contains("no stroke has the id"), "{ops}: {text}");
    }
    // Numbers JSON cannot hold are no numbers: never a point.
    for ops in [
        r#"[{"op":"add_stroke","points":[[NaN,0]]}]"#,
        r#"[{"op":"add_stroke","points":[[Infinity,0]]}]"#,
        r#"[{"op":"add_stroke","points":[[1e999,0]]}]"#,
    ] {
        let text = place.edit_text_refused("a.canvas", ops, "invalid");
        assert!(text.contains("Nothing was applied."), "{ops}: {text}");
    }
    assert_eq!(
        fs::read_to_string(place.work().join("a.canvas")).unwrap(),
        INKED
    );
}

#[test]
fn stroke_edits_check_the_revision_and_wait_for_the_windows_lock() {
    let place = Place::new("stroke-stale");
    let file = place.write("work/a.canvas", INKED);
    let revision = place.read("a.canvas", &[])["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    let op = json!([{"op": "move_stroke", "id": "s1", "x": 0}]).to_string();
    place.ok(&["edit", "a.canvas", &op, "--if-revision", &revision], "");
    for op in [
        json!([{"op": "add_stroke", "points": [[0, 0]]}]),
        json!([{"op": "move_stroke", "id": "s1", "x": 5}]),
        json!([{"op": "delete_stroke", "id": "s1"}]),
    ] {
        let before = fs::read(&file).unwrap();
        let text = place.failed(
            &[
                "edit",
                "a.canvas",
                &op.to_string(),
                "--if-revision",
                &revision,
            ],
            "",
            "stale",
        );
        assert!(text.contains("Nothing was applied"), "{text}");
        assert_eq!(fs::read(&file).unwrap(), before);
    }
    // While the window writes the canvas, an edit waits for it.
    let lock = lock_of(&place, &file);
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = fs::File::create(&lock).unwrap();
    held.lock().unwrap();
    let written = fs::read(&file).unwrap();
    std::thread::scope(|scope| {
        let edit =
            scope.spawn(|| place.edit("a.canvas", json!([{"op": "delete_stroke", "id": "s2"}])));
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(
            fs::read(&file).unwrap(),
            written,
            "written while the lock is held"
        );
        drop(held);
        assert_eq!(edit.join().unwrap()["deleted"], json!(["s2"]));
    });
    assert_eq!(ids(&place.canvas("a.canvas")["rature"]["strokes"]), ["s1"]);
}

#[test]
fn the_operations_go_all_or_none_and_the_error_names_the_one_that_failed() {
    let place = Place::new("atomic");
    place.write("work/a.canvas", THREE);
    let text = place.edit_refused(
        "a.canvas",
        json!([
            {"op": "add_node", "type": "text", "text": "kept?"},
            {"op": "update_node", "id": "a", "x": 99},
            {"op": "update_node", "id": "missing", "x": 1}
        ]),
        "not_found",
    );
    assert!(text.starts_with("ops[2] (update_node): "), "{text}");
    assert!(text.contains("Nothing was applied."), "{text}");
    assert!(text.contains("rature canvas read"), "{text}");
}

#[test]
fn bad_json_is_refused_with_nothing_written() {
    let place = Place::new("bad-json");
    place.write("work/a.canvas", THREE);
    for (ops, says) in [
        ("[{\"op\":", "OPS is not JSON"),
        ("", "OPS is not JSON"),
        (
            "{\"op\": \"to_back\", \"id\": \"a\"}",
            "OPS must be a JSON array",
        ),
        ("[]", "OPS is empty"),
    ] {
        let text = place.edit_text_refused("a.canvas", ops, "invalid");
        assert!(text.contains(says), "{ops}: {text}");
        assert!(text.contains("Nothing was applied."), "{text}");
    }
    let text = place.failed(&["edit", "a.canvas", "-"], "[1, ", "invalid");
    assert!(text.contains("OPS is not JSON"), "{text}");
    assert_eq!(
        fs::read_to_string(place.work().join("a.canvas")).unwrap(),
        THREE
    );
}

#[test]
fn a_file_card_given_a_missing_file_is_written_and_named_in_problems() {
    let place = Place::new("missing-file");
    place.write("work/a.canvas", THREE);
    place.write("work/notes.md", "# Notes\n");
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "add_node", "ref": "gone", "type": "file", "file": "nexiste/pas.md"},
            {"op": "add_node", "ref": "here", "type": "file", "file": "notes.md"},
            {"op": "update_node", "id": "f", "file": "other.md"}
        ]),
    );
    let gone = created(&output, "gone");
    let here = created(&output, "here");
    let problems: Vec<&str> = output["problems"]
        .as_array()
        .unwrap_or_else(|| panic!("no problems: {output}"))
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].contains(gone), "{problems:?}");
    assert!(problems[0].contains("nexiste/pas.md"), "{problems:?}");
    assert!(problems[1].contains("other.md"), "{problems:?}");
    assert!(problems.iter().all(|p| !p.contains(here)), "{problems:?}");
    assert!(problems.iter().all(|p| p.ends_with('.')), "{problems:?}");
    // Written all the same.
    let canvas = place.canvas("a.canvas");
    assert_eq!(by_id(&canvas["nodes"], gone)["file"], "nexiste/pas.md");
    assert_eq!(by_id(&canvas["nodes"], "f")["file"], "other.md");
    // A card whose file the call does not set is not said, whatever its file.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "x": 10}]),
    );
    assert!(output.get("problems").is_none(), "{output}");
    // A file there: nothing said.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "file": "notes.md"}]),
    );
    assert!(output.get("problems").is_none(), "{output}");
    // create says it too.
    let ops = json!([{"op": "add_node", "type": "file", "file": "nexiste/pas.md"}]);
    let output = place.create("b.canvas", Some(ops));
    let gone = created(&output, "ops[0]");
    let problems = output["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    let problem = problems[0].as_str().unwrap();
    assert!(problem.contains(gone), "{problem}");
    assert_eq!(ids(&place.canvas("b.canvas")["nodes"]), [gone]);
}

#[test]
fn the_help_says_positions_and_sizes_are_rounded_to_whole_pixels() {
    let place = Place::new("help-rounded");
    let ran = place.run(&["canvas", "--help"], "");
    assert_eq!(ran.code, Some(0));
    let help = ran.out.split_whitespace().collect::<Vec<_>>().join(" ");
    for says in ["rounded to whole pixels", "(199.3 is written 199)"] {
        assert!(help.contains(says), "{says}: {help}");
    }
    // As it says.
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_node", "ref": "n", "type": "text", "text": "N", "x": 199.3, "y": -20.6, "width": 120.5, "height": 80.2}]),
    );
    let n = created(&output, "n");
    assert_eq!(
        rect(by_id(&place.canvas("a.canvas")["nodes"], n)),
        [199, -21, 121, 80]
    );
}

#[test]
fn an_empty_edit_with_a_revision_checks_it_and_writes_nothing() {
    let place = Place::new("empty-revision");
    let file = place.write("work/a.canvas", THREE);
    let revision = place.read("a.canvas", &[])["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    // THREE is not as Rature writes a canvas: any write would show.
    let output = place.ok(&["edit", "a.canvas", "[]", "--if-revision", &revision], "");
    assert_eq!(output["revision"], revision.as_str());
    assert_eq!(output["created"], json!({}));
    assert_eq!(output["changed"], json!([]));
    assert_eq!(output["deleted"], json!([]));
    assert!(output.get("problems").is_none(), "{output}");
    assert_eq!(fs::read_to_string(&file).unwrap(), THREE);
    // Changed since: stale, and still nothing written.
    place.write("work/a.canvas", ODD);
    let text = place.failed(
        &["edit", "a.canvas", "[]", "--if-revision", &revision],
        "",
        "stale",
    );
    assert!(text.contains("Nothing was applied"), "{text}");
    assert_eq!(fs::read_to_string(&file).unwrap(), ODD);
    // Without a revision, an empty list is still refused.
    let text = place.edit_text_refused("a.canvas", "[]", "invalid");
    assert!(text.contains("OPS is empty"), "{text}");
}

#[test]
fn invalid_operations_say_what_is_allowed_before_the_file_is_read() {
    let place = Place::new("edit-invalid");
    place.write("work/a.canvas", THREE);
    place.write("work/notes.md", "# Notes\n");
    let text = place.failed(
        &["edit", "notes.md", r#"[{"op":"to_back","id":"a"}]"#],
        "",
        "invalid",
    );
    assert!(text.contains(".canvas file"), "{text}");
    for (ops, says) in [
        (json!([1]), "ops[0]: an operation must be an object"),
        (json!([{"op": "move"}]), "`op` must be one of add_node"),
        (json!([{"id": "a"}]), "not nothing"),
        (
            json!([{"op": "add_node", "text": "x"}]),
            "`type` is required",
        ),
        (
            json!([{"op": "add_node", "type": "shape"}]),
            "`type` must be one of text, file, link, group",
        ),
        (
            json!([{"op": "add_node", "type": "text"}]),
            "`text` is required",
        ),
        (
            json!([{"op": "add_node", "type": "file"}]),
            "`file` is required",
        ),
        (
            json!([{"op": "add_node", "type": "link"}]),
            "`url` is required",
        ),
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "url": "u"}]),
            "`url` is a field of a link card",
        ),
        (
            json!([{"op": "add_node", "type": "file", "file": "a.md", "subpath": "Part"}]),
            "`subpath` must begin with #",
        ),
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "x": 1}]),
            "both `x` and `y`",
        ),
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "x": 1, "y": 1, "near": "a"}]),
            "`near` places a card",
        ),
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "width": 0}]),
            "`width` must be 1 or more",
        ),
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "x": "1", "y": 1}]),
            "`x` must be a number",
        ),
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "color": "red"}]),
            "`color` must be \"1\" to \"6\"",
        ),
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "ref": "a b"}]),
            "`ref` must be 1 to 64",
        ),
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "ref": "r"}, {"op": "add_edge", "ref": "r", "from": "a", "to": "f"}]),
            "the ref r is given twice",
        ),
        (
            json!([{"op": "add_edge", "from": "a", "to": "f", "toSide": "up"}]),
            "`toSide` must be one of top, right, bottom, left",
        ),
        (
            json!([{"op": "add_edge", "from": "a", "to": "f", "toEnd": "dot"}]),
            "`toEnd` must be one of none, arrow",
        ),
        (json!([{"op": "add_edge", "from": "a"}]), "`to` is required"),
        (
            json!([{"op": "update_node", "id": "a"}]),
            "nothing to change",
        ),
        (
            json!([{"op": "update_node", "id": "a", "alone": true}]),
            "nothing to change",
        ),
        (
            json!([{"op": "update_node", "id": "g", "x": 1, "alone": "yes"}]),
            "`alone` must be true or false",
        ),
        (
            json!([{"op": "update_node", "id": "a", "x": null}]),
            "`x` must be a number",
        ),
        (
            json!([{"op": "update_node", "id": "a", "text": null}]),
            "`text` cannot be removed",
        ),
        (
            json!([{"op": "update_node", "id": "a", "replace": {"old": "a"}}]),
            "`new` is required",
        ),
        (
            json!([{"op": "update_node", "id": "a", "replace": "a"}]),
            "`replace` must be an object",
        ),
        (
            json!([{"op": "update_node", "id": "a", "x": 1, "from": "a"}]),
            "`from` is not a field of update_node",
        ),
        (
            json!([{"op": "update_edge", "id": "af"}]),
            "nothing to change",
        ),
        (json!([{"op": "delete_node"}]), "`id` is required"),
        (
            json!([{"op": "delete_node", "id": "a", "x": 1}]),
            "`x` is not a field of delete_node",
        ),
        (
            json!([{"op": "to_back", "id": ""}]),
            "`id` must not be empty",
        ),
        // Checked against the canvas: a ref that is an id already.
        (
            json!([{"op": "add_node", "type": "text", "text": "x", "ref": "a"}]),
            "the ref a is the id of a node",
        ),
    ] {
        let text = place.edit_refused("a.canvas", ops.clone(), "invalid");
        assert!(text.contains(says), "{ops}: {text}");
    }
    assert_eq!(
        fs::read_to_string(place.work().join("a.canvas")).unwrap(),
        THREE
    );
}

#[test]
fn if_revision_refuses_a_canvas_changed_since_as_stale() {
    let place = Place::new("stale");
    place.write("work/a.canvas", THREE);
    let revision = place.read("a.canvas", &[])["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    let op = json!([{"op": "update_node", "id": "a", "x": 1}]).to_string();
    let output = place.ok(&["edit", "a.canvas", &op, "--if-revision", &revision], "");
    let now = output["revision"].as_str().unwrap().to_owned();
    assert_ne!(now, revision);
    // The revision read before that write is stale now.
    let before = fs::read(place.work().join("a.canvas")).unwrap();
    let op = json!([{"op": "update_node", "id": "a", "x": 2}]).to_string();
    let text = place.failed(
        &[
            "edit",
            "a.canvas",
            &op,
            &format!("--if-revision={revision}"),
        ],
        "",
        "stale",
    );
    assert!(text.contains(&now), "the current revision: {text}");
    assert!(text.contains("Nothing was applied"), "{text}");
    assert_eq!(fs::read(place.work().join("a.canvas")).unwrap(), before);
}

#[test]
fn an_edit_while_the_lock_is_held_waits_then_applies() {
    let place = Place::new("wait");
    let file = place.write("work/a.canvas", THREE);
    let lock = lock_of(&place, &file);
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = fs::File::create(&lock).unwrap();
    held.lock().unwrap();
    let started = Instant::now();
    std::thread::scope(|scope| {
        let edit = scope.spawn(|| {
            place.edit(
                "a.canvas",
                json!([{"op": "update_node", "id": "a", "x": 7}]),
            )
        });
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            THREE,
            "written while the lock is held"
        );
        drop(held);
        let output = edit.join().unwrap();
        assert_eq!(output["changed"], json!(["a"]));
    });
    assert!(started.elapsed() >= Duration::from_millis(400));
    assert_eq!(by_id(&place.canvas("a.canvas")["nodes"], "a")["x"], 7);
}

#[test]
fn a_canvas_another_process_is_writing_is_busy() {
    let place = Place::new("busy");
    let file = place.write("work/a.canvas", THREE);
    let lock = lock_of(&place, &file);
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = fs::File::create(&lock).unwrap();
    held.lock().unwrap();
    // A new canvas's lock is its path's.
    let new = fs::File::create(lock_of(&place, &place.work().join("new.canvas"))).unwrap();
    new.lock().unwrap();
    let started = Instant::now();
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "x": 1}]),
        "busy",
    );
    assert!(started.elapsed() >= Duration::from_secs(2), "waited for it");
    assert!(text.contains("Try again"), "{text}");
    let text = place.failed(&["create", "new.canvas"], "", "busy");
    assert!(text.contains("new.canvas"), "{text}");
    assert!(!place.work().join("new.canvas").exists());
    drop((held, new));
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "x": 1}]),
    );
    place.create("new.canvas", None);
}

#[test]
fn a_canvas_with_flaws_or_not_json_is_never_written() {
    let place = Place::new("edit-broken");
    place.write(
        "work/twice.canvas",
        r#"{"nodes":[{"id":"a","type":"text","text":"x"},{"id":"a","type":"text","text":"y"}],"edges":[]}"#,
    );
    let op = json!([{"op": "add_node", "type": "text", "text": "z"}]);
    let text = place.edit_refused("twice.canvas", op.clone(), "not_a_canvas");
    assert!(text.contains("the node id a is already"), "{text}");
    place.write("work/broken.canvas", "{\"nodes\":[");
    let text = place.edit_refused("broken.canvas", op.clone(), "not_a_canvas");
    assert!(text.contains("not JSON"), "{text}");
    fs::write(
        place.work().join("latin1.canvas"),
        b"{\"nodes\":[],\"x\":\"\xe9\"}",
    )
    .unwrap();
    let text = place.edit_refused("latin1.canvas", op, "not_a_canvas");
    assert!(text.contains("UTF-8"), "{text}");
}

#[test]
fn cards_placed_by_rature_never_overlap() {
    let place = Place::new("placement");
    place.write("work/a.canvas", SAMPLE);
    let texts = [
        "Short",
        "A card with a longer line of text, long enough to be wrapped once or twice.",
        "# Title\n\n- one\n- two\n- three\n- four",
        "",
    ];
    // In several calls, as cards are added one after the other.
    for round in 0..4 {
        let mut ops = Vec::new();
        for (n, text) in texts.iter().enumerate() {
            let mut op =
                json!({"op": "add_node", "ref": format!("c{n}"), "type": "text", "text": text});
            match (round + n) % 3 {
                0 => op["near"] = json!("59e896bc8da20699"),
                1 if n > 0 => op["near"] = json!(format!("c{}", n - 1)),
                _ => {}
            }
            ops.push(op);
        }
        ops.push(json!({"op": "add_node", "type": "file", "file": "readme.md", "near": "8132d4d894c80022"}));
        ops.push(json!({"op": "add_node", "type": "group", "label": "Later", "near": "754a8ef995f366bc"}));
        place.edit("a.canvas", Value::Array(ops));
    }
    let canvas = place.canvas("a.canvas");
    assert_eq!(canvas["nodes"].as_array().unwrap().len(), 5 + 4 * 6);
    // The sample's own cards do not overlap, but its group holds three: leave them out.
    let mut placed = canvas.clone();
    placed["nodes"] = canvas["nodes"].as_array().unwrap()[1..].to_vec().into();
    assert_apart(&placed);
}

// rature canvas create.

#[test]
fn create_makes_a_canvas_with_its_cards_placed_apart() {
    let place = Place::new("create");
    let output = place.create(
        "plan.canvas",
        Some(json!([
            {"op": "add_node", "ref": "idea", "type": "text", "text": "# Idea\n\nSomething worth a card of its own, with a few lines of text to make it taller than the others."},
            {"op": "add_node", "ref": "why", "type": "text", "text": "Why", "near": "idea"},
            {"op": "add_node", "ref": "how", "type": "text", "text": "How", "near": "idea"},
            {"op": "add_node", "ref": "doc", "type": "file", "file": "notes.md"},
            {"op": "add_node", "type": "link", "url": "https://example.org", "near": "why"},
            {"op": "add_edge", "ref": "e1", "from": "idea", "to": "why"},
            {"op": "add_edge", "from": "idea", "to": "how", "toSide": "left"}
        ])),
    );
    assert_eq!(output["changed"], json!([]));
    assert_eq!(output["deleted"], json!([]));
    let created: Vec<&str> = output["created"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        created,
        ["idea", "why", "how", "doc", "ops[4]", "e1", "ops[6]"]
    );
    let canvas = place.canvas("plan.canvas");
    assert_eq!(canvas["nodes"].as_array().unwrap().len(), 5);
    assert_eq!(canvas["edges"].as_array().unwrap().len(), 2);
    assert_apart(&canvas);
    let idea = by_id(
        &canvas["nodes"],
        output["created"]["idea"].as_str().unwrap(),
    );
    assert_eq!((idea["x"].clone(), idea["y"].clone()), (json!(0), json!(0)));
    let read = place.read("plan.canvas", &[]);
    assert_eq!(read["revision"], output["revision"]);
    assert!(read.get("problems").is_none());

    // An empty one, with no OPS or an empty array.
    for name in ["empty.canvas", "empty2.canvas"] {
        let ops = (name == "empty2.canvas").then(|| json!([]));
        let output = place.create(name, ops);
        assert_eq!(output["created"], json!({}));
        assert_eq!(
            fs::read_to_string(place.work().join(name)).unwrap(),
            "{\n\t\"nodes\":[],\n\t\"edges\":[]\n}"
        );
    }
}

#[test]
fn create_never_writes_over_a_file_nor_makes_a_folder() {
    let place = Place::new("create-refused");
    place.write("work/a.canvas", THREE);
    let text = place.failed(&["create", "a.canvas"], "", "exists");
    assert!(text.contains("rature canvas edit"), "{text}");
    std::os::unix::fs::symlink("nowhere.canvas", place.work().join("dangling.canvas")).unwrap();
    place.failed(&["create", "dangling.canvas"], "", "exists");
    assert!(!place.work().join("nowhere.canvas").exists());
    assert_eq!(
        fs::read_to_string(place.work().join("a.canvas")).unwrap(),
        THREE
    );

    let text = place.failed(&["create", "new/plan.canvas"], "", "io");
    assert!(text.contains("makes no folder"), "{text}");
    assert!(!place.work().join("new").exists());

    for (args, says) in [
        (&["create", "plan.md"][..], ".canvas file"),
        (&["create", "a.canvas/x.canvas"][..], "not a folder"),
        (
            &["create", "p.canvas", "{}"][..],
            "OPS must be a JSON array",
        ),
        (&["create", "p.canvas", "[{"][..], "OPS is not JSON"),
        (
            &["create", "p.canvas", r#"[{"op":"add_node","type":"text"}]"#][..],
            "ops[0] (add_node): `text` is required",
        ),
        (
            &[
                "create",
                "p.canvas",
                r#"[{"op":"add_edge","from":"x","to":"y","bend":1}]"#,
            ][..],
            "ops[0] (add_edge): `bend` is not a field of add_edge",
        ),
    ] {
        let text = place.failed(args, "", "invalid");
        assert!(text.contains(says), "{args:?}: {text}");
    }
    let text = place.failed(
        &[
            "create",
            "p.canvas",
            r#"[{"op":"add_node","ref":"a","type":"text","text":"A"},{"op":"add_edge","from":"a","to":"b"}]"#,
        ],
        "",
        "not_found",
    );
    assert!(text.starts_with("ops[1] (add_edge): `to`"), "{text}");
    assert!(!place.work().join("p.canvas").exists());
}

// Each change the window makes to a canvas, and the operation that makes it.

#[test]
fn window_a_double_click_makes_a_text_card_add_node() {
    let place = Place::new("window-card");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_node", "ref": "new", "type": "text", "text": "", "x": 900, "y": 40}]),
    );
    let card = by_id(&place.canvas("a.canvas")["nodes"], created(&output, "new")).clone();
    assert_eq!(card["text"], "");
    assert_eq!(
        (card["x"].clone(), card["y"].clone()),
        (json!(900), json!(40))
    );
}

#[test]
fn window_typing_a_cards_text_update_node_text() {
    let place = Place::new("window-type");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "text": "# Alpha\n\nTyped."}]),
    );
    assert_eq!(output["changed"], json!(["a"]));
    assert_eq!(
        by_id(&place.canvas("a.canvas")["nodes"], "a")["text"],
        "# Alpha\n\nTyped."
    );
}

#[test]
fn window_cards_dragged_or_nudged_update_node_x_y() {
    let place = Place::new("window-move");
    place.write("work/a.canvas", THREE);
    // Two cards dragged together, then one nudged by a pixel.
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "update_node", "id": "a", "x": 30, "y": 20},
            {"op": "update_node", "id": "f", "x": 330, "y": 20},
            {"op": "update_node", "id": "a", "x": 31}
        ]),
    );
    assert_eq!(output["changed"], json!(["a", "f"]));
    let canvas = place.canvas("a.canvas");
    assert_eq!(rect(by_id(&canvas["nodes"], "a")), [31, 20, 250, 60]);
    assert_eq!(rect(by_id(&canvas["nodes"], "f")), [330, 20, 400, 400]);
    // A card moved is no group: the group around it stays.
    assert_eq!(rect(by_id(&canvas["nodes"], "g")), [-50, -50, 800, 500]);
}

#[test]
fn window_a_group_moved_carries_the_cards_inside_it_update_node() {
    let place = Place::new("window-group");
    place.write(
        "work/g.canvas",
        r#"{"nodes":[
            {"id":"G","type":"group","label":"Outer","x":0,"y":0,"width":500,"height":400},
            {"id":"in1","type":"text","text":"one","x":20,"y":20,"width":100,"height":50},
            {"id":"in2","type":"group","label":"Inner","x":200,"y":200,"width":200,"height":150},
            {"id":"in3","type":"text","text":"three","x":220,"y":250,"width":50,"height":50},
            {"id":"half","type":"text","text":"half out","x":450,"y":350,"width":100,"height":100},
            {"id":"far","type":"text","text":"far","x":900,"y":0,"width":100,"height":100}
        ],"edges":[]}"#,
    );
    let at = |id: &str| rect(by_id(&place.canvas("g.canvas")["nodes"], id));
    // The group, what lies wholly inside it, nested groups and their cards too; a card only
    // partly inside stays, as in the window.
    let output = place.edit(
        "g.canvas",
        json!([{"op": "update_node", "id": "G", "x": 100, "y": -50}]),
    );
    assert_eq!(output["changed"], json!(["G", "in1", "in2", "in3"]));
    assert_eq!(at("G"), [100, -50, 500, 400]);
    assert_eq!(at("in1"), [120, -30, 100, 50]);
    assert_eq!(at("in2"), [300, 150, 200, 150]);
    assert_eq!(at("in3"), [320, 200, 50, 50]);
    assert_eq!(at("half"), [450, 350, 100, 100]);
    assert_eq!(at("far"), [900, 0, 100, 100]);
    // A nested group carries its own cards only.
    let output = place.edit(
        "g.canvas",
        json!([{"op": "update_node", "id": "in2", "x": 310}]),
    );
    assert_eq!(output["changed"], json!(["in2", "in3"]));
    assert_eq!(at("in3"), [330, 200, 50, 50]);
    assert_eq!(at("in1"), [120, -30, 100, 50]);
    // `alone`: the group without them.
    let output = place.edit(
        "g.canvas",
        json!([{"op": "update_node", "id": "G", "x": 0, "y": 0, "alone": true}]),
    );
    assert_eq!(output["changed"], json!(["G"]));
    assert_eq!(at("G"), [0, 0, 500, 400]);
    assert_eq!(at("in1"), [120, -30, 100, 50]);
    // Resized, a group carries nothing.
    let output = place.edit(
        "g.canvas",
        json!([{"op": "update_node", "id": "G", "width": 600, "height": 500}]),
    );
    assert_eq!(output["changed"], json!(["G"]));
}

#[test]
fn window_a_card_resized_update_node_width_height() {
    let place = Place::new("window-resize");
    place.write("work/a.canvas", THREE);
    // From its bottom-right corner, then from its top-left one, the other corner kept.
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "width": 300, "height": 90}]),
    );
    assert_eq!(
        rect(by_id(&place.canvas("a.canvas")["nodes"], "a")),
        [0, 0, 300, 90]
    );
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "x": -20, "y": -10, "width": 320, "height": 100}]),
    );
    assert_eq!(
        rect(by_id(&place.canvas("a.canvas")["nodes"], "a")),
        [-20, -10, 320, 100]
    );
}

#[test]
fn window_cards_deleted_with_their_edges_delete_node() {
    let place = Place::new("window-delete");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "delete_node", "id": "a"}, {"op": "delete_node", "id": "f"}]),
    );
    assert_eq!(output["deleted"], json!(["a", "af", "ag", "f"]));
    let canvas = place.canvas("a.canvas");
    assert_eq!(ids(&canvas["nodes"]), ["g"]);
    assert_eq!(canvas["edges"], json!([]));
}

#[test]
fn window_an_edge_drawn_from_a_side_to_a_card_add_edge() {
    let place = Place::new("window-edge");
    place.write("work/a.canvas", THREE);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_edge", "ref": "e", "from": "f", "fromSide": "bottom", "to": "a", "toSide": "top"}]),
    );
    let e = created(&output, "e");
    assert_eq!(
        by_id(&place.canvas("a.canvas")["edges"], e),
        &json!({"id": e, "fromNode": "f", "fromSide": "bottom", "toNode": "a", "toSide": "top"})
    );
}

#[test]
fn window_an_edges_label_typed_or_cleared_update_edge_label() {
    let place = Place::new("window-label");
    place.write("work/a.canvas", THREE);
    place.edit(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "label": "goes to"}]),
    );
    assert_eq!(
        by_id(&place.canvas("a.canvas")["edges"], "af")["label"],
        "goes to"
    );
    place.edit(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "label": null}]),
    );
    assert!(
        by_id(&place.canvas("a.canvas")["edges"], "af")
            .get("label")
            .is_none()
    );
}

#[test]
fn window_an_edges_colour_set_or_removed_update_edge_color() {
    let place = Place::new("window-colour");
    place.write("work/a.canvas", THREE);
    place.edit(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "color": "5"}]),
    );
    assert_eq!(
        by_id(&place.canvas("a.canvas")["edges"], "af")["color"],
        "5"
    );
    place.edit(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "color": null}]),
    );
    assert!(
        by_id(&place.canvas("a.canvas")["edges"], "af")
            .get("color")
            .is_none()
    );
}

#[test]
fn window_an_edges_arrows_update_edge_ends() {
    let place = Place::new("window-ends");
    place.write("work/a.canvas", THREE);
    let ends = |place: &Place| {
        let edge = by_id(&place.canvas("a.canvas")["edges"], "af").clone();
        (edge["fromEnd"].clone(), edge["toEnd"].clone())
    };
    // Both, plain, then one again.
    place.edit(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "fromEnd": "arrow", "toEnd": "arrow"}]),
    );
    assert_eq!(ends(&place), (json!("arrow"), json!("arrow")));
    place.edit(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "fromEnd": "none", "toEnd": "none"}]),
    );
    assert_eq!(ends(&place), (json!("none"), json!("none")));
    place.edit(
        "a.canvas",
        json!([{"op": "update_edge", "id": "af", "fromEnd": null, "toEnd": null}]),
    );
    assert_eq!(ends(&place), (Value::Null, Value::Null));
}

#[test]
fn window_an_edge_deleted_delete_edge() {
    let place = Place::new("window-delete-edge");
    place.write("work/a.canvas", THREE);
    let output = place.edit("a.canvas", json!([{"op": "delete_edge", "id": "ag"}]));
    assert_eq!(output["deleted"], json!(["ag"]));
    let canvas = place.canvas("a.canvas");
    assert_eq!(ids(&canvas["edges"]), ["af"]);
    assert_eq!(ids(&canvas["nodes"]), ["a", "f", "g"]);
}

#[test]
fn window_w_on_cards_a_group_or_an_edge_set_style() {
    let place = Place::new("window-style");
    place.write("work/a.canvas", THREE);
    let styles = |place: &Place| {
        let canvas = place.canvas("a.canvas");
        [
            by_id(&canvas["nodes"], "a")["rature-style"].clone(),
            by_id(&canvas["nodes"], "g")["rature-style"].clone(),
            by_id(&canvas["edges"], "af")["rature-style"].clone(),
        ]
    };
    let draw = json!("draw");
    // Drawn by hand, ruled, then the canvas's own again: the field removed.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "set_style", "ids": ["a", "g", "af"], "style": "draw"}]),
    );
    assert_eq!(output["changed"], json!(["a", "g", "af"]));
    assert_eq!(styles(&place), [draw.clone(), draw.clone(), draw]);
    // `read` gives it, as any field.
    let read = place.read("a.canvas", &["--ids", "a,af"]);
    assert_eq!(read["nodes"][0]["rature-style"], "draw");
    assert_eq!(read["edges"][0]["rature-style"], "draw");
    let clean = json!("clean");
    place.edit(
        "a.canvas",
        json!([{"op": "set_style", "ids": ["a", "g", "af"], "style": "clean"}]),
    );
    assert_eq!(styles(&place), [clean.clone(), clean.clone(), clean]);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "set_style", "ids": ["a", "g", "af"], "style": null}]),
    );
    assert_eq!(output["changed"], json!(["a", "g", "af"]));
    assert_eq!(styles(&place), [Value::Null, Value::Null, Value::Null]);
    let canvas = place.canvas("a.canvas");
    assert!(by_id(&canvas["nodes"], "a").get("rature-style").is_none());
    // Removed where it is not: nothing changes.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "set_style", "ids": ["a"], "style": null}]),
    );
    assert_eq!(output["changed"], json!([]));
    // A card added by the call, by its ref.
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "add_node", "ref": "new", "type": "text", "text": "x"},
            {"op": "set_style", "ids": ["new"], "style": "draw"}
        ]),
    );
    let new = created(&output, "new");
    assert_eq!(
        by_id(&place.canvas("a.canvas")["nodes"], new)["rature-style"],
        "draw"
    );
}

#[test]
fn set_style_refuses_an_unknown_id_or_value_and_writes_nothing() {
    let place = Place::new("style-refused");
    place.write("work/a.canvas", THREE);
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "set_style", "ids": ["a", "zzz"], "style": "draw"}]),
        "not_found",
    );
    assert!(text.starts_with("ops[0] (set_style): "), "{text}");
    assert!(text.contains("zzz"), "{text}");
    assert!(text.contains("Nothing was applied"), "{text}");
    for (ops, says) in [
        (
            json!([{"op": "set_style", "ids": ["a"], "style": "wavy"}]),
            "`style` must be one of draw, clean",
        ),
        (
            json!([{"op": "set_style", "ids": ["a"]}]),
            "`style` is required",
        ),
        (
            json!([{"op": "set_style", "ids": [], "style": "draw"}]),
            "`ids` must hold at least one",
        ),
        (
            json!([{"op": "set_style", "ids": "a", "style": "draw"}]),
            "`ids` must be an array",
        ),
        (
            json!([{"op": "set_style", "ids": ["a", 1], "style": "draw"}]),
            "`ids` must be an array",
        ),
        (
            json!([{"op": "set_style", "style": "draw"}]),
            "`ids` is required",
        ),
        (
            json!([{"op": "set_style", "id": "a", "ids": ["a"], "style": "draw"}]),
            "`id` is not a field of set_style",
        ),
    ] {
        let text = place.edit_refused("a.canvas", ops.clone(), "invalid");
        assert!(text.contains(says), "{ops}: {text}");
    }
    // Stale.
    let revision = place.read("a.canvas", &[])["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "x": 1}]),
    );
    let before = fs::read(place.work().join("a.canvas")).unwrap();
    let op = json!([{"op": "set_style", "ids": ["a"], "style": "draw"}]).to_string();
    place.failed(
        &["edit", "a.canvas", &op, "--if-revision", &revision],
        "",
        "stale",
    );
    assert_eq!(fs::read(place.work().join("a.canvas")).unwrap(), before);
}

#[test]
fn a_change_that_is_no_style_keeps_the_style_field_as_it_is() {
    let place = Place::new("style-kept");
    place.write(
        "work/a.canvas",
        r#"{"nodes":[{"id":"a","type":"text","text":"A","rature-style":"draw","x":0,"y":0,"width":250,"height":60},{"id":"b","type":"text","text":"B","rature-style":"wavy","x":300,"y":0,"width":250,"height":60}],"edges":[{"id":"ab","fromNode":"a","toNode":"b","rature-style":2}]}"#,
    );
    place.edit(
        "a.canvas",
        json!([
            {"op": "update_node", "id": "a", "x": 10, "text": "A2"},
            {"op": "update_node", "id": "b", "color": "2"},
            {"op": "update_edge", "id": "ab", "label": "to"},
            {"op": "to_front", "id": "a"}
        ]),
    );
    let canvas = place.canvas("a.canvas");
    assert_eq!(by_id(&canvas["nodes"], "a")["rature-style"], "draw");
    // A value Rature does not know, kept as it is.
    assert_eq!(by_id(&canvas["nodes"], "b")["rature-style"], "wavy");
    assert_eq!(by_id(&canvas["edges"], "ab")["rature-style"], 2);
    // In its place among the fields.
    let text = fs::read_to_string(place.work().join("a.canvas")).unwrap();
    assert!(
        text.contains(r#""text":"B","rature-style":"wavy","x":300"#),
        "{text}"
    );
}

#[test]
fn window_an_image_dropped_add_node_file_sized_as_the_window_sizes_it() {
    let place = Place::new("window-image");
    place.write("work/a.canvas", THREE);
    place.write(
        "work/photos/harbour.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100"/></svg>"#,
    );
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_node", "ref": "img", "type": "file", "file": "photos/harbour.svg", "x": 0, "y": 600}]),
    );
    let card = by_id(&place.canvas("a.canvas")["nodes"], created(&output, "img")).clone();
    assert_eq!(card["file"], "photos/harbour.svg");
    // 400 wide, as high as the image's aspect makes it.
    assert_eq!(rect(&card), [0, 600, 400, 200]);
}

/// An SVG the window draws, 200 by 100.
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100"/></svg>"#;

/// An image card with its caption, its own style and a field nobody knows, beside a text card,
/// as Obsidian writes them.
const CAPTIONED: &str = concat!(
    "{\n",
    "\t\"nodes\":[\n",
    "\t\t{\"id\":\"p\",\"type\":\"file\",\"file\":\"photos/harbour.png\",\"rature-caption\":\"The harbour at dawn\",\"rature-style\":\"draw\",\"x\":0,\"y\":0,\"width\":400,\"height\":300,\"zz\":1},\n",
    "\t\t{\"id\":\"t\",\"type\":\"text\",\"text\":\"Note\",\"x\":420,\"y\":0,\"width\":250,\"height\":60}\n",
    "\t],\n",
    "\t\"edges\":[]\n",
    "}"
);

#[test]
fn read_gives_an_image_cards_caption_as_the_file_has_it() {
    let place = Place::new("caption-read");
    place.write("work/a.canvas", CAPTIONED);
    let output = place.read("a.canvas", &["--ids", "p"]);
    let card = by_id(&output["nodes"], "p");
    assert_eq!(card["rature-caption"], "The harbour at dawn");
    assert_eq!(card["rature-style"], "draw");
    // --summary cuts a text, never a caption.
    let output = place.read("a.canvas", &["--summary"]);
    assert_eq!(
        by_id(&output["nodes"], "p")["rature-caption"],
        "The harbour at dawn"
    );
}

#[test]
fn an_edit_that_does_not_name_the_caption_keeps_it_byte_for_byte() {
    let place = Place::new("caption-kept");
    let path = place.write("work/a.canvas", CAPTIONED);
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "update_node", "id": "p", "x": 20},
            {"op": "update_node", "id": "t", "text": "Note, read"}
        ]),
    );
    assert_eq!(output["changed"], json!(["p", "t"]));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        CAPTIONED.replacen("\"x\":0,", "\"x\":20,", 1).replacen(
            "\"text\":\"Note\"",
            "\"text\":\"Note, read\"",
            1
        )
    );
}

#[test]
fn window_an_image_cards_caption_typed_or_cleared_update_node_rature_caption() {
    let place = Place::new("window-caption");
    place.write(
        "work/a.canvas",
        &THREE.replacen("notes.md", "photos/harbour.png", 1),
    );
    place.png("work/photos/harbour.png");
    let caption = |place: &Place| {
        by_id(&place.canvas("a.canvas")["nodes"], "f")
            .get("rature-caption")
            .cloned()
    };
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": "Field notes"}]),
    );
    assert_eq!(output["changed"], json!(["f"]));
    assert_eq!(caption(&place), Some(json!("Field notes")));
    // Cleared, as the window clears it: the field goes.
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": ""}]),
    );
    assert_eq!(caption(&place), None);
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": "Again"}]),
    );
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": null}]),
    );
    assert_eq!(caption(&place), None);
}

#[test]
fn add_node_gives_an_image_card_its_caption_and_refuses_one_elsewhere() {
    let place = Place::new("caption-add");
    place.write("work/a.canvas", THREE);
    place.png("work/photos/harbour.png");
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_node", "ref": "img", "type": "file", "file": "photos/harbour.png", "rature-caption": "The harbour", "x": 0, "y": 600}]),
    );
    let card = by_id(&place.canvas("a.canvas")["nodes"], created(&output, "img")).clone();
    assert_eq!(card["rature-caption"], "The harbour");
    // A file card that shows no image takes none: by its file's name, or its file not there.
    for file in [
        "notes.md",
        "photos/plan.pdf",
        "photos/png",
        "photos/gone.png",
    ] {
        let text = place.edit_refused(
            "a.canvas",
            json!([{"op": "add_node", "type": "file", "file": file, "rature-caption": "No"}]),
            "invalid",
        );
        assert!(
            text.contains("`rature-caption` is the caption of a card showing an image"),
            "{text}"
        );
        assert!(text.contains(&format!("{file:?}")), "{text}");
    }
    // A blank one is none: the card is added without it.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_node", "ref": "md", "type": "file", "file": "notes.md", "rature-caption": " "}]),
    );
    let card = by_id(&place.canvas("a.canvas")["nodes"], created(&output, "md")).clone();
    assert!(card.get("rature-caption").is_none(), "{card}");
    // A file card's field only.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "add_node", "type": "text", "text": "T", "rature-caption": "No"}]),
        "invalid",
    );
    assert!(
        text.contains("`rature-caption` is a field of a file card"),
        "{text}"
    );
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "a", "rature-caption": "No"}]),
        "invalid",
    );
    assert!(
        text.contains("`rature-caption` is a field of a file card"),
        "{text}"
    );
    // A string, never an object or a list: Obsidian up to 1.6.5 could not read a canvas
    // holding one.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": {"text": "No"}}]),
        "invalid",
    );
    assert!(text.contains("`rature-caption` must be a string"), "{text}");
}

#[test]
fn update_node_gives_a_caption_to_an_image_card_only_and_removes_it_from_any() {
    let place = Place::new("caption-update");
    place.write("work/a.canvas", THREE);
    // A png under a jpeg's name: the window draws it, by its content.
    place.png("work/photos/harbour.JPG");
    // `f` shows notes.md.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": "Notes"}]),
        "invalid",
    );
    assert!(
        text.contains("`rature-caption` is the caption of a card showing an image"),
        "{text}"
    );
    assert!(text.contains("f shows \"notes.md\""), "{text}");
    // The file the same operation sets decides, rather than the card's own.
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "file": "photos/plan.pdf", "rature-caption": "Plan"}]),
        "invalid",
    );
    assert!(text.contains("f shows \"photos/plan.pdf\""), "{text}");
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "file": "photos/harbour.JPG", "rature-caption": "The harbour"}]),
    );
    assert_eq!(output["changed"], json!(["f"]));
    let card = by_id(&place.canvas("a.canvas")["nodes"], "f").clone();
    assert_eq!(card["file"], "photos/harbour.JPG");
    assert_eq!(card["rature-caption"], "The harbour");
    // An image card now, by its own file.
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": "The quay"}]),
    );
    assert_eq!(
        by_id(&place.canvas("a.canvas")["nodes"], "f")["rature-caption"],
        "The quay"
    );
    // A caption a card that shows no image holds, written by another program, goes with
    // `null` or a blank one.
    for removed in [Value::Null, json!("")] {
        place.write(
            "work/a.canvas",
            &THREE.replacen(
                r#""file":"notes.md""#,
                r#""file":"notes.md","rature-caption":"Old""#,
                1,
            ),
        );
        place.edit(
            "a.canvas",
            json!([{"op": "update_node", "id": "f", "rature-caption": removed}]),
        );
        let card = by_id(&place.canvas("a.canvas")["nodes"], "f").clone();
        assert!(card.get("rature-caption").is_none(), "{card}");
    }
}

#[test]
fn update_node_giving_a_card_a_file_that_is_no_image_removes_its_caption() {
    let place = Place::new("caption-refiled");
    place.png("work/photos/harbour.png");
    place.write("work/photos/quay.svg", SVG);
    place.write("work/photos/fake.png", "not a picture");
    let caption = |place: &Place| {
        by_id(&place.canvas("a.canvas")["nodes"], "p")
            .get("rature-caption")
            .cloned()
    };
    // To another image: the caption stays.
    place.write("work/a.canvas", CAPTIONED);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "p", "file": "photos/quay.svg"}]),
    );
    assert_eq!(output["changed"], json!(["p"]));
    assert_eq!(caption(&place), Some(json!("The harbour at dawn")));
    // To a file the window shows no image of: a note, an image's name on what is none, or
    // nothing there. The caption goes, the rest of the card stays.
    for file in ["notes.md", "photos/fake.png", "photos/gone.png"] {
        let path = place.write("work/a.canvas", CAPTIONED);
        let output = place.edit(
            "a.canvas",
            json!([{"op": "update_node", "id": "p", "file": file}]),
        );
        assert_eq!(output["changed"], json!(["p"]), "{file}");
        assert_eq!(caption(&place), None, "{file}");
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            CAPTIONED.replacen(
                r#""file":"photos/harbour.png","rature-caption":"The harbour at dawn","#,
                &format!(r#""file":"{file}","#),
                1
            ),
            "{file}"
        );
    }
    // Removed by the same operation, or given anew: as it says.
    place.write("work/a.canvas", CAPTIONED);
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "p", "file": "notes.md", "rature-caption": null}]),
    );
    assert_eq!(caption(&place), None);
    place.write("work/a.canvas", CAPTIONED);
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "p", "file": "notes.md", "rature-caption": "Kept?"}]),
        "invalid",
    );
    assert!(text.contains("p shows \"notes.md\""), "{text}");
    assert_eq!(caption(&place), Some(json!("The harbour at dawn")));
    // A value that is no caption is kept as the file has it, whatever the card shows.
    place.write(
        "work/a.canvas",
        &CAPTIONED.replacen(r#""The harbour at dawn""#, "7", 1),
    );
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "p", "file": "notes.md"}]),
    );
    assert_eq!(caption(&place), Some(json!(7)));
}

#[test]
fn read_shows_a_caption_left_on_a_card_that_shows_no_image() {
    let place = Place::new("caption-left");
    // Written by hand, or by another program: the window draws none of it.
    place.write(
        "work/a.canvas",
        &CAPTIONED.replacen("photos/harbour.png", "notes.md", 1),
    );
    for args in [&[][..], &["--summary"][..], &["--ids", "p"][..]] {
        let output = place.read("a.canvas", args);
        let card = by_id(&output["nodes"], "p");
        assert_eq!(card["file"], "notes.md", "{args:?}");
        assert_eq!(card["rature-caption"], "The harbour at dawn", "{args:?}");
    }
    // And removed from it as from any file card.
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "p", "rature-caption": ""}]),
    );
    let output = place.read("a.canvas", &[]);
    assert!(by_id(&output["nodes"], "p").get("rature-caption").is_none());
}

#[test]
fn a_caption_goes_to_a_file_the_window_draws_by_its_content_not_its_name() {
    let place = Place::new("caption-content");
    place.write("work/a.canvas", THREE);
    // Drawn by the window: an SVG under a png's name, a png under an svg's.
    place.write("work/photos/drawing.png", SVG);
    place.png("work/photos/mark.svg");
    for (name, file) in [
        ("drawing", "photos/drawing.png"),
        ("mark", "photos/mark.svg"),
    ] {
        let output = place.edit(
            "a.canvas",
            json!([{"op": "add_node", "ref": name, "type": "file", "file": file, "rature-caption": name}]),
        );
        let card = by_id(&place.canvas("a.canvas")["nodes"], created(&output, name)).clone();
        assert_eq!(card["rature-caption"], name, "{file}");
    }
    // Not drawn: text under an image's name, an SVG naming a file outside itself, a pipe, a
    // folder, nothing there. Each refused with why, at once.
    place.write("work/photos/text.png", "not a picture");
    place.write(
        "work/photos/zero.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="/dev/zero" width="10" height="10"/></svg>"#,
    );
    let made = Command::new("mkfifo")
        .arg(place.work().join("photos/pipe.png"))
        .status()
        .unwrap();
    assert!(made.success());
    fs::create_dir_all(place.work().join("photos/folder.png")).unwrap();
    for (file, why) in [
        ("photos/text.png", ""),
        ("photos/zero.svg", "names an image outside itself"),
        ("photos/pipe.png", "named pipe"),
        ("photos/folder.png", "folder"),
        ("photos/gone.png", "No such file"),
    ] {
        for op in [
            json!({"op": "add_node", "type": "file", "file": file, "rature-caption": "No"}),
            json!({"op": "update_node", "id": "f", "file": file, "rature-caption": "No"}),
        ] {
            let text = place.edit_refused("a.canvas", json!([op]), "invalid");
            assert!(
                text.contains("`rature-caption` is the caption of a card showing an image"),
                "{text}"
            );
            assert!(text.contains(&format!("{file:?}")), "{text}");
            assert!(text.contains(why), "{file}: {text}");
        }
    }
    // A path the canvas names is said without its control characters.
    fs::create_dir_all(place.work().join("photos/\u{1b}[2Jfolder.png")).unwrap();
    let text = place.edit_refused(
        "a.canvas",
        json!([{"op": "add_node", "type": "file", "file": "photos/\u{1b}[2Jfolder.png", "rature-caption": "No"}]),
        "invalid",
    );
    assert!(text.contains("[2Jfolder.png is a folder"), "{text}");
    assert!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "{text:?}"
    );
    // A card's own file, read under the lock: the same answer.
    place.write(
        "work/a.canvas",
        &THREE.replacen("notes.md", "photos/text.png", 1),
    );
    place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": "No"}]),
        "invalid",
    );
    place.write(
        "work/a.canvas",
        &THREE.replacen("notes.md", "photos/drawing.png", 1),
    );
    place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f", "rature-caption": "Yes"}]),
    );
    assert_eq!(
        by_id(&place.canvas("a.canvas")["nodes"], "f")["rature-caption"],
        "Yes"
    );
}

/// A gif of `count` frames, 1 by 1, each a tenth of a second.
fn gif(count: usize) -> Vec<u8> {
    use image::{Delay, Frame, Rgba, RgbaImage};
    let mut encoded = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut encoded);
        let frames = (0..count).map(|_| {
            let pixels = RgbaImage::from_pixel(1, 1, Rgba([255, 0, 0, 255]));
            Frame::from_parts(pixels, 0, 0, Delay::from_numer_denom_ms(100, 1))
        });
        encoder.encode_frames(frames).unwrap();
    }
    encoded
}

#[test]
fn a_caption_is_refused_on_an_animation_the_window_refuses() {
    let place = Place::new("caption-animation");
    place.write("work/a.canvas", THREE);
    // More frames than the window plays: it draws none of them.
    fs::create_dir_all(place.work().join("photos")).unwrap();
    fs::write(place.work().join("photos/long.gif"), gif(1001)).unwrap();
    fs::write(place.work().join("photos/pump.gif"), gif(3)).unwrap();
    for op in [
        json!({"op": "add_node", "type": "file", "file": "photos/long.gif", "rature-caption": "No"}),
        json!({"op": "update_node", "id": "f", "file": "photos/long.gif", "rature-caption": "No"}),
    ] {
        let text = place.edit_refused("a.canvas", json!([op]), "invalid");
        assert!(
            text.contains("`rature-caption` is the caption of a card showing an image"),
            "{text}"
        );
        assert!(text.contains("\"photos/long.gif\""), "{text}");
        assert!(text.contains("more than 1000 frames"), "{text}");
    }
    // Within the window's bounds, it is an image card's.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_node", "ref": "pump", "type": "file", "file": "photos/pump.gif", "rature-caption": "The pump"}]),
    );
    let card = by_id(&place.canvas("a.canvas")["nodes"], created(&output, "pump")).clone();
    assert_eq!(card["rature-caption"], "The pump");
}

#[test]
fn window_a_drag_with_the_pen_add_stroke() {
    let place = Place::new("window-pen");
    place.write("work/a.canvas", THREE);
    // The points the pointer went through, on the canvas, in the preset chosen in the pen's tools.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "add_stroke", "ref": "s", "points": [[0.5, 50], [5, 51.3], [10, 52]], "color": "1"}]),
    );
    let s = created(&output, "s");
    assert_eq!(
        by_id(&place.canvas("a.canvas")["rature"]["strokes"], s),
        &json!({"id": s, "x": 1, "y": 50, "size": 4, "color": "1", "points": [[-0.5, 0], [4, 1.3], [9, 2]]})
    );
}

#[test]
fn window_strokes_dragged_or_nudged_with_cards_move_stroke() {
    let place = Place::new("window-move-stroke");
    place.write("work/a.canvas", INKED);
    // A card and a stroke dragged together, then the stroke nudged by a pixel.
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "update_node", "id": "a", "x": 30, "y": 20},
            {"op": "move_stroke", "id": "s1", "x": 40, "y": 40},
            {"op": "move_stroke", "id": "s1", "x": 41}
        ]),
    );
    assert_eq!(output["changed"], json!(["a", "s1"]));
    let canvas = place.canvas("a.canvas");
    assert_eq!(rect(by_id(&canvas["nodes"], "a")), [30, 20, 250, 60]);
    let s1 = by_id(&canvas["rature"]["strokes"], "s1");
    assert_eq!((s1["x"].clone(), s1["y"].clone()), (json!(41), json!(40)));
    assert_eq!(s1["points"], json!([[0, 0], [5.5, 1], [10, 0]]));
}

#[test]
fn window_strokes_deleted_with_the_cards_selected_delete_stroke() {
    let place = Place::new("window-delete-stroke");
    place.write("work/a.canvas", INKED);
    let output = place.edit(
        "a.canvas",
        json!([{"op": "delete_node", "id": "a"}, {"op": "delete_stroke", "id": "s2"}]),
    );
    assert_eq!(output["deleted"], json!(["a", "s2"]));
    let canvas = place.canvas("a.canvas");
    assert_eq!(canvas["nodes"], json!([]));
    assert_eq!(ids(&canvas["rature"]["strokes"]), ["s1"]);
}

#[test]
fn in_a_vault_a_file_cards_path_starts_from_its_root() {
    let place = Place::new("vault-image");
    // `work` is an Obsidian vault, the canvas in a folder of it.
    place.write("work/.obsidian/app.json", "{}");
    place.write("work/boards/a.canvas", THREE);
    place.write(
        "work/photos/harbour.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100"/></svg>"#,
    );
    let output = place.edit(
        "boards/a.canvas",
        json!([{"op": "add_node", "ref": "img", "type": "file", "file": "photos/harbour.svg", "x": 0, "y": 600}]),
    );
    let card = by_id(
        &place.canvas("boards/a.canvas")["nodes"],
        created(&output, "img"),
    )
    .clone();
    assert_eq!(card["file"], "photos/harbour.svg");
    // Found from the vault's root, not the canvas's folder: sized as an image.
    assert_eq!(rect(&card), [0, 600, 400, 200]);
}

#[test]
fn a_canvas_reached_through_a_link_from_a_vault_is_in_that_vault() {
    let place = Place::new("vault-link");
    // `work` is a vault; `work/ext` leads to a folder outside it, which holds the canvas.
    place.write("work/.obsidian/app.json", "{}");
    place.write("elsewhere/boards/a.canvas", THREE);
    std::os::unix::fs::symlink(place.elsewhere().join("boards"), place.work().join("ext")).unwrap();
    place.write(
        "work/photos/harbour.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100"/></svg>"#,
    );
    let output = place.edit(
        "ext/a.canvas",
        json!([{"op": "add_node", "ref": "img", "type": "file", "file": "photos/harbour.svg", "x": 0, "y": 600}]),
    );
    let card = by_id(
        &place.canvas("ext/a.canvas")["nodes"],
        created(&output, "img"),
    )
    .clone();
    // From the vault the path names, as the window opened there finds it: sized as an image.
    assert_eq!(rect(&card), [0, 600, 400, 200]);
}

/// A file card and a group's background through a link to a file outside `work`, and the same
/// through a link to one inside it.
const LINKED: &str = r#"{"nodes":[{"id":"g1","type":"group","background":"leak.svg","x":0,"y":0,"width":100,"height":100},{"id":"g2","type":"group","background":"near.svg","x":200,"y":0,"width":100,"height":100},{"id":"f1","type":"file","file":"leak.svg","x":0,"y":200,"width":100,"height":100},{"id":"f2","type":"file","file":"near.svg","x":200,"y":200,"width":100,"height":100}],"edges":[]}"#;

/// `LINKED` in `work`, a vault or not.
fn linked(name: &str, vault: bool) -> Place {
    let place = Place::new(name);
    if vault {
        place.write("work/.obsidian/app.json", "{}");
    }
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100"/></svg>"#;
    for (file, link) in [
        ("elsewhere/a.svg", "leak.svg"),
        ("work/photos/a.svg", "near.svg"),
    ] {
        let file = place.write(file, svg);
        std::os::unix::fs::symlink(file, place.work().join(link)).unwrap();
    }
    place.write("work/a.canvas", LINKED);
    place
}

/// The `problems` of what a command printed.
fn problems(output: &Value) -> Vec<&str> {
    let list = output.get("problems").and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

#[test]
fn read_names_the_cards_whose_file_is_outside_the_vault() {
    let place = linked("outside-read", true);
    let output = place.read("a.canvas", &[]);
    assert_eq!(ids(&output["nodes"]), ["g1", "g2", "f1", "f2"]);
    let said = problems(&output);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].contains("group g1 "), "{said:?}");
    assert!(said[1].contains("file card f1 "), "{said:?}");
    for said in said {
        assert!(said.contains("it is outside the vault"), "{said}");
    }
    // Of the cards asked for only.
    let output = place.read("a.canvas", &["--ids", "f2,g2"]);
    assert!(output.get("problems").is_none(), "{output}");
    // Without a vault, no folder shown says what holds the canvas.
    let output = linked("outside-none", false).read("a.canvas", &[]);
    assert!(output.get("problems").is_none(), "{output}");
}

/// Groups whose background is an image, not there, a folder, an empty file, not named as an
/// image, and none.
const BACKED: &str = r#"{"nodes":[{"id":"here","type":"group","background":"sky.png","x":0,"y":0,"width":100,"height":100},{"id":"gone","type":"group","background":"img/gone.png","x":200,"y":0,"width":100,"height":100},{"id":"dir","type":"group","background":"photos.png","x":400,"y":0,"width":100,"height":100},{"id":"empty","type":"group","background":"empty.png","x":600,"y":0,"width":100,"height":100},{"id":"note","type":"group","background":"notes.md","x":800,"y":0,"width":100,"height":100},{"id":"plain","type":"group","x":1000,"y":0,"width":100,"height":100}],"edges":[]}"#;

#[test]
fn read_names_the_groups_whose_background_is_missing_or_cannot_be_drawn() {
    for vault in [true, false] {
        let place = Place::new("background-read");
        if vault {
            place.write("work/.obsidian/app.json", "{}");
        }
        place.write("work/a.canvas", BACKED);
        place.write("work/empty.png", "");
        place.write("work/notes.md", "# Notes\n");
        place.png("work/sky.png");
        fs::create_dir(place.work().join("photos.png")).unwrap();
        let output = place.read("a.canvas", &[]);
        let said = problems(&output);
        assert_eq!(said.len(), 3, "{said:?}");
        for (said, (id, file, why)) in said.iter().zip([
            ("gone", "img/gone.png", "it is not there."),
            ("dir", "photos.png", "it is a folder, not a file."),
            ("empty", "empty.png", "it cannot be drawn: it is empty."),
        ]) {
            assert!(said.contains(&format!("group {id} ")), "{said}");
            assert!(said.contains(&format!("{file:?}")), "{said}");
            assert!(said.ends_with(why), "{said}");
        }
        // Of the groups asked for only.
        let output = place.read("a.canvas", &["--ids", "here,note,plain"]);
        assert!(output.get("problems").is_none(), "{output}");
        // That alone does not keep the canvas from being changed.
        place.edit(
            "a.canvas",
            json!([{"op": "update_node", "id": "gone", "x": 210}]),
        );
    }
}

#[test]
fn edit_names_the_cards_it_changes_whose_file_is_outside_the_vault_and_never_reads_it() {
    let place = linked("outside-edit", true);
    // Named like a canvas that has flaws, it is changed all the same.
    let output = place.edit(
        "a.canvas",
        json!([
            {"op": "add_node", "ref": "out", "type": "file", "file": "leak.svg", "x": 0, "y": 600},
            {"op": "add_node", "ref": "in", "type": "file", "file": "near.svg", "x": 600, "y": 600},
            {"op": "update_node", "id": "g1", "y": 10}
        ]),
    );
    let (out, within) = (created(&output, "out"), created(&output, "in"));
    let said = problems(&output);
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].contains("group g1 "), "{said:?}");
    assert!(said[1].contains(&format!("file card {out} ")), "{said:?}");
    let nodes = place.canvas("a.canvas")["nodes"].clone();
    // Its size is not read from the file: a file card's own.
    assert_eq!(rect(by_id(&nodes, out)), [0, 600, 400, 400]);
    assert_eq!(rect(by_id(&nodes, within)), [600, 600, 400, 200]);
    // Nor does it take the caption of an image, which the window would not draw.
    let refused = place.edit_refused(
        "a.canvas",
        json!([{"op": "update_node", "id": "f1", "rature-caption": "Out"}]),
        "invalid",
    );
    assert!(refused.contains("it is outside the vault"), "{refused}");
    // A change that names none of them says nothing of them.
    let output = place.edit(
        "a.canvas",
        json!([{"op": "update_node", "id": "f2", "x": 300}]),
    );
    assert!(output.get("problems").is_none(), "{output}");
}
