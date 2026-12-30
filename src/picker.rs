//! The box that finds something to go to: a file by a few letters of its path, a line of the
//! folder by ripgrep, a heading of the file being read, or any file or folder to open.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config as MatcherConfig, Matcher, Utf32Str};

use crate::config::home;
use crate::formats;
use crate::hidden::Hidden;
use crate::icons;
use crate::kit::{focus_frame, list_option, placeholder, text_input};
use crate::tree;
use gpui_design_system::field::follow_theme;
use gpui_design_system::listing::{Item, Listing};
use gpui_design_system::modal::Modal;
use gpui_design_system::page::EmptyLine;
use gpui_design_system::rows::ListRow;
use gpui_design_system::{Icon, Type, icon, palette, presence, space};

/// How many results the box keeps.
const SHOWN: usize = 200;
/// How many files of a folder the finder lists at most.
const FILES: usize = 50_000;
/// How long a folder that keeps changing is left alone between two listings of its files.
const RELIST: Duration = Duration::from_millis(500);

actions!(picker, [Next, Previous, Pick, Dismiss, Complete]);

pub fn bind_keys(cx: &mut App) {
    let at = Some("Picker");
    cx.bind_keys([
        KeyBinding::new("down", Next, at),
        KeyBinding::new("ctrl-n", Next, at),
        KeyBinding::new("ctrl-j", Next, at),
        KeyBinding::new("up", Previous, at),
        KeyBinding::new("ctrl-p", Previous, at),
        KeyBinding::new("ctrl-k", Previous, at),
        KeyBinding::new("escape", Dismiss, at),
        // Over the field's own tab, which indents.
        KeyBinding::new("tab", Complete, Some("Picker > Input")),
    ]);
}

#[derive(Clone)]
pub enum Target {
    File(PathBuf),
    Line(PathBuf, usize),
    Block(usize),
    /// A file or a folder, opened as `rature` opens it.
    Open(PathBuf),
}

#[derive(Clone)]
pub struct Choice {
    pub label: String,
    pub detail: String,
    pub indent: usize,
    pub target: Target,
}

pub enum PickerEvent {
    Picked(Target),
    Dismissed,
}

impl EventEmitter<PickerEvent> for Picker {}

enum Source {
    /// Matched by name against all of them.
    Fixed(Vec<Choice>),
    /// The files of a folder, listed and matched off the main thread.
    Files(Folder),
    /// ripgrep in this folder, run again as the query changes.
    Grep(PathBuf),
    /// These by name, or, for a query that is a path, what its folder holds.
    Paths(Vec<Choice>),
}

/// The folder whose files the finder lists.
struct Folder {
    root: PathBuf,
    /// The names the setting hides, by which its files are listed.
    hidden: Vec<String>,
    /// Its Markdown notes alone are found.
    notes: bool,
    /// The files read last, the latest first: the first ones while nothing is typed.
    read: Arc<[PathBuf]>,
    /// Its files by path, none before they are first listed.
    files: Option<Arc<Vec<Choice>>>,
    /// Whether they are being listed, and whether the folder changed meanwhile.
    listing: bool,
    stale: bool,
}

/// The files the finder listed last, their folder and the names hidden then: shown at once by the
/// next one there, while it lists them again.
#[derive(Default)]
struct LastFiles(Option<(PathBuf, Vec<String>, Arc<Vec<Choice>>)>);

impl Global for LastFiles {}

pub struct Picker {
    title: &'static str,
    /// What the keys do, said under the results.
    keys: &'static str,
    /// False once something is chosen or it is dismissed: it fades out, then the owner drops it.
    open: bool,
    list: Listing<Choice>,
    source: Source,
    field: Entity<InputState>,
    /// What was typed when the results were last asked for.
    query: String,
    shown: Vec<Choice>,
    selected: usize,
    /// Whether the keys moved the selection since the results were last listed: the recent ones
    /// checked keep it on the same row then.
    moved: bool,
    scroll: ScrollHandle,
    running: Option<Task<()>>,
    /// The files being listed, and again while the folder changes.
    lister: Option<Task<()>>,
    /// Whether the files are being matched with what is typed: the rows shown are older than it.
    matching: bool,
    /// Enter was typed before the rows followed what is typed: the first is chosen once they do.
    picking: bool,
    /// The ripgrep run of the last query: replacing or dropping it stops it.
    search: Option<Stopper>,
    /// Said instead of the results when the search cannot run.
    notice: Option<String>,
    _events: Subscription,
}

