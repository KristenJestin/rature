//! A note read by default and edited only when asked, as the user does it: the pointer and the keys,
//! in a window of GPUI's test platform. Once the note is open, nothing here draws the page: what is
//! seen is what the window drew by itself.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
// Not the glob: gpui_kit's own `test` attribute would come with it.
use gpui_kit::{
    App, Bounds, ClipboardItem, ElementId, Entity, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, TestAppContext,
    VisualTestContext, Window, point, px, size,
};

use gpui_design_system::motion::{ENTER, MODAL};

use crate::comment_desk;
use crate::comments::{Author, Origin, Store};
use crate::config::Config;
use crate::passage::Reading;
use crate::reader::Reader;
use crate::state::State;
use crate::workspace::Workspace;

/// Its blocks: a heading, two paragraphs, a list of tasks, a table, code, a paragraph.
const NOTE: &str = "\
# The night ferry

The last crossing leaves the **old harbour** at midnight, as [the timetable](other.md) says.

Sit on the port side for the lighthouse.

- [ ] Book the cabin
- [x] Carry cash

| ticket | price |
|---|---|
| adult | 24 |

```
season: winter
```

The pier is unlit. Follow the white stones.
";

struct Note {
    root: PathBuf,
    path: PathBuf,
    text: String,
    store: Store,
    workspace: Entity<Workspace>,
    reader: Entity<Reader>,
}

impl Drop for Note {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut Window, &mut App) -> bool,
) {
    for _ in 0..500 {
        cx.run_until_parked();
        if cx.update(|window, cx| done(window, cx)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("in time: {what}");
}

impl Note {
    fn open<'a>(
        name: &str,
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        let root = format!("rature-edit-{name}-{}", std::process::id());
        let root = std::env::temp_dir().join(root);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).unwrap();
        let root = root.canonicalize().unwrap();
        let path = root.join("notes/ferry.md");
        std::fs::write(&path, text).unwrap();
        std::fs::write(root.join("notes/other.md"), "# Other\n\nAt midnight.\n").unwrap();
        let store = Store::at(root.join("state/comments"));
        // The watchers' events come from threads of their own.
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(true);
            cx.set_global(Config::default());
            cx.set_global(State::default());
            crate::windows::init(cx);
            comment_desk::start(store.clone(), cx);
            crate::reader::bind_keys(cx);
            crate::live::bind_keys(cx);
            crate::list::bind_keys(cx);
            crate::table::bind_keys(cx);
            crate::workspace::bind_keys(cx);
        });
        let (workspace, cx) = cx.add_window_view(Workspace::new);
        cx.simulate_resize(size(px(1600.), px(1000.)));
        cx.update(|window, cx| {
            // GPUI tells no focus lost in a window that is not active.
            window.activate_window();
            let path = Some(path.clone());
            workspace.update(cx, |workspace, cx| workspace.open(path, window, cx));
        });
        let reader = workspace.read_with(cx, |workspace, _| workspace.reader().clone());
        let note = Self {
            root,
            path,
            text: text.to_string(),
            store,
            workspace,
            reader,
        };
        note.reads(&note.path.clone(), cx);
        cx.update(|window, cx| {
            let focus = note.reader.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
            window.render_frame(cx);
        });
        cx.run_until_parked();
        (note, cx)
    }

    /// Waits for the page to show the file at `path` as it is on the disk.
    fn reads(&self, path: &PathBuf, cx: &mut VisualTestContext) {
        until(cx, "the file is read", |_, cx| {
            let text = std::fs::read_to_string(path).unwrap();
            let reader = self.reader.read(cx);
            let doc = reader.document();
            reader.path() == Some(path) && doc.is_some_and(|doc| doc.source == text)
        });
    }

    fn disk(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap()
    }

    /// The file on the disk is as it was opened.
    fn untouched(&self, what: &str) {
        assert_eq!(self.disk(), self.text, "{what}");
    }

    /// Another program writes `text`, and the page shows it.
    fn rewrite(&self, text: &str, cx: &mut VisualTestContext) {
        std::fs::write(&self.path, text).unwrap();
        self.reads(&self.path, cx);
    }

    /// Where what the note now reads as `words`, once, is drawn.
    fn bounds(&self, words: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        let bounds = self.reader.read_with(cx, |reader, _| {
            let source = &reader.document().expect("a note").source;
            reader.drawn_at(source.find(words).expect("written in the note"))
        });
        bounds.unwrap_or_else(|| panic!("{words:?} is not drawn"))
    }

    /// On the first letter of `words`.
    fn at(&self, words: &str, cx: &mut VisualTestContext) -> Point<Pixels> {
        let bounds = self.bounds(words, cx);
        bounds.origin + point(px(1.), bounds.size.height * 0.5)
    }

    fn click(&self, at: Point<Pixels>, times: usize, cx: &mut VisualTestContext) {
        let modifiers = Modifiers::default();
        let button = MouseButton::Left;
        cx.simulate_mouse_move(at, None, modifiers);
        for click_count in 1..=times {
            cx.simulate_event(MouseDownEvent {
                position: at,
                modifiers,
                button,
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                position: at,
                modifiers,
                button,
                click_count,
            });
        }
        cx.run_until_parked();
    }

    fn hold(&self, from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
        let none = Modifiers::default();
        cx.simulate_mouse_move(from, None, none);
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        // Past what a click moves, then there.
        cx.simulate_mouse_move(from + point(px(6.), px(0.)), MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.run_until_parked();
    }

    fn let_go(&self, at: Point<Pixels>, cx: &mut VisualTestContext) {
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
    }

    /// Drags from the first letter of `from` to that of `to`.
    fn drag(&self, from: &str, to: &str, cx: &mut VisualTestContext) {
        let (from, to) = (self.at(from, cx), self.at(to, cx));
        self.hold(from, to, cx);
        self.let_go(to, cx);
    }

    fn keys(&self, keys: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    /// Clicks the middle of the element `id`.
    fn press(&self, id: impl Into<ElementId>, cx: &mut VisualTestContext) {
        let id = id.into();
        let button = cx.update(|window, _| window.find(id).bounds());
        cx.simulate_click(button.center(), Modifiers::default());
        cx.run_until_parked();
    }

    fn shown(&self, id: impl Into<ElementId>, cx: &mut VisualTestContext) -> bool {
        let id = id.into();
        cx.update(|window, _| window.try_find(id).is_some_and(|it| it.visible()))
    }

    /// Whether "Comment", "Copy" and "Edit" are by a selection.
    fn offered(&self, cx: &mut VisualTestContext) -> [bool; 3] {
        ["comment-selection", "copy-selection", "edit-selection"].map(|id| self.shown(id, cx))
    }

    /// The words selected where the note is read.
    fn words(&self, cx: &mut VisualTestContext) -> Option<String> {
        self.reader.read_with(cx, |reader, _| {
            reader.passage().map(|passage| passage.words.clone())
        })
    }

    /// Whether the note is edited, and the block with the caret.
    fn edits(&self, cx: &mut VisualTestContext) -> (bool, Option<usize>) {
        self.reader.read_with(cx, |reader, _| reader.edits())
    }

    /// What is selected in the block edited.
    fn chosen(&self, cx: &mut VisualTestContext) -> Option<String> {
        self.reader.read_with(cx, |reader, cx| reader.chosen(cx))
    }

    fn told(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.workspace
            .read_with(cx, |workspace, cx| workspace.told(cx))
    }

    fn scrolled(&self, cx: &mut VisualTestContext) -> Pixels {
        self.bounds("The night", cx).top()
    }

    /// Which of `Read | Edit` the control of the bar says.
    fn mode(&self, cx: &mut VisualTestContext) -> &'static str {
        let on = |id: &'static str, cx: &mut VisualTestContext| {
            cx.update(|window, _| window.find(id).selected())
        };
        match (on("note-mode-read", cx), on("note-mode-edit", cx)) {
            (Some(true), Some(false)) => "Read",
            (Some(false), Some(true)) => "Edit",
            other => panic!("{other:?}"),
        }
    }

    /// Another program comments `words`: the thread.
    fn commented(&self, words: &str, cx: &mut VisualTestContext) -> String {
        let start = self.text.find(words).unwrap();
        let passage = Reading::of(&self.text).passage(start..start + words.len());
        let by = Author {
            name: "Robin".into(),
            picture: None,
            origin: Origin::CommandLine,
        };
        let made = self
            .store
            .comment(&self.path, passage.unwrap(), by, "Sure?", false);
        let thread = made.unwrap().thread;
        let view = self
            .reader
            .read_with(cx, |reader, _| reader.comments().clone());
        until(cx, "the comment comes", |_, cx| {
            view.read(cx).found_at(&thread).is_some()
        });
        thread
    }
}

