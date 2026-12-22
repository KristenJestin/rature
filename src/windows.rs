//! The windows of the one Rature process. Each shows its own file, tree, history and camera;
//! fonts, themes, caches and the state kept between runs are the process's, shared. A file asked
//! for from outside goes to the window that shows it, brought to the front, else to a new window;
//! closing the last window ends the process.

use std::path::{Path, PathBuf};

use gpui_kit::*;

use crate::instance::Ask;
use crate::state::{self, State};
use crate::workspace::{APP_NAME, Workspace};

/// Where a path asked for goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route<W> {
    /// The window that shows it already, brought to the front.
    Show(W),
    /// A new window.
    New,
}

/// What a window shows: the file it reads, and the folder of its tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    pub file: Option<PathBuf>,
    pub folder: Option<PathBuf>,
}

impl Shown {
    /// Whether `path` is the file read or the folder of the tree; not what that folder holds.
    pub fn holds(&self, path: &Path) -> bool {
        [&self.file, &self.folder]
            .into_iter()
            .any(|shown| shown.as_deref() == Some(path))
    }
}

/// Where `path` goes among `windows`: the window reading it; else, for a folder, the one whose
/// tree it is; else a new window. The first one found, in the order given.
pub fn route<W: Copy>(windows: &[(W, Shown)], path: &Path) -> Route<W> {
    let reading = windows
        .iter()
        .find(|(_, shown)| shown.file.as_deref() == Some(path));
    let listing = || {
        windows
            .iter()
            .find(|(_, shown)| shown.folder.as_deref() == Some(path))
    };
    reading
        .or_else(listing)
        .map_or(Route::New, |(window, _)| Route::Show(*window))
}

/// The windows open, in the order they were opened.
#[derive(Default)]
struct Windows(Vec<(AnyWindowHandle, WeakEntity<Workspace>)>);

impl Global for Windows {}

/// Starts keeping the windows: a window closed leaves the list.
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.on_window_closed(|cx, id| {
        cx.global_mut::<Windows>()
            .0
            .retain(|(window, _)| window.window_id() != id);
    })
    .detach();
}

/// The windows open and their workspaces, those still there.
pub fn all(cx: &App) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
    cx.global::<Windows>()
        .0
        .iter()
        .filter_map(|(window, workspace)| Some((*window, workspace.upgrade()?)))
        .collect()
}

/// The windows open but `this` one.
pub fn others(this: WindowId, cx: &App) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
    all(cx)
        .into_iter()
        .filter(|(window, _)| window.window_id() != this)
        .collect()
}

/// The window but `this` one that shows `path`, if one does. From inside `this` window's
/// workspace, which is not read while it is being updated.
pub fn showing_elsewhere(path: &Path, this: WindowId, cx: &App) -> Option<AnyWindowHandle> {
    showing_among(others(this, cx), path, cx)
}

fn showing_among(
    windows: Vec<(AnyWindowHandle, Entity<Workspace>)>,
    path: &Path,
    cx: &App,
) -> Option<AnyWindowHandle> {
    let shown: Vec<(AnyWindowHandle, Shown)> = windows
        .into_iter()
        .map(|(window, workspace)| (window, workspace.read(cx).shown(cx)))
        .collect();
    match route(&shown, path) {
        Route::Show(window) => Some(window),
        Route::New => None,
    }
}

/// What is done for what another `rature` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan<W> {
    /// The window that shows the file brought to the front; for a canvas's cards, framing them.
    Bring(W, Option<Vec<String>>),
    /// A new window, asked for that.
    Open(Ask),
}

/// Where `ask` goes among `windows`: a file shown already, or cards of a canvas shown, to its
/// window; anything else to a new window.
pub fn plan<W: Copy>(windows: &[(W, Shown)], ask: Ask) -> Plan<W> {
    let (path, ids) = match &ask {
        Ask::Open(path) => (path, None),
        Ask::Show { path, ids } => (path, Some(ids.clone())),
        Ask::Window | Ask::New => return Plan::Open(ask),
    };
    match route(windows, path) {
        Route::Show(window) => Plan::Bring(window, ids),
        Route::New => Plan::Open(ask),
    }
}

