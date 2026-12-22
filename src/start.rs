//! What the window shows with nothing open: the drafts kept, the files and folders read last, a
//! blank note, and a way to open another file through the desktop's file chooser.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::kit::list_option;
use crate::picker::shown;
use crate::render::hex;
use crate::state::State;
use crate::windows::Shown;
use crate::workspace::DiscardDraft;
use crate::{drafts, formats, icons};
use gpui_design_system::color::mix;
use gpui_design_system::theme::target_palette;
use gpui_design_system::{Button, Icon, Palette, Type, enter, icon, palette, selectable, space};

actions!(start, [Next, Previous, Open, New]);

pub fn bind_keys(cx: &mut App) {
    let at = Some("Start");
    cx.bind_keys([
        KeyBinding::new("j", Next, at),
        KeyBinding::new("down", Next, at),
        KeyBinding::new("k", Previous, at),
        KeyBinding::new("up", Previous, at),
        KeyBinding::new("enter", Open, at),
        KeyBinding::new("l", Open, at),
        KeyBinding::new("n", New, at),
    ]);
}

/// The most recent ones listed: the page stays a glance.
const SHOWN: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum StartEvent {
    Open(PathBuf),
    /// A blank note.
    New,
    /// The draft asked to be thrown away, once confirmed.
    Discard(PathBuf),
    /// The settings page, which the bar's menu opens.
    Settings,
}

impl EventEmitter<StartEvent> for Start {}

/// A line of the page, or of the bar's open menu: a draft, or a file or folder read.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub path: PathBuf,
    /// When it was last written (a draft) or opened, in seconds since the epoch.
    pub at: Option<u64>,
    pub draft: bool,
}

impl Row {
    /// What it is called: a draft by its title, a file or folder by its last name.
    pub fn name(&self) -> String {
        match self.draft {
            true => drafts::title(&self.path),
            false => self
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.path.display().to_string()),
        }
    }

    /// Where it is. A draft is in Rature's own folder: it is said to be a draft, not where it is.
    pub fn place(&self) -> String {
        match self.draft {
            true => "draft, not saved".to_string(),
            false => self.path.parent().map(shown).unwrap_or_default(),
        }
    }

    /// How long ago it was written or opened, in the fewest characters.
    pub fn ago(&self) -> String {
        self.at.map(ago).unwrap_or_default()
    }

    /// What choosing it asks of the window.
    pub fn event(&self) -> StartEvent {
        StartEvent::Open(self.path.clone())
    }
}

/// The drafts, then the files and folders read last: what the start page and the open menu list.
pub type Lists = (Vec<Row>, Vec<Row>);

/// The drafts kept, the latest first, and the files and folders read last that are still there,
/// as many as the start page lists; `open`, the file and the folder shown now, is left out of both.
/// It reads the disk: never on the main thread ([`read_again`]).
pub fn listed(
    drafts: Vec<(PathBuf, SystemTime)>,
    state: &State,
    open: &Shown,
) -> (Vec<Row>, Vec<Row>) {
    let other = |p: &Path| !open.holds(p);
    let drafts = drafts
        .into_iter()
        .filter(|(path, _)| other(path))
        .map(|(path, written)| Row {
            path,
            at: written.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs()),
            draft: true,
        })
        .collect();
    let recent = state
        .recent
        .iter()
        .filter(|p| other(p) && p.exists())
        .take(SHOWN)
        .map(|p| Row {
            path: p.clone(),
            at: state.opened_at.get(p).copied(),
            draft: false,
        })
        .collect();
    (drafts, recent)
}

/// What [`listed`] needs of the state: the recent ones and when each was opened, a few dozen
/// paths, taken on the main thread to be read off it.
pub fn recent_of(state: &State) -> State {
    State {
        recent: state.recent.clone(),
        opened_at: state
            .recent
            .iter()
            .filter_map(|p| state.opened_at.get(p).map(|at| (p.clone(), *at)))
            .collect(),
        ..State::default()
    }
}

/// The lists last read, by the start page or the open menu, shown while they are read again, and
/// the reads asked, numbered: a read that lands after a later one is let go.
#[derive(Default)]
pub struct Listed {
    asked: u64,
    /// The read the lists are from; 0 before any.
    kept: u64,
    drafts: Vec<Row>,
    recent: Vec<Row>,
}

impl Global for Listed {}

