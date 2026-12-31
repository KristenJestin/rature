//! The window: the reader, a folder's tree beside it, and the picker and the settings over them.

use std::path::{Path, PathBuf};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::config::{Config, Side};
use crate::files::{self, Kind};
use crate::formats::is_markdown;
use crate::instance::Ask;
use crate::open_menu::{self, OpenMenu, Place};
use crate::picker::{Choice, Picker, PickerEvent, Target};
use crate::reader::{self, Jump, Reader, ReaderEvent};
use crate::settings::{Settings, SettingsEvent};
use crate::start::{Listed, Start, StartEvent};
use crate::state::{Opening, State};
use crate::timing;
use crate::tree::{Tree, TreeEvent};
use crate::windows::{self, Shown};
use crate::{comment_desk, comment_view, comments, drafts, render, state, trash};
use gpui_design_system::motion::{MODAL, PANEL};
use gpui_design_system::toast::Toast;
use gpui_design_system::{Confirm, ToastStack};
use gpui_design_system::{fade, palette, toast};

actions!(
    workspace,
    [
        FindFile,
        OpenPath,
        SearchFolder,
        Outline,
        ToggleTree,
        FocusTree,
        FocusReader,
        NewNote,
        NewWindow,
        DiscardDraft,
        OpenSettings
    ]
);

pub fn bind_keys(cx: &mut App) {
    crate::open_menu::bind_keys(cx);
    cx.bind_keys(keys());
}

/// The window's own keys, as [`bind_keys`] binds them after the open menu's.
pub fn keys() -> Vec<KeyBinding> {
    let mut keys = vec![
        KeyBinding::new("f", FindFile, Some("Start")),
        KeyBinding::new("shift-o", OpenPath, Some("Start")),
        // On a canvas `f` follows its changes (`canvas_view`); `Ctrl-k` and `Ctrl-p` still find a
        // file. Left to the order of the bindings, this one, bound later, would win at the same
        // depth.
        KeyBinding::new("f", FindFile, Some("Reader && !Canvas")),
        KeyBinding::new("f", FindFile, Some("Tree")),
    ];
    for at in ["Reader", "Tree"] {
        keys.extend([
            KeyBinding::new("s", SearchFolder, Some(at)),
            KeyBinding::new("t", ToggleTree, Some(at)),
            KeyBinding::new("shift-o", OpenPath, Some(at)),
        ]);
    }
    keys.extend([
        // A canvas has no headings: there `o` shows or hides its minimap (`canvas_view`).
        KeyBinding::new("o", Outline, Some("Reader && !Canvas")),
        // A picker keeps its own `Ctrl-k` and `Ctrl-p` (previous), being deeper.
        KeyBinding::new("ctrl-k", FindFile, Some("Workspace")),
        KeyBinding::new("ctrl-p", FindFile, Some("Workspace")),
        KeyBinding::new("ctrl-shift-f", SearchFolder, Some("Workspace")),
        KeyBinding::new("ctrl-h", FocusTree, Some("Workspace")),
        KeyBinding::new("ctrl-l", FocusReader, Some("Workspace")),
        // From anywhere in the window, a field being typed in too; a picker and the open menu
        // keep their own `Ctrl-n` (next), being deeper.
        KeyBinding::new("ctrl-n", NewNote, Some("Workspace")),
        KeyBinding::new("ctrl-shift-n", NewWindow, Some("Workspace")),
        settings_key(),
        // Not while a block is edited: the page's "Reader" is then left out.
        KeyBinding::new("shift-delete", DiscardDraft, Some("Reader")),
        KeyBinding::new("shift-delete", DiscardDraft, Some("Start")),
    ]);
    keys
}

/// `Ctrl-,`, from anywhere too; again, it leaves the settings. The ⚙ button, in the tree's header or
/// the content's bar, sends the same action (`reader::settings_button`).
fn settings_key() -> KeyBinding {
    KeyBinding::new("ctrl-,", OpenSettings, Some("Workspace"))
}

/// The window's title with nothing open, and what ends it otherwise.
pub const APP_NAME: &str = "Rature";

