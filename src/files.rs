//! What the tree makes, renames and deletes in the folder it shows: a note, a canvas, a folder; a
//! file or a folder given another name; one moved to the desktop's trash ([`crate::trash`]), or
//! removed for good once the user said so. A name is checked before anything is written, and
//! said wrong in place. Every write happens through the folder it is made in, opened and then
//! checked to be inside the folder shown, so that a link on the way leads nowhere else; it is
//! never made over anything there, and never touches a pipe, a socket or a device.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::formats::is_markdown;
use crate::{fsio, slides, trash};

/// What a new canvas holds: JSON Canvas 1.0 with nothing on it.
pub const EMPTY_CANVAS: &str = "{\"nodes\":[],\"edges\":[]}\n";
/// The longest name a Linux file system takes, in bytes.
const NAME_MAX: usize = 255;

/// What the tree makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Note,
    /// A Markdown file shown as slides ([`crate::slides`]).
    Deck,
    Canvas,
    Folder,
}

impl Kind {
    /// What it is called in a sentence.
    pub fn noun(self) -> &'static str {
        match self {
            Kind::Note => "note",
            Kind::Deck => "presentation",
            Kind::Canvas => "canvas",
            Kind::Folder => "folder",
        }
    }
}

/// The name typed, its spaces around let go; or why it cannot be a name.
pub fn check_name(typed: &str) -> Result<&str, &'static str> {
    let name = typed.trim();
    match name {
        "" => Err("A name is needed"),
        "." | ".." => Err("Not . or .., which name folders already"),
        _ if name.contains('/') => Err("A name holds no /"),
        _ if name.contains('\0') => Err("A name holds no NUL character"),
        _ if name.len() > NAME_MAX => Err("Too long: 255 bytes at most"),
        _ => Ok(name),
    }
}

/// The file's name a new `kind` called `name` gets: a note's and a deck's end in `.md`, a canvas's
/// in `.canvas`, added when the name does not.
pub fn file_name(kind: Kind, name: &str) -> String {
    match kind {
        Kind::Note | Kind::Deck if !is_markdown(Path::new(name)) => format!("{name}.md"),
        Kind::Canvas if Path::new(name).extension().is_none_or(|e| e != "canvas") => {
            format!("{name}.canvas")
        }
        _ => name.to_string(),
    }
}

/// The name a new `kind` typed as `typed` in `folder` takes, or why it cannot: said in place,
/// before anything is written.
pub fn new_name(kind: Kind, folder: &Path, typed: &str) -> Result<String, String> {
    let name = file_name(kind, check_name(typed)?);
    if name.len() > NAME_MAX {
        return Err("Too long: 255 bytes at most".into());
    }
    taken(folder, &name)?;
    Ok(name)
}

/// The name `path` is to be given, typed as `typed`, or why it cannot; `None` when it is the
/// one it has.
pub fn rename_to(path: &Path, typed: &str) -> Result<Option<String>, String> {
    let name = check_name(typed)?;
    if path.file_name() == Some(OsStr::new(name)) {
        return Ok(None);
    }
    let folder = path.parent().unwrap_or(Path::new("/"));
    taken(folder, name)?;
    Ok(Some(name.to_string()))
}

/// Refused when something is named `name` in `folder` already: a link too, even one to nothing.
fn taken(folder: &Path, name: &str) -> Result<(), String> {
    match fs::symlink_metadata(folder.join(name)) {
        Ok(_) => Err(format!("{name} is there already")),
        Err(_) => Ok(()),
    }
}

/// Makes a new `kind` named `name` (as [`new_name`] gives it) in `folder`, inside the folder
/// shown `root`, and gives its path. Never over anything there: `AlreadyExists` then.
pub fn create(root: &Path, folder: &Path, kind: Kind, name: &str) -> io::Result<PathBuf> {
    let name = one_name(name)?;
    let opened = inside(root, folder)?;
    match kind {
        Kind::Note => fsio::create_in(&opened, name, b"")?,
        Kind::Deck => fsio::create_in(&opened, name, slides::blank().as_bytes())?,
        // Made where nothing is, it is no canvas another write could be writing: no lock.
        Kind::Canvas => fsio::create_in(&opened, name, EMPTY_CANVAS.as_bytes())?,
        Kind::Folder => fsio::create_dir_in(&opened, name)?,
    }
    Ok(folder.join(name))
}

