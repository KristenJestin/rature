//! What the reader shows, built from a file's content: GPUI elements, nothing kept.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::panic;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// A character of a CSV cell, on average, against the text size: generous, so that a cell
/// counted to fit its column is not cut.
const CHAR: f32 = 0.6;
/// The room either side of a CSV cell's text, at zoom 1.
const CELL_PAD: f32 = 12.;
/// The narrowest a Markdown table's cell gets, at zoom 1.
pub const TABLE_CELL: f32 = 90.;
/// How strong the ground of a highlighted text is: fainter than a search's hit.
const HIGHLIGHT: f32 = 0.2;
/// GPUI's rem: the reader leaves it as it is, a `Scaled` makes it follow the zoom, and is told by
/// it ([`zoom_of`]).
const REM: f32 = 16.;
/// The page's line, against the text size: 1.6 rem at zoom 1 with the default 16 px text.
pub const LINE: f32 = 1.6;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::cache::{Cache, Slot};
use crate::canvas_view::{self, CanvasView};
use crate::config::Config;
use crate::delimited::{self, Sheet};
use crate::diagram;
use crate::diff::{Change, Word};
use crate::document::{self, Alert, Block, Draw, ImageFile, Inline, Item, Marks, Picture, Script};
use crate::embed::{Embed, Embedded};
use crate::fonts;
use crate::formats::{Kind, Node, Value};
use crate::highlight::{self, Lines};
use crate::icons;
use crate::math;
use crate::picking::{self, Picks, Pieces as Picked};
use crate::selection::Origin;
use crate::spoken::{self, Link, NODES, Said};
use crate::zoom_picture::{self, Line, Links, Mark, Radius};
use crate::zoom_place::{self, Placing};
use crate::zoom_text::{Piece, Row, Texts, ZoomLayout, ZoomText, ZoomWords, words};
use gpui_design_system::{Icon, Palette, Type, icon, layer};

/// The view a page is drawn in, the reader or a canvas's board: what a click on what is drawn
/// asks of it.
pub trait Host: Sized + 'static {
    /// Whether a click on a block drawn puts the caret in it or selects in it, the block showing
    /// `EDITABLE` (the reader's): an image drawn in it shows `IMAGE`, since no text is there.
    const CLICK_EDITS: bool = false;
    /// Whether a click on the box of a task ticks it ([`Host::ticked`]).
    const TICKS: bool = false;
    /// A link was clicked: the click on its block, which comes next, follows it, edits the block
    /// or leaves it, as the page is read or edited and as Ctrl is held.
    fn link_clicked(&mut self, link: String);
    /// Whether a click on a link follows it now, Ctrl held (`secondary`) or not.
    fn follows(&self, secondary: bool) -> bool {
        secondary
    }
    /// The box of the task that starts at `at` of the source was clicked.
    fn ticked(&mut self, at: usize, cx: &mut Context<Self>) {
        let _ = (at, cx);
    }
    /// An image was clicked, `link` what Ctrl follows from it: the click on its block, which
    /// comes next, selects or edits it, or follows the link with Ctrl held.
    fn image_clicked(&mut self, link: String) {
        self.link_clicked(link)
    }
    /// Follows a link clicked ([`Host::follows`]).
    fn follow(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>);
    /// Follows a link assistive technology clicked, wherever the pointer and the keys are.
    fn asked(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(link, window, cx)
    }
    /// A file embedded in the page was clicked, `link` what leads to it: a click on it opens it
    /// (`opens`, a canvas drawn), or a Ctrl-click does, unless a link inside it was clicked.
    fn embed_clicked(&mut self, link: String, opens: bool) {
        let _ = opens;
        self.link_clicked(link)
    }
    /// Folds or unfolds the section `key` (`Drawn::toggle`), its summary clicked: a link of the
    /// summary under the click is not followed.
    fn summary_clicked(&mut self, key: &str, cx: &mut Context<Self>);
    /// Puts `text` in the clipboard, and says so with `what`.
    fn copy(&mut self, text: String, what: &str, cx: &mut Context<Self>);
    /// Whether an animated image plays here by itself, or shows its first frame unless
    /// [`Ctx::animations`] gives what plays it: each frame GPUI plays has the whole view drawn
    /// again.
    const PLAYS: bool = true;
    /// Whether a click on a canvas drawn here does nothing at all: a deck being presented.
    const STILL: bool = false;
}

/// What a view gives for the frames of an animation it plays itself, in its place; none shows
/// its first frame.
pub type Animations<'a> = &'a dyn Fn(&Arc<RenderImage>) -> Option<AnyElement>;

pub struct Ctx<'a, 'b, H: Host> {
    pub theme: &'a Palette,
    pub config: &'a Config,
    /// What the page is drawn at: text, lines and the sizes given in px follow it.
    pub zoom: f32,
    pub drawn: &'a Drawn,
    /// What the search looks for, lowercased.
    pub query: Option<&'a str>,
    pub cx: &'a Context<'b, H>,
    /// The colour of links in this theme.
    pub link: Hsla,
    /// The boards the canvases the page embeds are drawn on, by their place among them, with
    /// their file: none where no canvas is drawn (a canvas's cards).
    pub boards: Option<&'a HashMap<usize, (PathBuf, Entity<CanvasView>)>>,
    /// Where a host that does not play animations by itself ([`Host::PLAYS`]) plays them.
    pub animations: Option<Animations<'a>>,
    /// Whether images follow the zoom, as the text around them does: a canvas's and a slide's. A
    /// page's keep their size.
    pub grows: bool,
    /// Whether images are drawn as tinted boxes of their size: a canvas's, seen from afar.
    pub boxes: bool,
    /// Whether what is drawn is noted, to be painted again without its layout
    /// ([`zoom_picture`]): [`redrawn`] says what is noted whole.
    pub noting: bool,
    /// What a selection is made in the texts drawn with: none where none is, out of a page read.
    pub picks: RefCell<Option<Rc<Picks>>>,
    /// A plain click follows the links, which show the hand: a page that is read.
    pub plain: bool,
    /// The text's size and its line's height at zoom 1, where they are not the page's: formulas
    /// follow them.
    set: Cell<Option<(f32, f32)>>,
    /// How wide the texts being drawn may be, in the canvas's pixels, on a canvas, or in Marp's, on
    /// a slide ([`Ctx::across`]). On a page, what its formulas are held to ([`Ctx::on_page`]).
    room: Cell<Option<f32>>,
    /// A page, whose texts break their lines for their box on screen, as GPUI lays it out.
    page: bool,
    /// The size of the heading being drawn, against the page's text.
    heading: Cell<Option<f32>>,
    ids: Cell<u64>,
    /// The texts drawn, on a page's block or on one card: one's foot leaves another its place
    /// ([`Seen`]).
    texts: RefCell<Texts>,
    /// Whether what is drawn is told to assistive technology, and how many nodes were.
    telling: bool,
    told: Cell<usize>,
}

impl<'a, 'b, H: Host> Ctx<'a, 'b, H> {
    pub fn new(
        theme: &'a Palette,
        config: &'a Config,
        zoom: f32,
        drawn: &'a Drawn,
        query: Option<&'a str>,
        cx: &'a Context<'b, H>,
    ) -> Self {
        Self {
            theme,
            config,
            zoom,
            drawn,
            query,
            cx,
            link: crate::kit::link(theme),
            boards: None,
            animations: None,
            grows: false,
            boxes: false,
            noting: false,
            picks: RefCell::default(),
            plain: false,
            set: Cell::new(None),
            room: Cell::new(None),
            page: false,
            heading: Cell::new(None),
            ids: Cell::new(0),
            texts: RefCell::default(),
            telling: false,
            told: Cell::new(0),
        }
    }

    /// Tells assistive technology what is drawn, when `on`: only while some reads it, the texts
    /// being copied for it at every frame.
    pub fn telling(mut self, on: bool) -> Self {
        self.telling = on;
        self
    }

    pub fn is_telling(&self) -> bool {
        self.telling
    }

    /// Draws a page whose text is `wide` on screen: a formula wider than its room is scaled down to
    /// it. Its texts are laid out as they are without.
    pub fn on_page(mut self, wide: Pixels) -> Self {
        self.page = true;
        self.room.set(Some((f32::from(wide) / self.zoom).max(1.)));
        self
    }

    /// `v` px a style takes of the room, in the room's pixels: a page does not zoom them, a
    /// [`Scaled`] does.
    fn styled(&self, v: f32) -> f32 {
        if self.page { v / self.zoom } else { v }
    }

    /// Whether one more node is told.
    fn tells(&self) -> bool {
        self.telling && self.told.get() < NODES
    }

    /// The id of the next node told, counted apart: the others keep theirs, told or not.
    fn told_id(&self) -> ElementId {
        let id = self.told.get();
        self.told.set(id + 1);
        ("told", id).into()
    }

    fn id(&self, name: &'static str) -> ElementId {
        let id = self.ids.get();
        self.ids.set(id + 1);
        ElementId::NamedInteger(name.into(), id)
    }

    pub fn size(&self, scale: f32) -> Pixels {
        px(self.config.font_size * self.zoom * scale)
    }

    /// What follows is drawn in a text `size` px high at zoom 1, on lines `line` px high.
    pub fn set_in(&self, size: f32, line: f32) {
        self.set.set(Some((size, line)));
    }

    /// The zoom of a formula: larger in a text set larger than a page's.
    fn formula_zoom(&self) -> f32 {
        formula_zoom(self.zoom, self.set.get())
    }

    /// `scale` times the text's size, in the canvas's pixels.
    pub fn em(&self, scale: f32) -> f32 {
        self.config.font_size * scale
    }

    /// What `draw` draws, its texts in a room of `room` of the canvas's pixels: they break their
    /// lines for it, whatever the zoom ([`ZoomText::across`]).
    pub fn across<R>(&self, room: Option<f32>, draw: impl FnOnce() -> R) -> R {
        let before = self.room.replace(room);
        let drawn = draw();
        self.room.set(before);
        drawn
    }

    /// What `draw` draws beside or inside what takes `by` of the canvas's pixels of the room.
    pub fn inside<R>(&self, by: f32, draw: impl FnOnce() -> R) -> R {
        self.across(self.room.get().map(|room| (room - by).max(1.)), draw)
    }

    /// The same, for a canvas's card laid out at zoom 1 and never drawn
    /// ([`crate::zoom_place`]): it says nothing, and plays nothing.
    pub fn at_zoom_1(&self) -> Self {
        Self {
            zoom: 1.,
            boards: self.boards,
            grows: self.grows,
            boxes: self.boxes,
            set: self.set.clone(),
            room: self.room.clone(),
            ..Self::new(self.theme, self.config, 1., self.drawn, self.query, self.cx)
        }
    }

    /// `element`, a block or a part of one that repeats, following its place on a canvas's card;
    /// what is in it `slack` pixels from its own there at most.
    fn held(&self, element: AnyElement, slack: Option<f32>) -> AnyElement {
        if self.room.get().is_none() {
            return element;
        }
        let held = zoom_place::held(element);
        match slack {
            Some(slack) => held.tight(slack).into_any_element(),
            None => held.into_any_element(),
        }
    }

    /// Whether what is drawn follows its places at zoom 1: on a canvas or a slide, not on a page.
    fn follows(&self) -> bool {
        !self.page && self.room.get().is_some()
    }

    /// What `draw` draws, out of any selection: a block no more in the file, what is in a thing
    /// taken whole.
    fn unpicked<R>(&self, draw: impl FnOnce() -> R) -> R {
        let picks = self.picks.take();
        let drawn = draw();
        self.picks.replace(picks);
        drawn
    }

    /// The layer over a text laid out as `layout`, for a selection to be made in it.
    fn over_words(
        &self,
        layout: &ZoomLayout,
        pieces: impl FnOnce() -> Picked,
    ) -> Option<AnyElement> {
        let picks = self.picks.borrow().clone()?;
        let over = picking::over_words(picks, layout.clone(), pieces());
        Some(over.into_any_element())
    }

    /// The same over what is written at `at`, taken whole.
    fn over_thing(&self, at: Option<&Range<usize>>) -> Option<AnyElement> {
        let picks = self.picks.borrow().clone()?;
        let at = at.filter(|at| !at.is_empty())?.clone();
        Some(picking::over_thing(picks, at).into_any_element())
    }

    /// What `draw` draws of what is written at `at`, taken whole by a selection.
    fn thing(&self, at: Option<&Range<usize>>, draw: impl FnOnce() -> AnyElement) -> AnyElement {
        match self.over_thing(at) {
            Some(over) => div()
                .relative()
                .child(self.unpicked(draw))
                .child(over)
                .into_any_element(),
            None => draw(),
        }
    }

    /// What follows is drawn on another card than what came before.
    pub fn on_a_card(&self) {
        self.texts.take();
    }

    /// The box `mark` as large as what it is the first child of, when it is to be noted.
    fn noted(&self, mark: impl FnOnce() -> Mark) -> Option<AnyElement> {
        (self.noting).then(|| noted_mark(mark()))
    }

    /// `glyph`, `side` large, in `color`.
    pub fn icon(&self, glyph: Icon, side: Pixels, color: Hsla) -> AnyElement {
        match self.noting {
            true => noted_icon(glyph, side, color).into_any_element(),
            false => icon(glyph).size(side).text_color(color).into_any_element(),
        }
    }

    /// How wide a quote's bar is on screen.
    fn bar(&self) -> Pixels {
        px(match self.boxes {
            true => zoom_picture::bar(self.zoom),
            false => zoom_picture::bar(1.),
        })
    }

    /// `div`, the space right of a quote's bar in it: on a canvas, less what the bar, as wide on
    /// screen at most zooms, takes over its own width there.
    fn beside_bar(&self, div: Div) -> Div {
        match self.follows() {
            true => div.pl(self.px(4. + 16.) - self.bar()),
            false => div.pl_4(),
        }
    }

    /// `text`, plain, in the room it is drawn in.
    pub fn words(&self, text: impl Into<SharedString>) -> ZoomText {
        words(text).across(self.room.get())
    }

    /// How wide `text` is in the canvas's pixels, in `family`, `scale` times the text's size.
    pub fn wide(&self, text: &str, family: &str, scale: f32) -> f32 {
        let fonts = self.cx.text_system();
        let font = fonts.resolve_font(&font(SharedString::from(family.to_string())));
        let wide = |c| {
            let advance = fonts.advance(font, px(self.em(scale)), c);
            advance.map_or(0., |advance| f32::from(advance.width))
        };
        text.chars().map(wide).sum()
    }

    /// `v` px at zoom 1, at the page's zoom: a length the rem does not carry, so that it
    /// follows the zoom outside a `Scaled` as well as inside one.
    pub fn px(&self, v: f32) -> Pixels {
        px(v * self.zoom)
    }

    /// A line `rems_at_1` times the text size high, at the page's zoom.
    pub fn line_height(&self, rems_at_1: f32) -> Pixels {
        line_height(rems_at_1, self.config.font_size, self.zoom)
    }
}

/// What is drawn off the main thread for the blocks a view shows, by what it is drawn from.
#[derive(Default)]
pub struct Drawn {
    /// Mermaid diagrams, by their source.
    pub diagrams: Cache<String, Picture>,
    /// Code's colours, by its language and its text.
    pub highlights: Cache<(String, String), Option<Lines>>,
    /// The sections (`Block::Details`) not as they are written, by their key: unfolded, or folded
    /// when written `open`.
    pub toggled: HashSet<String>,
    /// The drawings of the SVG files that follow the zoom, by the id of a file's bytes: kept as GPUI
    /// keeps what it decodes of the other images.
    svgs: RefCell<HashMap<u64, Arc<math::Sharp>>>,
    /// Another each time one of the others changes: what they are drawn in is laid out again.
    pub stamp: u64,
}

/// What a view shows that is drawn off the main thread.
#[derive(Default)]
pub struct Wanted {
    /// Diagrams' sources, in the order they are shown.
    pub diagrams: Vec<String>,
    /// Code, by its language and its text.
    pub code: Vec<(String, String)>,
}

impl Wanted {
    /// What these blocks show that is drawn off the main thread.
    pub fn of(blocks: &[Block]) -> Self {
        let mut wanted = Self::default();
        document::diagrams(blocks, &mut wanted.diagrams);
        document::code_blocks(blocks, &mut wanted.code);
        wanted
    }
}

impl Drawn {
    /// Whether the section `key` is unfolded, `open` when it is written so.
    pub fn is_unfolded(&self, key: &str, open: bool) -> bool {
        open != self.toggled.contains(key)
    }

    pub fn toggle(&mut self, key: &str) {
        if !self.toggled.remove(key) {
            self.toggled.insert(key.to_string());
        }
        self.stamp += 1;
    }

    /// Unfolds every section of `blocks`, or folds them.
    pub fn unfold(&mut self, blocks: &[Block], unfolded: bool) {
        let mut sections = Vec::new();
        document::sections(blocks, &mut sections);
        for (key, open) in sections {
            if self.is_unfolded(key, open) != unfolded {
                self.toggle(key);
            }
        }
    }

    /// The sizes the SVG files are kept drawn at.
    #[cfg(test)]
    pub fn svg_sizes(&self) -> Vec<(u32, u32)> {
        let svgs = self.svgs.borrow();
        svgs.values().flat_map(|sharp| sharp.sizes()).collect()
    }

    pub fn clear(&mut self) {
        self.diagrams.clear();
        self.highlights.clear();
        self.stamp += 1;
    }

