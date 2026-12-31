//! A folder's tree, beside the reader: all it holds but what the setting `hidden` leaves out, what
//! `.gitignore` ignores greyed. It follows the folder as files come and go, and a dot marks a
//! Markdown file or a canvas changed since it was last read. A folder is read and watched only
//! while it is open.
//!
//! A note, a canvas or a folder is made from it, by its "+" button or a right click, its name
//! typed in place; a file or a folder is renamed there too (`F2`), or deleted (`Delete`), which
//! the window confirms. What is written is `files`'s; the tree shows it as its watcher sees it.
//! A right click opens the file manager there too (`file_manager`).
//!
//! A file's row is dragged onto a canvas to make a card of it there ([`TreeFile`]); let go
//! within a few pixels of its press, on no canvas, the drag is the click it was meant to be.
//!
//! Assistive technology sees it as a tree of items (`docs/accessibility.md`), which it can click,
//! expand and collapse.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui_kit::accesskit::ActionData;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ignore::IncrementalIgnore;

use std::f32::consts::FRAC_PI_2;

use crate::canvas::same_canvas;
use crate::file_manager::{self, Desktop};
use crate::files::{self, Kind};
use crate::formats::{self, is_markdown};
use crate::hidden::Hidden;
use crate::icons;
use crate::kit::{placeholder, text_input, text_width};
use crate::open_menu::{OpenMenu, Settle};
use crate::reader::settings_button;
use crate::transition::{Highlight, Sight};
use crate::{canvas_changes, comment_desk, config::Config, fsio, state, watch};
use gpui_design_system::color::{TEXT_CONTRAST, mix, readable};
use gpui_design_system::field::follow_theme;
use gpui_design_system::listing::{Item, Listing, Placement};
use gpui_design_system::motion::PANEL;
use gpui_design_system::rows::turning;
use gpui_design_system::toast::{Toast, toast};
use gpui_design_system::typography::BODY;
use gpui_design_system::{
    Button, Icon, Menu, MenuItem, Palette, Type, icon, layer, palette, selectable, space,
};
use gpui_kit::base::input::{Input, InputEvent, InputState};

actions!(
    tree,
    [
        Down, Up, Open, Close, First, Last, Rename, Delete, CancelName
    ]
);

/// What the "+" button and a right click on a folder make, in that order.
const NEW: [(&str, &str, Icon, Kind); 4] = [
    ("new-note", "New note", icons::NEW_NOTE, Kind::Note),
    ("new-deck", "New presentation", icons::NEW_DECK, Kind::Deck),
    ("new-canvas", "New canvas", icons::NEW_CANVAS, Kind::Canvas),
    ("new-folder", "New folder", icons::NEW_FOLDER, Kind::Folder),
];

/// What opens the file manager, in the menu of `⋯` and in a right click's.
const OPEN_FOLDER: (&str, &str, Icon) = ("open-folder", "Open folder", icons::FOLDER_OPEN);

/// What the dot of a changed file says to who does not see it.
const CHANGED: &str = "Changed since it was last read";

/// What the grey of an ignored file says to who does not see it.
const IGNORED: &str = "Ignored by git";

/// The contrast of an ignored row's name: fainter than any other, still made out.
const IGNORED_CONTRAST: f32 = 3.;

/// How long a canvas's check waits before it looks again whether Rature still writes it.
const WRITING: Duration = Duration::from_millis(20);

/// A row's height, which the highlight of the file being read is placed by.
const ROW: f32 = 28.;

/// What the header draws beside the folder's name and its `⋯` button. What is left out makes room
/// for the name; ⚙ and `+` are in the menu of `⋯` too, so that nothing is ever out of reach.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Header {
    /// "Open" in words, not its icon alone.
    label: bool,
    /// The folder's icon, before its name.
    folder: bool,
    gear: bool,
    add: bool,
}

impl Header {
    /// From all of it to the least, in the order things give way to the name.
    const FITS: [Self; 5] = [
        Self::of(true, true, true, true),
        Self::of(false, true, true, true),
        Self::of(false, false, true, true),
        Self::of(false, false, false, true),
        Self::of(false, false, false, false),
    ];
    /// An icon button's side, and the space between two.
    const BUTTON: f32 = 28.;
    const GAP: f32 = 2.;
    /// The room that lets a name be known, about a dozen letters: one too long to be whole
    /// whatever gives way takes no more buttons away once it has it.
    const KNOWN: f32 = 96.;

    const fn of(label: bool, folder: bool, gear: bool, add: bool) -> Self {
        Self {
            label,
            folder,
            gear,
            add,
        }
    }

    /// What a header `width` wide draws beside a name `name` wide: the most that leaves the name
    /// whole, else the most that lets it be known. `open` is how wide "Open" is in words, none
    /// while it and ⚙ stand elsewhere.
    fn fit(width: f32, name: f32, open: Option<f32>) -> Self {
        let leaves = |room: f32| {
            Self::FITS
                .into_iter()
                .find(|header| header.room(width, open) >= room)
        };
        leaves(name)
            .or_else(|| leaves(Self::KNOWN))
            .unwrap_or(Self::FITS[4])
    }

    /// The space before the name: less of it once even `+` gave way.
    fn before(self) -> Pixels {
        if self.add { space::LG } else { space::SM }
    }

    /// The room left to the name.
    fn room(self, width: f32, open: Option<f32>) -> f32 {
        let sm = f32::from(space::SM);
        let folder = if self.folder { 14. + sm } else { 0. };
        // `⋯`, always there, then each of the others with the gap beside it.
        let mut buttons = Self::BUTTON;
        if self.add {
            buttons += Self::GAP + Self::BUTTON;
        }
        if let Some(words) = open {
            buttons += Self::GAP + if self.label { words } else { Self::BUTTON };
            if self.gear {
                buttons += Self::GAP + Self::BUTTON;
            }
        }
        width - f32::from(self.before()) - folder - sm - buttons - sm
    }
}

pub fn bind_keys(cx: &mut App) {
    let at = Some("Tree");
    cx.bind_keys([
        KeyBinding::new("j", Down, at),
        KeyBinding::new("down", Down, at),
        KeyBinding::new("k", Up, at),
        KeyBinding::new("up", Up, at),
        KeyBinding::new("l", Open, at),
        KeyBinding::new("enter", Open, at),
        KeyBinding::new("right", Open, at),
        KeyBinding::new("h", Close, at),
        KeyBinding::new("left", Close, at),
        KeyBinding::new("g g", First, at),
        KeyBinding::new("shift-g", Last, at),
        KeyBinding::new("f2", Rename, at),
        KeyBinding::new("delete", Delete, at),
        // The field's own Escape lets go of nothing first: the name typed is then let go.
        KeyBinding::new("escape", CancelName, Some("TreeName")),
    ]);
}

pub enum TreeEvent {
    Open(PathBuf),
    /// A note or a canvas was made: to be opened, a note to be written in.
    Created(PathBuf, Kind),
    /// `from` is to be named `name`: the window lets go of what it writes in it first, then
    /// renames it and tells the tree ([`Tree::renamed`], [`Tree::refuse`]).
    Rename {
        from: PathBuf,
        name: String,
    },
    /// `path` is to be deleted, once the window has asked.
    Delete(PathBuf),
    /// Something changed in the folders shown open.
    Changed,
}

/// What a name is being typed for.
#[derive(Clone)]
enum Named {
    /// A new note, canvas or folder, in this folder.
    New(Kind, PathBuf),
    Rename(PathBuf),
}

/// A name typed in place, in the tree's rows, and why it cannot be one, if it cannot.
struct Naming {
    named: Named,
    field: Entity<InputState>,
    error: Option<String>,
    /// The field lost the keys to a click elsewhere: what follows leaves them there.
    blurred: bool,
    _subscription: Subscription,
}

/// What a menu entry of the tree does.
#[derive(Clone)]
enum Act {
    New(Kind, PathBuf),
    Rename(PathBuf),
    Delete(PathBuf),
    /// The file manager on a folder, or on a file's folder.
    OpenFolder(Entry),
}

impl EventEmitter<TreeEvent> for Tree {}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    dir: bool,
    /// Ignored by git, itself or a folder it is in: greyed.
    ignored: bool,
}

/// A file dragged from the tree: dropped onto a canvas, it makes a card there. Drawn under the
/// pointer as it goes, its icon and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeFile {
    pub path: PathBuf,
    /// Set by the canvas it is dropped onto; otherwise a drag let go close by is a click.
    taken: Rc<Cell<bool>>,
}

impl TreeFile {
    /// What a row gives to drag: a file, never a folder.
    fn of(entry: &Entry) -> Option<Self> {
        (!entry.dir).then(|| Self {
            path: entry.path.clone(),
            taken: Rc::default(),
        })
    }

    /// Said by the canvas it was dropped onto.
    pub fn take(&self) {
        self.taken.set(true);
    }
}

/// How far from its press a drag from a row may be let go and still be a click, in pixels: a
/// hand that shakes a little.
const CLICK_SLOP: f32 = 8.;

/// Whether a drag from a file's row, pressed at `from` and let go at `to`, opens the file as a
/// click does: let go within [`CLICK_SLOP`], and taken by no canvas.
fn opens_as_click(from: Point<Pixels>, to: Point<Pixels>, taken: bool) -> bool {
    let (dx, dy) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
    !taken && dx.hypot(dy) <= CLICK_SLOP
}

/// A file being dragged from the tree, and where its row was pressed.
struct Dragging {
    file: TreeFile,
    from: Point<Pixels>,
}

impl Render for TreeFile {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(ROW))
            .px(space::SM)
            .rounded(px(6.))
            .border_1()
            .border_color(p.side)
            .bg(p.bg)
            .text_color(p.text)
            .child(icon(formats::file_icon(&self.path)).text_color(p.faint))
            .child(name)
    }
}

pub struct Tree {
    root: PathBuf,
    children: HashMap<PathBuf, Vec<Entry>>,
    open: HashSet<PathBuf>,
    selected: Option<PathBuf>,
    current: Option<PathBuf>,
    changed: HashSet<PathBuf>,
    /// What the tree leaves out: the setting's entries, and those ready to be compared.
    hidden: (Vec<String>, Hidden),
    /// The folders above the root whose `.gitignore` counts in it, watched too.
    above: Vec<PathBuf>,
    /// The files being checked, each with the number of its latest check: the only one whose
    /// answer counts, as an older one may end after it.
    checking: HashMap<PathBuf, u64>,
    checks: u64,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The selected row is asked into view: the next frame scrolls to it, which alone knows its
    /// place among all it draws (the highlight, a new item's row, the rows folding away).
    aim: bool,
    /// The rows as drawn: a folder's rows unfold as it opens and fold away as it closes, so that
    /// what is below slides both ways.
    list: Listing<(Entry, usize)>,
    /// The rows of the last frame but those leaving, by key; none before the first frame.
    drawn: Option<HashSet<String>>,
    /// The rows of the first frame that never left: nothing is below them to slide, and they rise
    /// in at their full size.
    first: HashSet<String>,
    /// The folders of the file being read were opened for it: until when the scroll follows its
    /// row as they unfold, known from the first frame that draws them.
    revealing: Option<Option<Instant>>,
    /// The background of the file being read, drawn under the rows: it slides from one row to
    /// the next as another file is opened.
    highlight: Highlight<PathBuf>,
    /// The folders shown open, each watched alone: the events, and the worker that adds and
    /// removes the watches off the main thread.
    watch: Option<(watch::Folders, Task<()>, Task<()>)>,
    /// What can be done with the folder itself, from the header: its "⋯" button, or a click on
    /// its name; and what `+` and ⚙ do, which leave the header when the name needs their room.
    actions: Entity<Menu>,
    /// The header's "+": a note, a canvas or a folder made in the folder selected.
    add: Entity<Menu>,
    /// The window's "Open" menu, with ⚙ beside it, while the header is where they stand
    /// (`open_menu::place`): the window hands it over, and takes it back for the content's bar.
    open_menu: Option<Entity<OpenMenu>>,
    /// The folder's name as the header last drew it, whole or cut: what the tests read.
    #[cfg_attr(not(test), allow(dead_code))]
    name_drawn: Option<TextLayout>,
    /// The menu a right click opened: where, and on which row (none: the folder shown).
    context: Option<(Point<Pixels>, Option<Entry>)>,
    /// What held the keys before the menu open, or about to be: one of the three at a time.
    before: Option<WeakFocusHandle>,
    /// The page beside the tree, which gets the keys when what held them is gone.
    page: FocusHandle,
    /// Leaves the block being edited, which would take the keys for the page as it ends, from a
    /// menu just opened.
    settle: Settle,
    naming: Option<Naming>,
    /// Where a file's row was last pressed: where a drag from it starts.
    pressed: Option<Point<Pixels>>,
    dragging: Option<Dragging>,
    /// What opens the file manager.
    desktop: Desktop,
    _subscriptions: Vec<Subscription>,
}

