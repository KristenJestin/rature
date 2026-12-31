//! A block's Markdown, edited where it is read: its marks (`##`, `**`, the backticks) stay in the
//! text, faint, and what they mark is drawn as it reads, the heading at its size, the strong text
//! bold, the code in the code font. The text is laid out by a `ZoomText`, as it is where it is
//! read, on a page as on a canvas at any zoom; this module adds the caret, the selection, the keys and the input of text.
//!
//! A canvas's card is typed whole, its blocks one text: its headings are drawn at their size among
//! the rest ([`LiveBlock::with_headings`]). Elsewhere a block is typed alone, and what holds it
//! gives it its size.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::accesskit::ActionData;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use markdown::mdast::Node;

use crate::config::Config;
use crate::document::Links;
use crate::highlight;
use crate::line_break::{self, Edited};
use crate::nesting::{self, Tree};
use crate::picking::{self, Picks, Pieces, commented, distance};
use crate::render::{heading_scale, heading_space};
use crate::selection::Origin;
use crate::whole::Key;
use crate::zoom_text::{Apart, ZoomLayout, ZoomText};
use gpui_design_system::motion::{ENTER, MODAL, Motion};
use gpui_design_system::{Palette, palette};

actions!(
    live,
    [
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        First,
        Last,
        Backspace,
        Delete,
        DeleteWordLeft,
        Newline,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let at = Some("LiveBlock");
    cx.bind_keys([
        KeyBinding::new("left", Left, at),
        KeyBinding::new("right", Right, at),
        KeyBinding::new("up", Up, at),
        KeyBinding::new("down", Down, at),
        KeyBinding::new("shift-left", SelectLeft, at),
        KeyBinding::new("shift-right", SelectRight, at),
        KeyBinding::new("shift-up", SelectUp, at),
        KeyBinding::new("shift-down", SelectDown, at),
        KeyBinding::new("ctrl-left", WordLeft, at),
        KeyBinding::new("ctrl-right", WordRight, at),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, at),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, at),
        KeyBinding::new("home", Home, at),
        KeyBinding::new("end", End, at),
        KeyBinding::new("shift-home", SelectHome, at),
        KeyBinding::new("shift-end", SelectEnd, at),
        KeyBinding::new("ctrl-home", First, at),
        KeyBinding::new("ctrl-end", Last, at),
        KeyBinding::new("backspace", Backspace, at),
        KeyBinding::new("delete", Delete, at),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, at),
        KeyBinding::new("enter", Newline, at),
        KeyBinding::new("ctrl-a", SelectAll, at),
        KeyBinding::new("ctrl-c", Copy, at),
        KeyBinding::new("ctrl-x", Cut, at),
        KeyBinding::new("ctrl-v", Paste, at),
        KeyBinding::new("ctrl-z", Undo, at),
        KeyBinding::new("ctrl-shift-z", Redo, at),
        KeyBinding::new("ctrl-y", Redo, at),
    ]);
}

/// Where the caret goes when the block opens.
#[derive(Clone, Copy)]
pub enum Caret {
    Start,
    End,
    /// At this offset of the text: where typing goes on in a line made a list. A list gives it
    /// to the line it falls on (`list::line_caret`).
    Offset(usize),
    /// What is between these offsets selected, a list or a table giving it to the line or the cell
    /// it starts in: the words that were selected where they were read.
    Range(usize, usize),
    /// Where the block was clicked, in the window.
    At(Point<Pixels>),
    /// Where a table was clicked: the cell under it takes the caret, the others none.
    Inside(Point<Pixels>),
    /// No caret: a table's cell not chosen.
    Nowhere,
}

/// A commented passage of what is edited: where it is, its ground, and the line under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Commented {
    pub at: Range<usize>,
    pub inks: (Hsla, Hsla),
}

impl Commented {
    /// What of it is in `text`, a part of what is edited: a cell's, a line's.
    pub fn within(&self, text: &Range<usize>) -> Option<Self> {
        let (start, end) = (self.at.start.max(text.start), self.at.end.min(text.end));
        (start < end).then(|| Self {
            at: start - text.start..end - text.start,
            inks: self.inks,
        })
    }
}

/// An edge of the block the caret was moved past.
#[derive(Clone, Copy)]
pub enum Edge {
    Above,
    Below,
    /// Past its start, by the left arrow.
    Before,
    /// Past its end, by the right arrow.
    After,
}

#[derive(Clone)]
pub enum LiveEvent {
    Change,
    /// The caret was moved out of the block: the next one is edited.
    Leave(Edge),
    /// Enter in a single line, at this offset: the owner decides what a new line is.
    Break(usize),
    /// Backspace at the start of a single line: the owner joins it to the one before.
    Join,
    Blur,
    /// A link was ctrl-clicked: its address.
    Follow(String),
    /// Ctrl-a in a block of a note: the owner selects the whole note (`LiveBlock::set_whole`).
    SelectNote,
    /// A key pressed while the whole note is selected: the owner carries it out on the note.
    Note(Key),
    /// Ctrl-z in a block of a note with nothing left to undo in it: the owner may undo what was
    /// done to the whole note.
    NothingToUndo,
}

impl EventEmitter<LiveEvent> for LiveBlock {}

/// Typing within this of the last edit is undone with it.
const TYPING: Duration = Duration::from_millis(600);

pub struct LiveBlock {
    text: String,
    selected: Range<usize>,
    /// The caret is at the start of the selection.
    reversed: bool,
    /// Text being composed by an input method.
    marked: Option<Range<usize>>,
    /// Where vertical moves aim, kept across them.
    /// The x vertical moves aim at, and the top of the line they reached, from the text's corner
    /// and in heights of a line, so that they go on after a zoom: an index where a line wraps is
    /// drawn at the end of the line above, not where the caret went.
    goal: Option<Point<f32>>,
    focus: FocusHandle,
    layout: Option<ZoomLayout>,
    /// How wide its text may be on the canvas it is typed on ([`ZoomText::across`]).
    room: Cell<Option<f32>>,
    /// The marks left out of the layout: those away from the caret, so the block reads as it
    /// does when it is not edited.
    hidden: Vec<Range<usize>>,
    /// How its text is drawn (marks, fenced code's colours, broken links), for the text and theme
    /// it was found for: found again when the text changes, not on each frame. With its headings.
    looks: Option<(String, bool, Runs, Vec<Heading>)>,
    /// Its headings are drawn at their size: a card's, whose text is typed whole.
    headed: bool,
    /// A caret placed from the window's coordinates once the text is laid out.
    pending: Option<Caret>,
    selecting: bool,
    /// Where the pointer dragged from beside the text is, before the text is laid out.
    dragged: Option<Point<Pixels>>,
    /// The passages of it that are commented.
    marks: Vec<Commented>,
    undo: Vec<Version>,
    redo: Vec<Version>,
    last_edit: Option<Instant>,
    /// How far the marks are shown: they fade in as the block opens, out as it closes.
    shown: Motion,
    /// How far they were shown when it was last drawn fading, and which.
    #[cfg(test)]
    faded: Option<(f32, Vec<String>)>,
    /// A table's cell or a list's line: Enter and Backspace at its start go to its owner.
    single_line: bool,
    /// The most bytes its text holds: what is typed or pasted past them is left out.
    most: Option<usize>,
    /// A block of a note: Ctrl-a selects the whole note, through its owner, not this block.
    in_note: bool,
    /// The whole note is selected: the keys go to the owner (`LiveEvent::Note`).
    whole: bool,
    /// What its links are checked against: a broken one is drawn as reading draws it.
    links: Rc<Links>,
    /// The colours and the code font it is drawn in, when they are not the window's: a slide's.
    dress: Option<(Palette, SharedString)>,
    /// What Enter does to the text and its selection, when it is more than a line break.
    enter: Option<Enter>,
    /// A line break typed in a paragraph is still one once read ([`line_break`]).
    keeps_breaks: bool,
    /// The line breaks typed that wait for their mark ([`Edited::kept`]).
    kept: Vec<usize>,
    /// Past a `\` just typed: what comes next is escaped by it, even at the end of a line.
    escaped: Option<usize>,
    /// What a paste makes of a text copied with its HTML; the plain text is pasted without it.
    rich: Option<Rich>,
    _blur: Subscription,
}

/// A text to go back to, its selection, and its line breaks that wait for their mark.
type Version = (String, Range<usize>, Vec<usize>);

/// The text and the selection after Enter.
pub type Enter = fn(&str, &Range<usize>) -> (String, Range<usize>);

/// The text and the selection once the HTML given first, copied with the plain text after it, is
/// pasted over the selection; none when the plain text does as well.
pub type Rich = fn(&str, &str, &str, &Range<usize>) -> Option<(String, Range<usize>)>;

