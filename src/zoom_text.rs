//! A text that follows the zoom of the canvas it is drawn on, exactly. Laid out by GPUI at its
//! zoomed size, a text would not: its lines are rounded to a whole pixel high and its box to a
//! whole pixel wide, and every size a zoom goes through would be shaped again, and its glyphs
//! drawn again and kept. So the text is shaped at zoom 1, whatever the zoom, and where its
//! letters and its lines are is multiplied by the zoom, never rounded. Its glyphs alone are drawn
//! at a size rounded finer than shows ([`glyph_size`]), so that a zoom meets few of them.
//!
//! Where its lines break is not asked of its box on screen either: GPUI rounds each width and each
//! space around it to a pixel, and a line that just fits its card would break at one zoom and not
//! at the next. What draws it says how wide its room is on the canvas ([`ZoomText::across`]). A
//! text laid out word by word is placed by [`ZoomWords`], for the same reason: each word's width
//! rounded up would add up along the line.
//!
//! Where it is on its card is not rounded either: [`crate::zoom_place`] says it.
//!
//! Lines of a text may be drawn larger than the others, with a space above them ([`Apart`]): the
//! headings of a card, while its Markdown is typed as one text.
//!
//! The zoom is the one of the [`crate::render::Scaled`] the text is in. Out of any, on a page, it
//! is GPUI's own text ([`StyledText`]), but for one whose marks narrow as they fade out
//! ([`ZoomText::giving_way`]).

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;

use crate::zoom_picture::Links;
use crate::{render, zoom_place};

/// The sizes a glyph is drawn at, per pixel. GPUI never lets go of a glyph it drew: a size of its
/// own at each frame of a zoom would add up.
const GLYPH_SIZES: f32 = 8.;
/// The same under [`SMALL`] pixels, where no letter is read: a zoom out to the whole canvas draws
/// each size it meets for the first time, for every letter in sight.
const SMALL_SIZES: f32 = 4.;
const SMALL: f32 = 6.;
/// How far a text broken for its room on the canvas may go past its box on screen, in pixels: what
/// GPUI rounds around it, and the borders it does not zoom. Further, the room was not the text's.
const SPARE: f32 = 6.;
/// A line as wide as its room fits it, whatever the last digits of its width.
const EVEN: f32 = 0.01;

/// The size the glyphs of a text `size` large are drawn at: the nearest of [`GLYPH_SIZES`] per
/// pixel, of [`SMALL_SIZES`] when it is small. A letter 10 px wide is off by less than a tenth of a
/// pixel; where it is, is not rounded.
fn glyph_size(size: f32) -> f32 {
    let sizes = if size < SMALL {
        SMALL_SIZES
    } else {
        GLYPH_SIZES
    };
    ((size * sizes).round() / sizes).max(1. / sizes)
}

/// A line of a text, up to its line break, drawn otherwise than the others.
#[derive(Clone, Debug, PartialEq)]
pub struct Apart {
    pub at: Range<usize>,
    /// Its size, against the text's. It is as high as the others, as a heading's lines are.
    pub scale: f32,
    /// The space above it, in the canvas's pixels.
    pub above: f32,
}

impl Apart {
    /// The one of `lines`, in order, that starts at `start`, or holds it.
    fn of(lines: &[Self], start: usize) -> Option<&Self> {
        let side = |line: &Self| match line.at.end < start {
            true => Ordering::Less,
            false if line.at.start > start => Ordering::Greater,
            false => Ordering::Equal,
        };
        lines.binary_search_by(side).ok().map(|ix| &lines[ix])
    }
}

/// Marks of a text that narrow as they fade out, what follows them on their line coming closer.
struct GivingWay {
    marks: Vec<Range<usize>>,
    /// How wide they still are, against their width.
    shown: f32,
}

impl GivingWay {
    /// `line`, which starts at `start` in the text, its marks as wide as they are shown. Where it
    /// wraps does not change.
    fn narrowed(&self, mut line: WrappedLine, start: usize) -> WrappedLine {
        let shaped = &line.unwrapped_layout;
        let end = start + shaped.len;
        let marks = self.marks.iter();
        let marks: Vec<(f32, f32)> = marks
            .filter(|mark| mark.start < end && start < mark.end)
            .map(|mark| {
                let x = |at: usize| f32::from(shaped.x_for_index(at.clamp(start, end) - start));
                (x(mark.start), x(mark.end))
            })
            .collect();
        let place = |x: Pixels| {
            let x = f32::from(x);
            let before = marks.iter().map(|(from, to)| x.min(*to).max(*from) - from);
            px(x - before.sum::<f32>() * (1. - self.shown))
        };
        let glyph = |glyph: &ShapedGlyph| ShapedGlyph {
            position: point(place(glyph.position.x), glyph.position.y),
            ..glyph.clone()
        };
        let run = |run: &ShapedRun| ShapedRun {
            font_id: run.font_id,
            glyphs: run.glyphs.iter().map(glyph).collect(),
        };
        let unwrapped = LineLayout {
            font_size: shaped.font_size,
            width: place(shaped.width),
            ascent: shaped.ascent,
            descent: shaped.descent,
            runs: shaped.runs.iter().map(run).collect(),
            len: shaped.len,
        };
        let narrowed = WrappedLineLayout {
            unwrapped_layout: Arc::new(unwrapped),
            wrap_boundaries: line.wrap_boundaries.clone(),
            wrap_width: line.wrap_width,
        };
        *line = Arc::new(narrowed);
        line
    }
}

