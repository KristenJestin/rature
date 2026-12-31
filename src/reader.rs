//! The file being read: what it shows, where the reading stands, what changed since it was last
//! read, the search inside it, the passage selected where it is read ([`crate::selection`]), the
//! room its comments take beside it ([`crate::comment_view`]), and the block being edited.
//!
//! A note is read, or edited once asked (`Reader::edit`). Read, the pointer and the letters only
//! select, but for a task's box; edited, one block at a time holds the caret, and leaving it for
//! another, or for something else in the window, stays in Edit until it is left (`leave_edit`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui_kit::base::input::{
    Editor, EditorState, Input, InputEditorStyle, InputEvent, InputHighlighter, InputState,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::canvas_changes::BoardChanges;
use crate::canvas_view::{self, Camera, CanvasView};
use crate::comment_view::{self, CommentEvent, CommentView, plural};
use crate::config::{Config, Side};
use crate::delimited;
use crate::diff::{Changes, Mark};
use crate::document::{self, Block, Document, Links};
use crate::formats::{self, Content, Loaded, View};
use crate::fsio::{self, Update};
use crate::highlight::Highlighter;
use crate::html_page::{self, Leads};
use crate::icons;
use crate::kit::{focus_frame, placeholder, text_input};
use crate::list::{self, ListEdit};
use crate::live::{Caret, Commented, Edge, Fading, LiveBlock, LiveEvent};
use crate::load::{self, Against, Baseline, Done, Entrances, Generation, Old, fingerprint};
use crate::open_menu::{self, Place};
use crate::picking::{self, Inks, Marked, Picks, SELECTED, Stands, Traces};
use crate::render::{self, Click, Ctx, DataRow, Drawn, Host, Read, Under, Wanted};
use crate::selection::{self, Passage, Selection, Spot, Step};
use crate::slide_editor::{self, SlidesView};
use crate::start::key_hint;
use crate::state::{self, Opening, State};
use crate::table::TableEdit;
use crate::transition::{self, Arrival, Look};
use crate::whole::{self, Effect, Key, Replaced, Whole};
use crate::workspace::{DiscardDraft, OpenSettings, ToggleTree};
use crate::{comment_desk, drafts, files, format, slides, spoken, timing, watch, wikilink};
use gpui_design_system::field::{field_style, follow_theme};
use gpui_design_system::motion::{ENTER, MODAL};
use gpui_design_system::toast::Toast;
use gpui_design_system::{
    Button, Icon, Palette, Segmented, Type, enter, icon, palette, space, tipped, toast,
};
use gpui_servo::{HtmlView, HtmlViewEvent};

/// What `j` and `k` move.
const LINE: f32 = 64.;
/// The room left above a block scrolled to.
const ROOM: f32 = 24.;
/// How far beyond the window the page lays out its blocks, so that a scroll finds them ready.
const OVERDRAW: f32 = 800.;
/// How long typing rests before the block being edited is written.
const AUTOSAVE: Duration = Duration::from_millis(800);
/// How far the pointer moves, pressed, before it selects: less is a click.
const CLICK: f32 = 4.;
/// How often the page scrolls under a selection dragged past its edge, how much of the way past
/// it each time, and between how many pixels.
const EDGE: Duration = Duration::from_millis(16);
const EDGE_SHARE: f32 = 0.2;
const EDGE_STEP: (f32, f32) = (2., 40.);
/// In how many frames the end of a selection moved out of sight is laid out, at most.
const SHOWN_WITHIN: usize = 3;
/// What a letter with no use where a note is read says.
const READING: &str = "Reading. Press i to edit.";
/// How many changes `Ctrl-z` goes back over at most, and how much text they hold.
const CHANGES: usize = 200;
const CHANGED: usize = 8 * 1024 * 1024;
/// The page's padding either side of its text.
const SIDE: f32 = 32.;
/// Why a file that is not UTF-8 is not edited.
pub(crate) const NOT_UTF8: &str =
    "Not UTF-8 text: shown, never edited, so its bytes stay as they are";

