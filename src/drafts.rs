//! Blank notes tied to no file of the user's yet. Each is a Markdown file of Rature's own, in
//! `$XDG_STATE_HOME/rature/drafts` (the folder 0700, its files 0600), never in the user's
//! folders. The reader shows and edits one as it does any file: it is written as it is typed,
//! with the editor's own pause, so it outlives a crash. Saved through the desktop's dialog, it
//! becomes that file and its draft goes; left empty, it is dropped.
//!
//! One Rature runs per user (`instance`), its windows sharing this folder: a second one hands
//! over to it. The draft written last opens again only in the first window of a launch; picked
//! on the start page while another window shows it, that window comes forward instead. Should two
//! windows or two processes write one all the same, a new draft never takes a name already there
//! (it is made with `create_new`), and every write of one is `fsio`'s, which never writes over
//! what the other wrote since it read.

use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::fsio::{self, Update};
use crate::{comments, format, state};

/// What a draft is called, and what the save dialog proposes; numbered from the second on.
const UNTITLED: &str = "Untitled";
/// A draft longer than this holds more than blank space: it is not read to know it.
const SMALL: u64 = 4096;
/// How many names are tried for a new draft before giving up.
const MOST: usize = 10_000;

/// Where the drafts are kept.
pub fn folder() -> PathBuf {
    state::folder().join("drafts")
}

/// Whether `path` is a draft: a file of the drafts' folder.
pub fn is_draft(path: &Path) -> bool {
    is_draft_in(&folder(), path)
}

fn is_draft_in(folder: &Path, path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    // A path given on the command line is canonical; the folder may be named through a link.
    parent == folder
        || matches!(
            (fs::canonicalize(parent), fs::canonicalize(folder)),
            (Ok(parent), Ok(folder)) if parent == folder
        )
}

/// What a draft is shown as: its name without `.md`, `Untitled 2`.
pub fn title(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| UNTITLED.into())
}

/// A new, empty draft, under the first name free: `Untitled.md`, `Untitled 2.md`...
pub fn create() -> io::Result<PathBuf> {
    create_in(&folder())
}

fn create_in(folder: &Path) -> io::Result<PathBuf> {
    state::private_folder(folder)?;
    let comments = comments::Store::open();
    for n in 1..=MOST {
        let path = folder.join(name(n));
        // The comments of a draft thrown away stay: they are not this one's.
        if comments.has(&path) {
            continue;
        }
        let made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path);
        match made {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "every draft's name is taken",
    ))
}

/// The `n`th draft's file name, from 1.
fn name(n: usize) -> String {
    if n == 1 {
        format!("{UNTITLED}.md")
    } else {
        format!("{UNTITLED} {n}.md")
    }
}

/// The drafts kept that hold something, the latest written first, and when each was.
pub fn list() -> Vec<(PathBuf, SystemTime)> {
    list_in(&folder())
}

fn list_in(folder: &Path) -> Vec<(PathBuf, SystemTime)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut drafts: Vec<(PathBuf, SystemTime)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            // A write's temporary file starts with a dot (`fsio`).
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if hidden || path.extension().is_none_or(|ext| ext != "md") {
                return None;
            }
            let meta = entry.metadata().ok().filter(|meta| meta.is_file())?;
            if is_empty(&path) != Some(false) {
                return None;
            }
            Some((path, meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
        })
        .collect();
    drafts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    drafts
}

/// The draft written last, which the window opens on when nothing is asked. It reads the drafts'
/// folder: never on the main thread.
pub fn latest() -> Option<PathBuf> {
    latest_in(&folder())
}

fn latest_in(folder: &Path) -> Option<PathBuf> {
    list_in(folder).into_iter().next().map(|(path, _)| path)
}

/// The drafts left empty are dropped: at launch, before any is open.
pub fn prune() {
    prune_in(&folder());
}

fn prune_in(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "md") {
            drop_if_empty(&path);
        }
    }
}

/// Whether the file at `path` holds nothing but blank space; `None` when it is not there.
fn is_empty(path: &Path) -> Option<bool> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > SMALL {
        return Some(false);
    }
    // Not UTF-8: something, which is not thrown away.
    Some(fs::read_to_string(path).is_ok_and(|text| text.trim().is_empty()))
}

/// Removes the draft at `path` when it holds nothing but blank space. True when it is gone.
pub fn drop_if_empty(path: &Path) -> bool {
    match is_empty(path) {
        None => true,
        Some(true) => discard(path).is_ok(),
        Some(false) => false,
    }
}