    /// Here is what a view shows now: what is not drawn yet is started off the main thread,
    /// the view told as each is done, and what it no longer shows is dropped. `before`, the
    /// diagrams it showed until now: a new one shows the one that stood at its place meanwhile,
    /// so the page does not jump. `of` finds this in the view.
    pub fn fill<T: 'static>(
        &mut self,
        wanted: Wanted,
        before: &[String],
        of: fn(&mut T) -> &mut Drawn,
        cx: &mut Context<T>,
    ) {
        let theme = gpui_design_system::theme::target_palette(cx);
        let font = cx.global::<Config>().font.clone();
        self.fill_in(wanted, before, of, &theme, font, cx);
    }

    /// [`Drawn::fill`], in the colours of `theme` and the text's `font`: a slide has its own.
    pub fn fill_in<T: 'static>(
        &mut self,
        wanted: Wanted,
        before: &[String],
        of: fn(&mut T) -> &mut Drawn,
        theme: &Palette,
        font: String,
        cx: &mut Context<T>,
    ) {
        let dark = theme.bg.l < 0.5;
        let colors = diagram::Colors {
            font,
            ..diagram::Colors::of(theme)
        };
        let shown: Vec<Option<Picture>> = before
            .iter()
            .map(|s| self.diagrams.get(s).and_then(|slot| slot.shown().cloned()))
            .collect();
        let Wanted { diagrams, code } = wanted;
        self.diagrams.retain(|source, _| diagrams.contains(source));
        for (ix, source) in diagrams.into_iter().enumerate() {
            if self.diagrams.contains_key(&source) {
                continue;
            }
            let stand_in = shown.get(ix).cloned().flatten();
            self.diagrams
                .insert(source.clone(), Slot::Pending(stand_in));
            let drawn = cx.background_executor().spawn({
                let (source, colors) = (source.clone(), colors.clone());
                async move { diagram::render(&source, &colors) }
            });
            cx.spawn(async move |this, cx| {
                let slot = match drawn.await {
                    Ok(picture) => Slot::Done(picture),
                    Err(error) => Slot::Failed(error),
                };
                this.update(cx, |this, cx| {
                    if let Some(place) = of(this).diagrams.get_mut(&source) {
                        *place = slot;
                        of(this).stamp += 1;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        // Code is shown plain meanwhile.
        self.highlights.retain(|key, _| code.contains(key));
        for key in code {
            if self.highlights.contains_key(&key) {
                continue;
            }
            self.highlights.insert(key.clone(), Slot::Pending(None));
            let coloured = cx.background_executor().spawn({
                let (lang, text) = key.clone();
                async move { highlight::highlight(&lang, &text, dark) }
            });
            cx.spawn(async move |this, cx| {
                let lines = coloured.await;
                this.update(cx, |this, cx| {
                    if let Some(place) = of(this).highlights.get_mut(&key) {
                        *place = Slot::Done(lines);
                        of(this).stamp += 1;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }
}

/// Its child laid out and drawn with a rem `zoom` times GPUI's, so that every length in rems
/// inside it (spacings, radii, the kit's own sizes) follows the zoom: GPUI has no transform
/// for a subtree, a zoomed one is laid out again at its zoomed size. What is in px follows the
/// zoom through `Ctx`, text and lines included: the text size and line height set around the
/// child come from `Ctx::size` and `Ctx::line_height`, never in rems, or they would be zoomed
/// twice.
pub struct Scaled {
    rem: Pixels,
    child: AnyElement,
    placing: Option<Placing>,
    id: Option<ElementId>,
}

impl Scaled {
    /// Told by `id` from what is laid out beside it. gpui-fast keeps the layout of what has none
    /// by its rank: laid out before another at some frames only, it would take the other's.
    pub fn named(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Its texts where `placing` has them, not where GPUI rounds them.
    pub fn placing(mut self, placing: Placing) -> Self {
        self.placing = Some(placing);
        self
    }
}

pub fn scaled(zoom: f32, child: impl IntoElement) -> Scaled {
    // Never GPUI's own rem: at zoom 1, a hair over, and the texts inside are drawn as at the
    // zooms around it.
    let mut rem = REM * zoom;
    if rem == REM {
        rem = REM.next_up();
    }
    Scaled {
        rem: px(rem),
        child: child.into_any_element(),
        placing: None,
        id: None,
    }
}

/// The zoom of the `Scaled` being laid out in `window`, `None` out of any.
pub fn zoom_of(window: &Window) -> Option<f32> {
    let rem = window.rem_size();
    (rem != px(REM)).then(|| rem / px(REM))
}

impl IntoElement for Scaled {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Scaled {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        self.id.clone()
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        if let Some(placing) = &mut self.placing {
            placing.request_layout(window, cx);
        }
        let child = &mut self.child;
        let layout =
            window.with_rem_size(Some(self.rem), |window| child.request_layout(window, cx));
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let (child, rem) = (&mut self.child, self.rem);
        let mut prepaint = |window: &mut Window, cx: &mut App| {
            window.with_rem_size(Some(rem), |window| {
                child.prepaint(window, cx);
            });
        };
        match self.placing.take() {
            Some(placing) => placing.prepaint(rem / px(REM), window, cx, prepaint),
            None => prepaint(window, cx),
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let child = &mut self.child;
        window.with_rem_size(Some(self.rem), |window| child.paint(window, cx));
    }
}

/// The box `mark`, noted as large as what it is a child of.
fn noted_mark(mark: Mark) -> AnyElement {
    zoom_place::noted(move |at, picture| picture.mark(at, mark)).into_any_element()
}

/// The room of an icon, which is noted there.
fn noted_icon(glyph: Icon, side: Pixels, color: Hsla) -> Div {
    let path = glyph.path();
    let noted = zoom_place::noted(move |at, picture| picture.icon(at, path, color));
    div().flex_none().size(side).child(noted)
}

/// The ink formulas are drawn in, as `#rrggbb`: the text colour of the theme being shown.
pub fn ink(cx: &App) -> String {
    hex(gpui_design_system::theme::target_palette(cx).text)
}

/// `color` as `#rrggbb`, for what is drawn as SVG.
pub fn hex(color: Hsla) -> String {
    let color = Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(color.r),
        byte(color.g),
        byte(color.b)
    )
}

/// Whether the theme being shown is dark: diagrams and code take their dark colours.
pub fn is_dark(cx: &App) -> bool {
    gpui_design_system::theme::target_palette(cx).bg.l < 0.5
}

/// A line `rems_at_1` times the text size `font_size` high, at `zoom`: as high as the text the
/// configured size and the zoom make, `rems_at_1` rems at zoom 1 with 16 px text. In px, not in
/// rems: inside a `Scaled`, whose rem already follows the zoom, a line in rems would be zoomed
/// twice. At 16 px, the same to the bit as GPUI turns rems into px: a power of two scales
/// without rounding.
pub fn line_height(rems_at_1: f32, font_size: f32, zoom: f32) -> Pixels {
    px(rems_at_1 * font_size * zoom)
}

/// A heading's size, against the text's.
pub(crate) fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 1.85,
        2 => 1.5,
        3 => 1.25,
        _ => 1.06,
    }
}

/// The space above a heading, more than any block's, against the text's size.
pub(crate) fn heading_space(level: u8) -> f32 {
    if level <= 2 { 0.6 } else { 0.3 }
}

/// A block, told to assistive technology as it is drawn.
pub fn block<H: Host>(ctx: &Ctx<H>, block: &Block) -> AnyElement {
    let tells = ctx.tells();
    let element = drawn(ctx, block);
    let element = match tells {
        true => tell(ctx, block, None, element),
        false => element,
    };
    let slack = match block {
        Block::Quote(_) | Block::Alert(..) | Block::Embed(_) => Some(zoom_place::IN_A_BOX),
        // The rows of a table and the lines of code are held one by one, in a box that follows.
        _ => None,
    };
    ctx.held(element, slack)
}

/// A block inside another, which says the text of its paragraphs itself: of one, only the links
/// are told.
fn within<H: Host>(ctx: &Ctx<H>, block: &Block) -> AnyElement {
    let Block::Paragraph(inlines) = block else {
        return self::block(ctx, block);
    };
    let element = ctx.held(drawn(ctx, block), None);
    let links = link_nodes(ctx, inlines);
    if links.is_empty() {
        return element;
    }
    div()
        .relative()
        .child(element)
        .children(links)
        .into_any_element()
}

/// `element`, which draws `block`, told to assistive technology as that block, with its links and
/// what happened to it (`change`).
pub fn tell<H: Host>(
    ctx: &Ctx<H>,
    block: &Block,
    change: Option<&str>,
    element: AnyElement,
) -> AnyElement {
    if !ctx.telling {
        return element;
    }
    let Some(said) = Said::of(block) else {
        return element;
    };
    if let Block::Details {
        key, open, summary, ..
    } = block
    {
        let said = said.unfolded(ctx.drawn.is_unfolded(key, *open));
        let fold = folding(ctx, key);
        return speaking(ctx, said.noted(change, !ctx.tells()), summary, element)
            .on_a11y_action(AccessibleAction::Click, move |_, _, cx| fold(cx))
            .test_support()
            .into_any_element();
    }
    let inlines = match block {
        Block::Heading(_, inlines) | Block::Paragraph(inlines) => inlines.as_slice(),
        _ => &[],
    };
    say(ctx, said.noted(change, !ctx.tells()), inlines, element)
}

/// `element` in a node that tells `said`, and in it one for each link of `inlines`.
fn say<H: Host>(ctx: &Ctx<H>, said: Said, inlines: &[Inline], element: AnyElement) -> AnyElement {
    speaking(ctx, said, inlines, element)
        .test_support()
        .into_any_element()
}

/// The node of `say`, to be given what can be done on it.
fn speaking<H: Host>(
    ctx: &Ctx<H>,
    said: Said,
    inlines: &[Inline],
    element: AnyElement,
) -> Stateful<Div> {
    let id = ctx.told_id();
    let links = link_nodes(ctx, inlines);
    node(id, said).relative().child(element).children(links)
}

/// Folds or unfolds the section `key`: what a click on its summary does.
fn folding<H: Host>(ctx: &Ctx<H>, key: &str) -> impl Fn(&mut App) + use<H> {
    let (host, key) = (ctx.cx.entity().downgrade(), key.to_string());
    move |cx| {
        host.update(cx, |this, cx| this.summary_clicked(&key, cx))
            .ok();
    }
}

fn node(id: ElementId, said: Said) -> Stateful<Div> {
    saying(div().id(id), said)
}

/// `element` as assistive technology sees it: what is `said` of it.
pub fn saying(element: Stateful<Div>, said: Said) -> Stateful<Div> {
    element
        .role(said.role)
        .when(!said.label.is_empty(), |d| d.aria_label(said.label))
        .when_some(said.description, |d, text| d.aria_description(text))
        .when_some(said.value, |d, text| d.aria_value(text))
        .when_some(said.level, |d, level| d.aria_level(level))
        .when_some(said.checked, |d, done| d.aria_toggled(done.into()))
        .when_some(said.expanded, |d, open| d.aria_expanded(open))
}

/// The links of a text, for assistive technology alone: drawn as part of the text, they are no
/// elements of their own.
fn link_nodes<H: Host>(ctx: &Ctx<H>, inlines: &[Inline]) -> Vec<AnyElement> {
    if !ctx.tells() {
        return Vec::new();
    }
    spoken::links(inlines)
        .into_iter()
        .map_while(|link| {
            let id = ctx.tells().then(|| ctx.told_id())?;
            let (host, target) = (ctx.cx.entity().downgrade(), link.target.clone());
            let follow = move |window: &mut Window, cx: &mut App| {
                host.update(cx, |this, cx| this.asked(&target, window, cx))
                    .ok();
            };
            Some(
                link_node(id, link, follow)
                    .test_support()
                    .into_any_element(),
            )
        })
        .collect()
}

/// The node of a link, over the whole text it is in and hearing nothing of the pointer. Its
/// `Click` follows it: a press on its middle, GPUI's own answer, would edit the block.
fn link_node(
    id: ElementId,
    link: Link,
    follow: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let url = link.target.to_string();
    let leads = match link.broken {
        true => format!("Not found: {url}"),
        false => url.clone(),
    };
    div()
        .id(id)
        .role(Role::Link)
        .aria_label(link.text)
        .aria_description(leads)
        .a11y_synthetic_children(move |node| node.parent_node().set_url(url))
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            follow(window, cx)
        })
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// A block as it is drawn, itself not told: `tell` does.
pub fn drawn<H: Host>(ctx: &Ctx<H>, block: &Block) -> AnyElement {
    let front = match (block, &*ctx.picks.borrow()) {
        // At the top of the page, where its row says it is written.
        (Block::FrontMatter(_), Some(picks)) => Some(picks.block.clone()),
        _ => None,
    };
    match front.as_ref().or(block.whole()) {
        Some(at) => ctx.thing(Some(at), || laid(ctx, block)),
        None => laid(ctx, block),
    }
}

fn laid<H: Host>(ctx: &Ctx<H>, block: &Block) -> AnyElement {
    let t = ctx.theme;
    match block {
        Block::Heading(level, inlines) => {
            let before = ctx.heading.replace(Some(heading_scale(*level)));
            let text = flow(ctx, inlines);
            ctx.heading.set(before);
            heading(ctx, *level, text).into_any_element()
        }
        Block::Paragraph(inlines) => flow(ctx, inlines).into_any_element(),
        Block::Code { lang, text, .. } => {
            code(ctx, lang.as_deref().unwrap_or(""), text).into_any_element()
        }
        Block::Picture(picture) => centered(picture_element(ctx, picture, ctx.formula_zoom())),
        Block::Diagram(source, _) => match ctx.drawn.diagrams.get(source) {
            Some(Slot::Failed(error)) => broken(ctx, "", source, error).into_any_element(),
            Some(slot) if slot.shown().is_some() => {
                // Its text is of its own size: it does not follow the one it is set in.
                let picture = slot.shown().expect("checked");
                centered(picture_element(ctx, picture, ctx.zoom))
            }
            _ => div()
                .h(ctx.px(120.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.mute)
                .child(words("Drawing the diagram…"))
                .into_any_element(),
        },
        Block::Broken { source, error, .. } => broken(ctx, "", source, error).into_any_element(),
        Block::List {
            ordered,
            start,
            items,
        } => div()
            .flex()
            .flex_col()
            .gap_1()
            .children(
                items
                    .iter()
                    .enumerate()
                    .map(|(ix, it)| item(ctx, *ordered, *start as usize + ix, it)),
            )
            .into_any_element(),
        Block::Quote(blocks) => ctx.inside(ctx.styled(4. + 16.), || {
            let mark = || Mark::filled(transparent_black(), Radius::All(0.));
            div()
                .border_l(ctx.bar())
                .border_color(t.line)
                .children(ctx.noted(|| mark().lined(Line::Bar(t.line))))
                .map(|d| ctx.beside_bar(d))
                .text_color(t.mute)
                .flex()
                .flex_col()
                .gap_2()
                .children(blocks.iter().map(|b| within(ctx, b)))
                .into_any_element()
        }),
        Block::Alert(kind, blocks) => {
            let (color, label) = match kind {
                Alert::Note => (t.run, "Note"),
                Alert::Tip => (t.ok, "Tip"),
                Alert::Important => (t.acc, "Important"),
                Alert::Warning => (t.wait, "Warning"),
                Alert::Caution => (t.fail, "Caution"),
            };
            ctx.inside(ctx.styled(4. + 2. * 16.), || {
                let mark = || Mark::filled(color.opacity(0.08), Radius::Right(MD));
                div()
                    .border_l(ctx.bar())
                    .border_color(color)
                    .children(ctx.noted(|| mark().lined(Line::Bar(color))))
                    .bg(color.opacity(0.08))
                    .rounded_r_md()
                    .map(|d| ctx.beside_bar(d))
                    .pr_4()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_color(color)
                            .font_weight(FontWeight::BOLD)
                            .child(ctx.words(label)),
                    )
                    .children(blocks.iter().map(|b| within(ctx, b)))
                    .into_any_element()
            })
        }
        Block::Table(rows) => grid(
            ctx.id("table"),
            ctx.theme,
            ctx.px(TABLE_CELL),
            rows.iter()
                .enumerate()
                .map(|(ix, row)| {
                    // The columns share the table's width, no narrower than a cell gets.
                    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1) as f32;
                    let room = ctx.room.get().map(|room| {
                        let column = ((room - ctx.styled(2.)) / columns).max(TABLE_CELL);
                        (column - ctx.styled(2. * 12.)).max(1.)
                    });
                    ctx.across(room, || {
                        row.iter()
                            .map(|cell| table_cell(ctx, ix == 0, cell))
                            .collect()
                    })
                })
                .collect(),
            |row| {
                let row = match ctx.tells() {
                    true => row
                        .id(ctx.told_id())
                        .role(Role::Row)
                        .test_support()
                        .into_any_element(),
                    false => row.into_any_element(),
                };
                ctx.held(row, None)
            },
            ctx.noting,
            ctx.follows().then(|| {
                let line = Some(ctx.theme.line);
                zoom_place::outlined(transparent_black(), line, ctx.px(MD)).into_any_element()
            }),
        )
        .into_any_element(),
        Block::FrontMatter(pairs) => div()
            .text_size(ctx.size(0.85))
            .text_color(t.mute)
            .border_b_1()
            .border_color(t.line)
            .children(ctx.noted(|| {
                Mark::filled(transparent_black(), Radius::All(0.)).lined(Line::Under(t.line))
            }))
            .pb_2()
            .flex()
            .flex_col()
            .children(pairs.iter().map(|(key, value)| {
                let (value, color) = front_value(t, key, value);
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .w(ctx.px(110.))
                            .flex_none()
                            .child(words(key.clone()).across(Some(110.))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(color)
                            .child(ctx.inside(110. + 12., || ctx.words(value.to_string()))),
                    )
            }))
            .into_any_element(),
        Block::Footnote { label, blocks } => {
            let label = format!("{label}.");
            let beside = ctx.wide(&label, &ctx.config.font, 0.88) + ctx.styled(8.);
            div()
                .text_size(ctx.size(0.88))
                .flex()
                .gap_2()
                .child(div().text_color(ctx.link).child(words(label)))
                .child(ctx.inside(beside, || {
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .children(blocks.iter().map(|b| within(ctx, b)))
                }))
                .into_any_element()
        }
        // Found on disk when the file was read, not while it is drawn.
        Block::Image { url, alt, file, .. } => image(ctx, url, alt, file.as_ref(), None),
        Block::Rule => div()
            .h(px(1.))
            .my_2()
            .bg(t.line)
            .children(ctx.noted(|| Mark::filled(t.line, Radius::All(0.)).lined(Line::Thin)))
            .into_any_element(),
        Block::Embed(embed) => embedded(ctx, embed),
        Block::Details {
            key,
            open,
            summary,
            blocks,
        } => {
            let unfolded = ctx.drawn.is_unfolded(key, *open);
            let fold = folding(ctx, key);
            let sign = if unfolded { "▾" } else { "▸" };
            let summary = div()
                .id(ctx.id("summary"))
                .flex()
                .gap_2()
                .cursor_pointer()
                .child(
                    div()
                        .w(ctx.px(12.))
                        .flex_none()
                        .text_color(t.mute)
                        .child(words(sign)),
                )
                .child(ctx.inside(12. + ctx.styled(8.), || {
                    div().flex_1().min_w_0().child(flow(ctx, summary))
                }))
                .on_click(move |event, _, cx| {
                    // With Ctrl, the block's own click follows the link under it.
                    if !event.modifiers().secondary() {
                        cx.stop_propagation();
                        fold(cx);
                    }
                })
                .test_support();
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(summary)
                .when(unfolded, |d| {
                    d.child(ctx.inside(20., || {
                        div()
                            .pl(ctx.px(20.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            // Each told by itself: the section says only its summary.
                            .children(blocks.iter().map(|b| self::block(ctx, b)))
                    }))
                })
                .into_any_element()
        }
    }
}

/// What is drawn beside a front matter's `key`, and its colour: its value, or a dimmed dash when it
/// holds nothing, since `…` says there is more. Without a key, the text is the front matter whole.
fn front_value<'a>(theme: &Palette, key: &str, value: &'a str) -> (&'a str, Hsla) {
    if value.is_empty() && !key.is_empty() {
        ("—", theme.mute)
    } else {
        (value, theme.text)
    }
}

/// A file the page embeds, as it was read with the page: a note's blocks in a frame, a canvas
/// drawn on its board, an image as the page's are; else its name in red, as a broken link is,
/// and why it is not shown.
fn embedded<H: Host>(ctx: &Ctx<H>, embed: &Embed) -> AnyElement {
    let t = ctx.theme;
    let link = embed.link();
    match &embed.shown {
        Embedded::Image(file) => image(ctx, &embed.target, &embed.alt, Some(file), link.as_deref()),
        Embedded::Broken(why) => broken_image(ctx, embed.name(), why).into_any_element(),
        // Read where nothing but an image is embedded: its name says what it is.
        Embedded::Unread => div()
            .text_color(t.mute)
            .child(ctx.words(format!("![[{}]]", embed.name())))
            .into_any_element(),
        Embedded::Note {
            doc,
            blocks,
            missing,
            ..
        } => {
            let name = match missing {
                true => format!("{}: no such heading, all of it shown", embed.name()),
                false => embed.name(),
            };
            let body = ctx.inside(ctx.styled(EMBED), || {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(doc.blocks[blocks.clone()].iter().map(|b| block(ctx, b)))
            });
            let host = ctx.cx.entity().downgrade();
            embed_frame(ctx, Icon::Text, name, *missing, body.into_any_element())
                .id(ctx.id("embed"))
                .when_some(link, |frame, link| {
                    frame.on_click(move |_, _, cx| {
                        host.update(cx, |this, _| this.embed_clicked(link.clone(), false))
                            .ok();
                    })
                })
                .into_any_element()
        }
        Embedded::Canvas { file, board } => {
            let height = ctx.px(canvas_view::embedded_height(file.all, ctx.config.column));
            let drawn = self::board(ctx, embed, *board, height)
                .when(!H::STILL, |d| d.cursor(CursorStyle::PointingHand));
            embed_frame(
                ctx,
                crate::icons::NEW_CANVAS,
                embed.name(),
                false,
                drawn.into_any_element(),
            )
            .into_any_element()
        }
    }
}

/// The canvas `embed` shows, the `nth` of the page's, on its board, `height` high.
pub fn board<H: Host>(ctx: &Ctx<H>, embed: &Embed, nth: usize, height: Pixels) -> Stateful<Div> {
    let board = ctx
        .boards
        .and_then(|boards| boards.get(&nth))
        .filter(|(path, _)| embed.path.as_ref() == Some(path))
        .map(|(_, board)| board);
    let drawn = div()
        .id(ctx.id("embedded-board"))
        .relative()
        .h(height)
        .w_full()
        .rounded_md()
        .overflow_hidden();
    let drawn = match board {
        Some(board) => drawn.child(board.clone()),
        None => drawn
            .flex()
            .items_center()
            .justify_center()
            .bg(ctx.theme.card)
            .text_color(ctx.theme.mute)
            .child(words(embed.name())),
    };
    if H::STILL {
        return drawn.child(still());
    }
    let host = ctx.cx.entity().downgrade();
    drawn.when_some(embed.link(), |drawn, link| {
        drawn.on_click(move |_, _, cx| {
            host.update(cx, |this, _| this.embed_clicked(link.clone(), true))
                .ok();
        })
    })
}

/// Laid over what is drawn, keeps the clicks on it from it and from what holds it. The pointer's
/// moves go through.
pub fn still() -> AnyElement {
    div()
        .id("still")
        .absolute()
        .inset_0()
        .on_click(|_, _, cx| cx.stop_propagation())
        .test_support()
        .into_any_element()
}

/// What the frame of what is embedded takes of its room across, at zoom 1: its borders, and the
/// spaces inside them.
const EMBED: f32 = 2. * (1. + 16.);

/// The frame a note or a canvas embedded in the page is drawn in: its name and kind above what
/// it shows, `missing` when it names a heading the note does not have.
fn embed_frame<H: Host>(
    ctx: &Ctx<H>,
    glyph: Icon,
    name: String,
    missing: bool,
    body: AnyElement,
) -> Div {
    let t = ctx.theme;
    let ink = if missing { t.wait } else { t.mute };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .border_1()
        .border_color(t.line2)
        .rounded_md()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(ctx.size(0.85))
                .text_color(ink)
                .child(icon(glyph).size(ctx.size(0.9)).text_color(ink))
                .child(ctx.inside(EMBED + ctx.em(0.9) + 8., || ctx.words(name))),
        )
        .child(body)
}

pub fn heading<H: Host>(ctx: &Ctx<H>, level: u8, inner: Div) -> Div {
    inner
        .text_size(ctx.size(heading_scale(level)))
        .font_weight(FontWeight::BOLD)
        .pt(ctx.size(heading_space(level)))
}

/// What a click on a block does, given the link under it (`link`), whether it fell on an image
/// drawn (`image`) and whether Ctrl was held (`secondary`).
#[derive(Debug, PartialEq, Eq)]
pub enum Click {
    Follow(String),
    /// Edited, the caret where it was clicked.
    Edit,
    /// An image clicked: its block is edited, the caret at the end of its source, where an image
    /// among the text usually is; the image stays drawn under the source (`kept_images`).
    EditImage,
}

pub fn click(link: Option<String>, image: bool, secondary: bool) -> Click {
    match link {
        Some(link) if secondary => Click::Follow(link),
        _ if image => Click::EditImage,
        _ => Click::Edit,
    }
}

/// What a click fell on, in a block of a page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Under {
    /// What a canvas the page embeds opens.
    pub open: Option<String>,
    pub link: Option<String>,
    /// On an image drawn, `link` what Ctrl follows from it.
    pub image: bool,
    /// What leads to the note embedded that holds what was clicked.
    pub frame: Option<String>,
}

/// What a click does in a page that is read.
#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Follow(String),
    /// An image is selected whole.
    Choose,
    Nothing,
}

/// What a click on a block does while the page is read: it follows a link, or opens a canvas
/// embedded, Ctrl held or not; an image leads somewhere, and a note embedded is opened, with Ctrl
/// alone.
pub fn click_read(under: Under, secondary: bool) -> Read {
    match under {
        Under {
            open: Some(open), ..
        } => Read::Follow(open),
        Under { image: true, .. } if !secondary => Read::Choose,
        Under {
            link: Some(link), ..
        } => Read::Follow(link),
        Under {
            frame: Some(frame), ..
        } if secondary => Read::Follow(frame),
        _ => Read::Nothing,
    }
}

/// What a click on a block does while the page is edited, when it may have fallen on a canvas the
/// page embeds, `open` what that opens: the canvas opens, Ctrl held or not, since it is never edited
/// there; else as [`click`].
pub fn click_in_page(
    open: Option<String>,
    link: Option<String>,
    image: bool,
    secondary: bool,
) -> Click {
    match open {
        Some(open) => Click::Follow(open),
        None => click(link, image, secondary),
    }
}

/// The cursor over a block a click edits.
pub const EDITABLE: CursorStyle = CursorStyle::IBeam;

/// The cursor over an image drawn in a block a click edits, Ctrl not held: a plain click there
/// does not put the caret where it points, but edits the block with the caret at the end of its
/// source (`Click::EditImage`). With Ctrl held, the hand (`image_cursor`).
pub const IMAGE: CursorStyle = CursorStyle::Arrow;

/// The cursor over a block: `EDITABLE` where a click selects in it or edits it, the arrow over a
/// file shown but never edited (text that is not UTF-8).
pub fn block_cursor(editable: bool) -> CursorStyle {
    if editable {
        EDITABLE
    } else {
        CursorStyle::Arrow
    }
}

/// The cursor over an image drawn: `IMAGE`, and the hand while Ctrl is held when a Ctrl-click
/// follows it (`follows`), as over a link.
pub fn image_cursor(follows: bool, modifiers: Modifiers) -> CursorStyle {
    link_cursor(follows, modifiers).unwrap_or(IMAGE)
}

/// The cursor over a link that only a Ctrl-click follows, or over an image: the hand only while
/// Ctrl is held. Otherwise none, and the cursor of what holds the link shows what a plain click
/// does there: `EDITABLE` over a block it edits.
pub fn link_cursor(over_link: bool, modifiers: Modifiers) -> Option<CursorStyle> {
    (over_link && modifiers.secondary()).then_some(CursorStyle::PointingHand)
}

/// Whether the hand shows at a point of a link layer: Ctrl held, the point inside the layer,
/// and over a link there. `over` is asked only with Ctrl held, so a move without it costs
/// nothing.
pub(crate) fn hand_at(modifiers: Modifiers, inside: bool, over: impl FnOnce() -> bool) -> bool {
    modifiers.secondary() && inside && over()
}

thread_local! {
    /// Whether Ctrl was held when a layer that shows the hand was last painted.
    static PAINTED_CTRL: Cell<bool> = const { Cell::new(false) };
    /// Where the last press with Ctrl held fell on what shows the hand, a link or an image a
    /// Ctrl-click follows: the click there follows it ([`link_pressed`]).
    static LINK_PRESS: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
}

/// The window's root hears every change of the modifiers, wherever the focus is: GPUI draws
/// no frame for one, and the cursor is chosen as a frame is painted. When Ctrl is pressed or
/// released since the layers were painted, the window is drawn again, and the hand comes or
/// goes with the pointer still. Shift or Alt alone draw nothing.
pub fn modifiers_changed(event: &ModifiersChangedEvent, window: &mut Window) {
    forget_link_press(event.modifiers);
    if redraws(PAINTED_CTRL.get(), event.modifiers) {
        window.refresh();
    }
}

/// Whether the modifiers held now draw the window again, the layers that show the hand painted
/// with Ctrl held or not (`painted_ctrl`): only when Ctrl changed.
pub(crate) fn redraws(painted_ctrl: bool, modifiers: Modifiers) -> bool {
    painted_ctrl != modifiers.secondary()
}

/// A press of the left button at `at`, in the capture phase, on a layer `hovered` or not: noted
/// when it shows the hand there (`hand_at`), so that what the press does with Ctrl held where
/// it falls (a canvas's file card opens its file) leaves the click to follow the link.
pub(crate) fn note_press(
    modifiers: Modifiers,
    hovered: bool,
    at: Point<Pixels>,
    over: impl FnOnce() -> bool,
) {
    if hand_at(modifiers, hovered, over) {
        LINK_PRESS.set(Some(at));
    }
}

/// Whether the press at `at` fell, Ctrl held, on what shows the hand: a link, or an image a
/// Ctrl-click follows. Asked once, by what holds the layers, as it handles the press: the
/// answer is let go, so that a later press, at the same point but on no link, is not taken for
/// it.
pub fn link_pressed(at: Point<Pixels>) -> bool {
    LINK_PRESS.take() == Some(at)
}

/// Ctrl let go: a press noted on a link that nothing asked about, outside a canvas, is
/// forgotten.
fn forget_link_press(modifiers: Modifiers) {
    if !modifiers.secondary() {
        LINK_PRESS.set(None);
    }
}

/// A layer the size of what holds it, laid over links, that shows the hand where `over` says
/// a point of the window falls on one, only while Ctrl is held (`link_cursor`) unless a `plain`
/// click follows them. The cursor is chosen as the layer is painted, and GPUI paints nothing for a
/// modifier pressed nor for a move inside the same hitbox: `modifiers_changed` draws the window
/// again when Ctrl changes, and a move onto a link or off it, here, does the same. A move that
/// changes no cursor draws nothing.
pub fn link_layer(over: impl Fn(Point<Pixels>) -> bool + 'static, plain: bool) -> impl IntoElement {
    let over = Rc::new(over);
    let hand = move |modifiers, inside: bool, over: &dyn Fn() -> bool| match plain {
        true => inside && over(),
        false => hand_at(modifiers, inside, over),
    };
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let modifiers = window.modifiers();
            let at = window.mouse_position();
            let shown = hand(modifiers, hitbox.bounds.contains(&at), &|| over(at));
            PAINTED_CTRL.set(modifiers.secondary());
            if shown {
                window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
            }
            let (pressed, on) = (hitbox.clone(), over.clone());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                // Capture: before what holds the layer handles the press.
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let hovered = pressed.is_hovered(window);
                    note_press(event.modifiers, hovered, event.position, || {
                        on(event.position)
                    });
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                // Capture: nothing in front stops it.
                let inside = hitbox.bounds.contains(&event.position);
                if phase == DispatchPhase::Capture
                    && hand(event.modifiers, inside, &|| over(event.position)) != shown
                {
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A layer the size of an image drawn that shows `image_cursor`, a Ctrl-click on it following
/// something always: the image's own where the block holding it shows `EDITABLE` (`edits`),
/// else the cursor of what holds it but the hand while Ctrl is held.
fn image_layer(edits: bool) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let modifiers = window.modifiers();
            // Over the whole image, so only Ctrl changes it (`modifiers_changed`).
            PAINTED_CTRL.set(modifiers.secondary());
            if let Some(cursor) = image_layer_cursor(edits, modifiers) {
                window.set_cursor_style(cursor, &hitbox);
            }
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                // Capture: before what holds the image handles the press.
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let hovered = hitbox.is_hovered(window);
                    note_press(event.modifiers, hovered, event.position, || true);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The cursor an image layer asks for, a Ctrl-click on the image following something always:
/// `image_cursor` where the block holding it shows `EDITABLE` (`edits`), else only the hand
/// while Ctrl is held, the cursor of what holds it showing otherwise (a canvas's card: the
/// board's).
pub(crate) fn image_layer_cursor(edits: bool, modifiers: Modifiers) -> Option<CursorStyle> {
    (edits || modifiers.secondary()).then(|| image_cursor(true, modifiers))
}

/// Laid out after the text of a link that leaves Rature, the room its icon is drawn in: no-break
/// spaces, which GPUI never breaks a line before, so that the icon keeps to the link's last word.
const ICON_ROOM: &str = "\u{a0}\u{a0}\u{a0}\u{a0}";
/// The spaces of `ICON_ROOM`.
const ROOM_SPACES: usize = 4;
/// The icon's side against the width of its room: about as high as the text's capitals.
const ICON: f32 = 0.75;
/// The icon's side against the text size, in a line laid out word by word.
const ICON_WORD: f32 = 0.8;

/// The link that leaves Rature that the text with `marks` ends, `next` the marks of the text
/// after it: its icon goes after this text. None for a link of the folder, a broken one, or one
/// that goes on in the next text (two links side by side to one address read as one).
fn icon_after<'a>(marks: &'a Marks, next: Option<&Marks>) -> Option<&'a Arc<str>> {
    let link = marks.link.as_ref()?;
    let goes_on = next.and_then(|next| next.link.as_ref()) == Some(link);
    (!marks.broken && !goes_on && document::external(link)).then_some(link)
}

/// The word after `words[ix]` on its side of the change: the file as it was has none of the words
/// added, the file now none of the words deleted.
fn next_word(words: &[Word], ix: usize) -> Option<&Word> {
    let old = words[ix].change == Change::Deleted;
    words[ix + 1..].iter().find(|word| match word.change {
        Change::Same => true,
        Change::Deleted => old,
        Change::Inserted => !old,
    })
}

/// Where the icon after a link is drawn, `first` and `last` where the first and the last space
/// of its room start, on a line `line` high: across the room, `ICON` of its width, centred on
/// the line. None when the room was cut across two lines, in a word longer than the line.
fn icon_box(first: Point<Pixels>, last: Point<Pixels>, line: Pixels) -> Option<Bounds<Pixels>> {
    let (left, top) = (f32::from(first.x), f32::from(first.y));
    let each = (f32::from(last.x) - left) / (ROOM_SPACES - 1) as f32;
    if first.y != last.y || each <= 0. {
        return None;
    }
    let room = each * ROOM_SPACES as f32;
    let side = room * ICON;
    Some(Bounds::new(
        point(
            px(left + (room - side) * 0.6),
            px(top + (f32::from(line) - side) / 2.),
        ),
        size(px(side), px(side)),
    ))
}

/// The same for the `room` of a laid out text, whose characters are where `position` says.
pub(crate) fn icon_in(
    room: &Range<usize>,
    line: Pixels,
    position: impl Fn(usize) -> Option<Point<Pixels>>,
) -> Option<Bounds<Pixels>> {
    let last = room.end - '\u{a0}'.len_utf8();
    icon_box(position(room.start)?, position(last)?, line)
}

/// A layer the size of a laid out text, `layout`, that draws in `color` the icons after its links
/// that leave Rature, each across its room, once the text is placed.
fn icons_layer(layout: ZoomLayout, rooms: Vec<Range<usize>>, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            let line = layout.line_height();
            for room in &rooms {
                if let Some(bounds) = icon_in(room, line, |ix| layout.position_for_index(ix)) {
                    let path = icons::EXTERNAL.path();
                    let unit = TransformationMatrix::default();
                    // An icon of the kit's own: drawn, or else nothing to say.
                    let _ = window.paint_svg(bounds, path, None, unit, color, cx);
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The icon after a link that leaves Rature, in a line laid out word by word, in `color`.
fn icon_word<H: Host>(ctx: &Ctx<H>, color: Hsla) -> AnyElement {
    let (side, before) = (ctx.size(ICON_WORD), ctx.size(0.2));
    match ctx.noting {
        true => (noted_icon(icons::EXTERNAL, side, color).ml(before)).into_any_element(),
        false => (icon(icons::EXTERNAL).size(side).ml(before))
            .text_color(color)
            .into_any_element(),
    }
}

/// The most characters of an address a tooltip shows; a longer one is cut in its middle.
const ADDRESS_SHOWN: usize = 64;
/// Of an address cut, the characters shown after the cut.
const ADDRESS_END: usize = 20;

/// What the tooltip over a link says, `address` where the link leads when it leaves Rature: its
/// address, only while Ctrl is held, when a click opens it.
fn address_tip(address: Option<&str>, modifiers: Modifiers) -> Option<SharedString> {
    let address = address.filter(|_| modifiers.secondary())?;
    Some(shown_address(address).into())
}

/// `address` as a tooltip shows it, as text and nothing else. What would not show as itself (a
/// control, a mark that turns the text right to left, a space of no width) is written as its
/// `%XX` bytes, so that it cannot pass for another address; longer than `ADDRESS_SHOWN`, it is
/// cut in its middle, between two characters: its start says where it leads, its end what. Only
/// the characters shown are read, an address in a file being of any length.
fn shown_address(address: &str) -> String {
    let shown = || address.chars().flat_map(escaped);
    if shown().nth(ADDRESS_SHOWN).is_none() {
        return shown().collect();
    }
    let mut end: Vec<char> = shown().rev().take(ADDRESS_END).collect();
    end.reverse();
    shown()
        .take(ADDRESS_SHOWN - ADDRESS_END - 1)
        .chain(['…'])
        .chain(end)
        .collect()
}

/// `c` as an address shows it: itself, or its `%XX` bytes when it would not show as itself.
fn escaped(c: char) -> Vec<char> {
    if !unseen(c) {
        return vec![c];
    }
    let mut bytes = [0; 4];
    c.encode_utf8(&mut bytes)
        .bytes()
        .flat_map(|byte| format!("%{byte:02X}").chars().collect::<Vec<_>>())
        .collect()
}

/// A character that does not show as itself: a control, a mark of direction, a space of no
/// width, a soft hyphen, a filler, a variation selector, a tag.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'
                | '\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// The address of the link that leaves Rature at a point of an address layer: Ctrl held, the
/// point inside the layer, and over such a link there (`under`). `under` is asked only with Ctrl
/// held inside the layer, so a move without it costs nothing.
fn address_under(
    modifiers: Modifiers,
    inside: bool,
    under: impl FnOnce() -> Option<Arc<str>>,
) -> Option<Arc<str>> {
    (modifiers.secondary() && inside).then(under).flatten()
}

/// The highest line 20 px are enough on, in whole pixels: a note's, at the default text size.
const USUAL_LINE: f32 = 26.;

/// What the tooltip of an address stays under, on the line `line`: it and its letters, or its
/// letters alone on a line of the usual height, whose last pixels are empty.
fn address_foot(line: Row) -> Pixels {
    if line.high > px(USUAL_LINE) {
        line.bottom.max(line.letters)
    } else {
        line.letters
    }
}

/// Where the tooltip of an address, `tip` its size, stands in a window of the size `room`: 20 px
/// below the pointer, or lower to be under `foot`, moved left only as far as needed. With no room
/// below, above the pointer by the height of the link's `line` at least: wherever the pointer is
/// on it, the line is clear.
fn address_place(
    pointer: Point<Pixels>,
    foot: Pixels,
    line: Pixels,
    tip: Size<Pixels>,
    room: Size<Pixels>,
) -> Point<Pixels> {
    let gap = px(20.);
    let left = pointer.x.min((room.width - tip.width).floor()).max(px(0.));
    let below = (pointer.y + gap).max(foot.ceil());
    let above = (pointer.y - line.max(gap) - tip.height).floor();
    let top = if below + tip.height > room.height && above >= px(0.) {
        above
    } else {
        below
    };
    point(left, top)
}

/// The space a page leaves under each of its blocks.
const UNDER: f32 = 16.;

/// Where the characters of a text are drawn: on its lines, and lower for those larger than their
/// line, a heading's, whose foot goes under it, unless a character of another text is there.
#[derive(Clone)]
struct Seen {
    layout: ZoomLayout,
    among: Texts,
}

impl Seen {
    fn new<H: Host>(ctx: &Ctx<H>, layout: ZoomLayout) -> Self {
        let among = ctx.texts.borrow().clone();
        Self { layout, among }
    }

    /// [`ZoomLayout::aimed`], for the character seen at `position`.
    fn aimed(&self, position: Point<Pixels>) -> Option<Point<Pixels>> {
        let at = self.layout.aimed(position)?;
        let taken = |text: &ZoomLayout| text.index_for_position(position).is_ok();
        (at == position || !self.among.borrow().iter().any(taken)).then_some(at)
    }

    /// The line of the character seen at `position`, or the nearest.
    fn row_at(&self, position: Point<Pixels>) -> Row {
        self.layout.row_at(self.aimed(position).unwrap_or(position))
    }
}

/// A box under the one of a text, taking no room, over what the foot of its letters reaches: what
/// hears the pointer there, out of the text's own box. On a page, no lower than the next block.
fn beneath<H: Host>(ctx: &Ctx<H>) -> Div {
    let size = ctx.set.get().map(|(size, _)| px(size * ctx.zoom));
    let high = size.unwrap_or_else(|| ctx.size(1.));
    div()
        .absolute()
        .left_0()
        .top(relative(1.))
        .w_full()
        .h(if ctx.page { high.min(px(UNDER)) } else { high })
}

/// The box `beneath` a text with links, `to` where the one seen at a point leads: it shows the hand
/// as the text does, and a click that follows the link does it itself, what holds the text not
/// hearing it.
fn links_beneath<H: Host>(
    ctx: &Ctx<H>,
    to: impl Fn(Point<Pixels>) -> Option<Arc<str>> + Clone + 'static,
) -> Stateful<Div> {
    let over = to.clone();
    beneath(ctx)
        .id(ctx.id("foot"))
        .child(link_layer(
            move |position| over(position).is_some(),
            ctx.plain,
        ))
        .on_click(
            ctx.cx
                .listener(move |this: &mut H, event: &ClickEvent, window, cx| {
                    let ClickEvent::Mouse(click) = event else {
                        return;
                    };
                    let Some(link) = to(click.down.position) else {
                        return;
                    };
                    let follows = this.follows(event.modifiers().secondary());
                    if follows && to(click.up.position) == Some(link.clone()) {
                        cx.stop_propagation();
                        this.follow(&link, window, cx);
                    }
                }),
        )
}

/// A layer the size of what holds it, laid over links, that shows below the pointer, while Ctrl
/// is held, the address of the link that leaves Rature `under` says it is over: what a click
/// opens then. `row` says the line of that link, which it leaves clear. As `link_layer`, it reads
/// the pointer only while Ctrl is held, is drawn again by `modifiers_changed` when Ctrl changes,
/// and draws the window again at each move with Ctrl held over such a link, to follow the pointer,
/// or off it.
/// The tooltip is drawn above the page, on its own text style: what holds the layer may be bold or
/// a heading.
fn address_layer(
    row: impl Fn(Point<Pixels>) -> Option<Row> + 'static,
    under: impl Fn(Point<Pixels>) -> Option<Arc<str>> + 'static,
    p: &Palette,
) -> impl IntoElement {
    let (ground, edge, ink) = (p.card2, p.line2, p.text);
    let under = Rc::new(under);
    let asked = under.clone();
    canvas(
        move |bounds, window, cx| {
            let modifiers = window.modifiers();
            let pointer = window.mouse_position();
            let address = address_under(modifiers, bounds.contains(&pointer), || asked(pointer))?;
            let text = address_tip(Some(&address), modifiers)?;
            let tip = || {
                div()
                    .debug_selector(|| "link-address".to_string())
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .bg(ground)
                    .border_1()
                    .border_color(edge)
                    .text_color(ink)
                    .ui_text()
                    .text_size(px(12.))
                    .font_weight(FontWeight::NORMAL)
                    .not_italic()
                    .whitespace_nowrap()
                    .child(text.clone())
            };
            // Measured first: near an edge, `anchored` alone drops the offset and covers the line.
            let size =
                tip()
                    .into_any_element()
                    .layout_as_root(AvailableSpace::min_size(), window, cx);
            // GPUI gives a line's height rounded: a pixel more is never short of it.
            let row = row(pointer);
            let line = row.map_or(window.line_height(), |row| row.tall()) + px(1.);
            let foot = row.map_or(px(0.), address_foot);
            let room = window.viewport_size();
            let mut tip = anchored()
                .snap_to_window()
                .position(address_place(pointer, foot, line, size, room))
                .child(tip())
                .into_any_element();
            // GPUI places what is deferred, and panics when it was not laid out.
            tip.layout_as_root(AvailableSpace::min_size(), window, cx);
            window.defer_draw(tip, Point::default(), layer::TOOLTIP, None);
            Some((address, pointer))
        },
        move |bounds, shown, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                // Capture: nothing in front stops it.
                if phase != DispatchPhase::Capture {
                    return;
                }
                let at = event.position;
                let address = address_under(event.modifiers, bounds.contains(&at), || under(at));
                if address.map(|address| (address, at)) != shown {
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The images a block draws, as they are read, to stand under its source while it is edited:
/// the page below does not move up when the source takes their place. An image of the web is
/// left out, its address no more than its source says. None when none is left.
pub fn kept_images<H: Host>(ctx: &Ctx<H>, block: &Block) -> Option<Div> {
    let mut images = document::block_images(block);
    images.retain(|shown| shown.file.is_some());
    (!images.is_empty()).then(|| {
        div().flex().flex_col().gap_2().children(
            images
                .into_iter()
                .map(|shown| told_image(ctx, shown.url, shown.alt, shown.file, shown.link)),
        )
    })
}

/// An image among a text, told apart from it.
fn told_image<H: Host>(
    ctx: &Ctx<H>,
    url: &str,
    alt: &str,
    file: Option<&ImageFile>,
    link: Option<&str>,
) -> AnyElement {
    let element = image(ctx, url, alt, file, link);
    match ctx.tells() {
        true => say(ctx, Said::image(url, alt, file), &[], element),
        false => element,
    }
}

/// An image of the document, as its file was found and checked when the document was read; its
/// address, as the document writes it, after its `alt` if it has one, when it is on the web, and
/// why it is not drawn when its file was not found or refused.
/// A click on the image follows with Ctrl held the link it sits in (`link`), or else the image
/// itself; without, it selects the image where the page is read. Where it is edited, a click on the
/// address, as on a link's text, edits the block, which shows what to correct.
fn image<H: Host>(
    ctx: &Ctx<H>,
    url: &str,
    alt: &str,
    file: Option<&ImageFile>,
    link: Option<&str>,
) -> AnyElement {
    let address = || {
        let name = ImageFile::named(file, url);
        match alt.is_empty() {
            true => name.to_string(),
            false => format!("[{alt}] {name}"),
        }
    };
    let (shown, drawn) = match file {
        Some(file) => match drawn_file(ctx, file) {
            Ok(element) => (centered(element), true),
            Err(why) => (broken_image(ctx, address(), why).into_any_element(), false),
        },
        None => (
            image_label(ctx, address())
                .text_color(ctx.theme.mute)
                .into_any_element(),
            false,
        ),
    };
    let host = ctx.cx.entity().downgrade();
    let link = link.unwrap_or(url).to_string();
    let noted = ctx.noting.then(|| {
        let link = link.as_str().into();
        zoom_place::noted(move |at, picture| picture.link(at, link))
    });
    // Not the block's text cursor over the picture; over its address, as over a link's text, it
    // stays.
    let layer = if drawn {
        image_layer(H::CLICK_EDITS).into_any_element()
    } else {
        link_layer(|_| true, false).into_any_element()
    };
    div()
        .id(ctx.id("image"))
        .relative()
        .child(shown)
        .child(layer)
        .children(noted)
        .on_click(move |_, _, cx| {
            host.update(cx, |this, _| {
                // Read, an image is one thing, drawn or not.
                if drawn || this.follows(false) {
                    this.image_clicked(link.clone())
                } else {
                    this.link_clicked(link.clone())
                }
            })
            .ok();
        })
        .into_any_element()
}

/// The image `file` draws, or why it was refused. GPUI is given its bytes as they were checked,
/// or an animation's frames decoded from them, never its path ([`Draw`]).
fn drawn_file<'f, H: Host>(ctx: &Ctx<H>, file: &'f ImageFile) -> Result<AnyElement, &'f str> {
    if let Some((width, height)) = file.size.filter(|_| ctx.grows) {
        return grown(ctx, file, width, height);
    }
    match &file.draw {
        Draw::Image(image) => Ok(img(image.clone()).max_w_full().into_any_element()),
        Draw::Frames(frames) if H::PLAYS => Ok(played(img(frames.clone()), frames)
            .max_w_full()
            .into_any_element()),
        Draw::Frames(frames) => Ok(ctx
            .animations
            .and_then(|play| play(frames))
            .unwrap_or_else(|| img(frames.clone()).max_w_full().into_any_element())),
        Draw::Refused(why) => Err(why),
    }
}

/// `image`, which shows `frames`, played by GPUI. It keeps the frame shown, and when it was, in the state of an image with
/// an id; one without stays on its first frame. The same frames shown twice play together.
fn played(image: Img, frames: &Arc<RenderImage>) -> Stateful<Img> {
    image.id(ElementId::NamedInteger("frames".into(), frames.id.0 as u64))
}

/// The image `file`, `width` by `height` at zoom 1, as large as the zoom makes it and no wider than
/// its room: from afar a tinted box, else an SVG drawn at the size it is seen at, any other image
/// from all its pixels.
fn grown<'f, H: Host>(
    ctx: &Ctx<H>,
    file: &'f ImageFile,
    width: f32,
    height: f32,
) -> Result<AnyElement, &'f str> {
    let ratio = width / height;
    // On a slide, what one wider than its room is shrunk to is worked out here: shrunk by the layout,
    // its width would follow its height once rounded to a pixel, short by several for a long one.
    let across = ctx.room.get().filter(|room| H::PLAYS && *room < width);
    let (width, height) = match across {
        Some(across) => (across, across / ratio),
        None => (width, height),
    };
    let room = div()
        .relative()
        .w(ctx.px(width))
        .h(ctx.px(height))
        .when(across.is_none(), |room| {
            room.max_w_full()
                .when(ratio.is_normal(), |room| room.aspect_ratio(ratio))
        });
    // Nor is it fitted again in its box, whose sides are rounded.
    let fit = match H::PLAYS {
        true => ObjectFit::Fill,
        false => ObjectFit::Contain,
    };
    let shown = match &file.draw {
        Draw::Refused(why) => return Err(why),
        _ if ctx.boxes => {
            let tint = canvas_view::image_tint(ctx.theme);
            let noted = ctx.noted(|| Mark::filled(tint, Radius::All(0.)));
            return Ok(room.bg(tint).children(noted).into_any_element());
        }
        Draw::Image(image) if image.format() == ImageFormat::Svg => {
            let mut svgs = ctx.drawn.svgs.borrow_mut();
            let sharp = svgs
                .entry(image.id())
                .or_insert_with(|| Arc::new(math::Sharp::of_image()));
            let picture = Picture {
                image: image.clone(),
                width,
                height,
                depth: 0.,
                sharp: Some(sharp.clone()),
                at: None,
            };
            return Ok(formula_element(&picture, ctx.zoom));
        }
        Draw::Image(image) => img(image.clone())
            .size_full()
            .object_fit(fit)
            .into_any_element(),
        Draw::Frames(frames) if H::PLAYS => played(img(frames.clone()).object_fit(fit), frames)
            .size_full()
            .into_any_element(),
        Draw::Frames(frames) => ctx
            .animations
            .and_then(|play| play(frames))
            .unwrap_or_else(|| img(frames.clone()).size_full().into_any_element()),
    };
    // Out of the layout: the room alone says how large it is, loaded or not.
    let filled = div().absolute().top_0().left_0().size_full().child(shown);
    Ok(room.child(filled).into_any_element())
}

/// What stands for an image not drawn, found by its text in the tests.
fn image_label<H: Host>(ctx: &Ctx<H>, label: String) -> Div {
    div()
        .debug_selector(|| format!("image-label {label}"))
        .child(ctx.words(label))
}

/// An image whose file is not drawn: its `label` in red, as a broken link is, and `why` below.
fn broken_image<H: Host>(ctx: &Ctx<H>, label: String, why: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(image_label(ctx, label).text_color(ctx.theme.fail))
        .child(
            div()
                .text_color(ctx.theme.mute)
                .text_size(ctx.size(0.8))
                .child(ctx.words(why.to_string())),
        )
}

fn centered(element: AnyElement) -> AnyElement {
    div()
        .flex()
        .justify_center()
        .child(element)
        .into_any_element()
}

/// A `source` in `lang` shown as it is written, under `error`, which says why.
fn broken<H: Host>(ctx: &Ctx<H>, lang: &str, source: &str, error: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_color(ctx.theme.fail)
                .text_size(ctx.size(0.8))
                .child(ctx.words(error.to_string())),
        )
        .child(code(ctx, lang, source))
}

/// A table's cell, `head` in its first row.
fn table_cell<H: Host>(ctx: &Ctx<H>, head: bool, cell: &[Inline]) -> AnyElement {
    let element = flow(ctx, cell).into_any_element();
    match ctx.tells() {
        true => say(ctx, Said::cell(head, cell), cell, element),
        false => element,
    }
}

fn item<H: Host>(ctx: &Ctx<H>, ordered: bool, number: usize, item: &Item) -> AnyElement {
    let tells = ctx.tells();
    let size = ctx.size(1.);
    // As `bullet` lays it out: a long number is wider than its column.
    let mut beside = ctx.em(1.4);
    if ordered && item.checked.is_none() {
        let number = format!("{number}.");
        beside = beside.max(ctx.wide(&number, &ctx.config.code_font, 0.85));
    }
    // Only what the page itself holds is ticked, never what it embeds.
    let ticks = H::TICKS && item.checked.is_some() && ctx.picks.borrow().is_some();
    let marker = noted_marker(
        size,
        ctx.theme,
        &ctx.config.code_font,
        item.checked,
        ordered,
        number,
        ctx.noting,
    );
    let at = item.at;
    let marker = match ticks {
        true => div()
            .id(ctx.id("task"))
            .cursor_pointer()
            .child(marker)
            .on_click(ctx.cx.listener(move |this: &mut H, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.ticked(at, cx);
            }))
            .test_support()
            .into_any_element(),
        false => marker,
    };
    let line = bullet(
        size,
        marker,
        ctx.inside(beside + ctx.styled(8.), || {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .when(item.checked == Some(true), |d| d.text_color(ctx.theme.mute))
                .children(item.blocks.iter().map(|b| within(ctx, b)))
        }),
    )
    .into_any_element();
    let line = match tells {
        true => {
            let host = ctx.cx.entity().downgrade();
            speaking(ctx, Said::item(item), &[], line)
                .when(ticks, |line| {
                    line.on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        host.update(cx, |this, cx| this.ticked(at, cx)).ok();
                    })
                })
                .test_support()
                .into_any_element()
        }
        false => line,
    };
    ctx.held(line, None)
}

/// A list's line: its marker in a column of its own, its text beside it. The list's editor
/// lays its lines out the same way.
pub fn bullet(size: Pixels, marker: impl IntoElement, content: impl IntoElement) -> Div {
    div()
        .flex()
        .gap_2()
        .child(
            div()
                .min_w(size * 1.4)
                .flex_none()
                .flex()
                .justify_center()
                .child(marker),
        )
        .child(div().flex_1().min_w_0().child(content))
}

/// A list item's bullet, number or task box, for text of `size`; a number in `code_font`.
pub fn marker(
    size: Pixels,
    t: &Palette,
    code_font: &str,
    checked: Option<bool>,
    ordered: bool,
    number: usize,
) -> AnyElement {
    noted_marker(size, t, code_font, checked, ordered, number, false)
}

/// The same, its box and its tick noted when `noting` ([`Ctx::noting`]).
fn noted_marker(
    size: Pixels,
    t: &Palette,
    code_font: &str,
    checked: Option<bool>,
    ordered: bool,
    number: usize,
    noting: bool,
) -> AnyElement {
    let noted = |mark: Mark| noting.then(|| noted_mark(mark));
    match (checked, ordered) {
        (Some(done), _) => div()
            .mt(size * 0.33)
            .size(size * 0.95)
            .flex()
            .items_center()
            .justify_center()
            // 4 px for text 16 px high: it follows the zoom as the box does.
            .rounded(size * 0.25)
            .border_1()
            .border_color(if done { t.ok } else { t.line2 })
            .children(noted({
                let (ground, edge) = match done {
                    true => (t.ok, t.ok),
                    false => (transparent_black(), t.line2),
                };
                let round = Radius::All(f32::from(size) * 0.25);
                Mark::filled(ground, round).lined(Line::Ring(edge))
            }))
            .when(done, |d| d.bg(t.ok))
            .when(done, |d| match noting {
                true => d.child(noted_icon(Icon::Check, size * 0.7, t.bg)),
                false => d.child(icon(Icon::Check).size(size * 0.7).text_color(t.bg)),
            })
            .into_any_element(),
        (None, true) => div()
            .text_color(t.faint)
            .font_family(SharedString::from(code_font.to_string()))
            .text_size(size * 0.85)
            .child(words(format!("{number}.")))
            .into_any_element(),
        (None, false) => div()
            .mt(size * 0.68)
            .size(size * 0.3)
            .rounded_full()
            .bg(t.faint)
            .children(noted(Mark::filled(t.faint, Radius::Round)))
            .into_any_element(),
    }
}

/// Text wrapped to the column: laid out whole, or word by word when a formula, or a text below or
/// above the line, sits in it; an image among it on a line of its own.
pub fn flow<H: Host>(ctx: &Ctx<H>, inlines: &[Inline]) -> Div {
    if inlines
        .iter()
        .any(|inline| matches!(inline, Inline::Image { .. }))
    {
        return with_images(ctx, inlines);
    }
    if inlines
        .iter()
        .all(|inline| matches!(inline, Inline::Text(_, marks) if marks.script.is_none()))
    {
        return div().child(text_flow(ctx, inlines));
    }
    word_flow(ctx, inlines)
}

/// Text with images among it. A line of `StyledText` holds no image, and an image laid out
/// as a word would wrap the text around it ragged: each image stands between the text before
/// it and the text after it, as a lone image does.
fn with_images<H: Host>(ctx: &Ctx<H>, inlines: &[Inline]) -> Div {
    let mut column = div().flex().flex_col().gap_2();
    let mut text: Vec<Inline> = Vec::new();
    for inline in inlines {
        let Inline::Image {
            url,
            alt,
            file,
            marks,
        } = inline
        else {
            text.push(inline.clone());
            continue;
        };
        column = column.children(text_between(ctx, std::mem::take(&mut text)));
        let link = marks.link.as_deref();
        let at = marks.origin.range(1);
        column = column.child(ctx.thing(at.as_ref(), || {
            told_image(ctx, url, alt, file.as_ref(), link)
        }));
    }
    column.children(text_between(ctx, text))
}

/// The text between two images, without the spaces and breaks at its ends that only kept it
/// from them; none when nothing else is left.
fn text_between<H: Host>(ctx: &Ctx<H>, mut text: Vec<Inline>) -> Option<Div> {
    let blank = |inline: &Inline| matches!(inline, Inline::Text(t, _) if t.trim().is_empty());
    while text.first().is_some_and(blank) {
        text.remove(0);
    }
    while text.last().is_some_and(blank) {
        text.pop();
    }
    if let Some(Inline::Text(first, marks)) = text.first_mut() {
        let kept = first.trim_start().to_string();
        marks.origin = marks.origin.skip(first.len() - kept.len());
        *first = kept;
    }
    if let Some(Inline::Text(last, _)) = text.last_mut() {
        *last = last.trim_end().to_string();
    }
    (!text.is_empty()).then(|| flow(ctx, &text))
}

/// Text with no formula in it, laid out whole as the block's editor lays it out: clicked to
/// edit, it keeps its width to the pixel.
fn text_flow<H: Host>(ctx: &Ctx<H>, inlines: &[Inline]) -> AnyElement {
    let t = ctx.theme;
    let (text, pieces, rooms) = laid_out(inlines);
    let mut each = vec![HighlightStyle::default(); text.len()];
    for (range, marks) in &pieces {
        each[range.clone()].fill(highlight_of(marks, t, ctx.link));
    }
    let families = families(&pieces, ctx.config, ctx.cx.text_system());
    let links = link_ranges(&pieces, &rooms);
    if let Some(query) = ctx.query.filter(|q| !q.is_empty()) {
        let lower = text.to_lowercase();
        // Lowercasing can move bytes: the hits are only marked when it did not.
        if lower.len() == text.len() {
            for (at, _) in lower.match_indices(query) {
                for style in &mut each[at..at + query.len()] {
                    style.background_color = Some(t.wait.opacity(0.35));
                }
            }
        }
    }
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for (ix, style) in each.into_iter().enumerate() {
        match highlights.last_mut() {
            Some((range, last)) if *last == style || !text.is_char_boundary(ix) => {
                range.end = ix + 1
            }
            _ => highlights.push((ix..ix + 1, style)),
        }
    }
    let styled = ZoomText::new(text)
        .among(ctx.texts.borrow().clone())
        .across(ctx.room.get())
        .with_highlights(highlights)
        .with_font_family_overrides(families);
    let over = ctx.over_words(styled.layout(), || {
        let pieces = pieces.iter();
        let placed = pieces.map(|(range, marks)| (range.clone(), marks.origin.clone()));
        placed.collect()
    });
    if links.is_empty() {
        let Some(over) = over else {
            return styled.into_any_element();
        };
        let text = div().relative().child(styled);
        return text.child(over).into_any_element();
    }
    let styled = match ctx.noting {
        true => styled.linked(Links {
            links: links.clone(),
            rooms: rooms.iter().map(|(room, _)| room.clone()).collect(),
            color: ctx.link,
        }),
        false => styled,
    };
    let host = ctx.cx.entity().downgrade();
    let mut ranges = Vec::with_capacity(links.len());
    let mut targets = Vec::with_capacity(links.len());
    let mut addresses = Vec::with_capacity(links.len());
    for (range, link, external) in links {
        ranges.push(range);
        addresses.push(external.then(|| link.clone()));
        targets.push(link);
    }
    let rooms: Vec<Range<usize>> = rooms.into_iter().map(|(room, _)| room).collect();
    let drawn = (!rooms.is_empty()).then(|| icons_layer(styled.layout().clone(), rooms, ctx.link));
    let seen = Seen::new(ctx, styled.layout().clone());
    let row = {
        let seen = seen.clone();
        move |position| Some(seen.row_at(position))
    };
    // Not `InteractiveText`: it shows the hand over its links whatever the modifiers.
    let link_at = move |ranges: &[Range<usize>], position| {
        let ix = seen.layout.index_for_position(seen.aimed(position)?).ok()?;
        link_under(ranges, ix)
    };
    let on_link = {
        let (ranges, link_at) = (ranges.clone(), link_at.clone());
        move |position| link_at(&ranges[..], position).is_some()
    };
    let leaves = addresses.iter().any(Option::is_some);
    let address = {
        let (ranges, link_at) = (ranges.clone(), link_at.clone());
        move |position| addresses[link_at(&ranges[..], position)?].clone()
    };
    let to = {
        let (ranges, link_at, targets) = (ranges.clone(), link_at.clone(), targets.clone());
        move |position| Some(targets[link_at(&ranges[..], position)?].clone())
    };
    let foot = leaves.then(|| beneath(ctx).child(address_layer(row.clone(), address.clone(), t)));
    div()
        .id(ctx.id("text"))
        .relative()
        .child(styled)
        .children(over)
        .children(drawn)
        .child(link_layer(on_link, ctx.plain))
        .when(leaves, |d| d.child(address_layer(row, address, t)))
        .child(links_beneath(ctx, to))
        .children(foot)
        .on_click(move |event, _, cx| {
            // Pressed and released on the same link, as a link's click is.
            let ClickEvent::Mouse(click) = event else {
                return;
            };
            let Some(ix) = link_at(&ranges[..], click.down.position) else {
                return;
            };
            if link_at(&ranges[..], click.up.position) != Some(ix) {
                return;
            }
            // The block's own click follows this, or edits the block.
            let link = targets[ix].to_string();
            host.update(cx, |this, _| this.link_clicked(link)).ok();
        })
        .into_any_element()
}

/// How a piece of text is drawn for its `marks`, its family aside ([`family_of`]).
fn highlight_of(marks: &Marks, t: &Palette, link: Hsla) -> HighlightStyle {
    HighlightStyle {
        font_weight: marks.strong.then_some(FontWeight::BOLD),
        font_style: marks.emphasis.then_some(FontStyle::Italic),
        strikethrough: marks.strike.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
        color: marks
            .link
            .as_ref()
            .map(|_| if marks.broken { t.fail } else { link }),
        underline: (marks.underline || marks.link.is_some()).then_some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        background_color: match (marks.code, marks.highlight) {
            (true, _) => Some(t.card2),
            (false, true) => Some(t.wait.opacity(HIGHLIGHT)),
            (false, false) => None,
        },
        ..Default::default()
    }
}

/// The font of a piece of text, when it is not simply the page's: the code's, and what an italic
/// is drawn in, a slanted face at hand whatever the font chosen ([`fonts::italic_family`]).
fn family_of(marks: &Marks, config: &Config, text: &TextSystem) -> Option<SharedString> {
    let own = match (marks.code, marks.emphasis) {
        (false, false) => return None,
        (true, _) => &config.code_font,
        (false, true) => &config.font,
    };
    let own = SharedString::from(own.clone());
    Some(match marks.emphasis {
        true => fonts::italic_family(&own, marks.code, text),
        false => own,
    })
}

/// The ranges of a laid out text drawn in a font of their own. Those of one font that touch are
/// one: a run of text takes a font only from a range that holds it whole.
fn families(
    pieces: &[(Range<usize>, &Marks)],
    config: &Config,
    text: &TextSystem,
) -> Vec<(Range<usize>, SharedString)> {
    let mut families: Vec<(Range<usize>, SharedString)> = Vec::new();
    for (range, marks) in pieces {
        let Some(family) = family_of(marks, config, text) else {
            continue;
        };
        match families.last_mut() {
            Some((last, name)) if last.end == range.start && *name == family => {
                last.end = range.end;
            }
            _ => families.push((range.clone(), family)),
        }
    }
    families
}

/// The pieces of a laid out text, by the range each takes in it, with their marks.
type Pieces<'a> = Vec<(Range<usize>, &'a Marks)>;
/// The rooms left in a laid out text for the icons after links, with the link each follows.
type Rooms = Vec<(Range<usize>, Arc<str>)>;

/// The text of a paragraph without formulas, as it is laid out, and the range each of its
/// pieces takes in it, with their marks; after each link that leaves Rature, the room of its
/// icon (`ICON_ROOM`), with the link.
fn laid_out(inlines: &[Inline]) -> (String, Pieces<'_>, Rooms) {
    let texts: Vec<(&str, &Marks)> = inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Text(piece, marks) => Some((piece.as_str(), marks)),
            _ => None,
        })
        .collect();
    let mut text = String::new();
    let mut pieces = Vec::new();
    let mut rooms = Vec::new();
    for (ix, &(piece, marks)) in texts.iter().enumerate() {
        let start = text.len();
        if piece == "\n" {
            text.push('\n');
        } else {
            text.push_str(&piece.replace('\n', " "));
        }
        pieces.push((start..text.len(), marks));
        if let Some(link) = icon_after(marks, texts.get(ix + 1).map(|&(_, next)| next)) {
            let start = text.len();
            text.push_str(ICON_ROOM);
            rooms.push((start..text.len(), link.clone()));
        }
    }
    (text, pieces, rooms)
}

/// The ranges of a laid out text a click follows a link from: each piece of a link's text, and
/// the room of its icon. Each with where it leads, and whether that leaves Rature.
fn link_ranges(
    pieces: &[(Range<usize>, &Marks)],
    icons: &[(Range<usize>, Arc<str>)],
) -> Vec<(Range<usize>, Arc<str>, bool)> {
    let text = pieces.iter().filter_map(|(range, marks)| {
        let link = marks.link.as_ref()?;
        let external = !marks.broken && document::external(link);
        Some((range.clone(), link.clone(), external))
    });
    let rooms = icons
        .iter()
        .map(|(room, link)| (room.clone(), link.clone(), true));
    text.chain(rooms).collect()
}

/// The ranges of a paragraph's text, as `text_flow` lays it out, a click follows a link from.
#[cfg(test)]
pub(crate) fn link_ranges_of(inlines: &[Inline]) -> Vec<Range<usize>> {
    let (_, pieces, rooms) = laid_out(inlines);
    let links = link_ranges(&pieces, &rooms);
    links.into_iter().map(|(range, _, _)| range).collect()
}

/// Which of `links`, ranges of a laid out text, the character at `ix` falls in.
pub(crate) fn link_under(links: &[Range<usize>], ix: usize) -> Option<usize> {
    links.iter().position(|range| range.contains(&ix))
}

/// Text with formulas: laid out word by word, a formula kept on the line of what follows it.
fn word_flow<H: Host>(ctx: &Ctx<H>, inlines: &[Inline]) -> Div {
    let mut row: Vec<Piece> = Vec::new();
    // The page's line, as set around it: in or out of a `Scaled`, the same px.
    let (size, line) = match ctx.set.get() {
        Some((size, line)) => (size * ctx.zoom, line * ctx.zoom),
        None => (f32::from(ctx.size(1.)), f32::from(ctx.line_height(LINE))),
    };
    let below = formula_drop(size, line);
    // The zoom a formula is drawn at, and how wide, in the canvas's pixels: no wider than its room,
    // less what is `beside` it.
    let fitted = |picture: &Picture, beside: f32| {
        let wide = picture.width * formula_zoom(1., ctx.set.get());
        let fit = formula_fit(wide, ctx.room.get(), beside);
        (ctx.formula_zoom() * fit, wide * fit)
    };
    // The row lines its pieces up by their bottom edge (margins aside), the text's `below` under its
    // baseline. So a formula stands in a box that ends there too, at least as high as a line of text:
    // nothing else gives a line its height when the formula is alone on it. What of the formula goes
    // under the box is the line's to make room for (`Piece::under`).
    let boxed = |picture: &Picture, zoom: f32| {
        let up = (picture.height - picture.depth) * zoom;
        let high = up.max(line - below);
        // Not a flex box, whose baseline would be its formula's foot: the row takes its own.
        let drawn = div().h(px(high + below)).child(
            div()
                .relative()
                .top(px(high - up))
                .child(formula_element(picture, zoom))
                .children(ctx.over_thing(picture.at.as_ref())),
        );
        (drawn, (picture.depth * zoom - below).max(0.))
    };
    // A formula with nothing drawn against it.
    let alone = |picture: &Picture| {
        let (zoom, wide) = fitted(picture, 0.);
        let (drawn, under) = boxed(picture, zoom);
        Piece::new(drawn.into_any_element(), None, wide).reaching(under)
    };
    // A formula waits for what follows: punctuation right after it stays on its line.
    let mut formula: Option<&Picture> = None;
    for (ix, inline) in inlines.iter().enumerate() {
        let next = match inlines.get(ix + 1) {
            Some(Inline::Text(_, marks)) => Some(marks),
            _ => None,
        };
        match inline {
            Inline::Math(picture) => row.extend(formula.replace(picture).map(alone)),
            // Laid out by `with_images`, never here.
            Inline::Image { .. } => {}
            Inline::Text(text, _) if text == "\n" => {
                row.extend(formula.take().map(alone));
                row.push(Piece::end());
            }
            // A code span is one piece: split, its background would show a gap per word.
            Inline::Text(text, marks) if marks.code => {
                let icon = icon_after(marks, next).is_some();
                row.extend(formula.take().map(alone));
                row.push(word(ctx, text, (marks, 0), Change::Same, icon));
            }
            Inline::Text(text, marks) => {
                let ends = icon_after(marks, next).is_some();
                let mut pieces = text.split_inclusive(char::is_whitespace).peekable();
                let mut at = 0;
                while let Some(written) = pieces.next() {
                    let icon = ends && pieces.peek().is_none();
                    let shown = written.replace('\n', " ");
                    let piece = word(ctx, &shown, (marks, at), Change::Same, icon);
                    at += written.len();
                    match formula.take() {
                        Some(picture) if !text.starts_with(char::is_whitespace) => {
                            let family = family_of(marks, ctx.config, ctx.cx.text_system());
                            let family = family.as_deref().unwrap_or(&ctx.config.font);
                            let set = ctx.set.get().map(|(size, _)| size / ctx.config.font_size);
                            let scale = ctx.heading.get().or(set).unwrap_or(1.);
                            let beside = ctx.wide(written.trim_end(), family, scale);
                            let (zoom, wide) = fitted(picture, piece.more + beside);
                            let down = picture.depth * zoom;
                            let up = picture.height * zoom - down;
                            let (drawn, under) = match up <= line - below && down <= below {
                                // No higher than the text: the word gives the line its height.
                                true => {
                                    let moved = div().relative().top(px(down - below));
                                    let over = ctx.over_thing(picture.at.as_ref());
                                    let drawn = moved.child(formula_element(picture, zoom));
                                    (drawn.children(over), 0.)
                                }
                                false => boxed(picture, zoom),
                            };
                            let both = div().flex().items_baseline().child(drawn);
                            let both = both.child(piece.element).into_any_element();
                            let both = Piece::new(both, piece.words, piece.more + wide);
                            row.push(both.reaching(under));
                        }
                        f => {
                            row.extend(f.map(alone));
                            row.push(piece);
                        }
                    }
                }
            }
        }
    }
    row.extend(formula.map(alone));
    in_lines(ctx, row)
}

/// The pieces of a text, side by side in lines as wide as their room.
fn in_lines<H: Host>(ctx: &Ctx<H>, pieces: Vec<Piece>) -> Div {
    match ctx.room.get().filter(|_| !ctx.page) {
        Some(room) => div().child(ZoomWords::new(pieces, room)),
        None => div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .children(pieces.into_iter().map(|piece| {
                match piece.under > 0. {
                    true => div()
                        .mb(px(piece.under))
                        .child(piece.element)
                        .into_any_element(),
                    false => piece.element,
                }
            })),
    }
}

/// How far under the text's baseline its line box ends, for text `size` px high on a line
/// `line` px high: Noto Sans has an ascent of 1.069 em and a descent of 0.293 em, and the line's
/// leading is split above and below.
fn formula_drop(size: f32, line: f32) -> f32 {
    (line - 1.362 * size) / 2. + 0.293 * size
}

/// The zoom formulas are drawn at in a text `set` in a size of its own: they are made for one of
/// 16 px.
fn formula_zoom(zoom: f32, set: Option<(f32, f32)>) -> f32 {
    zoom * set.map_or(1., |(size, _)| size / 16.)
}

/// What a formula `wide` is scaled by to fit in `room`, when that is known, with what follows it on
/// its line, `beside` wide: 1 when it fits by itself. A long word after it never takes it more than
/// half of the room.
fn formula_fit(wide: f32, room: Option<f32>, beside: f32) -> f32 {
    match room {
        Some(room) if wide > room => (room - beside).max(room / 2.) / wide,
        _ => 1.,
    }
}

/// The words of a paragraph or a heading that changed, the old ones struck.
pub fn changed_words<H: Host>(ctx: &Ctx<H>, words: &[Word]) -> Div {
    let pieces = words.iter().enumerate().map(|(ix, w)| {
        let next = next_word(words, ix).map(|next| &next.marks);
        let icon = icon_after(&w.marks, next).is_some();
        word(ctx, &w.text, (&w.marks, 0), w.change, icon)
    });
    in_lines(ctx, pieces.collect())
}

/// A word, with its marks and where it starts in the text they are of; `icon` when it ends a link
/// that leaves Rature: the icon follows it, and never goes to the next line without it.
fn word<H: Host>(
    ctx: &Ctx<H>,
    text: &str,
    (marks, start): (&Marks, usize),
    change: Change,
    icon: bool,
) -> Piece {
    let t = ctx.theme;
    let external = |link: &Arc<str>| !marks.broken && document::external(link);
    let mut written = words(text.to_string()).among(ctx.texts.borrow().clone());
    if let (true, Some(link)) = (ctx.noting, &marks.link) {
        written = written.linked(Links {
            links: vec![(0..text.len(), link.clone(), external(link))],
            ..Links::default()
        });
    }
    let line = written.layout().clone();
    // A word deleted is no more in the file.
    let origin = match change {
        Change::Deleted => Origin::default(),
        Change::Same | Change::Inserted => marks.origin.skip(start),
    };
    let over = ctx.over_words(&line, || vec![(0..text.len(), origin)]);
    let layout = Some(line.clone());
    let seen = Seen::new(ctx, line.clone());
    let foot = marks.link.clone().map(|link| {
        let seen = seen.clone();
        links_beneath(ctx, move |position| {
            seen.aimed(position).map(|_| link.clone())
        })
    });
    // The spaces around code.
    let more = if marks.code { 2. * 4. } else { 0. };
    let hit = ctx
        .query
        .is_some_and(|q| !q.is_empty() && text.to_lowercase().contains(q));
    let family = family_of(marks, ctx.config, ctx.cx.text_system());
    // The last of the grounds given below, which covers the others.
    let ground = match (hit, change) {
        (true, _) => Some(t.wait.opacity(0.35)),
        (_, Change::Deleted) => Some(t.fail.opacity(0.2)),
        (_, Change::Inserted) => Some(t.ok.opacity(0.25)),
        (_, Change::Same) if marks.code => Some(t.card),
        (_, Change::Same) => marks.highlight.then(|| t.wait.opacity(HIGHLIGHT)),
    };
    let round = Radius::All(if marks.code { SM } else { 0. });
    let noted = ground.and_then(|ground| ctx.noted(|| Mark::filled(ground, round)));
    let element = div()
        .flex_none()
        .whitespace_nowrap()
        .when(marks.strong, |d| d.font_weight(FontWeight::BOLD))
        .when(marks.emphasis, |d| d.italic())
        .when(marks.strike, |d| d.line_through())
        .when(marks.sup, |d| d.text_size(ctx.size(0.7)))
        .when_some(family, |d, family| d.font_family(family))
        .when(marks.underline, |d| d.underline())
        .when(marks.highlight, |d| d.bg(t.wait.opacity(HIGHLIGHT)))
        .when(marks.code, |d| {
            d.text_size(ctx.size(0.875)).bg(t.card).rounded_sm().px_1()
        })
        .when_some(marks.script, |d, script| {
            let down = match script {
                Script::Sub => 0.25,
                Script::Sup => -0.25,
            };
            d.relative().top(ctx.size(down)).text_size(ctx.size(0.7))
        })
        .when(marks.link.is_some(), |d| {
            d.text_color(if marks.broken { t.fail } else { ctx.link })
                .underline()
                .relative()
                .child(link_layer(|_| true, ctx.plain))
        })
        .when(change == Change::Inserted, |d| d.bg(t.ok.opacity(0.25)))
        .when(change == Change::Deleted, |d| {
            d.bg(t.fail.opacity(0.2)).line_through().text_color(t.mute)
        })
        .when(hit, |d| d.bg(t.wait.opacity(0.35)))
        .children(noted)
        .child(written)
        .when_some(over, |d, over| d.relative().child(over))
        .children(foot);
    let shown = match &marks.link {
        Some(link) => {
            let link = link.clone();
            element
                .id(ctx.id("link"))
                .on_click(
                    ctx.cx
                        .listener(move |this: &mut H, event: &ClickEvent, window, cx| {
                            // Else the click is the block's, as anywhere else in it.
                            if !this.follows(event.modifiers().secondary()) {
                                return;
                            }
                            cx.stop_propagation();
                            this.follow(&link, window, cx)
                        }),
                )
                .into_any_element()
        }
        None => element.into_any_element(),
    };
    let Some(address) = marks.link.clone().filter(external) else {
        return Piece::new(shown, layout, more);
    };
    // Beside the word, not in it: the word's underline and strike would reach the icon and the
    // tooltip.
    let color = if change == Change::Deleted {
        t.mute
    } else {
        ctx.link
    };
    let foot = {
        let (seen, row, address) = (seen.clone(), seen, address.clone());
        beneath(ctx).child(address_layer(
            move |position| Some(row.row_at(position)),
            move |position| seen.aimed(position).map(|_| address.clone()),
            t,
        ))
    };
    let element = div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .child(shown)
        .when(icon, |d| d.child(icon_word(ctx, color)))
        .child(address_layer(
            move |position| Some(line.row_at(position)),
            move |_| Some(address.clone()),
            t,
        ))
        .child(foot)
        .into_any_element();
    // The icon and the space before it, as `icon_word` has them.
    let icon = if icon { ctx.em(ICON_WORD + 0.2) } else { 0. };
    Piece::new(element, layout, more + icon)
}

/// A file of code, told as a block of it is; under `why` its text is shown, when it is not drawn
/// as its kind is, which is told in place of its language.
pub fn code_file<H: Host>(ctx: &Ctx<H>, lang: &str, text: &str, why: Option<&str>) -> AnyElement {
    let element = match why {
        Some(why) => broken(ctx, lang, text, why).into_any_element(),
        None => code(ctx, lang, text).into_any_element(),
    };
    match ctx.tells() {
        true => say(ctx, Said::code(why.unwrap_or(lang), text), &[], element),
        false => element,
    }
}

/// How round `rounded_sm` and `rounded_md` are, in pixels at zoom 1.
const SM: f32 = 4.;
const MD: f32 = 6.;

/// What the picture of a card holds of its blocks ([`redrawn`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Redrawn {
    /// All that they draw.
    pub whole: bool,
    /// An image among them, which is a box from afar alone.
    pub images: bool,
}