actions!(
    reader,
    [
        LineDown,
        LineUp,
        HalfPageDown,
        HalfPageUp,
        PageDown,
        PageUp,
        Top,
        Bottom,
        OpenInNvim,
        Quit,
        Search,
        NextHit,
        PreviousHit,
        ClearSearch,
        NextChange,
        PreviousChange,
        MarkRead,
        SwitchBaseline,
        Back,
        Forward,
        EditBlock,
        StopEditing,
        UndoChange,
        RedoChange,
        Save,
        SaveAs,
        FoldAll,
        UnfoldAll,
        ToggleSection,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleView,
        StartSelection,
        EndSelection,
        CopySelection,
        SelectNextBlock,
        SelectPreviousBlock,
        SelectNextWord,
        SelectPreviousWord,
        ExtendToNextBlock,
        ExtendToPreviousBlock,
        ExtendToNextWord,
        ExtendToPreviousWord,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(keys());
}

/// The reader's keys, in its `Reader` context and those inside it.
pub fn keys() -> Vec<KeyBinding> {
    let at = Some("Reader");
    // After the reader's own, which they take the place of while a passage is selected.
    let selecting = Some("Reader && Selecting");
    let mut keys = vec![
        KeyBinding::new("j", LineDown, at),
        // On a canvas, the arrows move the cards selected (`canvas_view::bind_keys`).
        KeyBinding::new("down", LineDown, Some("Reader && !Canvas")),
        KeyBinding::new("k", LineUp, at),
        KeyBinding::new("up", LineUp, Some("Reader && !Canvas")),
        KeyBinding::new("ctrl-d", HalfPageDown, at),
        KeyBinding::new("ctrl-u", HalfPageUp, at),
        // On a canvas, Space held pans with a drag.
        KeyBinding::new("space", PageDown, Some("Reader && !Canvas")),
        KeyBinding::new("pagedown", PageDown, at),
        KeyBinding::new("shift-space", PageUp, Some("Reader && !Canvas")),
        KeyBinding::new("ctrl-b", PageUp, at),
        KeyBinding::new("pageup", PageUp, at),
        KeyBinding::new("g g", Top, at),
        KeyBinding::new("home", Top, at),
        KeyBinding::new("shift-g", Bottom, at),
        KeyBinding::new("end", Bottom, at),
        KeyBinding::new("e", OpenInNvim, at),
        KeyBinding::new("q", Quit, at),
        KeyBinding::new("ctrl-f", Search, at),
        KeyBinding::new("n", NextHit, at),
        KeyBinding::new("shift-n", PreviousHit, at),
        KeyBinding::new("escape", ClearSearch, at),
        KeyBinding::new("] c", NextChange, at),
        KeyBinding::new("[ c", PreviousChange, at),
        KeyBinding::new("m", MarkRead, at),
        KeyBinding::new("shift-d", SwitchBaseline, at),
        KeyBinding::new("ctrl-o", Back, at),
        KeyBinding::new("alt-left", Back, at),
        KeyBinding::new("ctrl-i", Forward, at),
        KeyBinding::new("alt-right", Forward, at),
        KeyBinding::new("i", EditBlock, at),
        KeyBinding::new("ctrl-z", UndoChange, Some("Reader && !Canvas && !Slides")),
        KeyBinding::new(
            "ctrl-shift-z",
            RedoChange,
            Some("Reader && !Canvas && !Slides"),
        ),
        KeyBinding::new("ctrl-y", RedoChange, Some("Reader && !Canvas && !Slides")),
        KeyBinding::new("ctrl-s", Save, at),
        KeyBinding::new("ctrl-shift-s", SaveAs, at),
        KeyBinding::new("z shift-m", FoldAll, at),
        KeyBinding::new("z shift-r", UnfoldAll, at),
        KeyBinding::new("z a", ToggleSection, at),
        KeyBinding::new("ctrl-=", ZoomIn, at),
        KeyBinding::new("ctrl-+", ZoomIn, at),
        KeyBinding::new("ctrl--", ZoomOut, at),
        KeyBinding::new("ctrl-0", ZoomReset, at),
        // On a canvas too: its board's keys leave `r` free.
        KeyBinding::new("r", ToggleView, at),
        KeyBinding::new("v", StartSelection, Some("Reader && !Canvas && !Slides")),
        KeyBinding::new("escape", EndSelection, selecting),
        KeyBinding::new("ctrl-c", CopySelection, selecting),
        KeyBinding::new("j", SelectNextBlock, selecting),
        KeyBinding::new("down", SelectNextBlock, selecting),
        KeyBinding::new("k", SelectPreviousBlock, selecting),
        KeyBinding::new("up", SelectPreviousBlock, selecting),
        KeyBinding::new("l", SelectNextWord, selecting),
        KeyBinding::new("right", SelectNextWord, selecting),
        KeyBinding::new("h", SelectPreviousWord, selecting),
        KeyBinding::new("left", SelectPreviousWord, selecting),
        KeyBinding::new("shift-j", ExtendToNextBlock, selecting),
        KeyBinding::new("shift-down", ExtendToNextBlock, selecting),
        KeyBinding::new("shift-k", ExtendToPreviousBlock, selecting),
        KeyBinding::new("shift-up", ExtendToPreviousBlock, selecting),
        KeyBinding::new("shift-l", ExtendToNextWord, selecting),
        KeyBinding::new("shift-right", ExtendToNextWord, selecting),
        KeyBinding::new("shift-h", ExtendToPreviousWord, selecting),
        KeyBinding::new("shift-left", ExtendToPreviousWord, selecting),
        KeyBinding::new("escape", StopEditing, Some("Editing")),
        KeyBinding::new("ctrl-enter", StopEditing, Some("Editing")),
        KeyBinding::new("ctrl-s", Save, Some("Editing")),
        KeyBinding::new("ctrl-shift-s", SaveAs, Some("Editing")),
        KeyBinding::new("escape", ClearSearch, Some("SearchBar")),
    ];
    keys.extend(comment_view::keys());
    keys
}

/// A place the back and forward keys return to: a file, the top-level block at the top of the
/// page, and how far into it.
type Visit = (PathBuf, usize, f32);

/// One step through the history, back or forward: the place taken from that side, and `here`,
/// the place left, kept on the other for the step the other way. Nothing moves when there is
/// nowhere to step to.
fn step(
    direction: NavigationDirection,
    back: &mut Vec<Visit>,
    forward: &mut Vec<Visit>,
    here: Option<Visit>,
) -> Option<Visit> {
    let (from, to) = match direction {
        NavigationDirection::Back => (back, forward),
        NavigationDirection::Forward => (forward, back),
    };
    let place = from.pop()?;
    to.extend(here);
    Some(place)
}

/// The step a mouse button asks for: its side buttons, back and forward, as GPUI names them on
/// X11 (buttons 8 and 9) and on Wayland (`BTN_SIDE` and `BTN_BACK`, `BTN_EXTRA` and
/// `BTN_FORWARD`).
pub fn navigation(button: MouseButton) -> Option<NavigationDirection> {
    match button {
        MouseButton::Navigate(direction) => Some(direction),
        _ => None,
    }
}

/// What names the file `target`, which a page of `folder` links to, when it is not opened: its path
/// from there, as the page's own links are written; elsewhere, its name alone.
fn name_from(folder: &Path, target: &Path) -> String {
    let named = match target.strip_prefix(folder) {
        Ok(path) => path.as_os_str(),
        Err(_) => target.file_name().unwrap_or_default(),
    };
    named.to_string_lossy().into_owned()
}

/// How many blank rows, each `high`, end a list of `count` rows, to keep `room` at least under the
/// last: as rows, since `uniform_list` draws none over its bottom padding, wherever it is scrolled.
fn blank_rows(count: usize, room: f32, high: Pixels) -> usize {
    match count {
        0 => 0,
        _ => (room / f32::from(high)).ceil() as usize,
    }
}

pub enum ReaderEvent {
    Opened(PathBuf),
    MarkedRead(PathBuf),
    /// A file is to be chosen for the comments of this one, no more there.
    Attach(PathBuf),
    /// Who signs the comments is to be changed, in the settings.
    Signature,
}

impl EventEmitter<ReaderEvent> for Reader {}

/// Where to put the reading position once a file is shown.
#[derive(Clone)]
pub enum Jump {
    Top,
    /// A top-level block, and how far into it.
    Block(usize, f32),
    /// Where the file was left last time, else its top.
    Restore,
    Anchor(String),
    Line(usize),
}

/// A file of code, shown in an editor: it is changed where it is read.
struct CodeFile {
    field: Entity<EditorState>,
    /// The text as the file holds it: as read, or as last written.
    on_disk: String,
    /// The editor's text when it was given `on_disk`: it differs only once something is typed.
    shown: String,
    autosave: Option<Task<()>>,
    _events: Subscription,
}

/// A file's raw view: its text in an editor that is never typed in, for it to be selected and
/// copied, coloured as its kind.
struct RawFile {
    field: Entity<EditorState>,
    /// The text the editor was given: the same one read again is not given again.
    text: Arc<str>,
    /// How high the editor stands, as last drawn: what a page of the keys scrolls.
    height: Pixels,
}

/// What a block is edited in: its text, or a table's cells.
#[derive(Clone)]
enum Field {
    Text(Entity<LiveBlock>),
    Table(Entity<TableEdit>),
    List(Entity<ListEdit>),
}

impl Field {
    fn value(&self, cx: &App) -> String {
        match self {
            Field::Text(field) => field.read(cx).value().to_string(),
            Field::Table(table) => table.read(cx).value(cx),
            Field::List(list) => list.read(cx).value(cx),
        }
    }

    fn set_value(&self, text: String, cx: &mut App) {
        match self {
            Field::Text(field) => field.update(cx, |field, cx| field.set_value(text, cx)),
            Field::Table(table) => table.update(cx, |table, _| table.set_value(text)),
            Field::List(list) => list.update(cx, |list, _| list.set_value(text)),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Field::Text(field) => field.read(cx).focus_handle().clone(),
            Field::Table(table) => table.read(cx).focus_handle(cx),
            Field::List(list) => list.read(cx).focus_handle(cx),
        }
    }

    /// What of the block's source is selected, or where the caret is; and whether what is selected
    /// is found again where the block is read: a table's cell and a list's line are not.
    fn chosen(&self, cx: &App) -> (std::ops::Range<usize>, bool) {
        let caret = match self {
            Field::Text(field) => {
                let chosen = field.read(cx).selection();
                let keeps = !chosen.is_empty();
                return (chosen, keeps);
            }
            Field::Table(table) => table.read(cx).caret(cx),
            Field::List(list) => list.read(cx).caret(cx),
        };
        (caret..caret, false)
    }

    /// Whether the block hears by itself a press at `position`, `beside` when it is out of the
    /// column its text is in.
    fn hears(&self, position: Point<Pixels>, beside: bool, cx: &App) -> bool {
        match self {
            Field::Text(field) => field.read(cx).is_over(position),
            // Its markers and its tools are its own too.
            Field::Table(_) | Field::List(_) => !beside,
        }
    }

    /// The text nearest to `event`, a press beside the block, takes it.
    fn press(&self, event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
        match self {
            Field::Text(field) => field.update(cx, |field, cx| field.mouse_down(event, window, cx)),
            Field::Table(table) => table.update(cx, |table, cx| table.press(event, window, cx)),
            Field::List(list) => list.update(cx, |list, cx| list.press(event, window, cx)),
        }
    }

    /// The button held since a press beside the block, the pointer is at `position`.
    fn drag_to(&self, position: Point<Pixels>, window: &Window, cx: &mut App) {
        match self {
            Field::Text(field) => field.update(cx, |f, cx| f.drag_to(position, window, cx)),
            Field::Table(table) => table.update(cx, |t, cx| t.drag_to(position, window, cx)),
            Field::List(list) => list.update(cx, |l, cx| l.drag_to(position, window, cx)),
        }
    }

    fn let_go(&self, cx: &mut App) {
        match self {
            Field::Text(field) => field.update(cx, |field, _| field.let_go()),
            Field::Table(table) => table.update(cx, |table, cx| table.let_go(cx)),
            Field::List(list) => list.update(cx, |list, cx| list.let_go(cx)),
        }
    }

    /// What of the block's source is commented.
    fn mark(&self, marks: Vec<Commented>, cx: &mut App) {
        match self {
            Field::Text(field) => field.update(cx, |field, cx| field.mark(marks, cx)),
            Field::Table(table) => table.update(cx, |table, cx| table.mark(&marks, cx)),
            Field::List(list) => list.update(cx, |list, cx| list.mark(&marks, cx)),
        }
    }

    fn close(&self, cx: &mut App) {
        match self {
            Field::Text(field) => field.update(cx, |field, cx| field.close(cx)),
            Field::Table(table) => table.update(cx, |table, cx| table.close(cx)),
            Field::List(list) => list.update(cx, |list, cx| list.close(cx)),
        }
    }

    fn set_whole(&self, whole: bool, cx: &mut App) {
        match self {
            Field::Text(field) => field.update(cx, |field, cx| field.set_whole(whole, cx)),
            Field::Table(table) => table.update(cx, |table, cx| table.set_whole(whole, cx)),
            Field::List(list) => list.update(cx, |list, cx| list.set_whole(whole, cx)),
        }
    }

    /// The caret at the block's start or its end: a table's first cell or last, a list's first
    /// line or last, out of the one that had it. A paragraph's own move put it there already.
    fn enter_edge(&self, end: bool, window: &mut Window, cx: &mut App) {
        match self {
            Field::Text(_) => {}
            Field::Table(table) => table.update(cx, |table, cx| table.enter_edge(end, window, cx)),
            Field::List(list) => list.update(cx, |list, cx| list.enter_edge(end, window, cx)),
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            Field::Text(field) => field.clone().into_any_element(),
            Field::Table(table) => table.clone().into_any_element(),
            Field::List(list) => list.clone().into_any_element(),
        }
    }
}

struct Editing {
    /// One for each block edited: what is written of it is undone at once where it is read.
    id: u64,
    block: usize,
    /// The block's source as last written: what is looked for in the file to replace it.
    original: String,
    field: Field,
    autosave: Option<Task<()>>,
    _events: Subscription,
}

/// A block just edited, until it is read again.
struct Closing {
    block: usize,
    field: Field,
    /// The note was left to be read: the block is selected in while its marks fade out.
    fade: Option<Fade>,
    /// Its marks are gone.
    ended: bool,
    _end: Task<()>,
}

/// The text of a block whose marks fade out, and where it is in the note it was last written in.
struct Fade {
    /// The fingerprint of that note: the page may not have read it yet.
    of: u64,
    start: usize,
    text: String,
}

/// Where the note was last clicked, or its caret left.
struct Left {
    /// The fingerprint of the note `at` is a place of.
    of: u64,
    at: std::ops::Range<usize>,
    /// What is there was selected in the block left: it is selected where it is read.
    keeps: bool,
}

/// A change Rature wrote in the note: `was` at `at`, `now` since.
struct Change {
    /// The block edited it was typed in ([`Editing::id`]); 0 for what is not typed.
    edit: u64,
    at: usize,
    was: String,
    now: String,
    /// The fingerprints of the note before it and since.
    before: u64,
    after: u64,
}

impl Change {
    /// Where it is in the note `file`, `undone` or not: where it was made, else where its text is
    /// alone; none when it is not known any more.
    fn place(&self, file: &str, undone: bool) -> Option<usize> {
        let (text, of) = match undone {
            true => (&self.was, self.before),
            false => (&self.now, self.after),
        };
        if text.is_empty() {
            return (fingerprint(file) == of).then_some(self.at);
        }
        if file
            .get(self.at..)
            .is_some_and(|rest| rest.starts_with(text.as_str()))
        {
            return Some(self.at);
        }
        let mut found = file.match_indices(text.as_str()).map(|(at, _)| at);
        found.next().filter(|_| found.next().is_none())
    }
}

/// A passage selected where it is read.
struct Selected {
    places: Selection,
    passage: Passage,
}

/// The left button held on the page.
struct Press {
    /// Where it was pressed, and what is there of the page as it reads.
    from: Point<Pixels>,
    anchor: std::ops::Range<usize>,
    /// Where the pointer is now.
    now: Point<Pixels>,
    /// It moved further than a click does: it selects.
    selects: bool,
    /// The page did not know its places yet, instead of `anchor`.
    held: Option<Held>,
}

/// A press on the note, and the drag from it, before the page read what was just written: where
/// they are written in that note, for them to select once it is read.
struct Held {
    /// The fingerprint of that note.
    of: u64,
    clicks: usize,
    from: Spot,
    to: Option<Spot>,
}

/// What a button of the bar does to the reader.
type Run = fn(&mut Reader, &mut Window, &mut Context<Reader>);

/// The ⚙ button, in the tree's header or the content's bar: its tip, and what it asks the
/// window, `Ctrl-,`'s own action, so that it does what the key does.
pub(crate) fn settings_button() -> (&'static str, Box<dyn Action>) {
    ("Settings  Ctrl-,", Box::new(OpenSettings))
}

pub struct Reader {
    path: Option<PathBuf>,
    /// The file shown is a draft (`drafts`): a blank note not saved yet, which no list of the
    /// files read keeps and nothing compares.
    draft: bool,
    /// The ink formulas were drawn in: a theme with another draws them again.
    ink: String,
    content: Content,
    /// A file opened and not read yet: nothing is shown of the one before.
    loading: bool,
    /// The file is UTF-8 text, which may be edited and written back.
    editable: bool,
    baseline: Baseline,
    /// The file as the baseline has it, and how the file now differs from it.
    before: Option<(Arc<Document>, Changes)>,
    /// The version compared to, parsed: the next change of the file does not parse it again.
    old: Option<Old>,
    /// How the canvas shown differs from its baseline, once compared.
    canvas_changes: Option<Arc<BoardChanges>>,
    /// A comparison of the canvas came while its board was writing it: made again once the
    /// write ends.
    compare_held: bool,
    /// The reads of the file asked for, and the comparisons: only the latest result is shown.
    loads: Generation,
    compares: Generation,
    /// `D` asked for git's version: said once its comparison is known.
    switching: bool,
    /// Where to go once the file being read is shown.
    pending_jump: Option<Jump>,
    /// Cards of the canvas being read to frame once its board is shown (`--show`).
    pending_show: Option<Vec<String>>,
    /// A block to edit again once the file being read is shown, and where its caret goes: a
    /// paragraph become a list, the note typed over whole. `usize::MAX` is the last block.
    pending_edit: Option<(usize, Caret)>,
    /// The window, which the work done off the main thread comes back to.
    window: AnyWindowHandle,
    /// The fingerprint of each top-level block, and which of them rise into place.
    prints: Vec<u64>,
    entrances: Entrances,
    /// The page of the file just opened fading in as it rises into place, and its path in the
    /// bar fading in.
    page: Arrival,
    crumbs: Arrival,
    /// The diagrams and code's colours the file shows.
    drawn: Drawn,
    /// The animations the page no longer shows: GPUI keeps each frame it drew of them until the
    /// window, at its next frame, is told to let go.
    retired: Vec<Arc<RenderImage>>,
    /// The link under the last click.
    clicked_link: Option<String>,
    /// What leads to the note embedded in the page that the last click fell in.
    clicked_frame: Option<String>,
    /// The last click fell on an image drawn: its block is not edited for it.
    clicked_image: bool,
    folded: HashSet<Vec<usize>>,
    /// The lines a JSON or YAML tree shows, its folds left out.
    data_lines: Rc<Vec<DataRow>>,
    /// The folder's tree, if there is one: the side it stands on and whether it is shown.
    tree: Option<(Side, bool)>,
    /// The window's "Open" menu, drawn in the bar beside the path while the tree's header is not
    /// where it stands (`open_menu::place`).
    open_menu: Option<AnyView>,
    /// The page's blocks, of which only those in sight are built.
    list: ListState,
    /// The rows of a CSV file or of a JSON or YAML tree, all as high.
    rows: UniformListScrollHandle,
    /// A CSV file's table, scrolled sideways with its head.
    sideways: ScrollHandle,
    /// The cell of a CSV file selected, its row and its column: shown whole under the table.
    cell: Option<(usize, usize)>,
    focus: FocusHandle,
    watch: Option<(notify::RecommendedWatcher, Task<()>)>,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    search_field: Entity<InputState>,
    searching: bool,
    query: String,
    /// The note is edited, no more only read: until `Esc`, `Ctrl-Enter` or "Read".
    edit: bool,
    editing: Option<Editing>,
    /// How many blocks were edited.
    edits: u64,
    left: Option<Left>,
    /// The note's raw text was left to edit it: once it is read as it is drawn, it is.
    pending_start: bool,
    /// What Rature wrote in the note, the last one last, and what of it was undone.
    done: Vec<Change>,
    undone: Vec<Change>,
    /// Where a change was undone or made again, to be shown once the note is read again.
    pending_sight: Option<usize>,
    /// The passage selected where the note is read, and where its texts are drawn, for the
    /// pointer to find them.
    selected: Option<Selected>,
    traces: Traces,
    /// The comments beside the note, and where the passages they are on start.
    comments: Entity<CommentView>,
    stands: Stands,
    press: Option<Press>,
    /// The page scrolling under a selection dragged past its edge.
    edge: Option<Task<()>>,
    /// The button was just let go of a selection: the click it makes is none.
    dragged: bool,
    /// The whole note selected by Ctrl-a in the block being edited.
    whole: Option<Whole>,
    /// The whole note last replaced, which one undo writes back, and the note as it was last
    /// read then, marked read again with it.
    replaced: Option<(Replaced, Option<String>)>,
    code: Option<CodeFile>,
    /// The view the file is shown in, as it was left (`State::view`).
    view: View,
    /// The editor a raw view is shown in, while one is.
    raw: Option<RawFile>,
    /// An HTML file's page, rendered by Servo, while one is shown.
    html: Option<(Entity<HtmlView>, Subscription)>,
    /// The board a canvas is drawn on, while one is shown.
    board: Option<Entity<CanvasView>>,
    /// The slides a deck is shown and built on, while one is.
    deck: Option<Entity<SlidesView>>,
    /// The folder shown beside the reader, the tree's: where a page's wikilinks' names are looked
    /// for.
    shown: Option<PathBuf>,
    /// The boards the canvases a page embeds are drawn on, read only, by their place among them,
    /// with their file.
    boards: HashMap<usize, (PathBuf, Entity<CanvasView>)>,
    /// The files a page embeds, watched through their folders: one changed reads the page again.
    embedded: HashSet<PathBuf>,
    embeds_watch: Option<(watch::Folders, Task<()>, Task<()>)>,
    /// The last click fell on a canvas embedded in the page: what it opens, Ctrl held or not.
    clicked_open: Option<String>,
    /// A block just edited, its marks fading out before it is read again.
    closing: Option<Closing>,
    /// The button was let go before the note was read as it was just written.
    held: Option<Held>,
    /// Blocks read again after an edit: they are back in place, they do not rise into it.
    settled: HashSet<u64>,
    zoom: f32,
    /// The zoom the blocks were last laid out at.
    zoomed: f32,
    /// How wide the page's list is, measured in each frame just before its blocks are laid out in
    /// it.
    wide: Rc<Cell<Pixels>>,
    /// The page's size as last laid out, what its comments take included.
    page_size: Rc<Cell<Size<Pixels>>>,
    /// The config the page was last shown with: a change from the settings, or the file
    /// edited by hand, lays it out again or compares it again.
    configured: Config,
    _subscriptions: Vec<Subscription>,
}

impl Reader {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_field = cx.new(|cx| {
            let mut field = InputState::new(window, cx).placeholder("Search this file");
            follow_theme(&mut field, cx);
            field
        });
        let focus = cx.focus_handle();
        let (list, stands) = (
            ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            Stands::default(),
        );
        let comments =
            cx.new(|cx| CommentView::new(focus.clone(), list.clone(), stands.clone(), window, cx));
        let subscriptions = vec![
            cx.observe(&comments, |this: &mut Self, _, cx| {
                this.mark_field(cx);
                cx.notify()
            }),
            // Edited, the note takes its caret back with the keys.
            cx.on_focus(&focus, window, |this, window, cx| this.resume(window, cx)),
            cx.subscribe_in(&comments, window, Self::comment_event),
            // Space let go where the page does not hear it: a canvas would pan at every drag.
            cx.on_focus_out(&focus, window, |this, _, _, cx| this.let_go_of_space(cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.let_go_of_space(cx);
                }
            }),
            cx.subscribe_in(
                &search_field,
                window,
                |this, field, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.query = field.read(cx).value().to_lowercase();
                        if let Some(board) = &this.board {
                            board.update(cx, |board, cx| board.search(&this.query, cx));
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.searching = false;
                        // On a canvas, Enter frames the first card found.
                        if !this.board_match(true, !shift, cx) {
                            this.next_hit(!shift, window, cx);
                        }
                        window.focus(&this.focus, cx);
                    }
                    _ => {}
                },
            ),
            // Each frame of a theme's cross-fade touches it: drawn again only for a new ink.
            // The kit's palette in use (`Colours`), its global: `theme::Theme`, a look the
            // application gives, never is one, and would never be heard.
            cx.observe_global::<gpui_design_system::theme::Colours>(|this, cx| {
                if this.ink != render::ink(cx) {
                    this.restyle(cx)
                }
            }),
            cx.observe_global::<Config>(Self::configured),
        ];
        let now = cx.background_executor().now();
        Self {
            path: None,
            draft: false,
            ink: render::ink(cx),
            content: Content::Empty,
            loading: false,
            editable: false,
            baseline: Baseline::LastRead,
            before: None,
            old: None,
            canvas_changes: None,
            compare_held: false,
            loads: Generation::default(),
            compares: Generation::default(),
            switching: false,
            pending_jump: None,
            pending_show: None,
            pending_edit: None,
            window: window.window_handle(),
            prints: Vec::new(),
            entrances: Entrances::new(now, ENTER),
            page: Arrival::default(),
            crumbs: Arrival::default(),
            drawn: Drawn::default(),
            retired: Vec::new(),
            clicked_link: None,
            clicked_frame: None,
            clicked_image: false,
            folded: HashSet::new(),
            data_lines: Rc::default(),
            list,
            rows: UniformListScrollHandle::new(),
            sideways: ScrollHandle::new(),
            cell: None,
            focus,
            watch: None,
            back: Vec::new(),
            forward: Vec::new(),
            search_field,
            tree: None,
            open_menu: None,
            searching: false,
            query: String::new(),
            edit: false,
            editing: None,
            edits: 0,
            left: None,
            pending_start: false,
            done: Vec::new(),
            undone: Vec::new(),
            pending_sight: None,
            selected: None,
            traces: Traces::default(),
            comments,
            stands,
            press: None,
            edge: None,
            dragged: false,
            whole: None,
            replaced: None,
            code: None,
            view: View::Drawn,
            raw: None,
            html: None,
            board: None,
            deck: None,
            shown: None,
            boards: HashMap::new(),
            embedded: HashSet::new(),
            embeds_watch: None,
            clicked_open: None,
            closing: None,
            held: None,
            settled: HashSet::new(),
            zoom: 1.,
            zoomed: 1.,
            wide: Rc::default(),
            page_size: Rc::default(),
            configured: cx.global::<Config>().clone(),
            _subscriptions: subscriptions,
        }
    }

    /// The config changed: what it changes of the page is done again. The text's font draws the
    /// diagrams' labels too, so they are drawn again with it; the change marks on or off compare
    /// the file again.
    fn configured(&mut self, cx: &mut Context<Self>) {
        let now = cx.global::<Config>().clone();
        let was = std::mem::replace(&mut self.configured, now.clone());
        if was.changes != now.changes {
            self.compare(cx);
        }
        if was.font != now.font {
            self.restyle(cx);
        } else if (was.font_size, &was.code_font, was.column)
            != (now.font_size, &now.code_font, now.column)
        {
            self.list.remeasure();
        }
        cx.notify();
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The keys went elsewhere: Space, if held on a canvas, is let go there.
    fn let_go_of_space(&mut self, cx: &mut Context<Self>) {
        if let Some(board) = &self.board {
            board.update(cx, |board, cx| board.hold_space(false, cx));
        }
    }

    pub fn set_tree(&mut self, tree: Option<(Side, bool)>, cx: &mut Context<Self>) {
        self.tree = tree;
        cx.notify();
    }

    pub fn set_open_menu(&mut self, menu: AnyView) {
        self.open_menu = Some(menu);
    }

    /// The folder shown beside the reader is now `shown`: a page's wikilinks' names are looked for
    /// there, the page read again to find them.
    pub fn set_folder(&mut self, shown: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        self.show_comments(cx);
        if matches!(self.content, Content::Markdown(_) | Content::Slides(_)) {
            self.reload(cx);
        }
    }

    /// The comments of the note shown stand beside it: a Markdown note, drawn.
    fn show_comments(&mut self, cx: &mut Context<Self>) {
        let shown = match (&self.path, &self.content) {
            (Some(note), Content::Markdown(doc)) => Some((
                comment_desk::Place {
                    note: note.clone(),
                    folder: self.shown.clone(),
                },
                doc.clone(),
            )),
            _ => None,
        };
        self.comments
            .update(cx, |comments, cx| comments.show(shown, cx));
    }

    fn comment_event(
        &mut self,
        _: &Entity<CommentView>,
        event: &CommentEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            CommentEvent::Follow(link) => self.asked(link, window, cx),
            CommentEvent::Reveal(block) => {
                self.reveal(*block);
                cx.notify();
            }
            CommentEvent::Attach(note) => cx.emit(ReaderEvent::Attach(note.clone())),
            CommentEvent::Settings => cx.emit(ReaderEvent::Signature),
        }
    }

    /// `c`: a comment on what is selected, written beside it.
    fn comment(&mut self, _: &comment_view::Comment, window: &mut Window, cx: &mut Context<Self>) {
        let Some(passage) = self.passage().cloned() else {
            return;
        };
        // Before the selection goes: the comment takes the place it had.
        self.comments
            .update(cx, |comments, cx| comments.comment(&passage, window, cx));
        self.end_selecting(cx);
    }

    fn next_thread(&mut self, forward: bool, cx: &mut Context<Self>) {
        let comments = self.comments.clone();
        if !comments.update(cx, |comments, cx| comments.step(forward, cx)) {
            self.say("No comment on this note", cx);
        }
    }

    /// `page` hearing what the comments' keys do.
    fn on_comments(page: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        use comment_view as keys;
        page.on_action(cx.listener(Self::comment))
            .on_action(cx.listener(|this, _: &keys::NextThread, _, cx| this.next_thread(true, cx)))
            .on_action(
                cx.listener(|this, _: &keys::PreviousThread, _, cx| this.next_thread(false, cx)),
            )
            .on_action(cx.listener(|this, _: &keys::EnterThread, window, cx| {
                this.comments
                    .update(cx, |comments, cx| comments.enter(window, cx))
            }))
            .on_action(cx.listener(|this, _: &keys::ResolveThread, _, cx| {
                this.comments
                    .update(cx, |comments, cx| comments.resolve_open(cx))
            }))
            .on_action(cx.listener(|this, _: &keys::DeleteThread, _, cx| {
                this.comments
                    .update(cx, |comments, cx| comments.delete_open(cx))
            }))
            .on_action(cx.listener(|this, _: &keys::ToggleComments, _, cx| {
                this.comments
                    .update(cx, |comments, cx| comments.toggle_list(cx))
            }))
            .on_action(cx.listener(|this, _: &keys::SendAll, window, cx| {
                this.comments
                    .update(cx, |comments, cx| comments.send_all(window, cx))
            }))
            .on_action(cx.listener(|this, _: &keys::NextRow, _, cx| {
                this.comments
                    .update(cx, |comments, cx| comments.move_row(true, cx))
            }))
            .on_action(cx.listener(|this, _: &keys::PreviousRow, _, cx| {
                this.comments
                    .update(cx, |comments, cx| comments.move_row(false, cx))
            }))
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The name of the file at `path`, as the bar shows it.
    fn name(&self, path: &Path) -> String {
        match self.draft {
            true => drafts::title(path),
            false => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    /// Whether the page shown is a draft, a blank note not saved yet.
    pub fn is_draft(&self) -> bool {
        self.draft
    }

    pub fn document(&self) -> Option<&Document> {
        match &self.content {
            Content::Markdown(doc) => Some(doc),
            _ => None,
        }
    }

    /// Shows no file: a folder opened without a page to show first.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.put_down(cx);
        self.path = None;
        self.draft = false;
        self.watch = None;
        self.before = None;
        self.old = None;
        self.canvas_changes = None;
        self.loading = false;
        // What was being read is not shown when it comes.
        self.loads.next();
        self.compares.next();
        self.pending_jump = None;
        self.pending_show = None;
        self.forget_edits(cx);
        self.set_content(Content::Empty, Vec::new(), cx);
    }

    /// Another file is shown, or none: it is read, with nothing to undo.
    fn forget_edits(&mut self, cx: &mut Context<Self>) {
        self.set_edit(false, cx);
        self.left = None;
        self.pending_edit = None;
        self.pending_start = false;
        self.pending_sight = None;
        self.done.clear();
        self.undone.clear();
    }

    /// Shows the file at `path`, follows its changes, and puts the reading position where
    /// `jump` says; among the recent files when it is opened at the top (`opening`).
    pub fn open(
        &mut self,
        path: PathBuf,
        jump: Jump,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !transition::moves(self.path.as_deref(), &path) {
            // Shown already, maybe gone to from inside the folder: asked for at the top now, it
            // joins the recent ones all the same.
            if opening == Opening::Top && !self.draft {
                cx.global_mut::<State>().showing(&path, opening);
                cx.global::<State>().save();
            }
            self.jump(jump, window, cx);
            return;
        }
        self.finish_editing(window, cx);
        self.take_keys_from_page(window, cx);
        self.put_down(cx);
        self.replaced = None;
        self.forget_edits(cx);
        self.draft = drafts::is_draft(&path);
        let watched = timing::time("  open: watcher made", || watch::file(&path));
        self.watch = match watched {
            Ok((watcher, mut changes)) => {
                let task = cx.spawn(async move |this, cx| {
                    while changes.next().await.is_some() {
                        // A burst of writes is read once.
                        while changes.try_recv().is_ok() {}
                        if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                            break;
                        }
                    }
                });
                Some((watcher, task))
            }
            Err(error) => {
                eprintln!("rature: {}: not followed: {error}", path.display());
                None
            }
        };
        self.path = Some(path.clone());
        self.code = None;
        self.raw = None;
        // As it was left; a draft, never kept, is drawn.
        self.view = match self.draft {
            true => View::Drawn,
            false => cx.global::<State>().view(&path),
        };
        self.folded.clear();
        self.drawn.toggled.clear();
        // Nothing of the file before is shown while this one is read.
        self.loading = true;
        self.pending_show = None;
        self.editable = false;
        self.before = None;
        self.old = None;
        self.canvas_changes = None;
        self.prints.clear();
        self.set_content(Content::Empty, Vec::new(), cx);
        self.list.reset(0);
        self.rows = UniformListScrollHandle::new();
        self.sideways = ScrollHandle::new();
        self.cell = None;
        let now = cx.background_executor().now();
        self.entrances.opened(now);
        // The path changes now; the page arrives once it is read.
        self.crumbs.play(now, cx.reduce_motion());
        self.reload(cx);
        // Kept at once: a window killed rather than closed still lists it. A draft is listed
        // as one, on the start page, never among the files read.
        if !self.draft {
            let state = cx.global_mut::<State>();
            state.showing(&path, opening);
            // Shown raw again: kept as long as a position is.
            if self.view == View::Raw {
                state.set_view(&path, View::Raw);
            }
            timing::time("  open: state saved", || cx.global::<State>().save());
            cx.emit(ReaderEvent::Opened(path));
        }
        self.jump(jump, window, cx);
    }

    /// Shows the new, empty file at `path` (a draft, or a note made in the tree), its first line
    /// edited once it is read.
    pub fn open_new(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open(path, Jump::Top, Opening::Inside, window, cx);
        if self.loading {
            self.pending_edit = Some((0, Caret::Start));
            self.set_edit(true, cx);
        }
    }

    /// Throws the draft shown away: what was typed is not written, and the page shows nothing.
    /// Its path, for the draft to be removed.
    pub fn drop_draft(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        if !self.draft {
            return None;
        }
        let path = self.path.clone()?;
        self.abandon_editing(cx);
        self.close(cx);
        self.forget(&path);
        // Its comments go with it: they are on what no one else has.
        if let Some(desk) = comment_desk::desk(cx) {
            desk.update(cx, |desk, cx| desk.forget(&path, cx)).detach();
        }
        Some(path)
    }

    /// `from` was renamed `to`: the back and forward keys lead to the new path, and the file shown,
    /// when it is `from` or inside it, is read again there at the same place. What was being
    /// written in it was written before the rename ([`Reader::put_down`]).
    pub fn moved(&mut self, from: &Path, to: &Path, window: &mut Window, cx: &mut Context<Self>) {
        for (path, ..) in self.back.iter_mut().chain(self.forward.iter_mut()) {
            if let Some(new) = files::moved(path, from, to) {
                *path = new;
            }
        }
        let Some(new) = self.path.as_deref().and_then(|p| files::moved(p, from, to)) else {
            return;
        };
        let (block, within) = self.position(cx);
        let edited = self.edited(cx);
        // The old path is not there any more: nothing is put down, nor kept, under it.
        self.abandon_editing(cx);
        self.path = None;
        // Where the recent ones list it, it was renamed already (`State::moved`).
        self.open(new, Jump::Block(block, within), Opening::Inside, window, cx);
        self.edit_on(edited, window, cx);
    }

    /// `gone` was deleted: the back and forward keys do not lead into it, and the file shown, when
    /// it is `gone` or inside it, is shown no more.
    pub fn removed(&mut self, gone: &Path, cx: &mut Context<Self>) {
        self.back.retain(|(p, ..)| !p.starts_with(gone));
        self.forward.retain(|(p, ..)| !p.starts_with(gone));
        if self.path.as_deref().is_some_and(|p| p.starts_with(gone)) {
            self.abandon_editing(cx);
            self.path = None;
            self.close(cx);
        }
    }

    /// The block being edited let go, what was typed in it not written.
    fn abandon_editing(&mut self, cx: &mut Context<Self>) {
        self.whole = None;
        if let Some(editing) = self.editing.take() {
            editing.field.close(cx);
            self.keep_built(editing.block, None);
        }
    }

    /// The file at `path` is no more: the back and forward keys do not lead to it.
    fn forget(&mut self, path: &Path) {
        self.back.retain(|(p, ..)| p != path);
        self.forward.retain(|(p, ..)| p != path);
    }

    /// Reads the file again, off the main thread: read, parsed, its formulas drawn, its links
    /// checked and compared to its baseline there, put in place here once done, unless the file
    /// was asked for again meanwhile. The reading position is kept: what is above it rarely moves
    /// while a document grows below it.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let (load, compare) = (self.loads.next(), self.compares.next());
        let (ink, baseline, cached) = (render::ink(cx), self.baseline(cx), self.old.clone());
        let (view, shown) = (self.view, self.shown.clone());
        let work = cx.background_executor().spawn(async move {
            timing::mark("  file read begins, off the main thread");
            let done = load::load(path, ink, view, shown, baseline, cached);
            timing::mark("  file read ends, off the main thread");
            done
        });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let done = work.await;
            timing::mark("  file read picked up by the main thread");
            cx.update_window(window, |_, window, cx| {
                this.update(cx, |this, cx| this.loaded(load, compare, done, window, cx))
            })
            .ok();
        })
        .detach();
    }

    /// A file read off the main thread: shown, if it is still the one asked for.
    fn loaded(
        &mut self,
        load: u64,
        compare: u64,
        done: Done,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.loads.is_current(load) || self.path.as_deref() != Some(done.path.as_path()) {
            return;
        }
        let started = Instant::now();
        timing::mark("file read, back on the main thread");
        let (content, editable) = match done.loaded {
            Ok(Loaded { content, editable }) => (content, editable),
            // Between the removal and the rename of an atomic write: the next event brings it.
            // A file just opened is said not to be there.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !self.loading => return,
            Err(error) => (
                Content::Message(format!("It cannot be read: {error}.")),
                false,
            ),
        };
        // A canvas being edited read as no canvas, another program halfway through its write
        // perhaps: what was not written yet keeps the board, and the next event tries again.
        if !self.loading
            && !matches!(content, Content::Canvas(_))
            && let Some(board) = &self.board
            && board.update(cx, |board, cx| board.wait_for_canvas(cx))
        {
            return;
        }
        self.keep_typed_code(&content, cx);
        self.editable = editable;
        let opened = std::mem::take(&mut self.loading);
        // Another file: its page arrives. The same one read again is simply there.
        if opened {
            self.page
                .play(cx.background_executor().now(), cx.reduce_motion());
        }
        // With change marks off, a block another program added is simply there.
        if !opened && self.baseline(cx).is_some() {
            let now = cx.background_executor().now();
            self.entrances.changed(&self.prints, &done.prints, now);
        }
        timing::time("  put in place: content set", || {
            self.set_deck(&content, window, cx);
            self.set_content(content, done.prints, cx)
        });
        // Changed by a format on save, or by another program: what the whole note's
        // selection holds is not the note any more.
        if self
            .whole
            .as_ref()
            .is_some_and(|whole| self.document().is_none_or(|doc| doc.source != whole.note()))
        {
            self.drop_whole(cx);
        }
        timing::time("  put in place: compared", || {
            if self.compares.is_current(compare) {
                self.compared(done.against, cx);
            } else {
                // A comparison asked for meanwhile compared the file before this one.
                self.before = None;
                self.compare(cx);
            }
        });
        timing::time("  put in place: jumped", || {
            if let Some(jump) = self.pending_jump.take() {
                self.jump(jump, window, cx);
            }
        });
        if let Some(ids) = self.pending_show.take()
            && let Some(board) = &self.board
        {
            board.update(cx, |board, cx| board.show_cards(ids, cx));
        }
        if self.document().is_none() {
            // A deck, or the raw text: it is not edited as a note is.
            self.set_edit(false, cx);
        }
        self.check_fade(cx);
        // What was selected in the block left is so where it is read, unless the note is another.
        self.keep_selected(cx);
        self.select_held(cx);
        if let Some(left) = &mut self.left {
            left.keeps = false;
        }
        if let Some((block, caret)) = self.pending_edit.take() {
            let last = self
                .document()
                .map_or(0, |doc| doc.blocks.len().saturating_sub(1));
            self.edit_block(block.min(last), caret, window, cx);
        }
        if std::mem::take(&mut self.pending_start) && self.document().is_some() {
            self.start_edit(window, cx);
        }
        self.mark_field(cx);
        self.resume(window, cx);
        if let Some(at) = self.pending_sight.take() {
            let block = self.block_at(at);
            Self::once_drawn(window, cx, move |this, cx| this.bring_in_sight(block, cx));
        }
        // The words under the pointer that selects may be others now.
        if self.press.as_ref().is_some_and(|press| press.selects) && !self.edit {
            Self::once_drawn(window, cx, |this, cx| this.select_to_pointer(cx));
        }
        if let Some(at) = timing::started() {
            eprintln!(
                "rature: {} read in {:?} off the main thread, put in place in {:?} on it, shown at {:?}",
                done.path.display(),
                done.took,
                started.elapsed(),
                at.elapsed(),
            );
            timing::mark("file put in place");
            if opened {
                window.on_next_frame(|window, _| {
                    timing::mark("frame showing the file requested");
                    window.on_next_frame(|_, _| {
                        timing::mark("frame after it requested (the file shown)");
                        timing::end();
                    });
                });
            }
        }
    }

    /// The file changed on disk while code typed into it was not yet written: the editor takes
    /// the file's new text, and what was typed goes to the clipboard rather than over it.
    fn keep_typed_code(&mut self, content: &Content, cx: &mut Context<Self>) {
        let Some(code) = &mut self.code else {
            return;
        };
        let typed = code.field.read(cx).value().to_string();
        let same_file = matches!(content, Content::Code { text, .. } if *text == code.on_disk);
        if typed == code.shown || same_file {
            return;
        }
        // Not written later, nor offered again by the next reload.
        code.autosave = None;
        code.shown = typed.clone();
        self.rescue(
            typed,
            "The file changed on disk: what you typed is in the clipboard",
            cx,
        );
    }

    /// Text that could not be written: it goes to the clipboard, and the reason stays shown.
    fn rescue(&mut self, text: String, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.fail(why, cx);
    }

    /// The colours changed: what was drawn in the old ones is drawn again.
    fn restyle(&mut self, cx: &mut Context<Self>) {
        self.ink = render::ink(cx);
        // Coloured again in the new theme's colours, what was typed written first.
        self.write_code(cx);
        self.code = None;
        // Its colours too.
        self.raw = None;
        self.drawn.clear();
        if let Some(deck) = &self.deck {
            deck.update(cx, |deck, cx| deck.restyle(cx));
        }
        let embedded = self.boards.values().map(|(_, board)| board);
        for board in self.board.iter().chain(embedded) {
            board.update(cx, |board, _| board.restyle());
        }
        // A page is told whether the theme is dark; its colours stay its own.
        if let Some((view, _)) = &self.html {
            let dark = render::is_dark(cx);
            view.update(cx, |view, _| view.set_dark(dark));
        }
        // Only a file read is shown: read again, its formulas in the new ink.
        self.reload(cx);
    }

    /// The slides of a deck read, the same view kept while it is the same file; let go, what was
    /// typed on them written, once the file is a deck no more.
    fn set_deck(&mut self, content: &Content, window: &mut Window, cx: &mut Context<Self>) {
        let Content::Slides(file) = content else {
            return self.close_deck(cx);
        };
        let (file, shown, editable) = (file.clone(), self.shown.clone(), self.editable);
        if let Some(deck) = &self.deck {
            return deck.update(cx, |deck, cx| deck.set_file(file, shown, editable, cx));
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        let at = cx.global::<State>().positions.get(&path).copied();
        let (reader, page) = (cx.entity().downgrade(), self.focus.clone());
        self.deck = Some(cx.new(|cx| {
            let at = at.map_or(0, |(slide, _)| slide);
            SlidesView::new(file, path, shown, editable, at, reader, page, window, cx)
        }));
    }

    fn close_deck(&mut self, cx: &mut Context<Self>) {
        if let Some(deck) = self.deck.take() {
            deck.update(cx, |deck, cx| deck.put_down(cx));
        }
    }

    fn set_content(&mut self, content: Content, prints: Vec<u64>, cx: &mut Context<Self>) {
        if !matches!(content, Content::Slides(_)) {
            self.close_deck(cx);
        }
        // Diagrams and code's colours, drawn in the background.
        let wanted = match &content {
            Content::Markdown(doc) => Wanted::of(&doc.blocks),
            Content::Code { lang, text, .. } => Wanted {
                code: vec![(lang.clone(), text.clone())],
                ..Wanted::default()
            },
            _ => Wanted::default(),
        };
        let mut before = Vec::new();
        if let Content::Markdown(doc) = &self.content {
            document::diagrams(&doc.blocks, &mut before);
        }
        self.drawn
            .fill(wanted, &before, |this: &mut Self| &mut this.drawn, cx);
        self.data_lines = match &content {
            Content::Data(nodes) => Rc::new(render::data_lines(nodes, &self.folded)),
            _ => Rc::default(),
        };
        // The same canvas read again keeps its board, and its camera; another one is opened
        // after `Empty`, so it never takes the board of the one before.
        self.board = match (&content, self.board.take()) {
            (Content::Canvas(file), Some(board)) => {
                board.update(cx, |board, cx| board.set_file(file.clone(), cx));
                Some(board)
            }
            (Content::Canvas(file), None) => {
                let camera = self
                    .path
                    .as_deref()
                    .and_then(|path| cx.global::<State>().camera(path))
                    .and_then(Camera::from_kept);
                let reader = cx.entity().downgrade();
                let path = self.path.clone().unwrap_or_default();
                let query = self.query.clone();
                Some(cx.new(|cx| {
                    let mut board = CanvasView::new(file.clone(), camera, path, reader, cx);
                    // The search on when the canvas was opened looks through it too.
                    board.search(&query, cx);
                    board
                }))
            }
            // No more a canvas (broken by another program, say): what was not written is tried,
            // and said if it cannot be.
            (_, Some(board)) => {
                board.update(cx, |board, cx| board.put_down(cx));
                None
            }
            (_, None) => None,
        };
        self.embeds(&content, cx);
        // The same animation read again is the same frames ([`crate::animation`]): kept drawn.
        let kept = animations(&content);
        self.retired.extend(
            animations(&self.content)
                .into_iter()
                .filter(|old| !kept.iter().any(|new| Arc::ptr_eq(old, new))),
        );
        // Made again from the next raw view's text, when one comes (`sync_raw`).
        if !matches!(content, Content::Raw { .. }) {
            self.raw = None;
        }
        match (&self.content, &content) {
            (Content::Markdown(was), Content::Markdown(now)) => {
                if was.source != now.source {
                    let (was, now) = (was.clone(), now.clone());
                    self.carry(&was, &now);
                    self.traces.clear();
                }
            }
            _ => {
                self.end_selecting(cx);
                self.traces.clear();
            }
        }
        self.content = content;
        self.prints = prints;
        self.show_comments(cx);
        self.relist(cx);
        cx.notify();
    }

    /// The note `was` is read again as `now`: what is selected, where a drag under way started, the
    /// block being edited and the place last left are found again where their words are.
    fn carry(&mut self, was: &Document, now: &Document) {
        let carry = |at: &std::ops::Range<usize>| selection::carried(&was.source, &now.source, at);
        let (old, new) = (&was.passages, &now.passages);
        if let Some(selected) = self.selected.take() {
            let places = new.carried(old, &selected.places, carry);
            let found = places.and_then(|places| Some((new.passage(&places)?, places)));
            match found {
                Some((passage, places)) => self.selected = Some(Selected { places, passage }),
                None => self.stands.forget(SELECTED),
            }
        }
        let press = self.press.as_mut().filter(|press| press.held.is_none());
        if let Some(press) = press.filter(|_| !self.edit) {
            match new.carried_place(old, &press.anchor, carry) {
                Some(anchor) => press.anchor = anchor,
                None => {
                    self.press = None;
                    self.edge = None;
                }
            }
        }
        let of = fingerprint(&now.source);
        if let Some(left) = self.left.take_if(|left| left.of != of)
            && left.of == fingerprint(&was.source)
            && let Some(at) = carry(&left.at)
        {
            let keeps = false;
            self.left = Some(Left { of, at, keeps });
        }
        // Another program added blocks above it, or took some out.
        if let Some(editing) = &mut self.editing {
            let is_it = |block: usize| now.source_of(block) == editing.original;
            let count = now.blocks.len();
            if editing.block >= count || !is_it(editing.block) {
                let near = |block: &usize| block.abs_diff(editing.block);
                let found = (0..count).filter(|block| is_it(*block)).min_by_key(near);
                editing.block = found.unwrap_or(editing.block);
            }
        }
    }

    /// The canvases the page `content` embeds drawn on their boards, read only: a board kept for
    /// the same canvas at the same place, its file read again; the others let go. The files it
    /// embeds watched, the others no more.
    fn embeds(&mut self, content: &Content, cx: &mut Context<Self>) {
        let mut canvases = Vec::new();
        let mut watched = HashSet::new();
        if let Content::Markdown(doc) = content {
            document::canvases(&doc.blocks, &mut canvases);
            watched.extend(doc.embedded.iter().cloned());
        }
        // A deck's boards are its slides' own: one of its canvases changed reads it again.
        if let Content::Slides(file) = content {
            watched.extend(file.watched());
        }
        let mut boards = HashMap::new();
        for (place, path, file) in canvases {
            let board = match self.boards.remove(&place) {
                Some((was, board)) if was == path => {
                    board.update(cx, |board, cx| board.set_file(file, cx));
                    board
                }
                _ => {
                    let (reader, at) = (cx.entity().downgrade(), path.clone());
                    cx.new(|cx| CanvasView::embedded(file, at, reader, cx))
                }
            };
            boards.insert(place, (path, board));
        }
        self.boards = boards;
        self.watch_embeds(watched, cx);
    }

    /// Watches the files `watched` a page embeds through their folders, off the main thread: a
    /// change to one of them reads the page again, as a change to the page does.
    fn watch_embeds(&mut self, watched: HashSet<PathBuf>, cx: &mut Context<Self>) {
        if watched.is_empty() && self.embeds_watch.is_none() {
            return;
        }
        let folders: HashSet<PathBuf> = watched
            .iter()
            .filter_map(|path| path.parent())
            .filter(|folder| !folder.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .collect();
        self.embedded = watched;
        if self.embeds_watch.is_none() {
            self.embeds_watch = match watch::Folders::new() {
                Ok((folders, mut events, work)) => {
                    let worker = cx.background_executor().spawn(work);
                    let task = cx.spawn(async move |this, cx| {
                        while let Some(mut paths) = events.next().await {
                            // A burst of writes is read once.
                            while let Ok(more) = events.try_recv() {
                                paths.extend(more);
                            }
                            let read = this.update(cx, |this, cx| {
                                if paths.iter().any(|path| this.embedded.contains(path)) {
                                    this.reload(cx);
                                }
                            });
                            if read.is_err() {
                                break;
                            }
                        }
                    });
                    Some((folders, task, worker))
                }
                Err(error) => {
                    eprintln!("rature: the files this page embeds are not followed: {error}");
                    None
                }
            };
        }
        if let Some((watching, ..)) = &mut self.embeds_watch {
            watching.set(folders);
        }
    }

    /// The page's blocks changed in number or in height: laid out again, the reading position
    /// kept, the block being edited kept built.
    fn relist(&mut self, cx: &App) {
        let top = self.list.logical_scroll_top();
        let count = self.items_count();
        self.list.reset(count);
        self.list.scroll_to(top);
        if let Some(editing) = &self.editing {
            let (block, focus) = (editing.block, editing.field.focus_handle(cx));
            self.keep_built(block, Some(focus));
        }
    }

    /// How many items the page's list has: a Markdown file's blocks and, after them, the blocks
    /// removed from its end; one for anything else.
    fn items_count(&self) -> usize {
        match (&self.content, self.loading) {
            (_, true) => 0,
            (Content::Markdown(doc), _) => {
                let end = doc.blocks.len();
                let trailing = self
                    .changes()
                    .is_some_and(|c| c.removed.iter().any(|(before, _)| *before == end));
                // An empty page still has its first line, to write on.
                (end + usize::from(trailing)).max(1)
            }
            _ => 1,
        }
    }

    /// What changed since the baseline, worked out off the main thread.
    fn compare(&mut self, cx: &mut Context<Self>) {
        let generation = self.compares.next();
        if let (Some(path), Content::Canvas(file)) = (self.path.clone(), &self.content) {
            let file = file.clone();
            let (ink, baseline) = (render::ink(cx), self.baseline(cx));
            let work = cx.background_executor().spawn({
                let file = file.clone();
                async move { load::compare_canvas(&path, &file, &ink, baseline) }
            });
            cx.spawn(async move |this, cx| {
                let against = work.await;
                this.update(cx, |this, cx| {
                    let same =
                        matches!(&this.content, Content::Canvas(now) if Arc::ptr_eq(now, &file));
                    if this.compares.is_current(generation) && same {
                        this.compared(against, cx);
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        let (Some(path), Content::Markdown(doc)) = (self.path.clone(), &self.content) else {
            return;
        };
        let doc = doc.clone();
        let (ink, baseline, cached) = (render::ink(cx), self.baseline(cx), self.old.clone());
        let work = cx.background_executor().spawn({
            let doc = doc.clone();
            async move { load::compare(&path, &doc, &ink, baseline, cached) }
        });
        cx.spawn(async move |this, cx| {
            let against = work.await;
            this.update(cx, |this, cx| {
                let same =
                    matches!(&this.content, Content::Markdown(now) if Arc::ptr_eq(now, &doc));
                if this.compares.is_current(generation) && same {
                    this.compared(against, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// How the file shown differs from its baseline, now known. The first time a file is read,
    /// it is read: nothing changed yet.
    fn compared(&mut self, against: Against, cx: &mut Context<Self>) {
        // The board's write renames over the file, which the watch tells of at once, before it
        // marks itself read: compared meanwhile, the user's own change would show as changed
        // until it does. What was shown stays until the write ends.
        if matches!(against, Against::Canvas(_))
            && let Some(board) = &self.board
            && board.read(cx).writing()
        {
            self.compare_held = true;
            return;
        }
        self.compare_held = false;
        self.before = None;
        self.canvas_changes = None;
        let switching = std::mem::take(&mut self.switching);
        match against {
            Against::Nothing => {}
            Against::FirstRead => {
                if let (Some(path), Content::Markdown(doc)) = (&self.path, &self.content) {
                    timing::time("  compared: first read, marked read", || {
                        state::mark_read(path, &doc.source)
                    });
                }
                if let (Some(path), Some(board)) = (&self.path, &self.board) {
                    state::mark_read(path, &board.read(cx).as_read());
                    self.canvas_changes = Some(Arc::default());
                }
            }
            // A draft is nobody else's: nothing of it is kept as read.
            Against::Latest if self.draft => {}
            // Shown as it is now, with no mark: that is what is read, and the tree's dot goes.
            Against::Latest => {
                let read = match (&self.content, &self.board) {
                    (_, Some(board)) => Some(board.read(cx).as_read()),
                    (Content::Markdown(doc), _) => Some(doc.source.clone()),
                    (Content::Slides(file), _) => Some(file.deck.text.clone()),
                    _ => None,
                };
                if let (Some(path), Some(read)) = (self.path.clone(), read) {
                    state::mark_read(&path, &read);
                    cx.emit(ReaderEvent::MarkedRead(path));
                }
            }
            Against::NoHead => {
                if self.baseline == Baseline::Head {
                    self.baseline = Baseline::LastRead;
                    if switching {
                        self.say("Not in a git repository, or not committed", cx);
                    }
                    // Compared to what was read instead.
                    self.compare(cx);
                }
            }
            Against::Old(old, changes) => {
                if switching {
                    self.say("Changes since the last commit", cx);
                }
                self.before = Some((old.doc.clone(), changes));
                self.old = Some(old);
            }
            Against::Canvas(changes) => {
                if switching {
                    self.say("Changes since the last commit", cx);
                }
                self.canvas_changes = Some(changes);
            }
        }
        if let Some(board) = &self.board {
            let changes = self.canvas_changes.clone();
            board.update(cx, |board, cx| board.set_changes(changes, cx));
        }
        self.relist(cx);
        cx.notify();
    }

    /// The board's write ended without writing the file (busy, not a canvas now, or not
    /// writable): a comparison held while it ran is made now.
    pub(crate) fn compare_held(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.compare_held) {
            self.compare(cx);
        }
    }

    fn changes(&self) -> Option<&Changes> {
        self.before.as_ref().map(|(_, c)| c)
    }

    /// What a Markdown file or a canvas is compared to: nothing while change marks are off
    /// (`changes` in the config), which then shows it as it is now.
    fn baseline(&self, cx: &App) -> Option<Baseline> {
        (cx.global::<Config>().changes && !self.draft).then_some(self.baseline)
    }

    /// What is kept of the file the reader leaves, for the next time it opens: what was typed
    /// and not yet written, where it was read up to, and that its changes were seen.
    pub fn put_down(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.write_edit(cx);
        self.write_code(cx);
        self.comments.update(cx, |comments, cx| comments.keep(cx));
        if let Some(deck) = &self.deck {
            deck.update(cx, |deck, cx| deck.put_down(cx));
        }
        // A draft keeps no position, and goes when nothing was written in it.
        if self.draft {
            if drafts::drop_if_empty(&path) {
                self.forget(&path);
            }
            return;
        }
        // A canvas left: what it showed is read, before what was not written yet is written.
        // The write then marks the user's own operations read, never what another program
        // wrote meanwhile, which the board did not show.
        let canvas_read = match (&self.board, &self.canvas_changes) {
            (Some(board), Some(_)) => {
                state::mark_read(&path, &board.read(cx).as_read());
                true
            }
            _ => false,
        };
        if let Some(board) = &self.board {
            board.update(cx, |board, cx| board.put_down(cx));
        }
        self.keep_place(&path, cx);
        if canvas_read {
            cx.emit(ReaderEvent::MarkedRead(path.clone()));
        }
        if let (Content::Markdown(doc), Some(_)) = (&self.content, &self.before) {
            state::mark_read(&path, &doc.source);
            cx.emit(ReaderEvent::MarkedRead(path));
        }
    }

    /// Keeps where the file at `path` is read up to, and where its canvas is looked at.
    fn keep_place(&mut self, path: &Path, cx: &mut Context<Self>) {
        // Not read yet: where it was read up to stays as it was. A raw view scrolls its editor:
        // the place kept is the drawn view's, which it leaves as it was.
        if !self.loading && !matches!(self.content, Content::Raw { .. }) {
            let position = self.position(cx);
            cx.global_mut::<State>().set_position(path, position);
        }
        let camera = self.board.as_ref().and_then(|b| b.read(cx).camera());
        if let Some(kept) = camera.and_then(|camera| camera.kept()) {
            cx.global_mut::<State>().set_camera(path, kept);
        }
    }

    /// Shows the file in its other view, raw or drawn, read again off the main thread, and keeps
    /// that view for it. What is typed in it is written first and where it is read up to kept,
    /// but nothing is marked read: back in the drawn view, what changed shows again.
    fn toggle_view(&mut self, _: &ToggleView, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        if !self.has_two_views() {
            return self.say("This file has no other view", cx);
        }
        self.finish_editing(window, cx);
        self.set_edit(false, cx);
        self.take_keys_from_page(window, cx);
        // An HTML file's source, the one raw view typed in.
        self.write_code(cx);
        self.code = None;
        if !self.draft {
            self.keep_place(&path, cx);
        }
        self.view = self.view.other();
        // A draft is drawn whenever it opens: nothing is kept of it.
        if !self.draft {
            cx.global_mut::<State>().set_view(&path, self.view);
            cx.global::<State>().save();
        }
        // As another file is opened: nothing of the view left is shown while the other is read.
        // The board, if it was one, is put down there, its writes done.
        self.loading = true;
        self.before = None;
        self.canvas_changes = None;
        self.prints.clear();
        self.set_content(Content::Empty, Vec::new(), cx);
        self.list.reset(0);
        self.rows = UniformListScrollHandle::new();
        self.sideways = ScrollHandle::new();
        self.cell = None;
        self.reload(cx);
        self.jump(Jump::Restore, window, cx);
    }

    /// Whether the file shown has a raw view beside the drawn one: what the bar's switch and
    /// `r` need. While it is read, its name says; shown raw, it can always go back.
    fn has_two_views(&self) -> bool {
        let Some(path) = self.path.as_deref() else {
            return false;
        };
        formats::raw_language(path).is_some()
            && (self.loading
                || self.view == View::Raw
                || formats::has_raw_view(path, &self.content))
    }

    pub fn jump(&mut self, jump: Jump, window: &mut Window, cx: &mut Context<Self>) {
        // Once the file is read: its blocks, and its anchors, are not known before.
        if self.loading {
            self.pending_jump = Some(jump);
            return;
        }
        // A deck goes to its slides: opened again, it stands on the one it was left on.
        if let Some(deck) = &self.deck {
            let slide = match jump {
                Jump::Top => 0,
                Jump::Block(slide, _) => slide,
                Jump::Restore | Jump::Anchor(_) | Jump::Line(_) => return,
            };
            return deck.update(cx, |deck, cx| deck.select(slide, cx));
        }
        // A raw view has no blocks nor anchors: it shows its text from the top. An HTML page
        // scrolls itself.
        if matches!(self.content, Content::Raw { .. } | Content::Html) {
            return;
        }
        let looked_for = matches!(jump, Jump::Anchor(_) | Jump::Line(_));
        let target = match jump {
            Jump::Top => Some((0, 0.)),
            Jump::Block(block, within) => Some((block, within)),
            Jump::Restore => Some(
                self.path
                    .as_ref()
                    .and_then(|p| cx.global::<State>().positions.get(p).copied())
                    .unwrap_or((0, 0.)),
            ),
            Jump::Anchor(anchor) => {
                let found = self
                    .document()
                    .and_then(|d| d.anchors.get(&anchor).copied());
                if found.is_none() {
                    self.say(format!("No #{anchor} in this file"), cx);
                }
                found.map(|b| (b, 0.))
            }
            Jump::Line(line) => Some((self.document().map_or(0, |d| d.block_at_line(line)), 0.)),
        };
        let Some((block, within)) = target else {
            return;
        };
        if looked_for {
            self.reveal(block);
        }
        if self.in_rows() {
            // One item, scrolled by its offset once it is laid out.
            let rows = self.rows.0.borrow().base_handle.clone();
            cx.on_next_frame(window, move |_, _, cx| {
                let y = px(-within).min(px(0.)).max(-rows.max_offset().y);
                rows.set_offset(point(rows.offset().x, y));
                cx.notify();
            });
            return;
        }
        // The first block shows with the page's own margin above it; another, with a little
        // room, which needs the block above it laid out: done in the next frames.
        let block = block.min(self.list.item_count().saturating_sub(1));
        if block == 0 {
            self.list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(within.max(0.)),
            });
        } else {
            self.list.scroll_to(ListOffset {
                item_ix: block,
                offset_in_item: px(0.),
            });
            let shift = px(within - ROOM);
            self.after_layout(block, shift, 3, window, cx);
        }
        cx.notify();
    }

    /// Unfolds the sections of the block `block`: what is looked for in it may be in one.
    pub fn reveal(&mut self, block: usize) {
        if let Content::Markdown(doc) = &self.content
            && let Some(block) = doc.blocks.get(block)
        {
            self.drawn.unfold(std::slice::from_ref(block), true);
        }
    }

    /// Scrolls by `shift` from the block `block`, once it and the one above it are laid out.
    fn after_layout(
        &mut self,
        block: usize,
        shift: Pixels,
        tries: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.on_next_frame(window, move |this, window, cx| {
            let top = this.list.logical_scroll_top();
            if top.item_ix != block || top.offset_in_item != px(0.) {
                // Scrolled meanwhile, or put back by a reload: left where it is.
                return;
            }
            if this.list.bounds_for_item(block).is_some() {
                this.list.scroll_by(shift);
                cx.notify();
            } else if tries > 0 {
                this.after_layout(block, shift, tries - 1, window, cx);
            }
        });
    }

    /// Whether the page shows rows all as high (a CSV file, a JSON or YAML tree), not blocks.
    fn in_rows(&self) -> bool {
        matches!(self.content, Content::Data(_) | Content::Table(_)) && !self.loading
    }

    /// Where the page is read up to: the top-level block at its top, and how far into it.
    fn position(&self, cx: &App) -> (usize, f32) {
        if let Some(deck) = &self.deck {
            return (deck.read(cx).at(), 0.);
        }
        if self.in_rows() {
            let offset = self.rows.0.borrow().base_handle.offset();
            return (0, -f32::from(offset.y));
        }
        let top = self.list.logical_scroll_top();
        (top.item_ix, f32::from(top.offset_in_item))
    }

    /// Follows a link: a page on the web, an anchor of this file, or another file (and its
    /// anchor), which the back key returns from.
    pub(crate) fn follow_link(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        match document::target(link) {
            document::Target::Web => return cx.open_url(link.trim()),
            document::Target::Foreign => {
                if let Some(file) = link.strip_prefix(wikilink::OUTSIDE) {
                    let file = document::decode(file);
                    let why = "it leads outside the vault or the folder shown";
                    return self.fail(format!("Not opened: {file}, {why}"), cx);
                }
                return self.fail(
                    format!("Not opened: {link}. Only http, https and mailto links open from here"),
                    cx,
                );
            }
            document::Target::Local => {}
        }
        let (file, anchor) = link.split_once('#').unwrap_or((link, ""));
        let jump = if anchor.is_empty() {
            Jump::Top
        } else {
            Jump::Anchor(anchor.to_string())
        };
        let target = if file.is_empty() {
            self.path.clone()
        } else {
            Some(self.folder().join(document::decode(file)))
        };
        let Some(target) = target else {
            return self.jump(jump, window, cx);
        };
        let name = name_from(self.folder(), &target);
        self.open_linked(target, &name, jump, window, cx);
    }

    /// The folder the links of the file shown lead from.
    fn folder(&self) -> &Path {
        let folder = self.path.as_deref().and_then(Path::parent);
        folder.unwrap_or(Path::new("."))
    }

    /// Opens the file at `target`, a link's or a canvas's file card's, where `jump` says; the
    /// back key returns to where the reading stands now (a canvas, its camera kept). One that is
    /// not opened is said by its `name`, as the page or the canvas names it, never by its full
    /// path: what is read is shown to others too.
    pub(crate) fn open_linked(
        &mut self,
        target: PathBuf,
        name: &str,
        jump: Jump,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(target) = std::fs::canonicalize(&target) else {
            return self.fail(format!("{name} is not there"), cx);
        };
        if target.is_dir() {
            return self.fail(format!("{name} is a folder"), cx);
        }
        self.remember(cx);
        self.forward.clear();
        if self.path.as_deref() == Some(&target) {
            self.jump(jump, window, cx);
        } else {
            self.open(target, jump, Opening::Inside, window, cx);
        }
    }

    fn here(&self, cx: &App) -> Option<(PathBuf, usize, f32)> {
        let (block, within) = self.position(cx);
        self.path.clone().map(|p| (p, block, within))
    }

    fn remember(&mut self, cx: &mut Context<Self>) {
        if let Some(here) = self.here(cx) {
            self.back.push(here);
        }
    }

    fn go_back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        self.travel(NavigationDirection::Back, window, cx);
    }

    fn go_forward(&mut self, _: &Forward, window: &mut Window, cx: &mut Context<Self>) {
        self.travel(NavigationDirection::Forward, window, cx);
    }

    /// One step through the history, back or forward: the place stepped to is shown where it
    /// was left.
    fn travel(
        &mut self,
        direction: NavigationDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.here(cx);
        let (back, forward) = (&mut self.back, &mut self.forward);
        if let Some((path, block, within)) = step(direction, back, forward, here) {
            self.open(
                path,
                Jump::Block(block, within),
                Opening::Inside,
                window,
                cx,
            );
        }
    }

    /// A step back or forward asked by the mouse's side buttons, from anywhere in the window:
    /// the keys' own, the block being edited written and left first, as the keys do not
    /// reach the page while it is. Nothing is left when there is nowhere to step to.
    pub fn navigate(
        &mut self,
        direction: NavigationDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let nowhere = match direction {
            NavigationDirection::Back => self.back.is_empty(),
            NavigationDirection::Forward => self.forward.is_empty(),
        };
        if nowhere {
            return;
        }
        self.finish_editing(window, cx);
        self.travel(direction, window, cx);
    }

    /// The result of what was asked, in a toast that leaves by itself.
    pub fn say(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        toast(Toast::success(message), cx);
    }

    /// What could not be done, in a toast that stays until it is dismissed.
    fn fail(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        toast(Toast::failure(message), cx);
    }

    pub fn toggle_fold(&mut self, path: Vec<usize>, cx: &mut Context<Self>) {
        if !self.folded.remove(&path) {
            self.folded.insert(path);
        }
        self.refold(cx);
    }

    /// The folds changed: the lines the tree shows are found again.
    fn refold(&mut self, cx: &mut Context<Self>) {
        if let Content::Data(nodes) = &self.content {
            self.data_lines = Rc::new(render::data_lines(nodes, &self.folded));
        }
        cx.notify();
    }

    fn fold_all(&mut self, _: &FoldAll, _: &mut Window, cx: &mut Context<Self>) {
        fn walk(nodes: &[formats::Node], path: Vec<usize>, out: &mut HashSet<Vec<usize>>) {
            for (ix, node) in nodes.iter().enumerate() {
                let mut inner = path.clone();
                inner.push(ix);
                if let formats::Value::List(children) | formats::Value::Map(children) = &node.value
                {
                    if !inner.is_empty() && inner.len() > 1 {
                        out.insert(inner.clone());
                    }
                    walk(children, inner, out);
                }
            }
        }
        if let Content::Data(nodes) = &self.content {
            let mut folded = HashSet::new();
            walk(nodes, Vec::new(), &mut folded);
            self.folded = folded;
            self.refold(cx);
        }
        if let Content::Markdown(doc) = &self.content {
            self.drawn.unfold(&doc.blocks, false);
            self.section_folded(cx);
        }
    }

    fn unfold_all(&mut self, _: &UnfoldAll, _: &mut Window, cx: &mut Context<Self>) {
        self.folded.clear();
        if let Content::Markdown(doc) = &self.content {
            self.drawn.unfold(&doc.blocks, true);
        }
        self.refold(cx);
    }

    /// Folds or unfolds the first section in sight, from the top of the page.
    fn toggle_section(&mut self, _: &ToggleSection, _: &mut Window, cx: &mut Context<Self>) {
        let Content::Markdown(doc) = &self.content else {
            return;
        };
        let (top, _) = self.position(cx);
        let bottom = self.list.viewport_bounds().bottom();
        let in_sight = |ix: &usize| {
            let bounds = self.list.bounds_for_item(*ix);
            bounds.is_some_and(|bounds| bounds.top() < bottom)
        };
        let key =
            (top..doc.blocks.len())
                .take_while(in_sight)
                .find_map(|ix| match &doc.blocks[ix] {
                    Block::Details { key, .. } => Some(key),
                    _ => None,
                });
        let Some(key) = key else {
            return self.say("No section in sight", cx);
        };
        self.drawn.toggle(key);
        self.section_folded(cx);
    }

    /// A section may have folded: when the page was read from inside it, it is from its summary.
    fn section_folded(&mut self, cx: &mut Context<Self>) {
        let (top, _) = self.position(cx);
        let block = self.document().and_then(|doc| doc.blocks.get(top));
        if matches!(block, Some(Block::Details { .. })) {
            self.list.scroll_to(ListOffset {
                item_ix: top,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
    }

    /// Scrolls a raw view's editor to `y` (0 its top, below it negative), or by `-y` from where
    /// it stands when `by`. The editor keeps it within its text.
    fn scroll_raw(&mut self, y: Pixels, by: bool, cx: &mut Context<Self>) -> bool {
        let Some(raw) = &self.raw else {
            return false;
        };
        raw.field.update(cx, |field, cx| {
            let offset = field.scroll_offset();
            let y = if by { offset.y - y } else { y };
            field.set_scroll_offset(point(offset.x, y.min(px(0.))), cx);
        });
        true
    }

    fn scroll_by(&mut self, delta: Pixels, cx: &mut Context<Self>) {
        if let Some(board) = &self.board {
            board.update(cx, |board, cx| board.pan_by(0., -f32::from(delta), cx));
            return;
        }
        if self.scroll_raw(delta, true, cx) {
            return;
        }
        if self.in_rows() {
            let rows = self.rows.0.borrow().base_handle.clone();
            let offset = rows.offset();
            let y = (offset.y - delta).min(px(0.)).max(-rows.max_offset().y);
            rows.set_offset(point(offset.x, y));
        } else {
            self.list.scroll_by(delta);
        }
        cx.notify();
    }

    fn page(&self, cx: &App) -> Pixels {
        if let Some(board) = &self.board {
            return board.read(cx).height();
        }
        if self.in_rows() {
            return self.rows.0.borrow().base_handle.bounds().size.height;
        }
        if let Some(raw) = &self.raw {
            return raw.height;
        }
        self.list.viewport_bounds().size.height
    }

    fn line_down(&mut self, _: &LineDown, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(px(LINE), cx);
    }
    fn line_up(&mut self, _: &LineUp, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(px(-LINE), cx);
    }
    fn half_page_down(&mut self, _: &HalfPageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(self.page(cx) / 2., cx);
    }
    fn half_page_up(&mut self, _: &HalfPageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(-self.page(cx) / 2., cx);
    }
    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(self.page(cx) - px(LINE), cx);
    }
    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(-(self.page(cx) - px(LINE)), cx);
    }
    fn top(&mut self, _: &Top, _: &mut Window, cx: &mut Context<Self>) {
        if self.scroll_raw(px(0.), false, cx) {
            return;
        }
        if self.in_rows() {
            let rows = self.rows.0.borrow().base_handle.clone();
            rows.set_offset(point(rows.offset().x, px(0.)));
        } else {
            self.list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
    }
    fn bottom(&mut self, _: &Bottom, _: &mut Window, cx: &mut Context<Self>) {
        // Below its end: the editor stops at its last line.
        if self.scroll_raw(px(-1e9), false, cx) {
            return;
        }
        if self.in_rows() {
            let rows = self.rows.0.borrow().base_handle.clone();
            rows.set_offset(point(rows.offset().x, -rows.max_offset().y));
        } else {
            self.list.scroll_to_end();
        }
        cx.notify();
    }
    /// Closes the window; the last one ends Rature.
    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(window, cx);
        self.put_down(cx);
        crate::windows::close(window, cx);
    }

    /// Opens the file in nvim, in the desktop's terminal.
    fn open_in_nvim(&mut self, _: &OpenInNvim, _: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = &self.path else { return };
        let (block, _) = self.position(cx);
        let line = self
            .document()
            .and_then(|d| d.lines.get(block).copied())
            .unwrap_or(1);
        let spawned = std::process::Command::new("xdg-terminal-exec")
            .arg("nvim")
            .arg(format!("+{line}"))
            .arg(path)
            .stdin(std::process::Stdio::null())
            .spawn();
        if let Err(error) = spawned {
            self.fail(format!("Cannot open nvim: {error}"), cx);
        }
    }

    fn search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = true;
        let focus = self.search_field.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn clear_search(&mut self, _: &ClearSearch, window: &mut Window, cx: &mut Context<Self>) {
        // `Esc` leaves the thread open, then the list, before the search.
        let comments = self.comments.clone();
        if !self.searching && comments.update(cx, |comments, cx| comments.escape(window, cx)) {
            return;
        }
        self.searching = false;
        self.query.clear();
        self.cell = None;
        self.search_field
            .update(cx, |field, cx| field.set_value("", window, cx));
        if let Some(board) = &self.board {
            board.update(cx, |board, cx| board.search("", cx));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The top-level blocks the search finds.
    fn hits(&self) -> Vec<usize> {
        match (&self.content, self.query.is_empty()) {
            (Content::Markdown(doc), false) => doc
                .texts
                .iter()
                .enumerate()
                .filter(|(_, text)| text.contains(&self.query))
                .map(|(ix, _)| ix)
                .collect(),
            // The slides that hold it, their notes too.
            (Content::Slides(file), false) => (0..file.deck.slides.len())
                .filter(|ix| file.deck.source(*ix).to_lowercase().contains(&self.query))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn next_hit(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.board_match(false, forward, cx) {
            return;
        }
        let hits = self.hits();
        self.go_through(&hits, forward, "No match", window, cx);
    }

    /// Moves to the next (or previous) of `stops` after the top of the window, round the end.
    fn go_through(
        &mut self,
        stops: &[usize],
        forward: bool,
        none: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if stops.is_empty() {
            return self.say(none.to_string(), cx);
        }
        let (top, within) = self.position(cx);
        let next = if forward {
            stops
                .iter()
                .find(|&&s| s > top || (s == top && within > 4.))
                .or(stops.first())
        } else {
            stops.iter().rev().find(|&&s| s < top).or(stops.last())
        };
        if let Some(&block) = next {
            self.reveal(block);
            self.jump(Jump::Block(block, -16.), window, cx);
        }
    }

    fn next_change(&mut self, _: &NextChange, window: &mut Window, cx: &mut Context<Self>) {
        // A canvas's fresh cards are gone through with change marks off too.
        if self.board_change(true, cx) || self.baseline(cx).is_none() {
            return;
        }
        let stops = self.changes().map(Changes::stops).unwrap_or_default();
        self.go_through(&stops, true, "Nothing changed", window, cx);
    }

    fn previous_change(&mut self, _: &PreviousChange, window: &mut Window, cx: &mut Context<Self>) {
        if self.board_change(false, cx) || self.baseline(cx).is_none() {
            return;
        }
        let stops = self.changes().map(Changes::stops).unwrap_or_default();
        self.go_through(&stops, false, "Nothing changed", window, cx);
    }

    /// On a canvas, the search frames the cards it finds: the first (or the last, not
    /// `forward`), or the next (or the one before) after the one framed, round the end. False on
    /// anything else.
    fn board_match(&mut self, first: bool, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(board) = self.board.clone() else {
            return false;
        };
        if !board.update(cx, |board, cx| board.go_to_match(first, forward, cx)) {
            self.say("No match", cx);
        }
        true
    }

    /// On a canvas, `]c` and `[c` frame its changes one after the other: false on anything
    /// else.
    fn board_change(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(board) = self.board.clone() else {
            return false;
        };
        if !board.update(cx, |board, cx| board.go_to_change(forward, cx)) {
            self.say("Nothing changed", cx);
        }
        true
    }

    /// Frames the cards `ids` of the canvas shown, the camera moving there; once its board is
    /// shown when the file is still being read.
    pub fn show_cards(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        match &self.board {
            Some(board) if !self.loading => {
                board.update(cx, |board, cx| board.show_cards(ids, cx));
            }
            _ => self.pending_show = Some(ids),
        }
    }

    fn mark_read(&mut self, _: &MarkRead, _: &mut Window, cx: &mut Context<Self>) {
        if self.draft {
            return;
        }
        if let (Some(path), Some(board)) = (self.path.clone(), self.board.clone()) {
            state::mark_read(&path, &board.read(cx).as_read());
            // Nothing changed since: what a comparison asked for meanwhile finds is let go.
            self.baseline = Baseline::LastRead;
            self.switching = false;
            self.compares.next();
            self.canvas_changes = Some(Arc::default());
            let changes = self.canvas_changes.clone();
            board.update(cx, |board, cx| {
                board.set_changes(changes, cx);
                board.forget_fresh(cx);
            });
            self.say("Marked read", cx);
            cx.emit(ReaderEvent::MarkedRead(path));
            return;
        }
        let (Some(path), Content::Markdown(doc)) = (&self.path, &self.content) else {
            return;
        };
        state::mark_read(path, &doc.source);
        let path = path.clone();
        // Nothing changed since: the file now is what it is compared to, parsed already.
        let (source, doc) = (doc.source.clone(), doc.clone());
        self.baseline = Baseline::LastRead;
        self.switching = false;
        self.compares.next();
        self.old = Some(Old {
            source,
            ink: self.ink.clone(),
            doc,
        });
        self.before = None;
        self.relist(cx);
        self.say("Marked read", cx);
        cx.emit(ReaderEvent::MarkedRead(path));
    }

    /// Compares to git's version, or back to what was read. Git is asked off the main thread:
    /// the answer is said once it is known.
    fn switch_baseline(&mut self, _: &SwitchBaseline, _: &mut Window, cx: &mut Context<Self>) {
        if self.baseline(cx).is_none() {
            return;
        }
        self.baseline = match self.baseline {
            Baseline::LastRead => Baseline::Head,
            Baseline::Head => Baseline::LastRead,
        };
        self.switching = self.baseline == Baseline::Head;
        self.compare(cx);
        if self.baseline == Baseline::LastRead {
            self.say("Changes since last read", cx);
        }
    }

    /// Zooms the page, or a canvas's camera around the pointer.
    fn zoom_by(&mut self, factor: Option<f32>, window: &Window, cx: &mut Context<Self>) {
        if let Some(board) = &self.board {
            board.update(cx, |board, cx| board.zoom_key(factor, window, cx));
            return;
        }
        self.zoom = factor.map_or(1., |f| (self.zoom * f).clamp(0.6, 2.5));
        cx.notify();
    }
    fn zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(Some(1.1), window, cx);
    }
    fn zoom_out(&mut self, _: &ZoomOut, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(Some(1. / 1.1), window, cx);
    }
    fn zoom_reset(&mut self, _: &ZoomReset, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_by(None, window, cx);
    }

    /// The passage selected where the note is read: where it is written in the file's source, and
    /// its words.
    pub fn passage(&self) -> Option<&Passage> {
        self.selected.as_ref().map(|selected| &selected.passage)
    }

    /// Selects `places` of the page as it reads; nothing is selected when they hold nothing.
    fn select(&mut self, places: Selection, cx: &mut Context<Self>) {
        if self.selected.as_ref().is_some_and(|s| s.places == places) {
            return;
        }
        let page = self.document().map(|doc| &doc.passages);
        let passage = page.and_then(|page| page.passage(&places));
        self.selected = passage.map(|passage| Selected { places, passage });
        cx.notify();
    }

    /// Nothing is selected any more, nor being so.
    fn end_selecting(&mut self, cx: &mut Context<Self>) {
        self.press = None;
        self.held = None;
        self.edge = None;
        if self.selected.take().is_some() {
            self.stands.forget(SELECTED);
            cx.notify();
        }
    }

    /// `page`, which holds the keys, as assistive technology sees it: the note `name`, and what is
    /// selected of it, read out as it changes. Copied only for a client that reads it (`told`).
    fn saying_page(&self, page: Stateful<Div>, name: Option<String>, told: bool) -> Stateful<Div> {
        let selected = self.passage().filter(|_| told);
        let selected = selected.map(|passage| spoken::selected(&passage.words));
        page.when_some(name, |d, name| d.role(Role::Document).aria_label(name))
            .when_some(selected, |d, words| d.aria_description(words))
    }

    /// What assistive technology is told of the block `ix` beside its text: what changed, how many
    /// threads are on it, then what of it is selected. Copied only for a client that reads it (`told`).
    fn notes(
        &self,
        doc: &Document,
        ix: usize,
        mark: Option<&Mark>,
        told: bool,
        cx: &App,
    ) -> Option<String> {
        let change = match mark {
            Some(Mark::Added) => Some("Added"),
            Some(Mark::Changed(_)) => Some("Changed"),
            _ => None,
        };
        let selected = self.selected.as_ref().filter(|_| told);
        let selected = selected.and_then(|s| doc.passages.part(&s.places, ix));
        let threads = match told {
            true => self.comments.read(cx).count_in(&doc.spans[ix]),
            false => 0,
        };
        let comments = (threads > 0).then(|| plural(threads, "comment"));
        let selected = selected.map(spoken::selected);
        let notes = [change.map(str::to_string), comments, selected];
        let notes: Vec<String> = notes.into_iter().flatten().collect();
        (!notes.is_empty()).then(|| notes.join(". "))
    }

    /// What of the page as it reads is at `position` in the window, or the nearest to it.
    fn place_at(&self, position: Point<Pixels>) -> Option<std::ops::Range<usize>> {
        let top = |row| self.list.bounds_for_item(row).map(|row| row.top());
        let (_, spot) = self.traces.at(position, top)?;
        self.document()?.passages.place(&spot)
    }

    /// The block just left, while the page has not read the note as it was written since: it draws
    /// that block as it is written there.
    fn unread(&self) -> Option<(&Closing, &Fade)> {
        let closing = self.closing.as_ref()?;
        let (fade, doc) = (closing.fade.as_ref()?, self.document()?);
        (fade.of != fingerprint(&doc.source)).then_some((closing, fade))
    }

    /// What of the note as it was just written is at `position`, the page not having read it yet:
    /// what follows the block left is further there by what was typed in it.
    fn spot_unread(&self, position: Point<Pixels>) -> Option<Spot> {
        let (closing, fade) = self.unread()?;
        let was = self.document()?.spans.get(closing.block)?.len();
        let top = |row| self.list.bounds_for_item(row).map(|row| row.top());
        let (row, spot) = self.traces.at(position, top)?;
        Some(match row > closing.block {
            true => spot.moved(fade.text.len() as isize - was as isize),
            false => spot,
        })
    }

    /// Where a press at `place` of the page leaves the caret, and what a drag from there takes
    /// with it: the word there from the second click on, its text from the third.
    fn pressed_on(
        &self,
        place: std::ops::Range<usize>,
        clicks: usize,
    ) -> (Option<Left>, Option<std::ops::Range<usize>>) {
        let Some(doc) = self.document() else {
            return (None, None);
        };
        let at = doc.passages.written_at(place.start);
        let left = at.map(|at| Left {
            of: fingerprint(&doc.source),
            at: at..at,
            keeps: false,
        });
        let anchor = match clicks {
            0 | 1 => Some(place),
            2 => doc.passages.word_on(&place),
            _ => doc.passages.text_on(&place),
        };
        (left, anchor)
    }

    /// The note is read as it was written: what was pressed meanwhile selects, and a drag still
    /// under way goes on from there. Nothing when another program wrote it since.
    fn select_held(&mut self, cx: &mut Context<Self>) {
        let pressed = self.press.as_mut().and_then(|press| press.held.take());
        let under_way = pressed.is_some();
        let Some(held) = pressed.or(self.held.take()) else {
            return;
        };
        let doc = self.document().filter(|_| !self.edit);
        let doc = doc.filter(|doc| held.of == fingerprint(&doc.source));
        let place = |spot: &Spot| doc?.passages.place(spot);
        let (from, to) = (place(&held.from), held.to.as_ref().and_then(place));
        let (left, anchor) = match from {
            Some(from) => self.pressed_on(from, held.clicks),
            None => (None, None),
        };
        let Some(anchor) = anchor else {
            if under_way {
                self.press = None;
            }
            return;
        };
        self.left = left;
        if let Some(press) = self.press.as_mut().filter(|_| under_way) {
            press.anchor = anchor.clone();
        }
        match to {
            Some(to) => self.select(Selection::between(anchor, to), cx),
            None if held.clicks > 1 => self.select(Selection::of(anchor), cx),
            None => {}
        }
    }

    /// Whether `position` is beside the column the page's text is in.
    fn is_beside(&self, position: Point<Pixels>, cx: &App) -> bool {
        let wide = self.wide.get();
        let column = wide.min(px(cx.global::<Config>().column));
        let left = self.list.viewport_bounds().left() + (wide - column) * 0.5 + px(SIDE);
        position.x < left || position.x > left + column - px(2. * SIDE)
    }

    /// Does `then` once the page as it is now was drawn.
    fn once_drawn(
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        // What is asked of the next frame is done before it is drawn.
        cx.on_next_frame(window, move |_, window, cx| {
            cx.on_next_frame(window, move |this, _, cx| then(this, cx));
        });
    }

    /// The left button pressed on the page. Read, what was selected is no more, a second press
    /// selects the word there, a third its text, and a drag selects from there. Not with Ctrl, which
    /// follows links.
    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.dragged = false;
        if self.document().is_none() || event.modifiers.secondary() {
            return;
        }
        if !self.edit {
            self.end_selecting(cx);
        }
        // Beside the text, a press leaves the thread open; on it, the thread stays.
        let x = event.position.x - self.list.viewport_bounds().left();
        self.comments.update(cx, |comments, cx| {
            if comments.is_out_of_column(x) {
                comments.leave(cx);
            }
        });
        if self.edit {
            return self.press_edited(event, window, cx);
        }
        let (clicks, selects) = (event.click_count, event.click_count > 1);
        if let Some(of) = self.unread().map(|(_, fade)| fade.of) {
            self.left = None;
            let from = self.spot_unread(event.position);
            self.press = from.map(|from| Press {
                from: event.position,
                anchor: 0..0,
                now: event.position,
                selects,
                held: Some(Held {
                    of,
                    clicks,
                    from,
                    to: None,
                }),
            });
            return;
        }
        let Some(place) = self.place_at(event.position) else {
            return;
        };
        let (left, anchor) = self.pressed_on(place, clicks);
        self.left = left;
        let Some(anchor) = anchor else {
            return;
        };
        if selects {
            self.select(Selection::of(anchor.clone()), cx);
        }
        self.press = Some(Press {
            from: event.position,
            anchor,
            now: event.position,
            selects,
            held: None,
        });
    }

    /// [`Reader::press`], the note edited. What the block being edited does not hear itself, beside
    /// its text, is given to it; elsewhere, a drag opens the block it starts in, as a click does.
    fn press_edited(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = event.position;
        let beside = self.is_beside(at, cx);
        let mut press = Press {
            from: at,
            anchor: 0..0,
            now: at,
            selects: false,
            held: None,
        };
        if let Some(editing) = &self.editing
            && let Some(row) = self.list.bounds_for_item(editing.block)
            && row.contains(&at)
        {
            let field = editing.field.clone();
            if field.hears(at, beside, cx) {
                return;
            }
            field.press(event, window, cx);
            // The page does not take the keys the text was just given.
            window.prevent_default();
            press.selects = true;
        }
        self.press = Some(press);
    }

    /// Edits the block nearest to `position`, the caret as near.
    fn edit_near(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let top = |row| self.list.bounds_for_item(row).map(|row| row.top());
        if let Some((block, at)) = self.traces.near(position, top) {
            self.edit_block(block, Caret::At(at), window, cx);
        }
    }

    /// The pointer moved, wherever it is in the window.
    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(press) = &mut self.press else {
            return;
        };
        // Let go out of the window.
        if !event.dragging() {
            return self.release(window, cx);
        }
        press.now = event.position;
        let moved = event.position - press.from;
        let starts = !press.selects && f32::from(moved.x).hypot(f32::from(moved.y)) > CLICK;
        press.selects |= starts;
        let (from, selects) = (press.from, press.selects);
        if self.edit {
            if starts {
                self.edit_near(from, window, cx);
            }
            if selects && let Some(editing) = &self.editing {
                editing.field.clone().drag_to(event.position, window, cx);
            }
        } else if selects {
            self.select_to_pointer(cx);
            self.scroll_at_edge(cx);
        }
    }

    /// The left button let go, wherever the pointer is.
    fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edge = None;
        let Some(mut press) = self.press.take() else {
            return;
        };
        self.held = press.held.take();
        if self.edit {
            if press.selects {
                if let Some(editing) = &self.editing {
                    editing.field.clone().let_go(cx);
                }
            } else if self.is_beside(press.from, cx) {
                self.edit_near(press.from, window, cx);
            }
            // A click where no text is leaves the caret where it was.
            cx.defer_in(window, |this, window, cx| this.resume(window, cx));
        }
        if !press.selects {
            return;
        }
        // What is offered beside the selection waits for this. Let go out of the window, nothing
        // else draws the page again.
        cx.notify();
        // The click this makes on what is under it comes next, in the same event.
        self.dragged = true;
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            this.update(cx, |this, _| this.dragged = false).ok();
        });
    }

    /// Selects from where the button was pressed to the pointer, or to the edge of the page it is
    /// past.
    fn select_to_pointer(&mut self, cx: &mut Context<Self>) {
        let Some(press) = &self.press else {
            return;
        };
        let view = self.list.viewport_bounds();
        let y = press.now.y.max(view.top()).min(view.bottom());
        let (anchor, head) = (press.anchor.clone(), point(press.now.x, y));
        if press.held.is_some() {
            let to = self.spot_unread(head);
            if let Some(held) = self.press.as_mut().and_then(|press| press.held.as_mut()) {
                held.to = to.or(held.to.take());
            }
            return;
        }
        if let Some(head) = self.place_at(head) {
            self.select(Selection::between(anchor, head), cx);
        }
    }

    /// How far the page scrolls at once under the pointer that selects, past its top or its
    /// bottom: none in it.
    fn past_edge(&self) -> Option<Pixels> {
        let y = self.press.as_ref().filter(|press| press.selects)?.now.y;
        let view = self.list.viewport_bounds();
        let (above, below) = (f32::from(view.top() - y), f32::from(y - view.bottom()));
        let (least, most) = EDGE_STEP;
        let step = |past: f32| (past * EDGE_SHARE).clamp(least, most);
        if above > 0. {
            Some(px(-step(above)))
        } else {
            (below > 0.).then(|| px(step(below)))
        }
    }

    /// Scrolls the page for as long as the pointer that selects is past its edge.
    fn scroll_at_edge(&mut self, cx: &mut Context<Self>) {
        if self.past_edge().is_none() {
            self.edge = None;
            return;
        }
        if self.edge.is_some() {
            return;
        }
        self.edge = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EDGE).await;
                let scrolled = this.update(cx, |this, cx| {
                    let step = this.past_edge()?;
                    this.list.scroll_by(step);
                    this.select_to_pointer(cx);
                    cx.notify();
                    Some(())
                });
                if !matches!(scrolled, Ok(Some(()))) {
                    break;
                }
            }
        }));
    }

    /// Selects the first word in sight, for the keys to go on from.
    fn start_selection(&mut self, _: &StartSelection, _: &mut Window, cx: &mut Context<Self>) {
        let view = self.list.viewport_bounds();
        let first = self.place_at(point(view.left(), view.top() + px(ROOM)));
        let page = self.document().map(|doc| &doc.passages);
        let word = first.and_then(|first| page?.word_at(first.start));
        if let Some(word) = word {
            self.select(Selection::of(word), cx);
        }
    }

    fn end_selection(&mut self, _: &EndSelection, _: &mut Window, cx: &mut Context<Self>) {
        self.end_selecting(cx);
    }

    fn copy_selection(&mut self, _: &CopySelection, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(passage) = self.passage() {
            cx.write_to_clipboard(ClipboardItem::new_string(passage.words.clone()));
        }
    }

    /// A key the page does nothing with, where a note is read: of a letter, it says how to write.
    fn unused(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.edit || self.document().is_none() || self.comments.read(cx).is_typing() {
            return;
        }
        let key = &event.keystroke;
        let held = key.modifiers.control || key.modifiers.alt || key.modifiers.platform;
        let mut typed = key.key_char.as_deref().unwrap_or(&key.key).chars();
        let letter = typed.next().is_some_and(char::is_alphabetic) && typed.next().is_none();
        // The start of a key of two letters.
        let starts = matches!(key.key.as_str(), "g" | "z");
        if letter && !held && !starts {
            self.say(READING, cx);
        }
    }

    /// Moves the selection by `step`, or its end alone when it `extends`.
    fn step(&mut self, step: Step, extends: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(doc), Some(selected)) = (self.document(), &self.selected) else {
            return;
        };
        if let Some(places) = doc.passages.step(&selected.places, step, extends) {
            self.select(places, cx);
            self.show_head(SHOWN_WITHIN, window, cx);
        }
    }

    /// `page`, the action `A` moving its selection.
    fn on_step<A: Action>(
        page: Stateful<Div>,
        step: Step,
        extends: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        page.on_action(
            cx.listener(move |this, _: &A, window, cx| this.step(step, extends, window, cx)),
        )
    }

    /// `page` hearing the keys that move its selection.
    fn on_steps(page: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        use Step::{NextBlock, NextWord, PreviousBlock, PreviousWord};
        let page = Self::on_step::<SelectNextBlock>(page, NextBlock, false, cx);
        let page = Self::on_step::<SelectPreviousBlock>(page, PreviousBlock, false, cx);
        let page = Self::on_step::<SelectNextWord>(page, NextWord, false, cx);
        let page = Self::on_step::<SelectPreviousWord>(page, PreviousWord, false, cx);
        let page = Self::on_step::<ExtendToNextBlock>(page, NextBlock, true, cx);
        let page = Self::on_step::<ExtendToPreviousBlock>(page, PreviousBlock, true, cx);
        let page = Self::on_step::<ExtendToNextWord>(page, NextWord, true, cx);
        Self::on_step::<ExtendToPreviousWord>(page, PreviousWord, true, cx)
    }

    /// Scrolls to where the selection goes to, when it is out of sight; once its block is laid
    /// out, within `tries` frames.
    fn show_head(&mut self, tries: usize, window: &mut Window, cx: &mut Context<Self>) {
        let head = match (self.document(), &self.selected) {
            (Some(doc), Some(selected)) => doc.passages.head(&selected.places),
            _ => None,
        };
        let Some(head) = head else {
            return;
        };
        let top = |row| self.list.bounds_for_item(row).map(|row| row.top());
        if let Some(at) = self.traces.place(head.source, top) {
            let view = self.list.viewport_bounds();
            let above = at.top() - view.top() - px(ROOM);
            let below = at.bottom() - view.bottom() + px(ROOM);
            // What is higher than the view shows its top.
            let by = if above < px(0.) {
                above
            } else {
                below.min(above)
            };
            if above < px(0.) || by > px(0.) {
                self.list.scroll_by(by);
                cx.notify();
            }
            return;
        }
        if tries == 0 {
            return;
        }
        if head.folded {
            self.reveal(head.block);
        }
        self.list.scroll_to_reveal_item(head.block);
        cx.notify();
        cx.on_next_frame(window, move |this, window, cx| {
            this.show_head(tries - 1, window, cx)
        });
    }

    /// `i`: the file is edited, a note as [`Reader::start_edit`] says.
    fn edit_asked(&mut self, _: &EditBlock, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = &self.code {
            let focus = code.field.read(cx).focus_handle(cx);
            return window.focus(&focus, cx);
        }
        // An HTML page's own keys, until `Esc`, as a click in it gives them.
        if let Some((page, _)) = &self.html {
            let focus = page.read(cx).focus_handle(cx);
            return window.focus(&focus, cx);
        }
        self.start_edit(window, cx);
    }

    /// Whether the file shown is a note, drawn or raw, which is read or edited.
    fn is_note(&self) -> bool {
        match &self.content {
            Content::Markdown(_) => true,
            Content::Raw { lang, text } => *lang == "md" && !slides::is_deck(text),
            _ => false,
        }
    }

    fn set_edit(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.edit == on {
            return;
        }
        self.edit = on;
        self.comments
            .update(cx, |comments, cx| comments.set_writing(on, cx));
        cx.notify();
    }

    /// The note is edited from now on: what is selected in a block stays selected in it; else the
    /// caret goes where the note was last clicked, or the caret left, when it is in sight; else to
    /// the first block in sight. Over several blocks, it goes where what is selected starts.
    fn start_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.content, Content::Raw { .. }) && self.is_note() {
            self.toggle_view(&ToggleView, window, cx);
            self.pending_start = true;
            return;
        }
        let Some(doc) = self.document().filter(|_| self.editable && !self.edit) else {
            // It says why it is not.
            return match self.edit {
                true => self.resume(window, cx),
                false => self.edit_block(0, Caret::Start, window, cx),
            };
        };
        // Not read again yet since it was left: edited as it was written, or what is typed next
        // would be put in place of a text the file does not hold any more.
        if let Some((closing, fade)) = self.unread() {
            let len = fade.text.len();
            let left = self.left.as_ref().filter(|left| left.of == fade.of);
            let within = |at: usize| at.saturating_sub(fade.start).min(len);
            let caret = match left {
                Some(left) => Caret::Range(within(left.at.start), within(left.at.end)),
                None => Caret::End,
            };
            let (block, text) = (closing.block, fade.text.clone());
            return self.edit(block, caret, Some(text), window, cx);
        }
        let left = self.left.as_ref();
        let left = left.filter(|left| left.of == fingerprint(&doc.source));
        let place = match (self.passage(), left) {
            (Some(passage), _) => {
                let at = passage.source.clone();
                let (first, last) = (self.block_at(at.start), self.block_at(at.end - 1));
                // What has no words of its own is not typed over by the first letter.
                let whole = match doc.blocks.get(first) {
                    Some(Block::FrontMatter(_)) => true,
                    block => block.is_some_and(|block| block.whole().is_some()),
                };
                match (first == last, whole) {
                    (true, false) => Some(at),
                    // An image's address is what is put right.
                    (true, true) if doc.source[at.clone()].starts_with('!') => Some(at.end..at.end),
                    _ => Some(at.start..at.start),
                }
            }
            (None, Some(left)) => Some(left.at.clone()).filter(|at| self.is_in_sight(at.start)),
            (None, None) => None,
        };
        match place {
            Some(at) => self.edit_at(at, window, cx),
            None => self.edit_in_sight(window, cx),
        }
    }

    /// Edits the block that holds what is written at `at` of the note, that selected.
    fn edit_at(&mut self, at: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let block = self.block_at(at.start);
        let span = self
            .document()
            .and_then(|doc| doc.spans.get(block).cloned());
        let span = span.unwrap_or(0..0);
        let within = |place: usize| place.clamp(span.start, span.end) - span.start;
        let caret = Caret::Range(within(at.start), within(at.end));
        self.edit_block(block, caret, window, cx);
    }

    /// The top-level block that holds what is written at `at`, its end included, else the next one.
    fn block_at(&self, at: usize) -> usize {
        self.document().map_or(0, |doc| {
            let block = doc.spans.partition_point(|span| span.end < at);
            block.min(doc.spans.len().saturating_sub(1))
        })
    }

    /// Whether what is written at `at` is drawn in the window.
    fn is_in_sight(&self, at: usize) -> bool {
        let top = |row| self.list.bounds_for_item(row).map(|row| row.top());
        let drawn = |at| self.traces.place(at, top);
        // The end of a text is after its last character.
        let drawn = drawn(at).or_else(|| drawn(at.checked_sub(1)?));
        let view = self.list.viewport_bounds();
        drawn.is_some_and(|at| at.top() < view.bottom() && at.bottom() > view.top())
    }

    /// Scrolls to the block `block`, once laid out, when none of it is in sight.
    fn bring_in_sight(&mut self, block: usize, cx: &mut Context<Self>) {
        let view = self.list.viewport_bounds();
        let seen = self.list.bounds_for_item(block);
        if !seen.is_some_and(|row| row.top() < view.bottom() && row.bottom() > view.top()) {
            self.list.scroll_to_reveal_item(block);
            cx.notify();
        }
    }

    /// The note is edited and no block of it is, the page with the keys: the caret goes back where
    /// it was left. Not while the button is held: what it is pressed for comes first.
    fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waits = self.press.is_some() || self.loading || self.pending_edit.is_some();
        let Some(doc) = self.document() else {
            return;
        };
        if !self.edit || self.editing.is_some() || waits || !self.focus.is_focused(window) {
            return;
        }
        let of = fingerprint(&doc.source);
        let left = self.left.as_ref().filter(|left| left.of == of);
        match left.map(|left| left.at.clone()) {
            Some(at) => self.edit_at(at, window, cx),
            // Written, and not read again yet: `loaded` asks again.
            None if self.left.is_some() => {}
            None => self.edit_in_sight(window, cx),
        }
    }

    /// Edits the first block in sight.
    fn edit_in_sight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (top, within) = self.position(cx);
        // A block more than half gone above is not the one being read.
        let block = if within > 40. { top + 1 } else { top };
        let last = self.document().map_or(0, |doc| doc.blocks.len());
        self.edit_block(block.min(last.saturating_sub(1)), Caret::Start, window, cx);
    }

    /// The block edited, for the note to go on being edited there under another path.
    fn edited(&self, cx: &App) -> Option<Option<Left>> {
        self.edit.then(|| self.left_at(cx))
    }

    /// [`Reader::edited`], once the note is being read at its new path.
    fn edit_on(
        &mut self,
        edited: Option<Option<Left>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(left) = edited {
            self.left = left;
            self.set_edit(true, cx);
            window.focus(&self.focus, cx);
        }
    }

    /// Where the caret is, in the note as it was last read, what is typed in the block written.
    fn left_at(&self, cx: &App) -> Option<Left> {
        let (editing, doc) = (self.editing.as_ref()?, self.document()?);
        if editing.field.value(cx) != editing.original {
            return None;
        }
        let start = match doc.spans.get(editing.block) {
            Some(span) if doc.source_of(editing.block) == editing.original => span.start,
            None if editing.original.is_empty() => 0,
            _ => return None,
        };
        let (at, keeps) = editing.field.chosen(cx);
        Some(Left {
            of: fingerprint(&doc.source),
            at: start + at.start..start + at.end,
            keeps: keeps && self.whole.is_none(),
        })
    }

    /// The note is read again, what is selected in the block left still selected, as it is read.
    fn leave_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(true, window, cx);
        self.pending_edit = None;
        self.press = None;
        self.set_edit(false, cx);
        self.keep_selected(cx);
    }

    /// Selects where it is read what was selected in the block left, once the note is the one it
    /// was written in.
    fn keep_selected(&mut self, cx: &mut Context<Self>) {
        let (Some(left), Some(doc)) = (&self.left, self.document()) else {
            return;
        };
        if self.edit || left.of != fingerprint(&doc.source) {
            return;
        }
        let places = match left.keeps {
            true => doc.passages.within(&left.at),
            false => None,
        };
        // A block that cannot be selected in while its marks fade out is read at once: what is
        // selected shows, and a press on it finds its text.
        if self.closing.as_ref().is_some_and(|it| it.fade.is_none()) {
            self.read_closed(cx);
        }
        if let Some(left) = &mut self.left {
            left.keeps = false;
        }
        if let Some(places) = places {
            self.select(places, cx);
        }
    }

    /// The block just edited is read again.
    fn read_closed(&mut self, cx: &mut Context<Self>) {
        let Some(closing) = self.closing.take() else {
            return;
        };
        // It is back in place: it does not rise into it.
        if let Some(doc) = self.document()
            && closing.block < doc.blocks.len()
        {
            let print = fingerprint(doc.source_of(closing.block));
            self.settled.insert(print);
        }
        cx.notify();
    }

    /// The marks of the block just edited are gone: it is read again, once the page has read what
    /// was typed in it.
    fn marks_gone(&mut self, cx: &mut Context<Self>) {
        if let Some(closing) = &mut self.closing {
            closing.ended = true;
        }
        if self.unread().is_none() {
            self.read_closed(cx);
        }
    }

    /// The note was read again: the block just left goes on fading out while it is still there as
    /// it was left, and is read as the page now is otherwise.
    fn check_fade(&mut self, cx: &mut Context<Self>) {
        let Some(closing) = &self.closing else {
            return;
        };
        let Some(fade) = &closing.fade else {
            return;
        };
        let block = closing.block;
        let same = self.document().is_some_and(|doc| {
            fade.of == fingerprint(&doc.source)
                && doc.blocks.get(block).is_some_and(fades)
                && doc.spans[block].start == fade.start
                && doc.source_of(block).trim_end() == fade.text.trim_end()
        });
        if !same || closing.ended {
            self.read_closed(cx);
        }
    }

    /// What of the block being edited is commented, drawn in it: where it was before what is typed.
    fn mark_field(&mut self, cx: &mut Context<Self>) {
        let (Some(editing), Some(doc)) = (&self.editing, self.document()) else {
            return;
        };
        let Some(span) = doc.spans.get(editing.block).cloned() else {
            return;
        };
        let (was, now) = (doc.source_of(editing.block), editing.field.value(cx));
        let inks = Inks::new(&palette(cx));
        let marks = self.comments.read(cx).marks(&span).into_iter();
        let marks = marks.filter_map(|mark| {
            let start = mark.at.start.max(span.start) - span.start;
            let end = mark.at.end.min(span.end) - span.start;
            Some(Commented {
                at: selection::carried(was, &now, &(start..end))?,
                inks: inks.of(mark.open),
            })
        });
        let marks = marks.collect();
        editing.field.clone().mark(marks, cx);
    }

    /// Edits the block `block` where it is read, the caret where `caret` says.
    pub fn edit_block(
        &mut self,
        block: usize,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(block, caret, None, window, cx);
    }

    /// [`Reader::edit_block`], or, given `written`, the line the file was just written to hold
    /// there, before it is read again.
    fn edit(
        &mut self,
        block: usize,
        caret: Caret,
        written: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_editing(window, cx);
        // The drag that opens a block goes on in it.
        let press = self.press.take();
        self.end_selecting(cx);
        self.press = press;
        if !self.editable && matches!(self.content, Content::Markdown(_) | Content::Code { .. }) {
            return self.say(NOT_UTF8, cx);
        }
        let (Some(path), Content::Markdown(doc)) = (&self.path, &self.content) else {
            return self.say("Only Markdown is edited here: `e` opens nvim", cx);
        };
        let typed_over = written.is_some();
        let (original, table, listed) = match written {
            // A line typed over the whole note is a list's item when it reads as one, else a
            // paragraph, whatever the file read before or after the write says block 0 is.
            Some(written) => {
                let listed = list::is_item(&written);
                (written, false, listed)
            }
            None => {
                // An empty page has its first line to write on.
                let blank = doc.blocks.is_empty() && block == 0;
                if block >= doc.blocks.len() && !blank {
                    return;
                }
                let original = if blank {
                    String::new()
                } else {
                    doc.source_of(block).to_string()
                };
                let kind = doc.blocks.get(block);
                (
                    original,
                    matches!(kind, Some(Block::Table(_))),
                    matches!(kind, Some(Block::List { .. })),
                )
            }
        };
        let links = Rc::new(Links::new(
            path.parent().unwrap_or(Path::new(".")).to_path_buf(),
            doc.anchors.keys().cloned().collect(),
        ));
        let on = move |this: &mut Self,
                       event: &LiveEvent,
                       window: &mut Window,
                       cx: &mut Context<Self>| {
            // Not where it was opened: another program may have moved it since.
            let Some(block) = this.editing.as_ref().map(|editing| editing.block) else {
                return;
            };
            match event {
                LiveEvent::Change => {
                    this.changed(block, typed_over, window, cx);
                    this.mark_field(cx);
                }
                LiveEvent::Blur => this.blurred(window, cx),
                LiveEvent::Leave(edge) => this.leave(block, *edge, window, cx),
                // A paragraph breaks its own lines; tables and lists take these themselves.
                LiveEvent::Break(_) | LiveEvent::Join => {}
                LiveEvent::Follow(link) => this.follow(link, window, cx),
                LiveEvent::SelectNote => this.select_note(cx),
                LiveEvent::Note(key) => this.note_key(key, window, cx),
                LiveEvent::NothingToUndo => this.undo_note(window, cx),
            }
        };
        // Edited again while its marks were fading out.
        let again = self.closing.take_if(|closing| closing.block == block);
        let shown = again.and_then(|closing| match closing.field {
            Field::Text(field) => Some(field.read(cx).shown(cx)),
            _ => None,
        });
        let (field, events) = if table {
            let table = cx.new(|cx| TableEdit::new(original.clone(), caret, links, window, cx));
            let events = cx.subscribe_in(&table, window, move |this, _, event, window, cx| {
                on(this, event, window, cx)
            });
            (Field::Table(table), events)
        } else if listed {
            let list = cx.new(|cx| ListEdit::new(original.clone(), caret, links, window, cx));
            let events = cx.subscribe_in(&list, window, move |this, _, event, window, cx| {
                on(this, event, window, cx)
            });
            (Field::List(list), events)
        } else {
            let text = cx.new(|cx| {
                let text = LiveBlock::new(original.clone(), caret, links, window, cx)
                    .in_note()
                    .keeping_breaks();
                match shown {
                    Some(shown) => text.going_on(shown, cx),
                    None => text,
                }
            });
            let events = cx.subscribe_in(&text, window, move |this, _, event, window, cx| {
                on(this, event, window, cx)
            });
            (Field::Text(text), events)
        };
        let focus = field.focus_handle(cx);
        window.focus(&focus, cx);
        self.set_edit(true, cx);
        self.edits += 1;
        self.editing = Some(Editing {
            id: self.edits,
            block,
            original,
            field,
            autosave: None,
            _events: events,
        });
        self.keep_built(block, Some(focus));
        self.mark_field(cx);
        cx.notify();
    }

    /// Keeps the block `block` built while it is scrolled out of sight (`focus`, the field it
    /// is edited in, holds the keys), or lets it go again (`None`). The reading position stays.
    fn keep_built(&mut self, block: usize, focus: Option<FocusHandle>) {
        if block >= self.list.item_count() {
            return;
        }
        let top = self.list.logical_scroll_top();
        self.list.splice_focusable(block..block + 1, [focus]);
        self.list.scroll_to(top);
    }

    /// The block being edited changed. A paragraph given a bullet is a list: written, it is
    /// edited again as one, at once for a line typed over the whole note (`typed_over`).
    fn changed(
        &mut self,
        block: usize,
        typed_over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Changed by a key the whole note's selection did not take (a list's Tab, a row
        // added): what it selected is not the note any more.
        self.drop_whole(cx);
        self.autosave_later(cx);
        let Some(Editing {
            field: Field::Text(text),
            ..
        }) = &self.editing
        else {
            return;
        };
        let (line, caret) = {
            let text = text.read(cx);
            (text.value().to_string(), text.caret())
        };
        let paragraph = typed_over
            || self
                .document()
                .is_some_and(|doc| matches!(doc.blocks.get(block), Some(Block::Paragraph(_))));
        if !paragraph || !list::is_item(&line) {
            return;
        }
        let original = self.editing.as_ref().map(|e| e.original.clone());
        let written = self.write_edit(cx);
        if typed_over && let Some((before, after)) = written {
            // A line typed over the whole note, and nothing else in the file: its undos go with
            // its field, so what it is written as now is what one undo writes the note over.
            if original.is_some_and(|original| before.trim_end_matches('\n') == original)
                && let Some((replaced, _)) = &mut self.replaced
            {
                replaced.retype(after);
            }
            // Edited at once as the list it is, the caret right after what was typed: the keys
            // that follow reach it, and its undos, never the reader's own while the file is
            // read again.
            self.abandon_editing(cx);
            self.edit(block, Caret::Offset(caret), Some(line), window, cx);
            return;
        }
        self.finish_editing(window, cx);
        // Edited again once the file is read again, as the list it is now.
        self.pending_edit = Some((block, Caret::Start));
        self.reload(cx);
    }

    fn autosave_later(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        editing.autosave = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE).await;
            this.update(cx, |this, cx| this.write_edit(cx)).ok();
        }));
    }

    /// Writes the block being edited into the file, in place of what it was. When the file
    /// changed around it so much that it is not found once, nothing is written and the text goes
    /// to the clipboard.
    /// The file is read again just before it is written, and replaced whole: what another
    /// program wrote elsewhere in it is kept. Written: what the file held, and holds now.
    fn write_edit(&mut self, cx: &mut Context<Self>) -> Option<(String, String)> {
        let (Some(path), Some(editing)) = (self.path.clone(), &mut self.editing) else {
            return None;
        };
        let text = editing.field.value(cx);
        if text == editing.original {
            return None;
        }
        let (original, edit) = (editing.original.clone(), editing.id);
        let written = fsio::update(&path, |now| whole::spliced(now, &original, &text));
        match written {
            Ok(Update::Written { before, after }) => {
                // Read again as written, it is back in place: it does not rise into it.
                self.settled.insert(fingerprint(&text));
                editing.original = text.clone();
                Self::read_too(&path, &original, &text, &after, cx);
                self.wrote(Change {
                    edit,
                    at: before.find(&original).unwrap_or(0),
                    was: original,
                    now: text,
                    before: fingerprint(&before),
                    after: fingerprint(&after),
                });
                // Shown at once as written, rather than when the watch tells of it: the page
                // left now is marked read with the change in it.
                self.reload(cx);
                return Some((before, after));
            }
            Ok(Update::Left(_)) => self.rescue(
                text,
                "The block changed on disk: your text is in the clipboard",
                cx,
            ),
            Ok(Update::Busy) => self.rescue(
                text,
                "The file kept changing: not written, your text is in the clipboard",
                cx,
            ),
            Err(error) => self.rescue(
                text,
                format!("Cannot write: {error}. Your text is in the clipboard"),
                cx,
            ),
        }
        None
    }

    /// The user's own change of `was` for `now` in the file at `path`, which holds `after` since, is
    /// read already: what is shown as new stays what others wrote.
    fn read_too(path: &Path, was: &str, now: &str, after: &str, cx: &mut Context<Self>) {
        let read = match state::last_read(path) {
            Some(read) if was.is_empty() && read.trim().is_empty() => after.to_string(),
            Some(read) if !was.is_empty() && read.matches(was).count() == 1 => {
                read.replacen(was, now, 1)
            }
            _ => return,
        };
        state::mark_read(path, &read);
        cx.emit(ReaderEvent::MarkedRead(path.to_path_buf()));
    }

    /// Keeps `change`, just written, to be undone where the note is read: with what was written of
    /// the same block since it is edited.
    fn wrote(&mut self, change: Change) {
        self.undone.clear();
        match self.done.last_mut() {
            Some(last) if change.edit > 0 && last.edit == change.edit => {
                last.at = change.at;
                last.now = change.now;
                last.after = change.after;
                if last.was == last.now {
                    self.done.pop();
                }
            }
            _ => self.done.push(change),
        }
        let held = |changes: &[Change]| -> usize {
            let texts = changes.iter().map(|c| c.was.len() + c.now.len());
            texts.sum()
        };
        while self.done.len() > CHANGES || (self.done.len() > 1 && held(&self.done) > CHANGED) {
            self.done.remove(0);
        }
    }

    /// `Ctrl-z` where the note is read: the last change Rature wrote in it is undone, and shown.
    fn undo_change(&mut self, _: &UndoChange, _: &mut Window, cx: &mut Context<Self>) {
        self.step_change(false, cx);
    }

    fn redo_change(&mut self, _: &RedoChange, _: &mut Window, cx: &mut Context<Self>) {
        self.step_change(true, cx);
    }

    /// The last change undone, or the last one undone made `again`: what another program wrote
    /// elsewhere in the note is kept.
    fn step_change(&mut self, again: bool, cx: &mut Context<Self>) {
        if !self.is_note() {
            return cx.propagate();
        }
        let from = if again {
            &mut self.undone
        } else {
            &mut self.done
        };
        let (Some(mut change), Some(path)) = (from.pop(), self.path.clone()) else {
            let what = if again { "redo" } else { "undo" };
            return self.say(format!("Nothing to {what}"), cx);
        };
        let (old, new) = match again {
            true => (change.was.clone(), change.now.clone()),
            false => (change.now.clone(), change.was.clone()),
        };
        let mut at = None;
        let written = fsio::update(&path, |file| {
            let start = change.place(file, again)?;
            at = Some(start);
            let (head, tail) = (file.get(..start)?, file.get(start + old.len()..)?);
            Some(format!("{head}{new}{tail}"))
        });
        match written {
            Ok(Update::Written { after, .. }) => {
                Self::read_too(&path, &old, &new, &after, cx);
                change.at = at.unwrap_or(change.at);
                self.pending_sight = Some(change.at);
                let to = if again {
                    &mut self.done
                } else {
                    &mut self.undone
                };
                to.push(change);
                self.reload(cx);
            }
            Ok(Update::Left(_)) => {
                self.say("The note changed there since: it is left as it is", cx)
            }
            Ok(Update::Busy) => {
                self.put_back(change, again);
                self.fail("The file kept changing: nothing done yet", cx)
            }
            Err(error) => {
                self.put_back(change, again);
                self.fail(format!("Cannot write: {error}"), cx)
            }
        }
    }

    /// `change` could not be undone, or made `again`, now: it can be later.
    fn put_back(&mut self, change: Change, again: bool) {
        match again {
            true => self.undone.push(change),
            false => self.done.push(change),
        }
    }

    /// The keys left the block being edited: it is written. They stay where they went, or go to
    /// the page when they went nowhere, the window left for another.
    fn blurred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.editing.as_ref().map(|e| e.field.focus_handle(cx));
        let focused = window.focused(cx);
        let went = focused.filter(|to| Some(to) != own.as_ref() && *to != self.focus);
        self.finish_editing(window, cx);
        if let Some(went) = went {
            window.focus(&went, cx);
        }
    }

    /// The block being edited, if any, is written and left; the page takes the keys. The note is
    /// still edited, if it was.
    pub fn finish_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(false, window, cx);
    }

    /// [`Reader::finish_editing`], the note left to be read when `reads`: the block's marks then
    /// fade out as they came, and it is selected in meanwhile.
    fn finish(&mut self, reads: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        let (original, typed) = (editing.original.clone(), editing.field.value(cx));
        let (chosen, keeps) = editing.field.chosen(cx);
        self.left = self.left_at(cx);
        let whole = self.whole.take().is_some();
        let keeps = keeps && !whole;
        let written = self.write_edit(cx);
        // Written, it is a place of the note as it is since.
        if typed != original
            && let Some((before, after)) = written
        {
            let start = before.find(&original).unwrap_or(0);
            self.left = Some(Left {
                of: fingerprint(&after),
                at: start + chosen.start..start + chosen.end,
                keeps,
            });
        }
        let Some(editing) = self.editing.take() else {
            return;
        };
        let fade = match reads {
            true => self.fade_of(&editing, typed),
            false => None,
        };
        let (block, field) = (editing.block, editing.field);
        match (&field, &fade) {
            (Field::Text(text), Some(_)) => text.update(cx, |text, cx| text.fade(cx)),
            _ => field.close(cx),
        }
        self.keep_built(block, None);
        // The marks fade out first; without motion they are gone already.
        let still = cx.reduce_motion();
        let fading = match &fade {
            _ if still => Duration::ZERO,
            Some(_) => ENTER,
            None => MODAL,
        };
        let end = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(fading).await;
            this.update(cx, |this, cx| this.marks_gone(cx)).ok();
        });
        let gone = still && fade.is_some();
        self.closing = Some(Closing {
            block,
            field,
            fade,
            ended: false,
            _end: end,
        });
        if gone {
            self.marks_gone(cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// What the block `editing`, just left holding `text`, is while its marks fade out; none for
    /// what is read otherwise than as a paragraph or a heading, and when what was typed could not
    /// be written.
    fn fade_of(&self, editing: &Editing, text: String) -> Option<Fade> {
        let doc = self.document()?;
        let is_text = matches!(editing.field, Field::Text(_));
        if !is_text || !doc.blocks.get(editing.block).is_some_and(fades) {
            return None;
        }
        if doc.source_of(editing.block) == text {
            return Some(Fade {
                of: fingerprint(&doc.source),
                start: doc.spans[editing.block].start,
                text,
            });
        }
        // Written, now or as it was typed, and not read again yet.
        let last = self.done.last();
        let last = last.filter(|last| last.edit == editing.id && last.now == text)?;
        Some(Fade {
            of: last.after,
            start: last.at,
            text,
        })
    }

    /// The caret was moved out of the block `block`: the one beyond is edited, the caret on
    /// the side it came from.
    fn leave(&mut self, block: usize, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.document().map_or(0, |doc| doc.blocks.len());
        let (next, caret) = match edge {
            Edge::Above | Edge::Before if block > 0 => (block - 1, Caret::End),
            Edge::Below | Edge::After if block + 1 < count => (block + 1, Caret::Start),
            _ => return,
        };
        self.edit_block(next, caret, window, cx);
    }

    /// Ctrl-a in the block being edited: the whole note is selected, as the file holds it once
    /// what was typed in the block is written.
    fn select_note(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.write_edit(cx);
        let file = match std::fs::read_to_string(&path) {
            Ok(file) => file,
            Err(error) => return self.fail(format!("Cannot read the note: {error}"), cx),
        };
        let Some(editing) = &self.editing else {
            return;
        };
        let typed = editing.field.value(cx);
        let Some(whole) = Whole::select(&file, &editing.original, &typed) else {
            return self.say("The note changed on disk: nothing selected", cx);
        };
        editing.field.set_whole(true, cx);
        self.whole = Some(whole);
        cx.notify();
    }

    /// The whole note is selected no more.
    fn drop_whole(&mut self, cx: &mut Context<Self>) {
        if self.whole.take().is_some() {
            if let Some(editing) = &self.editing {
                editing.field.set_whole(false, cx);
            }
            cx.notify();
        }
    }

    /// A key pressed while the whole note is selected, carried out on the note.
    fn note_key(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let Some(whole) = self.whole.take() else {
            return;
        };
        let blocks = self.document().map_or(0, |doc| doc.blocks.len());
        let effect = whole.key(key, blocks);
        if effect.keeps_selection() {
            self.whole = Some(whole.clone());
        } else if let Some(editing) = &self.editing {
            editing.field.set_whole(false, cx);
        }
        match effect {
            Effect::Copy(note) => cx.write_to_clipboard(ClipboardItem::new_string(note)),
            Effect::Drop => {}
            Effect::Leave { block, end } => match self.editing.as_ref().map(|e| e.block == block) {
                // The note's first or last block is the one edited: its caret goes to its edge.
                Some(true) => {
                    if let Some(editing) = &self.editing {
                        editing.field.enter_edge(end, window, cx);
                    }
                }
                Some(false) => {
                    let caret = if end { Caret::End } else { Caret::Start };
                    self.edit_block(block, caret, window, cx);
                }
                None => {}
            },
            Effect::Replace {
                clipboard,
                replaced,
            } => {
                if let Some(note) = clipboard {
                    cx.write_to_clipboard(ClipboardItem::new_string(note));
                }
                self.replace_note(whole.note(), replaced, window, cx);
            }
        }
        cx.notify();
    }

    /// Writes `replaced` over the whole note, while the file still holds `note`. Once it is
    /// read again, its last block is edited, the caret at its end, after what was typed.
    fn replace_note(
        &mut self,
        note: &str,
        replaced: Replaced,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let after = replaced.after().to_string();
        match fsio::update(&path, |now| (now == note).then(|| after.clone())) {
            Ok(Update::Written { .. }) => {
                // Typed over whole, the note is the user's own: read as it now is.
                let read = state::last_read(&path);
                if read.is_some() {
                    state::mark_read(&path, &after);
                    cx.emit(ReaderEvent::MarkedRead(path));
                }
                // What the block held went with the rest: it is not written back.
                self.abandon_editing(cx);
                self.wrote(Change {
                    edit: 0,
                    at: 0,
                    was: note.to_string(),
                    now: after.clone(),
                    before: fingerprint(note),
                    after: fingerprint(&after),
                });
                self.replaced = Some((replaced, read));
                // A line typed over the note is edited at once, as the paragraph or the list's
                // item it is: the keys that follow reach it, never the reader's own (`q`
                // quits). Lines pasted wait for the file to be read again, to be edited as the
                // blocks they are.
                let line = after.trim_end_matches('\n');
                if line.contains('\n') {
                    window.focus(&self.focus, cx);
                    self.pending_edit = Some((usize::MAX, Caret::End));
                } else {
                    self.edit(0, Caret::End, Some(line.to_string()), window, cx);
                }
                self.reload(cx);
            }
            Ok(Update::Left(_) | Update::Busy) => {
                self.say("The note changed on disk: nothing was replaced", cx)
            }
            Err(error) => self.fail(format!("Cannot write: {error}"), cx),
        }
    }

    /// Ctrl-z with nothing left to undo in the block: the note last replaced whole is written
    /// back, unless the file changed since, and read as it was.
    fn undo_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(editing), Some((replaced, _))) =
            (self.path.clone(), &self.editing, &self.replaced)
        else {
            return;
        };
        let (original, typed, replaced) = (
            editing.original.clone(),
            editing.field.value(cx),
            replaced.clone(),
        );
        // The note as it is, what the block holds put in: written back over only while it is
        // still what replaced it, checked and written at once.
        let undone = fsio::update(&path, |now| {
            Whole::select(now, &original, &typed).and_then(|now| replaced.undo(now.note()))
        });
        match undone {
            Ok(Update::Written { .. }) => {
                let read = self.replaced.take().and_then(|(_, read)| read);
                // The note is what it was before it was replaced: what was changed since is gone.
                self.done.clear();
                self.undone.clear();
                // What the block held went with the note it was typed in.
                self.abandon_editing(cx);
                window.focus(&self.focus, cx);
                if let Some(read) = read {
                    state::mark_read(&path, &read);
                    cx.emit(ReaderEvent::MarkedRead(path));
                }
                self.pending_edit = Some((usize::MAX, Caret::End));
                self.reload(cx);
            }
            Ok(Update::Left(_)) => {
                // Said once: the next Ctrl-z with nothing to undo does nothing, as before.
                self.replaced = None;
                self.say(
                    "The note changed since it was replaced: nothing to undo",
                    cx,
                )
            }
            Ok(Update::Busy) => self.fail("The file kept changing: nothing undone yet", cx),
            Err(error) => self.fail(format!("Cannot write: {error}"), cx),
        }
    }

    fn stop_editing(&mut self, _: &StopEditing, window: &mut Window, cx: &mut Context<Self>) {
        if self.code.is_some() {
            self.write_code(cx);
            return window.focus(&self.focus, cx);
        }
        self.leave_edit(window, cx);
    }

    /// The code editor of the file shown, made the first time it is drawn and given the file's
    /// text again when something else changes it on disk.
    fn sync_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Content::Code { lang, text, .. } = &self.content else {
            self.code = None;
            return;
        };
        // Shown as text that is read, not in an editor that would write it back.
        if !self.editable {
            self.code = None;
            return;
        }
        let numbers = cx.global::<Config>().line_numbers;
        if let Some(code) = &mut self.code {
            code.field
                .update(cx, |field, cx| field.set_line_number(numbers, window, cx));
            if code.on_disk != *text {
                code.on_disk = text.clone();
                code.autosave = None;
                let text = text.clone();
                code.field
                    .update(cx, |field, cx| field.set_value(text, window, cx));
                code.shown = code.field.read(cx).value().to_string();
            }
            return;
        }
        let (lang, text) = (lang.clone(), text.clone());
        let dark = render::is_dark(cx);
        let style = source_style(palette(cx).bg, cx);
        let field = cx.new(|cx| {
            let mut field = EditorState::new(window, cx)
                .line_number(numbers)
                .indent_guides(false)
                .folding(false)
                .language(lang);
            field.set_highlighter_factory(
                Rc::new(move |lang: &str| {
                    Some(Box::new(Highlighter::new(lang, dark)) as Box<dyn InputHighlighter>)
                }),
                cx,
            );
            field.set_editor_style(style);
            field.set_value(text.clone(), window, cx);
            field
        });
        let events = cx.subscribe(&field, |this, _, event: &InputEvent, cx| {
            if let (InputEvent::Change, Some(code)) = (event, &mut this.code) {
                code.autosave = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(AUTOSAVE).await;
                    this.update(cx, |this, cx| this.write_code(cx)).ok();
                }));
            }
        });
        // What the editor holds before anything is typed: opening it writes nothing.
        let shown = field.read(cx).value().to_string();
        self.code = Some(CodeFile {
            field,
            on_disk: text,
            shown,
            autosave: None,
            _events: events,
        });
    }

    /// The raw view's editor, made the first time it is drawn, read only, and given the file's
    /// text again when another program changes it, where it was scrolled to kept.
    fn sync_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Content::Raw { lang, text } = &self.content else {
            self.raw = None;
            return;
        };
        // A note's raw text and a deck's have no line numbers, whatever the setting says.
        let numbers = cx.global::<Config>().line_numbers && *lang != "md";
        if let Some(raw) = &mut self.raw {
            raw.field
                .update(cx, |field, cx| field.set_line_number(numbers, window, cx));
            // The same text read again is a new one only when it differs.
            if !Arc::ptr_eq(&raw.text, text) {
                if raw.text != *text {
                    let given = text.clone();
                    raw.field.update(cx, |field, cx| {
                        let offset = field.scroll_offset();
                        field.set_value(given, window, cx);
                        field.set_scroll_offset(offset, cx);
                    });
                }
                raw.text = text.clone();
            }
            return;
        }
        let (lang, text) = (*lang, text.clone());
        let field = read_only(lang, &text, numbers, palette(cx).bg, window, cx);
        self.raw = Some(RawFile {
            field,
            text,
            height: px(0.),
        });
    }

    /// The page of the HTML file shown, made the first time it is drawn: Servo starts at the first
    /// one. The same file read again keeps it: it follows the files it read itself.
    fn sync_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = match (&self.content, &self.path) {
            (Content::Html, Some(path)) => path.clone(),
            _ => {
                self.html = None;
                return;
            }
        };
        if let Some((view, _)) = &self.html
            && view.read(cx).file() == path
        {
            return;
        }
        let dark = render::is_dark(cx);
        let view = cx.new(|cx| {
            let mut view = HtmlView::new(&path, html_page::SITE, window, cx);
            view.set_dark(dark);
            view
        });
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &HtmlViewEvent, window, cx| match event {
                HtmlViewEvent::ReleaseKeyboard => {
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                HtmlViewEvent::Navigate {
                    url,
                    file,
                    fragment,
                    own,
                    ctrl,
                } => {
                    let (file, fragment) = (file.as_deref(), fragment.as_deref());
                    let to = html_page::leads(url, file, fragment, *own, *ctrl);
                    this.page_leads(url, to, window, cx);
                }
                HtmlViewEvent::Refused(what) => eprintln!("rature: the page was refused {what}"),
                HtmlViewEvent::Console(line) => eprintln!("rature: page: {line}"),
                HtmlViewEvent::Title(_) => {}
            },
        );
        self.html = Some((view, events));
    }

    /// A link of the page followed: a file of its folder opens here, the back key returning to
    /// the page.
    fn page_leads(&mut self, url: &str, to: Leads, window: &mut Window, cx: &mut Context<Self>) {
        match to {
            Leads::File(file, anchor) => {
                let jump = anchor.map_or(Jump::Top, Jump::Anchor);
                let name = name_from(self.folder(), &file);
                self.open_linked(file, &name, jump, window, cx);
            }
            Leads::Browser => cx.open_url(url),
            Leads::Hint(why) => self.say(why, cx),
            Leads::Refused(why) => self.fail(why, cx),
        }
    }

    /// Whether the HTML page shown has the keyboard: every key is then its own, but `Esc`.
    fn page_has_keys(&self, window: &Window, cx: &App) -> bool {
        self.html
            .as_ref()
            .is_some_and(|(view, _)| view.read(cx).focus_handle(cx).contains_focused(window, cx))
    }

    /// The HTML page is about to go: the keys it has, if it has them, come back to the reader.
    fn take_keys_from_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page_has_keys(window, cx) {
            window.focus(&self.focus, cx);
        }
    }

    /// Writes the code editor's text into the file, once something was typed, and only over
    /// the text it was given: a file another program changed meanwhile is not written over.
    fn write_code(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(code)) = (self.path.clone(), &mut self.code) else {
            return;
        };
        let text = code.field.read(cx).value().to_string();
        if text == code.shown || !self.editable {
            return;
        }
        code.autosave = None;
        let expected = code.on_disk.clone();
        match fsio::update(&path, |now| (now == expected).then(|| text.clone())) {
            Ok(Update::Written { .. }) => {
                code.on_disk = text.clone();
                code.shown = text;
            }
            Ok(Update::Left(_)) => {
                // Taken as typed: the reload gives the editor the file's text.
                code.shown = text.clone();
                self.rescue(
                    text,
                    "The file changed on disk: what you typed is in the clipboard",
                    cx,
                );
                self.reload(cx);
            }
            Ok(Update::Busy) => self.fail("The file kept changing: not written yet", cx),
            Err(error) => self.fail(format!("Cannot write: {error}"), cx),
        }
    }

    /// Writes the edit, then formats the whole file as its kind says. A draft is saved where the
    /// desktop's dialog says.
    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if self.draft {
            return self.save_as(cx);
        }
        // A deck is written, never formatted: its text is the editor's own.
        if let Some(deck) = &self.deck {
            return deck.update(cx, |deck, cx| deck.save(cx));
        }
        match self.content {
            Content::Markdown(_) | Content::Code { .. } | Content::Data(_) | Content::Table(_) => {}
            Content::Slides(_) => return,
            // A raw view is read only: its file is formatted from the view it is drawn in.
            Content::Raw { .. } => return self.say("The raw view is read only", cx),
            Content::Image(_)
            | Content::Canvas(_)
            | Content::Html
            | Content::Empty
            | Content::Message(_) => return,
        }
        if !self.editable {
            return self.say(NOT_UTF8, cx);
        }
        self.write_edit(cx);
        self.write_code(cx);
        let Some(path) = self.path.clone() else {
            return;
        };
        let result = fsio::update(&path, |now| {
            let formatted = format::format(&path, now);
            (formatted != now).then_some(formatted)
        });
        match result {
            Ok(Update::Written { before, after }) => {
                if state::last_read(&path).as_deref() == Some(before.as_str()) {
                    state::mark_read(&path, &after);
                }
                if let Some(editing) = &mut self.editing {
                    // The block moved under the formatting: its text is the formatted one now.
                    if let Some(span) = document::block_spans(&after).get(editing.block) {
                        editing.original = after[span.clone()].to_string();
                    }
                }
                self.say("Formatted and saved", cx)
            }
            Ok(Update::Left(_)) => self.say("Saved", cx),
            Ok(Update::Busy) => self.fail("The file kept changing: not formatted", cx),
            Err(error) => self.fail(format!("Cannot save: {error}"), cx),
        }
        if let Some(editing) = &self.editing {
            let original = editing.original.clone();
            editing.field.clone().set_value(original, cx);
        }
    }

    fn save_as_action(&mut self, _: &SaveAs, _: &mut Window, cx: &mut Context<Self>) {
        self.save_as(cx);
    }

    /// Saves the page under the path the desktop's dialog asks for (the XDG portal, which asks
    /// before it names a file already there): a draft becomes that file and its draft goes; a
    /// file is copied there. Either way the window follows, as `Ctrl-s` formatted.
    fn save_as(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        match self.content {
            Content::Markdown(_)
            | Content::Code { .. }
            | Content::Data(_)
            | Content::Table(_)
            | Content::Slides(_)
            | Content::Raw { .. } => {}
            _ => return self.say("Only text is saved as another file", cx),
        }
        if !self.editable {
            return self.say(NOT_UTF8, cx);
        }
        let draft = self.draft;
        let (folder, name) = if draft {
            (save_folder(cx), format!("{}.md", drafts::title(&path)))
        } else {
            (
                path.parent().unwrap_or(Path::new("/")).to_path_buf(),
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        };
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(target))) = chosen.await else {
                return;
            };
            // What was typed while the dialog was open goes into the file before it is read.
            let still = this.update(cx, |this, cx| {
                this.write_edit(cx);
                this.write_code(cx);
                if let Some(deck) = &this.deck {
                    deck.update(cx, |deck, cx| deck.save(cx));
                }
                this.path.as_deref() == Some(path.as_path())
            });
            if !matches!(still, Ok(true)) {
                return;
            }
            let (from, to) = (path.clone(), target.clone());
            let written = cx
                .background_executor()
                .spawn(async move {
                    let text = std::fs::read_to_string(&from)?;
                    if draft {
                        drafts::save(&from, &text, &to)
                    } else {
                        drafts::save_to(&text, &to)
                    }
                })
                .await;
            cx.update_window(window, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.saved_as(path, target, draft, written, window, cx)
                })
            })
            .ok();
        })
        .detach();
    }

    /// The page was saved as `target`, or could not be: the window follows it.
    fn saved_as(
        &mut self,
        from: PathBuf,
        target: PathBuf,
        draft: bool,
        written: std::io::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = written {
            return self.fail(format!("Cannot save: {error}"), cx);
        }
        let target = std::fs::canonicalize(&target).unwrap_or(target);
        let saved = format!("Saved as {}", target.display());
        // Left meanwhile: saved all the same.
        if self.path.as_deref() != Some(from.as_path()) {
            return self.say(saved, cx);
        }
        let (block, within) = self.position(cx);
        let edited = self.edited(cx);
        if draft {
            // Its draft is gone: nothing is left to write in it.
            self.abandon_editing(cx);
            for (path, ..) in self.back.iter_mut().chain(self.forward.iter_mut()) {
                if *path == from {
                    *path = target.clone();
                }
            }
        } else {
            self.remember(cx);
            self.forward.clear();
        }
        // Its place chosen in the save dialog, as a file is in the chooser: at the top.
        self.open(target, Jump::Block(block, within), Opening::Top, window, cx);
        self.edit_on(edited, window, cx);
        self.say(saved, cx);
    }

    /// Whether the file shown is a note with nothing in it.
    fn is_blank(&self) -> bool {
        self.editable
            && !self.loading
            && self
                .document()
                .is_some_and(|doc| doc.source.trim().is_empty())
    }

    /// Makes the empty note shown a deck, unless something was written in it meanwhile.
    fn make_deck(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(window, cx);
        let Some(path) = self.path.clone() else {
            return;
        };
        match fsio::update(&path, |now| now.trim().is_empty().then(slides::blank)) {
            Ok(Update::Written { .. }) => self.reload(cx),
            Ok(_) => self.say("The note is not empty any more", cx),
            Err(error) => self.fail(format!("Cannot write: {error}"), cx),
        }
    }

    /// The bar over the page: where the file is, what changed, and the search.
    fn bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let changes = match &self.board {
            Some(_) => self.canvas_changes.as_ref().map_or(0, |c| c.count()),
            None => self.changes().map_or(0, Changes::count),
        };
        let this = cx.entity().downgrade();
        let act = move |id: &'static str, glyph: Icon, tip: &'static str, run: Run| {
            let this = this.clone();
            Button::icon(id, glyph, tip).on_click(move |_, window, cx| {
                this.update(cx, |this, cx| run(this, window, cx)).ok();
            })
        };
        let crumbs_shown = self.crumbs.look(cx.background_executor().now()).opacity;
        let draft = self.draft;
        let crumbs = self.path.as_deref().map(|path| {
            // A draft's folder is Rature's own: it is named for what it is, not where.
            let folder = path
                .parent()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|_| !draft);
            let file = self.name(path);
            let unsaved = draft.then(|| {
                div()
                    .flex_none()
                    .mono(11.5)
                    .text_color(p.faint)
                    .child("draft, not saved")
            });
            div()
                .flex()
                .items_center()
                .gap(space::SM)
                .min_w_0()
                .overflow_hidden()
                .opacity(crumbs_shown)
                // The file read is a file: its icon by its name, no disk looked at per frame.
                .child(icon(formats::file_icon(path)).text_color(p.mute))
                .children(folder.map(|folder| {
                    div()
                        .flex()
                        .gap(space::SM)
                        .text_color(p.faint)
                        .child(folder)
                        .child("/")
                }))
                .child(
                    div()
                        .text_color(p.text)
                        .medium()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .overflow_hidden()
                        .child(file),
                )
                .children(unsaved)
        });
        let draft_actions = draft.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(act(
                    "save-draft",
                    icons::SAVE,
                    "Save as a file  Ctrl-S",
                    |this, _, cx| this.save_as(cx),
                ))
                .child(act(
                    "discard-draft",
                    icons::DISCARD,
                    "Discard the draft  Shift-Delete",
                    |_, window, cx| window.dispatch_action(Box::new(DiscardDraft), cx),
                ))
        });
        // A canvas's cards, found when the query or the canvas changed: never per frame.
        let hits = match (&self.board, self.query.is_empty()) {
            (_, true) => None,
            (Some(board), false) => Some(board.read(cx).found()),
            (None, false) => Some(self.hits().len()),
        };
        let found = if self.board.is_some() {
            "card"
        } else {
            "block"
        };
        let status: AnyElement = if self.searching || hits.is_some() {
            let focused = self
                .search_field
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
            let frame = div()
                .id("search-field")
                .h(px(28.))
                .w(px(300.))
                .px(space::SM)
                .rounded(px(7.))
                .bg(p.field);
            let label = placeholder(&self.search_field, cx);
            let frame = text_input(frame, &self.search_field, label, window, cx);
            focus_frame("search-field", frame, focused, window, cx)
                .flex()
                .items_center()
                .gap(space::SM)
                .child(icon(Icon::Search).text_color(p.faint))
                .child(
                    div()
                        .key_context("SearchBar")
                        .on_action(cx.listener(Self::clear_search))
                        .flex_1()
                        .min_w_0()
                        .text_color(p.text)
                        .child(Input::new(&self.search_field)),
                )
                .children(hits.map(|n| {
                    div()
                        .flex_none()
                        .mono(11.5)
                        .text_color(if n == 0 { p.fail } else { p.mute })
                        .child(format!("{n} {found}{}", if n == 1 { "" } else { "s" }))
                }))
                .test_support()
                .into_any_element()
        } else if changes > 0 {
            let since = match self.baseline {
                Baseline::LastRead => "since read",
                Baseline::Head => "since commit",
            };
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(24.))
                        .px(space::SM)
                        .mr(space::XS)
                        .rounded_full()
                        .bg(p.wait_bg)
                        .text_color(p.wait)
                        .mono(11.5)
                        .medium()
                        .child(div().size(px(6.)).rounded_full().bg(p.wait))
                        .child(format!(
                            "{changes} change{} {since}",
                            if changes == 1 { "" } else { "s" }
                        )),
                )
                .child(act(
                    "previous-change",
                    Icon::ChevronUp,
                    "Previous change  [c",
                    |this, window, cx| this.previous_change(&PreviousChange, window, cx),
                ))
                .child(act(
                    "next-change",
                    Icon::Chevron,
                    "Next change  ]c",
                    |this, window, cx| this.next_change(&NextChange, window, cx),
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        // New messages on another note show in the tree: hidden, its button says there are some.
        let elsewhere = match (comment_desk::desk(cx), &self.shown) {
            (Some(desk), Some(root)) => desk.read(cx).unseen_in(root, self.path.as_deref()) > 0,
            _ => false,
        };
        let panel = self.tree.map(|(side, shown)| {
            let glyph = match (side, shown) {
                (Side::Left, true) => icons::PANEL_LEFT_CLOSE,
                (Side::Left, false) => icons::PANEL_LEFT,
                (Side::Right, true) => icons::PANEL_RIGHT_CLOSE,
                (Side::Right, false) => Icon::PanelRight,
            };
            let tip = if shown {
                "Hide the tree  t"
            } else {
                "Show the tree  t"
            };
            let button = act("toggle-tree", glyph, tip, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleTree), cx)
            });
            let dot = (elsewhere && !shown).then(|| {
                div()
                    .absolute()
                    .top(px(3.))
                    .right(px(3.))
                    .size(px(7.))
                    .rounded_full()
                    .bg(p.run)
            });
            (side, div().relative().child(button).children(dot))
        });
        let (left, right) = match panel {
            Some((Side::Left, button)) => (Some(button), None),
            Some((Side::Right, button)) => (None, Some(button)),
            None => (None, None),
        };
        // The open menu and ⚙ act on no file: in the tree's header while it is shown.
        let window_buttons = open_menu::place(self.tree.map(|(_, shown)| shown)) == Place::Bar;
        div()
            .flex_none()
            .h(px(44.))
            .px(space::LG)
            .flex()
            .items_center()
            .gap(space::MD)
            .border_b_1()
            .border_color(p.line)
            .bg(p.bg)
            .ui_text()
            .children(left)
            .children(self.open_menu.clone().filter(|_| window_buttons))
            .children(crumbs)
            .child(div().flex_1())
            .child(status)
            .children(self.comment_buttons(cx))
            .children(draft_actions)
            // An empty note may be a deck: built on slides then, never typed as one.
            .when(self.is_blank(), |d| {
                d.child(act(
                    "make-deck",
                    icons::NEW_DECK,
                    "Make it a presentation",
                    |this, window, cx| this.make_deck(window, cx),
                ))
            })
            .when(self.is_note() && self.editable, |d| {
                d.child(self.mode(window, cx))
            })
            .when(self.has_two_views(), |d| {
                let html = self.path.as_deref().is_some_and(formats::is_html);
                let (glyph, tip) = match (self.view, html) {
                    (View::Drawn, false) => (icons::RAW, "Show the raw text  r"),
                    (View::Raw, false) => (icons::DRAWN, "Show it drawn  r"),
                    (View::Drawn, true) => (icons::RAW, "Show the source  r"),
                    (View::Raw, true) => (icons::DRAWN, "Show the page  r"),
                };
                d.child(act("toggle-view", glyph, tip, |this, window, cx| {
                    this.toggle_view(&ToggleView, window, cx)
                }))
            })
            .when(!self.searching && hits.is_none(), |d| {
                d.child(act(
                    "search",
                    Icon::Search,
                    "Search  Ctrl-F",
                    |this, window, cx| this.search(&Search, window, cx),
                ))
            })
            // While they are open the settings' scrim is over the bar: the button has no state of
            // its own to show.
            .when(window_buttons, |d| {
                d.child(act(
                    "settings",
                    Icon::Settings,
                    settings_button().0,
                    |_, window, cx| window.dispatch_action(settings_button().1, cx),
                ))
            })
            .children(right)
    }

    /// `Read | Edit`: which of the two the note is in, and the way to the other.
    fn mode(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let options = [("read", "Read"), ("edit", "Edit")];
        let chosen = usize::from(self.edit);
        let choice = Segmented::new("note-mode", "Mode", options, chosen).on_choose(
            move |to, window, cx| {
                this.update(cx, |this, cx| match to {
                    0 => this.leave_edit(window, cx),
                    _ => this.start_edit(window, cx),
                })
                .ok();
            },
        );
        let tip = if self.edit { "Read  Esc" } else { "Edit  i" };
        let frame = div().id("note-mode-tip").flex_none().child(choice);
        tipped(frame, tip, 26., window, cx).into_any_element()
    }

    /// The bar's "Send 4 comments", while there are drafts, and the list's button, with how many
    /// messages are new.
    fn comment_buttons(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let (drafts, new) = {
            let comments = self.comments.read(cx);
            if !comments.is_on() {
                return None;
            }
            (comments.drafts(), comments.unseen())
        };
        let narrow = self.page_size.get().width < px(640.);
        let (send, list) = (self.comments.clone(), self.comments.clone());
        let label = match narrow {
            true => drafts.to_string(),
            false => format!("Send {}", plural(drafts, "comment")),
        };
        let tip = match new {
            0 => "Comments  C".to_string(),
            new => format!("Comments, {new} new  C"),
        };
        let badge = (new > 0).then(|| {
            div()
                .absolute()
                .top_0()
                .right(px(-1.))
                .min_w(px(14.))
                .h(px(14.))
                .px(px(3.))
                .rounded(px(7.))
                .bg(p.run)
                .text_color(p.bg)
                .mono(9.5)
                .line_height(px(14.))
                .semibold()
                .flex()
                .justify_center()
                .child(new.to_string())
        });
        let bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(space::XS)
            .when(drafts > 0, |d| {
                d.child(
                    Button::secondary("send-comments", label)
                        .leading(Icon::Send)
                        .tooltip("Send every draft of this note  Ctrl-Shift-Enter")
                        .on_click(move |_, window, cx| {
                            send.update(cx, |comments, cx| comments.send_all(window, cx));
                        }),
                )
            })
            .child(
                div()
                    .relative()
                    .child(Button::icon("comments", icons::COMMENTS, tip).on_click(
                        move |_, _, cx| {
                            list.update(cx, |comments, cx| comments.toggle_list(cx));
                        },
                    ))
                    .children(badge),
            );
        Some(bar)
    }

    /// The item `ix` of the page's list, built only while it is in sight: a block of a Markdown
    /// file with the blocks removed before it, the blocks removed from its end, or what else the
    /// file shows.
    fn item(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = palette(cx);
        let config = cx.global::<Config>().clone();
        let query = (!self.query.is_empty()).then(|| self.query.clone());
        let now = cx.background_executor().now();
        let rises = match (&self.content, self.prints.get(ix)) {
            (Content::Markdown(_), Some(&print)) => {
                !self.settled.contains(&print) && self.entrances.rises(print, now)
            }
            _ => false,
        };
        // Not the list's own count: it is being laid out, its state borrowed.
        let count = self.items_count();
        let element = {
            let mut ctx = Ctx::new(&t, &config, self.zoom, &self.drawn, query.as_deref(), cx)
                .telling(window.is_a11y_active() || cfg!(test))
                .on_page(self.wide.get().min(px(config.column)) - window.rem_size() * 4.);
            ctx.boards = Some(&self.boards);
            ctx.plain = !self.edit;
            if let Content::Markdown(doc) = &self.content
                && let Some(block) = doc.spans.get(ix)
            {
                let (block, selected, marks) = self.picked(ix, block, cx);
                ctx.picks = RefCell::new(Some(Rc::new(Picks {
                    traces: self.traces.clone(),
                    row: ix,
                    block,
                    selected,
                    // The ink of a selection within a block edited.
                    ink: t.run.opacity(0.28),
                    marks,
                    inks: Inks::new(&t),
                    stands: self.stands.clone(),
                })));
            }
            self.item_element(&ctx, ix, rises, cx)
        };
        // In a narrow page, the open thread is under its block, and pushes what follows.
        let under = self.comments.read(cx).under() == Some(ix);
        let under = match under {
            true => self
                .comments
                .update(cx, |comments, cx| comments.under_block(window, cx)),
            false => None,
        };
        let under = under.map(|thread| {
            div()
                .w_full()
                .max_w(px(config.column))
                .px_8()
                .pb_4()
                .child(thread)
        });
        let edited = self.live_field(ix).is_some();
        let (traces, stands) = (self.traces.clone(), self.stands.clone());
        // The page's own margins: above its first item, below its last. Its id keeps apart those
        // of the elements in it, counted from 0 in each item.
        div()
            .id(("item", ix))
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .when(ix == 0, |d| d.pt(space::XXXL))
            .when(ix + 1 == count, |d| d.pb(px(160.)))
            .child(picking::begins(traces, stands, ix, edited))
            .child(element)
            .children(under)
            .into_any_element()
    }

    /// Where the block `ix`, at `block` of the note, is written, what is selected of the note, and
    /// what of the block is commented: in the note as it was just written for the block left, which
    /// is drawn as it is there, until the page reads it.
    fn picked(
        &self,
        ix: usize,
        block: &std::ops::Range<usize>,
        cx: &App,
    ) -> (
        std::ops::Range<usize>,
        Option<std::ops::Range<usize>>,
        Vec<Marked>,
    ) {
        let marks = self.comments.read(cx).marks(block);
        let unread = self.unread().filter(|(closing, _)| closing.block == ix);
        let (Some((_, fade)), Some(doc)) = (unread, self.document()) else {
            let selected = self.passage().map(|passage| passage.source.clone());
            return (block.clone(), selected, marks);
        };
        let left = self.left.as_ref();
        let left = left.filter(|left| left.keeps && left.of == fade.of);
        let was = doc.source_of(ix);
        let marks = marks.into_iter().filter_map(|mark| {
            let start = mark.at.start.max(block.start) - block.start;
            let end = mark.at.end.min(block.end) - block.start;
            let now = selection::carried(was, &fade.text, &(start..end))?;
            let at = fade.start + now.start..fade.start + now.end;
            Some(Marked { at, ..mark })
        });
        (
            fade.start..fade.start + fade.text.len(),
            left.map(|left| left.at.clone()),
            marks.collect(),
        )
    }

    fn item_element(
        &self,
        ctx: &Ctx<Self>,
        ix: usize,
        rises: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = palette(cx);
        let column = cx.global::<Config>().column;
        // The whole note selected: every block under the ink of a selection within one.
        let (whole, ink) = (self.whole.is_some(), t.run.opacity(0.28));
        let wrap = |element: AnyElement| -> AnyElement {
            // What is left inside is the room of its formulas, told in `item`.
            div()
                .w_full()
                .max_w(px(column))
                .px_8()
                .pb_4()
                .when(whole, |d| d.bg(ink))
                .child(element)
                .into_any_element()
        };
        match &self.content {
            Content::Markdown(doc) => {
                let changes = self.before.as_ref();
                let Some(block) = doc.blocks.get(ix) else {
                    // After the last block: those removed from the end.
                    let trailing: Vec<AnyElement> = changes
                        .into_iter()
                        .flat_map(|(old, changes)| {
                            changes
                                .removed
                                .iter()
                                .filter(move |(before, _)| *before == ix)
                                .filter_map(|(_, gone)| old.blocks.get(*gone))
                        })
                        .map(|gone| render::ghost(ctx, gone))
                        .collect();
                    let blank = (doc.blocks.is_empty() && ix == 0).then(|| self.blank_line(cx));
                    return wrap(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .children(blank)
                            .children(trailing)
                            .into_any_element(),
                    );
                };
                {
                    let mut item = div().flex().flex_col().gap_2();
                    if let Some((old, changes)) = changes {
                        for (_, gone) in changes.removed.iter().filter(|(before, _)| *before == ix)
                        {
                            if let Some(gone) = old.blocks.get(*gone) {
                                item = item.child(render::ghost(ctx, gone));
                            }
                        }
                    }
                    // A comparison with another version of the file has as many marks as it
                    // has blocks; one not yet replaced has none for this block.
                    let mark = changes.and_then(|(_, c)| c.marks.get(ix));
                    let shown = match self.live_field(ix) {
                        Some(field) => {
                            // In the type the block is read in: only its marks show.
                            let frame = div()
                                .key_context("Editing")
                                .on_action(cx.listener(Self::stop_editing))
                                .on_action(cx.listener(Self::save));
                            let frame = match block {
                                Block::Heading(level, _) => render::heading(ctx, *level, frame),
                                Block::Code { .. }
                                | Block::Diagram(..)
                                | Block::Broken { .. }
                                | Block::FrontMatter(_) => frame
                                    .font_family(cx.global::<Config>().code_font.clone())
                                    .text_size(ctx.size(0.9)),
                                _ => frame,
                            };
                            let edited = frame.child(field.element());
                            match render::kept_images(ctx, block) {
                                // Drawn under the source, as they were read: the page below
                                // stays where it was.
                                Some(images) => div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(edited)
                                    .child(images.id("kept-images").on_click(cx.listener(
                                        |this, event: &ClickEvent, window, cx| {
                                            let link = this.clicked_link.take();
                                            let image = std::mem::take(&mut this.clicked_image);
                                            let secondary = event.modifiers().secondary();
                                            if let Click::Follow(link) =
                                                render::click(link, image, secondary)
                                            {
                                                this.follow(&link, window, cx);
                                            }
                                        },
                                    )))
                                    .into_any_element(),
                                None => edited.into_any_element(),
                            }
                        }
                        None => self
                            .fading_element(ctx, doc, ix, block, mark, cx)
                            .unwrap_or_else(|| {
                                self.block_element(ctx, doc, ix, block, mark, rises, cx)
                            }),
                    };
                    item = item.child(shown);
                    wrap(item.into_any_element())
                }
            }
            Content::Code { lang, text, why } => {
                wrap(render::code_file(ctx, lang, text, why.as_deref()))
            }
            // Shown as rows, by `rows_view`, on the board, as slides, by Servo, or in the raw view's
            // editor.
            Content::Data(_)
            | Content::Table(_)
            | Content::Canvas(_)
            | Content::Slides(_)
            | Content::Html
            | Content::Raw { .. } => div().into_any_element(),
            Content::Image(file) => wrap(render::image_file(ctx, file)),
            Content::Empty => notice(
                "no-file",
                Icon::Text,
                "No file open",
                "Pick one in the tree.",
                &[("f", "find a file"), ("s", "search the folder")],
                &t,
            ),
            Content::Message(message) => notice(
                "not-shown",
                Icon::Warning,
                "This file is not shown",
                message.clone(),
                &[],
                &t,
            ),
        }
    }

    /// A CSV file or a JSON or YAML tree: rows all as high, only those in sight built, scrolled
    /// sideways when wider than the window.
    fn rows_view(&self, config: &Config, cx: &mut Context<Self>) -> AnyElement {
        let page = |list: UniformList| {
            list.size_full()
                .pt(space::XXXL)
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .track_scroll(&self.rows)
        };
        match &self.content {
            Content::Table(sheet) => {
                let widths = self.sheet_widths(sheet, config);
                let wide = widths.iter().fold(px(2.), |sum, width| sum + *width);
                let t = palette(cx);
                let query = (!self.query.is_empty()).then(|| self.query.clone());
                let ctx = Ctx::new(&t, config, self.zoom, &self.drawn, query.as_deref(), cx);
                let head = (!sheet.rows.is_empty())
                    .then(|| render::sheet_row(&ctx, sheet, 0, &widths, self.cell));
                let footer = render::sheet_footer(&ctx, sheet, self.cell);
                // The head is the first row: the list holds those under it.
                let count = sheet.rows.len().saturating_sub(1);
                let count = count + blank_rows(count, 48., render::sheet_row_height(&ctx));
                let view = cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                    this.table_rows(range, cx)
                });
                let mut rows = uniform_list("csv", count, view)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .track_scroll(&self.rows);
                // A sideways swipe moves the table, not its rows; the table only goes sideways.
                rows.style().restrict_scroll_to_axis = Some(true);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .pt(space::XXXL)
                    .px_8()
                    .child(
                        // The head stays above the rows scrolled, and goes sideways with them.
                        div()
                            .id("csv-sideways")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&self.sideways)
                            .child(
                                div()
                                    .h_full()
                                    .w(wide)
                                    .flex()
                                    .flex_col()
                                    .children(head)
                                    .child(rows),
                            ),
                    )
                    .child(footer)
                    .into_any_element()
            }
            Content::Data(_) => {
                let line = render::line_height(1.5, config.font_size, self.zoom);
                let count = self.data_lines.len();
                let count = count + blank_rows(count, 160., line);
                let view = cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                    this.data_rows(range, cx)
                });
                // In the reading column, as the text is.
                div()
                    .size_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .h_full()
                            .w_full()
                            .max_w(px(config.column))
                            .font_family(config.code_font.clone())
                            .text_size(px(config.font_size * 0.875 * self.zoom))
                            .line_height(line)
                            .child(page(uniform_list("data", count, view)).px_8()),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn table_rows(
        &mut self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Content::Table(sheet) = &self.content else {
            return Vec::new();
        };
        let (t, config) = (palette(cx), cx.global::<Config>().clone());
        let query = (!self.query.is_empty()).then(|| self.query.clone());
        let ctx = Ctx::new(&t, &config, self.zoom, &self.drawn, query.as_deref(), cx);
        let widths = self.sheet_widths(sheet, &config);
        // The list's rows are those under the head, then the blank ones.
        range
            .map(|ix| match ix + 1 {
                ix if ix < sheet.rows.len() => {
                    render::sheet_row(&ctx, sheet, ix, &widths, self.cell)
                }
                _ => div().into_any_element(),
            })
            .collect()
    }

    /// The width of each column of a CSV file's table, at the page's zoom.
    fn sheet_widths(&self, sheet: &delimited::Sheet, config: &Config) -> Vec<Pixels> {
        sheet
            .widths
            .iter()
            .map(|chars| render::sheet_column(config.font_size, self.zoom, *chars))
            .collect()
    }

    /// Selects a cell of a CSV file's table, shown whole under it; selected, lets it go.
    pub(crate) fn select_cell(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        self.cell = (self.cell != Some((row, column))).then_some((row, column));
        cx.notify();
    }

    fn data_rows(
        &mut self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Content::Data(nodes) = &self.content else {
            return Vec::new();
        };
        let (t, config) = (palette(cx), cx.global::<Config>().clone());
        let query = (!self.query.is_empty()).then(|| self.query.clone());
        let ctx = Ctx::new(&t, &config, self.zoom, &self.drawn, query.as_deref(), cx);
        range
            .map(|ix| match self.data_lines.get(ix) {
                Some(row) => render::data_row(&ctx, nodes, row, &self.folded),
                // A blank one, under the last.
                None => div().into_any_element(),
            })
            .collect()
    }

    /// The block `ix`, just left, its marks fading out: as it is read otherwise. None for any other.
    fn fading_element(
        &self,
        ctx: &Ctx<Self>,
        doc: &Document,
        ix: usize,
        block: &Block,
        mark: Option<&Mark>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let closing = self.closing.as_ref().filter(|it| it.block == ix)?;
        let (Field::Text(text), Some(fade)) = (&closing.field, &closing.fade) else {
            return None;
        };
        let frame = div().child(Fading {
            block: text.clone(),
            start: fade.start,
            picks: ctx.picks.borrow().clone()?,
            plain: ctx.plain,
        });
        let frame = match block {
            Block::Heading(level, _) => render::heading(ctx, *level, frame),
            _ => frame,
        };
        let inner = match render::kept_images(ctx, block) {
            Some(images) => div().flex().flex_col().gap_2().child(frame).child(images),
            None => frame,
        };
        let notes = self.notes(doc, ix, mark, ctx.is_telling(), cx);
        let inner = render::tell(ctx, block, notes.as_deref(), inner.into_any_element());
        Some(self.clicked_block(ix, inner, cx))
    }

    /// The link at `position` of the block `ix`, its marks fading out.
    fn faded_link(&self, ix: usize, position: Point<Pixels>, cx: &App) -> Option<String> {
        let closing = self.closing.as_ref().filter(|it| it.block == ix)?;
        match (&closing.field, &closing.fade) {
            (Field::Text(text), Some(_)) => text.read(cx).link_under(position),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn block_element(
        &self,
        ctx: &Ctx<Self>,
        doc: &Document,
        ix: usize,
        block: &Block,
        mark: Option<&Mark>,
        rises: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = palette(cx);
        let inner = match (block, mark) {
            (Block::Paragraph(_), Some(Mark::Changed(Some(words)))) => {
                render::changed_words(ctx, words).into_any_element()
            }
            (Block::Heading(level, _), Some(Mark::Changed(Some(words)))) => {
                render::heading(ctx, *level, render::changed_words(ctx, words)).into_any_element()
            }
            _ => render::drawn(ctx, block),
        };
        let notes = self.notes(doc, ix, mark, ctx.is_telling(), cx);
        let inner = render::tell(ctx, block, notes.as_deref(), inner);
        let inner = match mark {
            Some(Mark::Added) => render::marked(ctx, t.ok, t.ok_bg, inner),
            Some(Mark::Changed(_)) => render::marked(ctx, t.wait, t.wait_bg, inner),
            _ => inner,
        };
        // A block that arrives while the page is read rises into place.
        let arrived = if rises {
            let print = self
                .prints
                .get(ix)
                .copied()
                .unwrap_or_else(|| fingerprint(doc.source_of(ix)));
            enter(ElementId::Name(format!("block-{print}").into()), 0, inner).into_any_element()
        } else {
            inner
        };
        self.clicked_block(ix, arrived, cx)
    }

    /// The block `ix`, drawn as `inner`, with what a click on it does.
    fn clicked_block(&self, ix: usize, inner: AnyElement, cx: &Context<Self>) -> AnyElement {
        div()
            .id(("block", ix))
            // Read, a click selects in it, and a link shows the hand; edited, a click edits it, on
            // a link as anywhere, which shows the hand with Ctrl only.
            .cursor(render::block_cursor(self.editable))
            .child(inner)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let link = this.clicked_link.take();
                let link = link.or_else(|| this.faded_link(ix, event.position(), cx));
                let image = std::mem::take(&mut this.clicked_image);
                let open = this.clicked_open.take();
                let frame = this.clicked_frame.take();
                // A passage was just selected: that was no click.
                if this.dragged {
                    return;
                }
                let secondary = event.modifiers().secondary();
                if !this.edit {
                    let under = Under {
                        open,
                        link,
                        image,
                        frame,
                    };
                    return match render::click_read(under, secondary) {
                        Read::Follow(link) => this.follow(&link, window, cx),
                        Read::Choose => this.choose(event.position(), cx),
                        Read::Nothing => {}
                    };
                }
                match render::click_in_page(open, link.or(frame), image, secondary) {
                    Click::Follow(link) => this.follow(&link, window, cx),
                    Click::Edit => this.edit_block(ix, Caret::At(event.position()), window, cx),
                    // Its link is edited where it is written; the image stays drawn under it.
                    Click::EditImage => this.edit_block(ix, Caret::End, window, cx),
                }
            }))
            .into_any_element()
    }

    /// Selects whole what has no words of its own at `position`: an image clicked.
    fn choose(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(at) = self.place_at(position).filter(|at| !at.is_empty()) {
            self.select(Selection::of(at), cx);
        }
    }

    /// The field the block `ix` is edited in, or was until its marks fade out, another being edited.
    fn live_field(&self, ix: usize) -> Option<Field> {
        self.editing
            .as_ref()
            .filter(|e| e.block == ix)
            .map(|e| e.field.clone())
            .or_else(|| {
                self.closing
                    .as_ref()
                    .filter(|closing| closing.block == ix && closing.fade.is_none())
                    .map(|closing| closing.field.clone())
            })
    }

    /// What an empty page shows: the field its first line is written in, else how to write it.
    fn blank_line(&self, cx: &Context<Self>) -> AnyElement {
        if let Some(field) = self.live_field(0) {
            return div()
                .key_context("Editing")
                .on_action(cx.listener(Self::stop_editing))
                .on_action(cx.listener(Self::save))
                .child(field.element())
                .into_any_element();
        }
        div()
            .id("blank-line")
            .text_color(palette(cx).faint)
            .child("Empty. Press i to write.")
            .into_any_element()
    }
}

