//! The comments beside a note, in a window of GPUI's test platform: written, answered, sent,
//! resolved and deleted as the user does, each test with a note and comments of its own.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
// Not the glob: gpui_kit's own `test` attribute would come with it.
use gpui_kit::{
    App, Bounds, ElementId, Entity, Modifiers, MouseButton, Pixels, Point, Role, ScrollDelta,
    ScrollWheelEvent, TestAppContext, TouchPhase, VisualTestContext, Window, point, px, size,
};

use crate::comment_cli;
use crate::comment_desk;
use crate::comment_events::test_bus::{self, Bus};
use crate::comment_view::CommentView;
use crate::comments::{Author, Origin, Store, Thread};
use crate::config::Config;
use crate::image_kind::samples;
use crate::passage::Reading;
use crate::reader::Reader;
use crate::state::State;
use crate::workspace::Workspace;

const NOTE: &str = "\
# The night ferry

The boat is the only way in, and the last crossing leaves the harbour at a quarter to midnight, so \
eat on the mainland: the kitchen on board closes as soon as the ropes are off.

Sit on the port side for the lighthouse.

- Book the cabin
- Carry cash

| ticket | price |
|---|---|
| adult | 24 |

```
season: winter
```

The pier is unlit. Follow the white stones to the road.
";

/// A note open in a window, beside `other.md`, and the comments kept in a folder of their own.
struct Note {
    root: PathBuf,
    path: PathBuf,
    store: Store,
    workspace: Entity<Workspace>,
    reader: Entity<Reader>,
    view: Entity<CommentView>,
}

impl Drop for Note {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn proofreader() -> Author {
    Author {
        name: "Proofreader".into(),
        picture: None,
        origin: Origin::CommandLine,
    }
}

/// Lets the window and its threads run until `done`.
fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut Window, &mut App) -> bool,
) {
    for _ in 0..500 {
        cx.run_until_parked();
        let done = cx.update(|window, cx| {
            window.render_frame(cx);
            done(window, cx)
        });
        if done {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("in time: {what}");
}

fn click(cx: &mut VisualTestContext, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update(|window, cx| window.click(id, cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.render_frame(cx));
}

fn named(what: &str, id: &str) -> ElementId {
    ElementId::Name(format!("{what}-{id}").into())
}

impl Note {
    fn open<'a>(name: &str, cx: &'a mut TestAppContext) -> (Self, &'a mut VisualTestContext) {
        let root = format!("rature-beside-{name}-{}", std::process::id());
        let root = std::env::temp_dir().join(root);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).unwrap();
        let root = root.canonicalize().unwrap();
        let path = root.join("notes/ferry.md");
        std::fs::write(&path, NOTE).unwrap();
        std::fs::write(
            root.join("notes/other.md"),
            "# Other\n\nThe last crossing leaves the harbour at a quarter to midnight.\n",
        )
        .unwrap();
        let store = Store::at(root.join("state/comments"));
        // The watchers' events come from threads of their own.
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(true);
            cx.set_global(Config {
                comment_name: "Ada Brook".into(),
                ..Config::default()
            });
            cx.set_global(State::default());
            crate::windows::init(cx);
            comment_desk::start(store.clone(), cx);
            crate::reader::bind_keys(cx);
            crate::live::bind_keys(cx);
            crate::picker::bind_keys(cx);
            crate::workspace::bind_keys(cx);
        });
        let (workspace, cx) = cx.add_window_view(Workspace::new);
        cx.simulate_resize(size(px(1500.), px(900.)));
        cx.update(|window, cx| {
            let path = Some(path.clone());
            workspace.update(cx, |workspace, cx| workspace.open(path, window, cx));
        });
        let reader = workspace.read_with(cx, |workspace, _| workspace.reader().clone());
        let view = reader.read_with(cx, |reader, _| reader.comments().clone());
        let note = Self {
            root,
            path,
            store,
            workspace,
            reader,
            view,
        };
        note.focus(cx);
        (note, cx)
    }

    fn draw(&self, cx: &mut VisualTestContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| window.render_frame(cx));
        }
    }

    fn focus(&self, cx: &mut VisualTestContext) {
        self.draw(cx);
        cx.update(|window, cx| {
            let focus = self.reader.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        });
        self.draw(cx);
    }

    fn press(&self, keys: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(keys);
        self.draw(cx);
    }

    /// Where what is written first as `words` is drawn.
    fn bounds(&self, words: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        let source = NOTE.find(words).expect("written in the note");
        let bounds = self
            .reader
            .read_with(cx, |reader, _| reader.drawn_at(source));
        bounds.unwrap_or_else(|| panic!("{words:?} is not drawn"))
    }

    /// Drags from the first letter of `from` to that of `to`.
    fn select(&self, from: &str, to: &str, cx: &mut VisualTestContext) {
        let none = Modifiers::default();
        let on = |bounds: Bounds<Pixels>| bounds.origin + point(px(1.), bounds.size.height * 0.5);
        let (from, to) = (on(self.bounds(from, cx)), on(self.bounds(to, cx)));
        cx.simulate_mouse_move(from, None, none);
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        self.draw(cx);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        self.draw(cx);
    }

    /// Types `text` in the field open.
    fn write(&self, text: &str, cx: &mut VisualTestContext) {
        let field = self
            .view
            .read_with(cx, |view, _| view.field_typed())
            .expect("a field");
        field.update(cx, |field, cx| {
            field.rewrite(text.to_string(), text.len()..text.len(), cx)
        });
        self.draw(cx);
    }

    fn typed(&self, cx: &mut VisualTestContext) -> Option<String> {
        self.view.read_with(cx, |view, cx| view.typed_text(cx))
    }

    /// The threads on the disk.
    fn threads(&self) -> Vec<Thread> {
        self.store.read(&self.path).unwrap().threads
    }

    /// Waits for the window to show the comments as `is` says.
    fn waits(
        &self,
        what: &str,
        cx: &mut VisualTestContext,
        mut is: impl FnMut(&CommentView) -> bool,
    ) {
        until(cx, what, |_, cx| is(self.view.read(cx)));
    }

    /// A thread with a draft on the words from `from` to `to`, made with the pointer and the keys:
    /// its id, and the words it is on.
    fn comment(
        &self,
        from: &str,
        to: &str,
        text: &str,
        cx: &mut VisualTestContext,
    ) -> (String, String) {
        let count = self.threads().len();
        self.select(from, to, cx);
        self.press("c", cx);
        self.write(text, cx);
        self.press("escape", cx);
        self.waits("the draft is kept", cx, |view| {
            let open = view.opened().unwrap_or_default();
            view.kept().len() == count + 1 && view.found_at(open).is_some() && !open.is_empty()
        });
        let thread = self.threads().pop().unwrap();
        assert_eq!(thread.messages[0].text, text);
        assert_eq!(thread.messages[0].sent, None, "a draft");
        (thread.id, thread.passage.words)
    }

    /// Another program writes `text` on the words `words`: the thread.
    fn written_outside(&self, words: &str, text: &str) -> String {
        let start = NOTE.find(words).unwrap();
        let passage = Reading::of(NOTE).passage(start..start + words.len());
        let made = self
            .store
            .comment(&self.path, passage.unwrap(), proofreader(), text, false);
        made.unwrap().thread
    }

    /// Writes the note anew, as another program does, and waits for the page to show it.
    fn rewrite(&self, text: &str, cx: &mut VisualTestContext) {
        std::fs::write(&self.path, text).unwrap();
        until(cx, "the note is read again", |_, cx| {
            let reader = self.reader.read(cx);
            reader.document().is_some_and(|doc| doc.source == text)
        });
        self.draw(cx);
    }

    fn sent(&self, cx: &mut VisualTestContext, count: usize) {
        self.waits("sent", cx, |view| {
            let messages = view.kept().iter().flat_map(|thread| &thread.messages);
            messages.filter(|message| message.sent.is_some()).count() == count
        });
    }
}

/// What is offered by a selection. Nothing here draws the page: what is seen is what the window
/// drew by itself.
impl Note {
    /// Where a drag from the first letter of `words` starts: on it, or in the margin beside it,
    /// which is no block's.
    fn starts(&self, words: &str, cx: &mut VisualTestContext) -> [Point<Pixels>; 2] {
        let bounds = self.bounds(words, cx);
        let at = |x: f32| bounds.origin + point(px(x), bounds.size.height * 0.5);
        [at(1.), at(-6.)]
    }

    /// The left button pressed at `from`, and the pointer moved to `to`.
    fn hold(&self, from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
        let none = Modifiers::default();
        cx.simulate_mouse_move(from, None, none);
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        assert_eq!(self.offered(cx), (false, false), "the button is held");
    }

    fn drag(&self, from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
        self.hold(from, to, cx);
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    }

    /// Whether "Comment" and "Copy" are shown.
    fn offered(&self, cx: &mut VisualTestContext) -> (bool, bool) {
        cx.update(|window, _| {
            let shown = |id: &'static str| window.try_find(id).is_some_and(|it| it.visible());
            (shown("comment-selection"), shown("copy-selection"))
        })
    }

    /// Clicks "Comment" where it is.
    fn click_comment(&self, cx: &mut VisualTestContext) {
        let button = cx.update(|window, _| window.find("comment-selection").bounds());
        cx.simulate_click(button.center(), Modifiers::default());
        assert_eq!(self.typed(cx).as_deref(), Some(""), "a comment is typed");
    }

    /// Clicks "Comment" and writes one: the words it is on.
    fn comment_offered(&self, cx: &mut VisualTestContext) -> String {
        let count = self.threads().len();
        self.click_comment(cx);
        self.draw(cx);
        self.write("Sure?", cx);
        self.press("escape", cx);
        self.waits("kept", cx, |view| view.kept().len() == count + 1);
        self.press("escape", cx);
        self.threads().pop().unwrap().passage.words
    }
}

#[gpui_kit::test]
fn comment_is_offered_once_a_drag_in_a_paragraph_is_let_go(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("offered", cx);
    let to = note.starts("kitchen", cx)[0];
    for from in note.starts("The boat", cx) {
        note.drag(from, to, cx);
        assert_eq!(note.offered(cx), (true, true), "from {from:?}");
        let words = note.comment_offered(cx);
        assert!(words.starts_with("The boat is"), "{words}");
        assert!(words.trim_end().ends_with("mainland: the"), "{words}");
    }
}

#[gpui_kit::test]
fn comment_is_offered_over_two_blocks_whichever_way(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("offered-blocks", cx);
    let down = note.starts("for the light", cx)[0];
    for from in note.starts("The boat", cx) {
        note.drag(from, down, cx);
        assert_eq!(note.offered(cx), (true, true), "down from {from:?}");
        let words = note.comment_offered(cx);
        assert!(words.starts_with("The boat is"), "{words}");
        assert!(
            words.trim_end().ends_with("Sit on the port side"),
            "{words}"
        );
    }
    let up = note.starts("only way", cx)[0];
    for from in note.starts("Sit on", cx) {
        note.drag(from, up, cx);
        assert_eq!(note.offered(cx), (true, true), "up from {from:?}");
        let words = note.comment_offered(cx);
        assert!(words.starts_with("only way in"), "{words}");
        assert!(words.trim_end().ends_with("ropes are off."), "{words}");
    }
}

#[gpui_kit::test]
fn comment_is_offered_once_the_pointer_let_go_outside_is_back(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("offered-outside", cx);
    let back = note.starts("lighthouse", cx)[0];
    let outside = point(px(1600.), back.y);
    for from in note.starts("Sit on", cx) {
        // Let go there, the window hears nothing of it.
        note.hold(from, outside, cx);
        cx.simulate_mouse_move(back, None, Modifiers::default());
        assert_eq!(note.offered(cx), (true, true), "from {from:?}");
        note.click_comment(cx);
        note.press("escape", cx);
        note.press("escape", cx);
    }
}

