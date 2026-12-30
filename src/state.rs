//! What Rature keeps between runs, in `$XDG_STATE_HOME/rature`, never beside the files read:
//! where each file was read up to, where each canvas was looked at, which files were left in
//! their raw view, the files opened last, and each file as it was last marked read (`read/`),
//! which "what changed" compares to. It is the user's alone (the folder 0700, its files 0600: a
//! copy of a private note stays private), and it does not grow for ever: what was not read for
//! long is let go.
//!
//! It is written by a thread of its own, in the order the writes were asked for: each write waits
//! for the disk to keep it (tens of milliseconds on some disks), which the window does not.
//!
//! It is the process's, one for all its windows (a GPUI global): each window changes it in place
//! and every save writes it whole, so no window writes over what another kept. Positions and
//! cameras are per file; a file read in two windows keeps where the last one left it.

use std::collections::HashMap;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::config::home;
use crate::formats::View;
use crate::fsio;

/// How many files the recent list keeps.
const RECENT: usize = 50;
/// How many files shown last are kept, for `f` to rank a folder's files by: more than the recent
/// ones, as they are spread over every folder read.
const SHOWN: usize = 200;
/// How many files' reading positions are kept, the latest left.
const POSITIONS: usize = 1000;
/// How many files are kept as they were last read, the latest marked.
const READ_FILES: usize = 500;
/// How long a file is kept as it was last read, and its position, unless it is read again.
const KEPT: Duration = Duration::from_secs(90 * 24 * 60 * 60);

#[derive(Default, Serialize, Deserialize)]
pub struct State {
    /// Per file, the top-level block at the top of the window and how far into it.
    pub positions: HashMap<PathBuf, (usize, f32)>,
    /// When each position was last kept, in seconds since the epoch: the oldest go first.
    #[serde(default)]
    pub positioned_at: HashMap<PathBuf, u64>,
    /// The files and folders opened last at the top (never a file gone to inside the folder
    /// shown, see [`Opening`]), the latest first.
    pub recent: Vec<PathBuf>,
    /// When each of them was last opened, in seconds since the epoch.
    #[serde(default)]
    pub opened_at: HashMap<PathBuf, u64>,
    /// Per canvas, where its camera was left (the canvas's point at the board's top left corner,
    /// and the zoom), and when, in seconds since the epoch.
    #[serde(default)]
    pub cameras: HashMap<PathBuf, ([f32; 3], u64)>,
    /// The files shown and the folders opened last, however they were reached, the latest first:
    /// what `f` ranks a folder's files by, and where a draft's save dialog opens.
    #[serde(default)]
    pub shown: Vec<PathBuf>,
    /// The files left in their raw view, and when they were last shown in it, in seconds since
    /// the epoch: any other is shown drawn.
    #[serde(default)]
    pub raw: HashMap<PathBuf, u64>,
}

/// How a file comes to be shown, which decides whether it joins the recent ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    /// Asked for at the top: the command line, the start page, `O`, the file chooser, the bar's
    /// open menu, a save under a new name. It goes among the recent ones.
    Top,
    /// Gone to from what is shown, the folder or the file: the folder's tree and first page,
    /// `f`, `s`, a link, back and forward, a rename. It stays out of the recent ones, and leaves
    /// the folder where it is.
    Inside,
}

impl gpui_kit::Global for State {}

impl State {
    /// The state kept, and what was kept too long let go.
    pub fn load() -> Self {
        Self::load_from(&folder())
    }

    /// The state kept in `folder`, as [`State::load`] reads it: a test's own folder, never the
    /// user's.
    fn load_from(folder: &Path) -> Self {
        crate::timing::time("  state: read copies pruned", || {
            prune_read(&folder.join("read"), READ_FILES, KEPT, SystemTime::now())
        });
        let mut state: Self = crate::timing::time("  state: state.json read", || {
            std::fs::read_to_string(folder.join("state.json"))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default()
        });
        state.prune_recent();
        state.prune_positions(now());
        state.prune_cameras(now());
        state.prune_raw(now());
        state
    }

    /// Kept as it is now, written off the main thread.
    pub fn save(&self) {
        let folder = folder();
        let bytes = serde_json::to_vec(self).expect("the state serializes");
        later(move || {
            let written = private_folder(&folder)
                .and_then(|()| fsio::write_private(&folder.join("state.json"), &bytes));
            if let Err(error) = written {
                eprintln!("rature: cannot keep the state: {error}");
            }
        });
    }