/// The runs of the next `len` bytes, taken off `runs`.
fn taken(runs: &mut VecDeque<TextRun>, mut len: usize) -> Vec<TextRun> {
    let mut out = Vec::new();
    while len > 0
        && let Some(mut run) = runs.pop_front()
    {
        if run.len > len {
            let left = TextRun {
                len: run.len - len,
                ..run.clone()
            };
            runs.push_front(left);
            run.len = len;
        }
        len -= run.len;
        out.push(run);
    }
    out
}

/// A text, plain.
pub fn words(text: impl Into<SharedString>) -> ZoomText {
    ZoomText::new(text)
}

/// A text with its styles, given as [`StyledText`] is.
pub struct ZoomText {
    text: SharedString,
    runs: Option<Vec<TextRun>>,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    families: Vec<(Range<usize>, SharedString)>,
    layout: ZoomLayout,
    /// How wide its lines may be, in the canvas's pixels.
    room: Option<f32>,
    /// Which line it is of a text laid out a line at a time.
    line: usize,
    apart: Vec<Apart>,
    giving_way: Option<GivingWay>,
    /// Laid out but not seen, until the pointer is over it.
    unseen: bool,
    /// The texts it is told to once it is placed.
    among: Option<Texts>,
    /// What the picture of a card knows of its links.
    links: Links,
    /// GPUI's own, out of any canvas.
    plain: Option<StyledText>,
}

impl ZoomText {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            runs: None,
            highlights: Vec::new(),
            families: Vec::new(),
            layout: ZoomLayout::default(),
            room: None,
            line: 0,
            apart: Vec::new(),
            giving_way: None,
            unseen: false,
            among: None,
            links: Links::default(),
            plain: None,
        }
    }

    /// The ranges drawn otherwise than the text around, in order.
    pub fn with_highlights(
        mut self,
        highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    ) -> Self {
        self.highlights = highlights.into_iter().collect();
        self
    }

    /// The ranges in another font, in order, each made of whole highlights.
    pub fn with_font_family_overrides(
        mut self,
        families: impl IntoIterator<Item = (Range<usize>, SharedString)>,
    ) -> Self {
        self.families = families.into_iter().collect();
        self
    }

    /// How the whole text is drawn, instead of highlights.
    pub fn with_runs(mut self, runs: Vec<TextRun>) -> Self {
        self.runs = Some(runs);
        self
    }

    /// Breaks its lines, on a canvas, for a room of `room` of the canvas's pixels, so that they
    /// break alike at every zoom; `None` for the room its box has on screen.
    pub fn across(mut self, room: Option<f32>) -> Self {
        self.room = room;
        self
    }

    /// The line `line`, from 0, of a text laid out a line at a time, each as high: what is rounded
    /// of their heights does not add up down the text.
    pub fn nth(mut self, line: usize) -> Self {
        self.line = line;
        self
    }

    /// Its lines drawn otherwise than the others, in order. On a canvas alone, and not in the
    /// picture of a card: none is noted while it is typed in.
    pub fn with_apart(mut self, apart: Vec<Apart>) -> Self {
        self.apart = apart;
        self
    }

    /// Its `marks`, in order, only `shown` as wide as they are, from 1 to 0: they fade out, and the
    /// text they pushed aside slides back. On a page.
    pub fn giving_way(mut self, marks: Vec<Range<usize>>, shown: f32) -> Self {
        self.giving_way = (!marks.is_empty()).then_some(GivingWay { marks, shown });
        self
    }

    /// Left out of the picture of a card: what draws it does not show it.
    pub fn unseen(mut self) -> Self {
        self.unseen = true;
        self
    }

    /// One of `texts`, once it is placed.
    pub fn among(mut self, texts: Texts) -> Self {
        self.among = Some(texts);
        self
    }

    /// With its links, for the picture of the card it is in.
    pub fn linked(mut self, links: Links) -> Self {
        self.links = links;
        self
    }

    /// Placed: told to the texts it is among.
    fn tell(&mut self) {
        if let Some(texts) = self.among.take() {
            texts.borrow_mut().push(self.layout.clone());
        }
    }

    /// Where its characters are, once it is placed.
    pub fn layout(&self) -> &ZoomLayout {
        &self.layout
    }

    /// Its runs, over the style `base` around it.
    fn take_runs(&mut self, base: &TextStyle) -> Vec<TextRun> {
        if let Some(runs) = self.runs.take() {
            return runs;
        }
        let (mut runs, mut at) = (Vec::new(), 0);
        for (range, style) in self.highlights.drain(..) {
            if at < range.start {
                runs.push(base.to_run(range.start - at));
            }
            runs.push(base.clone().highlight(style).to_run(range.len()));
            at = range.end;
        }
        if at < self.text.len() {
            runs.push(base.to_run(self.text.len() - at));
        }
        let mut start = 0;
        for run in &mut runs {
            let end = start + run.len;
            let family = self.families.iter();
            let mut family = family.filter(|(range, _)| range.start <= start && end <= range.end);
            if let Some((_, family)) = family.next() {
                run.font.family = family.clone();
            }
            start = end;
        }
        runs
    }

    /// GPUI's own text, given the same styles.
    fn take_plain(&mut self) -> StyledText {
        let plain = StyledText::new(self.text.clone());
        if let Some(runs) = self.runs.take() {
            return plain.with_runs(runs);
        }
        let plain = match self.highlights.is_empty() {
            true => plain,
            false => plain.with_highlights(self.highlights.drain(..)),
        };
        match self.families.is_empty() {
            true => plain,
            false => plain.with_font_family_overrides(self.families.drain(..)),
        }
    }
}

