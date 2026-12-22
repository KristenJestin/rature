//! The window's "Open" menu: with a file open, about what the start page offers, without leaving
//! the file. Its button stands in the tree's header, or in the content's bar ([`place`]). The
//! drafts kept, the files and folders read last (the file and the folder shown left out), a blank
//! note, the desktop's file chooser, and the settings page; each entry with its key where it has
//! one. Its rows and its chooser are the start page's, and so is what choosing one asks of the
//! window ([`StartEvent`]).

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::kit::text_width;
use crate::start::{self, Row, StartEvent};
use crate::windows::Shown;
use crate::{formats, icons};
use gpui_design_system::{
    Align, Button, Dropdown, Icon, MenuItem, Type, palette, selectable, space, tipped,
};

actions!(open_menu, [Next, Previous, Choose, Dismiss]);

/// Its button's label, and what its tooltip says.
const LABEL: &str = "Open";
const TIP: &str = "Open a draft, a recent file, a new note, a file or a folder";

/// The keys of the open menu, the pickers' own: deeper than the window's, its `Ctrl-n` moves the
/// selection while the menu is open and makes a blank note everywhere else.
pub fn bind_keys(cx: &mut App) {
    let at = Some("OpenMenu");
    cx.bind_keys([
        KeyBinding::new("down", Next, at),
        KeyBinding::new("j", Next, at),
        KeyBinding::new("ctrl-n", Next, at),
        KeyBinding::new("up", Previous, at),
        KeyBinding::new("k", Previous, at),
        KeyBinding::new("ctrl-p", Previous, at),
        KeyBinding::new("enter", Choose, at),
        KeyBinding::new("escape", Dismiss, at),
    ]);
}

/// Where the window's own buttons stand, the open menu's and the settings' ⚙: neither acts on the
/// file shown, unlike the content's bar's other buttons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// The tree's header, beside its `+` and `⋯`.
    Tree,
    /// The content's bar, beside the path.
    Bar,
}

/// Where they stand, `tree` saying whether a folder's tree is there and whether it is shown: in
/// its header while it is shown, else in the content's bar, so that they are never out of reach.
/// One place at a time: the menu is one view, drawn once a frame.
pub fn place(tree: Option<bool>) -> Place {
    match tree {
        Some(true) => Place::Tree,
        Some(false) | None => Place::Bar,
    }
}

/// The entry selected after a move down (`forward`) or up from `selected`, among `len`: it stops
/// at either end, as the start page's rows do.
pub fn moved(selected: usize, len: usize, forward: bool) -> usize {
    match forward {
        true => (selected + 1).min(len.saturating_sub(1)),
        false => selected.saturating_sub(1),
    }
}

/// What an entry does once chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// A draft, or a file or folder read: the start page's row.
    Open(Row),
    New,
    /// The desktop's file chooser, for a folder when true.
    Choose(bool),
    Settings,
}

impl Pick {
    /// What it opens, whatever its time says: a draft written again since is the same entry.
    fn same(&self) -> Pick {
        match self {
            Pick::Open(row) => Pick::Open(Row {
                at: None,
                ..row.clone()
            }),
            pick => pick.clone(),
        }
    }

