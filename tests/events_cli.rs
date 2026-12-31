//! `rature events`, run as a command, with empty HOME and XDG folders of its own, no display and no
//! session bus: what it prints, that it leaves nothing behind, and the command lines it refuses.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_rature");
const FOLDERS: [&str; 7] = [
    "work", "home", "config", "data", "state", "cache", "runtime",
];

/// The folders of one test, removed after it.
struct Place(PathBuf);

struct Ran {
    out: String,
    err: String,
    code: Option<i32>,
}

impl Place {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("events-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in FOLDERS {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        Self(root)
    }

    fn run(&self, args: &[&str]) -> Ran {
        let ran = Command::new(BIN)
            .args(args)
            .current_dir(self.0.join("work"))
            .env_clear()
            .env("HOME", self.0.join("home"))
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env("XDG_CACHE_HOME", self.0.join("cache"))
            .env("XDG_RUNTIME_DIR", self.0.join("runtime"))
            .stdin(Stdio::null())
            .output()
            .expect("the binary starts");
        Ran {
            out: String::from_utf8(ran.stdout).unwrap(),
            err: String::from_utf8(ran.stderr).unwrap(),
            code: ran.status.code(),
        }
    }

    fn assert_empty(&self) {
        for folder in FOLDERS {
            let left = fs::read_dir(self.0.join(folder)).unwrap();
            let left: Vec<PathBuf> = left.map(|entry| entry.unwrap().path()).collect();
            assert!(left.is_empty(), "{left:?}");
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn keys(value: &Value) -> Vec<&str> {
    let object = value.as_object().expect("an object");
    object.keys().map(String::as_str).collect()
}

#[test]
fn json_prints_the_list_and_leaves_nothing_behind() {
    let place = Place::new("json");
    let ran = place.run(&["events", "--json"]);
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    place.assert_empty();
    let list: Value = serde_json::from_str(&ran.out).expect("JSON alone");
    assert_eq!(ran.out, format!("{list:#}\n"));
    assert_eq!(keys(&list), ["source", "title", "events", "more"]);
    assert_eq!(list["source"], "app.rature");
    assert_eq!(list["title"], "Rature");
    let events = list["events"].as_array().unwrap();
    let names: Vec<&str> = events.iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "CommentsSent",
            "CommentResolved",
            "CommentReopened",
            "CommentAdded",
            "CommentAnswered",
            "CommentResolvedBy",
            "CommentReopenedBy",
        ]
    );
    for event in events {
        assert_eq!(keys(event), ["name", "when", "data", "example"]);
        assert!(event["when"].is_string());
        assert_eq!(keys(&event["data"]), keys(&event["example"]));
        let data = event["data"].as_object().unwrap();
        assert!(data.values().all(Value::is_string), "{data:?}");
    }
    assert!(events[0]["example"]["count"].is_u64());
    assert!(events[0]["example"]["cut"].is_boolean());

    // The command as its own help writes it.
    let help = place.run(&["comment", "--help"]).out;
    let first = help.lines().next().unwrap();
    assert_eq!(
        first.strip_prefix("usage: "),
        Some(list["more"].as_str().unwrap())
    );
}

#[test]
fn the_help_explains_it_and_anything_else_is_refused() {
    let place = Place::new("wrong");
    let help = place.run(&["events", "--help"]);
    assert_eq!((help.code, help.err.as_str()), (Some(0), ""));
    assert!(help.out.starts_with("usage: rature events --json\n"));
    for wrong in [
        &["events"][..],
        &["events", "--yaml"],
        &["events", "list"],
        &["events", "--json", "CommentsSent"],
        &["events", "--json", "--json"],
    ] {
        let ran = place.run(wrong);
        assert_eq!((ran.code, ran.out.as_str()), (Some(2), ""), "{wrong:?}");
        assert!(ran.err.starts_with("rature events: "), "{}", ran.err);
        assert!(ran.err.ends_with("[usage]\n"), "{}", ran.err);
    }
    place.assert_empty();
}

/// Not there, so that no window opens: it is looked for as a file. `main.rs` tests that one which is
/// there is opened.
#[test]
fn a_file_named_events_is_reached_by_its_path() {
    let place = Place::new("file");
    let ran = place.run(&["./events"]);
    assert_eq!((ran.code, ran.out.as_str()), (Some(1), ""));
    assert!(ran.err.starts_with("rature: ./events: "), "{}", ran.err);
}