impl Listed {
    /// A new read asked: its number.
    pub fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    /// The lists of read `n`, kept unless a later read's already are. True when kept.
    pub fn offer(&mut self, n: u64, (drafts, recent): &Lists) -> bool {
        if n <= self.kept {
            return false;
        }
        self.kept = n;
        self.drafts = drafts.clone();
        self.recent = recent.clone();
        true
    }

    /// The lists last read, `open` left out of them, to show while they are read again; none
    /// before any read.
    pub fn meanwhile(&self, open: &Shown) -> Option<Lists> {
        let other = |rows: &[Row]| -> Vec<Row> {
            rows.iter()
                .filter(|row| !open.holds(&row.path))
                .cloned()
                .collect()
        };
        (self.kept > 0).then(|| (other(&self.drafts), other(&self.recent)))
    }

    /// `path` is gone (a draft thrown away): it is no longer shown meanwhile.
    pub fn forget(&mut self, path: &Path) {
        self.drafts.retain(|row| row.path != path);
        self.recent.retain(|row| row.path != path);
    }
}

/// Reads the lists again off the main thread, `open` left out of them: the drafts' folder and the
/// recent ones can be on a slow disk, and the window never waits for them. Gives the lists last
/// read, to show meanwhile (none before any read), and the read's task: once read, `then` puts the
/// new lists in place, unless `T` is gone. Dropping the task lets its read go: an owner that keeps
/// only its latest read's never has an older one land over it.
pub fn read_again<T: 'static>(
    open: Shown,
    cx: &mut Context<T>,
    then: impl FnOnce(&mut T, Lists, &mut Context<T>) + 'static,
) -> (Option<Lists>, Task<()>) {
    let recent = recent_of(cx.global::<State>());
    let last = cx.default_global::<Listed>();
    let meanwhile = last.meanwhile(&open);
    let n = last.ask();
    let read = cx
        .background_executor()
        .spawn(async move { listed(drafts::list(), &recent, &open) });
    let task = cx.spawn(async move |this, cx| {
        let lists = read.await;
        this.update(cx, |this, cx| {
            cx.default_global::<Listed>().offer(n, &lists);
            then(this, lists, cx);
        })
        .ok();
    });
    (meanwhile, task)
}

/// Where the selection goes once the lists are read again: on what the keys moved to (`chosen`)
/// if it is still listed, at the top otherwise, where a list opens.
pub fn reselected<T: PartialEq>(chosen: Option<T>, listed: impl IntoIterator<Item = T>) -> usize {
    chosen
        .and_then(|chosen| listed.into_iter().position(|item| item == chosen))
        .unwrap_or(0)
}

/// The desktop's file chooser (the XDG portal), for a file or for a folder: it cannot offer both
/// at once. What is chosen is asked to be opened, as a row of the start page is.
pub fn choose<T: EventEmitter<StartEvent>>(directories: bool, cx: &mut Context<T>) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: !directories,
        directories,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |this, cx| {
        if let Ok(Ok(Some(paths))) = chosen.await
            && let Some(path) = paths.into_iter().next()
        {
            this.update(cx, |_, cx| cx.emit(StartEvent::Open(path)))
                .ok();
        }
    })
    .detach();
}

pub struct Start {
    /// The drafts, the latest first, then the files and folders read last.
    rows: Vec<Row>,
    drafts: usize,
    selected: usize,
    /// Whether the keys moved the selection since the page showed: the lists read again keep it
    /// on the same row then.
    moved: bool,
    /// Whether the rows are a read's: before, an empty list says nothing.
    read: bool,
    /// The lists being read; dropped with the page.
    _reading: Task<()>,
    focus: FocusHandle,
    /// Rature's mark in the colours of the theme it was drawn for.
    logo: Option<(Palette, Arc<Image>)>,
}

