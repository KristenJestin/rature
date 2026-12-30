//! The comments on Markdown notes, kept beside them and never in them, free of GPUI: threads on a
//! passage (`passage`), their messages, the drafts not sent yet, and what was resolved.
//!
//! They are in `$XDG_STATE_HOME/rature/comments` (the folder 0700, its files 0600): one file per
//! note, named after the note's path, links followed, which is written in it; `pictures/`, the
//! authors' pictures, copied there as the originals may go. Every change is made on what the disk
//! holds, under one lock for the folder, and written whole: the window and another program answer
//! at once and lose nothing. A file that cannot be read is left as it is and said, never written
//! over. Nothing goes by age nor number: the comments of a note deleted stay, to be attached to
//! another.
//!
//! It reads and writes the disk, and may wait for the lock: never on the main thread.

use std::fs;
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::fsio::{self, Lock};
use crate::passage::Passage;
use crate::{canvas_files, files, state};

/// The version of the format. Any change of it, a field added too, takes another one: a Rature
/// that does not know the field would write the file without it.
const VERSION: u32 = 1;
/// How long a change waits for another process writing comments.
const PATIENCE: Duration = Duration::from_secs(5);

/// Where a message was written, or a thread resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Origin {
    Window,
    CommandLine,
}

/// Who wrote a message, or resolved a thread, as shown: a label, not a proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub name: String,
    /// Their picture, by the name [`Store::keep_picture`] gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    pub origin: Origin,
}

/// A message of a thread. Dates are in milliseconds since the epoch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub by: Author,
    /// Light Markdown, as it was typed.
    pub text: String,
    pub written: u64,
    /// When it was sent: none, it is a draft.
    pub sent: Option<u64>,
    /// Whether the user has seen it: always, one of the window's.
    pub seen: bool,
}

/// A thread resolved, or opened again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub resolved: bool,
    pub by: Author,
    pub at: u64,
}

/// The messages on a passage: those sent, in the order they were, then the drafts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub passage: Passage,
    pub messages: Vec<Message>,
    /// Each time it was resolved or opened again, the latest last.
    pub turns: Vec<Turn>,
}

/// The comments of a note, as their file holds them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comments {
    version: u32,
    /// The note, links followed.
    pub note: PathBuf,
    pub threads: Vec<Thread>,
}

/// The drafts [`Store::send`] sends.
#[derive(Clone, Copy, Debug)]
pub enum Drafts<'a> {
    One(&'a str),
    All,
}

/// A message sent, and its thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub thread: String,
    pub message: String,
}

/// The comments of every note.
#[derive(Debug, Default)]
pub struct Kept {
    pub notes: Vec<Comments>,
    /// The files that cannot be read, and why.
    pub unread: Vec<(PathBuf, io::Error)>,
}

/// The folder the comments are kept in.
#[derive(Clone, Debug)]
pub struct Store {
    folder: PathBuf,
}

impl Thread {
    pub fn is_resolved(&self) -> bool {
        self.turns.last().is_some_and(|turn| turn.resolved)
    }

    /// Adds `message`, sent, before the drafts.
    fn receive(&mut self, message: Message) {
        let drafts = self.messages.iter().position(|m| m.sent.is_none());
        let at = drafts.unwrap_or(self.messages.len());
        self.messages.insert(at, message);
    }

    fn add(&mut self, message: Message) {
        match message.sent {
            Some(_) => self.receive(message),
            None => self.messages.push(message),
        }
    }
}

impl Comments {
    fn none(note: &Path) -> Self {
        Self {
            version: VERSION,
            note: note.to_path_buf(),
            threads: Vec::new(),
        }
    }

    fn read(bytes: &[u8]) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Versioned {
            version: u32,
        }
        let said = |error: serde_json::Error| error.to_string();
        // Known before the rest is read: another version may hold anything.
        let Versioned { version } = serde_json::from_slice(bytes).map_err(said)?;
        if version != VERSION {
            return Err(format!("their format is version {version}, not {VERSION}"));
        }
        serde_json::from_slice(bytes).map_err(said)
    }

    /// Whether the note is no more there: deleted, or moved by another program.
    pub fn is_without_note(&self) -> bool {
        use io::ErrorKind::{NotADirectory, NotFound};
        let there = fs::metadata(&self.note).map_err(|error| error.kind());
        matches!(there, Err(NotFound | NotADirectory))
    }

    fn thread(&mut self, id: &str) -> io::Result<&mut Thread> {
        self.threads
            .iter_mut()
            .find(|thread| thread.id == id)
            .ok_or_else(|| missing("thread", id))
    }

    /// The draft `id`: an error for a message sent, which is never changed.
    fn draft(&mut self, id: &str) -> io::Result<&mut Message> {
        let message = self
            .threads
            .iter_mut()
            .flat_map(|thread| thread.messages.iter_mut())
            .find(|message| message.id == id)
            .ok_or_else(|| missing("message", id))?;
        match message.sent {
            None => Ok(message),
            Some(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the message is sent, and is no more changed",
            )),
        }
    }
}