fn words(text: &str) -> Option<String> {
    Some(text.to_string())
}

const READ: (bool, Option<usize>) = (false, None);

#[gpui_kit::test]
fn the_pointer_only_selects_in_a_note_read(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("select", NOTE, cx);
    let at = note.at("harbour", cx);
    note.click(at, 1, cx);
    assert_eq!((note.words(cx), note.edits(cx)), (None, READ));
    note.click(at, 2, cx);
    assert_eq!((note.words(cx), note.edits(cx)), (words("harbour"), READ));
    note.click(at, 3, cx);
    let all = "The last crossing leaves the old harbour at midnight, as the timetable says.";
    assert_eq!((note.words(cx), note.edits(cx)), (words(all), READ));
    // A double click goes on by a drag from its word.
    let to = note.at("port side", cx);
    note.drag("crossing", "at midnight", cx);
    assert_eq!(note.words(cx), words("crossing leaves the old harbour "));
    note.hold(at, to, cx);
    note.let_go(to, cx);
    assert_eq!(
        note.words(cx),
        words("harbour at midnight, as the timetable says.\n\nSit on the ")
    );
    // An item, a cell, code.
    let item = note.at("cash", cx);
    note.click(item, 3, cx);
    assert_eq!(note.words(cx), words("Carry cash"));
    let cell = note.at("adult", cx);
    note.click(cell, 2, cx);
    assert_eq!(note.words(cx), words("adult"));
    let code = note.at("```\nseason", cx);
    note.click(code, 1, cx);
    assert_eq!(note.words(cx), None);
    assert_eq!(note.edits(cx), READ);
    note.untouched("selected only");
}

/// Drags from `from` to `to`, up or down the page: what is selected goes over every block between
/// them, and is offered to comment and to copy.
fn drag_over(note: &Note, from: &str, to: &str, cx: &mut VisualTestContext) {
    note.drag(from, to, cx);
    let what = format!("{from:?} to {to:?}");
    let words = note.words(cx).expect(&what);
    // Each block between the two, whichever is first.
    let blocks = [
        "crossing leaves",
        "port side for the lighthouse.",
        "Book the cabin",
        "Carry cash",
        "adult",
        "season: winter",
        "The pier is unlit. Follow the ",
    ];
    let source = &note.text;
    let (a, b) = (source.find(from).unwrap(), source.find(to).unwrap());
    let (first, last) = (a.min(b), a.max(b));
    let mut over = 0;
    for block in blocks {
        let at = source.find(block).unwrap();
        if at >= first && at + block.len() <= last {
            assert!(words.contains(block), "{block:?} from {what}: {words}");
            over += 1;
        }
    }
    assert!(over >= 6, "{what}: {over}");
    assert_eq!(note.offered(cx), [true; 3], "{what}");
    assert_eq!(note.edits(cx), READ, "{what}");
}

/// The drags over the whole note, both ways: from a plain paragraph, a bold text and a link.
const OVER: [(&str, &str); 5] = [
    ("white", "The night"),
    ("The night", "white"),
    ("harbour**", "white"),
    ("timetable", "white"),
    ("white", "harbour**"),
];

#[gpui_kit::test]
fn a_drag_goes_over_every_block_up_and_down(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("over", NOTE, cx);
    for (from, to) in OVER {
        // Clicked first, but on a link, which that follows.
        if from != "timetable" {
            let at = note.at(from, cx);
            note.click(at, 1, cx);
        }
        drag_over(&note, from, to, cx);
    }
    // Up from the paragraph with a link to the heading above it.
    note.drag("timetable", "The night", cx);
    let above = "The night ferry\n\nThe last crossing leaves the old harbour at midnight, as the ";
    assert_eq!(note.words(cx), words(above));
    assert_eq!(note.offered(cx), [true; 3]);
    note.untouched("selected only");
}

#[gpui_kit::test]
fn a_drag_goes_over_every_block_right_after_edit(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("after", NOTE, cx);
    // With motion, whose clock does not move here: nothing of the block left has faded yet.
    cx.update(|_, cx| cx.set_reduce_motion(false));
    for (from, to) in OVER {
        // The block the drag starts in was the one edited.
        let on = match from {
            "timetable" => "last crossing",
            from => from,
        };
        let at = note.at(on, cx);
        note.click(at, 1, cx);
        note.keys("i", cx);
        assert!(note.edits(cx).0);
        note.keys("escape", cx);
        drag_over(&note, from, to, cx);
    }
    note.untouched("selected only");
}