impl Start {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // Nothing is shown behind the page: it lists them all.
        let shown = Shown::default();
        let (meanwhile, reading) = read_again(shown, cx, |this: &mut Self, lists, cx| {
            this.show(lists);
            this.read = true;
            cx.notify();
        });
        let mut start = Self {
            rows: Vec::new(),
            drafts: 0,
            selected: 0,
            moved: false,
            read: meanwhile.is_some(),
            _reading: reading,
            focus: cx.focus_handle(),
            logo: None,
        };
        start.show(meanwhile.unwrap_or_default());
        start
    }

    fn show(&mut self, (drafts, recent): Lists) {
        let chosen = match self.moved {
            true => self.rows.get(self.selected).map(|row| row.path.clone()),
            false => None,
        };
        self.drafts = drafts.len();
        self.rows = drafts;
        self.rows.extend(recent);
        self.selected = reselected(chosen.as_ref(), self.rows.iter().map(|row| &row.path));
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected + 1 < self.rows.len() {
            self.selected += 1;
            self.moved = true;
            cx.notify();
        }
    }

    fn previous(&mut self, _: &Previous, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.selected.saturating_sub(1);
        self.moved = true;
        cx.notify();
    }

    fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(self.selected) {
            cx.emit(row.event());
        }
    }

    fn new_note(&mut self, _: &New, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(StartEvent::New);
    }

    /// The draft selected, asked to be thrown away.
    fn discard(&mut self, _: &DiscardDraft, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(self.selected).filter(|row| row.draft) {
            cx.emit(StartEvent::Discard(row.path.clone()));
        }
    }

    fn logo(&mut self, p: Palette) -> Arc<Image> {
        match &self.logo {
            Some((drawn, image)) if *drawn == p => image.clone(),
            _ => {
                let svg = logo_svg(&p).into_bytes();
                let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg));
                self.logo = Some((p, image.clone()));
                image
            }
        }
    }

    fn row(&self, ix: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let path = row.path.as_path();
        let p = palette(cx);
        let chosen = ix == self.selected;
        let target = path.to_path_buf();
        let (name, place) = (row.name(), row.place());
        let discard = row.draft.then(|| {
            let doomed = target.clone();
            Button::icon(
                ("discard-draft", ix),
                icons::DISCARD,
                "Discard the draft  Shift-Delete",
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(StartEvent::Discard(doomed.clone()))
            }))
        });
        let element = div().id(("recent", ix));
        let element = list_option(element, name.clone(), place.clone(), chosen)
            .flex()
            .items_center()
            .gap(space::MD)
            .h(px(40.))
            .px(space::MD)
            .rounded(px(8.))
            .cursor_pointer()
            .child(
                icon(formats::icon(path))
                    .size(px(16.))
                    .text_color(if chosen { p.text } else { p.mute }),
            )
            // A name too long for the row is cut, once its place has given it all its room.
            .child(
                div()
                    .debug_selector(|| format!("start-name-{ix}"))
                    .min_w_0()
                    .truncate()
                    .ui_text()
                    .medium()
                    .text_color(p.text)
                    .child(name),
            )
            .child(
                div()
                    .debug_selector(|| format!("start-place-{ix}"))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .mono(11.5)
                    .text_color(p.faint)
                    .child(place),
            )
            .child(
                div()
                    .debug_selector(|| format!("start-ago-{ix}"))
                    .flex_none()
                    .mono(11.5)
                    .text_color(p.faint)
                    .child(row.ago()),
            )
            .children(discard)
            .on_click({
                let event = row.event();
                cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(event.clone()))
            });
        enter(
            ("recent-enter", ix),
            ix + 1,
            selectable(element, chosen, move |e, hover, chosen| {
                e.bg(mix(p.hover.opacity(hover), p.sel, chosen))
            }),
        )
        .into_any_element()
    }
}

/// How long ago, in the fewest characters: `now`, `5m`, `3h`, `2d`, `6w`.
fn ago(at: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let seconds = now.saturating_sub(at);
    match seconds {
        0..60 => "now".into(),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        86_400..1_209_600 => format!("{}d", seconds / 86_400),
        _ => format!("{}w", seconds / 604_800),
    }
}

/// What Rature is for, under its name.
const TAGLINE: &str = "Read what changed, and fix it where you read it.";

/// Rature's icon, `assets/brand/icon.svg`: its tile and its ink are put in the theme's colours.
const ICON: &str = include_str!("../assets/brand/icon.svg");
const ICON_TILE: &str = r##"<rect width="256" height="256" rx="56" fill="#E0512F"/>"##;
const ICON_INK: &str = "#161412";

/// The mark: the drawing of the icon, in the theme's text colour on a tile of its cards. The ink
/// goes first: a theme's cards may be of the ink's own colour.
fn logo_svg(p: &Palette) -> String {
    let tile = format!(
        r##"<rect x="2" y="2" width="252" height="252" rx="54" fill="{}" stroke="{}" stroke-width="4"/>"##,
        hex(p.card),
        hex(p.line2),
    );
    ICON.replace(ICON_INK, &hex(p.text))
        .replacen(ICON_TILE, &tile, 1)
}

