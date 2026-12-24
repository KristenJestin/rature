//! A deck shown in the reader, and built there: its slides in a list, the current one large and
//! typed in place, its speaker notes under it, its layout, theme and font chosen from menus, and
//! its Markdown a key away. No syntax is ever typed: each change is an operation on the deck's text
//! ([`crate::slides`]), worked out off the main thread, one after the other, then drawn again from
//! that text and written. What another program writes meanwhile is merged slide by slide.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::config::Config;
use crate::document::Links;
use crate::fsio::{self, Update};
use crate::kit::{self, focus_frame};
use crate::live::{Caret, LiveBlock, LiveEvent};
use crate::load::fingerprint;
use crate::reader::{self, Reader};
use crate::render::{Drawn, Host};
use crate::slide_canvas::{Art, Boards, Spot};
use crate::slide_draw::{self, DeckFile, Dress};
use crate::slide_format::{self as format, Format, Kind};
use crate::slide_show::{self, Show, ShowEvent, Stage};
use crate::slide_themes::{FACES, THEMES, Theme};
use crate::slides::{self, Layout, Paginate, Part, Play, Transition};
use crate::transition::{Arrival, Glide, Opening, Sight};
use crate::{canvas, formats, icons, slide_paste, state, tree};
use gpui_design_system::field::follow_theme;
use gpui_design_system::toast::{Toast, toast};
use gpui_design_system::{
    Button, Dropdown, Icon, MenuItem, Palette, Type, icon, layer, palette, space, typography,
};

/// How long typing rests before the deck is written.
const AUTOSAVE: Duration = Duration::from_millis(800);
/// How many changes are undone.
const UNDONE: usize = 200;
/// How many of its own writes a deck knows when the watch tells of them.
const ECHOES: usize = 8;
/// The list's width, a thumbnail's, and the room around it in its row.
const LIST: f32 = 212.;
const THUMB: f32 = 160.;
const THUMB_ROOM: f32 = 12.;
/// The widest the slide edited is drawn, and the room its notes keep under it.
const WIDEST: f32 = 1060.;
const NOTES: f32 = 176.;
/// The source panel's width.
const PANEL: f32 = 400.;
/// How many images of the folder the menu lists, as many canvases, and how deep they are looked for.
const IMAGES: usize = 12;
const DEEP: usize = 4;
/// The durations a transition is given, in seconds.
const DURATIONS: [f32; 4] = [0.3, 0.5, 0.8, 1.2];

actions!(
    slides,
    [
        NextSlide,
        PreviousSlide,
        FirstSlide,
        LastSlide,
        NewSlide,
        DuplicateSlide,
        DeleteSlide,
        MoveUp,
        MoveDown,
        TypeTitle,
        UndoSlide,
        RedoSlide,
        ToggleSource,
        Present,
        PresentWithNotes,
        /// The field typed is left.
        StopTyping,
        Bold,
        Italic,
        LinkText,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(keys());
}

/// The deck's keys, in the reader's `Slides` context, and those of a field being typed.
pub fn keys() -> Vec<KeyBinding> {
    let (at, field) = (Some("Slides"), Some("SlideField"));
    let mut keys = vec![
        KeyBinding::new("down", NextSlide, at),
        KeyBinding::new("j", NextSlide, at),
        KeyBinding::new("right", NextSlide, at),
        KeyBinding::new("space", NextSlide, at),
        KeyBinding::new("pagedown", NextSlide, at),
        KeyBinding::new("up", PreviousSlide, at),
        KeyBinding::new("k", PreviousSlide, at),
        KeyBinding::new("left", PreviousSlide, at),
        KeyBinding::new("shift-space", PreviousSlide, at),
        KeyBinding::new("pageup", PreviousSlide, at),
        KeyBinding::new("home", FirstSlide, at),
        KeyBinding::new("g g", FirstSlide, at),
        KeyBinding::new("end", LastSlide, at),
        KeyBinding::new("shift-g", LastSlide, at),
        KeyBinding::new("ctrl-d", DuplicateSlide, at),
        KeyBinding::new("delete", DeleteSlide, at),
        KeyBinding::new("alt-up", MoveUp, at),
        KeyBinding::new("alt-down", MoveDown, at),
        KeyBinding::new("enter", TypeTitle, at),
        KeyBinding::new("i", TypeTitle, at),
        KeyBinding::new("ctrl-z", UndoSlide, at),
        KeyBinding::new("ctrl-shift-z", RedoSlide, at),
        KeyBinding::new("ctrl-y", RedoSlide, at),
        KeyBinding::new("escape", StopTyping, field),
        KeyBinding::new("ctrl-enter", StopTyping, field),
        KeyBinding::new("ctrl-b", Bold, field),
        KeyBinding::new("ctrl-i", Italic, field),
        KeyBinding::new("ctrl-k", LinkText, field),
        KeyBinding::new("ctrl-s", reader::Save, field),
        KeyBinding::new("ctrl-shift-s", reader::SaveAs, field),
    ];
    for at in [at, field] {
        keys.extend([
            KeyBinding::new("ctrl-m", NewSlide, at),
            KeyBinding::new("ctrl-shift-u", ToggleSource, at),
            KeyBinding::new("f5", Present, at),
            KeyBinding::new("shift-f5", PresentWithNotes, at),
        ]);
    }
    keys
}

/// The deck's keys on `element`, the reader's page, which holds the focus.
pub fn on_keys<E: InteractiveElement>(element: E, view: &Entity<SlidesView>) -> E {
    fn run<A: Action>(
        view: &Entity<SlidesView>,
        does: fn(&mut SlidesView, &mut Window, &mut Context<SlidesView>),
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        let view = view.clone();
        move |_, window, cx| view.update(cx, |view, cx| does(view, window, cx))
    }
    element
        .on_action(run::<NextSlide>(view, |v, _, cx| v.select(v.at + 1, cx)))
        .on_action(run::<PreviousSlide>(view, |v, _, cx| {
            v.select(v.at.saturating_sub(1), cx)
        }))
        .on_action(run::<FirstSlide>(view, |v, _, cx| v.select(0, cx)))
        .on_action(run::<LastSlide>(view, |v, _, cx| v.select(usize::MAX, cx)))
        .on_action(run::<NewSlide>(view, |v, window, cx| {
            let at = point(px(LIST), px(80.));
            v.show_over(Over::Add(v.at, at), window, cx)
        }))
        .on_action(run::<DuplicateSlide>(view, |v, _, cx| {
            v.act(Op::Duplicate(v.at), cx)
        }))
        .on_action(run::<DeleteSlide>(view, |v, _, cx| v.delete(v.at, cx)))
        .on_action(run::<MoveUp>(view, |v, _, cx| v.shift(v.at, false, cx)))
        .on_action(run::<MoveDown>(view, |v, _, cx| v.shift(v.at, true, cx)))
        .on_action(run::<TypeTitle>(view, |v, window, cx| {
            v.start_typing(Part::Title, Caret::End, window, cx)
        }))
        .on_action(run::<UndoSlide>(view, |v, _, cx| v.undo(false, cx)))
        .on_action(run::<RedoSlide>(view, |v, _, cx| v.undo(true, cx)))
        .on_action(run::<ToggleSource>(view, |v, _, cx| v.toggle_source(cx)))
        .on_action(run::<Present>(view, |v, window, cx| {
            v.present(false, window, cx)
        }))
        .on_action(run::<PresentWithNotes>(view, |v, window, cx| {
            v.present(true, window, cx)
        }))
        .on_action(run::<StopTyping>(view, |v, window, cx| {
            v.stop_typing(cx);
            window.focus(&v.page.clone(), cx);
        }))
        .on_action(run::<Bold>(view, |v, window, cx| {
            v.format(Format::Bold, window, cx)
        }))
        .on_action(run::<Italic>(view, |v, window, cx| {
            v.format(Format::Italic, window, cx)
        }))
        .on_action(run::<LinkText>(view, |v, window, cx| {
            v.format(Format::Link, window, cx)
        }))
}

/// A change of the deck.
#[derive(Clone)]
enum Op {
    /// `value` typed in a field of the deck as it was when the typing began, so that a field
    /// emptied and typed again finds its place.
    Type {
        slide: usize,
        part: Part,
        base: Arc<DeckFile>,
        value: String,
    },
    Set(&'static str, Option<String>),
    SetOwn(usize, &'static str, Option<String>),
    Layout(usize, Layout),
    Image(usize, Option<String>),
    Add(usize, Layout),
    Duplicate(usize),
    Delete(usize),
    Move(usize, usize),
    /// A text undone or done again, and the slide it is seen on.
    Restore(String, usize),
}

impl Op {
    /// The text after it and the slide to show; none when it cannot be written.
    fn apply(&self, deck: &slides::Deck, at: usize) -> Option<(String, usize)> {
        Some(match self {
            Self::Type {
                slide,
                part,
                base,
                value,
            } => (base.deck.typed(*slide, *part, value)?, *slide),
            Self::Set(key, value) => (deck.set(key, value.as_deref()), at),
            Self::SetOwn(ix, key, value) => (deck.set_own(*ix, key, value.as_deref()), *ix),
            Self::Layout(ix, layout) => (deck.set_layout(*ix, *layout), *ix),
            Self::Image(ix, url) => (deck.set_media(*ix, url.as_deref()), *ix),
            Self::Add(ix, layout) => (deck.add(*ix, *layout), ix + 1),
            Self::Duplicate(ix) => (deck.duplicate(*ix), ix + 1),
            Self::Delete(ix) => (deck.delete(*ix), *ix),
            Self::Move(from, to) => (deck.move_slide(*from, *to), *to),
            Self::Restore(text, at) => (text.clone(), *at),
        })
    }
}

/// A field being typed.
struct Typing {
    slide: usize,
    part: Part,
    field: Entity<LiveBlock>,
    base: Arc<DeckFile>,
    /// What it held once last taken: only a change is an operation.
    value: String,
    /// Its first change was kept to be undone: the others are undone with it.
    kept: bool,
    _events: Subscription,
}

/// A list a button opens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Layout,
    Theme,
    Font,
    Image,
    PanelTheme,
    PanelFont,
    DeckTransition,
    PanelLayout,
    PanelImage,
    Paginate,
    Transition,
}

/// A menu opened where it was asked for.
#[derive(Clone, Copy, PartialEq)]
enum Over {
    /// The layout of a slide to add after this one.
    Add(usize, Point<Pixels>),
    Slide(usize, Point<Pixels>),
    SlideLayout(usize, Point<Pixels>),
    Image(Point<Pixels>),
    /// The address of a link to put on what is selected.
    Link(Point<Pixels>),
}

/// A slide dragged in the list.
#[derive(Clone)]
struct Dragged {
    from: usize,
    of: EntityId,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(7.))
            .bg(p.card)
            .border_1()
            .border_color(p.line2)
            .ui_text()
            .text_color(p.text)
            .child(format!("Slide {}", self.from + 1))
    }
}

