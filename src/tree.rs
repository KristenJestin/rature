//! A folder's tree, beside the reader: what `.gitignore` hides is not there, it follows the
//! folder as files come and go, and a dot marks a Markdown file changed since it was last read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use futures::StreamExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use std::f32::consts::FRAC_PI_2;

use crate::formats::{self, is_markdown};
use crate::icons;
use crate::transition::{Highlight, Sight};
use crate::{state, watch};
use gpui_design_system::color::{TEXT_CONTRAST, readable};
use gpui_design_system::listing::{Item, Listing};
use gpui_design_system::rows::turning;
use gpui_design_system::toast::{Toast, toast};
use gpui_design_system::{Icon, Menu, Type, icon, palette, selectable, space};

actions!(tree, [Down, Up, Open, Close, First, Last]);

/// A row's height, which the highlight of the file being read is placed by.
const ROW: f32 = 28.;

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
    ]);
}

pub enum TreeEvent {
    Open(PathBuf),
}

impl EventEmitter<TreeEvent> for Tree {}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    dir: bool,
}

pub struct Tree {
    root: PathBuf,
    children: HashMap<PathBuf, Vec<Entry>>,
    open: HashSet<PathBuf>,
    selected: Option<PathBuf>,
    current: Option<PathBuf>,
    changed: HashSet<PathBuf>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The rows as drawn: a folder's rows rise in as it opens and fold away as it closes.
    list: Listing<(Entry, usize)>,
    /// The background of the file being read, drawn under the rows: it slides from one row to
    /// the next as another file is opened.
    highlight: Highlight<PathBuf>,
    /// The folders shown open, each watched alone: the events, and the worker that adds and
    /// removes the watches off the main thread.
    watch: Option<(watch::Folders, Task<()>, Task<()>)>,
    /// What can be done with the folder itself, from the header: its "⋯" button, or a click on
    /// its name.
    actions: Entity<Menu>,
}

impl Tree {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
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
        let actions = cx.new(|cx| folder_actions(&root, cx));
        let mut tree = Self {
            root: root.clone(),
            children: HashMap::new(),
            open: HashSet::from([root.clone()]),
            selected: None,
            current: None,
            changed: HashSet::new(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            list: Listing::default(),
            highlight: Highlight::default(),
            watch,
            actions,
        };
        tree.load(&root, cx);
        tree.follow_open();
        tree
    }

