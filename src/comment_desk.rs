//! The comments of every note, shared by the windows of the process: read and written off the main
//! thread, on the one that writes the state, one after the other, so that a rename, a draft kept
//! and its sending are done in the order they were asked. Followed as another program writes them.
//!
//! What another program may be told of, a sending ([`Desk::send`]) and a thread resolved or opened
//! again ([`Desk::resolve`]), is done here alone.

use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui_kit::*;

use crate::comments::{Author, Comments, Drafts, Kept, Message, Sent, Store, Thread};
use crate::passage::{Passage, Reading};
use crate::{state, watch};

/// The note a window shows, and the folder its tree does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub note: PathBuf,
    pub folder: Option<PathBuf>,
}

/// What the window did that others may wait for.
#[derive(Clone, Debug, PartialEq, Eq)]
// Heard by nothing yet: the `allow` goes with the command line's events (#305).
#[allow(dead_code)]
pub enum DeskEvent {
    Sent {
        place: Place,
        sent: Vec<Sent>,
    },
    Turned {
        place: Place,
        thread: String,
        resolved: bool,
    },
}

/// What a new thread is on.
pub enum On {
    Passage(Passage),
    /// What is written at this range of this text.
    Written(Arc<crate::document::Document>, Range<usize>),
}

/// What was read, in the order it was.
enum Read {
    /// The comments of the note asked for by this path.
    One(PathBuf, io::Result<Comments>),
    /// Those of every note, and which of these are no more there.
    All(io::Result<(Kept, Vec<PathBuf>)>),
}

/// What was read, and who waits for it to be in place.
type News = (Read, Option<Box<dyn FnOnce() + Send>>);

pub struct Desk {
    store: Store,
    notes: HashMap<PathBuf, Arc<Comments>>,
    /// The comments of the notes no more there, by path.
    gone: Vec<Arc<Comments>>,
    /// The notes asked for by a path that is not the one their comments are kept under: a link's.
    real: HashMap<PathBuf, PathBuf>,
    /// Why the comments of a note cannot be read, by the path it is asked for.
    failed: HashMap<PathBuf, String>,
    news: UnboundedSender<News>,
    /// All of them are to be read already.
    asked: Arc<AtomicBool>,
    watching: Option<(watch::Folders, Task<()>, Task<()>)>,
    _work: Task<()>,
}

impl EventEmitter<DeskEvent> for Desk {}

struct Shared(Entity<Desk>);

impl Global for Shared {}

/// Reads and follows the user's comments, for every window.
pub fn init(cx: &mut App) {
    start(Store::open(), cx);
}

pub(crate) fn start(store: Store, cx: &mut App) {
    let desk = cx.new(|cx| Desk::new(store, cx));
    cx.set_global(Shared(desk));
}

/// The process's, once it is made ([`init`]): none in a test that has no comments.
pub fn desk(cx: &App) -> Option<Entity<Desk>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

/// How many messages of `thread` are not seen yet.
pub fn unseen(thread: &Thread) -> usize {
    thread.messages.iter().filter(|m| is_new(m)).count()
}

pub fn is_new(message: &Message) -> bool {
    !message.seen && message.sent.is_some()
}

impl Desk {
    fn new(store: Store, cx: &mut Context<Self>) -> Self {
        let (news, mut told) = unbounded::<News>();
        let work = cx.spawn(async move |this, cx| {
            while let Some((read, tell)) = told.next().await {
                if this.update(cx, |this, cx| this.read(read, cx)).is_err() {
                    break;
                }
                if let Some(tell) = tell {
                    tell();
                }
            }
        });
        let mut desk = Self {
            store,
            notes: HashMap::new(),
            gone: Vec::new(),
            real: HashMap::new(),
            failed: HashMap::new(),
            news,
            asked: Arc::default(),
            watching: None,
            _work: work,
        };
        desk.watch(cx);
        desk.read_all();
        desk
    }

    /// Reads them all again whenever another program writes some. The folder is made first: one
    /// that is not there cannot be watched.
    fn watch(&mut self, cx: &mut Context<Self>) {
        let (folders, mut events, work) = match watch::Folders::new() {
            Ok(made) => made,
            Err(error) => {
                eprintln!("rature: the comments are not followed: {error}");
                return;
            }
        };
        let worker = cx.background_executor().spawn(work);
        let task = cx.spawn(async move |this, cx| {
            while events.next().await.is_some() {
                // A burst of writes is read once.
                while events.try_recv().is_ok() {}
                if this.update(cx, |this, _| this.read_all()).is_err() {
                    break;
                }
            }
        });
        self.watching = Some((folders, task, worker));
        let store = self.store.clone();
        let made = cx
            .background_executor()
            .spawn(async move { store.make_folder() });
        cx.spawn(async move |this, cx| match made.await {
            Ok(folder) => {
                this.update(cx, |this, _| {
                    if let Some((folders, ..)) = &mut this.watching {
                        folders.set([folder].into());
                        // What was written before it was watched.
                        this.read_all();
                    }
                })
                .ok();
            }
            Err(error) => eprintln!("rature: the comments cannot be kept: {error}"),
        })
        .detach();
    }