pub struct SlidesView {
    file: Arc<DeckFile>,
    path: PathBuf,
    /// The folder shown beside the reader, which no image leads out of.
    shown: Option<PathBuf>,
    /// The file is UTF-8 text, which may be written back.
    editable: bool,
    reader: WeakEntity<Reader>,
    /// The reader's page, which holds the keys while no field is typed.
    page: FocusHandle,
    at: usize,
    drawn: Drawn,
    /// The boards of the canvases on the slides drawn.
    boards: Boards,
    /// The text as the file holds it: as read, or as last written.
    on_disk: String,
    /// The texts last written, by their fingerprints: the watch tells of each.
    written: VecDeque<u64>,
    queue: VecDeque<Op>,
    /// The operation being worked out.
    working: Option<(Op, Task<()>)>,
    autosave: Option<Task<()>>,
    undos: Vec<(String, usize)>,
    redos: Vec<(String, usize)>,
    typing: Option<Typing>,
    /// A field was let go without its keys: the page takes them at the next frame.
    refocus: bool,
    list: Option<List>,
    over: Option<Over>,
    /// The images of the deck's folder, once looked for.
    images: Vec<String>,
    /// Its canvases, looked for with them.
    canvases: Vec<String>,
    link: Entity<InputState>,
    footer: Entity<InputState>,
    source: Option<Source>,
    deck_open: bool,
    thumbs: UniformListScrollHandle,
    /// The slides just added, opening their places in the list.
    opening: Opening,
    /// The list on its way to one of them.
    glide: Option<Glide>,
    /// The slide edited fading in, once added.
    arrival: Arrival,
    /// When this frame is drawn, and what the list has yet to open at that time, in pixels.
    drawn_at: Instant,
    shut: f32,
    /// The room the slide edited has, as last laid out.
    room: Size<Pixels>,
    /// The transition to the next slide, played over the slide.
    preview: Option<(Stage, Task<()>)>,
    show: Option<(WeakEntity<Show>, Subscription)>,
    clicked_link: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// The source panel: the slide's Markdown, or the whole file's.
struct Source {
    whole: bool,
    /// Its editor, and the text it was given.
    field: Option<(Entity<EditorState>, String)>,
}

impl SlidesView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        file: Arc<DeckFile>,
        path: PathBuf,
        shown: Option<PathBuf>,
        editable: bool,
        at: usize,
        reader: WeakEntity<Reader>,
        page: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input = |hint: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut field = InputState::new(window, cx).placeholder(hint);
                follow_theme(&mut field, cx);
                field
            })
        };
        let link = input("https://example.org/ or a file of the folder", cx);
        let footer = input("On every slide", cx);
        let subscriptions = vec![
            cx.subscribe_in(&link, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.put_link(window, cx);
                }
            }),
            cx.subscribe(&footer, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.put_footer(cx);
                }
            }),
        ];
        tell_theme(&path, &file, cx);
        let last = file.deck.slides.len() - 1;
        let mut view = Self {
            on_disk: file.deck.text.clone(),
            written: VecDeque::new(),
            file,
            path,
            shown,
            editable,
            reader,
            page,
            at: at.min(last),
            drawn: Drawn::default(),
            boards: Boards::default(),
            queue: VecDeque::new(),
            working: None,
            autosave: None,
            undos: Vec::new(),
            redos: Vec::new(),
            typing: None,
            refocus: false,
            list: None,
            over: None,
            images: Vec::new(),
            canvases: Vec::new(),
            link,
            footer,
            source: None,
            deck_open: false,
            thumbs: UniformListScrollHandle::new(),
            opening: Opening::default(),
            glide: None,
            arrival: Arrival::default(),
            drawn_at: cx.background_executor().now(),
            shut: 0.,
            room: size(px(900.), px(760.)),
            preview: None,
            show: None,
            clicked_link: None,
            _subscriptions: subscriptions,
        };
        view.refreshed(cx);
        view.sight(cx);
        view
    }

    /// The slide shown, for the reading position.
    pub fn at(&self) -> usize {
        self.at
    }

    /// Whether a field holds the keys.
    pub fn typing(&self) -> bool {
        self.typing.is_some()
    }

    /// Whether a field or a menu holds the keys: the deck's own stay off them.
    pub fn holds_keys(&self, window: &Window, cx: &App) -> bool {
        let focused =
            |field: &Entity<InputState>| field.read(cx).focus_handle(cx).is_focused(window);
        self.typing() || focused(&self.link) || focused(&self.footer)
    }

    fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    fn read(&self, text: String) -> Arc<DeckFile> {
        Arc::new(DeckFile::read(
            text,
            Some(self.folder()),
            self.shown.as_deref(),
            Some(&self.file),
        ))
    }

    /// The deck changed: what it shows is drawn, and the show follows.
    fn refreshed(&mut self, cx: &mut Context<Self>) {
        let file = self.file.clone();
        file.fill(&mut self.drawn, |this: &mut Self| &mut this.drawn, cx);
        self.boards.follow(&file, cx);
        if let Some(show) = self.show.as_ref().and_then(|(show, _)| show.upgrade()) {
            show.update(cx, |show, cx| show.set_file(file, cx));
        }
        cx.notify();
    }

    /// The file read again, `read`, says what this deck says: only a canvas of its slides changed.
    fn follow_canvases(&mut self, read: &DeckFile, cx: &mut Context<Self>) {
        if let Some(file) = self.file.with_canvases_of(read) {
            self.file = Arc::new(file);
            self.refreshed(cx);
        }
    }

    fn art(&self, spot: Spot) -> Art<'_> {
        Art {
            drawn: &self.drawn,
            boards: &self.boards,
            spot,
        }
    }

    /// Makes the boards of the slide edited, drawn at `scale`, and of those of its transition while
    /// it plays over it; the other slides' are let go.
    fn ready(&mut self, scale: f32, cx: &mut Context<Self>) {
        let (file, at) = (self.file.clone(), self.at);
        self.boards.ready(&file, at, Spot::Stage, scale, cx);
        self.boards.keep(Spot::Stage, |ix| ix == at);
        let playing: Vec<usize> = match &self.preview {
            Some((stage, _)) => stage.slides().collect(),
            None => Vec::new(),
        };
        for ix in &playing {
            self.boards.ready(&file, *ix, Spot::Preview, scale, cx);
        }
        self.boards.keep(Spot::Preview, |ix| playing.contains(&ix));
    }

    /// The colours changed: the code's and the diagrams' follow the deck's theme, not the window's.
    pub fn restyle(&mut self, cx: &mut Context<Self>) {
        if let Some(source) = &mut self.source {
            source.field = None;
        }
        cx.notify();
    }

    /// The height of a row of the list.
    fn row(&self) -> f32 {
        let (width, height) = self.file.size();
        height * THUMB / width + THUMB_ROOM
    }

    /// Brings the current slide in sight in the list: smoothly while one opens its place there,
    /// to where the slide will be then.
    fn sight(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.glide = None;
        let list = self.thumbs.0.borrow().base_handle.clone();
        let sight = Sight {
            scrolled: -f32::from(list.offset().y),
            // Without what it was made longer by, to draw what opening leaves in sight.
            height: f32::from(list.bounds().size.height) - self.shut,
            row: self.row(),
        };
        if !self.opening.is_running(now) || sight.height <= 0. {
            self.thumbs.scroll_to_item(self.at, ScrollStrategy::Nearest);
            return;
        }
        self.thumbs.0.borrow_mut().deferred_scroll_to_item = None;
        let to = sight.nearest(sight.row * self.at as f32);
        if to != sight.scrolled {
            self.glide = Some(Glide::new(sight.scrolled, to, now));
        }
    }

    /// `op` was done, and the slide it leaves to be seen is `at`: one added opens its place in the
    /// list and fades in, unless a field typed keeps another slide in the editor.
    fn play_added(&mut self, op: &Op, at: usize, cx: &mut Context<Self>) {
        match op {
            Op::Add(..) | Op::Duplicate(_) => {
                let (now, reduce) = (cx.background_executor().now(), cx.reduce_motion());
                self.opening.add(at, now, reduce);
                if self.typing.is_none() {
                    self.arrival.play(now, reduce);
                }
            }
            // The slides are no more where they were.
            Op::Delete(_) | Op::Move(..) | Op::Restore(..) => self.settle_motion(),
            _ => {}
        }
    }

    /// What an added slide plays ends at once.
    fn settle_motion(&mut self) {
        self.opening.clear();
        self.arrival = Arrival::default();
        if self.glide.take().is_some() {
            self.thumbs.scroll_to_item(self.at, ScrollStrategy::Nearest);
        }
    }

    /// Takes what an added slide plays to `now`; another frame is asked for only while it does.
    fn step_motion(&mut self, now: Instant, window: &Window) {
        self.drawn_at = now;
        self.shut = self.opening.shut(usize::MAX, now) * self.row();
        if let Some(glide) = &mut self.glide {
            let list = self.thumbs.0.borrow().base_handle.clone();
            let to = glide.follow(-f32::from(list.offset().y), now);
            if let Some(to) = to {
                list.set_offset(point(px(0.), px(-to)));
            }
            if to.is_none() || !glide.is_running(now) {
                self.glide = None;
            }
        }
        if self.opening.is_running(now) || self.arrival.is_running(now) || self.glide.is_some() {
            window.request_animation_frame();
        }
    }

    pub fn select(&mut self, at: usize, cx: &mut Context<Self>) {
        let at = at.min(self.file.deck.slides.len() - 1);
        if at != self.at {
            self.stop_typing(cx);
            self.at = at;
            self.preview = None;
            self.arrival = Arrival::default();
            self.sight(cx);
            cx.notify();
        }
    }

    fn say(&self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        toast(Toast::success(message), cx);
    }

    fn fail(&self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        toast(Toast::failure(message), cx);
    }

    fn refuses(&self, cx: &mut Context<Self>) -> bool {
        if !self.editable {
            self.fail(reader::NOT_UTF8, cx);
        }
        !self.editable
    }

    /// Does `op`, the field being typed left first.
    fn act(&mut self, op: Op, cx: &mut Context<Self>) {
        if self.refuses(cx) {
            return;
        }
        self.stop_typing(cx);
        self.push(op, cx);
    }

    fn push(&mut self, op: Op, cx: &mut Context<Self>) {
        // Typed again before the last was worked out: only what the field holds now counts.
        if let (
            Op::Type { slide, part, .. },
            Some(Op::Type {
                slide: s, part: p, ..
            }),
        ) = (&op, self.queue.back())
            && (slide, part) == (s, p)
        {
            self.queue.pop_back();
        }
        self.queue.push_back(op);
        self.work(cx);
    }

    /// Works out the next operation, off the main thread, unless one is.
    fn work(&mut self, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        let Some(op) = self.queue.pop_front() else {
            return;
        };
        let (file, at) = (self.file.clone(), self.at);
        let (folder, shown) = (self.folder().to_path_buf(), self.shown.clone());
        let work = cx.background_executor().spawn({
            let op = op.clone();
            async move {
                let (text, at) = op.apply(&file.deck, at)?;
                let read = match text == file.deck.text {
                    true => file,
                    false => Arc::new(DeckFile::read(
                        text,
                        Some(&folder),
                        shown.as_deref(),
                        Some(&file),
                    )),
                };
                Some((read, at))
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let done = work.await;
            this.update(cx, |this, cx| {
                if let Some((op, _)) = this.working.take() {
                    this.worked(&op, done, cx);
                }
                this.work(cx);
            })
            .ok();
        });
        self.working = Some((op, task));
    }

    /// The deck as it is, kept to be undone before `op` changes it: what is typed in a field is
    /// undone at once.
    fn keep(&mut self, op: &Op) {
        let kept = match (op, &mut self.typing) {
            (Op::Type { .. }, Some(typing)) => std::mem::replace(&mut typing.kept, true),
            (Op::Restore(..), _) => true,
            _ => false,
        };
        if !kept {
            self.undos.push((self.file.deck.text.clone(), self.at));
            if self.undos.len() > UNDONE {
                self.undos.remove(0);
            }
            self.redos.clear();
        }
    }

    fn worked(&mut self, op: &Op, done: Option<(Arc<DeckFile>, usize)>, cx: &mut Context<Self>) {
        let Some((file, at)) = done else {
            return self.fail("That cannot be written on this slide alone: not kept", cx);
        };
        let typed = matches!(op, Op::Type { .. });
        if file.deck.text != self.file.deck.text {
            self.keep(op);
            self.file = file;
            self.play_added(op, at, cx);
            self.refreshed(cx);
            self.write_later(typed, cx);
        }
        // What was typed on a slide left since does not bring it back.
        if !typed && self.typing.is_none() {
            self.at = at.min(self.file.deck.slides.len() - 1);
            self.sight(cx);
        }
        cx.notify();
    }

    /// What is asked and not worked out yet, done now: the deck is about to be left or written.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let working = self.working.take().map(|(op, _)| op);
        let ops: Vec<Op> = working.into_iter().chain(self.queue.drain(..)).collect();
        for op in ops {
            if let Some((text, at)) = op.apply(&self.file.deck, self.at)
                && text != self.file.deck.text
            {
                self.keep(&op);
                self.file = self.read(text);
                self.play_added(&op, at, cx);
                if !matches!(op, Op::Type { .. }) {
                    self.at = at.min(self.file.deck.slides.len() - 1);
                    self.sight(cx);
                }
                changed = true;
            }
        }
        if changed {
            self.refreshed(cx);
            self.write_later(false, cx);
        }
    }

    fn undo(&mut self, again: bool, cx: &mut Context<Self>) {
        self.stop_typing(cx);
        self.settle(cx);
        let now = (self.file.deck.text.clone(), self.at);
        let (from, to) = match again {
            false => (&mut self.undos, &mut self.redos),
            true => (&mut self.redos, &mut self.undos),
        };
        let Some((text, at)) = from.pop() else {
            let what = if again { "redo" } else { "undo" };
            return self.say(format!("Nothing to {what}"), cx);
        };
        to.push(now);
        self.push(Op::Restore(text, at), cx);
    }

    fn write_later(&mut self, typed: bool, cx: &mut Context<Self>) {
        let rest = if typed { AUTOSAVE } else { Duration::ZERO };
        self.autosave = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(rest).await;
            this.update(cx, |this, cx| this.write(cx)).ok();
        }));
    }

    /// Writes the deck, over the text it was read from only: what another program wrote meanwhile
    /// is merged with it.
    fn write(&mut self, cx: &mut Context<Self>) {
        self.autosave = None;
        let mine = self.file.deck.text.clone();
        if mine == self.on_disk || !self.editable {
            return;
        }
        let base = self.on_disk.clone();
        match fsio::update(&self.path, |now| slides::merged(&base, &mine, now)) {
            Ok(Update::Written { before, after }) => {
                // The user's own change is read already.
                if state::last_read(&self.path).as_deref() == Some(before.as_str()) {
                    state::mark_read(&self.path, &after);
                }
                self.on_disk = after.clone();
                self.written.push_back(fingerprint(&after));
                if self.written.len() > ECHOES {
                    self.written.pop_front();
                }
                if after != mine {
                    self.take(after, cx);
                }
            }
            Ok(Update::Left(now)) => self.conflict(mine, now, cx),
            Ok(Update::Busy) => self.fail("The file kept changing: not written yet", cx),
            Err(error) => self.fail(format!("Cannot write: {error}"), cx),
        }
    }

    /// The same slide changed here and on disk: the disk's stays, this one is not lost.
    fn conflict(&mut self, mine: String, theirs: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(mine));
        self.fail(
            "This slide changed on disk too: your deck is in the clipboard",
            cx,
        );
        self.on_disk = theirs.clone();
        self.take(theirs, cx);
    }

    /// Shows `text`, another program's changes in it.
    fn take(&mut self, text: String, cx: &mut Context<Self>) {
        let file = self.read(text);
        self.put(file, cx);
    }

    fn put(&mut self, file: Arc<DeckFile>, cx: &mut Context<Self>) {
        self.file = file;
        tell_theme(&self.path, &self.file, cx);
        self.at = self.at.min(self.file.deck.slides.len() - 1);
        self.settle_motion();
        // They would bring back a text without what the other program wrote.
        self.undos.clear();
        self.redos.clear();
        if let Some(typing) = &mut self.typing {
            let (slide, part) = (typing.slide, typing.part);
            let there = slide < self.file.deck.slides.len()
                && self.file.deck.field(slide, part) == typing.value.trim_end();
            if there {
                typing.base = self.file.clone();
                typing.kept = false;
            } else {
                self.typing = None;
                self.refocus = true;
            }
        }
        self.refreshed(cx);
    }

    /// The file was read again: `file`, beside the folder `shown`.
    pub fn set_file(
        &mut self,
        file: Arc<DeckFile>,
        shown: Option<PathBuf>,
        editable: bool,
        cx: &mut Context<Self>,
    ) {
        self.editable = editable;
        self.shown = shown;
        let theirs = file.deck.text.clone();
        // This deck's own write, told by the watch; an earlier one maybe, read while the next was
        // being made.
        if theirs == self.on_disk || self.written.contains(&fingerprint(&theirs)) {
            return self.follow_canvases(&file, cx);
        }
        self.settle(cx);
        let mine = self.file.deck.text.clone();
        let base = std::mem::replace(&mut self.on_disk, theirs.clone());
        match slides::merged(&base, &mine, &theirs) {
            Some(text) if text == theirs => self.put(file, cx),
            Some(text) => {
                self.take(text, cx);
                self.write_later(false, cx);
            }
            None => self.conflict(mine, theirs, cx),
        }
    }

    /// Writes all that was typed: `Ctrl-s`.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.write(cx);
        if self.file.deck.text == self.on_disk {
            self.say("Saved", cx);
        }
    }

    /// The deck is left: what was typed is written, and its show ends.
    pub fn put_down(&mut self, cx: &mut Context<Self>) {
        self.stop_typing(cx);
        self.settle(cx);
        self.write(cx);
        if let Some(show) = self.show.take().and_then(|(show, _)| show.upgrade()) {
            show.update(cx, |show, cx| show.leave(cx));
        }
    }

    /// What the field `part` holds: a title is one line, and so is the line under a title slide's.
    fn kind(&self, slide: usize, part: Part) -> Kind {
        let layout = self.file.deck.slides[slide].layout();
        match (part, layout) {
            (Part::Title, _) => Kind::Heading,
            (Part::Body, Layout::Title) if !self.file.deck.field(slide, part).contains("\n\n") => {
                Kind::Line
            }
            _ => Kind::Blocks,
        }
    }

    fn start_typing(
        &mut self,
        part: Part,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.refuses(cx) {
            return;
        }
        self.stop_typing(cx);
        self.settle(cx);
        let slide = self.at;
        let text = self.file.deck.field(slide, part);
        let kind = self.kind(slide, part);
        let links = Rc::new(Links::new(self.folder().to_path_buf(), Vec::new()));
        let theme = self.file.palette(slide);
        let field = cx.new(|cx| {
            let field = LiveBlock::new(text.clone(), caret, links, window, cx);
            if part == Part::Notes {
                return field;
            }
            // The marks fainter than the text, not in the accent of its markers.
            let ink = Palette {
                faint: theme.mute,
                ..theme
            };
            let field = field
                .dressed(ink, typography::MONO.into())
                .pasting(slide_paste::pasting(kind));
            match kind {
                Kind::Blocks => field.entering(|text, selected| {
                    let typed = format::enter(text, selected);
                    (typed.text, typed.selected)
                }),
                Kind::Heading | Kind::Line => field.single_line(),
            }
        });
        let events =
            cx.subscribe_in(
                &field,
                window,
                |this, _, event: &LiveEvent, window, cx| match event {
                    LiveEvent::Change => this.typed(cx),
                    // The address of a link takes the keys for a moment.
                    LiveEvent::Blur if matches!(this.over, Some(Over::Link(_))) => {}
                    LiveEvent::Blur => this.stop_typing(cx),
                    LiveEvent::Follow(link) => this.follow(link, window, cx),
                    // Enter in a title: on to the text under it.
                    LiveEvent::Break(_) => {
                        let part = this.typing.as_ref().map(|typing| typing.part);
                        let next = this.file.deck.slides[this.at].layout().fields();
                        let next = next
                            .iter()
                            .skip_while(|field| Some(**field) != part)
                            .nth(1)
                            .copied();
                        match next {
                            Some(next) => this.start_typing(next, Caret::End, window, cx),
                            None => {
                                this.stop_typing(cx);
                                window.focus(&this.page.clone(), cx);
                            }
                        }
                    }
                    LiveEvent::Leave(_)
                    | LiveEvent::Join
                    | LiveEvent::SelectNote
                    | LiveEvent::Note(_)
                    | LiveEvent::NothingToUndo => {}
                },
            );
        let focus = field.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        self.typing = Some(Typing {
            slide,
            part,
            field,
            base: self.file.clone(),
            value: text,
            kept: false,
            _events: events,
        });
        self.preview = None;
        self.tell_reader(cx);
        cx.notify();
    }

    /// The reader's keys follow whether a field is typed: it is drawn again.
    fn tell_reader(&self, cx: &mut Context<Self>) {
        let reader = self.reader.clone();
        cx.defer(move |cx| {
            reader.update(cx, |_, cx| cx.notify()).ok();
        });
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let Some(typing) = &mut self.typing else {
            return;
        };
        let value = typing.field.read(cx).value().to_string();
        if value == typing.value {
            return;
        }
        typing.value = value.clone();
        let op = Op::Type {
            slide: typing.slide,
            part: typing.part,
            base: typing.base.clone(),
            value,
        };
        self.push(op, cx);
    }

    fn stop_typing(&mut self, cx: &mut Context<Self>) {
        if self.typing.is_none() {
            return;
        }
        self.typed(cx);
        // The operation still in hand is undone with the ones before it.
        self.settle(cx);
        self.typing = None;
        self.over = None;
        self.refocus = true;
        self.tell_reader(cx);
        cx.notify();
    }

    fn follow(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (reader, link) = (self.reader.clone(), link.to_string());
        // The reader may open another file and let this deck go: not while it is updated.
        window.defer(cx, move |window, cx| {
            reader
                .update(cx, |reader, cx| reader.follow_link(&link, window, cx))
                .ok();
        });
    }

    /// Why the button of `format` does nothing now, none when it works.
    fn blocked(&self, format: Format, cx: &App) -> Option<&'static str> {
        let Some(typing) = &self.typing else {
            return Some("click a title or a text on the slide first");
        };
        if typing.part == Part::Notes {
            return Some("speaker notes are plain text");
        }
        let field = typing.field.read(cx);
        let kind = self.kind(typing.slide, typing.part);
        format::blocked(format, kind, field.value(), &field.selection())
    }

    fn is_on(&self, format: Format, cx: &App) -> bool {
        self.typing.as_ref().is_some_and(|typing| {
            let field = typing.field.read(cx);
            typing.part != Part::Notes && format::is_on(format, field.value(), &field.selection())
        })
    }

    fn format(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(why) = self.blocked(format, cx) {
            return self.say(format!("{} unavailable: {why}", format.name()), cx);
        }
        if format == Format::Link && !self.is_on(format, cx) {
            let at = window.mouse_position();
            return self.show_over(Over::Link(at), window, cx);
        }
        let Some(typing) = &self.typing else {
            return;
        };
        typing.field.clone().update(cx, |field, cx| {
            if let Some(now) = format::apply(format, field.value(), &field.selection()) {
                field.rewrite(now.text, now.selected, cx);
            }
        });
    }

    /// The address typed, put on what is selected.
    fn put_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.link.read(cx).value().to_string();
        self.over = None;
        let Some(typing) = &self.typing else {
            return;
        };
        let field = typing.field.clone();
        let focus = field.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        field.update(cx, |field, cx| {
            if let Some(now) = format::link(field.value(), &field.selection(), &url) {
                field.rewrite(now.text, now.selected, cx);
            }
        });
        cx.notify();
    }

    fn put_footer(&mut self, cx: &mut Context<Self>) {
        let footer = self.footer.read(cx).value().to_string();
        if footer != self.file.deck.settings.look.footer {
            let footer = Some(footer).filter(|footer| !footer.trim().is_empty());
            self.act(Op::Set("footer", footer), cx);
        }
    }

    fn delete(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.file.deck.slides.len() < 2 {
            return self.say("The last slide stays", cx);
        }
        self.act(Op::Delete(ix), cx);
        self.say(
            format!("Slide {} deleted  ·  Ctrl-Z brings it back", ix + 1),
            cx,
        );
    }

    fn shift(&mut self, ix: usize, down: bool, cx: &mut Context<Self>) {
        let to = match down {
            true if ix + 1 < self.file.deck.slides.len() => ix + 1,
            false if ix > 0 => ix - 1,
            _ => return,
        };
        self.act(Op::Move(ix, to), cx);
    }

    fn toggle_source(&mut self, cx: &mut Context<Self>) {
        self.source = match self.source {
            Some(_) => None,
            None => Some(Source {
                whole: false,
                field: None,
            }),
        };
        cx.notify();
    }

    fn present(&mut self, presenter: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_typing(cx);
        self.settle(cx);
        self.write(cx);
        if let Some(show) = self.show.take().and_then(|(show, _)| show.upgrade()) {
            show.update(cx, |show, cx| show.leave(cx));
        }
        let Some(show) = slide_show::start(self.file.clone(), self.at, presenter, window, cx)
        else {
            return self.fail("The slides could not be shown", cx);
        };
        // Left on another slide: that one is edited.
        let left = cx.subscribe(&show, |this, _, event: &ShowEvent, cx| {
            let ShowEvent::Left(at) = event;
            this.select(*at, cx);
        });
        // Each window of the show holds it.
        self.show = Some((show.downgrade(), left));
    }

    /// Plays the transition to the next slide over the one edited.
    fn play(&mut self, cx: &mut Context<Self>) {
        let deck = &self.file.deck;
        if self.at + 1 >= deck.slides.len() {
            return;
        }
        let transition = &deck.slides[self.at].look.transition;
        if transition.play() == Play::Cut {
            return self.say("No transition: the next slide cuts straight in", cx);
        }
        if cx.reduce_motion() {
            return self.say("Motion is off: slides change without a transition", cx);
        }
        let mut stage = Stage::at(self.at);
        stage.go(self.at + 1, deck, cx.background_executor().now(), false);
        let rest = Duration::from_secs_f32(transition.seconds) + Duration::from_millis(700);
        let ends = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(rest).await;
            this.update(cx, |this, cx| {
                this.preview = None;
                cx.notify();
            })
            .ok();
        });
        self.preview = Some((stage, ends));
        cx.notify();
    }

    fn show_over(&mut self, over: Over, window: &mut Window, cx: &mut Context<Self>) {
        self.list = None;
        self.over = Some(over);
        match over {
            Over::Link(_) => {
                let focus = self.link.read(cx).focus_handle(cx);
                self.link
                    .update(cx, |field, cx| field.set_value("", window, cx));
                window.focus(&focus, cx);
            }
            Over::Image(_) => self.look_for_images(cx),
            _ => {}
        }
        cx.notify();
    }

    fn close_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(Over::Link(_)), Some(typing)) = (self.over, &self.typing) {
            let focus = typing.field.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        }
        self.over = None;
        cx.notify();
    }

    fn toggle_list(&mut self, list: List, cx: &mut Context<Self>) {
        self.list = match self.list == Some(list) {
            true => None,
            false => Some(list),
        };
        if matches!(self.list, Some(List::Image | List::PanelImage)) {
            self.look_for_images(cx);
        }
        cx.notify();
    }

    /// The images and the canvases of the deck's folder, those `.gitignore` hides left out, off the
    /// main thread.
    fn look_for_images(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder().to_path_buf();
        let found = cx.background_executor().spawn(async move {
            let (mut images, mut canvases) = (Vec::new(), Vec::new());
            let files = tree::walker(&folder)
                .max_depth(Some(DEEP))
                .build()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()));
            for entry in files {
                let list = match entry.path() {
                    path if formats::is_image(path) => &mut images,
                    path if formats::is_canvas(path) => &mut canvases,
                    _ => continue,
                };
                if list.len() < IMAGES {
                    list.extend(canvas::relative(&folder, entry.path()));
                }
                if images.len() == IMAGES && canvases.len() == IMAGES {
                    break;
                }
            }
            (images, canvases)
        });
        cx.spawn(async move |this, cx| {
            let (images, canvases) = found.await;
            this.update(cx, |this, cx| {
                this.images = images;
                this.canvases = canvases;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks the desktop for an image or a canvas, and puts it on the slide.
    fn choose_image(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            this.update(cx, |this, cx| this.put_file(paths.first(), cx))
                .ok();
        })
        .detach();
    }

    fn put_file(&mut self, path: Option<&PathBuf>, cx: &mut Context<Self>) {
        let Some(path) = path else {
            return;
        };
        if !formats::is_image(path) && !formats::is_canvas(path) {
            return self.fail("Only an image or a canvas goes on a slide", cx);
        }
        let folder = std::fs::canonicalize(self.folder());
        let folder = folder.unwrap_or(self.folder().to_path_buf());
        match canvas::relative(&folder, path) {
            Some(file) => self.act(Op::Image(self.at, Some(address(&file))), cx),
            None => self.fail("That file has no path from the deck", cx),
        }
    }

    // What is drawn.

    /// What a click runs, the view found again then.
    fn run(
        cx: &Context<Self>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        move |window, cx| {
            view.update(cx, |this, cx| {
                this.list = None;
                this.over = None;
                does(this, window, cx);
                cx.notify();
            })
            .ok();
        }
    }

    /// What a click in a list does: `op`.
    fn does(cx: &Context<Self>, op: Op) -> impl Fn(&mut Window, &mut App) + 'static {
        Self::run(cx, move |this, _, cx| this.act(op.clone(), cx))
    }

    fn layouts(
        &self,
        current: Option<Layout>,
        p: &Palette,
        cx: &Context<Self>,
        op: impl Fn(Layout) -> Op,
    ) -> AnyElement {
        let cell = |layout: Layout| {
            let pick = Self::does(cx, op(layout));
            let view = cx.entity().downgrade();
            let adds = matches!(op(layout), Op::Add(..));
            div()
                .id(ElementId::Name(format!("layout-{}", layout.name()).into()))
                .w(px(124.))
                .p(px(6.))
                .rounded(px(7.))
                .border_1()
                .border_color(match current == Some(layout) {
                    true => p.acc,
                    false => transparent_black(),
                })
                .hover(|d| d.bg(p.hover))
                .cursor_pointer()
                .role(Role::MenuItem)
                .aria_label(layout.name())
                .child(sketch(layout, 110., p))
                .child(div().pt(px(4.)).text_size(px(12.)).child(layout.name()))
                .child(
                    div()
                        .text_size(px(10.5))
                        .line_height(px(13.))
                        .text_color(p.faint)
                        .child(layout.hint()),
                )
                .on_click(move |_, window, cx| {
                    pick(window, cx);
                    // A slide added is typed at once.
                    if adds {
                        view.update(cx, |this, cx| {
                            this.finish_add(window, cx);
                        })
                        .ok();
                    }
                })
                .test_support()
        };
        div()
            .p(px(4.))
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .children(Layout::ALL.map(cell))
            .into_any_element()
    }

    fn finish_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settle(cx);
        self.sight(cx);
        self.start_typing(Part::Title, Caret::End, window, cx);
    }

    fn theme_items(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let now = self.file.theme().id;
        THEMES
            .iter()
            .map(|theme| {
                let pick = Self::does(cx, Op::Set("theme", Some(theme.id.into())));
                let lead = swatch(theme, p);
                choice(theme.name, Some(lead), theme.hint, now == theme.id, p, pick)
            })
            .collect()
    }

    fn font_items(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let now = self.file.face().id;
        FACES
            .iter()
            .map(|face| {
                let pick = Self::does(cx, Op::Set(slides::FONT, Some(face.id.into())));
                let lead = div()
                    .w(px(34.))
                    .text_size(px(17.))
                    .font_family(face.families(cx.text_system()).0)
                    .child("Aa")
                    .into_any_element();
                choice(face.name, Some(lead), face.hint, now == face.id, p, pick)
            })
            .collect()
    }

    fn image_items(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let now = self.file.deck.slides[self.at]
            .media
            .first()
            .map(|media| crate::document::decode(&media.url));
        let mut items = Vec::new();
        if self.images.is_empty() && self.canvases.is_empty() {
            items.push(caption("No image nor canvas in the deck's folder", p));
        }
        for (title, id, glyph, files) in [
            ("Images of the folder", "image", icons::IMAGE, &self.images),
            (
                "Canvases of the folder",
                "canvas",
                icons::NEW_CANVAS,
                &self.canvases,
            ),
        ] {
            if !files.is_empty() {
                items.push(caption(title, p));
            }
            for (ix, file) in files.iter().enumerate() {
                let pick = Self::does(cx, Op::Image(self.at, Some(address(file))));
                items.push(
                    MenuItem::new((id, ix), file.clone())
                        .leading(glyph)
                        .selected(now.as_deref() == Some(file.as_str()))
                        .on_click(pick)
                        .into_any_element(),
                );
            }
        }
        items.push(rule(p));
        items.push(
            MenuItem::new("image-file", "Choose a file…")
                .leading(Icon::Folder)
                .on_click(Self::run(cx, |this, _, cx| this.choose_image(cx)))
                .into_any_element(),
        );
        if let Some(now) = &now {
            let remove = match formats::is_canvas(Path::new(now)) {
                true => "Remove the canvas",
                false => "Remove the image",
            };
            items.push(
                MenuItem::new("image-remove", remove)
                    .leading(Icon::Trash)
                    .on_click(Self::does(cx, Op::Image(self.at, None)))
                    .into_any_element(),
            );
        }
        items
    }

    /// The transitions, for the whole deck or for the slide shown.
    fn transition_items(&self, deck: bool, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let settings = &self.file.deck.settings.look.transition;
        let slide = &self.file.deck.slides[self.at];
        let own = slide.own("transition").is_some();
        let now = if deck {
            settings
        } else {
            &slide.look.transition
        };
        let at = self.at;
        let set = move |value: Option<String>| match deck {
            true => Op::Set("transition", value),
            false => Op::SetOwn(at, "transition", value),
        };
        let mut items = Vec::new();
        if !deck {
            let hint = said(settings);
            let pick = Self::does(cx, set(None));
            items.push(choice("As the deck", None, hint, !own, p, pick));
            items.push(rule(p));
        }
        for (name, label, hint) in [
            ("none", "None", "The next slide cuts straight in"),
            ("fade", "Fade", "A cross-fade"),
            ("slide", "Slide", "The next pushes this one off to the side"),
        ] {
            let written = Transition::new(name, now.seconds).written();
            let chosen = (deck || own) && now.name == name;
            let pick = Self::does(cx, set(Some(written)));
            items.push(choice(label, None, hint, chosen, p, pick));
        }
        items.push(rule(p));
        let durations = DURATIONS.map(|seconds| {
            let written = Transition::new(&now.name, seconds).written();
            let pick = Self::does(cx, set(Some(written)));
            let chosen = (now.seconds - seconds).abs() < 0.001;
            Button::choice(
                ElementId::Name(format!("duration-{seconds}").into()),
                format!("{seconds} s"),
                chosen,
            )
            .disabled(now.play() == Play::Cut)
            .on_click(move |_, window, cx| pick(window, cx))
        });
        items.push(
            div()
                .px(px(9.))
                .py(px(4.))
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(12.))
                .text_color(p.mute)
                .child("Duration")
                .children(durations)
                .into_any_element(),
        );
        let why = match deck {
            true => "Every slide's, unless a slide says otherwise.",
            false => "Played when leaving this slide, and backwards when coming back to it.",
        };
        items.push(caption(why, p));
        items
    }

    fn paginate_items(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let slide = &self.file.deck.slides[self.at];
        let own = slide.own("paginate").is_some();
        let shows = slide.look.paginate.shows();
        let deck = match self.file.deck.settings.look.paginate.shows() {
            true => "The deck shows them",
            false => "The deck hides them",
        };
        [
            ("As the deck", deck, None, !own),
            (
                "Shown",
                "The number in the corner",
                Some("true"),
                own && shows,
            ),
            (
                "Hidden",
                "No number on this slide",
                Some("false"),
                own && !shows,
            ),
        ]
        .into_iter()
        .map(|(label, hint, value, chosen)| {
            let op = Op::SetOwn(self.at, "paginate", value.map(str::to_string));
            choice(label, None, hint, chosen, p, Self::does(cx, op))
        })
        .collect()
    }

    /// A button and the list it opens.
    fn dropdown(
        &self,
        list: List,
        id: &'static str,
        label: impl Into<SharedString>,
        items: impl FnOnce() -> Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> Dropdown {
        let open = self.list == Some(list);
        let view = cx.entity().downgrade();
        // Built only while it is open: a list is not drawn at every frame for nothing.
        let items = if open { items() } else { Vec::new() };
        Dropdown::new(id, label)
            .open(open)
            .items(items)
            .on_toggle(move |_, cx| {
                view.update(cx, |this, cx| this.toggle_list(list, cx)).ok();
            })
    }

    fn toolbar(&self, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let slide = &self.file.deck.slides[self.at];
        let layout = slide.layout();
        let at = self.at;
        let formats = Format::ALL.map(|format| {
            let why = self.blocked(format, cx);
            let glyph = match format {
                Format::Bold => icons::BOLD,
                Format::Italic => icons::ITALIC,
                Format::Heading => icons::HEADING,
                Format::List => icons::LIST,
                Format::Code => icons::RAW,
                Format::Link => icons::LINK,
            };
            let tip = match why {
                Some(why) => format!("{} unavailable: {why}", format.name()),
                None => format.tip().to_string(),
            };
            let does = cx
                .listener(move |this, _: &ClickEvent, window, cx| this.format(format, window, cx));
            div()
                .rounded(px(7.))
                .when(why.is_none() && self.is_on(format, cx), |d| d.bg(p.sel))
                .child(
                    Button::icon(
                        ElementId::Name(format!("format-{}", format.name()).into()),
                        glyph,
                        tip,
                    )
                    .disabled(why.is_some())
                    .on_click(does),
                )
        });
        let formats = div()
            .flex_none()
            .flex()
            .gap(px(2.))
            // The field typed keeps the keys, and its selection, under the press.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .children(formats);
        let act = |id: &'static str,
                   glyph: Icon,
                   tip: &'static str,
                   does: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            Button::icon(id, glyph, tip).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| does(this, window, cx)),
            )
        };
        div()
            .flex_none()
            .px(space::LG)
            .py(px(6.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(p.line)
            .ui_text()
            .child(formats)
            .child(
                self.dropdown(
                    List::Image,
                    "slide-image",
                    "Image or canvas",
                    || self.image_items(p, cx),
                    cx,
                )
                .leading(icons::IMAGE),
            )
            .child(div().flex_none().w(px(1.)).h(px(18.)).mx(px(4.)).bg(p.line))
            .child(
                self.dropdown(
                    List::Layout,
                    "slide-layout",
                    layout.name(),
                    || vec![self.layouts(Some(layout), p, cx, move |l| Op::Layout(at, l))],
                    cx,
                )
                .leading(icons::SLIDE_LAYOUT)
                .width(px(404.)),
            )
            .child(
                self.dropdown(
                    List::Theme,
                    "deck-theme",
                    self.file.theme().name,
                    || self.theme_items(p, cx),
                    cx,
                )
                .leading(icons::LOOK),
            )
            .child(
                self.dropdown(
                    List::Font,
                    "deck-font",
                    self.file.face().name,
                    || self.font_items(p, cx),
                    cx,
                )
                .leading(icons::TEXT_CARD),
            )
            .child(div().flex_1())
            .child(act(
                "slide-source",
                icons::SOURCE,
                "The slide's Markdown and its settings  Ctrl-Shift-U",
                |this, _, cx| this.toggle_source(cx),
            ))
            .child(act(
                "present-notes",
                icons::PRESENTER,
                "Present with the presenter's view  Shift-F5",
                |this, window, cx| this.present(true, window, cx),
            ))
            .child(
                Button::primary("present", "Present")
                    .leading(Icon::Play)
                    .tooltip("Present from this slide  F5")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.present(false, window, cx)
                    })),
            )
            .into_any_element()
    }

    fn thumbs(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let count = self.file.deck.slides.len();
        let head = div()
            .flex_none()
            .h(px(36.))
            .pl(px(14.))
            .pr(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .ui_text()
            .text_size(px(12.))
            .text_color(p.mute)
            .child(match count {
                1 => "1 slide".to_string(),
                _ => format!("{count} slides"),
            })
            .child(
                Button::icon(
                    "add-slide",
                    Icon::Plus,
                    "Add a slide after this one  Ctrl-M",
                )
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    this.show_over(Over::Add(this.at, event.position()), window, cx)
                })),
            );
        div()
            .flex_none()
            .w(px(LIST))
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(p.line)
            .bg(p.side)
            .child(head)
            .child(
                div().flex_1().min_h_0().relative().overflow_hidden().child(
                    uniform_list(
                        "slides",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                            // One alone is the list measuring its rows.
                            if range.len() > 1 {
                                this.boards.keep(Spot::List, |ix| range.contains(&ix));
                            }
                            range
                                .map(|ix| {
                                    let thumb = this.thumb(ix, window, cx);
                                    this.opened(ix, thumb)
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    // The rows under a place still opening are drawn above their own: the list
                    // is longer by as much, for those that come up at its foot, and ends its
                    // scroll where they do.
                    .bottom(px(-self.shut))
                    .track_scroll(&self.thumbs),
                ),
            )
            .into_any_element()
    }

    /// The row `thumb` of the slide `ix` where it is while places open in the list, whose rows are
    /// all as high: a new one cut to what it has opened, those under it that much higher.
    fn opened(&self, ix: usize, thumb: AnyElement) -> AnyElement {
        if self.shut == 0. {
            return thumb;
        }
        let (row, now) = (self.row(), self.drawn_at);
        let open = self.opening.open(ix, now);
        div()
            .relative()
            .w_full()
            .h(px(row))
            .child(
                div()
                    .absolute()
                    .top(px(-self.opening.shut(ix, now) * row))
                    .left_0()
                    .right_0()
                    .h(px(row * open))
                    .when(open < 1., |d| d.overflow_hidden().opacity(open))
                    .child(thumb),
            )
            .into_any_element()
    }

    fn thumb(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let current = ix == self.at;
        let (width, height) = self.file.size();
        let scale = THUMB / width;
        let file = self.file.clone();
        self.boards.ready(&file, ix, Spot::List, scale, cx);
        let slide = slide_draw::slide(
            &file,
            ix,
            scale,
            self.art(Spot::List),
            &slide_draw::Plain,
            false,
            cx,
        );
        let of = cx.entity_id();
        let (acc, line) = (p.acc, p.line);
        let title = self.file.deck.field(ix, Part::Title);
        let row = div()
            .id(("thumb", ix))
            .w_full()
            .h(px(height * scale + THUMB_ROOM))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .border_y_2()
            .border_color(transparent_black())
            .child(
                div()
                    .w(px(16.))
                    .flex_none()
                    .self_start()
                    .pt(px(6.))
                    .text_size(px(11.))
                    .text_right()
                    .text_color(if current { acc } else { p.faint })
                    .child((ix + 1).to_string()),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(THUMB))
                    .h(px(height * scale))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .child(slide)
                    // Over the slide: its texts take no click, and its frame is whole.
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(5.))
                            .map(|d| match current {
                                true => d.border_2().border_color(acc),
                                false => d.border_1().border_color(line),
                            }),
                    ),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(ix, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.select(ix, cx);
                    this.show_over(Over::Slide(ix, event.position), window, cx);
                }),
            )
            .on_drag(Dragged { from: ix, of }, |dragged, _, _, cx| {
                let dragged = dragged.clone();
                cx.new(|_| dragged)
            })
            // A line where it would go: above when it goes up, under when it goes down.
            .drag_over::<Dragged>(move |style, dragged, _, _| {
                match dragged.of == of && dragged.from != ix {
                    true => style.border_color(acc),
                    false => style,
                }
            })
            .on_drop(cx.listener(move |this, dragged: &Dragged, _, cx| {
                if dragged.of == cx.entity_id() && dragged.from != ix {
                    this.act(Op::Move(dragged.from, ix), cx);
                }
            }));
        kit::list_option(row, format!("Slide {}", ix + 1), title, current)
            .test_support()
            .into_any_element()
    }

    /// The slide edited, its fields typed in place.
    fn stage(&self, width: f32, height: f32, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let scale = self.file.fit(width, height);
        let (wide, high) = self.file.size();
        let dress = Editing {
            view: self,
            scale,
            p: self.file.palette(self.at),
            cx,
        };
        let art = self.art(Spot::Stage);
        let slide = slide_draw::slide(&self.file, self.at, scale, art, &dress, true, cx);
        let (width, height) = (wide * scale, high * scale);
        // In its frame, over its own ground: a dark deck in a light window would flash.
        let ground = dress.p.bg;
        let slide = div()
            .size_full()
            .opacity(self.arrival.look(self.drawn_at).opacity)
            .child(slide);
        let preview = self.preview.as_ref().map(|(stage, _)| {
            let now = cx.background_executor().now();
            div().absolute().inset_0().occlude().child(stage.draw(
                &self.file,
                width,
                height,
                self.art(Spot::Preview),
                now,
                cx,
            ))
        });
        div()
            .id("slide-stage")
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(p.line)
            .bg(ground)
            .child(slide)
            .children(preview)
            // An image or a canvas let go on the slide.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.put_file(paths.paths().first(), cx)
            }))
            .test_support()
            .into_any_element()
    }

    fn notes(&self, width: f32, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let typing = self
            .typing
            .as_ref()
            .filter(|typing| typing.part == Part::Notes);
        let text = self.file.deck.field(self.at, Part::Notes);
        let content = match typing {
            Some(typing) => div()
                .key_context("SlideField")
                .child(typing.field.clone())
                .into_any_element(),
            None if text.is_empty() => div()
                .text_color(p.faint)
                .child("What to say on this slide…")
                .into_any_element(),
            None => div().child(text).into_any_element(),
        };
        div()
            .w(px(width))
            .pt(px(14.))
            .pb(px(26.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .ui_text()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(12.))
                    .text_color(p.mute)
                    .child("Speaker notes")
                    .child("Shown in the presenter's view, never on the slide"),
            )
            .child(
                div()
                    .id("slide-notes")
                    .min_h(px(84.))
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .bg(p.card)
                    .border_1()
                    .border_color(if typing.is_some() { p.acc } else { p.line })
                    .cursor(CursorStyle::IBeam)
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(p.text)
                    .child(content)
                    .when(typing.is_none(), |d| {
                        d.on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                            let caret = Caret::At(event.position());
                            this.start_typing(Part::Notes, caret, window, cx)
                        }))
                    })
                    .test_support(),
            )
            .into_any_element()
    }

    /// The source panel: the slide's settings as controls, and its Markdown; or the whole file.
    fn panel(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let whole = self.source.as_ref().is_some_and(|source| source.whole);
        let deck = &self.file.deck;
        let text = match whole {
            true => deck.text.clone(),
            false => deck.content(self.at),
        };
        let field = self.source.as_mut().map(|source| match &mut source.field {
            Some((field, was)) => {
                if *was != text {
                    let given = text.clone();
                    field.update(cx, |field, cx| field.set_value(given, window, cx));
                    *was = text;
                }
                field.clone()
            }
            none => {
                let field = reader::read_only("md", &text, false, p.side, window, cx);
                *none = Some((field.clone(), text));
                field
            }
        });
        let deck = &self.file.deck;
        let slide = &deck.slides[self.at];
        let (at, count) = (self.at, deck.slides.len());
        let config = cx.global::<Config>();
        let editor = div()
            .flex_1()
            .min_h(px(120.))
            .px(px(12.))
            .py(px(8.))
            .font_family(config.code_font.clone())
            .text_size(px(12.))
            .line_height(px(18.))
            .children(field.map(|field| Editor::new(&field)));
        let head = div()
            .flex_none()
            .h(px(40.))
            .pl(px(12.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(p.line)
            .text_size(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(p.mute)
                    .child(match whole {
                        true => "Whole file, as stored".to_string(),
                        false => format!("Slide {} of {count}", at + 1),
                    }),
            )
            .child(
                Button::quiet(
                    "source-whole",
                    match whole {
                        true => format!("Slide {}", at + 1),
                        false => "Whole file".to_string(),
                    },
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(source) = &mut this.source {
                        source.whole = !source.whole;
                    }
                    cx.notify();
                })),
            )
            .child(
                Button::icon("source-close", Icon::Close, "Close  Ctrl-Shift-U")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_source(cx))),
            );
        let panel = div()
            .flex_none()
            .w(px(PANEL))
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(p.line)
            .bg(p.side)
            .ui_text()
            .text_color(p.text)
            .child(head);
        if whole {
            return panel.child(editor).into_any_element();
        }
        let row = |label: &'static str, control: AnyElement| {
            div()
                .min_h(px(34.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_none()
                        .w(px(124.))
                        .text_size(px(12.))
                        .text_color(p.mute)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .child(control),
                )
        };
        let settings = &deck.settings;
        let paginate = settings.look.paginate.shows();
        let summary = format!(
            "{} · {} · {} · {}",
            self.file.theme().name,
            self.file.face().name,
            if paginate {
                "page numbers"
            } else {
                "no page numbers"
            },
            said(&settings.look.transition)
        );
        let open = self.deck_open;
        let deck_rows = open.then(|| {
            let toggled = if paginate { "false" } else { "true" };
            let numbers =
                Button::secondary("deck-paginate", if paginate { "Shown" } else { "Hidden" })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.act(Op::Set("paginate", Some(toggled.into())), cx)
                    }));
            let focused = self.footer.read(cx).focus_handle(cx).is_focused(window);
            let frame = div()
                .id("deck-footer")
                .w_full()
                .h(px(28.))
                .px(px(8.))
                .rounded(px(7.))
                .bg(p.field)
                .flex()
                .items_center();
            let frame = kit::text_input(frame, &self.footer, "Footer", window, cx);
            let footer = focus_frame("deck-footer", frame, focused, window, cx)
                .child(Input::new(&self.footer));
            div()
                .px(px(12.))
                .pb(px(10.))
                .child(row(
                    "Theme",
                    self.dropdown(
                        List::PanelTheme,
                        "panel-theme",
                        self.file.theme().name,
                        || self.theme_items(p, cx),
                        cx,
                    )
                    .into_any_element(),
                ))
                .child(row(
                    "Font",
                    self.dropdown(
                        List::PanelFont,
                        "panel-font",
                        self.file.face().name,
                        || self.font_items(p, cx),
                        cx,
                    )
                    .into_any_element(),
                ))
                .child(row("Page numbers", numbers.into_any_element()))
                .child(row("Footer", footer.into_any_element()))
                .child(row(
                    "Transition",
                    self.dropdown(
                        List::DeckTransition,
                        "deck-transition",
                        said(&settings.look.transition),
                        || self.transition_items(true, p, cx),
                        cx,
                    )
                    .width(px(300.))
                    .into_any_element(),
                ))
        });
        let deck_box = div()
            .flex_none()
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .id("deck-settings")
                    .px(px(12.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .role(Role::Button)
                    .aria_label("Deck")
                    .aria_expanded(open)
                    .child(if open { "▾" } else { "▸" })
                    .child(div().flex_none().medium().child("Deck"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(p.faint)
                            .child(summary),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.deck_open = !this.deck_open;
                        cx.notify();
                    }))
                    .test_support(),
            )
            .children(deck_rows);

        let layout = slide.layout();
        let image = slide.media.first().map_or("None".to_string(), |media| {
            crate::document::decode(&media.url)
        });
        let number = match (slide.own("paginate"), slide.look.paginate) {
            (None, now) => match now.shows() {
                true => "As the deck: shown",
                false => "As the deck: hidden",
            },
            (Some(_), Paginate::Shown | Paginate::Hold) => "Shown",
            (Some(_), _) => "Hidden",
        };
        let transition = match at + 1 < count {
            false => div()
                .text_size(px(12.))
                .text_color(p.faint)
                .child("None: the last slide")
                .into_any_element(),
            true => {
                let now = said(&slide.look.transition);
                let label = match slide.own("transition") {
                    Some(_) => now,
                    None => format!("As the deck: {now}"),
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        self.dropdown(
                            List::Transition,
                            "slide-transition",
                            label,
                            || self.transition_items(false, p, cx),
                            cx,
                        )
                        .width(px(300.)),
                    )
                    .child(
                        Button::icon("play-transition", Icon::Play, "Play it on the slide")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.play(cx))),
                    )
                    .into_any_element()
            }
        };
        let slide_box = div()
            .flex_none()
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(p.line)
            .child(row(
                "Layout",
                self.dropdown(
                    List::PanelLayout,
                    "panel-layout",
                    layout.name(),
                    || vec![self.layouts(Some(layout), p, cx, move |l| Op::Layout(at, l))],
                    cx,
                )
                .width(px(404.))
                .into_any_element(),
            ))
            .when(layout.shows_image(), |d| {
                d.child(row(
                    "Image or canvas",
                    self.dropdown(
                        List::PanelImage,
                        "panel-image",
                        image,
                        || self.image_items(p, cx),
                        cx,
                    )
                    .into_any_element(),
                ))
            })
            .child(row(
                "Page number",
                self.dropdown(
                    List::Paginate,
                    "slide-paginate",
                    number,
                    || self.paginate_items(p, cx),
                    cx,
                )
                .into_any_element(),
            ))
            .child(row("Transition to next", transition));
        panel
            .child(deck_box)
            .child(slide_box)
            .child(
                div()
                    .flex_none()
                    .px(px(12.))
                    .pt(px(10.))
                    .flex()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(p.faint)
                    .child("MARKDOWN")
                    .child("read only"),
            )
            .child(editor)
            .into_any_element()
    }

    /// The menu opened under the pointer, over the window.
    fn overlay(&self, p: &Palette, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let over = self.over?;
        let (at, width, items) = match over {
            Over::Add(ix, at) => {
                let title = format!("New slide after {}: its layout", ix + 1);
                let layouts = self.layouts(None, p, cx, move |layout| Op::Add(ix, layout));
                (at, 404., vec![caption(title, p), layouts])
            }
            Over::SlideLayout(ix, at) => {
                let title = format!("Layout of slide {}", ix + 1);
                let now = self.file.deck.slides.get(ix)?.layout();
                let layouts = self.layouts(Some(now), p, cx, move |layout| Op::Layout(ix, layout));
                (at, 404., vec![caption(title, p), layouts])
            }
            Over::Image(at) => (at, 300., self.image_items(p, cx)),
            Over::Link(at) => {
                let frame = div()
                    .id("link-address")
                    .flex_1()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .bg(p.field)
                    .border_1()
                    .border_color(p.focus_line)
                    .flex()
                    .items_center();
                let field = kit::text_input(frame, &self.link, "Address", window, cx)
                    .child(Input::new(&self.link));
                let put = Button::primary("put-link", "Link").on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.put_link(window, cx)),
                );
                let row = div()
                    .p(px(4.))
                    .flex()
                    .gap(px(6.))
                    .child(field)
                    .child(put)
                    .into_any_element();
                (at, 360., vec![row])
            }
            Over::Slide(ix, at) => {
                let count = self.file.deck.slides.len();
                let item =
                    |id: &'static str, label: &'static str, glyph: Icon, key: &'static str| {
                        let item = MenuItem::new(id, label).leading(glyph);
                        match key {
                            "" => item,
                            key => item.note(key),
                        }
                    };
                let layout = Self::run(cx, move |this, window, cx| {
                    this.show_over(Over::SlideLayout(ix, at), window, cx)
                });
                let add = Self::run(cx, move |this, window, cx| {
                    this.show_over(Over::Add(ix, at), window, cx)
                });
                let up = item("move-up", "Move up", Icon::ChevronUp, "Alt-↑");
                let up = match ix > 0 {
                    true => {
                        up.on_click(Self::run(cx, move |this, _, cx| this.shift(ix, false, cx)))
                    }
                    false => up,
                };
                let down = item("move-down", "Move down", Icon::Chevron, "Alt-↓");
                let down = match ix + 1 < count {
                    true => {
                        down.on_click(Self::run(cx, move |this, _, cx| this.shift(ix, true, cx)))
                    }
                    false => down,
                };
                let delete = item("delete-slide", "Delete", Icon::Trash, "Delete");
                let delete = match count > 1 {
                    true => delete
                        .danger()
                        .on_click(Self::run(cx, move |this, _, cx| this.delete(ix, cx))),
                    false => delete,
                };
                let items = vec![
                    item("duplicate-slide", "Duplicate", icons::DUPLICATE, "Ctrl-D")
                        .on_click(Self::does(cx, Op::Duplicate(ix)))
                        .into_any_element(),
                    item("change-layout", "Change layout…", icons::SLIDE_LAYOUT, "")
                        .on_click(layout)
                        .into_any_element(),
                    item("slide-after", "New slide after", Icon::Plus, "Ctrl-M")
                        .on_click(add)
                        .into_any_element(),
                    rule(p),
                    up.into_any_element(),
                    down.into_any_element(),
                    rule(p),
                    delete.into_any_element(),
                ];
                (at, 220., items)
            }
        };
        let viewport = window.viewport_size();
        let close =
            |this: &mut Self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
                window.prevent_default();
                this.close_over(window, cx)
            };
        let backdrop = anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("slides-backdrop")
                .w(viewport.width)
                .h(viewport.height)
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close)),
        );
        let panel = div()
            .id("slides-menu")
            .role(Role::Menu)
            .occlude()
            .w(px(width))
            .max_h(viewport.height - px(16.))
            .overflow_y_scroll()
            .p(px(4.))
            .rounded(px(10.))
            .bg(p.card)
            .border_1()
            .border_color(p.line2)
            .shadow(vec![BoxShadow {
                color: p.shadow.opacity(0.5),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .ui_text()
            .text_color(p.text)
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close_over(window, cx);
                }
            }))
            // As high as they are, scrolled in a window lower than that.
            .child(div().flex_none().flex().flex_col().children(items))
            .test_support();
        Some(
            deferred(
                div()
                    .child(backdrop)
                    .child(anchored().position(at).snap_to_window().child(panel)),
            )
            .priority(layer::LIST)
            .into_any_element(),
        )
    }
}