impl Picker {
    fn new(
        title: &'static str,
        placeholder: &'static str,
        keys: &'static str,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| {
            let mut field = InputState::new(window, cx).placeholder(placeholder);
            follow_theme(&mut field, cx);
            field
        });
        let events =
            cx.subscribe_in(
                &field,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    // The field says it changed after an Enter too, its text the same: a file
                    // waited for is still the one asked.
                    InputEvent::Change if *this.field.read(cx).value() == *this.query => {}
                    InputEvent::Change => this.refresh(cx),
                    InputEvent::PressEnter { .. } => this.pick(cx),
                    _ => {}
                },
            );
        let focus = field.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        let mut picker = Self {
            title,
            keys,
            open: true,
            list: Listing::default(),
            source,
            field,
            query: String::new(),
            shown: Vec::new(),
            selected: 0,
            moved: false,
            scroll: ScrollHandle::new(),
            running: None,
            lister: None,
            matching: false,
            picking: false,
            search: None,
            notice: None,
            _events: events,
        };
        picker.refresh(cx);
        picker
    }

    /// The files under `root` ([`list_files`]), the ones read last first while the query is empty
    /// (`read`, the latest first: `State::read_last`). They are listed off the main thread,
    /// those the last box listed there shown meanwhile.
    pub fn files(
        root: PathBuf,
        read: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let texts = ("Files", "Find a file", "↑↓ move · Enter open · Esc close");
        Self::in_folder(texts, false, root, read, window, cx)
    }

    /// The Markdown notes under `root`, one of which is given comments left without a file.
    pub fn notes(
        root: PathBuf,
        read: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let texts = (
            "Attach to a file",
            "Attach the comments to a note",
            "↑↓ move · Enter attach · Esc close",
        );
        Self::in_folder(texts, true, root, read, window, cx)
    }

    fn in_folder(
        (title, placeholder, keys): (&'static str, &'static str, &'static str),
        notes: bool,
        root: PathBuf,
        read: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hidden = tree::hidden(cx);
        let files = match &cx.default_global::<LastFiles>().0 {
            Some((listed, by, files)) if *listed == root && *by == hidden && !notes => {
                Some(files.clone())
            }
            _ => None,
        };
        let mut picker = Self::new(
            title,
            placeholder,
            keys,
            Source::Files(Folder {
                root,
                hidden,
                notes,
                read: read.into(),
                files,
                listing: false,
                stale: false,
            }),
            window,
            cx,
        );
        picker.relist(cx);
        picker
    }

    /// Whether it is shown for something to be chosen, not fading out.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Something changed in the folder: its files, if they are what is listed, are listed again.
    pub fn folder_changed(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.relist(cx);
        }
    }

    /// Lists the folder's files off the main thread, one listing at a time: a change met while
    /// one runs asks for one more after it, however many there are.
    fn relist(&mut self, cx: &mut Context<Self>) {
        let Source::Files(folder) = &mut self.source else {
            return;
        };
        if folder.listing {
            folder.stale = true;
            return;
        }
        folder.listing = true;
        let (root, notes) = (folder.root.clone(), folder.notes);
        self.lister = Some(cx.spawn(async move |this, cx| {
            loop {
                // The names hidden now: they may be what changed.
                let entries = this.update(cx, |this, cx| {
                    let entries = tree::hidden(cx);
                    if let Source::Files(folder) = &mut this.source {
                        folder.hidden = entries.clone();
                    }
                    entries
                });
                let Ok(entries) = entries else {
                    return;
                };
                let folder = root.clone();
                let files = cx
                    .background_executor()
                    .spawn(async move { list_files(&folder, &entries) })
                    .await;
                let files = match notes {
                    true => {
                        let kept = cx.background_executor();
                        kept.spawn(async move { only_notes(files) }).await
                    }
                    false => files,
                };
                let again = this.update(cx, |this, cx| this.listed(files, cx));
                if !again.unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(RELIST).await;
            }
        }));
    }

    /// The folder's files listed: they are matched with what is typed. True when the folder
    /// changed meanwhile, for them to be listed again.
    fn listed(&mut self, files: Vec<Choice>, cx: &mut Context<Self>) -> bool {
        let Source::Files(folder) = &mut self.source else {
            return false;
        };
        let files = Arc::new(files);
        folder.files = Some(files.clone());
        let again = std::mem::take(&mut folder.stale) && self.open;
        folder.listing = again;
        if !folder.notes {
            let (root, hidden) = (folder.root.clone(), folder.hidden.clone());
            cx.set_global(LastFiles(Some((root, hidden, files))));
        }
        self.rematch(cx);
        again
    }

    /// Matches the folder's files with what is typed, off the main thread; only the last query's
    /// result is kept.
    fn rematch(&mut self, cx: &mut Context<Self>) {
        let Source::Files(folder) = &self.source else {
            return;
        };
        let Some(files) = folder.files.clone() else {
            return;
        };
        let read = folder.read.clone();
        let query = self.field.read(cx).value().to_string();
        let matched = cx
            .background_executor()
            .spawn(async move { best_files(&files, &read, &query) });
        self.matching = true;
        self.running = Some(cx.spawn(async move |this, cx| {
            let best = matched.await;
            this.update(cx, |this, cx| this.matched(best, cx)).ok();
        }));
    }

    /// The files matched, shown; the selection stays on the row the keys moved to if it is still
    /// there.
    fn matched(&mut self, best: Vec<Choice>, cx: &mut Context<Self>) {
        let chosen = match self.moved {
            true => self.shown.get(self.selected).map(Choice::key),
            false => None,
        };
        self.matching = false;
        self.shown = best;
        let at = kept(chosen, &self.shown);
        self.selected = at.unwrap_or(0);
        self.moved = at.is_some();
        if let Some(at) = at {
            self.scroll.scroll_to_item(at);
        }
        cx.notify();
        if std::mem::take(&mut self.picking) {
            self.pick(cx);
        }
    }

    /// Whether the rows do not follow what is typed yet: the files are being listed for the first
    /// time, or matched.
    fn waits(&self) -> bool {
        self.matching || matches!(&self.source, Source::Files(folder) if folder.files.is_none())
    }

    pub fn grep(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(
            "Search the folder",
            "Search the folder",
            "ripgrep · ↑↓ move · Enter open at the line · Esc close",
            Source::Grep(root),
            window,
            cx,
        )
    }

    /// The files and folders read last, and any other by its path. Whether each recent one is
    /// still there is read off the main thread: the recent ones can be on a slow disk, and the box
    /// never waits for them. Meanwhile it lists them as the last box found them.
    pub fn open(recent: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let last = cx.default_global::<Checked>();
        let meanwhile = last.meanwhile(&recent);
        let n = last.ask();
        let mut picker = Self::new(
            "Open",
            "A recent file or folder, or a path: ~/notes/",
            "↑↓ move · Tab completes a path · Enter open · Esc close",
            Source::Paths(meanwhile),
            window,
            cx,
        );
        let checked = cx
            .background_executor()
            .spawn(async move { recent_choices(&recent) });
        picker.running = Some(cx.spawn(async move |this, cx| {
            let there = checked.await;
            this.update(cx, |this, cx| {
                cx.default_global::<Checked>().offer(n, &there);
                this.checked(there, cx);
            })
            .ok();
        }));
        picker
    }

    /// The recent ones checked, listed in place of those listed meanwhile, matched again against
    /// what is typed; the selection stays on the row the keys moved to if it is still listed.
    fn checked(&mut self, there: Vec<Choice>, cx: &mut Context<Self>) {
        let Source::Paths(choices) = &mut self.source else {
            return;
        };
        *choices = there;
        // A path typed lists what its folder holds, not these: it is not read again for them.
        if self.field.read(cx).value().starts_with(['/', '~']) {
            return;
        }
        let chosen = match self.moved {
            true => self.shown.get(self.selected).map(Choice::key),
            false => None,
        };
        self.refresh(cx);
        if let Some(at) = kept(chosen, &self.shown) {
            self.selected = at;
            self.moved = true;
            self.scroll.scroll_to_item(at);
        }
    }

    pub fn outline(choices: Vec<Choice>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(
            "Outline",
            "Go to a heading",
            "↑↓ move · Enter go · Esc close",
            Source::Fixed(choices),
            window,
            cx,
        )
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.field.read(cx).value().to_string();
        self.query = query.clone();
        self.selected = 0;
        self.moved = false;
        self.picking = false;
        match &self.source {
            Source::Files(_) => {
                self.rematch(cx);
                cx.notify();
            }
            Source::Paths(_) if query.starts_with(['/', '~']) => {
                self.shown = children(&query);
                cx.notify();
            }
            Source::Fixed(choices) | Source::Paths(choices) => {
                self.shown = if query.trim().is_empty() {
                    choices.iter().take(SHOWN).cloned().collect()
                } else {
                    let pattern = Pattern::parse(&query, CaseMatching::Smart, Normalization::Smart);
                    let mut matcher = Matcher::new(MatcherConfig::DEFAULT.match_paths());
                    let labels: Vec<(usize, String)> = choices
                        .iter()
                        .enumerate()
                        .map(|(ix, c)| (ix, format!("{} {}", c.label, c.detail)))
                        .collect();
                    let mut scored: Vec<(usize, u32)> = labels
                        .iter()
                        .filter_map(|(ix, label)| {
                            pattern
                                .match_list([label.as_str()], &mut matcher)
                                .first()
                                .map(|(_, score)| (*ix, *score))
                        })
                        .collect();
                    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                    scored
                        .into_iter()
                        .take(SHOWN)
                        .map(|(ix, _)| choices[ix].clone())
                        .collect()
                };
                cx.notify();
            }
            Source::Grep(root) => {
                if query.trim().is_empty() {
                    self.shown.clear();
                    self.notice = None;
                    self.running = None;
                    self.search = None;
                    return cx.notify();
                }
                let root = root.clone();
                // Typing replaces the search: only the last query runs, once typing rests, and
                // the ripgrep of the one before is stopped.
                let search = Search::default();
                self.search = Some(Stopper(search.clone()));
                self.running = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let found = cx
                        .background_executor()
                        .spawn(async move { grep(&root, &query, &search) })
                        .await;
                    this.update(cx, |this, cx| {
                        match found {
                            Ok(found) => {
                                this.shown = found;
                                this.notice = None;
                            }
                            Err(notice) => {
                                this.shown.clear();
                                this.notice = Some(notice);
                            }
                        }
                        this.selected = 0;
                        cx.notify();
                    })
                    .ok();
                }));
            }
        }
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        if self.waits() {
            self.picking = true;
            return;
        }
        let target = self.shown.get(self.selected).map(|c| c.target.clone());
        if target.is_some() {
            self.close(target, cx);
        }
    }

    /// The row `key` clicked: the one seen, whatever is being matched.
    fn pick_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.shown.iter().position(|c| c.key() == key) {
            self.selected = at;
            let target = self.shown[at].target.clone();
            self.close(Some(target), cx);
        }
    }

    fn mark_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.shown.iter().position(|c| c.key() == key) {
            self.selected = at;
            cx.notify();
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.shown.is_empty() {
            return;
        }
        let last = self.shown.len() as isize - 1;
        self.selected = (self.selected as isize + by).clamp(0, last) as usize;
        self.moved = true;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    /// Closes the box, with what was chosen if anything: it fades out meanwhile.
    fn close(&mut self, target: Option<Target>, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        cx.emit(match target {
            Some(target) => PickerEvent::Picked(target),
            None => PickerEvent::Dismissed,
        });
        cx.notify();
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    fn previous(&mut self, _: &Previous, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        self.close(None, cx);
    }

    /// Puts the chosen path in the field: a folder, to go on into it.
    fn complete(&mut self, _: &Complete, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Choice {
            target: Target::Open(path),
            ..
        }) = self.shown.get(self.selected)
        else {
            return;
        };
        let mut text = shown(path);
        if path.is_dir() {
            text.push('/');
        }
        self.field
            .update(cx, |field, cx| field.set_value(text, window, cx));
        self.refresh(cx);
    }
}