#[gpui_kit::test]
fn comment_and_copy_are_offered_above_the_line_of_a_narrow_page(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("offered-narrow", cx);
    for wide in [900., 640.] {
        cx.simulate_resize(size(px(wide), px(700.)));
        note.draw(cx);
        let to = note.starts("lighthouse", cx)[0];
        let first = note.bounds("Sit on", cx);
        for from in note.starts("Sit on", cx) {
            note.drag(from, to, cx);
            assert_eq!(note.offered(cx), (true, true), "{wide}: from {from:?}");
            let button = cx.update(|window, _| window.find("comment-selection").bounds());
            assert!(button.left() >= first.left(), "{wide}: {button:?}");
            assert!(button.right() < to.x, "{wide}: {button:?}");
            assert!(
                button.bottom() <= first.top(),
                "{wide}: above {first:?}: {button:?}"
            );
            note.click_comment(cx);
            note.press("escape", cx);
            note.press("escape", cx);
        }
    }
}

#[gpui_kit::test]
fn a_click_offers_nothing_and_i_edits_there(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("offered-click", cx);
    let [on, beside] = note.starts("Sit on", cx);
    let to = note.starts("lighthouse", cx)[0];
    cx.simulate_click(beside, Modifiers::default());
    assert_eq!(note.offered(cx), (false, false));
    // What was offered for a selection goes with it.
    note.drag(beside, to, cx);
    assert_eq!(note.offered(cx), (true, true));
    cx.simulate_click(on, Modifiers::default());
    assert_eq!(note.offered(cx), (false, false));
    note.draw(cx);
    note.press("i", cx);
    note.press("home", cx);
    cx.simulate_input("Now");
    note.press("escape", cx);
    until(cx, "written", |_, _| {
        std::fs::read_to_string(&note.path).is_ok_and(|text| text.contains("NowSit on"))
    });
}

#[gpui_kit::test]
fn words_blocks_a_cell_an_item_and_code_are_commented(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("places", cx);
    let words = |from: &str, to: &str, cx: &mut VisualTestContext| {
        let (_, words) = note.comment(from, to, "Sure?", cx);
        note.press("escape", cx);
        words
    };
    assert_eq!(words("port side", "for the light", cx), "port side");
    let two = words("on board closes", "side for the", cx);
    assert!(two.starts_with("on board closes") && two.ends_with("Sit on the port"));
    assert_eq!(words("cash", "ticket", cx), "cash");
    assert_eq!(words("adult", "24", cx), "adult");
    assert!(words("season", "pier", cx).contains("season: winter"));
    assert_eq!(std::fs::read_to_string(&note.path).unwrap(), NOTE);
}

#[gpui_kit::test]
fn the_note_keeps_its_bytes_whatever_is_done(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("bytes", cx);
    let same = || assert_eq!(std::fs::read(&note.path).unwrap(), NOTE.as_bytes());
    let (thread, _) = note.comment("lighthouse", ".\n\n- Book", "Which one?", cx);
    same();
    note.press("ctrl-shift-enter", cx);
    note.sent(cx, 1);
    let sent = note.threads().remove(0).messages.remove(0);
    assert_eq!(sent.by.name, "Ada Brook");
    same();
    note.press("enter", cx);
    note.write("The old one.", cx);
    note.press("ctrl-enter", cx);
    note.sent(cx, 2);
    same();
    note.press("x", cx);
    note.waits("resolved", cx, |view| view.kept()[0].is_resolved());
    same();
    // It left the page, and stays in the list.
    assert!(note.view.read_with(cx, |view, _| view.opened().is_none()));
    note.view.update(cx, |view, cx| view.go_to(&thread, cx));
    note.draw(cx);
    note.press("delete", cx);
    assert!(note.view.read_with(cx, |view, _| view.is_asking()));
    assert_eq!(note.threads().len(), 1, "asked first");
    click(cx, "delete-comments-action");
    note.waits("deleted", cx, |view| view.kept().is_empty());
    assert!(note.threads().is_empty());
    same();
}

#[gpui_kit::test]
fn a_mark_follows_its_passage_and_the_list_keeps_it_once_gone(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("moves", cx);
    let (thread, words) = note.comment("port side for", ".\n\n- Book", "Left?", cx);
    note.press("escape", cx);
    let at = |cx: &mut VisualTestContext| {
        let at = note.view.read_with(cx, |view, _| view.found_at(&thread));
        let text = std::fs::read_to_string(&note.path).unwrap();
        at.map(|at| text[at].to_string())
    };
    assert_eq!(at(cx), Some(words.clone()));
    let moved = NOTE.replace(
        "# The night ferry\n",
        "# The night ferry\n\nOne more line.\n",
    );
    note.rewrite(&moved, cx);
    assert_eq!(at(cx), Some(words.clone()));
    let changed = moved.replace("for the lighthouse", "near the lighthouse");
    note.rewrite(&changed, cx);
    let said = "port side near the lighthouse";
    until(cx, "found again", |_, cx| {
        let at = note.view.read(cx).found_at(&thread);
        at.is_some_and(|at| &changed[at] == said)
    });
    let gone = changed.replace("Sit on the port side near the lighthouse.\n\n", "");
    note.rewrite(&gone, cx);
    note.waits("in the list alone", cx, |view| {
        view.listed_parts() == [vec![], vec![words.clone()], vec![]]
    });
    assert_eq!(at(cx), None);
}

#[gpui_kit::test]
fn drafts_are_kept_changed_deleted_and_sent_alone_or_together(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("drafts", cx);
    let (first, _) = note.comment("Book", "the cabin", "How early?", cx);
    // Answered again, the same draft is changed.
    note.press("enter", cx);
    assert_eq!(note.typed(cx).as_deref(), Some("How early?"));
    note.write("How early in August?", cx);
    note.press("escape", cx);
    note.waits("changed", cx, |view| {
        view.kept()[0].messages[0].text == "How early in August?"
    });
    assert_eq!(note.threads()[0].messages.len(), 1);
    let (second, _) = note.comment("Carry", "cash", "How much?", cx);
    let (third, _) = note.comment("unlit", ". Follow", "Since when?", cx);
    // After a restart: nothing but the disk tells them.
    let again = Store::at(note.root.join("state/comments"));
    assert_eq!(again.read(&note.path).unwrap().threads, note.threads());

    // One alone.
    let draft = |id: &str| {
        let threads = note.threads();
        let thread = threads.iter().find(|thread| thread.id == id).unwrap();
        let messages = thread.messages.iter();
        let mut drafts = messages.filter(|message| message.sent.is_none());
        drafts.next().map(|message| message.id.clone())
    };
    let alone = draft(&third).unwrap();
    click(cx, named("send-draft", &alone));
    note.sent(cx, 1);
    assert_eq!(draft(&third), None);
    assert!(draft(&first).is_some() && draft(&second).is_some());
    // An answer in the thread sent waits for the sending too.
    note.press("enter", cx);
    note.write("Since the storm.", cx);
    note.press("escape", cx);
    note.waits("three drafts", cx, |view| view.drafts() == 3);
    // Deleted, its thread goes with it.
    note.view.update(cx, |view, cx| view.go_to(&second, cx));
    note.draw(cx);
    let gone = draft(&second).unwrap();
    click(cx, named("delete-draft", &gone));
    note.waits("deleted", cx, |view| view.kept().len() == 2);
    // The others together.
    click(cx, "send-comments");
    note.sent(cx, 3);
    assert_eq!(note.view.read_with(cx, |view, _| view.drafts()), 0);
}

#[gpui_kit::test]
fn a_thread_is_resolved_and_opened_again_with_drafts_unsent(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("resolved", cx);
    let sent = note.written_outside("Carry cash", "How much?");
    note.waits("it comes", cx, |view| view.found_at(&sent).is_some());
    note.comment("unlit", ". Follow", "Since when?", cx);
    note.view.update(cx, |view, cx| view.go_to(&sent, cx));
    note.draw(cx);
    note.press("x", cx);
    note.waits("resolved", cx, |view| view.kept()[0].is_resolved());
    let parts = note.view.read_with(cx, |view, _| view.listed_parts());
    assert_eq!(
        parts,
        [
            vec!["unlit".to_string()],
            vec![],
            vec!["Carry cash".to_string()]
        ]
    );
    assert_eq!(note.view.read_with(cx, |view, _| view.drafts()), 1);
    // Opened again from the list.
    note.view.update(cx, |view, cx| view.go_to(&sent, cx));
    note.draw(cx);
    note.press("x", cx);
    note.waits("open again", cx, |view| {
        !view.kept()[0].is_resolved() && view.opened() == Some(&sent)
    });
    assert_eq!(note.view.read_with(cx, |view, _| view.drafts()), 1);
}

#[gpui_kit::test]
fn an_answer_that_comes_while_another_is_typed_moves_nothing(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("comes", cx);
    let thread = note.written_outside("lighthouse", "Which one?");
    note.waits("it comes", cx, |view| view.found_at(&thread).is_some());
    assert_eq!(note.view.read_with(cx, |view, _| view.unseen()), 1);
    note.press("] t", cx);
    note.press("enter", cx);
    note.write("The old", cx);
    let y = |cx: &mut VisualTestContext| note.view.read_with(cx, |view, _| view.y(&thread));
    let before = (y(cx), note.bounds("The boat", cx));
    assert!(before.0.is_some());
    // Another process: it knows nothing of this one but the folder.
    let other = Store::at(note.root.join("state/comments"));
    let text = "The one on the point.";
    other
        .answer(&note.path, &thread, proofreader(), text, false)
        .unwrap();
    note.waits("it waits", cx, |view| view.waiting() == 1);
    assert_eq!(note.typed(cx).as_deref(), Some("The old"));
    assert_eq!((y(cx), note.bounds("The boat", cx)), before);
    assert!(cx.update(|window, _| window.try_find("waiting-answers").is_some()));
    click(cx, "waiting-answers");
    assert_eq!(note.view.read_with(cx, |view, _| view.waiting()), 0);
    assert_eq!(note.typed(cx).as_deref(), Some("The old"));
    // Seen once the thread was open long enough.
    assert_eq!(note.view.read_with(cx, |view, _| view.unseen()), 2);
    cx.executor().advance_clock(Duration::from_secs(4));
    note.waits("seen", cx, |view| view.unseen() == 0);
}

/// Set in the process a test starts to run again on a bus of its own.
const ANNOUNCES: &str = "RATURE_TEST_WINDOW_ANNOUNCES";

/// Runs `window` in a process of its own, this very `test` started again, on a bus of its own: what
/// was announced on it. None in that process, once `window` is done.
fn announced(
    test: &str,
    cx: &mut TestAppContext,
    window: fn(&mut TestAppContext),
) -> Option<Vec<(String, serde_json::Value)>> {
    if std::env::var_os(ANNOUNCES).is_some() {
        window(cx);
        return None;
    }
    let folder = new_folder(test);
    let bus = Bus::start(&folder);
    let mut again = bus.again(&format!("comment_tests::{test}"));
    assert!(again.env(ANNOUNCES, "1").status().unwrap().success());
    let heard = bus.heard();
    std::fs::remove_dir_all(folder).unwrap();
    Some(heard)
}