/// A heading, a bold text and a link, each on one line with its marks.
const MARKED: &str = "\
# The night ferry

The **old harbour** at dusk.

See [the timetable](other.md) now.
";

/// Its blocks: the marks around the caret put there by [`Note::edit_marked`], and words after them.
const FADING: [(usize, &[&str], &str); 3] = [
    (0, &["# "], "night"),
    (1, &["**", "**"], "at dusk"),
    (2, &["[", "](other.md)"], "now."),
];

impl Note {
    /// Opened with motion, its clock standing still but for [`Note::frame`].
    fn moving<'a>(name: &str, cx: &'a mut TestAppContext) -> (Self, &'a mut VisualTestContext) {
        let (note, cx) = Self::open(name, MARKED, cx);
        cx.update(|_, cx| cx.set_reduce_motion(false));
        (note, cx)
    }

    /// Edits the block `block`, the caret among its marks, all shown.
    fn edit_marked(&self, block: usize, cx: &mut VisualTestContext) {
        let at = self.at(["The night", "harbour", "See"][block], cx);
        self.click(at, 1, cx);
        self.keys("i", cx);
        if block == 2 {
            // Into the link, which a click follows.
            self.keys("right right right right right", cx);
        }
        assert_eq!(self.edits(cx), (true, Some(block)));
        self.frame(ENTER, cx);
        assert_eq!(self.shown_marks(block, cx), Some(1.));
    }

    /// `by` goes by, then the display asks for a frame: what asked for one is drawn, nothing else.
    fn frame(&self, by: Duration, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(by);
        cx.run_until_parked();
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }

    fn shown_marks(&self, block: usize, cx: &mut VisualTestContext) -> Option<f32> {
        self.reader
            .read_with(cx, |reader, cx| reader.marks_shown(block, cx))
    }

    /// How far the marks of the block left were shown when it was last drawn, and which.
    fn faded(&self, cx: &mut VisualTestContext) -> Option<(f32, Vec<String>)> {
        self.reader
            .read_with(cx, |reader, cx| reader.last_faded(cx))
    }

    /// A key, and the frame it draws, before anything is read off the main thread.
    fn key_at_once(&self, key: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx));
    }

    /// The same for the pointer.
    fn pointer_at_once(&self, event: PlatformInput, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.dispatch_event(event, cx);
        });
    }

    /// Whether the page shows the note as the disk has it.
    fn is_read(&self, cx: &mut VisualTestContext) -> bool {
        let disk = self.disk();
        self.reader.read_with(cx, |reader, _| {
            reader.document().is_some_and(|doc| doc.source == disk)
        })
    }

    /// On the first letter of `words` of the block just left, drawn as the disk has it.
    fn written(&self, words: &str, cx: &mut VisualTestContext) -> Point<Pixels> {
        let at = self.disk().find(words).expect("written");
        let bounds = self.reader.read_with(cx, |reader, _| reader.drawn_at(at));
        let bounds = bounds.expect("drawn");
        bounds.origin + point(px(1.), bounds.size.height * 0.5)
    }
}

fn down(position: Point<Pixels>, click_count: usize) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count,
        first_mouse: false,
    })
}

fn up(position: Point<Pixels>, click_count: usize) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        position,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count,
    })
}

fn moved(position: Point<Pixels>) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position,
        modifiers: Modifiers::default(),
        pressed_button: Some(MouseButton::Left),
    })
}

#[gpui_kit::test]
fn the_marks_of_the_block_left_fade_out_as_they_came(cx: &mut TestAppContext) {
    let (note, cx) = Note::moving("fades", cx);
    let step = ENTER / 4;
    // As they come.
    let at = note.at("The night", cx);
    note.click(at, 1, cx);
    note.keys("i", cx);
    let mut coming = Vec::new();
    for _ in 0..3 {
        note.frame(step, cx);
        coming.push(note.shown_marks(0, cx).expect("edited"));
    }
    note.frame(ENTER, cx);
    note.keys("escape", cx);
    note.frame(ENTER, cx);

    for typed in [false, true] {
        for (block, marks, words) in FADING {
            for leave in ["escape", "ctrl-enter", "Read"] {
                let what = format!("{words:?} by {leave}, typed: {typed}");
                let read = note.at(words, cx).x;
                note.edit_marked(block, cx);
                if typed {
                    cx.simulate_input("Z");
                }
                match leave {
                    "Read" => note.press("note-mode-read", cx),
                    keys => note.keys(keys, cx),
                }
                assert_eq!(note.edits(cx), READ, "{what}");
                assert!(note.is_read(cx), "{what}");
                let (shown, drawn) = note.faded(cx).expect(&what);
                assert_eq!(
                    (shown, drawn),
                    (1., marks.iter().map(|it| it.to_string()).collect()),
                    "{what}"
                );
                let mut last = note.at(words, cx).x;
                assert!(last > read + px(4.), "{what}: pushed aside");
                for came in &coming {
                    note.frame(step, cx);
                    let (shown, _) = note.faded(cx).expect(&what);
                    assert!((shown + came - 1.).abs() < 0.01, "{what}: {shown}, {came}");
                    let now = note.at(words, cx).x;
                    assert!(now < last, "{what}: {now:?} after {last:?}");
                    last = now;
                }
                note.frame(step, cx);
                assert_eq!(note.faded(cx), None, "{what}: read again");
                let end = note.at(words, cx).x;
                assert!(end < last, "{what}");
                match typed {
                    true => {
                        assert!(note.disk().contains('Z'), "{what}");
                        note.rewrite(MARKED, cx);
                    }
                    false => assert_eq!(end, read, "{what}"),
                }
            }
        }
    }
    note.untouched("written back");
}