    /// Watches the folders shown open, and those alone.
    fn follow_open(&mut self) {
        let wanted = shown_folders(&self.root, &self.open, &self.children);
        if let Some((folders, ..)) = &mut self.watch {
            folders.set(wanted);
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn load(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let entries = list(folder);
        let markdown: Vec<PathBuf> = entries
            .iter()
            .filter(|e| !e.dir && is_markdown(&e.path))
            .map(|e| e.path.clone())
            .collect();
        self.children.insert(folder.to_path_buf(), entries);
        self.check(markdown, cx);
    }

    /// Finds, off the main thread, which of `files` changed since they were last read.
    fn check(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        let checked = cx.background_executor().spawn(async move {
            files
                .into_iter()
                .map(|path| {
                    let changed = state::last_read(&path).is_some_and(|old| {
                        std::fs::read_to_string(&path).is_ok_and(|now| now != old)
                    });
                    (path, changed)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let checked = checked.await;
            this.update(cx, |this, cx| {
                for (path, changed) in checked {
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

    /// Something changed under the root: the folders that hold it are listed again.
    fn touched(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut folders = HashSet::new();
        let mut files = Vec::new();
        for path in paths {
            if let Some(parent) = path.parent()
                && self.children.contains_key(parent)
            {
                folders.insert(parent.to_path_buf());
            }
            if is_markdown(&path) {
                files.push(path);
            }
        }
        for folder in folders {
            self.load(&folder, cx);
        }
        self.check(files, cx);
        // An open folder removed is watched no more.
        self.follow_open();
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
                self.load(&f, cx);
            }
            self.open.insert(f);
        }
        self.follow_open();
        self.current = Some(path.to_path_buf());
        self.selected = Some(path.to_path_buf());
        self.show_selected();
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

    fn show_selected(&self) {
        if let Some(row) = self.selected_row(&self.rows()) {
            self.scroll.scroll_to_item(row);
        }
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some((entry, _)) = self.rows().get(row) {
            self.selected = Some(entry.path.clone());
            self.scroll.scroll_to_item(row);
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
                self.load(&path, cx);
                self.open.insert(path);
            }
            self.follow_open();
        } else {
            cx.emit(TreeEvent::Open(path));
        }
        cx.notify();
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
            self.show_selected();
        }
        self.follow_open();
        cx.notify();
    }
}

/// The menu of the folder a tree shows: entries are added here, each its own icon.
fn folder_actions(root: &Path, cx: &mut Context<Menu>) -> Menu {
    let (copied, opened) = (root.to_path_buf(), root.to_path_buf());
    Menu::new("tree-folder-actions", "Folder actions", cx)
        .entry("copy-path", "Copy path", Some(Icon::Copy), move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(path_text(&copied)));
            toast(Toast::success("Path copied"), cx);
        })
        .entry(
            "open-folder",
            "Open folder",
            Some(icons::FOLDER_OPEN),
            move |_, cx| match not_openable(&opened) {
                // The desktop is handed only a folder that is there: what it does with it,
                // `xdg-open` run off the main thread, GPUI does not report.
                None => cx.open_with_system(&opened),
                Some(why) => toast(Toast::failure(why), cx),
            },
        )
}

/// The folder's path as it is copied: whole, as plain text.
fn path_text(folder: &Path) -> String {
    folder.to_string_lossy().into_owned()
}

/// Why `folder` cannot be handed to the desktop, if it cannot.
fn not_openable(folder: &Path) -> Option<String> {
    match std::fs::metadata(folder) {
        Ok(meta) if meta.is_dir() => None,
        Ok(_) => Some(format!("{} is not a folder", folder.display())),
        Err(_) => Some(format!("{} is not there", folder.display())),
    }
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

/// A folder's entries, folders first, as `.gitignore` and hidden files leave them.
fn list(folder: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = ignore::WalkBuilder::new(folder)
        .max_depth(Some(1))
        .hidden(true)
        .git_ignore(true)
        .require_git(false)
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.depth() == 1)
        .map(|e| Entry {
            dir: e.file_type().is_some_and(|t| t.is_dir()),
            path: e.into_path(),
        })
        .collect();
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

impl Tree {
    fn row(
        &self,
        entry: &Entry,
        depth: usize,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let selected = focused && self.selected.as_ref() == Some(&entry.path);
        let current = self.current.as_ref() == Some(&entry.path);
        // The open file in the link colour, made to read on the selection it sits on.
        let open_ink = readable(crate::kit::link(&p), p.sel, TEXT_CONTRAST);
        let changed = self.changed.contains(&entry.path);
        let open = entry.dir && self.open.contains(&entry.path);
        let name = entry
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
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
            .child(icon(glyph).text_color(if current { open_ink } else { p.faint }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(if current {
                        open_ink
                    } else if entry.dir {
                        p.text
                    } else {
                        p.mute
                    })
                    .when(current, |d| d.medium())
                    .child(name),
            )
            .when(changed, |d| {
                d.child(div().flex_none().size(px(6.)).rounded_full().bg(p.wait))
            })
            .on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.activate(path.clone(), cx)),
            );
        // The file being read has the highlight under it, which a hover does not tint.
        selectable(element, current, move |e, hover, chosen| {
            e.bg(p.hover.opacity(hover * (1. - chosen)))
        })
        .into_any_element()
    }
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
        let shown: Vec<(String, Entry, usize, gpui_design_system::listing::Placement)> = self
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
        // Where the file being read is once the rows that leave are gone.
        let current = self.current.as_ref().and_then(|current| {
            shown
                .iter()
                .filter(|(.., placement)| !placement.is_gone())
                .position(|(_, entry, ..)| &entry.path == current)
        });
        let highlight = match (current, &self.current) {
            (Some(at), Some(path)) => {
                let pad = f32::from(space::SM);
                let sight = Sight {
                    scrolled: -f32::from(self.scroll.offset().y),
                    height: f32::from(self.scroll.bounds().size.height),
                    row: ROW,
                };
                let top = pad + ROW * at as f32;
                self.highlight.follow(path.clone(), top, sight, now, reduce);
                let (top, moving) = self.highlight.top(now);
                if moving {
                    window.request_animation_frame();
                }
                Some(
                    div()
                        .absolute()
                        .top(px(top))
                        .left(px(6.))
                        .right(px(6.))
                        .h(px(ROW))
                        .rounded(px(6.))
                        .bg(p.sel),
                )
            }
            _ => {
                self.highlight.clear();
                None
            }
        };
        let items: Vec<AnyElement> = shown
            .into_iter()
            .map(|(key, entry, depth, placement)| {
                let row = self.row(&entry, depth, focused, window, cx);
                Item::new(
                    ElementId::Name(format!("tree-{key}").into()),
                    placement,
                    row,
                )
                .rising()
                .into_any_element()
            })
            .collect();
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
                    .px(space::LG)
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
                            .child(icon(Icon::Folder).text_color(p.mute))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .medium()
                                    .text_color(p.text)
                                    .child(name),
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.actions.update(cx, |menu, cx| menu.toggle(window, cx));
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                    this.actions.update(cx, |menu, cx| menu.open(window, cx));
                                }),
                            ),
                    )
                    .child(self.actions.clone()),
            )
            .child(
                div()
                    .id("tree")
                    .key_context("Tree")
                    .track_focus(&self.focus)
                    .on_action(cx.listener(Self::down))
                    .on_action(cx.listener(Self::up))
                    .on_action(cx.listener(Self::first))
                    .on_action(cx.listener(Self::last))
                    .on_action(cx.listener(Self::open_selected))
                    .on_action(cx.listener(Self::close))
                    .flex_1()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .py(space::SM)
                    .children(highlight)
                    .children(items),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, list, not_openable, path_text, shown_folders};
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;