/// Whether `block` is selected in while its marks fade out: what is read as its text without them.
fn fades(block: &Block) -> bool {
    matches!(block, Block::Paragraph(_) | Block::Heading(..))
}

/// The style of an editor of a file's source on `background`. Its line numbers are all in the muted
/// ink: the editor draws the caret's own in `foreground`, which nothing else of it is drawn in here.
fn source_style(background: Hsla, cx: &App) -> InputEditorStyle {
    let muted = palette(cx).mute;
    InputEditorStyle {
        background,
        foreground: muted,
        muted_foreground: muted,
        ..field_style(cx)
    }
}

/// An editor that shows `text`, coloured as `lang` on `background`: selected and copied, never typed
/// in. A file's raw view, or a deck's source; its line numbers beside it when `numbers`.
pub(crate) fn read_only(
    lang: &'static str,
    text: &str,
    numbers: bool,
    background: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Entity<EditorState> {
    let dark = render::is_dark(cx);
    let style = source_style(background, cx);
    let text = text.to_string();
    cx.new(|cx| {
        let mut field = EditorState::new(window, cx)
            .line_number(numbers)
            .indent_guides(false)
            .folding(false)
            // Its long lines wrap at its width, as a page's do.
            .soft_wrap(true)
            .language(lang);
        field.set_highlighter_factory(
            Rc::new(move |lang: &str| {
                Some(Box::new(Highlighter::new(lang, dark)) as Box<dyn InputHighlighter>)
            }),
            cx,
        );
        field.set_editor_style(style);
        field.set_value(text, window, cx);
        field.set_readonly(true, cx);
        field
    })
}

/// Where a draft's save dialog opens: the folder of what was read last, else the home folder.
fn save_folder(cx: &App) -> PathBuf {
    cx.global::<State>()
        .read_last()
        .iter()
        .find_map(|p| match p.is_dir() {
            true => Some(p.clone()),
            false => p.parent().filter(|f| f.is_dir()).map(Path::to_path_buf),
        })
        .unwrap_or_else(crate::config::home)
}

impl Host for Reader {
    const CLICK_EDITS: bool = true;
    const TICKS: bool = true;

    fn follows(&self, secondary: bool) -> bool {
        (secondary || !self.edit) && !self.dragged
    }

    /// Ticks the task that starts at `at`, or unticks it, in the file at once: read or edited, the
    /// note stays so.
    fn ticked(&mut self, at: usize, cx: &mut Context<Self>) {
        self.clicked_link = None;
        if self.dragged {
            return;
        }
        if !self.editable {
            return self.say(NOT_UTF8, cx);
        }
        let (Some(path), Content::Markdown(doc)) = (self.path.clone(), &self.content) else {
            return;
        };
        let Some(sign) = list::tick_at(&doc.source, at) else {
            return;
        };
        let source = &doc.source;
        let start = source[..sign].rfind('\n').map_or(0, |ix| ix + 1);
        let end = source[sign..]
            .find('\n')
            .map_or(source.len(), |ix| sign + ix);
        let was = source[start..end].to_string();
        let mut now = was.clone();
        let ticked = if &source[sign..sign + 1] == " " {
            "x"
        } else {
            " "
        };
        now.replace_range(sign - start..sign - start + 1, ticked);
        let mut at = None;
        let written = fsio::update(&path, |file| {
            let line = selection::carried(source, file, &(start..end))?;
            at = Some(line.start);
            Some(format!("{}{now}{}", &file[..line.start], &file[line.end..]))
        });
        match written {
            Ok(Update::Written { before, after }) => {
                let at = at.unwrap_or(start);
                // Its list is back in place: it does not rise into it.
                let spans = document::block_spans(&after);
                if let Some(span) = spans.into_iter().find(|span| span.contains(&at)) {
                    self.settled.insert(fingerprint(&after[span]));
                }
                Self::read_too(&path, &was, &now, &after, cx);
                self.wrote(Change {
                    edit: 0,
                    at,
                    was,
                    now,
                    before: fingerprint(&before),
                    after: fingerprint(&after),
                });
                self.reload(cx);
            }
            Ok(Update::Left(_)) => self.say("The task changed on disk: it is left as it is", cx),
            Ok(Update::Busy) => self.fail("The file kept changing: nothing ticked yet", cx),
            Err(error) => self.fail(format!("Cannot write: {error}"), cx),
        }
    }

    fn link_clicked(&mut self, link: String) {
        self.clicked_link = Some(link);
    }

    fn image_clicked(&mut self, link: String) {
        self.clicked_link = Some(link);
        self.clicked_image = true;
    }

    fn embed_clicked(&mut self, link: String, opens: bool) {
        if opens {
            self.clicked_open = Some(link);
        } else {
            // The innermost, heard first.
            self.clicked_frame.get_or_insert(link);
        }
    }

    fn follow(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_link(link, window, cx)
    }

    fn asked(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        // As a click does: the page takes the keys, out of what was edited.
        window.focus(&self.focus, cx);
        self.follow_link(link, window, cx)
    }

    fn summary_clicked(&mut self, key: &str, cx: &mut Context<Self>) {
        self.clicked_link = None;
        if self.dragged {
            return;
        }
        self.drawn.toggle(key);
        cx.notify();
    }

    fn copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.say(what.to_string(), cx);
    }
}