pub struct Workspace {
    reader: Entity<Reader>,
    tree: Option<Entity<Tree>>,
    tree_shown: bool,
    tree_subscription: Option<Subscription>,
    picker: Option<(Entity<Picker>, Subscription)>,
    /// What held the keys before the picker, which gets them back when nothing is chosen.
    picker_back: Option<WeakFocusHandle>,
    /// The note, no more there, whose comments go to the file the picker open chooses.
    attaching: Option<PathBuf>,
    /// With nothing open: the recent files and the file chooser.
    start: Option<(Entity<Start>, Subscription)>,
    /// The settings, over the rest while they are open; then those left, drawn the time they fade
    /// out.
    settings: Option<(Entity<Settings>, Subscription)>,
    settings_left: Option<Entity<Settings>>,
    /// The draft asked to be thrown away, while the dialog that confirms it is open; the last one
    /// asked, so that the dialog fades out with its name.
    discarding: Option<PathBuf>,
    asked: Option<PathBuf>,
    /// The file or folder of the tree asked to be deleted, the last one asked, so that the dialog
    /// fades out with its name; and whether the dialog is open.
    delete_asked: Option<Deleting>,
    deleting: bool,
    /// At launch with nothing asked, the drafts being read off the main thread, to open the one
    /// written last, else the start page; the window shows nothing meanwhile. Anything shown
    /// before they are read drops it, which lets the read go.
    launching: Option<Task<()>>,
    toasts: Entity<ToastStack>,
    /// The "Open" menu, one for the window, which the tree's header or the reader's bar draws.
    open_menu: Entity<OpenMenu>,
    /// The window's title as last given to it.
    titled: String,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let reader = cx.new(|cx| Reader::new(window, cx));
        let subscription = cx.subscribe_in(
            &reader,
            window,
            |this, _, event: &ReaderEvent, window, cx| match event {
                ReaderEvent::Opened(path) => {
                    if let Some(tree) = &this.tree {
                        tree.update(cx, |tree, cx| tree.reveal(path, cx));
                    }
                }
                ReaderEvent::MarkedRead(path) => {
                    if let Some(tree) = &this.tree {
                        tree.update(cx, |tree, cx| tree.recheck(path.clone(), cx));
                    }
                }
                ReaderEvent::Attach(note) => this.choose_note(note.clone(), window, cx),
                ReaderEvent::Signature => {
                    this.open_settings(window, cx);
                    if let Some((settings, _)) = &this.settings {
                        settings.update(cx, |settings, cx| settings.show_comments(window, cx));
                    }
                }
            },
        );
        let (this, edited) = (cx.entity().downgrade(), reader.downgrade());
        let page = reader.read(cx).focus_handle().clone();
        let open_menu = cx.new(|cx| {
            OpenMenu::new(
                move |cx| {
                    this.upgrade()
                        .map(|this| this.read(cx).shown(cx))
                        .unwrap_or_default()
                },
                move |window, cx| {
                    if let Some(reader) = edited.upgrade() {
                        reader.update(cx, |reader, cx| reader.finish_editing(window, cx));
                    }
                },
                page,
                window,
                cx,
            )
        });
        let picked = cx.subscribe_in(&open_menu, window, |this, _, event, window, cx| {
            this.start_event(event, window, cx)
        });
        reader.update(cx, |reader, _| {
            reader.set_open_menu(open_menu.clone().into())
        });
        // The title follows what is shown, whoever opened it: the reader moves to another file by
        // itself too (a link, its history, "save as"), the workspace to a folder or the start page.
        let read = cx.observe_in(&reader, window, |this, _, window, cx| {
            this.retitle(window, cx);
        });
        let shown = cx.observe_in(&cx.entity(), window, |this, _, window, cx| {
            this.retitle(window, cx);
        });
        // The tree's side, from the settings or the file edited by hand.
        let configured = cx.observe_global::<Config>(|this, cx| {
            this.tree_changed(cx);
            cx.notify();
        });
        Self {
            reader,
            tree: None,
            tree_shown: false,
            tree_subscription: None,
            picker: None,
            picker_back: None,
            attaching: None,
            start: None,
            settings: None,
            settings_left: None,
            discarding: None,
            asked: None,
            delete_asked: None,
            deleting: false,
            launching: None,
            toasts: cx.new(ToastStack::new),
            open_menu,
            titled: String::new(),
            _subscriptions: vec![subscription, picked, read, shown, configured],
        }
    }

    /// The window's title: the file shown, else the folder, then the application; the application
    /// alone on the start page and with nothing open. The settings, over the rest, do not change it.
    fn title(&self, cx: &App) -> String {
        let reader = self.reader.read(cx);
        let name = match (&self.start, reader.path(), &self.tree) {
            (Some(_), _, _) | (None, None, None) => return APP_NAME.into(),
            (None, Some(draft), _) if reader.is_draft() => drafts::title(draft),
            (None, Some(file), _) => shown_name(file),
            (None, None, Some(tree)) => shown_name(tree.read(cx).root()),
        };
        format!("{name} — {APP_NAME}")
    }

    /// Gives the window its title, when it is another one: the reader notifies far more often.
    fn retitle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title(cx);
        if title != self.titled {
            window.set_window_title(&title);
            self.titled = title;
        }
    }

    pub fn reader(&self) -> &Entity<Reader> {
        &self.reader
    }

    /// What the window shows first: what the command line asked for; with nothing asked, the
    /// start page, or in the `first` window of the process the draft written last if there is
    /// one (no other window shows it yet), else the start page, once the drafts are read.
    pub fn launch(&mut self, ask: Ask, first: bool, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            Ask::New => self.new_note(window, cx),
            Ask::Open(path) => self.open(Some(path), window, cx),
            Ask::Show { path, ids } => {
                self.open(Some(path), window, cx);
                self.reader
                    .update(cx, |reader, cx| reader.show_cards(ids, cx));
            }
            Ask::Window if first => {
                // The drafts' folder can be on a slow disk: the window never waits for it.
                let latest = cx.background_executor().spawn(async { drafts::latest() });
                let handle = window.window_handle();
                self.launching = Some(cx.spawn(async move |this, cx| {
                    let latest = latest.await;
                    timing::mark("latest draft read (off the main thread)");
                    cx.update_window(handle, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            // This very task, let run to its end rather than cancelled within.
                            if let Some(own) = this.launching.take() {
                                own.detach();
                            }
                            // The start page has no file to read: the timings wait for none.
                            if latest.is_none() {
                                timing::end();
                            }
                            // The settings opened meanwhile stay: what the launch lands on goes
                            // behind them.
                            let kept = this.settings.take();
                            this.open(latest, window, cx);
                            if let Some((settings, subscription)) = kept {
                                let focus = settings.read(cx).focus_handle().clone();
                                this.settings = Some((settings, subscription));
                                window.focus(&focus, cx);
                                cx.notify();
                            }
                        })
                    })
                    .ok();
                }));
                cx.notify();
            }
            Ask::Window => self.open(None, window, cx),
        }
    }

    /// What the window shows, for the process to route a file to it and for the "Open" menu to
    /// leave it out: no file while the start page is up.
    pub fn shown(&self, cx: &App) -> Shown {
        Shown {
            file: self
                .start
                .is_none()
                .then(|| self.reader.read(cx).path().map(Path::to_path_buf))
                .flatten(),
            folder: self.tree.as_ref().map(|t| t.read(cx).root().to_path_buf()),
        }
    }

    /// A new window, on the start page.
    fn new_window(&mut self, _: &NewWindow, _: &mut Window, cx: &mut Context<Self>) {
        // Once this window's update is over: the new one is made from the app alone.
        cx.defer(|cx| {
            windows::open(Ask::Window, false, cx, |_| {});
        });
    }

    /// Whether the drafts are being read at launch, before anything is shown.
    pub fn launching(&self) -> bool {
        self.launching.is_some()
    }

    /// A blank note, a new draft, its first line being written. The folder's tree stays.
    pub fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(window, cx);
        let path = match drafts::create() {
            Ok(path) => path,
            Err(error) => {
                return toast(
                    Toast::failure(format!("Cannot make a new note: {error}")),
                    cx,
                );
            }
        };
        // Shown before the drafts are read at launch: their read is let go.
        self.launching = None;
        self.start = None;
        self.reader
            .update(cx, |reader, cx| reader.open_new(path, window, cx));
        let focus = self.reader.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        self.tree_changed(cx);
        cx.notify();
    }

    /// What the start page, or the "Open" menu that offers the same, asks.
    fn start_event(&mut self, event: &StartEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            StartEvent::Open(path) => {
                // A draft typed in another window is not typed in two.
                let here = window.window_handle().window_id();
                if drafts::is_draft(path)
                    && let Some(there) = windows::showing_elsewhere(path, here, cx)
                {
                    windows::activate(there, cx);
                } else {
                    self.open(Some(path.clone()), window, cx)
                }
            }
            StartEvent::New => self.new_note(window, cx),
            StartEvent::Discard(path) => self.ask_discard(path.clone(), cx),
            StartEvent::Settings => self.open_settings(window, cx),
        }
    }

    /// `Ctrl-,`: the settings, or back from them.
    fn settings_action(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings.as_ref().map(|(settings, _)| settings.clone()) {
            // Left once what was typed is written, as `Esc` leaves it.
            Some(settings) => {
                if settings.update(cx, |settings, cx| settings.can_leave(window, cx)) {
                    self.leave_settings(window, cx);
                }
            }
            None => self.open_settings(window, cx),
        }
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A block being edited takes the page's focus back as it ends: it ends first.
        self.reader
            .update(cx, |reader, cx| reader.finish_editing(window, cx));
        if self.settings.is_none() {
            self.settings_left = None;
            let settings = cx.new(|cx| Settings::new(window, cx));
            let subscription = cx.subscribe_in(
                &settings,
                window,
                |this, _, event: &SettingsEvent, window, cx| match event {
                    SettingsEvent::Closed => this.leave_settings(window, cx),
                },
            );
            self.settings = Some((settings, subscription));
        }
        if let Some((settings, _)) = &self.settings {
            let focus = settings.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// The settings go, if they are open, what was typed in them and not refused written; the keys
    /// go back to the page behind, and the modal is drawn the time it fades out.
    fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((settings, _)) = self.settings.take() else {
            return;
        };
        settings.update(cx, |settings, cx| settings.leave(cx));
        let focus = self.page_focus(cx);
        window.focus(&focus, cx);
        cx.notify();
        if cx.reduce_motion() {
            return;
        }
        let left = settings.entity_id();
        self.settings_left = Some(settings);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MODAL).await;
            this.update(cx, |this, cx| {
                // Not those left since, after a new opening.
                if this.settings_left.as_ref().map(Entity::entity_id) == Some(left) {
                    this.settings_left = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// What the window holds, as far as the page in front goes.
    fn pages(&self) -> Pages {
        Pages {
            launching: self.launching.is_some(),
            start: self.start.is_some(),
        }
    }

    /// What holds the keys when no picker nor dialog does: the settings, the start page, or the
    /// reader.
    fn page_focus(&self, cx: &App) -> FocusHandle {
        match (&self.settings, &self.start) {
            (Some((settings, _)), _) => settings.read(cx).focus_handle().clone(),
            (None, Some((start, _))) => start.read(cx).focus_handle().clone(),
            (None, None) => self.reader.read(cx).focus_handle().clone(),
        }
    }

    fn new_note_action(&mut self, _: &NewNote, window: &mut Window, cx: &mut Context<Self>) {
        self.new_note(window, cx);
    }

    /// Asks before the draft shown is thrown away.
    fn discard_draft(&mut self, _: &DiscardDraft, _: &mut Window, cx: &mut Context<Self>) {
        let reader = self.reader.read(cx);
        if self.start.is_none()
            && reader.is_draft()
            && let Some(path) = reader.path()
        {
            let path = path.to_path_buf();
            self.ask_discard(path, cx);
        }
    }

    fn ask_discard(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.asked = Some(path.clone());
        self.discarding = Some(path);
        cx.notify();
    }

    /// The draft asked about is thrown away; the start page shows if it was the page shown.
    fn discard_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.discarding.take() else {
            return;
        };
        let shown = self.reader.read(cx).is_draft() && self.reader.read(cx).path() == Some(&path);
        if shown {
            self.reader.update(cx, |reader, cx| reader.drop_draft(cx));
        }
        match drafts::discard(&path) {
            // The start page shown again lists it no more while its lists are read again.
            Ok(()) => cx.default_global::<Listed>().forget(&path),
            Err(error) => toast(
                Toast::failure(format!("Cannot discard the draft: {error}")),
                cx,
            ),
        }
        each_other(window, cx, |other, window, cx| {
            other.gone(&path, window, cx)
        });
        if shown || self.start.is_some() {
            self.open(None, window, cx);
        }
        cx.notify();
    }

    fn discard_cancelled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.discarding = None;
        let focus = match &self.start {
            Some((start, _)) => start.read(cx).focus_handle().clone(),
            None => self.reader.read(cx).focus_handle().clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Opens a file, or a folder with its tree and the README it may hold, at the top: it goes
    /// among the recent ones (what is gone to inside the folder shown goes through `open_file`).
    /// Nothing: the start page.
    pub fn open(&mut self, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        // Shown before the drafts are read at launch: their read is let go.
        self.launching = None;
        self.leave_settings(window, cx);
        self.start = None;
        match path {
            None => {
                let start = cx.new(Start::new);
                let subscription =
                    cx.subscribe_in(&start, window, |this, _, event: &StartEvent, window, cx| {
                        this.start_event(event, window, cx)
                    });
                let focus = start.read(cx).focus_handle().clone();
                window.focus(&focus, cx);
                self.start = Some((start, subscription));
            }
            Some(path) if path.is_dir() => {
                // Kept at once: a window killed rather than closed still lists it.
                cx.global_mut::<State>().opened(&path);
                cx.global::<State>().save();
                self.set_root(path.clone(), window, cx);
                self.tree_shown = true;
                match first_page(&path) {
                    // The folder is what was opened: its page stays out of the recent ones.
                    Some(page) => self.open_file(page, Jump::Restore, Opening::Inside, window, cx),
                    None => {
                        self.reader.update(cx, |reader, cx| reader.close(cx));
                        if let Some(tree) = &self.tree {
                            let focus = tree.read(cx).focus_handle().clone();
                            window.focus(&focus, cx);
                        }
                    }
                }
            }
            Some(path) => {
                // A file from elsewhere leaves the folder.
                if self
                    .tree
                    .as_ref()
                    .is_some_and(|t| !path.starts_with(t.read(cx).root()))
                {
                    self.tree = None;
                    self.tree_subscription = None;
                    self.tree_shown = false;
                }
                self.open_file(path, Jump::Restore, Opening::Top, window, cx)
            }
        }
        self.tree_changed(cx);
        cx.notify();
    }

    /// Tells the reader, whose bar holds the button that shows and hides the tree, and the tree,
    /// whose header holds the "Open" menu and ⚙ while it is shown; the bar holds them otherwise,
    /// never both in one frame.
    fn tree_changed(&self, cx: &mut Context<Self>) {
        let tree = self
            .tree
            .is_some()
            .then(|| (cx.global::<Config>().tree, self.tree_shown));
        let in_tree = open_menu::place(tree.map(|(_, shown)| shown)) == Place::Tree;
        if let Some(panel) = &self.tree {
            let menu = in_tree.then(|| self.open_menu.clone());
            panel.update(cx, |panel, cx| panel.set_open_menu(menu, cx));
        }
        // The tree's header may have made it an icon alone: the bar has the room for its label.
        if !in_tree {
            self.open_menu
                .update(cx, |menu, cx| menu.set_compact(false, cx));
        }
        self.reader
            .update(cx, |reader, cx| reader.set_tree(tree, cx));
    }

    fn open_file(
        &mut self,
        path: PathBuf,
        jump: Jump,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_settings(window, cx);
        // Before it is read: its wikilinks' names are looked for in the folder shown.
        let shown = self.tree.as_ref().map(|t| t.read(cx).root().to_path_buf());
        self.reader.update(cx, |reader, cx| {
            reader.set_folder(shown, cx);
            reader.open(path, jump, opening, window, cx)
        });
        let focus = self.reader.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
    }

    fn set_root(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .tree
            .as_ref()
            .is_some_and(|t| t.read(cx).root() == root)
        {
            return;
        }
        let page = self.reader.read(cx).focus_handle().clone();
        let edited = self.reader.downgrade();
        let settle = move |window: &mut Window, cx: &mut App| {
            if let Some(reader) = edited.upgrade() {
                reader.update(cx, |reader, cx| reader.finish_editing(window, cx));
            }
        };
        let tree = cx.new(|cx| Tree::new(root, page, settle, window, cx));
        let subscription =
            cx.subscribe_in(&tree, window, |this, _, event: &TreeEvent, window, cx| {
                this.tree_event(event, window, cx)
            });
        self.tree = Some(tree);
        self.tree_subscription = Some(subscription);
    }

    /// The folder searched and listed: the tree's, else the file's; never a draft's, which is
    /// Rature's own.
    fn root(&self, cx: &App) -> Option<PathBuf> {
        let reader = self.reader.read(cx);
        self.tree
            .as_ref()
            .map(|t| t.read(cx).root().to_path_buf())
            .or_else(|| {
                reader
                    .path()
                    .filter(|_| !reader.is_draft())
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
            })
    }

    fn show_picker(
        &mut self,
        make: impl FnOnce(&mut Window, &mut Context<Picker>) -> Picker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Another picker open keeps what held the keys before it.
        let over = self.picker.as_ref().map(|(picker, _)| picker.read(cx));
        if !over.is_some_and(Picker::is_open) {
            let menu = self.open_menu.clone();
            menu.update(cx, |menu, cx| menu.close(window, cx));
            if let Some(tree) = &self.tree {
                tree.update(cx, |tree, cx| tree.close_menus(window, cx));
            }
            // A block being edited takes the page's focus back as it ends, which would take the
            // keys from the picker the moment it opened: it ends first.
            self.reader
                .update(cx, |reader, cx| reader.finish_editing(window, cx));
            self.picker_back = window.focused(cx).map(|focused| focused.downgrade());
        }
        self.attaching = None;
        // It takes the keys as it is made.
        let picker = cx.new(|cx| make(window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &PickerEvent, window, cx| {
                let target = match event {
                    PickerEvent::Picked(target) => Some(target.clone()),
                    PickerEvent::Dismissed => None,
                };
                // Drawn a little longer, the time it fades out.
                let closing = this.picker.as_ref().map(|(p, _)| p.downgrade());
                let fading = if cx.reduce_motion() {
                    std::time::Duration::ZERO
                } else {
                    gpui_design_system::motion::MODAL
                };
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(fading).await;
                    this.update(cx, |this, cx| {
                        if this.picker.as_ref().map(|(p, _)| p.downgrade()) == closing {
                            this.picker = None;
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
                let back = this.picker_back.take().filter(|_| target.is_none());
                let focus = back
                    .and_then(|back| back.upgrade())
                    .unwrap_or_else(|| this.page_focus(cx));
                window.focus(&focus, cx);
                let attaching = this.attaching.take();
                match target {
                    Some(Target::File(path)) if attaching.is_some() => {
                        this.attach(attaching.unwrap_or_default(), path, cx)
                    }
                    // `f` and `s` go inside the folder; `O` opens at the top.
                    Some(Target::File(path)) => {
                        // From the start page, shown over a folder still open.
                        this.start = None;
                        this.open_file(path, Jump::Restore, Opening::Inside, window, cx)
                    }
                    Some(Target::Open(path)) => this.open(Some(path), window, cx),
                    Some(Target::Line(path, line)) => {
                        this.start = None;
                        this.open_file(path, Jump::Line(line), Opening::Inside, window, cx)
                    }
                    Some(Target::Block(block)) => {
                        this.leave_settings(window, cx);
                        this.reader.update(cx, |reader, cx| {
                            reader.reveal(block);
                            reader.jump(Jump::Block(block, 0.), window, cx)
                        })
                    }
                    None => {}
                }
                cx.notify();
            },
        );
        self.picker = Some((picker, subscription));
        cx.notify();
    }

    fn find_file(&mut self, _: &FindFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            return self.open_path(&OpenPath, window, cx);
        };
        let read = cx.global::<State>().read_last();
        self.show_picker(
            |window, cx| Picker::files(root, read, window, cx),
            window,
            cx,
        );
    }

    /// Asks which note the comments of `from`, no more there, are given to: one of the folder;
    /// with no folder, of the one `from` was in, else any, in the desktop's file chooser.
    fn choose_note(&mut self, from: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.root(cx) {
            return self.choose_note_in(root, from, window, cx);
        }
        let lost = from.clone();
        // The folder can be on a slow disk: the window never waits for it.
        let folder = cx.background_executor().spawn(async move {
            let folder = lost.parent().filter(|folder| folder.is_dir())?;
            // The drafts' own is no folder of the user's.
            (!drafts::is_draft(&lost)).then(|| folder.to_path_buf())
        });
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let folder = folder.await;
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| match folder {
                    Some(folder) => this.choose_note_in(folder, from, window, cx),
                    None => this.choose_note_anywhere(from, cx),
                })
            })
        })
        .detach();
    }

    /// The desktop's file chooser (the XDG portal), which offers any file: one that is no note is
    /// refused.
    fn choose_note_anywhere(&mut self, from: PathBuf, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Ok(paths)) => paths.into_iter().flatten().next().ok_or(None),
                Ok(Err(error)) => Err(Some(format!("The file chooser did not open: {error}"))),
                Err(_) => Err(None),
            };
            this.update(cx, |this, cx| match chosen {
                Ok(to) if is_markdown(&to) => this.attach(from, to, cx),
                Ok(to) => {
                    let name = shown_name(&to);
                    let why = format!("Not attached: {name} is not a Markdown note");
                    toast(Toast::failure(why), cx);
                }
                Err(Some(why)) => toast(Toast::failure(why), cx),
                Err(None) => {}
            })
            .ok();
        })
        .detach();
    }

    fn choose_note_in(
        &mut self,
        root: PathBuf,
        from: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = cx.global::<State>().read_last();
        self.show_picker(
            |window, cx| Picker::notes(root, read, window, cx),
            window,
            cx,
        );
        self.attaching = Some(from);
    }

    /// Gives the comments of `from` to the note `to`.
    fn attach(&mut self, from: PathBuf, to: PathBuf, cx: &mut Context<Self>) {
        let Some(desk) = comment_desk::desk(cx) else {
            return;
        };
        let count = desk.read(cx).of(&from).map_or(0, |c| c.threads.len());
        let done = desk.update(cx, |desk, cx| desk.attach(from, &to, cx));
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                let name = shown_name(&to);
                let said = match done {
                    Ok(()) => {
                        let threads = comment_view::plural(count, "thread");
                        let said = Toast::success(format!("{threads} attached to {name}"));
                        if this.reader.read(cx).path() == Some(to.as_path()) {
                            said
                        } else {
                            let workspace = cx.entity().downgrade();
                            said.action("Open", move |window, cx| {
                                let to = to.clone();
                                workspace
                                    .update(cx, |this, cx| {
                                        let at = Jump::Restore;
                                        this.open_file(to, at, Opening::Inside, window, cx)
                                    })
                                    .ok();
                            })
                        }
                    }
                    Err(error) => {
                        Toast::failure(format!("Not attached to {name}")).detail(error.to_string())
                    }
                };
                toast(said, cx);
            })
            .ok();
        })
        .detach();
    }

    fn open_path(&mut self, _: &OpenPath, window: &mut Window, cx: &mut Context<Self>) {
        let recent = cx.global::<State>().recent.clone();
        self.show_picker(|window, cx| Picker::open(recent, window, cx), window, cx);
    }

    fn search_folder(&mut self, _: &SearchFolder, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        self.show_picker(|window, cx| Picker::grep(root, window, cx), window, cx);
    }

    fn outline(&mut self, _: &Outline, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.reader.read(cx).document() else {
            return;
        };
        let top = doc.headings.iter().map(|h| h.level).min().unwrap_or(1);
        let choices: Vec<Choice> = doc
            .headings
            .iter()
            .map(|h| Choice {
                label: h.text.clone(),
                detail: String::new(),
                indent: usize::from(h.level - top),
                target: Target::Block(h.block),
            })
            .collect();
        self.show_picker(
            |window, cx| Picker::outline(choices, window, cx),
            window,
            cx,
        );
    }

    fn toggle_tree(&mut self, _: &ToggleTree, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(window, cx);
        if self.tree.is_none() {
            let Some(root) = self.root(cx) else { return };
            self.set_root(root, window, cx);
            if let Some(path) = self.reader.read(cx).path().map(Path::to_path_buf)
                && let Some(tree) = &self.tree
            {
                tree.update(cx, |tree, cx| tree.reveal(&path, cx));
            }
        }
        self.tree_shown = !self.tree_shown;
        if !self.tree_shown {
            let focus = self.reader.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        }
        self.tree_changed(cx);
        cx.notify();
    }

    fn focus_tree(&mut self, _: &FocusTree, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(window, cx);
        if let (Some(tree), true) = (&self.tree, self.tree_shown) {
            let focus = tree.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        }
    }

    fn focus_reader(&mut self, _: &FocusReader, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(window, cx);
        let focus = self.reader.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
    }

    fn tree_event(&mut self, event: &TreeEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TreeEvent::Open(path) => {
                self.open_file(path.clone(), Jump::Restore, Opening::Inside, window, cx)
            }
            TreeEvent::Created(path, Kind::Note) => {
                self.start = None;
                self.reader
                    .update(cx, |reader, cx| reader.open_new(path.clone(), window, cx));
                let focus = self.reader.read(cx).focus_handle().clone();
                window.focus(&focus, cx);
            }
            TreeEvent::Created(path, _) => {
                self.start = None;
                self.open_file(path.clone(), Jump::Restore, Opening::Inside, window, cx)
            }
            TreeEvent::Rename { from, name } => self.rename(from.clone(), name, window, cx),
            TreeEvent::Delete(path) => self.ask_delete(path.clone(), cx),
            TreeEvent::Changed => {
                if let Some((picker, _)) = &self.picker {
                    picker.update(cx, |picker, cx| picker.folder_changed(cx));
                }
            }
        }
    }

    /// Whether the reader shows `path`, or a file inside it.
    fn reads_inside(&self, path: &Path, cx: &App) -> bool {
        self.reader
            .read(cx)
            .path()
            .is_some_and(|shown| shown.starts_with(path))
    }

    /// Renames `from` as the tree asked: what is being written in the file shown, if it is in it,
    /// is written first; then the reader, its back and forward, and what is kept of it follow.
    fn rename(&mut self, from: PathBuf, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tree) = self.tree.clone() else {
            return;
        };
        let root = tree.read(cx).root().to_path_buf();
        self.put_down_inside(&from, cx);
        each_other(window, cx, |other, _, cx| other.put_down_inside(&from, cx));
        match files::rename(&root, &from, name) {
            Ok(to) => {
                let moved = cx.global_mut::<State>().moved(&from, &to);
                state::read_moved(&moved);
                comments::moved(&from, &to);
                cx.global::<State>().save();
                self.reader
                    .update(cx, |reader, cx| reader.moved(&from, &to, window, cx));
                tree.update(cx, |tree, cx| tree.renamed(&from, &to, window, cx));
                // Another window follows as its reader does; its tree sees the folder change.
                each_other(window, cx, |other, window, cx| {
                    other
                        .reader
                        .update(cx, |reader, cx| reader.moved(&from, &to, window, cx))
                });
            }
            Err(error) => {
                let why = match error.kind() {
                    std::io::ErrorKind::AlreadyExists => format!("{name} is there already"),
                    _ => format!("Not renamed: {error}"),
                };
                tree.update(cx, |tree, cx| tree.refuse(why, cx));
            }
        }
    }

    /// Asks before `path` is deleted: moved to the trash, or, on another file system than the
    /// trash, removed for good, which the dialog says plainly.
    fn ask_delete(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return toast(
                Toast::failure(format!("{} is not there", shown_name(&path))),
                cx,
            );
        };
        self.delete_asked = Some(Deleting {
            for_good: !trash::reaches(&trash::home_trash(), &path),
            folder: meta.is_dir(),
            path,
        });
        self.deleting = true;
        cx.notify();
    }

    fn delete_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.deleting = false;
        let (Some(asked), Some(tree)) = (self.delete_asked.clone(), &self.tree) else {
            return;
        };
        let root = tree.read(cx).root().to_path_buf();
        let name = shown_name(&asked.path);
        if !asked.for_good {
            // The trash gets the file as it was last typed, in any window.
            self.put_down_inside(&asked.path, cx);
            each_other(window, cx, |other, _, cx| {
                other.put_down_inside(&asked.path, cx)
            });
            match files::trash(&root, &asked.path, &trash::home_trash()) {
                Ok(_) => {
                    self.deleted(&asked.path, window, cx);
                    toast(Toast::success(format!("{name} moved to the trash")), cx);
                }
                // Moved onto another file system since it was asked: asked again, plainly.
                Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
                    self.delete_asked = Some(Deleting {
                        for_good: true,
                        ..asked
                    });
                    self.deleting = true;
                }
                Err(error) => toast(
                    Toast::failure(format!("{name} is not moved to the trash: {error}")),
                    cx,
                ),
            }
            return cx.notify();
        }
        // A folder's every file is removed: off the main thread.
        let path = asked.path.clone();
        let removed = cx
            .background_executor()
            .spawn(async move { files::remove(&root, &path) });
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let removed = removed.await;
            cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| match removed {
                    Ok(()) => {
                        this.deleted(&asked.path, window, cx);
                        toast(Toast::success(format!("{name} deleted for good")), cx);
                    }
                    Err(error) => toast(
                        Toast::failure(format!("{name} is not deleted: {error}")),
                        cx,
                    ),
                })
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn delete_cancelled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.deleting = false;
        if let Some(tree) = &self.tree {
            let focus = tree.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// `gone` is deleted: the reader, the tree and the files read last let go of it, here and in
    /// the other windows.
    fn deleted(&mut self, gone: &Path, window: &mut Window, cx: &mut Context<Self>) {
        cx.global_mut::<State>().forget(gone);
        cx.global::<State>().save();
        self.reader
            .update(cx, |reader, cx| reader.removed(gone, cx));
        if let Some(tree) = &self.tree {
            tree.update(cx, |tree, cx| tree.removed(gone, cx));
            let focus = tree.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        }
        each_other(window, cx, |other, window, cx| other.gone(gone, window, cx));
        cx.notify();
    }

    /// What is being written in the file shown is written, when it is `path` or inside it: it is
    /// about to be renamed or trashed.
    fn put_down_inside(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.reads_inside(path, cx) {
            self.reader.update(cx, |reader, cx| reader.put_down(cx));
        }
    }

    /// `gone` was deleted from another window: the reader and the tree let go of it. A window
    /// left with nothing to show, and no tree, shows the start page.
    fn gone(&mut self, gone: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.start.is_none() && self.reads_inside(gone, cx);
        self.reader
            .update(cx, |reader, cx| reader.removed(gone, cx));
        if let Some(tree) = &self.tree
            && gone.starts_with(tree.read(cx).root())
        {
            tree.update(cx, |tree, cx| tree.removed(gone, cx));
        }
        if shown && self.tree.is_none() {
            self.open(None, window, cx);
        }
        cx.notify();
    }

    /// The mouse's back and forward buttons, heard in the capture phase, before what is under
    /// the pointer (the page, the tree, a canvas's cards) could take them: a step through the
    /// reader's history, as its keys take. Not while the reader is hidden (the start page),
    /// nor under the settings, a picker or a dialog.
    fn mouse_navigate(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(direction) = reader::navigation(event.button) else {
            return;
        };
        let hidden = self.start.is_some() || self.launching();
        let asking = self.discarding.is_some() || self.deleting;
        let covered = self.settings.is_some() || self.picker.is_some() || asking;
        if hidden || covered {
            return;
        }
        cx.stop_propagation();
        self.reader
            .update(cx, |reader, cx| reader.navigate(direction, window, cx));
    }

    /// The dialog that asks before a file or a folder of the tree is deleted.
    fn delete_dialog(&self, cx: &mut Context<Self>) -> Option<Confirm> {
        let asked = self.delete_asked.as_ref()?;
        let name = shown_name(&asked.path);
        let (question, sentence, action) = match (asked.for_good, asked.folder) {
            (false, false) => (
                format!("Move {name} to the trash?"),
                "It can be restored from the trash. Links to it from other files are left as they are.",
                "Move to trash",
            ),
            (false, true) => (
                format!("Move the folder {name} to the trash?"),
                "It goes with all it holds, and can be restored from the trash.",
                "Move to trash",
            ),
            (true, false) => (
                format!("Delete {name} for good?"),
                "It is on another file system than the trash, so it cannot go there: it is removed for good, and cannot be restored.",
                "Delete for good",
            ),
            (true, true) => (
                format!("Delete the folder {name} for good?"),
                "It is on another file system than the trash, so it cannot go there: it is removed for good with all it holds, and cannot be restored.",
                "Delete for good",
            ),
        };
        let (confirmed, cancelled) = (cx.entity().downgrade(), cx.entity().downgrade());
        Some(
            Confirm::new("delete-file", question)
                .sentence(sentence)
                .action(action)
                .open(self.deleting)
                .on_confirm(move |window, cx| {
                    confirmed
                        .update(cx, |this, cx| this.delete_confirmed(window, cx))
                        .ok();
                })
                .on_cancel(move |window, cx| {
                    cancelled
                        .update(cx, |this, cx| this.delete_cancelled(window, cx))
                        .ok();
                }),
        )
    }
}