    /// `path`, a file or a folder, was opened at the top: the first of the recent ones, and of
    /// those read last.
    pub fn opened(&mut self, path: &Path) {
        self.shown(path);
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(RECENT);
        self.opened_at.insert(path.to_path_buf(), now());
        let recent = &self.recent;
        self.opened_at.retain(|p, _| recent.contains(p));
    }

    /// The file at `path` is shown: the first of those read last, however it was opened, and of
    /// the recent ones when it was opened at the top.
    pub fn showing(&mut self, path: &Path, opening: Opening) {
        match opening {
            Opening::Top => self.opened(path),
            Opening::Inside => self.shown(path),
        }
    }

    /// The file at `path` is shown, or the folder at `path` opened, however it was reached: the
    /// first of those read last.
    pub fn shown(&mut self, path: &Path) {
        self.shown.retain(|p| p != path);
        self.shown.insert(0, path.to_path_buf());
        self.shown.truncate(SHOWN);
    }

    /// The files and folders read last, the latest first, for `f` and a draft's save dialog:
    /// those shown, then the recent ones a state kept before the files shown were (where files
    /// read inside a folder went), once each.
    pub fn read_last(&self) -> Vec<PathBuf> {
        let mut read = self.shown.clone();
        read.extend(
            self.recent
                .iter()
                .filter(|p| !self.shown.contains(p))
                .cloned(),
        );
        read
    }

    /// `from` was renamed `to`: what is kept of it, and of what it holds when it is a folder,
    /// follows. Gives each path known here that moved, and where to, for [`read_moved`].
    pub fn moved(&mut self, from: &Path, to: &Path) -> Vec<(PathBuf, PathBuf)> {
        let follow = |path: &Path| crate::files::moved(path, from, to);
        let mut known: Vec<PathBuf> = vec![from.to_path_buf()];
        known.extend(self.recent.iter().cloned());
        known.extend(self.shown.iter().cloned());
        known.extend(self.positions.keys().cloned());
        known.extend(self.cameras.keys().cloned());
        known.extend(self.raw.keys().cloned());
        known.sort();
        known.dedup();
        let pairs = known
            .into_iter()
            .filter_map(|old| follow(&old).map(|new| (old, new)))
            .collect();
        for path in self.recent.iter_mut().chain(self.shown.iter_mut()) {
            if let Some(new) = follow(path) {
                *path = new;
            }
        }
        fn rekey<V>(map: &mut HashMap<PathBuf, V>, follow: impl Fn(&Path) -> Option<PathBuf>) {
            let moving: Vec<PathBuf> = map
                .keys()
                .filter(|p| follow(p).is_some())
                .cloned()
                .collect();
            for old in moving {
                if let (Some(value), Some(new)) = (map.remove(&old), follow(&old)) {
                    map.insert(new, value);
                }
            }
        }
        rekey(&mut self.opened_at, follow);
        rekey(&mut self.positions, follow);
        rekey(&mut self.positioned_at, follow);
        rekey(&mut self.cameras, follow);
        rekey(&mut self.raw, follow);
        pairs
    }

    /// `gone` was deleted: it, and what it held, leave the files opened and shown last.
    pub fn forget(&mut self, gone: &Path) {
        self.recent.retain(|p| !p.starts_with(gone));
        self.shown.retain(|p| !p.starts_with(gone));
        self.opened_at.retain(|p, _| !p.starts_with(gone));
    }

    /// Keeps where `path` was read up to.
    pub fn set_position(&mut self, path: &Path, position: (usize, f32)) {
        self.positions.insert(path.to_path_buf(), position);
        self.positioned_at.insert(path.to_path_buf(), now());
        self.prune_positions(now());
    }

    /// Keeps where the canvas at `path` was looked at; never a camera at infinity, which JSON
    /// writes `null`: the state would no more be read, and everything it keeps lost.
    pub fn set_camera(&mut self, path: &Path, camera: [f32; 3]) {
        if !camera.iter().all(|v| v.is_finite()) {
            return;
        }
        self.cameras.insert(path.to_path_buf(), (camera, now()));
        self.prune_cameras(now());
    }