impl LiveBlock {
    pub fn new(
        text: String,
        caret: Caret,
        links: Rc<Links>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |_, _, cx| cx.emit(LiveEvent::Blur));
        let mut shown = Motion::settled(0.);
        shown.animate(
            1.,
            ENTER,
            cx.background_executor().now(),
            cx.reduce_motion(),
        );
        Self {
            text,
            selected: 0..0,
            reversed: false,
            marked: None,
            goal: None,
            focus,
            layout: None,
            room: Cell::new(None),
            hidden: Vec::new(),
            looks: None,
            headed: false,
            pending: Some(caret),
            selecting: false,
            dragged: None,
            marks: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            shown,
            #[cfg(test)]
            faded: None,
            single_line: false,
            most: None,
            in_note: false,
            whole: false,
            links,
            dress: None,
            enter: None,
            keeps_breaks: false,
            kept: Vec::new(),
            escaped: None,
            rich: None,
            _blur: blur,
        }
    }

    /// Drawn in the colours of `palette`, its code in `code_font`: a slide's, not the window's.
    pub fn dressed(mut self, palette: Palette, code_font: SharedString) -> Self {
        self.dress = Some((palette, code_font));
        self
    }

    /// Draws the headings of its text at the size they are read at, on a canvas: a card's.
    pub fn with_headings(mut self) -> Self {
        self.headed = true;
        self
    }

    /// Enter goes on as `enter` says: a new paragraph, the next item of a list.
    pub fn entering(mut self, enter: Enter) -> Self {
        self.enter = Some(enter);
        self
    }

    /// Enter in a paragraph writes a line break that is still one once the text is read.
    pub fn keeping_breaks(mut self) -> Self {
        self.keeps_breaks = true;
        self
    }

    /// A paste keeps of the HTML copied what `rich` makes of it.
    pub fn pasting(mut self, rich: Rich) -> Self {
        self.rich = Some(rich);
        self
    }

    pub fn selection(&self) -> Range<usize> {
        self.selected.clone()
    }

    /// The text and its selection changed at once, by a button: undone alone.
    pub fn rewrite(&mut self, text: String, selected: Range<usize>, cx: &mut Context<Self>) {
        if text != self.text {
            self.undo.push(self.version());
            self.redo.clear();
        }
        self.last_edit = None;
        self.text = text;
        self.kept.clear();
        self.selected =
            floor_char(&self.text, selected.start)..floor_char(&self.text, selected.end);
        self.reversed = false;
        self.marked = None;
        self.goal = None;
        cx.emit(LiveEvent::Change);
        cx.notify();
    }

    /// Opened again while its marks were fading out, `shown` as far: they come back from there. Its
    /// caret is placed at once when it does not wait for the text to be laid out, or the marks would
    /// be gone for a frame.
    pub fn going_on(mut self, shown: f32, cx: &mut Context<Self>) -> Self {
        self.shown = Motion::settled(shown);
        self.shown.animate(
            1.,
            ENTER,
            cx.background_executor().now(),
            cx.reduce_motion(),
        );
        let (start, end) = match self.pending {
            Some(Caret::Start) => (0, 0),
            Some(Caret::End) => (self.text.len(), self.text.len()),
            Some(Caret::Offset(at)) => (at, at),
            Some(Caret::Range(start, end)) => (start, end),
            _ => return self,
        };
        let start = floor_char(&self.text, start);
        self.selected = start..floor_char(&self.text, end).max(start);
        self.pending = None;
        self
    }

    /// How far its marks are shown now.
    pub fn shown(&self, cx: &App) -> f32 {
        self.shown.value(cx.background_executor().now())
    }

    /// Left for the note to be read: the marks around the caret go as they came, in as long and
    /// along the same curve. It is drawn by [`Fading`] from now on.
    pub fn fade(&mut self, cx: &mut Context<Self>) {
        let (looks, _) = self.looked(crate::render::is_dark(cx));
        let selected = &self.selected;
        let near = |(from, to): (usize, usize)| {
            self.pending.is_none() && selected.start <= to && selected.end >= from
        };
        let away = looks
            .into_iter()
            .filter(|(_, look)| look.ink == Ink::Mark && look.zone.is_some_and(|zone| !near(zone)));
        self.hidden = away.map(|(range, _)| range).collect();
        self.shown.animate(
            0.,
            ENTER,
            cx.background_executor().now(),
            cx.reduce_motion(),
        );
    }

    /// How its text is drawn, with its headings, found again when it or the theme changed.
    fn looked(&mut self, dark: bool) -> (Runs, Vec<Heading>) {
        let known = self.looks.as_ref();
        if known.is_none_or(|(text, was_dark, ..)| *text != self.text || *was_dark != dark) {
            let colours = code_colours(&self.text, dark);
            let links = self.links.clone();
            let tree = parsed(&self.text);
            let headings = match self.headed {
                true => headings(&self.text, &tree.root),
                false => Vec::new(),
            };
            let broken = |link: &str| links.broken(link);
            let found = looks(&self.text, &tree.root, &colours, &headings, &broken);
            self.looks = Some((self.text.clone(), dark, found, headings));
        }
        self.looks
            .as_ref()
            .map(|(_, _, looks, headings)| (looks.clone(), headings.clone()))
            .unwrap_or_default()
    }

    /// The address of the link drawn at `position`.
    pub fn link_under(&self, position: Point<Pixels>) -> Option<String> {
        let at = self.layout.as_ref()?.index_for_position(position).ok()?;
        link_at(&self.text, source_at(&self.text, &self.hidden, Ok(at)))
    }

    /// What [`Fading`] draws of it.
    fn faded(
        &mut self,
        start: usize,
        picks: Rc<Picks>,
        plain: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let code_font: SharedString = cx.global::<Config>().code_font.clone().into();
        let now = cx.background_executor().now();
        if self.shown.is_running(now) {
            window.request_animation_frame();
        }
        let shown = self.shown.value(now);
        let (looks, _) = self.looked(crate::render::is_dark(cx));
        let is_mark = |look: &Look| look.ink == Ink::Mark && look.zone.is_some();
        if shown == 0. {
            // Its lines break as they do once read.
            let marks = looks.iter().filter(|(_, look)| is_mark(look));
            self.hidden = marks.map(|(range, _)| range.clone()).collect();
        }
        let looks: Vec<_> = looks
            .into_iter()
            .filter(|(range, _)| !self.hidden.contains(range))
            .collect();
        let (mut text, mut marks, mut pieces) = (String::new(), Vec::new(), Pieces::new());
        for (range, look) in &looks {
            let at = text.len()..text.len() + range.len();
            text.push_str(&self.text[range.clone()]);
            match is_mark(look) {
                true => marks.push(at),
                false => {
                    let written = start + range.start..start + range.end;
                    pieces.push((at, Origin::exact(written)));
                }
            }
        }
        #[cfg(test)]
        {
            let marks = marks.iter().map(|at| text[at.clone()].to_string());
            self.faded = Some((shown, marks.collect()));
        }
        let base = window.text_style();
        let inks = Inks {
            text: base.color,
            mark: p.faint.opacity(shown),
            link: crate::kit::link(&p),
            broken: p.fail,
            shade: p.card2,
        };
        let runs: Vec<TextRun> = looks
            .iter()
            .map(|(range, look)| {
                let font = face(look, base.font(), &code_font, cx.text_system());
                text_run(look, range.len(), font, &inks)
            })
            .collect();
        let text = ZoomText::new(text).with_runs(runs).giving_way(marks, shown);
        let layout = text.layout().clone();
        self.layout = Some(layout.clone());
        let (source, hidden, drawn) = (self.text.clone(), self.hidden.clone(), layout.clone());
        let over = move |position| {
            let on = drawn.index_for_position(position);
            on.is_ok() && over_link(&source, &hidden, on)
        };
        div()
            .relative()
            .child(text)
            .child(picking::over_words(picks, layout, pieces))
            .child(crate::render::link_layer(over, plain))
    }

    /// Fades the marks out for another block to be edited: this one is read again once they are
    /// gone.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.selected = self.caret()..self.caret();
        self.shown.animate(
            0.,
            MODAL,
            cx.background_executor().now(),
            cx.reduce_motion(),
        );
        cx.notify();
    }

    /// Breaks its lines, on a canvas, for `room` of the canvas's pixels, as the text it stands for.
    pub fn across(&self, room: Option<f32>) {
        self.room.set(room);
    }

    pub fn single_line(mut self) -> Self {
        self.single_line = true;
        self
    }

    /// Its text holds no more than `most` bytes: a long paste is cut to fit ([`fitting`]). One
    /// longer already is never made longer.
    pub fn at_most(mut self, most: usize) -> Self {
        self.most = Some(most);
        self
    }

    pub fn in_note(mut self) -> Self {
        self.in_note = true;
        self
    }

    /// The whole note is selected, or no more: while it is, the block draws neither its caret
    /// nor its own selection, and hands the keys to its owner.
    pub fn set_whole(&mut self, whole: bool, cx: &mut Context<Self>) {
        self.whole = whole;
        cx.notify();
    }

    /// Hands `key` to the owner when the whole note is selected: true then. A move ends the
    /// selection and puts the caret at the block's start or end, the side the note's goes to.
    fn whole_key(&mut self, key: Key, cx: &mut Context<Self>) -> bool {
        if !self.whole {
            return false;
        }
        match key {
            Key::Move { end } => {
                self.whole = false;
                self.goal = None;
                self.move_to(if end { self.text.len() } else { 0 }, cx);
            }
            Key::Drop => {
                self.whole = false;
                cx.notify();
            }
            _ => {}
        }
        cx.emit(LiveEvent::Note(key));
        true
    }

    /// A key that moves the caret, `end` if towards the note's end: with the whole note
    /// selected it ends that selection, as a move ends a selection within the block.
    fn moving<A: Action>(
        end: bool,
        handler: fn(&mut Self, &A, &mut Window, &mut Context<Self>),
    ) -> impl Fn(&mut Self, &A, &mut Window, &mut Context<Self>) + 'static {
        move |this: &mut Self, action: &A, window: &mut Window, cx: &mut Context<Self>| {
            if !this.whole_key(Key::Move { end }, cx) {
                handler(this, action, window, cx);
            }
        }
    }

    /// Takes the caret, at its start or its end: a table's cell moved to.
    pub fn enter(&mut self, end: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_at(if end { self.text.len() } else { 0 }, window, cx);
    }

    /// Takes the caret at the offset `at`: where two lines were joined.
    pub fn enter_at(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.goal = None;
        self.move_to(floor_char(&self.text, at), cx);
    }

    pub fn value(&self) -> &str {
        &self.text
    }

    /// Gives the block a new text, the formatted one: the caret and the selection keep their
    /// offsets where the new text has them, moved back to the start of a character they would
    /// fall inside.
    pub fn set_value(&mut self, text: String, cx: &mut Context<Self>) {
        if text != self.text {
            self.kept.clear();
        }
        self.text = text;
        self.selected =
            floor_char(&self.text, self.selected.start)..floor_char(&self.text, self.selected.end);
        self.marked = None;
        self.goal = None;
        cx.notify();
    }

    /// Writes the text an assistive technology gives in place of the block's, as if it were typed.
    fn write(&mut self, data: Option<&ActionData>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActionData::Value(text)) = data else {
            return;
        };
        let text = match self.single_line {
            true => text.replace('\n', " "),
            false => text.to_string(),
        };
        let all = 0..self.utf16(self.text.len());
        self.replace_text_in_range(Some(all), &text, window, cx);
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn caret(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selected = at..at;
        self.reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = at;
        } else {
            self.selected.end = at;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        cx.notify();
    }

    fn previous(&self, at: usize) -> usize {
        self.text[..at]
            .char_indices()
            .next_back()
            .map_or(0, |(ix, _)| ix)
    }

    fn next(&self, at: usize) -> usize {
        self.text[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8())
    }

    fn word_before(&self, at: usize) -> usize {
        let before = &self.text[..at];
        let trimmed = before.trim_end();
        trimmed
            .rfind(|c: char| c.is_whitespace())
            .map_or(0, |ix| ix + 1)
            .min(trimmed.len())
    }

    fn word_after(&self, at: usize) -> usize {
        let after = &self.text[at..];
        let start = after.len() - after.trim_start().len();
        after[start..]
            .find(char::is_whitespace)
            .map_or(self.text.len(), |ix| at + start + ix)
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |ix| ix + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |ix| at + ix)
    }

    /// The index one line of the layout above or below `at`, none past the block's edge.
    fn vertical(&mut self, at: usize, down: bool) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let (corner, height) = (layout.bounds().origin, layout.line_height());
        let aimed = self.goal.map(|goal| corner.y + height * goal.y);
        let here = layout.caret(to_shown(&self.hidden, at), aimed)?;
        let x = self.goal.map_or(here.x, |goal| corner.x + height * goal.x);
        let top = layout.beside(here.y, down)?;
        self.goal = Some(point((x - corner.x) / height, (top - corner.y) / height));
        // A hair right: at the edge of a letter, what is rounded would find the one before.
        let shown = layout
            .index_for_position(point(x + px(0.05), top + height * 0.5))
            .unwrap_or_else(|ix| ix);
        // The layout can be a frame older than the text.
        Some(floor_char(&self.text, from_shown(&self.hidden, shown)))
    }

    fn step(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        match self.vertical(self.caret(), down) {
            Some(at) if select => self.select_to(at, cx),
            Some(at) => {
                self.selected = at..at;
                self.reversed = false;
                cx.notify();
            }
            None if select => {
                let edge = if down { self.text.len() } else { 0 };
                self.select_to(edge, cx);
            }
            None => cx.emit(LiveEvent::Leave(if down {
                Edge::Below
            } else {
                Edge::Above
            })),
        }
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        if !self.selected.is_empty() {
            return self.move_to(self.selected.start, cx);
        }
        if self.caret() == 0 {
            return cx.emit(LiveEvent::Leave(Edge::Before));
        }
        self.move_to(self.previous(self.caret()), cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        if !self.selected.is_empty() {
            return self.move_to(self.selected.end, cx);
        }
        if self.caret() == self.text.len() {
            return cx.emit(LiveEvent::Leave(Edge::After));
        }
        self.move_to(self.next(self.caret()), cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.step(false, false, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.step(true, false, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.select_to(self.previous(self.caret()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.select_to(self.next(self.caret()), cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.step(false, true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.step(true, true, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.move_to(self.word_before(self.caret()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.move_to(self.word_after(self.caret()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.select_to(self.word_before(self.caret()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.select_to(self.word_after(self.caret()), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.move_to(self.line_start(self.caret()), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.move_to(self.line_end(self.caret()), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.select_to(self.line_start(self.caret()), cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.select_to(self.line_end(self.caret()), cx);
    }

    fn first(&mut self, _: &First, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.move_to(0, cx);
    }

    fn last(&mut self, _: &Last, _: &mut Window, cx: &mut Context<Self>) {
        self.goal = None;
        self.move_to(self.text.len(), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.in_note {
            if !self.whole {
                cx.emit(LiveEvent::SelectNote);
            }
            return;
        }
        self.selected = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.whole_key(Key::Replace(String::new()), cx) {
            return;
        }
        if self.single_line && self.selected == (0..0) {
            return cx.emit(LiveEvent::Join);
        }
        if self.join(true, cx) {
            return;
        }
        if self.selected.is_empty() {
            let at = self.caret();
            self.selected = self.previous(at)..at;
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    /// Joins the line of the caret to the one above (`back`) or under it, when a line break kept
    /// parts them there: true then. Undone alone.
    fn join(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        if !self.keeps_breaks || !self.selected.is_empty() {
            return false;
        }
        let Some(range) = line_break::joining(&self.text, &self.kept, self.caret(), back) else {
            return false;
        };
        self.last_edit = None;
        self.put(line_break::typed(&self.text, &self.kept, &range, ""), cx);
        self.last_edit = None;
        true
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.whole_key(Key::Replace(String::new()), cx) || self.join(false, cx) {
            return;
        }
        if self.selected.is_empty() {
            let at = self.caret();
            self.selected = at..self.next(at);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.whole_key(Key::Replace(String::new()), cx) {
            return;
        }
        if self.selected.is_empty() {
            let at = self.caret();
            self.selected = self.word_before(at)..at;
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        if self.whole_key(Key::Replace("\n".into()), cx) {
            return;
        }
        if self.single_line {
            return cx.emit(LiveEvent::Break(self.caret()));
        }
        if let Some(enter) = self.enter {
            let (text, selected) = enter(&self.text, &self.selected);
            return self.rewrite(text, selected, cx);
        }
        if self.keeps_breaks
            && let Some(edited) = line_break::entered(&self.text, &self.kept, &self.selected)
        {
            return self.put(edited, cx);
        }
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn version(&self) -> Version {
        (self.text.clone(), self.selected.clone(), self.kept.clone())
    }

    /// The text becomes `edited`, undone with what was typed just before.
    fn put(&mut self, edited: Edited, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self.last_edit.is_none_or(|last| now - last > TYPING) {
            self.undo.push(self.version());
            self.redo.clear();
        }
        self.last_edit = Some(now);
        self.text = edited.text;
        self.kept = edited.kept;
        self.selected = edited.caret..edited.caret;
        self.escaped = None;
        self.reversed = false;
        self.marked = None;
        self.goal = None;
        cx.emit(LiveEvent::Change);
        cx.notify();
    }

    /// Where `text` goes when it is typed at `range`: at the end of a line, before the mark that
    /// keeps its line break, which would be a `\` with a text after it.
    fn before_mark(&self, range: Range<usize>, text: &str) -> Range<usize> {
        if !self.keeps_breaks
            || !range.is_empty()
            || text.is_empty()
            || text.starts_with('\n')
            || self.escaped == Some(range.start)
        {
            return range;
        }
        let at = line_break::before_mark(&self.text, range.start);
        at..at
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.whole_key(Key::Copy, cx) {
            return;
        }
        if !self.selected.is_empty() {
            let text = self.text[self.selected.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.whole_key(Key::Cut, cx) {
            return;
        }
        if !self.selected.is_empty() {
            let text = self.text[self.selected.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rich) = self.rich {
            return self.paste_rich(rich, window, cx);
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            if self.whole_key(Key::Replace(text.clone()), cx) {
                return;
            }
            // A paste is undone alone.
            self.last_edit = None;
            self.replace_text_in_range(None, &text, window, cx);
            self.last_edit = None;
        }
    }

    /// Pastes the clipboard through `rich`. The program that holds it may be slow to give it: it is
    /// waited for, and its HTML read, off the main thread.
    fn paste_rich(&mut self, rich: Rich, window: &mut Window, cx: &mut Context<Self>) {
        let read = cx.read_from_clipboard_async();
        let asked = (self.text.clone(), self.selected.clone());
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Some(item)) = read.await else {
                return;
            };
            let Some(plain) = item.text() else {
                return;
            };
            let Ok(at) = this.read_with(cx, |this, _| this.pasted_at(&asked)) else {
                return;
            };
            let now = match item.metadata().cloned() {
                Some(html) => {
                    let (plain, (text, selected)) = (plain.clone(), at.clone());
                    let work = cx
                        .background_executor()
                        .spawn(async move { rich(&html, &plain, &text, &selected) });
                    work.await
                }
                None => None,
            };
            this.update_in(cx, |this, window, cx| {
                let (text, selected) = this.pasted_at(&asked);
                match now {
                    Some((now, caret)) if (&text, &selected) == (&at.0, &at.1) => {
                        this.rewrite(now, caret, cx)
                    }
                    _ => {
                        this.selected = selected;
                        // A paste is undone alone.
                        this.last_edit = None;
                        this.replace_text_in_range(None, &plain, window, cx);
                        this.last_edit = None;
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The text a paste goes in, and what it replaces: what was selected when it was asked for, in
    /// `asked`; once the text or the caret has moved on, nothing, at the caret.
    fn pasted_at(&self, asked: &(String, Range<usize>)) -> (String, Range<usize>) {
        let selected = match self.text == asked.0 && self.selected == asked.1 {
            true => self.selected.clone(),
            false => self.caret()..self.caret(),
        };
        (self.text.clone(), selected)
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.whole_key(Key::Drop, cx);
        if self.undo.is_empty() && self.in_note {
            return cx.emit(LiveEvent::NothingToUndo);
        }
        if let Some((text, selected, kept)) = self.undo.pop() {
            self.redo.push(self.version());
            self.text = text;
            self.selected = selected;
            self.kept = kept;
            self.last_edit = None;
            cx.emit(LiveEvent::Change);
            cx.notify();
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.whole_key(Key::Drop, cx);
        if let Some((text, selected, kept)) = self.redo.pop() {
            self.undo.push(self.version());
            self.text = text;
            self.selected = selected;
            self.kept = kept;
            self.last_edit = None;
            cx.emit(LiveEvent::Change);
            cx.notify();
        }
    }

    /// The lines of what is drawn of its text that its `headings` have drawn otherwise, `size` the
    /// text's size.
    fn apart(&self, headings: &[Heading], size: f32) -> Vec<Apart> {
        let shown = |line: Apart| Apart {
            at: to_shown(&self.hidden, line.at.start)..to_shown(&self.hidden, line.at.end),
            ..line
        };
        let lines = apart(&self.text, headings, size).into_iter();
        lines.map(shown).collect()
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        self.layout.as_ref().map_or(0, |layout| {
            source_at(
                &self.text,
                &self.hidden,
                layout.index_for_position(position),
            )
        })
    }

    /// Whether `position` is on the text: the block hears the pointer there by itself.
    pub fn is_over(&self, position: Point<Pixels>) -> bool {
        let layout = self.layout.as_ref();
        layout.is_some_and(|layout| layout.bounds().contains(&position))
    }

    /// How far `position` is from the text: down, then across.
    pub fn away(&self, position: Point<Pixels>) -> (f32, f32) {
        let layout = self.layout.as_ref();
        layout.map_or((f32::MAX, f32::MAX), |layout| {
            distance(layout.bounds(), position)
        })
    }

    /// The pointer, its button held since it was pressed beside the text, is at `position`: what is
    /// between is selected, if the caret is in this text.
    pub fn drag_to(&mut self, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            self.dragged = Some(position);
        } else if self.focus.is_focused(window) {
            self.goal = None;
            let at = self.index_at(position);
            self.select_to(at, cx);
        }
    }

    /// The button pressed beside the text is let go.
    pub fn let_go(&mut self) {
        self.selecting = false;
    }

    /// What of the text is commented, drawn over it.
    pub fn mark(&mut self, marks: Vec<Commented>, cx: &mut Context<Self>) {
        if self.marks != marks {
            self.marks = marks;
            cx.notify();
        }
    }

    pub fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.whole_key(Key::Drop, cx);
        window.focus(&self.focus, cx);
        self.goal = None;
        let at = self.index_at(event.position);
        if event.modifiers.secondary()
            && let Some(link) = link_at(&self.text, at)
        {
            return cx.emit(LiveEvent::Follow(link));
        }
        match event.click_count {
            2 => {
                self.selected = match self.in_note {
                    true => word_around(&self.text, at),
                    false => self.word_before(self.next(at))..self.word_after(at),
                };
                self.reversed = false;
                cx.notify();
            }
            3.. => {
                self.selected = self.line_start(at)..self.line_end(at);
                self.reversed = false;
                cx.notify();
            }
            _ if event.modifiers.shift => self.select_to(at, cx),
            _ => {
                self.selecting = true;
                self.move_to(at, cx);
            }
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.dragging() {
            let at = self.index_at(event.position);
            self.select_to(at, cx);
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        cx.notify();
    }

    /// Places the caret asked for at the opening, now that the text is laid out.
    fn place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = match self.pending.take() {
            Some(Caret::Start) => 0,
            Some(Caret::End) => self.text.len(),
            Some(Caret::Offset(at)) => floor_char(&self.text, at),
            Some(Caret::Range(start, end)) => {
                let start = floor_char(&self.text, start);
                self.move_to(start, cx);
                let end = floor_char(&self.text, end).max(start);
                return self.select_to(end, cx);
            }
            Some(Caret::At(position)) => self.index_at(position),
            Some(Caret::Inside(position))
                if self
                    .layout
                    .as_ref()
                    .is_some_and(|layout| layout.bounds().contains(&position)) =>
            {
                window.focus(&self.focus, cx);
                self.index_at(position)
            }
            _ => {
                self.dragged = None;
                return cx.notify();
            }
        };
        self.move_to(at, cx);
        if let Some(position) = self.dragged.take() {
            let to = self.index_at(position);
            self.select_to(to, cx);
        }
    }

    fn utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())]
            .chars()
            .map(char::len_utf16)
            .sum()
    }

    fn offset(&self, utf16: usize) -> usize {
        let mut count = 0;
        for (ix, c) in self.text.char_indices() {
            if count >= utf16 {
                return ix;
            }
            count += c.len_utf16();
        }
        self.text.len()
    }

    fn range_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16(range.start)..self.utf16(range.end)
    }

    fn range_offsets(&self, range: &Range<usize>) -> Range<usize> {
        self.offset(range.start)..self.offset(range.end)
    }
}

impl EntityInputHandler for LiveBlock {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_offsets(&range);
        adjusted.replace(self.range_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_utf16(&self.selected),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Typed over the whole note; an input method's own range is the block's.
        if range.is_none() && self.marked.is_none() && self.whole_key(Key::Replace(text.into()), cx)
        {
            return;
        }
        self.whole_key(Key::Drop, cx);
        let range = range
            .map(|range| self.range_offsets(&range))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        // Nothing of it fits, nothing replaced: no change, nothing to undo.
        let fitted = fitting(&self.text, &range, text, self.most);
        if fitted.is_empty() && !text.is_empty() && range.is_empty() {
            return;
        }
        let text = fitted;
        let range = self.before_mark(range, text);
        let edited = match self.keeps_breaks {
            true => line_break::typed(&self.text, &self.kept, &range, text),
            false => Edited::plain(&self.text, &range, text),
        };
        self.put(edited, cx);
        self.escaped = text.ends_with('\\').then_some(self.caret());
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.whole_key(Key::Drop, cx);
        let range = range
            .map(|range| self.range_offsets(&range))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let text = fitting(&self.text, &range, text, self.most);
        let range = self.before_mark(range, text);
        self.kept = line_break::shifted(&self.kept, &range, text.len());
        self.text.replace_range(range.clone(), text);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        self.selected = selected
            .map(|within| {
                let within = within.start + range.start..within.end + range.start;
                self.range_offsets(&within)
            })
            .unwrap_or(range.start + text.len()..range.start + text.len());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.range_offsets(&range);
        let start = layout.position_for_index(to_shown(&self.hidden, range.start))?;
        let end = layout.position_for_index(to_shown(&self.hidden, range.end))?;
        Some(Bounds::from_corners(
            start,
            point(end.x.max(start.x), end.y + layout.line_height()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.utf16(self.index_at(point)))
    }
}

/// What of `typed` goes in place of `range` of `text`, which holds no more than `most` bytes:
/// its start, cut at the start of the character the room left ends in. Nothing when there is no
/// room left, `text` being as long already.
fn fitting<'a>(text: &str, range: &Range<usize>, typed: &'a str, most: Option<usize>) -> &'a str {
    let Some(most) = most else {
        return typed;
    };
    let room = most.saturating_sub(text.len().saturating_sub(range.len()));
    &typed[..floor_char(typed, room)]
}

/// The offset `at`, within `text` and at the start of the character it falls in: an offset kept
/// from another text can fall inside an `é`.
fn floor_char(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The word at `at` of a note's Markdown, what a double click selects: without the marks nor the
/// punctuation around it, unless it is nothing else.
fn word_around(text: &str, at: usize) -> Range<usize> {
    let ends = |c: char| c.is_whitespace() || "*`[]()<>|~".contains(c);
    let start = text[..at]
        .char_indices()
        .rfind(|(_, c)| ends(*c))
        .map_or(0, |(ix, c)| ix + c.len_utf8());
    let end = text[at..].find(ends).map_or(text.len(), |ix| at + ix);
    let word = &text[start..end];
    let mark = |c: char| c.is_ascii_punctuation();
    let bare = word.trim_start_matches(mark);
    if bare.is_empty() {
        return start..end;
    }
    let start = end - bare.len();
    start..start + bare.trim_end_matches(mark).len()
}

/// Where the offset `at` of the text falls in what is drawn of it, `hidden` left out.
fn to_shown(hidden: &[Range<usize>], at: usize) -> usize {
    hidden.iter().fold(at, |shown, range| {
        shown - range.end.min(at).saturating_sub(range.start)
    })
}

/// The offset of the text at the offset `at` of what is drawn: past the marks hidden there.
fn from_shown(hidden: &[Range<usize>], at: usize) -> usize {
    let mut out = at;
    for range in hidden {
        if range.start > out {
            break;
        }
        out += range.len();
    }
    out
}

/// The rectangles a selection covers, line by line of the layout.
fn selection(layout: &ZoomLayout, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return Vec::new();
    };
    let height = layout.line_height();
    let bounds = layout.bounds();
    if start.y == end.y {
        return vec![Bounds::from_corners(start, point(end.x, end.y + height))];
    }
    let mut out = vec![Bounds::from_corners(
        start,
        point(bounds.right(), start.y + height),
    )];
    if end.y > start.y + height {
        out.push(Bounds::from_corners(
            point(bounds.left(), start.y + height),
            point(bounds.right(), end.y),
        ));
    }
    out.push(Bounds::from_corners(
        point(bounds.left(), end.y),
        point(end.x, end.y + height),
    ));
    out
}

/// A block of a note just edited, drawn where it is read while its marks fade out: what it draws
/// says where it is written, its text being at `start` of the note, so that it is selected in
/// meanwhile. Drawn by the page, in the same frames, and not a view of its own: where a text is
/// painted is let go of as its row is ([`picking::begins`]).
#[derive(IntoElement)]
pub struct Fading {
    pub block: Entity<LiveBlock>,
    pub start: usize,
    pub picks: Rc<Picks>,
    /// A plain click follows a link: the hand is over it.
    pub plain: bool,
}

impl RenderOnce for Fading {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (start, picks, plain) = (self.start, self.picks, self.plain);
        self.block
            .update(cx, |block, cx| block.faded(start, picks, plain, window, cx))
    }
}

#[cfg(test)]
impl LiveBlock {
    /// How far its marks were shown when it was last drawn fading, and which.
    pub fn last_faded(&self) -> Option<(f32, Vec<String>)> {
        self.faded.clone()
    }

    /// What is selected of its text.
    pub fn chosen(&self) -> &str {
        &self.text[self.selected.clone()]
    }

    /// What of its text is drawn as commented.
    pub fn marked(&self) -> Vec<String> {
        let marks = self.marks.iter();
        marks
            .map(|mark| self.text[mark.at.clone()].to_string())
            .collect()
    }
}

impl Render for LiveBlock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, code_font) = match &self.dress {
            Some((palette, code_font)) => (*palette, code_font.clone()),
            None => (palette(cx), cx.global::<Config>().code_font.clone().into()),
        };
        let link = crate::kit::link(&p);
        let now = cx.background_executor().now();
        if self.shown.is_running(now) {
            window.request_animation_frame();
        }
        let shown = self.shown.value(now);
        let closing = self.shown.target() == 0.;
        let base = window.text_style();
        let dark = match self.dress {
            Some(_) => p.bg.l < 0.5,
            None => crate::render::is_dark(cx),
        };
        let (looks, headings) = self.looked(dark);
        // Marks show around the caret only. Closing, they go at once but for a line's leading
        // ones, which slide away; a block not yet given its caret is laid out as it is read,
        // so the click that opened it lands where it was aimed.
        let first = looks.first().map(|(range, _)| range.clone());
        let near = |zone: Option<(usize, usize)>| {
            let (start, end) = (self.selected.start, self.selected.end);
            self.focus.is_focused(window)
                && self.pending.is_none()
                && !closing
                && zone.is_some_and(|(from, to)| start <= to && end >= from)
        };
        let before = std::mem::take(&mut self.hidden);
        self.hidden = looks
            .iter()
            .filter(|(range, look)| {
                look.ink == Ink::Mark
                    && look.zone.is_some()
                    && !near(look.zone)
                    && !(closing && first.as_ref() == Some(range) && !before.contains(range))
            })
            .map(|(range, _)| range.clone())
            .collect();
        let looks: Vec<_> = looks
            .into_iter()
            .filter(|(range, _)| !self.hidden.contains(range))
            .collect();
        let shown_text: String = looks
            .iter()
            .map(|(range, _)| &self.text[range.clone()])
            .collect();
        let inks = Inks {
            text: base.color,
            mark: p.faint.opacity(shown),
            link,
            broken: p.fail,
            shade: p.card2,
        };
        let runs: Vec<TextRun> = looks
            .iter()
            .map(|(range, look)| {
                let font = face(look, base.font(), &code_font, cx.text_system());
                text_run(look, range.len(), font, &inks)
            })
            .collect();
        // The marks a first line starts with (`# `, `- `) push its text aside: it slides there
        // as they appear, rather than jumping.
        let prefix = looks
            .first()
            .filter(|(range, look)| {
                look.ink == Ink::Mark
                    && !self.text[range.clone()].contains('\n')
                    && range.end < self.text.len()
                    && !self.text.starts_with(['`', '~'])
            })
            .map_or(px(0.), |(range, _)| {
                let heading = headings.first().filter(|heading| heading.at.start == 0);
                let scale = heading.map_or(1., |heading| heading_scale(heading.level));
                let font_size = base.font_size.to_pixels(window.rem_size()) * scale;
                window
                    .text_system()
                    .shape_line(
                        self.text[range.clone()].to_string().into(),
                        font_size,
                        &runs[..1],
                        None,
                    )
                    .width
            });
        let text = ZoomText::new(shown_text)
            .across(self.room.get())
            .with_apart(self.apart(&headings, cx.global::<Config>().font_size))
            .with_runs(runs);
        let layout = text.layout().clone();
        self.layout = Some(layout.clone());
        let entity = cx.entity();
        let focus = self.focus.clone();
        let drawn = |at| to_shown(&self.hidden, at);
        let (selected, caret) = (
            drawn(self.selected.start)..drawn(self.selected.end),
            drawn(self.caret()),
        );
        let (caret_ink, selection_ink) = (p.acc, p.run.opacity(0.28));
        let marks = self.marks.iter();
        let marks: Vec<_> = marks
            .map(|mark| (drawn(mark.at.start)..drawn(mark.at.end), mark.inks))
            .collect();
        let goal = self.goal;
        let placing = self.pending.is_some();
        let whole = self.whole;
        let (source, hidden) = (self.text.clone(), self.hidden.clone());
        let link_layout = layout.clone();
        // A plain click places the caret, on a link as anywhere: the hand only with Ctrl held,
        // and where `mouse_down` follows one, the nearest character beside the text included.
        let over =
            move |position| over_link(&source, &hidden, link_layout.index_for_position(position));
        // Copied only for a client that reads it: this runs at every frame.
        let said = (window.is_a11y_active() || cfg!(test)).then(|| self.text.clone());
        let written = cx.entity().downgrade();
        crate::kit::live_input(div().id("live-block"), self.single_line, said)
            .when(!closing, |d| {
                d.key_context("LiveBlock").on_a11y_action(
                    AccessibleAction::SetValue,
                    move |data, window, cx| {
                        written
                            .update(cx, |this, cx| this.write(data, window, cx))
                            .ok();
                    },
                )
            })
            .track_focus(&self.focus)
            .cursor(crate::render::EDITABLE)
            .on_action(cx.listener(Self::moving(false, Self::left)))
            .on_action(cx.listener(Self::moving(true, Self::right)))
            .on_action(cx.listener(Self::moving(false, Self::up)))
            .on_action(cx.listener(Self::moving(true, Self::down)))
            .on_action(cx.listener(Self::moving(false, Self::select_left)))
            .on_action(cx.listener(Self::moving(true, Self::select_right)))
            .on_action(cx.listener(Self::moving(false, Self::select_up)))
            .on_action(cx.listener(Self::moving(true, Self::select_down)))
            .on_action(cx.listener(Self::moving(false, Self::word_left)))
            .on_action(cx.listener(Self::moving(true, Self::word_right)))
            .on_action(cx.listener(Self::moving(false, Self::select_word_left)))
            .on_action(cx.listener(Self::moving(true, Self::select_word_right)))
            .on_action(cx.listener(Self::moving(false, Self::home)))
            .on_action(cx.listener(Self::moving(true, Self::end)))
            .on_action(cx.listener(Self::moving(false, Self::select_home)))
            .on_action(cx.listener(Self::moving(true, Self::select_end)))
            .on_action(cx.listener(Self::moving(false, Self::first)))
            .on_action(cx.listener(Self::moving(true, Self::last)))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .relative()
            .left(-prefix * (1. - shown))
            .child(text)
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        if placing {
                            entity.update(cx, |this, cx| this.place(window, cx));
                            // What is asked while a frame is painted draws none: without motion, no
                            // other would come, and the keys would not reach the text.
                            cx.defer(move |cx| entity.update(cx, |_, cx| cx.notify()));
                            return;
                        }
                        if closing {
                            return;
                        }
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        for (range, inks) in &marks {
                            for rect in selection(&layout, range) {
                                commented(rect, *inks, window);
                            }
                        }
                        // A table's other cells keep no caret; the whole note selected is drawn
                        // by its owner, over every block.
                        if !focus.is_focused(window) || whole {
                            return;
                        }
                        for rect in selection(&layout, &selected) {
                            window.paint_quad(fill(rect, selection_ink));
                        }
                        let height = layout.line_height();
                        let aimed = goal.map(|goal| layout.bounds().top() + height * goal.y);
                        if selected.is_empty()
                            && let Some(at) = layout.caret(caret, aimed)
                        {
                            let caret = Bounds::new(at, size(px(2.), height));
                            window.paint_quad(fill(caret, caret_ink));
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(crate::render::link_layer(over, false))
            .test_support()
    }
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Ink {
    #[default]
    Text,
    /// A Markdown mark: `#`, `**`, a backtick, a link's address.
    Mark,
    Link,
    /// A link to a file or an anchor that is not there.
    Broken,
}

/// How a piece of the text is drawn.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
struct Look {
    bold: bool,
    italic: bool,
    mono: bool,
    strike: bool,
    /// Inline code's tinted ground.
    shade: bool,
    ink: Ink,
    /// Where the caret shows a mark: its line, or what it marks. A fence's show always.
    zone: Option<(usize, usize)>,
    /// Fenced code's colour, by its language.
    colour: Option<Rgba>,
}

/// The colours a block's runs are drawn in.
struct Inks {
    text: Hsla,
    mark: Hsla,
    link: Hsla,
    broken: Hsla,
    /// Inline code's ground.
    shade: Hsla,
}

/// How `len` bytes of the text are drawn, in `font`. A link keeps its colour but no underline:
/// in a block being edited a plain click places the caret; only Ctrl-click follows the link.
/// The font a run is drawn in: `font`, the block's, as `look` asks. An italic in the family
/// the block is read in, so that its text keeps its width once edited.
fn face(look: &Look, mut font: Font, code_font: &SharedString, text: &TextSystem) -> Font {
    if look.mono {
        font.family = code_font.clone();
    }
    if look.bold {
        font.weight = FontWeight::BOLD;
    }
    if look.italic {
        font.style = FontStyle::Italic;
        font.family = crate::fonts::italic_family(&font.family, look.mono, text);
    }
    font
}

fn text_run(look: &Look, len: usize, font: Font, inks: &Inks) -> TextRun {
    TextRun {
        len,
        font,
        color: match look.ink {
            Ink::Text => look.colour.map_or(inks.text, Hsla::from),
            Ink::Mark => inks.mark,
            Ink::Link => inks.link,
            Ink::Broken => inks.broken,
        },
        background_color: look.shade.then_some(inks.shade),
        underline: None,
        strikethrough: look.strike.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
    }
}

/// A heading of a text, its lines but the one that underlines it.
#[derive(Clone, Debug, PartialEq)]
struct Heading {
    at: Range<usize>,
    level: u8,
}

/// The headings of `text`, parsed as `root`, in order. One with nothing in it yet shows nothing
/// once read: its marks are text until then.
fn headings(text: &str, root: &Node) -> Vec<Heading> {
    let mut found = Vec::new();
    let mut left = vec![root];
    while let Some(node) = left.pop() {
        if let (Node::Heading(heading), Some(inner)) = (node, inner(node)) {
            let start = text[..inner.start].rfind('\n').map_or(0, |ix| ix + 1);
            let end = text[inner.end..].find('\n');
            found.push(Heading {
                at: start..end.map_or(text.len(), |ix| inner.end + ix),
                level: heading.depth,
            });
        } else if let Some(children) = node.children() {
            left.extend(children.iter().rev());
        }
    }
    found
}

/// The space between two blocks of a card, in the canvas's pixels.
const BETWEEN: f32 = 8.;

/// The lines of `text` drawn otherwise than the rest, its `headings`, at offsets of the text: at
/// their size, and as far from what touches them as once read, `size` the text's. Where a blank
/// line parts them already, no more.
fn apart(text: &str, headings: &[Heading], size: f32) -> Vec<Apart> {
    let mut lines: Vec<Apart> = Vec::new();
    for Heading { at, level } in headings {
        let above = text[..at.start].strip_suffix('\n');
        let above = above.map(|above| above.rsplit('\n').next().unwrap_or_default());
        let space = heading_space(*level) * size;
        let mut space = match above {
            None => space,
            Some(line) if line.trim().is_empty() => 0.,
            Some(_) => space + BETWEEN,
        };
        // It was taken for the text under the heading before.
        if lines.last().is_some_and(|last| last.at.start == at.start) {
            lines.pop();
        }
        let mut start = at.start;
        for line in text[at.clone()].split('\n') {
            lines.push(Apart {
                at: start..start + line.len(),
                scale: heading_scale(*level),
                above: std::mem::take(&mut space),
            });
            start += line.len() + 1;
        }
        let Some(under) = text.get(start..) else {
            continue;
        };
        let under = under.split('\n').next().unwrap_or_default();
        // Nor under what underlines it, which is not shown once read.
        if !under.trim().trim_matches(['=', '-']).is_empty() {
            lines.push(Apart {
                at: start..start + under.len(),
                scale: 1.,
                above: BETWEEN,
            });
        }
    }
    lines
}

/// The looks of `text`, parsed as `root`, in runs that cover it whole: its marks faint, what they
/// mark drawn as it reads, its `headings` bold.
fn looks(
    text: &str,
    root: &Node,
    colours: &[(Range<usize>, Rgba)],
    headings: &[Heading],
    broken: &dyn Fn(&str) -> bool,
) -> Vec<(Range<usize>, Look)> {
    let mut each = vec![Look::default(); text.len()];
    for (range, colour) in colours {
        paint(&mut each, range.clone(), |l| l.colour = Some(*colour));
    }
    for heading in headings {
        paint(&mut each, heading.at.clone(), |l| l.bold = true);
    }
    let mut fenced = false;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        // With its line break, so a fence's lines are one run.
        let range = at..at + line.len();
        at += line.len();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            paint(&mut each, range, |l| {
                l.mono = true;
                l.ink = Ink::Mark;
            });
            continue;
        }
        if fenced {
            paint(&mut each, range, |l| l.mono = true);
            continue;
        }
        let marker = line_marker(trimmed);
        let start = range.start + indent;
        let zone = Some((range.start, range.start + line.trim_end_matches('\n').len()));
        paint(&mut each, start..start + marker, |l| {
            l.ink = Ink::Mark;
            l.zone = zone;
        });
    }
    inline(root, &mut each, broken);
    for at in line_break::marks(text) {
        paint(&mut each, at..at + 1, |l| {
            l.ink = Ink::Mark;
            l.zone = Some((at, at + 1));
        });
    }
    let mut runs: Vec<(Range<usize>, Look)> = Vec::new();
    for (ix, look) in each.into_iter().enumerate() {
        match runs.last_mut() {
            Some((range, last)) if *last == look || !text.is_char_boundary(ix) => {
                range.end = ix + 1
            }
            _ => runs.push((ix..ix + 1, look)),
        }
    }
    runs
}

/// Pieces of code and their colours.
type Colours = Vec<(Range<usize>, Rgba)>;

/// The text in runs, each with how it is drawn.
type Runs = Vec<(Range<usize>, Look)>;

/// The colours of the code fenced in `text`, read in the language its fence names.
fn code_colours(text: &str, dark: bool) -> Colours {
    let mut out = Vec::new();
    let mut open: Option<(&str, usize)> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let trimmed = line.trim();
        if !(trimmed.starts_with("```") || trimmed.starts_with("~~~")) {
            continue;
        }
        let Some((lang, body)) = open.take() else {
            open = Some((&trimmed[3..], at));
            continue;
        };
        let Some(lines) = highlight::highlight(lang, &text[body..start], dark) else {
            continue;
        };
        let mut line_start = body;
        for (spans, line) in lines.iter().zip(text[body..start].split_inclusive('\n')) {
            out.extend(spans.iter().map(|span| {
                (
                    line_start + span.range.start..line_start + span.range.end,
                    span.color,
                )
            }));
            line_start += line.len();
        }
    }
    out
}

/// The length of the marks a line starts with: a heading's `#`, a quote's `>`, a list item's
/// bullet or number and its box.
fn line_marker(line: &str) -> usize {
    let mut at = 0;
    let rest = |at: usize| &line[at..];
    while rest(at).starts_with('>') {
        at += 1;
        at += rest(at).len() - rest(at).trim_start_matches(' ').len();
    }
    let hashes = rest(at).len() - rest(at).trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && rest(at + hashes).starts_with(' ') {
        return at + hashes + 1;
    }
    let digits = rest(at).len()
        - rest(at)
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .len();
    let bullet = if rest(at).starts_with(['-', '*', '+']) {
        1
    } else if digits > 0 && rest(at + digits).starts_with(['.', ')']) {
        digits + 1
    } else {
        0
    };
    if bullet > 0 && rest(at + bullet).starts_with(' ') {
        at += bullet + 1;
        for task in ["[ ] ", "[x] ", "[X] "] {
            if rest(at).starts_with(task) {
                at += task.len();
            }
        }
    }
    at
}

/// `text` parsed, no deeper than a page draws it.
fn parsed(text: &str) -> Tree {
    Tree::read(text, &markdown::ParseOptions::gfm(), nesting::MOST)
}

/// The address of the link `at` falls in.
fn link_at(text: &str, at: usize) -> Option<String> {
    fn find(node: &Node, at: usize) -> Option<String> {
        if let Node::Link(link) = node
            && span(node).is_some_and(|range| range.contains(&at))
        {
            return Some(link.url.clone());
        }
        node.children()?.iter().find_map(|child| find(child, at))
    }
    find(&parsed(text).root, at)
}

/// The offset of `text` a pointer is at, from the index the layout of what is drawn of it, its
/// `hidden` marks left out, found there: `Err` the nearest one when the pointer is beside the
/// text, before a line, past its end or below the last. A press places the caret there, or
/// follows the link there with Ctrl held, and the cursor shows the hand over the same.
fn source_at(text: &str, hidden: &[Range<usize>], found: Result<usize, usize>) -> usize {
    // The layout and its hidden marks can be a frame older than the text.
    floor_char(text, from_shown(hidden, found.unwrap_or_else(|ix| ix)))
}

/// Whether the pointer, where the layout found the index `found` of what is drawn of `text`,
/// is over a link, which a Ctrl-press there follows (`mouse_down`).
fn over_link(text: &str, hidden: &[Range<usize>], found: Result<usize, usize>) -> bool {
    link_at(text, source_at(text, hidden, found)).is_some()
}

fn paint(each: &mut [Look], range: Range<usize>, change: impl Fn(&mut Look)) {
    let end = range.end.min(each.len());
    for look in &mut each[range.start.min(end)..end] {
        change(look);
    }
}

fn span(node: &Node) -> Option<Range<usize>> {
    node.position().map(|p| p.start.offset..p.end.offset)
}

/// Where a node's children lie, its marks around them.
fn inner(node: &Node) -> Option<Range<usize>> {
    let children = node.children()?;
    let start = span(children.first()?)?.start;
    let end = span(children.last()?)?.end;
    Some(start..end)
}

fn marks(each: &mut [Look], node: &Node) {
    if let (Some(outer), Some(inner)) = (span(node), inner(node)) {
        let mark = |l: &mut Look| {
            l.ink = Ink::Mark;
            l.zone = Some((outer.start, outer.end));
        };
        paint(each, outer.start..inner.start, mark);
        paint(each, inner.end..outer.end, mark);
    }
}

fn inline(node: &Node, each: &mut [Look], broken: &dyn Fn(&str) -> bool) {
    match node {
        Node::Strong(_) => {
            if let Some(range) = span(node) {
                paint(each, range, |l| l.bold = true);
            }
            marks(each, node);
        }
        Node::Emphasis(_) => {
            if let Some(range) = span(node) {
                paint(each, range, |l| l.italic = true);
            }
            marks(each, node);
        }
        Node::Delete(_) => {
            if let Some(range) = span(node) {
                paint(each, range.clone(), |l| l.strike = true);
            }
            marks(each, node);
        }
        Node::Link(link) => {
            let ink = if broken(&link.url) {
                Ink::Broken
            } else {
                Ink::Link
            };
            if let Some(range) = inner(node) {
                paint(each, range, |l| l.ink = ink);
            }
            marks(each, node);
        }
        Node::InlineCode(code) => {
            if let Some(range) = span(node) {
                let ticks = (range.len() - code.value.len()) / 2;
                paint(each, range.clone(), |l| {
                    l.mono = true;
                    l.shade = true;
                });
                let mark = |l: &mut Look| {
                    l.ink = Ink::Mark;
                    l.zone = Some((range.start, range.end));
                };
                paint(each, range.start..range.start + ticks, mark);
                paint(each, range.end - ticks..range.end, mark);
            }
        }
        // Fenced code is drawn line by line.
        Node::Code(_) => {}
        _ => {}
    }
    if let Some(children) = node.children() {
        for child in children {
            inline(child, each, broken);
        }
    }
}

#[cfg(test)]
mod tests {
    // Not the glob: GPUI's own `test` attribute would come with it.
    use super::{
        Caret, Ink, Inks, LiveBlock, Modifiers, Rgba, Runs, TextRun, TextStyle, apart, face,
        fitting, floor_char, from_shown, headings, hsla, link_at, over_link, parsed, source_at,
        text_run, to_shown, word_around,
    };
    use crate::config::Config;
    use crate::document::Links;
    use crate::nesting::samples;
    use crate::render::{EDITABLE, link_cursor};
    use gpui_kit::accesskit::ActionData;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{CursorStyle, FontStyle, Role, TestAppContext, font};
    use std::ops::Range;
    use std::path::PathBuf;
    use std::rc::Rc;

    #[gpui_kit::test]
    fn a_text_being_edited_is_a_text_input_which_can_be_written(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            cx.set_reduce_motion(true);
            cx.set_global(Config::default());
        });
        let links = Rc::new(Links::new(PathBuf::new(), Vec::new()));
        let (block, cx) = cx.add_window_view(|window, cx| {
            LiveBlock::new("## Été\n".into(), Caret::End, links, window, cx)
        });
        let mut told = |single_line| {
            cx.update(|window, cx| {
                block.update(cx, |block, cx| {
                    block.single_line = single_line;
                    cx.notify();
                });
                window.render_frame(cx);
                let field = window.find("live-block");
                assert_eq!(field.label(), Some("Text being edited"));
                assert_eq!(field.value(), Some(block.read(cx).value()));
                let role = field.role();
                block.update(cx, |block, cx| {
                    block.write(Some(&ActionData::Value("a\nb".into())), window, cx);
                    block.write(None, window, cx);
                });
                (role, block.read(cx).value().to_string())
            })
        };
        let several = (Some(Role::MultilineTextInput), "a\nb".to_string());
        assert_eq!(told(false), several);
        assert_eq!(told(true), (Some(Role::TextInput), "a b".to_string()));
    }

    /// The looks of a block typed alone, no heading at its size among other lines.
    fn looks(text: &str, colours: &[(Range<usize>, Rgba)], broken: &dyn Fn(&str) -> bool) -> Runs {
        super::looks(text, &parsed(text).root, colours, &[], broken)
    }

    #[test]
    fn the_headings_of_a_card_are_found_with_the_space_around_them() {
        // The lines, their size and the space above them, in a text of 10 px.
        let found = |text: &str| -> Vec<(String, f32, f32)> {
            let headings = headings(text, &parsed(text).root);
            let lines = apart(text, &headings, 10.).into_iter();
            let line = |line: super::Apart| (text[line.at].to_string(), line.scale, line.above);
            lines.map(line).collect()
        };
        let line = |text: &str, scale: f32, above: f32| (text.to_string(), scale, above);
        assert!(found("a\n\nb # c\n\n```\n# d\n```").is_empty());
        // Nothing in it yet.
        assert!(found("#\n\n## \n\n#tag").is_empty());
        assert_eq!(
            found("# é\n\ntext\n\n### b\n\ntext"),
            [line("# é", 1.85, 6.), line("### b", 1.25, 0.)]
        );
        // Touching each other, then a text.
        assert_eq!(
            found("a\n# b\n## c\nd"),
            [
                line("# b", 1.85, 14.),
                line("## c", 1.5, 14.),
                line("d", 1., 8.)
            ]
        );
        // Underlined, in a quote, in a list; and the last line of a text, ended or not.
        assert_eq!(
            found("a\nb\n===\n\n> ## c\n\n- # d\n"),
            [
                line("a", 1.85, 6.),
                line("b", 1.85, 0.),
                line("> ## c", 1.5, 0.),
                line("- # d", 1.85, 0.)
            ]
        );
    }

    fn marked(text: &str) -> String {
        looks(text, &[], &|_| false)
            .into_iter()
            .map(|(range, look)| match look.ink {
                Ink::Mark => format!("[{}]", &text[range]),
                _ => text[range].to_string(),
            })
            .collect()
    }

    #[test]
    fn a_broken_link_is_drawn_broken() {
        let text = "[here](a.md) and [gone](b.md)";
        let inks: Vec<Ink> = looks(text, &[], &|link| link == "b.md")
            .into_iter()
            .filter(|(range, _)| ["here", "gone"].contains(&&text[range.clone()]))
            .map(|(_, look)| look.ink)
            .collect();
        assert_eq!(inks, [Ink::Link, Ink::Broken]);
    }

    #[test]
    fn a_text_nested_deep_is_edited() {
        for text in [
            samples::list(300),
            samples::quote(5000),
            samples::hidden_quote(2000),
            samples::marks(500),
        ] {
            let runs = looks(&text, &[], &|_| false);
            assert_eq!(runs.last().map(|(range, _)| range.end), Some(text.len()));
            assert_eq!(link_at(&text, text.len() / 2), None);
        }
    }

    /// Each text's runs as a block being edited draws them, by what they show.
    fn drawn<'a>(text: &'a str, inks: &Inks) -> Vec<(&'a str, TextRun)> {
        looks(text, &[], &|link| link == "gone.md")
            .into_iter()
            .map(|(range, look)| {
                let run = text_run(&look, range.len(), TextStyle::default().font(), inks);
                (&text[range], run)
            })
            .collect()
    }

    #[test]
    fn a_link_being_edited_keeps_its_colour_but_no_underline() {
        let inks = Inks {
            text: hsla(0., 0., 0.1, 1.),
            mark: hsla(0., 0., 0.6, 1.),
            link: hsla(0.6, 0.8, 0.5, 1.),
            broken: hsla(0., 0.8, 0.5, 1.),
            shade: hsla(0., 0., 0.9, 1.),
        };
        // A paragraph, a heading, a list item's line and a table's cell: each is edited in a
        // block of its own.
        for text in [
            "see [here](a.md) and [lost](gone.md)",
            "## [here](a.md) and [lost](gone.md)",
            "- [ ] [here](a.md) and **[lost](gone.md)**",
            "[here](a.md) and [lost](gone.md)",
        ] {
            let runs = drawn(text, &inks);
            let colour = |word: &str| {
                runs.iter()
                    .find(|(shown, _)| *shown == word)
                    .map(|(_, run)| run.color)
            };
            assert_eq!(colour("here"), Some(inks.link), "{text}");
            assert_eq!(colour("lost"), Some(inks.broken), "{text}");
            for (shown, run) in &runs {
                assert!(run.underline.is_none(), "{shown:?} in {text}");
            }
        }
    }

    #[test]
    fn the_hand_shows_over_a_link_being_edited_only_while_ctrl_is_held() {
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        // The block's own cursor, unless the link asks for one.
        let cursor = |over: bool, modifiers| link_cursor(over, modifiers).unwrap_or(EDITABLE);
        // A paragraph, a heading, a list item's line and a table's cell: each is edited in a
        // block of its own. A link and a broken one.
        for text in [
            "see [here](a.md) and [lost](gone.md)",
            "## [here](a.md) and [lost](gone.md)",
            "- [ ] [here](a.md) and **[lost](gone.md)**",
            "[here](a.md) and [lost](gone.md)",
        ] {
            // Away from the caret, the marks hidden.
            let looks = looks(text, &[], &|link| link == "gone.md");
            let hidden: Vec<Range<usize>> = looks
                .iter()
                .filter(|(_, look)| look.ink == Ink::Mark && look.zone.is_some())
                .map(|(range, _)| range.clone())
                .collect();
            let shown: String = looks
                .iter()
                .filter(|(range, _)| !hidden.contains(range))
                .map(|(range, _)| &text[range.clone()])
                .collect();
            for word in ["here", "lost"] {
                let at = shown.find(word).unwrap() + 1;
                assert!(over_link(text, &hidden, Ok(at)), "{word} in {text}");
                let over = over_link(text, &hidden, Ok(at));
                // A plain click places the caret: the text cursor.
                assert_eq!(cursor(over, Modifiers::default()), CursorStyle::IBeam);
                // Ctrl held, a click follows the link: the hand, and the text cursor again
                // once it is released, the pointer still.
                assert_eq!(cursor(over, ctrl), CursorStyle::PointingHand, "{text}");
                assert_eq!(cursor(over, Modifiers::default()), CursorStyle::IBeam);
            }
            let at = shown.find("and").unwrap() + 1;
            assert!(!over_link(text, &hidden, Ok(at)), "{text}");
            assert_eq!(cursor(false, ctrl), CursorStyle::IBeam);
        }
    }

    #[test]
    fn the_hand_shows_wherever_a_ctrl_press_follows_a_link_beside_the_text_too() {
        let text = "[here](a.md) and\nmore of [there](b.md)";
        let looks = looks(text, &[], &|_| false);
        let hidden: Vec<Range<usize>> = looks
            .iter()
            .filter(|(_, look)| look.ink == Ink::Mark && look.zone.is_some())
            .map(|(range, _)| range.clone())
            .collect();
        let shown: String = looks
            .iter()
            .filter(|(range, _)| !hidden.contains(range))
            .map(|(range, _)| &text[range.clone()])
            .collect();
        assert_eq!(shown, "here and\nmore of there");
        // Where each character drawn stands in the source, worked out apart from `from_shown`.
        let source: Vec<usize> = (0..text.len())
            .filter(|at| !hidden.iter().any(|range| range.contains(at)))
            .collect();
        assert_eq!(source.len(), shown.len());
        // `mouse_down` follows the link at the character drawn under the pointer (`Ok`) or the
        // nearest one beside the text (`Err`), the end of the text past the last: the cursor
        // shows the hand over the same.
        for ix in 0..shown.len() + 3 {
            let under = source.get(ix).copied().unwrap_or(text.len());
            let pressed = link_at(text, under);
            for found in [Ok(ix), Err(ix)] {
                assert_eq!(source_at(text, &hidden, found), under, "{found:?}");
                assert_eq!(
                    over_link(text, &hidden, found),
                    pressed.is_some(),
                    "{found:?}"
                );
            }
        }
        // Left of the first line, which starts with a link: followed, so the hand.
        assert_eq!(
            link_at(text, source_at(text, &hidden, Err(0))),
            Some("a.md".into())
        );
        assert!(over_link(text, &hidden, Err(0)));
        // Past the end of the first line, after "and": no link pressed, no hand.
        let end = shown.find('\n').unwrap();
        assert_eq!(source_at(text, &hidden, Err(end)), text.find('\n').unwrap());
        assert!(!over_link(text, &hidden, Err(end)));
        // On the last line, inside "there", found beside the text or on it: b.md.
        let there = shown.find("there").unwrap() + 2;
        assert!(over_link(text, &hidden, Err(there)));
        assert_eq!(
            link_at(text, source_at(text, &hidden, Err(there))),
            Some("b.md".into())
        );
        // Below the text, far past its end: the end of the text, the caret placed there.
        assert_eq!(source_at(text, &hidden, Err(shown.len() + 40)), text.len());
        assert!(!over_link(text, &hidden, Err(shown.len() + 40)));
    }

    #[test]
    fn the_word_of_a_double_click_leaves_out_what_is_around_it() {
        let text = "The **old quay**, [a map](map.md) of l'été.";
        for (on, word) in [
            ("old", "old"),
            ("uay", "quay"),
            ("**, ", "quay"),
            ("map]", "map"),
            ("té.", "l'été"),
            (".\0", "l'été"),
        ] {
            let at = text.find(on).unwrap_or(text.len());
            assert_eq!(&text[word_around(text, at)], word, "{on:?}");
        }
        assert_eq!(word_around("", 0), 0..0);
    }

    #[test]
    fn a_link_is_found_under_its_text() {
        let text = "See [the plan](plan.md) now";
        assert_eq!(link_at(text, 6).as_deref(), Some("plan.md"));
        assert_eq!(link_at(text, 1), None);
    }

    #[test]
    fn offsets_skip_the_hidden_marks() {
        // `a **b** c`, its marks hidden: `a b c`.
        let hidden = [2..4, 5..7];
        assert_eq!(to_shown(&hidden, 2), 2);
        assert_eq!(to_shown(&hidden, 3), 2);
        assert_eq!(to_shown(&hidden, 4), 2);
        assert_eq!(to_shown(&hidden, 9), 5);
        assert_eq!(from_shown(&hidden, 2), 4);
        assert_eq!(from_shown(&hidden, 3), 7);
        assert_eq!(from_shown(&hidden, 1), 1);
    }

    #[test]
    fn marks_are_found_and_what_they_mark_is_drawn() {
        assert_eq!(marked("## Title"), "[## ]Title");
        assert_eq!(marked("a **b** c"), "a [**]b[**] c");
        assert_eq!(marked("- [ ] task"), "[- [ ] ]task");
        assert_eq!(marked("a\\\nb\nc\\"), "a[\\]\nb\nc\\");
        assert_eq!(
            marked("see `x` and [it](a.md)"),
            "see [`]x[`] and [[]it[](a.md)]"
        );
        let runs = looks("a **b** c", &[], &|_| false);
        assert!(
            runs.iter()
                .any(|(r, l)| l.bold && &"a **b** c"[r.clone()] == "b")
        );
        let fence = looks("```rust\nlet x;\n```", &[], &|_| false);
        assert!(fence.iter().all(|(_, l)| l.mono));
    }

    #[test]
    fn an_italic_being_edited_is_slanted() {
        // GPUI's test text system slants no font: the one that comes with Rature is borrowed.
        let cx = TestAppContext::single();
        let text = "a *b* `c` *`d`*";
        let runs = looks(text, &[], &|_| false);
        let font_of = |of: &str| {
            let found = runs.iter().find(|(range, _)| &text[range.clone()] == of);
            let look = &found.unwrap().1;
            let font = face(look, font("Serif"), &"Fixed".into(), cx.text_system());
            (font.family.to_string(), font.style)
        };
        assert_eq!(font_of("a "), ("Serif".into(), FontStyle::Normal));
        assert_eq!(font_of("b"), ("Geist".into(), FontStyle::Italic));
        assert_eq!(font_of("c"), ("Fixed".into(), FontStyle::Normal));
        assert_eq!(font_of("d"), ("Geist Mono".into(), FontStyle::Italic));
        cx.quit();
    }

    #[test]
    fn an_offset_kept_from_another_text_lands_on_a_character() {
        // Every offset of a longer ASCII text, kept once formatting gave `é ü🎉`.
        let text = "é ü🎉";
        for at in 0..text.len() + 3 {
            let floor = floor_char(text, at);
            assert!(text.is_char_boundary(floor), "{at} -> {floor}");
            assert!(floor <= at);
            // What used to panic: slicing at the kept offset.
            let _ = &text[..floor];
        }
        assert_eq!(floor_char(text, 1), 0);
        assert_eq!(floor_char(text, 4), 3);
        assert_eq!(floor_char(text, 6), 5);
        assert_eq!(floor_char(text, 99), text.len());
    }

    #[test]
    fn a_paste_past_the_most_bytes_of_a_field_is_cut_to_fit() {
        let most = Some(10);
        // Unbounded, or with room: all of it.
        let pasted = "x".repeat(1 << 20);
        assert_eq!(fitting("abc", &(3..3), &pasted, None).len(), 1 << 20);
        assert_eq!(fitting("abc", &(3..3), "defg", most), "defg");
        // A long paste: the room left, no more.
        assert_eq!(fitting("abc", &(3..3), &pasted, most), "x".repeat(7));
        // In place of a selection: its bytes are room too.
        assert_eq!(fitting("abcdefgh", &(2..6), &pasted, most), "x".repeat(6));
        // Never inside a character: the one the room ends in is left out.
        assert_eq!(fitting("abcdefgh", &(8..8), "éé", most), "é");
        assert_eq!(fitting("abcdefghi", &(9..9), "é", most), "");
        // Full, or longer already: nothing more, whatever is typed.
        assert_eq!(fitting("abcdefghij", &(10..10), "k", most), "");
        assert_eq!(fitting(&"a".repeat(20), &(0..1), "k", most), "");
        // Each paste fits: the text never grows past the bound.
        let mut text = String::new();
        for _ in 0..3 {
            let at = text.len();
            let typed = fitting(&text, &(at..at), "éééé", most).to_string();
            text.push_str(&typed);
            assert!(text.len() <= 10, "{text}");
        }
        assert_eq!(text, "é".repeat(5));
    }

    #[test]
    fn runs_cover_the_text_on_char_boundaries() {
        let text = "é **ü** `ß` ✓";
        let runs = looks(text, &[], &|_| false);
        assert_eq!(runs.first().unwrap().0.start, 0);
        assert_eq!(runs.last().unwrap().0.end, text.len());
        assert!(runs.windows(2).all(|w| w[0].0.end == w[1].0.start));
        assert!(runs.iter().all(|(r, _)| text.is_char_boundary(r.start)));
    }
}

/// The line breaks typed with Enter, each key as a block hears it on GPUI's test platform, and what
/// is read of the text once the block is left.
#[cfg(test)]
mod break_tests {
    // Not the glob: GPUI's own `test` attribute would come with it.
    use super::{Backspace, Caret, Delete, LiveBlock, Newline, Redo, Undo};
    use crate::config::Config;
    use crate::document::{Block, Inline, Links, parse};
    use gpui_kit::{Entity, EntityInputHandler as _, TestAppContext, VisualTestContext};
    use std::path::PathBuf;
    use std::rc::Rc;

    /// A block being typed in.
    struct Typing<'a> {
        block: Entity<LiveBlock>,
        cx: &'a mut VisualTestContext,
    }

    impl<'a> Typing<'a> {
        /// A block of a note, or of a canvas's card (`keeps`), else a field of another kind.
        fn new(keeps: bool, cx: &'a mut TestAppContext) -> Self {
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_reduce_motion(true);
                cx.set_global(Config::default());
            });
            let links = Rc::new(Links::new(PathBuf::new(), Vec::new()));
            let (block, cx) = cx.add_window_view(|window, cx| {
                let block = LiveBlock::new(String::new(), Caret::End, links, window, cx);
                match keeps {
                    true => block.keeping_breaks(),
                    false => block,
                }
            });
            Self { block, cx }
        }

        /// The block just opened on `text`, its caret at `¦`, or what is between `«` and `»`
        /// selected.
        fn open(&mut self, text: &str) -> &mut Self {
            let start = text.find(['¦', '«']).expect("the caret");
            let text = text.replacen(['¦', '«'], "", 1);
            let end = text.find('»').unwrap_or(start);
            let text = text.replacen('»', "", 1);
            self.cx.update(|_, cx| {
                self.block.update(cx, |block, _| {
                    block.text = text;
                    block.selected = start..end;
                    block.reversed = false;
                    block.pending = None;
                    block.last_edit = None;
                    block.escaped = None;
                    block.kept.clear();
                    block.undo.clear();
                    block.redo.clear();
                })
            });
            self
        }

        /// Presses `keys`: `⏎` Enter, `⌫` Backspace, `⌦` Delete, `↶` undo, `↷` redo, another
        /// typed. The text then, its caret at `¦`.
        fn press(&mut self, keys: &str) -> String {
            self.cx.update(|window, cx| {
                self.block.update(cx, |block, cx| {
                    for key in keys.chars() {
                        match key {
                            '⏎' => block.newline(&Newline, window, cx),
                            '⌫' => block.backspace(&Backspace, window, cx),
                            '⌦' => block.delete(&Delete, window, cx),
                            '↶' => block.undo(&Undo, window, cx),
                            '↷' => block.redo(&Redo, window, cx),
                            c => block.replace_text_in_range(None, &c.to_string(), window, cx),
                        }
                    }
                    let mut text = block.value().to_string();
                    text.insert(block.caret(), '¦');
                    text
                })
            })
        }
    }

    /// What is read of `text`, each of its paragraphs in turn, `⏎` where a line ends in one and `>`
    /// before those of a quote.
    fn read(text: &str) -> Vec<String> {
        fn paragraphs(blocks: &[Block], before: &str, out: &mut Vec<String>) {
            for block in blocks {
                match block {
                    Block::Paragraph(inlines) => {
                        let said = inlines.iter().map(|inline| match inline {
                            Inline::Text(text, _) if text == "\n" => "⏎".to_string(),
                            Inline::Text(text, _) => text.replace('\n', " "),
                            _ => "?".to_string(),
                        });
                        out.push(format!("{before}{}", said.collect::<String>()));
                    }
                    Block::Quote(blocks) => {
                        out.push("quote".to_string());
                        paragraphs(blocks, "> ", out);
                    }
                    _ => out.push("other".to_string()),
                }
            }
        }
        let mut out = Vec::new();
        paragraphs(&parse(text, "#000000", None).blocks, "", &mut out);
        out
    }

    /// What is read of `shown`, a text with its caret, once the block is left.
    fn left(shown: &str) -> Vec<String> {
        read(&shown.replace('¦', ""))
    }

    #[gpui_kit::test]
    fn enter_once_keeps_two_lines_two_lines(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        // From nothing, as a blank note and a new card are; and at the end of a paragraph.
        for (text, keys) in [("¦", "First⏎Second"), ("First¦", "⏎Second")] {
            let shown = typing.open(text).press(keys);
            assert_eq!(shown, "First\\\nSecond¦");
            assert_eq!(left(&shown), ["First⏎Second"]);
        }
        let shown = typing.press("⏎Third");
        assert_eq!(shown, "First\\\nSecond\\\nThird¦");
        assert_eq!(left(&shown), ["First⏎Second⏎Third"]);
    }

    #[gpui_kit::test]
    fn enter_twice_starts_a_paragraph_and_leaves_no_mark(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        let shown = typing.open("First¦").press("⏎⏎Second");
        assert_eq!(shown, "First\n\nSecond¦");
        assert_eq!(left(&shown), ["First", "Second"]);
        // After a line break kept, and between two lines.
        let shown = typing.open("¦").press("One⏎two⏎⏎three");
        assert_eq!(shown, "One\\\ntwo\n\nthree¦");
        assert_eq!(left(&shown), ["One⏎two", "three"]);
        let shown = typing.open("One¦\\\ntwo").press("⏎⏎");
        assert_eq!(shown, "One\n\n¦two");
        assert_eq!(left(&shown), ["One", "two"]);
    }

    #[gpui_kit::test]
    fn enter_in_a_quote_stays_in_it(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        let shown = typing.open("> First¦").press("⏎Second");
        assert_eq!(shown, "> First\\\n> Second¦");
        assert_eq!(left(&shown), ["quote", "> First⏎Second"]);
        let shown = typing.press("⏎⏎Third");
        assert_eq!(shown, "> First\\\n> Second\n>\n> Third¦");
        assert_eq!(left(&shown), ["quote", "> First⏎Second", "> Third"]);
        // In the middle of a line, twice.
        let shown = typing.open("> One¦two").press("⏎");
        assert_eq!(shown, "> One\\\n> ¦two");
        let shown = typing.open("> One¦\\\n> two").press("⏎⏎");
        assert_eq!(shown, "> One\n>\n> ¦two");
        assert_eq!(left(&shown), ["quote", "> One", "> two"]);
        // An alert's marker is alone on its line: no mark there.
        let shown = typing.open("> [!NOTE]¦").press("⏎Mind");
        assert_eq!(shown, "> [!NOTE]\n> Mind¦");
    }

    #[gpui_kit::test]
    fn enter_a_third_time_goes_out_of_a_quote_and_leaves_nothing(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        for (text, out) in [
            ("> First¦", "> First\n\n¦"),
            ("> > First¦", "> > First\n\n¦"),
            ("> First¦\n\nAfter", "> First\n\n¦\n\nAfter"),
        ] {
            assert_eq!(typing.open(text).press("⏎⏎⏎"), out);
        }
        let shown = typing.open("> First¦").press("⏎⏎⏎Second");
        assert_eq!(shown, "> First\n\nSecond¦");
        assert_eq!(left(&shown), ["quote", "> First", "Second"]);
        // The new paragraph once typed in, two more only start another.
        let shown = typing.open("> One¦").press("⏎⏎two⏎⏎");
        assert_eq!(shown, "> One\n>\n> two\n>\n> ¦");
        // Never from between two paragraphs of the quote.
        let shown = typing.open("> One\n>\n> ¦\n> two").press("⏎");
        assert_eq!(shown, "> One\n>\n> \n¦\n> two");
    }

    #[gpui_kit::test]
    fn enter_breaks_a_line_anywhere_in_it(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        for (text, now, seen) in [
            // In the middle, over a selection, at the start.
            ("Bean¦stalk", "Bean\\\n¦stalk", "Bean⏎stalk"),
            ("One« big »two", "One\\\n¦two", "One⏎two"),
            ("¦One", "\\\n¦One", "⏎One"),
            // At the end, nothing typed under it: no mark to be read as text.
            ("One¦", "One\n¦", "One"),
            // Between two lines of a file wrapped by hand: the empty line seen is read as one.
            ("One¦\ntwo", "One\\\n¦\\\ntwo", "One⏎⏎two"),
            ("One\n¦two", "One\\\n\\\n¦two", "One⏎⏎two"),
        ] {
            let shown = typing.open(text).press("⏎");
            assert_eq!(shown, now, "{text}");
            assert_eq!(left(&shown), [seen], "{text}");
        }
        // Typed on that empty line, and emptied again.
        let shown = typing.open("One¦\ntwo").press("⏎x");
        assert_eq!(shown, "One\\\nx¦\\\ntwo");
        assert_eq!(typing.press("⌫"), "One\\\n¦\\\ntwo");
    }

    #[gpui_kit::test]
    fn backspace_takes_the_mark_out_with_the_line_break(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        for (text, joined) in [
            ("First\\\n¦Second", "First¦Second"),
            ("> First\\\n> ¦Second", "> First¦Second"),
        ] {
            assert_eq!(typing.open(text).press("⌫"), joined);
            assert_eq!(typing.press("↶"), text);
            assert_eq!(typing.press("↷"), joined);
        }
        // Alone, whatever was typed just before.
        let shown = typing.open("First\\\n¦Second").press("x⌫⌫↶");
        assert_eq!(shown, "First\\\n¦Second");
        // Delete does the same from the line above, before the mark or after it.
        for text in ["First¦\\\nSecond", "First\\¦\nSecond"] {
            assert_eq!(typing.open(text).press("⌦"), "First¦Second");
        }
        // A line break that was not typed goes alone, as before.
        let shown = typing.open("First\n¦second").press("⌫");
        assert_eq!(shown, "First¦second");
    }

    #[gpui_kit::test]
    fn a_mark_is_there_only_while_a_text_goes_on_under_it(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        // The line under emptied, then typed again.
        assert_eq!(typing.open("First¦").press("⏎a"), "First\\\na¦");
        assert_eq!(typing.press("⌫"), "First\n¦");
        assert_eq!(typing.press("b"), "First\\\nb¦");
        // A new paragraph joined back.
        let shown = typing.open("First¦").press("⏎⏎⌫b");
        assert_eq!(shown, "First\\\nb¦");
        // A list or a heading under it, which a mark would not part; and what only starts as one.
        for (keys, now) in [
            ("⏎- milk", "First\n- milk¦"),
            ("⏎# Plan", "First\n# Plan¦"),
            ("⏎-5", "First\\\n-5¦"),
        ] {
            assert_eq!(typing.open("First¦").press(keys), now);
        }
        // A table is still typed by hand.
        let shown = typing.open("| a | b |¦").press("⏎| - | - |");
        assert_eq!(shown, "| a | b |\n| - | - |¦");
        // An address does not take the mark.
        let shown = typing.open("See https://example.org/a¦").press("⏎x");
        assert_eq!(shown, "See https://example.org/a \\\nx¦");
        assert_eq!(left(&shown).len(), 1);
        assert!(left(&shown)[0].ends_with("⏎x"), "{:?}", left(&shown));
    }

    #[gpui_kit::test]
    fn a_text_typed_at_the_end_of_a_line_goes_before_its_mark(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        let shown = typing.open("First\\¦\nSecond").press(", x");
        assert_eq!(shown, "First, x¦\\\nSecond");
        assert_eq!(left(&shown), ["First, x⏎Second"]);
        // But after a `\` just typed there, what it escapes.
        let shown = typing.open("One ¦\ntwo").press("\\*");
        assert_eq!(shown, "One \\*¦\ntwo");
        // A letter composed by an input method, then given.
        typing.open("First\\¦\nSecond");
        let block = typing.block.clone();
        typing.cx.update(|window, cx| {
            block.update(cx, |block, cx| {
                block.replace_and_mark_text_in_range(None, "´", None, window, cx);
                block.replace_text_in_range(None, "é", window, cx);
            })
        });
        assert_eq!(typing.press(""), "Firsté¦\\\nSecond");
    }

    #[gpui_kit::test]
    fn the_line_breaks_of_a_file_are_left_as_they_are(cx: &mut TestAppContext) {
        let wrapped = "The wall fa¦ces\nsouth and the  \nbeans climb it,\nas they did.";
        assert_eq!(
            left(wrapped),
            ["The wall faces south and the⏎beans climb it, as they did."]
        );
        let mut typing = Typing::new(true, cx);
        let edited = typing.open(wrapped).press("xy");
        assert_eq!(edited, wrapped.replace('¦', "xy¦"));
        assert_eq!(typing.press("⌫⌫"), wrapped);
        // One Enter elsewhere marks its own line break alone.
        let shown = typing.open("One\ntwo¦three\nfour").press("⏎");
        assert_eq!(shown, "One\ntwo\\\n¦three\nfour");
    }

    #[gpui_kit::test]
    fn the_line_breaks_of_a_windows_file_are_left_as_they_are(cx: &mut TestAppContext) {
        let mut typing = Typing::new(true, cx);
        let wrapped = "The wall fa¦ces\r\nsouth and the\r\nbeans climb it.";
        let edited = typing.open(wrapped).press("xy");
        assert_eq!(edited, wrapped.replace('¦', "xy¦"));
        // Enter in a line, and at its end, on either side of the `\r`.
        let shown = typing.open("One¦two\r\nthree").press("⏎");
        assert_eq!(shown, "One\\\n¦two\r\nthree");
        for text in ["One¦\r\ntwo", "One\r¦\ntwo"] {
            let shown = typing.open(text).press("⏎x");
            assert_eq!(shown, "One\\\nx¦\r\ntwo", "{text:?}");
        }
    }

    #[gpui_kit::test]
    fn enter_out_of_a_paragraph_is_a_plain_line_break(cx: &mut TestAppContext) {
        let texts = [
            "```\nlet a;¦\n```",
            "$$\na¦\n$$",
            "---\ntitle: a¦\n---",
            "<div>\na¦\n</div>",
            "# One¦",
            "- One¦",
            "> - One¦",
            "| a | b |\n|---|---|\n| 1 | 2 |¦",
            "[^1]: One¦",
        ];
        let mut typing = Typing::new(true, cx);
        for text in texts {
            let shown = typing.open(text).press("⏎x");
            assert_eq!(shown, text.replace('¦', "\nx¦"), "{text}");
        }
    }

    #[gpui_kit::test]
    fn enter_in_a_field_of_another_kind_is_a_plain_line_break(cx: &mut TestAppContext) {
        // An edge's label, a slide's notes: asked for no line break kept.
        let mut typing = Typing::new(false, cx);
        assert_eq!(typing.open("One¦").press("⏎x"), "One\nx¦");
        assert_eq!(typing.open("One\\\n¦two").press("⌫"), "One\\¦two");
    }
}