    /// What the window is asked at once: the chooser asks only once a path is chosen.
    pub fn event(&self) -> Option<StartEvent> {
        match self {
            Pick::Open(row) => Some(row.event()),
            Pick::New => Some(StartEvent::New),
            Pick::Settings => Some(StartEvent::Settings),
            Pick::Choose(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    Drafts,
    Recent,
    Actions,
}

/// An entry of the menu, worked out off the main thread as it opens: no disk is looked at while
/// it is drawn.
#[derive(Clone, Debug)]
pub struct Entry {
    pub section: Section,
    pub label: String,
    pub detail: Option<String>,
    /// Its key, or how long ago it was read.
    pub note: Option<String>,
    pub glyph: Icon,
    pub pick: Pick,
}

/// The entries of the menu: the drafts, the files and folders read last, then what opens
/// something else.
pub fn entries(drafts: Vec<Row>, recent: Vec<Row>) -> Vec<Entry> {
    let row = |section, row: Row| Entry {
        section,
        label: row.name(),
        detail: Some(row.place()),
        note: Some(row.ago()).filter(|ago| !ago.is_empty()),
        glyph: formats::icon(&row.path),
        pick: Pick::Open(row),
    };
    let action = |label: &str, key: Option<&str>, glyph, pick| Entry {
        section: Section::Actions,
        label: label.to_string(),
        detail: None,
        note: key.map(str::to_string),
        glyph,
        pick,
    };
    drafts
        .into_iter()
        .map(|r| row(Section::Drafts, r))
        .chain(recent.into_iter().map(|r| row(Section::Recent, r)))
        .chain([
            action("New note", Some("Ctrl-n"), icons::NEW_NOTE, Pick::New),
            action("Open file…", None, Icon::File, Pick::Choose(false)),
            action("Open folder…", None, Icon::Folder, Pick::Choose(true)),
            action("Settings", Some("Ctrl-,"), Icon::Settings, Pick::Settings),
        ])
        .collect()
}

/// Where the keys go as the menu opens and closes, free of GPUI: `F` is a focus handle.
///
/// The menu's element takes the focus only while the menu is open: GPUI gives the focus to the
/// element it tracks on the mouse down, before the click that opens the menu, and what held the
/// keys before would be the menu itself. Closed with the focus still on it (`Esc`, a click outside,
/// an entry chosen, the window left), the menu gives the keys back to what held them before, the
/// page if nothing did. Closed because the focus left it (a shortcut), it lets the focus be.
#[derive(Debug)]
pub struct Keys<F> {
    open: bool,
    before: Option<F>,
}

impl<F> Default for Keys<F> {
    fn default() -> Self {
        Self {
            open: false,
            before: None,
        }
    }
}

impl<F: Clone + PartialEq> Keys<F> {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the menu's element takes the focus a mouse down gives: only while it is open.
    pub fn tracks(&self) -> bool {
        self.open
    }

    /// Opened while `focused` holds the keys; the menu's own focus (`own`) is never what held
    /// them before.
    pub fn open(&mut self, focused: Option<F>, own: &F) {
        self.open = true;
        self.before = focused.filter(|focused| focused != own);
    }

    /// Closed, `holds` saying whether the menu still has the focus: the focus to give back, none
    /// when it already went elsewhere or the menu was not open.
    pub fn close(&mut self, holds: bool, page: &F) -> Option<F> {
        let before = self.before.take();
        if !std::mem::take(&mut self.open) || !holds {
            return None;
        }
        Some(before.unwrap_or_else(|| page.clone()))
    }
}

/// What is done before a menu opens, this one or the tree's: the block being edited is left.
pub type Settle = Box<dyn Fn(&mut Window, &mut App)>;

pub struct OpenMenu {
    entries: Vec<Entry>,
    /// The file and the folder shown now, left out of the lists.
    shown: Rc<dyn Fn(&App) -> Shown>,
    /// A block being edited takes the page's focus back as it ends, which would close the menu
    /// the moment it opened: it ends first.
    settle: Settle,
    /// The entry the keys move and `Enter` chooses.
    selected: usize,
    /// Whether the keys moved the selection since the menu opened: the lists read meanwhile keep
    /// it on the same entry then.
    moved: bool,
    /// The lists being read for the menu last opened; a new opening lets the one before go.
    reading: Option<Task<()>>,
    /// The menu holds the keys while it is open; what had them gets them back, the page if
    /// nothing had them or it is gone since (a canvas card no longer typed in).
    keys: Keys<WeakFocusHandle>,
    focus: FocusHandle,
    page: FocusHandle,
    /// Its button is its icon alone: the tree's header is short of room.
    compact: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StartEvent> for OpenMenu {}

impl OpenMenu {
    pub fn new(
        shown: impl Fn(&App) -> Shown + 'static,
        settle: impl Fn(&mut Window, &mut App) + 'static,
        page: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let subscriptions = vec![
            // A shortcut took the focus (`Ctrl-l`, `Ctrl-h`...): the menu goes, the focus stays.
            cx.on_focus_out(&focus, window, |this: &mut Self, _, window, cx| {
                this.close(window, cx)
            }),
            // Another window: the menu goes, and the keys are back where they were on return.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.close(window, cx);
                }
            }),
        ];
        Self {
            entries: Vec::new(),
            shown: Rc::new(shown),
            settle: Box::new(settle),
            selected: 0,
            moved: false,
            reading: None,
            keys: Keys::default(),
            focus,
            page,
            compact: false,
            _subscriptions: subscriptions,
        }
    }

    /// Whether its button is its icon alone, or says "Open" too.
    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact != compact {
            self.compact = compact;
            cx.notify();
        }
    }