#[gpui_kit::test]
fn the_block_left_is_selected_in_while_its_marks_fade_out(cx: &mut TestAppContext) {
    let (note, cx) = Note::moving("selects", cx);
    for typed in [false, true] {
        for (block, word, to, dragged) in [
            (0, "night", "ferry", "night "),
            (1, "harbour", "dusk", "harbour at "),
            (2, "timetable", "now.", "timetable "),
        ] {
            for drags in [false, true] {
                let what = format!("{word:?}, typed: {typed}, dragged: {drags}");
                note.edit_marked(block, cx);
                if typed {
                    // Away from the word.
                    note.keys("end", cx);
                    cx.simulate_input(" Z");
                }
                note.keys("escape", cx);
                note.frame(ENTER / 4, cx);
                let expected = match drags {
                    true => {
                        note.drag(word, to, cx);
                        dragged
                    }
                    false => {
                        // The first click on a link follows it: the word after it.
                        let word = if block == 2 { "now" } else { word };
                        let at = note.at(word, cx);
                        note.click(at, 2, cx);
                        word
                    }
                };
                let (shown, _) = note.faded(cx).expect(&what);
                assert!(shown > 0. && shown < 1., "{what}: {shown}");
                assert_eq!(note.words(cx), words(expected), "{what}");
                assert_eq!(note.offered(cx), [true; 3], "{what}");
                assert_eq!(note.edits(cx), READ, "{what}");
                note.frame(ENTER, cx);
                assert_eq!(note.faded(cx), None, "{what}");
                assert_eq!(note.words(cx), words(expected), "{what}: read again");
                if typed {
                    note.rewrite(MARKED, cx);
                }
                note.keys("escape", cx);
            }
        }
    }
    // On the marks before the first letter too, and a click follows a link.
    note.edit_marked(0, cx);
    note.keys("escape", cx);
    let mark = note.at("The night", cx) - point(px(6.), px(0.));
    note.click(mark, 2, cx);
    assert_eq!(note.words(cx), words("The"));
    note.edit_marked(2, cx);
    note.keys("escape", cx);
    assert!(note.faded(cx).is_some());
    let link = note.at("timetable", cx);
    note.click(link, 1, cx);
    let other = note.root.join("notes/other.md");
    let shown = note
        .reader
        .read_with(cx, |reader, _| reader.path().map(PathBuf::from));
    assert_eq!(shown, Some(other));
    note.untouched("selected only");
}

/// The marks going move the passage: its card, over the text in a page this narrow, goes with it.
#[gpui_kit::test]
fn a_card_opened_while_the_marks_fade_out_is_under_its_passage(cx: &mut TestAppContext) {
    let (note, cx) = Note::moving("card", cx);
    cx.simulate_resize(size(px(900.), px(800.)));
    cx.run_until_parked();
    let thread = note.commented("at dusk", cx);
    for (keys, id) in [("] t", thread.as_str()), ("c", "")] {
        note.edit_marked(1, cx);
        note.keys("escape", cx);
        if id.is_empty() {
            note.drag("at dusk", "usk", cx);
        }
        note.keys(keys, cx);
        let card = ElementId::Name(format!("thread-{id}").into());
        let mut places = Vec::new();
        for step in 0..=5 {
            let faded = note.faded(cx).map(|(shown, _)| shown);
            assert_eq!(faded.is_some(), step < 4, "{keys}: {step}, {faded:?}");
            let passage = note.bounds("at dusk", cx);
            let card = cx.update(|window, _| window.find(card.clone()).bounds());
            let aside = f32::from(card.left() - passage.left()).abs();
            assert!(aside <= 1., "{keys}: {step}, {card:?} by {passage:?}");
            // It rises into its place as it opens.
            let away = f32::from(card.top() - passage.bottom());
            assert!((0. ..=24.).contains(&away), "{keys}: {step}, {away}");
            places.push(card.left());
            note.frame(ENTER / 4, cx);
        }
        assert!(places[0] > places[5] + px(4.), "{keys}: {places:?}");
        note.keys("escape", cx);
        note.keys("escape", cx);
    }
    note.untouched("commented only");
}

#[gpui_kit::test]
fn a_press_before_what_was_typed_is_read_again_finds_its_words(cx: &mut TestAppContext) {
    let (note, cx) = Note::moving("unread", cx);
    // The bold text's block, typed in before the words pressed.
    let typed = |cx: &mut VisualTestContext| {
        note.edit_marked(1, cx);
        note.keys("home", cx);
        cx.simulate_input("Zinc ");
        note.key_at_once("escape", cx);
        assert!(note.disk().contains("Zinc The **old"));
        assert!(!note.is_read(cx), "not read again yet");
        assert!(note.faded(cx).is_some());
    };
    // A word that was there, one just typed.
    for word in ["harbour", "Zinc"] {
        typed(cx);
        let at = note.written(word, cx);
        for click in 1..=2 {
            note.pointer_at_once(down(at, click), cx);
            note.pointer_at_once(up(at, click), cx);
        }
        assert!(!note.is_read(cx));
        cx.run_until_parked();
        assert!(note.is_read(cx));
        assert_eq!(note.words(cx), words(word));
        assert_eq!(note.offered(cx), [true; 3]);
        note.rewrite(MARKED, cx);
        note.keys("escape", cx);
        note.frame(ENTER, cx);
    }
    // A drag to the block below, let go before the note is read, then after.
    for late in [false, true] {
        // Where it is drawn does not change as the block above is typed in.
        let to = note.at("See", cx);
        typed(cx);
        let from = note.written("harbour", cx);
        note.pointer_at_once(down(from, 1), cx);
        note.pointer_at_once(moved(from + point(px(6.), px(0.))), cx);
        note.pointer_at_once(moved(to), cx);
        if late {
            cx.run_until_parked();
            assert!(note.is_read(cx));
        }
        note.pointer_at_once(up(to, 1), cx);
        cx.run_until_parked();
        assert!(note.is_read(cx));
        // Up to the first letter there: nothing of that block.
        assert_eq!(note.words(cx), words("harbour at dusk."), "late: {late}");
        note.rewrite(MARKED, cx);
        note.keys("escape", cx);
        note.frame(ENTER, cx);
    }
}

#[gpui_kit::test]
fn what_is_selected_in_edit_stays_so_while_the_marks_fade_out(cx: &mut TestAppContext) {
    let (note, cx) = Note::moving("keeps", cx);
    for typed in [false, true] {
        note.drag("old", "at dusk", cx);
        note.keys("i", cx);
        note.frame(ENTER, cx);
        let expected = match typed {
            false => "old harbour ",
            true => {
                cx.simulate_input("new pier");
                note.keys("shift-left shift-left shift-left shift-left", cx);
                "pier"
            }
        };
        note.keys("escape", cx);
        for _ in 0..3 {
            assert!(note.faded(cx).is_some());
            assert_eq!(note.words(cx), words(expected));
            assert_eq!(note.offered(cx), [true; 3]);
            note.frame(ENTER / 4, cx);
        }
        note.frame(ENTER, cx);
        assert_eq!(note.faded(cx), None);
        assert_eq!(note.words(cx), words(expected));
        note.keys("escape", cx);
    }
}