/// The themes said not to be Rature's, each with its deck.
#[derive(Default)]
struct ThemesTold(HashSet<(PathBuf, String)>);

impl Global for ThemesTold {}

/// Says that the deck's theme is not one of Rature's, once: not again when the deck is back from its
/// raw view, or opened again.
fn tell_theme(path: &Path, file: &DeckFile, cx: &mut App) {
    let named = &file.deck.settings.theme;
    let (theme, known) = Theme::of(named);
    let deck = (path.to_path_buf(), named.clone());
    if known || !cx.default_global::<ThemesTold>().0.insert(deck) {
        return;
    }
    toast(
        Toast::success(format!("The theme {named} is not Rature's"))
            .detail(format!("Drawn in {}; the file keeps its own", theme.name)),
        cx,
    );
}

/// A file's path as an address in a slide: what would end it, or start its anchor, escaped.
fn address(file: &str) -> String {
    file.replace('%', "%25")
        .replace('#', "%23")
        .replace('?', "%3F")
}

/// A transition as it is said.
fn said(transition: &Transition) -> String {
    let name = match transition.name.as_str() {
        "none" | "" => return "None".to_string(),
        "fade" => "Fade",
        "slide" => "Slide",
        other => other,
    };
    format!("{name}, {} s", transition.seconds)
}