/// A text to shape at zoom 1. Public as what [`ZoomText`] keeps between its layout and its paint.
pub struct Shaper {
    text: SharedString,
    runs: Vec<TextRun>,
    style: TextStyle,
    /// Its size at zoom 1.
    size: Pixels,
    /// [`ZoomText::across`].
    room: Option<f32>,
    /// [`ZoomText::with_apart`].
    apart: Vec<Apart>,
    zoom: f32,
    /// What it was last asked: its box is measured several times a frame, and each shaping of a
    /// text looks for its fonts and its glyphs again.
    whole: RefCell<Option<Lines>>,
    broken: RefCell<Option<(f32, Lines)>>,
}

/// The lines of a text, shaped at zoom 1.
type Lines = Rc<Vec<WrappedLine>>;

impl Shaper {
    fn shape(
        &self,
        text: SharedString,
        runs: &[TextRun],
        room: Option<f32>,
        window: &Window,
    ) -> Lines {
        let clamp = self.style.line_clamp;
        let shape = |text, size, runs: &[TextRun]| {
            let fonts = window.text_system();
            fonts.shape_text(text, size, runs, room.map(px), clamp)
        };
        if self.apart.is_empty() {
            return shape(text, self.size, runs).map_or_else(
                |_| Rc::default(),
                |lines| Rc::new(lines.into_iter().collect()),
            );
        }
        let (mut runs, mut lines) = (runs.iter().cloned().collect(), Vec::new());
        for (range, scale) in self.sizes(&text) {
            let runs_of = taken(&mut runs, range.len());
            // Its line break.
            taken(&mut runs, 1);
            let part = SharedString::from(text[range].to_string());
            // Rounded as the size of a heading displayed is ([`Shaper::size`]).
            let size = (f32::from(self.size) * scale * 1024.).round() / 1024.;
            match shape(part, px(size), &runs_of) {
                Ok(shaped) => lines.extend(shaped),
                Err(_) => return Rc::default(),
            }
        }
        Rc::new(lines)
    }

    /// `text` cut where the size of its lines changes, each part without its last line break,
    /// with its size against the text's.
    fn sizes(&self, text: &str) -> Vec<(Range<usize>, f32)> {
        let mut sizes: Vec<(Range<usize>, f32)> = Vec::new();
        let mut start = 0;
        for line in text.split('\n') {
            let end = start + line.len();
            let scale = Apart::of(&self.apart, start).map_or(1., |line| line.scale);
            match sizes.last_mut() {
                Some((range, last)) if *last == scale => range.end = end,
                _ => sizes.push((start..end, scale)),
            }
            start = end + 1;
        }
        sizes
    }

    /// The space above each of `lines`, in the canvas's pixels; none when no line has any.
    fn spaces(&self, lines: &[WrappedLine]) -> Vec<f32> {
        if self.apart.is_empty() {
            return Vec::new();
        }
        let mut start = 0;
        let above = |line: &WrappedLine| {
            let above = Apart::of(&self.apart, start).map_or(0., |line| line.above);
            start += line.len() + 1;
            above
        };
        lines.iter().map(above).collect()
    }

    /// Its lines at zoom 1, broken only where it says.
    fn whole(&self, window: &Window) -> Lines {
        let shape = || self.shape(self.text.clone(), &self.runs, None, window);
        self.whole.borrow_mut().get_or_insert_with(shape).clone()
    }

    /// `lines`, the last asked of it, no more kept: GPUI's lines cannot be copied.
    fn give(&self, lines: Lines) -> Vec<WrappedLine> {
        self.whole.take();
        self.broken.take();
        Rc::into_inner(lines).unwrap_or_default()
    }