/// A new folder for `test`, its name short: the path of a socket in it is bounded.
fn new_folder(test: &str) -> PathBuf {
    let short: String = test.chars().take(16).collect();
    let folder = format!("rature-{short}-{}", std::process::id());
    let folder = std::env::temp_dir().join(folder);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// What the user does in the window is said once done, on a bus of the test's own.
#[gpui_kit::test]
fn what_is_sent_resolved_and_opened_again_is_announced(cx: &mut TestAppContext) {
    let test = "what_is_sent_resolved_and_opened_again_is_announced";
    let Some(heard) = announced(test, cx, announces) else {
        return;
    };
    let names: Vec<&str> = heard.iter().map(|(name, _)| name.as_str()).collect();
    // Drafts kept, and a thread resolved that was already, are no event.
    assert_eq!(
        names,
        ["CommentsSent", "CommentResolved", "CommentReopened"]
    );
    let [sent, resolved, reopened] = [&heard[0].1, &heard[1].1, &heard[2].1];
    assert_eq!(sent["count"], 2);
    let first = &sent["comments"][0]["thread"];
    assert!(first.is_string());
    assert_eq!((&resolved["thread"], &reopened["thread"]), (first, first));
    for said in [sent, resolved, reopened] {
        let (file, folder) = (said["file"].as_str(), said["folder"].as_str());
        let (file, folder) = (file.unwrap(), folder.unwrap());
        // The folder open in the window, not the note's own.
        assert_eq!(file.strip_prefix(folder), Some("/notes/ferry.md"));
    }
}

fn announces(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("announces", cx);
    note.reader.update(cx, |reader, cx| {
        reader.set_folder(Some(note.root.clone()), cx);
    });
    note.draw(cx);
    let (first, _) = note.comment("Book", "the cabin", "How early?", cx);
    note.comment("unlit", ". Follow", "Since when?", cx);
    note.press("ctrl-shift-enter", cx);
    test_bus::flush();
    note.sent(cx, 2);
    note.view.update(cx, |view, cx| view.go_to(&first, cx));
    note.draw(cx);
    note.press("x", cx);
    test_bus::flush();
    note.waits("resolved", cx, |view| view.kept()[0].is_resolved());
    // Again, as a window that did not see it yet would.
    cx.update(|_, cx| {
        let place = comment_desk::Place {
            note: note.path.clone(),
            folder: None,
        };
        let desk = comment_desk::desk(cx).unwrap();
        desk.update(cx, |desk, cx| {
            desk.resolve(place, first.clone(), true, proofreader(), cx)
                .detach();
        });
    });
    test_bus::flush();
    note.view.update(cx, |view, cx| view.go_to(&first, cx));
    note.draw(cx);
    note.press("x", cx);
    test_bus::flush();
    note.waits("open again", cx, |view| !view.kept()[0].is_resolved());
    test_bus::flush();
}

/// What is typed, sent or kept as the user does it, with the mouse and the keys, in the window they
/// are in. Once it is typed, nothing here draws the page: what is seen is what the window drew by
/// itself.
impl Note {
    /// [`Note::open`], its window the active one: GPUI tells no focus lost in another.
    fn active<'a>(name: &str, cx: &'a mut TestAppContext) -> (Self, &'a mut VisualTestContext) {
        let (note, cx) = Note::open(name, cx);
        cx.update(|window, _| window.activate_window());
        note.draw(cx);
        (note, cx)
    }

    /// A comment on the words from `from` to `to`, `text` typed in its field, still there.
    fn types(&self, from: &str, to: &str, text: &str, cx: &mut VisualTestContext) {
        self.draw(cx);
        self.select(from, to, cx);
        self.press("c", cx);
        assert_eq!(self.typed(cx).as_deref(), Some(""), "a new comment");
        self.goes_on(text, cx);
    }

    fn goes_on(&self, text: &str, cx: &mut VisualTestContext) {
        cx.simulate_input(text);
        cx.run_until_parked();
        assert_eq!(self.typed(cx).as_deref(), Some(text));
    }

    /// Presses the left button at `at`, then lets it go, the window drawn between the two if it
    /// asks for it.
    fn click_at(&self, at: Point<Pixels>, cx: &mut VisualTestContext) {
        let none = Modifiers::default();
        cx.simulate_mouse_move(at, None, none);
        cx.simulate_mouse_down(at, MouseButton::Left, none);
        cx.run_until_parked();
        cx.simulate_mouse_up(at, MouseButton::Left, none);
        cx.run_until_parked();
    }

    /// Clicks the middle of the element `id`, where it is.
    fn click_on(&self, id: &'static str, cx: &mut VisualTestContext) {
        let button = cx.update(|window, _| window.find(id).bounds());
        self.click_at(button.center(), cx);
    }

    fn keys(&self, keys: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    /// Waits for the window to show, by itself, a thread whose messages are told as `said`, with
    /// nothing being typed.
    fn says(&self, said: &[&str], cx: &mut VisualTestContext) {
        let mut told = Vec::new();
        for _ in 0..500 {
            cx.run_until_parked();
            told = cx.update(|window, _| {
                let messages = window.find_all_by_role(Role::Comment);
                let told = messages.iter().filter_map(|message| message.label());
                told.map(str::to_string).collect::<Vec<String>>()
            });
            if told == said && self.typed(cx).is_none() {
                let field = cx.update(|window, _| window.try_find("send-typed").is_some());
                assert!(!field, "the field is gone");
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("told {told:?}, not {said:?}");
    }

    /// How many drafts the disk holds, and how many messages sent.
    fn counts(&self) -> (usize, usize) {
        let threads = self.threads();
        let messages = threads.iter().flat_map(|thread| &thread.messages);
        let (sent, drafts): (Vec<_>, Vec<_>) = messages.partition(|m| m.sent.is_some());
        (drafts.len(), sent.len())
    }

    /// Waits for what was typed to be a draft, shown as one: `count` of them are kept, and nothing
    /// is sent.
    fn keeps(&self, count: usize, how: &str, cx: &mut VisualTestContext) {
        for _ in 0..500 {
            cx.run_until_parked();
            if self.view.read_with(cx, |view, _| view.drafts()) == count {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.says(&["Ada Brook, not sent"], cx);
        assert_eq!(self.counts(), (count, 0), "{how}");
    }

    /// Three comments kept as drafts: by the button, by `Esc`, by a click on the note's text.
    fn keeps_three(&self, cx: &mut VisualTestContext) {
        self.types("Book", "the cabin", "Early", cx);
        self.click_on("keep-draft", cx);
        self.keeps(1, "by the button", cx);
        self.types("Carry", "cash", "Coins", cx);
        self.keys("escape", cx);
        self.keeps(2, "by Esc", cx);
        self.types("unlit", ". Follow", "Since", cx);
        let text = self.starts("The boat", cx)[0];
        self.click_at(text, cx);
        self.keeps(3, "by a click elsewhere", cx);
    }
}

/// The counts of the sendings among `heard`, which are all there is, and the thread of each one's
/// first comment.
fn sendings(heard: &[(String, serde_json::Value)]) -> (Vec<u64>, Vec<&str>) {
    let sent = heard.iter().map(|(name, said)| {
        assert_eq!(name, "CommentsSent");
        let thread = said["comments"][0]["thread"].as_str().unwrap();
        (said["count"].as_u64().unwrap(), thread)
    });
    sent.unzip()
}

/// #321, points 1 to 3.
#[gpui_kit::test]
fn a_comment_and_an_answer_are_sent_by_default_and_announced_once(cx: &mut TestAppContext) {
    let test = "a_comment_and_an_answer_are_sent_by_default_and_announced_once";
    let Some(heard) = announced(test, cx, sends_by_default) else {
        return;
    };
    let (counts, threads) = sendings(&heard);
    assert_eq!(counts, [1, 1, 1, 1]);
    assert_eq!((threads[0], threads[2]), (threads[1], threads[3]));
    assert_ne!(threads[0], threads[2]);
}

fn sends_by_default(cx: &mut TestAppContext) {
    let (note, cx) = Note::active("default", cx);
    let one = "Ada Brook, now";
    note.types("Book", "the cabin", "Early", cx);
    note.click_on("send-typed", cx);
    note.says(&[one], cx);
    note.click_on("answer-thread", cx);
    note.goes_on("Noon", cx);
    note.click_on("send-typed", cx);
    note.says(&[one, one], cx);
    note.types("unlit", ". Follow", "Since", cx);
    note.keys("ctrl-enter", cx);
    note.says(&[one], cx);
    note.keys("enter", cx);
    note.goes_on("Winter", cx);
    note.keys("ctrl-enter", cx);
    note.says(&[one, one], cx);
    assert_eq!(note.counts(), (0, 4));
    test_bus::flush();
}

/// #321, points 4 and 5.
#[gpui_kit::test]
fn drafts_are_announced_only_once_sent_and_one_sent_leaves_the_others(cx: &mut TestAppContext) {
    let test = "drafts_are_announced_only_once_sent_and_one_sent_leaves_the_others";
    let Some(heard) = announced(test, cx, sends_one_then_all) else {
        return;
    };
    let (counts, _) = sendings(&heard);
    assert_eq!(counts, [1, 3]);
}

fn sends_one_then_all(cx: &mut TestAppContext) {
    let (note, cx) = Note::active("others", cx);
    note.keeps_three(cx);
    note.types("port side", "for the light", "Left", cx);
    note.keys("ctrl-enter", cx);
    note.says(&["Ada Brook, now"], cx);
    assert_eq!(note.counts(), (3, 1));
    note.keys("ctrl-shift-enter", cx);
    note.sent(cx, 4);
    assert_eq!(note.counts(), (0, 4));
    test_bus::flush();
}

/// #321, point 4: the comments are read from the disk by another desk, for another window, as
/// Rature started again does.
#[gpui_kit::test]
fn drafts_kept_each_way_are_there_after_a_restart(cx: &mut TestAppContext) {
    let (note, cx) = Note::active("restart", cx);
    note.keeps_three(cx);
    let threads = note.threads();
    let again = Store::at(note.root.join("state/comments"));
    cx.update(|_, cx| comment_desk::start(again, cx));
    let path = note.path.clone();
    let (workspace, cx) = cx.add_window_view(Workspace::new);
    cx.simulate_resize(size(px(1500.), px(900.)));
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open(Some(path), window, cx));
    });
    let reader = workspace.read_with(cx, |workspace, _| workspace.reader().clone());
    let view = reader.read_with(cx, |reader, _| reader.comments().clone());
    until(cx, "the drafts are there", |_, cx| {
        view.read(cx).drafts() == 3
    });
    assert_eq!(
        view.read_with(cx, |view, _| view.kept().to_vec()),
        threads,
        "with their words"
    );
}

/// #321, point 6.
#[gpui_kit::test]
fn nothing_typed_is_not_sent(cx: &mut TestAppContext) {
    let (note, cx) = Note::active("blank", cx);
    let refused = |cx: &mut VisualTestContext| {
        let before = note.counts();
        for blank in ["", "  "] {
            note.write(blank, cx);
            note.click_on("send-typed", cx);
            assert_eq!(note.typed(cx).as_deref(), Some(blank), "by the button");
            note.keys("ctrl-enter", cx);
            assert_eq!(note.typed(cx).as_deref(), Some(blank), "by the keys");
        }
        crate::state::flush();
        assert_eq!(note.counts(), before);
        note.write("", cx);
    };
    note.select("Book", "the cabin", cx);
    note.press("c", cx);
    refused(cx);
    // The field still has the keys, and sends once there is something to send.
    note.goes_on("Early", cx);
    note.keys("ctrl-enter", cx);
    note.says(&["Ada Brook, now"], cx);
    note.keys("enter", cx);
    refused(cx);
    note.goes_on("Noon", cx);
    note.click_on("send-typed", cx);
    note.says(&["Ada Brook, now", "Ada Brook, now"], cx);
    assert_eq!(note.counts(), (0, 2));
}

/// #321, point 7.
#[gpui_kit::test]
fn a_message_of_another_program_shows_as_any_other(cx: &mut TestAppContext) {
    let (note, cx) = Note::active("program", cx);
    note.types("Book", "the cabin", "Early", cx);
    note.keys("ctrl-enter", cx);
    note.says(&["Ada Brook, now"], cx);
    let own = note.threads()[0].id.clone();

    let picture = note.root.join("robin.png");
    let [(_, _, png), ..] = samples::whole();
    std::fs::write(&picture, png).unwrap();
    // Where the window looks for it; the comments of this test are in a folder of the note's.
    Store::open().keep_picture(&picture).unwrap();
    let [file, picture] = [&note.path, &picture].map(|path| path.to_str().unwrap());
    let made = comment_cli::run_in(
        note.store.clone(),
        &[
            "add",
            file,
            "--quote",
            "lighthouse",
            "--text",
            "Which",
            "--as",
            "Robin",
            "--picture",
            picture,
        ],
    );
    let other = made["thread"].as_str().unwrap().to_string();
    note.waits("it comes", cx, |view| view.found_at(&other).is_some());

    // Where the face, the name and the time of the thread's one message are in it.
    let places = |thread: &str, face: &'static str, cx: &mut VisualTestContext| {
        note.view.update(cx, |view, cx| view.go_to(thread, cx));
        let threads = note.threads();
        let thread = threads.iter().find(|it| it.id == thread).unwrap();
        let message = named("message", &thread.messages[0].id);
        until(cx, face, |window, _| {
            window.try_find(message.clone()).is_some()
                && window.within(message.clone()).try_find(face).is_some()
        });
        note.draw(cx);
        cx.update(|window, _| {
            let corner = window.find(message.clone()).bounds().origin;
            let message = window.within(message.clone());
            let face = message.find(face).bounds();
            let [name, when] = ["message-name", "message-when"].map(|id| message.find(id).bounds());
            assert_eq!(name.left(), when.left(), "nothing before the time");
            [
                face.left() - corner.x,
                face.top() - corner.y,
                face.size.width,
                face.size.height,
                name.left() - corner.x,
                name.top() - corner.y,
                when.top() - corner.y,
            ]
            .map(f32::from)
        })
    };
    let as_any = places(&own, "author-initials", cx);
    let shown = places(&other, "author-picture", cx);
    // Within a pixel: the two threads are not at the same height.
    let same = |(one, other): (&f32, &f32)| (one - other).abs() <= 1.;
    assert!(
        shown.iter().zip(&as_any).all(same),
        "{shown:?}, not {as_any:?}"
    );
    note.says(&["Robin, now, new"], cx);

    note.press("escape", cx);
    note.press("shift-c", cx);
    let said = note.view.read_with(cx, |view, _| view.rows_said());
    assert_eq!(said, ["Robin: Which", "You: Early"]);
    let [when, own_when] = [&other, &own].map(|thread| {
        let row = named("comment-row", thread);
        cx.update(|window, _| window.within(row).find("row-when").bounds())
    });
    assert!(when.size.width > px(0.), "its time is shown");
    assert_eq!((when.left(), when.size), (own_when.left(), own_when.size));
}

#[gpui_kit::test]
fn what_the_command_line_writes_shows_at_once(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("command", cx);
    let file = note.path.to_str().unwrap().to_string();
    // As a process of its own does: the window is told by the folder alone.
    let command = |args: &[&str]| {
        let store = Store::at(note.root.join("state/comments"));
        comment_cli::run_in(store, args)
    };
    note.select("Book", "the cabin", cx);
    note.press("c", cx);
    note.write("How early", cx);
    let made = command(&[
        "add",
        &file,
        "--quote",
        "lighthouse",
        "--text",
        "Which one?",
        "--as",
        "Robin",
    ]);
    let thread = made["thread"].as_str().unwrap();
    note.waits("added", cx, |view| view.found_at(thread).is_some());
    assert_eq!(note.view.read_with(cx, |view, _| view.unseen()), 1);
    command(&["reply", thread, "--text", "The old one.", "--as", "Kit"]);
    note.waits("answered", cx, |view| view.unseen() == 2);
    command(&["resolve", thread, "--as", "Kit"]);
    note.waits("resolved", cx, |view| view.kept()[0].is_resolved());
    command(&["reopen", thread, "--as", "Kit"]);
    note.waits("open again", cx, |view| !view.kept()[0].is_resolved());
    // All the while, what was being typed is there, and the keys still go to it.
    assert_eq!(note.typed(cx).as_deref(), Some("How early"));
    cx.simulate_input("er");
    note.draw(cx);
    assert_eq!(note.typed(cx).as_deref(), Some("How earlyer"));
    note.press("escape", cx);
    note.waits("kept", cx, |view| view.drafts() == 1);
    let threads = note.threads();
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[1].messages[0].text, "How earlyer");
}