/// What the page says when it has no file to show: a sign, a title, a sentence and the keys
/// that lead on, in the window's own type rather than as a page.
fn notice(
    id: &'static str,
    glyph: Icon,
    title: &'static str,
    sentence: impl Into<SharedString>,
    keys: &[(&'static str, &'static str)],
    p: &Palette,
) -> AnyElement {
    enter(
        id,
        0,
        div()
            .pt(px(96.))
            .px_8()
            .flex()
            .flex_col()
            .items_center()
            .gap(space::SM)
            .ui_text()
            .child(
                div()
                    .size(px(48.))
                    .mb(space::SM)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(p.line2)
                    .bg(p.card)
                    .child(icon(glyph).size(px(20.)).text_color(p.mute)),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .medium()
                    .text_color(p.text)
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_color(p.mute)
                    .child(sentence.into()),
            )
            .when(!keys.is_empty(), |d| {
                d.child(
                    div()
                        .pt(space::MD)
                        .flex()
                        .gap(space::LG)
                        .children(keys.iter().map(|(key, what)| key_hint(key, what, p))),
                )
            }),
    )
    .into_any_element()
}

/// Tells `reader` of the pointer's moves and of its left button let go, wherever it is in the
/// window: a selection goes on past the page's edge. Heard before what is under the pointer.
fn hear_drags(reader: WeakEntity<Reader>, window: &mut Window) {
    let moved = reader.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            moved
                .update(cx, |reader, cx| reader.drag(event, window, cx))
                .ok();
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
            reader
                .update(cx, |reader, cx| reader.release(window, cx))
                .ok();
        }
    });
}