/// What of `blocks` is noted by a [`Ctx`] that is `noting`, or is text: from afar, a card noted
/// whole is painted again without its layout. A section that folds is not, which hears the
/// pointer; nor a note or a canvas embedded, which no card draws.
pub fn redrawn(blocks: &[Block]) -> Redrawn {
    let mut images = false;
    let whole = is_noted(blocks, &mut images);
    Redrawn { whole, images }
}

fn is_noted(blocks: &[Block], images: &mut bool) -> bool {
    blocks.iter().all(|block| match block {
        Block::Heading(_, inlines) | Block::Paragraph(inlines) => are_noted(inlines, images),
        Block::Table(rows) => rows.iter().flatten().all(|cell| are_noted(cell, images)),
        Block::List { items, .. } => items.iter().all(|item| is_noted(&item.blocks, images)),
        Block::Quote(blocks) | Block::Alert(_, blocks) | Block::Footnote { blocks, .. } => {
            is_noted(blocks, images)
        }
        Block::Image { file, .. } => is_boxed(file.as_ref(), images),
        Block::Embed(embed) => match &embed.shown {
            Embedded::Image(file) => is_boxed(Some(file), images),
            Embedded::Unread | Embedded::Broken(_) => true,
            Embedded::Note { .. } | Embedded::Canvas { .. } => false,
        },
        Block::Code { .. }
        | Block::Picture(_)
        | Block::Diagram(..)
        | Block::Broken { .. }
        | Block::FrontMatter(_)
        | Block::Rule => true,
        Block::Details { .. } => false,
    })
}

