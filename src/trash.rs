//! The desktop's trash, as the freedesktop.org Trash specification (1.0) has it: the home trash,
//! `$XDG_DATA_HOME/Trash` (`~/.local/share/Trash` without the variable), made if need be. What is
//! trashed is moved, whole, to its `files/`, under a name that its `info/<name>.trashinfo` holds
//! first: the path it had and when it was trashed, which a file manager restores it from.
//!
//! Only what is on the home trash's file system goes there: a move to another one would be a copy,
//! and the spec's trash of that file system (`$topdir/.Trash-$uid`) is left to the file managers.
//! The caller says so plainly and asks before removing it for good instead.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::home;
use crate::fsio;

/// How many names are tried in the trash before giving up.
const MOST: usize = 10_000;

/// The home trash.
pub fn home_trash() -> PathBuf {
    home_trash_from(std::env::var_os("XDG_DATA_HOME"), &home())
}

/// The home trash, given `XDG_DATA_HOME` and the home folder: the variable counts only when it
/// is an absolute path, as the base directory specification says.
fn home_trash_from(data_home: Option<OsString>, home: &Path) -> PathBuf {
    data_home
        .map(PathBuf::from)
        .filter(|data| data.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"))
        .join("Trash")
}

/// Whether what is at `path` can go to the trash `trash`: it is on the file system the trash is
/// (or will be) on. Looked at before asking; [`put`] looks again.
pub fn reaches(trash: &Path, path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    trash
        .ancestors()
        .find_map(|place| fs::metadata(place).ok())
        .is_some_and(|place| place.dev() == meta.dev())
}

/// Moves what is named `name` in the folder `folder` is open on to the trash `trash`, and gives
/// where it went. A `CrossesDevices` error, with nothing written, when it is on another file
/// system than the trash.
pub fn put(trash: &Path, folder: &File, name: &OsStr) -> io::Result<PathBuf> {
    let (files, info) = (trash.join("files"), trash.join("info"));
    for made in [&files, &info] {
        DirBuilder::new().recursive(true).mode(0o700).create(made)?;
    }
    let into = fsio::open_folder(&files)?;
    if fsio::look_in(folder, name)?.dev() != into.metadata()?.dev() {
        return Err(io::Error::new(
            io::ErrorKind::CrossesDevices,
            format!(
                "{} is on another file system than the trash",
                Path::new(name).display()
            ),
        ));
    }
    let path = fsio::folder_path(folder)?.join(name);
    let text = info_text(&path, &local_now());
    for n in 1..=MOST {
        let trashed = numbered(name, n);
        let mut info_name = trashed.clone();
        info_name.push(".trashinfo");
        let info_path = info.join(&info_name);
        // The `.trashinfo` made where none is: the name is this trashing's, whoever else trashes.
        let made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&info_path);
        let mut file = match made {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let moved = file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| fsio::rename_in(folder, name, &into, &trashed));
        match moved {
            Ok(()) => return Ok(files.join(trashed)),
            // A file left in `files/` without its `.trashinfo`: another name.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let _ = fs::remove_file(&info_path);
            }
            Err(error) => {
                let _ = fs::remove_file(&info_path);
                return Err(error);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "every name for it in the trash is taken",
    ))
}

/// The `n`th name tried in the trash for `name`, from 1: `notes.md`, `notes.2.md`, `notes.3.md`.
fn numbered(name: &OsStr, n: usize) -> OsString {
    if n == 1 {
        return name.to_os_string();
    }
    let path = Path::new(name);
    let mut numbered = path.file_stem().unwrap_or(name).to_os_string();
    numbered.push(format!(".{n}"));
    if let Some(extension) = path.extension() {
        numbered.push(".");
        numbered.push(extension);
    }
    numbered
}

/// A `.trashinfo`'s text: the path as a URL's path is escaped (RFC 2396), and the date.
fn info_text(path: &Path, date: &str) -> String {
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={date}\n",
        escaped(path.as_os_str())
    )
}

/// The bytes of `path` escaped as `%XX`, but for the letters, the digits, `-_.~` and `/`.
pub fn escaped(path: &OsStr) -> String {
    let mut text = String::new();
    for &byte in path.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
            text.push(char::from(byte));
        } else {
            text.push_str(&format!("%{byte:02X}"));
        }
    }
    text
}

/// Now in the local time, `YYYY-MM-DDThh:mm:ss`, as the spec dates a trashing.
fn local_now() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let seconds = libc::time_t::try_from(now).unwrap_or(0);
    // SAFETY: `tm` is plain data, all zeroes a valid value; `localtime_r` writes only into it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to locals that outlive the call.
    let local = unsafe { libc::localtime_r(&seconds, &mut tm) };
    if local.is_null() {
        // No local time to be had: the time in UTC, which a reader takes for a local one.
        // SAFETY: as above.
        unsafe { libc::gmtime_r(&seconds, &mut tm) };
    }
    date_text(&tm)
}