#[gpui_kit::test]
fn edit_is_gone_back_to_while_the_marks_fade_out(cx: &mut TestAppContext) {
    let (note, cx) = Note::moving("again", cx);
    note.edit_marked(1, cx);
    cx.simulate_input("A");
    note.keys("escape", cx);
    note.frame(ENTER / 4, cx);
    let (left, _) = note.faded(cx).expect("fading");
    assert!(left > 0. && left < 1.);
    note.keys("i", cx);
    assert_eq!(note.edits(cx), (true, Some(1)));
    // From where they were.
    assert_eq!(note.shown_marks(1, cx), Some(left));
    cx.simulate_input("B");
    note.frame(ENTER, cx);
    assert_eq!(note.shown_marks(1, cx), Some(1.));
    // Before the note is read again as it was left.
    cx.simulate_input("C");
    note.key_at_once("escape", cx);
    assert!(!note.is_read(cx), "not read again yet");
    note.key_at_once("i", cx);
    assert_eq!(note.edits(cx), (true, Some(1)));
    cx.simulate_input("D");
    note.keys("escape", cx);
    note.frame(ENTER, cx);
    assert_eq!(note.disk(), MARKED.replace("harbour", "ABCDharbour"));
    assert!(note.is_read(cx));
    assert_eq!(note.edits(cx), READ);
}