/// A line of a list that says something, and is not chosen.
fn caption(text: impl Into<SharedString>, p: &Palette) -> AnyElement {
    div()
        .px(px(9.))
        .py(px(5.))
        .text_size(px(11.))
        .line_height(px(15.))
        .text_color(p.faint)
        .child(text.into())
        .into_any_element()
}

fn rule(p: &Palette) -> AnyElement {
    div()
        .h(px(1.))
        .mx(px(2.))
        .my(px(4.))
        .bg(p.line)
        .into_any_element()
}

/// A choice of a list: what it looks like, its name, a line about it, and a mark when it is the one.
fn choice(
    name: &'static str,
    lead: Option<AnyElement>,
    hint: impl Into<SharedString>,
    chosen: bool,
    p: &Palette,
    pick: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let hint = hint.into();
    let row = div()
        .id(ElementId::Name(format!("choice-{name}").into()))
        .px(px(9.))
        .py(px(6.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(9.))
        .cursor_pointer()
        .hover(|d| d.bg(p.hover))
        .children(lead)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_color(p.text).child(name))
                .child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .text_color(p.faint)
                        .child(hint.clone()),
                ),
        )
        .children(chosen.then(|| icon(Icon::Check).size(px(14.)).text_color(p.acc)))
        .on_click(move |_, window, cx| pick(window, cx));
    kit::list_option(row, name, hint, chosen)
        .test_support()
        .into_any_element()
}

