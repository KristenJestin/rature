//! `rature --help-writing`, run as a command: it prints the writing guide, `docs/writing.md`,
//! as the file holds it, and opens no window. It runs with HOME and XDG folders of its own.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_rature");
const GUIDE: &str = include_str!("../docs/writing.md");

#[test]
fn help_writing_prints_the_guide() {
    let root =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("help-writing-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for dir in [
        "home",
        "xdg/config",
        "xdg/data",
        "xdg/state",
        "xdg/cache",
        "xdg/runtime",
    ] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    let xdg = root.join("xdg");
    // No display, no session's runtime folder: were it taken for a file to open, it would fail
    // to find it rather than reach a window.
    let ran = Command::new(BIN)
        .arg("--help-writing")
        .current_dir(&root)
        .env_clear()
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", xdg.join("config"))
        .env("XDG_DATA_HOME", xdg.join("data"))
        .env("XDG_STATE_HOME", xdg.join("state"))
        .env("XDG_CACHE_HOME", xdg.join("cache"))
        .env("XDG_RUNTIME_DIR", xdg.join("runtime"))
        .stdin(Stdio::null())
        .output()
        .expect("the binary starts");
    let out = String::from_utf8(ran.stdout).unwrap();
    assert!(
        ran.status.success(),
        "{:?}: {}",
        ran.status,
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(out, GUIDE);
    assert!(ran.stderr.is_empty());
    fs::remove_dir_all(root).unwrap();
}