/// The recent ones still there, as the `O` box lists them. It reads the disk, whether each is
/// there and is a folder: never on the main thread ([`Picker::open`]).
fn recent_choices(recent: &[PathBuf]) -> Vec<Choice> {
    recent
        .iter()
        .filter(|p| p.exists())
        .map(|p| Choice {
            label: name(p),
            detail: p.parent().map(shown).unwrap_or_default(),
            indent: 0,
            target: Target::Open(p.clone()),
        })
        .collect()
}

/// The `O` box's recent ones as the last box found them, listed while the next one checks them
/// again, and the checks asked, numbered: a check that lands after a later one is let go.
#[derive(Default)]
struct Checked {
    asked: u64,
    /// The check the choices are from; 0 before any.
    kept: u64,
    there: HashMap<PathBuf, Choice>,
}

impl Global for Checked {}

impl Checked {
    /// A new check asked: its number.
    fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    /// The choices of check `n`, kept unless a later check's already are. True when kept.
    fn offer(&mut self, n: u64, there: &[Choice]) -> bool {
        if n <= self.kept {
            return false;
        }
        self.kept = n;
        self.there = there
            .iter()
            .filter_map(|choice| match &choice.target {
                Target::Open(path) => Some((path.clone(), choice.clone())),
                _ => None,
            })
            .collect();
        true
    }

    /// The recent ones the last check found there, in `recent`'s order: none before any check,
    /// nor one opened since, which only a check says is there.
    fn meanwhile(&self, recent: &[PathBuf]) -> Vec<Choice> {
        recent
            .iter()
            .filter_map(|path| self.there.get(path).cloned())
            .collect()
    }
}

/// Where the selection goes once the recent ones are checked: on the row the keys moved to
/// (`chosen`, its key) if it is still listed; else where a new list puts it.
fn kept(chosen: Option<String>, shown: &[Choice]) -> Option<usize> {
    let chosen = chosen?;
    shown.iter().position(|choice| choice.key() == chosen)
}

/// `path` with the home folder as `~`.
pub fn shown(path: &Path) -> String {
    match path.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// A file's name, a folder's with a `/`.
pub fn name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    if path.is_dir() {
        format!("{name}/")
    } else {
        name
    }
}