/// Runs `each` on the workspace of every window but `this` one, in its own window.
fn each_other(
    this: &Window,
    cx: &mut App,
    mut each: impl FnMut(&mut Workspace, &mut Window, &mut Context<Workspace>),
) {
    for (handle, workspace) in windows::others(this.window_handle().window_id(), cx) {
        handle
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| each(workspace, window, cx))
            })
            .ok();
    }
}

/// A file or a folder of the tree asked to be deleted.
#[derive(Clone)]
struct Deleting {
    path: PathBuf,
    /// It is on another file system than the trash: removed for good.
    for_good: bool,
    folder: bool,
}

/// A path's last name, as a dialog or a toast names it.
fn shown_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The page a folder opens on: its README or index, else its only Markdown file.
fn first_page(folder: &Path) -> Option<PathBuf> {
    for name in [
        "README.md",
        "readme.md",
        "Readme.md",
        "index.md",
        "INDEX.md",
    ] {
        let page = folder.join(name);
        if page.is_file() {
            return Some(page);
        }
    }
    let markdown: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_markdown(p))
        .collect();
    (markdown.len() == 1).then(|| markdown[0].clone())
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        timing::mark("workspace render");
        let t = palette(cx);
        let config = cx.global::<Config>().clone();
        // The panel folds to nothing and back, its tree sliding under the reader's edge.
        let shown = fade("tree-panel", self.tree_shown, PANEL, window, cx);
        let panel = self.tree.as_ref().filter(|_| shown > 0.0).map(|tree| {
            div()
                .flex_none()
                .w(px(config.tree_width * shown))
                .h_full()
                .overflow_hidden()
                .flex()
                .when(config.tree == Side::Left, |d| d.justify_end().border_r_1())
                .when(config.tree == Side::Right, |d| d.border_l_1())
                .border_color(t.line)
                .child(
                    div()
                        .flex_none()
                        .w(px(config.tree_width))
                        .h_full()
                        .opacity(shown)
                        .child(tree.clone()),
                )
        });
        let reader = div().flex_1().h_full().min_w_0().child(self.reader.clone());
        div()
            .key_context("Workspace")
            // The root, on the way of every focus: Ctrl shows the hand over links.
            .on_modifiers_changed(|event, window, _| render::modifiers_changed(event, window))
            .capture_any_mouse_down(cx.listener(Self::mouse_navigate))
            .on_action(cx.listener(Self::find_file))
            .on_action(cx.listener(Self::open_path))
            .on_action(cx.listener(Self::search_folder))
            .on_action(cx.listener(Self::outline))
            .on_action(cx.listener(Self::toggle_tree))
            .on_action(cx.listener(Self::focus_tree))
            .on_action(cx.listener(Self::focus_reader))
            .on_action(cx.listener(Self::new_note_action))
            .on_action(cx.listener(Self::new_window))
            .on_action(cx.listener(Self::discard_draft))
            .on_action(cx.listener(Self::settings_action))
            .size_full()
            .relative()
            .flex()
            .bg(t.bg)
            .text_color(t.text)
            .font_family(config.font.clone())
            .map(|d| match (self.pages().front(), config.tree) {
                (Front::Nothing, _) => d,
                (Front::Start, _) => {
                    d.children(self.start.as_ref().map(|(start, _)| start.clone()))
                }
                (Front::Reader, Side::Left) => d.children(panel).child(reader),
                (Front::Reader, Side::Right) => d.child(reader).children(panel),
            })
            .children(
                self.settings
                    .as_ref()
                    .map(|(settings, _)| settings.clone())
                    .or_else(|| self.settings_left.clone()),
            )
            .children(self.picker.as_ref().map(|(picker, _)| picker.clone()))
            .children(self.asked.as_ref().map(|path| {
                let (confirmed, cancelled) = (cx.entity().downgrade(), cx.entity().downgrade());
                Confirm::new(
                    "discard-draft",
                    format!("Discard the draft {}?", drafts::title(path)),
                )
                .sentence("What it holds is thrown away for good. No file of yours is touched.")
                .action("Discard draft")
                .open(self.discarding.is_some())
                .on_confirm(move |window, cx| {
                    confirmed
                        .update(cx, |this, cx| this.discard_confirmed(window, cx))
                        .ok();
                })
                .on_cancel(move |window, cx| {
                    cancelled
                        .update(cx, |this, cx| this.discard_cancelled(window, cx))
                        .ok();
                })
            }))
            .children(self.delete_dialog(cx))
            .child(self.toasts.clone())
            // Under RATURE_TIMING, the last element laid out and painted: it says when they end.
            .when(timing::on(), |d| {
                d.child(
                    canvas(
                        |_, _, _| timing::mark("  window laid out"),
                        |_, _, _, _| timing::mark("  window painted"),
                    )
                    .absolute()
                    .size_0(),
                )
            })
    }
}

/// Which of the window's pages it holds: the drafts being read at launch, the start page; else the
/// reader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pages {
    launching: bool,
    start: bool,
}

/// The page drawn in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Front {
    /// Neither the reader nor the start page before the launch knows which: either then shows at
    /// once, as it did when the drafts were read on the main thread.
    Nothing,
    Start,
    Reader,
}

impl Pages {
    fn front(self) -> Front {
        match self {
            Pages {
                launching: true, ..
            } => Front::Nothing,
            Pages { start: true, .. } => Front::Start,
            _ => Front::Reader,
        }
    }
}

#[cfg(test)]
impl Workspace {
    /// The settings, while they are open.
    pub fn settings(&self) -> Option<&Entity<Settings>> {
        self.settings.as_ref().map(|(settings, _)| settings)
    }

    /// The tree beside the page, shown or not.
    pub fn tree(&self) -> Option<&Entity<Tree>> {
        self.tree.as_ref()
    }