impl Tree {
    /// The tree of `root`, beside `page`; `settle` leaves the block being edited there.
    pub fn new(
        root: PathBuf,
        page: FocusHandle,
        settle: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let watch = match watch::Folders::new() {
            Ok((folders, mut events, work)) => {
                let worker = cx.background_executor().spawn(work);
                let task = cx.spawn(async move |this, cx| {
                    while let Some(mut paths) = events.next().await {
                        while let Ok(more) = events.try_recv() {
                            paths.extend(more);
                        }
                        if this.update(cx, |this, cx| this.touched(paths, cx)).is_err() {
                            break;
                        }
                    }
                });
                Some((folders, task, worker))
            }
            Err(error) => {
                eprintln!("rature: {}: not followed: {error}", root.display());
                None
            }
        };
        let tree = cx.entity().downgrade();
        let actions = cx.new(|cx| folder_actions(&root, tree.clone(), cx));
        let add = cx.new(|cx| add_menu(tree, cx));
        let focus = cx.focus_handle();
        // The keys gone elsewhere (a shortcut, another window), a menu goes: `Esc` would no
        // longer reach it.
        let mut subscriptions = vec![cx.on_focus_out(&focus, window, |this, _, window, cx| {
            this.close_context(window, cx)
        })];
        for menu in [&actions, &add] {
            subscriptions.push(cx.observe_in(menu, window, Self::menu_changed));
            let (held, menu) = (menu.focus_handle(cx), menu.downgrade());
            subscriptions.push(cx.on_focus_out(&held, window, move |_, _, _, cx| {
                menu.update(cx, |menu, cx| menu.close(cx)).ok();
            }));
        }
        subscriptions.push(cx.observe_global::<Config>(Self::configured));
        if let Some(desk) = comment_desk::desk(cx) {
            subscriptions.push(cx.observe(&desk, |_, _, cx| cx.notify()));
        }
        let entries = hidden(cx);
        let mut tree = Self {
            hidden: (entries.clone(), Hidden::new(&entries)),
            above: rules_above(&root),
            root: root.clone(),
            children: HashMap::new(),
            open: HashSet::from([root.clone()]),
            selected: None,
            current: None,
            changed: HashSet::new(),
            checking: HashMap::new(),
            checks: 0,
            focus,
            scroll: ScrollHandle::new(),
            aim: false,
            list: Listing::default(),
            drawn: None,
            first: HashSet::new(),
            revealing: None,
            highlight: Highlight::default(),
            watch,
            actions,
            add,
            open_menu: None,
            name_drawn: None,
            context: None,
            before: None,
            page,
            settle: Box::new(settle),
            naming: None,
            pressed: None,
            dragging: None,
            desktop: file_manager::desktop(),
            _subscriptions: subscriptions,
        };
        tree.load(&root, cx);
        tree.follow_open();
        tree
    }

    /// The setting changed: what it leaves out goes and what it no longer does comes, at once.
    fn configured(&mut self, cx: &mut Context<Self>) {
        let entries = hidden(cx);
        if entries == self.hidden.0 {
            return;
        }
        let hidden = Hidden::new(&entries);
        self.hidden = (entries, hidden);
        let root = self.root.clone();
        self.load_open(&root, cx);
        // Nothing is made in, nor done to, a row that is no longer there.
        if self.selected_row(&self.rows()).is_none() {
            self.selected = None;
        }
        self.follow_open();
        cx.emit(TreeEvent::Changed);
        cx.notify();
    }

    /// Watches the folders shown open, and those alone; and those above whose rules count here.
    fn follow_open(&mut self) {
        let mut wanted = shown_folders(&self.root, &self.open, &self.children);
        wanted.extend(self.above.iter().cloned());
        if let Some((folders, ..)) = &mut self.watch {
            folders.set(wanted);
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The window's "Open" menu and ⚙ in the header, or out of it.
    pub fn set_open_menu(&mut self, menu: Option<Entity<OpenMenu>>, cx: &mut Context<Self>) {
        self.open_menu = menu;
        cx.notify();
    }

    /// What the header draws beside `name`, at the width the tree is given.
    fn header(&self, name: &str, window: &Window, cx: &App) -> Header {
        let width = match cx.try_global::<Config>() {
            Some(config) => config.tree_width,
            None => Config::default().tree_width,
        };
        // A pixel more: the layout is rounded to whole ones.
        let name = text_width(name, BODY, FontWeight::MEDIUM, window).ceil() + 1.;
        let open = self.open_menu.is_some();
        Header::fit(width, name, open.then(|| OpenMenu::labelled_width(window)))
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// What is being typed, in the page or in a name here, is ended before a menu opens: ending
    /// later, it would take the keys from it.
    fn put_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.settle)(window, cx);
        if self.naming.is_some() {
            window.focus(&self.focus, cx);
            self.blurred(window, cx);
        }
    }

    /// Notes what holds the keys, for the menu about to open.
    fn remember(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.before = window.focused(cx).map(|focused| focused.downgrade());
    }

    /// The keys go back to what held them before the menu; the page if nothing did, or if it is
    /// gone since.
    fn give_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.before.take().and_then(|before| before.upgrade());
        let back = before.unwrap_or_else(|| self.page.clone());
        window.focus(&back, cx);
    }

    /// One of the header's menus changed: closed with the keys still on it (`Esc`, a click
    /// outside, an entry that took them nowhere), it gives them back.
    fn menu_changed(&mut self, menu: Entity<Menu>, window: &mut Window, cx: &mut Context<Self>) {
        let menu = menu.read(cx);
        if !menu.is_open() && menu.focus_handle(cx).is_focused(window) {
            self.give_back(window, cx);
        }
    }

    /// Opens the menu of a right click, on `on`'s row or under the rows.
    fn open_context(
        &mut self,
        at: Point<Pixels>,
        on: Option<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put_down(window, cx);
        self.remember(window, cx);
        self.context = Some((at, on));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The menu of a right click goes, if it is open; the keys go back unless they left the tree.
    fn close_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.context.take().is_none() {
            return;
        }
        if self.focus.is_focused(window) {
            self.give_back(window, cx);
        }
        cx.notify();
    }