/// A theme in small: its background, a line of its text and one of its accent.
fn swatch(theme: &Theme, p: &Palette) -> AnyElement {
    let line = |top: f32, width: f32, color: Hsla| {
        div()
            .absolute()
            .left(px(5.))
            .top(px(top))
            .w(px(width))
            .h(px(2.))
            .rounded(px(1.))
            .bg(color)
    };
    div()
        .relative()
        .flex_none()
        .w(px(34.))
        .h(px(20.))
        .rounded(px(4.))
        .border_1()
        .border_color(p.line2)
        .bg(theme.background())
        .child(line(5., 17., theme.text()))
        .child(line(11., 11., theme.accent()))
        .into_any_element()
}

/// A layout in small, `width` wide.
fn sketch(layout: Layout, width: f32, p: &Palette) -> AnyElement {
    let k = width / 108.;
    let (ink, soft, image) = (p.mute, p.mute.opacity(0.45), p.mute.opacity(0.28));
    let block = |(x, y, w, h): (f32, f32, f32, f32), color: Hsla| {
        div()
            .absolute()
            .left(px(x * k))
            .top(px(y * k))
            .w(px(w * k))
            .h(px(h * k))
            .rounded(px(1.5 * k))
            .bg(color)
    };
    let lines = |x: f32, w: f32| [22., 30., 38.].map(|y| block((x, y, w, 3.), soft));
    let mut blocks = Vec::new();
    match layout {
        Layout::Title => {
            blocks.push(block((14., 22., 60., 7.), ink));
            blocks.push(block((14., 34., 40., 4.), soft));
        }
        Layout::Text => {
            blocks.push(block((10., 9., 50., 6.), ink));
            blocks.extend(lines(10., 80.));
        }
        Layout::Columns => {
            blocks.push(block((10., 9., 50., 6.), ink));
            blocks.extend(lines(10., 38.));
            blocks.extend(lines(58., 38.));
        }
        Layout::ImageText => {
            blocks.push(block((8., 12., 40., 5.), ink));
            blocks.extend(lines(8., 40.));
            blocks.push(block((62., 0., 46., 61.), image));
        }
        Layout::Image => {
            blocks.push(block((0., 0., 108., 61.), image));
            blocks.push(block((10., 46., 44., 5.), ink));
        }
    }
    div()
        .relative()
        .w(px(width))
        .h(px(61. * k))
        .rounded(px(4.))
        .overflow_hidden()
        .bg(p.card2)
        .children(blocks)
        .into_any_element()
}

/// What the editor puts around the pieces of the slide: a frame that shows where they are typed,
/// their placeholder while they are empty, and the field itself while it is typed.
struct Editing<'a, 'b> {
    view: &'a SlidesView,
    scale: f32,
    p: Palette,
    cx: &'a Context<'b, SlidesView>,
}

impl Dress for Editing<'_, '_> {
    fn field(&self, part: Part, wide: f32, drawn: Option<AnyElement>) -> Option<AnyElement> {
        let (view, cx, p) = (self.view, self.cx, self.p);
        let layout = view.file.deck.slides[view.at].layout();
        let typing = view
            .typing
            .as_ref()
            .filter(|typing| typing.part == part && typing.slide == view.at);
        let content = match (typing, drawn) {
            (Some(typing), _) => {
                typing.field.read(cx).across(Some(wide));
                slide_draw::styled(part, layout, &view.file, self.scale, cx)
                    .key_context("SlideField")
                    .child(typing.field.clone())
                    .into_any_element()
            }
            (None, Some(drawn)) => drawn,
            (None, None) => slide_draw::styled(part, layout, &view.file, self.scale, cx)
                .text_color(p.mute.opacity(0.7))
                .child(match (part, layout) {
                    (Part::Title, Layout::Image) => "Caption (optional)",
                    (Part::Title, _) => "Title",
                    (Part::Body, Layout::Title) => "A line under it",
                    (Part::Body, Layout::Columns) => "Left column",
                    (Part::Body, Layout::ImageText) => "Text beside it",
                    (Part::Right, _) => "Right column",
                    _ => "Text, a list, code…",
                })
                .into_any_element(),
        };
        let group = SharedString::from(format!("slide-field-{part:?}"));
        let around = px(-6. * self.scale);
        let ring = div()
            .absolute()
            .top(around)
            .bottom(around)
            .left(around)
            .right(around)
            .rounded(px(8. * self.scale))
            .border_2()
            .map(|d| match typing.is_some() {
                true => d.border_color(p.acc.opacity(0.55)),
                false => d
                    .border_color(transparent_black())
                    .group_hover(group.clone(), |s| s.border_color(p.line)),
            });
        Some(
            div()
                .id(ElementId::Name(group.clone()))
                .group(group)
                .relative()
                .w_full()
                .when(part != Part::Title && layout != Layout::Title, |d| {
                    d.min_h(px(120. * self.scale))
                })
                .cursor(CursorStyle::IBeam)
                .child(content)
                .child(ring)
                .when(typing.is_none(), |d| {
                    d.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        // The picture under it is not asked for.
                        cx.stop_propagation();
                        let link = this.clicked_link.take();
                        match link.filter(|_| event.modifiers().secondary()) {
                            Some(link) => this.follow(&link, window, cx),
                            None => {
                                let caret = Caret::At(event.position());
                                this.start_typing(part, caret, window, cx)
                            }
                        }
                    }))
                })
                .test_support()
                .into_any_element(),
        )
    }

    fn image(&self, drawn: Option<AnyElement>) -> Option<AnyElement> {
        let p = self.p;
        let empty = drawn.is_none();
        let content = drawn.unwrap_or_else(|| {
            div()
                .absolute()
                .inset(px(24. * self.scale))
                .rounded(px(14. * self.scale))
                .border_2()
                .border_dashed()
                .border_color(p.line)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(24. * self.scale))
                .line_height(px(34. * self.scale))
                .text_color(p.mute)
                .child("Click to choose a picture or a canvas")
                .into_any_element()
        });
        let opens = self.cx.listener(|this, event: &ClickEvent, window, cx| {
            if !this.refuses(cx) {
                this.show_over(Over::Image(event.position()), window, cx)
            }
        });
        Some(
            div()
                .id("slide-picture")
                .map(|d| match empty {
                    true => d.relative().size_full(),
                    false => d.absolute().inset_0(),
                })
                .child(content)
                // The slide's own image: under its text, which is clicked to be typed.
                .on_click(opens)
                .test_support()
                .into_any_element(),
        )
    }
}

impl Host for SlidesView {
    fn link_clicked(&mut self, link: String) {
        self.clicked_link = Some(link);
    }

    fn follow(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        SlidesView::follow(self, link, window, cx);
    }

    fn summary_clicked(&mut self, key: &str, cx: &mut Context<Self>) {
        self.clicked_link = None;
        self.drawn.toggle(key);
        cx.notify();
    }

    fn copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.say(what.to_string(), cx);
    }
}

impl Render for SlidesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Unless something else took them: the tree, the footer's field.
        if std::mem::take(&mut self.refocus) && window.focused(cx).is_none() {
            window.focus(&self.page.clone(), cx);
        }
        // The footer changed by another program, or undone.
        let footer = self.file.deck.settings.look.footer.clone();
        let field = self.footer.read(cx);
        let shown = field.focus_handle(cx).is_focused(window) || *field.value() == *footer;
        if !shown {
            self.footer
                .update(cx, |field, cx| field.set_value(footer, window, cx));
        }
        let now = cx.background_executor().now();
        if self
            .preview
            .as_ref()
            .is_some_and(|(stage, _)| stage.is_running(now))
        {
            window.request_animation_frame();
        }
        self.step_motion(now, window);
        let p = palette(cx);
        let (width, height) = (f32::from(self.room.width), f32::from(self.room.height));
        let width = (width - 56.).clamp(160., WIDEST);
        let height = (height - NOTES).max(120.);
        let scale = self.file.fit(width, height);
        let drawn_width = self.file.size().0 * scale;
        let toolbar = self.toolbar(&p, cx);
        let thumbs = self.thumbs(&p, cx);
        self.ready(scale, cx);
        let stage = self.stage(width, height, &p, cx);
        let notes = self.notes(drawn_width, &p, cx);
        let sourced = self.source.is_some();
        let panel = sourced.then(|| self.panel(&p, window, cx));
        let overlay = self.overlay(&p, window, cx);
        let view = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                view.update(cx, |this, cx| {
                    if this.room != bounds.size {
                        this.room = bounds.size;
                        // Asked for while the window draws, another frame would be forgotten.
                        let view = cx.entity().downgrade();
                        cx.defer(move |cx| {
                            view.update(cx, |_, cx| cx.notify()).ok();
                        });
                    }
                })
                .ok();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .id("slide-editor")
            .size_full()
            .flex()
            .bg(p.bg)
            .child(thumbs)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(toolbar)
                    .child(
                        div().flex_1().min_h_0().relative().child(measure).child(
                            div()
                                .id("slide-center")
                                .size_full()
                                .overflow_y_scroll()
                                .pt(px(22.))
                                .flex()
                                .flex_col()
                                .items_center()
                                .child(stage)
                                .child(notes),
                        ),
                    ),
            )
            .children(panel)
            .children(overlay)
    }
}

#[cfg(test)]
impl SlidesView {
    /// The editor of the source panel, once drawn.
    pub fn source_field(&self) -> Option<Entity<EditorState>> {
        let (field, _) = self.source.as_ref()?.field.as_ref()?;
        Some(field.clone())
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude would bring its own `test` attribute.
    use super::{Op, SlidesView, Spot, address};
    use crate::canvas_view::zoom_tests::scenes;
    use crate::config::Config;
    use crate::instance::Ask;
    use crate::slide_draw::DeckFile;
    use crate::slides::{self, Deck, Layout, Part};
    use crate::state::State;
    use crate::workspace::Workspace;
    use crate::{document, windows};
    use gpui_design_system::motion::PANEL;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{
        AnyWindowHandle, DisplayId, ElementId, Entity, TestAppContext, VisualTestContext, point,
        px, size,
    };
    use gpui_kit::{ClipboardItem, ExternalPaths, FileDropEvent, Modifiers, Role, ScrollDelta};
    use std::cell::Cell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;

    const DECK: &str = "---\nmarp: true\ntheme: moss\n---\n\n# Season\n\nThe plan\n\n---\n\n<!-- _transition: fade 1s -->\n\n# Beds\n\n- One\n- Two\n\n<!-- Smile -->\n\n---\n\n# End\n";

    /// A folder with a deck, removed at the end.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Folder {
        fn deck(&self) -> PathBuf {
            self.0.join("deck.md")
        }

        fn text(&self) -> String {
            std::fs::read_to_string(self.deck()).unwrap()
        }
    }