/// For a query such as `~/notes/sp`: the folder typed first, if it is one, then what that folder
/// holds whose name starts with `sp` (case aside), folders first. Hidden ones only asked by a dot.
fn children(query: &str) -> Vec<Choice> {
    let path = match query.strip_prefix('~') {
        Some(rest) => home().join(rest.trim_start_matches('/')),
        None => PathBuf::from(query),
    };
    let (folder, start) = if query.ends_with('/') || query == "~" {
        (path.clone(), String::new())
    } else {
        let start = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        (
            path.parent().map(Path::to_path_buf).unwrap_or_default(),
            start,
        )
    };
    let choice = |path: PathBuf| Choice {
        label: name(&path),
        detail: String::new(),
        indent: 0,
        target: Target::Open(path),
    };
    let mut found: Vec<PathBuf> = std::fs::read_dir(&folder)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    name.starts_with(&start) && (start.starts_with('.') || !name.starts_with('.'))
                })
                .collect()
        })
        .unwrap_or_default();
    found.sort_by_key(|p| (!p.is_dir(), p.file_name().map(|n| n.to_ascii_lowercase())));
    let mut choices: Vec<Choice> = Vec::new();
    if start.is_empty() && folder.is_dir() {
        choices.push(Choice {
            label: format!("{} (open this folder)", shown(&folder)),
            ..choice(folder)
        });
    }
    choices.extend(found.into_iter().take(SHOWN).map(choice));
    choices
}

fn file_choice(root: &Path, path: &Path) -> Choice {
    let relative = path.strip_prefix(root).unwrap_or(path);
    Choice {
        label: relative
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        detail: relative
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        indent: 0,
        target: Target::File(path.to_path_buf()),
    }
}

/// What `walker` goes through that `kept` keeps; at most [`FILES`]. It reads a whole folder: never
/// on the main thread.
fn walk(walker: ignore::WalkBuilder, kept: impl Fn(&ignore::DirEntry) -> bool) -> Vec<PathBuf> {
    walker
        .build()
        .filter_map(Result::ok)
        .filter(kept)
        .map(|e| e.into_path())
        .take(FILES)
        .collect()
}

/// The regular files under `root`, links, dotfiles and what `.gitignore` ignores left out: where a
/// wikilink's name is looked for. Never on the main thread.
pub fn regular_files(root: &Path) -> Vec<PathBuf> {
    walk(tree::walker(root), |e| {
        e.file_type().is_some_and(|t| t.is_file())
    })
}

/// The files under `root` that its tree shows, folders closed or not, but for what an ignored
/// folder holds; a link to a file among them, by path. `hidden` is the setting's list. Never on
/// the main thread.
fn list_files(root: &Path, hidden: &[String]) -> Vec<Choice> {
    let mut files = walk(tree::finder_walker(root, Hidden::new(hidden)), |e| {
        e.file_type()
            .is_some_and(|t| t.is_file() || (t.is_symlink() && e.path().is_file()))
    });
    files.sort();
    files.iter().map(|path| file_choice(root, path)).collect()
}

/// The Markdown notes of `files`.
fn only_notes(mut files: Vec<Choice>) -> Vec<Choice> {
    files.retain(|choice| match &choice.target {
        Target::File(path) => formats::is_markdown(path),
        _ => false,
    });
    files
}

/// The first [`SHOWN`] of `files` for `query`, matched letter by letter with their path in the
/// folder: the best first, then those read last (`read`, the latest first), then as listed.
/// Nothing typed matches them all alike. It goes through every file: never on the main thread.
fn best_files(files: &[Choice], read: &[PathBuf], query: &str) -> Vec<Choice> {
    let read: HashMap<&Path, usize> = read
        .iter()
        .enumerate()
        .map(|(at, path)| (path.as_path(), at))
        .collect();
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut matcher = Matcher::new(MatcherConfig::DEFAULT.match_paths());
    let mut buffer = Vec::new();
    let mut scored: Vec<(Reverse<u32>, usize, usize)> = files
        .iter()
        .enumerate()
        .filter_map(|(ix, choice)| {
            let path = format!("{}{}", choice.before(), choice.label);
            let score = pattern.score(Utf32Str::new(&path, &mut buffer), &mut matcher)?;
            let last = match &choice.target {
                Target::File(path) => read.get(path.as_path()).copied(),
                _ => None,
            };
            Some((Reverse(score), last.unwrap_or(usize::MAX), ix))
        })
        .collect();
    scored.sort_unstable();
    scored
        .into_iter()
        .take(SHOWN)
        .map(|(.., ix)| files[ix].clone())
        .collect()
}

/// A ripgrep run, shared by the search that reads it and the box that may stop it.
#[derive(Clone, Default)]
struct Search(Arc<Mutex<Run>>);

#[derive(Default)]
struct Run {
    child: Option<Child>,
    stopped: bool,
}

impl Search {
    fn run(&self) -> std::sync::MutexGuard<'_, Run> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Kills ripgrep if it runs, and keeps it from starting. The reader waits for it, so this
    /// never blocks.
    fn stop(&self) {
        let mut run = self.run();
        run.stopped = true;
        if let Some(child) = &mut run.child {
            let _ = child.kill();
        }
    }
}

/// Stops its search when dropped: when a new query replaces it, or the box goes.
struct Stopper(Search);

impl Drop for Stopper {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// The longest line of ripgrep's read: a longer one, a match in a huge line, is skipped.
const LONGEST: usize = 1024 * 1024;
/// The most of a matched line shown.
const LABEL: usize = 240;

/// The lines under `root` holding `query`, by ripgrep: as it finds them, with case only when the
/// query has some, the first `SHOWN` of them. Stopping `search` stops it early.
fn grep(root: &Path, query: &str, search: &Search) -> Result<Vec<Choice>, String> {
    let mut run = search.run();
    if run.stopped {
        return Ok(Vec::new());
    }
    let child = std::process::Command::new("rg")
        .args([
            "--json",
            "--smart-case",
            "--max-count=20",
            "--fixed-strings",
            "--",
            query,
        ])
        .arg(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(
                "Searching the folder needs ripgrep: install the `ripgrep` package (`rg`).".into(),
            );
        }
        Err(error) => return Err(format!("ripgrep (rg) cannot start: {error}")),
    };
    let Some(output) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Ok(Vec::new());
    };
    run.child = Some(child);
    drop(run);
    let found = matches(root, std::io::BufReader::new(output));
    // Enough found, or stopped: ripgrep need not go on.
    let child = search.run().child.take();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(found)
}

/// The first `SHOWN` matches in what `rg --json` prints.
fn matches(root: &Path, mut output: impl BufRead) -> Vec<Choice> {
    let mut found = Vec::new();
    let mut line = Vec::new();
    while found.len() < SHOWN && read_line(&mut output, &mut line, LONGEST) {
        if line.len() >= LONGEST {
            continue;
        }
        if let Some((path, number, text)) = parse_match(&line) {
            let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
            let detail = format!("{relative}:{number}");
            found.push(Choice {
                label: text.trim().chars().take(LABEL).collect(),
                detail,
                indent: 0,
                target: Target::Line(path, number),
            });
        }
    }
    found
}