fn are_noted(inlines: &[Inline], images: &mut bool) -> bool {
    inlines.iter().all(|inline| match inline {
        Inline::Text(..) | Inline::Math(_) => true,
        Inline::Image { file, .. } => is_boxed(file.as_ref(), images),
    })
}

/// Whether an image is noted: from afar, its box, or why it is not drawn.
fn is_boxed(file: Option<&ImageFile>, images: &mut bool) -> bool {
    *images = true;
    file.is_none_or(|file| file.size.is_some() || matches!(file.draw, Draw::Refused(_)))
}

/// The picture of a card's body, `laid` large, whose corner is at `corner` in the window: painted
/// at the zoom of `ctx`, its links followed as they are where the body is laid out.
pub fn pictured<H: Host>(
    ctx: &Ctx<H>,
    picture: Rc<zoom_picture::Picture>,
    corner: impl Fn() -> Point<Pixels> + Clone + 'static,
    laid: Size<Pixels>,
) -> AnyElement {
    let zoom = ctx.zoom;
    let (shown, at) = (picture.clone(), corner.clone());
    let painted = canvas(
        |_, _, _| {},
        move |_, _, window, cx| shown.paint(at(), zoom, window, cx),
    )
    .w(laid.width)
    .h(laid.height);
    if !picture.has_links() {
        return painted.into_any_element();
    }
    let from = corner.clone();
    let link_at = {
        let picture = picture.clone();
        move |position: Point<Pixels>| {
            let from = position - corner();
            picture.link_at(point(from.x / zoom, from.y / zoom))
        }
    };
    let row = {
        let (picture, link_at) = (picture.clone(), link_at.clone());
        move |position: Point<Pixels>| {
            let top = from().y;
            let (ix, at) = link_at(position)?;
            let row = picture.row_at(ix, at)?;
            Some(Row {
                high: row.high * zoom,
                bottom: top + row.bottom * zoom,
                letters: top + row.letters * zoom,
            })
        }
    };
    let over = {
        let link_at = link_at.clone();
        move |position| link_at(position).is_some()
    };
    let address = {
        let (picture, link_at) = (picture.clone(), link_at.clone());
        move |position| {
            let (to, leaves) = picture.link(link_at(position)?.0)?;
            leaves.then(|| to.clone())
        }
    };
    let host = ctx.cx.entity().downgrade();
    div()
        .id("picture")
        .relative()
        .child(painted)
        .child(link_layer(over, false))
        .when(picture.leaves(), |d| {
            d.child(address_layer(row, address, ctx.theme))
        })
        .on_click(move |event, _, cx| {
            // As the click on a text's links: the card's own follows it, with Ctrl held.
            let ClickEvent::Mouse(click) = event else {
                return;
            };
            let link_at = |position| link_at(position).map(|(ix, _)| ix);
            let Some(ix) = link_at(click.down.position) else {
                return;
            };
            if link_at(click.up.position) != Some(ix) {
                return;
            }
            if let Some((to, _)) = picture.link(ix) {
                let link = to.to_string();
                host.update(cx, |this, _| this.link_clicked(link)).ok();
            }
        })
        .into_any_element()
}