/// Gives the file or folder at `path`, inside the folder shown `root`, the name `name`, in the
/// same folder, and gives its new path. Never over anything there: `AlreadyExists` then. A link
/// is renamed itself, never what it leads to.
pub fn rename(root: &Path, path: &Path, name: &str) -> io::Result<PathBuf> {
    let name = one_name(name)?;
    let (folder, old) = parts(path)?;
    let opened = inside(root, folder)?;
    ordinary(&opened, old)?;
    fsio::rename_in(&opened, old, &opened, name)?;
    Ok(folder.join(name))
}

/// Moves the file or folder at `path`, inside the folder shown `root`, to the trash `trash`, and
/// gives where it went there. `CrossesDevices`, with nothing done, when the trash is on another
/// file system: the caller asks before [`remove`].
pub fn trash(root: &Path, path: &Path, trash: &Path) -> io::Result<PathBuf> {
    let (folder, name) = parts(path)?;
    let opened = inside(root, folder)?;
    ordinary(&opened, name)?;
    trash::put(trash, &opened, name)
}

/// Removes the file or folder at `path`, inside the folder shown `root`, for good: a folder with
/// all it holds, a link and never what it leads to.
pub fn remove(root: &Path, path: &Path) -> io::Result<()> {
    let (folder, name) = parts(path)?;
    let opened = inside(root, folder)?;
    ordinary(&opened, name)?;
    fsio::remove_in(&opened, name)
}

/// Where `path` is once `from` is renamed `to`: `to` itself, or a path inside it when `from` is a
/// folder that holds `path`; `None` when the rename does not touch it.
pub fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

/// `name` once it is a name [`check_name`] lets by, as it is.
fn one_name(name: &str) -> io::Result<&OsStr> {
    match check_name(name) {
        Ok(checked) if checked == name => Ok(OsStr::new(name)),
        Ok(_) => Err(invalid(format!("{name:?} has spaces around it"))),
        Err(why) => Err(invalid(why.to_string())),
    }
}

/// The folder `path` is in, and its name there.
fn parts(path: &Path) -> io::Result<(&Path, &OsStr)> {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => Ok((folder, name)),
        _ => Err(invalid(format!("{} has no folder", path.display()))),
    }
}

/// `folder` opened, once what was opened is known to be inside `root`, wherever links on the way
/// led: the folder every write of the tree happens through.
fn inside(root: &Path, folder: &Path) -> io::Result<File> {
    let root = fs::canonicalize(root)?;
    let opened = fsio::open_folder(folder)?;
    if !fsio::folder_path(&opened)?.starts_with(&root) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is outside the open folder", folder.display()),
        ));
    }
    Ok(opened)
}

