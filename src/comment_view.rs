//! The comments beside a note: the thread open to the right of its passage, or over the text by it
//! when the page is too narrow, as high as it needs to be read, a comment being written, the note's list of threads, and the
//! comments whose note is gone. The reader makes room for the list alone, and draws the passages'
//! marks: a thread never moves the text.
//!
//! What is kept is [`Desk`]'s. The passages are looked for, and the messages parsed, off the main
//! thread; meanwhile a passage stays where what changed around it leaves it.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use gpui_design_system::motion::{Motion, PANEL};
use gpui_design_system::toast::Toast;
use gpui_design_system::{
    Button, Confirm, Icon, Menu, Palette, Tooltip, Type, enter, hoverable, icon, palette, space,
    toast,
};

use crate::comment_desk::{self, Desk, On, Place, calling, is_new, unseen};
use crate::comment_place::{Around, BESIDE, EDGE, FIELD, Kept, LIST, Room, Side, Tall};
use crate::comments::{Author, Comments, Message, Origin, Thread};
use crate::config::{self, Config};
use crate::document::{Block, Document, Links};
use crate::kit::{avatar, focus_frame};
use crate::live::{Caret, LiveBlock, LiveEvent};
use crate::passage::Reading;
use crate::picking::{Marked, SELECTED, Stands};
use crate::render::{self, Ctx, Drawn, Host, Wanted};
use crate::{icons, message, pictures, selection};

actions!(
    comments,
    [
        Comment,
        NextThread,
        PreviousThread,
        EnterThread,
        ResolveThread,
        DeleteThread,
        ToggleComments,
        SendAll,
        SendTyped,
        KeepDraft,
        NextRow,
        PreviousRow,
    ]
);

/// The thread of the comment being written, not kept yet: no kept one has this id.
const NEW: &str = "";
/// How long a thread is open before what is in it is seen.
const SEEN: Duration = Duration::from_secs(3);
/// The size of a message's text, and its line's height against it.
const TEXT: f32 = 13.5;
const LINE: f32 = 1.5;
/// A message of more characters is shown cut, this high, until asked whole.
const LONG: usize = 420;
const CUT: Pixels = px(162.);
/// The most bytes a message typed here holds.
const MOST: usize = 64 * 1024;
/// How far above its passage a thread starts, and how far it stays from the page's top and foot.
const ABOVE: Pixels = px(10.);
const FROM_TOP: Pixels = px(8.);
const FROM_FOOT: Pixels = px(12.);
/// How high the line of the answers that wait is, under the field of a message.
const WAITING: f32 = 42.;
/// More characters than the field of a message shows at its highest.
const SHOWN: usize = 2000;
/// How far the cross of a card is from its right edge, and the room its messages leave there for the
/// cross: they scroll under it.
const CROSS: Pixels = px(7.);
const CLEAR: Pixels = px(41.);
/// Threads whose passages start this near share one button in the gutter.
const SAME_LINE: Pixels = px(20.);

/// The keys of the comments, after the reader's own, which some take the place of.
pub fn keys() -> Vec<KeyBinding> {
    let note = Some("Reader && Commented");
    let thread = Some("Reader && Thread");
    let list = Some("Reader && CommentList");
    let selecting = Some("Reader && Commented && Selecting");
    let field = Some("CommentField");
    vec![
        KeyBinding::new("] t", NextThread, note),
        KeyBinding::new("[ t", PreviousThread, note),
        KeyBinding::new("shift-c", ToggleComments, note),
        KeyBinding::new("ctrl-shift-enter", SendAll, note),
        KeyBinding::new("enter", EnterThread, thread),
        KeyBinding::new("x", ResolveThread, thread),
        KeyBinding::new("delete", DeleteThread, thread),
        KeyBinding::new("j", NextRow, list),
        KeyBinding::new("down", NextRow, list),
        KeyBinding::new("k", PreviousRow, list),
        KeyBinding::new("up", PreviousRow, list),
        KeyBinding::new("enter", EnterThread, list),
        KeyBinding::new("c", Comment, selecting),
        KeyBinding::new("enter", Comment, selecting),
        KeyBinding::new("escape", KeepDraft, field),
        KeyBinding::new("ctrl-enter", SendTyped, field),
        KeyBinding::new("ctrl-shift-enter", SendAll, field),
    ]
}

/// What the reader, or the window, does for the comments.
pub enum CommentEvent {
    /// A link of a message was followed.
    Follow(String),
    /// The block of a passage gone to: its folded sections are opened.
    Reveal(usize),
    /// A file is to be chosen, for the comments of this one, no more there.
    Attach(PathBuf),
    Settings,
}

impl EventEmitter<CommentEvent> for CommentView {}

/// What was worked out off the main thread for the note and its comments.
#[derive(Default)]
struct Looked {
    reading: Option<(Arc<Document>, Arc<Reading>)>,
    /// Where the passage of each thread is, by the thread's id: none when it is no more there.
    at: HashMap<String, Range<usize>>,
    /// The messages, by their text.
    said: HashMap<String, Arc<Said>>,
}

struct Said {
    blocks: Vec<Block>,
    line: String,
}

/// A message being typed: a new comment, an answer, or a draft changed.
struct Typed {
    /// [`NEW`] for a new comment.
    thread: String,
    /// What a new comment is on: where it is written, in the note as it was then.
    on: Option<(Arc<Document>, Range<usize>)>,
    draft: Option<String>,
    field: Entity<LiveBlock>,
    /// The messages the thread shows: one that comes meanwhile waits.
    shown: HashSet<String>,
    _events: Subscription,
}

/// What was typed, being written on the disk.
struct Written {
    thread: String,
    on: Option<(Arc<Document>, Range<usize>)>,
    draft: Option<String>,
    text: String,
}

/// A draft just kept, and its thread.
struct Made {
    thread: String,
    draft: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Note,
    Gone,
}

/// What a dialog asks before it is deleted.
#[derive(Clone)]
enum Asked {
    Thread {
        id: String,
        words: String,
        sent: usize,
        draft: bool,
    },
    Note {
        note: PathBuf,
        threads: usize,
    },
}

/// A passage kept at its place on screen while the column moves, or brought to another.
struct Held {
    thread: String,
    y: Motion,
}

/// What is drawn over the page, placed once its texts are.
pub struct Over {
    element: AnyElement,
    at: Point<Pixels>,
    wide: Option<Pixels>,
    stays: Stays,
}

/// What decides how far down the page it is, once its height is known.
enum Stays {
    /// Where it is put.
    There,
    /// There too, but whole within the page's height.
    Lifted,
    /// On `side` of its passage.
    Near { around: Around, side: Side },
    /// Above its passage or under it, further left when it would go past `right`.
    By { around: Around, right: Pixels },
}