/// Throws the draft at `path` away, for good.
pub fn discard(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// Saves the draft at `draft`, whose text is `text`, as `target` ([`save_to`]), then lets the
/// draft go; its comments follow it.
pub fn save(draft: &Path, text: &str, target: &Path) -> io::Result<()> {
    save_to(text, target)?;
    // Saved all the same without them: they are kept, as those of a note no more there.
    if let Err(error) = comments::Store::open().attach(draft, target) {
        eprintln!("rature: a note's comments did not follow it: {error}");
    }
    discard(draft)
}

/// Writes `text` at `target`, formatted as its kind says, as `Ctrl-s` does: the path the save
/// dialog gave, which asked before it named a file already there. A new file is made whole or
/// not at all; one already there is replaced whole, its permissions kept.
pub fn save_to(text: &str, target: &Path) -> io::Result<()> {
    let text = format::format(target, text);
    match fsio::create(target, text.as_bytes()) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            match fsio::update(target, |_| Some(text.clone()))? {
                Update::Written { .. } | Update::Left(_) => Ok(()),
                Update::Busy => Err(io::Error::other("it kept changing")),
            }
        }
        made => made,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    /// A folder of its own for each test, in the temporary folder, removed at its end.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("rature-drafts-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_new_draft_takes_the_first_name_free_and_stays_private() {
        let folder = Folder::new("names");
        let drafts = folder.0.join("drafts");
        let first = create_in(&drafts).unwrap();
        let second = create_in(&drafts).unwrap();
        assert_eq!(first, drafts.join("Untitled.md"));
        assert_eq!(second, drafts.join("Untitled 2.md"));
        assert_eq!(
            (title(&first), title(&second)),
            ("Untitled".into(), "Untitled 2".into())
        );
        assert_eq!(mode(&drafts), 0o700);
        assert_eq!(mode(&first), 0o600);
        // The first one gone, its name is free again; the second keeps its own.
        discard(&first).unwrap();
        assert_eq!(create_in(&drafts).unwrap(), first);
        assert_eq!(create_in(&drafts).unwrap(), drafts.join("Untitled 3.md"));
        assert!(is_draft_in(&drafts, &second));
        assert!(!is_draft_in(&drafts, Path::new("/notes/Untitled.md")));
    }

    #[test]
    fn a_draft_written_is_read_back_and_an_empty_one_dropped() {
        let folder = Folder::new("list");
        let drafts = folder.0.join("drafts");
        let old = create_in(&drafts).unwrap();
        let new = create_in(&drafts).unwrap();
        let blank = create_in(&drafts).unwrap();
        // As the reader writes it as it is typed: through fsio, the file's mode kept.
        fsio::update(&old, |_| Some("# Groceries\n\nflour\n".into())).unwrap();
        fsio::update(&new, |_| Some("A thought.\n".into())).unwrap();
        fsio::update(&blank, |_| Some(" \n\n".into())).unwrap();
        let earlier = SystemTime::now() - std::time::Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(earlier)
            .unwrap();
        assert_eq!(mode(&new), 0o600);
        let listed: Vec<PathBuf> = list_in(&drafts).into_iter().map(|(p, _)| p).collect();
        assert_eq!(
            listed,
            [new.clone(), old.clone()],
            "the latest first, the empty one left out"
        );
        assert_eq!(fs::read_to_string(&old).unwrap(), "# Groceries\n\nflour\n");
        // Listed, the empty one is still there: a note just made is empty too.
        assert!(blank.exists());
        prune_in(&drafts);
        assert!(!blank.exists(), "dropped at launch");
        assert!(old.exists() && new.exists());
        assert!(!drop_if_empty(&new));
        fsio::update(&new, |_| Some(String::new())).unwrap();
        assert!(drop_if_empty(&new));
        assert!(!new.exists());
        assert!(drop_if_empty(&new), "a draft not there is gone");
    }

    #[test]
    fn the_draft_opened_at_launch_is_still_the_latest_written_and_none_without_one() {
        let folder = Folder::new("latest");
        let drafts = folder.0.join("drafts");
        // As the window chose it on the main thread before.
        let before = |folder: &Path| list_in(folder).into_iter().next().map(|(path, _)| path);
        assert_eq!(latest_in(&drafts), None, "no folder yet");
        let blank = create_in(&drafts).unwrap();
        assert_eq!(latest_in(&drafts), None, "an empty one is no draft to open");
        let (old, new) = (create_in(&drafts).unwrap(), create_in(&drafts).unwrap());
        fsio::update(&old, |_| Some("old\n".into())).unwrap();
        fsio::update(&new, |_| Some("new\n".into())).unwrap();
        let earlier = SystemTime::now() - std::time::Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(earlier)
            .unwrap();
        // Not a draft, whatever its date: a write's temporary file, another kind of file.
        fs::write(drafts.join(".Untitled 9.md"), "temporary\n").unwrap();
        fs::write(drafts.join("notes.txt"), "text\n").unwrap();
        assert_eq!(latest_in(&drafts), Some(new.clone()));
        assert_eq!(latest_in(&drafts), before(&drafts));
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(SystemTime::now() + std::time::Duration::from_secs(60))
            .unwrap();
        assert_eq!(latest_in(&drafts), Some(old));
        assert_eq!(latest_in(&drafts), before(&drafts));
        assert!(blank.exists(), "read, never pruned");
    }

    #[test]
    fn a_draft_that_cannot_be_read_is_still_listed_and_a_folder_that_cannot_be_read_lists_none() {
        let folder = Folder::new("unreadable");
        let drafts = folder.0.join("drafts");
        let (kept, locked) = (create_in(&drafts).unwrap(), create_in(&drafts).unwrap());
        fsio::update(&kept, |_| Some("kept\n".into())).unwrap();
        fsio::update(&locked, |_| Some("locked\n".into())).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // Unread, it may hold something: it is listed, never thrown away.
        let mut listed: Vec<PathBuf> = list_in(&drafts).into_iter().map(|(p, _)| p).collect();
        let mut both = vec![kept, locked.clone()];
        listed.sort();
        both.sort();
        assert_eq!(listed, both);
        fs::set_permissions(&drafts, fs::Permissions::from_mode(0o000)).unwrap();
        // As root, the folder is read all the same.
        if fs::read_dir(&drafts).is_err() {
            assert!(list_in(&drafts).is_empty());
        }
        fs::set_permissions(&drafts, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn a_saved_draft_is_the_file_chosen_and_its_draft_goes() {
        let folder = Folder::new("save");
        let drafts = folder.0.join("drafts");
        let notes = folder.0.join("notes");
        fs::create_dir_all(&notes).unwrap();
        let draft = create_in(&drafts).unwrap();
        fsio::update(&draft, |_| Some("#  Plan\n* one\n".into())).unwrap();
        let text = fs::read_to_string(&draft).unwrap();
        let target = notes.join("plan.md");
        save(&draft, &text, &target).unwrap();
        assert!(!draft.exists(), "the draft goes once saved");
        assert_eq!(fs::read_to_string(&target).unwrap(), "# Plan\n\n- one\n");
        assert!(list_in(&drafts).is_empty());

        // A file already there, which the dialog asked about: replaced whole, its mode kept.
        let there = notes.join("there.md");
        fs::write(&there, "old\n").unwrap();
        fs::set_permissions(&there, fs::Permissions::from_mode(0o640)).unwrap();
        let draft = create_in(&drafts).unwrap();
        save(&draft, "new\n", &there).unwrap();
        assert_eq!(fs::read_to_string(&there).unwrap(), "new\n");
        assert_eq!(mode(&there), 0o640);
        assert!(!draft.exists());

        // Not written: the draft stays.
        let draft = create_in(&drafts).unwrap();
        let nowhere = folder.0.join("missing").join("a.md");
        assert!(save(&draft, "kept\n", &nowhere).is_err());
        assert!(draft.exists());
    }

    #[test]
    fn the_comments_of_a_draft_follow_it_once_saved_and_those_of_a_file_saved_as_stay() {
        use crate::comments::{Author, Origin, Store};
        use crate::passage::Reading;
        let folder = Folder::new("comments");
        let drafts = folder.0.join("drafts");
        let text = "#  Plan\n\n* water the seeds\n";
        let store = Store::open();
        let comment = |note: &Path| {
            let by = Author {
                name: "Ada".into(),
                picture: None,
                origin: Origin::Window,
            };
            let at = text.find("the seeds").unwrap();
            let passage = Reading::of(text).passage(at..at + 9).unwrap();
            store.comment(note, passage, by, "Which?", true).unwrap()
        };
        let draft = create_in(&drafts).unwrap();
        fsio::update(&draft, |_| Some(text.into())).unwrap();
        let made = comment(&draft);
        let saved = folder.0.join("plan.md");
        save(&draft, text, &saved).unwrap();
        assert!(!store.has(&draft));
        let kept = store.read(&saved).unwrap();
        assert_eq!(kept.threads[0].id, made.thread);
        // Formatted as it was saved, its passage is found all the same.
        let written = fs::read_to_string(&saved).unwrap();
        assert_ne!(written, text);
        let place = Reading::of(&written).find(&kept.threads[0].passage);
        assert_eq!(&written[place.unwrap()], "the seeds");
        // The file saved under another name: its comments stay with it.
        let other = folder.0.join("other.md");
        save_to(&written, &other).unwrap();
        assert!(!store.has(&other));
        assert_eq!(store.read(&saved).unwrap(), kept);
        store.delete(&saved, &made.thread).unwrap();

        // A draft thrown away leaves its comments: no new draft takes its name, nor them.
        let draft = create_in(&drafts).unwrap();
        let made = comment(&draft);
        discard(&draft).unwrap();
        assert!(store.read(&draft).unwrap().is_without_note());
        let next = create_in(&drafts).unwrap();
        assert_ne!(next, draft);
        assert!(!store.has(&next));
        store.delete(&draft, &made.thread).unwrap();
        assert_eq!(create_in(&drafts).unwrap(), draft);
    }
}