fn missing(what: &str, id: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("there is no {what} {id}"))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// An id no thread nor message has, whatever process makes one at the same moment: each
/// `RandomState` has keys of its own, from the system's chance.
fn new_id() -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    hasher.write_u64(now());
    format!("{:016x}", hasher.finish())
}

fn new_message(by: Author, text: &str, draft: bool) -> Message {
    let written = now();
    Message {
        id: new_id(),
        seen: by.origin == Origin::Window,
        by,
        text: text.to_string(),
        written,
        sent: (!draft).then_some(written),
    }
}

/// The note at `path`, its links followed: one note has one set of comments. Gone, by its name in
/// its folder.
fn followed(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| named(path))
}

/// What is named `path`, the links to its folder followed, but not itself one: a link renamed
/// moves no note.
fn named(path: &Path) -> PathBuf {
    let folder = path.parent().map(fs::canonicalize);
    match (folder, path.file_name()) {
        (Some(Ok(folder)), Some(name)) => folder.join(name),
        _ => path.to_path_buf(),
    }
}

/// The comments of what was renamed from `from` to `to`, a note or a folder, follow it, off the
/// main thread, on the one that writes the state.
pub fn moved(from: &Path, to: &Path) {
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    state::later(move || {
        if let Err(error) = Store::open().moved(&from, &to) {
            eprintln!("rature: comments did not follow a renamed file: {error}");
        }
    });
}

impl Store {
    /// The user's own.
    pub fn open() -> Self {
        Self::at(state::folder().join("comments"))
    }