    #[test]
    fn only_the_folders_shown_open_are_watched() {
        let p = |s: &str| PathBuf::from(s);
        let dir = |s: &str| Entry {
            path: p(s),
            dir: true,
        };
        let children = HashMap::from([
            (p("/r"), vec![dir("/r/a"), dir("/r/b"), dir("/r/target")]),
            (p("/r/a"), vec![dir("/r/a/deep")]),
            (p("/r/b"), vec![dir("/r/b/inner")]),
        ]);
        // `b` is closed with `inner` left open under it; `target` is ignored, never listed open.
        let open = HashSet::from([p("/r"), p("/r/a"), p("/r/a/deep"), p("/r/b/inner")]);
        let mut shown: Vec<PathBuf> = shown_folders(&p("/r"), &open, &children)
            .into_iter()
            .collect();
        shown.sort();
        assert_eq!(shown, [p("/r"), p("/r/a"), p("/r/a/deep")]);
    }

    #[test]
    fn a_folder_lists_its_folders_first_without_what_git_ignores() {
        let root = std::env::temp_dir().join(format!("rature-tree-{}", std::process::id()));
        std::fs::create_dir_all(root.join("specs")).unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(root.join("README.md"), "# R\n").unwrap();
        std::fs::write(root.join("a.md"), "# A\n").unwrap();
        let names: Vec<String> = list(&root)
            .iter()
            .map(|e| e.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["specs", "a.md", "README.md"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_folder_s_path_is_copied_whole() {
        let folder = PathBuf::from("/home/someone/notes/_specs été");
        assert_eq!(path_text(&folder), "/home/someone/notes/_specs été");
    }

    #[test]
    fn only_a_folder_that_is_there_is_handed_to_the_desktop() {
        let root = std::env::temp_dir().join(format!("rature-open-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), "# A\n").unwrap();
        assert_eq!(not_openable(&root), None);
        let file = root.join("a.md");
        assert_eq!(
            not_openable(&file),
            Some(format!("{} is not a folder", file.display()))
        );
        let gone = root.join("gone");
        assert_eq!(
            not_openable(&gone),
            Some(format!("{} is not there", gone.display()))
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