    /// Every menu of the tree goes, the keys given back at once: another thing is about to take
    /// them, and to give them back in turn.
    pub fn close_menus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_context(window, cx);
        for menu in [self.actions.clone(), self.add.clone()] {
            if menu.read(cx).is_open() {
                menu.update(cx, |menu, cx| menu.close(cx));
                self.menu_changed(menu, window, cx);
            }
        }
    }

    fn load(&mut self, folder: &Path, cx: &mut Context<Self>) {
        self.list_folders(folder, false, cx);
    }

    /// Lists `folder`, and the folders open inside it: what changed there while it was closed, or
    /// the rules they are listed by, is not known otherwise.
    fn load_open(&mut self, folder: &Path, cx: &mut Context<Self>) {
        self.list_folders(folder, true, cx);
    }

    fn list_folders(&mut self, folder: &Path, inside: bool, cx: &mut Context<Self>) {
        let mut lister = Lister::new(&self.root, self.hidden.1.clone());
        let mut files = Vec::new();
        let mut left = vec![folder.to_path_buf()];
        while let Some(folder) = left.pop() {
            let entries = lister.list(&folder);
            for entry in &entries {
                if entry.dir {
                    if inside && self.open.contains(&entry.path) {
                        left.push(entry.path.clone());
                    }
                } else if has_dot(&entry.path) {
                    files.push(entry.path.clone());
                }
            }
            self.children.insert(folder, entries);
        }
        self.check(files, cx);
    }

    /// Finds, off the main thread, which of `files` changed since they were last read.
    fn check(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        self.checks += 1;
        let check = self.checks;
        for path in &files {
            self.checking.insert(path.clone(), check);
        }
        let executor = cx.background_executor().clone();
        let checked = cx.background_executor().spawn(async move {
            let mut checked = Vec::with_capacity(files.len());
            for path in files {
                // On the disk before it is marked read: looked at between the two, the user's own
                // change would have the dot.
                while canvas_changes::being_written(&path) {
                    executor.timer(WRITING).await;
                }
                let changed = match state::last_read(&path) {
                    Some(old) => text_of(&path).is_ok_and(|now| differs(&path, &old, &now)),
                    None => false,
                };
                checked.push((path, changed));
            }
            checked
        });
        cx.spawn(async move |this, cx| {
            let checked = checked.await;
            this.update(cx, |this, cx| {
                for (path, changed) in checked {
                    if this.checking.get(&path) != Some(&check) {
                        continue;
                    }
                    this.checking.remove(&path);
                    if changed {
                        this.changed.insert(path);
                    } else {
                        this.changed.remove(&path);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Something changed under the root: the folders that hold it are listed again; all those
    /// open when it is what git ignores.
    fn touched(&mut self, mut paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // Of the folders above, only their rules matter.
        paths.retain(|path| path.starts_with(&self.root) || is_rules(path));
        if paths.is_empty() {
            return;
        }
        if paths.iter().any(|path| is_rules(path)) {
            let root = self.root.clone();
            self.load_open(&root, cx);
        }
        let mut folders = HashSet::new();
        let mut files = Vec::new();
        for path in paths {
            if let Some(parent) = path.parent()
                && self.children.contains_key(parent)
            {
                folders.insert(parent.to_path_buf());
            }
            if has_dot(&path) {
                files.push(path);
            }
        }
        for folder in folders {
            self.load(&folder, cx);
        }
        self.check(files, cx);
        // An open folder removed is watched no more.
        self.follow_open();
        cx.emit(TreeEvent::Changed);
        cx.notify();
    }

    /// The file was marked read, or written: its dot is checked again.
    pub fn recheck(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.check(vec![path], cx);
    }

    /// Shows `path` as the file being read: its folders open, and it selected.
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !path.starts_with(&self.root) {
            return;
        }
        let mut folder = path.parent();
        let mut folders = Vec::new();
        while let Some(f) = folder {
            folders.push(f.to_path_buf());
            if f == self.root {
                break;
            }
            folder = f.parent();
        }
        let shown = shown_folders(&self.root, &self.open, &self.children);
        for f in folders.into_iter().rev() {
            // Not watched while it was closed: listed again.
            if !shown.contains(&f) {
                self.load_open(&f, cx);
                self.revealing = Some(None);
            }
            self.open.insert(f);
        }
        self.follow_open();
        self.current = Some(path.to_path_buf());
        self.selected = Some(path.to_path_buf());
        self.aim = true;
        cx.notify();
    }

    fn rows(&self) -> Vec<(Entry, usize)> {
        let mut rows = Vec::new();
        self.walk(&self.root, 0, &mut rows);
        rows
    }

    fn walk(&self, folder: &Path, depth: usize, rows: &mut Vec<(Entry, usize)>) {
        for entry in self.children.get(folder).into_iter().flatten() {
            rows.push((entry.clone(), depth));
            if entry.dir && self.open.contains(&entry.path) {
                self.walk(&entry.path, depth + 1, rows);
            }
        }
    }

    fn selected_row(&self, rows: &[(Entry, usize)]) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        rows.iter().position(|(e, _)| &e.path == selected)
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some((entry, _)) = self.rows().get(row) {
            self.selected = Some(entry.path.clone());
            self.aim = true;
            cx.notify();
        }
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows();
        let next = self
            .selected_row(&rows)
            .map_or(0, |r| (r + 1).min(rows.len().saturating_sub(1)));
        self.select(next, cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows();
        let previous = self.selected_row(&rows).map_or(0, |r| r.saturating_sub(1));
        self.select(previous, cx);
    }

    fn first(&mut self, _: &First, _: &mut Window, cx: &mut Context<Self>) {
        self.select(0, cx);
    }

    fn last(&mut self, _: &Last, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.rows().len().saturating_sub(1);
        self.select(last, cx);
    }

    fn open_selected(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.selected.clone() {
            self.activate(path, cx);
        }
    }

    fn activate(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.selected = Some(path.clone());
        if path.is_dir() {
            if !self.open.remove(&path) {
                // Listed again: it was not watched while it was closed.
                self.load_open(&path, cx);
                self.open.insert(path);
            }
            self.follow_open();
        } else {
            cx.emit(TreeEvent::Open(path));
        }
        cx.notify();
    }

    /// What assistive technology asks of `path`'s row, wherever it is scrolled to: a click, or its
    /// folder open (`Some(true)`) or closed. As a click does, it gives the tree the keys, closes a
    /// right click's menu, and only ends the typing of a name.
    fn asked(
        &mut self,
        path: &Path,
        open: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_context(window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
        let done = open.is_some_and(|open| open == self.open.contains(path));
        if self.naming.is_none() && !done {
            self.activate(path.to_path_buf(), cx);
        }
    }

    /// A file's row is dragged, `at` the pointer when it started.
    fn drag_started(&mut self, file: TreeFile, at: Point<Pixels>, cx: &mut Context<Self>) {
        let from = self.pressed.take().unwrap_or(at);
        self.dragging = Some(Dragging { file, from });
        cx.notify();
    }

    /// The button let go `at`, a drag under way (`dragged`) or not, once any drop is done: a
    /// drag from a row that no canvas took, let go close by, opens its file.
    fn drag_ended(&mut self, dragged: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(Dragging { file, from }) = self.dragging.take() else {
            return;
        };
        if dragged && self.naming.is_none() && opens_as_click(from, at, file.taken.get()) {
            self.activate(file.path, cx);
        }
        cx.notify();
    }

    /// The button let go anywhere in the window, for a drag from the tree. Listened to at every
    /// frame, whatever is dragged: gpui-fast does not draw between two events, and a drag may
    /// start and end before the next frame.
    fn drag_watch(&self, cx: &mut Context<Self>) -> AnyElement {
        let tree = cx.entity().downgrade();
        let watch = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let (dragged, at, tree) = (cx.has_active_drag(), event.position, tree.clone());
                    // After the drop: a canvas has taken the file by then, or nothing has.
                    cx.defer(move |cx| {
                        tree.update(cx, |this, cx| this.drag_ended(dragged, at, cx))
                            .ok();
                    });
                });
            },
        )
        .absolute()
        .size_0();
        watch.into_any_element()
    }

    fn close(&mut self, _: &Close, _: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        if selected.is_dir() && self.open.contains(&selected) {
            self.open.remove(&selected);
        } else if let Some(parent) = selected.parent()
            && parent != self.root
            && parent.starts_with(&self.root)
        {
            self.open.remove(parent);
            self.selected = Some(parent.to_path_buf());
            self.aim = true;
        }
        self.follow_open();
        cx.notify();
    }

    /// The folder a new item goes in: the one selected, or the selected file's, else the folder
    /// shown.
    fn target_folder(&self) -> PathBuf {
        let folder = self.selected.as_ref().and_then(|path| {
            let dir = self.is_folder(path);
            if dir {
                Some(path.as_path())
            } else {
                path.parent()
            }
        });
        match folder {
            Some(folder) if folder.starts_with(&self.root) => folder.to_path_buf(),
            _ => self.root.clone(),
        }
    }

    /// Whether the tree lists `path` as a folder.
    fn is_folder(&self, path: &Path) -> bool {
        path == self.root
            || path.parent().is_some_and(|parent| {
                self.children
                    .get(parent)
                    .into_iter()
                    .flatten()
                    .any(|e| e.dir && e.path == path)
            })
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.close_context(window, cx);
        match act {
            Act::New(kind, folder) => self.start_naming(Named::New(kind, folder), window, cx),
            Act::Rename(path) => self.start_naming(Named::Rename(path), window, cx),
            Act::Delete(path) => cx.emit(TreeEvent::Delete(path)),
            Act::OpenFolder(on) => self.open_folder(on, cx),
        }
        cx.notify();
    }

    /// Opens the file manager on `on`, off the main thread; the window says why when it cannot.
    fn open_folder(&self, on: Entry, cx: &mut Context<Self>) {
        let open = file_manager::open(on.path, on.dir, self.desktop.clone());
        let opened = cx.background_executor().spawn(open);
        cx.spawn(async move |_, cx| {
            if let Err(why) = opened.await {
                cx.update(|cx| toast(Toast::failure(why), cx));
            }
        })
        .detach();
    }

    fn rename_selected(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.selected.clone().filter(|p| *p != self.root) {
            self.start_naming(Named::Rename(path), window, cx);
        }
    }

    fn delete_selected(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.selected.clone().filter(|p| *p != self.root) {
            cx.emit(TreeEvent::Delete(path));
        }
    }

    /// A field in the rows for the name: empty for a new item, in the folder it goes in, opened;
    /// the name it has for a rename, all but its extension selected.
    fn start_naming(&mut self, named: Named, window: &mut Window, cx: &mut Context<Self>) {
        self.context = None;
        let (value, placeholder) = match &named {
            Named::New(kind, folder) => {
                if !self.open.contains(folder) {
                    self.load(folder, cx);
                    self.open.insert(folder.clone());
                    self.follow_open();
                }
                (String::new(), format!("Name of the new {}", kind.noun()))
            }
            Named::Rename(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (name, "New name".to_string())
            }
        };
        let chosen = match &named {
            Named::Rename(path) if !self.is_folder(path) => Path::new(&value)
                .file_stem()
                .map_or(value.len(), |stem| stem.len()),
            _ => value.len(),
        };
        let field = cx.new(|cx| {
            let mut field = InputState::new(window, cx).placeholder(placeholder);
            follow_theme(&mut field, cx);
            field.set_value(value.as_str(), window, cx);
            field.set_selected_range(0..chosen, cx);
            field
        });
        let subscription = cx.subscribe_in(
            &field,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.check_naming(cx),
                InputEvent::PressEnter { .. } => this.commit_naming(window, cx),
                InputEvent::Blur => this.blurred(window, cx),
                InputEvent::Focus => {}
            },
        );
        let focus = field.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.naming = Some(Naming {
            named,
            field,
            error: None,
            blurred: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// What the name typed would do: the name to write (none: the one it has already), or why
    /// it cannot be.
    fn verdict(&self, cx: &App) -> Option<Result<Option<String>, String>> {
        let naming = self.naming.as_ref()?;
        let typed = naming.field.read(cx).value().to_string();
        Some(match &naming.named {
            Named::New(kind, folder) => files::new_name(*kind, folder, &typed).map(Some),
            Named::Rename(path) => files::rename_to(path, &typed),
        })
    }

    /// Said as the name is typed; an empty one only once it is given.
    fn check_naming(&mut self, cx: &mut Context<Self>) {
        let verdict = self.verdict(cx);
        let Some(naming) = &mut self.naming else {
            return;
        };
        let empty = naming.field.read(cx).value().trim().is_empty();
        naming.error = verdict.and_then(Result::err).filter(|_| !empty);
        cx.notify();
    }

    /// Enter: the item is made, or the rename asked of the window; nothing is written while the
    /// name is refused, which is said under it.
    fn commit_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(verdict) = self.verdict(cx) else {
            return;
        };
        let Some(naming) = &mut self.naming else {
            return;
        };
        let name = match verdict {
            Err(why) => {
                naming.error = Some(why);
                return cx.notify();
            }
            Ok(None) => return self.end_naming(window, cx),
            Ok(Some(name)) => name,
        };
        match naming.named.clone() {
            Named::Rename(from) => cx.emit(TreeEvent::Rename { from, name }),
            Named::New(kind, folder) => match files::create(&self.root, &folder, kind, &name) {
                Ok(path) => {
                    self.end_naming(window, cx);
                    self.load(&folder, cx);
                    self.selected = Some(path.clone());
                    if kind == Kind::Folder {
                        self.load(&path, cx);
                        self.open.insert(path);
                        self.follow_open();
                    } else {
                        cx.emit(TreeEvent::Created(path, kind));
                    }
                    self.aim = true;
                }
                Err(error) => self.refuse(failure(&name, &error), cx),
            },
        }
        cx.notify();
    }

    /// Clicked away, as a file manager does: a name that can be given is, one that cannot is let
    /// go with nothing written and nothing said.
    fn blurred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let given = matches!(self.verdict(cx), Some(Ok(Some(_))));
        let Some(naming) = &mut self.naming else {
            return;
        };
        naming.blurred = true;
        if given {
            self.commit_naming(window, cx);
        }
        // Not given, or not written: nothing is left of it.
        if self
            .naming
            .as_ref()
            .is_some_and(|n| !given || n.error.is_some())
        {
            self.naming = None;
        }
        cx.notify();
    }

    fn cancel_name(&mut self, _: &CancelName, window: &mut Window, cx: &mut Context<Self>) {
        self.end_naming(window, cx);
    }

    /// The field goes; the keys come back to the tree, unless the field had let go of them
    /// already for a click elsewhere, which keeps them.
    fn end_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.naming.take().is_some_and(|n| !n.blurred) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The name typed could not be given: why, under it, the field left open; a field clicked
    /// away from goes, nothing said.
    pub fn refuse(&mut self, why: String, cx: &mut Context<Self>) {
        match &mut self.naming {
            Some(naming) if naming.blurred => self.naming = None,
            Some(naming) => naming.error = Some(why),
            None => {}
        }
        cx.notify();
    }

    /// `from` was renamed `to`: the rows, the folders open, the selection and the file being read
    /// follow, listed again from the disk.
    pub fn renamed(&mut self, from: &Path, to: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let follow = |path: &PathBuf| files::moved(path, from, to).unwrap_or(path.clone());
        self.open = self.open.iter().map(follow).collect();
        self.changed = self.changed.iter().map(follow).collect();
        self.selected = self.selected.as_ref().map(follow);
        self.current = self.current.as_ref().map(follow);
        self.children.retain(|folder, _| !folder.starts_with(from));
        if let Some(parent) = to.parent() {
            self.load(parent, cx);
        }
        let inside: Vec<PathBuf> = self
            .open
            .iter()
            .filter(|f| f.starts_with(to))
            .cloned()
            .collect();
        for folder in inside {
            self.load(&folder, cx);
        }
        self.follow_open();
        self.end_naming(window, cx);
        self.aim = true;
    }

    /// `gone` was deleted: its rows go, and the selection to its folder.
    pub fn removed(&mut self, gone: &Path, cx: &mut Context<Self>) {
        self.children.retain(|folder, _| !folder.starts_with(gone));
        self.open.retain(|folder| !folder.starts_with(gone));
        self.changed.retain(|path| !path.starts_with(gone));
        if self.current.as_ref().is_some_and(|p| p.starts_with(gone)) {
            self.current = None;
        }
        if let Some(parent) = gone.parent() {
            if self.selected.as_ref().is_some_and(|p| p.starts_with(gone)) {
                self.selected = (parent != self.root).then(|| parent.to_path_buf());
            }
            self.load(parent, cx);
        }
        self.follow_open();
        cx.notify();
    }
}

/// The last part of `path`, as a row shows it.
fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// What a write of the tree that failed is said as, under the name typed.
fn failure(name: &str, error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{name} is there already"),
        _ => format!("Not written: {error}"),
    }
}

/// The header's "+": a note, a canvas or a folder made where the tree says.
fn add_menu(tree: WeakEntity<Tree>, cx: &mut Context<Menu>) -> Menu {
    let menu = Menu::new("tree-add", "New note, canvas or folder", cx).glyph(Icon::Plus);
    with_new(menu, tree)
}

/// `menu` with what "+" makes, made where the tree says.
fn with_new(mut menu: Menu, tree: WeakEntity<Tree>) -> Menu {
    for (id, label, glyph, kind) in NEW {
        let tree = tree.clone();
        menu = menu.entry(id, label, Some(glyph), move |window, cx| {
            tree.update(cx, |tree, cx| {
                let folder = tree.target_folder();
                tree.act(Act::New(kind, folder), window, cx);
            })
            .ok();
        });
    }
    menu
}

/// The menu of the folder a tree shows: entries are added here, each its own icon. What `+` makes
/// and the settings are in it whether their buttons are in the header or not: the same menu
/// whatever the width.
fn folder_actions(root: &Path, tree: WeakEntity<Tree>, cx: &mut Context<Menu>) -> Menu {
    let copied = root.to_path_buf();
    let shown = Entry {
        path: root.to_path_buf(),
        dir: true,
        ignored: false,
    };
    let menu = Menu::new("tree-folder-actions", "Folder actions", cx);
    with_new(menu, tree.clone())
        .entry("copy-path", "Copy path", Some(Icon::Copy), move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(path_text(&copied)));
            toast(Toast::success("Path copied"), cx);
        })
        .entry(
            OPEN_FOLDER.0,
            OPEN_FOLDER.1,
            Some(OPEN_FOLDER.2),
            move |window, cx| {
                let act = Act::OpenFolder(shown.clone());
                tree.update(cx, |tree, cx| tree.act(act, window, cx)).ok();
            },
        )
        .entry(
            "settings",
            "Settings",
            Some(Icon::Settings),
            |window, cx| window.dispatch_action(settings_button().1, cx),
        )
}

/// The folder's path as it is copied: whole, as plain text.
fn path_text(folder: &Path) -> String {
    folder.to_string_lossy().into_owned()
}

/// The folders a tree shows open: its root, and each open folder whose folders above are open.
fn shown_folders(
    root: &Path,
    open: &HashSet<PathBuf>,
    children: &HashMap<PathBuf, Vec<Entry>>,
) -> HashSet<PathBuf> {
    let mut shown = HashSet::from([root.to_path_buf()]);
    let mut stack = vec![root.to_path_buf()];
    while let Some(folder) = stack.pop() {
        for entry in children.get(&folder).into_iter().flatten() {
            if entry.dir && open.contains(&entry.path) && shown.insert(entry.path.clone()) {
                stack.push(entry.path.clone());
            }
        }
    }
    shown
}

/// Whether the file at `path` is of a kind kept as it was last read, which the dot compares to.
fn has_dot(path: &Path) -> bool {
    is_markdown(path) || formats::is_canvas(path)
}

/// The text of the file at `path`, to compare. A canvas is parsed for it: only a regular file the
/// reader would open is read.
fn text_of(path: &Path) -> std::io::Result<String> {
    match formats::is_canvas(path) {
        true => {
            let bytes = fsio::read_regular(path, formats::LARGEST)?;
            String::from_utf8(bytes).map_err(std::io::Error::other)
        }
        false => std::fs::read_to_string(path),
    }
}

/// Whether the file at `path`, last read as `read`, holds something else `now`. A canvas is kept
/// as Rature writes it, whatever its file's layout: it is compared by what it holds, any other
/// file by its text.
fn differs(path: &Path, read: &str, now: &str) -> bool {
    match formats::is_canvas(path) {
        true => !same_canvas(read, now),
        false => read != now,
    }
}

/// Goes through `folder` without the files whose name starts with a dot nor what `.gitignore`
/// ignores: where a link's file, and the images and canvases a deck can show, are looked for. The
/// tree and the file finder leave out less.
pub fn walker(folder: &Path) -> ignore::WalkBuilder {
    let mut walker = ignore::WalkBuilder::new(folder);
    walker.hidden(true).git_ignore(true).require_git(false);
    walker
}

/// Goes through `folder` as the file finder does: every file but those `hidden` leaves out, ignored
/// ones too, without going into an ignored folder, which may hold far more than all the rest.
pub fn finder_walker(folder: &Path, hidden: Hidden) -> ignore::WalkBuilder {
    let (root, rules) = (folder.to_path_buf(), Mutex::new(ignored_under(folder)));
    let mut walker = ignore::WalkBuilder::new(folder);
    walker.standard_filters(false).filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        if hidden.hides(entry.file_name()) {
            return false;
        }
        if !entry.file_type().is_some_and(|kind| kind.is_dir()) {
            return true;
        }
        let mut rules = rules.lock().unwrap_or_else(PoisonError::into_inner);
        !is_ignored(rules.as_mut(), &root, entry.path(), true)
    });
    walker
}