    /// How wide its button is when it says "Open": the kit's `Dropdown`, its icon, its label and
    /// its chevron, 6 px apart, with 9 px on each side.
    pub fn labelled_width(window: &Window) -> f32 {
        let label = text_width(LABEL, 12.5, FontWeight::NORMAL, window);
        9. + 14. + 6. + label + 6. + 10. + 9.
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The lists last read meanwhile, or only what opens something else before any read: the
        // menu opens at once, whatever the disk.
        let shown = (self.shown)(cx);
        let (meanwhile, reading) =
            start::read_again(shown, cx, |this: &mut Self, (drafts, recent), cx| {
                let chosen = match this.moved {
                    true => this.entries.get(this.selected).map(|e| e.pick.same()),
                    false => None,
                };
                this.entries = entries(drafts, recent);
                this.selected =
                    start::reselected(chosen, this.entries.iter().map(|e| e.pick.same()));
                cx.notify();
            });
        let (drafts, recent) = meanwhile.unwrap_or_default();
        self.reading = Some(reading);
        self.entries = entries(drafts, recent);
        self.selected = 0;
        self.moved = false;
        (self.settle)(window, cx);
        let focused = window.focused(cx).map(|focused| focused.downgrade());
        self.keys.open(focused, &self.focus.downgrade());
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Closes the menu if it is open, the keys given back to what held them before it.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.keys.is_open() {
            return;
        }
        let holds = self.focus.is_focused(window);
        if let Some(back) = self.keys.close(holds, &self.page.downgrade()) {
            let back = back.upgrade().unwrap_or_else(|| self.page.clone());
            window.focus(&back, cx);
        }
        cx.notify();
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = moved(self.selected, self.entries.len(), true);
        self.moved = true;
        cx.notify();
    }

    fn previous(&mut self, _: &Previous, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = moved(self.selected, self.entries.len(), false);
        self.moved = true;
        cx.notify();
    }

    fn choose(&mut self, _: &Choose, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.get(self.selected) {
            self.pick(entry.pick.clone(), window, cx);
        }
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.keys.is_open() {
            true => self.close(window, cx),
            false => self.open(window, cx),
        }
    }

    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        match (pick.event(), pick) {
            (Some(event), _) => cx.emit(event),
            (None, Pick::Choose(directories)) => start::choose(directories, cx),
            (None, _) => {}
        }
    }

    fn items(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        let this = cx.entity().downgrade();
        let heading = |label: &'static str| {
            div()
                .px(px(10.))
                .pt(space::SM)
                .pb(px(4.))
                .mono(11.)
                .medium()
                .text_color(p.faint)
                .child(label)
                .into_any_element()
        };
        let mut items = Vec::new();
        let mut section = None;
        for (ix, entry) in self.entries.iter().enumerate() {
            if section != Some(entry.section) {
                match entry.section {
                    Section::Drafts => items.push(heading("DRAFTS")),
                    Section::Recent => items.push(heading("RECENT")),
                    Section::Actions if section.is_some() => items.push(
                        div()
                            .h(px(1.))
                            .mx(px(2.))
                            .my(px(4.))
                            .bg(p.line)
                            .into_any_element(),
                    ),
                    Section::Actions => {}
                }
                section = Some(entry.section);
            }
            let (this, pick) = (this.clone(), entry.pick.clone());
            let item = MenuItem::new(("open-menu-entry", ix), entry.label.clone())
                .leading(entry.glyph)
                .when_some(entry.detail.clone(), |item, detail| item.detail(detail))
                .when_some(entry.note.clone(), |item, note| item.note(note))
                .on_click(move |window, cx| {
                    this.update(cx, |this, cx| this.pick(pick.clone(), window, cx))
                        .ok();
                });
            // The selection's ground moves from row to row as the other lists' does.
            let row = div().id(("open-menu-row", ix)).rounded(px(6.)).child(item);
            let chosen = ix == self.selected;
            items.push(
                selectable(row, chosen, move |e, _, chosen| e.bg(p.sel.opacity(chosen)))
                    .into_any_element(),
            );
        }
        items
    }
}