    fn folder(name: &str, text: &str) -> Folder {
        let folder =
            std::env::temp_dir().join(format!("rature-deck-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let folder = Folder(folder.canonicalize().unwrap());
        std::fs::write(folder.deck(), text).unwrap();
        folder
    }

    /// A window of Rature on GPUI's test platform, the file at `path` opened in it and read.
    fn window<'a>(
        path: &Path,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(true);
            cx.set_global(Config::default());
            cx.set_global(State::default());
            crate::windows::init(cx);
            crate::reader::bind_keys(cx);
            super::bind_keys(cx);
            crate::slide_show::bind_keys(cx);
            crate::live::bind_keys(cx);
            crate::tree::bind_keys(cx);
            crate::workspace::bind_keys(cx);
        });
        let (workspace, cx) = cx.add_window_view(Workspace::new);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open(Some(path.to_path_buf()), window, cx)
            });
        });
        settle(cx);
        cx.update(|window, cx| {
            let page = workspace.read(cx).reader().read(cx).focus_handle().clone();
            window.focus(&page, cx);
        });
        settle(cx);
        (workspace, cx)
    }

    fn settle(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        cx.run_until_parked();
    }

    /// Lets what was typed rest until it is written.
    fn rest(cx: &mut VisualTestContext) {
        settle(cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx);
    }

    fn view(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Option<Entity<SlidesView>> {
        workspace.read_with(cx, |workspace, cx| workspace.reader().read(cx).deck())
    }

    fn slides(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<SlidesView> {
        view(workspace, cx).expect("the slides")
    }

    fn at(slides: &Entity<SlidesView>, cx: &mut VisualTestContext) -> usize {
        slides.read_with(cx, |slides, _| slides.at())
    }

    fn act(slides: &Entity<SlidesView>, op: Op, cx: &mut VisualTestContext) {
        slides.update(cx, |slides, cx| slides.act(op, cx));
        settle(cx);
    }

    fn press(cx: &mut VisualTestContext, key: &str) {
        cx.update(|window, cx| window.press(key, cx));
        settle(cx);
    }

    fn input(cx: &mut VisualTestContext, text: &str) {
        cx.update(|window, cx| window.input(text, cx));
        settle(cx);
    }

    fn click(cx: &mut VisualTestContext, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update(|window, cx| window.click(id, cx));
        settle(cx);
    }

    #[gpui_kit::test]
    fn a_deck_opens_as_slides_and_its_text_stays_a_key_away(cx: &mut TestAppContext) {
        let folder = folder("opens", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        assert!(view(&workspace, cx).is_some());
        // The file as it is stored, and back to the slides.
        press(cx, "r");
        assert!(view(&workspace, cx).is_none());
        press(cx, "r");
        assert!(view(&workspace, cx).is_some());
        // Opening it, and going through it, writes nothing.
        press(cx, "down");
        rest(cx);
        assert_eq!(folder.text(), DECK);
    }

    #[gpui_kit::test]
    fn the_images_and_canvases_offered_leave_out_dotfiles_and_ignored_ones(
        cx: &mut TestAppContext,
    ) {
        let folder = folder("offered", DECK);
        for inside in ["shots", "dist", ".cache"] {
            std::fs::create_dir(folder.0.join(inside)).unwrap();
        }
        std::fs::write(folder.0.join(".gitignore"), "dist/\ndraft.*\n").unwrap();
        for name in ["shots/a", "draft", ".hidden", "dist/b", ".cache/c", "plan"] {
            for kind in ["png", "canvas"] {
                std::fs::write(folder.0.join(format!("{name}.{kind}")), "").unwrap();
            }
        }
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        slides.update(cx, |slides, cx| slides.look_for_images(cx));
        settle(cx);
        slides.read_with(cx, |slides, _| {
            for (found, kind) in [(&slides.images, "png"), (&slides.canvases, "canvas")] {
                let mut found = found.clone();
                found.sort();
                assert_eq!(found, [format!("plan.{kind}"), format!("shots/a.{kind}")]);
            }
        });
    }

    #[gpui_kit::test]
    fn a_note_with_rulers_stays_a_note(cx: &mut TestAppContext) {
        let folder = folder("note", "# One\n\n---\n\n# Two\n");
        let (workspace, cx) = window(&folder.deck(), cx);
        assert!(view(&workspace, cx).is_none());
    }

    #[gpui_kit::test]
    fn the_keys_go_through_the_slides(cx: &mut TestAppContext) {
        let folder = folder("keys", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        for (key, slide) in [
            ("down", 1),
            ("j", 2),
            ("down", 2),
            ("k", 1),
            ("home", 0),
            ("end", 2),
        ] {
            press(cx, key);
            assert_eq!(at(&slides, cx), slide, "{key}");
        }
        click(cx, ("thumb", 1usize));
        assert_eq!(at(&slides, cx), 1);
    }

    #[gpui_kit::test]
    fn a_deck_is_built_from_an_empty_note_without_typing_any_syntax(cx: &mut TestAppContext) {
        let folder = folder("built", "");
        let (workspace, cx) = window(&folder.deck(), cx);
        click(cx, "make-deck");
        rest(cx);
        let slides = slides(&workspace, cx);
        press(cx, "enter");
        input(cx, "Open day");
        // Enter goes on to the line under the title.
        press(cx, "enter");
        input(cx, "At the garden");
        press(cx, "escape");
        press(cx, "ctrl-m");
        click(cx, "layout-Title and text");
        // The new slide's title has the keys.
        input(cx, "What to bring");
        press(cx, "enter");
        input(cx, "Boots");
        press(cx, "enter");
        input(cx, "Gloves");
        click(cx, "slide-notes");
        input(cx, "Say it twice");
        press(cx, "escape");
        rest(cx);
        assert_eq!(at(&slides, cx), 1);
        let deck = Deck::read(folder.text());
        assert_eq!(deck.slides.len(), 2);
        assert_eq!(deck.slides[0].layout(), Layout::Title);
        assert_eq!(deck.field(0, Part::Title), "Open day");
        assert_eq!(deck.field(0, Part::Body), "At the garden");
        assert_eq!(deck.field(1, Part::Title), "What to bring");
        assert_eq!(deck.field(1, Part::Body), "Boots\n\nGloves");
        assert_eq!(deck.field(1, Part::Notes), "Say it twice");
    }

    #[gpui_kit::test]
    fn each_change_is_written_and_undone(cx: &mut TestAppContext) {
        let folder = folder("undo", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        for op in [
            Op::Add(0, Layout::Columns),
            Op::Duplicate(1),
            Op::Delete(1),
            Op::Move(0, 2),
            Op::Layout(1, Layout::Title),
            Op::Set("theme", Some("paper".into())),
            Op::Set(slides::FONT, Some("serif".into())),
            Op::SetOwn(1, "transition", Some("none".into())),
            Op::SetOwn(1, "paginate", Some("true".into())),
            Op::Image(1, Some("shelf.png".into())),
        ] {
            act(&slides, op, cx);
            rest(cx);
            let changed = folder.text();
            assert_ne!(changed, DECK);
            press(cx, "ctrl-z");
            rest(cx);
            assert_eq!(folder.text(), DECK);
            press(cx, "ctrl-shift-z");
            rest(cx);
            assert_eq!(folder.text(), changed);
            press(cx, "ctrl-z");
            rest(cx);
            assert_eq!(folder.text(), DECK);
        }
    }

    #[gpui_kit::test]
    fn what_is_typed_in_a_field_is_undone_at_once(cx: &mut TestAppContext) {
        let folder = folder("typed", DECK);
        let (_workspace, cx) = window(&folder.deck(), cx);
        press(cx, "enter");
        input(cx, " one");
        rest(cx);
        input(cx, " two");
        press(cx, "escape");
        rest(cx);
        assert_eq!(folder.text(), DECK.replace("# Season", "# Season one two"));
        press(cx, "ctrl-z");
        rest(cx);
        assert_eq!(folder.text(), DECK);
    }

    #[gpui_kit::test]
    fn the_formatting_bar_writes_what_marp_shows_and_nothing_else(cx: &mut TestAppContext) {
        let folder = folder("format", DECK);
        let (_workspace, cx) = window(&folder.deck(), cx);
        // A title is bold already.
        press(cx, "enter");
        press(cx, "ctrl-b");
        rest(cx);
        assert_eq!(folder.text(), DECK);
        // On to the text under it, its last word.
        press(cx, "enter");
        press(cx, "ctrl-b");
        rest(cx);
        assert_eq!(folder.text(), DECK.replace("The plan", "The **plan**"));
        press(cx, "ctrl-b");
        rest(cx);
        assert_eq!(folder.text(), DECK);
    }

    #[gpui_kit::test]
    fn what_another_program_writes_is_merged_with_what_is_typed(cx: &mut TestAppContext) {
        let folder = folder("merged", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        press(cx, "enter");
        input(cx, " here");
        // Not written yet, while the last slide changes on disk.
        let theirs = DECK.replace("# End", "# Thanks");
        std::fs::write(folder.deck(), &theirs).unwrap();
        rest(cx);
        assert_eq!(
            folder.text(),
            theirs.replace("# Season", "# Season here"),
            "both are kept"
        );
        let slides = slides(&workspace, cx);
        slides.update(cx, |slides, cx| slides.put_down(cx));
        assert_eq!(folder.text(), theirs.replace("# Season", "# Season here"));
    }

    #[gpui_kit::test]
    fn a_deck_left_writes_what_was_typed_in_it(cx: &mut TestAppContext) {
        let folder = folder("left", DECK);
        let other = folder.0.join("other.md");
        std::fs::write(&other, "# Other\n").unwrap();
        let (workspace, cx) = window(&folder.deck(), cx);
        press(cx, "enter");
        input(cx, " now");
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.open(Some(other), window, cx));
        });
        settle(cx);
        assert_eq!(folder.text(), DECK.replace("# Season", "# Season now"));
        assert!(view(&workspace, cx).is_none());
    }

    /// The windows open but the first.
    fn shows(cx: &mut VisualTestContext) -> Vec<AnyWindowHandle> {
        cx.update(|window, cx| {
            let own = window.window_handle();
            let all = cx.windows().into_iter();
            all.filter(|other| other.window_id() != own.window_id())
                .collect()
        })
    }

    #[gpui_kit::test]
    fn the_slide_is_drawn_again_once_its_room_changes(cx: &mut TestAppContext) {
        let folder = folder("room", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        let before = slides.read_with(cx, |slides, _| slides.room);
        let asked = Rc::new(Cell::new(false));
        let seen = asked.clone();
        let _watched = cx.update(|_, cx| cx.observe(&slides, move |_, _| seen.set(true)));
        cx.simulate_resize(size(px(1500.), px(1000.)));
        settle(cx);
        assert_ne!(slides.read_with(cx, |slides, _| slides.room), before);
        assert!(asked.get());
    }

    fn press_in(window: AnyWindowHandle, key: &str, cx: &mut VisualTestContext) {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.press(key, cx);
            })
            .unwrap();
        cx.run_until_parked();
    }

    /// Presented with a second screen: the slide's window, then the presenter's.
    fn on_two_screens(cx: &mut VisualTestContext) -> [AnyWindowHandle; 2] {
        press(cx, "shift-f5");
        shows(cx).try_into().expect("two windows")
    }

    #[gpui_kit::test]
    fn escape_leaves_both_windows_from_either_and_both_move_the_slide(cx: &mut TestAppContext) {
        let folder = folder("two", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        cx.simulate_display_added(DisplayId::from(7), None);
        for (ix, slide) in [(0, 1), (1, 2)] {
            let windows = on_two_screens(cx);
            press_in(windows[ix], "right", cx);
            press_in(windows[ix], "escape", cx);
            settle(cx);
            assert!(shows(cx).is_empty());
            assert_eq!(at(&slides, cx), slide);
        }
    }

    #[gpui_kit::test]
    fn the_slide_never_outlives_the_presenter_s_view_nor_its_screen(cx: &mut TestAppContext) {
        let folder = folder("unplugged", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        cx.simulate_display_added(DisplayId::from(7), None);
        // Closed without a word, as a compositor may.
        let [_, presenter] = on_two_screens(cx);
        presenter
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        settle(cx);
        assert!(shows(cx).is_empty());
        // The screen unplugged: the presenter's view goes on, and shows the slide too.
        let [_, presenter] = on_two_screens(cx);
        cx.simulate_display_removed(DisplayId::from(7));
        settle(cx);
        assert_eq!(shows(cx), vec![presenter]);
        press_in(presenter, "right", cx);
        press_in(presenter, "p", cx);
        press_in(presenter, "escape", cx);
        settle(cx);
        assert!(shows(cx).is_empty());
        assert_eq!(at(&slides, cx), 1);
    }

    #[gpui_kit::test]
    fn a_deck_is_presented_from_its_slide_and_left_where_it_ended(cx: &mut TestAppContext) {
        let folder = folder("show", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        press(cx, "down");
        press(cx, "f5");
        let windows = shows(cx);
        assert_eq!(windows.len(), 1);
        let show = |cx: &mut VisualTestContext, key: &str| press_in(windows[0], key, cx);
        show(cx, "right");
        // The presenter's view, in the same window on one screen, and the slide again.
        show(cx, "p");
        show(cx, "p");
        show(cx, "escape");
        settle(cx);
        assert!(shows(cx).is_empty());
        assert_eq!(at(&slides, cx), 2);
        assert_eq!(folder.text(), DECK);
    }

    #[gpui_kit::test]
    fn an_image_not_drawn_is_labelled_alike_on_a_slide_and_while_presenting(
        cx: &mut TestAppContext,
    ) {
        let text = "---\nmarp: true\n---\n\n# Shelf\n\n![](art/shelf.png)\n\n---\n\n\
                    # Named\n\n![A shelf](art/shelf.png)\n";
        let folder = folder("image-label", text);
        let (_workspace, cx) = window(&folder.deck(), cx);
        let labelled = |on: AnyWindowHandle, label: &'static str, cx: &mut VisualTestContext| {
            on.update(cx, |_, window, cx| window.render_frame(cx))
                .unwrap();
            let mut on = VisualTestContext::from_window(on, cx);
            on.debug_bounds(label).is_some()
        };
        let bare = "image-label art/shelf.png";
        let brackets = "image-label [] art/shelf.png";
        let named = "image-label [A shelf] art/shelf.png";
        let editor = cx.update(|window, _| window.window_handle());
        assert!(labelled(editor, bare, cx));
        assert!(!labelled(editor, brackets, cx));
        press(cx, "f5");
        let show = shows(cx)[0];
        assert!(labelled(show, bare, cx));
        assert!(!labelled(show, brackets, cx));
        press_in(show, "right", cx);
        assert!(labelled(show, named, cx));
        assert!(!labelled(show, bare, cx));
        press_in(show, "escape", cx);
        settle(cx);
    }

    /// The titles of the slides, in the file's order.
    fn titles(deck: &Deck) -> Vec<String> {
        let slides = 0..deck.slides.len();
        slides.map(|ix| deck.field(ix, Part::Title)).collect()
    }

    /// A right click on the slide `ix` of the list, then a click on `entry` of its menu.
    fn pick(cx: &mut VisualTestContext, ix: usize, entry: &'static str) {
        cx.update(|window, cx| window.right_click(("thumb", ix), cx));
        settle(cx);
        click(cx, entry);
    }

    #[gpui_kit::test]
    fn the_menu_of_a_slide_acts_on_the_slide_clicked(cx: &mut TestAppContext) {
        let folder = folder("menu", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        let before = Deck::read(DECK.into());
        // The first slide is the current one: the menu is another's.
        assert_eq!(at(&slides, cx), 0);
        pick(cx, 1, "duplicate-slide");
        rest(cx);
        assert_eq!(folder.text(), before.duplicate(1));
        let now = Deck::read(folder.text());
        assert_eq!(titles(&now), ["Season", "Beds", "Beds", "End"]);
        press(cx, "ctrl-z");
        press(cx, "home");
        pick(cx, 2, "delete-slide");
        rest(cx);
        assert_eq!(titles(&Deck::read(folder.text())), ["Season", "Beds"]);
        press(cx, "ctrl-z");
        press(cx, "home");
        pick(cx, 1, "change-layout");
        click(cx, "layout-Two columns");
        rest(cx);
        let now = Deck::read(folder.text());
        assert_eq!(titles(&now), titles(&before));
        for ix in 0..3 {
            let layout = match ix {
                1 => Layout::Columns,
                _ => before.slides[ix].layout(),
            };
            assert_eq!(now.slides[ix].layout(), layout, "slide {ix}");
        }
    }

    /// The height of a slide's row in the list.
    const ROW: f32 = 102.;

    /// A deck of `count` slides, each with a title and a table, whose rules are painted where
    /// GPUI's test platform paints no letter.
    fn long(count: usize) -> String {
        let table = "| Bed | Plant |\n| --- | --- |\n| North | Moss |\n| South | Thyme |\n";
        let slides: Vec<String> = (1..=count)
            .map(|n| format!("# Slide {n}\n\n{table}"))
            .collect();
        format!("---\nmarp: true\n---\n\n{}", slides.join("\n---\n\n"))
    }

    /// A window on the deck at `path`, at rest, where what comes next is animated.
    fn moving<'a>(
        path: &Path,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let (workspace, cx) = window(path, cx);
        cx.update(|_, cx| cx.set_reduce_motion(false));
        advance(cx, PANEL);
        (workspace, cx)
    }

    /// Lets `by` pass, frame after frame.
    fn advance(cx: &mut VisualTestContext, by: Duration) {
        let step = Duration::from_millis(10);
        let mut gone = Duration::ZERO;
        while gone < by {
            cx.executor().advance_clock(step);
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
            gone += step;
        }
        cx.update(|window, cx| window.render_frame(cx));
    }

    /// How many frames are asked for once one is drawn.
    fn asked(cx: &mut VisualTestContext) -> usize {
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            window.simulate_next_frame(cx)
        })
    }

    /// Where the row of the slide `ix` starts, from the top of the window.
    fn top(cx: &mut VisualTestContext, ix: usize) -> f32 {
        cx.update(|window, cx| {
            window.render_frame(cx);
            f32::from(window.find(("thumb", ix)).bounds().origin.y)
        })
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1.5
    }

    /// The room the row of the slide `ix` takes above the next one.
    fn room(cx: &mut VisualTestContext, ix: usize) -> f32 {
        top(cx, ix + 1) - top(cx, ix)
    }

    /// How opaque the lines drawn on the slide being edited are, its own frame left out: 0 when
    /// none is.
    fn shown(cx: &mut VisualTestContext) -> f32 {
        cx.update(|window, cx| {
            window.render_frame(cx);
            let (stage, frame) = (window.find("slide-stage").bounds(), px(3.));
            let (left, top) = (stage.origin.x + frame, stage.origin.y + frame);
            opaque(window, left, top, stage.bottom() - frame)
        })
    }

    /// How opaque the lines of the thumbnail of the slide `ix` are, in the room it has.
    fn thumb_shown(cx: &mut VisualTestContext, ix: usize) -> f32 {
        cx.update(|window, cx| {
            window.render_frame(cx);
            let row = window.find(("thumb", ix)).bounds();
            let below = window.find(("thumb", ix + 1)).bounds().origin.y;
            opaque(window, row.origin.x, row.origin.y, below)
        })
    }

    /// The most opaque line drawn right of `left`, from `top` to `bottom`: in the list alone when
    /// `left` is in it.
    fn opaque(
        window: &gpui_kit::Window,
        left: gpui_kit::Pixels,
        top: gpui_kit::Pixels,
        bottom: gpui_kit::Pixels,
    ) -> f32 {
        let scale = window.scale_factor();
        let [left, top, bottom] = [left, top, bottom].map(|at| f32::from(at) * scale);
        // The list is left of the slide.
        let edge = f32::from(window.find("slide-stage").bounds().origin.x) * scale;
        let right = if left < edge { edge } else { f32::MAX };
        let mut most: f32 = 0.;
        for scene in scenes(window.painted_scene()) {
            for quad in &scene.quads {
                let (at, wide) = (quad.bounds, &quad.border_widths);
                let lined = [&wide.top, &wide.right, &wide.bottom, &wide.left];
                let (x, y) = (at.origin.x.0, at.origin.y.0);
                // Where it starts: a frame may be cut at its foot.
                let inside = x >= left && x < right && y >= top && y < bottom;
                if inside && lined.iter().any(|width| width.0 > 0.) {
                    most = most.max(quad.border_color.a);
                }
            }
        }
        most
    }

    #[gpui_kit::test]
    fn a_slide_added_any_way_opens_its_place_and_fades_in(cx: &mut TestAppContext) {
        let folder = folder("added", &long(5));
        let (workspace, cx) = moving(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        type Way = fn(&mut VisualTestContext);
        let ways: [(&str, Way); 4] = [
            ("its key", |cx| press(cx, "ctrl-d")),
            ("the menu", |cx| pick(cx, 1, "duplicate-slide")),
            ("ctrl-m", |cx| {
                press(cx, "ctrl-m");
                click(cx, "layout-Title and text");
            }),
            ("the button", |cx| {
                click(cx, "add-slide");
                click(cx, "layout-Title and text");
            }),
        ];
        for (way, add) in ways {
            press(cx, "home");
            press(cx, "down");
            advance(cx, PANEL);
            let (at_rest, next) = (top(cx, 1), top(cx, 2));
            assert!(near(next - at_rest, ROW));

            add(cx);
            assert_eq!(at(&slides, cx), 2, "{way}: selected at once");
            assert!(near(top(cx, 1), at_rest), "{way}: what is above stays");
            assert!(near(top(cx, 3), next), "{way}: nothing jumps");
            assert_eq!(thumb_shown(cx, 2), 0., "{way}");
            assert_eq!(shown(cx), 0., "{way}");

            advance(cx, PANEL / 4);
            let slid = top(cx, 3) - next;
            assert!(slid > 0. && slid < ROW, "{way}: {slid} part way");
            assert!(near(top(cx, 4) - top(cx, 3), ROW), "{way}");
            let faded = shown(cx);
            assert!(faded > 0., "{way}");

            advance(cx, PANEL / 4);
            let further = top(cx, 3) - next;
            // Eased out: past half way at half time.
            assert!(further > ROW / 2. && further < ROW, "{way}: {further}");
            assert!(further > slid, "{way}");
            let thumb = thumb_shown(cx, 2);
            assert!(thumb > 0., "{way}");

            advance(cx, PANEL / 2);
            assert!(near(top(cx, 3) - next, ROW), "{way}");
            let whole = thumb_shown(cx, 2);
            assert!(thumb < 0.98 * whole, "{way}: {thumb} of {whole}");
            let whole = shown(cx);
            assert!(faded < 0.98 * whole, "{way}: {faded} of {whole}");
            press(cx, "escape");
        }
    }

    #[gpui_kit::test]
    fn a_slide_added_is_typed_in_while_its_place_opens(cx: &mut TestAppContext) {
        let folder = folder("typed-at-once", &long(4));
        let (_workspace, cx) = moving(&folder.deck(), cx);
        press(cx, "ctrl-m");
        click(cx, "layout-Title and text");
        input(cx, "Boots");
        advance(cx, PANEL / 4);
        let before = room(cx, 1);
        assert!(before > 0. && before < ROW, "{before}");
        input(cx, " on");
        let after = room(cx, 1);
        assert!(near(before, after), "{after} from {before}: typing");
        advance(cx, PANEL / 4);
        let later = room(cx, 1);
        assert!(later > after && later < ROW, "{later} from {after}");
        advance(cx, PANEL / 2);
        assert!(near(room(cx, 1), ROW));
        press(cx, "escape");
        rest(cx);
        let deck = Deck::read(folder.text());
        assert_eq!(
            titles(&deck),
            ["Slide 1", "Boots on", "Slide 2", "Slide 3", "Slide 4"]
        );
    }

    #[gpui_kit::test]
    fn slides_added_quickly_neither_jump_nor_wait(cx: &mut TestAppContext) {
        let folder = folder("quickly", &long(4));
        let (_workspace, cx) = moving(&folder.deck(), cx);
        let start = top(cx, 1);
        press(cx, "ctrl-d");
        advance(cx, PANEL / 4);
        let (first, below) = (top(cx, 1), top(cx, 2));
        let faded = shown(cx);
        assert!(below > start && below < start + ROW, "{below}");

        press(cx, "ctrl-d");
        // The slide under them is now the fourth.
        assert!(near(top(cx, 1), first));
        assert!(near(top(cx, 3), below), "{} from {below}", top(cx, 3));
        assert!(shown(cx) >= faded - 0.01, "no blink");
        let mut last = below;
        for _ in 0..7 {
            advance(cx, PANEL / 7);
            let now = top(cx, 3);
            assert!(now >= last - 0.5, "{now} from {last}");
            last = now;
        }
        assert!(near(last, start + 2. * ROW), "both are open: {last}");
        assert_eq!(asked(cx), 0);
    }

    #[gpui_kit::test]
    fn the_list_glides_to_a_slide_added_below_what_it_shows(cx: &mut TestAppContext) {
        let folder = folder("below", &long(15));
        let (_workspace, cx) = moving(&folder.deck(), cx);
        press(cx, "end");
        let foot = top(cx, 14);
        press(cx, "ctrl-d");
        assert!(near(top(cx, 14), foot), "nothing jumps");
        let mut last = foot;
        advance(cx, PANEL / 4);
        for _ in 0..2 {
            let now = top(cx, 14);
            assert!(
                now < last - 1. && now > foot - ROW + 1.,
                "{now} from {last}"
            );
            last = now;
            advance(cx, PANEL / 4);
        }
        advance(cx, PANEL / 4);
        assert!(near(top(cx, 14), foot - ROW));
        assert!(near(top(cx, 15), foot), "the new one is whole in sight");
        assert_eq!(asked(cx), 0);
    }

    #[gpui_kit::test]
    fn the_list_glides_back_to_a_slide_added_above_what_it_shows(cx: &mut TestAppContext) {
        let folder = folder("above", &long(25));
        let (_workspace, cx) = moving(&folder.deck(), cx);
        let head = top(cx, 0);
        let wheel = |cx: &mut VisualTestContext, thumb: usize, by: f32| {
            let by = ScrollDelta::Pixels(point(px(0.), px(by)));
            cx.update(|window, cx| window.scroll(("thumb", thumb), by, cx));
        };
        wheel(cx, 2, -8. * ROW);
        let seen = top(cx, 10);
        assert!(near(seen, head + 2. * ROW), "{seen}");
        press(cx, "ctrl-d");
        assert!(near(top(cx, 11), seen), "nothing jumps");
        advance(cx, PANEL / 4);
        let gliding = top(cx, 11);
        assert!(
            gliding > seen + 1. && gliding < head + 10. * ROW,
            "{gliding}"
        );
        advance(cx, PANEL);
        assert!(near(top(cx, 1), head), "the new one is whole in sight");

        // Moved by the user meanwhile, the list stays where it is put.
        wheel(cx, 3, -8. * ROW);
        press(cx, "ctrl-d");
        advance(cx, PANEL / 2);
        wheel(cx, 5, -3. * ROW);
        let put = top(cx, 8);
        advance(cx, PANEL);
        // Only what was left to open above it.
        let moved = top(cx, 8) - put;
        assert!(moved > -1.5 && moved < ROW / 4., "{moved}");
    }

    #[gpui_kit::test]
    fn without_motion_a_slide_added_is_there_at_once(cx: &mut TestAppContext) {
        let folder = folder("still", &long(15));
        let (_workspace, cx) = window(&folder.deck(), cx);
        let next = top(cx, 1);
        let (thumb, slide) = (thumb_shown(cx, 0), shown(cx));
        assert!(thumb > 0. && slide > 0.);
        press(cx, "ctrl-d");
        assert!(near(top(cx, 2), next + ROW));
        // As the first one was, selected.
        assert_eq!(thumb_shown(cx, 1), thumb);
        assert_eq!(shown(cx), slide);
        assert_eq!(asked(cx), 0);
        press(cx, "end");
        let foot = top(cx, 15);
        press(cx, "ctrl-d");
        assert!(near(top(cx, 16), foot));
        assert_eq!(asked(cx), 0);
    }

    #[gpui_kit::test]
    fn a_deck_opened_or_changed_on_disk_plays_nothing(cx: &mut TestAppContext) {
        let folder = folder("theirs", &long(4));
        let (workspace, cx) = moving(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        let next = top(cx, 1);
        let (thumb, slide) = (thumb_shown(cx, 1), shown(cx));
        assert!(thumb > 0. && slide > 0.);
        assert_eq!(asked(cx), 0);
        // What the watch hands over once another program added a slide after the first.
        let theirs = Deck::read(folder.text()).duplicate(0);
        let file = Arc::new(DeckFile::read(theirs, Some(&folder.0), None, None));
        slides.update(cx, |slides, cx| slides.set_file(file, None, true, cx));
        assert!(near(top(cx, 2), next + ROW));
        assert!(near(top(cx, 4), next + 3. * ROW));
        assert_eq!(thumb_shown(cx, 1), thumb);
        assert_eq!(shown(cx), slide);
        assert_eq!(asked(cx), 0);

        // Another deck opened: its page comes as any other, its slides all in their places.
        let other = folder.0.join("other.md");
        std::fs::write(&other, long(6)).unwrap();
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.open(Some(other), window, cx));
        });
        settle(cx);
        for ix in 0..5 {
            assert!(near(room(cx, ix), ROW), "slide {ix}");
        }
    }

    #[gpui_kit::test]
    fn a_change_on_disk_ends_what_an_added_slide_plays(cx: &mut TestAppContext) {
        let folder = folder("meanwhile", &long(15));
        let (workspace, cx) = moving(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        press(cx, "end");
        let (foot, slide) = (top(cx, 14), shown(cx));
        press(cx, "ctrl-d");
        rest_written(&folder, 16, cx);
        let theirs = folder.text().replace("# Slide 1\n", "# First\n");
        let file = Arc::new(DeckFile::read(theirs, Some(&folder.0), None, None));
        slides.update(cx, |slides, cx| slides.set_file(file, None, true, cx));
        assert!(near(top(cx, 15), foot), "in sight, its place open");
        assert_eq!(shown(cx), slide);
        assert_eq!(asked(cx), 0);
    }

    /// Checks that the deck's `count` slides are written, its clock barely moved.
    fn rest_written(folder: &Folder, count: usize, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_millis(1));
        settle(cx);
        assert_eq!(Deck::read(folder.text()).slides.len(), count);
    }

    #[gpui_kit::test]
    fn no_frame_is_asked_for_once_a_slide_added_is_in_place(cx: &mut TestAppContext) {
        let folder = folder("at-rest", &long(4));
        let (_workspace, cx) = moving(&folder.deck(), cx);
        assert_eq!(asked(cx), 0);
        press(cx, "ctrl-d");
        assert!(asked(cx) > 0);
        advance(cx, PANEL / 2);
        assert!(asked(cx) > 0);
        advance(cx, PANEL / 2);
        assert_eq!(asked(cx), 0);
        advance(cx, PANEL);
        assert_eq!(asked(cx), 0);
    }

    #[gpui_kit::test]
    fn a_slide_dragged_in_the_list_is_the_only_one_that_moves(cx: &mut TestAppContext) {
        let folder = folder("dragged", DECK);
        let (_workspace, cx) = window(&folder.deck(), cx);
        let before = Deck::read(DECK.into());
        for (from, to, order) in [(0, 2, [1, 2, 0]), (2, 0, [2, 0, 1]), (1, 2, [0, 2, 1])] {
            cx.update(|window, cx| window.drag_to(("thumb", from), ("thumb", to), cx));
            rest(cx);
            assert_eq!(folder.text(), before.move_slide(from, to));
            let now = Deck::read(folder.text());
            for (ix, was) in order.into_iter().enumerate() {
                assert_eq!(now.content(ix), before.content(was));
                assert_eq!(now.field(ix, Part::Notes), before.field(was, Part::Notes));
                assert_eq!(now.slides[ix].own, before.slides[was].own);
            }
            press(cx, "ctrl-z");
            rest(cx);
            assert_eq!(folder.text(), DECK);
        }
    }

    #[gpui_kit::test]
    fn what_is_pasted_is_its_text_and_stays_on_its_slide(cx: &mut TestAppContext) {
        let folder = folder("pasted", DECK);
        let (_workspace, cx) = window(&folder.deck(), cx);
        // In the text under the title, at its end; what only says how it looked goes.
        press(cx, "enter");
        press(cx, "enter");
        let html = "<b style=\"color: red\">, in red</b>".to_string();
        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
            ", in red".into(),
            html,
        ));
        press(cx, "ctrl-v");
        rest(cx);
        assert_eq!(folder.text(), DECK.replace("The plan", "The plan, in red"));
        // A ruler pasted starts no slide.
        cx.write_to_clipboard(ClipboardItem::new_string("\n\n---\n\nmore".into()));
        press(cx, "ctrl-v");
        press(cx, "escape");
        rest(cx);
        let now = Deck::read(folder.text());
        assert_eq!(titles(&now), ["Season", "Beds", "End"]);
        assert!(now.field(0, Part::Body).ends_with("more"));
    }

    fn copy(html: &str, plain: &str, cx: &mut VisualTestContext) {
        let (plain, html) = (plain.to_string(), html.to_string());
        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(plain, html));
    }

    #[gpui_kit::test]
    fn what_is_pasted_keeps_what_markdown_stores_and_changes_only_its_slide(
        cx: &mut TestAppContext,
    ) {
        let folder = folder("rich", DECK);
        let (_workspace, cx) = window(&folder.deck(), cx);
        press(cx, "down");
        press(cx, "enter");
        press(cx, "enter");
        press(cx, "enter");
        copy(
            "<ul><li style='color: red'><b>Three</b></li><li>See <a href='https://example.org/'>the \
             sheet</a></li></ul>",
            "Three\nSee the sheet",
            cx,
        );
        press(cx, "ctrl-v");
        press(cx, "escape");
        rest(cx);
        let now = "- Two\n- **Three**\n- See [the sheet](https://example.org/)\n";
        assert_eq!(folder.text(), DECK.replace("- Two\n", now));
        // In a title, bold shows no difference in Marp: its text alone is pasted.
        press(cx, "enter");
        press(cx, "end");
        copy("<b> now</b> <i>open</i>", " now open", cx);
        press(cx, "ctrl-v");
        press(cx, "escape");
        rest(cx);
        let deck = Deck::read(folder.text());
        assert_eq!(deck.field(1, Part::Title), "Beds now *open*");
        assert_eq!(titles(&deck).len(), 3);
        assert_eq!(deck.content(0), Deck::read(DECK.into()).content(0));
        assert_eq!(deck.content(2), Deck::read(DECK.into()).content(2));
    }

    #[gpui_kit::test]
    fn a_text_copied_without_html_is_pasted_as_it_is(cx: &mut TestAppContext) {
        let folder = folder("plain", DECK);
        let (_workspace, cx) = window(&folder.deck(), cx);
        press(cx, "enter");
        press(cx, "enter");
        cx.write_to_clipboard(ClipboardItem::new_string(" is **here**".into()));
        press(cx, "ctrl-v");
        press(cx, "escape");
        rest(cx);
        assert_eq!(
            folder.text(),
            DECK.replace("The plan", "The plan is **here**")
        );
    }

    #[gpui_kit::test]
    fn the_pointer_hides_once_it_rests_and_the_keys_with_it(cx: &mut TestAppContext) {
        let folder = folder("pointer", DECK);
        let (_workspace, cx) = window(&folder.deck(), cx);
        // GPUI hides the pointer, until it moves, for a key that ran an action.
        let hidden = Rc::new(Cell::new(0));
        let counted = hidden.clone();
        let _watched = cx.update(|_, cx| {
            cx.observe_keystrokes(move |event, _, _| {
                let action = event.action.as_ref().map(|action| action.name());
                if action.is_some_and(|name| name.ends_with("HidePointer")) {
                    counted.set(counted.get() + 1);
                }
            })
        });
        press(cx, "f5");
        let show = shows(cx)[0];
        let keys = |cx: &mut VisualTestContext| {
            show.update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("show-keys").is_some()
            })
            .unwrap()
        };
        let wait = |cx: &mut VisualTestContext, millis: u64| {
            cx.executor().advance_clock(Duration::from_millis(millis));
            cx.run_until_parked();
        };
        let moved = |cx: &mut VisualTestContext| {
            show.update(cx, |_, window, cx| window.hover("slide-show", cx))
                .unwrap();
            cx.run_until_parked();
        };
        assert!(keys(cx));
        wait(cx, 1900);
        assert_eq!((keys(cx), hidden.get()), (true, 0));
        wait(cx, 200);
        assert_eq!((keys(cx), hidden.get()), (false, 1));
        // Moved: there again, and the rest counted from then.
        moved(cx);
        assert_eq!((keys(cx), hidden.get()), (true, 1));
        wait(cx, 1900);
        moved(cx);
        wait(cx, 1900);
        assert_eq!((keys(cx), hidden.get()), (true, 1));
        wait(cx, 200);
        assert_eq!((keys(cx), hidden.get()), (false, 2));
        // Over the presenter's view it stays.
        press_in(show, "p", cx);
        moved(cx);
        wait(cx, 2100);
        assert_eq!(hidden.get(), 2);
    }

    /// A click on the row `name` among the elements of that role.
    fn click_row(role: Role, name: &str, cx: &mut VisualTestContext) {
        let at = cx.update(|window, cx| {
            window.render_frame(cx);
            let rows = window.find_all_by_role(role);
            let row = rows.iter().find(|row| row.label() == Some(name));
            row.expect(name).bounds().center()
        });
        cx.simulate_click(at, Modifiers::default());
        rest(cx);
    }

    #[gpui_kit::test]
    fn a_deck_opens_as_slides_from_the_tree(cx: &mut TestAppContext) {
        let folder = folder("tree", DECK);
        // With another note, the folder does not open on its only page: the click opens it.
        std::fs::write(folder.0.join("other.md"), "# Other\n").unwrap();
        let (workspace, cx) = window(&folder.0, cx);
        rest(cx);
        assert!(view(&workspace, cx).is_none());
        click_row(Role::TreeItem, "deck.md", cx);
        assert!(view(&workspace, cx).is_some());
    }

    #[gpui_kit::test]
    fn a_deck_opens_as_slides_from_the_recent_files(cx: &mut TestAppContext) {
        let folder = folder("recent", DECK);
        let other = folder.0.join("other.md");
        std::fs::write(&other, "# Other\n").unwrap();
        let (workspace, cx) = window(&other, cx);
        cx.update(|window, cx| {
            cx.global_mut::<State>().recent = vec![folder.deck()];
            workspace.update(cx, |workspace, cx| workspace.open(None, window, cx));
        });
        rest(cx);
        assert!(view(&workspace, cx).is_none());
        click_row(Role::ListBoxOption, "deck.md", cx);
        assert!(view(&workspace, cx).is_some());
    }

    #[gpui_kit::test]
    fn a_deck_another_rature_hands_over_opens_as_slides(cx: &mut TestAppContext) {
        let folder = folder("handed", DECK);
        let other = folder.0.join("other.md");
        std::fs::write(&other, "# Other\n").unwrap();
        let (_workspace, cx) = window(&other, cx);
        cx.update(|_, cx| windows::ask(Ask::Open(folder.deck()), cx));
        rest(cx);
        let opened = cx.update(|_, cx| windows::all(cx));
        assert_eq!(opened.len(), 1);
        assert!(view(&opened[0].1, cx).is_some());
    }

    #[gpui_kit::test]
    fn the_source_panel_shows_this_slide_alone_or_the_whole_file(cx: &mut TestAppContext) {
        let folder = folder("source", DECK);
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        let shown = |cx: &mut VisualTestContext| {
            slides.read_with(cx, |slides, cx| {
                let source = slides.source.as_ref().expect("the panel");
                let (field, _) = source.field.as_ref().expect("its editor");
                field.read(cx).value().to_string()
            })
        };
        press(cx, "down");
        press(cx, "ctrl-shift-u");
        // Neither its transition, its note, nor another slide.
        assert_eq!(shown(cx), "# Beds\n\n- One\n- Two");
        // Its transition is a control.
        click(cx, "slide-transition");
        click(cx, "choice-None");
        rest(cx);
        let now = DECK.replace("_transition: fade 1s", "_transition: none");
        assert_eq!(folder.text(), now);
        assert_eq!(shown(cx), "# Beds\n\n- One\n- Two");
        click(cx, "source-whole");
        assert_eq!(shown(cx), now);
        click(cx, "source-whole");
        press(cx, "down");
        assert_eq!(shown(cx), "# End");
    }

    #[gpui_kit::test]
    fn a_theme_that_is_not_rature_s_is_said_once(cx: &mut TestAppContext) {
        let text = DECK.replace("moss", "gaia");
        let folder = folder("theme", &text);
        let (workspace, cx) = window(&folder.deck(), cx);
        let said = |cx: &mut VisualTestContext| {
            let told = workspace.read_with(cx, |workspace, cx| workspace.told(cx));
            told.into_iter()
                .filter(|title| title.ends_with("is not Rature's"))
                .collect::<Vec<_>>()
        };
        assert_eq!(said(cx), ["The theme gaia is not Rature's"]);
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_secs(3));
            settle(cx);
        }
        assert!(said(cx).is_empty());
        // Its raw text, and the slides again.
        press(cx, "r");
        press(cx, "r");
        let slides = slides(&workspace, cx);
        assert!(said(cx).is_empty());
        // Another one, written by another program.
        let other = text.replace("gaia", "uncover");
        slides.update(cx, |slides, cx| slides.take(other, cx));
        assert_eq!(said(cx), ["The theme uncover is not Rature's"]);
        assert_eq!(folder.text(), text);
    }

    #[gpui_kit::test]
    fn an_image_dropped_on_a_slide_is_put_on_it(cx: &mut TestAppContext) {
        let folder = folder("dropped", DECK);
        let (_workspace, cx) = window(&folder.deck(), cx);
        let before = Deck::read(DECK.into());
        press(cx, "down");
        let drop = |name: &str, cx: &mut VisualTestContext| {
            let path = folder.0.join(name);
            std::fs::write(&path, "").unwrap();
            let position = cx.update(|window, cx| {
                window.render_frame(cx);
                window.find("slide-stage").bounds().center()
            });
            cx.simulate_mouse_move(position, None, Modifiers::default());
            let paths = ExternalPaths([path].into_iter().collect());
            cx.simulate_event(FileDropEvent::Entered { position, paths });
            cx.simulate_event(FileDropEvent::Submit { position });
            rest(cx);
        };
        drop("list.txt", cx);
        assert_eq!(folder.text(), DECK);
        drop("shelf one.png", cx);
        let now = Deck::read(folder.text());
        assert_eq!(now.slides[1].media.len(), 1);
        let url = &now.slides[1].media[0].url;
        assert_eq!(document::decode(url), "shelf one.png");
        assert_eq!(titles(&now), titles(&before));
        assert_eq!(now.field(1, Part::Body), before.field(1, Part::Body));
        for ix in [0, 2] {
            assert_eq!(now.content(ix), before.content(ix));
        }
    }

    #[test]
    fn an_image_s_path_is_written_as_an_address() {
        assert_eq!(address("shelf one.png"), "shelf one.png");
        assert_eq!(address("50%#1?.png"), "50%25%231%3F.png");
    }

    // A canvas on a slide.

    /// A canvas of `cards` cards.
    fn plan(cards: usize) -> String {
        let card = |ix: usize| {
            let x = ix * 300;
            format!(
                r#"{{"id":"c{ix}","type":"text","text":"Bed {ix}","x":{x},"y":0,"width":200,"height":100}}"#
            )
        };
        let cards: Vec<String> = (0..cards).map(card).collect();
        format!(r#"{{"nodes":[{}],"edges":[]}}"#, cards.join(","))
    }

    /// A deck: a canvas beside a text, one alone in a text, and a slide with none.
    const PLANNED: &str = "---\nmarp: true\ntheme: paper\n---\n\n# Season\n\nThe plan\n\n![bg right:42%](plan.canvas)\n\n---\n\n![](plan.canvas)\n\n---\n\n# End\n";

    /// How many cards each board of the slide `ix` shows at `spot`.
    fn cards(
        slides: &Entity<SlidesView>,
        spot: Spot,
        ix: usize,
        cx: &mut VisualTestContext,
    ) -> Vec<usize> {
        slides.read_with(cx, |slides, cx| {
            let boards = slides.boards.of(spot, ix).into_iter().flatten();
            boards
                .map(|(_, (_, board))| board.read(cx).edited().nodes().len())
                .collect()
        })
    }

    /// Lets the window and the watch of its files, on threads of the system's, run until `done`.
    fn until(
        cx: &mut VisualTestContext,
        what: &str,
        mut done: impl FnMut(&mut VisualTestContext) -> bool,
    ) {
        for _ in 0..500 {
            cx.executor().advance_clock(Duration::from_millis(16));
            settle(cx);
            if done(cx) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("in time: {what}");
    }

    #[gpui_kit::test]
    fn the_media_button_puts_a_canvas_of_the_folder_on_the_slide(cx: &mut TestAppContext) {
        let folder = folder("media", DECK);
        std::fs::write(folder.0.join("my plan.canvas"), plan(2)).unwrap();
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        press(cx, "down");
        click(cx, "slide-image");
        settle(cx);
        click(cx, ("canvas", 0usize));
        rest(cx);
        // An image's link, as Marp writes a background: nothing of Rature's own.
        assert!(folder.text().contains("![bg right:42%](<my plan.canvas>)"));
        let now = Deck::read(folder.text());
        assert_eq!(now.slides[1].layout(), Layout::ImageText);
        assert_eq!(now.field(1, Part::Body), "- One\n- Two");
        for spot in [Spot::Stage, Spot::List] {
            assert_eq!(cards(&slides, spot, 1, cx), [2], "{spot:?}");
        }
        // And off it, from the same menu, opened by a click on the canvas.
        click(cx, "slide-picture");
        settle(cx);
        click(cx, "image-remove");
        rest(cx);
        assert!(Deck::read(folder.text()).slides[1].media.is_empty());
        assert!(cards(&slides, Spot::Stage, 1, cx).is_empty());
    }

    #[gpui_kit::test]
    fn a_canvas_chosen_or_dropped_goes_on_the_slide_as_an_image_does(cx: &mut TestAppContext) {
        let folder = folder("put", DECK);
        let path = folder.0.join("plan.canvas");
        std::fs::write(&path, plan(1)).unwrap();
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        slides.update(cx, |slides, cx| slides.put_file(Some(&path), cx));
        rest(cx);
        assert_eq!(
            Deck::read(folder.text()).slides[0].media[0].url,
            "plan.canvas"
        );
        assert_eq!(cards(&slides, Spot::Stage, 0, cx), [1]);
    }

    #[gpui_kit::test]
    fn a_canvas_changed_on_disk_is_drawn_again_on_its_slide_and_its_thumbnail(
        cx: &mut TestAppContext,
    ) {
        let folder = folder("redrawn", PLANNED);
        let path = folder.0.join("plan.canvas");
        std::fs::write(&path, plan(1)).unwrap();
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        let boards = |slides: &SlidesView| {
            let boards = slides.boards.of(Spot::Stage, 0).expect("boards");
            boards[&0].1.entity_id()
        };
        let before = slides.read_with(cx, |slides, _| boards(slides));
        let shown = |cards_of: usize, cx: &mut VisualTestContext| {
            [(Spot::Stage, 0), (Spot::List, 0), (Spot::List, 1)]
                .into_iter()
                .all(|(spot, ix)| cards(&slides, spot, ix, cx) == [cards_of])
        };
        assert!(shown(1, cx));
        // Asked to be drawn again, not only held.
        let asked = Rc::new(Cell::new(0));
        let mut watched = Vec::new();
        for spot in [Spot::Stage, Spot::List] {
            let board = slides.read_with(cx, |slides, _| {
                slides.boards.of(spot, 0).expect("boards")[&0].1.clone()
            });
            let seen = asked.clone();
            watched
                .push(cx.update(|_, cx| cx.observe(&board, move |_, _| seen.set(seen.get() + 1))));
        }
        std::fs::write(&path, plan(3)).unwrap();
        until(cx, "the slide and its thumbnails show it", |cx| {
            shown(3, cx)
        });
        assert!(asked.get() >= 2);
        // On the same boards, which keep what they had read.
        assert_eq!(slides.read_with(cx, |slides, _| boards(slides)), before);
        // Written over by a rename, as Rature's own board does.
        let other = folder.0.join("new");
        std::fs::write(&other, plan(4)).unwrap();
        std::fs::rename(&other, &path).unwrap();
        until(cx, "a file put in its place", |cx| shown(4, cx));
        assert_eq!(folder.text(), PLANNED);
    }

    #[gpui_kit::test]
    fn a_canvas_missing_or_torn_shows_why_then_itself_once_it_is_there(cx: &mut TestAppContext) {
        let folder = folder("torn", PLANNED);
        let path = folder.0.join("plan.canvas");
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        let none = |cx: &mut VisualTestContext| {
            [0, 1].iter().all(|ix| {
                cards(&slides, Spot::Stage, *ix, cx).is_empty()
                    && cards(&slides, Spot::List, *ix, cx).is_empty()
            })
        };
        press(cx, "down");
        press(cx, "up");
        assert!(none(cx));
        std::fs::write(&path, plan(2)).unwrap();
        until(cx, "the canvas made", |cx| {
            cards(&slides, Spot::Stage, 0, cx) == [2]
        });
        std::fs::write(&path, "{\"nodes\": [").unwrap();
        until(cx, "the canvas torn", none);
        press(cx, "f5");
        let windows = shows(cx);
        press_in(windows[0], "right", cx);
        press_in(windows[0], "escape", cx);
        settle(cx);
        assert_eq!(at(&slides, cx), 1);
    }

    #[gpui_kit::test]
    fn a_click_on_a_canvas_does_nothing_while_presenting(cx: &mut TestAppContext) {
        let folder = folder("still", PLANNED);
        std::fs::write(folder.0.join("plan.canvas"), plan(2)).unwrap();
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        press(cx, "f5");
        let show = shows(cx)[0];
        let click_in = |id: &'static str, cx: &mut VisualTestContext| {
            show.update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
            settle(cx);
        };
        let shown = |cx: &mut VisualTestContext| {
            slides.read_with(cx, |slides, cx| {
                let (show, _) = slides.show.as_ref().expect("a show");
                show.upgrade().expect("a show").read(cx).at()
            })
        };
        // Beside the text, then in it: on both slides nothing moves, opens nor closes.
        click_in("still", cx);
        assert_eq!(shown(cx), 0);
        // The text beside it, at the middle of the window, goes on as before.
        click_in("slide-show", cx);
        assert_eq!(shown(cx), 1);
        click_in("still", cx);
        assert_eq!(shown(cx), 1);
        assert_eq!(shows(cx), [show]);
        assert!(view(&workspace, cx).is_some());
        press_in(show, "right", cx);
        assert_eq!(shown(cx), 2);
    }

    #[gpui_kit::test]
    fn a_canvas_changed_while_presenting_changes_on_the_screen(cx: &mut TestAppContext) {
        let folder = folder("live", PLANNED);
        let path = folder.0.join("plan.canvas");
        std::fs::write(&path, plan(1)).unwrap();
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        press(cx, "f5");
        std::fs::write(&path, plan(5)).unwrap();
        until(cx, "the show has it", |cx| {
            slides.read_with(cx, |slides, cx| {
                let (show, _) = slides.show.as_ref().expect("a show");
                let show = show.upgrade().expect("a show");
                let canvases = &show.read(cx).file().docs[0].canvases;
                canvases[0].2.cards.len() == 5
            })
        });
    }

    #[gpui_kit::test]
    fn a_canvas_is_drawn_in_the_deck_s_colours_and_follows_its_theme(cx: &mut TestAppContext) {
        let folder = folder("coloured", PLANNED);
        std::fs::write(folder.0.join("plan.canvas"), plan(1)).unwrap();
        let (workspace, cx) = window(&folder.deck(), cx);
        let slides = slides(&workspace, cx);
        for theme in ["paper", "dusk"] {
            act(&slides, Op::Set("theme", Some(theme.into())), cx);
            slides.read_with(cx, |slides, cx| {
                assert_eq!(slides.file.theme().id, theme);
                for spot in [Spot::Stage, Spot::List] {
                    let boards = slides.boards.of(spot, 0).expect("boards");
                    let slide = boards[&0].1.read(cx).on().expect("a slide");
                    assert_eq!(slide.palette, slides.file.palette(0), "{theme} {spot:?}");
                }
            });
        }
    }
}