/// The animations `content` plays: a page's, or an image's opened on its own.
fn animations(content: &Content) -> Vec<Arc<RenderImage>> {
    let mut found = Vec::new();
    match content {
        Content::Markdown(doc) => document::animations(&doc.blocks, &mut found),
        Content::Image(file) => {
            if let document::Draw::Frames(frames) = &file.draw {
                found.push(frames.clone());
            }
        }
        _ => {}
    }
    found
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for frames in self.retired.drain(..) {
            window.drop_image(frames).ok();
        }
        let t = palette(cx);
        let config = cx.global::<Config>().clone();
        self.sync_code(window, cx);
        self.sync_raw(window, cx);
        self.sync_html(window, cx);
        let code = self.code.as_ref().map(|code| code.field.clone());
        let why = match &self.content {
            Content::Code { why, .. } => why.clone(),
            _ => None,
        };
        // Under the bar and the room above the editor: what a page of the keys scrolls.
        let raw = self.raw.as_mut().map(|raw| {
            raw.height = (window.viewport_size().height - px(44.) - space::XL).max(px(LINE));
            raw.field.clone()
        });
        let editing = self.edit
            || code
                .as_ref()
                .is_some_and(|field| field.read(cx).focus_handle(cx).contains_focused(window, cx))
            // A canvas card's text typed: the board's keys and the reader's keep off it too.
            || self.board.as_ref().is_some_and(|board| board.read(cx).typing())
            || self
                .deck
                .as_ref()
                .is_some_and(|deck| deck.read(cx).holds_keys(window, cx))
            || self.page_has_keys(window, cx)
            || self.comments.read(cx).is_typing();
        // A zoom changes every block's height.
        if self.zoomed != self.zoom {
            self.zoomed = self.zoom;
            self.list.remeasure();
        }
        let board = self.board.clone();
        // `Esc` leaves a tool of the board's bar (the pen...) for the selection, rather than
        // clearing the search, while one is chosen.
        let tool = board.as_ref().is_some_and(|board| board.read(cx).tool_on());
        let deck = self.deck.clone();
        // What the comments take on the right of the page: the list lays its blocks out in the rest.
        let (whole, column) = (self.page_size.get(), config.column);
        let taken = self.comments.update(cx, |comments, cx| {
            comments.lay_out(whole, column, window, cx)
        });
        let page: AnyElement = if let Some(board) = &board {
            board.clone().into_any_element()
        } else if let Some(deck) = &deck {
            deck.clone().into_any_element()
        } else if let Some((page, _)) = &self.html {
            page.clone().into_any_element()
        } else if self.in_rows() {
            self.rows_view(&config, cx)
        } else {
            list(
                self.list.clone(),
                cx.processor(|this, ix, window, cx| this.item(ix, window, cx)),
            )
            .size_full()
            .into_any_element()
        };
        let page = match taken > px(0.) {
            true => div().size_full().pr(taken).child(page).into_any_element(),
            false => page,
        };
        let commented = self.comments.read(cx).is_on();
        let threads = self
            .comments
            .update(cx, |comments, cx| comments.list_panel(window, cx));
        // Not while the button is held: what is selected still changes.
        let offers = self.selected.is_some() && self.press.is_none();
        let now = cx.background_executor().now();
        let look = self.page.look(now);
        if self.page.is_running(now) || self.crumbs.is_running(now) {
            window.request_animation_frame();
        }
        let told = window.is_a11y_active();
        let bar = self.bar(window, cx);
        // A canvas is no document: its board tells its own cards.
        let named = self.path.as_deref().filter(|_| board.is_none());
        let named = named.map(|path| self.name(path));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .child(bar)
            .child(
                div()
                    .id("page")
                    .map(|d| self.saying_page(d, named, told))
                    // Between two blocks edited, the letters are no keys of the page's.
                    .when(self.edit && self.editing.is_none(), |d| {
                        d.key_context("Editing")
                    })
                    .when(!editing, |d| {
                        let context = match (&board, tool) {
                            (Some(_), true) => "Reader Canvas Tool",
                            (Some(_), false) => "Reader Canvas",
                            (None, _) if deck.is_some() => "Reader Slides",
                            (None, _) if self.selected.is_some() => "Reader Selecting",
                            (None, _) => "Reader",
                        };
                        let comments = self.comments.read(cx).context();
                        d.key_context(format!("{context}{comments}").as_str())
                    })
                    .when_some(deck.clone(), |d, deck| slide_editor::on_keys(d, &deck))
                    .when_some(board, |d, board| {
                        let d = canvas_view::on_keys(d, &board);
                        let (pressed, released) = (board.clone(), board);
                        d.on_key_down(move |event, _, cx| {
                            if event.keystroke.key == "space"
                                && !event.keystroke.modifiers.modified()
                            {
                                pressed.update(cx, |board, cx| board.hold_space(true, cx));
                            }
                        })
                        .on_key_up(move |event, _, cx| {
                            if event.keystroke.key == "space" {
                                released.update(cx, |board, cx| board.hold_space(false, cx));
                            }
                        })
                    })
                    .track_focus(&self.focus)
                    .on_action(cx.listener(Self::line_down))
                    .on_action(cx.listener(Self::line_up))
                    .on_action(cx.listener(Self::half_page_down))
                    .on_action(cx.listener(Self::half_page_up))
                    .on_action(cx.listener(Self::page_down))
                    .on_action(cx.listener(Self::page_up))
                    .on_action(cx.listener(Self::top))
                    .on_action(cx.listener(Self::bottom))
                    .on_action(cx.listener(Self::open_in_nvim))
                    .on_action(cx.listener(Self::quit))
                    .on_action(cx.listener(Self::search))
                    .on_action(
                        cx.listener(|this, _: &NextHit, window, cx| {
                            this.next_hit(true, window, cx)
                        }),
                    )
                    .on_action(cx.listener(|this, _: &PreviousHit, window, cx| {
                        this.next_hit(false, window, cx)
                    }))
                    .on_action(cx.listener(Self::clear_search))
                    .on_action(cx.listener(Self::next_change))
                    .on_action(cx.listener(Self::previous_change))
                    .on_action(cx.listener(Self::mark_read))
                    .on_action(cx.listener(Self::switch_baseline))
                    .on_action(cx.listener(Self::go_back))
                    .on_action(cx.listener(Self::go_forward))
                    .on_action(cx.listener(Self::edit_asked))
                    .on_action(cx.listener(Self::undo_change))
                    .on_action(cx.listener(Self::redo_change))
                    .on_key_down(cx.listener(Self::unused))
                    .on_action(cx.listener(Self::save))
                    .on_action(cx.listener(Self::save_as_action))
                    .when(self.edit, |d| d.on_action(cx.listener(Self::stop_editing)))
                    .on_action(cx.listener(Self::fold_all))
                    .on_action(cx.listener(Self::unfold_all))
                    .on_action(cx.listener(Self::toggle_section))
                    .on_action(cx.listener(Self::zoom_in))
                    .on_action(cx.listener(Self::zoom_out))
                    .on_action(cx.listener(Self::zoom_reset))
                    .on_action(cx.listener(Self::toggle_view))
                    .on_action(cx.listener(Self::start_selection))
                    .on_action(cx.listener(Self::end_selection))
                    .on_action(cx.listener(Self::copy_selection))
                    .map(|d| Self::on_steps(d, cx))
                    .map(|d| Self::on_comments(d, cx))
                    .on_scroll_wheel(cx.listener(|this, _: &ScrollWheelEvent, _, cx| {
                        this.comments.update(cx, |comments, _| comments.let_go());
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    // Drawn lower and fainter while it arrives: its layout and its scroll stay
                    // the page's own, so the reading position put back is not moved.
                    .when(look != Look::SETTLED, |d| {
                        d.relative().top(px(look.below)).opacity(look.opacity)
                    })
                    .text_color(t.text)
                    .font_family(config.font.clone())
                    .text_size(px(config.font_size * self.zoom))
                    .line_height(render::line_height(
                        render::LINE,
                        config.font_size,
                        self.zoom,
                    ))
                    .map(|d| match (code, raw) {
                        // The editor scrolls itself.
                        (Some(field), _) => d
                            .flex()
                            .flex_col()
                            .pt(space::XL)
                            .px_8()
                            // Why it is not drawn as its kind is, said above its text.
                            .children(why.map(|why| {
                                div()
                                    .flex_none()
                                    .pb_2()
                                    .text_color(t.fail)
                                    .text_size(px(config.font_size * 0.8 * self.zoom))
                                    .child(why)
                            }))
                            .child(
                                div()
                                    .key_context("Editing")
                                    .on_action(cx.listener(Self::stop_editing))
                                    .on_action(cx.listener(Self::save))
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .font_family(config.code_font.clone())
                                    .text_size(px(config.font_size * 0.9 * self.zoom))
                                    .line_height(render::line_height(
                                        1.5,
                                        config.font_size,
                                        self.zoom,
                                    ))
                                    .child(Editor::new(&field)),
                            ),
                        // Read only, the page's keys still heard while its text is selected.
                        (None, Some(field)) => d.pt(space::XL).px_8().child(
                            div()
                                .size_full()
                                .font_family(config.code_font.clone())
                                .text_size(px(config.font_size * 0.9 * self.zoom))
                                .line_height(render::line_height(1.5, config.font_size, self.zoom))
                                .child(Editor::new(&field)),
                        ),
                        // The page scrolls its list, or its rows, itself. Its width is measured
                        // before it, in the same frame: a resize lays its formulas out at once.
                        (None, None) => {
                            let (wide, whole) = (self.wide.clone(), self.page_size.clone());
                            let (stands, resized) = (self.stands.clone(), cx.entity().downgrade());
                            let measure =
                                move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
                                    wide.set(bounds.size.width - taken);
                                    stands.in_page(bounds);
                                    // The comments' room was made for the page as it was.
                                    if whole.replace(bounds.size) != bounds.size && commented {
                                        cx.defer(move |cx| {
                                            resized.update(cx, |_, cx| cx.notify()).ok();
                                        });
                                    }
                                };
                            let reader = cx.entity().downgrade();
                            let heard =
                                canvas(measure, move |_, _, window, _| hear_drags(reader, window));
                            d.relative()
                                .child(heard.absolute().size_full())
                                .child(page)
                                .when(commented, |d| d.child(over_page(&self.comments, offers)))
                                .children(threads)
                        }
                    })
                    .test_support(),
            )
            .children(self.comments.update(cx, |comments, cx| comments.dialog(cx)))
    }
}

/// What the comments draw over the page, placed once its texts are laid out, in the same frame:
/// cut at the page's edges.
fn over_page(comments: &Entity<CommentView>, offers: bool) -> Div {
    let comments = comments.clone();
    let place = move |page: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let over = comments.update(cx, |comments, cx| comments.over(page, offers, window, cx));
        let over = over.into_iter();
        over.map(|over| over.place(page, window, cx))
            .collect::<Vec<AnyElement>>()
    };
    let paint = |_: Bounds<Pixels>, over: Vec<AnyElement>, window: &mut Window, cx: &mut App| {
        for mut element in over {
            element.paint(window, cx);
        }
    };
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .overflow_hidden()
        .child(canvas(place, paint).size_full())
}