fn code<H: Host>(ctx: &Ctx<H>, lang: &str, text: &str) -> Div {
    let t = ctx.theme;
    let lines = ctx
        .drawn
        .highlights
        .get(&(lang.to_string(), text.to_string()))
        .and_then(|slot| slot.shown())
        .and_then(|lines| lines.clone());
    let group: SharedString = format!("code-{}", ctx.ids.get()).into();
    let copied = text.to_string();
    div()
        .group(group.clone())
        .relative()
        .map(|d| match ctx.follows() {
            true => d.child(zoom_place::outlined(t.card, None, ctx.px(MD))),
            false => d.bg(t.card).rounded_md(),
        })
        .children(ctx.noted(|| Mark::filled(t.card, Radius::All(MD))))
        .children((ctx.noting).then(|| zoom_place::noted(|at, picture| picture.open(at))))
        .child(
            div()
                .id(ctx.id("code"))
                .overflow_x_scroll()
                .p_4()
                .font_family(ctx.config.code_font.clone())
                .text_size(ctx.size(0.875))
                .line_height(ctx.line_height(1.45))
                .flex()
                .flex_col()
                .children(text.lines().enumerate().map(|(ix, line)| {
                    let spans = lines.as_ref().and_then(|lines| lines.get(ix));
                    let line = code_line(ctx, ix, line, spans.map(Vec::as_slice));
                    match ctx.follows() {
                        true => ctx.held(line, None),
                        false => line,
                    }
                })),
        )
        .children((ctx.noting).then(|| zoom_place::noted(|_, picture| picture.close())))
        .child(
            div()
                .id(ctx.id("copy"))
                .absolute()
                .top_2()
                .right_2()
                .px_2()
                .rounded_sm()
                .bg(t.bg)
                .text_size(ctx.size(0.75))
                .text_color(t.mute)
                .cursor_pointer()
                .opacity(0.)
                .group_hover(group, |s| s.opacity(1.))
                .child(words("Copy").unseen())
                .on_click(ctx.cx.listener(move |this: &mut H, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.copy(copied.clone(), "Code copied", cx)
                })),
        )
}

/// The line `ix` of a code block.
fn code_line<H: Host>(
    ctx: &Ctx<H>,
    ix: usize,
    line: &str,
    spans: Option<&[crate::highlight::Span]>,
) -> AnyElement {
    let hit = ctx
        .query
        .is_some_and(|q| !q.is_empty() && line.to_lowercase().contains(q));
    let text: SharedString = if line.is_empty() {
        " ".into()
    } else {
        line.to_string().into()
    };
    let styled = match spans {
        Some(spans) => ZoomText::new(text).with_highlights(
            spans.iter().filter(|s| s.range.end <= line.len()).map(|s| {
                (
                    s.range.clone(),
                    HighlightStyle {
                        color: Some(s.color.into()),
                        font_weight: s.bold.then_some(FontWeight::BOLD),
                        font_style: s.italic.then_some(FontStyle::Italic),
                        ..Default::default()
                    },
                )
            }),
        ),
        None => ZoomText::new(text),
    };
    div()
        .whitespace_nowrap()
        .when(hit, |d| {
            let found = ctx.theme.wait.opacity(0.2);
            d.bg(found)
                .children(ctx.noted(|| Mark::filled(found, Radius::All(0.))))
        })
        .child(styled.nth(ix))
        .into_any_element()
}

/// A table: its first row the header, the others under it, no cell narrower than `cell`, each row
/// finished by `dress`; its lines noted when `noting` ([`Ctx::noting`]). `outline` is drawn over the
/// rows in place of the table's own border, when they are held where they are exactly.
pub fn grid(
    id: ElementId,
    t: &Palette,
    cell: Pixels,
    rows: Vec<Vec<AnyElement>>,
    dress: impl Fn(Div) -> AnyElement,
    noting: bool,
    outline: Option<AnyElement>,
) -> Stateful<Div> {
    let line = match outline {
        Some(_) => transparent_black(),
        None => t.line,
    };
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let noted = |mark: Mark| noting.then(|| noted_mark(mark));
    let clear = Mark::filled(transparent_black(), Radius::All(0.));
    let opened = noting.then(|| zoom_place::noted(|at, picture| picture.open(at)));
    let closed = noting.then(|| zoom_place::noted(|_, picture| picture.close()));
    let table = div().id(id).overflow_x_scroll().children(opened).child(
        div()
            .min_w_full()
            .flex()
            .flex_col()
            .relative()
            .border_1()
            .border_color(line)
            .rounded_md()
            .children(noted(
                Mark::filled(transparent_black(), Radius::All(MD)).lined(Line::Ring(t.line)),
            ))
            .children(rows.into_iter().enumerate().map(|(ix, row)| {
                let mut cells = row;
                cells.resize_with(columns, || div().into_any_element());
                let row = div()
                    .flex()
                    .when(ix == 0, |row| row.bg(t.card).font_weight(FontWeight::BOLD))
                    .when(ix > 0, |row| row.border_t_1().border_color(t.line))
                    .children(noted(match ix {
                        0 => Mark::filled(t.card, Radius::All(0.)),
                        _ => clear.lined(Line::Over(t.line)),
                    }))
                    .children(
                        cells
                            .into_iter()
                            .map(|inner| div().flex_1().min_w(cell).px_3().py_1().child(inner)),
                    );
                dress(row)
            }))
            .children(outline),
    );
    table.children(closed)
}