/// What calls the user to the comments (#329).
impl Note {
    /// A thread another program wrote on `words`, already seen, and its answer, which is not.
    fn answered_outside(&self, words: &str) -> String {
        let thread = self.written_outside(words, "How much?");
        let threads = self.threads();
        let made = threads.iter().find(|made| made.id == thread).unwrap();
        self.store
            .see(&self.path, &[made.messages[0].id.as_str()])
            .unwrap();
        self.answer_outside(&thread);
        thread
    }

    fn answer_outside(&self, thread: &str) {
        self.store
            .answer(&self.path, thread, proofreader(), "Ten.", false)
            .unwrap();
    }

    fn turn_outside(&self, thread: &str, resolved: bool) {
        let turned = self
            .store
            .resolve(&self.path, thread, resolved, proofreader());
        assert!(turned.unwrap());
    }

    /// Waits for the bar's button to say `new` messages.
    fn bar_says(&self, new: usize, cx: &mut VisualTestContext) {
        let said = match new {
            0 => "Comments  C".to_string(),
            new => format!("Comments, {new} new  C"),
        };
        until(cx, &said, |window, _| {
            window.find("comments").label() == Some(said.as_str())
        });
    }

    /// Waits for the tree's row of `path` to have the mark of one new message, or none.
    fn row_says(&self, path: &str, new: usize, cx: &mut VisualTestContext) {
        let row = ElementId::Path(self.root.join(path).into());
        until(cx, &format!("{path}: {new} new"), |window, _| {
            let marked = |window: &mut Window| {
                let row = window.within(row.clone());
                row.try_find(("new-comments", 1usize)).is_some()
            };
            window.try_find(row.clone()).is_some() && marked(window) == (new == 1)
        });
    }
}

/// #329, point 1.
#[gpui_kit::test]
fn an_answer_to_a_resolved_thread_is_new_in_the_list_alone(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("closed", cx);
    let thread = note.answered_outside("Carry cash");
    note.bar_says(1, cx);
    note.turn_outside(&thread, true);
    note.bar_says(0, cx);

    note.press("shift-c", cx);
    click(cx, ("comments-part", 2usize));
    let row = named("comment-row", &thread);
    until(cx, "1 new in the list", |window, _| {
        let row = window.try_find(row.clone()).is_some();
        row && window
            .within(named("comment-row", &thread))
            .try_find(("row-new", 1usize))
            .is_some()
    });
    note.press("shift-c", cx);

    // From another note, the tree shown: on the note, then on its folder closed.
    note.show(note.root.clone(), cx);
    note.show(note.root.join("notes/other.md"), cx);
    let calls = |says: &dyn Fn(usize, &mut VisualTestContext), cx: &mut VisualTestContext| {
        says(0, cx);
        note.turn_outside(&thread, false);
        says(1, cx);
        note.turn_outside(&thread, true);
        says(0, cx);
    };
    calls(&|new, cx| note.row_says("notes/ferry.md", new, cx), cx);
    let folder = cx.update(|window, _| {
        let rows = window.find_all_by_role(Role::TreeItem);
        let folder = rows.iter().find(|row| row.label() == Some("notes"));
        folder.unwrap().bounds().center()
    });
    note.click_at(folder, cx);
    until(cx, "the folder is closed", |window, _| {
        let rows = window.find_all_by_role(Role::TreeItem);
        rows.iter()
            .any(|row| row.label() == Some("notes") && row.expanded() == Some(false))
    });
    calls(&|new, cx| note.row_says("notes", new, cx), cx);
    // The tree hidden: on the button that shows it.
    note.focus(cx);
    note.press("t", cx);
    calls(
        &|new, cx| {
            until(cx, "the tree's button", |window, _| {
                window.try_find("toggle-tree").is_some()
                    && window.find_all_by_role(Role::TreeItem).is_empty()
                    && window.try_find("new-elsewhere").is_some() == (new > 0)
            })
        },
        cx,
    );
}

/// #329, point 2.
#[gpui_kit::test]
fn only_the_open_threads_are_counted(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("counted", cx);
    note.answered_outside("lighthouse");
    let resolved = note.answered_outside("Carry cash");
    note.bar_says(2, cx);
    note.turn_outside(&resolved, true);
    note.bar_says(1, cx);
    // Another answer in it changes nothing.
    note.answer_outside(&resolved);
    note.waits("it comes", cx, |view| {
        view.kept().iter().any(|thread| thread.messages.len() == 3)
    });
    note.bar_says(1, cx);
    let desk = cx.update(|_, cx| comment_desk::desk(cx).unwrap());
    assert_eq!(desk.read_with(cx, |desk, _| desk.unseen(&note.path)), 1);
}

/// #329, point 3.
#[gpui_kit::test]
fn a_thread_resolved_stops_counting_until_it_is_opened_again(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("stops", cx);
    let thread = note.answered_outside("Carry cash");
    note.bar_says(1, cx);
    for new in [0, 1] {
        note.view.update(cx, |view, cx| view.go_to(&thread, cx));
        note.draw(cx);
        note.press("x", cx);
        note.bar_says(new, cx);
        assert!(!note.threads()[0].messages[1].seen, "not marked as read");
    }
    for (resolved, new) in [(true, 0), (false, 1)] {
        note.turn_outside(&thread, resolved);
        note.bar_says(new, cx);
    }
}

#[gpui_kit::test]
fn the_comments_of_a_note_gone_are_attached_to_another(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("gone", cx);
    note.written_outside("leaves the harbour at a quarter to midnight", "How much?");
    let other = note.root.join("notes/other.md");
    std::fs::remove_file(&note.path).unwrap();
    cx.update(|window, cx| {
        note.reader.update(cx, |reader, cx| {
            reader.follow_link("other.md", window, cx);
        });
    });
    note.focus(cx);
    note.press("shift-c", cx);
    let desk = cx.update(|_, cx| comment_desk::desk(cx).unwrap());
    until(cx, "without a file", |_, cx| {
        desk.read(cx).gone().len() == 1
    });
    click(cx, "comments-gone");
    click(cx, ("attach-gone", 0usize));
    // The notes of the folder, one chosen by its name.
    cx.simulate_input("other");
    until(cx, "attached", |window, cx| {
        if desk
            .read(cx)
            .of(&other)
            .is_none_or(|c| c.threads.is_empty())
        {
            window.press("enter", cx);
            return false;
        }
        true
    });
    until(cx, "no note is left out", |_, cx| {
        desk.read(cx).gone().is_empty()
    });
    let there = note.store.read(&other).unwrap();
    assert_eq!(there.threads[0].messages[0].text, "How much?");
    note.waits("found there", cx, |view| {
        view.listed_parts()[0] == ["leaves the harbour at a quarter to midnight".to_string()]
    });
}

/// The words of `other.md` and of `elsewhere/kept.md` the comments left without a file are on.
const LOST: &str = "leaves the harbour at a quarter to midnight";

impl Note {
    /// A window as [`Note::open`]'s, its note commented; `elsewhere/kept.md` is beside its folder.
    fn commented<'a>(
        name: &str,
        cx: &'a mut TestAppContext,
    ) -> (Self, PathBuf, &'a mut VisualTestContext) {
        let (note, cx) = Note::open(name, cx);
        note.written_outside(LOST, "How much?");
        let kept = note.root.join("elsewhere/kept.md");
        std::fs::create_dir(note.root.join("elsewhere")).unwrap();
        std::fs::write(&kept, format!("# Kept\n\nThe last crossing {LOST}.\n")).unwrap();
        (note, kept, cx)
    }

    fn show(&self, path: PathBuf, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            self.workspace
                .update(cx, |workspace, cx| workspace.open(Some(path), window, cx));
        });
        self.draw(cx);
    }

    /// Shows a blank note never saved: its path.
    fn show_draft(&self, cx: &mut VisualTestContext) -> PathBuf {
        cx.update(|window, cx| {
            self.workspace
                .update(cx, |workspace, cx| workspace.new_note(window, cx));
        });
        until(cx, "the draft is shown", |_, cx| {
            self.reader.read(cx).is_draft() && self.view.read(cx).is_on()
        });
        self.reader
            .read_with(cx, |reader, _| reader.path().unwrap().to_path_buf())
    }

    /// Presses "Attach to a file…" for the one note that is no more there.
    fn attach(&self, cx: &mut VisualTestContext) {
        if cx.update(|window, _| window.try_find("comments-list").is_none()) {
            self.view.update(cx, |view, cx| view.toggle_list(cx));
        }
        let desk = cx.update(|_, cx| comment_desk::desk(cx).unwrap());
        until(cx, "without a file", |_, cx| {
            desk.read(cx).gone().len() == 1
        });
        click(cx, "comments-gone");
        click(cx, ("attach-gone", 0usize));
        self.draw(cx);
    }

    /// Chooses in the picker the note found by `typed`, which is `to`, and waits for the comments
    /// to be there.
    fn pick(&self, typed: &str, to: &Path, cx: &mut VisualTestContext) {
        assert!(!cx.did_prompt_for_paths(), "no file chooser");
        cx.simulate_input(typed);
        self.draw(cx);
        cx.simulate_keystrokes("enter");
        self.attached(to, cx);
    }

    fn attached(&self, to: &Path, cx: &mut VisualTestContext) {
        let desk = cx.update(|_, cx| comment_desk::desk(cx).unwrap());
        until(cx, "attached", |_, cx| {
            let desk = desk.read(cx);
            desk.gone().is_empty() && desk.of(to).is_some_and(|c| c.threads.len() == 1)
        });
        let there = self.store.read(to).unwrap();
        assert_eq!(there.threads[0].messages[0].text, "How much?");
    }

    fn told(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.workspace
            .read_with(cx, |workspace, cx| workspace.told(cx))
    }
}