/// What another `rature` asks for: a file shown already brings its window to the front, its
/// cards framed when some are asked for; anything else opens a new window.
pub fn ask(ask: Ask, cx: &mut App) {
    let shown: Vec<(AnyWindowHandle, Shown)> = all(cx)
        .into_iter()
        .map(|(window, workspace)| (window, workspace.read(cx).shown(cx)))
        .collect();
    let ask = match plan(&shown, ask.clone()) {
        Plan::Bring(window, ids) => {
            let workspace = all(cx).into_iter().find(|(w, _)| *w == window);
            if let Some((_, workspace)) = workspace
                && activate(window, cx)
            {
                if let Ask::Open(path) | Ask::Show { path, .. } = &ask {
                    let draft = crate::drafts::is_draft(path);
                    asked_again(cx.global_mut::<State>(), path, draft);
                    cx.global::<State>().save();
                }
                if let Some(ids) = ids {
                    let reader = workspace.read(cx).reader().clone();
                    reader.update(cx, |reader, cx| reader.show_cards(ids, cx));
                }
                return;
            }
            // The window went meanwhile: a new one.
            ask
        }
        Plan::Open(ask) => ask,
    };
    open(ask, false, cx, |_| {});
}

/// `path`, shown already, is asked for again from outside: opened at the top, as if opened
/// again, it goes among the recent ones. A draft never does.
fn asked_again(state: &mut State, path: &Path, draft: bool) {
    if !draft {
        state.opened(path);
    }
}

/// Asks the desktop to bring `window` to the front. False when the window is gone. On Wayland
/// the compositor decides: one that prevents focus stealing may only mark it as asking for
/// attention.
pub fn activate(window: AnyWindowHandle, cx: &mut App) -> bool {
    window
        .update(cx, |_, window, _| window.activate_window())
        .is_ok()
}

/// Opens a window that shows what `ask` says; `first`, the one the process starts with, which
/// shows the draft written last when nothing is asked. `made` is given the window first.
pub fn open(
    ask: Ask,
    first: bool,
    cx: &mut App,
    made: impl FnOnce(&mut Window),
) -> Option<(AnyWindowHandle, Entity<Workspace>)> {
    let bounds = Bounds::centered(None, size(px(1180.), px(900.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Its name until something is open: the workspace gives it the others.
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..Default::default()
        }),
        app_id: Some("rature".into()),
        ..Default::default()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        made(window);
        let workspace =
            crate::timing::time("workspace made", || cx.new(|cx| Workspace::new(window, cx)));
        crate::timing::time("workspace opened its path", || {
            workspace.update(cx, |workspace, cx| workspace.launch(ask, first, window, cx))
        });
        let reader = workspace.read(cx).reader().clone();
        window.on_window_should_close(cx, move |_, cx| {
            reader.update(cx, |reader, cx| reader.put_down(cx));
            if keep(cx) {
                cx.quit();
            }
            true
        });
        workspace
    });
    match opened {
        Ok((window, workspace)) => {
            cx.global_mut::<Windows>()
                .0
                .push((window, workspace.downgrade()));
            Some((window, workspace))
        }
        Err(error) => {
            eprintln!("rature: the window cannot open: {error}");
            None
        }
    }
}

/// Closes `window`, whose reader has put down what it showed; the last one ends the process.
pub fn close(window: &mut Window, cx: &mut App) {
    if keep(cx) {
        cx.quit();
    } else {
        window.remove_window();
    }
}

