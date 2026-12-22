//! A text that follows the zoom of the canvas it is drawn on, exactly. Laid out by GPUI at its
//! zoomed size, a text would not: its lines are rounded to a whole pixel high and its box to a
//! whole pixel wide, and every size a zoom goes through would be shaped again, and its glyphs
//! drawn again and kept. So the text is shaped at zoom 1, whatever the zoom, and where its
//! letters and its lines are is multiplied by the zoom, never rounded. Its glyphs alone are drawn
//! at a size rounded finer than shows ([`glyph_size`]), so that a zoom meets few of them.
//!
//! The zoom is the one of the [`crate::render::Scaled`] the text is in. Out of any, on a page, it
//! is GPUI's own text ([`StyledText`]).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;

use crate::render;

/// The sizes a glyph is drawn at, per pixel. GPUI never lets go of a glyph it drew: a size of its
/// own at each frame of a zoom would add up.
const GLYPH_SIZES: f32 = 8.;

/// The size the glyphs of a text `size` large are drawn at: the nearest of [`GLYPH_SIZES`] per
/// pixel. A letter 10 px wide is off by less than a tenth of a pixel; where it is, is not rounded.
fn glyph_size(size: f32) -> f32 {
    ((size * GLYPH_SIZES).round() / GLYPH_SIZES).max(1. / GLYPH_SIZES)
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
    zoom: f32,
}

impl Shaper {
    /// Its lines at zoom 1, in a box `width` wide on screen.
    fn lines(&self, width: Option<Pixels>, window: &Window, cx: &App) -> Vec<WrappedLine> {
        let shape = |text: SharedString, runs: &[TextRun], room: Option<Pixels>| {
            let clamp = self.style.line_clamp;
            let lines = window
                .text_system()
                .shape_text(text, self.size, runs, room, clamp);
            lines.map_or_else(|_| Vec::new(), |lines| lines.into_iter().collect())
        };
        let whole: Vec<WrappedLine> = shape(self.text.clone(), &self.runs, None);
        let widest = whole.iter().map(|line| f32::from(line.width()));
        let widest = widest.fold(0., f32::max);
        // GPUI rounds a box to a pixel of the screen: a text that fills it still fits it.
        let hair = 1. / (self.zoom * window.scale_factor());
        let room = width.map(|width| f32::from(width) / self.zoom + hair);
        let Some(room) = room.filter(|room| widest > *room) else {
            return whole;
        };
        if self.style.white_space == WhiteSpace::Normal {
            return shape(self.text.clone(), &self.runs, Some(px(room)));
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
        shape(text, &runs, None)
    }
}

/// `line`, shaped at zoom 1, as it is drawn at `zoom`.
fn zoomed(mut line: WrappedLine, zoom: f32) -> WrappedLine {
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
    let layout = WrappedLineLayout {
        unwrapped_layout: Arc::new(unwrapped),
        wrap_boundaries: line.wrap_boundaries.clone(),
        wrap_width: line.wrap_width.map(|width| width * zoom),
    };
    *line = Arc::new(layout);
    line
}

/// How many lines on screen `lines` take, those wrapped counted.
fn rows(lines: &[WrappedLine]) -> usize {
    lines
        .iter()
        .map(|line| line.wrap_boundaries.len() + 1)
        .sum()
}

/// A text placed on a canvas.
#[derive(Default)]
struct Placed {
    lines: Vec<WrappedLine>,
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
/// [`StyledText`].
#[derive(Clone, Default)]
pub struct ZoomLayout(Rc<RefCell<Laid>>);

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

    /// The character at `position` in the window; `Err` with the nearest when it is on none.
    pub fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        match &*self.0.borrow() {
            Laid::Nowhere => panic!("{PLACED}"),
            Laid::Plain(layout) => layout.index_for_position(position),
            Laid::Zoomed(placed) => placed.index_for_position(position),
        }
    }

    /// Where the character at `index` is in the window.
    pub fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        match &*self.0.borrow() {
            Laid::Nowhere => panic!("{PLACED}"),
            Laid::Plain(layout) => layout.position_for_index(index),
            Laid::Zoomed(placed) => placed.position_for_index(index),
        }
    }
}

impl Placed {
    /// As [`TextLayout::index_for_position`].
    fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        if position.y < self.bounds.top() {
            return Err(0);
        }
        let (mut origin, mut start) = (self.bounds.origin, 0);
        for line in &self.lines {
            let bottom = origin.y + line.size(self.line_height).height;
            if position.y <= bottom {
                let found = line.index_for_position(position - origin, self.line_height);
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
        for line in &self.lines {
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
        let Some(zoom) = render::zoom_of(window) else {
            let mut plain = self.take_plain();
            *self.layout.0.borrow_mut() = Laid::Plain(plain.layout().clone());
            let (layout, ()) = plain.request_layout(id, inspector, window, cx);
            self.plain = Some(plain);
            return (layout, None);
        };
        let (style, rem) = (window.text_style(), window.rem_size());
        let size = style.font_size.to_pixels(rem);
        let line_height = style.line_height.to_pixels(size.into(), rem);
        let shaper = Rc::new(Shaper {
            text: self.text.clone(),
            runs: self.take_runs(&style),
            style,
            // Zoomed then not, a size comes back a hair off: it would be shaped again.
            size: px((f32::from(size) / zoom * 1024.).round() / 1024.),
            zoom,
        });
        let measured = shaper.clone();
        let layout = window.request_measured_layout(
            Style::default(),
            move |known, available, window, cx| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                let lines = measured.lines(width, window, cx);
                let widest = lines.iter().map(|line| f32::from(line.width()));
                let widest = px(widest.fold(0., f32::max) * zoom);
                Size {
                    width: width.map_or(widest, |width| widest.min(width)),
                    // GPUI rounds it up: to the nearest pixel, a column of texts does not drift.
                    height: window.pixel_snap(line_height * rows(&lines) as f32),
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
            return;
        }
        let Some((shaper, line_height)) = shaped else {
            return;
        };
        let lines = shaper.lines(Some(bounds.size.width), window, cx);
        let lines = lines.into_iter().map(|line| zoomed(line, shaper.zoom));
        *self.layout.0.borrow_mut() = Laid::Zoomed(Placed {
            lines: lines.collect(),
            line_height: *line_height,
            bounds,
        });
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
        for line in &placed.lines {
            // A glyph GPUI cannot draw is left out, as it leaves it out itself.
            line.paint_background(origin, high, align, Some(placed.bounds), window, cx)
                .ok();
            line.paint(origin, high, align, Some(placed.bounds), window, cx)
                .ok();
            origin.y += line.size(high).height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::glyph_size;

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