    pub(crate) fn at(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// The folder they are kept in, made if it is not there yet.
    pub fn make_folder(&self) -> io::Result<PathBuf> {
        state::private_folder(&self.folder)?;
        Ok(self.folder.clone())
    }

    fn file(&self, note: &Path) -> PathBuf {
        self.folder.join(format!("{}.json", state::name(note)))
    }

    /// Taken for the time of a change, whatever the notes it is on.
    fn lock(&self) -> io::Result<Lock> {
        state::private_folder(&self.folder)?;
        Lock::take(&self.folder.join(".lock"), PATIENCE)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "another program is writing comments",
            )
        })
    }

    /// The comments of `note`: none when it has no file here.
    pub fn read(&self, note: &Path) -> io::Result<Comments> {
        self.load(&followed(note))
    }

    /// Whether `note` has comments kept, readable or not.
    // The command line's (#305); the window reads them.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn has(&self, note: &Path) -> bool {
        self.file(&followed(note)).exists()
    }

    /// [`Store::read`] of a note whose links are followed.
    fn load(&self, note: &Path) -> io::Result<Comments> {
        let file = self.file(note);
        let comments = match self.load_file(&file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Comments::none(note));
            }
            read => read?,
        };
        if comments.note != note {
            return Err(unreadable(&file, "they are of another note"));
        }
        Ok(comments)
    }

    fn load_file(&self, file: &Path) -> io::Result<Comments> {
        let bytes = fsio::read_regular(file, u64::MAX - 1)?;
        Comments::read(&bytes).map_err(|why| unreadable(file, &why))
    }

    /// Writes `comments` whole; a file with no thread left goes.
    fn keep(&self, comments: &Comments) -> io::Result<()> {
        let file = self.file(&comments.note);
        if !comments.threads.is_empty() {
            return fsio::write_private(&file, &serde_json::to_vec_pretty(comments)?);
        }
        match fs::remove_file(file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }

    /// Changes the comments of `note` as the disk holds them. Nothing is written when `edit`
    /// fails, or changes nothing.
    fn change<T>(
        &self,
        note: &Path,
        edit: impl FnOnce(&mut Comments) -> io::Result<T>,
    ) -> io::Result<T> {
        let note = followed(note);
        let _lock = self.lock()?;
        let before = self.load(&note)?;
        let mut comments = before.clone();
        let done = edit(&mut comments)?;
        if comments != before {
            self.keep(&comments)?;
        }
        Ok(done)
    }

    /// A new thread on `passage` of `note`, its first message `text`, sent at once unless it is a
    /// `draft`.
    pub fn comment(
        &self,
        note: &Path,
        passage: Passage,
        by: Author,
        text: &str,
        draft: bool,
    ) -> io::Result<Sent> {
        let message = new_message(by, text, draft);
        let made = Sent {
            thread: new_id(),
            message: message.id.clone(),
        };
        let thread = Thread {
            id: made.thread.clone(),
            passage,
            messages: vec![message],
            turns: Vec::new(),
        };
        self.change(note, |comments| {
            comments.threads.push(thread);
            Ok(made)
        })
    }

    /// An answer in `thread`, sent at once unless it is a `draft`: the message's id.
    pub fn answer(
        &self,
        note: &Path,
        thread: &str,
        by: Author,
        text: &str,
        draft: bool,
    ) -> io::Result<String> {
        self.change(note, |comments| {
            let message = new_message(by, text, draft);
            let id = message.id.clone();
            comments.thread(thread)?.add(message);
            Ok(id)
        })
    }

    /// Gives the draft `message` the text `text`.
    pub fn rewrite(&self, note: &Path, message: &str, text: &str) -> io::Result<()> {
        self.change(note, |comments| {
            let draft = comments.draft(message)?;
            if draft.text != text {
                draft.text = text.to_string();
                draft.written = now();
            }
            Ok(())
        })
    }

    /// Deletes the draft `message`, and its thread when it holds nothing else.
    pub fn discard(&self, note: &Path, message: &str) -> io::Result<()> {
        self.change(note, |comments| {
            comments.draft(message)?;
            for thread in &mut comments.threads {
                thread.messages.retain(|m| m.id != message);
            }
            comments.threads.retain(|t| !t.messages.is_empty());
            Ok(())
        })
    }

    /// Sends `drafts` of `note`, all of them or none, signed `by` whoever sends them: what was
    /// sent, nothing when there is no draft.
    pub fn send(&self, note: &Path, drafts: Drafts<'_>, by: &Author) -> io::Result<Vec<Sent>> {
        self.change(note, |comments| {
            if let Drafts::One(id) = drafts {
                comments.draft(id)?;
            }
            let at = now();
            let mut done = Vec::new();
            for thread in &mut comments.threads {
                let chosen = |message: &Message| match drafts {
                    Drafts::One(id) => message.id == id,
                    Drafts::All => message.sent.is_none(),
                };
                let (sent, others): (Vec<_>, Vec<_>) = std::mem::take(&mut thread.messages)
                    .into_iter()
                    .partition(chosen);
                thread.messages = others;
                for message in sent {
                    done.push(Sent {
                        thread: thread.id.clone(),
                        message: message.id.clone(),
                    });
                    thread.receive(Message {
                        by: by.clone(),
                        sent: Some(at),
                        ..message
                    });
                }
            }
            Ok(done)
        })
    }

    /// Resolves `thread`, or opens it again. False when it was so already: nothing is written.
    pub fn resolve(
        &self,
        note: &Path,
        thread: &str,
        resolved: bool,
        by: Author,
    ) -> io::Result<bool> {
        self.change(note, |comments| {
            let thread = comments.thread(thread)?;
            let turns = thread.is_resolved() != resolved;
            if turns {
                thread.turns.push(Turn {
                    resolved,
                    by,
                    at: now(),
                });
            }
            Ok(turns)
        })
    }

    /// Deletes `thread` with all its messages.
    pub fn delete(&self, note: &Path, thread: &str) -> io::Result<()> {
        self.change(note, |comments| {
            comments.thread(thread)?;
            comments.threads.retain(|t| t.id != thread);
            Ok(())
        })
    }

    /// The user has seen `messages`. One deleted meanwhile is no matter.
    pub fn see(&self, note: &Path, messages: &[&str]) -> io::Result<()> {
        self.change(note, |comments| {
            for thread in &mut comments.threads {
                for message in &mut thread.messages {
                    message.seen |= messages.contains(&message.id.as_str());
                }
            }
            Ok(())
        })
    }

    /// The comments of every note, those of the notes no more there included
    /// ([`Comments::is_without_note`]), by path.
    pub fn all(&self) -> io::Result<Kept> {
        let mut kept = Kept::default();
        let entries = match fs::read_dir(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(kept),
            entries => entries?,
        };
        for entry in entries {
            let file = entry?.path();
            // The lock, the pictures, and a write's temporary file (`fsio`).
            if file.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            match self.load_file(&file) {
                Ok(comments) => kept.notes.push(comments),
                // Its last thread was deleted since the folder was listed.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => kept.unread.push((file, error)),
            }
        }
        kept.notes
            .sort_by_cached_key(|comments| comments.note.clone());
        Ok(kept)
    }

    /// Gives the comments of `from`, there or not, to the file `to`, after those it has.
    pub fn attach(&self, from: &Path, to: &Path) -> io::Result<()> {
        let from = followed(from);
        if !self.file(&from).exists() {
            return Ok(());
        }
        fsio::regular(to)?;
        let _lock = self.lock()?;
        self.carry(&from, &followed(to))
    }

    /// The comments of `from`, and of the notes in it when it is a folder, follow it to `to`.
    fn moved(&self, from: &Path, to: &Path) -> io::Result<()> {
        if !self.folder.exists() {
            return Ok(());
        }
        let (from, to) = (named(from), named(to));
        let _lock = self.lock()?;
        let mut failed = None;
        for comments in self.all()?.notes {
            if let Some(new) = files::moved(&comments.note, &from, &to)
                && let Err(error) = self.carry(&comments.note, &new)
            {
                // The others follow all the same.
                failed = failed.or(Some(error));
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Puts the threads of `from` after those of `to`, under the lock. They are written there
    /// before they are taken from here: stopped in between, they are in both, never in none.
    fn carry(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut left = self.load(from)?;
        if from == to || left.threads.is_empty() {
            return Ok(());
        }
        let mut there = self.load(to)?;
        left.threads
            .retain(|thread| there.threads.iter().all(|other| other.id != thread.id));
        there.threads.append(&mut left.threads);
        self.keep(&there)?;
        self.keep(&Comments::none(from))
    }

    /// Copies the picture at `path`, an author's or the user's own, and gives the name it is kept
    /// under; the same one, copied again, is the same file. Refused with why, as a page's images
    /// are, by its content ([`canvas_files::picture_read`]).
    pub fn keep_picture(&self, path: &Path) -> io::Result<String> {
        let (bytes, _) = canvas_files::picture_read(path)?;
        let _lock = self.lock()?;
        let folder = self.folder.join("pictures");
        state::private_folder(&folder)?;
        let hash = state::name_of(&bytes);
        let mut name = hash.clone();
        let mut others = 0;
        loop {
            let file = folder.join(&name);
            match fs::read(&file) {
                Ok(there) if there == bytes => return Ok(name),
                // Another picture of the same hash.
                Ok(_) => {
                    others += 1;
                    name = format!("{hash}-{others}");
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fsio::write_private(&file, &bytes)?;
                    return Ok(name);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Where the picture kept as `name` is. None for a name [`Store::keep_picture`] never gives:
    /// it leads out of the folder nowhere.
    pub fn picture(&self, name: &str) -> Option<PathBuf> {
        let plain = |byte: u8| byte.is_ascii_hexdigit() || byte == b'-';
        let known = !name.is_empty() && name.bytes().all(plain);
        known.then(|| self.folder.join("pictures").join(name))
    }
}

fn unreadable(file: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "the comments in {} cannot be read, and are left as they are: {why}",
            file.display()
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    use crate::image_kind::samples;
    use crate::passage::Reading;

    const NOTE: &str = "\
# Rain gauge

The gauge stands behind the **old shed**, see [the plan](plan.md) of March.

It is emptied every morning.

- wash the funnel
- write the level down

| station | rain |
|---|---|
| north | 12 mm |
";

    /// A folder of its own for each test, removed at its end: the notes, and the comments in a
    /// state of their own (never the user's).
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("rature-comments-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("notes")).unwrap();
            let path = fs::canonicalize(path).unwrap();
            fs::write(path.join("notes/a.md"), NOTE).unwrap();
            Self(path)
        }

        fn note(&self) -> PathBuf {
            self.0.join("notes/a.md")
        }

        fn store(&self) -> Store {
            Store::at(self.0.join("state/comments"))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn on(words: &str) -> Passage {
        let start = NOTE.find(words).unwrap();
        let passage = Reading::of(NOTE).passage(start..start + words.len());
        passage.unwrap()
    }

    fn by(name: &str, origin: Origin) -> Author {
        Author {
            name: name.into(),
            picture: None,
            origin,
        }
    }

    /// The user, from the window.
    fn ada() -> Author {
        by("Ada", Origin::Window)
    }

    /// Another program, by the command line.
    fn robin() -> Author {
        by("Robin", Origin::CommandLine)
    }

    /// The texts of the messages of the note's threads, each with whether it is sent.
    fn texts(store: &Store, note: &Path) -> Vec<(String, bool)> {
        let threads = store.read(note).unwrap().threads;
        let messages = threads.into_iter().flat_map(|thread| thread.messages);
        messages.map(|m| (m.text, m.sent.is_some())).collect()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_thread_is_made_written_and_read_again_wherever_its_words_are() {
        let folder = Folder::new("made");
        let note = folder.note();
        let places = [
            ("behind the", "behind the"),
            ("old shed**, see [the plan", "old shed, see the plan"),
            ("March.\n\nIt is", "March.\nIt is"),
            ("the funnel", "the funnel"),
            ("12 mm", "12 mm"),
        ];
        let (store, text) = (folder.store(), "*Why* here?\nSay it.");
        for (written, _) in places {
            let made = store.comment(&note, on(written), ada(), text, false);
            made.unwrap();
        }
        let kept = folder.store().read(&note).unwrap();
        assert_eq!(kept.note, note);
        assert_eq!(kept.threads.len(), places.len());
        let reading = Reading::of(NOTE);
        for (thread, (written, read)) in kept.threads.iter().zip(places) {
            assert_eq!(thread.passage.words, read);
            let place = reading.find(&thread.passage).unwrap();
            assert_eq!(&NOTE[place], written);
            assert!(!thread.is_resolved());
            let [message] = thread.messages.as_slice() else {
                panic!("{:?}", thread.messages);
            };
            assert_eq!(message.text, text);
            assert_eq!(message.by, ada());
            assert_eq!(message.sent, Some(message.written));
            assert!(message.seen, "the user's own");
        }
        // One note, one set of comments, by a link too.
        let link = folder.0.join("link.md");
        std::os::unix::fs::symlink(&note, &link).unwrap();
        assert_eq!(folder.store().read(&link).unwrap(), kept);
    }

    #[test]
    fn the_note_keeps_its_bytes_through_every_operation() {
        let folder = Folder::new("bytes");
        let (store, note) = (folder.store(), folder.note());
        let same = |after: &str| {
            assert_eq!(fs::read_to_string(&note).unwrap(), NOTE, "{after}");
            // Nor is anything written beside it.
            let beside = fs::read_dir(folder.0.join("notes")).unwrap();
            assert_eq!(beside.count(), 1, "{after}");
        };
        let made = store.comment(&note, on("every morning"), ada(), "One", true);
        let made = made.unwrap();
        same("comment");
        store.rewrite(&note, &made.message, "Two").unwrap();
        same("rewrite");
        store.send(&note, Drafts::All, &ada()).unwrap();
        same("send");
        let answer = store.answer(&note, &made.thread, robin(), "Three", false);
        let answer = answer.unwrap();
        same("answer");
        store.see(&note, &[&answer]).unwrap();
        same("see");
        let draft = store.answer(&note, &made.thread, ada(), "Four", true);
        store.discard(&note, &draft.unwrap()).unwrap();
        same("discard");
        store.resolve(&note, &made.thread, true, ada()).unwrap();
        same("resolve");
        store.resolve(&note, &made.thread, false, ada()).unwrap();
        same("open again");
        store.delete(&note, &made.thread).unwrap();
        same("delete");
        assert!(!store.has(&note), "no thread is left");
    }

    #[test]
    fn drafts_survive_a_restart_and_are_changed_deleted_and_sent() {
        let folder = Folder::new("drafts");
        let note = folder.note();
        let draft = |words: &str, text: &str| {
            let made = folder.store().comment(&note, on(words), ada(), text, true);
            made.unwrap()
        };
        let first = draft("every morning", "One");
        let second = draft("the funnel", "Two");
        let third = draft("12 mm", "Three");
        // Each `store()` starts from the disk, as Rature started again does.
        let store = folder.store();
        store.rewrite(&note, &first.message, "Better").unwrap();
        store.discard(&note, &third.message).unwrap();
        let now = |expected: &[(&str, bool)]| {
            let expected: Vec<(String, bool)> = expected
                .iter()
                .map(|(text, sent)| (text.to_string(), *sent))
                .collect();
            assert_eq!(texts(&folder.store(), &note), expected);
        };
        // Its thread held nothing else: it goes with it.
        now(&[("Better", false), ("Two", false)]);
        // One alone, signed as it is sent.
        let signed = by("Ada L.", Origin::Window);
        let one = Drafts::One(&second.message);
        assert_eq!(
            store.send(&note, one, &signed).unwrap(),
            std::slice::from_ref(&second)
        );
        now(&[("Better", false), ("Two", true)]);
        let sent = store.read(&note).unwrap().threads[1].messages[0].clone();
        assert_eq!(sent.by, signed);
        // Sent, it is no more changed, deleted, nor sent again.
        assert!(store.rewrite(&note, &second.message, "Late").is_err());
        assert!(store.discard(&note, &second.message).is_err());
        assert!(store.send(&note, one, &signed).is_err());
        // An answer drafted, then another program's: the one sent comes first.
        let answer = store.answer(&note, &second.thread, ada(), "Mine", true);
        let answer = answer.unwrap();
        let theirs = store.answer(&note, &second.thread, robin(), "Theirs", false);
        let theirs = theirs.unwrap();
        now(&[
            ("Better", false),
            ("Two", true),
            ("Theirs", true),
            ("Mine", false),
        ]);
        let unseen = |store: &Store| -> Vec<String> {
            let threads = store.read(&note).unwrap().threads;
            let messages = threads.into_iter().flat_map(|thread| thread.messages);
            messages.filter(|m| !m.seen).map(|m| m.id).collect()
        };
        assert_eq!(unseen(&store), std::slice::from_ref(&theirs));
        store.see(&note, &[&theirs]).unwrap();
        assert!(unseen(&store).is_empty());
        // All those left, in one operation.
        let sent = store.send(&note, Drafts::All, &ada()).unwrap();
        let both = [
            first,
            Sent {
                thread: second.thread,
                message: answer,
            },
        ];
        assert_eq!(sent, both);
        now(&[
            ("Better", true),
            ("Two", true),
            ("Theirs", true),
            ("Mine", true),
        ]);
        let again = store.send(&note, Drafts::All, &ada()).unwrap();
        assert!(again.is_empty(), "no draft is left");
    }

    #[test]
    fn a_thread_is_resolved_opened_again_and_deleted() {
        let folder = Folder::new("resolved");
        let (store, note) = (folder.store(), folder.note());
        let comment = |words: &str| {
            let made = store.comment(&note, on(words), ada(), "Why?", false);
            made.unwrap().thread
        };
        let (kept, gone) = (comment("every morning"), comment("the funnel"));
        let draft = store.answer(&note, &kept, ada(), "Later", true).unwrap();
        assert!(store.resolve(&note, &kept, true, robin()).unwrap());
        // At once, the drafts left as they are; and once.
        assert!(!store.resolve(&note, &kept, true, ada()).unwrap());
        let thread = store.read(&note).unwrap().threads[0].clone();
        assert!(thread.is_resolved());
        assert_eq!(thread.turns.len(), 1);
        assert_eq!(thread.turns[0].by, robin());
        assert!(thread.turns[0].at >= thread.messages[0].written);
        assert_eq!(thread.messages[1].id, draft);
        assert_eq!(thread.messages[1].sent, None);
        assert!(store.resolve(&note, &kept, false, ada()).unwrap());
        let thread = store.read(&note).unwrap().threads[0].clone();
        assert!(!thread.is_resolved());
        assert_eq!(thread.turns[1].by, ada());
        store.delete(&note, &gone).unwrap();
        let left = store.read(&note).unwrap().threads;
        assert_eq!(left, [thread]);
        let error = store.delete(&note, &gone).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    /// Set in the processes the test below starts: who they answer as, the folder, the thread.
    const WRITER: &str = "RATURE_TEST_COMMENTS_WRITER";
    const FOLDER: &str = "RATURE_TEST_COMMENTS_FOLDER";
    const THREAD: &str = "RATURE_TEST_COMMENTS_THREAD";
    const ANSWERS: usize = 60;

    /// Two processes (this test binary, started again on this test alone) answer in the same
    /// thread at once, each answer a change of its own: none is lost.
    #[test]
    fn two_processes_answering_at_once_lose_nothing() {
        if let Ok(writer) = std::env::var(WRITER) {
            let folder = PathBuf::from(std::env::var_os(FOLDER).unwrap());
            let thread = std::env::var(THREAD).unwrap();
            let store = Store::at(folder.join("state/comments"));
            let note = folder.join("notes/a.md");
            for answer in 0..ANSWERS {
                let text = format!("{writer}{answer}");
                loop {
                    match store.answer(&note, &thread, robin(), &text, false) {
                        Ok(_) => break,
                        // The other one had the lock all along.
                        Err(error) if error.kind() == io::ErrorKind::TimedOut => {}
                        Err(error) => panic!("{error}"),
                    }
                }
            }
            return;
        }
        let folder = Folder::new("processes");
        let (store, note) = (folder.store(), folder.note());
        let made = store.comment(&note, on("every morning"), ada(), "Why?", false);
        let thread = made.unwrap().thread;
        let test = format!(
            "{}::two_processes_answering_at_once_lose_nothing",
            module_path!().split_once("::").unwrap().1
        );
        let writers: Vec<_> = ["p", "q"]
            .into_iter()
            .map(|name| {
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([test.as_str(), "--exact", "--test-threads=1", "--nocapture"])
                    .env(WRITER, name)
                    .env(FOLDER, &folder.0)
                    .env(THREAD, &thread)
                    .spawn()
                    .unwrap()
            })
            .collect();
        for mut writer in writers {
            assert!(writer.wait().unwrap().success());
        }
        let kept = store.read(&note).unwrap();
        let messages = &kept.threads[0].messages;
        assert_eq!(messages.len(), 1 + 2 * ANSWERS);
        for name in ["p", "q"] {
            // Each one's in the order it wrote them.
            let own = messages.iter().filter(|m| m.text.starts_with(name));
            let own: Vec<&str> = own.map(|m| m.text.as_str()).collect();
            let all: Vec<String> = (0..ANSWERS).map(|n| format!("{name}{n}")).collect();
            assert_eq!(own, all);
        }
        let mut ids: Vec<&str> = messages.iter().map(|m| m.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), messages.len(), "each has an id of its own");
    }

    #[test]
    fn comments_follow_their_note_renamed_alone_or_with_its_folder() {
        let folder = Folder::new("moved");
        let (store, note) = (folder.store(), folder.note());
        let other = folder.0.join("notes/other.md");
        fs::write(&other, NOTE).unwrap();
        for note in [&note, &other] {
            let made = store.comment(note, on("every morning"), ada(), "Why?", false);
            made.unwrap();
        }
        let before = store.read(&note).unwrap().threads;
        let renamed = files::rename(&folder.0, &note, "b.md").unwrap();
        store.moved(&note, &renamed).unwrap();
        assert_eq!(store.read(&renamed).unwrap().threads, before);
        assert!(!store.has(&note));
        let notes = folder.0.join("notes");
        let papers = files::rename(&folder.0, &notes, "papers").unwrap();
        store.moved(&notes, &papers).unwrap();
        let kept = store.all().unwrap();
        let paths: Vec<PathBuf> = kept.notes.iter().map(|c| c.note.clone()).collect();
        assert_eq!(paths, [papers.join("b.md"), papers.join("other.md")]);
        assert_eq!(kept.notes[0].threads, before);
        assert!(kept.notes.iter().all(|c| !c.is_without_note()));
        assert!(kept.unread.is_empty());
    }

    #[test]
    fn the_comments_of_a_note_no_more_there_stay_and_are_attached_to_another() {
        let folder = Folder::new("gone");
        let (store, note) = (folder.store(), folder.note());
        let other = folder.0.join("notes/other.md");
        fs::write(&other, NOTE).unwrap();
        let comment = |note: &Path, text: &str| {
            let made = store.comment(note, on("every morning"), ada(), text, false);
            made.unwrap()
        };
        comment(&note, "Kept");
        comment(&other, "There");
        fs::remove_file(&note).unwrap();
        let all = store.all().unwrap().notes;
        let gone: Vec<&Comments> = all.iter().filter(|c| c.is_without_note()).collect();
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].note, note);
        assert_eq!(gone[0].threads[0].passage.words, "every morning");
        // Not to a file that is not there.
        let nowhere = folder.0.join("notes/nowhere.md");
        assert!(store.attach(&note, &nowhere).is_err());
        assert!(store.has(&note));
        store.attach(&note, &other).unwrap();
        assert!(!store.has(&note));
        let both = [("There".to_string(), true), ("Kept".to_string(), true)];
        assert_eq!(texts(&store, &other), both);
        assert_eq!(store.all().unwrap().notes.len(), 1);
    }

    #[test]
    fn the_folder_and_its_files_are_the_users_alone() {
        let folder = Folder::new("rights");
        let store = folder.store();
        let picture = folder.0.join("me.png");
        let [(_, _, png), ..] = samples::whole();
        fs::write(&picture, png).unwrap();
        let name = store.keep_picture(&picture).unwrap();
        let made = store.comment(&folder.note(), on("12 mm"), ada(), "Why?", false);
        made.unwrap();
        let comments = folder.0.join("state/comments");
        assert_eq!(mode(&comments), 0o700);
        assert_eq!(mode(&comments.join("pictures")), 0o700);
        assert_eq!(mode(&store.picture(&name).unwrap()), 0o600);
        let mut files = 0;
        for entry in fs::read_dir(&comments).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                assert_eq!(mode(&path), 0o600, "{}", path.display());
                files += 1;
            }
        }
        assert_eq!(files, 2, "the note's file, and the lock");
    }

    #[test]
    fn a_file_that_cannot_be_read_is_said_and_never_written_over() {
        let folder = Folder::new("damaged");
        let (store, note) = (folder.store(), folder.note());
        let made = store.comment(&note, on("every morning"), ada(), "Why?", false);
        let made = made.unwrap();
        let file = store.file(&note);
        let whole = fs::read_to_string(&file).unwrap();
        assert!(whole.contains("\"version\": 1"), "{whole}");
        let other = folder.0.join("notes/other.md");
        fs::write(&other, NOTE).unwrap();
        let there = store.comment(&other, on("every morning"), ada(), "There", false);
        there.unwrap();
        let later = whole.replace("\"version\": 1", "\"version\": 2");
        for damaged in [&whole[..whole.len() / 2], "", "[]", &later] {
            fs::write(&file, damaged).unwrap();
            let why = store.read(&note).unwrap_err().to_string();
            assert!(why.contains("left as they are"), "{why}");
            let more = store.comment(&note, on("12 mm"), ada(), "More", false);
            assert!(more.is_err());
            assert!(store.delete(&note, &made.thread).is_err());
            assert!(store.attach(&other, &note).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), damaged);
            // The others are listed, and this one said.
            let kept = store.all().unwrap();
            assert_eq!(kept.notes.len(), 1);
            assert_eq!(kept.unread.len(), 1);
            assert_eq!(kept.unread[0].0, file);
        }
        fs::write(&file, &whole).unwrap();
        let kept = store.read(&note).unwrap();
        assert_eq!(kept.threads[0].id, made.thread);
    }

    #[test]
    fn a_picture_is_copied_or_refused_with_why() {
        let folder = Folder::new("pictures");
        let store = folder.store();
        let write = |name: &str, bytes: &[u8]| {
            let path = folder.0.join(name);
            fs::write(&path, bytes).unwrap();
            path
        };
        for (kind, extension, bytes) in samples::whole() {
            let original = write(&format!("me.{extension}"), &bytes);
            let name = store.keep_picture(&original).unwrap();
            assert_eq!(store.keep_picture(&original).unwrap(), name, "{kind}");
            fs::remove_file(&original).unwrap();
            let copy = store.picture(&name).unwrap();
            assert_eq!(fs::read(copy).unwrap(), bytes, "{kind}");
        }
        let pictures = folder.0.join("state/comments/pictures");
        let copied = || fs::read_dir(&pictures).unwrap().count();
        assert_eq!(copied(), 4);
        let refused = |path: &Path, why: &str| {
            let said = store.keep_picture(path).unwrap_err().to_string();
            assert!(said.contains(why), "{said}");
        };
        for (kind, extension, bytes) in samples::cut() {
            let cut = write(&format!("cut.{extension}"), &bytes);
            refused(&cut, &format!("damaged {kind}"));
        }
        refused(&write("notes.png", b"some text"), "not an image");
        refused(&write("empty.png", b""), "empty");
        let huge = vec![0; crate::formats::LARGEST as usize + 1];
        refused(&write("huge.png", &huge), "too large");
        refused(&folder.0, "a folder");
        refused(Path::new("/dev/zero"), "a device");
        assert_eq!(copied(), 4, "nothing refused is copied");
        // A name that would lead out of the folder is none.
        for name in ["", "..", "../a", "/etc/hostname"] {
            assert_eq!(store.picture(name), None, "{name:?}");
        }
    }
}