#[cfg(test)]
impl Reader {
    /// Where what is written at `source` of the note is drawn.
    pub fn drawn_at(&self, source: usize) -> Option<Bounds<Pixels>> {
        let top = |row| self.list.bounds_for_item(row).map(|row| row.top());
        self.traces.place(source, top)
    }

    /// Whether the note is edited, and the block that has the caret.
    pub fn edits(&self) -> (bool, Option<usize>) {
        let block = self.editing.as_ref().map(|editing| editing.block);
        (self.edit, block)
    }

    /// How far the marks of the block `ix` are shown now, edited or just left.
    pub fn marks_shown(&self, ix: usize, cx: &App) -> Option<f32> {
        let left = self.closing.as_ref().filter(|it| it.block == ix);
        let field = self.live_field(ix);
        match field.or(left.map(|it| it.field.clone()))? {
            Field::Text(text) => Some(text.read(cx).shown(cx)),
            _ => None,
        }
    }

    /// How far the marks of the block left to be read were shown when it was last drawn, and which;
    /// none once it is read again.
    pub fn last_faded(&self, cx: &App) -> Option<(f32, Vec<String>)> {
        let closing = self.closing.as_ref().filter(|it| it.fade.is_some())?;
        match &closing.field {
            Field::Text(text) => text.read(cx).last_faded(),
            _ => None,
        }
    }

    /// The Markdown selected in the block being edited.
    pub fn chosen(&self, cx: &App) -> Option<String> {
        Some(match &self.editing.as_ref()?.field {
            Field::Text(field) => field.read(cx).chosen().to_string(),
            Field::Table(table) => table.read(cx).chosen(cx),
            Field::List(list) => list.read(cx).chosen(cx),
        })
    }

    /// What of the block being edited is drawn as commented.
    pub fn marked(&self, cx: &App) -> Vec<String> {
        match self.editing.as_ref().map(|editing| &editing.field) {
            Some(Field::Text(field)) => field.read(cx).marked(),
            _ => Vec::new(),
        }
    }

    /// The comments beside the note shown.
    pub fn comments(&self) -> &Entity<CommentView> {
        &self.comments
    }

    /// The slides of the deck shown.
    pub fn deck(&self) -> Option<Entity<SlidesView>> {
        self.deck.clone()
    }

    /// The board of the canvas shown.
    pub fn board(&self) -> Option<Entity<CanvasView>> {
        self.board.clone()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude would bring its own `test` attribute.
    use super::{Visit, name_from, navigation, step};
    use gpui_kit::{MouseButton, NavigationDirection};
    use std::path::{Path, PathBuf};

    const BACK: MouseButton = MouseButton::Navigate(NavigationDirection::Back);
    const FORWARD: MouseButton = MouseButton::Navigate(NavigationDirection::Forward);

    fn at(file: &str, block: usize, within: f32) -> Visit {
        (PathBuf::from(file), block, within)
    }

    /// The history as `Reader::open_linked` leaves it: the place left on the back side, the
    /// forward side emptied.
    fn followed(from: Visit) -> (Vec<Visit>, Vec<Visit>) {
        (vec![from], Vec::new())
    }

    /// Where a mouse button pressed at `here` leads, as `Reader::navigate` steps.
    fn press(
        button: MouseButton,
        back: &mut Vec<Visit>,
        forward: &mut Vec<Visit>,
        here: Visit,
    ) -> Option<Visit> {
        step(navigation(button)?, back, forward, Some(here))
    }

    #[test]
    fn a_file_linked_to_is_never_named_by_its_full_path() {
        for (target, name) in [
            ("/home/ada/garden/gone.md", "gone.md"),
            ("/home/ada/garden/beds/gone.md", "beds/gone.md"),
            ("/home/ada/garden/../seeds/gone.md", "../seeds/gone.md"),
            ("/home/ada/seeds/gone.md", "gone.md"),
        ] {
            assert_eq!(
                name_from(Path::new("/home/ada/garden"), Path::new(target)),
                name
            );
        }
    }

    #[test]
    fn only_the_side_buttons_step_through_the_history() {
        assert_eq!(navigation(BACK), Some(NavigationDirection::Back));
        assert_eq!(navigation(FORWARD), Some(NavigationDirection::Forward));
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            assert_eq!(navigation(button), None, "{button:?}");
        }
    }

    #[test]
    fn the_mouse_goes_back_after_a_link_and_forward_again() {
        let (note, linked) = (at("notes/a.md", 3, 12.), at("notes/b.md", 0, 0.));
        let (mut back, mut forward) = followed(note.clone());

        let shown = press(BACK, &mut back, &mut forward, linked.clone());
        assert_eq!(shown, Some(note.clone()));
        assert!(back.is_empty());
        assert_eq!(forward, vec![linked.clone()]);

        let shown = press(FORWARD, &mut back, &mut forward, note.clone());
        assert_eq!(shown, Some(linked));
        assert_eq!(back, vec![note]);
        assert!(forward.is_empty());
    }

    #[test]
    fn the_mouse_goes_back_to_a_canvas_and_forward_again() {
        // A file card followed from a canvas, as a link is: the canvas is the place left.
        let (board, card) = (at("plan.canvas", 0, 0.), at("notes/b.md", 2, 40.));
        let (mut back, mut forward) = followed(board.clone());

        let shown = press(BACK, &mut back, &mut forward, card.clone());
        assert_eq!(shown, Some(board.clone()));
        assert_eq!(forward, vec![card.clone()]);

        // Back on the canvas: forward again to the card's file.
        let shown = press(FORWARD, &mut back, &mut forward, board.clone());
        assert_eq!(shown, Some(card));
        assert_eq!(back, vec![board]);
    }

    #[test]
    fn with_nowhere_to_go_the_mouse_leaves_the_history_as_it_is() {
        let here = at("notes/a.md", 1, 0.);
        let (mut back, mut forward) = (Vec::new(), Vec::new());
        let shown = press(BACK, &mut back, &mut forward, here.clone());
        assert_eq!(shown, None);
        let shown = press(FORWARD, &mut back, &mut forward, here.clone());
        assert_eq!(shown, None);
        assert!(back.is_empty() && forward.is_empty());
        // Another button steps nowhere either.
        let (mut back, mut forward) = followed(at("notes/b.md", 0, 0.));
        let left = MouseButton::Left;
        assert_eq!(press(left, &mut back, &mut forward, here), None);
        assert_eq!(back.len(), 1);
    }
}

/// A note's inline formulas, wider than its text or not, measured from the frames a window of GPUI's
/// test platform painted.
#[cfg(test)]
mod formula_tests {
    use crate::canvas_view::zoom_tests::{BOLD, Letters, letter, scenes, sum};
    use crate::config::Config;
    use crate::document::{Block, Inline, Picture, parse};
    use crate::icons::Assets;
    use crate::render::cell_tests::{self, BESIDE, Middle, Row, SHORT, Set, TALL, misplaced};
    use crate::render::heading_scale;
    use crate::state::State;
    use crate::workspace::{ToggleTree, Workspace};
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{AppContext as _, HeadlessAppContext, WindowHandle, px, size};
    use std::path::PathBuf;
    use std::sync::Arc;

    /// The page's text, and how wide each letter of [`Letters`] is against it.
    const TEXT: f32 = 16.;
    const LETTER: f32 = 0.5;
    /// The room either side of the page's text.
    const SIDE: f32 = 32.;

    /// A window of Rature on a folder whose note is read, its tree hidden.
    struct Note {
        cx: HeadlessAppContext,
        handle: WindowHandle<Workspace>,
        folder: PathBuf,
    }

    impl Drop for Note {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    /// A formula as it is painted, in the window's pixels.
    #[derive(Clone, Copy, Debug)]
    struct Painted {
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    }

    impl Painted {
        fn right(&self) -> f32 {
            self.left + self.width
        }

        /// How far above `foot`, the foot of the letters beside it, its baseline is.
        fn above(&self, picture: &Picture, foot: f32) -> f32 {
            let depth = picture.depth * self.width / picture.width;
            foot - (self.top + self.height - depth)
        }
    }

    impl Note {
        /// The note `text`, beside the note `other`.
        fn new(name: &str, text: &str, other: &str) -> Self {
            let folder = format!("rature-formula-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            let folder = folder.canonicalize().unwrap();
            std::fs::write(folder.join("README.md"), text).unwrap();
            std::fs::write(folder.join("other.md"), other).unwrap();
            let mut cx = HeadlessAppContext::with_asset_source(Arc::new(Letters), Arc::new(Assets));
            // The files are watched on threads of the system's.
            cx.allow_parking();
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_reduce_motion(true);
                cx.set_global(Config::default());
                cx.set_global(State::default());
                crate::windows::init(cx);
            });
            let handle = cx
                .open_window(size(px(1000.), px(2400.)), |window, cx| {
                    cx.new(|cx| Workspace::new(window, cx))
                })
                .expect("a window");
            let mut note = Self { cx, handle, folder };
            let folder = note.folder.clone();
            note.handle
                .update(&mut note.cx, |workspace, window, cx| {
                    workspace.open(Some(folder), window, cx)
                })
                .expect("the folder");
            note.frames();
            note.toggle_tree();
            note
        }