impl Over {
    /// Lays it out over the page, which takes `page`.
    pub fn place(mut self, page: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> AnyElement {
        let wide = match self.wide {
            Some(wide) => AvailableSpace::Definite(wide),
            None => AvailableSpace::MaxContent,
        };
        let taken = self
            .element
            .layout_as_root(size(wide, AvailableSpace::MinContent), window, cx);
        let mut at = self.at;
        match self.stays {
            Stays::There => {}
            Stays::Lifted => {
                let lowest = page.bottom() - FROM_FOOT - taken.height;
                at.y = at.y.min(lowest).max(page.top() + FROM_TOP);
            }
            Stays::Near { around, side } => {
                at.y = page.top() + px(around.y(side, taken.height.into()));
            }
            Stays::By { around, right } => {
                let last = right - px(EDGE) - taken.width;
                at.x = at.x.min(last).max(page.left() + px(EDGE));
                at.y = page.top() + px(around.bar(taken.height.into()));
            }
        }
        self.element.prepaint_at(at, window, cx);
        self.element
    }
}

pub struct CommentView {
    desk: Option<Entity<Desk>>,
    /// The reader's: it gets the keys back.
    page: FocusHandle,
    rows: ListState,
    stands: Stands,
    place: Option<Place>,
    doc: Option<Arc<Document>>,
    kept: Option<Arc<Comments>>,
    looked: Arc<Looked>,
    looking: Option<Task<()>>,
    /// The thread open beside the page or over its text.
    open: Option<String>,
    /// The side of its passage it is on, over the text.
    side: Option<Side>,
    /// Its passage is in sight, as last drawn.
    sighted: bool,
    /// Once the page is laid out, its passage is brought where it is seen whole with it.
    bringing: bool,
    /// The one closed last: the passage that does not move as the column makes room for the list.
    last: Option<String>,
    /// What is selected of the note, once it is offered to be commented, copied or edited.
    offered: Option<Range<usize>>,
    typed: Option<Typed>,
    written: Option<Written>,
    list: bool,
    /// The note is being written: its threads are read, and nothing is done to them.
    writing: bool,
    tab: Tab,
    /// The thread open in the list: resolved, or its passage gone.
    listed: Option<String>,
    resolved_shown: bool,
    row: Option<usize>,
    /// The long messages shown whole.
    whole: HashSet<String>,
    /// The thread about to be seen.
    seeing: Option<(String, Task<()>)>,
    asked: Option<Asked>,
    asking: bool,
    menu: Entity<Menu>,
    drawn: Drawn,
    clicked_link: Option<String>,
    /// How far left the column's right edge is, and for which page.
    given: Motion,
    room: Option<Room>,
    height: f32,
    held: Option<Held>,
    /// Nothing moves after the frame being drawn.
    settled: Cell<bool>,
    scroll: ScrollHandle,
    list_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl CommentView {
    pub fn new(
        page: FocusHandle,
        rows: ListState,
        stands: Stands,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let desk = comment_desk::desk(cx);
        let this = cx.entity().downgrade();
        let menu = cx.new(|cx| {
            Menu::new("thread-more", "More", cx).danger(
                "delete-thread",
                "Delete thread…",
                move |_, cx| {
                    this.update(cx, |this, cx| this.ask_delete(cx)).ok();
                },
            )
        });
        // Closed, it gives the keys back to the page.
        let mut subscriptions = vec![cx.observe_in(&menu, window, |this, menu, window, cx| {
            let menu = menu.read(cx);
            if !menu.is_open() && menu.focus_handle(cx).is_focused(window) {
                window.focus(&this.page, cx);
            }
        })];
        subscriptions.extend(
            desk.as_ref()
                .map(|desk| cx.observe(desk, |this, _, cx| this.refresh(cx))),
        );
        Self {
            desk,
            page,
            rows,
            stands,
            place: None,
            doc: None,
            kept: None,
            looked: Arc::default(),
            looking: None,
            open: None,
            side: None,
            sighted: false,
            bringing: false,
            last: None,
            offered: None,
            typed: None,
            written: None,
            list: false,
            writing: false,
            tab: Tab::Note,
            listed: None,
            resolved_shown: false,
            row: None,
            whole: HashSet::new(),
            seeing: None,
            asked: None,
            asking: false,
            menu,
            drawn: Drawn::default(),
            clicked_link: None,
            given: Motion::settled(0.),
            room: None,
            height: 0.,
            held: None,
            settled: Cell::new(true),
            scroll: ScrollHandle::new(),
            list_scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// The page now shows `doc`, the note at `place`; none for what is not commented.
    pub fn show(&mut self, shown: Option<(Place, Arc<Document>)>, cx: &mut Context<Self>) {
        let shown = shown.filter(|_| self.desk.is_some());
        let (place, doc) = shown.unzip();
        let same = place.as_ref().map(|p| &p.note) == self.place.as_ref().map(|p| &p.note);
        if !same {
            self.keep(cx);
            self.open = None;
            self.last = None;
            self.listed = None;
            self.list = false;
            self.tab = Tab::Note;
            self.row = None;
            self.whole.clear();
            self.seeing = None;
            self.held = None;
            self.room = None;
            self.looked = Arc::default();
            self.stands.clear();
            if let (Some(desk), Some(place)) = (&self.desk, &place) {
                desk.update(cx, |desk, _| desk.follow(&place.note));
            }
        }
        self.place = place;
        // Until the passages are looked for again, they stay where what changed leaves them.
        if let (Some(was), Some(now)) = (&self.doc, &doc)
            && same
            && !Arc::ptr_eq(was, now)
            && was.source != now.source
        {
            let kept = Kept::between(&was.source, &now.source);
            let at = self.looked.at.iter();
            let at = at.filter_map(|(id, at)| Some((id.clone(), kept.of(at)?)));
            self.looked = Arc::new(Looked {
                reading: self.looked.reading.clone(),
                at: at.collect(),
                said: self.looked.said.clone(),
            });
        }
        self.doc = doc;
        self.refresh(cx);
    }

    /// The comments were read again: what changed is looked for.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.kept = match (&self.desk, &self.place) {
            (Some(desk), Some(place)) => desk.read(cx).of(&place.note),
            _ => None,
        };
        self.look(cx);
        self.see_later(cx);
        cx.notify();
    }

    /// Looks for the passages, and parses the messages, off the main thread.
    fn look(&mut self, cx: &mut Context<Self>) {
        let (Some(doc), Some(kept)) = (self.doc.clone(), self.kept.clone()) else {
            self.looking = None;
            return;
        };
        let before = self.looked.clone();
        let (now, of) = (doc.clone(), kept.clone());
        let work = cx.background_executor().spawn(async move {
            let known = before.reading.as_ref();
            let known = known.filter(|(was, _)| was.source == now.source);
            let reading = match known {
                Some((_, reading)) => reading.clone(),
                None => Arc::new(Reading::of(&now.source)),
            };
            let threads = of.threads.iter();
            let at = threads
                .filter_map(|thread| Some((thread.id.clone(), reading.find(&thread.passage)?)));
            let at = at.collect();
            let texts = of.threads.iter().flat_map(|thread| &thread.messages);
            let said = texts.map(|message| {
                let text = &message.text;
                let said = before.said.get(text).cloned().unwrap_or_else(|| {
                    Arc::new(Said {
                        blocks: message::read(text),
                        line: message::first_line(text),
                    })
                });
                (text.clone(), said)
            });
            Looked {
                said: said.collect(),
                reading: Some((now, reading)),
                at,
            }
        });
        self.looking = Some(cx.spawn(async move |this, cx| {
            let looked = work.await;
            this.update(cx, |this, cx| this.found(looked, cx)).ok();
        }));
    }

    fn found(&mut self, looked: Looked, cx: &mut Context<Self>) {
        self.looked = Arc::new(looked);
        let mut wanted = Wanted::default();
        for said in self.looked.said.values() {
            wanted.code.extend(Wanted::of(&said.blocks).code);
        }
        self.drawn
            .fill(wanted, &[], |this: &mut Self| &mut this.drawn, cx);
        // Its passage gone from the note, an open thread is in the list alone.
        if self.typed.is_none()
            && let Some(id) = self.open.clone()
            && id != NEW
            && !self.looked.at.contains_key(&id)
        {
            self.close(cx);
            if self.thread(&id).is_some() {
                let gone = Toast::success("The passage is no longer in the note");
                toast(gone.detail("Its thread stays in the list of comments."), cx);
            }
        }
        cx.notify();
    }

    // What is known.

    fn threads(&self) -> &[Thread] {
        self.kept.as_ref().map_or(&[], |kept| &kept.threads)
    }

    fn thread(&self, id: &str) -> Option<&Thread> {
        self.threads().iter().find(|thread| thread.id == id)
    }

    /// Whether the note shown may be commented.
    pub fn is_on(&self) -> bool {
        self.place.is_some()
    }

    pub fn is_typing(&self) -> bool {
        self.typed.is_some()
    }

    /// The note is being written (`on`), or read again. What was typed in a thread is kept.
    pub fn set_writing(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.writing == on {
            return;
        }
        self.writing = on;
        if on {
            self.keep(cx);
            self.menu.update(cx, |menu, cx| menu.close(cx));
        }
        cx.notify();
    }

    /// The thread the keys act on.
    fn current(&self) -> Option<&String> {
        self.open.as_ref().or(self.listed.as_ref())
    }

    /// What of the key context the comments add to the page's.
    pub fn context(&self) -> &'static str {
        match (self.is_on(), self.current().is_some(), self.list) {
            (false, ..) => "",
            (true, false, false) => " Commented",
            (true, true, false) => " Commented Thread",
            (true, false, true) => " Commented CommentList",
            (true, true, true) => " Commented Thread CommentList",
        }
    }

    pub fn drafts(&self) -> usize {
        let messages = self.threads().iter().flat_map(|thread| &thread.messages);
        messages.filter(|message| message.sent.is_none()).count()
    }

    /// How many messages not seen yet the open threads have.
    pub fn unseen(&self) -> usize {
        self.threads().iter().map(calling).sum()
    }

    /// Where the comment being written is, in the note as it is now.
    fn new_at(&self) -> Option<Range<usize>> {
        let typed = self.typed.as_ref().and_then(|typed| typed.on.as_ref());
        let written = || {
            self.written
                .as_ref()
                .and_then(|written| written.on.as_ref())
        };
        let (was, at) = typed.or_else(written)?;
        let doc = self.doc.as_ref()?;
        match Arc::ptr_eq(was, doc) {
            true => Some(at.clone()),
            false => Kept::between(&was.source, &doc.source).of(at),
        }
    }

    fn at(&self, thread: &str) -> Option<Range<usize>> {
        match thread {
            NEW => self.new_at(),
            SELECTED => self.offered.clone(),
            id => self.looked.at.get(id).cloned(),
        }
    }

    /// The threads marked in the page, from its top: not the resolved ones, but the one open.
    fn in_page(&self) -> Vec<(String, Range<usize>)> {
        let shown = self
            .threads()
            .iter()
            .filter(|thread| !thread.is_resolved() || self.open.as_ref() == Some(&thread.id));
        let mut shown: Vec<_> = shown
            .filter_map(|thread| Some((thread.id.clone(), self.at(&thread.id)?)))
            .collect();
        shown.extend(self.new_at().map(|at| (NEW.to_string(), at)));
        shown.sort_by_key(|(_, at)| (at.start, at.end));
        shown
    }

    /// The marks of the page's block written at `block`.
    pub fn marks(&self, block: &Range<usize>) -> Vec<Marked> {
        let shown = self.in_page().into_iter();
        shown
            .filter(|(_, at)| at.start < block.end && block.start < at.end)
            .map(|(thread, at)| Marked {
                open: self.open.as_ref() == Some(&thread),
                thread,
                at,
            })
            .collect()
    }

    /// How many threads start in the block written at `block`, for assistive technology.
    pub fn count_in(&self, block: &Range<usize>) -> usize {
        let shown = self.in_page();
        let starts = shown.iter().filter(|(_, at)| block.contains(&at.start));
        starts.count()
    }

    /// The top-level block the passage of `thread` ends in, or starts in.
    fn block_of(&self, thread: &str, end: bool) -> Option<usize> {
        let (at, doc) = (self.at(thread)?, self.doc.as_ref()?);
        let place = match end {
            true => at.end.saturating_sub(1).max(at.start),
            false => at.start,
        };
        let after = doc.spans.partition_point(|span| span.start <= place);
        Some(after.saturating_sub(1))
    }

    // Where it stands.