fn date_text(tm: &libc::tm) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for each test, removed at its end.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("rature-trash-{name}-{}", std::process::id()));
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
    fn the_home_trash_is_under_xdg_data_home_or_the_home() {
        let home = Path::new("/home/someone");
        assert_eq!(
            home_trash_from(Some("/data/someone".into()), home),
            Path::new("/data/someone/Trash")
        );
        assert_eq!(
            home_trash_from(None, home),
            Path::new("/home/someone/.local/share/Trash")
        );
        // A relative value is not to be used.
        assert_eq!(
            home_trash_from(Some("data".into()), home),
            Path::new("/home/someone/.local/share/Trash")
        );
    }

    #[test]
    fn a_trashed_file_goes_to_files_with_its_trashinfo() {
        let folder = Folder::new("put");
        // A temporary XDG_DATA_HOME, as the test is given.
        let trash = home_trash_from(Some(folder.0.join("data").into()), &folder.0);
        let notes = folder.0.join("my notes");
        fs::create_dir_all(notes.join("old plans")).unwrap();
        fs::write(notes.join("weather 50%.md"), "# Rain\n").unwrap();
        fs::write(notes.join("old plans/a.md"), "# A\n").unwrap();
        let opened = fsio::open_folder(&notes).unwrap();

        let trashed = put(&trash, &opened, OsStr::new("weather 50%.md")).unwrap();
        assert_eq!(trashed, trash.join("files/weather 50%.md"));
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "# Rain\n");
        assert!(!notes.join("weather 50%.md").exists());
        let info = fs::read_to_string(trash.join("info/weather 50%.md.trashinfo")).unwrap();
        let lines: Vec<&str> = info.lines().collect();
        assert_eq!(lines[0], "[Trash Info]");
        assert_eq!(
            lines[1],
            format!(
                "Path={}/my%20notes/weather%2050%25.md",
                escaped(folder.0.as_os_str())
            )
        );
        let date = lines[2].strip_prefix("DeletionDate=").unwrap();
        assert_eq!(date.len(), "2026-12-17T09:30:00".len(), "{date}");
        assert_eq!(&date[4..5], "-");
        assert_eq!(&date[10..11], "T");
        assert!(!date.ends_with('Z'), "local time, no zone");

        // A second one of the same name gets another; a folder goes whole.
        fs::write(notes.join("weather 50%.md"), "# Sun\n").unwrap();
        let again = put(&trash, &opened, OsStr::new("weather 50%.md")).unwrap();
        assert_eq!(again, trash.join("files/weather 50%.2.md"));
        assert!(trash.join("info/weather 50%.2.md.trashinfo").exists());
        assert!(reaches(&trash, &notes.join("old plans")));
        assert!(!reaches(&trash, &notes.join("not there")));
        let plans = put(&trash, &opened, OsStr::new("old plans")).unwrap();
        assert_eq!(fs::read_to_string(plans.join("a.md")).unwrap(), "# A\n");
    }

    #[test]
    fn a_link_is_trashed_itself_never_what_it_leads_to() {
        let folder = Folder::new("link");
        let trash = folder.0.join("data/Trash");
        let notes = folder.0.join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(folder.0.join("elsewhere.md"), "kept\n").unwrap();
        std::os::unix::fs::symlink(folder.0.join("elsewhere.md"), notes.join("link.md")).unwrap();
        let opened = fsio::open_folder(&notes).unwrap();
        let trashed = put(&trash, &opened, OsStr::new("link.md")).unwrap();
        assert!(fs::symlink_metadata(&trashed).unwrap().is_symlink());
        assert_eq!(
            fs::read_to_string(folder.0.join("elsewhere.md")).unwrap(),
            "kept\n"
        );
    }

    #[test]
    fn names_are_numbered_before_their_extension() {
        let n = |name: &str, n| numbered(OsStr::new(name), n);
        assert_eq!(n("a.md", 1), "a.md");
        assert_eq!(n("a.md", 2), "a.2.md");
        assert_eq!(n("plans", 3), "plans.3");
        assert_eq!(n(".hidden", 2), ".hidden.2");
    }

    #[test]
    fn a_date_is_written_as_the_spec_says() {
        // SAFETY: plain data, all zeroes a valid value.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = 126;
        tm.tm_mon = 0;
        tm.tm_mday = 5;
        tm.tm_hour = 7;
        tm.tm_min = 3;
        tm.tm_sec = 9;
        assert_eq!(date_text(&tm), "2026-01-05T07:03:09");
    }
}