#[gpui_kit::test]
fn with_reduced_motion_the_marks_are_gone_at_once(cx: &mut TestAppContext) {
    let (note, cx) = Note::moving("still", cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    for (block, _, words) in FADING {
        let read = note.at(words, cx).x;
        note.edit_marked(block, cx);
        note.key_at_once("escape", cx);
        assert_eq!(note.faded(cx), None);
        assert_eq!(note.at(words, cx).x, read);
        // Typed, it is drawn without its marks until it is read again.
        note.edit_marked(block, cx);
        cx.simulate_input("Z");
        note.key_at_once("escape", cx);
        assert!(!note.is_read(cx));
        assert_eq!(note.faded(cx), Some((0., Vec::new())));
        let unread = note.written(words, cx).x;
        cx.run_until_parked();
        assert!(note.is_read(cx));
        assert_eq!(note.faded(cx), None);
        assert_eq!(note.at(words, cx).x, unread);
        note.rewrite(MARKED, cx);
    }
}

#[gpui_kit::test]
fn from_one_block_to_another_in_edit_the_marks_fade_as_before(cx: &mut TestAppContext) {
    let (note, cx) = Note::moving("between", cx);
    note.edit_marked(0, cx);
    note.keys("down", cx);
    assert_eq!(note.edits(cx), (true, Some(1)));
    assert_eq!(note.faded(cx), None, "not left to be read");
    assert_eq!(note.shown_marks(0, cx), Some(1.));
    assert_eq!(note.shown_marks(1, cx), Some(0.));
    note.frame(MODAL / 2, cx);
    let (out, coming) = (note.shown_marks(0, cx), note.shown_marks(1, cx));
    assert!(out.is_some_and(|out| out > 0. && out < 1.), "{out:?}");
    assert!(coming.is_some_and(|coming| coming > 0. && coming < 1.));
    note.frame(MODAL / 2, cx);
    assert_eq!(note.shown_marks(0, cx), None, "read again");
    assert_eq!(note.edits(cx), (true, Some(1)));
    note.frame(ENTER, cx);
    assert_eq!(note.shown_marks(1, cx), Some(1.));
    note.untouched("moved only");
}

#[gpui_kit::test]
fn a_click_on_a_task_s_box_ticks_it_in_the_file(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("tick", NOTE, cx);
    let boxes = |cx: &mut VisualTestContext| -> Vec<Point<Pixels>> {
        // Beside the first letter of its text.
        ["Book the", "Carry"]
            .map(|words| {
                let text = note.bounds(words, cx);
                text.origin + point(px(-8. - 11.), text.size.height * 0.5)
            })
            .to_vec()
    };
    let [book, carry] = boxes(cx)[..] else {
        unreachable!()
    };
    note.click(book, 1, cx);
    let ticked = NOTE.replace("- [ ] Book", "- [x] Book");
    assert_eq!(note.disk(), ticked);
    note.reads(&note.path, cx);
    note.click(carry, 1, cx);
    let both = ticked.replace("- [x] Carry", "- [ ] Carry");
    assert_eq!(note.disk(), both);
    note.reads(&note.path, cx);
    assert_eq!((note.edits(cx), note.words(cx)), (READ, None));
    // Its text only selects.
    let text = note.at("Book the", cx);
    note.click(text, 1, cx);
    assert_eq!(note.disk(), both);
    // While the note is edited too, the caret staying where it is.
    let at = note.at("Sit on", cx);
    note.click(at, 1, cx);
    note.keys("i", cx);
    note.click(book, 1, cx);
    assert_eq!(note.disk(), both.replace("- [x] Book", "- [ ] Book"));
    note.reads(&note.path, cx);
    until(cx, "the caret is back", |_, cx| {
        note.reader.read(cx).edits() == (true, Some(2))
    });
}

#[gpui_kit::test]
fn comment_copy_and_edit_are_offered_on_the_words_read(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("offers", NOTE, cx);
    assert_eq!(note.offered(cx), [false; 3]);
    note.drag("leaves", "at midnight", cx);
    assert_eq!(note.offered(cx), [true; 3]);
    note.press("copy-selection", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied,
        words("leaves the old harbour "),
        "without its marks"
    );
    note.press("comment-selection", cx);
    assert!(note.shown("comment-signature", cx), "a comment is typed");
    note.keys("escape", cx);
    // In a narrower page, all three as well, in a row above the line of the selection.
    cx.simulate_resize(size(px(900.), px(800.)));
    cx.run_until_parked();
    let at = note.at("lighthouse", cx);
    note.click(at, 2, cx);
    assert_eq!(note.offered(cx), [true; 3]);
    let [comment, copy, edit] = ["comment-selection", "copy-selection", "edit-selection"]
        .map(|id| cx.update(|window, _| window.find(id).bounds()));
    let line = note.bounds("lighthouse", cx).top();
    assert!(comment.bottom() <= line, "{comment:?} above {line:?}");
    assert_eq!((copy.top(), edit.top()), (comment.top(), comment.top()));
    assert!(comment.right() <= copy.left() && copy.right() <= edit.left());
    assert!(edit.right() <= px(900.), "{edit:?}");
    note.untouched("commented and copied");
}

#[gpui_kit::test]
fn a_plain_click_follows_a_link_and_a_drag_selects_it(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("follow", NOTE, cx);
    let shown = |cx: &mut VisualTestContext| {
        note.reader
            .read_with(cx, |reader, _| reader.path().map(PathBuf::from))
    };
    note.drag("the timetable", " says", cx);
    assert_eq!(note.words(cx), words("the timetable"));
    assert_eq!(shown(cx), Some(note.path.clone()));
    let at = note.at("timetable", cx);
    note.click(at, 1, cx);
    assert_eq!(shown(cx), Some(note.root.join("notes/other.md")));
    assert_eq!(note.edits(cx), READ);
    note.untouched("followed");
}

#[gpui_kit::test]
fn an_image_is_selected_whole_and_a_section_opened_by_a_click(cx: &mut TestAppContext) {
    let image = "![The quay](gone.png)";
    let text = format!(
        "Before.\n\n{image}\n\n<details>\n<summary>Older notes</summary>\n\nInside.\n\n</details>\n"
    );
    let (note, cx) = Note::open("whole", &text, cx);
    let at = note.bounds(image, cx).origin + point(px(4.), px(4.));
    note.click(at, 1, cx);
    let passage = note
        .reader
        .read_with(cx, |reader, _| reader.passage().cloned())
        .expect("the image");
    assert_eq!(&text[passage.source], image);
    assert_eq!(note.offered(cx), [true; 3]);
    let summary = note.at("Older", cx);
    note.click(summary, 1, cx);
    let inside = |cx: &mut VisualTestContext| {
        let at = text.find("Inside").unwrap();
        note.reader.read_with(cx, |reader, _| reader.drawn_at(at))
    };
    assert!(inside(cx).is_some(), "opened");
    note.click(summary, 1, cx);
    assert!(inside(cx).is_none(), "folded");
    assert_eq!(note.edits(cx), READ);
    note.untouched("selected and opened");
}

#[gpui_kit::test]
fn a_letter_with_no_use_says_how_to_edit(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("letter", NOTE, cx);
    const HINT: &str = "Reading. Press i to edit.";
    let hinted = |cx: &mut VisualTestContext| note.told(cx).iter().any(|told| told == HINT);
    note.keys("j k v escape", cx);
    assert!(!hinted(cx), "keys of the page");
    // With nothing selected, `c` has no use either.
    note.keys("c", cx);
    assert!(hinted(cx));
    note.keys("u shift-w a", cx);
    assert_eq!(note.edits(cx), READ);
    note.untouched("letters");
}

#[gpui_kit::test]
fn a_word_selected_is_corrected_at_once(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("correct", NOTE, cx);
    for (word, written, block, now) in [
        ("harbour", "harbour**", 1, "quay"),
        ("cabin", "cabin", 3, "berth"),
        ("adult", "adult", 4, "child"),
    ] {
        let before = note.disk();
        let at = note.at(written, cx);
        note.click(at, 2, cx);
        note.keys("i", cx);
        assert_eq!(note.edits(cx), (true, Some(block)), "{word}");
        assert_eq!(note.chosen(cx), words(word));
        cx.simulate_input(now);
        note.keys("escape", cx);
        let mut written = before.replace(word, now);
        if block == 4 {
            // A table changed is written anew.
            written = written.replace("|---|---|", "| --- | --- |");
        }
        assert_eq!(note.disk(), written);
        note.reads(&note.path, cx);
        // Typed since, nothing is selected.
        assert_eq!((note.edits(cx), note.words(cx)), (READ, None));
    }
}

#[gpui_kit::test]
fn the_caret_lands_where_the_note_is_being_read(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("lands", NOTE, cx);
    let typed = |what: &str, cx: &mut VisualTestContext| {
        cx.simulate_input("X");
        note.keys("escape", cx);
        let now = note.disk();
        note.rewrite(NOTE, cx);
        assert!(now.contains(what), "{what:?} in {now}");
    };
    // With nothing clicked, the first block in sight.
    note.keys("i", cx);
    assert_eq!(note.mode(cx), "Edit");
    typed("X# The night", cx);
    // The last click, by the control of the bar.
    let at = note.at("port side", cx);
    note.click(at, 1, cx);
    note.press("note-mode-edit", cx);
    typed("the Xport side", cx);
    // Over several blocks, where what is selected starts, by "Edit" beside it.
    note.drag("the lighthouse", "Carry", cx);
    note.press("edit-selection", cx);
    assert_eq!(note.edits(cx), (true, Some(2)));
    typed("for Xthe lighthouse.\n\n- [ ] Book", cx);
    // Clicked, then out of sight: the first block in sight.
    let long: String = (0..200)
        .map(|n| format!("Line {n} of the log.\n\n"))
        .collect();
    note.rewrite(&long, cx);
    let at = note.at("Line 2 of", cx);
    note.click(at, 1, cx);
    note.keys("shift-g", cx);
    note.keys("i", cx);
    let (edits, block) = note.edits(cx);
    assert!(edits && block > Some(100), "{block:?}");
}

#[gpui_kit::test]
fn the_control_says_the_mode_and_changes_it(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("mode", NOTE, cx);
    assert_eq!(note.mode(cx), "Read");
    note.press("note-mode-edit", cx);
    assert_eq!((note.mode(cx), note.edits(cx).0), ("Edit", true));
    note.press("note-mode-read", cx);
    assert_eq!((note.mode(cx), note.edits(cx)), ("Read", READ));
    note.keys("i", cx);
    assert_eq!(note.mode(cx), "Edit");
    note.keys("ctrl-enter", cx);
    assert_eq!((note.mode(cx), note.edits(cx)), ("Read", READ));
    note.untouched("looked at");
}

#[gpui_kit::test]
fn edit_lasts_from_one_block_to_another(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("lasts", NOTE, cx);
    note.keys("i", cx);
    let at = note.at("Sit on", cx);
    note.click(at, 1, cx);
    until(cx, "the block clicked is edited", |_, cx| {
        note.reader.read(cx).edits() == (true, Some(2))
    });
    cx.simulate_input("Now ");
    // Written as it is left for another.
    let at = note.at("Carry", cx);
    note.click(at, 1, cx);
    until(cx, "the list is edited", |_, cx| {
        note.reader.read(cx).edits() == (true, Some(3))
    });
    assert!(note.disk().contains("Now Sit on"));
    note.reads(&note.path, cx);
    let at = note.at("midnight", cx);
    note.click(at, 2, cx);
    assert_eq!(note.edits(cx), (true, Some(1)));
    assert_eq!(note.chosen(cx), words("midnight"));
    // By the arrows too.
    note.keys("ctrl-home", cx);
    note.keys("up", cx);
    assert_eq!(note.edits(cx), (true, Some(0)));
    // A click where no text is leaves the caret where it was.
    cx.simulate_click(point(px(800.), px(960.)), Modifiers::default());
    cx.run_until_parked();
    until(cx, "the caret is back", |_, cx| {
        note.reader.read(cx).edits() == (true, Some(0))
    });
    assert_eq!(note.mode(cx), "Edit");
}

#[gpui_kit::test]
fn what_is_selected_in_edit_stays_so_once_read(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("stays", NOTE, cx);
    // Selects `written` by the keys, a character of the source at a time, in the block that a click
    // on the first letter of `on` puts the caret in.
    let choose = |on: &str, written: &str, cx: &mut VisualTestContext| {
        let at = note.at(on, cx);
        note.click(at, 1, cx);
        note.keys("i", cx);
        let block = note.edits(cx).1.expect("a block");
        let start = note.reader.read_with(cx, |reader, _| {
            reader.document().expect("a note").spans[block].start
        });
        note.keys("ctrl-home", cx);
        for _ in start..note.text.find(written).unwrap() {
            note.keys("right", cx);
        }
        for _ in 0..written.len() {
            note.keys("shift-right", cx);
        }
        assert_eq!(note.chosen(cx), words(written));
        assert_eq!(note.offered(cx), [false; 3], "to write only");
    };
    let top = note.scrolled(cx);
    choose("leaves", "leaves the **old harbour** at", cx);
    note.keys("escape", cx);
    assert_eq!(note.words(cx), words("leaves the old harbour at"));
    assert_eq!(note.offered(cx), [true; 3]);
    assert_eq!(note.scrolled(cx), top);
    note.keys("c", cx);
    cx.simulate_input("Which one?");
    note.keys("escape", cx);
    let kept = || note.store.read(&note.path).unwrap().threads;
    until(cx, "the comment is kept", |_, _| kept().len() == 1);
    assert_eq!(kept()[0].passage.words, "leaves the old harbour at");
    note.keys("escape", cx);
    // By "Read", from a heading; from code, whole.
    for (on, written, read) in [
        ("The night", "night ferry", "night ferry"),
        ("```\n", "season", "season: winter"),
        ("leaves", "the timetable](other", "the timetable"),
    ] {
        choose(on, written, cx);
        note.press("note-mode-read", cx);
        assert_eq!(note.words(cx), words(read));
        assert_eq!(note.offered(cx), [true; 3]);
    }
    note.untouched("nothing typed");
    // Of a link's address, of a cell and of an item, nothing.
    choose("leaves", "other.md", cx);
    note.keys("escape", cx);
    assert_eq!((note.words(cx), note.edits(cx)), (None, READ));
    for word in ["cabin", "adult"] {
        let at = note.at(word, cx);
        note.click(at, 2, cx);
        note.keys("i", cx);
        assert_eq!(note.chosen(cx), words(word));
        note.keys("escape", cx);
        assert_eq!((note.words(cx), note.edits(cx)), (None, READ), "{word}");
    }
}

#[gpui_kit::test]
fn nothing_stays_selected_of_a_block_changed_on_disk_meanwhile(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("meanwhile", NOTE, cx);
    let at = note.at("lighthouse", cx);
    note.click(at, 2, cx);
    note.keys("i", cx);
    // Written, and left before the window hears of it.
    let other = NOTE.replace("Sit on the port side for the lighthouse", "Sit anywhere");
    std::fs::write(&note.path, &other).unwrap();
    note.reads(&note.path, cx);
    note.keys("escape", cx);
    assert_eq!((note.words(cx), note.edits(cx)), (None, READ));
    assert_eq!(note.disk(), other, "nothing typed over it");
}

#[gpui_kit::test]
fn a_new_note_opens_in_edit_and_another_file_in_read(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("new", NOTE, cx);
    let new = note.root.join("notes/new.md");
    std::fs::write(&new, "").unwrap();
    cx.update(|window, cx| {
        note.reader
            .update(cx, |reader, cx| reader.open_new(new.clone(), window, cx));
    });
    until(cx, "it is edited", |_, cx| {
        note.reader.read(cx).edits() == (true, Some(0))
    });
    assert_eq!(note.mode(cx), "Edit");
    cx.simulate_input("Hello");
    cx.update(|window, cx| {
        let path = Some(note.path.clone());
        note.workspace
            .update(cx, |workspace, cx| workspace.open(path, window, cx));
    });
    note.reads(&note.path, cx);
    assert_eq!(std::fs::read_to_string(&new).unwrap(), "Hello\n");
    assert_eq!((note.mode(cx), note.edits(cx)), ("Read", READ));
}

#[gpui_kit::test]
fn edit_is_for_writing_only(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("writing", NOTE, cx);
    let at = note.at("timetable", cx);
    note.drag("as [", " says", cx);
    note.keys("i", cx);
    assert_eq!(note.offered(cx), [false; 3]);
    let chosen = "as [the timetable".to_string();
    assert_eq!(note.chosen(cx), Some(chosen.clone()));
    cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
    note.keys("ctrl-c", cx);
    let copied = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied(cx), Some(chosen.clone()), "its marks included");
    note.untouched("copied");
    note.keys("ctrl-x", cx);
    assert_eq!(copied(cx), Some(chosen.clone()));
    note.keys("ctrl-z", cx);
    assert_eq!(note.chosen(cx).as_deref(), Some(chosen.as_str()));
    // A plain click on a link puts the caret, a Ctrl-click follows it.
    note.keys("right", cx);
    note.click(at, 1, cx);
    let shown = |cx: &mut VisualTestContext| {
        note.reader
            .read_with(cx, |reader, _| reader.path().map(PathBuf::from))
    };
    assert_eq!(shown(cx), Some(note.path.clone()));
    // `c` types.
    let at = note.at("lighthouse", cx);
    note.click(at, 2, cx);
    assert_eq!(note.chosen(cx), words("lighthouse"));
    note.keys("c escape", cx);
    assert!(note.disk().contains("for the c.\n"), "{}", note.disk());
    note.reads(&note.path, cx);
    note.keys("i", cx);
    let at = note.at("timetable", cx);
    cx.simulate_click(at, Modifiers::secondary_key());
    cx.run_until_parked();
    assert_eq!(shown(cx), Some(note.root.join("notes/other.md")));
}