    /// Makes room in a page as large as `page` was last drawn: what is left out on its right.
    pub fn lay_out(
        &mut self,
        page: Size<Pixels>,
        column: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Pixels {
        if !self.is_on() || page.width <= px(0.) {
            self.room = None;
            return px(0.);
        }
        let room = Room {
            wide: f32::from(page.width),
            column,
        };
        let height = f32::from(page.height);
        // A passage in sight stays so with its thread, wherever a resize leaves it.
        if self
            .room
            .is_some_and(|was| was != room || self.height != height)
        {
            self.bringing |= self.open.is_some() && self.sighted;
        }
        self.height = height;
        let target = if self.list { room.for_list() } else { 0. };
        let (now, still) = (cx.background_executor().now(), cx.reduce_motion());
        // Resized, it is there at once: only what the user does slides.
        if self.room != Some(room) {
            self.given = Motion::settled(target);
        } else if self.given.target() != target {
            if self.held.is_none()
                && let Some(last) = self.open.clone().or_else(|| self.last.clone())
                && let Some(y) = self.seen(&last)
            {
                self.held = Some(Held {
                    thread: last,
                    y: Motion::settled(y),
                });
            }
            self.given.animate(target, PANEL, now, still);
        }
        self.room = Some(room);
        let mut running = self.given.is_running(now);
        if let Some(held) = &self.held {
            running |= held.y.is_running(now);
            self.stands.hold(&held.thread, px(held.y.value(now)));
        }
        if running {
            window.request_animation_frame();
        }
        self.settled.set(!running);
        px(room.taken(self.given.value(now)))
    }

    /// The user scrolls: no passage is held.
    pub fn let_go(&mut self) {
        self.held = None;
        self.bringing = false;
        self.stands.let_go();
    }

    /// Where the passage of `thread` is in the window: above or below all of it when its row is
    /// not laid out.
    fn y_of(&self, thread: &str) -> Option<Pixels> {
        let stand = self.stands.of(thread);
        let row = match &stand {
            Some(stand) => stand.row,
            None => self.block_of(thread, false)?,
        };
        if row < self.rows.logical_scroll_top().item_ix {
            return Some(px(-1e6));
        }
        match (self.rows.bounds_for_item(row), stand) {
            (Some(bounds), Some(stand)) => Some(bounds.top() + stand.down),
            (Some(bounds), None) => Some(bounds.top()),
            (None, _) => Some(px(1e6)),
        }
    }

    /// Where the passage of `thread` is from the page's top, when it is in sight.
    fn seen(&self, thread: &str) -> Option<f32> {
        self.stands.of(thread)?;
        let y = f32::from(self.y_of(thread)? - self.rows.viewport_bounds().top());
        (y > -4. && y < self.height - 10.).then_some(y)
    }

    /// Where the passage of `thread` ends in the window, as [`Self::y_of`] says where it starts, and
    /// how far from the page's left edge it is.
    fn end_of(&self, thread: &str) -> Option<(Pixels, Pixels)> {
        let stand = || self.stands.of(thread).map(|stand| stand.row);
        let first = self.block_of(thread, false).or_else(stand)?;
        let last = self.block_of(thread, true).or_else(stand)?;
        let cover = |row: usize| self.stands.cover(thread, row);
        let left = (first..=last).filter_map(|row| Some(cover(row)?.left));
        let left = left.reduce(|a, b| a.min(b)).unwrap_or_default();
        if last < self.rows.logical_scroll_top().item_ix {
            return Some((px(-1e6), left));
        }
        let bottom = match (self.rows.bounds_for_item(last), cover(last)) {
            (Some(row), Some(cover)) => row.top() + cover.bottom,
            (Some(row), None) => row.bottom(),
            (None, _) => px(1e6),
        };
        Some((bottom, left))
    }

    /// Where the passage of `thread` is in the page, for its thread to be over the text.
    fn around(&self, thread: &str) -> Option<Around> {
        let page = self.rows.viewport_bounds().top();
        let top = self.y_of(thread)?;
        let (bottom, _) = self.end_of(thread)?;
        Some(Around {
            high: self.height,
            top: f32::from(top - page),
            bottom: f32::from(bottom.max(top) - page),
            line: match self.stands.of(thread) {
                Some(stand) => stand.line.into(),
                None => f32::from(bottom.max(top) - top),
            },
        })
    }

    /// How far down the page can still scroll, as far as it was laid out.
    fn rest(&self) -> f32 {
        let last = self.rows.item_count().checked_sub(1);
        let last = last.and_then(|last| self.rows.bounds_for_item(last));
        last.map_or(f32::MAX, |last| {
            f32::from(last.bottom() - self.rows.viewport_bounds().bottom())
        })
    }

    /// Brings the passage of `thread` in sight; one in sight stays where it is, but for what its
    /// thread needs to be seen with it.
    fn bring(&mut self, thread: &str, cx: &mut Context<Self>) {
        let Some(block) = self.block_of(thread, false) else {
            return;
        };
        cx.emit(CommentEvent::Reveal(block));
        if !self.keep_seen(thread, None, cx) {
            self.jump(thread, block);
            // How high it is is not known yet.
            self.bringing = true;
        }
    }

    /// Keeps the passage of `thread` where it is, or as near as its thread, `tall` high, has the room
    /// it needs: over the text, once it is measured. False when it is not in sight.
    fn keep_seen(&mut self, thread: &str, tall: Option<&Tall>, cx: &mut Context<Self>) -> bool {
        let Some(y) = self.seen(thread) else {
            return false;
        };
        let to = match (self.is_beside(), self.around(thread), tall) {
            (false, Some(around), Some(tall)) => {
                let to = around.brought(tall, self.rest());
                self.side = Some(around.at(to).side(self.side, tall));
                to
            }
            (false, ..) => {
                self.bringing = true;
                y
            }
            // Beside it, its first line is enough.
            _ => y.min(self.height - 32.).max(0.),
        };
        let mut held = Motion::settled(y);
        if (to - y).abs() >= 0.5 {
            let (now, still) = (cx.background_executor().now(), cx.reduce_motion());
            held.animate(to, PANEL, now, still);
        }
        self.held = Some(Held {
            thread: thread.to_string(),
            y: held,
        });
        true
    }

    /// Shows the passage of `thread`, which starts in the block `block`, a third down the page.
    fn jump(&mut self, thread: &str, block: usize) {
        self.rows.scroll_to(ListOffset {
            item_ix: block,
            offset_in_item: px(0.),
        });
        self.held = Some(Held {
            thread: thread.to_string(),
            y: Motion::settled(self.height * 0.3),
        });
    }

    /// Does what waited for the page to be laid out: the passage of the open thread seen with it.
    fn bring_laid_out(&mut self, open: &str, tall: &Tall, cx: &mut Context<Self>) {
        if !self.keep_seen(open, Some(tall), cx) {
            let Some(block) = self.block_of(open, false) else {
                return;
            };
            self.jump(open, block);
        }
        // The page is being drawn: it is to be again.
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            this.update(cx, |_, cx| cx.notify()).ok();
        });
    }

    fn is_beside(&self) -> bool {
        self.room.is_some_and(|room| room.is_beside())
    }

    /// Whether `x`, from the page's left edge, is beside the column of text.
    pub fn is_out_of_column(&self, x: Pixels) -> bool {
        self.room.is_some_and(|room| {
            let edge = room.edge() - self.given.target();
            let x = f32::from(x);
            x > edge || x < edge - room.column.min(edge)
        })
    }

    // What is done.

    /// Opens `thread`: beside its passage, or in the list when it has none or is resolved.
    pub fn go_to(&mut self, thread: &str, cx: &mut Context<Self>) {
        if self.current().is_none_or(|open| open != thread) {
            self.keep(cx);
        }
        let Some(kept) = self.thread(thread) else {
            return;
        };
        let in_page = !kept.is_resolved() && self.looked.at.contains_key(thread);
        if in_page {
            self.open = Some(thread.to_string());
            self.side = None;
            self.listed = None;
            self.list = false;
            self.bring(thread, cx);
        } else {
            self.resolved_shown |= kept.is_resolved();
            self.open = None;
            self.listed = Some(thread.to_string());
            self.list = true;
            self.tab = Tab::Note;
        }
        self.scroll = ScrollHandle::new();
        self.see_later(cx);
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.keep(cx);
        self.last = self.open.take().or(self.last.take());
        self.listed = None;
        self.seeing = None;
        self.menu.update(cx, |menu, cx| menu.close(cx));
        cx.notify();
    }

    /// The cross of a card: what is typed in it is kept as a draft, and the page has the keys back.
    fn cross(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.is_typing();
        self.close(cx);
        if typing {
            window.focus(&self.page, cx);
        }
    }