impl Render for Start {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let logo = self.logo(target_palette(cx));
        let this = cx.entity().downgrade();
        let chooser = move |id: &'static str, label: &'static str, glyph, directories: bool| {
            let this = this.clone();
            Button::secondary(id, label)
                .leading(glyph)
                .on_click(move |_, _, cx| {
                    this.update(cx, |_, cx| choose(directories, cx)).ok();
                })
        };
        let listed = self.rows.clone();
        let mut rows: Vec<AnyElement> = listed
            .iter()
            .enumerate()
            .map(|(ix, row)| self.row(ix, row, cx))
            .collect();
        let recent = rows.split_off(self.drafts);
        let drafts = rows;
        let empty = recent.is_empty();
        let heading = |label: &'static str| {
            div()
                .debug_selector(|| label.to_string())
                .px(space::MD)
                .pb(space::SM)
                .mono(11.)
                .medium()
                .text_color(p.faint)
                .child(label)
        };
        let this = cx.entity().downgrade();
        let new_note = Button::secondary("new-note", "New note")
            .leading(icons::NEW_NOTE)
            .on_click(move |_, _, cx| {
                this.update(cx, |_, cx| cx.emit(StartEvent::New)).ok();
            });
        let tall = window.viewport_size().height > px(640.);
        div()
            .key_context("Start")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::new_note))
            .on_action(cx.listener(Self::discard))
            .size_full()
            .flex()
            .justify_center()
            .pt(if tall { px(120.) } else { space::XXL })
            .bg(p.bg)
            .child(
                div()
                    .w(px(600.))
                    .max_w_full()
                    .px(space::LG)
                    .flex()
                    .flex_col()
                    .child(enter(
                        "brand",
                        0,
                        div()
                            .flex()
                            .items_center()
                            .gap(space::LG)
                            .px(space::MD)
                            .pb(space::XXL)
                            .child(img(logo).size(px(52.)).flex_none())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .debug_selector(|| "start-title".to_string())
                                            .ui_text()
                                            .semibold()
                                            .text_size(px(26.))
                                            .line_height(px(32.))
                                            .text_color(p.text)
                                            .child("Rature"),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(|| "start-tagline".to_string())
                                            .ui_text()
                                            .text_color(p.mute)
                                            .child(TAGLINE),
                                    ),
                            ),
                    ))
                    .when(!drafts.is_empty(), |d| {
                        d.child(heading("DRAFTS"))
                            .children(drafts)
                            .child(div().h(space::XL))
                    })
                    // Before the lists are read, nothing is said of what was read.
                    .when(self.read || !empty, |d| {
                        d.child(heading(if empty { "NOTHING READ YET" } else { "RECENT" }))
                    })
                    .children(recent)
                    .child(enter(
                        "choosers",
                        listed.len() + 1,
                        // The keys' help goes under the buttons when both do not fit.
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(space::SM)
                            .pt(space::XL)
                            .px(space::MD)
                            .child(new_note)
                            .child(chooser("open-file", "Open file", Icon::File, false))
                            .child(chooser("open-folder", "Open folder", Icon::Folder, true))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .max_w_full()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(space::SM)
                                    .child(key_hint("Ctrl-n", "new note", &p))
                                    .child(key_hint("f", "type a path", &p)),
                            ),
                    )),
            )
    }
}