#[gpui_kit::test]
fn the_threads_stay_in_edit_and_are_answered_where_the_note_is_read(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("threads", NOTE, cx);
    let thread = note.commented("port side", cx);
    let button = ElementId::Name(format!("threads-{thread}").into());
    note.press(button.clone(), cx);
    let card = ElementId::Name(format!("thread-{thread}").into());
    let acts = |cx: &mut VisualTestContext| {
        ["answer-thread", "resolve-thread"].map(|id| note.shown(id, cx))
    };
    assert!(note.shown(card.clone(), cx));
    assert_eq!(acts(cx), [true; 2]);
    let at = note.at("Sit on", cx);
    note.click(at, 1, cx);
    note.keys("i", cx);
    assert!(note.shown(card.clone(), cx), "still open");
    assert!(note.shown(button.clone(), cx));
    assert_eq!(acts(cx), [false; 2]);
    // Its mark is on its words, whatever is typed before them.
    let marked = |cx: &mut VisualTestContext| note.reader.read_with(cx, |r, cx| r.marked(cx));
    assert_eq!(marked(cx), ["port side"]);
    cx.simulate_input("Now ");
    assert_eq!(marked(cx), ["port side"]);
    // Closed and opened again without a word less of the caret.
    note.press(button.clone(), cx);
    assert!(!note.shown(card.clone(), cx));
    assert_eq!(note.edits(cx), (true, Some(2)));
    note.press(button, cx);
    cx.simulate_input("then ");
    note.keys("escape", cx);
    assert!(note.disk().contains("Now then Sit on"), "{}", note.disk());
    assert!(note.shown(card, cx));
    assert_eq!(acts(cx), [true; 2]);
}