    /// Leaves the thread open, if any, when the page is clicked beside its text.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        if self.open.is_some() {
            self.close(cx);
        }
    }

    /// `Esc` in the page: the menu, the thread, then the list. False when there is none.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.read(cx).is_open() {
            self.menu.update(cx, |menu, cx| menu.close(cx));
            window.focus(&self.page, cx);
        } else if self.current().is_some() {
            self.close(cx);
        } else if self.list {
            self.list = false;
            cx.notify();
        } else {
            return false;
        }
        true
    }

    /// Writes a comment on `passage` of the page.
    pub fn comment(
        &mut self,
        passage: &selection::Passage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc.clone().filter(|_| self.is_on()) else {
            return;
        };
        self.keep(cx);
        self.list = false;
        self.listed = None;
        self.open = Some(NEW.to_string());
        self.side = None;
        self.typing(
            NEW.to_string(),
            Some((doc, passage.source.clone())),
            None,
            window,
            cx,
        );
        self.stands.rename(SELECTED, NEW);
        self.bring(NEW, cx);
    }

    /// Answers in the open thread, or goes on with the draft it has: one alone.
    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current().cloned() else {
            return;
        };
        if self.typed.is_some() {
            return;
        }
        let Some(thread) = self.thread(&id).filter(|thread| !thread.is_resolved()) else {
            return;
        };
        let draft = thread.messages.iter().find(|m| m.sent.is_none());
        let draft = draft.map(|draft| (draft.id.clone(), draft.text.clone()));
        self.typing(id.clone(), None, draft, window, cx);
        if self.open.as_ref() == Some(&id) {
            self.side = None;
            self.keep_seen(&id, None, cx);
        }
    }

    fn typing(
        &mut self,
        thread: String,
        on: Option<(Arc<Document>, Range<usize>)>,
        draft: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = self.place.as_ref().and_then(|place| place.note.parent());
        let folder = folder.unwrap_or(Path::new(".")).to_path_buf();
        let links = Rc::new(Links::new(folder, Vec::new()));
        let (draft, text) = draft.unzip();
        let text = text.unwrap_or_default();
        let field = cx.new(|cx| LiveBlock::new(text, Caret::End, links, window, cx).at_most(MOST));
        let events = cx.subscribe_in(
            &field,
            window,
            |this, _, event: &LiveEvent, _, cx| match event {
                LiveEvent::Change => cx.notify(),
                LiveEvent::Blur => this.keep(cx),
                LiveEvent::Follow(link) => cx.emit(CommentEvent::Follow(link.clone())),
                LiveEvent::Leave(_)
                | LiveEvent::Break(_)
                | LiveEvent::Join
                | LiveEvent::SelectNote
                | LiveEvent::Note(_)
                | LiveEvent::NothingToUndo => {}
            },
        );
        let focus = field.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        let messages = self.thread(&thread).into_iter();
        let shown = messages.flat_map(|thread| &thread.messages);
        let shown = shown.map(|message| message.id.clone()).collect();
        self.typed = Some(Typed {
            thread,
            on,
            draft,
            field,
            shown,
            _events: events,
        });
        cx.notify();
    }

    /// What is typed is kept as a draft; nothing typed, there is none.
    pub fn keep(&mut self, cx: &mut Context<Self>) {
        self.keep_then(cx, |_, _, _| {});
    }

    /// [`Self::keep`], then does `then` with the draft, once it is on the disk.
    fn keep_then(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<Made>, &mut Context<Self>) + 'static,
    ) {
        let Some(typed) = self.typed.take() else {
            return then(self, None, cx);
        };
        let (Some(desk), Some(place)) = (self.desk.clone(), self.place.clone()) else {
            return;
        };
        let text = typed.field.read(cx).value().trim().to_string();
        let Typed {
            thread, on, draft, ..
        } = typed;
        if text.is_empty() {
            if thread == NEW && self.open.as_deref() == Some(NEW) {
                self.open = None;
            }
            // A thread of this draft alone goes with it.
            let alone = self.thread(&thread).is_some_and(|t| t.messages.len() == 1);
            if let Some(draft) = draft {
                if alone && self.open.as_ref() == Some(&thread) {
                    self.open = None;
                }
                let gone = desk.update(cx, |desk, cx| desk.discard(&place.note, draft, cx));
                self.told(gone, "The draft is not deleted", cx);
            }
            cx.notify();
            return then(self, None, cx);
        }
        let by = config::author(cx);
        let note = place.note.clone();
        let made = {
            let (thread, on, draft, text) =
                (thread.clone(), on.clone(), draft.clone(), text.clone());
            desk.update(cx, |desk, cx| match (on, draft) {
                (Some((doc, at)), _) => {
                    let made = desk.comment(&note, On::Written(doc, at), by, text, cx);
                    cx.background_executor().spawn(async move {
                        let made = made.await?;
                        Ok::<_, std::io::Error>(Made {
                            thread: made.thread,
                            draft: made.message,
                        })
                    })
                }
                (None, draft) => {
                    let made = match draft {
                        Some(draft) => desk.rewrite(&note, draft, text, cx),
                        None => desk.answer(&note, thread.clone(), by, text, cx),
                    };
                    cx.background_executor().spawn(async move {
                        let draft = made.await?;
                        Ok::<_, std::io::Error>(Made { thread, draft })
                    })
                }
            })
        };
        self.written = Some(Written {
            thread: thread.clone(),
            on,
            draft,
            text: text.clone(),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let made: std::io::Result<Made> = made.await;
            this.update(cx, |this, cx| {
                // Where it was written, it stays until it is looked for.
                let at = this.new_at().filter(|_| thread == NEW);
                let own = |written: &Written| written.thread == thread && written.text == text;
                if this.written.as_ref().is_some_and(own) {
                    this.written = None;
                }
                match made {
                    Ok(made) => {
                        // The new thread takes the place it was written in.
                        if thread == NEW && this.open.as_deref() == Some(NEW) {
                            this.open = Some(made.thread.clone());
                            this.settle(&made.thread, at);
                            if let Some(held) = this.held.as_mut().filter(|h| h.thread == NEW) {
                                held.thread = made.thread.clone();
                            }
                        }
                        then(this, Some(made), cx);
                    }
                    Err(error) => {
                        if thread == NEW && this.open.as_deref() == Some(NEW) {
                            this.open = None;
                        }
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        let why = format!("{error}. Your text is in the clipboard.");
                        toast(Toast::failure("The comment is not kept").detail(why), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The comment just written is the thread `id` from now on, its passage `at` the same place.
    fn settle(&mut self, id: &str, at: Option<Range<usize>>) {
        let Some(at) = at.filter(|_| !self.looked.at.contains_key(id)) else {
            return;
        };
        let mut all = self.looked.at.clone();
        all.insert(id.to_string(), at);
        self.looked = Arc::new(Looked {
            reading: self.looked.reading.clone(),
            at: all,
            said: self.looked.said.clone(),
        });
        self.stands.rename(NEW, id);
    }

    /// Says why what `done` does could not be: `not`.
    fn told<T: 'static>(
        &self,
        done: Task<std::io::Result<T>>,
        not: &'static str,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            if let Err(error) = done.await {
                this.update(cx, |_, cx| {
                    toast(Toast::failure(not).detail(error.to_string()), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Sends the draft `one`, or all the note's, what is being typed too.
    fn send(&mut self, one: Option<String>, cx: &mut Context<Self>) {
        let place = self.place.clone();
        self.keep_then(cx, move |this, _, cx| this.send_kept(place, one, cx));
    }

    /// `place` is where it was asked: another note may be shown once the draft is on the disk.
    fn send_kept(&mut self, place: Option<Place>, one: Option<String>, cx: &mut Context<Self>) {
        let (Some(desk), Some(place)) = (self.desk.clone(), place) else {
            return;
        };
        let by = config::author(cx);
        let sent = desk.update(cx, |desk, cx| desk.send(place, one, by, cx));
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            this.update(cx, |_, cx| match sent {
                Ok(sent) if sent.is_empty() => {}
                Ok(sent) => {
                    let sent = plural(sent.len(), "comment");
                    toast(Toast::success(format!("{sent} sent")), cx)
                }
                Err(error) => {
                    let failed = Toast::failure("Nothing is sent");
                    toast(failed.detail(error.to_string()), cx)
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn send_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_typing() {
            window.focus(&self.page, cx);
        }
        self.send(None, cx);
    }

    /// Sends what is being typed, alone; nothing typed, the field stays.
    fn send_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.typed.as_ref();
        if typed.is_none_or(|typed| typed.field.read(cx).value().trim().is_empty()) {
            return;
        }
        let place = self.place.clone();
        // Before the keys leave the field, which would keep it by itself.
        self.keep_then(cx, move |this, made, cx| {
            if let Some(made) = made {
                this.send_kept(place, Some(made.draft), cx);
            }
        });
        window.focus(&self.page, cx);
    }

    fn keep_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        window.focus(&self.page, cx);
    }

    fn undraft(&mut self, message: &str, cx: &mut Context<Self>) {
        let (Some(desk), Some(place)) = (self.desk.clone(), self.place.clone()) else {
            return;
        };
        let holds = |thread: &&Thread| thread.messages.iter().any(|m| m.id == message);
        let Some(thread) = self.threads().iter().find(holds).cloned() else {
            return;
        };
        let text = thread.messages.iter().find(|m| m.id == message);
        let text = text.map(|m| m.text.clone()).unwrap_or_default();
        let alone = thread.messages.len() == 1;
        if alone {
            self.close(cx);
        }
        let gone = desk.update(cx, |desk, cx| {
            desk.discard(&place.note, message.to_string(), cx)
        });
        self.told(gone, "The draft is not deleted", cx);
        let this = cx.entity().downgrade();
        let undo = move |_: &mut Window, cx: &mut App| {
            let (desk, note, thread, text) = (
                desk.clone(),
                place.note.clone(),
                thread.clone(),
                text.clone(),
            );
            this.update(cx, |this, cx| {
                let by = config::author(cx);
                match alone {
                    true => {
                        let on = On::Passage(thread.passage);
                        let back =
                            desk.update(cx, |desk, cx| desk.comment(&note, on, by, text, cx));
                        this.told(back, "The draft is not back", cx);
                    }
                    false => {
                        let back =
                            desk.update(cx, |desk, cx| desk.answer(&note, thread.id, by, text, cx));
                        this.told(back, "The draft is not back", cx);
                    }
                }
            })
            .ok();
        };
        toast(Toast::success("Draft deleted").action("Undo", undo), cx);
    }

    /// Resolves `thread`, or opens it again, at once: what is not sent stays so.
    fn resolve(&mut self, thread: &str, resolved: bool, cx: &mut Context<Self>) {
        let (Some(desk), Some(place)) = (self.desk.clone(), self.place.clone()) else {
            return;
        };
        self.keep(cx);
        let id = thread.to_string();
        let kept = self.thread(thread);
        let draft = kept.is_some_and(|t| t.messages.iter().any(|m| m.sent.is_none()));
        if resolved {
            self.close(cx);
        }
        let by = config::author(cx);
        let done = desk.update(cx, |desk, cx| {
            desk.resolve(place, id.clone(), resolved, by, cx)
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| match done {
                Ok(_) if !resolved => {
                    // Its thread as just read, no more resolved.
                    this.refresh(cx);
                    this.go_to(&id, cx);
                }
                Ok(_) => {
                    let again = cx.entity().downgrade();
                    let mut said = Toast::success("Thread resolved");
                    if draft {
                        said = said.detail("Its draft is still to be sent.");
                    }
                    let said = said.action("Open again", move |_, cx| {
                        again
                            .update(cx, |this, cx| this.resolve(&id, false, cx))
                            .ok();
                    });
                    toast(said, cx);
                }
                Err(error) => {
                    let failed = Toast::failure("The thread is left as it was");
                    toast(failed.detail(error.to_string()), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks before the open thread is deleted.
    fn ask_delete(&mut self, cx: &mut Context<Self>) {
        let id = self.current().cloned();
        let Some(thread) = id.and_then(|id| self.thread(&id)) else {
            return;
        };
        let sent = thread.messages.iter().filter(|m| m.sent.is_some()).count();
        self.asked = Some(Asked::Thread {
            id: thread.id.clone(),
            words: cut(&thread.passage.words, 48),
            sent,
            draft: thread.messages.len() > sent,
        });
        self.asking = true;
        cx.notify();
    }

    fn delete_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = false;
        window.focus(&self.page, cx);
        cx.notify();
        let (Some(desk), Some(asked)) = (self.desk.clone(), self.asked.clone()) else {
            return;
        };
        let (done, said) = match asked {
            Asked::Thread { id, .. } => {
                let Some(place) = self.place.clone() else {
                    return;
                };
                self.typed = None;
                self.close(cx);
                let done = desk.update(cx, |desk, cx| desk.delete(&place.note, id, cx));
                (done, "Thread deleted")
            }
            Asked::Note { note, .. } => {
                let done = desk.update(cx, |desk, cx| desk.forget(&note, cx));
                (done, "Comments deleted")
            }
        };
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |_, cx| {
                toast(
                    match done {
                        Ok(()) => Toast::success(said),
                        Err(error) => {
                            Toast::failure("Nothing is deleted").detail(error.to_string())
                        }
                    },
                    cx,
                )
            })
            .ok();
        })
        .detach();
    }

    /// The dialog that asks before a thread is deleted, or the comments of a note gone.
    pub fn dialog(&self, cx: &Context<Self>) -> Option<Confirm> {
        let (question, sentence, action) = match self.asked.as_ref()? {
            Asked::Thread {
                words, sent, draft, ..
            } => {
                let draft = if *draft { " and your draft" } else { "" };
                (
                    format!("Delete the thread on “{words}”?"),
                    format!(
                        "Its {}{draft} are deleted for good, the answers of others too. The note itself is not touched.",
                        plural(*sent, "message")
                    ),
                    "Delete thread",
                )
            }
            Asked::Note { note, threads } => (
                format!("Delete the comments of {}?", name_of(note)),
                format!(
                    "{} deleted for good. No file is touched.",
                    match threads {
                        1 => "1 thread is".to_string(),
                        many => format!("{many} threads are"),
                    }
                ),
                "Delete comments",
            ),
        };
        let (confirmed, cancelled) = (cx.entity().downgrade(), cx.entity().downgrade());
        Some(
            Confirm::new("delete-comments", question)
                .sentence(sentence)
                .action(action)
                .open(self.asking)
                .on_confirm(move |window, cx| {
                    confirmed
                        .update(cx, |this, cx| this.delete_asked(window, cx))
                        .ok();
                })
                .on_cancel(move |window, cx| {
                    cancelled
                        .update(cx, |this, cx| {
                            this.asking = false;
                            window.focus(&this.page, cx);
                            cx.notify();
                        })
                        .ok();
                }),
        )
    }

    /// What the open thread shows is seen once it was shown long enough.
    fn see_later(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current().cloned() else {
            self.seeing = None;
            return;
        };
        if self.unseen_shown(&id).is_empty() {
            self.seeing = None;
            return;
        }
        if self
            .seeing
            .as_ref()
            .is_some_and(|(thread, _)| *thread == id)
        {
            return;
        }
        let thread = id.clone();
        let wait = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEEN).await;
            this.update(cx, |this, cx| {
                let seen = this.unseen_shown(&id);
                if let (Some(desk), Some(place)) = (&this.desk, &this.place) {
                    desk.update(cx, |desk, cx| desk.see(&place.note, seen, cx));
                }
                // This very task: it ends by itself.
                if let Some((_, own)) = this.seeing.take() {
                    own.detach();
                }
            })
            .ok();
        });
        self.seeing = Some((thread, wait));
    }

    /// The messages of `thread` not seen yet, but for those that wait under what is typed.
    fn unseen_shown(&self, thread: &str) -> Vec<String> {
        let messages = self.thread(thread).into_iter();
        let messages = messages.flat_map(|thread| &thread.messages);
        messages
            .filter(|message| is_new(message) && !self.waits(thread, message))
            .map(|message| message.id.clone())
            .collect()
    }

    /// Whether `message` came while its thread is being answered: it waits to be shown.
    fn waits(&self, thread: &str, message: &Message) -> bool {
        let typed = self.typed.as_ref();
        let typed = typed.filter(|typed| typed.thread == thread);
        typed.is_some_and(|typed| !typed.shown.contains(&message.id) && message.sent.is_some())
    }

    /// How many answers wait in `thread`.
    fn waiting_in(&self, thread: &str) -> usize {
        let messages = self.thread(thread).into_iter();
        let messages = messages.flat_map(|thread| &thread.messages);
        messages.filter(|m| self.waits(thread, m)).count()
    }

    fn show_waiting(&mut self, cx: &mut Context<Self>) {
        let Some(typed) = &self.typed else {
            return;
        };
        let messages = self.thread(&typed.thread).into_iter();
        let messages = messages.flat_map(|thread| &thread.messages);
        let shown = messages.map(|message| message.id.clone()).collect();
        if let Some(typed) = &mut self.typed {
            typed.shown = shown;
        }
        self.side = None;
        self.see_later(cx);
        cx.notify();
    }

    /// The next thread of the page, or the one before, round the end. False when there is none.
    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let shown = self.in_page().into_iter().map(|(thread, _)| thread);
        let shown: Vec<String> = shown.filter(|thread| thread != NEW).collect();
        if shown.is_empty() {
            return false;
        }
        let count = shown.len();
        let open = shown.iter().position(|id| self.open.as_ref() == Some(id));
        let next = match (open, forward) {
            (Some(ix), true) => (ix + 1) % count,
            (Some(ix), false) => (ix + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        self.go_to(&shown[next], cx);
        true
    }

    pub fn toggle_list(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        self.list = !self.list;
        self.row = None;
        // Which notes are no more there is told by nothing else.
        if let Some(desk) = self.desk.as_ref().filter(|_| self.list) {
            desk.update(cx, |desk, _| desk.read_all());
        }
        cx.notify();
    }

    /// `Enter`: opens the row the keys are on, else answers in the thread open.
    pub fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.row.filter(|_| self.list && self.tab == Tab::Note);
        match row.and_then(|row| self.listing().into_iter().nth(row)) {
            Some(thread) if self.listed.as_ref() != Some(&thread) => self.go_to(&thread, cx),
            _ => self.answer(window, cx),
        }
    }

    pub fn move_row(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.listing().len();
        if count == 0 || self.tab != Tab::Note {
            return;
        }
        let row = match (self.row, down) {
            (None, _) => 0,
            (Some(row), true) => (row + 1).min(count - 1),
            (Some(row), false) => row.saturating_sub(1),
        };
        self.row = Some(row);
        cx.notify();
    }

    pub fn resolve_open(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current().cloned() else {
            return;
        };
        let Some(thread) = self.thread(&id) else {
            return;
        };
        if thread.messages.iter().any(|m| m.sent.is_some()) {
            let resolved = !thread.is_resolved();
            self.resolve(&id, resolved, cx);
        }
    }

    pub fn delete_open(&mut self, cx: &mut Context<Self>) {
        self.ask_delete(cx);
    }

    // The list.

    /// The threads of the list's three parts: open, passage gone, resolved.
    fn parts(&self) -> [Vec<&Thread>; 3] {
        let mut parts = [Vec::new(), Vec::new(), Vec::new()];
        for thread in self.threads() {
            let found = self.looked.at.contains_key(&thread.id) || self.looked.reading.is_none();
            let part = match (thread.is_resolved(), found) {
                (true, _) => 2,
                (false, true) => 0,
                (false, false) => 1,
            };
            parts[part].push(thread);
        }
        parts[0].sort_by_key(|thread| self.looked.at.get(&thread.id).map(|at| at.start));
        parts
    }

    /// The threads of the rows shown, from the top.
    fn listing(&self) -> Vec<String> {
        let [open, gone, resolved] = self.parts();
        let resolved = resolved.into_iter().filter(|_| self.resolved_shown);
        let rows = open.into_iter().chain(gone).chain(resolved);
        rows.map(|thread| thread.id.clone()).collect()
    }

    /// The list of the note's threads, and of the comments without a file, over the page's right.
    pub fn list_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.list || !self.is_on() {
            return None;
        }
        let p = palette(cx);
        let gone = self.desk.as_ref().map(|desk| desk.read(cx).gone().to_vec());
        let gone = gone.unwrap_or_default();
        let without: usize = gone.iter().map(|comments| comments.threads.len()).sum();
        let count = self.threads().len();
        let tab = |tab: Tab, id: &'static str, name: &'static str, count: usize| {
            let on = self.tab == tab;
            div()
                .id(id)
                .role(Role::Tab)
                .aria_selected(on)
                .aria_label(format!("{name}, {count}"))
                .h(px(36.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .border_b_2()
                .border_color(if on { p.acc } else { p.acc.opacity(0.) })
                .text_size(px(12.5))
                .text_color(if on { p.text } else { p.faint })
                .cursor_pointer()
                .child(name)
                .child(div().mono(11.).text_color(p.faint).child(count.to_string()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.tab = tab;
                    this.row = None;
                    cx.notify();
                }))
                .test_support()
        };
        let tabs = div()
            .flex_none()
            .h(px(44.))
            .px(px(6.))
            .flex()
            .items_end()
            .border_b_1()
            .border_color(p.line)
            .child(tab(Tab::Note, "comments-note", "This note", count))
            .child(tab(Tab::Gone, "comments-gone", "Without a file", without))
            .child(div().flex_1())
            .child(div().pb(px(8.)).child(
                Button::icon("close-comments", Icon::Close, "Close  Esc").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.close(cx);
                        this.list = false;
                        cx.notify();
                    },
                )),
            ));
        let body = match self.tab {
            Tab::Note => self.note_rows(window, cx),
            Tab::Gone => self.gone_rows(&gone, cx),
        };
        let drafts = self.drafts();
        let foot = (self.tab == Tab::Note && drafts > 0).then(|| {
            div()
                .flex_none()
                .p(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_t_1()
                .border_color(p.line)
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(p.faint)
                .child(div().flex_1().min_w_0().child(format!(
                    "{}, seen by you alone until sent",
                    plural(drafts, "draft")
                )))
                .child(
                    Button::primary(
                        "send-all-list",
                        format!("Send {}", plural(drafts, "comment")),
                    )
                    .tooltip("Ctrl-Shift-Enter")
                    .on_click(cx.listener(|this, _, window, cx| this.send_all(window, cx))),
                )
        });
        let panel = div()
            .id("comments-list")
            .role(Role::Complementary)
            .aria_label("Comments")
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(LIST))
            .max_w_full()
            .flex()
            .flex_col()
            .bg(p.card)
            .border_l_1()
            .border_color(p.line2)
            .ui_text()
            .text_color(p.text)
            .child(tabs)
            .child(
                div()
                    .id("comments-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(16.))
                    .children(body),
            )
            .children(foot)
            .test_support();
        Some(panel.into_any_element())
    }

    fn note_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        if let Some(place) = &self.place
            && let Some(why) = self.desk.as_ref().and_then(|desk| {
                let desk = desk.read(cx);
                desk.failed(&place.note).map(str::to_string)
            })
        {
            return vec![empty(&p, why)];
        }
        if self.threads().is_empty() {
            let none = "No comment on this note. Select a passage, then press c.";
            return vec![empty(&p, none)];
        }
        let parts = self.parts().map(|part| {
            let part = part.into_iter().cloned();
            part.collect::<Vec<Thread>>()
        });
        let mut out = Vec::new();
        let mut row = 0;
        let names = ["OPEN", "PASSAGE GONE", "RESOLVED"];
        for (ix, (threads, name)) in parts.into_iter().zip(names).enumerate() {
            if threads.is_empty() {
                continue;
            }
            let folds = ix == 2;
            let folded = folds && !self.resolved_shown;
            let head = div()
                .id(("comments-part", ix))
                .pt(px(12.))
                .pb(px(6.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .mono(11.)
                .medium()
                .text_color(p.faint)
                .when(folds, |d| {
                    let glyph = if folded {
                        Icon::Chevron
                    } else {
                        Icon::ChevronUp
                    };
                    d.role(Role::Button)
                        .aria_label("Resolved threads")
                        .aria_expanded(!folded)
                        .cursor_pointer()
                        .child(icon(glyph).size(px(12.)).text_color(p.faint))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.resolved_shown = !this.resolved_shown;
                            cx.notify();
                        }))
                })
                .child(format!("{name} {}", threads.len()))
                .test_support();
            out.push(head.into_any_element());
            if folded {
                continue;
            }
            for thread in threads {
                out.push(self.thread_row(&thread, row, ix == 1, cx));
                if self.listed.as_ref() == Some(&thread.id) {
                    let card = self.card(&thread.id, px(FIELD.1), false, window, cx);
                    out.push(div().mt(px(2.)).mb(px(8.)).child(card).into_any_element());
                }
                row += 1;
            }
        }
        out
    }

    /// Who wrote the last message of `thread`, and its text on one line.
    fn last_said(&self, thread: &Thread) -> (String, String) {
        let Some(last) = thread.messages.last() else {
            return Default::default();
        };
        let by = match last.by.origin {
            Origin::Window => "You".to_string(),
            Origin::CommandLine => last.by.name.clone(),
        };
        (by, self.line_of(&last.text))
    }

    fn thread_row(
        &self,
        thread: &Thread,
        row: usize,
        gone: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let last = thread.messages.last();
        let resolved = thread.is_resolved();
        let new = unseen(thread);
        let draft = thread.messages.iter().any(|m| m.sent.is_none());
        let (by, said) = self.last_said(thread);
        let when = last.and_then(|m| m.sent).map(ago).unwrap_or_default();
        let words = cut(&thread.passage.words, 200);
        let label = format!("{words}. {by}: {said}");
        let (id, again) = (thread.id.clone(), thread.id.clone());
        let on = self.row == Some(row);
        let element = div()
            .id(named("comment-row", &thread.id))
            .role(Role::ListItem)
            .aria_label(label)
            .when(on, |d| d.aria_active_descendant())
            .p(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(if on { p.focus_line } else { p.card.opacity(0.) })
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .when(gone, |d| d.child(icon(Icon::Unlink).text_color(p.fail)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_size(px(13.))
                            .medium()
                            .text_color(if resolved { p.mute } else { p.text })
                            // Whole, or nearly: the words are nowhere else.
                            .line_clamp(if gone { 3 } else { 1 })
                            .child(words),
                    )
                    .child(
                        div()
                            .id("row-when")
                            .flex_none()
                            .mono(11.)
                            .text_color(p.faint)
                            .child(when)
                            .test_support(),
                    )
                    .when(resolved, |d| {
                        d.child(
                            Button::icon(
                                named("open-again", &thread.id),
                                icons::RESET,
                                "Open again",
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.resolve(&again, false, cx);
                                },
                            )),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(p.mute)
                    .overflow_hidden()
                    .line_clamp(2)
                    .child(format!("{by}: {said}")),
            )
            .child(
                div()
                    .pt(px(3.))
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .mono(11.)
                    .text_color(p.faint)
                    .child(plural(thread.messages.len(), "message"))
                    .when(new > 0, |d| {
                        let tag = tag(format!("{new} new"), p.run, p.run_bg);
                        d.child(tag.id(("row-new", new)).test_support())
                    })
                    .when(draft, |d| d.child(tag("Draft", p.wait, p.wait_bg))),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                match this.listed.as_ref() == Some(&id) {
                    true => this.close(cx),
                    false => this.go_to(&id, cx),
                }
            }));
        hoverable(element, move |d, hover| d.bg(p.hover.opacity(hover))).into_any_element()
    }

    fn gone_rows(&self, gone: &[Arc<Comments>], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        if gone.is_empty() {
            return vec![empty(&p, "Every comment has its file.")];
        }
        let mut out = Vec::new();
        for (ix, comments) in gone.iter().enumerate() {
            let (attached, deleted) = (comments.note.clone(), comments.note.clone());
            let threads = comments.threads.len();
            let folder = comments.note.parent().map(name_of).unwrap_or_default();
            let last = comments.threads.iter().flat_map(|t| &t.messages);
            let last = last.map(|m| m.sent.unwrap_or(m.written)).max();
            let when = last.map(ago).unwrap_or_default();
            let words = comments.threads.iter().map(|thread| {
                div()
                    .py(px(3.))
                    .text_size(px(12.5))
                    .text_color(p.mute)
                    .overflow_hidden()
                    .line_clamp(1)
                    .child(format!("“{}”", cut(&thread.passage.words, 200)))
            });
            let card =
                div()
                    .id(("gone-note", ix))
                    .role(Role::Group)
                    .aria_label(format!(
                        "{}, {}",
                        name_of(&comments.note),
                        plural(threads, "thread")
                    ))
                    .my(px(8.))
                    .border_1()
                    .border_color(p.line)
                    .rounded(px(12.))
                    .bg(p.bg)
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(10.))
                            .flex()
                            .items_center()
                            .gap(space::SM)
                            .child(icon(Icon::Unlink).text_color(p.fail))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().medium().child(name_of(&comments.note)))
                                    .child(
                                        div()
                                            .mono(11.)
                                            .text_color(p.faint)
                                            .child(format!("{folder}/ · {when}")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .border_t_1()
                            .border_color(p.line)
                            .children(words),
                    )
                    .child(
                        div()
                            .px(px(12.))
                            .pb(px(12.))
                            .flex()
                            .justify_end()
                            .gap(px(6.))
                            .child(Button::quiet(("delete-gone", ix), "Delete…").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.asked = Some(Asked::Note {
                                        note: deleted.clone(),
                                        threads,
                                    });
                                    this.asking = true;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                Button::secondary(("attach-gone", ix), "Attach to a file…")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(CommentEvent::Attach(attached.clone()));
                                    })),
                            ),
                    )
                    .test_support();
            out.push(card.into_any_element());
        }
        out
    }

    // A thread.

    fn line_of(&self, text: &str) -> String {
        let said = self.looked.said.get(text);
        said.map_or_else(|| cut(text, 200), |said| said.line.clone())
    }

    /// What the thread `id` holds, the field of what is typed in it at most `high`; none to measure it
    /// alone, which draws nothing. `crossed`, it leaves room for the cross.
    fn inside(
        &self,
        id: &str,
        high: Option<Pixels>,
        crossed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Inside {
        let p = palette(cx);
        let measured = high.is_none();
        let thread = self.thread(id).cloned();
        let typed = self.typed.as_ref().filter(|typed| typed.thread == id);
        let typed_draft = typed.and_then(|typed| typed.draft.clone());
        let is_typed = typed.is_some();
        let waiting = self.waiting_in(id);
        let resolved = thread.as_ref().is_some_and(Thread::is_resolved);
        let messages = thread.iter().flat_map(|thread| &thread.messages);
        let mut shown: Vec<(Message, bool)> = messages
            .filter(|m| !self.waits(id, m) && typed_draft.as_ref() != Some(&m.id))
            .map(|m| (m.clone(), true))
            .collect();
        // What was typed shows as it was, until it is read again from the disk.
        if let Some(written) = self.written.as_ref().filter(|w| w.thread == id) {
            shown.retain(|(m, _)| written.draft.as_ref() != Some(&m.id));
            let message = Message {
                id: "being-written".into(),
                by: config::author(cx),
                text: written.text.clone(),
                written: 0,
                sent: None,
                seen: true,
            };
            shown.push((message, false));
        }
        let sent = shown.iter().any(|(m, _)| m.sent.is_some());
        let drafted = shown.iter().any(|(m, _)| m.sent.is_none());
        let mut rows = Vec::new();
        for (ix, (message, kept)) in shown.iter().enumerate() {
            let head = (ix == 0 && sent).then_some(resolved);
            rows.push(self.message(message, *kept, head, measured, crossed, cx));
        }
        let bare = rows.is_empty();
        let foot = if is_typed {
            Some(self.field(sent, waiting, crossed && bare, high, window, cx))
        } else if self.writing {
            None
        } else if let Some(turn) = thread
            .as_ref()
            .and_then(|t| t.turns.last())
            .filter(|_| resolved)
        {
            let by = match turn.by.origin {
                Origin::Window => "you".to_string(),
                Origin::CommandLine => turn.by.name.clone(),
            };
            let again = id.to_string();
            let done =
                div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .text_size(px(13.))
                    .text_color(p.mute)
                    .child(icon(Icon::Check).text_color(p.mute))
                    .child(div().flex_1().min_w_0().child(format!("Resolved by {by}")))
                    .child(Button::secondary("reopen-thread", "Open again").on_click(
                        cx.listener(move |this, _, _, cx| this.resolve(&again, false, cx)),
                    ));
            Some(done.into_any_element())
        } else if !drafted && sent {
            let fake = div()
                .id("answer-thread")
                .role(Role::Button)
                .aria_label("Answer")
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.field_line)
                .bg(p.field)
                .text_color(p.faint)
                .cursor_text()
                .child("Answer…")
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.answer(window, cx);
                }))
                .test_support();
            Some(fake.into_any_element())
        } else {
            None
        };
        let messages = div().when(foot.is_none(), |d| d.pb(px(12.))).children(rows);
        let foot = foot.map(|foot| {
            div()
                .flex_none()
                .px(px(12.))
                .pt(px(10.))
                .pb(px(12.))
                .child(foot)
        });
        Inside {
            messages,
            foot,
            // On the line of who signs, above the field, or on that of the first message's buttons.
            cross: px(if bare { 5. } else { 11.5 }),
        }
    }

    /// How high the thread `id` is, `wide` wide, with nothing of it to be scrolled.
    fn measure(&self, id: &str, wide: Pixels, window: &mut Window, cx: &mut Context<Self>) -> Tall {
        // Its edges.
        let edges = px(2.);
        let room = size(
            AvailableSpace::Definite(wide - edges),
            AvailableSpace::MinContent,
        );
        let (said, foot) = window.with_element_namespace("measured", |window| {
            let Inside { messages, foot, .. } = self.inside(id, None, true, window, cx);
            let mut high = |part: Div| {
                let mut part = lettered(div(), cx).w_full().child(part).into_any_element();
                part.layout_as_root(room, window, cx).height
            };
            (high(messages), foot.map_or(px(0.), high))
        });
        let typed = self.typed.as_ref().filter(|typed| typed.thread == id);
        Tall {
            said: said.into(),
            foot: (foot + edges).into(),
            typed: typed.map(|_| if self.waiting_in(id) > 0 { WAITING } else { 0. }),
        }
    }

    /// The thread `id`, its messages and what is typed in it, the field of that at most `high`;
    /// `crossed`, with the cross that closes it, over all that scrolls.
    fn card(
        &self,
        id: &str,
        high: Pixels,
        crossed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let Inside {
            messages,
            foot,
            cross,
        } = self.inside(id, Some(high), crossed, window, cx);
        let cross = crossed.then(|| {
            div().absolute().top(cross).right(CROSS).child(
                Button::icon("close-thread", Icon::Close, "Close  Esc")
                    .on_click(cx.listener(|this, _, window, cx| this.cross(window, cx))),
            )
        });
        let label = match self.thread(id) {
            Some(thread) => format!("Comments on “{}”", cut(&thread.passage.words, 80)),
            None => "New comment".to_string(),
        };
        lettered(div(), cx)
            .id(named("thread", id))
            .role(Role::Group)
            .aria_label(label)
            .relative()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(p.line2)
            .bg(p.card)
            .text_color(p.text)
            .child(
                messages
                    .id("thread-messages")
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll),
            )
            .children(foot)
            .children(cross)
            .test_support()
            .into_any_element()
    }

    /// A message; `head` for the thread's first, with what is done to the thread, resolved or not.
    /// `measured`, it is not drawn: the menu, a view, is laid out once a frame, and takes no height.
    /// `crossed`, it leaves the room of the cross free on its right.
    fn message(
        &self,
        message: &Message,
        kept: bool,
        head: Option<bool>,
        measured: bool,
        crossed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let draft = message.sent.is_none();
        // A draft follows the settings: it takes them for good once it is sent.
        let by = if draft {
            config::author(cx)
        } else {
            message.by.clone()
        };
        let new = is_new(message);
        let when = message.sent.map_or_else(|| "not sent".to_string(), ago);
        let mut label = format!("{}, {when}", by.name);
        if new {
            label.push_str(", new");
        }
        let (sent, removed) = (message.id.clone(), message.id.clone());
        let face = face(&by, px(26.), cx);
        let id = &message.id;
        let first = head.filter(|_| !self.writing).map(|resolved| {
            div()
                .flex()
                .gap(px(1.))
                .mr(px(-5.))
                .when(!resolved, |d| {
                    d.child(
                        Button::icon("resolve-thread", Icon::Check, "Resolve  x")
                            .on_click(cx.listener(|this, _, _, cx| this.resolve_open(cx))),
                    )
                })
                .when(!measured, |d| d.child(self.menu.clone()))
        });
        let changes = draft && !self.writing;
        let actions = (changes && kept).then(|| {
            div()
                .flex()
                .gap(px(1.))
                .mr(px(-5.))
                .child(
                    Button::icon(named("send-draft", id), Icon::Send, "Send this one").on_click(
                        cx.listener(move |this, _, _, cx| this.send(Some(sent.clone()), cx)),
                    ),
                )
                .child(
                    Button::icon(named("change-draft", id), Icon::Edit, "Change")
                        .on_click(cx.listener(|this, _, window, cx| this.answer(window, cx))),
                )
                .child(
                    Button::icon(named("delete-draft", id), Icon::Trash, "Delete the draft")
                        .on_click(cx.listener(move |this, _, _, cx| this.undraft(&removed, cx))),
                )
        });
        let who = div()
            .flex()
            .items_center()
            .gap(space::SM)
            .min_h(px(28.))
            .child(face)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(16.))
                    .child(
                        div()
                            .id("message-name")
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(13.))
                            .medium()
                            .child(by.name.clone())
                            .test_support(),
                    )
                    .child(
                        div()
                            .id("message-when")
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .mono(10.5)
                            .text_color(p.faint)
                            .child(when)
                            .test_support(),
                    ),
            )
            .when(new, |d| {
                d.child(div().flex_none().size(px(7.)).rounded_full().bg(p.run))
            })
            .when(draft, |d| d.child(tag("Draft", p.wait, p.wait_bg)))
            .children(actions)
            .children(first);
        let long = message.text.chars().count() > LONG;
        let cut = long && !self.whole.contains(id);
        let whole = message.id.clone();
        div()
            .id(named("message", id))
            .role(Role::Comment)
            .aria_label(label)
            .pl(px(12.))
            .pr(if crossed { CLEAR } else { px(12.) })
            .pt(px(10.))
            .child(who)
            .child(
                div()
                    .id(named("message-text", id))
                    .mt(px(5.))
                    .when(cut, |d| d.max_h(CUT).overflow_hidden())
                    .when(changes, |d| d.cursor_text())
                    .child(self.text_of(&message.text, cx))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        match this.clicked_link.take() {
                            Some(link) if event.modifiers().secondary() => {
                                cx.emit(CommentEvent::Follow(link))
                            }
                            _ if changes => this.answer(window, cx),
                            _ => {}
                        }
                    }))
                    .test_support(),
            )
            .when(cut, |d| {
                d.child(
                    div()
                        .id(named("show-all", id))
                        .role(Role::Button)
                        .aria_label("Show all")
                        .mt(px(4.))
                        .text_size(px(12.5))
                        .text_color(p.mute)
                        .cursor_pointer()
                        .child("Show all")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.whole.insert(whole.clone());
                            cx.notify();
                        }))
                        .test_support(),
                )
            })
            .test_support()
            .into_any_element()
    }

    /// A message's text, as light Markdown; as it is typed until it is parsed.
    fn text_of(&self, text: &str, cx: &Context<Self>) -> AnyElement {
        let Some(said) = self.looked.said.get(text) else {
            return div().child(text.to_string()).into_any_element();
        };
        let (mut p, mut config) = (palette(cx), cx.global::<Config>().clone());
        // On a card already, its code is on the page's own ground.
        p.card = p.bg;
        config.font_size = TEXT;
        let ctx = Ctx::new(&p, &config, 1., &self.drawn, None, cx).telling(true);
        div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .line_height(render::line_height(LINE, TEXT, 1.))
            .children(said.blocks.iter().map(|block| render::block(&ctx, block)))
            .into_any_element()
    }

    /// The field a message is typed in, at most `high`, with who signs it, and what came meanwhile.
    /// Measured (`high` is none), it holds the text alone: what is typed in is a view, laid out once
    /// a frame. `crossed`, who signs leaves room for the cross, on the same line.
    fn field(
        &self,
        answers: bool,
        waiting: usize,
        crossed: bool,
        high: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let Some(typed) = &self.typed else {
            return div().into_any_element();
        };
        let (blank, whole, focused) = {
            let field = typed.field.read(cx);
            let value = field.value();
            let focused = field.focus_handle().is_focused(window);
            (value.trim().is_empty(), value.is_empty(), focused)
        };
        let by = config::author(cx);
        let signs = div()
            .id("comment-signature")
            .role(Role::Button)
            .aria_label(format!("Signed {}, change it in the settings", by.name))
            .mb(px(6.))
            .when(crossed, |d| d.mr(CLEAR - px(12.)))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.faint)
            .cursor_pointer()
            .child(face(&by, px(18.), cx))
            .child("as")
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .medium()
                    .text_color(p.mute)
                    .child(by.name),
            )
            .child(icon(Icon::Settings).size(px(12.)).text_color(p.faint))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(CommentEvent::Settings)))
            .test_support();
        let text = match high {
            Some(_) => typed.field.clone().into_any_element(),
            None => {
                let text = typed.field.read(cx).value();
                let text: String = text.chars().take(SHOWN).collect();
                div().child(text).into_any_element()
            }
        };
        let hint = if answers { "Answer…" } else { "Comment…" };
        let frame = div()
            .id("comment-field")
            .role(Role::Group)
            .aria_label(if answers { "Answer" } else { "Comment" })
            .relative()
            .w_full()
            .min_h(px(FIELD.0))
            .max_h(high.unwrap_or(px(FIELD.1)))
            .overflow_y_scroll()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(p.field)
            .text_color(p.text)
            .when(whole, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(6.))
                        .left(px(10.))
                        .text_color(p.faint)
                        .child(hint),
                )
            })
            .child(text);
        let frame = focus_frame("comment-field", frame, focused, window, cx);
        let focus = typed.field.clone();
        div()
            .key_context("CommentField")
            .on_action(cx.listener(|this, _: &SendTyped, window, cx| {
                this.send_typed(window, cx);
            }))
            .on_action(cx.listener(|this, _: &KeepDraft, window, cx| {
                this.keep_draft(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SendAll, window, cx| this.send_all(window, cx)))
            .child(signs)
            .child(
                frame
                    .on_click(move |_: &ClickEvent, window, cx| {
                        // Under its text too, the frame is the field.
                        let focus = focus.read(cx).focus_handle().clone();
                        window.focus(&focus, cx);
                    })
                    .test_support(),
            )
            .when(waiting > 0, |d| {
                d.child(
                    div()
                        .id("waiting-answers")
                        .role(Role::Button)
                        .aria_label(format!("{}, show", plural(waiting, "new answer")))
                        .mt(px(8.))
                        .px(px(8.))
                        .py(px(5.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(7.))
                        .bg(p.run_bg)
                        .text_color(p.run)
                        .text_size(px(12.5))
                        .medium()
                        .cursor_pointer()
                        .child(icon(icons::COMMENTS).text_color(p.run))
                        .child(div().flex_1().child(plural(waiting, "new answer")))
                        .child("Show")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.show_waiting(cx);
                        }))
                        .test_support(),
                )
            })
            .child(
                div()
                    .mt(px(8.))
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        Button::quiet("keep-draft", "Keep as draft")
                            .tooltip("Esc")
                            .disabled(blank)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.keep_draft(window, cx);
                            })),
                    )
                    .child(
                        Button::primary("send-typed", "Send")
                            .tooltip("Ctrl-Enter")
                            .disabled(blank)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_typed(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// What is drawn over the page, which takes `page`, once its texts are laid out in it: the
    /// open thread beside its passage or by it, the buttons of the threads in the gutter, and what can be
    /// done with what is selected (`offered`) by it.
    pub fn over(
        &mut self,
        page: Bounds<Pixels>,
        offered: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Over> {
        self.offered = offered;
        if self.settled.get() {
            self.held = None;
            self.stands.let_go();
        }
        let Some(room) = self.room else {
            return Vec::new();
        };
        let open = self.open.clone().map(|open| {
            let tall = self.measure(&open, px(room.across()), window, cx);
            (open, tall)
        });
        if std::mem::take(&mut self.bringing)
            && let Some((open, tall)) = &open
        {
            self.bring_laid_out(open, tall, cx);
        }
        // Resized since, the page is not yet the one it was in sight in.
        if (room.wide, self.height) == (page.size.width.into(), page.size.height.into()) {
            let open = self.open.as_ref();
            self.sighted = open.is_some_and(|open| self.seen(open).is_some());
        }
        let now = cx.background_executor().now();
        let edge = page.left() + px(room.edge() - self.given.value(now));
        let mut out = self.gutter(page, edge, cx);
        if let Some((open, tall)) = open
            && let Some(y) = self.y_of(&open)
            && let Some(around) = self.around(&open)
            && let Some((_, left)) = self.end_of(&open)
        {
            let p = palette(cx);
            let wide = px(room.across());
            let (at, most, stays) = match room.is_beside() {
                true => (
                    point(edge + px(BESIDE), y - ABOVE),
                    page.size.height - px(24.),
                    Stays::Lifted,
                ),
                false => {
                    let x = room.over(f32::from(edge - page.left()), left.into());
                    // As the page scrolls for it, it is already on the side it will have room on.
                    let side = match (self.side, &self.held) {
                        (Some(side), Some(_)) => side,
                        (was, _) => around.side(was, &tall),
                    };
                    self.side = Some(side);
                    (
                        point(page.left() + px(x), page.top()),
                        px(around.most(side, &tall)),
                        Stays::Near { around, side },
                    )
                }
            };
            let most = most.max(px(80.));
            let card = self.card(&open, px(tall.field(most.into())), true, window, cx);
            let bubble = div()
                .occlude()
                .w(wide)
                .max_h(most)
                .flex()
                .flex_col()
                .rounded(px(12.))
                // Over text, nothing of it shows through.
                .bg(p.bg)
                .shadow(float(&p))
                .child(div().min_h_0().flex().flex_col().child(card));
            out.push(Over {
                element: enter(named("beside", &open), 0, bubble).into_any_element(),
                at,
                wide: Some(wide),
                stays,
            });
        }
        // Over an open thread too: it is what was asked for last.
        out.extend(self.offer(page, cx));
        out
    }

    /// A button in the column's gutter for the threads that start on a line, none for a comment
    /// being written; the open one's closes it.
    fn gutter(&self, page: Bounds<Pixels>, edge: Pixels, cx: &mut Context<Self>) -> Vec<Over> {
        let p = palette(cx);
        let mut lines: Vec<(Pixels, Vec<String>)> = Vec::new();
        let mut shown: Vec<(Pixels, String)> = self
            .in_page()
            .into_iter()
            .filter(|(thread, _)| thread != NEW && self.stands.of(thread).is_some())
            .filter_map(|(thread, _)| Some((self.y_of(&thread)?, thread)))
            .filter(|(y, _)| *y > page.top() - px(30.) && *y < page.bottom())
            .collect();
        shown.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
        for (y, thread) in shown {
            match lines.last_mut() {
                Some((top, threads)) if y - *top < SAME_LINE => threads.push(thread),
                _ => lines.push((y, vec![thread])),
            }
        }
        let button = |(y, threads): (Pixels, Vec<String>)| {
            let new: usize = threads
                .iter()
                .filter_map(|id| self.thread(id))
                .map(calling)
                .sum();
            let count = threads.len();
            let open = threads.iter().position(|id| self.open.as_ref() == Some(id));
            let ends = open.is_some_and(|ix| ix + 1 == count);
            let tip = match open {
                _ if ends => "Close  Esc".to_string(),
                Some(_) => "Next thread of this line".to_string(),
                None if new > 0 => format!("{}, {new} new", plural(count, "thread")),
                None => plural(count, "thread"),
            };
            let ink = match (open.is_some(), new > 0) {
                (_, true) => p.run,
                (true, false) => p.text,
                (false, false) => p.faint,
            };
            let next = threads[open.map_or(0, |ix| (ix + 1) % count)].clone();
            let first = threads[0].clone();
            let element = div()
                .id(named("threads", &first))
                .occlude()
                .role(Role::Button)
                .aria_label(tip.clone())
                .relative()
                .h(px(24.))
                .min_w(px(28.))
                .px(px(4.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .mono(10.5)
                .medium()
                .text_color(ink)
                .cursor_pointer()
                .child(
                    icon(icons::COMMENTS)
                        .id(icons::COMMENTS.glyph_id())
                        .text_color(ink)
                        .test_support(),
                )
                .when(count > 1, |d| d.child(count.to_string()))
                .when(new > 0, |d| {
                    d.child(
                        div()
                            .id(("threads-new", new))
                            .absolute()
                            .top(px(2.))
                            .right(px(2.))
                            .size(px(6.))
                            .rounded_full()
                            .bg(p.run)
                            .test_support(),
                    )
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match ends {
                    true => this.close(cx),
                    false => this.go_to(&next, cx),
                }));
            let element =
                element.tooltip(move |_, cx| Tooltip::view(SharedString::from(tip.clone()), cx));
            let on = open.is_some();
            let element = hoverable(element, move |d, hover| {
                d.bg(p.hover.opacity(if on { 1. } else { hover }))
            });
            Over {
                element: element.into_any_element(),
                at: point(edge - px(31.), y - px(2.)),
                wide: None,
                stays: Stays::There,
            }
        };
        lines.into_iter().map(button).collect()
    }

    /// "Comment", "Copy" and "Edit" in a small bar by what is selected, from its first letter on.
    fn offer(&self, page: Bounds<Pixels>, cx: &App) -> Option<Over> {
        let stand = self
            .stands
            .of(SELECTED)
            .filter(|_| self.offered.is_some())?;
        let around = self.around(SELECTED)?;
        let p = palette(cx);
        let part = |id: &'static str,
                    (name, key): (&'static str, &'static str),
                    (glyph, worded): (Icon, bool),
                    act: fn() -> Box<dyn Action>| {
            let tip = SharedString::from(format!("{name}  {key}"));
            let element = div()
                .id(id)
                .role(Role::Button)
                .aria_label(name)
                .h(px(26.))
                .px(px(if worded { 8. } else { 6. }))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_color(p.text)
                .child(icon(glyph).text_color(p.text))
                .when(worded, |d| d.child(name))
                .on_click(move |_: &ClickEvent, window, cx| window.dispatch_action(act(), cx))
                .tooltip(move |_, cx| Tooltip::view(tip.clone(), cx));
            hoverable(element, move |d, hover| d.bg(p.hover.opacity(hover)))
        };
        let bar = div()
            .occlude()
            .flex()
            .items_center()
            .p(px(4.))
            .rounded(px(9.))
            .border_1()
            .border_color(p.line2)
            .bg(p.card)
            .shadow(float(&p))
            .ui_text()
            .text_size(px(13.))
            .child(part(
                "comment-selection",
                ("Comment", "c"),
                (icons::ADD_COMMENT, true),
                || Box::new(Comment),
            ))
            .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(p.line2))
            .child(part(
                "copy-selection",
                ("Copy", "Ctrl-c"),
                (Icon::Copy, false),
                || Box::new(crate::reader::CopySelection),
            ))
            .child(part(
                "edit-selection",
                ("Edit", "i"),
                (Icon::Edit, false),
                || Box::new(crate::reader::EditBlock),
            ));
        // The list of the threads is over the page's right.
        let listed = if self.list { px(LIST) } else { px(0.) };
        Some(Over {
            element: enter("comment-offer", 0, bar).into_any_element(),
            at: point(page.left() + stand.left, page.top()),
            wide: None,
            stays: Stays::By {
                around,
                right: page.right() - listed,
            },
        })
    }
}

/// What a thread holds: its messages, what is under them, and how far down its cross is.
struct Inside {
    messages: Div,
    foot: Option<Div>,
    cross: Pixels,
}

impl Host for CommentView {
    fn link_clicked(&mut self, link: String) {
        self.clicked_link = Some(link);
    }

    fn follow(&mut self, link: &str, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(CommentEvent::Follow(link.to_string()));
    }

    // A message has no section that folds.
    fn summary_clicked(&mut self, _: &str, _: &mut Context<Self>) {}

    fn copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        toast(Toast::success(what.to_string()), cx);
    }
}

fn face(by: &Author, side: Pixels, cx: &mut Context<CommentView>) -> AnyElement {
    let picture = by
        .picture
        .as_deref()
        .and_then(|name| pictures::get(name, cx));
    avatar(&by.name, side, picture, cx)
}

/// `block` in the letters of a thread.
fn lettered(block: Div, cx: &App) -> Div {
    block
        .font_family(cx.global::<Config>().font.clone())
        .text_size(px(TEXT))
        .line_height(px(TEXT * LINE))
}

fn float(p: &Palette) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: p.shadow.opacity(0.5),
        offset: point(px(0.), px(12.)),
        blur_radius: px(32.),
        spread_radius: px(0.),
        inset: false,
    }]
}

