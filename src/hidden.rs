//! What the setting `hidden` keeps out of a folder's tree and of the file finder, free of GPUI: a
//! list of names, or of patterns as `.gitignore` writes them (`*.log`), each compared with the name
//! of a file or a folder, whatever the folder it is in. An entry that is no pattern hides nothing
//! and is said; the others are still in use.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// What is hidden unless the setting says otherwise.
pub const DEFAULT: [&str; 7] = [
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "__pycache__",
    ".DS_Store",
    "Thumbs.db",
];

/// The entries of the setting, ready to be compared with names.
#[derive(Clone)]
pub struct Hidden(Arc<[Gitignore]>);

impl Hidden {
    pub fn new(entries: &[String]) -> Self {
        Self(entries.iter().filter_map(|e| read(e).ok()).collect())
    }

    /// Whether a file or a folder named `name` is hidden.
    pub fn hides(&self, name: &OsStr) -> bool {
        let name = Path::new(name);
        self.0
            .iter()
            .any(|entry| entry.matched(name, false).is_ignore())
    }
}

/// Why `entry` cannot be one, if it cannot.
pub fn check(entry: &str) -> Result<(), String> {
    read(entry).map(|_| ())
}

/// Why some of `entries` hide nothing, if any does.
pub fn problem(entries: &[String]) -> Option<String> {
    let refused: Vec<String> = entries.iter().filter_map(|e| check(e).err()).collect();
    (!refused.is_empty()).then(|| format!("config.toml, `hidden`: {}", refused.join(" ")))
}

fn read(entry: &str) -> Result<Gitignore, String> {
    let entry = entry.trim();
    if entry.is_empty() {
        return Err("An empty entry hides nothing.".into());
    }
    if entry.contains('/') {
        return Err(format!(
            "“{entry}” is a path: an entry is a name or a pattern, without “/”."
        ));
    }
    // Neither a comment nor an exception, as they would be in a `.gitignore`: a name.
    let line = match entry.starts_with(['#', '!']) {
        true => format!("\\{entry}"),
        false => entry.to_string(),
    };
    let mut builder = GitignoreBuilder::new("");
    builder
        .allow_unclosed_class(false)
        .add_line(None, &line)
        .and_then(|builder| builder.build())
        .map_err(|error| {
            let why = match error {
                ignore::Error::Glob { err, .. } => err,
                error => error.to_string(),
            };
            format!("“{entry}” is not a pattern: {why}.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(entries: &[&str]) -> Hidden {
        let entries: Vec<String> = entries.iter().map(|e| e.to_string()).collect();
        Hidden::new(&entries)
    }

    #[test]
    fn a_name_or_a_pattern_hides_the_names_it_matches_whole() {
        let list = hidden(&[".git", "*.log", "#notes", "!urgent", " spaced "]);
        for name in [".git", "a.log", ".log", "#notes", "!urgent", "spaced"] {
            assert!(list.hides(OsStr::new(name)), "{name}");
        }
        for name in [
            ".gitignore",
            ".github",
            "git",
            "a.log.md",
            "notes",
            "urgent",
        ] {
            assert!(!list.hides(OsStr::new(name)), "{name}");
        }
    }

    #[test]
    fn an_empty_list_hides_nothing_and_every_default_is_an_entry() {
        assert!(!hidden(&[]).hides(OsStr::new(".git")));
        let list = hidden(&DEFAULT);
        for name in DEFAULT {
            assert!(check(name).is_ok(), "{name}");
            assert!(list.hides(OsStr::new(name)), "{name}");
        }
    }

    #[test]
    fn an_invalid_entry_is_said_and_the_others_hide_still() {
        for entry in ["[a", "", "  ", "docs/a.md", "target/"] {
            assert!(check(entry).is_err(), "{entry:?}");
        }
        let entries = ["[a".to_string(), "*.log".to_string()];
        let why = problem(&entries).expect("said");
        assert!(why.contains("[a") && !why.contains("*.log"), "{why}");
        assert_eq!(problem(&entries[1..]), None);
        let list = Hidden::new(&entries);
        assert!(list.hides(OsStr::new("x.log")));
        assert!(!list.hides(OsStr::new("a")) && !list.hides(OsStr::new("[a")));
    }
}