    pub fn camera(&self, path: &Path) -> Option<[f32; 3]> {
        self.cameras.get(path).map(|(camera, _)| *camera)
    }

    /// The view the file at `path` was left in: drawn unless it was left raw.
    pub fn view(&self, path: &Path) -> View {
        match self.raw.contains_key(path) {
            true => View::Raw,
            false => View::Drawn,
        }
    }

    /// Keeps the view the file at `path` is shown in; raw, it is dated again.
    pub fn set_view(&mut self, path: &Path, view: View) {
        match view {
            View::Raw => {
                self.raw.insert(path.to_path_buf(), now());
                self.prune_raw(now());
            }
            View::Drawn => {
                self.raw.remove(path);
            }
        }
    }

    /// No more than `RECENT` recent ones, the latest kept as [`State::opened`] keeps them: a
    /// `state.json` written by hand, or by another program, may hold any number.
    fn prune_recent(&mut self) {
        self.recent.truncate(RECENT);
        let recent = &self.recent;
        self.opened_at.retain(|p, _| recent.contains(p));
    }

    /// As many files left raw as positions at most, none shown raw longer ago than `KEPT`, the
    /// oldest going first: one let go is simply drawn again.
    fn prune_raw(&mut self, now: u64) {
        let oldest = now.saturating_sub(KEPT.as_secs());
        self.raw.retain(|_, at| *at >= oldest);
        if self.raw.len() > POSITIONS {
            let mut by_age: Vec<(u64, PathBuf)> = self
                .raw
                .iter()
                .map(|(path, at)| (*at, path.clone()))
                .collect();
            by_age.sort();
            for (_, path) in by_age.iter().take(self.raw.len() - POSITIONS) {
                self.raw.remove(path);
            }
        }
    }

    /// As many cameras as positions at most, none older than `KEPT`, the oldest going first.
    fn prune_cameras(&mut self, now: u64) {
        let oldest = now.saturating_sub(KEPT.as_secs());
        self.cameras.retain(|_, (_, at)| *at >= oldest);
        if self.cameras.len() > POSITIONS {
            let mut by_age: Vec<(u64, PathBuf)> = self
                .cameras
                .iter()
                .map(|(path, (_, at))| (*at, path.clone()))
                .collect();
            by_age.sort();
            for (_, path) in by_age.iter().take(self.cameras.len() - POSITIONS) {
                self.cameras.remove(path);
            }
        }
    }

    /// No more than `POSITIONS` positions, none older than `KEPT`: those of files not read for
    /// long go, the oldest first. A position kept before they were dated counts as the oldest.
    fn prune_positions(&mut self, now: u64) {
        let oldest = now.saturating_sub(KEPT.as_secs());
        let at = |p: &PathBuf, dates: &HashMap<PathBuf, u64>| dates.get(p).copied().unwrap_or(0);
        let dates = &self.positioned_at;
        self.positions.retain(|p, _| at(p, dates) >= oldest);
        if self.positions.len() > POSITIONS {
            let mut by_age: Vec<(u64, PathBuf)> = self
                .positions
                .keys()
                .map(|p| (at(p, dates), p.clone()))
                .collect();
            by_age.sort();
            for (_, path) in by_age.iter().take(self.positions.len() - POSITIONS) {
                self.positions.remove(path);
            }
        }
        let positions = &self.positions;
        self.positioned_at.retain(|p, _| positions.contains_key(p));
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn folder() -> PathBuf {
    // Never the user's own from a test, which may open files in a window of GPUI's test platform.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("rature-state-{}", std::process::id()));
    }
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("rature")
}

/// Makes `folder` if it is not there, and leaves it to its owner alone, made by an earlier
/// version or not.
pub(crate) fn private_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let mode = std::fs::metadata(folder)?.permissions().mode();
    if mode & 0o077 != 0 {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode & 0o700))?;
    }
    Ok(())
}

/// FNV-1a: a name for a path that stays the same from one build to the next.
pub(crate) fn name(path: &Path) -> String {
    name_of(path.as_os_str().as_encoded_bytes())
}