fn tag(text: impl Into<SharedString>, ink: Hsla, ground: Hsla) -> Div {
    div()
        .flex_none()
        .h(px(18.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(px(5.))
        .bg(ground)
        .text_color(ink)
        .mono(10.5)
        .medium()
        .child(text.into())
}

fn empty(p: &Palette, text: impl Into<SharedString>) -> AnyElement {
    div()
        .px(px(24.))
        .py(px(40.))
        .text_center()
        .text_color(p.mute)
        .child(text.into())
        .into_any_element()
}

fn named(what: &str, id: &str) -> ElementId {
    ElementId::Name(format!("{what}-{id}").into())
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

pub fn plural(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

/// `text` on one line, `most` characters of it at most.
fn cut(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.chars().count() > most {
        true => format!(
            "{}…",
            line.chars().take(most).collect::<String>().trim_end()
        ),
        false => line,
    }
}

/// How long ago `at` was, in milliseconds since the epoch.
fn ago(at: u64) -> String {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let now = now.map_or(at, |now| now.as_millis() as u64);
    since(now.saturating_sub(at) / 1000)
}

fn since(seconds: u64) -> String {
    const HOUR: u64 = 3600;
    const DAY: u64 = 24 * HOUR;
    let said = |count: u64, what: &str| format!("{} ago", plural(count as usize, what));
    match seconds {
        ..60 => "now".into(),
        60..HOUR => format!("{} min ago", seconds / 60),
        HOUR..DAY => said(seconds / HOUR, "hour"),
        DAY.. if seconds < 14 * DAY => said(seconds / DAY, "day"),
        DAY.. if seconds < 60 * DAY => said(seconds / (7 * DAY), "week"),
        DAY.. if seconds < 730 * DAY => said(seconds / (30 * DAY), "month"),
        _ => said(seconds / (365 * DAY), "year"),
    }
}

#[cfg(test)]
impl CommentView {
    /// The thread open beside its passage or over the text.
    pub fn opened(&self) -> Option<&str> {
        self.open.as_deref()
    }

    /// Who wrote last in each thread of the list, and what, as its row says it.
    pub fn rows_said(&self) -> Vec<String> {
        let rows = self.listing();
        let rows = rows.iter().filter_map(|id| self.thread(id));
        rows.map(|thread| self.last_said(thread))
            .map(|(by, said)| format!("{by}: {said}"))
            .collect()
    }

    pub fn kept(&self) -> &[Thread] {
        self.threads()
    }

    pub fn found_at(&self, thread: &str) -> Option<Range<usize>> {
        self.at(thread)
    }

    pub fn typed_text(&self, cx: &App) -> Option<String> {
        let typed = self.typed.as_ref()?;
        Some(typed.field.read(cx).value().to_string())
    }

    /// What the message is typed in.
    pub fn field_typed(&self) -> Option<Entity<LiveBlock>> {
        self.typed.as_ref().map(|typed| typed.field.clone())
    }

    /// How many messages wait under the one being typed.
    pub fn waiting(&self) -> usize {
        let threads = self.threads().iter();
        let messages = threads.flat_map(|t| t.messages.iter().map(move |m| (&t.id, m)));
        messages.filter(|(thread, m)| self.waits(thread, m)).count()
    }

    pub fn listed_parts(&self) -> [Vec<String>; 3] {
        let words = |thread: &Thread| thread.passage.words.clone();
        self.parts()
            .map(|part| part.into_iter().map(words).collect())
    }

    pub fn is_asking(&self) -> bool {
        self.asking
    }

    pub fn y(&self, thread: &str) -> Option<f32> {
        self.seen(thread)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude would bring its own `test` attribute.
    use super::{cut, plural, since};

    #[test]
    fn how_long_ago_is_said_in_one_unit() {
        const HOUR: u64 = 3600;
        for (seconds, said) in [
            (0, "now"),
            (59, "now"),
            (60, "1 min ago"),
            (HOUR - 1, "59 min ago"),
            (HOUR, "1 hour ago"),
            (47 * HOUR, "1 day ago"),
            (13 * 24 * HOUR, "13 days ago"),
            (14 * 24 * HOUR, "2 weeks ago"),
            (61 * 24 * HOUR, "2 months ago"),
            (800 * 24 * HOUR, "2 years ago"),
        ] {
            assert_eq!(since(seconds), said, "{seconds}");
        }
    }

    #[test]
    fn a_text_is_cut_on_one_line() {
        assert_eq!(cut("one\n\n two", 20), "one two");
        assert_eq!(cut("one two three", 8), "one two…");
        assert_eq!(cut("été", 3), "été");
        assert_eq!(
            (plural(1, "draft"), plural(2, "draft")),
            ("1 draft".into(), "2 drafts".into())
        );
    }
}