    /// Its lines at zoom 1, in a box `width` wide on screen.
    fn lines(&self, width: Option<Pixels>, window: &Window, cx: &App) -> Lines {
        if let Some(room) = self.room {
            let lines = self.broken(room + EVEN, window, cx);
            let wide = widest(&lines) * self.zoom;
            if width.is_none_or(|width| wide <= f32::from(width) + SPARE) {
                return lines;
            }
        }
        let Some(width) = width else {
            return self.whole(window);
        };
        // GPUI rounds a box to a pixel of the screen: a text that fills it still fits it.
        let hair = 1. / (self.zoom * window.scale_factor());
        self.broken(f32::from(width) / self.zoom + hair, window, cx)
    }

    /// Its lines at zoom 1, broken or cut to `room` when they are wider.
    fn broken(&self, room: f32, window: &Window, cx: &App) -> Lines {
        let whole = self.whole(window);
        if widest(&whole) <= room {
            return whole;
        }
        if let Some((at, lines)) = &*self.broken.borrow()
            && *at == room
        {
            return lines.clone();
        }
        let lines = self.cut(whole, room, window, cx);
        *self.broken.borrow_mut() = Some((room, lines.clone()));
        lines
    }

    /// Its lines, `whole` when they are not broken, too wide for `room`.
    fn cut(&self, whole: Lines, room: f32, window: &Window, cx: &App) -> Lines {
        if self.style.white_space == WhiteSpace::Normal {
            return self.shape(self.text.clone(), &self.runs, Some(room), window);
        }
        let (cut, from) = match &self.style.text_overflow {
            Some(TextOverflow::Truncate(cut)) => (cut, TruncateFrom::End),
            Some(TextOverflow::TruncateStart(cut)) => (cut, TruncateFrom::Start),
            Some(TextOverflow::TruncateMiddle(cut)) => (cut, TruncateFrom::Middle),
            None => return whole,
        };
        let text_system = cx.text_system();
        let mut wrapper = text_system.line_wrapper(self.style.font(), self.size);
        let (text, runs) =
            wrapper.truncate_line(self.text.clone(), px(room), cut, &self.runs, from);
        self.shape(text, &runs, None, window)
    }
}

/// How wide the widest of `lines` is.
fn widest(lines: &[WrappedLine]) -> f32 {
    let widths = lines.iter().map(|line| f32::from(line.width()));
    widths.fold(0., f32::max)
}

/// `line`, shaped at zoom 1, as it is drawn at `zoom`.
fn zoomed(mut line: WrappedLine, zoom: f32) -> WrappedLine {
    *line = Arc::new(at_zoom(&line, zoom));
    line
}

/// The layout of a line shaped at zoom 1, as it is drawn at `zoom`.
pub(crate) fn at_zoom(line: &WrappedLineLayout, zoom: f32) -> WrappedLineLayout {
    let shaped = &line.unwrapped_layout;
    let glyph = |glyph: &ShapedGlyph| ShapedGlyph {
        position: point(glyph.position.x * zoom, glyph.position.y * zoom),
        ..glyph.clone()
    };
    let run = |run: &ShapedRun| ShapedRun {
        font_id: run.font_id,
        glyphs: run.glyphs.iter().map(glyph).collect(),
    };
    let unwrapped = LineLayout {
        font_size: px(glyph_size(f32::from(shaped.font_size) * zoom)),
        width: shaped.width * zoom,
        ascent: shaped.ascent * zoom,
        descent: shaped.descent * zoom,
        runs: shaped.runs.iter().map(run).collect(),
        len: shaped.len,
    };
    WrappedLineLayout {
        unwrapped_layout: Arc::new(unwrapped),
        wrap_boundaries: line.wrap_boundaries.clone(),
        wrap_width: line.wrap_width.map(|width| width * zoom),
    }
}

/// How many lines on screen `lines` take, those wrapped counted.
fn rows(lines: &[WrappedLine]) -> usize {
    lines
        .iter()
        .map(|line| line.wrap_boundaries.len() + 1)
        .sum()
}

/// A line of a text on screen.
#[derive(Clone, Copy)]
pub struct Row {
    pub high: Pixels,
    /// Where it ends below.
    pub bottom: Pixels,
    /// Where its letters do: a heading's, higher than their line, go under it.
    pub letters: Pixels,
}

impl Row {
    /// The one at `y`, or the nearest, of `rows` each `high`, the first at `top`, whose letters are
    /// `letters` high.
    pub fn at(y: Pixels, top: Pixels, rows: usize, high: Pixels, letters: Pixels) -> Self {
        let row = (f32::from(y - top) / f32::from(high)).floor();
        let top = top + high * row.clamp(0., rows.max(1) as f32 - 1.);
        Self {
            high,
            bottom: top + high,
            letters: top + (high + letters) * 0.5,
        }
    }

    /// How high it is, down to the foot of its letters.
    pub fn tall(&self) -> Pixels {
        self.high.max(self.letters - self.bottom + self.high)
    }