#[gpui_kit::test]
fn from_a_blank_note_the_folder_of_the_note_gone_is_listed(cx: &mut TestAppContext) {
    let (note, _, cx) = Note::commented("gone-draft", cx);
    let draft = note.show_draft(cx);
    std::fs::remove_file(&note.path).unwrap();
    note.attach(cx);
    note.pick("other", &note.root.join("notes/other.md"), cx);
    let _ = std::fs::remove_file(draft);
}

#[gpui_kit::test]
fn from_a_blank_note_with_that_folder_gone_any_note_is_chosen(cx: &mut TestAppContext) {
    let (note, kept, cx) = Note::commented("gone-folder", cx);
    let picture = note.root.join("elsewhere/quay.png");
    std::fs::write(&picture, "a picture").unwrap();
    let draft = note.show_draft(cx);
    std::fs::remove_dir_all(note.root.join("notes")).unwrap();
    let before = note.threads();

    // Nothing chosen: nothing changes, and nothing is said.
    note.attach(cx);
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    note.draw(cx);
    assert_eq!(note.threads(), before);
    assert_eq!(note.told(cx), Vec::<String>::new());

    note.attach(cx);
    cx.simulate_path_prompt_response(|_| Some(vec![picture.clone()]));
    note.draw(cx);
    assert_eq!(
        note.told(cx),
        ["Not attached: quay.png is not a Markdown note"]
    );
    assert_eq!(note.threads(), before);
    assert!(note.store.read(&picture).unwrap().threads.is_empty());

    note.attach(cx);
    cx.simulate_path_prompt_response(|_| Some(vec![kept.clone()]));
    note.attached(&kept, cx);
    let _ = std::fs::remove_file(draft);
}

#[gpui_kit::test]
fn from_a_blank_note_the_drafts_folder_is_not_listed(cx: &mut TestAppContext) {
    let (note, kept, cx) = Note::commented("gone-lost-draft", cx);
    let draft = note.show_draft(cx);
    // The comments of a draft no more there, in place of the note's.
    let lost = draft.with_file_name("Lost ferry.md");
    std::fs::write(&lost, NOTE).unwrap();
    note.store.attach(&note.path, &lost).unwrap();
    std::fs::remove_file(&lost).unwrap();
    note.attach(cx);
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| Some(vec![kept.clone()]));
    note.attached(&kept, cx);
    let _ = std::fs::remove_file(draft);
}

#[gpui_kit::test]
fn with_a_folder_open_its_own_notes_are_listed(cx: &mut TestAppContext) {
    let (note, kept, cx) = Note::commented("gone-in-folder", cx);
    note.show(note.root.join("elsewhere"), cx);
    let draft = note.show_draft(cx);
    std::fs::remove_file(&note.path).unwrap();
    note.attach(cx);
    note.pick("kept", &kept, cx);
    let _ = std::fs::remove_file(draft);
}

#[gpui_kit::test]
fn with_a_saved_note_shown_its_folder_is_listed(cx: &mut TestAppContext) {
    let (note, kept, cx) = Note::commented("gone-saved", cx);
    note.show(kept.clone(), cx);
    std::fs::remove_file(&note.path).unwrap();
    note.attach(cx);
    note.pick("kept", &kept, cx);
}

#[gpui_kit::test]
fn the_name_of_the_settings_signs_the_next_messages(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("name", cx);
    let (first, _) = note.comment("Book", "the cabin", "How early?", cx);
    note.comment("unlit", ". Follow", "Since when?", cx);
    note.view.update(cx, |view, cx| view.go_to(&first, cx));
    note.draw(cx);
    let draft = note.threads()[0].messages[0].id.clone();
    click(cx, named("send-draft", &draft));
    note.sent(cx, 1);
    cx.update(|_, cx| {
        cx.set_global(Config {
            comment_name: "Nora Vale".into(),
            comment_picture: "00000000000000ab".into(),
            ..Config::default()
        })
    });
    note.press("ctrl-shift-enter", cx);
    note.sent(cx, 2);
    let by = |ix: usize| note.threads()[ix].messages[0].by.clone();
    assert_eq!((by(0).name.as_str(), by(0).picture), ("Ada Brook", None));
    // Written as a draft before, signed as it is sent.
    let picture = Some("00000000000000ab".to_string());
    assert_eq!((by(1).name.as_str(), by(1).picture), ("Nora Vale", picture));
}

#[gpui_kit::test]
fn who_signs_is_changed_from_the_field(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("signature", cx);
    // As one clicked in is: GPUI tells no focus lost in a window that is not active.
    cx.update(|window, _| window.activate_window());
    note.draw(cx);
    note.select("Book", "cabin", cx);
    note.press("c", cx);
    note.write("How early?", cx);
    click(cx, "comment-signature");
    note.draw(cx);
    // On their own section, what was typed kept.
    let shown = |id: &'static str, cx: &mut VisualTestContext| {
        cx.update(|window, _| window.try_find(id).is_some())
    };
    assert!(shown("settings-comment-name-line", cx));
    assert!(!shown("settings-theme-line", cx));
    note.waits("kept", cx, |view| view.drafts() == 1);
    assert_eq!(note.threads()[0].messages[0].text, "How early?");
}

#[gpui_kit::test]
fn the_block_under_a_mark_is_edited_and_the_mark_follows(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("edited", cx);
    let (thread, words) = note.comment("port side", "for the light", "Left?", cx);
    // A click on the text, then `i`, edits it, and leaves the thread open.
    let at = note.bounds("Sit on", cx).origin + point(px(1.), px(6.));
    cx.simulate_click(at, Modifiers::default());
    note.draw(cx);
    note.press("i", cx);
    note.press("home", cx);
    cx.simulate_input("Now");
    note.draw(cx);
    assert!(
        note.view
            .read_with(cx, |view, _| view.opened() == Some(&thread))
    );
    note.press("escape", cx);
    until(cx, "written", |_, _| {
        std::fs::read_to_string(&note.path).is_ok_and(|text| text.contains("NowSit on"))
    });
    let text = std::fs::read_to_string(&note.path).unwrap();
    until(cx, "the mark follows", |_, cx| {
        let at = note.view.read(cx).found_at(&thread);
        at.is_some_and(|at| text.get(at) == Some(&words))
    });
}

#[gpui_kit::test]
fn all_is_done_by_the_keys_and_told(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("keys", cx);
    note.press("v", cx);
    note.press("enter", cx);
    cx.simulate_input("Sure");
    note.draw(cx);
    assert_eq!(note.typed(cx).as_deref(), Some("Sure"));
    note.press("escape", cx);
    note.waits("kept", cx, |view| view.kept().len() == 1);
    note.press("ctrl-shift-enter", cx);
    note.sent(cx, 1);
    let other = note.written_outside("Carry cash", "How much?");
    note.waits("it comes", cx, |view| view.found_at(&other).is_some());
    note.press("escape", cx);
    // Round the end, both ways.
    let first = note.threads()[0].id.clone();
    for (keys, open) in [
        ("] t", &first),
        ("] t", &other),
        ("] t", &first),
        ("[ t", &other),
    ] {
        note.press(keys, cx);
        let opened = note
            .view
            .read_with(cx, |view, _| view.opened().map(str::to_string));
        assert_eq!(opened.as_ref(), Some(open), "{keys}");
    }
    let said = cx.update(|window, cx| {
        window.render_frame(cx);
        let messages = window.find_all_by_role(Role::Comment);
        let said = messages.iter().filter_map(|message| message.label());
        said.map(|label| label.to_string()).collect::<Vec<String>>()
    });
    assert_eq!(said, ["Proofreader, now, new"]);
    // The list, and its rows.
    note.press("escape", cx);
    note.press("shift-c", cx);
    let rows = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.try_find("comments-list").is_some())
    };
    assert!(rows(cx));
    note.press("j j enter", cx);
    assert!(!rows(cx));
    let opened = note
        .view
        .read_with(cx, |view, _| view.opened().map(str::to_string));
    assert_eq!(opened, Some(other));
}

#[gpui_kit::test]
fn a_comment_written_on_what_is_in_sight_scrolls_nothing(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("still", cx);
    cx.simulate_resize(size(px(1500.), px(500.)));
    note.draw(cx);
    for (from, to) in [
        ("The boat", "only way"),
        ("port side", "for the light"),
        ("Book", "cabin"),
    ] {
        note.select(from, to, cx);
        let before = note.bounds(from, cx);
        note.press("c", cx);
        assert_eq!(note.typed(cx).as_deref(), Some(""), "{from}");
        assert_eq!(note.bounds(from, cx), before, "{from}");
        note.press("escape", cx);
        note.press("escape", cx);
    }
    assert!(note.threads().is_empty(), "nothing typed, nothing kept");
}

/// Where a thread stands against the text (#322). Nothing here draws the page once it is open: what is
/// seen is what the window drew by itself.
impl Note {
    fn resize(&self, wide: f32, high: f32, cx: &mut VisualTestContext) {
        cx.simulate_resize(size(px(wide), px(high)));
        cx.run_until_parked();
    }

    /// Where each letter of the note from `from` to `to` is drawn: how the text is laid out.
    fn letters(&self, from: &str, to: &str, cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
        let at = |words: &str| NOTE.find(words).expect("written in the note");
        self.reader.read_with(cx, |reader, _| {
            (at(from)..at(to))
                .filter_map(|source| reader.drawn_at(source))
                .collect()
        })
    }

    fn text(&self, cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
        let text = self.letters("The night", " to the road", cx);
        assert!(text.len() > 300, "the note is drawn: {}", text.len());
        text
    }

    fn found(&self, id: impl Into<ElementId>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        let id = id.into();
        cx.update(|window, _| window.find(id).bounds())
    }

    /// The passage from `from` to `to` is whole in the window, and so is its thread, `id`, which
    /// covers nothing of it: where the thread is.
    fn sees_both(
        &self,
        id: &str,
        (from, to): (&str, &str),
        what: &str,
        cx: &mut VisualTestContext,
    ) -> Bounds<Pixels> {
        let card = self.found(named("thread", id), cx);
        let page = self.found("page", cx);
        let within = |it: &Bounds<Pixels>| {
            it.left() >= page.left()
                && it.right() <= page.right()
                && it.top() >= page.top()
                && it.bottom() <= page.bottom()
        };
        assert!(within(&card), "{what}: {card:?} in {page:?}");
        let passage = self.letters(from, to, cx);
        assert!(!passage.is_empty(), "{what}: the passage is drawn");
        for letter in passage {
            assert!(within(&letter), "{what}: {letter:?} in {page:?}");
            assert!(!card.intersects(&letter), "{what}: {card:?} on {letter:?}");
        }
        card
    }

    /// The field typed in is whole in the window.
    fn sees_field(&self, what: &str, cx: &mut VisualTestContext) {
        let (field, page) = (self.found("comment-field", cx), self.found("page", cx));
        assert!(field.top() >= page.top(), "{what}: {field:?} in {page:?}");
        assert!(
            field.bottom() <= page.bottom(),
            "{what}: {field:?} in {page:?}"
        );
        assert!(field.size.height >= px(50.), "{what}: {field:?}");
    }

    /// The wheel turned at `position`, the page going `by` pixels further down.
    fn wheel(&self, position: Point<Pixels>, by: f32, cx: &mut VisualTestContext) {
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-by))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        });
        cx.run_until_parked();
    }

    /// A thread of another program on `words`, the page having shown it.
    fn thread_on(&self, words: &str, cx: &mut VisualTestContext) -> String {
        let thread = self.written_outside(words, "Sure?");
        self.waits("it comes", cx, |view| view.found_at(&thread).is_some());
        self.draw(cx);
        thread
    }

    fn opened(&self, cx: &mut VisualTestContext) -> Option<String> {
        self.view
            .read_with(cx, |view, _| view.opened().map(str::to_string))
    }
}