/// The entries of the setting `hidden` in use.
pub fn hidden(cx: &App) -> Vec<String> {
    match cx.try_global::<Config>() {
        Some(config) => config.hidden.clone(),
        None => Config::default().hidden,
    }
}

/// What git ignores in `root`, by the `.gitignore` of its folders and of those above it, read as
/// they are asked for and once each. `root` itself, opened as it is, never counts as ignored.
fn ignored_under(root: &Path) -> Option<IncrementalIgnore> {
    let mut rules = walker(root);
    rules.hidden(false);
    rules.build_matchers().pop()
}

/// Whether git ignores `path`, or a folder it is in under `root`.
fn is_ignored(rules: Option<&mut IncrementalIgnore>, root: &Path, path: &Path, dir: bool) -> bool {
    match (rules, path.strip_prefix(root)) {
        (Some(rules), Ok(inside)) => rules.matched(inside, dir).is_ignore(),
        _ => false,
    }
}

/// Whether what git ignores is said in `path`.
fn is_rules(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == ".gitignore" || name == ".ignore")
}

/// The folders above `root` up to the top of its repository; none when it is that top, or in no
/// repository, where nothing says how far up to go.
fn rules_above(root: &Path) -> Vec<PathBuf> {
    let is_top = |folder: &Path| folder.join(".git").exists();
    if is_top(root) {
        return Vec::new();
    }
    let above: Vec<PathBuf> = root.ancestors().skip(1).map(Path::to_path_buf).collect();
    match above.iter().position(|folder| is_top(folder)) {
        Some(top) => above[..=top].to_vec(),
        None => Vec::new(),
    }
}

/// Lists folders of a tree, one at a time, each read alone and nothing inside it.
struct Lister {
    root: PathBuf,
    hidden: Hidden,
    ignored: Option<IncrementalIgnore>,
}

impl Lister {
    fn new(root: &Path, hidden: Hidden) -> Self {
        Self {
            root: root.to_path_buf(),
            hidden,
            ignored: ignored_under(root),
        }
    }

    /// A folder's entries, folders first, without what the setting leaves out.
    fn list(&mut self, folder: &Path) -> Vec<Entry> {
        let Ok(read) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for entry in read.filter_map(Result::ok) {
            if self.hidden.hides(&entry.file_name()) {
                continue;
            }
            let (path, dir) = (entry.path(), entry.file_type().is_ok_and(|t| t.is_dir()));
            let ignored = is_ignored(self.ignored.as_mut(), &self.root, &path, dir);
            entries.push(Entry { path, dir, ignored });
        }
        entries.sort_by_cached_key(|e| {
            (
                !e.dir,
                e.path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default(),
            )
        });
        entries
    }
}

/// The colour of a row's name: the file being read in the link's, on the highlight; what git
/// ignores greyed, but on the row the keys are on, where it reads as any text.
fn ink(entry: &Entry, current: bool, selected: bool, p: &Palette) -> Hsla {
    if current {
        // Made to read on the selection it sits on.
        readable(crate::kit::link(p), p.sel, TEXT_CONTRAST)
    } else if entry.ignored && selected {
        readable(p.faint, p.side, TEXT_CONTRAST)
    } else if entry.ignored {
        readable(mix(p.faint, p.side, 0.3), p.side, IGNORED_CONTRAST)
    } else if entry.dir {
        p.text
    } else {
        p.mute
    }
}

impl Tree {
    /// `row` as assistive technology sees it: an item of the tree, its path from the folder shown,
    /// its name, how deep it is, whether its folder is open, whether it is the file being read,
    /// whether it changed and whether git ignores it; and what can be asked of it.
    fn tree_item(
        &self,
        row: Stateful<Div>,
        entry: &Entry,
        depth: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let open = entry.dir && self.open.contains(&entry.path);
        let changed = self.changed.contains(&entry.path);
        let new = self.new_comments(entry, cx);
        let new = (new > 0).then(|| format!("{new} new in its comments"));
        let states = [
            changed.then(|| CHANGED.to_string()),
            entry.ignored.then(|| IGNORED.to_string()),
            new,
        ];
        let states: Vec<String> = states.into_iter().flatten().collect();
        let state = (!states.is_empty()).then(|| states.join(". "));
        // Only what would change something is offered.
        let fold = match open {
            true => AccessibleAction::Collapse,
            false => AccessibleAction::Expand,
        };
        let inside = entry.path.strip_prefix(&self.root).unwrap_or(&entry.path);
        let ask = |open: Option<bool>| {
            let (tree, path) = (cx.entity().downgrade(), entry.path.clone());
            move |_: Option<&ActionData>, window: &mut Window, cx: &mut App| {
                tree.update(cx, |tree, cx| tree.asked(&path, open, window, cx))
                    .ok();
            }
        };
        row.role(Role::TreeItem)
            // Two files of the same name are told apart by it, and AT-SPI is not given the level.
            .accessibility_id(inside.to_string_lossy().into_owned())
            .aria_label(name_of(&entry.path))
            .aria_level(depth + 1)
            .aria_selected(self.current.as_ref() == Some(&entry.path))
            .when(entry.dir, |d| d.aria_expanded(open))
            .when_some(state, |d, state| d.aria_description(state))
            // By its path: a click at its middle would miss a row scrolled out of sight.
            .on_a11y_action(AccessibleAction::Click, ask(None))
            .when(entry.dir, |d| d.on_a11y_action(fold, ask(Some(!open))))
    }

    /// How many messages not seen yet the comments of a note have, or those of the notes in a folder
    /// that is closed. The note being read says its own.
    fn new_comments(&self, entry: &Entry, cx: &App) -> usize {
        let Some(desk) = comment_desk::desk(cx) else {
            return 0;
        };
        let desk = desk.read(cx);
        match entry.dir {
            true if self.open.contains(&entry.path) => 0,
            true => desk.unseen_in(&entry.path, self.current.as_deref()),
            false if self.current.as_ref() == Some(&entry.path) => 0,
            false => desk.unseen(&entry.path),
        }
    }

    /// A row, `leaving` while it folds away.
    fn row(
        &self,
        entry: &Entry,
        depth: usize,
        leaving: bool,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let selected = focused && self.selected.as_ref() == Some(&entry.path);
        let current = self.current.as_ref() == Some(&entry.path);
        let ink = ink(entry, current, selected, &p);
        let changed = self.changed.contains(&entry.path);
        let new = self.new_comments(entry, cx);
        let open = entry.dir && self.open.contains(&entry.path);
        let name = name_of(&entry.path);
        let id = ElementId::Path(entry.path.clone().into());
        // A folder's chevron turns as it opens; a file has the room of one, empty.
        let chevron = entry.dir.then(|| {
            let folded = turning(id.clone(), open, window, cx);
            icon(Icon::Chevron)
                .size(px(12.))
                .text_color(p.faint)
                .with_transformation(Transformation::rotate(radians(-FRAC_PI_2 * folded)))
        });
        let glyph = match (entry.dir, open) {
            (true, true) => icons::FOLDER_OPEN,
            (true, false) => Icon::Folder,
            (false, _) => formats::file_icon(&entry.path),
        };
        let path = entry.path.clone();
        let pointed = entry.clone();
        let dragged = TreeFile::of(entry);
        let tree = cx.entity().downgrade();
        let renaming = self.naming.as_ref().filter(
            |naming| matches!(&naming.named, Named::Rename(renamed) if *renamed == entry.path),
        );
        let label = match renaming {
            Some(naming) => self.name_field(naming, window, cx),
            None => div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(ink)
                .when(current, |d| d.medium())
                .child(name)
                .into_any_element(),
        };
        let element = div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(ROW))
            .mx(px(6.))
            .pl(px(6. + 14. * depth as f32))
            .pr(space::SM)
            .rounded(px(6.))
            .border_1()
            .border_color(if selected {
                p.focus_line
            } else {
                p.side.opacity(0.)
            })
            .cursor_pointer()
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .children(chevron),
            )
            .child(icon(glyph).text_color(match current || entry.ignored {
                true => ink,
                false => p.faint,
            }))
            .child(label)
            // Apart from the dot of a file changed: another ink, and a count.
            .when(new > 0, |d| {
                d.child(
                    div()
                        .id(("new-comments", new))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .mono(10.5)
                        .medium()
                        .text_color(p.run)
                        .child(icon(icons::COMMENTS).size(px(12.)).text_color(p.run))
                        .child(new.to_string())
                        .test_support(),
                )
            })
            .when(changed, |d| {
                d.child(div().flex_none().size(px(6.)).rounded_full().bg(p.wait))
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.naming.is_none() {
                    this.activate(path.clone(), cx)
                }
            }))
            // Not while it is renamed: a drag selects the name typed.
            .when_some(dragged.filter(|_| renaming.is_none()), |d, file| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, _| {
                        this.pressed = Some(event.position);
                    }),
                )
                .on_drag(file, move |file, _, window, cx| {
                    let at = window.mouse_position();
                    tree.update(cx, |this, cx| this.drag_started(file.clone(), at, cx))
                        .ok();
                    cx.new(|_| file.clone())
                })
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.selected = Some(pointed.path.clone());
                    this.open_context(event.position, Some(pointed.clone()), window, cx);
                }),
            );
        // A row folding away is gone already for who does not see it go. The tree holds the keys
        // for the row they are on.
        let on = self.focus.is_focused(window) && self.selected.as_ref() == Some(&entry.path);
        let element = match leaving {
            true => element,
            false => self
                .tree_item(element, entry, depth, cx)
                .when(on, |d| d.aria_active_descendant()),
        };
        // While it is renamed, the row is its field: under it, why the name is refused.
        if let Some(error) = renaming.and_then(|n| n.error.clone()) {
            return div()
                .flex()
                .flex_col()
                .child(element)
                .child(refusal(error, depth, &p))
                .into_any_element();
        }
        // The file being read has the highlight under it, which a hover does not tint.
        selectable(element, current, move |e, hover, chosen| {
            e.bg(p.hover.opacity(hover * (1. - chosen)))
        })
        .into_any_element()
    }
}

impl Tree {
    /// The field a name is typed in, in a row's place for its name.
    fn name_field(&self, naming: &Naming, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let label = placeholder(&naming.field, cx);
        text_input(div().id("tree-name"), &naming.field, label, window, cx)
            .when_some(naming.error.clone(), |d, why| d.aria_description(why))
            .key_context("TreeName")
            .on_action(cx.listener(Self::cancel_name))
            .flex_1()
            .min_w_0()
            .text_color(p.text)
            .child(Input::new(&naming.field))
            .test_support()
            .into_any_element()
    }