    /// At `y`, on this line of a text whose first is at `top`, or under it when it is the last: the
    /// middle of the line above `y` when the foot of its letters goes as low.
    pub fn over(&self, y: Pixels, top: Pixels) -> Option<Pixels> {
        let foot = match y >= self.bottom {
            true => self.bottom,
            false => self.bottom - self.high,
        };
        let (middle, under) = (foot - self.high * 0.5, self.letters - self.bottom);
        (middle > top && y < foot + under).then_some(middle)
    }
}

/// How high the letters of `lines` are, from the highest to the lowest a letter goes.
pub fn letters<'a>(lines: impl IntoIterator<Item = &'a WrappedLineLayout>) -> Pixels {
    let lines = lines.into_iter().map(|line| &line.unwrapped_layout);
    let high = lines.map(|line| f32::from(line.ascent + line.descent));
    px(high.fold(0., f32::max))
}

/// A text placed on a canvas.
#[derive(Default)]
struct Placed {
    lines: Vec<WrappedLine>,
    /// The space above each on screen, none given when none has any.
    spaces: Vec<Pixels>,
    line_height: Pixels,
    bounds: Bounds<Pixels>,
}

#[derive(Default)]
enum Laid {
    #[default]
    Nowhere,
    /// By GPUI.
    Plain(TextLayout),
    Zoomed(Placed),
}

/// Where the characters of a [`ZoomText`] are, once it is placed: what [`TextLayout`] is to
/// [`StyledText`]. And how wide a text of one line is at zoom 1, for [`ZoomWords`].
#[derive(Clone, Default)]
pub struct ZoomLayout(Rc<RefCell<Laid>>, Rc<Cell<f32>>);

/// The texts drawn together, a page's block or a card, as each is placed.
pub type Texts = Rc<RefCell<Vec<ZoomLayout>>>;

/// Why a layout is asked nothing before its text is placed, as GPUI's.
const PLACED: &str = "the text is not placed";

impl ZoomLayout {
    pub fn bounds(&self) -> Bounds<Pixels> {
        match &*self.0.borrow() {
            Laid::Nowhere => panic!("{PLACED}"),
            Laid::Plain(layout) => layout.bounds(),
            Laid::Zoomed(placed) => placed.bounds,
        }
    }

    pub fn line_height(&self) -> Pixels {
        match &*self.0.borrow() {
            Laid::Nowhere => panic!("{PLACED}"),
            Laid::Plain(layout) => layout.line_height(),
            Laid::Zoomed(placed) => placed.line_height,
        }
    }

    /// The line at `position` in the window, or the nearest.
    pub fn row_at(&self, position: Point<Pixels>) -> Row {
        let (bounds, high) = (self.bounds(), self.line_height());
        let (rows, letters) = match &*self.0.borrow() {
            Laid::Nowhere => panic!("{PLACED}"),
            Laid::Plain(layout) => {
                let index = layout.index_for_position(position);
                let line = layout.line_layout_for_index(index.unwrap_or_else(|near| near));
                let rows = (f32::from(bounds.size.height) / f32::from(high)).round();
                (rows as usize, letters(line.as_deref()))
            }
            Laid::Zoomed(placed) => {
                let lines = placed.lines.iter().map(|line| &***line);
                (rows(&placed.lines), letters(lines))
            }
        };
        Row::at(position.y, bounds.top(), rows, high, letters)
    }

    /// The character at `position` in the window; `Err` with the nearest when it is on none.
    pub fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        match &*self.0.borrow() {
            Laid::Nowhere => panic!("{PLACED}"),
            Laid::Plain(layout) => layout.index_for_position(position),
            Laid::Zoomed(placed) => placed.index_for_position(position),
        }
    }

    /// A point of the line of the character drawn at `position`: itself on a character's line, or
    /// one above it where there is only the foot of a character larger than its line.
    pub fn aimed(&self, position: Point<Pixels>) -> Option<Point<Pixels>> {
        if self.index_for_position(position).is_ok() {
            return Some(position);
        }
        let row = self.row_at(position);
        let above = point(position.x, row.over(position.y, self.bounds().top())?);
        self.index_for_position(above).is_ok().then_some(above)
    }

    /// Where the character at `index` is in the window.
    pub fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        match &*self.0.borrow() {
            Laid::Nowhere => panic!("{PLACED}"),
            Laid::Plain(layout) => layout.position_for_index(index),
            Laid::Zoomed(placed) => placed.position_for_index(index),
        }
    }

    /// Where a caret before the character at `index` is in the window. Where a line wraps, that is
    /// the end of the line above; or the start of the line below, when it is the one `aimed` at,
    /// by its top.
    pub fn caret(&self, index: usize, aimed: Option<Pixels>) -> Option<Point<Pixels>> {
        let at = self.position_for_index(index)?;
        let (left, high) = (self.bounds().left(), self.line_height());
        let starts = |top: &Pixels| {
            (*top - at.y - high).abs() < high * 0.5
                && self.index_for_position(point(left, *top + high * 0.5)) == Ok(index)
        };
        let below = aimed.filter(starts).map(|top| point(left, top));
        Some(below.unwrap_or(at))
    }

    /// The top of the line on screen above or below the one whose top is `top`; none past the
    /// text's edge.
    pub fn beside(&self, top: Pixels, down: bool) -> Option<Pixels> {
        if let Laid::Zoomed(placed) = &*self.0.borrow() {
            return placed.beside(top, down);
        }
        let (bounds, high) = (self.bounds(), self.line_height());
        let next = if down { top + high } else { top - high };
        let middle = next + high * 0.5;
        (bounds.top() <= middle && middle <= bounds.bottom()).then_some(next)
    }
}