/// The width of a CSV column `chars` characters wide, at the page's zoom. Its characters are
/// counted, not measured: no cell is laid out to size its column.
pub fn sheet_column(font_size: f32, zoom: f32, chars: usize) -> Pixels {
    px((font_size * CHAR * chars as f32 + 2. * CELL_PAD) * zoom)
}

/// How high a row of a CSV file is ([`sheet_row`]), at the page's zoom: its line, the room above
/// and under it, and the rule under it.
pub fn sheet_row_height<H: Host>(ctx: &Ctx<H>) -> Pixels {
    line_height(LINE, ctx.config.font_size, ctx.zoom) + px(9.)
}

/// Row `ix` of a CSV file, its first the head: one line, its cells as wide as `widths` and cut to
/// them, so that every row is as high and only those shown are built. A numeric column is
/// aligned right. A cell cut is read whole by hovering it; a click selects a cell, `selected`,
/// which the line under the table shows whole.
pub fn sheet_row(
    ctx: &Ctx<crate::reader::Reader>,
    sheet: &Sheet,
    ix: usize,
    widths: &[Pixels],
    selected: Option<(usize, usize)>,
) -> AnyElement {
    let t = ctx.theme;
    let row = sheet.rows.get(ix).map_or(&[][..], Vec::as_slice);
    let cells = widths.iter().enumerate().map(|(column, width)| {
        let cell = row.get(column).map_or("", String::as_str);
        let hit = ctx
            .query
            .is_some_and(|q| !q.is_empty() && cell.to_lowercase().contains(q));
        let numeric = sheet.numeric.get(column).copied().unwrap_or(false);
        let cut = sheet
            .widths
            .get(column)
            .is_some_and(|chars| delimited::is_cut(cell, *chars));
        let tip = cut.then(|| CellTip::new(ctx, cell));
        div()
            .id(ElementId::NamedInteger("cell".into(), column as u64))
            .flex_none()
            .w(*width)
            .px(ctx.px(CELL_PAD))
            .py_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .when(numeric, |d| d.text_right())
            .when(hit, |d| d.bg(t.wait.opacity(0.35)))
            .when(selected == Some((ix, column)), |d| d.bg(t.sel))
            .on_click(
                ctx.cx
                    .listener(move |this, _: &ClickEvent, _, cx| this.select_cell(ix, column, cx)),
            )
            .when_some(tip, |d, tip| {
                d.tooltip(move |_, cx| cx.new(|_| tip.clone()).into())
            })
            .child(one_line(cell))
    });
    div()
        .id(ElementId::NamedInteger("row".into(), ix as u64))
        .flex()
        .border_x_1()
        .border_b_1()
        .border_color(t.line)
        .when(ix == 0, |row| {
            row.border_t_1()
                .rounded_t_md()
                .bg(t.card)
                .font_weight(FontWeight::BOLD)
        })
        .when(ix + 1 == sheet.rows.len(), |row| row.rounded_b_md())
        .children(cells)
        .into_any_element()
}

/// The line under a CSV file's table: its rows, columns and separator, and the cell selected,
/// whole, with where it stands.
pub fn sheet_footer<H: Host>(
    ctx: &Ctx<H>,
    sheet: &Sheet,
    selected: Option<(usize, usize)>,
) -> AnyElement {
    let t = ctx.theme;
    let cell =
        selected.and_then(|(row, column)| Some((row, column, sheet.rows.get(row)?.get(column)?)));
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .pt_2()
        .pb_3()
        .text_size(ctx.size(0.8))
        .text_color(t.mute)
        .child(sheet.summary())
        .when_some(cell, |d, (row, column, text)| {
            let head = sheet
                .rows
                .first()
                .and_then(|head| head.get(column))
                .map(String::as_str)
                .filter(|head| !head.trim().is_empty())
                .map_or_else(|| format!("Column {}", column + 1), one_line);
            let place = if row == 0 {
                format!("{head}, the head")
            } else {
                format!("{head}, row {row}")
            };
            d.child(
                div()
                    .id("cell-whole")
                    .max_h(ctx.px(160.))
                    .overflow_y_scroll()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(t.line)
                    .bg(t.card)
                    .child(place)
                    .child(
                        div()
                            .text_color(t.text)
                            .text_size(ctx.size(0.875))
                            .child(lines(text)),
                    ),
            )
        })
        .into_any_element()
}

/// A CSV cell cut in its column, read whole over the table.
#[derive(Clone)]
struct CellTip {
    text: SharedString,
    font: SharedString,
    size: Pixels,
    bg: Hsla,
    ink: Hsla,
    line: Hsla,
}

impl CellTip {
    fn new<H: Host>(ctx: &Ctx<H>, cell: &str) -> Self {
        Self {
            text: lines(cell).into(),
            font: ctx.config.font.clone().into(),
            size: ctx.size(0.875),
            bg: ctx.theme.card,
            ink: ctx.theme.text,
            line: ctx.theme.line2,
        }
    }
}

impl Render for CellTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(480.))
            .m_2()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(self.line)
            .bg(self.bg)
            .shadow_md()
            .font_family(self.font.clone())
            .text_size(self.size)
            .text_color(self.ink)
            .child(self.text.clone())
    }
}

/// A cell's text on its own lines, whatever ends them.
fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// A line of a JSON or YAML tree as shown: the node at `path` (its index among the documents,
/// then among its parents' children).
pub struct DataRow {
    pub path: Vec<usize>,
}

/// The lines a JSON or YAML tree shows, what is folded left out: worked out when the tree or
/// its folds change, not on each frame.
pub fn data_lines(nodes: &[Node], folded: &HashSet<Vec<usize>>) -> Vec<DataRow> {
    fn walk(node: &Node, path: Vec<usize>, folded: &HashSet<Vec<usize>>, rows: &mut Vec<DataRow>) {
        let open = match &node.value {
            Value::List(children) | Value::Map(children) if !folded.contains(&path) => {
                Some(children)
            }
            _ => None,
        };
        rows.push(DataRow { path: path.clone() });
        for (ix, child) in open.into_iter().flatten().enumerate() {
            let mut inner = path.clone();
            inner.push(ix);
            walk(child, inner, folded, rows);
        }
    }
    let mut rows = Vec::new();
    for (ix, node) in nodes.iter().enumerate() {
        walk(node, vec![ix], folded, &mut rows);
    }
    rows
}

/// The node at `path`, as `DataRow` has it.
fn node_at<'a>(nodes: &'a [Node], path: &[usize]) -> Option<&'a Node> {
    let (first, rest) = path.split_first()?;
    let mut node = nodes.get(*first)?;
    for ix in rest {
        node = match &node.value {
            Value::List(children) | Value::Map(children) => children.get(*ix)?,
            Value::Scalar(..) => return None,
        };
    }
    Some(node)
}

/// A line of a JSON or YAML tree: a value, or a map or a list that folds by a click. One line
/// each, in the code font, so that every line is as high.
pub fn data_row(
    ctx: &Ctx<crate::reader::Reader>,
    nodes: &[Node],
    row: &DataRow,
    folded: &HashSet<Vec<usize>>,
) -> AnyElement {
    let Some(node) = node_at(nodes, &row.path) else {
        return div().into_any_element();
    };
    let path = row.path.clone();
    let depth = path.len() - 1;
    let t = ctx.theme;
    let key = node.key.as_ref().map(|k| {
        div()
            .text_color(t.run)
            .child(format!("{k}:"))
            .into_any_element()
    });
    let indent = px(16. * depth as f32);
    match &node.value {
        Value::Scalar(text, kind) => {
            let color = match kind {
                Kind::Text => t.ok,
                Kind::Number => t.wait,
                Kind::Bool => t.acc,
                Kind::Null => t.mute,
            };
            let hit = ctx.query.is_some_and(|q| {
                !q.is_empty()
                    && (text.to_lowercase().contains(q)
                        || node
                            .key
                            .as_ref()
                            .is_some_and(|k| k.to_lowercase().contains(q)))
            });
            div()
                .flex()
                .gap_2()
                .whitespace_nowrap()
                .pl(indent + px(16.))
                .when(hit, |d| d.bg(t.wait.opacity(0.2)))
                .children(key)
                .child(div().text_color(color).child(one_line(text)))
                .into_any_element()
        }
        Value::List(children) | Value::Map(children) => {
            let is_map = matches!(node.value, Value::Map(_));
            let closed = folded.contains(&path);
            let summary = match (is_map, closed) {
                (true, true) => format!("{{…}} {} keys", children.len()),
                (false, true) => format!("[…] {} items", children.len()),
                (true, false) => "{".to_string(),
                (false, false) => "[".to_string(),
            };
            let toggled = path.clone();
            div()
                .id(ElementId::Name(format!("fold-{path:?}").into()))
                .flex()
                .gap_2()
                .whitespace_nowrap()
                .pl(indent)
                .cursor_pointer()
                .child(div().w(px(12.)).text_color(t.mute).child(if closed {
                    "▸"
                } else {
                    "▾"
                }))
                .children(key)
                .child(div().text_color(t.mute).child(summary))
                .on_click(ctx.cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toggle_fold(toggled.clone(), cx)
                }))
                .into_any_element()
        }
    }
}

/// A value on one line: its line breaks shown as `↵`, so that every line of a tree or a table is
/// as high.
fn one_line(text: &str) -> String {
    if text.contains(['\n', '\r']) {
        text.replace("\r\n", "↵").replace(['\n', '\r'], "↵")
    } else {
        text.to_string()
    }
}

/// A formula or a diagram, drawn for zoom 1, at `zoom`.
pub fn picture_element<H: Host>(ctx: &Ctx<H>, picture: &Picture, zoom: f32) -> AnyElement {
    if picture.sharp.is_none() && ctx.noting {
        let (image, ratio) = (picture.image.clone(), picture.width / picture.height);
        return div()
            .w(ctx.px(picture.width))
            .h(ctx.px(picture.height))
            .max_w_full()
            .when(ratio.is_normal(), |d| d.aspect_ratio(ratio))
            .child(zoom_place::noted(move |at, picture| {
                picture.image(at, image)
            }))
            .into_any_element();
    }
    if picture.sharp.is_none() {
        return img(picture.image.clone())
            .w(ctx.px(picture.width))
            .h(ctx.px(picture.height))
            .max_w_full()
            .into_any_element();
    }
    formula_element(picture, zoom)
}

/// A formula, or an SVG file, drawn for zoom 1, at `zoom`.
fn formula_element(picture: &Picture, zoom: f32) -> AnyElement {
    let picture = picture.clone();
    let (width, height) = (px(picture.width * zoom), px(picture.height * zoom));
    let ratio = picture.width / picture.height;
    let noted = picture.clone();
    canvas(
        move |bounds, _, _| {
            zoom_place::noting_at(bounds, |at, drawing| drawing.formula(at, noted, zoom));
        },
        move |bounds, (), window, cx| math::paint(&picture, zoom, bounds, window, cx),
    )
    .w(width)
    .h(height)
    .max_w_full()
    // As an image has: a formula wider than the page is shrunk whole.
    .when(ratio.is_normal(), |formula| formula.aspect_ratio(ratio))
    .into_any_element()
}

/// A block as it was, struck: what "what changed" shows of a removed block.
pub fn ghost<H: Host>(ctx: &Ctx<H>, block: &Block) -> AnyElement {
    let t = ctx.theme;
    let gone = ctx.unpicked(|| drawn(ctx, block));
    let gone = tell(ctx, block, Some("Deleted"), gone);
    marked(
        ctx,
        t.fail,
        t.fail_bg,
        div().opacity(0.55).line_through().child(gone),
    )
}

/// A block that changed since the baseline: tinted, a bar at its left in the colour of what
/// happened to it. The text stays where it would be unmarked.
pub fn marked<H: Host>(
    ctx: &Ctx<H>,
    ink: Hsla,
    tint: Hsla,
    content: impl IntoElement,
) -> AnyElement {
    let t = ctx.theme;
    div()
        .relative()
        .mx(ctx.px(-16.))
        .px(ctx.px(16.))
        .py(ctx.px(6.))
        .rounded(ctx.px(8.))
        .bg(tint)
        .child(
            div()
                .absolute()
                .left_0()
                .top(ctx.px(8.))
                .bottom(ctx.px(8.))
                .w(ctx.px(3.))
                .rounded_full()
                .bg(ink),
        )
        .text_color(t.text)
        .child(content)
        .into_any_element()
}