        /// Draws until the formulas are drawn at the size they are seen at.
        fn frames(&mut self) {
            for _ in 0..5 {
                self.cx.run_until_parked();
                self.cx
                    .update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
                    .expect("the window");
            }
        }

        /// Shows the folder's tree beside the note, or hides it.
        fn toggle_tree(&mut self) {
            self.handle
                .update(&mut self.cx, |workspace, window, cx| {
                    let page = workspace.reader().read(cx).focus_handle().clone();
                    window.focus(&page, cx);
                })
                .expect("the note");
            self.frames();
            self.cx
                .update_window(self.handle.into(), |_, window, cx| {
                    window.dispatch_action(Box::new(ToggleTree), cx)
                })
                .expect("the window");
            self.frames();
        }

        fn resize(&mut self, width: f32) {
            self.cx
                .update_window(self.handle.into(), |_, window, cx| {
                    window.resize(size(px(width), px(2400.)));
                    window.bounds_changed(cx);
                })
                .expect("the window");
            self.frames();
        }

        fn zoom(&mut self, zoom: f32) {
            self.handle
                .update(&mut self.cx, |workspace, _, cx| {
                    workspace.reader().clone().update(cx, |reader, cx| {
                        reader.zoom = zoom;
                        cx.notify();
                    });
                })
                .expect("the note");
            self.frames();
        }

        /// The rows of its table, under the head.
        fn rows(&mut self) -> Vec<Row> {
            let rows = self.handle.update(&mut self.cx, |_, window, _| {
                cell_tests::rows(&scenes(window.painted_scene()), window.scale_factor())
            });
            rows.expect("the note")
        }

        /// Its formulas from the top down, and where each letter is: its left and its foot.
        fn painted(&mut self) -> (Vec<Painted>, Vec<(char, f32, f32)>) {
            let painted = self.handle.update(&mut self.cx, |_, window, _| {
                let pixel = window.scale_factor();
                let (mut formulas, mut letters) = (Vec::new(), Vec::new());
                for scene in scenes(window.painted_scene()) {
                    // What a box clips is painted as an image too, of no size of its own.
                    let images = scene.polychrome_sprites.iter();
                    let images = images.filter(|image| image.tile.bounds.size.width.0 > 0);
                    formulas.extend(images.map(|image| Painted {
                        left: image.bounds.origin.x.0 / pixel,
                        top: image.bounds.origin.y.0 / pixel,
                        width: image.bounds.size.width.0 / pixel,
                        height: image.bounds.size.height.0 / pixel,
                    }));
                    let mono = scene.monochrome_sprites.iter().map(|s| s.bounds);
                    let subpixel = scene.subpixel_sprites.iter().map(|s| s.bounds);
                    for bounds in mono.chain(subpixel) {
                        let (c, face) = letter(bounds.size);
                        if face <= BOLD {
                            let foot = bounds.origin.y.0 + bounds.size.height.0;
                            letters.push((c, bounds.origin.x.0 / pixel, foot / pixel));
                        }
                    }
                }
                formulas.sort_by(|a, b| a.top.total_cmp(&b.top));
                (formulas, letters)
            });
            painted.expect("the note")
        }
    }