impl Placed {
    fn space(&self, line: usize) -> Pixels {
        self.spaces.get(line).copied().unwrap_or_default()
    }

    /// [`ZoomLayout::beside`].
    fn beside(&self, top: Pixels, down: bool) -> Option<Pixels> {
        let (mut tops, mut at) = (Vec::new(), self.bounds.top());
        for (ix, line) in self.lines.iter().enumerate() {
            at += self.space(ix);
            for _ in 0..=line.wrap_boundaries.len() {
                tops.push(at);
                at += self.line_height;
            }
        }
        let far = |at: &Pixels| f32::from(*at - top).abs();
        let here = (0..tops.len()).min_by(|a, b| far(&tops[*a]).total_cmp(&far(&tops[*b])))?;
        let next = match down {
            true => here + 1,
            false => here.checked_sub(1)?,
        };
        tops.get(next).copied()
    }

    /// As [`TextLayout::index_for_position`]; the space above a line is that line's.
    fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        if position.y < self.bounds.top() {
            return Err(0);
        }
        let (mut origin, mut start) = (self.bounds.origin, 0);
        for (ix, line) in self.lines.iter().enumerate() {
            origin.y += self.space(ix);
            let bottom = origin.y + line.size(self.line_height).height;
            if position.y <= bottom {
                let within = point(position.x, position.y.max(origin.y)) - origin;
                let found = line.index_for_position(within, self.line_height);
                return match found {
                    Ok(index) => Ok(start + index),
                    Err(index) => Err(start + index),
                };
            }
            origin.y = bottom;
            start += line.len() + 1;
        }
        Err(start.saturating_sub(1))
    }

    /// As [`TextLayout::position_for_index`].
    fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        let (mut origin, mut start) = (self.bounds.origin, 0);
        for (ix, line) in self.lines.iter().enumerate() {
            origin.y += self.space(ix);
            let end = start + line.len();
            if index <= end {
                let within = index.checked_sub(start)?;
                return Some(origin + line.position_for_index(within, self.line_height)?);
            }
            origin.y += line.size(self.line_height).height;
            start = end + 1;
        }
        None
    }
}