/// An image file opened on its own: drawn as a page's image is, or why it is not.
pub fn image_file<H: Host>(ctx: &Ctx<H>, file: &ImageFile) -> AnyElement {
    match drawn_file(ctx, file) {
        Ok(element) => centered(element),
        Err(why) => broken_image(ctx, file.written.clone(), why).into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ADDRESS_SHOWN, Click, Drawn, EDITABLE, ICON_ROOM, IMAGE, LINE, REM, ROOM_SPACES, Read,
        Under, address_foot, address_place, address_tip, address_under, block_cursor, click,
        click_in_page, click_read, data_lines, forget_link_press, formula_drop, hand_at,
        icon_after, icon_box, image_cursor, image_layer_cursor, laid_out, line_height, lines,
        link_cursor, link_node, link_pressed, link_ranges, link_under, next_word, node, node_at,
        note_press, one_line, redraws, sheet_column, shown_address,
    };
    use crate::config::Config;
    use crate::diff::{Change, Mark, compare};
    use crate::document::{Block, Document, Inline, Marks, parse};
    use crate::formats::{Kind, Node, Value};
    use crate::kit::told;
    use crate::spoken::{Link, Said};
    use gpui_kit::{
        AccessibleAction, CursorStyle, DefiniteLength, Modifiers, Role, Toggled, point, px, rems,
        size,
    };
    use std::collections::HashSet;
    use std::ops::Range;

    fn ctrl() -> Modifiers {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }

    #[test]
    fn a_block_s_node_says_its_role_its_text_its_level_and_its_change() {
        let doc = parse("## Plan\n\n- [x] done", "#c0caf5", None);
        let said = Said::of(&doc.blocks[0])
            .unwrap()
            .noted(Some("Added"), false);
        let heading = told(&node("told".into(), said));
        assert_eq!(heading.role(), Role::Heading);
        assert_eq!(heading.label(), Some("Plan"));
        assert_eq!(heading.level(), Some(2));
        assert_eq!(heading.description(), Some("Added"));
        let Block::List { items, .. } = &doc.blocks[1] else {
            panic!("a list");
        };
        let item = told(&node("told".into(), Said::item(&items[0])));
        assert_eq!(item.toggled(), Some(Toggled::True));
    }

    #[test]
    fn a_section_s_node_says_whether_it_is_unfolded() {
        let doc = parse(
            "<details>\n<summary>Notes</summary>\n\nText.\n\n</details>",
            "#c0caf5",
            None,
        );
        let said = |open| Said::of(&doc.blocks[0]).unwrap().unfolded(open);
        let folded = told(&node("told".into(), said(false)));
        assert_eq!(folded.role(), Role::Details);
        assert_eq!(folded.label(), Some("Notes"));
        assert_eq!(folded.is_expanded(), Some(false));
        assert_eq!(folded.description(), Some("Folded"));
        let unfolded = told(&node("told".into(), said(true)));
        assert_eq!(unfolded.is_expanded(), Some(true));
    }

    #[test]
    fn a_section_folds_by_itself_or_with_the_others_from_what_is_written() {
        let doc = parse(
            "<details>\n<summary>A</summary>\n\n<details open>\n<summary>B</summary>\n\n\
             x\n\n</details>\n\n</details>\n",
            "#c0caf5",
            None,
        );
        let mut drawn = Drawn::default();
        let unfolded = |d: &Drawn| (d.is_unfolded("a", false), d.is_unfolded("b", true));
        assert_eq!(unfolded(&drawn), (false, true), "as written");
        drawn.toggle("a");
        assert_eq!(unfolded(&drawn), (true, true));
        drawn.toggle("a");
        assert_eq!(unfolded(&drawn), (false, true));
        drawn.unfold(&doc.blocks, false);
        assert_eq!(unfolded(&drawn), (false, false));
        drawn.unfold(&doc.blocks, true);
        assert_eq!(unfolded(&drawn), (true, true));
    }

    #[test]
    fn a_link_s_node_says_where_it_leads_and_offers_a_click() {
        let link = |broken| {
            let link = Link {
                text: "the plan".into(),
                target: "plan.md".into(),
                broken,
            };
            told(&link_node("told".into(), link, |_, _| {}))
        };
        let found = link(false);
        assert_eq!(found.role(), Role::Link);
        assert_eq!(found.label(), Some("the plan"));
        assert_eq!(found.description(), Some("plan.md"));
        assert!(found.supports_action(AccessibleAction::Click));
        assert_eq!(link(true).description(), Some("Not found: plan.md"));
    }

    /// The cursor shown over a block a click edits, with `modifiers` held, over a link or not:
    /// the link's own when it asks for one, else the block's.
    fn shown(over_link: bool, modifiers: Modifiers) -> CursorStyle {
        link_cursor(over_link, modifiers).unwrap_or(EDITABLE)
    }

    #[test]
    fn the_hand_shows_over_a_link_only_while_ctrl_is_held() {
        // A plain click edits the block, the link's text as the rest: the text cursor.
        assert_eq!(shown(true, Modifiers::default()), CursorStyle::IBeam);
        // Ctrl held, a click follows the link: the hand.
        assert_eq!(shown(true, ctrl()), CursorStyle::PointingHand);
        // Off the link, Ctrl changes nothing.
        assert_eq!(shown(false, ctrl()), CursorStyle::IBeam);
        assert_eq!(shown(false, Modifiers::default()), CursorStyle::IBeam);
        // Shift or Alt alone follow nothing.
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(shown(true, shift), CursorStyle::IBeam);
        // The pointer still over the link, Ctrl pressed then released: the modifiers alone
        // change the cursor.
        let held = [Modifiers::default(), ctrl(), Modifiers::default()];
        assert_eq!(
            held.map(|modifiers| shown(true, modifiers)),
            [
                CursorStyle::IBeam,
                CursorStyle::PointingHand,
                CursorStyle::IBeam
            ]
        );
    }

    #[test]
    fn a_move_asks_where_the_links_are_only_while_ctrl_is_held() {
        // Without Ctrl, nothing is asked: a move costs nothing, and draws nothing.
        let asked = std::cell::Cell::new(0);
        let over = |answer: bool| {
            asked.set(asked.get() + 1);
            answer
        };
        assert!(!hand_at(Modifiers::default(), true, || over(true)));
        assert_eq!(asked.get(), 0);
        // Outside the layer, nothing is asked either.
        assert!(!hand_at(ctrl(), false, || over(true)));
        assert_eq!(asked.get(), 0);
        // Ctrl held inside it: the hand over a link, none beside.
        assert!(hand_at(ctrl(), true, || over(true)));
        assert!(!hand_at(ctrl(), true, || over(false)));
        assert_eq!(asked.get(), 2);
        // A frame painted with the hand on a link: a move off the link, out of the layer, or the
        // same move with Ctrl released draws again; a move along the link does not.
        let shown = hand_at(ctrl(), true, || true);
        assert_ne!(hand_at(ctrl(), true, || false), shown);
        assert_ne!(hand_at(ctrl(), false, || true), shown);
        assert_ne!(hand_at(Modifiers::default(), true, || true), shown);
        assert_eq!(hand_at(ctrl(), true, || true), shown);
        // Painted without Ctrl, a move with it onto a link draws again.
        let shown = hand_at(Modifiers::default(), true, || true);
        assert_ne!(hand_at(ctrl(), true, || true), shown);
    }

    #[test]
    fn a_broken_link_shows_the_hand_only_while_ctrl_is_held_too() {
        let gone = Marks {
            link: Some("gone.md".into()),
            broken: true,
            ..Marks::default()
        };
        let inlines = [
            Inline::Text("See ".into(), Marks::default()),
            Inline::Text("the plan".into(), gone),
            Inline::Text(" now.".into(), Marks::default()),
        ];
        let (text, pieces, _) = laid_out(&inlines);
        assert_eq!(text, "See the plan now.");
        let links: Vec<_> = pieces
            .into_iter()
            .filter(|(_, marks)| marks.link.is_some())
            .map(|(range, _)| range)
            .collect();
        assert_eq!(links.as_slice(), [Range { start: 4, end: 12 }]);
        assert_eq!(link_under(&links, 6), Some(0));
        assert_eq!(link_under(&links, 1), None);
        assert_eq!(link_under(&links, 12), None);
        let over = link_under(&links, 6).is_some();
        assert_eq!(shown(over, Modifiers::default()), CursorStyle::IBeam);
        assert_eq!(shown(over, ctrl()), CursorStyle::PointingHand);
    }

    #[test]
    fn a_link_in_a_table_cell_read_shows_the_hand_only_while_ctrl_is_held() {
        let doc = crate::document::parse(
            "| Where |\n|---|\n| see [the plan](plan.md) |\n",
            "#000000",
            None,
        );
        let Block::Table(rows) = &doc.blocks[0] else {
            panic!("not a table")
        };
        // A cell is laid out as a paragraph is.
        let (text, pieces, _) = laid_out(&rows[1][0]);
        assert_eq!(text, "see the plan");
        let links: Vec<_> = pieces
            .into_iter()
            .filter(|(_, marks)| marks.link.is_some())
            .map(|(range, _)| range)
            .collect();
        assert_eq!(links.as_slice(), [Range { start: 4, end: 12 }]);
        let over = link_under(&links, 5).is_some();
        assert!(over);
        assert_eq!(shown(over, Modifiers::default()), CursorStyle::IBeam);
        assert_eq!(shown(over, ctrl()), CursorStyle::PointingHand);
        assert_eq!(shown(over, Modifiers::default()), CursorStyle::IBeam);
        let off = link_under(&links, 1).is_some();
        assert_eq!(shown(off, ctrl()), CursorStyle::IBeam);
    }

    #[test]
    fn an_image_shows_the_arrow_and_the_hand_only_while_ctrl_follows_it() {
        // An image in a link, or alone: a Ctrl-click follows the link, or the image itself.
        for link in [Some("plan.md"), Some("pump.png")] {
            let follows = matches!(
                click(link.map(str::to_string), true, true),
                Click::Follow(_)
            );
            assert!(follows, "{link:?}");
            // A plain click places no caret in any text: the arrow, not the block's text cursor.
            assert_eq!(
                image_cursor(follows, Modifiers::default()),
                CursorStyle::Arrow
            );
            assert_ne!(image_cursor(follows, Modifiers::default()), EDITABLE);
            assert_eq!(image_cursor(follows, ctrl()), CursorStyle::PointingHand);
            // Ctrl released, the pointer still: the arrow again.
            assert_eq!(
                image_cursor(follows, Modifiers::default()),
                CursorStyle::Arrow
            );
        }
        // An image a Ctrl-click would not follow: the arrow, Ctrl held or not.
        let follows = matches!(click(None, true, true), Click::Follow(_));
        assert!(!follows);
        assert_eq!(
            image_cursor(follows, Modifiers::default()),
            CursorStyle::Arrow
        );
        assert_eq!(image_cursor(follows, ctrl()), CursorStyle::Arrow);
        assert_eq!(IMAGE, CursorStyle::Arrow);
    }

    #[test]
    fn an_image_layer_leaves_the_cursor_to_what_holds_it_unless_ctrl_or_a_click_edits() {
        // In a block a click edits: the arrow, the hand with Ctrl held.
        let plain = Modifiers::default();
        assert_eq!(image_layer_cursor(true, plain), Some(CursorStyle::Arrow));
        assert_eq!(
            image_layer_cursor(true, ctrl()),
            Some(CursorStyle::PointingHand)
        );
        // Elsewhere (a canvas's card): none of its own, the hand with Ctrl held.
        assert_eq!(image_layer_cursor(false, plain), None);
        assert_eq!(
            image_layer_cursor(false, ctrl()),
            Some(CursorStyle::PointingHand)
        );
    }

    #[test]
    fn only_ctrl_pressed_or_let_go_draws_the_window_again() {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert!(redraws(false, ctrl()));
        assert!(redraws(true, Modifiers::default()));
        assert!(!redraws(false, shift));
        assert!(!redraws(true, ctrl()));
    }

    #[test]
    fn a_press_with_ctrl_on_a_link_is_noted_and_asked_about_once() {
        let (at, beside) = (point(px(40.), px(60.)), point(px(41.), px(60.)));
        assert!(!link_pressed(at));
        // Without Ctrl, off the layer, or beside its links: nothing noted, nothing asked.
        let asked = std::cell::Cell::new(0);
        let over = |answer: bool| {
            asked.set(asked.get() + 1);
            answer
        };
        note_press(Modifiers::default(), true, at, || over(true));
        note_press(ctrl(), false, at, || over(true));
        assert_eq!(asked.get(), 0);
        note_press(ctrl(), true, at, || over(false));
        assert!(!link_pressed(at));
        // On a link: noted, and asked about once.
        note_press(ctrl(), true, at, || over(true));
        assert!(link_pressed(at));
        assert!(!link_pressed(at));
        // The next press, elsewhere and on no link, is not taken for it, nor one after it.
        note_press(ctrl(), true, at, || true);
        assert!(!link_pressed(beside));
        assert!(!link_pressed(at));
        // Ctrl still held, a note nothing asked about is kept; let go, it is forgotten.
        note_press(ctrl(), true, at, || true);
        forget_link_press(ctrl());
        assert!(link_pressed(at));
        note_press(ctrl(), true, at, || true);
        forget_link_press(Modifiers::default());
        assert!(!link_pressed(at));
    }

    #[test]
    fn a_file_never_edited_shows_the_arrow_over_its_blocks() {
        // Text that is not UTF-8: shown, but a click edits nothing, so no text cursor.
        let folder =
            std::env::temp_dir().join(format!("rature-render-utf8-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("notes.md");
        std::fs::write(&file, b"# Caf\xe9\n\nSee [the plan](plan.md).\n").unwrap();
        let loaded = crate::formats::load(&file, "#ffffff", crate::formats::View::Drawn).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(!loaded.editable);
        assert_eq!(block_cursor(loaded.editable), CursorStyle::Arrow);
        assert_eq!(block_cursor(true), EDITABLE);
        // Its links still followed with Ctrl: the hand then, the arrow without.
        let over = |modifiers| link_cursor(true, modifiers).unwrap_or(block_cursor(false));
        assert_eq!(over(Modifiers::default()), CursorStyle::Arrow);
        assert_eq!(over(ctrl()), CursorStyle::PointingHand);
        assert_eq!(
            link_cursor(false, ctrl()).unwrap_or(block_cursor(false)),
            CursorStyle::Arrow
        );
    }

    fn read(source: &str) -> Document {
        parse(source, "#000000", None)
    }

    /// The inlines of `source`, one paragraph.
    fn paragraph(source: &str) -> Vec<Inline> {
        let Some(Block::Paragraph(inlines)) = read(source).blocks.into_iter().next() else {
            panic!("not a paragraph: {source}")
        };
        inlines
    }

    fn linked(link: &str) -> Marks {
        Marks {
            link: Some(link.into()),
            ..Marks::default()
        }
    }

    #[test]
    fn an_icon_follows_only_the_links_that_leave_rature() {
        let inlines = paragraph(
            "[web](https://x.org), [mail](mailto:a@b.c), [script](javascript:alert(1)), \
             [note](note.md), [up](../x.md), [here](#heading), [board](file.canvas).\n",
        );
        let (text, _, icons) = laid_out(&inlines);
        let after: Vec<&str> = icons
            .iter()
            .map(|(room, _)| text[..room.start].rsplit(' ').next().unwrap())
            .collect();
        assert_eq!(after, ["web", "mail", "script"]);
        let leads: Vec<&str> = icons.iter().map(|(_, link)| &**link).collect();
        assert_eq!(
            leads,
            ["https://x.org", "mailto:a@b.c", "javascript:alert(1)"]
        );
        for (room, _) in &icons {
            assert_eq!(&text[room.clone()], ICON_ROOM);
        }
        // The links of the folder, its anchors and its canvases run on as they are written.
        assert!(text.ends_with(", note, up, here, board."), "{text}");
    }

    #[test]
    fn no_icon_follows_a_broken_link() {
        let gone = Marks {
            broken: true,
            ..linked("gone.md")
        };
        assert_eq!(icon_after(&gone, None), None);
        // Only a link to the folder is ever found broken; were one of the web, no icon either.
        let odd = Marks {
            broken: true,
            ..linked("https://x.org")
        };
        assert_eq!(icon_after(&odd, None), None);
        let inlines = [
            Inline::Text("See ".into(), Marks::default()),
            Inline::Text("the plan".into(), gone),
        ];
        let (text, _, icons) = laid_out(&inlines);
        assert_eq!(text, "See the plan");
        assert!(icons.is_empty());
    }

    #[test]
    fn the_icon_keeps_to_the_last_word_of_its_link() {
        let inlines = paragraph("See [the **whole** plan](https://x.org/plan), now.\n");
        let (text, pieces, icons) = laid_out(&inlines);
        // One icon for the three pieces of the link, after the last.
        assert_eq!(icons.len(), 1, "{text}");
        let (room, link) = &icons[0];
        assert_eq!(&**link, "https://x.org/plan");
        assert_eq!(&text[..room.start], "See the whole plan");
        assert_eq!(&text[room.end..], ", now.");
        // Its room holds only no-break spaces, which GPUI never breaks a line before: the
        // icon goes to the next line with the word, never alone.
        assert!(ICON_ROOM.chars().all(|c| c == '\u{a0}'));
        assert_eq!(ICON_ROOM.chars().count(), ROOM_SPACES);
        // The room is no piece of the text: unstyled, the link's underline stops at its text.
        assert!(
            pieces
                .iter()
                .all(|(range, _)| range.end <= room.start || range.start >= room.end)
        );
    }

    #[test]
    fn two_links_side_by_side_to_one_address_read_as_one() {
        let (_, _, icons) = laid_out(&paragraph("[a](https://x.org)[b](https://x.org)\n"));
        assert_eq!(icons.len(), 1);
        let (text, _, icons) = laid_out(&paragraph("[a](https://x.org)[b](https://y.org)\n"));
        assert_eq!(icons.len(), 2, "{text}");
    }

    #[test]
    fn a_link_cut_into_words_has_its_icon_after_its_last_one() {
        let web = linked("https://x.org");
        // The link goes on in the next word: no icon yet.
        assert_eq!(icon_after(&web, Some(&linked("https://x.org"))), None);
        let ends = |next: Option<&Marks>| icon_after(&web, next).map(|link| link.to_string());
        assert_eq!(
            ends(Some(&Marks::default())).as_deref(),
            Some("https://x.org")
        );
        assert_eq!(
            ends(Some(&linked("https://y.org"))).as_deref(),
            Some("https://x.org")
        );
        assert_eq!(ends(None).as_deref(), Some("https://x.org"));
        assert_eq!(icon_after(&linked("note.md"), None), None);
        assert_eq!(icon_after(&Marks::default(), None), None);
    }

    #[test]
    fn a_changed_paragraph_shows_the_icon_after_the_last_word_of_its_link() {
        let changes = compare(
            &read("Read [the old plan](https://x.org) now.\n"),
            &read("Read [the new plan](https://x.org) now.\n"),
        );
        let Mark::Changed(Some(words)) = &changes.marks[0] else {
            panic!("not a word change")
        };
        // The words struck stand among the others: each side of the change is read alone.
        assert!(words.iter().any(|w| w.change == Change::Deleted));
        let iconed: Vec<&str> = (0..words.len())
            .filter(|&ix| {
                icon_after(&words[ix].marks, next_word(words, ix).map(|w| &w.marks)).is_some()
            })
            .map(|ix| words[ix].text.as_str())
            .collect();
        assert_eq!(iconed, ["plan"]);
    }

    #[test]
    fn the_icon_and_the_text_of_a_link_follow_it_and_show_where_it_leads() {
        let inlines = paragraph("[web](https://x.org) and [note](note.md)\n");
        let (text, pieces, icons) = laid_out(&inlines);
        let links = link_ranges(&pieces, &icons);
        let ranges: Vec<Range<usize>> = links.iter().map(|(range, _, _)| range.clone()).collect();
        let room = icons[0].0.clone();
        for (at, leads, external) in [
            (1, "https://x.org", true),
            (room.start + 1, "https://x.org", true),
            (text.find("note").unwrap(), "note.md", false),
        ] {
            let ix = link_under(&ranges, at).expect("a link");
            assert_eq!(&*links[ix].1, leads);
            assert_eq!(links[ix].2, external, "{leads}");
        }
        assert_eq!(link_under(&ranges, text.find("and").unwrap()), None);
    }

    #[test]
    fn the_address_of_a_link_that_leaves_rature_shows_only_while_ctrl_is_held() {
        let web = Some("https://x.org/plan");
        assert_eq!(address_tip(web, Modifiers::default()), None);
        assert_eq!(
            address_tip(web, ctrl()).as_deref(),
            Some("https://x.org/plan")
        );
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(address_tip(web, shift), None);
        // A link of the folder shows none.
        assert_eq!(address_tip(None, ctrl()), None);
    }

    #[test]
    fn the_address_shows_only_inside_its_layer_and_is_asked_only_with_ctrl() {
        let asked = std::cell::Cell::new(0);
        let under = |address: Option<&str>| {
            asked.set(asked.get() + 1);
            address.map(std::sync::Arc::<str>::from)
        };
        let web = Some("https://x.org/plan");
        // Without Ctrl, or outside the layer: nothing asked, no tooltip.
        assert_eq!(
            address_under(Modifiers::default(), true, || under(web)),
            None
        );
        assert_eq!(address_under(ctrl(), false, || under(web)), None);
        assert_eq!(asked.get(), 0);
        // Ctrl held inside it: the address under the pointer, none beside a link.
        assert_eq!(address_under(ctrl(), true, || under(web)).as_deref(), web);
        assert_eq!(address_under(ctrl(), true, || under(None)), None);
        // A move onto another address with Ctrl held changes what is shown: drawn again.
        let other = address_under(ctrl(), true, || under(Some("https://y.org")));
        assert_ne!(other, address_under(ctrl(), true, || under(web)));
    }

    #[test]
    fn a_long_address_is_cut_in_its_middle_between_two_characters() {
        let short = "https://x.org/plan";
        assert_eq!(shown_address(short), short);
        let full = "a".repeat(ADDRESS_SHOWN);
        assert_eq!(shown_address(&full), full);
        let over = "a".repeat(ADDRESS_SHOWN + 1);
        assert_eq!(shown_address(&over).chars().count(), ADDRESS_SHOWN);
        let long = format!("https://exemple.fr/{}/fin", "é".repeat(300));
        let shown = shown_address(&long);
        assert_eq!(shown.chars().count(), ADDRESS_SHOWN);
        assert!(shown.starts_with("https://exemple.fr/éé"), "{shown}");
        assert!(shown.ends_with("éé/fin"), "{shown}");
        assert_eq!(shown.matches('…').count(), 1);
        let wide = "🦀".repeat(500);
        let shown = shown_address(&wide);
        assert_eq!(shown.chars().count(), ADDRESS_SHOWN);
        assert!(shown.chars().all(|c| c == '🦀' || c == '…'));
        // An address of any length is cut as fast: only its ends are read.
        let huge = format!("https://x.org/{}", "a".repeat(8 << 20));
        assert_eq!(shown_address(&huge).chars().count(), ADDRESS_SHOWN);
    }

    #[test]
    fn an_address_stays_under_its_line_and_its_letters() {
        // Where the tooltip's top is, the pointer `at` px under the top of a line `line` high.
        let top = |at: f32, line: f32, letters: f32| {
            let (high, bottom, letters) = (px(line), px(line), px(letters));
            let foot = address_foot(crate::zoom_text::Row {
                high,
                bottom,
                letters,
            });
            let (tip, room) = (size(px(200.), px(26.)), size(px(800.), px(600.)));
            f32::from(address_place(point(px(9.), px(at)), foot, px(line), tip, room).y)
        };
        // A note's line at the default size: 20 px, or as little more as its letters need.
        assert_eq!([0., 4., 25.].map(|at| top(at, 25.6, 23.2)), [24., 24., 45.]);
        // A card's, zoomed in: the whole line, then 20 px again near its foot.
        let tops = [0., 80., 100.].map(|at| top(at, 102.4, 92.8));
        assert_eq!(tops, [103., 103., 120.]);
        // A heading's letters go under its line.
        assert_eq!(top(0., 102.4, 128.2), 129.);
    }

    #[test]
    fn an_address_shows_what_would_not_show_as_its_bytes() {
        // A mark that turns the text right to left would pass `exe.pdf` for `fdp.exe`.
        assert_eq!(
            shown_address("https://x.org/\u{202e}fdp.exe"),
            "https://x.org/%E2%80%AEfdp.exe"
        );
        assert_eq!(
            shown_address("https://x.org/a\u{200b}b"),
            "https://x.org/a%E2%80%8Bb"
        );
        assert_eq!(
            shown_address("mailto:a@b.c\nBcc: d@e.f"),
            "mailto:a@b.c%0ABcc: d@e.f"
        );
        assert_eq!(shown_address("https://x.org/\u{0}"), "https://x.org/%00");
        // Anything else is shown as it is written, as text.
        let written = "https://x.org/<b>é</b>?q=*a*&r=[b](c)";
        assert_eq!(shown_address(written), written);
        // Escaped, a long address still keeps to its bound.
        let hidden = "\u{202e}".repeat(200);
        assert_eq!(shown_address(&hidden).chars().count(), ADDRESS_SHOWN);
    }

    #[test]
    fn the_icon_is_drawn_across_its_room_centred_on_the_line() {
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        // Four spaces 5 px wide, the last starting 15 px after the first, on a 27 px line.
        let drawn = icon_box(point(px(100.), px(20.)), point(px(115.), px(20.)), px(27.)).unwrap();
        let (x, y) = (f32::from(drawn.origin.x), f32::from(drawn.origin.y));
        let (w, h) = (f32::from(drawn.size.width), f32::from(drawn.size.height));
        assert!(close(w, 15.) && close(h, 15.), "{w} {h}");
        assert!(x > 100. && x + w < 120., "{x}");
        assert!(close(y, 26.), "{y}");
        // A room cut across two lines, in a word longer than the line: no icon.
        assert_eq!(
            icon_box(point(px(100.), px(20.)), point(px(0.), px(47.)), px(27.)),
            None
        );
    }

    /// The line of 16 px text at `zoom`, where the rem is `rem`.
    fn line_under(zoom: f32, rem: f32) -> f32 {
        let line = DefiniteLength::from(line_height(LINE, 16., zoom));
        f32::from(line.to_pixels(px(16. * zoom).into(), px(rem)))
    }

    fn line_px(zoom: f32) -> f32 {
        line_under(zoom, REM)
    }

    #[test]
    fn a_csv_column_follows_its_characters_and_the_zoom() {
        let six = sheet_column(16., 1., 6);
        let forty = sheet_column(16., 1., 40);
        assert!(six < forty);
        // 6 characters of 16 px text, 9.6 px each, and 12 px either side.
        assert!((f32::from(six) - 81.6).abs() < 1e-3);
        assert!((f32::from(sheet_column(16., 2., 6)) - 2. * 81.6).abs() < 1e-3);
        assert!(f32::from(sheet_column(20., 1., 6)) > f32::from(six));
    }

    #[test]
    fn a_cell_is_one_line_in_its_row_and_its_own_lines_whole() {
        assert_eq!(one_line("a\r\nb\nc\rd"), "a↵b↵c↵d");
        assert_eq!(lines("a\r\nb\rc"), "a\nb\nc");
    }

    #[test]
    fn a_click_on_an_image_edits_its_source_and_ctrl_follows_it() {
        let link = || Some("pump.png".to_string());
        assert_eq!(click(link(), true, false), Click::EditImage);
        assert_eq!(click(link(), true, true), Click::Follow("pump.png".into()));
        // The text around it, a link of it or not, edits as before.
        assert_eq!(click(None, false, false), Click::Edit);
        assert_eq!(click(link(), false, false), Click::Edit);
        assert_eq!(click(link(), false, true), Click::Follow("pump.png".into()));
        assert_eq!(click(None, false, true), Click::Edit);
    }

    #[test]
    fn a_click_on_a_canvas_embedded_opens_it_and_a_note_embedded_edits_unless_ctrl_is_held() {
        let canvas = || Some("/v/board.canvas".to_string());
        // Opened, Ctrl held or not: it is never edited in the page.
        for secondary in [false, true] {
            assert_eq!(
                click_in_page(canvas(), None, false, secondary),
                Click::Follow("/v/board.canvas".into())
            );
        }
        // A note's frame leads to it as a link does; a link inside it comes first.
        let note = || Some("/v/beds.md".to_string());
        assert_eq!(click_in_page(None, note(), false, false), Click::Edit);
        assert_eq!(
            click_in_page(None, note(), false, true),
            Click::Follow("/v/beds.md".into())
        );
        assert_eq!(click_in_page(None, None, false, true), Click::Edit);
    }

    #[test]
    fn a_click_in_a_page_read_follows_a_link_and_selects_an_image() {
        let to = |link: &str| Some(link.to_string());
        let follows = |link: &str| Read::Follow(link.to_string());
        let link = Under {
            link: to("a.md"),
            // The link of a note embedded comes before the note.
            frame: to("beds.md"),
            ..Under::default()
        };
        let image = Under {
            link: to("a.png"),
            image: true,
            ..Under::default()
        };
        let frame = Under {
            frame: to("beds.md"),
            ..Under::default()
        };
        let canvas = Under {
            open: to("b.canvas"),
            ..Under::default()
        };
        for (under, plain, ctrl) in [
            (link, follows("a.md"), follows("a.md")),
            (image, Read::Choose, follows("a.png")),
            (frame, Read::Nothing, follows("beds.md")),
            (canvas, follows("b.canvas"), follows("b.canvas")),
            (Under::default(), Read::Nothing, Read::Nothing),
        ] {
            assert_eq!(click_read(under.clone(), false), plain, "{under:?}");
            assert_eq!(
                click_read(under.clone(), true),
                ctrl,
                "{under:?}, Ctrl held"
            );
        }
    }

    #[test]
    fn a_canvas_embedded_is_as_high_as_its_cards_within_bounds() {
        use crate::canvas_view::{Area, embedded_height};
        let area = |width: f32, height: f32| {
            Some(Area {
                x: 0.,
                y: 0.,
                width,
                height,
            })
        };
        // As high as its cards for the column's width.
        assert_eq!(embedded_height(area(1000., 400.), 760.), 304.);
        // Never lower nor higher than its bounds.
        assert_eq!(embedded_height(area(1000., 10.), 760.), 160.);
        assert_eq!(embedded_height(area(100., 4000.), 760.), 420.);
        // Nothing on it, or of no size, or past what a number holds: the lowest.
        assert_eq!(embedded_height(None, 760.), 160.);
        assert_eq!(embedded_height(area(0., 400.), 760.), 160.);
        assert_eq!(embedded_height(area(f32::INFINITY, 400.), 760.), 160.);
        assert_eq!(embedded_height(area(1e-30, f32::MAX), 760.), 160.);
    }

    #[test]
    fn the_line_grows_with_the_zoom_and_stays_put_at_zoom_1() {
        // At zoom 1, the line the page always had: 1.6 rem, 25.6 px.
        assert_eq!(line_height(LINE, 16., 1.), rems(1.6).to_pixels(px(REM)));
        // At the reader's zooms, the same to the bit as the line in rems it was.
        for zoom in [0.6, 1.1, 1.4641, 2.5] {
            assert_eq!(
                line_height(LINE, 16., zoom),
                rems(LINE * zoom).to_pixels(px(REM)),
                "zoom {zoom}"
            );
        }
        assert_eq!(line_px(1.), 25.6);
        // At the reader's zooms, 0.6 to 2.5, the line of 16 px text stays 1.6 times the text:
        // Noto Sans' glyphs, 1.362 em from top to bottom, fit in it.
        for zoom in [0.6, 1., 1.1, 1.4641, 2., 2.5] {
            let size = 16. * zoom;
            assert!((line_px(zoom) - 1.6 * size).abs() < 1e-3, "zoom {zoom}");
            assert!(line_px(zoom) > 1.362 * size, "zoom {zoom}");
        }
        assert!((line_px(2.5) - 64.).abs() < 1e-3);
    }

    #[test]
    fn the_line_follows_the_text_size() {
        // 24 px text: its glyphs, about 32.7 px, once stood on a 25.6 px line.
        let size = Config::parse("font_size = 24\n").unwrap().font_size;
        for zoom in [0.6, 1., 1.4641, 2.5] {
            let line = f32::from(line_height(LINE, size, zoom));
            let text = size * zoom;
            assert!((line - 1.6 * text).abs() < 1e-3, "zoom {zoom}");
            assert!(line > 1.362 * text, "zoom {zoom}");
        }
        assert!((f32::from(line_height(LINE, size, 1.)) - 38.4).abs() < 1e-3);
        // A text size of nothing reads as the smallest the settings take: the line is never
        // empty.
        let none = Config::parse("font_size = 0\n").unwrap().font_size;
        assert!((f32::from(line_height(LINE, none, 1.)) - 12.8).abs() < 1e-3);
    }

    #[test]
    fn a_scaled_page_does_not_zoom_its_line_twice() {
        // In a `Scaled`, the rem follows the zoom: the line stays as high as outside.
        for zoom in [0.1, 0.5, 1., 2., 4.] {
            assert_eq!(line_under(zoom, REM * zoom), line_px(zoom), "zoom {zoom}");
        }
    }

    #[test]
    fn a_formula_sits_as_low_on_its_line_at_every_zoom() {
        let at_1 = formula_drop(16., line_px(1.));
        assert_eq!(at_1, (25.6 - 1.362 * 16.) / 2. + 0.293 * 16.);
        for zoom in [0.6, 1.4641, 2.5] {
            let drop = formula_drop(16. * zoom, line_px(zoom));
            assert!((drop - at_1 * zoom).abs() < 1e-3, "zoom {zoom}");
        }
    }

    #[test]
    fn an_empty_front_matter_value_is_a_dimmed_dash_and_no_other_is() {
        let theme = gpui_design_system::Palette::base();
        assert_ne!(theme.mute, theme.text);
        let shown = |key, value| super::front_value(&theme, key, value);
        assert_eq!(shown("tags", ""), ("—", theme.mute));
        for value in ["Garden", "…", "—"] {
            assert_eq!(shown("tags", value), (value, theme.text));
        }
        // Front matter with nothing in it has no key to put a dash beside.
        assert_eq!(shown("", ""), ("", theme.text));
    }

    fn scalar(key: Option<&str>, text: &str) -> Node {
        Node {
            key: key.map(str::to_string),
            value: Value::Scalar(text.into(), Kind::Text),
        }
    }

    #[test]
    fn a_tree_shows_a_line_per_node_its_folds_left_out() {
        // {a: [x, y], b: z}
        let tree = vec![Node {
            key: None,
            value: Value::Map(vec![
                Node {
                    key: Some("a".into()),
                    value: Value::List(vec![scalar(None, "x"), scalar(None, "y")]),
                },
                scalar(Some("b"), "z"),
            ]),
        }];
        let paths = |folded: &HashSet<Vec<usize>>| -> Vec<Vec<usize>> {
            data_lines(&tree, folded)
                .into_iter()
                .map(|r| r.path)
                .collect()
        };
        assert_eq!(
            paths(&HashSet::new()),
            [
                vec![0],
                vec![0, 0],
                vec![0, 0, 0],
                vec![0, 0, 1],
                vec![0, 1]
            ]
        );
        assert_eq!(
            paths(&HashSet::from([vec![0, 0]])),
            [vec![0], vec![0, 0], vec![0, 1]]
        );
        let y = node_at(&tree, &[0, 0, 1]).unwrap();
        assert!(matches!(&y.value, Value::Scalar(text, _) if text == "y"));
        assert!(node_at(&tree, &[0, 1, 0]).is_none());
        assert_eq!(one_line("a\nb"), "a↵b");
    }
}

/// What a table's formulas are checked against, in a note as on a slide.
#[cfg(test)]
pub(crate) mod cell_tests {
    use crate::document::{Block, Inline, Picture, parse};
    use gpui_kit::Scene;

    /// A formula that fits its cell, and one of three lines, higher than a line of text.
    pub(crate) const SHORT: &str = "$x+y$";
    pub(crate) const TALL: &str = r"$\begin{pmatrix}a\\b\\c\end{pmatrix}$";
    /// The letter beside the formula of each row of [`table`], its head first.
    pub(crate) const BESIDE: [char; 5] = ['h', 'a', 'b', 'c', 'd'];

    /// A table with a formula in each row: alone in the head, after a letter, alone, `long` and
    /// alone, high and alone.
    pub(crate) fn table(long: &str) -> String {
        format!(
            "| h | {SHORT} |\n|---|---|\n| a | q {SHORT} |\n| b | {SHORT} |\n| c | {long} |\n| d | {TALL} |\n"
        )
    }

    /// A formula of [`table`] as it is painted: its top, its foot and its baseline, and the foot of
    /// the letter of its row.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Set {
        pub(crate) top: f32,
        pub(crate) foot: f32,
        pub(crate) baseline: f32,
        pub(crate) letter: f32,
    }

    /// What is wrong with the formulas of [`table`], in a text `size` px high on lines `line` px
    /// high, `pad` px under the rules, to `slack` px: each is to be on the line of its row's letter,
    /// and in its row.
    pub(crate) fn misplaced(
        rows: &[Row],
        formulas: &[Set],
        (size, line, pad): (f32, f32, f32),
        slack: f32,
    ) -> Vec<String> {
        let mut wrong = Vec::new();
        // The one after a letter, where a line of text puts it.
        let kept = &formulas[1];
        let off = kept.baseline - (rows[0].top + pad + line - super::formula_drop(size, line));
        if off.abs() > slack {
            wrong.push(format!("beside text: moved by {off}: {kept:?}"));
        }
        let names = ["in the head", "beside text", "alone", "wide", "high"];
        for (ix, (formula, name)) in formulas.iter().zip(names).enumerate() {
            let above = (kept.letter - kept.baseline) - (formula.letter - formula.baseline);
            // What is higher than a line has a lower one.
            if name != "high" && above.abs() > slack {
                wrong.push(format!("{name}: {above} px under its line: {formula:?}"));
            }
            let Some(row) = ix.checked_sub(1).map(|ix| rows[ix]) else {
                continue;
            };
            if formula.top < row.top - 0.1 || formula.foot > row.bottom + 0.1 {
                wrong.push(format!("{name}: out of its row: {formula:?} in {row:?}"));
            }
        }
        wrong
    }

    /// Formulas higher than a line of text: a matrix, two fractions, a sum.
    const HIGH: [&str; 4] = [
        TALL,
        r"$\dfrac{a}{\dfrac{b}{c}}$",
        r"$\dfrac{\dfrac{a}{b}}{c}$",
        r"$\displaystyle\sum_{i=1}^{n} a_i$",
    ];
    /// How far under its text's baseline the foot of a letter of the tests is, for text 1 px high:
    /// they sit lower on their line than a real font's.
    pub(crate) const LOW: f32 = 0.262;

    /// The line between two others of [`wrapped`]: its formulas, from left to right, and whether
    /// the letter `j` is beside them.
    pub(crate) struct Middle {
        pub(crate) text: String,
        pub(crate) pictures: Vec<Picture>,
        pub(crate) beside: bool,
    }

    /// Each of [`HIGH`] alone, between words and before a point; two on one line, one deep and one
    /// high.
    pub(crate) fn middles() -> Vec<Middle> {
        let mut middles = Vec::new();
        let mut add = |text: String, sources: &[&str]| {
            middles.push(Middle {
                beside: text.contains('j'),
                text,
                pictures: sources.iter().map(|source| picture(source)).collect(),
            });
        };
        for source in HIGH {
            add(source.to_string(), &[source]);
            add(format!("jj {source} jj"), &[source]);
            add(format!("jj {source}. jj"), &[source]);
        }
        let [_, deep, high, _] = HIGH;
        add(format!("{deep} {high}"), &[deep, high]);
        add(format!("jj {high} jj {deep}. jj"), &[high, deep]);
        middles
    }

    /// The formula `source`, as a text holds it.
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

    /// A paragraph whose words, `count` letters long, leave `middle` on a line of its own.
    pub(crate) fn wrapped(middle: &str, count: usize) -> String {
        format!("{} {middle} {}", "q".repeat(count), "z".repeat(count))
    }

    /// What is wrong with `pictures`, each painted from its top to its foot (`ends`) on one line, in
    /// a text `size` px high on lines `line` px high. `before`, `beside` and `after` are where the
    /// feet of the letters are on the line above, on theirs, and on the line below: they are to stay
    /// out of both others, on the baseline of theirs, which takes no more room than they do.
    pub(crate) fn touching(
        pictures: &[Picture],
        ends: &[(f32, f32)],
        (before, beside, after): (f32, Option<f32>, f32),
        (size, line): (f32, f32),
    ) -> Option<String> {
        let below = super::formula_drop(size, line);
        let start = before - LOW * size + below;
        let end = after - LOW * size + below - line;
        let (mut high, mut low) = (line - below, below);
        let (mut right, mut said) = (pictures.len() == ends.len(), String::new());
        for (picture, (top, foot)) in pictures.iter().zip(ends) {
            let depth = picture.depth * (foot - top) / picture.height;
            (high, low) = (high.max(foot - top - depth), low.max(depth));
            let (over, under) = (top - start, end - foot);
            let off = beside.map_or(0., |letter| foot - depth - (letter - LOW * size));
            right &= over >= -1. && under >= -1. && off.abs() <= 1.5;
            // From the foot of a `p` above it, and to the top of an `l` under it.
            let ink = (
                over + below - 0.22 * size,
                under + line - below - 0.73 * size,
            );
            said += &format!(
                "{:.1} px high, {over:.1} px under the line above ({:.1} from its ink), {under:.1} px \
                 over the line below ({:.1} from its ink), {off:.1} px off its baseline; ",
                foot - top,
                ink.0,
                ink.1,
            );
        }
        let (took, room) = (end - start, high + low);
        right &= (took - room).abs() <= 2.;
        (!right).then(|| format!("{said}in {took:.1} px for {room:.1}"))
    }

    /// A table's row under its head, in the window's pixels, its rule left out.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Row {
        pub(crate) left: f32,
        pub(crate) top: f32,
        pub(crate) bottom: f32,
    }

    /// The rows of a table under its head, from the top down: what has a rule above it alone.
    pub(crate) fn rows(scenes: &[&Scene], pixel: f32) -> Vec<Row> {
        let quads = scenes.iter().flat_map(|scene| &scene.quads);
        let ruled = quads.filter(|quad| {
            let rules = &quad.border_widths;
            rules.top.0 > 0. && rules.left.0 == 0. && rules.bottom.0 == 0.
        });
        let rows = ruled.map(|quad| {
            let (origin, high) = (quad.bounds.origin, quad.bounds.size.height.0);
            Row {
                left: origin.x.0 / pixel,
                top: (origin.y.0 + quad.border_widths.top.0) / pixel,
                bottom: (origin.y.0 + high) / pixel,
            }
        });
        let mut rows: Vec<_> = rows.collect();
        rows.sort_by(|a, b| a.top.total_cmp(&b.top));
        // A box's border is painted a side at a time, each time with the box's bounds.
        rows.dedup_by_key(|row| row.top);
        rows
    }
}