    /// What the toasts shown say.
    pub fn told(&self, cx: &App) -> Vec<String> {
        let toasts = self.toasts.read(cx).toasts();
        toasts.map(|toast| toast.title().to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude would bring its own `test` attribute.
    use super::{FindFile, Front, OpenSettings, Pages, Workspace, settings_key};
    use crate::canvas_view::{CanvasView, MAX_ZOOM};
    use crate::config::{Config, Side};
    use crate::live::Caret;
    use crate::reader::{Jump, settings_button};
    use crate::render::Host as _;
    use crate::spoken::NODES;
    use crate::state::{self, Opening, State};
    use crate::tree::TreeEvent;
    use gpui_kit::test::{ElementSnapshot, TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{App, ElementId, Entity, Keystroke, Role, TestAppContext, VisualTestContext};
    use gpui_kit::{Bounds, Pixels, Point, point, px, size};
    use gpui_kit::{ExternalPaths, FileDropEvent, Modifiers, MouseButton, TestDispatcher};
    use std::path::{Path, PathBuf};

    /// A folder of a README, `docs/plan.md` and `docs/tasks.md`.
    fn notes(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rature-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("docs")).unwrap();
        for file in ["README.md", "docs/plan.md", "docs/tasks.md"] {
            std::fs::write(root.join(file), "# Title\n\nText.\n").unwrap();
        }
        root
    }

    fn bind_keys(cx: &mut App) {
        crate::reader::bind_keys(cx);
        crate::canvas_view::bind_keys(cx);
        crate::live::bind_keys(cx);
        crate::list::bind_keys(cx);
        crate::table::bind_keys(cx);
        crate::tree::bind_keys(cx);
        crate::picker::bind_keys(cx);
        crate::start::bind_keys(cx);
        crate::settings::bind_keys(cx);
        super::bind_keys(cx);
    }

    /// The window on GPUI's test platform, `path` opened in it and read.
    fn window<'a>(
        path: &Path,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        // The watchers' events come from threads of their own.
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(true);
            cx.set_global(Config::default());
            cx.set_global(State::default());
            // A rename or a deletion is told to the other windows.
            crate::windows::init(cx);
            bind_keys(cx);
        });
        let (workspace, cx) = cx.add_window_view(Workspace::new);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open(Some(path.to_path_buf()), window, cx)
            });
        });
        cx.run_until_parked();
        (workspace, cx)
    }

    /// The finder's rows and the one selected, none when no finder is open.
    fn finder(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Option<(Vec<String>, usize)> {
        workspace.read_with(cx, |workspace, cx| {
            let (picker, _) = workspace.picker.as_ref()?;
            let picker = picker.read(cx);
            picker.is_open().then(|| picker.rows())
        })
    }

    fn shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<PathBuf> {
        workspace.read_with(cx, |workspace, cx| {
            workspace.reader.read(cx).path().map(Path::to_path_buf)
        })
    }

    /// Opens `path` as the command line does, the start page for none, and gives the title then.
    fn title_of(
        path: Option<PathBuf>,
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> String {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.open(path, window, cx));
        });
        cx.run_until_parked();
        cx.window_title().expect("a title")
    }

    #[gpui_kit::test]
    fn the_window_is_named_after_what_is_open(cx: &mut TestAppContext) {
        let root = notes("title-open");
        let folder = root.file_name().unwrap().to_str().unwrap().to_owned();
        let (workspace, cx) = window(&root.join("docs/plan.md"), cx);
        assert_eq!(cx.window_title().unwrap(), "plan.md — Rature");
        let tasks = Some(root.join("docs/tasks.md"));
        assert_eq!(title_of(tasks, &workspace, cx), "tasks.md — Rature");
        // A folder with no page to show first, then one that opens on its README.
        let docs = Some(root.join("docs"));
        assert_eq!(title_of(docs, &workspace, cx), "docs — Rature");
        let whole = Some(root.clone());
        assert_eq!(title_of(whole, &workspace, cx), "README.md — Rature");
        // Its page deleted, the folder is what is left.
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.deleted(&root.join("README.md"), window, cx)
            });
        });
        cx.run_until_parked();
        assert_eq!(cx.window_title(), Some(format!("{folder} — Rature")));
        // The start page, shown over the folder still open.
        assert_eq!(title_of(None, &workspace, cx), "Rature");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_window_follows_a_file_the_reader_goes_to_by_itself(cx: &mut TestAppContext) {
        let root = notes("title-reader");
        let (workspace, cx) = window(&root, cx);
        // As "save as" and a link do: the workspace is not asked.
        cx.update(|window, cx| {
            let reader = workspace.read(cx).reader.clone();
            let plan = root.join("docs/plan.md");
            reader.update(cx, |reader, cx| {
                reader.open(plan, Jump::Top, Opening::Inside, window, cx)
            });
        });
        cx.run_until_parked();
        assert_eq!(cx.window_title().unwrap(), "plan.md — Rature");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_draft_names_the_window_as_the_page_names_it(cx: &mut TestAppContext) {
        let root = notes("title-draft");
        let (workspace, cx) = window(&root, cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.new_note(window, cx));
        });
        cx.run_until_parked();
        let draft = shown(&workspace, cx).expect("the draft");
        // "Untitled", or the next number free: without its `.md`.
        let name = crate::drafts::title(&draft);
        assert!(name.starts_with("Untitled"), "{name}");
        assert_eq!(cx.window_title(), Some(format!("{name} — Rature")));
        assert_eq!(title_of(None, &workspace, cx), "Rature");
        let _ = std::fs::remove_file(draft);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_window_follows_a_file_renamed_in_the_tree(cx: &mut TestAppContext) {
        let root = notes("title-rename");
        let (workspace, cx) = window(&root, cx);
        let rename = |from: &str, name: &str, cx: &mut VisualTestContext| {
            let event = TreeEvent::Rename {
                from: root.join(from),
                name: name.into(),
            };
            cx.update(|_, cx| {
                let tree = workspace.read(cx).tree.clone().unwrap();
                tree.update(cx, |_, cx| cx.emit(event));
            });
            cx.run_until_parked();
            cx.window_title().unwrap()
        };
        assert_eq!(rename("README.md", "about.md", cx), "about.md — Rature");
        assert!(root.join("about.md").is_file());
        // Another file renamed: not the one shown.
        assert_eq!(rename("docs/plan.md", "aims.md", cx), "about.md — Rature");
        assert!(root.join("docs/aims.md").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_comments_of_a_note_follow_it_renamed_in_the_tree(cx: &mut TestAppContext) {
        use crate::comments::{Author, Origin, Store};
        use crate::passage::Reading;
        let root = notes("comments-rename");
        let (workspace, cx) = window(&root, cx);
        let rename = |from: &str, name: &str, cx: &mut VisualTestContext| {
            let event = TreeEvent::Rename {
                from: root.join(from),
                name: name.into(),
            };
            cx.update(|_, cx| {
                let tree = workspace.read(cx).tree.clone().unwrap();
                tree.update(cx, |_, cx| cx.emit(event));
            });
            cx.run_until_parked();
            // They follow on the thread that writes the state.
            state::flush();
        };
        let store = Store::open();
        let by = Author {
            name: "Ada".into(),
            picture: None,
            origin: Origin::Window,
        };
        // "Text", in what `notes` writes.
        let passage = Reading::of("# Title\n\nText.\n").passage(9..13).unwrap();
        let plan = root.join("docs/plan.md");
        let made = store.comment(&plan, passage, by, "Which one?", false);
        let thread = made.unwrap().thread;
        rename("docs/plan.md", "aims.md", cx);
        assert!(!store.has(&plan));
        let aims = store.read(&root.join("docs/aims.md")).unwrap();
        assert_eq!(aims.threads[0].id, thread);
        rename("docs", "papers", cx);
        let aims = root.join("papers/aims.md");
        let kept = store.read(&aims).unwrap();
        assert_eq!(kept.threads[0].id, thread);
        assert_eq!(kept.threads[0].passage.words, "Text");
        assert!(!kept.is_without_note());
        store.delete(&aims, &thread).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The names of the nodes of `role` the window tells, from the top.
    fn named(role: Role, cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|window, cx| {
            window.render_frame(cx);
            let nodes = window.find_all_by_role(role);
            let name = |node: &ElementSnapshot| node.label().unwrap_or_default().to_string();
            nodes.iter().map(name).collect()
        })
    }

    #[gpui_kit::test]
    fn the_page_is_a_document_of_the_blocks_it_shows(cx: &mut TestAppContext) {
        let root = notes("told-page");
        let plan = root.join("docs/plan.md");
        let text = "# Plan\n\nSee [the tasks](tasks.md) and [gone](gone.md).\n\n\
                    - one, [too](tasks.md)\n  - inside\n- two\n\n> Said.\n\n\
                    ```rust\nlet a;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n\
                    ![A box](box.svg)\n";
        std::fs::write(&plan, text).unwrap();
        let (_workspace, cx) = window(&plan, cx);
        for (role, names) in [
            (Role::Document, vec!["plan.md"]),
            (Role::Heading, vec!["Plan"]),
            (Role::Paragraph, vec!["See the tasks and gone."]),
            (Role::Link, vec!["the tasks", "gone", "too"]),
            (Role::ListItem, vec!["one, too", "inside", "two"]),
            (Role::List, vec!["", ""]),
            (Role::Blockquote, vec!["Said."]),
            (Role::Code, vec!["let a;"]),
            (Role::Table, vec![""]),
            (Role::Row, vec!["", ""]),
            (Role::ColumnHeader, vec!["a", "b"]),
            (Role::Cell, vec!["1", "2"]),
            (Role::Image, vec!["A box"]),
        ] {
            assert_eq!(named(role, cx), names, "{role:?}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_section_opens_and_folds_by_a_click_and_by_keys(cx: &mut TestAppContext) {
        let root = notes("section");
        let plan = root.join("docs/plan.md");
        let text = "# Plan\n\n<details>\n<summary>Original notes</summary>\n\n\
                    ![A box](box.svg)\n\n## Part\n\n</details>\n\nEnd.\n";
        std::fs::write(&plan, text).unwrap();
        let (workspace, cx) = window(&plan, cx);
        let reader = workspace.read_with(cx, |workspace, _| workspace.reader.clone());
        // Whether the section is said unfolded, once what it holds was checked to follow.
        let unfolded = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            assert_eq!(named(Role::Details, cx), ["Original notes"]);
            let images = named(Role::Image, cx);
            let open = cx.update(|window, _| {
                let sections = window.find_all_by_role(Role::Details);
                sections[0].expanded().expect("said folded or not")
            });
            assert_eq!(images.len(), usize::from(open), "its image");
            open
        };
        assert!(!unfolded(cx), "folded at first");

        let summary = ElementId::NamedInteger("summary".into(), 0);
        cx.update(|window, cx| window.click(summary.clone(), cx));
        assert!(unfolded(cx), "by a click");
        assert!(named(Role::MultilineTextInput, cx).is_empty(), "not edited");
        cx.update(|window, cx| window.click(summary, cx));
        assert!(!unfolded(cx), "by another");

        cx.update(|window, cx| {
            let focus = reader.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        });
        for (keys, open) in [
            ("z a", true),
            ("z a", false),
            ("z shift-r", true),
            ("z shift-m", false),
        ] {
            cx.simulate_keystrokes(keys);
            assert_eq!(unfolded(cx), open, "{keys}");
        }

        // Gone to, a heading inside it shows.
        cx.update(|window, cx| {
            reader.update(cx, |reader, cx| {
                reader.jump(Jump::Anchor("part".into()), window, cx)
            });
        });
        assert!(unfolded(cx), "by a link to what it holds");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_link_asked_for_is_followed_even_from_a_block_being_edited(cx: &mut TestAppContext) {
        let root = notes("told-link");
        let plan = root.join("docs/plan.md");
        let (workspace, cx) = window(&plan, cx);
        let reader = workspace.read_with(cx, |workspace, _| workspace.reader.clone());
        let ask = |link: &str, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                reader.update(cx, |reader, cx| reader.asked(link, window, cx));
            });
            cx.run_until_parked();
        };
        // One that leads nowhere is said, and the page stays.
        // By the name in its link, not by its full path; a folder too.
        std::fs::create_dir(root.join("docs/beds")).unwrap();
        for (link, said) in [
            ("gone.md", "gone.md is not there"),
            ("../far/gone.md", "../far/gone.md is not there"),
            ("beds", "beds is a folder"),
        ] {
            ask(link, cx);
            let told = workspace.read_with(cx, |workspace, cx| workspace.told(cx));
            assert!(told.iter().any(|told| told == said), "{told:?}");
            assert_eq!(shown(&workspace, cx), Some(plan.clone()));
        }

        cx.update(|window, cx| {
            reader.update(cx, |reader, cx| {
                reader.edit_block(0, Caret::End, window, cx)
            });
        });
        cx.run_until_parked();
        assert_eq!(named(Role::MultilineTextInput, cx), ["Text being edited"]);
        assert!(named(Role::Heading, cx).is_empty(), "told as its source");
        cx.update(|window, _| {
            assert_eq!(window.find("live-block").value(), Some("# Title"));
        });

        ask("tasks.md", cx);
        assert_eq!(shown(&workspace, cx), Some(root.join("docs/tasks.md")));
        assert_eq!(named(Role::Document, cx), ["tasks.md"]);
        assert!(named(Role::MultilineTextInput, cx).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn an_image_not_drawn_is_labelled_by_its_address_alone_without_a_text(cx: &mut TestAppContext) {
        let root = notes("image-label");
        let plan = root.join("docs/plan.md");
        std::fs::create_dir_all(root.join("docs/art/beds.png")).unwrap();
        let text = "![](art/shelf.png)\n\n![A shelf](art/shelf.png)\n\n![](art/beds.png)\n\n\
                    Beside ![](art/pot.png) it.\n\n![](https://example.com/sky.png)\n";
        std::fs::write(&plan, text).unwrap();
        let (_workspace, cx) = window(&plan, cx);
        draw(cx);
        for label in [
            "image-label art/shelf.png",
            "image-label [A shelf] art/shelf.png",
            "image-label art/beds.png",
            "image-label art/pot.png",
            "image-label https://example.com/sky.png",
        ] {
            assert!(cx.debug_bounds(label).is_some(), "{label}");
        }
        assert!(cx.debug_bounds("image-label [] art/shelf.png").is_none());
        // Told by the same rule.
        let told = [
            "art/shelf.png",
            "A shelf",
            "art/beds.png",
            "art/pot.png",
            "https://example.com/sky.png",
        ];
        assert_eq!(named(Role::Image, cx), told);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_long_note_tells_only_what_is_near_the_screen(cx: &mut TestAppContext) {
        let root = notes("told-long");
        let plan = root.join("docs/plan.md");
        std::fs::write(&plan, "Text.\n\n".repeat(3_000)).unwrap();
        let tasks = root.join("docs/tasks.md");
        std::fs::write(&tasks, "- task\n".repeat(NODES + 100)).unwrap();
        let (workspace, cx) = window(&plan, cx);
        let told = named(Role::Paragraph, cx).len();
        assert!((1..300).contains(&told), "{told}");
        // One block longer than the screen is built whole: what is told of it is bounded.
        title_of(Some(tasks), &workspace, cx);
        assert_eq!(named(Role::ListItem, cx).len(), NODES);
        assert_eq!(named(Role::List, cx).len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A group holding a text, a file that is not there and an address; a text in the middle of
    /// everything; and one far off, which the first leads to.
    const TOLD: &str = r##"{"nodes":[
        {"id":"g","type":"group","label":"Season","x":-40,"y":-40,"width":500,"height":520},
        {"id":"a","type":"text","text":"# Plan\n\nSow in **May**.","x":0,"y":0,"width":200,"height":100},
        {"id":"f","type":"file","file":"gone.md","x":0,"y":150,"width":200,"height":50},
        {"id":"l","type":"link","url":"https://example.org","x":0,"y":400,"width":200,"height":50},
        {"id":"m","type":"text","text":"Middle","x":2480,"y":230,"width":200,"height":100},
        {"id":"b","type":"text","text":"Water","x":5000,"y":500,"width":200,"height":100}
    ],"edges":[
        {"id":"ab","fromNode":"a","toNode":"b","label":"then"}
    ]}"##;

    #[gpui_kit::test]
    fn a_card_opened_whose_file_is_not_there_is_said_as_the_canvas_writes_it(
        cx: &mut TestAppContext,
    ) {
        let root = notes("card-gone");
        let path = root.join("docs/plan.canvas");
        let text = r##"{"nodes":[{"id":"f","type":"file","file":"../far/gone.md","subpath":"#Beds","x":0,"y":0,"width":200,"height":100}],"edges":[]}"##;
        std::fs::write(&path, text).unwrap();
        let (workspace, cx) = window(&path, cx);
        draw(cx);
        let card = at(&workspace, (100., 50.), cx);
        cx.simulate_click(card, Modifiers::secondary_key());
        draw(cx);
        let told = workspace.read_with(cx, |workspace, cx| workspace.told(cx));
        assert_eq!(told, ["../far/gone.md is not there"]);
        assert_eq!(shown(&workspace, cx), Some(path));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The texts of the cards the window tells, from the top.
    fn texts(cx: &mut VisualTestContext) -> Vec<Option<String>> {
        cx.update(|window, cx| {
            window.render_frame(cx);
            let cards = window.find_all_by_role(Role::Article);
            let text = |card: &ElementSnapshot| card.value().map(str::to_string);
            cards.iter().map(text).collect()
        })
    }

    #[gpui_kit::test]
    fn a_board_tells_the_cards_in_sight_whatever_the_zoom(cx: &mut TestAppContext) {
        let root = notes("told-board");
        let path = root.join("docs/plan.canvas");
        std::fs::write(&path, TOLD).unwrap();
        let (workspace, cx) = window(&path, cx);
        let board = workspace.read_with(cx, |workspace, cx| workspace.reader.read(cx).board());
        let board = board.expect("the board");
        let zoom = |factor: f32, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                board.update(cx, |board, cx| board.zoom_key(Some(factor), window, cx));
            });
            cx.run_until_parked();
            board.read_with(cx, |board, _| board.camera().unwrap().zoom)
        };
        // Everything framed, then from as far as the board goes, where no text is drawn.
        for factor in [1., 0.01] {
            let at = zoom(factor, cx);
            assert!(at < 0.5, "{at}");
            for (role, names) in [
                (Role::Canvas, vec!["plan.canvas"]),
                (Role::Group, vec!["Season"]),
                (Role::Label, vec!["Plan, leads to, Water"]),
                (Role::Document, vec![]),
                (
                    Role::Article,
                    vec!["Plan", "gone.md", "Middle", "https://example.org", "Water"],
                ),
            ] {
                assert_eq!(named(role, cx), names, "{role:?} at {at}");
            }
            let said = |text: &str| Some(text.to_string());
            assert_eq!(
                texts(cx),
                [
                    said("# Plan\n\nSow in **May**."),
                    None,
                    said("Middle"),
                    None,
                    said("Water")
                ]
            );
        }
        // Close up, only what is in sight.
        assert_eq!(zoom(1_000., cx), MAX_ZOOM);
        assert_eq!(named(Role::Article, cx), ["Middle"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_canvas_embedded_in_a_note_tells_its_cards_too(cx: &mut TestAppContext) {
        let root = notes("told-embedded");
        std::fs::write(root.join("docs/plan.canvas"), TOLD).unwrap();
        let note = root.join("docs/plan.md");
        std::fs::write(&note, "![[plan.canvas]]\n").unwrap();
        let (_workspace, cx) = window(&note, cx);
        for (role, names) in [
            (Role::Document, vec!["plan.md"]),
            (Role::Canvas, vec!["plan.canvas"]),
            (Role::Group, vec!["Season"]),
            (Role::Label, vec!["Plan, leads to, Water"]),
            (
                Role::Article,
                vec!["Plan", "gone.md", "Middle", "https://example.org", "Water"],
            ),
        ] {
            assert_eq!(named(role, cx), names, "{role:?}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_card_asked_for_is_selected_alone_and_the_keys_go_to_it(cx: &mut TestAppContext) {
        let root = notes("told-select");
        let path = root.join("docs/plan.canvas");
        std::fs::write(&path, TOLD).unwrap();
        let (workspace, cx) = window(&path, cx);
        let reader = workspace.read_with(cx, |workspace, _| workspace.reader.clone());
        let board = reader.read_with(cx, |reader, _| reader.board()).unwrap();
        // What the `Click` action calls, and the cards selected then.
        let select = |id: &str, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                board.update(cx, |board, cx| board.select(id, window, cx));
            });
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.render_frame(cx);
                let mut cards = window.find_all_by_role(Role::Article);
                cards.extend(window.find_all_by_role(Role::Group));
                cards.retain(|card| card.selected() == Some(true));
                let name = |card: &ElementSnapshot| card.label().unwrap_or_default().to_string();
                cards.iter().map(name).collect::<Vec<_>>()
            })
        };
        assert_eq!(select("a", cx), ["Plan"]);
        assert_eq!(select("g", cx), ["Season"], "a group too");
        assert_eq!(select("b", cx), ["Water"]);
        assert_eq!(select("gone", cx), ["Water"], "no such card");

        // Enter types in the card selected; asked for again, it is typed on.
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(named(Role::MultilineTextInput, cx), ["Text being edited"]);
        assert_eq!(select("b", cx), ["Water"]);
        assert_eq!(named(Role::MultilineTextInput, cx), ["Text being edited"]);
        // Another asked for: the typing ends, and the page has the keys.
        assert_eq!(select("a", cx), ["Plan"]);
        assert!(named(Role::MultilineTextInput, cx).is_empty());
        cx.update(|window, cx| {
            assert!(reader.read(cx).focus_handle().is_focused(window));
        });
        // With the pen, nothing is selected: it is left.
        board.update(cx, |board, cx| board.toggle_pen(cx));
        assert_eq!(select("b", cx), ["Water"]);
        assert!(!board.read_with(cx, |board, _| board.tool_on()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_crowded_board_tells_a_bounded_number_of_cards(cx: &mut TestAppContext) {
        let root = notes("told-crowd");
        let path = root.join("docs/plan.canvas");
        let card = r#"{"type":"text","text":"x","x":0,"y":0,"width":200,"height":100}"#;
        let cards = vec![card; NODES + 100].join(",");
        let text = format!(r#"{{"nodes":[{cards}],"edges":[]}}"#);
        std::fs::write(&path, text).unwrap();
        let (_workspace, cx) = window(&path, cx);
        assert_eq!(named(Role::Article, cx).len(), NODES);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn enter_opens_the_file_found_as_a_click_in_the_tree_does(cx: &mut TestAppContext) {
        let root = notes("find-enter");
        let (workspace, cx) = window(&root, cx);
        assert_eq!(shown(&workspace, cx), Some(root.join("README.md")));

        cx.simulate_keystrokes("ctrl-k");
        let (rows, selected) = finder(&workspace, cx).expect("the finder");
        assert_eq!(rows, ["README.md", "docs/plan.md", "docs/tasks.md"]);
        assert_eq!(selected, 0);
        // Down and up, then a few letters.
        cx.simulate_keystrokes("down down up");
        assert_eq!(finder(&workspace, cx).unwrap().1, 1);
        cx.simulate_keystrokes("d o space t a s");
        assert_eq!(finder(&workspace, cx).unwrap().0, ["docs/tasks.md"]);
        cx.simulate_keystrokes("enter");

        assert!(finder(&workspace, cx).is_none(), "closed");
        assert_eq!(shown(&workspace, cx), Some(root.join("docs/tasks.md")));
        cx.update(|window, cx| {
            let workspace = workspace.read(cx);
            assert!(workspace.reader.read(cx).focus_handle().is_focused(window));
            assert!(workspace.tree.is_some(), "the folder stays");
            // Gone to inside the folder: not among those opened at the top.
            assert_eq!(cx.global::<State>().recent, std::slice::from_ref(&root));
        });
        // Read last, it comes first.
        cx.simulate_keystrokes("ctrl-k");
        let (rows, _) = finder(&workspace, cx).unwrap();
        assert_eq!(rows, ["docs/tasks.md", "README.md", "docs/plan.md"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_finder_says_its_field_its_rows_and_the_one_selected(cx: &mut TestAppContext) {
        let root = notes("find-roles");
        let (_workspace, cx) = window(&root, cx);
        let rows = |cx: &mut VisualTestContext| {
            cx.update(|window, _| {
                let rows = window.find_all_by_role(Role::ListBoxOption);
                let said = |row: &ElementSnapshot| {
                    let mark = if row.selected() == Some(true) {
                        ">"
                    } else {
                        ""
                    };
                    format!("{mark}{}", row.label().unwrap())
                };
                rows.iter().map(said).collect::<Vec<_>>()
            })
        };
        cx.simulate_keystrokes("ctrl-k");
        assert_eq!(rows(cx), [">README.md", "plan.md", "tasks.md"]);
        cx.simulate_keystrokes("down");
        assert_eq!(rows(cx), ["README.md", ">plan.md", "tasks.md"]);
        cx.simulate_keystrokes("t a s");
        cx.update(|window, _| {
            let field = window.find("picker-input");
            assert_eq!(field.role(), Some(Role::TextInput));
            assert_eq!(field.label(), Some("Find a file"));
            assert_eq!(field.value(), Some("tas"));
        });
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_search_and_the_name_typed_in_the_tree_are_text_fields(cx: &mut TestAppContext) {
        let root = notes("field-roles");
        let (_workspace, cx) = window(&root, cx);
        cx.simulate_keystrokes("ctrl-l");
        cx.simulate_keystrokes("ctrl-f");
        cx.simulate_keystrokes("t e x t");
        cx.update(|window, _| {
            let field = window.find("search-field");
            assert_eq!(field.role(), Some(Role::TextInput));
            assert_eq!(field.label(), Some("Search this file"));
            assert_eq!(field.value(), Some("text"));
        });
        cx.simulate_keystrokes("escape");
        cx.simulate_keystrokes("ctrl-h");
        cx.simulate_keystrokes("down f2");
        cx.update(|window, _| {
            let field = window.find("tree-name");
            assert_eq!(field.role(), Some(Role::TextInput));
            assert_eq!(field.label(), Some("New name"));
            assert!([Some("docs"), Some("README.md")].contains(&field.value()));
        });
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn enter_typed_before_the_rows_follow_opens_what_is_typed(cx: &mut TestAppContext) {
        let root = notes("find-fast");
        let (workspace, cx) = window(&root, cx);
        cx.simulate_keystrokes("ctrl-k");
        cx.update(|window, cx| {
            for key in ["t", "a", "s", "enter"] {
                window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
            }
        });
        cx.run_until_parked();
        assert_eq!(shown(&workspace, cx), Some(root.join("docs/tasks.md")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn escape_closes_the_finder_and_gives_the_keys_back(cx: &mut TestAppContext) {
        let root = notes("find-escape");
        let (workspace, cx) = window(&root, cx);
        for (focus, in_tree) in [("ctrl-l", false), ("ctrl-h", true)] {
            cx.simulate_keystrokes(focus);
            let holds = |cx: &mut VisualTestContext| {
                cx.update(|window, cx| {
                    let workspace = workspace.read(cx);
                    let tree = workspace.tree.as_ref().unwrap().read(cx).focus_handle();
                    let page = workspace.reader.read(cx).focus_handle();
                    (page.is_focused(window), tree.is_focused(window))
                })
            };
            assert_eq!(holds(cx), (!in_tree, in_tree));
            cx.simulate_keystrokes("ctrl-k");
            assert!(finder(&workspace, cx).is_some());
            assert_eq!(holds(cx), (false, false), "the field has them");
            cx.simulate_keystrokes("escape");
            assert!(finder(&workspace, cx).is_none(), "closed");
            assert_eq!(holds(cx), (!in_tree, in_tree), "given back");
        }
        assert_eq!(shown(&workspace, cx), Some(root.join("README.md")));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The same window, active: GPUI tells no focus lost in one that is not.
    fn active_window<'a>(
        path: &Path,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let (workspace, cx) = window(path, cx);
        // Wide enough for every button of the tree's header, however long the folder's name.
        set_tree(400., Side::Left, cx);
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert!(cx.update(|window, _| window.is_window_active()));
        (workspace, cx)
    }

    /// What holds the keys.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Holder {
        Page,
        Tree,
        Other,
    }

    fn holder(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Holder {
        cx.update(|window, cx| {
            let workspace = workspace.read(cx);
            let tree = workspace.tree.as_ref().unwrap().read(cx).focus_handle();
            if workspace.reader.read(cx).focus_handle().is_focused(window) {
                Holder::Page
            } else if tree.is_focused(window) {
                Holder::Tree
            } else {
                Holder::Other
            }
        })
    }

    /// Whether a menu of the tree is open.
    fn menu_open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
        workspace.read_with(cx, |workspace, cx| {
            workspace.tree.as_ref().unwrap().read(cx).menu_open(cx)
        })
    }

    fn tree_shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
        workspace.read_with(cx, |workspace, _| workspace.tree_shown)
    }

    /// A press and its release at `at`, a frame drawn before and after.
    fn press_at(at: Point<Pixels>, button: MouseButton, cx: &mut VisualTestContext) {
        let none = Modifiers::default();
        cx.update(|window, cx| window.render_frame(cx));
        cx.simulate_mouse_move(at, None, none);
        cx.simulate_mouse_down(at, button, none);
        cx.simulate_mouse_up(at, button, none);
        cx.update(|window, cx| window.render_frame(cx));
    }

    fn click(id: &'static str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.click(id, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
    }

    /// The README's row in the tree, under the header and `docs`.
    fn row() -> Point<Pixels> {
        point(px(80.), px(94.))
    }

    /// In the page, out of every menu.
    fn outside() -> Point<Pixels> {
        point(px(700.), px(500.))
    }

    /// The ways to open a menu of the tree.
    #[derive(Clone, Copy, Debug)]
    enum Opened {
        Add,
        Actions,
        /// The folder's name in the header, by either button.
        Name(MouseButton),
        /// A right click on a row, and under the rows.
        Row,
        Under,
    }

    const OPENED: [Opened; 6] = [
        Opened::Add,
        Opened::Actions,
        Opened::Name(MouseButton::Left),
        Opened::Name(MouseButton::Right),
        Opened::Row,
        Opened::Under,
    ];

    fn open_menu(opened: Opened, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        match opened {
            Opened::Add => click("tree-add", cx),
            Opened::Actions => click("tree-folder-actions", cx),
            Opened::Name(button) => press_at(point(px(24.), px(22.)), button, cx),
            Opened::Row => press_at(row(), MouseButton::Right, cx),
            Opened::Under => press_at(point(px(80.), px(400.)), MouseButton::Right, cx),
        }
        assert!(menu_open(workspace, cx), "{opened:?} opens");
    }

    #[gpui_kit::test]
    fn escape_closes_a_menu_of_the_tree_and_gives_the_keys_back(cx: &mut TestAppContext) {
        let root = notes("menu-escape");
        let (workspace, cx) = active_window(&root, cx);
        for opened in OPENED {
            for (focus, held) in [("ctrl-l", Holder::Page), ("ctrl-h", Holder::Tree)] {
                cx.simulate_keystrokes(focus);
                assert_eq!(holder(&workspace, cx), held);
                open_menu(opened, &workspace, cx);
                cx.simulate_keystrokes("escape");
                assert!(!menu_open(&workspace, cx), "{opened:?} closed");
                assert_eq!(holder(&workspace, cx), held, "{opened:?}: given back");
                // The key typed right after is heard; again, the tree is back.
                cx.simulate_keystrokes("t");
                assert!(!tree_shown(&workspace, cx), "{opened:?}, {held:?}: t");
                cx.simulate_keystrokes("t");
                assert!(tree_shown(&workspace, cx));
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_click_outside_a_menu_of_the_tree_gives_the_keys_back(cx: &mut TestAppContext) {
        let root = notes("menu-outside");
        let (workspace, cx) = active_window(&root, cx);
        for opened in OPENED {
            for (focus, held) in [("ctrl-l", Holder::Page), ("ctrl-h", Holder::Tree)] {
                cx.simulate_keystrokes(focus);
                open_menu(opened, &workspace, cx);
                press_at(outside(), MouseButton::Left, cx);
                assert!(!menu_open(&workspace, cx), "{opened:?} closed");
                assert_eq!(holder(&workspace, cx), held, "{opened:?}: given back");
                cx.simulate_keystrokes("t t");
                assert!(tree_shown(&workspace, cx));
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn an_entry_that_takes_the_keys_nowhere_gives_them_back(cx: &mut TestAppContext) {
        let root = notes("menu-entry");
        let (workspace, cx) = active_window(&root, cx);
        for (focus, held) in [("ctrl-l", Holder::Page), ("ctrl-h", Holder::Tree)] {
            cx.simulate_keystrokes(focus);
            open_menu(Opened::Actions, &workspace, cx);
            click("copy-path-label", cx);
            assert!(!menu_open(&workspace, cx));
            assert_eq!(holder(&workspace, cx), held);
            cx.simulate_keystrokes("t");
            assert!(!tree_shown(&workspace, cx));
            cx.simulate_keystrokes("t");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn an_entry_that_asks_for_a_name_leaves_the_keys_to_its_field(cx: &mut TestAppContext) {
        let root = notes("menu-name");
        let (workspace, cx) = active_window(&root, cx);
        for (opened, entry) in [
            (Opened::Add, "new-note-label"),
            (Opened::Under, "new-note-label"),
            (Opened::Row, "rename-label"),
        ] {
            cx.simulate_keystrokes("ctrl-l");
            open_menu(opened, &workspace, cx);
            click(entry, cx);
            assert!(!menu_open(&workspace, cx));
            // `t` is a letter of the name.
            assert_eq!(holder(&workspace, cx), Holder::Other, "{opened:?}");
            cx.simulate_keystrokes("t");
            assert!(tree_shown(&workspace, cx));
            cx.simulate_keystrokes("escape");
            assert_eq!(holder(&workspace, cx), Holder::Tree, "{opened:?}");
            cx.simulate_keystrokes("t");
            assert!(!tree_shown(&workspace, cx));
            cx.simulate_keystrokes("t");
        }
        assert!(root.join("README.md").is_file(), "nothing renamed");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_menu_of_the_tree_opened_over_a_block_being_edited_has_the_keys(cx: &mut TestAppContext) {
        let root = notes("menu-editing");
        let (workspace, cx) = active_window(&root, cx);
        for opened in OPENED {
            cx.simulate_keystrokes("ctrl-l");
            cx.simulate_keystrokes("i");
            assert_eq!(holder(&workspace, cx), Holder::Other, "the block has them");
            open_menu(opened, &workspace, cx);
            cx.simulate_keystrokes("escape");
            assert!(!menu_open(&workspace, cx), "{opened:?} heard Escape");
            // The note is still edited: the block has them back, until Escape again.
            assert_eq!(holder(&workspace, cx), Holder::Other, "{opened:?}");
            cx.simulate_keystrokes("escape");
            assert_eq!(holder(&workspace, cx), Holder::Page, "{opened:?}");
        }
        let text = std::fs::read_to_string(root.join("README.md")).unwrap();
        assert_eq!(text, "# Title\n\nText.\n", "nothing typed in the note");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_press_let_go_off_a_menus_button_leaves_the_keys(cx: &mut TestAppContext) {
        let root = notes("menu-press");
        let (workspace, cx) = active_window(&root, cx);
        for id in ["tree-add", "tree-folder-actions"] {
            cx.simulate_keystrokes("ctrl-l");
            let button = cx.update(|window, cx| {
                window.render_frame(cx);
                window.find(id).bounds().center()
            });
            let none = Modifiers::default();
            cx.simulate_mouse_move(button, None, none);
            cx.simulate_mouse_down(button, MouseButton::Left, none);
            cx.simulate_mouse_up(outside(), MouseButton::Left, none);
            assert!(!menu_open(&workspace, cx));
            assert_eq!(holder(&workspace, cx), Holder::Page, "{id}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_shortcut_closes_the_menu_of_the_tree_it_leaves(cx: &mut TestAppContext) {
        let root = notes("menu-shortcut");
        let (workspace, cx) = active_window(&root, cx);
        for opened in OPENED {
            // The finder, closed, gives back what the menu held them for.
            cx.simulate_keystrokes("ctrl-l");
            open_menu(opened, &workspace, cx);
            cx.simulate_keystrokes("ctrl-k");
            assert!(finder(&workspace, cx).is_some());
            assert!(!menu_open(&workspace, cx), "{opened:?}");
            cx.simulate_keystrokes("escape");
            assert_eq!(holder(&workspace, cx), Holder::Page, "{opened:?}");
            // Taken to the page, they stay there.
            cx.simulate_keystrokes("ctrl-h");
            open_menu(opened, &workspace, cx);
            cx.simulate_keystrokes("ctrl-l");
            assert!(!menu_open(&workspace, cx), "{opened:?}");
            assert_eq!(holder(&workspace, cx), Holder::Page, "{opened:?}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_open_menu_in_the_trees_header_gives_the_keys_back(cx: &mut TestAppContext) {
        let root = notes("menu-open");
        let (workspace, cx) = active_window(&root, cx);
        for (focus, held) in [("ctrl-l", Holder::Page), ("ctrl-h", Holder::Tree)] {
            for escape in [true, false] {
                cx.simulate_keystrokes(focus);
                // The button has no name to be found by: it is just before the settings'.
                let settings = cx.update(|window, cx| {
                    window.render_frame(cx);
                    window.find("tree-settings").bounds()
                });
                let button = point(settings.left() - px(24.), settings.center().y);
                press_at(button, MouseButton::Left, cx);
                assert_eq!(holder(&workspace, cx), Holder::Other, "the menu has them");
                if escape {
                    cx.simulate_keystrokes("escape");
                } else {
                    press_at(outside(), MouseButton::Left, cx);
                }
                assert_eq!(holder(&workspace, cx), held);
                cx.simulate_keystrokes("t");
                assert!(!tree_shown(&workspace, cx));
                cx.simulate_keystrokes("t");
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Opens `path` as the command line does.
    fn go(path: &Path, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open(Some(path.to_path_buf()), window, cx)
            });
        });
        draw(cx);
    }

    /// The "Open" menu opened by its button, the files and folders it lists once read, and the
    /// menu closed.
    fn recent_listed(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<PathBuf> {
        draw(cx);
        // An icon alone when the folder's name leaves no room for its label.
        let button = cx.update(|window, _| {
            let labelled = window.try_find("open-menu-tip");
            let button = labelled.unwrap_or_else(|| window.find("open-menu-button"));
            button.bounds().center()
        });
        press_at(button, MouseButton::Left, cx);
        draw(cx);
        let menu = workspace.read_with(cx, |workspace, _| workspace.open_menu.clone());
        cx.update(|window, _| assert!(window.try_find("open-menu-menu").is_some()));
        let recent = menu.read_with(cx, |menu, _| menu.recent());
        cx.update(|window, cx| menu.update(cx, |menu, cx| menu.close(window, cx)));
        draw(cx);
        recent
    }

    #[gpui_kit::test]
    fn the_open_menu_leaves_out_the_file_and_the_folder_shown(cx: &mut TestAppContext) {
        let root = notes("menu-recent");
        let (readme, docs) = (root.join("README.md"), root.join("docs"));
        // A file opened alone.
        let (workspace, cx) = active_window(&readme, cx);
        assert_eq!(recent_listed(&workspace, cx), Vec::<PathBuf>::new());
        // A folder with no page to show first, its tree shown, then hidden.
        go(&docs, &workspace, cx);
        assert_eq!(shown(&workspace, cx), None);
        let only = std::slice::from_ref(&readme);
        assert_eq!(recent_listed(&workspace, cx), only);
        cx.simulate_keystrokes("t");
        assert!(!tree_shown(&workspace, cx));
        assert_eq!(recent_listed(&workspace, cx), only);
        // A folder that opens on its README: both are shown.
        go(&root, &workspace, cx);
        assert_eq!(shown(&workspace, cx), Some(readme.clone()));
        let only = std::slice::from_ref(&docs);
        assert_eq!(recent_listed(&workspace, cx), only);
        // The folder left for a file from elsewhere: it is listed again.
        go(&docs, &workspace, cx);
        go(&readme, &workspace, cx);
        assert_eq!(recent_listed(&workspace, cx), [docs, root.clone()]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_settings_opened_from_the_trees_header_give_the_keys_to_the_page(
        cx: &mut TestAppContext,
    ) {
        let root = notes("menu-settings");
        let (workspace, cx) = active_window(&root, cx);
        for focus in ["ctrl-l", "ctrl-h"] {
            cx.simulate_keystrokes(focus);
            click("tree-settings", cx);
            assert!(workspace.read_with(cx, |workspace, _| workspace.settings().is_some()));
            cx.simulate_keystrokes("escape");
            assert!(workspace.read_with(cx, |workspace, _| workspace.settings().is_none()));
            assert_eq!(holder(&workspace, cx), Holder::Page);
            cx.simulate_keystrokes("t");
            assert!(!tree_shown(&workspace, cx));
            cx.simulate_keystrokes("t");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_line_break_typed_in_a_note_is_kept_once_left_and_formatted(cx: &mut TestAppContext) {
        let root = notes("line-break");
        let (note, blank) = (root.join("README.md"), root.join("docs/plan.md"));
        std::fs::write(&note, "One\n").unwrap();
        std::fs::write(&blank, "").unwrap();
        let (workspace, cx) = window(&root, cx);
        for (file, keys, written) in [
            (note, "ctrl-end enter t w o", "One\\\ntwo\n"),
            (blank, "o n e enter t w o", "one\\\ntwo\n"),
        ] {
            go(&file, &workspace, cx);
            cx.simulate_keystrokes("i");
            // The caret is placed once the block is laid out.
            draw(cx);
            cx.simulate_keystrokes(keys);
            cx.simulate_keystrokes("escape");
            draw(cx);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), written, "left");
            for time in ["once", "twice"] {
                cx.simulate_keystrokes("ctrl-s");
                draw(cx);
                let now = std::fs::read_to_string(&file).unwrap();
                assert_eq!(now, written, "formatted {time}");
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_finder_keeps_the_keys_when_opened_over_a_block_being_edited(cx: &mut TestAppContext) {
        let root = notes("find-editing");
        let (workspace, cx) = window(&root, cx);
        cx.simulate_keystrokes("i");
        cx.simulate_keystrokes("ctrl-k");
        cx.simulate_keystrokes("p l a n");
        assert_eq!(finder(&workspace, cx).unwrap().0, ["docs/plan.md"]);
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            let page = workspace.read(cx).reader.read(cx).focus_handle();
            assert!(page.is_focused(window), "the block left, the page has them");
        });
        let text = std::fs::read_to_string(root.join("README.md")).unwrap();
        assert_eq!(text, "# Title\n\nText.\n", "nothing typed in the note");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Two text cards, the first filled by its text, an edge between them.
    const BOARD: &str = r#"{"nodes":[
        {"id":"a","type":"text","text":"A\n\nA\n\nA","x":0,"y":0,"width":200,"height":100},
        {"id":"b","type":"text","text":"B","x":500,"y":0,"width":200,"height":100}
    ],"edges":[
        {"id":"ab","fromNode":"a","fromSide":"right","toNode":"b","toSide":"left"}
    ]}"#;

    /// The folder `root` of [`notes`] with a canvas and an image in it, its tree shown beside the
    /// canvas opened.
    fn canvas<'a>(
        root: &Path,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let picture = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"/>"#;
        std::fs::write(root.join("picture.svg"), picture).unwrap();
        std::fs::write(root.join("board.canvas"), BOARD).unwrap();
        let (workspace, cx) = window(root, cx);
        cx.update(|_, cx| {
            let tree = workspace.read(cx).tree.clone().unwrap();
            let open = TreeEvent::Open(root.join("board.canvas"));
            tree.update(cx, |_, cx| cx.emit(open));
        });
        draw(cx);
        assert_eq!(cards(&workspace, cx), ["a", "b"]);
        (workspace, cx)
    }

    /// What was asked is done, and drawn: a board is laid out in one frame, drawn in the next.
    fn draw(cx: &mut VisualTestContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.render_frame(cx);
            });
        }
        cx.run_until_parked();
    }

    fn board(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<CanvasView> {
        let board = workspace.read_with(cx, |workspace, cx| workspace.reader.read(cx).board());
        board.expect("a board")
    }

    /// The canvas's nodes, by id, as it is edited.
    fn cards(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
        board(workspace, cx).read_with(cx, |board, _| {
            let nodes = board.edited().nodes().iter();
            nodes.map(|node| node.id().unwrap().to_string()).collect()
        })
    }

    fn selected(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
        board(workspace, cx).read_with(cx, |board, _| board.selected().to_vec())
    }

    /// Where the canvas's point (`x`, `y`) is drawn, in the window.
    fn at(
        workspace: &Entity<Workspace>,
        (x, y): (f32, f32),
        cx: &mut VisualTestContext,
    ) -> Point<Pixels> {
        board(workspace, cx).read_with(cx, |board, _| board.in_window(x, y))
    }

    /// Whether the page has the keys, and whether the tree has them.
    fn holds(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (bool, bool) {
        cx.update(|window, cx| {
            let workspace = workspace.read(cx);
            let tree = workspace.tree.as_ref().unwrap().read(cx).focus_handle();
            let page = workspace.reader.read(cx).focus_handle();
            (page.is_focused(window), tree.is_focused(window))
        })
    }

    const PAGE: (bool, bool) = (true, false);
    const TREE: (bool, bool) = (false, true);

    /// Drags the row of `file` from the tree to the window's point `to`, and lets it go there.
    fn drag(
        workspace: &Entity<Workspace>,
        file: &Path,
        to: Point<Pixels>,
        cx: &mut VisualTestContext,
    ) {
        let row = workspace.read_with(cx, |workspace, cx| {
            let tree = workspace.tree.as_ref().unwrap().read(cx);
            tree.row_bounds(file).expect("its row")
        });
        let (from, still) = (row.center(), Modifiers::default());
        cx.simulate_mouse_down(from, MouseButton::Left, still);
        cx.simulate_mouse_move(from + point(px(20.), px(0.)), MouseButton::Left, still);
        assert_eq!(holds(workspace, cx), TREE, "the row was pressed");
        cx.simulate_mouse_move(to, MouseButton::Left, still);
        cx.simulate_mouse_up(to, MouseButton::Left, still);
        draw(cx);
    }

    /// No file is asked to be deleted, and the canvas is still there.
    fn nothing_asked(workspace: &Entity<Workspace>, root: &Path, cx: &mut VisualTestContext) {
        let asked = workspace.read_with(cx, |workspace, _| {
            workspace.deleting || workspace.delete_asked.is_some()
        });
        assert!(!asked, "a file asked to be deleted");
        assert!(root.join("board.canvas").is_file());
    }

    /// Whether the tree marks `file` as changed since it was last read.
    fn dotted(workspace: &Entity<Workspace>, file: &Path, cx: &mut VisualTestContext) -> bool {
        workspace.read_with(cx, |workspace, cx| {
            workspace.tree.as_ref().unwrap().read(cx).is_changed(file)
        })
    }

    #[gpui_kit::test]
    fn a_canvas_only_opened_has_no_dot_and_is_not_written(cx: &mut TestAppContext) {
        let root = notes("dot-opened");
        // `BOARD` is not laid out as Rature writes a canvas.
        let (workspace, cx) = canvas(&root, cx);
        let file = root.join("board.canvas");
        assert!(!dotted(&workspace, &file, cx), "opened");
        assert_eq!(holds(&workspace, cx), PAGE);
        cx.simulate_keystrokes("m");
        draw(cx);
        assert!(!dotted(&workspace, &file, cx), "marked read");
        cx.update(|_, cx| {
            let tree = workspace.read(cx).tree.clone().unwrap();
            let open = TreeEvent::Open(root.join("README.md"));
            tree.update(cx, |_, cx| cx.emit(open));
        });
        draw(cx);
        assert_eq!(shown(&workspace, cx), Some(root.join("README.md")));
        assert!(!dotted(&workspace, &file, cx), "left");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), BOARD);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn m_clears_the_dot_of_a_canvas_changed_while_it_was_closed(cx: &mut TestAppContext) {
        let root = notes("dot-closed");
        let (workspace, cx) = canvas(&root, cx);
        let file = root.join("board.canvas");
        // Change marks on: without them, what is shown is read at once.
        cx.update(|_, cx| {
            cx.set_global(Config {
                changes: true,
                ..Config::default()
            });
        });
        draw(cx);
        let open = |name: &str, cx: &mut VisualTestContext| {
            let open = TreeEvent::Open(root.join(name));
            cx.update(|_, cx| {
                let tree = workspace.read(cx).tree.clone().unwrap();
                tree.update(cx, |_, cx| cx.emit(open));
            });
            draw(cx);
        };
        open("README.md", cx);
        assert_eq!(shown(&workspace, cx), Some(root.join("README.md")));
        assert!(!dotted(&workspace, &file, cx), "closed");
        let edited = BOARD.replace(r#""text":"B""#, r#""text":"C""#);
        std::fs::write(&file, &edited).unwrap();
        cx.update(|_, cx| {
            let tree = workspace.read(cx).tree.clone().unwrap();
            tree.update(cx, |tree, cx| tree.told_of(&file, cx));
        });
        draw(cx);
        assert!(dotted(&workspace, &file, cx), "changed while closed");
        open("board.canvas", cx);
        assert_eq!(shown(&workspace, cx), Some(file.clone()));
        assert!(dotted(&workspace, &file, cx), "opened, not marked read");
        assert_eq!(holds(&workspace, cx), PAGE);
        cx.simulate_keystrokes("m");
        draw(cx);
        assert!(!dotted(&workspace, &file, cx), "marked read");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_canvas_with_a_card_changed_has_the_dot_until_it_is_marked_read(cx: &mut TestAppContext) {
        let root = notes("dot-changed");
        let (workspace, cx) = canvas(&root, cx);
        let file = root.join("board.canvas");
        // Change marks on: without them, what is shown is read at once.
        cx.update(|_, cx| {
            cx.set_global(Config {
                changes: true,
                ..Config::default()
            });
        });
        draw(cx);
        let edited = BOARD.replace(r#""text":"B""#, r#""text":"C""#);
        assert_ne!(edited, BOARD);
        std::fs::write(&file, &edited).unwrap();
        cx.update(|_, cx| {
            let reader = workspace.read(cx).reader.clone();
            let tree = workspace.read(cx).tree.clone().unwrap();
            reader.update(cx, |reader, cx| reader.reload(cx));
            tree.update(cx, |tree, cx| tree.recheck(file.clone(), cx));
        });
        draw(cx);
        assert!(dotted(&workspace, &file, cx), "a card changed");
        cx.simulate_keystrokes("m");
        draw(cx);
        assert!(!dotted(&workspace, &file, cx), "marked read");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_already_gone_asked_to_be_deleted_is_said_by_its_name(cx: &mut TestAppContext) {
        let root = notes("delete-gone");
        let plan = root.join("docs/plan.md");
        let (workspace, cx) = window(&root, cx);
        cx.update(|_, cx| {
            let tree = workspace.read(cx).tree.clone().unwrap();
            let open = TreeEvent::Open(plan.clone());
            tree.update(cx, |_, cx| cx.emit(open));
        });
        draw(cx);
        cx.simulate_keystrokes("ctrl-h");
        assert_eq!(holds(&workspace, cx), TREE);
        // By another program, the tree not told yet: its row is still the one selected.
        std::fs::remove_file(&plan).unwrap();
        cx.simulate_keystrokes("delete");
        let told = workspace.read_with(cx, |workspace, cx| workspace.told(cx));
        assert!(
            told.iter().any(|told| told == "plan.md is not there"),
            "{told:?}"
        );
        let folder = root.to_str().unwrap();
        assert!(!told.iter().any(|told| told.contains(folder)), "{told:?}");
        assert!(workspace.read_with(cx, |workspace, _| workspace.delete_asked.is_none()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_dropped_from_the_tree_leaves_the_keys_to_the_board(cx: &mut TestAppContext) {
        let root = notes("drop-tree");
        let (workspace, cx) = canvas(&root, cx);
        for file in ["README.md", "picture.svg"] {
            let to = at(&workspace, (300., 250.), cx);
            // Dropped, then undone.
            drag(&workspace, &root.join(file), to, cx);
            assert_eq!(holds(&workspace, cx), PAGE, "{file}");
            let all = cards(&workspace, cx);
            assert_eq!(all.len(), 3, "{file}");
            assert_eq!(selected(&workspace, cx), all[2..], "{file}");
            cx.simulate_keystrokes("ctrl-z");
            assert_eq!(cards(&workspace, cx), ["a", "b"], "{file}");

            // Dropped, nudged, then deleted.
            drag(&workspace, &root.join(file), to, cx);
            let dropped = selected(&workspace, cx);
            let left = |cx: &mut VisualTestContext| {
                board(&workspace, cx).read_with(cx, |board, _| {
                    let card = board.edited().node(&dropped[0]).unwrap();
                    card.rect().unwrap().x
                })
            };
            let before = left(cx);
            cx.simulate_keystrokes("right");
            assert!(left(cx) > before, "{file}");
            cx.simulate_keystrokes("delete");
            assert_eq!(cards(&workspace, cx), ["a", "b"], "{file}");
            nothing_asked(&workspace, &root, cx);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn an_image_dropped_from_outside_takes_the_keys_from_the_tree(cx: &mut TestAppContext) {
        let root = notes("drop-outside");
        let (workspace, cx) = canvas(&root, cx);
        cx.simulate_keystrokes("ctrl-h");
        assert_eq!(holds(&workspace, cx), TREE);
        let position = at(&workspace, (300., 250.), cx);
        // GPUI finds nothing under the pointer from a key typed until the mouse next moves.
        cx.simulate_mouse_move(position, None, Modifiers::default());
        let paths = ExternalPaths([root.join("picture.svg")].into_iter().collect());
        cx.simulate_event(FileDropEvent::Entered { position, paths });
        cx.simulate_event(FileDropEvent::Submit { position });
        draw(cx);
        assert_eq!(holds(&workspace, cx), PAGE);
        assert_eq!(cards(&workspace, cx).len(), 3);
        cx.simulate_keystrokes("delete");
        assert_eq!(cards(&workspace, cx), ["a", "b"]);
        nothing_asked(&workspace, &root, cx);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_press_on_any_bar_of_the_board_takes_the_keys_from_the_tree(cx: &mut TestAppContext) {
        let root = notes("bars");
        let (workspace, cx) = canvas(&root, cx);
        // The keys given to the tree, then the bar `name` pressed on its edge, beside its buttons.
        let press = |name: &'static str, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("ctrl-h");
            draw(cx);
            assert_eq!(holds(&workspace, cx), TREE, "{name}");
            let bar = cx.debug_bounds(name).expect(name);
            let at = point(bar.left() + px(2.), bar.center().y);
            cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
            draw(cx);
            cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
            draw(cx);
            assert_eq!(holds(&workspace, cx), PAGE, "{name}");
        };
        press("canvas-toolbar", cx);
        cx.simulate_keystrokes("p");
        press("pen-tools", cx);
        cx.simulate_keystrokes("escape");

        let middle = at(&workspace, (350., 50.), cx);
        cx.simulate_click(middle, Modifiers::default());
        let edge = board(&workspace, cx)
            .read_with(cx, |board, _| board.selected_edge().map(str::to_string));
        assert_eq!(edge.as_deref(), Some("ab"));
        press("edge-tools", cx);

        let card = at(&workspace, (100., 50.), cx);
        cx.simulate_click(card, Modifiers::default());
        assert_eq!(selected(&workspace, cx), ["a"]);
        press("selection-tools", cx);
        cx.simulate_keystrokes("o");
        press("minimap", cx);
        assert_eq!(selected(&workspace, cx), ["a"]);
        cx.simulate_keystrokes("delete");
        assert_eq!(cards(&workspace, cx), ["b"]);
        nothing_asked(&workspace, &root, cx);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_press_on_the_board_closes_a_menu_first_then_takes_the_keys(cx: &mut TestAppContext) {
        let root = notes("menu-board");
        let (workspace, cx) = canvas(&root, cx);
        cx.update(|window, _| window.activate_window());
        for opened in OPENED {
            cx.simulate_keystrokes("ctrl-h");
            draw(cx);
            open_menu(opened, &workspace, cx);
            let empty = at(&workspace, (300., 250.), cx);
            press_at(empty, MouseButton::Left, cx);
            assert!(!menu_open(&workspace, cx), "{opened:?}");
            assert_eq!(holds(&workspace, cx), TREE, "{opened:?}: given back");
            press_at(empty, MouseButton::Left, cx);
            assert_eq!(holds(&workspace, cx), PAGE, "{opened:?}: the board pressed");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_press_in_a_card_typed_in_leaves_it_the_keys(cx: &mut TestAppContext) {
        let root = notes("typed-in");
        let (workspace, cx) = canvas(&root, cx);
        let card = at(&workspace, (100., 50.), cx);
        cx.simulate_click(card, Modifiers::default());
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(holds(&workspace, cx), (false, false), "typed in");
        cx.simulate_click(card, Modifiers::default());
        draw(cx);
        let typing = board(&workspace, cx).read_with(cx, |board, _| board.typing());
        assert!(typing);
        assert_eq!(holds(&workspace, cx), (false, false), "the field has them");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn a_file_opened_alone_has_its_folder_listed(cx: &mut TestAppContext) {
        let root = notes("find-alone");
        let (workspace, cx) = window(&root.join("docs/plan.md"), cx);
        assert!(workspace.read_with(cx, |workspace, _| workspace.tree.is_none()));
        cx.simulate_keystrokes("ctrl-k");
        assert_eq!(finder(&workspace, cx).unwrap().0, ["plan.md", "tasks.md"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_finder_lists_the_files_again_as_the_tree_changes(cx: &mut TestAppContext) {
        let root = notes("find-again");
        let (workspace, cx) = window(&root, cx);
        cx.simulate_keystrokes("ctrl-k");
        cx.simulate_keystrokes("down down");
        std::fs::write(root.join("about.md"), "").unwrap();
        cx.update(|_, cx| {
            let tree = workspace.read(cx).tree.clone().unwrap();
            tree.update(cx, |_, cx| cx.emit(TreeEvent::Changed));
        });
        cx.run_until_parked();
        let (rows, selected) = finder(&workspace, cx).unwrap();
        let all = ["README.md", "about.md", "docs/plan.md", "docs/tasks.md"];
        assert_eq!(rows, all);
        assert_eq!(rows[selected], "docs/tasks.md", "the row the keys moved to");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn ten_thousand_files_are_not_listed_on_the_main_thread(cx: &mut TestAppContext) {
        let root = notes("find-many");
        for folder in 0..100 {
            let folder = root.join(format!("many/{folder:02}"));
            std::fs::create_dir_all(&folder).unwrap();
            for file in 0..100 {
                std::fs::write(folder.join(format!("{file:02}.txt")), "").unwrap();
            }
        }
        let (workspace, cx) = window(&root, cx);
        let listed = |cx: &App| {
            let (picker, _) = workspace.read(cx).picker.as_ref().expect("the finder");
            picker.read(cx).files_listed()
        };
        // The main thread done with the key, nothing is listed: the background executor, which
        // the test runs only when asked, was handed the folder.
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.find_file(&FindFile, window, cx)
            });
            assert_eq!(listed(cx), None);
        });
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(listed(cx), Some(10_003)));
        // Matched there too, a letter typed.
        cx.simulate_keystrokes("p l a n");
        assert_eq!(finder(&workspace, cx).unwrap().0, ["docs/plan.md"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn the_finder_opens_over_a_canvas_and_over_the_settings(cx: &mut TestAppContext) {
        let root = notes("find-over");
        let board = root.join("board.canvas");
        std::fs::write(&board, r#"{"nodes":[],"edges":[]}"#).unwrap();
        let (workspace, cx) = window(&board, cx);
        cx.simulate_keystrokes("ctrl-k");
        assert!(finder(&workspace, cx).is_some(), "over the canvas");
        cx.simulate_keystrokes("escape");
        assert!(finder(&workspace, cx).is_none());

        cx.simulate_keystrokes("ctrl-,");
        cx.simulate_keystrokes("ctrl-k");
        assert!(finder(&workspace, cx).is_some(), "over the settings");
        cx.simulate_keystrokes("escape");
        assert!(finder(&workspace, cx).is_none());
        cx.update(|window, cx| {
            let settings = workspace.read(cx).settings().expect("still open");
            assert!(settings.read(cx).focus_handle().is_focused(window));
        });
        // A file chosen from over them leaves them.
        cx.simulate_keystrokes("ctrl-k");
        cx.simulate_keystrokes("p l a n");
        cx.simulate_keystrokes("enter");
        assert!(workspace.read_with(cx, |workspace, _| workspace.settings().is_none()));
        assert_eq!(shown(&workspace, cx), Some(root.join("docs/plan.md")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn ctrl_k_was_free_but_in_the_pickers(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            bind_keys(cx);
            let typed = [Keystroke::parse("ctrl-k").unwrap()];
            let keymap = cx.key_bindings();
            let bound: Vec<&str> = keymap
                .borrow()
                .bindings()
                .filter(|binding| binding.match_keystrokes(&typed).is_some())
                .map(|binding| binding.action().name())
                .collect();
            // Every module's keys and the kit's fields': the finder, and a picker's own.
            assert_eq!(bound, ["picker::Previous", "workspace::FindFile"]);
        });
    }

    /// This file's code, its tests left out.
    fn code() -> &'static str {
        include_str!("workspace.rs")
            .split_once("#[cfg(test)]")
            .expect("the tests' module")
            .0
    }

    /// The code from `from` up to `to`, both met once.
    fn between(from: &str, to: &str) -> &'static str {
        let code = code();
        assert_eq!(code.matches(from).count(), 1, "{from}");
        let after = &code[code.find(from).unwrap()..];
        &after[..after.find(to).expect(to)]
    }

    #[test]
    fn the_mouse_side_buttons_are_heard_before_anything_under_the_pointer() {
        // Without a window, a guard on the source: the root hears them in the capture phase,
        // its listener met before any of its children's, so that neither the page, the tree nor
        // a canvas's cards, which stop the presses they take, can swallow them first; and the
        // reader steps through its history with them.
        let root = between(".key_context(\"Workspace\")", ".size_full()");
        let listener = ".capture_any_mouse_down(cx.listener(Self::mouse_navigate))";
        assert!(root.contains(listener), "{listener}");
        let heard = between("fn mouse_navigate(", "fn delete_dialog(");
        assert!(heard.contains("reader::navigation(event.button)"));
        assert!(heard.contains("cx.stop_propagation();"));
        assert!(heard.contains("reader.navigate(direction, window, cx)"));
    }

    #[test]
    fn the_launch_reads_the_drafts_off_the_main_thread_and_shows_nothing_meanwhile() {
        // Without a window, a guard on the source: the drafts are read only on the background
        // executor, nothing is opened before they are, and anything shown first lets them go.
        let code = code();
        let lines = |word: &str| -> Vec<&str> {
            code.lines()
                .filter(|line| line.contains(word) && !line.trim_start().starts_with("//"))
                .map(str::trim)
                .collect()
        };
        assert_eq!(lines("drafts::list("), Vec::<&str>::new());
        assert_eq!(
            lines("drafts::latest("),
            ["let latest = cx.background_executor().spawn(async { drafts::latest() });"]
        );
        let waiting = between("Ask::Window if first =>", "let latest = latest.await;");
        for shown in ["self.open(", "self.new_note(", "self.start = ", ".read(cx)"] {
            assert!(
                !waiting.contains(shown),
                "{shown} before the drafts are read"
            );
        }
        assert!(waiting.contains("self.launching = Some("));
        // The read lands where the window chose before: the draft written last, else the page.
        let landed = between("let latest = latest.await;", "pub fn launching(");
        assert!(landed.contains("this.open(latest, window, cx)"));
        for shows in ["pub fn open(&mut self", "pub fn new_note(&mut self"] {
            let body = between(shows, "\n    }\n");
            let shown = body.find("self.start = None;").expect(shows);
            let let_go = body.find("self.launching = None;").expect(shows);
            assert!(
                let_go < shown,
                "{shows}: the read let go before anything is shown"
            );
        }
        assert_eq!(
            lines("self.launching.is_some()"),
            [
                "self.launching.is_some()",
                "launching: self.launching.is_some(),"
            ]
        );
    }

    #[test]
    fn the_settings_opened_during_the_launch_stay_open_when_it_lands() {
        // The page behind them, as `render` decides it, through the states the window goes by, and
        // a guard on the source for the launch's landing.
        let launching = Pages {
            launching: true,
            ..Pages::default()
        };
        assert_eq!(launching.front(), Front::Nothing);
        // The draft written last; with no draft, the start page.
        let landed = Pages {
            launching: false,
            ..launching
        };
        assert_eq!(landed.front(), Front::Reader);
        let no_draft = Pages {
            start: true,
            ..landed
        };
        assert_eq!(no_draft.front(), Front::Start);

        // `open` leaves the settings: the launch takes them out first and puts them back after,
        // with the keys.
        let landing = between("let latest = latest.await;", "pub fn launching(");
        let taken = landing
            .find("let kept = this.settings.take();")
            .expect("the settings taken out");
        let opened = landing
            .find("this.open(latest, window, cx);")
            .expect("the launch lands");
        let put_back = landing
            .find("this.settings = Some((settings, subscription));")
            .expect("the settings put back");
        assert!(taken < opened && opened < put_back);
        assert!(landing[put_back..].contains("window.focus(&focus, cx);"));
    }

    #[test]
    fn the_bars_settings_button_sends_what_ctrl_comma_does() {
        let key = settings_key();
        let (tip, sent) = settings_button();
        assert!(sent.partial_eq(key.action()));
        assert!(sent.partial_eq(&OpenSettings));
        assert_eq!(
            key.match_keystrokes(&[Keystroke::parse("ctrl-,").unwrap()]),
            Some(false),
            "Ctrl-, is the whole binding"
        );
        assert_eq!(tip, "Settings  Ctrl-,");
    }

    /// The code of `source`, the lines holding `word`, comments left out, trimmed.
    fn lines_of(source: &'static str, word: &str) -> Vec<&'static str> {
        let code = source
            .split_once("#[cfg(test)]")
            .map_or(source, |(code, _)| code);
        code.lines()
            .filter(|line| line.contains(word) && !line.trim_start().starts_with("//"))
            .map(str::trim)
            .collect()
    }

    /// A folder of that very name, holding a README, in a folder of the test's own.
    fn vault(test: &str, name: &str) -> PathBuf {
        let root = notes(&format!("header-{test}")).join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("README.md"), "# Title\n\nText.\n").unwrap();
        root
    }

    /// Gives the tree that width and that side, and draws the window.
    fn set_tree(width: f32, side: Side, cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            let mut config = Config::default();
            (config.tree_width, config.tree) = (width, side);
            cx.set_global(config);
        });
        draw(cx);
    }

    /// The folder's name as the tree's header draws it.
    fn name_drawn(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
        workspace.read_with(cx, |workspace, cx| {
            workspace.tree.as_ref().unwrap().read(cx).name_drawn()
        })
    }

    /// The header's buttons that are drawn, from left to right, each inside the tree and none
    /// over another.
    fn header_buttons(width: f32, side: Side, cx: &mut VisualTestContext) -> Vec<&'static str> {
        cx.update(|window, _| {
            let left = match side {
                Side::Left => 0.,
                Side::Right => f32::from(window.viewport_size().width) - width,
            };
            let mut end = left;
            let mut drawn = Vec::new();
            for id in [
                "open-menu-tip",
                "open-menu-button",
                "tree-settings",
                "tree-add",
                "tree-folder-actions",
            ] {
                let Some(button) = window.try_find(id) else {
                    continue;
                };
                let bounds = button.bounds();
                let start = f32::from(bounds.left());
                assert!(start >= end, "{id} at {width}: {bounds:?}");
                end = f32::from(bounds.right());
                assert!(end <= left + width, "{id} at {width}: {bounds:?}");
                drawn.push(id);
            }
            drawn
        })
    }

    #[gpui_kit::test]
    fn an_ordinary_folder_name_is_whole_at_the_default_width(cx: &mut TestAppContext) {
        let root = vault("short", "vault");
        let (workspace, cx) = window(&root, cx);
        let width = Config::default().tree_width;
        for side in [Side::Left, Side::Right] {
            set_tree(width, side, cx);
            assert_eq!(name_drawn(&workspace, cx), "vault");
            // "Open" gave its label up, and nothing else gave way.
            assert_eq!(
                header_buttons(width, side, cx),
                [
                    "open-menu-button",
                    "tree-settings",
                    "tree-add",
                    "tree-folder-actions"
                ]
            );
        }
        // Given the room, the label is back.
        set_tree(400., Side::Left, cx);
        assert_eq!(name_drawn(&workspace, cx), "vault");
        assert_eq!(
            header_buttons(400., Side::Left, cx),
            [
                "open-menu-tip",
                "tree-settings",
                "tree-add",
                "tree-folder-actions"
            ]
        );
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[gpui_kit::test]
    fn a_folder_name_that_can_fit_is_never_cut(cx: &mut TestAppContext) {
        let root = vault("fits", "weather-station");
        let (workspace, cx) = window(&root, cx);
        for width in (240..=480).step_by(8) {
            let width = width as f32;
            set_tree(width, Side::Left, cx);
            assert_eq!(name_drawn(&workspace, cx), "weather-station", "{width}");
            header_buttons(width, Side::Left, cx);
        }
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[gpui_kit::test]
    fn a_long_folder_name_keeps_its_start_before_an_ellipsis(cx: &mut TestAppContext) {
        let name = "observations of the weather station over the last ten years";
        let root = vault("long", name);
        let (workspace, cx) = window(&root, cx);
        let width = Config::default().tree_width;
        for side in [Side::Left, Side::Right] {
            set_tree(width, side, cx);
            let drawn = name_drawn(&workspace, cx);
            let start = drawn.strip_suffix('…').expect("an ellipsis");
            assert!(name.starts_with(start), "{drawn}");
            assert!(start.chars().count() >= 10, "{drawn}");
            // It can be known: the buttons stay.
            assert_eq!(header_buttons(width, side, cx).len(), 4);
        }
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[gpui_kit::test]
    fn at_its_narrowest_the_header_shows_letters_and_everything_is_in_reach(
        cx: &mut TestAppContext,
    ) {
        let root = vault("narrow", "observations of the weather station");
        let (workspace, cx) = active_window(&root, cx);
        for side in [Side::Left, Side::Right] {
            set_tree(120., side, cx);
            let drawn = name_drawn(&workspace, cx);
            let start = drawn.strip_suffix('…').expect("an ellipsis");
            assert!(start.chars().count() >= 3, "{drawn}");
            assert!("observations".starts_with(start), "{drawn}");
            assert_eq!(
                header_buttons(120., side, cx),
                ["open-menu-button", "tree-folder-actions"]
            );
        }
        let there = |id: &'static str, cx: &mut VisualTestContext| {
            cx.update(|window, _| window.try_find(id).is_some())
        };

        // "Open" opens its list from its icon, and closes it.
        click("open-menu-button", cx);
        assert!(there("open-menu-menu", cx));
        cx.update(|window, _| {
            let list = window.find("open-menu-menu").bounds();
            assert!(list.size.width >= px(300.) && list.size.height >= px(100.));
        });
        let menu = workspace.read_with(cx, |workspace, _| workspace.open_menu.clone());
        cx.update(|window, cx| menu.update(cx, |menu, cx| menu.close(window, cx)));
        draw(cx);
        assert!(!there("open-menu-menu", cx));

        // What `+` makes is in `⋯`...
        click("tree-folder-actions", cx);
        for entry in ["new-note-label", "new-canvas-label", "copy-path-label"] {
            assert!(there(entry, cx), "{entry}");
        }
        click("new-folder-label", cx);
        workspace.read_with(cx, |workspace, cx| {
            assert!(workspace.tree.as_ref().unwrap().read(cx).is_naming());
        });
        cx.simulate_keystrokes("escape");
        draw(cx);

        // ...and so are the settings.
        click("tree-folder-actions", cx);
        click("settings-label", cx);
        assert!(workspace.read_with(cx, |workspace, _| workspace.settings().is_some()));
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn one_open_menu_is_handed_to_the_trees_header_or_the_bar_never_both() {
        // Without a window, a guard on the source (#118). One menu for the window: opened from
        // the tree's header or from the content's bar, it lists the same entries, and its keys
        // and its focus are the same (#60).
        assert_eq!(
            lines_of(include_str!("workspace.rs"), "OpenMenu::new(").len(),
            1
        );
        // Where it stands is decided once, from what the reader is told of the tree, and the
        // tree's header gets it only when the bar does not.
        let told = between("fn tree_changed(", "\n    }\n");
        let decided = told
            .find("open_menu::place(tree.map(|(_, shown)| shown)) == Place::Tree")
            .expect("decided from the reader's tree");
        let handed = told
            .find("in_tree.then(|| self.open_menu.clone())")
            .expect("handed to the tree only in its place");
        assert!(decided < handed);
        assert!(told.contains("panel.set_open_menu(menu, cx)"));
        assert!(told.contains("reader.set_tree(tree, cx)"));
        // Every change of the tree, its side or whether it is shown tells them both.
        for changed in ["pub fn open(&mut self", "fn toggle_tree(&mut self"] {
            assert!(between(changed, "\n    }\n").contains("self.tree_changed(cx);"));
        }
    }

    #[test]
    fn the_bar_draws_open_and_the_settings_button_only_when_the_tree_does_not() {
        let reader = include_str!("reader.rs");
        let decided = lines_of(reader, "let window_buttons =");
        assert_eq!(decided.len(), 1);
        assert!(decided[0].ends_with("place(self.tree.map(|(_, shown)| shown)) == Place::Bar;"));
        assert_eq!(
            lines_of(reader, "self.open_menu.clone()"),
            [".children(self.open_menu.clone().filter(|_| window_buttons))"]
        );
        // ⚙ only under the same condition.
        let bar = &reader[reader.find("fn bar(&self").unwrap()..];
        let bar = &bar[..bar.find("\n    }\n").unwrap()];
        let settings = bar.find("settings_button().1").expect("the bar's ⚙");
        let when = bar[..settings].rfind(".when(").unwrap();
        assert!(bar[when..settings].starts_with(".when(window_buttons, |d| {"));
        assert_eq!(bar.matches("settings_button()").count(), 2);
    }

    #[test]
    fn the_trees_header_draws_open_and_the_settings_button_while_it_holds_the_menu() {
        let tree = include_str!("tree.rs");
        let code = tree.split_once("#[cfg(test)]").unwrap().0;
        let header = &code[code.find(".id(\"tree-folder\")").unwrap()..];
        // The header is not the rows' element, which takes the focus: a mouse down on the
        // button gives it to nothing, as in the bar, and the menu gives the keys back to what
        // held them (#60).
        let header = &header[..header.find(".id(\"tree\")").unwrap()];
        assert!(!header.contains("track_focus("));
        let menu = header
            .find(".children(self.open_menu.clone())")
            .expect("the menu in the header");
        let gear = header
            .find(".when(self.open_menu.is_some() && header.gear, |d| {")
            .expect("⚙ beside it, while the header has the room");
        let menus = header.find(".child(menus)").expect("`+` and `⋯`");
        assert!(menu < gear && gear < menus);
        assert!(header[gear..menus].contains("window.dispatch_action(settings_button().1, cx)"));
        assert_eq!(
            lines_of(tree, "self.open_menu = "),
            ["self.open_menu = menu;"]
        );
    }

    /// A link that leaves Rature, and where it leads.
    const LINK: &str = "[the quay at dawn](https://harbour.example/quay)";
    const QUAY: &str = "https://harbour.example/quay";

    fn ctrl() -> Modifiers {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }

    /// The tooltip that says a link's address, where it is drawn.
    fn tip(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
        cx.debug_bounds("link-address")
    }

    /// Moves the pointer, Ctrl held, over the first element of `role` until a link's address
    /// shows, then well inside the link: where the pointer is.
    fn over_link(role: Role, cx: &mut VisualTestContext) -> Point<Pixels> {
        draw(cx);
        let area = cx.update(|window, _| window.find_all_by_role(role)[0].bounds());
        let left = f32::from(area.left()).round();
        let top = f32::from(area.top()).round();
        let (wide, high) = (f32::from(area.size.width), f32::from(area.size.height));
        for y in (0..high as usize).step_by(6) {
            for x in (0..wide as usize).step_by(12) {
                let at = point(px(left + x as f32), px(top + y as f32));
                cx.simulate_mouse_move(at, None, ctrl());
                if tip(cx).is_some() {
                    let inside = at + point(px(8.), px(4.));
                    cx.simulate_mouse_move(inside, None, ctrl());
                    cx.update(|window, cx| window.render_frame(cx));
                    return inside;
                }
            }
        }
        panic!("no address shown")
    }

    /// `file` of the folder `root` opened: Ctrl held over the link in its `role`, its address
    /// shows under the pointer, and a click opens it.
    fn a_link_says_its_address_and_opens(
        root: PathBuf,
        file: &str,
        role: Role,
        cx: &mut TestAppContext,
    ) {
        let (_workspace, cx) = window(&root.join(file), cx);
        let at = over_link(role, cx);
        let shown = tip(cx).expect("the address");
        assert_eq!(shown.origin, at + point(px(0.), px(20.)));
        assert_eq!(cx.opened_url(), None);
        cx.simulate_click(at, ctrl());
        assert_eq!(cx.opened_url().as_deref(), Some(QUAY));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The same, in a note whose text is `text`.
    fn a_link_of_a_note_says_its_address(name: &str, text: &str, cx: &mut TestAppContext) {
        let root = notes(name);
        std::fs::write(root.join("docs/plan.md"), text).unwrap();
        a_link_says_its_address_and_opens(root, "docs/plan.md", Role::Document, cx);
    }

    #[gpui_kit::test]
    fn a_link_in_a_paragraph_says_its_address(cx: &mut TestAppContext) {
        a_link_of_a_note_says_its_address("address-text", &format!("{LINK}, then.\n"), cx);
    }

    #[gpui_kit::test]
    fn a_link_beside_a_formula_says_its_address(cx: &mut TestAppContext) {
        // Laid out word by word.
        let text = format!("{LINK} when $x=1$.\n");
        a_link_of_a_note_says_its_address("address-words", &text, cx);
    }

    #[gpui_kit::test]
    fn a_link_in_a_list_says_its_address(cx: &mut TestAppContext) {
        a_link_of_a_note_says_its_address("address-list", &format!("- {LINK}\n- b\n"), cx);
    }

    #[gpui_kit::test]
    fn a_link_in_a_table_says_its_address(cx: &mut TestAppContext) {
        let text = format!("| a | b |\n|---|---|\n| {LINK} | c |\n");
        a_link_of_a_note_says_its_address("address-table", &text, cx);
    }

    #[gpui_kit::test]
    fn a_link_in_an_embedded_note_says_its_address(cx: &mut TestAppContext) {
        let root = notes("address-embed");
        std::fs::write(root.join("docs/tasks.md"), LINK).unwrap();
        std::fs::write(root.join("docs/plan.md"), "![[tasks]]\n").unwrap();
        a_link_says_its_address_and_opens(root, "docs/plan.md", Role::Document, cx);
    }

    /// A canvas of one card, `card` its own fields.
    fn one_card(card: &str) -> String {
        let place = r#""id":"a","x":0,"y":0,"width":400,"height":200"#;
        format!("{{\"nodes\":[{{{place},{card}}}],\"edges\":[]}}")
    }

    #[gpui_kit::test]
    fn a_link_in_a_text_card_says_its_address(cx: &mut TestAppContext) {
        let root = notes("address-card");
        let card = one_card(&format!(r#""type":"text","text":"{LINK}""#));
        std::fs::write(root.join("board.canvas"), card).unwrap();
        a_link_says_its_address_and_opens(root, "board.canvas", Role::Article, cx);
    }

    #[gpui_kit::test]
    fn a_link_in_a_file_card_says_its_address(cx: &mut TestAppContext) {
        let root = notes("address-file");
        std::fs::write(root.join("README.md"), LINK).unwrap();
        let card = one_card(r#""type":"file","file":"README.md""#);
        std::fs::write(root.join("board.canvas"), card).unwrap();
        a_link_says_its_address_and_opens(root, "board.canvas", Role::Article, cx);
    }

    #[gpui_kit::test]
    fn an_address_comes_and_goes_with_ctrl_the_pointer_still(cx: &mut TestAppContext) {
        let root = notes("address-ctrl");
        let plan = root.join("docs/plan.md");
        std::fs::write(&plan, LINK).unwrap();
        let (_workspace, cx) = window(&plan, cx);
        let at = over_link(Role::Document, cx);
        cx.simulate_modifiers_change(Modifiers::default());
        assert_eq!(tip(cx), None, "Ctrl released over the link");
        cx.simulate_mouse_move(at + point(px(1.), px(0.)), None, Modifiers::default());
        assert_eq!(tip(cx), None, "no Ctrl");
        cx.simulate_modifiers_change(ctrl());
        assert!(tip(cx).is_some(), "Ctrl pressed over the link");
        cx.simulate_mouse_move(at + point(px(0.), px(300.)), None, ctrl());
        assert_eq!(tip(cx), None, "off the link");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn an_address_is_on_one_line_cut_when_long_and_inside_the_window(cx: &mut TestAppContext) {
        let root = notes("address-look");
        let (workspace, cx) = window(&root.join("README.md"), cx);
        // Whole, whole at the most characters shown, and cut to as many.
        let mut sizes = Vec::new();
        for (file, long) in [
            ("docs/plan.md", 40),
            ("docs/tasks.md", 64),
            ("long.md", 300),
        ] {
            let start = "https://harbour.example/";
            let address = format!("{start}{}", "q".repeat(long - start.len()));
            let file = root.join(file);
            std::fs::write(&file, format!("[the quay at dawn]({address})\n")).unwrap();
            title_of(Some(file), &workspace, cx);
            over_link(Role::Document, cx);
            sizes.push(tip(cx).expect("the address").size);
        }
        assert!(sizes[0].width < sizes[1].width);
        assert_eq!(sizes[0].height, sizes[1].height);
        assert_eq!(sizes[1], sizes[2]);

        // A window hardly wider than the tooltip: it is moved to stay inside.
        let narrow = sizes[2].width + px(10.);
        cx.simulate_resize(size(narrow, px(900.)));
        over_link(Role::Document, cx);
        let shown = tip(cx).expect("the address");
        assert_eq!(shown.size, sizes[2]);
        assert!(
            shown.left() >= px(0.) && shown.right() <= narrow,
            "{shown:?}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The last point over a link, Ctrl held, going from `at` by `step`.
    fn last_over(
        at: Point<Pixels>,
        step: Point<Pixels>,
        cx: &mut VisualTestContext,
    ) -> Point<Pixels> {
        let mut last = at;
        loop {
            cx.simulate_mouse_move(last + step, None, ctrl());
            if tip(cx).is_none() {
                return last;
            }
            last += step;
        }
    }

    /// The link `link` of a note, the pointer on the lowest pixel of its line, in a window whose
    /// right edge or bottom edge is too near for its address: the address is inside the window,
    /// off the link's line, and moved no more than it has to be.
    fn an_address_near_an_edge(
        name: &str,
        link: &str,
        right: bool,
        bottom: bool,
        cx: &mut TestAppContext,
    ) {
        let root = notes(name);
        let plan = root.join("docs/plan.md");
        std::fs::write(&plan, format!("Text.\n\nText.\n\n{link}\n")).unwrap();
        let (_workspace, cx) = window(&plan, cx);
        let wide = px(500.);
        cx.simulate_resize(size(wide, px(900.)));
        let mut at = over_link(Role::Document, cx);
        if right {
            at = last_over(at, point(px(1.), px(0.)), cx);
        }
        let line_top = last_over(at, point(px(0.), px(-1.)), cx).y;
        at = last_over(at, point(px(0.), px(1.)), cx);
        let high = if bottom { at.y + px(30.) } else { px(900.) };
        cx.simulate_resize(size(wide, high));
        draw(cx);
        cx.simulate_mouse_move(at, None, ctrl());
        cx.update(|window, cx| window.render_frame(cx));

        let shown = tip(cx).expect("the address");
        let place = format!("{shown:?}, the pointer at {at:?}, {wide:?} by {high:?}");
        assert_eq!(right, at.x + shown.size.width > wide, "{place}");
        assert_eq!(bottom, at.y + px(20.) + shown.size.height > high, "{place}");
        assert!(shown.left() >= px(0.) && shown.right() <= wide, "{place}");
        assert!(shown.top() >= px(0.) && shown.bottom() <= high, "{place}");
        if bottom {
            assert!(shown.bottom() <= line_top, "{place}, on {line_top:?}");
        } else {
            assert_eq!(shown.top(), at.y + px(20.), "{place}");
        }
        if right {
            assert!(shown.right() > wide - px(1.), "{place}");
        } else {
            assert_eq!(shown.left(), at.x, "{place}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The window on a canvas of the folder `root`, 1600 by 1000 px, of one card whose text is
    /// `text`, as a string of JSON has it, at `zoom`, the text `font` px high at zoom 1.
    fn card_at_zoom<'a>(
        root: &Path,
        text: &str,
        (font, zoom): (f32, f32),
        cx: &'a mut TestAppContext,
    ) -> &'a mut VisualTestContext {
        let card = one_card(&format!(r#""type":"text","text":"{text}""#));
        std::fs::write(root.join("board.canvas"), card).unwrap();
        let (workspace, cx) = window(&root.join("board.canvas"), cx);
        cx.update(|_, cx| {
            cx.set_global(Config {
                font_size: font,
                ..Config::default()
            });
        });
        cx.simulate_resize(size(px(1600.), px(1000.)));
        draw(cx);
        let board = board(&workspace, cx);
        cx.update(|window, cx| {
            board.update(cx, |board, cx| {
                let by = zoom / board.camera().unwrap().zoom;
                board.zoom_key(Some(by), window, cx);
            });
        });
        draw(cx);
        let now = board.read_with(cx, |board, _| board.camera().unwrap().zoom);
        assert!((now - zoom).abs() < 1e-3, "{now}");
        cx
    }

    /// The link of a card whose text is `text`, as a string of JSON has it, at `zoom`, the text
    /// `font` px high at zoom 1, on a line `least` px high at least, away from the window's edges:
    /// its address is under the link's line, and 20 px under the pointer at least, wherever the
    /// pointer is on that line.
    fn an_address_at_zoom(
        name: &str,
        text: &str,
        (font, zoom, least): (f32, f32, f32),
        cx: &mut TestAppContext,
    ) {
        let root = notes(name);
        let cx = card_at_zoom(&root, text, (font, zoom), cx);
        let room = size(px(1600.), px(1000.));
        let at = over_link(Role::Article, cx);
        let top = last_over(at, point(px(0.), px(-1.)), cx).y;
        let bottom = last_over(at, point(px(0.), px(1.)), cx).y;
        assert!(bottom - top > px(least), "from {top:?} to {bottom:?}");
        for y in [top, at.y, top + (bottom - top) / 2., bottom] {
            cx.simulate_mouse_move(point(at.x, y), None, ctrl());
            cx.update(|window, cx| window.render_frame(cx));
            let shown = tip(cx).expect("the address");
            let place = format!("{shown:?}, the pointer at {y:?}, {top:?} to {bottom:?}");
            assert!(shown.top() >= bottom, "{place}");
            assert!(shown.top() >= y + px(20.), "{place}");
            assert_eq!(shown.left(), at.x, "{place}");
            assert!(shown.right() <= room.width, "{place}");
            assert!(shown.bottom() <= room.height, "{place}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The same, zoomed in as far as the board goes.
    fn an_address_zoomed_in(name: &str, text: &str, cx: &mut TestAppContext) {
        an_address_at_zoom(name, text, (16., MAX_ZOOM, 80.), cx);
    }

    #[gpui_kit::test]
    fn an_address_on_a_card_painted_from_its_picture_is_under_the_line(cx: &mut TestAppContext) {
        // Seen from afar, in the largest text.
        let text = format!("[quay]({QUAY})");
        an_address_at_zoom("address-picture", &text, (48., 0.45, 30.), cx);
        assert!(crate::zoom_picture::PAINTED.get() > 0);
    }

    #[gpui_kit::test]
    fn an_address_on_a_card_zoomed_in_is_under_the_line(cx: &mut TestAppContext) {
        an_address_zoomed_in("address-zoomed", LINK, cx);
    }

    #[gpui_kit::test]
    fn an_address_on_a_card_zoomed_in_is_under_a_headings_line(cx: &mut TestAppContext) {
        an_address_zoomed_in("address-zoomed-heading", &format!("# {LINK}"), cx);
    }

    #[gpui_kit::test]
    fn an_address_on_a_card_zoomed_in_is_under_the_second_line(cx: &mut TestAppContext) {
        // Two lines of one text.
        an_address_zoomed_in("address-zoomed-second", &format!("Text.  \\n{LINK}"), cx);
    }

    #[gpui_kit::test]
    fn an_address_beside_a_formula_zoomed_in_is_under_the_line(cx: &mut TestAppContext) {
        // Laid out word by word.
        an_address_zoomed_in("address-zoomed-words", &format!("{LINK} when $x=1$."), cx);
    }

    #[gpui_kit::test]
    fn an_address_in_a_paragraph_keeps_its_20_px(cx: &mut TestAppContext) {
        let root = notes("address-usual");
        let plan = root.join("docs/plan.md");
        std::fs::write(&plan, format!("{LINK}\n")).unwrap();
        let (_workspace, cx) = window(&plan, cx);
        let mut at = over_link(Role::Document, cx);
        let bottom = last_over(at, point(px(0.), px(1.)), cx).y;
        assert!(bottom > at.y + px(10.), "from {at:?} to {bottom:?}");
        while at.y <= bottom {
            cx.simulate_mouse_move(at, None, ctrl());
            cx.update(|window, cx| window.render_frame(cx));
            let shown = tip(cx).expect("the address");
            assert_eq!(shown.origin, at + point(px(0.), px(20.)));
            at.y += px(1.);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A link on two lines, in a window 500 px wide or a card.
    const LONG: &str = "[the quay at dawn, seen from the pier where the boats come in at noon]\
        (https://harbour.example/quay)";

    /// Moves the pointer to `at`, on a link, Ctrl held, and nothing else: its address is drawn at
    /// once for that place, where it is.
    fn moved_along(at: Point<Pixels>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        cx.simulate_mouse_move(at, None, ctrl());
        tip(cx).expect("the address, all along the link")
    }

    #[gpui_kit::test]
    fn an_address_follows_the_pointer_along_a_link_of_a_note(cx: &mut TestAppContext) {
        let root = notes("address-follow");
        let plan = root.join("docs/plan.md");
        std::fs::write(&plan, format!("{LONG}\n")).unwrap();
        let (_workspace, cx) = window(&plan, cx);
        cx.simulate_resize(size(px(500.), px(900.)));
        let at = over_link(Role::Document, cx);
        // Along its first line, then on its second, 25.6 px lower, and back.
        for (x, y) in [
            (1., 0.),
            (11., 1.),
            (51., 0.),
            (51., 26.),
            (12., 26.),
            (0., 0.),
        ] {
            let at = at + point(px(x), px(y));
            assert_eq!(moved_along(at, cx).origin, at + point(px(0.), px(20.)));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui_kit::test]
    fn an_address_follows_the_pointer_along_a_link_of_a_card(cx: &mut TestAppContext) {
        let root = notes("address-follow-card");
        let cx = card_at_zoom(&root, LONG, (16., MAX_ZOOM), cx);
        let at = over_link(Role::Article, cx);
        let line = px(16. * 1.6 * MAX_ZOOM);
        let first = moved_along(at, cx).top();
        for (x, y) in [
            (1., px(0.)),
            (60., px(0.)),
            (60., line),
            (12., line),
            (0., px(0.)),
        ] {
            let at = at + point(px(x), y);
            let shown = moved_along(at, cx);
            let place = format!("{shown:?}, the pointer at {at:?}, {first:?} at first");
            assert_eq!(shown.left(), at.x, "{place}");
            assert!((shown.top() - first - y).abs() <= px(1.), "{place}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Runs `check` with the fonts a window has on Linux: those of the test platform have no foot.
    fn with_real_fonts(check: impl FnOnce(&mut TestAppContext)) {
        let platform = gpui_kit::platform::current_platform(true);
        let mut cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            platform.text_system(),
        );
        check(&mut cx);
        cx.quit();
    }

    /// The first link in `role`, a heading's whose line is `line` px high: the foot of its letters,
    /// `foot` px at least under the line, shows its address, clear of the letters, and a Ctrl-click
    /// there opens it.
    fn a_foot_answers(role: Role, line: f32, foot: f32, cx: &mut VisualTestContext) {
        let at = over_link(role, cx);
        let top = last_over(at, point(px(0.), px(-1.)), cx).y;
        let last = last_over(at, point(px(0.), px(1.)), cx);
        let reach = f32::from(last.y - top);
        assert!(reach > line + foot, "{reach} px of a line of {line}");
        // No further than letters go.
        assert!(reach < line + 5. * foot, "{reach} px of a line of {line}");
        cx.simulate_mouse_move(last, None, ctrl());
        let shown = tip(cx).expect("the address");
        assert!(shown.top() >= last.y, "{shown:?} from {last:?}");
        assert_eq!(cx.opened_url(), None);
        cx.simulate_click(last, ctrl());
        assert_eq!(cx.opened_url().as_deref(), Some(QUAY));
    }

    #[test]
    fn the_foot_of_a_headings_letters_answers_in_a_note() {
        with_real_fonts(|cx| {
            let root = notes("foot-note");
            let plan = root.join("docs/plan.md");
            std::fs::write(&plan, format!("# {LINK}\n\nText.\n")).unwrap();
            let (_workspace, cx) = window(&plan, cx);
            a_foot_answers(Role::Document, 25.6, 3., cx);
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    /// The same of a card whose text is `text`, its text and its zoom as [`card_at_zoom`] has them.
    fn a_foot_of_a_card_answers(name: &str, text: &str, (font, zoom): (f32, f32)) {
        with_real_fonts(|cx| {
            let root = notes(name);
            let cx = card_at_zoom(&root, text, (font, zoom), cx);
            let scale = font / 16. * zoom;
            a_foot_answers(Role::Article, 25.6 * scale, 3. * scale, cx);
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn the_foot_of_a_headings_letters_answers_on_a_card_zoomed_in() {
        a_foot_of_a_card_answers("foot-card", &format!("# {LINK}"), (16., MAX_ZOOM));
    }

    #[test]
    fn the_foot_of_a_headings_letters_answers_beside_a_formula() {
        // Laid out word by word.
        let text = format!("# {LINK} when $x=1$.");
        a_foot_of_a_card_answers("foot-words", &text, (16., MAX_ZOOM));
    }

    #[test]
    fn the_foot_of_a_headings_letters_answers_on_a_card_painted_from_its_picture() {
        a_foot_of_a_card_answers("foot-picture", &format!("# [quay]({QUAY})"), (48., 0.45));
        assert!(crate::zoom_picture::PAINTED.get() > 0);
    }

    const PIER: &str = "https://harbour.example/pier";

    /// Down two lines that touch, the first a heading's or both, from the top of the first: how
    /// far a Ctrl-click opens the quay, the link of the first, then the pier, that of the second.
    /// None opens where the other does.
    fn down_two_links(role: Role, cx: &mut VisualTestContext) -> (f32, f32) {
        let at = over_link(role, cx);
        let top = last_over(at, point(px(0.), px(-1.)), cx).y;
        let mut opened: Vec<(f32, String)> = Vec::new();
        for y in 0..300 {
            let at = point(at.x, top + px(y as f32));
            cx.simulate_mouse_move(at, None, ctrl());
            if tip(cx).is_some() {
                cx.simulate_click(at, ctrl());
                opened.push((y as f32, cx.opened_url().expect("a link")));
            }
        }
        let of = |link: &str| -> Vec<f32> {
            let opened = opened.iter().filter(|(_, to)| to == link);
            opened.map(|(y, _)| *y).collect()
        };
        let (quay, pier) = (of(QUAY), of(PIER));
        let ends = |ys: &[f32]| (ys[0], ys[ys.len() - 1]);
        let ((first, last), (next, end)) = (ends(&quay), ends(&pier));
        assert!(last < next, "the quay to {last}, the pier from {next}");
        assert_eq!(quay.len() + pier.len(), opened.len());
        (last - first + 1., end - next + 1.)
    }

    #[test]
    fn two_lines_of_a_heading_keep_each_its_own_link() {
        with_real_fonts(|cx| {
            let root = notes("foot-lines");
            let text = format!("[quay]({QUAY})  \\n[pier]({PIER})\\n===");
            let cx = card_at_zoom(&root, &text, (16., MAX_ZOOM), cx);
            let (quay, pier) = down_two_links(Role::Article, cx);
            let line = 25.6 * MAX_ZOOM;
            assert!((quay - line).abs() < 3., "{quay} of {line}");
            assert!(pier > line + 10., "{pier} of {line}");
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn a_headings_foot_leaves_the_line_under_it_its_link() {
        with_real_fonts(|cx| {
            let root = notes("foot-items");
            // 4 px apart at zoom 1, less than the foot of the first.
            let text = format!("- # [quay]({QUAY})\\n- [pier]({PIER})");
            let cx = card_at_zoom(&root, &text, (16., MAX_ZOOM), cx);
            let (quay, pier) = down_two_links(Role::Article, cx);
            let line = 25.6 * MAX_ZOOM;
            assert!(quay > line + 10., "{quay} of {line}");
            assert!((pier - line).abs() < 3., "{pier} of {line}");
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    /// A link whose end is near the right edge of a window 500 px wide, to `address`.
    fn long_link(address: &str) -> String {
        format!("[the quay at dawn, seen from the pier]({address})")
    }

    #[gpui_kit::test]
    fn an_address_near_the_right_edge_stays_below_the_line(cx: &mut TestAppContext) {
        // Short enough for the room on the pointer's left.
        an_address_near_an_edge("address-right", &long_link(QUAY), true, false, cx);
    }

    #[gpui_kit::test]
    fn a_long_address_near_the_right_edge_stays_below_the_line(cx: &mut TestAppContext) {
        let address = format!("{QUAY}/{}", "q".repeat(100));
        let link = long_link(&address);
        an_address_near_an_edge("address-right-long", &link, true, false, cx);
    }

    #[gpui_kit::test]
    fn an_address_near_the_bottom_edge_goes_above_the_line(cx: &mut TestAppContext) {
        an_address_near_an_edge("address-bottom", LINK, false, true, cx);
    }

    #[gpui_kit::test]
    fn an_address_near_the_bottom_edge_goes_above_a_headings_line(cx: &mut TestAppContext) {
        // A line higher than the 20 px the address is below the pointer.
        let link = format!("# {LINK}");
        an_address_near_an_edge("address-heading", &link, false, true, cx);
    }

    #[gpui_kit::test]
    fn an_address_in_the_bottom_right_corner_goes_above_the_line(cx: &mut TestAppContext) {
        an_address_near_an_edge("address-corner", &long_link(QUAY), true, true, cx);
    }

    #[gpui_kit::test]
    fn a_long_address_in_the_bottom_right_corner_goes_above_the_line(cx: &mut TestAppContext) {
        let address = format!("{QUAY}/{}", "q".repeat(100));
        let link = long_link(&address);
        an_address_near_an_edge("address-corner-long", &link, true, true, cx);
    }
}