impl IntoElement for ZoomText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for ZoomText {
    /// What shapes it on a canvas.
    type RequestLayoutState = Option<(Rc<Shaper>, Pixels)>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // GPUI's own text does not say where each letter goes: one whose marks narrow is drawn here.
        let on_page = self.giving_way.as_ref().map(|_| 1.);
        let Some(zoom) = render::zoom_of(window).or(on_page) else {
            let mut plain = self.take_plain();
            *self.layout.0.borrow_mut() = Laid::Plain(plain.layout().clone());
            let (layout, ()) = plain.request_layout(id, inspector, window, cx);
            self.plain = Some(plain);
            return (layout, None);
        };
        let (style, rem) = (window.text_style(), window.rem_size());
        let size = style.font_size.to_pixels(rem);
        let mut line_height = style.line_height.to_pixels(size.into(), rem);
        if self.giving_way.is_some() {
            // As GPUI has it on a page: its lines stay where they are once it is read again.
            line_height = window.pixel_snap(line_height);
        }
        let shaper = Rc::new(Shaper {
            text: self.text.clone(),
            runs: self.take_runs(&style),
            style,
            // Zoomed then not, a size comes back a hair off: it would be shaped again.
            size: px((f32::from(size) / zoom * 1024.).round() / 1024.),
            room: self.room,
            apart: std::mem::take(&mut self.apart),
            zoom,
            whole: RefCell::default(),
            broken: RefCell::default(),
        });
        if shaper.style.white_space == WhiteSpace::Nowrap {
            self.layout.1.set(widest(&shaper.whole(window)));
        }
        let (measured, nth) = (shaper.clone(), self.line as f32);
        let layout = window.request_measured_layout(
            Style::default(),
            move |known, available, window, cx| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                let lines = measured.lines(width, window, cx);
                let widest = px(widest(&lines) * zoom);
                // As high as at zoom 1, where GPUI has it on whole pixels, at this zoom.
                let spaces = px(measured.spaces(&lines).iter().sum());
                let high = line_height / zoom * rows(&lines) as f32 + spaces;
                let high = window.pixel_snap(high) * zoom;
                Size {
                    width: width.map_or(widest, |width| widest.min(width)),
                    // GPUI rounds it up: to the nearest pixel, a column of texts drifts less.
                    height: window.pixel_snap(high * (nth + 1.)) - window.pixel_snap(high * nth),
                }
            },
        );
        (layout, Some((shaper, line_height)))
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(plain) = &mut self.plain {
            plain.prepaint(id, inspector, bounds, &mut (), window, cx);
            self.tell();
            return;
        }
        let Some((shaper, line_height)) = shaped else {
            return;
        };
        let lines = shaper.lines(Some(bounds.size.width), window, cx);
        let spaces = shaper.spaces(&lines).into_iter();
        let spaces: Vec<_> = spaces.map(|space| px(space * shaper.zoom)).collect();
        let above = spaces.iter().fold(px(0.), |all, space| all + *space);
        let exact = size(
            px(widest(&lines) * shaper.zoom),
            *line_height * rows(&lines) as f32 + above,
        );
        let bounds = zoom_place::text(bounds, self.text.len(), exact);
        let mut lines = shaper.give(lines);
        // At zoom 1 and not to be drawn: kept by what will.
        zoom_place::noting(|picture| match self.unseen {
            true => {}
            false => {
                let (lines, links) = (std::mem::take(&mut lines), std::mem::take(&mut self.links));
                picture.text(lines, bounds.origin, *line_height, links);
            }
        });
        let mut start = 0;
        let lines = lines.into_iter().map(|line| {
            let at = start;
            start += line.len() + 1;
            match &self.giving_way {
                Some(giving_way) => giving_way.narrowed(line, at),
                None => zoomed(line, shaper.zoom),
            }
        });
        *self.layout.0.borrow_mut() = Laid::Zoomed(Placed {
            lines: lines.collect(),
            spaces,
            line_height: *line_height,
            bounds,
        });
        self.tell();
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(plain) = &mut self.plain {
            plain.paint(id, inspector, bounds, &mut (), &mut (), window, cx);
            return;
        }
        let layout = self.layout.0.borrow();
        let Laid::Zoomed(placed) = &*layout else {
            return;
        };
        let (mut origin, high) = (placed.bounds.origin, placed.line_height);
        let align = window.text_style().text_align;
        for (ix, line) in placed.lines.iter().enumerate() {
            origin.y += placed.space(ix);
            #[cfg(test)]
            if !self.unseen {
                probe::note(line, origin, high);
            }
            // A glyph GPUI cannot draw is left out, as it leaves it out itself.
            line.paint_background(origin, high, align, Some(placed.bounds), window, cx)
                .ok();
            line.paint(origin, high, align, Some(placed.bounds), window, cx)
                .ok();
            origin.y += line.size(high).height;
        }
    }
}

/// A word of a text laid out word by word, or a formula, with what is drawn against it.
pub struct Piece {
    pub element: AnyElement,
    /// Its text, on one line.
    pub words: Option<ZoomLayout>,
    /// How wide what is not its text is, in the canvas's pixels.
    pub more: f32,
    /// How far what it draws goes under the foot of its line's text, in pixels on screen: the line
    /// is as much higher.
    pub under: f32,
    /// Nothing but the end of a line.
    ends: bool,
}

impl Piece {
    pub fn new(element: AnyElement, words: Option<ZoomLayout>, more: f32) -> Self {
        Self {
            element,
            words,
            more,
            under: 0.,
            ends: false,
        }
    }

    /// The same, what it draws going `under` pixels under the foot of its line's text.
    pub fn reaching(self, under: f32) -> Self {
        Self { under, ..self }
    }

    /// The end of a line: an element as wide as a row that wraps.
    pub fn end() -> Self {
        Self {
            ends: true,
            ..Self::new(div().w_full().into_any_element(), None, 0.)
        }
    }

    /// How wide it is on the canvas, once laid out.
    fn width(&self) -> f32 {
        self.more + self.words.as_ref().map_or(0., |words| words.1.get())
    }
}

/// A text laid out word by word on a canvas, in lines `room` of the canvas's pixels wide at most:
/// a row that wraps, its pieces on their line's foot, but for where they are, which is not rounded.
pub struct ZoomWords {
    pieces: Vec<Piece>,
    room: f32,
}

impl ZoomWords {
    pub fn new(pieces: Vec<Piece>, room: f32) -> Self {
        // Each inside another element: laid out as a root, one moved from its place (a word below
        // the line) would not be.
        let held = |piece: Piece| Piece {
            element: div().child(piece.element).into_any_element(),
            ..piece
        };
        Self {
            pieces: pieces.into_iter().map(held).collect(),
            room,
        }
    }
}