/// What nests deep, read with a worker's stack (a test's thread has as much) and laid out on
/// GPUI's test platform with the main thread's.
#[cfg(test)]
mod depth_tests {
    use super::{Ctx, Drawn, Host, block, families, formula_zoom, highlight_of, laid_out};
    use crate::canvas_view::{CanvasFile, CardKind};
    use crate::config::Config;
    use crate::document::{Block, Document, Inline, parse, parse_page};
    use crate::embed::Embedded;
    use crate::formats::{self, Content};
    use crate::nesting::{MOST, MOST_EMBEDDED, samples};
    use gpui_design_system::Palette;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{
        AnyElement, Context, FontStyle, FontWeight, IntoElement, ParentElement as _, Render,
        Styled as _, TestAppContext, Window, div, hsla,
    };
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;

    const INK: &str = "#000000";
    /// The main thread's stack on Linux.
    const STACK: usize = 8 * 1024 * 1024;

    /// A document drawn whole, and whether it was.
    struct Page(Arc<Document>, Rc<Cell<bool>>);

    impl Host for Page {
        fn link_clicked(&mut self, _: String) {}
        fn follow(&mut self, _: &str, _: &mut Window, _: &mut Context<Self>) {}
        fn summary_clicked(&mut self, _: &str, _: &mut Context<Self>) {}
        fn copy(&mut self, _: String, _: &str, _: &mut Context<Self>) {}
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (theme, config, drawn) = (Palette::base(), Config::default(), Drawn::default());
            // Told to assistive technology too: each level lays out more elements then.
            let ctx = Ctx::new(&theme, &config, 1., &drawn, None, cx).telling(true);
            let blocks: Vec<AnyElement> = self.0.blocks.iter().map(|b| block(&ctx, b)).collect();
            self.1.set(true);
            div().size_full().flex().flex_col().children(blocks)
        }
    }

    fn is_drawn(doc: Arc<Document>) {
        let draw = move || {
            let mut cx = TestAppContext::single();
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
            });
            let drawn = Rc::new(Cell::new(false));
            let page = Page(doc, drawn.clone());
            cx.add_window_view(move |_, _| page);
            cx.quit();
            assert!(drawn.get());
        };
        let thread = std::thread::Builder::new().stack_size(STACK);
        thread.spawn(draw).unwrap().join().unwrap();
    }

    fn folder(name: &str) -> PathBuf {
        let name = format!("rature-depth-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// On a slide, whose text is larger, formulas are larger as much.
    #[test]
    fn a_formula_follows_the_size_of_its_text() {
        assert_eq!(formula_zoom(1.5, None), 1.5);
        assert_eq!(formula_zoom(1., Some((16., 24.))), 1.);
        assert_eq!(formula_zoom(0.5, Some((32., 45.))), 1.);
    }

    /// A formula of a page is drawn at the very size it is seen at, once it was.
    #[test]
    fn a_formula_is_drawn_at_the_size_it_is_seen_at() {
        let mut cx = TestAppContext::single();
        cx.update(|cx| {
            gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
        });
        let doc = Arc::new(parse("Inline $x-y=z$.\n\n$$\na+b\n$$\n", INK, None));
        let page = Page(doc.clone(), Rc::new(Cell::new(false)));
        let (_, window) = cx.add_window_view(move |_, _| page);
        window.run_until_parked();
        let scale = window.update(|window, _| window.scale_factor());
        let mut formulas = Vec::new();
        for block in &doc.blocks {
            match block {
                Block::Picture(picture) => formulas.push(picture),
                Block::Paragraph(inlines) => {
                    formulas.extend(inlines.iter().filter_map(|inline| match inline {
                        Inline::Math(picture) => Some(picture),
                        _ => None,
                    }));
                }
                _ => {}
            }
        }
        assert_eq!(formulas.len(), 2);
        for picture in formulas {
            let side = |side: f32| (side * scale).round() as u32;
            assert_eq!(
                picture.sharp.as_ref().unwrap().last_size(),
                Some((side(picture.width), side(picture.height)))
            );
        }
        cx.quit();
    }

    /// The issue's note: each emphasis asks for an italic, in a font that has one.
    const EMPHASIS: &str = "Plain, *slanted*, **bold**, ***both***, *`code`*.";

    /// `block` is [`EMPHASIS`], drawn slanted where it is emphasised and nowhere else.
    fn is_slanted(block: &Block) {
        let Block::Paragraph(inlines) = block else {
            panic!("not a paragraph")
        };
        // GPUI's test text system slants no font: the one that comes with Rature is borrowed.
        let cx = TestAppContext::single();
        let (text, pieces, _) = laid_out(inlines);
        let families = families(&pieces, &Config::default(), cx.text_system());
        let fonts: Vec<(&str, &str)> = families
            .iter()
            .map(|(range, family)| (&text[range.clone()], family.as_str()))
            .collect();
        assert_eq!(
            fonts,
            [
                ("slanted", "Geist"),
                ("both", "Geist"),
                ("code", "Geist Mono")
            ]
        );
        let (theme, link) = (Palette::base(), hsla(0., 0., 0., 1.));
        for (range, marks) in &pieces {
            let piece = &text[range.clone()];
            let style = highlight_of(marks, &theme, link);
            let slanted = ["slanted", "both", "code"].contains(&piece);
            let bold = ["bold", "both"].contains(&piece);
            assert_eq!(style.font_style, slanted.then_some(FontStyle::Italic));
            assert_eq!(style.font_weight, bold.then_some(FontWeight::BOLD));
        }
        cx.quit();
    }

    #[test]
    fn an_emphasis_is_slanted_in_a_note_a_card_and_an_embed() {
        is_slanted(&parse(EMPHASIS, INK, None).blocks[0]);

        let card = serde_json::json!({
            "id": "a", "type": "text", "text": EMPHASIS,
            "x": 0, "y": 0, "width": 200, "height": 100,
        });
        let canvas = serde_json::json!({ "nodes": [card], "edges": [] }).to_string();
        let file = CanvasFile::read_beside(&canvas, INK, None, None).unwrap();
        let CardKind::Text(doc) = &file.cards[0].kind else {
            panic!("not a text card")
        };
        is_slanted(&doc.blocks[0]);

        let folder = folder("emphasis");
        let note = folder.join("note.md");
        std::fs::write(&note, EMPHASIS).unwrap();
        // The note a file card shows.
        let loaded = formats::load_card(&note, INK, None).unwrap();
        let Content::Markdown(doc) = loaded.content else {
            panic!("not a note")
        };
        is_slanted(&doc.blocks[0]);
        // The note a page embeds.
        let page = parse_page("![[note]]\n", INK, &folder.join("page.md"), None);
        let Block::Embed(embed) = &page.blocks[0] else {
            panic!("not an embed")
        };
        let Embedded::Note { doc, .. } = &embed.shown else {
            panic!("not a note")
        };
        is_slanted(&doc.blocks[0]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Two emphases that touch are one range: their text, one run, would take no font from two.
    #[test]
    fn emphases_that_touch_share_their_font() {
        let doc = parse("*one\ntwo ~~three~~*", INK, None);
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("not a paragraph")
        };
        let cx = TestAppContext::single();
        let (text, pieces, _) = laid_out(inlines);
        assert!(pieces.len() > 1);
        let families = families(&pieces, &Config::default(), cx.text_system());
        assert_eq!(families.len(), 1);
        assert_eq!(families[0].0, 0..text.len());
        cx.quit();
    }

    #[test]
    fn a_note_nested_deep_is_drawn() {
        let alerts: String = (1..=60)
            .map(|level| format!("{}[!NOTE]\n", "> ".repeat(level)))
            .collect();
        for source in [
            samples::list(60),
            samples::list(300),
            samples::list(1000),
            samples::quote(60),
            samples::quote(5000),
            samples::quote(100_000),
            samples::hidden_quote(2000),
            samples::marks(500),
            "- > ".repeat(40) + "deep",
            "[^a]: ".repeat(40) + "deep",
            samples::sections(500, "deep\n"),
            alerts,
        ] {
            is_drawn(Arc::new(parse(&source, INK, None)));
        }
    }

    #[test]
    fn a_canvas_s_cards_nested_deep_are_drawn() {
        let folder = folder("cards");
        for source in [
            samples::list(60),
            samples::list(300),
            samples::list(1000),
            samples::quote(5000),
        ] {
            let card = serde_json::json!({
                "id": "a", "type": "text", "text": source,
                "x": 0, "y": 0, "width": 200, "height": 100,
            });
            let canvas = serde_json::json!({ "nodes": [card], "edges": [] }).to_string();
            let file = CanvasFile::read_beside(&canvas, INK, None, None).unwrap();
            let CardKind::Text(doc) = &file.cards[0].kind else {
                panic!("not a text card")
            };
            is_drawn(doc.clone());
            // The note a file card shows.
            let note = folder.join("note.md");
            std::fs::write(&note, &source).unwrap();
            let loaded = formats::load_card(&note, INK, None).unwrap();
            let Content::Markdown(doc) = loaded.content else {
                panic!("not a note")
            };
            is_drawn(doc);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The deepest a page goes: each note down to its bound, in lists, in sections or in both, the
    /// next embedded at its bottom.
    #[test]
    fn notes_embedded_at_the_bottom_of_each_other_are_drawn() {
        let folder = folder("embeds");
        for halves in 0..=2 {
            let holding = |levels: usize, note: &str| {
                let sections = levels * halves / 2;
                let inside = match levels - sections {
                    0 => format!("![[{note}]]\n"),
                    lists => {
                        let above = samples::list(lists - 1);
                        format!("{above}{}- ![[{note}]]\n", "  ".repeat(lists - 1))
                    }
                };
                samples::sections(sections, &inside)
            };
            std::fs::write(folder.join("a.md"), holding(MOST_EMBEDDED, "b")).unwrap();
            std::fs::write(folder.join("b.md"), holding(MOST_EMBEDDED, "c")).unwrap();
            let last = samples::sections(30 * halves, &samples::list(60));
            std::fs::write(folder.join("c.md"), last).unwrap();
            let page = holding(MOST, "a");
            let doc = parse_page(&page, INK, &folder.join("page.md"), None);
            // The last note is there, down to what it shows as it is written.
            assert_eq!(doc.embedded.len(), 3);
            is_drawn(Arc::new(doc));
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