/// On one line, on several, across two blocks.
const PASSAGES: [(&str, &str); 3] = [
    ("port side", " for the light"),
    ("The boat", " as soon as"),
    ("on board closes", " side for the"),
];
/// The thread being written has no id yet.
const NEW: &str = "";

#[gpui_kit::test]
fn a_card_opened_grown_and_closed_never_moves_the_text(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("unmoved", cx);
    let thread = note.thread_on("lighthouse", cx);
    for wide in [1400., 1100., 900., 640.] {
        note.resize(wide, 900., cx);
        let before = note.text(cx);
        for (from, to) in PASSAGES {
            note.select(from, to, cx);
            cx.simulate_keystrokes("c");
            assert_eq!(note.typed(cx).as_deref(), Some(""), "{wide}: {from}");
            assert_eq!(note.text(cx), before, "{wide}: a new comment on {from}");
            cx.simulate_keystrokes("escape");
            cx.simulate_keystrokes("escape");
            assert_eq!(note.text(cx), before, "{wide}: left, on {from}");
        }
        cx.simulate_keystrokes("] t");
        assert_eq!(note.opened(cx).as_ref(), Some(&thread), "{wide}");
        assert_eq!(note.text(cx), before, "{wide}: a thread");
        let small = note.found(named("thread", &thread), cx).size.height;
        cx.simulate_keystrokes("enter");
        cx.simulate_input(&"The one on the point. ".repeat(12));
        let grown = note.found(named("thread", &thread), cx).size.height;
        assert!(grown > small + px(60.), "{wide}: {small:?}, {grown:?}");
        assert_eq!(note.text(cx), before, "{wide}: an answer");
        cx.simulate_keystrokes("escape");
        note.waits("kept", cx, |view| view.drafts() == 1);
        cx.simulate_keystrokes("escape");
        assert_eq!(note.opened(cx), None, "{wide}");
        assert_eq!(note.text(cx), before, "{wide}: closed");
    }
}

#[gpui_kit::test]
fn a_card_is_beside_the_text_or_over_it_under_its_passage(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("over", cx);
    for wide in [1400., 1100., 900., 640.] {
        note.resize(wide, 900., cx);
        for (from, to) in PASSAGES {
            let what = format!("{wide}: {from}");
            note.select(from, to, cx);
            cx.simulate_keystrokes("c");
            let card = note.sees_both(NEW, (from, to), &what, cx);
            note.sees_field(&what, cx);
            let covered = note.text(cx).into_iter();
            let covered = covered.filter(|letter| card.intersects(letter)).count();
            if wide == 1400. {
                assert_eq!(covered, 0, "{what}: beside the text");
                let right = note.text(cx).into_iter().map(|letter| letter.right());
                assert!(right.max().unwrap() < card.left(), "{what}: {card:?}");
            } else {
                let foot = note.letters(from, to, cx).into_iter();
                let foot = foot.map(|letter| letter.bottom()).max().unwrap();
                let away = f32::from(card.top() - foot);
                assert!((0. ..=12.).contains(&away), "{what}: {away} under it");
                assert!(covered > 0, "{what}: over the lines below");
            }
            cx.simulate_keystrokes("escape");
            cx.simulate_keystrokes("escape");
        }
    }
}

#[gpui_kit::test]
fn at_the_bottom_of_the_window_the_passage_and_the_field_are_seen(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("bottom", cx);
    for wide in [1400., 900., 640.] {
        for (from, to) in [("unlit", ". Follow"), ("season", " the white")] {
            let what = format!("{wide}: {from}");
            note.resize(wide, 900., cx);
            let last = note.letters(from, to, cx).pop().unwrap();
            note.resize(wide, f32::from(last.bottom()) + 16., cx);
            let before = note.text(cx);
            note.select(from, to, cx);
            cx.simulate_keystrokes("c");
            let card = note.sees_both(NEW, (from, to), &what, cx);
            note.sees_field(&what, cx);
            if wide < 1400. {
                let top = note.bounds(from, cx).top();
                assert!(card.bottom() <= top, "{what}: above it, {card:?}");
            }
            // As it grows too.
            cx.simulate_input(&"The one on the point. ".repeat(30));
            note.sees_both(NEW, (from, to), &what, cx);
            note.sees_field(&what, cx);
            assert_eq!(note.text(cx), before, "{what}: nothing moved");
            cx.simulate_keystrokes("ctrl-a backspace");
            cx.simulate_keystrokes("escape");
            cx.simulate_keystrokes("escape");
            assert_eq!(note.opened(cx), None, "{what}");
        }
    }
}

#[gpui_kit::test]
fn in_a_low_window_the_page_scrolls_just_enough(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("low", cx);
    let passage = ("port side", " for the light");
    note.resize(640., 900., cx);
    let at = note.bounds(passage.0, cx);
    // Room for its thread neither above nor under it.
    note.resize(640., f32::from(at.bottom()) + 120., cx);
    note.select(passage.0, passage.1, cx);
    cx.simulate_keystrokes("c");
    note.sees_both(NEW, passage, "scrolled", cx);
    note.sees_field("scrolled", cx);
    assert!(note.bounds(passage.0, cx).top() < at.top());
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("escape");
    // One out of sight, at the end of the note, where it cannot go higher.
    let thread = note.thread_on("unlit", cx);
    note.resize(640., 420., cx);
    cx.simulate_keystrokes("g g");
    cx.simulate_keystrokes("] t");
    assert_eq!(note.opened(cx).as_ref(), Some(&thread));
    note.sees_both(&thread, ("unlit", ". Follow"), "at the end", cx);
    cx.simulate_keystrokes("enter");
    note.sees_both(&thread, ("unlit", ". Follow"), "answered", cx);
    note.sees_field("answered", cx);
}

#[gpui_kit::test]
fn a_thread_taller_than_the_window_is_read_to_its_end(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("tall", cx);
    let thread = note.thread_on("port side", cx);
    for ix in 0..20 {
        let text = format!("Answer {ix}: the one on the point, by the old mooring.");
        let store = &note.store;
        store
            .answer(&note.path, &thread, proofreader(), &text, false)
            .unwrap();
    }
    note.waits("they come", cx, |view| view.kept()[0].messages.len() == 21);
    note.draw(cx);
    let last = note.threads()[0].messages.last().unwrap().id.clone();
    for wide in [1400., 640.] {
        let what = format!("{wide}");
        note.resize(wide, 700., cx);
        cx.simulate_keystrokes("] t");
        let passage = ("port side", " for the light");
        let card = note.sees_both(&thread, passage, &what, cx);
        let end = note.found(named("message", &last), cx);
        assert!(end.top() > card.bottom(), "{what}: {end:?} in {card:?}");
        let text = note.text(cx);
        note.wheel(card.center(), 5000., cx);
        note.draw(cx);
        assert_eq!(note.text(cx), text, "{what}: the page stays");
        let end = note.found(named("message", &last), cx);
        assert!(end.top() >= card.top(), "{what}: {end:?} in {card:?}");
        assert!(end.bottom() <= card.bottom(), "{what}: {end:?} in {card:?}");
        cx.simulate_keystrokes("enter");
        assert_eq!(note.typed(cx).as_deref(), Some(""), "{what}");
        note.sees_both(&thread, passage, &what, cx);
        note.sees_field(&what, cx);
        cx.simulate_keystrokes("escape");
        cx.simulate_keystrokes("escape");
        assert_eq!(note.opened(cx), None, "{what}");
    }
}

/// How high a thread over the text is (#328).
impl Note {
    /// A thread of `count` messages of another program, on what is written from `from` to `to`.
    fn talk(&self, (from, to): (&str, &str), count: usize, cx: &mut VisualTestContext) -> String {
        let at = |words: &str| NOTE.find(words).expect("written in the note");
        let thread = self.thread_on(&NOTE[at(from)..at(to)], cx);
        self.answered(&thread, count - 1, cx);
        thread
    }

    /// `count` more messages of another program come in `thread`.
    fn answered(&self, thread: &str, count: usize, cx: &mut VisualTestContext) {
        let before = self.messages(thread).len();
        for ix in before..before + count {
            let text = format!("Answer {ix}.");
            self.store
                .answer(&self.path, thread, proofreader(), &text, false)
                .unwrap();
        }
        self.waits("they come", cx, |view| {
            let kept = view.kept().iter().find(|kept| kept.id == thread);
            kept.is_some_and(|kept| kept.messages.len() == before + count)
        });
        self.draw(cx);
    }

    fn messages(&self, thread: &str) -> Vec<String> {
        let threads = self.threads().into_iter();
        let mut thread = threads.filter(|kept| kept.id == thread);
        let messages = thread.next().unwrap().messages.into_iter();
        messages.map(|message| message.id).collect()
    }

    /// Every message of `thread` shows whole in its card, `card`: nothing of it is to be scrolled.
    fn reads_whole(
        &self,
        thread: &str,
        card: Bounds<Pixels>,
        what: &str,
        cx: &mut VisualTestContext,
    ) {
        for message in self.messages(thread) {
            let at = self.found(named("message", &message), cx);
            assert!(at.top() >= card.top(), "{what}: {at:?} in {card:?}");
            assert!(at.bottom() <= card.bottom(), "{what}: {at:?} in {card:?}");
        }
    }

    /// How far under what is written from `from` to `to` the card `card` starts.
    fn under(
        &self,
        card: Bounds<Pixels>,
        (from, to): (&str, &str),
        cx: &mut VisualTestContext,
    ) -> f32 {
        let letters = self.letters(from, to, cx).into_iter();
        f32::from(card.top() - letters.map(|letter| letter.bottom()).max().unwrap())
    }
}

/// A passage from near the top of the page to near its foot, and what its first line holds.
const LONG: (&str, &str) = ("The boat", " to the road");
const LONG_START: (&str, &str) = ("The boat", " way in");
/// One on a line.
const SHORT: (&str, &str) = ("port side", " for the light");

#[gpui_kit::test]
fn a_thread_on_a_tall_passage_is_as_high_as_it_needs_under_its_first_line(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("tall-passage", cx);
    let thread = note.talk(LONG, 5, cx);
    for wide in [900., 640.] {
        let what = format!("{wide}");
        note.resize(wide, 800., cx);
        let before = note.text(cx);
        cx.simulate_keystrokes("] t");
        let card = note.sees_both(&thread, LONG_START, &what, cx);
        assert!(card.size.height > px(300.), "{what}: {card:?}");
        note.reads_whole(&thread, card, &what, cx);
        let away = note.under(card, LONG_START, cx);
        assert!((0. ..=12.).contains(&away), "{what}: {away} under it");
        assert_eq!(note.text(cx), before, "{what}: opened");
        cx.simulate_keystrokes("enter");
        cx.simulate_input(&"The one on the point. ".repeat(12));
        note.sees_both(&thread, LONG_START, &what, cx);
        note.sees_field(&what, cx);
        assert_eq!(note.text(cx), before, "{what}: answered");
        cx.simulate_keystrokes("ctrl-a backspace");
        cx.simulate_keystrokes("escape");
        cx.simulate_keystrokes("escape");
        assert_eq!(note.opened(cx), None, "{what}");
        assert_eq!(note.text(cx), before, "{what}: closed");
    }
}

#[gpui_kit::test]
fn a_thread_on_a_short_passage_is_whole_on_the_side_it_fits(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("short-passage", cx);
    let high = note.talk(SHORT, 5, cx);
    let low = ("unlit", ". Follow");
    let deep = note.talk(low, 5, cx);
    for wide in [900., 640.] {
        let what = format!("{wide}");
        note.resize(wide, 800., cx);
        let before = note.text(cx);
        cx.simulate_keystrokes("] t");
        assert_eq!(note.opened(cx).as_ref(), Some(&high), "{what}");
        let card = note.sees_both(&high, SHORT, &what, cx);
        note.reads_whole(&high, card, &what, cx);
        let away = note.under(card, SHORT, cx);
        assert!((0. ..=12.).contains(&away), "{what}: {away} under it");
        cx.simulate_keystrokes("escape");
        let foot = note.bounds(low.0, cx).bottom();
        note.resize(wide, f32::from(foot) + 40., cx);
        cx.simulate_keystrokes("[ t");
        assert_eq!(note.opened(cx).as_ref(), Some(&deep), "{what}");
        let card = note.sees_both(&deep, low, &what, cx);
        note.reads_whole(&deep, card, &what, cx);
        assert!(card.bottom() <= note.bounds(low.0, cx).top(), "{what}");
        assert_eq!(note.text(cx), before, "{what}: nothing moved");
        cx.simulate_keystrokes("escape");
    }
}