/// A key in a small frame and what it does: `[f] type a path`.
pub fn key_hint(key: &'static str, what: &'static str, p: &Palette) -> impl IntoElement {
    div()
        .debug_selector(|| format!("hint-{what}"))
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .px(px(6.))
                .h(px(20.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .border_1()
                .border_color(p.line2)
                .bg(p.card)
                .mono(11.)
                .text_color(p.mute)
                .child(key),
        )
        .child(
            div()
                .ui_text()
                .text_size(px(12.5))
                .text_color(p.faint)
                .child(what),
        )
}

#[cfg(test)]
mod tests {
    use super::{ICON, ICON_INK, ICON_TILE, Row, Start};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, Pixels, Task, TestAppContext, VisualTestContext, px, size};
    use std::path::PathBuf;

    /// The window of the README's capture.
    const CAPTURED: f32 = 640.;
    /// Rature asks the desktop for no minimum width: this one, narrower than any window of use,
    /// stands for it.
    const NARROWEST: f32 = 240.;

    const LONG: &str = "observations of the weather station over the last ten years, corrected.md";

    /// The page alone in its window, its lists given: a draft and a file of a long name, and a
    /// file of a short one.
    fn page(cx: &mut TestAppContext) -> &mut VisualTestContext {
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(true);
        });
        let row = |path: String, draft| Row {
            path: PathBuf::from(path),
            at: Some(0),
            draft,
        };
        let rows = vec![
            row(format!("/drafts/{LONG}"), true),
            row(format!("/station/{LONG}"), false),
            row("/station/plan.md".to_string(), false),
        ];
        let (_, cx) = cx.add_window_view(|_, cx| Start {
            rows,
            drafts: 1,
            selected: 0,
            moved: false,
            read: true,
            _reading: Task::ready(()),
            focus: cx.focus_handle(),
            logo: None,
        });
        cx
    }

    /// Gives the window that width and draws it: the list's bounds, its rows' own.
    fn list_at(width: f32, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        cx.simulate_resize(size(px(width), px(900.)));
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            let list = window.find(("recent-enter", 0usize)).bounds();
            assert!(list.left() >= px(0.) && list.right() <= px(width));
            list
        })
    }

    fn drawn(name: &'static str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        cx.debug_bounds(name).expect(name)
    }

    fn assert_inside(name: &str, bounds: Bounds<Pixels>, list: Bounds<Pixels>, width: f32) {
        assert!(
            bounds.left() >= list.left() && bounds.right() <= list.right(),
            "{name} at {width}: {bounds:?} out of {list:?}"
        );
    }

    /// The keys' help is inside the list, and whole: as wide as in a window with room to spare.
    fn assert_help_fits(width: f32, cx: &mut VisualTestContext) {
        for name in ["hint-new note", "hint-type a path"] {
            list_at(1180., cx);
            let whole = drawn(name, cx).size.width;
            let list = list_at(width, cx);
            let help = drawn(name, cx);
            assert_inside(name, help, list, width);
            assert_eq!(help.size.width, whole, "{name} at {width}");
        }
    }

    /// Every other line is inside the list, what ends a row included.
    fn assert_lines_fit(width: f32, cx: &mut VisualTestContext) {
        let list = list_at(width, cx);
        for name in [
            "start-title",
            "start-tagline",
            "DRAFTS",
            "RECENT",
            "start-name-0",
            "start-place-0",
            "start-ago-0",
            "start-name-1",
            "start-place-1",
            "start-ago-1",
            "start-name-2",
            "start-place-2",
            "start-ago-2",
        ] {
            assert_inside(name, drawn(name, cx), list, width);
        }
        cx.update(|window, _| {
            for id in ["new-note", "open-file", "open-folder"] {
                assert_inside(id, window.find(id).bounds(), list, width);
            }
            let discard = window.find(("discard-draft", 0usize)).bounds();
            assert_inside("discard-draft", discard, list, width);
        });
    }

    #[gpui_kit::test]
    fn the_help_fits_the_list_at_640_px(cx: &mut TestAppContext) {
        assert_help_fits(CAPTURED, page(cx));
    }

    #[gpui_kit::test]
    fn the_help_fits_the_list_in_the_narrowest_window(cx: &mut TestAppContext) {
        assert_help_fits(NARROWEST, page(cx));
    }

    #[gpui_kit::test]
    fn the_other_lines_fit_the_list_at_640_px(cx: &mut TestAppContext) {
        assert_lines_fit(CAPTURED, page(cx));
    }

    #[gpui_kit::test]
    fn the_other_lines_fit_the_list_in_the_narrowest_window(cx: &mut TestAppContext) {
        assert_lines_fit(NARROWEST, page(cx));
    }

    #[gpui_kit::test]
    fn every_line_fits_the_list_at_any_width(cx: &mut TestAppContext) {
        let cx = page(cx);
        for width in (240..=1200).step_by(40) {
            assert_help_fits(width as f32, cx);
            assert_lines_fit(width as f32, cx);
        }
    }

    #[gpui_kit::test]
    fn a_short_name_leaves_its_place_beside_it(cx: &mut TestAppContext) {
        let cx = page(cx);
        list_at(1180., cx);
        let whole = drawn("start-name-2", cx).size.width;
        list_at(CAPTURED, cx);
        assert_eq!(drawn("start-name-2", cx).size.width, whole);
        assert!(drawn("start-place-2", cx).size.width > px(200.));
    }

    #[test]
    fn the_logo_takes_the_icon_in_the_theme_s_colours() {
        assert_eq!(ICON.matches(ICON_TILE).count(), 1);
        assert!(ICON.contains(ICON_INK));
    }
}