    /// The row of a new item's name, at the top of the folder it goes in.
    fn new_row(
        &self,
        kind: Kind,
        depth: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let naming = self.naming.as_ref()?;
        let p = palette(cx);
        let glyph = match kind {
            Kind::Note => Icon::Text,
            Kind::Deck => icons::NEW_DECK,
            Kind::Canvas => icons::NEW_CANVAS,
            Kind::Folder => Icon::Folder,
        };
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(ROW))
                        .mx(px(6.))
                        .pl(px(6. + 14. * depth as f32))
                        .pr(space::SM)
                        .child(div().w(px(12.)).flex_none())
                        .child(icon(glyph).text_color(p.faint))
                        .child(self.name_field(naming, window, cx)),
                )
                .children(naming.error.clone().map(|e| refusal(e, depth, &p)))
                .into_any_element(),
        )
    }

    /// The menu of a right click: on a folder, what can be made in it and done with it; on a
    /// file, what can be done with it; under the rows, what can be made in the folder shown. All
    /// three open the file manager there.
    fn context_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, on) = self.context.clone()?;
        let p = palette(cx);
        let tree = cx.entity().downgrade();
        let pick = |act: &Act| {
            let (tree, act) = (tree.clone(), act.clone());
            move |window: &mut Window, cx: &mut App| {
                tree.update(cx, |tree, cx| tree.act(act.clone(), window, cx))
                    .ok();
            }
        };
        type Dress = fn(MenuItem) -> MenuItem;
        let item = |id: &'static str, label: &'static str, glyph: Icon, dress: Dress, act: Act| {
            let (click, go) = (pick(&act), pick(&act));
            let entry = MenuItem::new(id, label).leading(glyph).on_click(click);
            // The kit's entry has no role: the frame around it says it.
            div()
                .id(ElementId::Name(format!("tree-menu-{id}").into()))
                .role(Role::MenuItem)
                .aria_label(label)
                .on_a11y_action(AccessibleAction::Click, move |_, window, cx| go(window, cx))
                .flex_none()
                .flex()
                .flex_col()
                .child(dress(entry))
                .test_support()
                .into_any_element()
        };
        let folder = match &on {
            None => Some(self.root.clone()),
            Some(entry) if entry.dir => Some(entry.path.clone()),
            Some(_) => None,
        };
        let mut items: Vec<AnyElement> = folder
            .into_iter()
            .flat_map(|folder| {
                NEW.map(|(id, label, glyph, kind)| {
                    item(id, label, glyph, |e| e, Act::New(kind, folder.clone()))
                })
            })
            .collect();
        let line = || {
            div()
                .h(px(1.))
                .mx(px(2.))
                .my(px(4.))
                .bg(p.line)
                .into_any_element()
        };
        if !items.is_empty() {
            items.push(line());
        }
        let place = on.clone().unwrap_or_else(|| Entry {
            path: self.root.clone(),
            dir: true,
            ignored: false,
        });
        let (id, label, glyph) = OPEN_FOLDER;
        items.push(item(id, label, glyph, |e| e, Act::OpenFolder(place)));
        if let Some(entry) = &on {
            items.push(line());
            items.push(item(
                "rename",
                "Rename",
                Icon::Edit,
                |e| e.note("F2"),
                Act::Rename(entry.path.clone()),
            ));
            items.push(line());
            items.push(item(
                "delete",
                "Delete",
                Icon::Trash,
                |e| e.note("Delete").danger(),
                Act::Delete(entry.path.clone()),
            ));
        }
        let of = name_of(on.as_ref().map_or(self.root.as_path(), |on| &on.path));
        let viewport = window.viewport_size();
        let close = cx.listener(|this, _: &MouseDownEvent, window, cx| {
            this.close_context(window, cx);
        });
        let close_right = cx.listener(|this, _: &MouseDownEvent, window, cx| {
            this.close_context(window, cx);
        });
        // Over the whole window, it takes the click that closes the menu.
        let backdrop = anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("tree-context-backdrop")
                .w(viewport.width)
                .h(viewport.height)
                .occlude()
                .on_mouse_down(MouseButton::Left, close)
                .on_mouse_down(MouseButton::Right, close_right),
        );
        let panel = div()
            .id("tree-context-menu")
            .role(Role::Menu)
            .aria_label(format!("{of} actions"))
            .occlude()
            .min_w(px(180.))
            .p(px(4.))
            .rounded(px(10.))
            .bg(p.card)
            .border_1()
            .border_color(p.line2)
            .shadow(vec![BoxShadow {
                color: p.shadow.opacity(0.5),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .ui_text()
            .text_color(p.text)
            .flex()
            .flex_col()
            .children(items)
            .test_support();
        Some(
            deferred(
                div()
                    .child(backdrop)
                    .child(anchored().position(at).child(panel)),
            )
            .priority(layer::LIST)
            .into_any_element(),
        )
    }
}

/// Where a row stands among the tree's rows, counted in rows.
#[derive(Debug, PartialEq)]
struct Place {
    /// How many are above it once those that leave are gone.
    above: usize,
    /// It is folding away.
    leaving: bool,
    /// It was not in the last frame: how many of those above it were, which it unfolds under.
    from: Option<usize>,
}

/// Where `path` stands in `rows`, `drawn` the keys of the last frame's.
fn place(
    rows: &[(String, Entry, usize, Placement)],
    path: &Path,
    drawn: Option<&HashSet<String>>,
) -> Option<Place> {
    let was_there = |key: &str| drawn.is_none_or(|drawn| drawn.contains(key));
    let at = rows.iter().position(|(_, entry, ..)| entry.path == path)?;
    let (key, .., placement) = &rows[at];
    let above: Vec<&str> = rows[..at]
        .iter()
        .filter(|(.., placement)| !placement.is_gone())
        .map(|(key, ..)| key.as_str())
        .collect();
    let from = above.iter().filter(|key| was_there(key)).count();
    Some(Place {
        above: above.len(),
        leaving: placement.is_gone(),
        from: (!was_there(key)).then_some(from),
    })
}

/// Why a name typed is refused, under its field.
fn refusal(why: String, depth: usize, p: &gpui_design_system::Palette) -> AnyElement {
    div()
        .mx(px(6.))
        .pl(px(6. + 14. * depth as f32 + 18.))
        .pr(space::SM)
        .pb(px(4.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(p.fail)
        .child(why)
        .into_any_element()
}

impl Render for Tree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let focused = self.focus.contains_focused(window, cx);
        let name = self
            .root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string());
        let now = cx.background_executor().now();
        let reduce = cx.reduce_motion();
        let rows = self.rows();
        self.list.sync(
            rows.into_iter()
                .map(|(entry, depth)| (entry.path.display().to_string(), (entry, depth))),
            now,
            reduce,
        );
        let shown: Vec<(String, Entry, usize, Placement)> = self
            .list
            .rows()
            .map(|row| {
                (
                    row.key.to_string(),
                    row.value.0.clone(),
                    row.value.1,
                    row.placement,
                )
            })
            .collect();
        let live: HashSet<String> = shown
            .iter()
            .filter(|(.., placement)| !placement.is_gone())
            .map(|(key, ..)| key.clone())
            .collect();
        match &self.drawn {
            Some(_) => self.first.retain(|key| live.contains(key)),
            None => self.first = live.clone(),
        }
        // Rows unfolding push the file's row down: the scroll is asked for again until they are
        // at their full size.
        if let Some(until) = &mut self.revealing {
            let until = *until.get_or_insert(if reduce { now } else { now + PANEL });
            self.aim = true;
            if now < until {
                window.request_animation_frame();
            } else {
                self.revealing = None;
            }
        }
        let current = self
            .current
            .as_ref()
            .and_then(|current| place(&shown, current, self.drawn.as_ref()));
        self.drawn = Some(live);
        // A new item's row pushes those under it: the highlight waits for it to go.
        let adding = self.naming.as_ref().and_then(|naming| match &naming.named {
            Named::New(kind, folder) => Some((*kind, folder.clone())),
            Named::Rename(_) => None,
        });
        match (current, &self.current) {
            (Some(at), Some(path)) if adding.is_none() => {
                let pad = f32::from(space::SM);
                let sight = Sight {
                    scrolled: -f32::from(self.scroll.offset().y),
                    height: f32::from(self.scroll.bounds().size.height),
                    row: ROW,
                };
                let top = pad + ROW * at.above as f32;
                if at.leaving {
                    self.highlight.leave(path, top, now, reduce);
                } else {
                    if let Some(from) = at.from {
                        let from = pad + ROW * from as f32;
                        self.highlight.arrive(path.clone(), from);
                    }
                    self.highlight.follow(path.clone(), top, sight, now, reduce);
                }
            }
            _ => self.highlight.clear(),
        }
        let highlight = self.highlight.is_shown().then(|| {
            let (top, moving) = self.highlight.top(now);
            if moving {
                window.request_animation_frame();
            }
            let grown = self.highlight.grown(now);
            div()
                .absolute()
                .top(px(top))
                .left(px(6.))
                .right(px(6.))
                .h(px(ROW * grown))
                .rounded(px(6.))
                .bg(p.sel.opacity(grown))
        });
        let aim = std::mem::take(&mut self.aim);
        let before = usize::from(highlight.is_some());
        let mut items: Vec<AnyElement> = Vec::new();
        if let Some((kind, folder)) = &adding
            && *folder == self.root
        {
            items.extend(self.new_row(*kind, 0, window, cx));
        }
        for (key, entry, depth, placement) in shown {
            if aim && !placement.is_gone() && self.selected.as_ref() == Some(&entry.path) {
                self.scroll.scroll_to_item(before + items.len());
            }
            let row = self.row(&entry, depth, placement.is_gone(), focused, window, cx);
            let id = ElementId::Name(format!("tree-{key}").into());
            let item = Item::new(id, placement, row);
            let item = match self.first.contains(&key) {
                true => item.rising(),
                false => item,
            };
            items.push(item.into_any_element());
            if let Some((kind, folder)) = &adding
                && *folder == entry.path
            {
                items.extend(self.new_row(*kind, depth + 1, window, cx));
            }
        }
        let context = self.context_menu(window, cx);
        let naming = self.naming.is_some();
        let header = self.header(&name, window, cx);
        if let Some(menu) = &self.open_menu {
            menu.update(cx, |menu, cx| menu.set_compact(!header.label, cx));
        }
        let menus = div()
            .flex_none()
            .flex()
            .gap(px(Header::GAP))
            // A press gives the focus to the menu it is on, before the click that opens it: what
            // held the keys would be forgotten, and a press let go elsewhere would leave them on
            // a closed menu. Opening takes them.
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                window.prevent_default();
                this.put_down(window, cx);
            }))
            .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, window, cx| {
                this.remember(window, cx);
            }))
            .when(header.add, |d| d.child(self.add.clone()))
            .child(self.actions.clone());
        let glyph = icon(Icon::Folder).text_color(p.mute);
        let drawn = StyledText::new(name.clone());
        self.name_drawn = Some(drawn.layout().clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.side)
            .ui_text()
            .child(
                div()
                    .flex_none()
                    .h(px(44.))
                    .pl(header.before())
                    .pr(space::SM)
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        // The folder's name opens its menu, by either button.
                        div()
                            .id("tree-folder")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(space::SM)
                            .cursor_pointer()
                            .children(header.folder.then_some(glyph))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .medium()
                                    .text_color(p.text)
                                    .child(drawn),
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.put_down(window, cx);
                                this.remember(window, cx);
                                this.actions.update(cx, |menu, cx| menu.toggle(window, cx));
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                    this.put_down(window, cx);
                                    this.remember(window, cx);
                                    this.actions.update(cx, |menu, cx| menu.open(window, cx));
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(Header::GAP))
                            .children(self.open_menu.clone())
                            .when(self.open_menu.is_some() && header.gear, |d| {
                                let (tip, _) = settings_button();
                                d.child(
                                    Button::icon("tree-settings", Icon::Settings, tip).on_click(
                                        |_, window, cx| {
                                            window.dispatch_action(settings_button().1, cx)
                                        },
                                    ),
                                )
                            })
                            .child(menus),
                    ),
            )
            .child(
                div()
                    .id("tree")
                    .role(Role::Tree)
                    .aria_label(name)
                    // While a name is typed, the keys are the field's: `f` is a letter of it.
                    .when(!naming, |d| d.key_context("Tree"))
                    .track_focus(&self.focus)
                    .on_action(cx.listener(Self::down))
                    .on_action(cx.listener(Self::up))
                    .on_action(cx.listener(Self::first))
                    .on_action(cx.listener(Self::last))
                    .on_action(cx.listener(Self::open_selected))
                    .on_action(cx.listener(Self::close))
                    .on_action(cx.listener(Self::rename_selected))
                    .on_action(cx.listener(Self::delete_selected))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if this.context.is_some() && event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            this.close_context(window, cx);
                        }
                    }))
                    // Under the rows: what can be made in the folder shown.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.open_context(event.position, None, window, cx);
                        }),
                    )
                    .flex_1()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .py(space::SM)
                    .children(highlight)
                    .children(items)
                    .test_support(),
            )
            .children(context)
            .child(self.drag_watch(cx))
    }
}

#[cfg(test)]
impl Tree {
    /// The folder's name as the header drew it: whole, or cut with an ellipsis.
    pub fn name_drawn(&self) -> String {
        self.name_drawn.as_ref().expect("a header drawn").text()
    }

    /// Whether a name is being typed in place.
    pub fn is_naming(&self) -> bool {
        self.naming.is_some()
    }

    /// Whether one of its menus is open: `+`, `⋯` or a right click's.
    pub fn menu_open(&self, cx: &App) -> bool {
        self.context.is_some() || self.add.read(cx).is_open() || self.actions.read(cx).is_open()
    }

    /// The folders' watcher tells of a change to `path`.
    pub fn told_of(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.touched(vec![path.to_path_buf()], cx);
    }

    /// The rows by their path in the folder, each with whether it is greyed.
    pub fn listed(&self) -> Vec<(String, bool)> {
        let inside = |path: &Path| path.strip_prefix(&self.root).unwrap().display().to_string();
        let rows = self.rows().into_iter();
        rows.map(|(entry, _)| (inside(&entry.path), entry.ignored))
            .collect()
    }

    /// Whether `path` has the dot of a file changed since it was last read.
    pub fn is_changed(&self, path: &Path) -> bool {
        self.changed.contains(path)
    }

    /// Where the row of `path` is drawn, in the window.
    pub fn row_bounds(&self, path: &Path) -> Option<Bounds<Pixels>> {
        let key = path.display().to_string();
        let row = self.list.rows().position(|row| *row.key == *key)?;
        // The highlight is drawn before the rows.
        let first = usize::from(self.highlight.is_shown());
        self.scroll.bounds_for_item(first + row)
    }
}