#[gpui_kit::test]
fn a_thread_open_grows_for_the_answers_that_come(cx: &mut TestAppContext) {
    for (name, passage, start) in [("long", LONG, LONG_START), ("short", SHORT, SHORT)] {
        let (note, cx) = Note::open(&format!("grows-{name}"), cx);
        let thread = note.talk(passage, 1, cx);
        note.resize(640., 800., cx);
        let before = note.text(cx);
        cx.simulate_keystrokes("] t");
        let small = note.sees_both(&thread, start, name, cx);
        note.answered(&thread, 4, cx);
        let card = note.sees_both(&thread, start, name, cx);
        note.reads_whole(&thread, card, name, cx);
        assert!(card.size.height > small.size.height + px(150.), "{name}");
        assert_eq!(note.text(cx), before, "{name}: nothing moved");
    }
}

#[gpui_kit::test]
fn a_long_answer_typed_keeps_the_card_on_its_side(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("typed-long", cx);
    note.talk(LONG, 3, cx);
    note.talk(SHORT, 3, cx);
    let low = ("unlit", ". Follow");
    note.talk(low, 3, cx);
    note.resize(640., 800., cx);
    let foot = note.bounds(low.0, cx).bottom();
    note.resize(640., f32::from(foot) + 40., cx);
    for (start, above) in [(LONG_START, false), (SHORT, false), (low, true)] {
        let what = start.0;
        cx.simulate_keystrokes("] t");
        let thread = note.opened(cx).unwrap();
        cx.simulate_keystrokes("enter");
        let before = note.text(cx);
        let card = note.sees_both(&thread, start, what, cx);
        let edge = |card: Bounds<Pixels>| if above { card.bottom() } else { card.top() };
        assert_eq!(
            edge(card) <= note.bounds(start.0, cx).top(),
            above,
            "{what}"
        );
        for _ in 0..12 {
            cx.simulate_input(&"The one on the point. ".repeat(4));
            let grown = note.sees_both(&thread, start, what, cx);
            let moved = f32::from(edge(grown) - edge(card)).abs();
            assert!(moved <= 1., "{what}: {card:?}, then {grown:?}");
            note.sees_field(what, cx);
            let field = note.found("comment-field", cx);
            let said = f32::from(field.top() - grown.top());
            assert!(said > 180., "{what}: {said} left to the messages");
        }
        assert_eq!(note.text(cx), before, "{what}: nothing moved");
        cx.simulate_keystrokes("ctrl-a backspace");
        cx.simulate_keystrokes("escape");
    }
}

#[gpui_kit::test]
fn a_thread_taller_than_the_window_on_a_tall_passage_is_read_to_its_end(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("tall-both", cx);
    let thread = note.talk(LONG, 20, cx);
    note.resize(640., 600., cx);
    cx.simulate_keystrokes("] t");
    let card = note.sees_both(&thread, LONG_START, "opened", cx);
    let page = note.found("page", cx);
    let left = f32::from(page.size.height - card.size.height);
    assert!(left < 80., "all the window has: {card:?} in {page:?}");
    let text = note.text(cx);
    let last = note.messages(&thread).pop().unwrap();
    let end = note.found(named("message", &last), cx);
    assert!(end.top() > card.bottom(), "{end:?} in {card:?}");
    note.wheel(card.center(), 5000., cx);
    note.draw(cx);
    let end = note.found(named("message", &last), cx);
    assert!(end.top() >= card.top(), "{end:?} in {card:?}");
    assert!(end.bottom() <= card.bottom(), "{end:?} in {card:?}");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("The one on the point.");
    note.sees_both(&thread, LONG_START, "answered", cx);
    note.sees_field("answered", cx);
    assert_eq!(note.text(cx), text, "the page stays");
}

#[gpui_kit::test]
fn a_card_follows_its_passage_as_the_page_scrolls(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("scrolls", cx);
    let thread = note.thread_on("port side", cx);
    for wide in [1400., 640.] {
        note.resize(wide, 600., cx);
        cx.simulate_keystrokes("] t");
        let places = |cx: &mut VisualTestContext| {
            let card = note.found(named("thread", &thread), cx).top();
            (note.bounds("port side", cx).top(), card)
        };
        let before = places(cx);
        note.wheel(point(px(12.), px(300.)), 40., cx);
        let after = places(cx);
        assert_eq!(before.0 - after.0, px(40.), "{wide}: it scrolled");
        let moved = f32::from(before.1 - after.1);
        assert!((moved - 40.).abs() <= 1., "{wide}: the card went {moved}");
        cx.simulate_keystrokes("escape");
        cx.simulate_keystrokes("g g");
    }
}

#[gpui_kit::test]
fn a_resize_moves_the_card_and_keeps_what_is_typed(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("resized", cx);
    cx.update(|window, _| window.activate_window());
    note.resize(1400., 700., cx);
    let passage = ("port side", " for the light");
    note.select(passage.0, passage.1, cx);
    cx.simulate_keystrokes("c");
    let mut typed = String::new();
    for (wide, words) in [
        (1400., "How"),
        (640., " old"),
        (1100., " is"),
        (1400., " it"),
    ] {
        let what = format!("{wide}");
        note.resize(wide, 700., cx);
        let card = note.sees_both(NEW, passage, &what, cx);
        note.sees_field(&what, cx);
        let right = note.text(cx).into_iter().map(|letter| letter.right());
        let beside = card.left() > right.max().unwrap();
        assert_eq!(beside, wide == 1400., "{what}: {card:?}");
        // The keys still go to the field, after what is there.
        cx.simulate_input(words);
        typed.push_str(words);
        assert_eq!(note.typed(cx).as_ref(), Some(&typed), "{what}");
    }
    assert!(note.threads().is_empty(), "still being typed");
}

/// The keys of a thread, in a window `wide` wide.
fn keys_of_a_thread(wide: f32, cx: &mut TestAppContext) {
    let (note, cx) = Note::open(&format!("keys-{wide}"), cx);
    let first = note.thread_on("port side", cx);
    let second = note.thread_on("Carry cash", cx);
    note.resize(wide, 800., cx);
    for (keys, open) in [("] t", &first), ("] t", &second), ("[ t", &first)] {
        cx.simulate_keystrokes(keys);
        assert_eq!(note.opened(cx).as_ref(), Some(open), "{keys}");
        note.found(named("thread", open), cx);
    }
    // Sent, then kept as a draft: how many are drafts, and how many sent.
    for (key, counts) in [("ctrl-enter", (0, 3)), ("escape", (1, 3))] {
        cx.simulate_keystrokes("enter");
        assert!(note.typed(cx).is_some(), "{key}");
        cx.simulate_input("Sure.");
        cx.simulate_keystrokes(key);
        assert_eq!(note.typed(cx), None, "{key}");
        note.waits(key, cx, |view| {
            let messages = view.kept().iter().flat_map(|thread| &thread.messages);
            let sent = messages.filter(|message| message.sent.is_some()).count();
            (view.drafts(), sent) == counts
        });
        assert_eq!(note.opened(cx).as_ref(), Some(&first), "{key}: still open");
    }
    cx.simulate_keystrokes("x");
    note.waits("resolved", cx, |view| view.kept()[0].is_resolved());
    assert_eq!(note.opened(cx), None);
    cx.simulate_keystrokes("] t");
    assert_eq!(note.opened(cx).as_ref(), Some(&second));
    cx.simulate_keystrokes("escape");
    assert_eq!(note.opened(cx), None);
}

#[gpui_kit::test]
fn the_keys_of_a_thread_beside_the_text(cx: &mut TestAppContext) {
    keys_of_a_thread(1400., cx);
}

#[gpui_kit::test]
fn the_keys_of_a_thread_over_the_text(cx: &mut TestAppContext) {
    keys_of_a_thread(640., cx);
}

#[gpui_kit::test]
fn a_click_on_the_text_leaves_a_card_over_it_open_and_one_beside_closes_it(
    cx: &mut TestAppContext,
) {
    let (note, cx) = Note::open("clicks", cx);
    let thread = note.thread_on("port side", cx);
    note.resize(1000., 800., cx);
    cx.simulate_keystrokes("] t");
    let on = note.bounds("The boat", cx).center();
    cx.simulate_click(on, Modifiers::default());
    assert_eq!(note.opened(cx).as_ref(), Some(&thread));
    cx.simulate_click(point(px(20.), on.y), Modifiers::default());
    assert_eq!(note.opened(cx), None);
}

#[gpui_kit::test]
fn the_card_stands_alike_in_both_themes(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("narrow", cx);
    let thread = note.written_outside("lighthouse", "Which one?");
    note.waits("it comes", cx, |view| view.found_at(&thread).is_some());
    let card = named("thread", &thread);
    for dark in [true, false] {
        let shade = match dark {
            true => gpui_design_system::Palette::base(),
            false => gpui_design_system::Palette::light(),
        };
        cx.update(|_, cx| gpui_design_system::theme::set_palette(shade, cx));
        for (wide, beside) in [(1500., true), (1100., false), (900., false), (640., false)] {
            note.press("escape", cx);
            cx.simulate_resize(size(px(wide), px(700.)));
            note.draw(cx);
            let before = note.bounds("lighthouse", cx);
            note.press("] t", cx);
            let after = note.bounds("lighthouse", cx);
            assert_eq!(after, before, "{wide}: the passage moved");
            let card = cx.update(|window, _| window.find(card.clone()).bounds());
            assert!(card.right() <= px(wide), "{wide}: {card:?}");
            if beside {
                assert!(card.left() > after.right(), "{wide}: {card:?}");
                assert!(card.size.width >= px(280.), "{wide}: {card:?}");
            } else {
                assert!(card.top() >= after.bottom(), "{wide}: {card:?}");
            }
        }
    }
}

/// The bar of what can be done with a selection.
const BAR: &str = "comment-offer";

/// What is by the passage it acts on (#334): the bar of a selection, the cross of a card.
impl Note {
    /// The bar covers nothing of what is selected from `from` to `to`, and is `under` it, or above:
    /// where the bar is.
    fn bar(
        &self,
        (from, to): (&str, &str),
        under: bool,
        what: &str,
        cx: &mut VisualTestContext,
    ) -> Bounds<Pixels> {
        assert_eq!(self.offered(cx), (true, true), "{what}");
        let (bar, first) = (self.found(BAR, cx), self.bounds(from, cx));
        let letters = self.letters(from, to, cx);
        for letter in &letters {
            assert!(!bar.intersects(letter), "{what}: {bar:?} on {letter:?}");
        }
        let last = letters.iter().map(|letter| letter.bottom()).max().unwrap();
        let away = f32::from(match under {
            true => bar.top() - last,
            false => first.top() - bar.bottom(),
        });
        assert!((0. ..=12.).contains(&away), "{what}: {away} away");
        bar
    }

    /// The cross of the card `id` is in its top right corner, over nothing the card holds: where
    /// the cross is.
    fn cross(&self, id: &str, what: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        let card = self.found(named("thread", id), cx);
        let cross = self.found("close-thread", cx);
        let aside = f32::from(card.right() - cross.right());
        let down = f32::from(cross.top() - card.top());
        assert!(
            (0. ..=16.).contains(&aside) && (0. ..=16.).contains(&down),
            "{what}: {cross:?} in {card:?}"
        );
        assert!(cross.bottom() <= card.bottom(), "{what}: {cross:?}");
        let held = [
            "comment-signature",
            "comment-field",
            "keep-draft",
            "send-typed",
            "resolve-thread",
            "answer-thread",
        ];
        let mut held: Vec<ElementId> = held.map(ElementId::from).to_vec();
        let threads = self.threads().into_iter();
        for message in threads.flat_map(|thread| thread.messages) {
            let parts = ["message-text", "send-draft", "change-draft", "delete-draft"];
            held.extend(parts.map(|part| named(part, &message.id)));
        }
        for it in held {
            let at = cx.update(|window, _| window.try_find(it.clone()).map(|it| it.bounds()));
            assert!(
                at.is_none_or(|at| !at.intersects(&cross)),
                "{what}: {cross:?} on {it:?}, {at:?}"
            );
        }
        cross
    }