/// Refused unless `name`, in `folder`, is a file, a folder or a link: never a pipe, a socket or
/// a device.
fn ordinary(folder: &File, name: &OsStr) -> io::Result<()> {
    let meta = fsio::look_in(folder, name)?;
    if meta.is_symlink() || meta.is_dir() {
        return Ok(());
    }
    match fsio::not_a_file(&meta) {
        None => Ok(()),
        Some(what) => Err(invalid(format!(
            "{} is {what}: left as it is",
            Path::new(name).display()
        ))),
    }
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A folder of its own for each test, removed at its end.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("rature-files-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(fs::canonicalize(path).unwrap())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_name_is_refused_empty_dotted_or_with_a_slash() {
        assert_eq!(check_name("  plan  "), Ok("plan"));
        assert_eq!(check_name("été 2026.md"), Ok("été 2026.md"));
        assert_eq!(check_name(".hidden"), Ok(".hidden"));
        assert!(check_name("").is_err());
        assert!(check_name("   ").is_err());
        assert!(check_name(".").is_err());
        assert!(check_name("..").is_err());
        assert!(check_name(" .. ").is_err());
        assert!(check_name("a/b").is_err());
        assert!(check_name("/").is_err());
        assert!(check_name("a\0b").is_err());
        assert!(check_name(&"x".repeat(256)).is_err());
        assert!(check_name(&"x".repeat(255)).is_ok());
    }

    #[test]
    fn a_path_follows_its_file_or_its_folder_renamed() {
        let p = Path::new;
        assert_eq!(
            moved(p("/n/plan.md"), p("/n/plan.md"), p("/n/goals.md")),
            Some("/n/goals.md".into())
        );
        assert_eq!(
            moved(p("/n/specs/a/b.md"), p("/n/specs"), p("/n/design")),
            Some("/n/design/a/b.md".into())
        );
        assert_eq!(moved(p("/n/specsheet.md"), p("/n/specs"), p("/n/x")), None);
        assert_eq!(moved(p("/n/other.md"), p("/n/plan.md"), p("/n/x.md")), None);
    }

    #[test]
    fn a_note_ends_in_md_and_a_canvas_in_canvas() {
        assert_eq!(file_name(Kind::Note, "plan"), "plan.md");
        assert_eq!(file_name(Kind::Note, "plan.md"), "plan.md");
        assert_eq!(file_name(Kind::Note, "plan.markdown"), "plan.markdown");
        assert_eq!(file_name(Kind::Note, "v1.2"), "v1.2.md");
        assert_eq!(file_name(Kind::Deck, "talk"), "talk.md");
        assert_eq!(file_name(Kind::Canvas, "board"), "board.canvas");
        assert_eq!(file_name(Kind::Canvas, "board.canvas"), "board.canvas");
        assert_eq!(file_name(Kind::Folder, "specs.md"), "specs.md");
    }

    #[test]
    fn a_name_already_there_is_refused_before_anything_is_written() {
        let root = Folder::new("taken");
        fs::write(root.0.join("plan.md"), "# Plan\n").unwrap();
        fs::create_dir(root.0.join("specs")).unwrap();
        symlink(root.0.join("nowhere"), root.0.join("dangling.md")).unwrap();
        assert!(new_name(Kind::Note, &root.0, "plan").is_err());
        assert!(new_name(Kind::Note, &root.0, "dangling").is_err());
        assert!(new_name(Kind::Folder, &root.0, "specs").is_err());
        assert_eq!(
            new_name(Kind::Canvas, &root.0, " plan "),
            Ok("plan.canvas".into())
        );
        assert_eq!(rename_to(&root.0.join("plan.md"), "plan.md"), Ok(None));
        assert!(rename_to(&root.0.join("plan.md"), "specs").is_err());
        assert_eq!(
            rename_to(&root.0.join("plan.md"), "goals.md"),
            Ok(Some("goals.md".into()))
        );
        let names: Vec<_> = fs::read_dir(&root.0).unwrap().collect();
        assert_eq!(names.len(), 3, "nothing written");
    }

    #[test]
    fn a_note_a_canvas_and_a_folder_are_made_and_never_over_anything() {
        let root = Folder::new("create");
        let note = create(&root.0, &root.0, Kind::Note, "plan.md").unwrap();
        assert_eq!(note, root.0.join("plan.md"));
        assert_eq!(fs::read_to_string(&note).unwrap(), "");
        let canvas = create(&root.0, &root.0, Kind::Canvas, "board.canvas").unwrap();
        assert_eq!(fs::read_to_string(&canvas).unwrap(), EMPTY_CANVAS);
        assert!(
            crate::canvas::Canvas::read(EMPTY_CANVAS)
                .problems()
                .is_empty()
        );
        let deck = create(&root.0, &root.0, Kind::Deck, "talk.md").unwrap();
        assert!(slides::is_deck(&fs::read_to_string(&deck).unwrap()));
        let folder = create(&root.0, &root.0, Kind::Folder, "specs").unwrap();
        assert!(folder.is_dir());
        let inner = create(&root.0, &folder, Kind::Note, "a.md").unwrap();
        assert_eq!(inner, root.0.join("specs/a.md"));

        fs::write(&note, "# Kept\n").unwrap();
        for kind in [Kind::Note, Kind::Canvas, Kind::Folder] {
            let error = create(&root.0, &root.0, kind, "plan.md").unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{kind:?}");
        }
        assert_eq!(fs::read_to_string(&note).unwrap(), "# Kept\n");
        for bad in ["", "..", "a/b", " plan.md"] {
            let error = create(&root.0, &root.0, Kind::Note, bad).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
    }

    #[test]
    fn nothing_is_made_outside_the_folder_shown_not_even_through_a_link() {
        let top = Folder::new("outside");
        let root = top.0.join("notes");
        let elsewhere = top.0.join("elsewhere");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        // A folder of the tree that is a link to one outside it.
        symlink(&elsewhere, root.join("away")).unwrap();
        for kind in [Kind::Note, Kind::Canvas, Kind::Folder] {
            let error = create(&root, &root.join("away"), kind, "x").unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{kind:?}");
            let error = create(&root, &elsewhere, kind, "x").unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{kind:?}");
        }
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        // A link to a folder inside it is followed: what it leads to is inside.
        fs::create_dir(root.join("specs")).unwrap();
        symlink(root.join("specs"), root.join("here")).unwrap();
        create(&root, &root.join("here"), Kind::Note, "a.md").unwrap();
        assert!(root.join("specs/a.md").is_file());
        // Not a folder: refused, a pipe never waited on.
        fs::write(root.join("plan.md"), "").unwrap();
        assert!(create(&root, &root.join("plan.md"), Kind::Note, "a.md").is_err());
    }

    #[test]
    fn a_rename_never_replaces_and_never_leaves_the_folder() {
        let top = Folder::new("rename");
        let root = top.0.join("notes");
        fs::create_dir_all(root.join("specs")).unwrap();
        fs::write(root.join("plan.md"), "# Plan\n").unwrap();
        fs::write(root.join("goals.md"), "# Goals\n").unwrap();
        let error = rename(&root, &root.join("plan.md"), "goals.md").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        let error = rename(&root, &root.join("plan.md"), "specs").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(root.join("goals.md")).unwrap(),
            "# Goals\n"
        );
        let error = rename(&root, &root.join("plan.md"), "../plan.md").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);

        let renamed = rename(&root, &root.join("plan.md"), "roadmap.md").unwrap();
        assert_eq!(renamed, root.join("roadmap.md"));
        assert_eq!(fs::read_to_string(&renamed).unwrap(), "# Plan\n");
        assert!(!root.join("plan.md").exists());
        let folder = rename(&root, &root.join("specs"), "design").unwrap();
        assert!(folder.is_dir() && !root.join("specs").exists());

        // A link renamed is the link, not the file it leads to outside.
        fs::write(top.0.join("outside.md"), "out\n").unwrap();
        symlink(top.0.join("outside.md"), root.join("link.md")).unwrap();
        rename(&root, &root.join("link.md"), "moved.md").unwrap();
        assert!(
            fs::symlink_metadata(root.join("moved.md"))
                .unwrap()
                .is_symlink()
        );
        assert!(top.0.join("outside.md").is_file());
        // A file reached through a folder that is a link out: refused.
        fs::create_dir(top.0.join("elsewhere")).unwrap();
        fs::write(top.0.join("elsewhere/x.md"), "x\n").unwrap();
        symlink(top.0.join("elsewhere"), root.join("away")).unwrap();
        let error = rename(&root, &root.join("away/x.md"), "y.md").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(top.0.join("elsewhere/x.md").is_file());
    }

    #[test]
    fn a_file_is_trashed_or_removed_only_inside_the_folder_shown() {
        let top = Folder::new("delete");
        let root = top.0.join("notes");
        let bin = top.0.join("data/Trash");
        fs::create_dir_all(root.join("specs")).unwrap();
        fs::write(root.join("plan.md"), "# Plan\n").unwrap();
        fs::write(root.join("specs/a.md"), "# A\n").unwrap();
        let trashed = trash(&root, &root.join("plan.md"), &bin).unwrap();
        assert_eq!(trashed, bin.join("files/plan.md"));
        assert!(bin.join("info/plan.md.trashinfo").is_file());
        assert!(!root.join("plan.md").exists());

        remove(&root, &root.join("specs")).unwrap();
        assert!(!root.join("specs").exists());

        fs::create_dir(top.0.join("elsewhere")).unwrap();
        fs::write(top.0.join("elsewhere/x.md"), "x\n").unwrap();
        symlink(top.0.join("elsewhere"), root.join("away")).unwrap();
        let error = trash(&root, &root.join("away/x.md"), &bin).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let error = remove(&root, &root.join("away/x.md")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(top.0.join("elsewhere/x.md").is_file());
        // The link itself is inside: removed, what it leads to kept.
        remove(&root, &root.join("away")).unwrap();
        assert!(top.0.join("elsewhere/x.md").is_file());
    }

    #[test]
    fn a_pipe_is_left_as_it_is() {
        let root = Folder::new("pipe");
        let pipe = root.0.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        if !made.is_ok_and(|s| s.success()) {
            return;
        }
        let error = rename(&root.0, &pipe, "other").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(remove(&root.0, &pipe).is_err());
        assert!(fs::symlink_metadata(&pipe).is_ok());
        // Never opened as a folder, never waited on.
        assert!(create(&root.0, &pipe, Kind::Note, "a.md").is_err());
    }
}