/// Reads a line of `input` into `line`, keeping at most `most` bytes of it. False at the end.
fn read_line(input: &mut impl BufRead, line: &mut Vec<u8>, most: usize) -> bool {
    line.clear();
    let mut any = false;
    loop {
        let buffer = match input.fill_buf() {
            Ok(buffer) => buffer,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return any,
        };
        if buffer.is_empty() {
            return any;
        }
        any = true;
        let (used, whole) = match buffer.iter().position(|&b| b == b'\n') {
            Some(at) => (at + 1, true),
            None => (buffer.len(), false),
        };
        let room = most.saturating_sub(line.len());
        line.extend_from_slice(&buffer[..used.min(room)]);
        input.consume(used);
        if whole {
            return true;
        }
    }
}

/// The path, line number and line of a `match` message of `rg --json`.
fn parse_match(line: &[u8]) -> Option<(PathBuf, usize, String)> {
    use std::os::unix::ffi::OsStringExt as _;
    let message: serde_json::Value = serde_json::from_slice(line).ok()?;
    if message["type"] != "match" {
        return None;
    }
    let data = &message["data"];
    let path = PathBuf::from(std::ffi::OsString::from_vec(rg_bytes(&data["path"])?));
    let number = usize::try_from(data["line_number"].as_u64()?).ok()?;
    let text = String::from_utf8_lossy(&rg_bytes(&data["lines"])?).into_owned();
    Some((path, number, text))
}

/// The bytes of a piece of `rg --json`: `{"text": ...}` when they are UTF-8, else
/// `{"bytes": base64}`.
fn rg_bytes(piece: &serde_json::Value) -> Option<Vec<u8>> {
    if let Some(text) = piece["text"].as_str() {
        return Some(text.as_bytes().to_vec());
    }
    base64(piece["bytes"].as_str()?)
}

/// Standard base64, padded or not.
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut bits = 0u32;
    let mut held = 0;
    for c in text.bytes().filter(|&c| c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    Some(out)
}

impl Choice {
    /// What keeps a result the same row while the list changes around it.
    fn key(&self) -> String {
        match &self.target {
            Target::File(path) | Target::Open(path) => path.display().to_string(),
            Target::Line(path, line) => format!("{}:{line}", path.display()),
            Target::Block(block) => format!("#{block}"),
        }
    }

    /// What comes before the label in what is matched: a file's folder, in the folder listed.
    fn before(&self) -> String {
        match &self.target {
            Target::File(_) if !self.detail.is_empty() => format!("{}/", self.detail),
            _ => String::new(),
        }
    }

    fn icon(&self) -> Icon {
        match &self.target {
            Target::File(path) | Target::Open(path) | Target::Line(path, _) => formats::icon(path),
            Target::Block(_) => icons::OUTLINE,
        }
    }
}

/// `label` in pieces, those `query` matched marked: the letters a fuzzy match took, or the
/// stretches a plain search found. A fuzzy match is made with `before` ahead of the label, as the
/// choice was matched.
fn pieces(
    before: &str,
    label: &str,
    query: &str,
    fuzzy: Option<&mut Matcher>,
) -> Vec<(String, bool)> {
    let query = query.trim();
    if query.is_empty() || query.starts_with(['/', '~']) {
        return vec![(label.to_string(), false)];
    }
    let chars: Vec<char> = label.chars().collect();
    let mut hit = vec![false; chars.len()];
    if let Some(matcher) = fuzzy {
        let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
        let mut buffer = Vec::new();
        let mut indices = Vec::new();
        let whole = format!("{before}{label}");
        pattern.indices(Utf32Str::new(&whole, &mut buffer), matcher, &mut indices);
        let ahead = before.chars().count();
        for at in indices {
            let at = (at as usize).checked_sub(ahead);
            if let Some(h) = at.and_then(|at| hit.get_mut(at)) {
                *h = true;
            }
        }
    } else {
        let lower = label.to_lowercase();
        let needle = query.to_lowercase();
        if lower.chars().count() == chars.len() {
            let mut from = 0;
            while let Some(at) = lower[from..].find(&needle) {
                let start = lower[..from + at].chars().count();
                for h in &mut hit[start..start + needle.chars().count()] {
                    *h = true;
                }
                from += at + needle.len().max(1);
            }
        }
    }
    let mut out: Vec<(String, bool)> = Vec::new();
    for (c, h) in chars.into_iter().zip(hit) {
        match out.last_mut() {
            Some((text, last)) if *last == h => text.push(c),
            _ => out.push((c.to_string(), h)),
        }
    }
    out
}