#[cfg(test)]
mod tests {
    // Not the glob: GPUI's own `test` attribute would come with it.
    use super::{
        CHANGED, CLICK_SLOP, Entry, Header, IGNORED, IGNORED_CONTRAST, Named, ROW, Tree, TreeEvent,
        TreeFile, ink, opens_as_click, path_text, rules_above, shown_folders,
    };
    use crate::canvas::Canvas;
    use crate::config::Config;
    use crate::file_manager::Ask;
    use crate::{canvas_changes, state};
    use gpui_design_system::color::{TEXT_CONTRAST, contrast};
    use gpui_design_system::motion::PANEL;
    use gpui_design_system::palette;
    use gpui_design_system::toast::ToastStack;
    use gpui_kit::accesskit::Node;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{
        AccessibleAction, AppContext as _, ElementId, Entity, InteractiveElement as _, Modifiers,
        MouseButton, Point, Role, TestAppContext, VisualTestContext, div, point, px,
    };
    use std::cell::{Cell, RefCell};
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// A folder of `inside` files, `docs`, above two files.
    fn notes(name: &str, inside: usize) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rature-tree-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("docs")).unwrap();
        // Not Markdown, which the tree looks up in the user's state.
        for n in 0..inside {
            std::fs::write(root.join(format!("docs/{n:02}.txt")), "").unwrap();
        }
        for name in ["y.txt", "z.txt"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        root
    }

    /// The tree of `root` on GPUI's test platform, once its first rows have come.
    fn tree<'a>(
        root: &Path,
        reduce: bool,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Tree>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(reduce);
        });
        let root = root.to_path_buf();
        let (tree, cx) = cx.add_window_view(move |window, cx| {
            let page = cx.focus_handle();
            let mut tree = Tree::new(root, page, |_, _| {}, window, cx);
            // Its events come from a thread the test's clock does not hold.
            tree.watch = None;
            tree
        });
        advance(cx, Duration::from_secs(1));
        (tree, cx)
    }

    fn advance(cx: &mut VisualTestContext, by: Duration) {
        let step = Duration::from_millis(10);
        let mut gone = Duration::ZERO;
        while gone < by {
            cx.executor().advance_clock(step);
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
            gone += step;
        }
    }

    /// Opens or closes `docs`, as a click on it does, and draws the first frame that follows.
    fn press(tree: &Entity<Tree>, cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            tree.update(cx, |tree, cx| tree.activate(tree.root.join("docs"), cx));
        });
        cx.update(|window, cx| window.render_frame(cx));
    }

    fn reveal(tree: &Entity<Tree>, file: &Path, cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            tree.update(cx, |tree, cx| tree.reveal(file, cx));
        });
    }

    /// The rows as laid out, from the top of the list: each one's top and height. The highlight,
    /// drawn before them, is the first when a file is read.
    fn laid_out(tree: &Entity<Tree>, cx: &mut VisualTestContext) -> Vec<(f32, f32)> {
        cx.update(|window, cx| window.render_frame(cx));
        tree.read_with(cx, |tree, _| {
            let top = tree.scroll.bounds().origin.y;
            (0..)
                .map_while(|ix| tree.scroll.bounds_for_item(ix))
                .map(|row| (row.origin.y - top, row.size.height))
                .map(|(top, height)| (f32::from(top), f32::from(height)))
                .collect()
        })
    }

    /// What each row tells assistive technology, from the top.
    fn told(tree: &Entity<Tree>, cx: &mut VisualTestContext) -> Vec<Node> {
        tree.update(cx, |tree, cx| {
            let said = |(entry, depth): &(Entry, usize)| {
                crate::kit::told(&tree.tree_item(div().id("row"), entry, *depth, cx))
            };
            tree.rows().iter().map(said).collect()
        })
    }

    /// The rows drawn as items of the tree, from the top: each one's name, and whether its folder
    /// is open.
    fn items(cx: &mut VisualTestContext) -> Vec<(String, Option<bool>)> {
        cx.update(|window, cx| {
            window.render_frame(cx);
            let rows = window.find_all_by_role(Role::TreeItem);
            rows.iter()
                .map(|row| (row.label().unwrap().to_string(), row.expanded()))
                .collect()
        })
    }

    /// Asks `file`'s row for a click, or its folder open or closed, as assistive technology does.
    fn ask(tree: &Entity<Tree>, file: &Path, open: Option<bool>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            tree.update(cx, |tree, cx| tree.asked(file, open, window, cx));
        });
        cx.run_until_parked();
    }

    /// The height `docs` takes open: that of all the rows but its own and the two files'.
    fn room(tree: &Entity<Tree>, cx: &mut VisualTestContext) -> f32 {
        let rows = laid_out(tree, cx);
        rows.iter().map(|(_, height)| height).sum::<f32>() - 3. * ROW
    }

    /// How far apart two heights of four rows may be, each row laid out on whole pixels.
    const NEAR: f32 = 4.;

    #[gpui_kit::test]
    fn a_folder_opening_grows_its_height_as_closing_shrinks_it(cx: &mut TestAppContext) {
        let root = notes("grows", 4);
        let (tree, cx) = tree(&root, false, cx);
        let full = 4. * ROW;
        assert_eq!(room(&tree, cx), 0.);

        press(&tree, cx);
        assert_eq!(room(&tree, cx), 0., "nothing is taken at once");
        let below = laid_out(&tree, cx).last().unwrap().0;
        advance(cx, PANEL / 2);
        let opening = room(&tree, cx);
        // Eased out: past half way at half time.
        assert!(opening > full / 2. && opening < full, "{opening}");
        let slid = laid_out(&tree, cx).last().unwrap().0 - below;
        assert!((slid - opening).abs() <= NEAR, "{slid} for {opening}");
        advance(cx, PANEL / 2);
        assert_eq!(room(&tree, cx), full);

        press(&tree, cx);
        assert_eq!(room(&tree, cx), full, "nothing is given back at once");
        advance(cx, PANEL / 2);
        let closing = room(&tree, cx);
        assert!(
            (closing - (full - opening)).abs() <= NEAR,
            "{closing} closing, {opening} opening"
        );
        advance(cx, PANEL / 2);
        assert_eq!(room(&tree, cx), 0.);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_folder_pressed_again_part_way_goes_back_from_its_height(cx: &mut TestAppContext) {
        let root = notes("back", 4);
        let (tree, cx) = tree(&root, false, cx);
        press(&tree, cx);
        advance(cx, PANEL / 4);
        let opening = room(&tree, cx);
        assert!(opening > 0. && opening < 4. * ROW, "{opening}");

        press(&tree, cx);
        let turned = room(&tree, cx);
        assert!((turned - opening).abs() <= NEAR, "{turned} from {opening}");
        advance(cx, PANEL / 4);
        let closing = room(&tree, cx);
        assert!(closing > 0. && closing < opening, "{closing}");

        press(&tree, cx);
        let turned = room(&tree, cx);
        assert!((turned - closing).abs() <= NEAR, "{turned} from {closing}");
        advance(cx, PANEL);
        assert_eq!(room(&tree, cx), 4. * ROW);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn without_motion_a_folder_has_its_height_at_once(cx: &mut TestAppContext) {
        let root = notes("still", 4);
        let (tree, cx) = tree(&root, true, cx);
        press(&tree, cx);
        assert_eq!(room(&tree, cx), 4. * ROW);
        press(&tree, cx);
        assert_eq!(room(&tree, cx), 0.);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_highlight_stays_on_its_row_as_a_folder_opens_and_closes(cx: &mut TestAppContext) {
        let root = notes("highlight", 4);
        let (tree, cx) = tree(&root, false, cx);
        let on_its_row = |row: usize, cx: &mut VisualTestContext| {
            let rows = laid_out(&tree, cx);
            let ((top, height), (at, tall)) = (rows[0], rows[1 + row]);
            assert!((top - at).abs() <= NEAR, "at {top}, its row at {at}");
            assert!((height - tall).abs() <= 1., "{height} for {tall}");
        };
        // A file below the folder, then one inside it.
        for (file, row) in [("z.txt", 6), ("docs/02.txt", 3)] {
            reveal(&tree, &root.join(file), cx);
            if file == "z.txt" {
                press(&tree, cx);
            }
            advance(cx, PANEL * 2);
            on_its_row(row, cx);
            press(&tree, cx);
            advance(cx, PANEL / 4);
            on_its_row(row, cx);
            press(&tree, cx);
            advance(cx, PANEL / 4);
            on_its_row(row, cx);
            advance(cx, PANEL);
            on_its_row(row, cx);
        }
        // Closed to the end, then opened: the highlight unfolds with its row.
        press(&tree, cx);
        advance(cx, PANEL * 2);
        press(&tree, cx);
        advance(cx, PANEL / 4);
        on_its_row(3, cx);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_revealed_in_a_closed_folder_is_scrolled_to_as_it_unfolds(cx: &mut TestAppContext) {
        let root = notes("reveal", 80);
        let (tree, cx) = tree(&root, false, cx);
        let scrolled = |cx: &mut VisualTestContext| {
            reveal(&tree, &root.join("docs/70.txt"), cx);
            advance(cx, PANEL * 2);
            tree.read_with(cx, |tree, _| f32::from(tree.scroll.offset().y))
        };
        let unfolded = scrolled(cx);
        assert!(unfolded < 0., "{unfolded}");
        // Its rows there at their full size: the same place.
        assert!((scrolled(cx) - unfolded).abs() <= 1., "{unfolded}");
        assert!(tree.read_with(cx, |tree, _| tree.revealing.is_none()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_row_scrolled_to_comes_into_view_under_the_highlight(cx: &mut TestAppContext) {
        let root = notes("view", 80);
        let (tree, cx) = tree(&root, true, cx);
        // The room left in view above the row of `docs/<n>.txt` and below it: negative, it is out
        // of view on that side. `docs` is above it, and the highlight, drawn before the rows.
        let room = |n: usize, cx: &mut VisualTestContext| {
            tree.read_with(cx, |tree, _| {
                assert!(tree.highlight.is_shown());
                let view = tree.scroll.bounds();
                let row = tree.scroll.bounds_for_item(n + 2).unwrap();
                let top = row.top() + tree.scroll.offset().y;
                let above = f32::from(top - view.top());
                (above, f32::from(view.size.height) - above - ROW)
            })
        };
        let file = |n: usize| root.join(format!("docs/{n:02}.txt"));

        // In a folder still closed.
        reveal(&tree, &file(40), cx);
        advance(cx, PANEL);
        let (_, below) = room(40, cx);
        assert!(below.abs() <= 1., "{below} below the file revealed");

        // By a file opened or a link followed, then by the keys: each time to a row below what is
        // in view, then to one above.
        for keys in [false, true] {
            for (n, down) in [(75, true), (5, false)] {
                let (above, below) = room(n, cx);
                let hidden = if down { below } else { above };
                assert!(hidden < -ROW, "{n} is in view already: {above}, {below}");
                if keys {
                    cx.update(|_, cx| tree.update(cx, |tree, cx| tree.select(n + 1, cx)));
                } else {
                    reveal(&tree, &file(n), cx);
                }
                advance(cx, PANEL);
                let (above, below) = room(n, cx);
                let edge = if down { below } else { above };
                assert!(edge.abs() <= 1., "{n} at {above}, {below}, keys: {keys}");
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_change_in_the_folder_is_told_to_the_window(cx: &mut TestAppContext) {
        let root = notes("told", 0);
        let (tree, cx) = tree(&root, true, cx);
        let told = Rc::new(Cell::new(0));
        let count = told.clone();
        cx.update(|_, cx| {
            cx.subscribe(&tree, move |_, event: &TreeEvent, _| {
                if matches!(event, TreeEvent::Changed) {
                    count.set(count.get() + 1);
                }
            })
            .detach();
            tree.update(cx, |tree, cx| tree.touched(vec![root.join("new.txt")], cx));
        });
        assert_eq!(told.get(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn each_row_says_its_path_its_name_its_level_and_its_state(cx: &mut TestAppContext) {
        let root = notes("told-rows", 1);
        let (tree, cx) = tree(&root, true, cx);
        let rows = told(&tree, cx);
        let names: Vec<_> = rows.iter().map(|row| row.label().unwrap()).collect();
        assert_eq!(names, ["docs", "y.txt", "z.txt"]);
        for row in &rows {
            assert_eq!(row.role(), Role::TreeItem);
            assert_eq!(row.level(), Some(1));
            assert_eq!(row.is_selected(), Some(false));
            assert_eq!(row.description(), None);
            assert!(row.supports_action(AccessibleAction::Click));
        }
        let folds = |row: &Node| {
            let can = |action| row.supports_action(action);
            (
                row.is_expanded(),
                can(AccessibleAction::Expand),
                can(AccessibleAction::Collapse),
            )
        };
        assert_eq!(folds(&rows[0]), (Some(false), true, false));
        assert_eq!(folds(&rows[1]), (None, false, false));

        // A file read in the folder, and another changed.
        reveal(&tree, &root.join("docs/00.txt"), cx);
        tree.update(cx, |tree, _| tree.changed.insert(root.join("z.txt")));
        let rows = told(&tree, cx);
        let paths: Vec<_> = rows.iter().map(|row| row.author_id().unwrap()).collect();
        assert_eq!(paths, ["docs", "docs/00.txt", "y.txt", "z.txt"]);
        let levels: Vec<_> = rows.iter().map(|row| row.level().unwrap()).collect();
        assert_eq!(levels, [1, 2, 1, 1]);
        assert_eq!(folds(&rows[0]), (Some(true), false, true));
        let selected: Vec<_> = rows.iter().map(|row| row.is_selected().unwrap()).collect();
        assert_eq!(selected, [false, true, false, false]);
        assert_eq!(rows[3].description(), Some(CHANGED));
        assert_eq!(rows[2].description(), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_rows_drawn_are_the_items_of_a_tree_named_after_its_folder(cx: &mut TestAppContext) {
        let root = notes("items", 2);
        let (tree, cx) = tree(&root, false, cx);
        let row = |name: &str, open| (name.to_string(), open);
        let closed = [
            row("docs", Some(false)),
            row("y.txt", None),
            row("z.txt", None),
        ];
        let path = |cx: &mut VisualTestContext| {
            cx.update(|window, _| {
                let id = ElementId::Path(root.join("z.txt").into());
                window.find(id).path().to_vec()
            })
        };
        assert_eq!(items(cx), closed);
        let before = path(cx);
        cx.update(|window, _| {
            let drawn = window.find("tree");
            assert_eq!(drawn.role(), Some(Role::Tree));
            assert_eq!(drawn.label(), root.file_name().unwrap().to_str());
        });

        press(&tree, cx);
        advance(cx, PANEL * 2);
        let open = [
            row("docs", Some(true)),
            row("00.txt", None),
            row("01.txt", None),
            row("y.txt", None),
            row("z.txt", None),
        ];
        assert_eq!(items(cx), open);
        assert_eq!(path(cx), before, "the same node");

        // The rows of a folder closed are gone at once, though they are still folding away.
        press(&tree, cx);
        advance(cx, PANEL / 4);
        assert!(room(&tree, cx) > 0.);
        assert_eq!(items(cx), closed);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_row_asked_for_an_action_does_what_a_click_and_the_keys_do(cx: &mut TestAppContext) {
        let root = notes("asked", 1);
        let (tree, cx) = tree(&root, true, cx);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let seen = opened.clone();
        cx.update(|_, cx| {
            cx.subscribe(&tree, move |_, event: &TreeEvent, _| {
                if let TreeEvent::Open(path) = event {
                    seen.borrow_mut().push(path.clone());
                }
            })
            .detach();
        });
        let (docs, y, z) = (root.join("docs"), root.join("y.txt"), root.join("z.txt"));
        let is_open = |cx: &mut VisualTestContext| items(cx)[0].1 == Some(true);

        // A file, by a click of the mouse, then by the action.
        let row = ElementId::Path(y.clone().into());
        cx.update(|window, cx| window.click(row, cx));
        ask(&tree, &z, None, cx);
        assert_eq!(*opened.borrow(), [y, z.clone()]);
        cx.update(|window, cx| {
            let tree = tree.read(cx);
            assert_eq!(tree.selected.as_ref(), Some(&z));
            assert!(tree.focus.is_focused(window));
        });

        // A folder, by a click, then by each action, which asked again changes nothing.
        ask(&tree, &docs, None, cx);
        assert!(is_open(cx));
        ask(&tree, &docs, None, cx);
        assert!(!is_open(cx));
        for open in [true, true, false, false] {
            ask(&tree, &docs, Some(open), cx);
            assert_eq!(is_open(cx), open);
        }
        assert_eq!(opened.borrow().len(), 2, "no folder is opened as a file");

        // While a name is typed, it only ends the typing.
        let naming = Named::Rename(z);
        cx.update(|window, cx| {
            tree.update(cx, |tree, cx| tree.start_naming(naming, window, cx));
        });
        ask(&tree, &docs, Some(true), cx);
        assert!(!is_open(cx));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_menu_of_a_right_click_says_its_entries(cx: &mut TestAppContext) {
        let root = notes("menu", 0);
        let (tree, cx) = tree(&root, true, cx);
        let mut menu = |on: Option<Entry>| {
            tree.update(cx, |tree, cx| {
                tree.context = Some((point(px(10.), px(60.)), on));
                cx.notify();
            });
            cx.update(|window, cx| {
                window.render_frame(cx);
                let menu = window.find("tree-context-menu");
                assert_eq!(menu.role(), Some(Role::Menu));
                let entries = window.find_all_by_role(Role::MenuItem);
                let labels = entries.iter().map(|e| e.label().unwrap().to_string());
                (
                    menu.label().unwrap().to_string(),
                    labels.collect::<Vec<_>>(),
                )
            })
        };
        let entry = |name: &str, dir| Entry {
            path: root.join(name),
            dir,
            ignored: false,
        };
        let (name, entries) = menu(Some(entry("y.txt", false)));
        assert_eq!(name, "y.txt actions");
        assert_eq!(entries, ["Open folder", "Rename", "Delete"]);
        let (name, entries) = menu(Some(entry("docs", true)));
        assert_eq!(name, "docs actions");
        let new = ["New note", "New presentation", "New canvas", "New folder"];
        let done = ["Open folder", "Rename", "Delete"];
        assert_eq!(entries, [&new[..], &done].concat());
        assert_eq!(menu(None).1, [&new[..], &["Open folder"]].concat());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// What a desktop was asked.
    type Asked = Arc<Mutex<Vec<Ask>>>;

    /// Gives `tree` a desktop that opens nothing and only writes down what it is asked; what
    /// `fails` is true of, it cannot do.
    fn desktop(tree: &Entity<Tree>, fails: fn(&Ask) -> bool, cx: &mut VisualTestContext) -> Asked {
        let asked = Asked::default();
        let seen = asked.clone();
        tree.update(cx, |tree, _| {
            tree.desktop = Arc::new(move |ask| {
                let answer = match fails(&ask) {
                    true => Err("nothing answers".to_string()),
                    false => Ok(()),
                };
                seen.lock().unwrap().push(ask);
                Box::pin(async move { answer })
            });
        });
        asked
    }

    /// The menu of a right click on the row of `on`, or under the rows.
    fn right_click(on: Option<&Path>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.render_frame(cx));
        match on {
            Some(path) => {
                let row = ElementId::Path(path.to_path_buf().into());
                cx.update(|window, cx| window.right_click(row, cx));
            }
            None => {
                let under = point(px(80.), px(400.));
                cx.simulate_mouse_down(under, MouseButton::Right, Modifiers::default());
                cx.simulate_mouse_up(under, MouseButton::Right, Modifiers::default());
            }
        }
        cx.update(|window, cx| window.render_frame(cx));
    }

    fn pick(entry: &'static str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.click(entry, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
    }

    /// Asks for the place of `on`, or of what is under the rows, by a right click.
    fn open_folder(on: Option<&Path>, cx: &mut VisualTestContext) {
        right_click(on, cx);
        pick("tree-menu-open-folder", cx);
    }

    fn toasts(cx: &mut VisualTestContext) -> Entity<ToastStack> {
        cx.update(|_, cx| cx.new(ToastStack::new))
    }

    fn said(toasts: &Entity<ToastStack>, cx: &mut VisualTestContext) -> Vec<String> {
        toasts.read_with(cx, |toasts, _| {
            let titles = toasts.toasts().map(|toast| toast.title().to_string());
            titles.collect()
        })
    }

    #[gpui_kit::test]
    fn a_folder_s_menu_opens_that_folder(cx: &mut TestAppContext) {
        let root = notes("place-folder", 0);
        let (tree, cx) = tree(&root, true, cx);
        let asked = desktop(&tree, |_| false, cx);
        let docs = root.join("docs");
        open_folder(Some(&docs), cx);
        assert_eq!(*asked.lock().unwrap(), [Ask::Folder(docs)]);
        assert!(!tree.read_with(cx, |tree, cx| tree.menu_open(cx)));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_s_menu_opens_its_folder_with_the_file_selected(cx: &mut TestAppContext) {
        let root = notes("place-file", 0);
        let (tree, cx) = tree(&root, true, cx);
        let (asked, toasts) = (desktop(&tree, |_| false, cx), toasts(cx));
        open_folder(Some(&root.join("y.txt")), cx);
        let file = format!("file://{}/y.txt", root.display());
        assert_eq!(*asked.lock().unwrap(), [Ask::Select(file)]);
        assert!(said(&toasts, cx).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_menu_under_the_rows_opens_the_folder_shown_as_the_header_s_does(
        cx: &mut TestAppContext,
    ) {
        let root = notes("place-under", 0);
        let (tree, cx) = tree(&root, true, cx);
        let asked = desktop(&tree, |_| false, cx);
        open_folder(None, cx);
        assert_eq!(*asked.lock().unwrap(), [Ask::Folder(root.clone())]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_header_s_menu_opens_the_folder_shown(cx: &mut TestAppContext) {
        let root = notes("place-header", 0);
        let (tree, cx) = tree(&root, true, cx);
        let asked = desktop(&tree, |_| false, cx);
        pick("tree-folder-actions", cx);
        pick("open-folder-label", cx);
        assert_eq!(*asked.lock().unwrap(), [Ask::Folder(root.clone())]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_named_with_spaces_and_accents_is_asked_by_its_address(cx: &mut TestAppContext) {
        let root = notes("place-named", 0);
        let file = root.join("été à la mer 50%.txt");
        std::fs::write(&file, "").unwrap();
        let (tree, cx) = tree(&root, true, cx);
        let asked = desktop(&tree, |_| false, cx);
        open_folder(Some(&file), cx);
        let name = "%C3%A9t%C3%A9%20%C3%A0%20la%20mer%2050%25.txt";
        let file = format!("file://{}/{name}", root.display());
        assert_eq!(*asked.lock().unwrap(), [Ask::Select(file)]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_deleted_meanwhile_is_said_and_nothing_is_asked(cx: &mut TestAppContext) {
        let root = notes("place-gone", 0);
        let (tree, cx) = tree(&root, true, cx);
        let (asked, toasts) = (desktop(&tree, |_| false, cx), toasts(cx));
        let file = root.join("y.txt");
        right_click(Some(&file), cx);
        std::fs::remove_file(&file).unwrap();
        pick("tree-menu-open-folder", cx);
        assert!(asked.lock().unwrap().is_empty());
        let gone = format!("{} is not there", file.display());
        assert_eq!(said(&toasts, cx), [gone]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn without_a_file_manager_on_the_bus_a_file_s_folder_is_opened(cx: &mut TestAppContext) {
        let root = notes("place-no-bus", 0);
        let (tree, cx) = tree(&root, true, cx);
        let asked = desktop(&tree, |ask| matches!(ask, Ask::Select(_)), cx);
        let toasts = toasts(cx);
        open_folder(Some(&root.join("y.txt")), cx);
        let file = format!("file://{}/y.txt", root.display());
        let both = [Ask::Select(file), Ask::Folder(root.clone())];
        assert_eq!(*asked.lock().unwrap(), both);
        assert!(said(&toasts, cx).is_empty(), "it opened");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_manager_that_cannot_be_opened_is_said(cx: &mut TestAppContext) {
        let root = notes("place-none", 0);
        let (tree, cx) = tree(&root, true, cx);
        desktop(&tree, |_| true, cx);
        let toasts = toasts(cx);
        let why = |folder: &Path| format!("{} not opened: nothing answers", folder.display());
        let docs = root.join("docs");
        open_folder(Some(&docs), cx);
        assert_eq!(said(&toasts, cx), [why(&docs)]);
        open_folder(Some(&root.join("y.txt")), cx);
        assert_eq!(said(&toasts, cx), [why(&docs), why(&root)]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A canvas of one card, not laid out as Rature writes one.
    const BOARD: &str = r#"{"nodes":[
        {"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":50}
    ],"edges":[]}"#;

    /// `BOARD` with its card's text changed.
    fn reworded() -> String {
        BOARD.replace(r#""text":"A""#, r#""text":"B""#)
    }

    /// A canvas in `root`, read once as `BOARD` and closed, its file now holding `now`.
    fn closed_canvas(root: &Path, now: &str) -> PathBuf {
        let file = root.join("board.canvas");
        state::mark_read(&file, &Canvas::read(BOARD).snapshot());
        std::fs::write(&file, now).unwrap();
        file
    }

    /// Another program writes `now` in `file`, and the watcher tells of it: whether it has the dot.
    fn written_outside(
        tree: &Entity<Tree>,
        file: &Path,
        now: &str,
        cx: &mut VisualTestContext,
    ) -> bool {
        std::fs::write(file, now).unwrap();
        cx.update(|_, cx| {
            tree.update(cx, |tree, cx| tree.told_of(file, cx));
        });
        cx.run_until_parked();
        tree.read_with(cx, |tree, _| tree.is_changed(file))
    }

    #[gpui_kit::test]
    fn a_closed_canvas_whose_card_changes_on_disk_gets_the_dot(cx: &mut TestAppContext) {
        let root = notes("canvas-changed", 0);
        let file = closed_canvas(&root, BOARD);
        let (tree, cx) = tree(&root, true, cx);
        assert!(!tree.read_with(cx, |tree, _| tree.is_changed(&file)));
        assert!(written_outside(&tree, &file, &reworded(), cx));
        // Put back as it was read, it has nothing to show.
        assert!(!written_outside(&tree, &file, BOARD, cx));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_canvas_changed_before_its_folder_is_shown_has_the_dot(cx: &mut TestAppContext) {
        let root = notes("canvas-before", 0);
        let file = closed_canvas(&root, &reworded());
        // Never read: nothing to compare it to.
        let unread = root.join("unread.canvas");
        std::fs::write(&unread, BOARD).unwrap();
        let (tree, cx) = tree(&root, true, cx);
        tree.read_with(cx, |tree, _| {
            assert!(tree.is_changed(&file));
            assert!(!tree.is_changed(&unread));
        });
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_closed_canvas_only_laid_out_again_gets_no_dot(cx: &mut TestAppContext) {
        let root = notes("canvas-laid-out", 0);
        let file = closed_canvas(&root, BOARD);
        let (tree, cx) = tree(&root, true, cx);
        let one_line = BOARD.replace('\n', "");
        let spaced = BOARD.replace(':', ": ").replace(',', ",\n  ");
        for same in [one_line, spaced, format!("{BOARD}\n")] {
            assert!(!written_outside(&tree, &file, &same, cx), "{same}");
        }
        // It is watched all along.
        assert!(written_outside(&tree, &file, &reworded(), cx));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_canvas_rature_writes_gets_no_dot_before_it_is_marked_read(cx: &mut TestAppContext) {
        let root = notes("canvas-own", 0);
        let file = closed_canvas(&root, BOARD);
        let (tree, cx) = tree(&root, true, cx);
        let writing = canvas_changes::own_write(&file);
        assert!(!written_outside(&tree, &file, &reworded(), cx));
        state::mark_read(&file, &Canvas::read(&reworded()).snapshot());
        drop(writing);
        advance(cx, Duration::from_millis(100));
        assert!(!tree.read_with(cx, |tree, _| tree.is_changed(&file)));
        // What another program writes next is seen.
        assert!(written_outside(&tree, &file, BOARD, cx));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_changed_outside_has_the_dot_a_canvas_laid_out_again_none(cx: &mut TestAppContext) {
        let root = notes("dot", 0);
        let (tree, cx) = tree(&root, true, cx);
        // Whether `name` has the dot, last read as `read` and holding `now`.
        let mut dotted = |name: &str, read: &str, now: &str| {
            let file = root.join(name);
            state::mark_read(&file, read);
            std::fs::write(&file, now).unwrap();
            cx.update(|_, cx| {
                tree.update(cx, |tree, cx| tree.recheck(file.clone(), cx));
            });
            cx.run_until_parked();
            tree.read_with(cx, |tree, _| tree.is_changed(&file))
        };
        // What is kept of a canvas read is Rature's own writing of it.
        let read = Canvas::read(BOARD).snapshot();
        assert_ne!(read, BOARD);
        let one_line = BOARD.replace('\n', "");
        let spaced = BOARD.replace(':', ": ").replace(',', ",\n  ");
        for same in [BOARD, &read, &one_line, &spaced, &format!("{BOARD}\n")] {
            assert!(!dotted("board.canvas", &read, same), "{same}");
        }
        for other in [
            BOARD.replace(r#""text":"A""#, r#""text":"B""#),
            BOARD.replace(r#""x":0"#, r#""x":20"#),
            r#"{"nodes":[],"edges":[]}"#.into(),
            "{broken".into(),
        ] {
            assert!(dotted("board.canvas", &read, &other), "{other}");
        }
        // A note's text is what it holds: a line break more is a change.
        assert!(!dotted("note.md", "# A\n", "# A\n"));
        assert!(dotted("note.md", "# A\n", "# A\n\n"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_header_gives_way_to_the_name_one_thing_at_a_time() {
        let open = Some(84.);
        let [all, icons, no_folder, no_gear, least] = Header::FITS;
        let rooms = Header::FITS.map(|header| header.room(260., open));
        assert!(rooms.is_sorted_by(|a, b| a < b), "{rooms:?}");
        // At the default width: a name as wide as the room each leaves, then a little wider.
        for (header, room) in Header::FITS.into_iter().zip(rooms) {
            assert_eq!(Header::fit(260., room, open), header);
        }
        assert_eq!(Header::fit(260., rooms[0] + 1., open), icons);
        assert_eq!(Header::fit(260., rooms[2] + 1., open), no_gear);
        // Too long whatever gives way: the buttons stay once the name can be known.
        assert_eq!(Header::fit(260., 2000., open), no_folder);
        // Wide, nothing gives way; at its narrowest, all that can does.
        assert_eq!(Header::fit(800., 120., open), all);
        assert_eq!(Header::fit(120., 2000., open), least);
        assert!(least.room(120., open) >= 36., "a few letters");
        // "Open" and ⚙ elsewhere, in the bar: their room is the name's.
        assert_eq!(Header::fit(260., 100., None), all);
    }

    #[test]
    fn only_the_folders_shown_open_are_watched() {
        let p = |s: &str| PathBuf::from(s);
        let dir = |s: &str| Entry {
            path: p(s),
            dir: true,
            ignored: false,
        };
        let children = HashMap::from([
            (p("/r"), vec![dir("/r/a"), dir("/r/b"), dir("/r/target")]),
            (p("/r/a"), vec![dir("/r/a/deep")]),
            (p("/r/b"), vec![dir("/r/b/inner")]),
        ]);
        // `b` is closed with `inner` left open under it; `target` is never opened.
        let open = HashSet::from([p("/r"), p("/r/a"), p("/r/a/deep"), p("/r/b/inner")]);
        let mut shown: Vec<PathBuf> = shown_folders(&p("/r"), &open, &children)
            .into_iter()
            .collect();
        shown.sort();
        assert_eq!(shown, [p("/r"), p("/r/a"), p("/r/a/deep")]);
    }

    /// A folder of `files`, each empty, and those named with a `/` at the end folders.
    fn holding(name: &str, files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rature-tree-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for file in files {
            let path = root.join(file);
            match file.ends_with('/') {
                true => std::fs::create_dir_all(path).unwrap(),
                false => {
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(path, "").unwrap();
                }
            }
        }
        root
    }

    /// The rows of `tree`, a greyed one with a `~` before it.
    fn listed(tree: &Entity<Tree>, cx: &mut VisualTestContext) -> Vec<String> {
        let rows = tree.read_with(cx, |tree, _| tree.listed());
        rows.into_iter()
            .map(|(name, grey)| if grey { format!("~{name}") } else { name })
            .collect()
    }

    /// Opens or closes a folder of `tree`.
    fn fold(tree: &Entity<Tree>, folder: &str, cx: &mut VisualTestContext) {
        tree.update(cx, |tree, cx| tree.activate(tree.root.join(folder), cx));
        cx.run_until_parked();
    }

    /// `hidden` in the config, in use.
    fn hide(entries: &[&str], cx: &mut VisualTestContext) {
        let hidden = entries.iter().map(|e| e.to_string()).collect();
        cx.update(|_, cx| {
            cx.set_global(Config {
                hidden,
                ..Config::default()
            })
        });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn all_but_the_default_hidden_names_is_listed_folders_first(cx: &mut TestAppContext) {
        let files = [
            ".env",
            ".github/ci.yml",
            "dist/out.js",
            "specs/.git",
            "specs/a.md",
            "node_modules/x.js",
            ".git/config",
            "README.md",
            "b.md",
        ];
        let root = holding("all", &files);
        std::fs::write(root.join(".gitignore"), ".env\ndist/\n").unwrap();
        let (tree, cx) = tree(&root, true, cx);
        fold(&tree, "specs", cx);
        assert_eq!(
            listed(&tree, cx),
            [
                ".github",
                "~dist",
                "specs",
                // The file `.git` of a submodule is left out as the folder is.
                "specs/a.md",
                "~.env",
                ".gitignore",
                "b.md",
                "README.md"
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn what_git_ignores_is_greyed_by_the_rules_above_and_below(cx: &mut TestAppContext) {
        let files = [
            ".git/config",
            "app/.env",
            "app/.editorconfig",
            "app/dist/deep/a.md",
            "app/dist/b.md",
            "app/docs/draft.md",
            "app/docs/plan.md",
        ];
        let top = holding("grey", &files);
        std::fs::write(top.join(".gitignore"), ".env\ndist/\n").unwrap();
        std::fs::write(top.join("app/docs/.gitignore"), "draft.md\n").unwrap();
        let (tree, cx) = tree(&top.join("app"), true, cx);
        for folder in ["dist", "dist/deep", "docs"] {
            fold(&tree, folder, cx);
        }
        assert_eq!(
            listed(&tree, cx),
            [
                "~dist",
                "~dist/deep",
                "~dist/deep/a.md",
                "~dist/b.md",
                "docs",
                "docs/.gitignore",
                "~docs/draft.md",
                "docs/plan.md",
                ".editorconfig",
                "~.env"
            ]
        );
        // Said too to who does not see the grey.
        let rows = told(&tree, cx);
        assert_eq!(rows[0].description(), Some(IGNORED));
        assert_eq!(rows[4].description(), None);
        std::fs::remove_dir_all(top).unwrap();
    }

    #[gpui_kit::test]
    fn an_ignored_row_is_fainter_and_reads_once_selected(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            let p = palette(cx);
            let row = |dir, ignored| Entry {
                path: PathBuf::from("/garden/x"),
                dir,
                ignored,
            };
            for dir in [true, false] {
                let on_side = |ignored, selected| {
                    contrast(ink(&row(dir, ignored), false, selected, &p), p.side)
                };
                assert!(on_side(true, false) < on_side(false, false));
                assert!(on_side(true, false) >= IGNORED_CONTRAST);
                assert!(on_side(true, true) >= TEXT_CONTRAST);
                // The file being read, on its highlight.
                let read = ink(&row(dir, true), true, false, &p);
                assert!(contrast(read, p.sel) >= TEXT_CONTRAST);
            }
        });
    }

    #[gpui_kit::test]
    fn the_grey_follows_the_gitignore_changed(cx: &mut TestAppContext) {
        let top = holding("rules", &[".git/config", "app/a.log", "app/docs/b.log"]);
        let root = top.join("app");
        let (tree, cx) = tree(&root, true, cx);
        fold(&tree, "docs", cx);
        assert_eq!(listed(&tree, cx), ["docs", "docs/b.log", "a.log"]);
        // Its own, then that of a folder above it.
        let mut write = |file: &Path, rules: &str| {
            std::fs::write(file, rules).unwrap();
            tree.update(cx, |tree, cx| tree.told_of(file, cx));
            cx.run_until_parked();
            listed(&tree, cx)
        };
        let own = root.join(".gitignore");
        let grey = write(&own, "*.log\n");
        assert_eq!(grey, ["docs", "~docs/b.log", ".gitignore", "~a.log"]);
        let grey = write(&own, "/a.log\n");
        assert_eq!(grey, ["docs", "docs/b.log", ".gitignore", "~a.log"]);
        let grey = write(&top.join(".gitignore"), "docs/\n");
        assert_eq!(grey, ["~docs", "~docs/b.log", ".gitignore", "~a.log"]);
        // Which is watched up to the repository's top, and no further.
        assert_eq!(rules_above(&root), std::slice::from_ref(&top));
        assert!(rules_above(&top).is_empty());
        std::fs::remove_dir_all(top).unwrap();
    }

    #[gpui_kit::test]
    fn the_hidden_names_changed_are_followed_at_once(cx: &mut TestAppContext) {
        let root = holding("hidden", &["a.log", "b.md", "docs/c.log", ".git/config"]);
        let (tree, cx) = tree(&root, true, cx);
        fold(&tree, "docs", cx);
        assert_eq!(listed(&tree, cx), ["docs", "docs/c.log", "a.log", "b.md"]);
        tree.update(cx, |tree, _| tree.selected = Some(root.join("a.log")));
        // One that is no pattern breaks nothing.
        hide(&["[a", "*.log"], cx);
        assert_eq!(listed(&tree, cx), [".git", "docs", "b.md"]);
        assert_eq!(tree.read_with(cx, |tree, _| tree.selected.clone()), None);
        hide(&["docs"], cx);
        assert_eq!(listed(&tree, cx), [".git", "a.log", "b.md"]);
        hide(&[], cx);
        assert_eq!(
            listed(&tree, cx),
            [".git", "docs", "docs/c.log", "a.log", "b.md"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_closed_ignored_folder_is_neither_read_nor_watched(cx: &mut TestAppContext) {
        let root = holding("closed", &["dist/deep/a.md", "docs/b.md"]);
        std::fs::write(root.join(".gitignore"), "dist/\n").unwrap();
        let (tree, cx) = tree(&root, true, cx);
        let known = |cx: &mut VisualTestContext| {
            tree.read_with(cx, |tree, _| {
                let read: HashSet<PathBuf> = tree.children.keys().cloned().collect();
                let watched = shown_folders(&tree.root, &tree.open, &tree.children);
                (read, watched)
            })
        };
        let only = |folders: &[&str]| -> HashSet<PathBuf> {
            folders.iter().map(|folder| root.join(folder)).collect()
        };
        assert_eq!(known(cx), (only(&[""]), only(&[""])));
        // Not either as the rules or the hidden names change.
        tree.update(cx, |tree, cx| tree.told_of(&root.join(".gitignore"), cx));
        hide(&[], cx);
        assert_eq!(known(cx), (only(&[""]), only(&[""])));
        // Opened, it is read alone; closed, it is watched no more.
        fold(&tree, "dist", cx);
        let both = only(&["", "dist"]);
        assert_eq!(known(cx), (both.clone(), both));
        fold(&tree, "dist", cx);
        assert_eq!(known(cx).1, only(&[""]));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_file_is_dragged_from_its_row_never_a_folder() {
        let file = Entry {
            path: PathBuf::from("/garden/shots/wide.png"),
            dir: false,
            ignored: false,
        };
        let dragged = TreeFile::of(&file).unwrap();
        assert_eq!(dragged.path, PathBuf::from("/garden/shots/wide.png"));
        assert!(!dragged.taken.get());
        // The canvas it is dropped onto says so, to every copy of it.
        dragged.clone().take();
        assert!(dragged.taken.get());
        let folder = Entry {
            path: PathBuf::from("/garden/shots"),
            dir: true,
            ignored: false,
        };
        assert_eq!(TreeFile::of(&folder), None);
    }

    #[test]
    fn a_drag_let_go_close_by_on_no_canvas_is_a_click() {
        let at = |x: f32, y: f32| Point { x: px(x), y: px(y) };
        let from = at(100., 50.);
        // A hand that shakes: within 8 px, the file opens.
        assert!(opens_as_click(from, at(103., 54.), false));
        assert!(opens_as_click(from, at(100. + CLICK_SLOP, 50.), false));
        assert!(opens_as_click(from, from, false));
        // Further: a drag let go elsewhere, nothing opens.
        assert!(!opens_as_click(from, at(106., 56.), false));
        assert!(!opens_as_click(from, at(100., 80.), false));
        // Dropped onto a canvas, however close: the card it made is enough.
        assert!(!opens_as_click(from, at(101., 50.), true));
    }

    #[test]
    fn the_folder_s_path_is_copied_whole() {
        let folder = PathBuf::from("/home/someone/notes/_specs été");
        assert_eq!(path_text(&folder), "/home/someone/notes/_specs été");
    }
}