impl IntoElement for ZoomWords {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for ZoomWords {
    /// Where each piece is, from the text's corner.
    type RequestLayoutState = Vec<Point<Pixels>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let zoom = render::zoom_of(window).unwrap_or(1.);
        let (style, rem) = (window.text_style(), window.rem_size());
        let size = style.font_size.to_pixels(rem);
        let line = f32::from(style.line_height.to_pixels(size.into(), rem));
        let any = Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::MaxContent,
        };
        // Each piece's left on the canvas, its height on screen and what is under it, by line.
        let mut lines: Vec<Vec<(f32, f32, f32)>> = vec![Vec::new()];
        let (mut x, mut wide) = (0_f32, 0_f32);
        for piece in &mut self.pieces {
            let high = match piece.ends {
                true => 0.,
                false => f32::from(piece.element.layout_as_root(any, window, cx).height),
            };
            let width = piece.width();
            if x > 0. && x + width > self.room + EVEN {
                lines.push(Vec::new());
                x = 0.;
            }
            if let Some(last) = lines.last_mut() {
                last.push((x, high, piece.under));
            }
            x += width;
            wide = wide.max(x);
            if piece.ends {
                lines.push(Vec::new());
                x = 0.;
            }
        }
        let (mut places, mut top) = (Vec::with_capacity(self.pieces.len()), 0.);
        for pieces in &lines {
            let mut tall = pieces
                .iter()
                .fold(0_f32, |tall, (_, high, _)| tall.max(*high));
            let under = pieces
                .iter()
                .fold(0_f32, |most, (.., under)| most.max(*under));
            // A word is a whole number of pixels high: its line is not, or they would drift.
            if (tall - line).abs() <= 1. {
                tall = line;
            }
            for (x, high, _) in pieces {
                places.push(point(px(x * zoom), px(top + tall - high)));
            }
            top += tall + under;
        }
        let mut style = Style::default();
        style.size.width = px(wide * zoom).into();
        style.size.height = px(top).into();
        (window.request_layout(style, None, cx), places)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        places: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        zoom_place::pieces(bounds, |corner| {
            for (piece, at) in self.pieces.iter_mut().zip(places) {
                if !piece.ends {
                    let at = corner + *at;
                    zoom_place::piece(at, window, |window| {
                        piece.element.prepaint_at(at, window, cx);
                    });
                }
            }
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for piece in self.pieces.iter_mut().filter(|piece| !piece.ends) {
            piece.element.paint(window, cx);
        }
    }
}

/// Where each glyph is asked to be drawn, for the tests: GPUI's scene has it on its pixels.
#[cfg(test)]
pub(crate) mod probe {
    use super::{FontId, GlyphId, Pixels, Point, WrappedLine};
    use std::cell::RefCell;

    pub(crate) struct Asked {
        /// Its origin, on its baseline, in the window.
        pub at: (f32, f32),
        pub font: FontId,
        pub glyph: GlyphId,
        pub size: f32,
    }

    thread_local! {
        pub(crate) static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
    }

    /// The glyphs of `line` painted at `origin`, as if it did not wrap: all are then as far from
    /// their places as they are on their own lines.
    pub(crate) fn note(line: &WrappedLine, origin: Point<Pixels>, high: Pixels) {
        let shaped = &line.unwrapped_layout;
        let foot = origin.y + (high - shaped.ascent - shaped.descent) / 2. + shaped.ascent;
        let glyphs = |run: &super::ShapedRun| {
            let (font, size) = (run.font_id, f32::from(shaped.font_size));
            let asked = |glyph: &super::ShapedGlyph| Asked {
                at: (
                    f32::from(origin.x + glyph.position.x),
                    f32::from(foot + glyph.position.y),
                ),
                font,
                glyph: glyph.id,
                size,
            };
            run.glyphs.iter().map(asked).collect::<Vec<_>>()
        };
        let glyphs = shaped.runs.iter().flat_map(glyphs);
        ASKED.with_borrow_mut(|all| all.extend(glyphs));
    }
}

#[cfg(test)]
mod tests {
    use super::glyph_size;

    #[test]
    fn small_glyphs_are_drawn_within_an_eighth_of_a_pixel_of_their_size() {
        let mut met = Vec::new();
        for i in 0..600 {
            let size = i as f32 * 0.01;
            let drawn = glyph_size(size);
            assert!(drawn > 0.);
            // Never none: the smallest is a quarter of a pixel.
            assert!(
                (drawn - size.max(0.25)).abs() <= 1. / 8. + 1e-4,
                "{size}: {drawn}"
            );
            met.push(drawn);
        }
        met.dedup();
        assert_eq!(met.len(), 24);
    }

    #[test]
    fn glyphs_are_drawn_within_a_sixteenth_of_a_pixel_of_their_size() {
        let mut met = Vec::new();
        for i in 0..=1000 {
            let size = 6. + i as f32 * 0.01;
            let drawn = glyph_size(size);
            assert!((drawn - size).abs() <= 1. / 16. + 1e-4, "{size}: {drawn}");
            met.push(drawn);
        }
        // From 6 to 16 px, few sizes; and a whole one is itself.
        met.dedup();
        assert_eq!(met.len(), 81);
        assert_eq!(glyph_size(16.), 16.);
    }
}