/// The field a search modal opens with.
fn field_frame(field: &Entity<InputState>, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let p = palette(cx);
    let focused = field.read(cx).focus_handle(cx).is_focused(window);
    let frame = div()
        .id("picker-input")
        .h(px(36.))
        .px(space::MD)
        .rounded(px(8.))
        .bg(p.field);
    let frame = text_input(frame, field, placeholder(field, cx), window, cx);
    focus_frame("picker-input", frame, focused, window, cx)
        .flex()
        .items_center()
        .gap(space::SM)
        .ui_text()
        .text_color(p.text)
        .child(icon(Icon::Search).text_color(p.faint))
        .child(div().flex_1().min_w_0().child(Input::new(field)))
        .test_support()
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let now = cx.background_executor().now();
        let reduce = cx.reduce_motion();
        // Closed, it keeps the results it showed while it fades out.
        if self.open {
            let items = self
                .shown
                .iter()
                .map(|choice| (choice.key(), choice.clone()));
            self.list.sync(items, now, reduce);
        }
        let query = self.field.read(cx).value().to_string();
        // One for every row: it is costly to make.
        let mut matcher = (!matches!(self.source, Source::Grep(_)))
            .then(|| Matcher::new(MatcherConfig::DEFAULT.match_paths()));
        let marked = self.shown.get(self.selected).map(Choice::key);
        let this = cx.entity().downgrade();
        let rows: Vec<AnyElement> = self
            .list
            .rows()
            .map(|row| {
                let choice = row.value;
                let key = row.key.to_string();
                let on_click = this.clone();
                let on_enter = this.clone();
                let enter_key = key.clone();
                let (on_action, action_key) = (this.clone(), key.clone());
                let selected = marked.as_deref() == Some(key.as_str());
                let (name, line) = (choice.label.clone(), choice.detail.clone());
                let leading = div()
                    .flex()
                    .items_center()
                    .pl(px(14. * choice.indent as f32))
                    .child(icon(choice.icon()).size(px(14.)).text_color(p.mute));
                let label = pieces(&choice.before(), &choice.label, &query, matcher.as_mut());
                let row_content = ListRow::new(
                    ElementId::Name(format!("picker-row-{key}").into()),
                    choice.label.clone(),
                )
                .pieces(label)
                .leading(leading)
                .when(!choice.detail.is_empty(), |row| {
                    row.line(choice.detail.clone()).mono_line()
                })
                .marked(selected)
                .decorate(move |row| {
                    let row = list_option(row, name, line, selected);
                    // By its key: a click at its middle would miss a row scrolled out of sight.
                    row.on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        on_action
                            .update(cx, |this, cx| this.pick_key(&action_key, cx))
                            .ok();
                    })
                })
                .on_click(move |_, _, cx| {
                    on_click.update(cx, |this, cx| this.pick_key(&key, cx)).ok();
                })
                .on_enter(move |cx| {
                    on_enter
                        .update(cx, |this, cx| this.mark_key(&enter_key, cx))
                        .ok();
                });
                Item::new(
                    ElementId::Name(format!("picker-item-{}", row.key).into()),
                    row.placement,
                    row_content,
                )
                .into_any_element()
            })
            .collect();
        let nothing = self.open && self.shown.is_empty() && !query.is_empty() && !self.waits();
        let close_with = this.clone();
        let key_with = this.clone();
        Modal::new("picker", self.title)
            .search()
            .open(self.open)
            .on_close(move |_, cx| {
                close_with.update(cx, |this, cx| this.close(None, cx)).ok();
            })
            .on_key(move |event: &KeyDownEvent, _, cx| {
                let by = match event.keystroke.key.as_str() {
                    "down" => 1,
                    "up" => -1,
                    _ => return,
                };
                cx.stop_propagation();
                key_with.update(cx, |this, cx| this.step(by, cx)).ok();
            })
            .scroll(&self.scroll)
            .above(
                div()
                    .key_context("Picker")
                    .on_action(cx.listener(Self::next))
                    .on_action(cx.listener(Self::previous))
                    .on_action(cx.listener(Self::dismiss))
                    .on_action(cx.listener(Self::complete))
                    .child(field_frame(&self.field, window, cx)),
            )
            .children(rows)
            .child(presence(
                "picker-nothing",
                nothing,
                EmptyLine::new(
                    "picker-none",
                    Icon::Search,
                    self.notice
                        .clone()
                        .unwrap_or_else(|| "Nothing matches what is typed.".into()),
                ),
            ))
            .kept(
                div()
                    .id("picker-keys")
                    .flex_none()
                    .px(space::MD)
                    .py(space::SM)
                    .border_t_1()
                    .border_color(p.line)
                    .mono(11.)
                    .text_color(p.faint)
                    .child(self.keys),
            )
    }
}

#[cfg(test)]
impl Picker {
    /// How many files the folder was found to hold, none before it is first listed.
    pub fn files_listed(&self) -> Option<usize> {
        match &self.source {
            Source::Files(folder) => folder.files.as_ref().map(|files| files.len()),
            _ => None,
        }
    }

    /// The rows shown, each as the path matched, and the one selected.
    pub fn rows(&self) -> (Vec<String>, usize) {
        let path = |choice: &Choice| format!("{}{}", choice.before(), choice.label);
        (self.shown.iter().map(path).collect(), self.selected)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it brings gpui's own `test` attribute.
    use super::{
        Checked, Choice, LONGEST, Matcher, MatcherConfig, SHOWN, Search, Stopper, Target, base64,
        best_files, file_choice, grep, kept, list_files, matches, name, pieces, recent_choices,
        regular_files, shown,
    };
    use crate::hidden;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};

    fn found(choices: &[Choice]) -> Vec<(PathBuf, usize, String, String)> {
        choices
            .iter()
            .map(|c| match &c.target {
                Target::Line(path, line) => {
                    (path.clone(), *line, c.label.clone(), c.detail.clone())
                }
                _ => panic!("a search finds lines"),
            })
            .collect()
    }

    #[test]
    fn ripgrep_json_is_read_whatever_the_path_holds() {
        let output = [
            r#"{"type":"begin","data":{"path":{"text":"/w/a:b.md"}}}"#,
            r#"{"type":"match","data":{"path":{"text":"/w/a:b.md"},"lines":{"text":"  x: 1:2  \n"},"line_number":7,"absolute_offset":0,"submatches":[]}}"#,
            r#"{"type":"match","data":{"path":{"bytes":"L24vY2Fm6S5tZA=="},"lines":{"bytes":"Y2Fm6Q=="},"line_number":3,"absolute_offset":0,"submatches":[]}}"#,
            "not json",
            r#"{"type":"summary","data":{}}"#,
            "",
        ]
        .join("\n");
        let choices = matches(Path::new("/w"), output.as_bytes());
        assert_eq!(
            found(&choices),
            vec![
                (
                    PathBuf::from("/w/a:b.md"),
                    7,
                    "x: 1:2".into(),
                    "a:b.md:7".into()
                ),
                (
                    PathBuf::from(OsStr::from_bytes(b"/n/caf\xe9.md")),
                    3,
                    "caf\u{fffd}".into(),
                    "/n/caf\u{fffd}.md:3".into()
                ),
            ]
        );
    }

    #[test]
    fn ripgrep_output_stops_at_the_cap() {
        let line = r#"{"type":"match","data":{"path":{"text":"/w/a.md"},"lines":{"text":"hit"},"line_number":1}}"#;
        let output = format!("{line}\n").repeat(SHOWN + 50);
        assert_eq!(matches(Path::new("/w"), output.as_bytes()).len(), SHOWN);
    }

    #[test]
    fn an_overlong_line_is_skipped_not_kept() {
        let long = format!(
            r#"{{"type":"match","data":{{"path":{{"text":"/w/a.md"}},"lines":{{"text":"{}"}},"line_number":1}}}}"#,
            "x".repeat(LONGEST)
        );
        let short = r#"{"type":"match","data":{"path":{"text":"/w/b.md"},"lines":{"text":"y"},"line_number":2}}"#;
        let output = format!("{long}\n{short}\n");
        let choices = matches(Path::new("/w"), output.as_bytes());
        assert_eq!(found(&choices).len(), 1);
        assert_eq!(choices[0].detail, "b.md:2");
    }