#[gpui_kit::test]
fn ctrl_z_undoes_from_read_and_the_raw_text_leads_to_edit(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("undo", NOTE, cx);
    let at = note.at("harbour**", cx);
    note.click(at, 2, cx);
    note.keys("i", cx);
    cx.simulate_input("quay");
    // Written twice, as it is typed: one change all the same.
    cx.executor().advance_clock(Duration::from_secs(1));
    note.reads(&note.path, cx);
    cx.simulate_input("side");
    note.keys("escape", cx);
    note.reads(&note.path, cx);
    let typed = NOTE.replace("harbour", "quayside");
    assert_eq!(note.disk(), typed);
    let book = note.bounds("Book the", cx);
    let tick = book.origin + point(px(-19.), book.size.height * 0.5);
    note.click(tick, 1, cx);
    note.reads(&note.path, cx);
    let ticked = note.disk();
    // What another program wrote elsewhere meanwhile is kept.
    let more = |text: &str| text.replace("The pier is unlit.", "The pier is lit.");
    note.rewrite(&more(&ticked), cx);
    for (keys, now) in [
        ("ctrl-z", &typed),
        ("ctrl-z", &NOTE.to_string()),
        ("ctrl-shift-z", &typed),
        ("ctrl-y", &ticked),
        ("ctrl-z", &typed),
    ] {
        note.keys(keys, cx);
        assert_eq!(note.disk(), more(now), "{keys}");
        note.reads(&note.path, cx);
        assert_eq!(note.edits(cx), READ);
    }
    note.keys("ctrl-z ctrl-z", cx);
    assert!(note.told(cx).iter().any(|told| told == "Nothing to undo"));
    note.reads(&note.path, cx);

    let drawn = |cx: &mut VisualTestContext| {
        note.reader
            .read_with(cx, |reader, _| reader.document().is_some())
    };
    note.keys("r", cx);
    until(cx, "raw", |_, cx| note.reader.read(cx).document().is_none());
    assert_eq!(note.mode(cx), "Read");
    note.keys("i", cx);
    until(cx, "edited", |_, cx| {
        matches!(note.reader.read(cx).edits(), (true, Some(_)))
    });
    assert!(drawn(cx));
    assert_eq!(note.mode(cx), "Edit");
}

#[gpui_kit::test]
fn a_drag_goes_on_when_the_file_is_read_again(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("drags", NOTE, cx);
    // Read, another program writing above it.
    let (from, to) = (note.at("port side", cx), note.at("the lighthouse", cx));
    note.hold(from, to, cx);
    let above = NOTE.replace("# The night ferry\n", "# The night ferry\n\nNew.\n");
    note.rewrite(&above, cx);
    let to = note.at("the lighthouse", cx);
    note.let_go(to, cx);
    assert_eq!(note.words(cx), words("port side for "));
    assert_eq!(note.offered(cx), [true; 3]);
    assert_eq!(note.edits(cx), READ);
    // What is selected stays while its words are there.
    note.rewrite(NOTE, cx);
    assert_eq!(note.words(cx), words("port side for "));
    note.rewrite(&NOTE.replace("port side", "left"), cx);
    assert_eq!(note.words(cx), None);
    note.rewrite(NOTE, cx);

    // Edited: typed in a block, then a drag in another, which reads the note again.
    let at = note.at("Sit on", cx);
    note.click(at, 1, cx);
    note.keys("i", cx);
    cx.simulate_input("Now ");
    let (from, to) = (note.at("white", cx), note.at("stones", cx));
    let none = Modifiers::default();
    cx.simulate_mouse_move(from, None, none);
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    until(cx, "written and read again", |_, cx| {
        let doc = note.reader.read(cx).document();
        doc.is_some_and(|doc| doc.source.contains("Now Sit"))
    });
    cx.simulate_mouse_move(from + point(px(6.), px(0.)), MouseButton::Left, none);
    cx.run_until_parked();
    note.let_go(to, cx);
    assert_eq!(note.edits(cx), (true, Some(6)));
    assert_eq!(note.chosen(cx), words("white "));
    // And the file written by another program, the mode and what is selected staying.
    let now = note
        .disk()
        .replace("# The night ferry\n", "# The night ferry\n\nNew.\n");
    note.rewrite(&now, cx);
    assert_eq!(note.edits(cx), (true, Some(7)));
    assert_eq!(note.chosen(cx), words("white "));
    cx.simulate_input("grey ");
    note.keys("escape", cx);
    assert_eq!(note.disk(), now.replace("white ", "grey "));
}

#[gpui_kit::test]
fn a_drag_from_the_margin_selects_from_the_block_beside_it(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("margin", NOTE, cx);
    let beside =
        |words: &str, cx: &mut VisualTestContext| note.at(words, cx) - point(px(70.), px(0.));
    let (from, to) = (beside("Sit on", cx), note.at("port side", cx));
    note.hold(from, to, cx);
    note.let_go(to, cx);
    assert_eq!(note.words(cx), words("Sit on the "));
    // Edited: beside the block with the caret, then beside another.
    note.keys("i", cx);
    note.keys("right", cx);
    assert_eq!(note.edits(cx), (true, Some(2)));
    note.hold(from, to, cx);
    note.let_go(to, cx);
    assert_eq!(note.chosen(cx), words("Sit on the "));
    let (from, to) = (beside("The pier", cx), note.at("unlit", cx));
    note.hold(from, to, cx);
    note.let_go(to, cx);
    assert_eq!(note.edits(cx), (true, Some(6)));
    assert_eq!(note.chosen(cx), words("The pier is "));
    note.keys("escape", cx);
    assert_eq!(note.words(cx), words("The pier is "));
    note.untouched("selected only");
}