    /// Reads the comments of every note again: which are no more there is not told by a watch.
    pub fn read_all(&mut self) {
        if self.asked.swap(true, Ordering::AcqRel) {
            return;
        }
        let (store, news, asked) = (self.store.clone(), self.news.clone(), self.asked.clone());
        state::later(move || {
            // Before it reads: what is written from then on asks for another read.
            asked.store(false, Ordering::Release);
            let read = store.all().map(|kept| {
                let notes = kept.notes.iter();
                let gone = notes.filter(|comments| comments.is_without_note());
                let gone = gone.map(|comments| comments.note.clone()).collect();
                (kept, gone)
            });
            let _ = news.unbounded_send((Read::All(read), None));
        });
    }

    fn read(&mut self, read: Read, cx: &mut Context<Self>) {
        match read {
            Read::One(path, Ok(comments)) => {
                self.failed.remove(&path);
                let note = comments.note.clone();
                if note != path {
                    self.real.insert(path, note.clone());
                }
                self.put(comments);
                self.gone.retain(|comments| comments.note != note);
            }
            Read::One(path, Err(error)) => {
                self.failed.insert(path, error.to_string());
            }
            Read::All(Ok((kept, gone))) => {
                for (_, error) in &kept.unread {
                    eprintln!("rature: {error}");
                }
                let notes: Vec<PathBuf> = kept.notes.iter().map(|c| c.note.clone()).collect();
                self.notes.retain(|note, _| notes.contains(note));
                for comments in kept.notes {
                    self.put(comments);
                }
                let gone = gone.iter().filter_map(|note| self.notes.get(note));
                self.gone = gone.cloned().collect();
            }
            Read::All(Err(error)) => eprintln!("rature: the comments cannot be read: {error}"),
        }
        cx.notify();
    }

    /// The same ones read again stay the same.
    fn put(&mut self, comments: Comments) {
        if self.notes.get(&comments.note).map(|held| &**held) != Some(&comments) {
            self.notes.insert(comments.note.clone(), Arc::new(comments));
        }
    }

    fn real<'a>(&'a self, note: &'a Path) -> &'a Path {
        self.real.get(note).map_or(note, PathBuf::as_path)
    }

    /// The comments of `note` as last read.
    pub fn of(&self, note: &Path) -> Option<Arc<Comments>> {
        self.notes.get(self.real(note)).cloned()
    }

    /// Why the comments of `note` cannot be read.
    pub fn failed(&self, note: &Path) -> Option<&str> {
        self.failed.get(note).map(String::as_str)
    }

    pub fn gone(&self) -> &[Arc<Comments>] {
        &self.gone
    }

    /// How many messages not seen yet `note` has.
    pub fn unseen(&self, note: &Path) -> usize {
        let threads = self.notes.get(self.real(note)).map(|c| &c.threads);
        threads.into_iter().flatten().map(unseen).sum()
    }

    /// The same for the notes inside `folder`, but for `shown`, whose own page tells its own.
    pub fn unseen_in(&self, folder: &Path, shown: Option<&Path>) -> usize {
        let shown = shown.map(|note| self.real(note));
        let notes = self.notes.iter();
        notes
            .filter(|(note, _)| note.starts_with(folder) && Some(note.as_path()) != shown)
            .flat_map(|(_, comments)| comments.threads.iter().map(unseen))
            .sum()
    }

    /// Reads the comments of `note`: its page is shown.
    pub fn follow(&mut self, note: &Path) {
        let (store, note, news) = (self.store.clone(), note.to_path_buf(), self.news.clone());
        state::later(move || {
            let read = store.read(&note);
            let _ = news.unbounded_send((Read::One(note, read), None));
        });
    }

    /// Changes the comments of `note` as `edit` does, then reads them again: they are in place
    /// once the task ends. It is done whether the task is kept or not.
    fn change<T: Send + 'static>(
        &mut self,
        note: &Path,
        edit: impl FnOnce(&Store, &Path) -> io::Result<T> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<T>> {
        let (store, note, news) = (self.store.clone(), note.to_path_buf(), self.news.clone());
        let (tell, told) = oneshot::channel();
        state::later(move || {
            let done = edit(&store, &note);
            let read = store.read(&note);
            let tell = Box::new(move || {
                let _ = tell.send(done);
            });
            let _ = news.unbounded_send((Read::One(note, read), Some(tell)));
        });
        cx.spawn(async move |_, _| {
            told.await
                .unwrap_or_else(|_| Err(io::Error::other("Rature is closing")))
        })
    }