impl Render for OpenMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let dropdown = Dropdown::new("open-menu", LABEL)
            .leading(icons::FOLDER_OPEN)
            .align(Align::Start)
            .width(px(380.))
            .open(self.keys.is_open())
            .items(self.items(cx))
            // The button's click, and a click outside the open list.
            .on_toggle(move |window, cx| {
                this.update(cx, |this, cx| this.toggle(window, cx)).ok();
            });
        let trigger = match self.compact {
            false => {
                let labelled = div().id("open-menu-tip").child(dropdown);
                tipped(labelled, TIP, 28., window, cx).into_any_element()
            }
            // The kit's dropdown always draws its label and its chevron: here an icon button
            // stands for its button, which is clipped to nothing. Its list, drawn after
            // everything else, is not, and opens under the icon.
            true => div()
                .relative()
                .child(
                    Button::icon("open-menu-button", icons::FOLDER_OPEN, TIP)
                        .tooltip_hidden(self.keys.is_open())
                        .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx))),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_0()
                        .overflow_hidden()
                        .child(dropdown),
                )
                .into_any_element(),
        };
        div()
            .flex_none()
            .when(self.keys.is_open(), |d| d.key_context("OpenMenu"))
            .when(self.keys.tracks(), |d| d.track_focus(&self.focus))
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::choose))
            .on_action(cx.listener(Self::dismiss))
            .child(trigger)
    }
}

#[cfg(test)]
impl OpenMenu {
    /// The files and folders read last, as the menu lists them.
    pub fn recent(&self) -> Vec<std::path::PathBuf> {
        let recent = self.entries.iter().filter_map(|entry| match &entry.pick {
            Pick::Open(row) if entry.section == Section::Recent => Some(row.path.clone()),
            _ => None,
        });
        recent.collect()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, UNIX_EPOCH};

    // Not the glob: GPUI's own `test` attribute would come with it.
    use super::{Icon, Keys, Pick, Place, Row, Section, StartEvent, entries, moved, place, start};
    use crate::start::Listed;
    use crate::state::State;
    use crate::windows::Shown;