/// [`name`] of any bytes.
pub(crate) fn name_of(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// The file as it was last marked read, if it ever was: as it is being written, if it is.
pub fn last_read(path: &Path) -> Option<String> {
    last_read_in(&folder(), path)
}

fn last_read_in(folder: &Path, path: &Path) -> Option<String> {
    let file = folder.join("read").join(name(path));
    if let Some(source) = unwritten().get(&file) {
        return Some(source.to_string());
    }
    std::fs::read_to_string(file).ok()
}

/// Each file renamed keeps its copy as it was last read, under its new path: "what changed"
/// still compares to it. Only the files `pairs` names: the copies are named after a path's hash,
/// which no folder's listing gives back.
pub fn read_moved(pairs: &[(PathBuf, PathBuf)]) {
    for (old, new) in pairs {
        if let Some(read) = last_read(old) {
            mark_read(new, &read);
        }
    }
}

/// Keeps `source` as the file at `path` was read, written off the main thread; `last_read` has
/// it at once.
pub fn mark_read(path: &Path, source: &str) {
    mark_read_in(folder(), path, source);
}

fn mark_read_in(folder: PathBuf, path: &Path, source: &str) {
    let read = folder.join("read");
    let file = read.join(name(path));
    let source: Arc<str> = source.into();
    unwritten().insert(file.clone(), source.clone());
    later(move || {
        let new = !file.exists();
        let written = private_folder(&folder)
            .and_then(|()| private_folder(&read))
            .and_then(|()| fsio::write_private(&file, source.as_bytes()));
        if let Err(error) = written {
            eprintln!("rature: cannot keep what was read: {error}");
        }
        // Written, or not writable: the disk has the last word, unless it was marked again.
        let mut unwritten = unwritten();
        if unwritten
            .get(&file)
            .is_some_and(|s| Arc::ptr_eq(s, &source))
        {
            unwritten.remove(&file);
        }
        drop(unwritten);
        // A file more: the oldest may go.
        if new {
            prune_read(&read, READ_FILES, KEPT, SystemTime::now());
        }
    });
}

/// Waits until what was asked to be kept is written (a few seconds at most): before quitting.
pub fn flush() {
    let (done, written) = mpsc::channel();
    later(move || {
        let _ = done.send(());
    });
    let _ = written.recv_timeout(Duration::from_secs(5));
}

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` on the thread that writes the state, after the jobs asked for before it; here, if
/// that thread cannot be had.
pub(crate) fn later(job: impl FnOnce() + Send + 'static) {
    static WRITER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (jobs, queue) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("rature-state".into())
            .spawn(move || {
                for job in queue {
                    job();
                }
            })
            .ok()
            .map(|_| jobs)
    });
    let job: Job = Box::new(job);
    let left = match writer {
        Some(jobs) => jobs.send(job).err().map(|failed| failed.0),
        None => Some(job),
    };
    if let Some(job) = left {
        job();
    }
}

/// The copies marked read and not yet written, by the file they go to.
fn unwritten() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Arc<str>>> {
    static UNWRITTEN: OnceLock<Mutex<HashMap<PathBuf, Arc<str>>>> = OnceLock::new();
    UNWRITTEN
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Lets go of the files of `read` marked longer than `kept` before `now`, then of the oldest
/// past the `most` latest; those kept are made their owner's alone, as an earlier version may
/// have left them readable by others.
fn prune_read(read: &Path, most: usize, kept: Duration, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(read) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            meta.is_file().then(|| {
                (
                    meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    entry.path(),
                )
            })
        })
        .collect();
    // The latest first.
    files.sort_by_key(|(marked, _)| std::cmp::Reverse(*marked));
    let oldest = now.checked_sub(kept).unwrap_or(SystemTime::UNIX_EPOCH);
    for (ix, (marked, path)) in files.iter().enumerate() {
        if ix >= most || *marked < oldest {
            let _ = std::fs::remove_file(path);
        } else if let Ok(meta) = std::fs::metadata(path)
            && meta.permissions().mode() & 0o077 != 0
        {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_has_one_name_and_two_paths_two() {
        assert_eq!(name(Path::new("/a/b.md")), name(Path::new("/a/b.md")));
        assert_ne!(name(Path::new("/a/b.md")), name(Path::new("/a/c.md")));
    }

    #[test]
    fn what_is_kept_of_a_file_follows_it_renamed_with_its_folder() {
        let p = PathBuf::from;
        let mut state = State::default();
        state.opened(Path::new("/n/specs/a.md"));
        state.opened(Path::new("/n/specs"));
        state.opened(Path::new("/n/other.md"));
        state.shown(Path::new("/n/specs/c.md"));
        state.set_position(Path::new("/n/specs/a.md"), (3, 1.5));
        state.set_camera(Path::new("/n/specs/b.canvas"), [1., 2., 1.]);
        let mut pairs = state.moved(Path::new("/n/specs"), Path::new("/n/design"));
        pairs.sort();
        assert_eq!(
            pairs,
            [
                (p("/n/specs"), p("/n/design")),
                (p("/n/specs/a.md"), p("/n/design/a.md")),
                (p("/n/specs/b.canvas"), p("/n/design/b.canvas")),
                (p("/n/specs/c.md"), p("/n/design/c.md")),
            ]
        );
        assert_eq!(
            state.shown,
            [
                p("/n/design/c.md"),
                p("/n/other.md"),
                p("/n/design"),
                p("/n/design/a.md")
            ]
        );
        assert_eq!(
            state.recent,
            [p("/n/other.md"), p("/n/design"), p("/n/design/a.md")]
        );
        assert!(state.opened_at.contains_key(Path::new("/n/design/a.md")));
        assert_eq!(
            state.positions.get(Path::new("/n/design/a.md")),
            Some(&(3, 1.5))
        );
        assert!(
            state
                .positioned_at
                .contains_key(Path::new("/n/design/a.md"))
        );
        assert_eq!(
            state.camera(Path::new("/n/design/b.canvas")),
            Some([1., 2., 1.])
        );
        assert!(state.positions.keys().all(|k| !k.starts_with("/n/specs")));
        state.forget(Path::new("/n/design"));
        assert_eq!(state.recent, [p("/n/other.md")]);
        assert_eq!(state.shown, [p("/n/other.md")]);
    }

    #[test]
    fn files_opened_inside_a_folder_stay_out_of_the_recent_ones() {
        let p = PathBuf::from;
        let mut state = State::default();
        // A folder opened, its first page and three of its files gone to from inside.
        state.opened(Path::new("/notes"));
        let mut show = |path: &str, opening| state.showing(Path::new(path), opening);
        show("/notes/README.md", Opening::Inside);
        show("/notes/a.md", Opening::Inside);
        show("/notes/specs/b.md", Opening::Inside);
        show("/notes/c.md", Opening::Inside);
        assert_eq!(state.recent, [p("/notes")]);
        assert_eq!(state.opened_at.len(), 1);
        // A file opened at the top goes in, before the folder.
        state.showing(Path::new("/notes/specs/b.md"), Opening::Top);
        assert_eq!(state.recent, [p("/notes/specs/b.md"), p("/notes")]);
        // Read again from inside, the folder stays where it is.
        state.showing(Path::new("/notes/a.md"), Opening::Inside);
        assert_eq!(state.recent, [p("/notes/specs/b.md"), p("/notes")]);
        // `f` still has the files read last first.
        assert_eq!(
            state.read_last(),
            [
                p("/notes/a.md"),
                p("/notes/specs/b.md"),
                p("/notes/c.md"),
                p("/notes/README.md"),
                p("/notes"),
            ]
        );
        // A folder opened at the top since, with no page in it, is what was read last: a draft's
        // save dialog opens there.
        state.opened(Path::new("/other"));
        assert_eq!(state.read_last()[0], p("/other"));
    }

    #[test]
    fn the_files_shown_are_bounded_and_an_older_state_still_ranks_by_its_recent_ones() {
        let mut state = State::default();
        for ix in 0..SHOWN + 10 {
            state.shown(&PathBuf::from(format!("/{ix}.md")));
        }
        assert_eq!(state.shown.len(), SHOWN);
        assert_eq!(state.shown[0], PathBuf::from(format!("/{}.md", SHOWN + 9)));
        // Kept before the files shown were: its recent ones, files read inside a folder among
        // them, are left as they are, and rank after what was shown since.
        let mut old: State =
            serde_json::from_str(r#"{"positions":{},"recent":["/n/a.md","/n","/n/b.md"]}"#)
                .unwrap();
        assert!(old.shown.is_empty());
        old.shown(Path::new("/n/b.md"));
        assert_eq!(
            old.read_last(),
            [
                PathBuf::from("/n/b.md"),
                PathBuf::from("/n/a.md"),
                PathBuf::from("/n")
            ]
        );
        assert_eq!(old.recent.len(), 3);
    }

    #[test]
    fn the_recent_ones_read_from_the_state_are_bounded_the_latest_kept() {
        let paths: Vec<String> = (0..RECENT + 10).map(|ix| format!("/{ix}.md")).collect();
        let text = serde_json::json!({ "positions": {}, "recent": paths }).to_string();
        let mut state: State = serde_json::from_str(&text).unwrap();
        state.prune_recent();
        assert_eq!(state.recent.len(), RECENT);
        assert_eq!(state.recent[0], PathBuf::from("/0.md"));
        assert_eq!(
            state.recent[RECENT - 1],
            PathBuf::from(format!("/{}.md", RECENT - 1))
        );
    }

    #[test]
    fn a_state_json_with_too_many_recent_ones_loads_with_the_latest_only() {
        let folder =
            std::env::temp_dir().join(format!("rature-state-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let paths: Vec<String> = (0..RECENT + 10).map(|ix| format!("/{ix}.md")).collect();
        let text = serde_json::json!({ "positions": {}, "recent": paths }).to_string();
        std::fs::write(folder.join("state.json"), text).unwrap();
        let state = State::load_from(&folder);
        assert_eq!(state.recent.len(), RECENT);
        assert_eq!(state.recent[0], PathBuf::from("/0.md"));
        assert_eq!(
            state.recent[RECENT - 1],
            PathBuf::from(format!("/{}.md", RECENT - 1))
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_file_opened_again_moves_to_the_top_once() {
        let mut state = State::default();
        state.opened(Path::new("/a.md"));
        state.opened(Path::new("/b.md"));
        state.opened(Path::new("/a.md"));
        assert_eq!(
            state.recent,
            [PathBuf::from("/a.md"), PathBuf::from("/b.md")]
        );
    }

    #[test]
    fn positions_are_bounded_and_the_oldest_go() {
        let mut state = State::default();
        let day = 24 * 60 * 60;
        let now = 1000 * day;
        for ix in 0..POSITIONS + 10 {
            let path = PathBuf::from(format!("/{ix}.md"));
            state.positions.insert(path.clone(), (ix, 0.));
            state.positioned_at.insert(path, now - ix as u64);
        }
        // Undated, from an earlier version: the oldest of all.
        state.positions.insert("/old.md".into(), (0, 0.));
        state.prune_positions(now);
        assert_eq!(state.positions.len(), POSITIONS);
        assert!(state.positions.contains_key(Path::new("/0.md")));
        assert!(!state.positions.contains_key(Path::new("/old.md")));
        assert!(
            !state
                .positions
                .contains_key(&PathBuf::from(format!("/{}.md", POSITIONS + 9)))
        );
        assert_eq!(state.positioned_at.len(), POSITIONS);

        // Not read for longer than kept: gone, however few they are.
        let mut state = State::default();
        state.positions.insert("/stale.md".into(), (1, 0.));
        state
            .positioned_at
            .insert("/stale.md".into(), now - 100 * day);
        state.positions.insert("/fresh.md".into(), (1, 0.));
        state.positioned_at.insert("/fresh.md".into(), now - day);
        state.prune_positions(now);
        assert_eq!(state.positions.len(), 1);
        assert!(state.positions.contains_key(Path::new("/fresh.md")));
    }

    #[test]
    fn cameras_are_kept_per_canvas_bounded_and_the_oldest_go() {
        let mut state = State::default();
        state.set_camera(Path::new("/a.canvas"), [1., 2., 0.5]);
        assert_eq!(state.camera(Path::new("/a.canvas")), Some([1., 2., 0.5]));
        assert_eq!(state.camera(Path::new("/b.canvas")), None);
        // Not kept at infinity: written `null`, the state would not be read again.
        state.set_camera(Path::new("/a.canvas"), [f32::INFINITY, 2., 0.5]);
        state.set_camera(Path::new("/c.canvas"), [0., f32::NAN, 1.]);
        assert_eq!(state.camera(Path::new("/a.canvas")), Some([1., 2., 0.5]));
        assert_eq!(state.camera(Path::new("/c.canvas")), None);
        let written = serde_json::to_string(&state).unwrap();
        assert!(serde_json::from_str::<State>(&written).is_ok(), "{written}");
        let day = 24 * 60 * 60;
        let now = 1000 * day;
        let mut state = State::default();
        for ix in 0..POSITIONS + 5 {
            let path = PathBuf::from(format!("/{ix}.canvas"));
            state.cameras.insert(path, ([0., 0., 1.], now - ix as u64));
        }
        state
            .cameras
            .insert("/stale.canvas".into(), ([0., 0., 1.], now - 100 * day));
        state.prune_cameras(now);
        assert_eq!(state.cameras.len(), POSITIONS);
        assert!(state.cameras.contains_key(Path::new("/0.canvas")));
        assert!(!state.cameras.contains_key(Path::new("/stale.canvas")));
        assert!(
            !state
                .cameras
                .contains_key(&PathBuf::from(format!("/{}.canvas", POSITIONS + 4)))
        );
        // A state written before cameras were kept reads without them.
        let old: State = serde_json::from_str(r#"{"positions":{},"recent":[]}"#).unwrap();
        assert!(old.cameras.is_empty());
    }

    #[test]
    fn the_view_chosen_is_kept_per_file_and_found_again_when_it_opens() {
        let (a, b) = (Path::new("/n/a.json"), Path::new("/n/b.md"));
        let mut state = State::default();
        assert_eq!(state.view(a), View::Drawn);
        state.set_view(a, View::Raw);
        state.set_position(b, (2, 0.));
        // Kept as `save` writes it, read again as the next run's `load` reads it.
        let written = serde_json::to_string(&state).unwrap();
        let mut again: State = serde_json::from_str(&written).unwrap();
        assert_eq!(again.view(a), View::Raw);
        assert_eq!(again.view(b), View::Drawn);
        // Renamed with its folder, it is still raw there.
        again.moved(Path::new("/n"), Path::new("/m"));
        assert_eq!(again.view(Path::new("/m/a.json")), View::Raw);
        assert_eq!(again.view(a), View::Drawn);
        // Drawn again, it is no more kept.
        again.set_view(Path::new("/m/a.json"), View::Drawn);
        assert!(again.raw.is_empty());
        // A state written before views were kept reads every file drawn.
        let old: State = serde_json::from_str(r#"{"positions":{},"recent":[]}"#).unwrap();
        assert_eq!(old.view(a), View::Drawn);
        // Bounded as positions are, the oldest going first, none kept longer than they are.
        let day = 24 * 60 * 60;
        let now = 1000 * day;
        let mut state = State::default();
        for ix in 0..POSITIONS + 5 {
            state
                .raw
                .insert(PathBuf::from(format!("/{ix}.md")), now - ix as u64);
        }
        state.raw.insert("/stale.md".into(), now - 100 * day);
        state.prune_raw(now);
        assert_eq!(state.raw.len(), POSITIONS);
        assert_eq!(state.view(Path::new("/0.md")), View::Raw);
        assert_eq!(state.view(Path::new("/stale.md")), View::Drawn);
    }

    #[test]
    fn a_copy_marked_read_is_had_at_once_and_written_in_the_order_asked() {
        let folder =
            std::env::temp_dir().join(format!("rature-state-marked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = Path::new("/notes/a.md");
        mark_read_in(folder.clone(), path, "one");
        mark_read_in(folder.clone(), path, "two");
        // At once, written or not: the latest.
        assert_eq!(last_read_in(&folder, path).as_deref(), Some("two"));
        flush();
        // Written in the order asked: the latest is the one kept, and nothing waits any more.
        let file = folder.join("read").join(name(path));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        assert!(!unwritten().contains_key(&file));
        assert_eq!(last_read_in(&folder, path).as_deref(), Some("two"));
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn copies_read_long_ago_or_past_the_most_go_and_the_rest_are_private() {
        let read = std::env::temp_dir().join(format!("rature-state-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&read);
        private_folder(&read).unwrap();
        assert_eq!(
            std::fs::metadata(&read).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let now = SystemTime::now();
        let day = Duration::from_secs(24 * 60 * 60);
        for (name, age) in [("a", 1), ("b", 2), ("c", 3), ("d", 200)] {
            let path = read.join(name);
            std::fs::write(&path, name).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(now - day * age)
                .unwrap();
        }
        prune_read(&read, 2, KEPT, now);
        let mut left: Vec<String> = std::fs::read_dir(&read)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["a", "b"]);
        for name in left {
            let mode = std::fs::metadata(read.join(name))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(read).unwrap();
    }
}