    /// A new thread `on` a passage of `note`, its first message a draft.
    pub fn comment(
        &mut self,
        note: &Path,
        on: On,
        by: Author,
        text: String,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<Sent>> {
        let edit = move |store: &Store, note: &Path| {
            let passage = match on {
                On::Passage(passage) => Some(passage),
                On::Written(doc, at) => Reading::of(&doc.source).passage(at),
            };
            let passage = passage.ok_or_else(|| io::Error::other("no words are read there"))?;
            store.comment(note, passage, by, &text, true)
        };
        self.change(note, edit, cx)
    }

    /// The draft of an answer in `thread`: its id.
    pub fn answer(
        &mut self,
        note: &Path,
        thread: String,
        by: Author,
        text: String,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<String>> {
        let edit = move |store: &Store, note: &Path| store.answer(note, &thread, by, &text, true);
        self.change(note, edit, cx)
    }

    pub fn rewrite(
        &mut self,
        note: &Path,
        draft: String,
        text: String,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<String>> {
        let edit = move |store: &Store, note: &Path| -> io::Result<String> {
            store.rewrite(note, &draft, &text)?;
            Ok(draft)
        };
        self.change(note, edit, cx)
    }

    pub fn discard(
        &mut self,
        note: &Path,
        draft: String,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<()>> {
        let edit = move |store: &Store, note: &Path| store.discard(note, &draft);
        self.change(note, edit, cx)
    }

    pub fn see(&mut self, note: &Path, messages: Vec<String>, cx: &mut Context<Self>) {
        let edit = move |store: &Store, note: &Path| {
            let messages: Vec<&str> = messages.iter().map(String::as_str).collect();
            store.see(note, &messages)
        };
        self.change(note, edit, cx).detach();
    }

    pub fn delete(
        &mut self,
        note: &Path,
        thread: String,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<()>> {
        let edit = move |store: &Store, note: &Path| store.delete(note, &thread);
        self.change(note, edit, cx)
    }

    /// Deletes all the comments of `note`, no more there.
    pub fn forget(&mut self, note: &Path, cx: &mut Context<Self>) -> Task<io::Result<()>> {
        let edit = |store: &Store, note: &Path| -> io::Result<()> {
            for thread in store.read(note)?.threads {
                store.delete(note, &thread.id)?;
            }
            Ok(())
        };
        let done = self.change(note, edit, cx);
        self.read_all();
        done
    }

    /// Gives the comments of `from` to the file `to`.
    pub fn attach(
        &mut self,
        from: PathBuf,
        to: &Path,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<()>> {
        let done = self.change(to, move |store, to| store.attach(&from, to), cx);
        self.read_all();
        done
    }

    /// Sends the draft `one` of the note at `place`, or all of them, signed `by` the user: what
    /// was sent.
    pub fn send(
        &mut self,
        place: Place,
        one: Option<String>,
        by: Author,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<Vec<Sent>>> {
        let edit = move |store: &Store, note: &Path| {
            let drafts = one.as_deref().map_or(Drafts::All, Drafts::One);
            store.send(note, drafts, &by)
        };
        let done = self.change(&place.note, edit, cx);
        cx.spawn(async move |this, cx| {
            let sent = done.await?;
            if !sent.is_empty() {
                let event = DeskEvent::Sent {
                    place,
                    sent: sent.clone(),
                };
                this.update(cx, |_, cx| cx.emit(event)).ok();
            }
            Ok(sent)
        })
    }

    /// Resolves `thread` of the note at `place`, or opens it again: whether it changed.
    pub fn resolve(
        &mut self,
        place: Place,
        thread: String,
        resolved: bool,
        by: Author,
        cx: &mut Context<Self>,
    ) -> Task<io::Result<bool>> {
        let turned = thread.clone();
        let edit = move |store: &Store, note: &Path| store.resolve(note, &thread, resolved, by);
        let done = self.change(&place.note, edit, cx);
        cx.spawn(async move |this, cx| {
            let turns = done.await?;
            if turns {
                let event = DeskEvent::Turned {
                    place,
                    thread: turned,
                    resolved,
                };
                this.update(cx, |_, cx| cx.emit(event)).ok();
            }
            Ok(turns)
        })
    }
}