    /// A window reading the file at `path`, no folder open.
    fn reading(path: &Path) -> Shown {
        Shown {
            file: Some(path.to_path_buf()),
            folder: None,
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("rature-open-menu-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn row(path: &Path, draft: bool) -> Row {
        Row {
            path: path.to_path_buf(),
            at: None,
            draft,
        }
    }

    #[test]
    fn the_buttons_stand_in_the_trees_header_while_it_is_shown_else_in_the_bar() {
        // A folder shown: in the tree's header, not in the content's bar.
        assert_eq!(place(Some(true)), Place::Tree);
        // Its tree hidden, or a file opened alone: in the content's bar.
        assert_eq!(place(Some(false)), Place::Bar);
        assert_eq!(place(None), Place::Bar);
    }

    #[test]
    fn the_entries_are_the_drafts_and_the_recent_ones_the_open_file_and_missing_ones_left_out() {
        let dir = folder("entries");
        let (a, b, open, gone) = (
            dir.join("a.md"),
            dir.join("b.csv"),
            dir.join("open.md"),
            dir.join("gone.md"),
        );
        for file in [&a, &b, &open] {
            fs::write(file, "x").unwrap();
        }
        let notes = dir.join("drafts");
        let (older, newer) = (notes.join("Untitled.md"), notes.join("Untitled 2.md"));
        let state = State {
            recent: vec![
                open.clone(),
                gone.clone(),
                a.clone(),
                dir.clone(),
                b.clone(),
            ],
            ..State::default()
        };
        let drafts = vec![
            (newer.clone(), UNIX_EPOCH + Duration::from_secs(20)),
            (older.clone(), UNIX_EPOCH + Duration::from_secs(10)),
        ];
        let (drafts, recent) = start::listed(drafts, &state, &reading(&open));
        let entries = entries(drafts, recent);
        let picks: Vec<(Section, &Pick)> = entries.iter().map(|e| (e.section, &e.pick)).collect();
        let draft = |p: &Path, at| {
            Pick::Open(Row {
                at: Some(at),
                ..row(p, true)
            })
        };
        assert_eq!(picks.len(), 9);
        assert_eq!(
            picks[..2].to_vec(),
            vec![
                (Section::Drafts, &draft(&newer, 20)),
                (Section::Drafts, &draft(&older, 10)),
            ]
        );
        assert_eq!(entries[0].label, "Untitled 2");
        assert_eq!(entries[0].detail.as_deref(), Some("draft, not saved"));
        assert_eq!(
            picks[2..5].to_vec(),
            vec![
                (Section::Recent, &Pick::Open(row(&a, false))),
                (Section::Recent, &Pick::Open(row(&dir, false))),
                (Section::Recent, &Pick::Open(row(&b, false))),
            ]
        );
        assert_eq!(entries[3].glyph, Icon::Folder);
        assert_eq!(
            picks[5..].to_vec(),
            vec![
                (Section::Actions, &Pick::New),
                (Section::Actions, &Pick::Choose(false)),
                (Section::Actions, &Pick::Choose(true)),
                (Section::Actions, &Pick::Settings),
            ]
        );
        assert_eq!(entries[5].note.as_deref(), Some("Ctrl-n"));
        assert_eq!(entries[6].note, None);
        assert_eq!(entries[8].note.as_deref(), Some("Ctrl-,"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_lists_read_off_the_main_thread_are_those_read_on_it_before() {
        let dir = folder("off-main");
        let (a, b, open) = (dir.join("a.md"), dir.join("b.md"), dir.join("open.md"));
        for file in [&a, &b, &open] {
            fs::write(file, "x").unwrap();
        }
        let mut state = State::default();
        for path in [&b, &dir.join("gone.md"), &open, &a] {
            state.opened(path);
        }
        state.set_position(&a, (3, 0.5));
        let drafts = vec![(dir.join("drafts/Untitled.md"), UNIX_EPOCH)];
        let taken = start::recent_of(&state);
        assert!(taken.positions.is_empty(), "only what the lists need");
        // Read on another thread, as the background executor does.
        let read = {
            let (drafts, open) = (drafts.clone(), open.clone());
            std::thread::spawn(move || start::listed(drafts, &taken, &reading(&open)))
                .join()
                .unwrap()
        };
        assert_eq!(read, start::listed(drafts, &state, &reading(&open)));
        let paths: Vec<&PathBuf> = read.1.iter().map(|r| &r.path).collect();
        assert_eq!(
            paths,
            [&a, &b],
            "the order kept, the open and missing ones left out"
        );
        assert!(read.1.iter().all(|r| r.at.is_some()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_menu_opens_with_what_opens_something_else_before_any_read_then_the_last_lists_read() {
        let mut listed = Listed::default();
        let nothing = Shown::default();
        assert_eq!(listed.meanwhile(&nothing), None);
        let (drafts, recent) = listed.meanwhile(&nothing).unwrap_or_default();
        let picks: Vec<Pick> = entries(drafts, recent)
            .into_iter()
            .map(|e| e.pick)
            .collect();
        assert_eq!(
            picks,
            [
                Pick::New,
                Pick::Choose(false),
                Pick::Choose(true),
                Pick::Settings
            ]
        );

        let (draft, a, b) = (
            row(Path::new("/d/Untitled.md"), true),
            row(Path::new("/notes/a.md"), false),
            row(Path::new("/notes/b.md"), false),
        );
        let read = (vec![draft.clone()], vec![a.clone(), b.clone()]);
        let n = listed.ask();
        assert!(listed.offer(n, &read));
        assert_eq!(listed.meanwhile(&nothing), Some(read));
        // The file and the folder shown now are left out of the lists last read, as a read leaves
        // them out.
        assert_eq!(
            listed.meanwhile(&reading(&a.path)),
            Some((vec![draft.clone()], vec![b.clone()]))
        );
        let folder = Shown {
            file: None,
            folder: Some(b.path.clone()),
        };
        assert_eq!(
            listed.meanwhile(&folder),
            Some((vec![draft.clone()], vec![a.clone()]))
        );
        // A draft thrown away is not offered meanwhile.
        listed.forget(&draft.path);
        assert_eq!(listed.meanwhile(&nothing), Some((vec![], vec![a, b])));
    }

    #[test]
    fn the_menu_opens_without_waiting_for_the_reads() {
        // The read held as a slow disk would hold it: the lists shown meanwhile are had at once,
        // then the read's land.
        let mut listed = Listed::default();
        let before = (vec![], vec![row(Path::new("/notes/old.md"), false)]);
        let n = listed.ask();
        listed.offer(n, &before);
        let (release, held) = std::sync::mpsc::channel::<()>();
        let reading = std::thread::spawn(move || {
            held.recv().unwrap();
            (vec![], vec![row(Path::new("/notes/new.md"), false)])
        });
        let n = listed.ask();
        let nothing = Shown::default();
        let shown = entries(Vec::new(), listed.meanwhile(&nothing).unwrap().1);
        assert_eq!(shown.len(), 5);
        assert_eq!(shown[0].label, "old.md");
        assert!(!reading.is_finished(), "opened while the read is held");
        release.send(()).unwrap();
        let read = reading.join().unwrap();
        assert!(listed.offer(n, &read));
        assert_eq!(listed.meanwhile(&nothing), Some(read));
    }

    #[test]
    fn the_menu_and_the_start_page_read_the_disk_only_off_the_main_thread() {
        // Without a window, a guard on the source: the drafts are listed and the recent ones
        // checked only in `start::listed`, which runs only on the background executor.
        let code = |source: &'static str| {
            source
                .split_once("#[cfg(test)]")
                .expect("the tests' module")
                .0
        };
        let (menu, page) = (
            code(include_str!("open_menu.rs")),
            code(include_str!("start.rs")),
        );
        let lines = |code: &'static str, word: &str| -> Vec<&'static str> {
            code.lines()
                .filter(|line| line.contains(word) && !line.trim_start().starts_with("//"))
                .map(str::trim)
                .collect()
        };
        for word in ["drafts::", ".exists()", "listed(", "State"] {
            assert_eq!(lines(menu, word), Vec::<&str>::new(), "{word}");
        }
        assert_eq!(
            lines(page, "drafts::list("),
            [".spawn(async move { listed(drafts::list(), &recent, &open) });"]
        );
        assert_eq!(
            lines(page, ".exists()"),
            [".filter(|p| other(p) && p.exists())"]
        );
    }

    #[test]
    fn a_read_that_lands_after_a_later_one_is_let_go() {
        let mut listed = Listed::default();
        let (older, later) = (listed.ask(), listed.ask());
        let new = (vec![], vec![row(Path::new("/notes/new.md"), false)]);
        let old = (vec![], vec![row(Path::new("/notes/old.md"), false)]);
        assert!(listed.offer(later, &new));
        assert!(!listed.offer(older, &old));
        assert_eq!(listed.meanwhile(&Shown::default()), Some(new));
    }

    #[test]
    fn the_lists_read_keep_the_entry_the_keys_moved_to() {
        let at = |r: Row, at| Row { at: Some(at), ..r };
        let draft = row(Path::new("/d/Untitled.md"), true);
        let (a, b) = (
            row(Path::new("/notes/a.md"), false),
            row(Path::new("/notes/b.md"), false),
        );
        let other = row(Path::new("/d/Untitled 2.md"), true);
        let read = entries(
            vec![at(other, 30), at(draft.clone(), 20)],
            vec![a.clone(), b.clone()],
        );
        let again = |chosen: Option<Pick>| {
            start::reselected(chosen.map(|p| p.same()), read.iter().map(|e| e.pick.same()))
        };
        // Not moved: the top, where the menu opens.
        assert_eq!(again(None), 0);
        // Moved to the chooser among the entries shown before any read: still on it.
        assert_eq!(
            read[again(Some(Pick::Choose(false)))].pick,
            Pick::Choose(false)
        );
        // A draft written since is the same entry.
        assert_eq!(again(Some(Pick::Open(at(draft, 10)))), 1);
        assert_eq!(again(Some(Pick::Open(b))), 3);
        // Gone: the top.
        assert_eq!(
            again(Some(Pick::Open(row(Path::new("/gone.md"), false)))),
            0
        );
    }

    #[test]
    fn the_keys_move_the_selection_and_stop_at_either_end() {
        let menu = entries(Vec::new(), vec![row(Path::new("/notes/a.md"), false)]);
        let len = menu.len();
        assert_eq!(len, 5);
        assert_eq!(moved(0, len, false), 0);
        let mut selected = 0;
        for _ in 0..2 {
            selected = moved(selected, len, true);
        }
        // Enter chooses the entry selected: two down from the recent file, the chooser.
        assert_eq!(menu[selected].pick, Pick::Choose(false));
        selected = moved(selected, len, true);
        assert_eq!(moved(selected, len, true), len - 1);
        assert_eq!(moved(selected, len, false), 2);
        assert_eq!(moved(0, 0, true), 0);
    }

    #[test]
    fn the_start_page_lists_the_open_file_too() {
        let dir = folder("start");
        let file = dir.join("a.md");
        fs::write(&file, "x").unwrap();
        let state = State {
            recent: vec![file.clone()],
            ..State::default()
        };
        let recent = |open: &Shown| start::listed(Vec::new(), &state, open).1.len();
        assert_eq!(recent(&Shown::default()), 1);
        assert_eq!(recent(&reading(&file)), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_folder_shown_is_left_out_of_the_recent_ones_and_the_others_stay() {
        let dir = folder("folder-shown");
        let (shown, other) = (dir.join("shown"), dir.join("other"));
        let (page, inside) = (shown.join("README.md"), shown.join("plan.md"));
        for folder in [&shown, &other] {
            fs::create_dir(folder).unwrap();
        }
        for file in [&page, &inside] {
            fs::write(file, "x").unwrap();
        }
        let state = State {
            recent: vec![shown.clone(), page.clone(), inside.clone(), other.clone()],
            ..State::default()
        };
        let recent = |file: Option<&PathBuf>| -> Vec<PathBuf> {
            let open = Shown {
                file: file.cloned(),
                folder: Some(shown.clone()),
            };
            let (_, recent) = start::listed(Vec::new(), &state, &open);
            recent.into_iter().map(|row| row.path).collect()
        };
        // No file read in it: what it holds stays listed.
        assert_eq!(recent(None), [page.clone(), inside.clone(), other.clone()]);
        // Its page read: both are shown.
        assert_eq!(recent(Some(&page)), [inside.clone(), other.clone()]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_draft_shown_is_left_out_of_the_drafts() {
        let (shown, other) = (
            PathBuf::from("/d/Untitled.md"),
            PathBuf::from("/d/Untitled 2.md"),
        );
        let drafts = vec![(other.clone(), UNIX_EPOCH), (shown.clone(), UNIX_EPOCH)];
        let (drafts, _) = start::listed(drafts, &State::default(), &reading(&shown));
        assert_eq!(drafts.iter().map(|r| &r.path).collect::<Vec<_>>(), [&other]);
    }

    #[test]
    fn an_entry_chosen_asks_what_the_start_page_asks() {
        let path = PathBuf::from("/notes/a.md");
        let recent = row(&path, false);
        // The start page's row, clicked or opened by Enter, asks this.
        assert_eq!(
            Pick::Open(recent.clone()).event(),
            Some(StartEvent::Open(path.clone()))
        );
        assert_eq!(Pick::Open(recent.clone()).event(), Some(recent.event()));
        let draft = row(&path, true);
        assert_eq!(Pick::Open(draft).event(), Some(StartEvent::Open(path)));
        assert_eq!(Pick::New.event(), Some(StartEvent::New));
        assert_eq!(Pick::Settings.event(), Some(StartEvent::Settings));
        // The chooser asks once a path is chosen, through the start page's own.
        assert_eq!(Pick::Choose(false).event(), None);
        assert_eq!(Pick::Choose(true).event(), None);
    }

    /// What can hold the keys: the reader's page, the folder's tree, a block being edited, the
    /// menu.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Focus {
        Page,
        Tree,
        Block,
        Menu,
    }

    /// The window around the menu as GPUI runs it: a mouse down gives the focus to the element
    /// that tracks it before the click is heard, the menu closes as `OpenMenu::close` does, and
    /// a block being edited ends when it loses the focus, giving it to the page
    /// (`Reader::finish_editing`).
    struct Screen {
        focused: Option<Focus>,
        editing: bool,
        menu: Keys<Focus>,
    }

    impl Screen {
        fn with(focused: Focus) -> Self {
            Self {
                focused: Some(focused),
                editing: focused == Focus::Block,
                menu: Keys::default(),
            }
        }

        /// The edit ends: the page takes the keys.
        fn finish_editing(&mut self) {
            if std::mem::take(&mut self.editing) {
                self.shortcut(Focus::Page);
            }
        }

        /// The next frame: a block that lost the focus hears it then.
        fn frame(&mut self) {
            if self.editing && self.focused != Some(Focus::Block) {
                self.finish_editing();
            }
        }

        fn close(&mut self) {
            let holds = self.focused == Some(Focus::Menu);
            if let Some(back) = self.menu.close(holds, &Focus::Page) {
                self.focused = Some(back);
            }
        }

        /// A click on the "Open" button: its mouse down, then the click that toggles the menu.
        fn click_button(&mut self) {
            if self.menu.tracks() {
                self.focused = Some(Focus::Menu);
            }
            match self.menu.is_open() {
                true => self.close(),
                false => {
                    // `OpenMenu::open`'s `settle`.
                    self.finish_editing();
                    self.menu.open(self.focused, &Focus::Menu);
                    self.focused = Some(Focus::Menu);
                }
            }
            self.frame();
        }

        /// A shortcut that gives the focus to `to` (`Ctrl-l`, `Ctrl-h`): the menu hears that
        /// the focus left it.
        fn shortcut(&mut self, to: Focus) {
            let left = self.focused == Some(Focus::Menu);
            self.focused = Some(to);
            if left {
                self.close();
            }
        }

        /// The menu opened by a click while `focused` holds the keys, then `then` done: what
        /// holds the keys after, and whether the menu is still open.
        fn opened_then(focused: Focus, then: impl FnOnce(&mut Self)) -> (Option<Focus>, bool) {
            let mut screen = Self::with(focused);
            screen.click_button();
            screen.frame();
            assert!(screen.menu.is_open());
            assert_eq!(screen.focused, Some(Focus::Menu));
            then(&mut screen);
            (screen.focused, screen.menu.is_open())
        }
    }

    #[test]
    fn the_menu_closed_without_a_choice_gives_the_keys_back() {
        // `Escape` (the menu's `Dismiss`), a click outside (on the backdrop the open list draws
        // over the window, which takes no focus) and the file chooser picked then cancelled (the
        // menu closes before the chooser shows, which asks nothing once cancelled) all close the
        // menu with the focus still on it: the reader holds the keys again, `j` scrolls.
        for before in [Focus::Page, Focus::Tree] {
            assert_eq!(
                Screen::opened_then(before, Screen::close),
                (Some(before), false)
            );
        }
    }

    #[test]
    fn the_menu_closed_by_its_button_gives_the_keys_back() {
        for before in [Focus::Page, Focus::Tree] {
            assert_eq!(
                Screen::opened_then(before, Screen::click_button),
                (Some(before), false)
            );
        }
    }

    #[test]
    fn the_menu_opened_while_a_block_is_edited_stays_open_and_gives_the_page_the_keys() {
        // The block's edit ends as the menu opens, not a frame later, when its end would take
        // the focus from the menu and close it.
        assert_eq!(
            Screen::opened_then(Focus::Block, Screen::close),
            (Some(Focus::Page), false)
        );
    }

    #[test]
    fn a_shortcut_that_takes_the_focus_closes_the_menu_and_keeps_the_focus_it_gave() {
        // `Ctrl-l` to the reader, `Ctrl-h` to the tree, from either.
        for before in [Focus::Page, Focus::Tree] {
            for to in [Focus::Page, Focus::Tree] {
                assert_eq!(
                    Screen::opened_then(before, |s| s.shortcut(to)),
                    (Some(to), false)
                );
            }
        }
    }

    #[test]
    fn the_menus_element_tracks_the_focus_only_while_the_menu_is_open() {
        // Without a window to click in, a guard on the source: the menu's element tracked
        // whether it is open or not would take the focus on the mouse down that opens it, and
        // the keys would go back to the closed menu (#60).
        let source = include_str!("open_menu.rs");
        let (code, _) = source
            .split_once("#[cfg(test)]")
            .expect("the tests' module");
        let tracked: Vec<&str> = code
            .lines()
            .filter(|line| line.contains("track_focus("))
            .map(str::trim)
            .collect();
        assert_eq!(
            tracked,
            [".when(self.keys.tracks(), |d| d.track_focus(&self.focus))"]
        );
    }

    #[test]
    fn the_menus_own_focus_is_never_what_held_the_keys_before() {
        let mut keys = Keys::default();
        keys.open(Some(Focus::Menu), &Focus::Menu);
        assert_eq!(keys.close(true, &Focus::Page), Some(Focus::Page));
        keys.open(None, &Focus::Menu);
        assert_eq!(keys.close(true, &Focus::Page), Some(Focus::Page));
        // Closed already, or the focus gone elsewhere: nothing is given back.
        assert_eq!(keys.close(true, &Focus::Page), None);
        keys.open(Some(Focus::Tree), &Focus::Menu);
        assert_eq!(keys.close(false, &Focus::Page), None);
        assert!(!keys.is_open());
        assert!(!keys.tracks());
    }
}