    #[test]
    fn base64_reads_what_ripgrep_writes() {
        assert_eq!(base64("L24vY2Fm6S5tZA==").unwrap(), b"/n/caf\xe9.md");
        assert_eq!(base64("YWJj").unwrap(), b"abc");
        assert_eq!(base64("YQ").unwrap(), b"a");
        assert_eq!(base64("").unwrap(), b"");
        assert!(base64("a*b").is_none());
    }

    /// With ripgrep there, a real search, in names that broke the old parsing.
    #[test]
    fn ripgrep_finds_lines_in_odd_names() {
        let root = std::env::temp_dir().join(format!("rature-grep-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let colon = root.join("a:12:b.md");
        let odd = root.join(OsStr::from_bytes(b"caf\xe9.md"));
        std::fs::write(&colon, "one\nneedle here\n").unwrap();
        std::fs::write(&odd, "needle\n").unwrap();
        let result = grep(&root, "needle", &Search::default());
        std::fs::remove_dir_all(&root).unwrap();
        let Ok(choices) = result else {
            eprintln!("ripgrep is not installed: skipped");
            return;
        };
        let mut found = found(&choices);
        found.sort();
        let mut expected = vec![
            (
                colon,
                2,
                "needle here".to_string(),
                "a:12:b.md:2".to_string(),
            ),
            (odd, 1, "needle".into(), "caf\u{fffd}.md:1".into()),
        ];
        expected.sort();
        assert_eq!(found, expected);
    }

    /// A recent one as the `O` box lists it: its name, its folder, its path.
    fn listed(choices: &[Choice]) -> Vec<(String, String, PathBuf)> {
        choices
            .iter()
            .map(|c| match &c.target {
                Target::Open(path) => (c.label.clone(), c.detail.clone(), path.clone()),
                _ => panic!("the box opens paths"),
            })
            .collect()
    }

    fn open(path: &str) -> Choice {
        Choice {
            label: path.rsplit('/').next().unwrap().into(),
            detail: String::new(),
            indent: 0,
            target: Target::Open(path.into()),
        }
    }

    fn paths(choices: &[Choice]) -> Vec<PathBuf> {
        listed(choices)
            .into_iter()
            .map(|(_, _, path)| path)
            .collect()
    }

    #[test]
    fn the_recent_ones_checked_off_the_main_thread_are_those_listed_on_it_before() {
        let dir = std::env::temp_dir().join(format!("rature-picker-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (file, folder, gone, dangling) = (
            dir.join("a.md"),
            dir.join("notes"),
            dir.join("gone.md"),
            dir.join("dangling.md"),
        );
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&file, "x").unwrap();
        std::os::unix::fs::symlink(dir.join("nowhere.md"), &dangling).unwrap();
        let recent = vec![
            gone.clone(),
            folder.clone(),
            dangling.clone(),
            file.clone(),
            PathBuf::from(OsStr::from_bytes(b"/nowhere/caf\xe9.md")),
        ];
        // As `Picker::open` listed them on the main thread before.
        let before: Vec<(String, String, PathBuf)> = recent
            .iter()
            .filter(|p| p.exists())
            .map(|p| {
                (
                    name(p),
                    p.parent().map(shown).unwrap_or_default(),
                    p.clone(),
                )
            })
            .collect();
        // Checked on another thread, as the background executor does.
        let checked = {
            let recent = recent.clone();
            std::thread::spawn(move || recent_choices(&recent))
                .join()
                .unwrap()
        };
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(listed(&checked), before);
        assert_eq!(
            paths(&checked),
            [folder, file],
            "the order kept, the missing ones and a dangling link left out"
        );
        assert_eq!(checked[0].label, "notes/");
        assert_eq!(checked[1].label, "a.md");
    }

    #[test]
    fn the_box_opens_without_waiting_for_the_check_with_the_recent_ones_last_checked() {
        let mut last = Checked::default();
        let (a, b, new) = (
            PathBuf::from("/notes/a.md"),
            PathBuf::from("/notes/b.md"),
            PathBuf::from("/notes/new.md"),
        );
        assert!(
            last.meanwhile(&[a.clone(), b.clone()]).is_empty(),
            "nothing before any check"
        );
        let n = last.ask();
        assert!(last.offer(n, &[open("/notes/a.md"), open("/notes/b.md")]));
        // The check held as a slow disk would hold it: the box lists at once what the last one
        // found, in the order the recent ones have now, then the check's land.
        let (release, held) = std::sync::mpsc::channel::<()>();
        let checking = std::thread::spawn(move || {
            held.recv().unwrap();
            vec![open("/notes/new.md"), open("/notes/b.md")]
        });
        let n = last.ask();
        let recent = [new.clone(), b.clone(), a.clone()];
        assert_eq!(
            paths(&last.meanwhile(&recent)),
            [b.clone(), a],
            "one opened since waits for the check"
        );
        assert!(!checking.is_finished(), "listed while the check is held");
        release.send(()).unwrap();
        let there = checking.join().unwrap();
        assert!(last.offer(n, &there));
        assert_eq!(paths(&last.meanwhile(&recent)), [new, b]);
    }

    #[test]
    fn a_check_that_lands_after_a_later_one_is_let_go() {
        let mut last = Checked::default();
        let (older, later) = (last.ask(), last.ask());
        let recent = [
            PathBuf::from("/notes/old.md"),
            PathBuf::from("/notes/new.md"),
        ];
        assert!(last.offer(later, &[open("/notes/new.md")]));
        assert!(!last.offer(older, &[open("/notes/old.md")]));
        assert_eq!(
            paths(&last.meanwhile(&recent)),
            [PathBuf::from("/notes/new.md")]
        );
    }

    #[test]
    fn the_recent_ones_checked_keep_the_row_the_keys_moved_to() {
        let checked = [open("/notes/a.md"), open("/notes"), open("/notes/b.md")];
        let key = |path: &str| Some(open(path).key());
        // Not moved: where a new list puts it, the top.
        assert_eq!(kept(None, &checked), None);
        assert_eq!(kept(key("/notes/b.md"), &checked), Some(2));
        assert_eq!(kept(key("/notes"), &checked), Some(1));
        // Gone since: the top.
        assert_eq!(kept(key("/notes/gone.md"), &checked), None);
    }

    #[test]
    fn the_box_checks_the_recent_ones_only_off_the_main_thread() {
        // Without a window, a guard on the source: whether a recent one is there, or a folder,
        // is read only in `recent_choices`, which runs only on the background executor.
        let code = include_str!("picker.rs")
            .split_once("#[cfg(test)]")
            .expect("the tests' module")
            .0;
        let lines = |word: &str| -> Vec<&str> {
            code.lines()
                .filter(|line| line.contains(word) && !line.trim_start().starts_with("//"))
                .map(str::trim)
                .collect()
        };
        assert_eq!(
            lines("recent_choices("),
            [
                ".spawn(async move { recent_choices(&recent) });",
                "fn recent_choices(recent: &[PathBuf]) -> Vec<Choice> {",
            ]
        );
        assert_eq!(lines(".exists()"), [".filter(|p| p.exists())"]);
        let from = code.find("pub fn open(").unwrap();
        let open = &code[from..from + code[from..].find("\n    }\n").unwrap()];
        for disk in ["name(", ".exists()", ".is_dir()", ".is_file()", "fs::"] {
            assert!(!open.contains(disk), "{disk} in Picker::open");
        }
    }

    /// The files of `/notes`, as listed there.
    fn files(paths: &[&str]) -> Vec<Choice> {
        let root = Path::new("/notes");
        paths
            .iter()
            .map(|path| file_choice(root, &root.join(path)))
            .collect()
    }

    /// The paths of `choices` in their folder.
    fn inside(choices: &[Choice]) -> Vec<String> {
        choices
            .iter()
            .map(|c| format!("{}{}", c.before(), c.label))
            .collect()
    }

    #[test]
    fn ca_tes_finds_canvas_test_canvas_first() {
        let files = files(&[
            "README.md",
            "canvas/other.canvas",
            "case/latest.md",
            "cat-tests.md",
            "notes/scale-tests.md",
            "test.canvas",
            "canvas/test.canvas",
        ]);
        // Read last or not, the best match comes first.
        for read in [vec![], vec![PathBuf::from("/notes/case/latest.md")]] {
            let best = inside(&best_files(&files, &read, "ca tes"));
            assert_eq!(best[0], "canvas/test.canvas", "{best:?}");
            assert!(!best.contains(&"README.md".to_string()), "{best:?}");
        }
    }

    #[test]
    fn with_nothing_typed_the_files_read_last_come_first() {
        let files = files(&["a.md", "b.md", "docs/c.md", "docs/d.md"]);
        let read = [
            "/notes/docs/d.md",
            "/elsewhere/x.md",
            "/notes/gone.md",
            "/notes/b.md",
        ]
        .map(PathBuf::from);
        for nothing in ["", "  "] {
            assert_eq!(
                inside(&best_files(&files, &read, nothing)),
                ["docs/d.md", "b.md", "a.md", "docs/c.md"],
                "the latest first, then the others as listed, none that is not listed"
            );
        }
    }

    #[test]
    fn dotfiles_and_ignored_files_are_found_but_nothing_in_an_ignored_folder() {
        let root = std::env::temp_dir().join(format!("rature-finder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for folder in [
            "docs/deep",
            "docs/target",
            "target",
            ".github",
            ".git",
            "node_modules",
        ] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        std::fs::write(root.join(".gitignore"), "target/\n*.log\n.env\n").unwrap();
        std::fs::write(root.join("docs/.gitignore"), "draft.md\n").unwrap();
        for file in [
            "a.md",
            "b.log",
            ".env",
            ".github/ci.yml",
            ".git/config",
            "node_modules/x.md",
            "target/out.md",
            "docs/target/out.md",
            "docs/b.canvas",
            "docs/draft.md",
            "docs/deep/c.png",
        ] {
            std::fs::write(root.join(file), "").unwrap();
        }
        std::os::unix::fs::symlink(root.join("a.md"), root.join("link.md")).unwrap();
        std::os::unix::fs::symlink(root.join("nowhere"), root.join("dangling.md")).unwrap();
        let default = hidden::DEFAULT.map(String::from);
        let listed = list_files(&root, &default);
        // Read last, a file left out stays out.
        let best = best_files(&listed, &[root.join("target/out.md")], "");
        let fewer = list_files(&root, &[".git*".into(), "docs".into(), "[a".into()]);
        // Where a link's file is looked for, neither is.
        let mut linked = regular_files(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let shown = [
            ".env",
            ".github/ci.yml",
            ".gitignore",
            "a.md",
            "b.log",
            "docs/.gitignore",
            "docs/b.canvas",
            "docs/deep/c.png",
            "docs/draft.md",
            "link.md",
        ];
        assert_eq!(inside(&listed), shown);
        assert_eq!(inside(&best), shown);
        assert_eq!(
            inside(&fewer),
            [".env", "a.md", "b.log", "link.md", "node_modules/x.md"]
        );
        linked.sort();
        let plain = [
            "a.md",
            "docs/b.canvas",
            "docs/deep/c.png",
            "node_modules/x.md",
        ];
        assert_eq!(linked, plain.map(|file| root.join(file)));
    }

    #[test]
    fn the_letters_matched_in_the_folder_leave_those_of_the_name_marked() {
        let mut matcher = Matcher::new(MatcherConfig::DEFAULT.match_paths());
        let marked = pieces("canvas/", "test.canvas", "ca tes", Some(&mut matcher));
        let expected = [("tes".to_string(), true), ("t.canvas".to_string(), false)];
        assert_eq!(marked, expected);
    }

    #[test]
    fn the_finder_lists_and_matches_only_off_the_main_thread() {
        // A guard on the source, beside the window's test: neither the walk of the folder nor
        // the match of its files runs but on the background executor.
        let code = include_str!("picker.rs")
            .split_once("#[cfg(test)]")
            .expect("the tests' module")
            .0;
        for (word, called) in [
            (
                "list_files(",
                ".spawn(async move { list_files(&folder, &entries) })",
            ),
            (
                "best_files(",
                ".spawn(async move { best_files(&files, &read, &query) });",
            ),
        ] {
            let calls: Vec<&str> = code
                .lines()
                .map(str::trim)
                .filter(|line| line.contains(word) && !line.starts_with("fn "))
                .collect();
            assert_eq!(calls, [called]);
        }
    }

    #[test]
    fn a_stopped_search_does_not_start() {
        let search = Search::default();
        drop(Stopper(search.clone()));
        assert!(grep(Path::new("/"), "x", &search).unwrap().is_empty());
    }
}