/// Keeps the state as a window closes; once the last one closes, waits until it is written.
/// True for the last window.
fn keep(cx: &mut App) -> bool {
    cx.global::<State>().save();
    let last = all(cx).len() <= 1;
    if last {
        state::flush();
    }
    last
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui_kit's own `test` attribute would come with it.
    use super::{Plan, Route, Shown, asked_again, plan, route};
    use crate::instance::Ask;
    use crate::state::{Opening, State};
    use std::path::{Path, PathBuf};

    fn shown(file: Option<&str>, folder: Option<&str>) -> Shown {
        Shown {
            file: file.map(PathBuf::from),
            folder: folder.map(PathBuf::from),
        }
    }

    #[test]
    fn a_path_shown_goes_to_its_window_and_any_other_to_a_new_one() {
        let windows = [
            (
                1,
                shown(Some("/notes/garden/README.md"), Some("/notes/garden")),
            ),
            (2, shown(Some("/notes/plan.md"), None)),
            (3, shown(None, None)),
        ];
        let to = |path: &str| route(&windows, Path::new(path));
        assert_eq!(to("/notes/plan.md"), Route::Show(2));
        assert_eq!(to("/notes/garden/README.md"), Route::Show(1));
        // A folder goes to the window whose tree it is.
        assert_eq!(to("/notes/garden"), Route::Show(1));
        // A file of that folder not read in it: a window of its own.
        assert_eq!(to("/notes/garden/seeds.md"), Route::New);
        assert_eq!(to("/notes/other.md"), Route::New);
        assert_eq!(to("/notes"), Route::New);
        assert_eq!(route::<u8>(&[], Path::new("/notes/plan.md")), Route::New);
    }

    #[test]
    fn a_window_holds_its_file_and_its_folder_not_what_the_folder_holds() {
        let window = shown(Some("/notes/README.md"), Some("/notes"));
        for (path, held) in [
            ("/notes/README.md", true),
            ("/notes", true),
            ("/notes/plan.md", false),
            ("/", false),
        ] {
            assert_eq!(window.holds(Path::new(path)), held, "{path}");
        }
        assert!(!shown(None, None).holds(Path::new("/notes")));
    }

    #[test]
    fn the_window_reading_a_file_wins_over_a_tree_and_the_first_over_the_next() {
        let windows = [
            (1, shown(Some("/notes/a.md"), Some("/notes/b.md"))),
            (2, shown(Some("/notes/b.md"), None)),
            (3, shown(Some("/notes/a.md"), None)),
        ];
        assert_eq!(route(&windows, Path::new("/notes/b.md")), Route::Show(2));
        assert_eq!(route(&windows, Path::new("/notes/a.md")), Route::Show(1));
    }

    #[test]
    fn cards_to_show_go_to_the_window_of_their_canvas_else_to_a_new_one() {
        let windows = [
            (1, shown(Some("/notes/plan.md"), Some("/notes"))),
            (2, shown(Some("/notes/trip.canvas"), None)),
        ];
        let show = |path: &str| Ask::Show {
            path: path.into(),
            ids: vec!["a".into(), "b".into()],
        };
        // Shown: its window, framing the cards.
        assert_eq!(
            plan(&windows, show("/notes/trip.canvas")),
            Plan::Bring(2, Some(vec!["a".into(), "b".into()]))
        );
        // Not shown: a new window, asked for the canvas framed on them.
        assert_eq!(
            plan(&windows, show("/notes/ideas.canvas")),
            Plan::Open(show("/notes/ideas.canvas"))
        );
        assert_eq!(
            plan(&[] as &[(u8, Shown)], show("/notes/trip.canvas")),
            Plan::Open(show("/notes/trip.canvas"))
        );
        // A file alone brings its window, framing nothing.
        assert_eq!(
            plan(&windows, Ask::Open("/notes/trip.canvas".into())),
            Plan::Bring(2, None)
        );
        assert_eq!(plan(&windows, Ask::New), Plan::Open(Ask::New));
    }

    #[test]
    fn a_file_shown_from_inside_and_asked_for_again_joins_the_recent_ones() {
        let mut state = State::default();
        let file = Path::new("/notes/a.md");
        // Reached from the tree: shown, not recent.
        state.showing(file, Opening::Inside);
        assert!(state.recent.is_empty());
        asked_again(&mut state, file, false);
        assert_eq!(state.recent, [PathBuf::from("/notes/a.md")]);
    }

    #[test]
    fn a_draft_asked_for_again_stays_out_of_the_recent_ones() {
        let mut state = State::default();
        asked_again(&mut state, Path::new("/drafts/Untitled.md"), true);
        assert!(state.recent.is_empty());
    }
}
