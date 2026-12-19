//! The bar's "Open" menu: with a file open, about what the start page offers, without leaving the
//! file. The drafts kept, the files and folders read last (the file shown left out), a blank note,
//! and the desktop's file chooser; each entry with its key where it has one. Its rows and its
//! chooser are the start page's, and so is what choosing one asks of the window ([`StartEvent`]).

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::start::{self, Row, StartEvent};
use crate::state::State;
use crate::{drafts, formats, icons};
use gpui_design_system::{
    Align, Dropdown, Icon, MenuItem, Type, palette, selectable, space, tipped,
};

actions!(open_menu, [Next, Previous, Choose, Dismiss]);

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
}

impl Pick {
    /// What the window is asked at once: the chooser asks only once a path is chosen.
    pub fn event(&self) -> Option<StartEvent> {
        match self {
            Pick::Open(row) => Some(row.event()),
            Pick::New => Some(StartEvent::New),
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

/// An entry of the menu, worked out when it opens: no disk is looked at while it is drawn.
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
        ])
        .collect()
}

/// The file shown now, if any.
type Shown = Rc<dyn Fn(&App) -> Option<PathBuf>>;

pub struct OpenMenu {
    open: bool,
    entries: Vec<Entry>,
    /// The file shown now, left out of the lists.
    shown: Shown,
    /// The entry the keys move and `Enter` chooses.
    selected: usize,
    /// The menu holds the keys while it is open; what had them gets them back, the page if
    /// nothing had them.
    focus: FocusHandle,
    before: Option<FocusHandle>,
    page: FocusHandle,
}

impl EventEmitter<StartEvent> for OpenMenu {}

impl OpenMenu {
    pub fn new(
        shown: impl Fn(&App) -> Option<PathBuf> + 'static,
        page: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            open: false,
            entries: Vec::new(),
            shown: Rc::new(shown),
            selected: 0,
            focus: cx.focus_handle(),
            before: None,
            page,
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = (self.shown)(cx);
        let (drafts, recent) =
            start::listed(drafts::list(), cx.global::<State>(), shown.as_deref());
        self.entries = entries(drafts, recent);
        self.selected = 0;
        self.open = true;
        self.before = window.focused(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        let back = self.before.take().unwrap_or_else(|| self.page.clone());
        if self.focus.is_focused(window) {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = moved(self.selected, self.entries.len(), true);
        cx.notify();
    }

    fn previous(&mut self, _: &Previous, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = moved(self.selected, self.entries.len(), false);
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
        match self.open {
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
        let dropdown = Dropdown::new("open-menu", "Open")
            .leading(icons::FOLDER_OPEN)
            .align(Align::Start)
            .width(px(380.))
            .open(self.open)
            .items(self.items(cx))
            // The button's click, and a click outside the open list.
            .on_toggle(move |window, cx| {
                this.update(cx, |this, cx| this.toggle(window, cx)).ok();
            });
        let trigger = div().id("open-menu-tip").child(dropdown);
        div()
            .flex_none()
            .when(self.open, |d| d.key_context("OpenMenu"))
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::choose))
            .on_action(cx.listener(Self::dismiss))
            .child(tipped(
                trigger,
                "Open a draft, a recent file, a new note, a file or a folder",
                28.,
                window,
                cx,
            ))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, UNIX_EPOCH};

    // Not the glob: GPUI's own `test` attribute would come with it.
    use super::{Icon, Pick, Row, Section, StartEvent, State, entries, moved, start};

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
        let (drafts, recent) = start::listed(drafts, &state, Some(&open));
        let entries = entries(drafts, recent);
        let picks: Vec<(Section, &Pick)> = entries.iter().map(|e| (e.section, &e.pick)).collect();
        let draft = |p: &Path, at| {
            Pick::Open(Row {
                at: Some(at),
                ..row(p, true)
            })
        };
        assert_eq!(picks.len(), 8);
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
            ]
        );
        assert_eq!(entries[5].note.as_deref(), Some("Ctrl-n"));
        assert_eq!(entries[6].note, None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_keys_move_the_selection_and_stop_at_either_end() {
        let menu = entries(Vec::new(), vec![row(Path::new("/notes/a.md"), false)]);
        let len = menu.len();
        assert_eq!(len, 4);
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
        assert_eq!(start::listed(Vec::new(), &state, None).1.len(), 1);
        assert!(start::listed(Vec::new(), &state, Some(&file)).1.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_draft_shown_is_left_out_of_the_drafts() {
        let (shown, other) = (
            PathBuf::from("/d/Untitled.md"),
            PathBuf::from("/d/Untitled 2.md"),
        );
        let drafts = vec![(other.clone(), UNIX_EPOCH), (shown.clone(), UNIX_EPOCH)];
        let (drafts, _) = start::listed(drafts, &State::default(), Some(&shown));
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
        // The chooser asks once a path is chosen, through the start page's own.
        assert_eq!(Pick::Choose(false).event(), None);
        assert_eq!(Pick::Choose(true).event(), None);
    }
}