    /// The formula `source`, as a note holds it.
    fn picture(source: &str) -> Picture {
        let doc = parse(source, "#000000", None);
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("not a paragraph")
        };
        let Some(Inline::Math(picture)) = inlines.first() else {
            panic!("not a formula")
        };
        picture.clone()
    }

    /// The left of the note's text and how wide it is, `width` of the window left to the page after
    /// `tree`.
    fn text_of(width: f32, tree: f32) -> (f32, f32) {
        let column = (width - tree).min(Config::default().column);
        let left = tree + (width - tree - column) / 2. + SIDE;
        (left, column - 2. * SIDE)
    }

    /// A note with a short formula, then one wider than any window here in each place a note may
    /// hold it, a point after it.
    fn wide_note(name: &str) -> (Note, String) {
        let long = sum(60);
        let blocks = [
            "qq $x$. qq".to_string(),
            format!("qq {long}. qq"),
            format!("# {long}."),
            format!("- {long}."),
            format!("> {long}."),
            format!("- a\n  - {long}."),
            format!("> [!NOTE]\n> {long}."),
            format!("| a | b |\n|---|---|\n| {long}. | b |"),
            "![[other]]".to_string(),
            format!("<details open>\n<summary>s</summary>\n\n{long}.\n\n</details>"),
        ];
        let text = blocks.join("\n\n") + "\n";
        (Note::new(name, &text, &format!("{long}.\n")), long)
    }

    /// What is wrong with the formulas of [`wide_note`], in a window `width` wide with `tree` beside
    /// the note, at `zoom`: each is to fill the room it has, its point after it.
    fn wrong(note: &mut Note, long: &str, (width, tree): (f32, f32), zoom: f32) -> Vec<String> {
        let (left, room) = text_of(width, tree);
        let marker = 1.4 * TEXT * zoom + 8.;
        let column = ((room - 2.) / 2.).max(crate::render::TABLE_CELL * zoom);
        let point = LETTER * TEXT * zoom;
        // What holds it, how far in from the text's left it is, its room, the width of its point.
        let places = [
            ("a paragraph", 0., room, point),
            ("a heading", 0., room, point * heading_scale(1)),
            ("a list", marker, room - marker, point),
            ("a quote", 20., room - 20., point),
            ("a list in a list", 2. * marker, room - 2. * marker, point),
            ("an alert", 20., room - 36., point),
            ("a table", 13., column - 24., point),
            ("an embedded note", 17., room - 34., point),
            ("a section", 20. * zoom, room - 20. * zoom, point),
        ];
        let (short, long) = (picture("$x$"), picture(long));
        assert!(long.width * zoom > room * 1.1, "it fits");
        let (formulas, letters) = note.painted();
        let said = format!("{width} px wide, {tree} of tree, at {zoom}");
        assert_eq!(formulas.len(), places.len() + 1, "{said}: {formulas:?}");
        // The point after a formula: the nearest to its right, on its line. Those of the lines around
        // are as far right, a line and the space between two blocks away.
        let after = |formula: &Painted| {
            let points = letters.iter().filter(|(c, _, foot)| {
                *c == '.' && (foot - formula.top - formula.height).abs() < TEXT * zoom
            });
            let away = |x: f32| (x - formula.right()).abs();
            let nearest = points.min_by(|a, b| away(a.1).total_cmp(&away(b.1)));
            nearest.map(|&(_, x, foot)| (x, foot))
        };
        let (_, foot) = after(&formulas[0]).expect("the short one's point");
        let above = formulas[0].above(&short, foot);
        let mut wrong = Vec::new();
        for (formula, (what, inside, room, point)) in formulas[1..].iter().zip(places) {
            let (start, end) = (left + inside, left + inside + room);
            let mut check = |right: bool, why: &str| {
                if !right {
                    wrong.push(format!(
                        "{said}: {what}: {why}: {formula:?} in {start}..{end}"
                    ));
                }
            };
            check((formula.left - start).abs() <= 1.5, "not at its start");
            check(formula.right() <= end + 1., "out of its room");
            let full = (room - point).max(room / 2.);
            check(formula.width >= full - 2., "smaller than its room");
            let high = formula.width * long.height / long.width;
            check((formula.height - high).abs() <= 1., "out of proportion");
            let Some((x, foot)) = after(formula) else {
                check(false, "no point on its line");
                continue;
            };
            check((x - formula.right()).abs() <= 2., "its point away from it");
            check(x + point <= end + 1.5, "its point out of its room");
            // A heading's letters are larger, its formulas are not.
            if what != "a heading" {
                let off = (formula.above(&long, foot) - above).abs();
                check(off <= 2., &format!("{off} px off its line"));
            }
        }
        wrong
    }

    #[test]
    fn a_formula_wider_than_the_note_s_text_stays_within_it_as_the_window_is_resized() {
        let (mut note, long) = wide_note("resized");
        let mut all = Vec::new();
        for width in [1000., 500., 640., 1000.] {
            note.resize(width);
            all.extend(wrong(&mut note, &long, (width, 0.), 1.));
        }
        assert!(all.is_empty(), "{} {all:#?}", all.len());
    }

    #[test]
    fn a_formula_wider_than_the_note_s_text_follows_the_tree_shown_and_hidden() {
        let (mut note, long) = wide_note("tree");
        note.resize(900.);
        let mut all = wrong(&mut note, &long, (900., 0.), 1.);
        note.toggle_tree();
        let tree = Config::default().tree_width;
        all.extend(wrong(&mut note, &long, (900., tree), 1.));
        note.toggle_tree();
        all.extend(wrong(&mut note, &long, (900., 0.), 1.));
        assert!(all.is_empty(), "{} {all:#?}", all.len());
    }

    #[test]
    fn a_formula_wider_than_the_note_s_text_stays_within_it_at_every_zoom() {
        let (mut note, long) = wide_note("zoom");
        note.resize(700.);
        let mut all = Vec::new();
        for zoom in [0.6, 1.5, 2.5] {
            note.zoom(zoom);
            all.extend(wrong(&mut note, &long, (700., 0.), zoom));
        }
        assert!(all.is_empty(), "{} {all:#?}", all.len());
    }

    #[test]
    fn a_formula_that_fits_the_note_s_text_keeps_its_size_and_its_place() {
        for width in [1000., 500.] {
            let (left, room) = text_of(width, 0.);
            // The longest that fits, alone on its line.
            let fits = |terms: &usize| picture(&sum(*terms)).width <= room;
            let longest = sum((1..60).take_while(fits).last().expect("one that fits"));
            let text = format!("qqq $x+y$ qqq\n\n{longest}\n\n# $x+y$ qq\n");
            let mut note = Note::new(&format!("fits-{width}"), &text, "");
            note.resize(width);
            let (formulas, _) = note.painted();
            assert_eq!(formulas.len(), 3, "{formulas:?}");
            // The first after three letters and a space.
            let expected = [
                (picture("$x+y$"), 4. * LETTER * TEXT),
                (picture(&longest), 0.),
                (picture("$x+y$"), 0.),
            ];
            for (formula, (picture, inside)) in formulas.iter().zip(expected) {
                let said = format!("{width} px wide: {formula:?}");
                assert!((formula.width - picture.width).abs() <= 0.5, "{said}");
                assert!((formula.height - picture.height).abs() <= 0.5, "{said}");
                assert!((formula.left - left - inside).abs() <= 1., "{said}");
            }
        }
    }

    #[test]
    fn a_diagram_in_a_note_follows_its_zoom() {
        let text = format!("```mermaid\n{}\n```\n", crate::diagram::DOWN);
        let mut note = Note::new("diagram", &text, "");
        let picture = crate::diagram::down();
        for zoom in [1., 0.6, 1.5] {
            note.zoom(zoom);
            // The diagram is drawn off the main thread, then at its size.
            note.frames();
            let (drawn, _) = note.painted();
            let [diagram] = &drawn[..] else {
                panic!("at {zoom}: {drawn:?}");
            };
            let said = format!("at {zoom}: {diagram:?}");
            assert!((diagram.width - picture.width * zoom).abs() <= 1., "{said}");
            assert!(
                (diagram.height - picture.height * zoom).abs() <= 1.,
                "{said}"
            );
        }
    }

    #[test]
    fn a_formula_alone_in_a_note_s_cell_is_on_the_line_of_the_text_beside_it() {
        let long = sum(30);
        let mut note = Note::new("cell", &cell_tests::table(&long), "");
        let pictures = [SHORT, SHORT, SHORT, &long, TALL].map(picture);
        let left = text_of(1000., 0.).0;
        let mut wrong = Vec::new();
        for zoom in [1., 0.6, 1.5] {
            note.zoom(zoom);
            let mut rows = note.rows();
            rows.retain(|row| (row.left - left).abs() < 3.);
            let (formulas, letters) = note.painted();
            assert_eq!(
                (rows.len(), formulas.len()),
                (4, 5),
                "{rows:?} {formulas:?}"
            );
            assert!(
                formulas[3].width < pictures[3].width * zoom * 0.9,
                "it fits"
            );
            let line = 1.6 * TEXT * zoom;
            let set = |ix: usize| {
                let (formula, picture) = (formulas[ix], &pictures[ix]);
                // The head is above the first rule.
                let (from, to) = match ix.checked_sub(1) {
                    Some(ix) => (rows[ix].top, rows[ix].bottom),
                    None => (rows[0].top - 2. * line, rows[0].top),
                };
                let here = |&&(c, _, foot): &&(char, f32, f32)| {
                    c == BESIDE[ix] && (from..to).contains(&foot)
                };
                let letter = letters.iter().find(here).expect("the letter").2;
                Set {
                    top: formula.top,
                    foot: formula.top + formula.height,
                    baseline: letter - formula.above(picture, letter),
                    letter,
                }
            };
            let sets: Vec<_> = (0..5).map(set).collect();
            let wrongs = misplaced(&rows, &sets, (TEXT * zoom, line, 4.), 1.);
            wrong.extend(
                wrongs
                    .into_iter()
                    .map(|wrong| format!("at {zoom}: {wrong}")),
            );
        }
        assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
    }

    #[test]
    fn a_formula_alone_on_its_line_is_where_it_is_after_text() {
        // As many letters as a line holds: what follows them is on the next one.
        let full = "q".repeat((text_of(1000., 0.).1 / (LETTER * TEXT)) as usize - 1);
        let places = [
            ("paragraph", String::new(), ""),
            ("list", "- ".to_string(), ""),
            ("heading", "# ".to_string(), ""),
            ("quote", "> ".to_string(), ""),
            ("cell", "| a | b |\n|---|---|\n| ".to_string(), " | c |"),
            ("written-line", "q\\\n".to_string(), "\\\nq"),
            ("broken-line", format!("{full} "), ""),
        ];
        let mut wrong = Vec::new();
        for (name, before, after) in places {
            let [beside, alone] = ["q ", ""].map(|text| {
                let formula = format!("{before}{text}{SHORT}{after}");
                place(&format!("alone-{name}"), &formula)
            });
            // It, and what is under it.
            let (off, under) = (alone.0.top - beside.0.top, alone.1 - beside.1);
            if off.abs() > 0.5 || under.abs() > 0.5 {
                wrong.push(format!("{name}: {off} px off, {under} px under it"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Where the only formula of `block` is, between two paragraphs, and the foot of the one after.
    fn place(name: &str, block: &str) -> (Painted, f32) {
        let mut note = Note::new(name, &format!("a\n\n{block}\n\nz\n"), "");
        let (formulas, letters) = note.painted();
        assert_eq!(formulas.len(), 1, "{block}: {formulas:?}");
        let after = letters.iter().find(|(c, ..)| *c == 'z');
        (formulas[0], after.expect("the paragraph after").2)
    }

    #[test]
    fn a_formula_higher_than_a_line_and_alone_on_it_touches_no_other_line() {
        let line = 1.6 * TEXT;
        for (before, after) in [("", ""), ("q\\\n", "\\\nq")] {
            // Where the line of the formula starts, and how far under it the foot of the text is.
            let (short, foot) = place("line", &format!("{before}q {SHORT}{after}"));
            let (small, below) = (picture(SHORT), (line - 1.362 * TEXT) / 2. + 0.293 * TEXT);
            let start = short.top - (line - below - (small.height - small.depth));
            let under = foot - start - line;
            for source in [
                TALL,
                r"$\dfrac{a}{\dfrac{b}{c}}$",
                r"$\dfrac{\dfrac{a}{b}}{c}$",
                r"$\displaystyle\sum_{i=1}^{n} a_i$",
            ] {
                let picture = picture(source);
                assert!(picture.height > line, "{source} is no higher than a line");
                let (formula, foot) = place("high", &format!("{before}{source}{after}"));
                let said = format!("{source}: {formula:?} from {start}, {foot} after");
                assert!((formula.height - picture.height).abs() <= 1., "{said}");
                assert!(formula.top >= start - 1., "{said}");
                assert!(formula.top + formula.height <= foot - under + 1., "{said}");
            }
        }
    }

    /// The feet of the lines that hold the letter `c`, from the top down.
    fn feet(letters: &[(char, f32, f32)], c: char) -> Vec<f32> {
        let here = letters.iter().filter(|(letter, ..)| *letter == c);
        let mut feet: Vec<_> = here.map(|&(.., foot)| foot).collect();
        feet.sort_by(f32::total_cmp);
        feet.dedup();
        feet
    }

    #[test]
    fn a_formula_higher_than_a_line_touches_no_other_line_of_a_note() {
        let mut wrong = Vec::new();
        for (width, zoom) in [
            (1000., 1.),
            (640., 1.),
            (500., 1.),
            (1000., 0.6),
            (640., 1.5),
        ] {
            let letters = (text_of(width, 0.).1 / (LETTER * TEXT * zoom)) as usize - 1;
            for middles in cell_tests::middles().chunks(4) {
                let block = |middle: &Middle| cell_tests::wrapped(&middle.text, letters);
                let blocks: Vec<_> = middles.iter().map(block).collect();
                let mut note = Note::new("wrapped", &(blocks.join("\n\n") + "\n"), "");
                note.resize(width);
                note.zoom(zoom);
                let (mut formulas, letters) = note.painted();
                formulas.sort_by(|a, b| a.left.total_cmp(&b.left));
                let (before, after) = (feet(&letters, 'q'), feet(&letters, 'z'));
                let count = middles.len();
                assert_eq!((before.len(), after.len()), (count, count), "{letters:?}");
                for (middle, (before, after)) in middles.iter().zip(before.into_iter().zip(after)) {
                    let within = |at: f32| (before + 1. ..after - 1.).contains(&at);
                    let here = formulas.iter().filter(|f| within(f.top + f.height / 2.));
                    let ends: Vec<_> = here.map(|f| (f.top, f.top + f.height)).collect();
                    let beside = feet(&letters, 'j').into_iter().find(|foot| within(*foot));
                    assert_eq!(beside.is_some(), middle.beside, "{}", middle.text);
                    let around = (before, beside, after);
                    let set = (TEXT * zoom, 1.6 * TEXT * zoom);
                    let why = cell_tests::touching(&middle.pictures, &ends, around, set);
                    let said = format!("{width} px wide at {zoom}: {}", middle.text);
                    wrong.extend(why.map(|why| format!("{said}: {why}")));
                }
            }
        }
        assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
    }

    /// The window made narrower a pixel at a time, from where the formula is beside text to where
    /// it is alone.
    #[test]
    fn a_formula_higher_than_a_line_touches_no_other_line_as_the_window_is_resized() {
        let count = 50;
        let formulas = [picture(TALL)];
        let text = format!("{} {}", "j".repeat(count), cell_tests::wrapped(TALL, count));
        let mut note = Note::new("narrowed", &text, "");
        let word = (count + 1) as f32 * LETTER * TEXT;
        let edge = (word + formulas[0].width + 2. * SIDE).round();
        let (mut wrong, mut alone) = (Vec::new(), 0);
        for by in -5..=5 {
            let width = edge + by as f32;
            note.resize(width);
            let (painted, letters) = note.painted();
            let ends = [(painted[0].top, painted[0].top + painted[0].height)];
            let [above, words, after] = ['j', 'q', 'z'].map(|c| feet(&letters, c)[0]);
            let around = match painted[0].left > text_of(width, 0.).0 + 2. {
                true => (above, Some(words), after),
                false => {
                    alone += 1;
                    (words, None, after)
                }
            };
            let why = cell_tests::touching(&formulas, &ends, around, (TEXT, 1.6 * TEXT));
            wrong.extend(why.map(|why| format!("{width} px wide: {why}")));
        }
        assert!((1..11).contains(&alone), "alone at {alone} widths of 11");
        assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
    }
}

/// The rows of a JSON or YAML tree and of a CSV table, down to the foot of the view: read from the
/// frames a window of GPUI's test platform painted.
#[cfg(test)]
mod rows_tests {
    use super::Reader;
    use crate::canvas_view::zoom_tests::{Letters, letter, scenes};
    use crate::config::Config;
    use crate::formats::View;
    use crate::icons::Assets;
    use crate::state::State;
    use crate::workspace::Workspace;
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{
        AppContext as _, Bounds, Context, HeadlessAppContext, Hsla, InputEvent as _, Modifiers,
        Pixels, ScrollDelta, ScrollWheelEvent, TouchPhase, Window, WindowHandle, point, px, size,
    };
    use std::path::PathBuf;
    use std::sync::Arc;

    /// The room kept under the last row, at least.
    const TREE_ROOM: f32 = 160.;
    const TABLE_ROOM: f32 = 48.;
    /// The beds of the garden, each five rows of its tree.
    const BEDS: usize = 60;

    fn yaml() -> String {
        let bed =
            |n: usize| format!("bed_{n}:\n  plant: leek\n  rows: 4\n  water:\n    morning: true\n");
        (0..BEDS).map(bed).collect::<String>() + "zinnia: 1\n"
    }

    fn json() -> String {
        let bed = |n: usize| {
            format!(r#""bed_{n}":{{"plant":"leek","rows":4,"water":{{"morning":true}}}},"#)
        };
        format!(
            r#"{{{}"zinnia":1}}"#,
            (0..BEDS).map(bed).collect::<String>()
        )
    }

    fn csv() -> String {
        let row = |n: usize| format!("bed {n},leek,4\n");
        let rows = (0..200).map(row).collect::<String>();
        format!("place,plant,rows\n{rows}zinnia,rose,1\n")
    }

    /// A window of Rature on a file.
    pub(super) struct Page {
        pub(super) cx: HeadlessAppContext,
        pub(super) handle: WindowHandle<Workspace>,
        folder: PathBuf,
    }

    /// A letter as it is painted: where its left is, and its ink.
    pub(super) struct Glyph {
        pub(super) x: f32,
        pub(super) c: char,
        pub(super) ink: Hsla,
    }

    /// The letters painted in `view`, row by row from the top down and each row from the left:
    /// with the foot of its letters, its spaces left out.
    pub(super) fn painted(window: &Window, view: Bounds<Pixels>) -> Vec<(f32, Vec<Glyph>)> {
        let (top, bottom) = (f32::from(view.top()), f32::from(view.bottom()));
        let (left, right) = (f32::from(view.left()), f32::from(view.right()));
        let pixel = window.scale_factor();
        let mut letters = Vec::new();
        for scene in scenes(window.painted_scene()) {
            let mono = scene.monochrome_sprites.iter();
            let mono = mono.map(|s| (s.bounds, s.color));
            let subpixel = scene.subpixel_sprites.iter();
            let subpixel = subpixel.map(|s| (s.bounds, s.color));
            for (bounds, ink) in mono.chain(subpixel) {
                let (x, y) = (bounds.origin.x.0 / pixel, bounds.origin.y.0 / pixel);
                let foot = y + bounds.size.height.0 / pixel;
                if foot > top && y < bottom && x >= left && x < right {
                    let c = letter(bounds.size).0;
                    letters.push((foot, Glyph { x, c, ink }));
                }
            }
        }
        letters.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut rows: Vec<(f32, Vec<Glyph>)> = Vec::new();
        for (foot, glyph) in letters {
            match rows.last_mut() {
                Some(row) if foot - row.0 < 4. => row.1.push(glyph),
                _ => rows.push((foot, vec![glyph])),
            }
        }
        for (_, row) in &mut rows {
            row.sort_by(|a, b| a.x.total_cmp(&b.x));
            row.retain(|glyph| !glyph.c.is_whitespace());
        }
        rows
    }

    impl Drop for Page {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    /// What the list of rows shows.
    struct Shown {
        bottom: f32,
        /// The rows from the top down: the foot of each one's letters, and what it says, its spaces
        /// left out.
        rows: Vec<(f32, String)>,
    }

    impl Shown {
        fn pitch(&self) -> f32 {
            self.rows[1].0 - self.rows[0].0
        }

        /// How far above the foot of the view the letters of the row after the last one drawn would
        /// stand: more than nothing, that row is missing.
        fn empty(&self) -> f32 {
            self.bottom - self.last().0 - self.pitch()
        }

        fn last(&self) -> &(f32, String) {
            self.rows.last().expect("a row")
        }

        fn said(&self) -> Vec<&str> {
            self.rows.iter().map(|(_, text)| text.as_str()).collect()
        }
    }

    impl Page {
        fn new(test: &str, file: &str, text: &str) -> Self {
            Self::open(test, file, text, View::Drawn)
        }

        /// The file opened in the view it was left in.
        pub(super) fn open(test: &str, file: &str, text: &str, view: View) -> Self {
            let folder = format!("rature-rows-{test}-{}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            let folder = folder.canonicalize().unwrap();
            let path = folder.join(file);
            std::fs::write(&path, text).unwrap();
            let mut cx = HeadlessAppContext::with_asset_source(Arc::new(Letters), Arc::new(Assets));
            // The files are watched on threads of the system's.
            cx.allow_parking();
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_reduce_motion(true);
                cx.set_global(Config::default());
                let mut state = State::default();
                state.set_view(&path, view);
                cx.set_global(state);
                crate::windows::init(cx);
            });
            let handle = cx
                .open_window(size(px(1000.), px(700.)), |window, cx| {
                    cx.new(|cx| Workspace::new(window, cx))
                })
                .expect("a window");
            let mut page = Self { cx, handle, folder };
            page.handle
                .update(&mut page.cx, |workspace, window, cx| {
                    workspace.open(Some(path), window, cx)
                })
                .expect("the file");
            for _ in 0..5 {
                page.rest();
            }
            page
        }

        pub(super) fn reader<R>(
            &mut self,
            f: impl FnOnce(&mut Reader, &mut Window, &mut Context<Reader>) -> R,
        ) -> R {
            self.handle
                .update(&mut self.cx, |workspace, window, cx| {
                    let reader = workspace.reader().clone();
                    reader.update(cx, |reader, cx| f(reader, window, cx))
                })
                .expect("the reader")
        }

        /// Draws a frame that scrolls nothing, whole.
        pub(super) fn rest(&mut self) {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
                .expect("the window");
        }

        /// How far down the rows are scrolled, and how far they can be.
        fn scrolled(&mut self) -> (f32, f32) {
            self.reader(|reader, _, _| {
                let rows = reader.rows.0.borrow().base_handle.clone();
                (-f32::from(rows.offset().y), f32::from(rows.max_offset().y))
            })
        }

        /// The rows scrolled down to `y`, at rest.
        fn at(&mut self, y: f32) -> Shown {
            self.reader(|reader, _, cx| {
                let rows = reader.rows.0.borrow().base_handle.clone();
                rows.set_offset(point(px(0.), px(-y)));
                cx.notify();
            });
            self.rest();
            self.shown()
        }

        /// Turns the wheel over the rows: down by `by`, in a frame of its own.
        fn wheel(&mut self, by: f32) {
            let event = ScrollWheelEvent {
                position: point(px(300.), px(400.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(-by))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
            };
            self.cx
                .update_window(self.handle.into(), |_, window, cx| {
                    window.dispatch_event(event.to_platform_input(), cx);
                })
                .expect("the window");
        }

        /// The rows of the frame last drawn.
        fn shown(&mut self) -> Shown {
            self.reader(|reader, window, _| {
                let view = reader.rows.0.borrow().base_handle.bounds();
                let rows = painted(window, view).into_iter();
                let rows = rows.map(|(foot, row)| (foot, row.iter().map(|g| g.c).collect()));
                Shown {
                    bottom: f32::from(view.bottom()),
                    rows: rows.collect(),
                }
            })
        }

        /// Checks that rows are drawn down to the foot of the view from `y` on, wherever a row is
        /// cut by it.
        fn is_filled(&mut self, y: f32) {
            let mut wrong = Vec::new();
            for by in 0..8 {
                let y = y + 5. * by as f32;
                let shown = self.at(y);
                assert_eq!(self.scrolled().0, y);
                if shown.empty() > 1. {
                    wrong.push(format!("at {y}: {} px empty", shown.empty()));
                }
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
        }

        /// Checks that the last row comes in with the scroll as any other does, then that it is
        /// whole at the end, `room` under it and less than two rows more.
        fn ends(&mut self, room: f32) {
            let end = self.scrolled().1;
            let shown = self.at(end);
            let last = shown.last().clone();
            assert!(last.1.starts_with("zinnia"), "{last:?}");
            let under = shown.bottom - last.0;
            let most = room + 2. * shown.pitch();
            assert!((room..most).contains(&under), "{under} px under the last");
            // No further.
            assert_eq!(self.at(end + 1000.).last(), &last);
            assert!((self.scrolled().0 - end).abs() < 0.1);

            let mut wrong = Vec::new();
            for back in (0..=200).step_by(10).map(|back| back as f32) {
                let shown = self.at(end - back);
                let foot = last.0 + back;
                let right = match foot < shown.bottom - 1. {
                    true => shown.last().1 == last.1 && (shown.last().0 - foot).abs() <= 1.,
                    false => shown.empty() <= 1.,
                };
                if !right {
                    wrong.push(format!("{back} px before the end: {:?}", shown.last()));
                }
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
        }

        /// Checks that as many rows are drawn while the wheel turns as once it stopped.
        fn is_the_same_at_rest(&mut self) {
            self.at(1000.);
            let mut scrolling = Vec::new();
            for _ in 0..12 {
                self.wheel(30.);
                scrolling.push(self.shown().empty());
            }
            assert_eq!(self.scrolled().0, 1360.);
            let last = self.shown();
            // Drawn again for something else than a scroll, then whole.
            self.reader(|_, _, cx| cx.notify());
            let notified = self.shown();
            self.rest();
            let rest = self.shown();
            let empty = [last.empty(), notified.empty(), rest.empty()];
            assert_eq!(last.said(), notified.said(), "{empty:?} px, {scrolling:?}");
            assert_eq!(last.said(), rest.said(), "{empty:?} px, {scrolling:?}");
            // The first frames of a scroll are drawn as those at rest.
            assert!(scrolling.iter().all(|px| *px <= 1.), "{scrolling:?}");
        }
    }

    #[test]
    fn a_yaml_tree_scrolled_to_its_middle_is_drawn_down_to_the_foot_of_the_view() {
        Page::new("yaml-middle", "garden.yaml", &yaml()).is_filled(2000.);
    }

    #[test]
    fn a_yaml_tree_is_drawn_down_to_the_foot_of_the_view_at_its_top() {
        Page::new("yaml-top", "garden.yaml", &yaml()).is_filled(0.);
    }

    #[test]
    fn a_json_tree_is_drawn_down_to_the_foot_of_the_view() {
        let mut page = Page::new("json", "garden.json", &json());
        page.is_filled(0.);
        page.is_filled(2000.);
    }

    #[test]
    fn a_tree_s_last_row_comes_in_whole_and_keeps_the_room_under_it() {
        Page::new("yaml-end", "garden.yaml", &yaml()).ends(TREE_ROOM);
    }

    #[test]
    fn a_tree_draws_as_many_rows_at_rest_as_while_it_scrolls() {
        Page::new("yaml-wheel", "garden.yaml", &yaml()).is_the_same_at_rest();
    }

    #[test]
    fn a_csv_table_is_drawn_down_to_the_foot_of_the_view() {
        let mut page = Page::new("csv", "garden.csv", &csv());
        page.is_filled(0.);
        page.is_filled(2000.);
    }

    #[test]
    fn a_csv_table_s_last_row_comes_in_whole_and_keeps_the_room_under_it() {
        Page::new("csv-end", "garden.csv", &csv()).ends(TABLE_ROOM);
    }

    #[test]
    fn a_map_folded_near_the_foot_of_the_view_leaves_no_empty_band() {
        let mut page = Page::new("fold", "garden.yaml", &yaml());
        let before = page.at(2000.);
        // The last bed in sight.
        let bed = before.rows.iter().rev().find_map(|(_, text)| {
            let (_, name) = text.split_once("bed_")?;
            name.split_once(':')?.0.parse::<usize>().ok()
        });
        let bed = bed.expect("a bed in sight");
        let mut toggled = |bed: usize| {
            page.reader(|reader, _, cx| reader.toggle_fold(vec![0, bed], cx));
            page.rest();
            page.shown()
        };
        let folded = toggled(bed);
        assert!(folded.said().iter().any(|text| text.ends_with("3keys")));
        assert!(folded.empty() <= 1., "folded: {} px", folded.empty());
        let unfolded = toggled(bed);
        assert!(unfolded.empty() <= 1., "unfolded: {} px", unfolded.empty());
        assert_eq!(unfolded.said(), before.said());

        // At the end, the tree made shorter: the room under it is what it was.
        let under = |shown: &Shown| shown.bottom - shown.last().0;
        let end = page.scrolled().1;
        let whole = page.at(end);
        page.reader(|reader, _, cx| reader.toggle_fold(vec![0, BEDS - 1], cx));
        page.rest();
        let folded = page.shown();
        assert!(folded.said().iter().any(|text| text.ends_with("3keys")));
        assert!(folded.last().1.starts_with("zinnia"));
        assert!((under(&folded) - under(&whole)).abs() <= 1.);
    }
}

/// The line numbers beside a file's source, read from the frames a window of GPUI's test platform
/// painted. No text here has a digit of its own: every one painted in the editor is a number's.
#[cfg(test)]
mod number_tests {
    use super::rows_tests::{Page, painted};
    use super::{Bottom, EditorState};
    use crate::config::Config;
    use crate::formats::View;
    use crate::slide_editor::ToggleSource;
    use gpui_design_system::palette;
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{Entity, Focusable as _};

    /// The room the editor keeps before its text, with no number.
    const MARGIN: f32 = 6.;

    /// A row of the editor.
    #[derive(Debug)]
    struct Line {
        number: Option<usize>,
        /// Where the last digit of its number is, from the editor's left.
        ends: f32,
        /// Where its text starts.
        starts: f32,
        /// Its text, without its spaces.
        text: String,
    }

    impl Page {
        /// The file `file` opened as its source.
        fn source(test: &str, file: &str, text: &str) -> Self {
            Self::open(&format!("numbers-{test}"), file, text, View::Raw)
        }

        fn editor(&mut self) -> Entity<EditorState> {
            self.reader(|reader, _, _| {
                let raw = reader.raw.as_ref().map(|raw| raw.field.clone());
                raw.or_else(|| reader.code.as_ref().map(|code| code.field.clone()))
                    .expect("the source's editor")
            })
        }

        /// The rows of `editor` in the frame last drawn, their numbers all in the muted ink.
        fn lines_of(&mut self, editor: &Entity<EditorState>) -> Vec<Line> {
            self.reader(|_, window, cx| {
                let view = editor.read(cx).input_bounds();
                let left = f32::from(view.left());
                let muted = palette(cx).mute;
                let rows = painted(window, view).into_iter();
                let rows = rows.filter(|(_, row)| !row.is_empty());
                rows.map(|(_, row)| {
                    let digits = row.iter().take_while(|g| g.c.is_ascii_digit()).count();
                    let (number, text) = row.split_at(digits);
                    assert!(number.iter().all(|g| g.ink == muted), "in the muted ink");
                    let digits: String = number.iter().map(|g| g.c).collect();
                    Line {
                        number: digits.parse().ok(),
                        ends: number.last().map_or(0., |g| g.x - left),
                        starts: text.first().map_or(0., |g| g.x - left),
                        text: text.iter().map(|g| g.c).collect(),
                    }
                })
                .collect()
            })
        }

        fn lines(&mut self) -> Vec<Line> {
            let editor = self.editor();
            self.lines_of(&editor)
        }

        fn numbers(&mut self) -> Vec<Option<usize>> {
            self.lines().iter().map(|line| line.number).collect()
        }

        /// The setting changed, and one frame drawn.
        fn set_numbers(&mut self, on: bool) {
            self.cx.update(|cx| {
                let config = cx.global::<Config>().clone();
                cx.set_global(Config {
                    line_numbers: on,
                    ..config
                });
            });
            self.rest();
        }

        fn press(&mut self, key: &str) {
            self.cx
                .update_window(self.handle.into(), |_, window, cx| window.press(key, cx))
                .expect("the window");
            self.rest();
        }

        /// Gives the editor the keys, its caret at the top.
        fn focus_editor(&mut self) {
            let editor = self.editor();
            self.reader(|_, window, cx| {
                window.focus(&editor.read(cx).focus_handle(cx), cx);
                editor.update(cx, |field, cx| field.set_selected_range(0..0, cx));
            });
            self.rest();
        }
    }

    /// The numbers 1 to `last`, a row each.
    fn up_to(last: usize) -> Vec<Option<usize>> {
        (1..=last).map(Some).collect()
    }

    /// `line`, `count` times, no line break after the last.
    fn repeated(line: &str, count: usize) -> String {
        vec![line; count].join("\n")
    }

    #[test]
    fn a_source_shows_the_numbers_of_its_lines_aligned_right() {
        for (file, line) in [
            ("garden.yaml", "- leek"),
            ("garden.json", "\"leek\","),
            ("garden.csv", "leek,rose"),
            ("garden.svg", "<g></g>"),
            ("garden.canvas", "\"nodes\": [],"),
            ("garden.rs", "fn leek() {}"),
            ("garden.toml", "leek = true"),
            ("garden.html", "<p>leek</p>"),
        ] {
            let mut page = Page::source("kinds", file, &repeated(line, 12));
            let lines = page.lines();
            assert_eq!(page.numbers(), up_to(12), "{file}");
            let said: String = line.split_whitespace().collect();
            for at in &lines {
                assert_eq!(at.text, said, "{file}");
                assert_eq!(at.ends, lines[0].ends, "{file}: aligned right");
                assert_eq!(at.starts, lines[0].starts, "{file}");
                assert!(at.ends < at.starts, "{file}");
            }
        }
    }

    #[test]
    fn the_empty_line_after_a_last_line_break_is_numbered_and_none_is_without_one() {
        let mut page = Page::source("break", "garden.yaml", "- leek\n- rose\n");
        assert_eq!(page.numbers(), up_to(3));
        assert_eq!(page.lines()[2].text, "");
        let mut page = Page::source("no-break", "garden.yaml", "- leek\n- rose");
        assert_eq!(page.numbers(), up_to(2));
        assert_eq!(page.lines()[1].text, "-rose");
    }

    #[test]
    fn the_column_has_room_for_three_digits_then_widens_from_a_thousand_lines() {
        let starts = |lines: usize| {
            let text = repeated("- leek", lines);
            let mut page = Page::source("width", "garden.yaml", &text);
            page.lines()[0].starts
        };
        let narrow = starts(9);
        assert_eq!(starts(999), narrow);
        let wide = starts(1000);
        assert!(wide > narrow + 5., "{narrow} px, then {wide} px");
        assert!(starts(10_000) > wide + 5.);
    }

    const DECK: &str = "---\nmarp: true\n---\n\n# Beds\n\nleek\n\n---\n\n# End\n";

    #[test]
    fn a_note_s_raw_view_and_a_deck_s_source_have_no_number() {
        for (file, text) in [
            ("note.md", "# Beds\n\nleek\n"),
            ("note.markdown", "# Beds\n\nleek\n"),
            ("deck.md", DECK),
        ] {
            let mut page = Page::source("markdown", file, text);
            assert!(page.cx.update(|cx| cx.global::<Config>().line_numbers));
            let lines = page.lines();
            assert!(lines.iter().any(|line| line.text == "#Beds"), "{file}");
            assert!(lines.iter().all(|line| line.number.is_none()), "{file}");
            assert!(lines[0].starts < MARGIN + 1., "{file}: no empty column");
        }

        // A deck's source beside its slides.
        let mut page = Page::open("numbers-panel", "deck.md", DECK, View::Drawn);
        page.reader(|reader, window, cx| {
            let keys = reader.focus_handle().clone();
            window.focus(&keys, cx);
        });
        page.rest();
        page.cx
            .update_window(page.handle.into(), |_, window, cx| {
                window.dispatch_action(Box::new(ToggleSource), cx)
            })
            .expect("the window");
        page.rest();
        page.rest();
        let panel = page.reader(|reader, _, cx| {
            let deck = reader.deck().expect("the slides");
            deck.read(cx).source_field().expect("the source panel")
        });
        let lines = page.lines_of(&panel);
        assert!(lines.iter().any(|line| line.text == "#Beds"), "{lines:?}");
        assert!(lines.iter().all(|line| line.number.is_none()), "{lines:?}");
    }

    #[test]
    fn a_line_that_wraps_has_one_number_on_its_first_row() {
        for file in ["garden.yaml", "garden.rs", "garden.html"] {
            let text = format!("leek\n{}\nrose", repeated("compost", 60).replace('\n', " "));
            let mut page = Page::source("wrap", file, &text);
            let lines = page.lines();
            let numbers = page.numbers();
            let rows = numbers.len();
            assert!(rows > 4, "{file}: wrapped in {rows} rows");
            assert_eq!(numbers[..2], [Some(1), Some(2)], "{file}");
            assert!(numbers[2..rows - 1].iter().all(Option::is_none), "{file}");
            assert_eq!(numbers[rows - 1], Some(3), "{file}");
            assert_eq!(lines[rows - 1].text, "rose", "{file}");
            // The rows it goes on over start under its first one, not under its number.
            assert_eq!(lines[2].starts, lines[1].starts, "{file}");
        }
    }

    #[test]
    fn the_setting_takes_the_numbers_and_their_column_away_and_back_at_once() {
        for (file, line) in [("garden.yaml", "- leek"), ("garden.html", "<p>leek</p>")] {
            let mut page = Page::source("setting", file, &repeated(line, 12));
            let with = page.lines()[0].starts;
            page.set_numbers(false);
            assert_eq!(page.numbers(), vec![None; 12], "{file}");
            let without = page.lines()[0].starts;
            assert!(
                without < MARGIN + 1.,
                "{file}: {without} px before the text"
            );
            page.set_numbers(true);
            assert_eq!(page.numbers(), up_to(12), "{file}");
            assert_eq!(page.lines()[0].starts, with, "{file}");
        }
        // Off when the file opens.
        let mut page = Page::source("setting-off", "garden.rs", "fn leek() {}");
        page.set_numbers(false);
        page.reader(|reader, _, cx| {
            reader.code = None;
            cx.notify();
        });
        page.rest();
        assert_eq!(page.numbers(), [None]);
    }

    #[test]
    fn all_selected_and_copied_is_the_file_s_text_alone() {
        for (file, line) in [
            ("garden.yaml", "- leek"),
            ("garden.rs", "fn leek() {}"),
            ("garden.html", "<p>leek</p>"),
        ] {
            let text = repeated(line, 12) + "\n";
            let mut page = Page::source("copy", file, &text);
            assert_eq!(page.numbers(), up_to(13), "{file}");
            page.focus_editor();
            page.press("ctrl-a");
            page.press("ctrl-c");
            let copied = page.cx.update(|cx| cx.read_from_clipboard());
            let copied = copied.and_then(|item| item.text());
            assert_eq!(copied.as_deref(), Some(text.as_str()), "{file}");
        }
    }

    #[test]
    fn lines_typed_and_deleted_in_an_html_source_keep_the_numbers_right() {
        let mut page = Page::source("typed", "garden.html", &repeated("<p>leek</p>", 9));
        page.focus_editor();
        for count in 10..=12 {
            page.press("enter");
            assert_eq!(page.numbers(), up_to(count));
        }
        let texts = |page: &mut Page| -> Vec<String> {
            page.lines().into_iter().map(|line| line.text).collect()
        };
        let mut typed = vec![String::new(); 3];
        typed.extend(vec!["<p>leek</p>".to_string(); 9]);
        assert_eq!(texts(&mut page), typed);
        for count in [11, 10, 9] {
            page.press("backspace");
            assert_eq!(page.numbers(), up_to(count));
        }
        // Several at once.
        let editor = page.editor();
        page.reader(|_, window, cx| {
            editor.update(cx, |field, cx| {
                field.set_selected_range(0.."<p>leek</p>\n".len() * 4, cx);
                field.replace("", window, cx);
            });
        });
        page.rest();
        assert_eq!(page.numbers(), up_to(5));
        assert_eq!(texts(&mut page), vec!["<p>leek</p>"; 5]);
    }

    /// What a long file costs, as far as a frame tells it: only the lines in sight are drawn, their
    /// numbers with them. No time is measured.
    #[test]
    fn a_very_long_file_draws_only_the_lines_in_sight_and_their_numbers() {
        const LINES: usize = 40_000;
        let mut page = Page::source("long", "garden.yaml", &repeated("- leek", LINES));
        let top = page.numbers();
        assert!((20..40).contains(&top.len()), "{} rows", top.len());
        assert_eq!(top, up_to(top.len()));

        page.reader(|reader, window, cx| reader.bottom(&Bottom, window, cx));
        page.rest();
        page.rest();
        let end = page.numbers();
        assert!(end.len() < 40, "{} rows", end.len());
        let first = LINES + 1 - end.len();
        assert_eq!(end, (first..=LINES).map(Some).collect::<Vec<_>>());
        // As many rows, at the same place, without them.
        page.set_numbers(false);
        assert_eq!(page.numbers(), vec![None; end.len()]);
    }
}

/// A passage selected in a note read, by the pointer and by the keys, in a window of GPUI's test
/// platform.
#[cfg(test)]
mod selection_tests {
    use super::{EDGE, Field, Reader};
    use crate::config::Config;
    use crate::diff::Mark;
    use crate::render::saying;
    use crate::spoken::Said;
    use crate::state::State;
    use crate::workspace::Workspace;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{
        Bounds, Entity, InteractiveElement as _, Modifiers, MouseButton, MouseDownEvent,
        MouseUpEvent, Pixels, Point, Role, ScrollDelta, ScrollWheelEvent, TestAppContext,
        TouchPhase, VisualTestContext, div, point, px,
    };
    use std::path::PathBuf;

    /// The size of `beds.png`.
    const BEDS: (u32, u32) = (200, 120);

    /// The note's blocks: a heading, a paragraph, a list, a table, a paragraph.
    const NOTE: &str = "# The beds\n\nSow **beans** [early](tasks.md) now.\n\n- one\n- two\n\n\
                        | a | b |\n|---|---|\n| c | d |\n\nLast words.\n";

    /// A note opened in a window, in a folder of its own, beside `tasks.md` and `beds.png`.
    struct Note {
        root: PathBuf,
        text: String,
        reader: Entity<Reader>,
    }

    impl Drop for Note {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl Note {
        fn open<'a>(
            name: &str,
            text: &str,
            cx: &'a mut TestAppContext,
        ) -> (Self, &'a mut VisualTestContext) {
            let root = format!("rature-selection-{name}-{}", std::process::id());
            let root = std::env::temp_dir().join(root);
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let root = root.canonicalize().unwrap();
            std::fs::write(root.join("tasks.md"), "# Tasks\n").unwrap();
            std::fs::write(root.join("beds.png"), beds()).unwrap();
            let path = root.join("plan.md");
            std::fs::write(&path, text).unwrap();
            // The watchers' events come from threads of their own.
            cx.executor().allow_parking();
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_reduce_motion(true);
                cx.set_global(Config::default());
                cx.set_global(State::default());
                crate::windows::init(cx);
                super::bind_keys(cx);
                crate::live::bind_keys(cx);
            });
            let (workspace, cx) = cx.add_window_view(Workspace::new);
            cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| workspace.open(Some(path), window, cx));
            });
            let reader = workspace.read_with(cx, |workspace, _| workspace.reader().clone());
            let note = Self {
                root,
                text: text.to_string(),
                reader,
            };
            note.draw(cx);
            cx.update(|window, cx| {
                let focus = note.reader.read(cx).focus_handle().clone();
                window.focus(&focus, cx);
            });
            note.draw(cx);
            (note, cx)
        }

        fn draw(&self, cx: &mut VisualTestContext) {
            for _ in 0..3 {
                cx.run_until_parked();
                cx.update(|window, cx| window.render_frame(cx));
            }
        }

        /// Where the first character of `written`, or what is taken whole there, is drawn.
        fn bounds(&self, written: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            let source = self.text.find(written).expect("written in the note");
            let bounds = self.reader.read_with(cx, |reader, _| {
                let top = |row| reader.list.bounds_for_item(row).map(|row| row.top());
                reader.traces.place(source, top)
            });
            bounds.unwrap_or_else(|| panic!("{written:?} is not drawn"))
        }

        /// On the first character of `written`, where it is drawn.
        fn at(&self, written: &str, cx: &mut VisualTestContext) -> Point<Pixels> {
            let bounds = self.bounds(written, cx);
            bounds.origin + point(px(1.), bounds.size.height * 0.5)
        }

        /// Clicked at `position` as many `times` in a row, as a double or a triple click is.
        fn click(&self, position: Point<Pixels>, times: usize, cx: &mut VisualTestContext) {
            let modifiers = Modifiers::default();
            for click_count in 1..=times {
                cx.simulate_event(MouseDownEvent {
                    position,
                    modifiers,
                    button: MouseButton::Left,
                    click_count,
                    first_mouse: false,
                });
                cx.simulate_event(MouseUpEvent {
                    position,
                    modifiers,
                    button: MouseButton::Left,
                    click_count,
                });
                self.draw(cx);
            }
        }

        /// What is selected in the block `ix`, being edited.
        fn selected_in(&self, ix: usize, cx: &mut VisualTestContext) -> String {
            self.reader.read_with(cx, |reader, cx| {
                let Some(Field::Text(field)) = reader.live_field(ix) else {
                    panic!("not a text")
                };
                let field = field.read(cx);
                field.value()[field.selection()].to_string()
            })
        }

        /// The wheel turned at `position`, the page going `by` pixels further down.
        fn wheel(&self, position: Point<Pixels>, by: f32, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-by))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
            });
            self.draw(cx);
        }

        /// The left button pressed at `from`, and the pointer moved to `to`.
        fn pull(&self, from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
            let none = Modifiers::default();
            cx.simulate_mouse_move(from, None, none);
            cx.simulate_mouse_down(from, MouseButton::Left, none);
            self.draw(cx);
            cx.simulate_mouse_move(to, MouseButton::Left, none);
            self.draw(cx);
        }

        fn drag(&self, from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
            self.pull(from, to, cx);
            self.drag_on(to, cx);
        }

        /// The pointer, its button held, moved to `to` and let go there.
        fn drag_on(&self, to: Point<Pixels>, cx: &mut VisualTestContext) {
            cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
            self.draw(cx);
        }

        /// Drags from the first character of `from` to that of `to`, which is left out going
        /// down: the words selected, and what is written there.
        fn dragged(&self, from: &str, to: &str, cx: &mut VisualTestContext) -> (String, String) {
            let (from, to) = (self.at(from, cx), self.at(to, cx));
            self.drag(from, to, cx);
            assert_eq!(self.edited(cx), None, "no click");
            self.selected(cx).expect("a passage")
        }

        /// The words selected, and what is written there.
        fn selected(&self, cx: &mut VisualTestContext) -> Option<(String, String)> {
            self.reader.read_with(cx, |reader, _| {
                let passage = reader.passage()?;
                let written = self.text[passage.source.clone()].to_string();
                Some((passage.words.clone(), written))
            })
        }

        fn words(&self, cx: &mut VisualTestContext) -> Option<String> {
            self.selected(cx).map(|(words, _)| words)
        }

        /// The words selected, the note another than the one opened.
        fn passage_words(&self, cx: &mut VisualTestContext) -> Option<String> {
            self.reader.read_with(cx, |reader, _| {
                reader.passage().map(|passage| passage.words.clone())
            })
        }

        /// The words selected once `keys` are pressed.
        fn press(&self, keys: &str, cx: &mut VisualTestContext) -> Option<String> {
            cx.simulate_keystrokes(keys);
            self.draw(cx);
            self.words(cx)
        }

        /// The block being edited.
        fn edited(&self, cx: &mut VisualTestContext) -> Option<usize> {
            self.reader.read_with(cx, |reader, _| {
                reader.editing.as_ref().map(|editing| editing.block)
            })
        }

        /// How far down the page is scrolled: its first block in sight, and how far into it.
        fn scrolled(&self, cx: &mut VisualTestContext) -> (usize, f32) {
            self.reader.read_with(cx, |reader, _| {
                let top = reader.list.logical_scroll_top();
                (top.item_ix, f32::from(top.offset_in_item))
            })
        }
    }

    fn pair(words: &str, written: &str) -> (String, String) {
        (words.to_string(), written.to_string())
    }

    /// `beds.png`, all grey.
    fn beds() -> Vec<u8> {
        use image::ImageEncoder as _;
        let (width, height) = BEDS;
        let mut encoded = Vec::new();
        let pixels = vec![128u8; (width * height) as usize];
        image::codecs::png::PngEncoder::new(&mut encoded)
            .write_image(&pixels, width, height, image::ExtendedColorType::L8)
            .unwrap();
        encoded
    }

    #[gpui_kit::test]
    fn a_drag_selects_inside_a_paragraph_and_over_blocks(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("drag", NOTE, cx);
        assert_eq!(
            note.dragged("beans", "now", cx),
            pair("beans early ", "beans** [early](tasks.md) ")
        );
        // Three blocks.
        assert_eq!(
            note.dragged("beds", "two", cx),
            pair(
                "beds\n\nSow beans early now.\n\none",
                "beds\n\nSow **beans** [early](tasks.md) now.\n\n- one"
            )
        );
        // From a list's item to a table's cell.
        assert_eq!(
            note.dragged("two", "d |", cx),
            pair("two\n\na\tb\nc", "two\n\n| a | b |\n|---|---|\n| c")
        );
        // Upward.
        assert_eq!(
            note.dragged("now", "beds", cx),
            pair(
                "beds\n\nSow beans early ",
                "beds\n\nSow **beans** [early](tasks.md) "
            )
        );
        let file = std::fs::read_to_string(note.root.join("plan.md")).unwrap();
        assert_eq!(file, NOTE, "the file untouched");
    }

    #[gpui_kit::test]
    fn a_drag_selects_beside_a_formula(cx: &mut TestAppContext) {
        // Laid out word by word.
        let (note, cx) = Note::open("words", "Let $x$ be **two** then.\n", cx);
        assert_eq!(
            note.dragged("be", "then", cx),
            pair("be two ", "be **two** ")
        );
        assert_eq!(
            note.dragged("Let", "two", cx),
            pair("Let $x$ be ", "Let $x$ be ")
        );
    }

    #[gpui_kit::test]
    fn a_click_and_a_small_movement_select_nothing_and_i_edits_there(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("click", NOTE, cx);
        let none = Modifiers::default();
        let at = note.at("beans", cx);
        for moved in [px(0.), px(3.)] {
            note.drag(at, at + point(moved, px(0.)), cx);
            assert_eq!(note.edited(cx), None, "moved by {moved:?}");
            assert_eq!(note.selected(cx), None);
            note.press("i", cx);
            assert_eq!(note.edited(cx), Some(1), "moved by {moved:?}");
            note.press("escape", cx);
            assert_eq!(note.edited(cx), None);
        }
        // A click elsewhere ends the selection, and `i` edits what it is on.
        note.dragged("beds", "beans", cx);
        let elsewhere = note.at("Last", cx);
        cx.simulate_click(elsewhere, none);
        note.draw(cx);
        assert_eq!((note.selected(cx), note.edited(cx)), (None, None));
        note.press("i", cx);
        assert_eq!((note.selected(cx), note.edited(cx)), (None, Some(4)));
    }

    #[gpui_kit::test]
    fn a_double_click_selects_a_word_read_and_of_the_block_edited(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("double", NOTE, cx);
        let position = note.at("words", cx);
        note.click(position, 2, cx);
        assert_eq!(note.selected(cx), Some(pair("words", "words")));
        assert_eq!(note.edited(cx), None);
        note.press("i", cx);
        assert_eq!(note.selected_in(4, cx), "words");
        note.click(position, 2, cx);
        assert_eq!((note.selected(cx), note.edited(cx)), (None, Some(4)));
        assert_eq!(note.selected_in(4, cx), "words");
    }

    #[gpui_kit::test]
    fn a_triple_click_selects_a_text_read_and_a_line_of_the_block_edited(cx: &mut TestAppContext) {
        let text = "# The beds\n\nSow **beans**,\nthen water.\n";
        let (note, cx) = Note::open("triple", text, cx);
        let position = note.at("Sow", cx);
        note.click(position, 3, cx);
        let all = pair("Sow beans, then water.", "Sow **beans**,\nthen water.");
        assert_eq!((note.selected(cx), note.edited(cx)), (Some(all), None));
        note.press("i", cx);
        note.click(position, 3, cx);
        assert_eq!((note.selected(cx), note.edited(cx)), (None, Some(1)));
        assert_eq!(note.selected_in(1, cx), "Sow **beans**,");
    }

    #[gpui_kit::test]
    fn a_ctrl_click_still_follows_a_link(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("link", NOTE, cx);
        let at = note.at("early", cx);
        cx.simulate_click(at, Modifiers::secondary_key());
        note.draw(cx);
        let path = note
            .reader
            .read_with(cx, |reader, _| reader.path().map(PathBuf::from));
        assert_eq!(path, Some(note.root.join("tasks.md")));
        assert_eq!(note.selected(cx), None);
    }

    #[gpui_kit::test]
    fn what_has_no_words_is_taken_whole(cx: &mut TestAppContext) {
        let things = [
            "```rust\nlet a;\nlet b;\n```",
            "$$\nx+1\n$$",
            "```mermaid\nflowchart LR\n A --> B\n```",
            "![A box](box.svg)",
        ];
        let text = format!("Before.\n\n{}\n\nAfter.\n", things.join("\n\n"));
        let (note, cx) = Note::open("things", &text, cx);
        for thing in things {
            let at = note.at(thing, cx);
            note.drag(at, at + point(px(12.), px(0.)), cx);
            let (_, written) = note.selected(cx).expect("a passage");
            assert_eq!(written, thing);
        }
        // From a text into one, and over them all.
        let code = format!("Before.\n\n{}", things[0]);
        assert_eq!(note.dragged("Before", things[0], cx).1, code);
        let (_, all) = note.dragged("Before", "After", cx);
        assert_eq!(all, text.split("\n\nAfter").next().unwrap());
    }

    #[gpui_kit::test]
    fn an_image_drawn_is_taken_whole(cx: &mut TestAppContext) {
        // On its own, then among text.
        let (alone, among) = ("![Beds](beds.png)", "![Plan](./beds.png)");
        let text = format!("Before.\n\n{alone}\n\nBeside {among} it.\n\nAfter.\n");
        let (note, cx) = Note::open("image", &text, cx);
        for image in [alone, among] {
            let bounds = note.bounds(image, cx);
            let high = f32::from(bounds.size.height);
            assert!(high >= BEDS.1 as f32, "{image} is drawn, not named: {high}");
            // Over a little of it, at its middle.
            let from = bounds.center();
            note.drag(from, from + point(px(12.), px(6.)), cx);
            assert_eq!(note.selected(cx).expect("a passage").1, image);
            assert_eq!(note.edited(cx), None);
        }
        // From the text before one into it, and over both.
        let (from, to) = (note.at("Before", cx), note.bounds(alone, cx).center());
        note.drag(from, to, cx);
        let into = pair("Before.\n\nBeds", &format!("Before.\n\n{alone}"));
        assert_eq!(note.selected(cx), Some(into));
        let (_, all) = note.dragged("Before", "After", cx);
        assert_eq!(all, text.split("\n\nAfter").next().unwrap());
    }

    #[gpui_kit::test]
    fn a_drag_over_a_section_s_summary_does_not_open_it(cx: &mut TestAppContext) {
        let text = "<details>\n<summary>Original notes</summary>\n\nInside.\n\n</details>\n";
        let (note, cx) = Note::open("section", text, cx);
        let (words, _) = note.dragged("Original", "notes", cx);
        assert_eq!(words, "Original ");
        let open = cx.update(|window, _| {
            let sections = window.find_all_by_role(Role::Details);
            sections[0].expanded()
        });
        assert_eq!(open, Some(false));
    }

    #[gpui_kit::test]
    fn ctrl_c_copies_the_words_and_escape_ends_the_selection(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("copy", NOTE, cx);
        note.dragged("beans", "now", cx);
        let words = Some("beans early ".to_string());
        assert_eq!(note.press("ctrl-c", cx), words, "still selected");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied, words);
        assert_eq!(note.press("escape", cx), None);
        assert_eq!(note.edited(cx), None);
    }

    #[gpui_kit::test]
    fn a_selection_is_made_and_extended_by_the_keys_alone(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("keys", NOTE, cx);
        for (keys, words) in [
            ("v", "The"),
            ("l", "beds"),
            ("right", "Sow"),
            ("shift-l", "Sow beans"),
            ("shift-right shift-left", "Sow beans"),
            ("shift-h", "Sow"),
            ("h", "beds"),
            ("j", "Sow beans early now."),
            ("down", "one"),
            ("shift-j", "one\ntwo"),
            ("shift-down shift-up", "one\ntwo"),
            ("k", "Sow beans early now."),
            ("up", "The beds"),
        ] {
            assert_eq!(note.press(keys, cx).as_deref(), Some(words), "{keys}");
        }
        assert_eq!(note.press("escape", cx), None);
    }

    /// A note longer than its window.
    fn long() -> String {
        let line = |n: usize| format!("Line {n} of the log.\n\n");
        (0..200).map(line).collect()
    }

    #[gpui_kit::test]
    fn j_and_k_scroll_until_a_selection_takes_them(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("scroll", &long(), cx);
        let top = note.scrolled(cx);
        assert_eq!(note.press("j j", cx), None);
        let down = note.scrolled(cx);
        assert!(down > top, "{down:?}");
        assert!(note.press("v", cx).is_some());
        let line = note.press("j", cx).expect("a block");
        assert!(line.starts_with("Line"), "{line}");
        assert_eq!(note.scrolled(cx), down, "in sight already");
        // Out of sight, what is selected is scrolled to.
        for _ in 0..60 {
            cx.simulate_keystrokes("j");
        }
        note.draw(cx);
        assert!(note.scrolled(cx) > down);
        assert_eq!(note.press("escape k", cx), None);
    }

    #[gpui_kit::test]
    fn a_drag_selects_what_is_under_it_once_the_wheel_scrolled(cx: &mut TestAppContext) {
        const BY: f32 = 97.;
        let (note, cx) = Note::open("wheel", &long(), cx);
        let up = point(px(0.), px(-BY));
        // Where the lines are is worked out from before, not asked of what is tested.
        let (from, to) = (note.at("Line 6 ", cx), note.at("Line 8 ", cx));
        note.wheel(from, BY, cx);
        assert_eq!(note.at("Line 6 ", cx), from + up);
        note.drag(from + up, to + up, cx);
        let two = "Line 6 of the log.\n\nLine 7 of the log.";
        assert_eq!(note.selected(cx), Some(pair(two, two)));

        // Turned while the button is held: from where it was pressed still.
        note.pull(from + up, to + up, cx);
        note.wheel(to + up, BY, cx);
        note.drag_on(to + up + up, cx);
        assert_eq!(note.selected(cx), Some(pair(two, two)));
    }

    #[gpui_kit::test]
    fn a_drag_past_an_edge_scrolls_the_page(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("edge", &long(), cx);
        let view = note
            .reader
            .read_with(cx, |reader, _| reader.list.viewport_bounds());
        let from = note.at("Line 2 ", cx);
        let wait = |cx: &mut VisualTestContext| {
            for _ in 0..30 {
                cx.executor().advance_clock(EDGE);
                note.draw(cx);
            }
        };
        let below = point(from.x, view.bottom() + px(200.));
        note.pull(from, below, cx);
        let short = note.words(cx).expect("a passage").len();
        wait(cx);
        let (down, long) = (note.scrolled(cx), note.words(cx).expect("a passage"));
        assert!(down > (2, 0.), "{down:?}");
        assert!(long.starts_with("Line 2 ") && long.len() > short);

        // Back up, past the top.
        let above = point(from.x, view.top() - px(200.));
        cx.simulate_mouse_move(above, MouseButton::Left, Modifiers::default());
        wait(cx);
        let up = note.scrolled(cx);
        assert!(up < down, "{up:?}");

        // Let go, it scrolls no more.
        cx.simulate_mouse_up(above, MouseButton::Left, Modifiers::default());
        wait(cx);
        assert_eq!(note.scrolled(cx), up);
        assert!(note.words(cx).is_some());
        assert_eq!(note.edited(cx), None);
    }

    #[gpui_kit::test]
    fn a_selection_follows_its_words_in_the_file_written_again(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("rewritten", NOTE, cx);
        let read_again = |cx: &mut VisualTestContext| {
            note.reader.update(cx, |reader, cx| reader.reload(cx));
            note.draw(cx);
        };
        let (from, to) = (note.at("Sow", cx), note.at("Last", cx));
        let words = note.dragged("beans", "now", cx);
        // The same text: what is selected is still there.
        read_again(cx);
        assert_eq!(note.selected(cx), Some(words.clone()));
        // Moved by what changed above it.
        let other = NOTE.replace("# The beds", "# All of the beds");
        std::fs::write(note.root.join("plan.md"), other).unwrap();
        read_again(cx);
        assert_eq!(note.passage_words(cx), Some(words.0));
        // Its own words changed.
        let gone = NOTE.replace("early", "late");
        std::fs::write(note.root.join("plan.md"), gone).unwrap();
        read_again(cx);
        assert_eq!(note.passage_words(cx), None);

        // Written while the button is held: the moves that follow select from where it was pressed.
        note.pull(from, from, cx);
        std::fs::write(note.root.join("plan.md"), NOTE).unwrap();
        read_again(cx);
        note.drag_on(to, cx);
        let selected = note.words(cx).expect("a passage");
        assert!(
            selected.starts_with("Sow beans early now.\n\none"),
            "{selected}"
        );
        assert_eq!(note.edited(cx), None);
    }

    #[gpui_kit::test]
    fn another_file_ends_the_selection(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("other", NOTE, cx);
        note.dragged("beans", "now", cx);
        cx.update(|window, cx| {
            let reader = note.reader.clone();
            reader.update(cx, |reader, cx| reader.follow_link("tasks.md", window, cx));
        });
        note.draw(cx);
        assert_eq!(note.words(cx), None);
    }

    #[gpui_kit::test]
    fn assistive_technology_is_told_the_selection(cx: &mut TestAppContext) {
        let (note, cx) = Note::open("told", NOTE, cx);
        // The descriptions of the page's node and of its first blocks', made as they are drawn: a
        // window of the tests has no client of its tree, and gives no description.
        let said = |mark: Option<&Mark>, cx: &mut VisualTestContext| {
            note.reader.read_with(cx, |reader, cx| {
                let page = reader.saying_page(div().id("page"), Some("plan.md".into()), true);
                let page = crate::kit::told(&page);
                assert_eq!(
                    (page.role(), page.label()),
                    (Role::Document, Some("plan.md"))
                );
                let doc = reader.document().expect("a note");
                let mut all = vec![page.description().map(str::to_string)];
                for (ix, block) in doc.blocks.iter().enumerate().take(3) {
                    let notes = reader.notes(doc, ix, mark, true, cx);
                    let said = Said::of(block).expect("told");
                    let node = saying(div().id("block"), said.noted(notes.as_deref(), false));
                    let node = crate::kit::told(&node);
                    all.push(node.description().map(str::to_string));
                }
                all
            })
        };
        let none = [None, None, None, None];
        assert_eq!(said(None, cx), none);
        note.dragged("beds", "early", cx);
        let some = |words: &str| Some(words.to_string());
        assert_eq!(
            said(None, cx),
            [
                some("Selected: beds\n\nSow beans "),
                some("Selected: beds"),
                some("Selected: Sow beans "),
                None,
            ]
        );
        // After what changed.
        assert_eq!(
            said(Some(&Mark::Added), cx)[1..],
            [
                some("Added. Selected: beds"),
                some("Added. Selected: Sow beans "),
                some("Added"),
            ]
        );
        note.press("escape", cx);
        assert_eq!(said(None, cx), none);
    }
}