    /// What the button of the line where `thread` starts says. Its icon is always the comments'.
    fn line_says(&self, thread: &str, cx: &mut VisualTestContext) -> String {
        let button = named("threads", thread);
        cx.update(|window, _| {
            let icon = crate::icons::COMMENTS.glyph_id();
            let drawn = window.within(button.clone()).try_find(icon).is_some();
            assert!(drawn, "the comments' icon");
            let label = window.find(button).label().map(str::to_string);
            label.expect("a label")
        })
    }

    /// Whether that button has the mark of `new` messages.
    fn line_marks(&self, thread: &str, new: usize, cx: &mut VisualTestContext) -> bool {
        let button = named("threads", thread);
        cx.update(|window, _| {
            let mark = window.within(button).try_find(("threads-new", new));
            mark.is_some()
        })
    }

    fn click_line(&self, thread: &str, cx: &mut VisualTestContext) {
        let button = self.found(named("threads", thread), cx);
        cx.simulate_click(button.center(), Modifiers::default());
    }
}

#[gpui_kit::test]
fn the_bar_is_above_the_first_letter_selected(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("bar", cx);
    for wide in [1400., 640.] {
        note.resize(wide, 900., cx);
        let text = note.text(cx);
        // At the left of the text, further on the line, over several lines.
        for (from, to) in [("Sit on", " the port"), SHORT, ("only way", " as soon as")] {
            let what = format!("{wide}: {from}");
            note.select(from, to, cx);
            let bar = note.bar((from, to), false, &what, cx);
            let aside = f32::from(bar.left() - note.bounds(from, cx).left());
            assert!(aside.abs() <= 1., "{what}: {aside} aside");
            assert_eq!(note.text(cx), text, "{what}: nothing moved");
            note.press("escape", cx);
            assert_eq!(note.offered(cx), (false, false), "{what}");
            assert_eq!(note.text(cx), text, "{what}: nor once it is gone");
        }
    }
    // For a selection made by the keys too.
    note.press("v", cx);
    assert_eq!(note.offered(cx), (true, true));
    for (id, name) in [
        ("comment-selection", "Comment"),
        ("copy-selection", "Copy"),
        ("edit-selection", "Edit"),
    ] {
        let label = cx.update(|window, _| window.find(id).label().map(str::to_string));
        assert_eq!(label.as_deref(), Some(name));
    }
}

#[gpui_kit::test]
fn the_bar_of_a_word_at_the_end_of_a_line_stays_in_the_page(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("bar-end", cx);
    let start = NOTE.find("The boat").unwrap();
    for wide in [640., 480.] {
        note.resize(wide, 900., cx);
        let letters = note.letters("The boat", "\n\nSit on", cx);
        // The letter furthest right, but where a line wraps: the first one of the next line is
        // told at the end of the one above.
        let lines = letters.windows(3).enumerate().filter(|(ix, it)| {
            let on_a_line = it.iter().all(|letter| letter.top() == it[0].top());
            on_a_line && NOTE.as_bytes()[start + ix].is_ascii_alphabetic()
        });
        let right = |letter: &Bounds<Pixels>| f32::from(letter.left());
        let last = lines
            .map(|(_, it)| it[0])
            .max_by(|a, b| right(a).total_cmp(&right(b)))
            .unwrap();
        let from = last.origin + point(px(1.), last.size.height * 0.5);
        let to = note.starts("lighthouse", cx)[0];
        note.drag(from, to, cx);
        note.draw(cx);
        let (bar, page) = (note.found(BAR, cx), note.found("page", cx));
        assert!(
            last.left() + bar.size.width > page.right(),
            "{wide}: {last:?} has no room for {bar:?}"
        );
        assert!(
            bar.left() >= page.left() && bar.right() <= page.right(),
            "{wide}: {bar:?} in {page:?}"
        );
        assert!(bar.bottom() <= last.top(), "{wide}: {bar:?} on {last:?}");
        note.press("escape", cx);
    }
}

#[gpui_kit::test]
fn with_no_room_above_the_bar_is_under_the_selection_else_over_it(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("bar-under", cx);
    note.resize(640., 400., cx);
    let page = note.found("page", cx);
    let by = note.bounds(SHORT.0, cx).top() - page.top() - px(4.);
    note.wheel(page.center(), by.into(), cx);
    note.select(SHORT.0, SHORT.1, cx);
    let down = f32::from(note.bounds(SHORT.0, cx).top() - page.top());
    assert!(
        (0. ..10.).contains(&down),
        "the first line in sight: {down}"
    );
    note.bar(SHORT, true, "the first line", cx);
    note.press("escape", cx);

    // From above the page to below it.
    note.press("g g", cx);
    note.resize(640., 900., cx);
    note.select(LONG.0, LONG.1, cx);
    note.resize(640., 300., cx);
    note.draw(cx);
    let page = note.found("page", cx);
    let by = note.bounds(LONG.0, cx).top() - page.top() + px(60.);
    note.wheel(page.center(), by.into(), cx);
    note.draw(cx);
    assert_eq!(note.offered(cx), (true, true));
    let bar = note.found(BAR, cx);
    let down = f32::from(bar.top() - page.top());
    assert!((0. ..=8.).contains(&down), "{bar:?} in {page:?}");
    assert!(bar.bottom() <= page.bottom(), "{bar:?} in {page:?}");
}

#[gpui_kit::test]
fn the_bar_follows_the_page_as_it_scrolls(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("bar-scrolls", cx);
    for wide in [1400., 640.] {
        note.resize(wide, 400., cx);
        note.select(SHORT.0, SHORT.1, cx);
        let places = |cx: &mut VisualTestContext| {
            let bar = note.bar(SHORT, false, &format!("{wide}"), cx);
            (note.bounds(SHORT.0, cx).top(), bar)
        };
        let before = places(cx);
        let middle = note.found("page", cx).center();
        note.wheel(middle, 30., cx);
        let after = places(cx);
        assert_eq!(before.0 - after.0, px(30.), "{wide}: it scrolled");
        let moved = f32::from(before.1.top() - after.1.top());
        assert!((moved - 30.).abs() <= 1., "{wide}: the bar went {moved}");
        assert_eq!(before.1.left(), after.1.left(), "{wide}");
        // Out of the page with what is selected, and back.
        note.resize(wide, 300., cx);
        let middle = note.found("page", cx).center();
        for (by, offered) in [(5000., (false, false)), (-5000., (true, true))] {
            note.wheel(middle, by, cx);
            note.draw(cx);
            assert_eq!(note.offered(cx), offered, "{wide}: {by}");
        }
        note.press("escape", cx);
        assert_eq!(note.offered(cx), (false, false), "{wide}");
    }
}

#[gpui_kit::test]
fn the_cross_is_in_the_corner_of_its_card_and_closes_it(cx: &mut TestAppContext) {
    // Beside the text, then over it.
    for wide in [1400., 640.] {
        let (note, cx) = Note::open(&format!("cross-{wide}"), cx);
        let other = note.thread_on("Carry cash", cx);
        note.resize(wide, 800., cx);
        let closes = |id: &str, what: &str, cx: &mut VisualTestContext| {
            let what = format!("{wide}: {what}");
            let cross = note.cross(id, &what, cx);
            cx.simulate_click(cross.center(), Modifiers::default());
            assert_eq!((note.opened(cx), note.typed(cx)), (None, None), "{what}");
        };
        note.select(SHORT.0, SHORT.1, cx);
        cx.simulate_keystrokes("c");
        cx.simulate_input("Which one?");
        closes(NEW, "a new comment", cx);
        note.waits("kept", cx, |view| view.drafts() == 1);
        let mut threads = note.threads().into_iter();
        let made = threads.find(|thread| thread.id != other).unwrap();
        assert_eq!(made.passage.words, "port side");
        assert_eq!(made.messages[0].text, "Which one?");
        assert_eq!(made.messages[0].sent, None, "a draft");
        note.waits("found", cx, |view| view.found_at(&made.id).is_some());
        // The keys are the page's again.
        cx.simulate_keystrokes("] t");
        assert_eq!(note.opened(cx).as_ref(), Some(&made.id), "{wide}");
        closes(&made.id, "a draft", cx);
        cx.simulate_keystrokes("[ t");
        assert_eq!(note.opened(cx).as_ref(), Some(&other), "{wide}");
        closes(&other, "a thread", cx);
        cx.simulate_keystrokes("[ t");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("Ten.");
        closes(&other, "an answer", cx);
        note.waits("kept too", cx, |view| view.drafts() == 2);
    }
}

#[gpui_kit::test]
fn the_cross_stays_in_sight_as_a_thread_scrolls(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("cross-scrolls", cx);
    let thread = note.talk(SHORT, 20, cx);
    let last = note.messages(&thread).pop().unwrap();
    for wide in [1400., 640.] {
        let what = format!("{wide}");
        note.resize(wide, 600., cx);
        cx.simulate_keystrokes("] t");
        let card = note.found(named("thread", &thread), cx);
        let cross = note.cross(&thread, &what, cx);
        let end = note.found(named("message", &last), cx);
        assert!(end.top() > card.bottom(), "{what}: {end:?} in {card:?}");
        note.wheel(card.center(), 5000., cx);
        note.draw(cx);
        let end = note.found(named("message", &last), cx);
        assert!(end.bottom() <= card.bottom(), "{what}: {end:?} in {card:?}");
        assert_eq!(note.cross(&thread, &what, cx), cross, "{what}");
        cx.simulate_click(cross.center(), Modifiers::default());
        assert_eq!(note.opened(cx), None, "{what}");
    }
}

#[gpui_kit::test]
fn the_button_of_a_line_keeps_its_icon_and_closes_its_thread(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("line", cx);
    note.resize(1400., 800., cx);
    note.select(SHORT.0, SHORT.1, cx);
    cx.simulate_keystrokes("c");
    let shown = cx.update(|window, _| window.try_find(named("threads", NEW)).is_some());
    assert!(!shown, "none for a comment being written");
    cx.simulate_input("Which one?");
    cx.simulate_keystrokes("escape");
    note.waits("kept", cx, |view| {
        let open = view.opened().unwrap_or_default();
        !open.is_empty() && view.found_at(open).is_some()
    });
    let first = note.opened(cx).unwrap();
    assert_eq!(note.line_says(&first, cx), "Close  Esc");
    note.click_line(&first, cx);
    assert_eq!(note.opened(cx), None);
    assert_eq!(note.line_says(&first, cx), "1 thread");
    // Two threads on the line: one, the next, then none.
    let second = note.thread_on("lighthouse", cx);
    assert_eq!(note.line_says(&first, cx), "2 threads, 1 new");
    for (open, says) in [
        (Some(&first), "Next thread of this line"),
        (Some(&second), "Close  Esc"),
        (None, "2 threads, 1 new"),
    ] {
        note.click_line(&first, cx);
        assert_eq!(note.opened(cx).as_ref(), open);
        assert_eq!(note.line_says(&first, cx), says);
    }
}

#[gpui_kit::test]
fn the_button_of_a_line_counts_nothing_of_a_resolved_thread_open(cx: &mut TestAppContext) {
    let (note, cx) = Note::open("line-counts", cx);
    note.resize(1400., 800., cx);
    let first = note.answered_outside(SHORT.0);
    let second = note.answered_outside("lighthouse");
    note.waits("they come", cx, |view| {
        let found = |thread: &str| view.found_at(thread).is_some();
        view.unseen() == 2 && found(&first) && found(&second)
    });
    note.draw(cx);
    note.click_line(&first, cx);
    assert!(note.line_marks(&first, 2, cx), "both are open");
    note.turn_outside(&first, true);
    note.waits("resolved", cx, |view| {
        view.kept().iter().any(Thread::is_resolved)
    });
    note.draw(cx);
    assert_eq!(note.opened(cx).as_ref(), Some(&first), "still on screen");
    assert!(note.line_marks(&first, 1, cx), "the second's alone");
    // Left for the second, it is no more in the page.
    note.click_line(&first, cx);
    assert_eq!(note.opened(cx).as_ref(), Some(&second));
    assert!(note.line_marks(&second, 1, cx));
}
