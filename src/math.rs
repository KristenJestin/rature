use std::sync::{Arc, Mutex, MutexGuard};

use gpui_kit::{
    App, Bounds, Corners, DevicePixels, EntityId, Pixels, RenderImage, SvgRenderer, Window, point,
    px, size,
};
use image::{Frame, RgbaImage};
use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_svg::{SvgOptions, render_to_svg};
use ratex_types::{color::Color, display_item::DisplayList, math_style::MathStyle};

use crate::diagram::{SCALE, guard, picture};
use crate::document::Picture;

/// Pixels per em: a little above the text so a formula reads at the same weight.
const INLINE_EM: f64 = 18.0;
const DISPLAY_EM: f64 = 22.0;
/// The room around a display formula.
const DISPLAY_PADDING: f64 = 4.0;

/// How thick the bar of a `+`, a `-` or a fraction is, in em: under a pixel at the text's size.
const BAR: f32 = 0.04;
/// How many times larger than shown a formula with thin bars is drawn before each pixel is
/// averaged: the rasterizer alone tells a quarter of a pixel's height, and can miss a bar.
const FINER: u32 = 4;
/// The largest a formula or a diagram is drawn, in device pixels, across or down: GPUI's own
/// bound.
const MOST: u32 = 8192;
/// And in all, 32 MB of them: about what a 4K screen shows. A diagram zoomed in goes past it, and
/// is drawn smaller, then stretched.
const MOST_IN_ALL: f32 = (8 * 1024 * 1024) as f32;
/// How many sizes of a formula or a diagram are kept drawn, those shown now apart: all of them are.
const KEPT: usize = 4;

/// Draws `source` in the colour `ink` (`#rrggbb`).
pub fn render(source: &str, display: bool, ink: &str) -> Result<Picture, String> {
    guard("formula", source, || draw(source, display, ink))
}

fn draw(source: &str, display: bool, ink: &str) -> Result<Picture, String> {
    let list = laid_out(source, display, ink)?;
    let em = if display { DISPLAY_EM } else { INLINE_EM };
    let padding = if display { DISPLAY_PADDING } else { 0.0 };
    let options = SvgOptions {
        font_size: em * SCALE as f64,
        padding: padding * SCALE as f64,
        embed_glyphs: true,
        ..SvgOptions::default()
    };
    let svg = render_to_svg(&list, &options);
    let width = list.width * em + 2.0 * padding;
    let height = (list.height + list.depth) * em + 2.0 * padding;
    let mut picture = picture(svg, width as f32, height as f32);
    picture.depth = (list.depth * em + padding) as f32;
    picture.sharp = Some(Arc::new(Sharp::new(em as f32)));
    Ok(picture)
}

fn laid_out(source: &str, display: bool, ink: &str) -> Result<DisplayList, String> {
    let ast = ratex_parser::parse(source).map_err(|e| e.to_string())?;
    let style = if display {
        MathStyle::Display
    } else {
        MathStyle::Text
    };
    let color = Color::parse(ink).ok_or_else(|| format!("{ink} is not a colour"))?;
    let tree = layout(
        &ast,
        &LayoutOptions::default().with_style(style).with_color(color),
    );
    validate_layout(&tree)?;
    Ok(to_display_list(&tree))
}

/// A formula or a diagram drawn at the very size it is seen at, in device pixels. Given its SVG,
/// GPUI draws it several times larger and has the graphics card shrink it, which looks at four
/// pixels of the large drawing for each one shown and skips the others: the bar of a `-`, or the
/// line of an arrow, could fall between those it looks at, and vanish.
pub struct Sharp {
    /// Pixels per em at zoom 1; a diagram's, those that make a bar as thick as its lines.
    em: f32,
    drawings: Mutex<Drawings>,
}

struct Drawing {
    size: (u32, u32),
    image: Arc<RenderImage>,
    /// The views that show it, or did when last looked at ([`Drawings::begins`]).
    shown: Vec<EntityId>,
}

#[derive(Default)]
struct Drawings {
    /// The one seen last at the end.
    drawn: Vec<Drawing>,
    /// Whether one is being drawn: one at a time, so that a zoom draws only what it can show.
    asked: bool,
    /// The views to draw again once it is.
    waiting: Vec<EntityId>,
    /// The views being painted, whose drawings are looked at.
    painted: Vec<EntityId>,
}

impl Sharp {
    fn new(em: f32) -> Self {
        Self {
            em,
            drawings: Mutex::default(),
        }
    }

    /// Of a diagram whose thinnest lines are `line` pixels thick at zoom 1.
    pub fn of_lines(line: f32) -> Self {
        Self::new(line / BAR)
    }

    /// Of an SVG that is an image's file: drawn as it is, nothing of it shown stronger, from half
    /// its size up.
    pub fn of_image() -> Self {
        Self::of_lines(2.)
    }

    fn drawings(&self) -> MutexGuard<'_, Drawings> {
        self.drawings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The sizes kept drawn.
    #[cfg(test)]
    pub fn sizes(&self) -> Vec<(u32, u32)> {
        self.drawings()
            .drawn
            .iter()
            .map(|drawn| drawn.size)
            .collect()
    }

    /// The size it was seen at last.
    #[cfg(test)]
    pub fn last_size(&self) -> Option<(u32, u32)> {
        self.drawings().drawn.last().map(|drawn| drawn.size)
    }
}

impl Drawings {
    /// `view` is painted. Past [`KEPT`], the drawings it shows are told from those it no longer
    /// does: whether [`Drawings::ended`] is to be called once its frame is painted.
    fn begins(&mut self, view: EntityId) -> bool {
        if self.drawn.len() <= KEPT || self.painted.contains(&view) {
            return false;
        }
        for drawing in &mut self.drawn {
            drawing.shown.retain(|shown| *shown != view);
        }
        self.painted.push(view);
        true
    }

    /// The frame of `view` is painted: the drawings let go.
    fn ended(&mut self, view: EntityId) -> Vec<Arc<RenderImage>> {
        self.painted.retain(|painted| *painted != view);
        self.let_go()
    }

    /// Past [`KEPT`], lets go of the drawings no view shows, those seen last kept. One still shown
    /// would be asked again at once, and push another out: without end.
    fn let_go(&mut self) -> Vec<Arc<RenderImage>> {
        let mut gone = Vec::new();
        while self.drawn.len() > KEPT
            && let Some(ix) = self.drawn.iter().position(|one| one.shown.is_empty())
        {
            gone.push(self.drawn.remove(ix).image);
        }
        gone
    }

    /// The drawing to show `view` at `wanted`, another size's meanwhile, and whether the one
    /// wanted is to be drawn now.
    fn at(&mut self, wanted: (u32, u32), view: EntityId) -> (Option<Arc<RenderImage>>, bool) {
        let found = self.drawn.iter().position(|one| one.size == wanted);
        if let Some(ix) = found {
            let drawing = self.drawn.remove(ix);
            self.drawn.push(drawing);
        }
        let image = self.drawn.last_mut().map(|drawing| {
            if !drawing.shown.contains(&view) {
                drawing.shown.push(view);
            }
            drawing.image.clone()
        });
        if found.is_some() {
            return (image, false);
        }
        if !self.waiting.contains(&view) {
            self.waiting.push(view);
        }
        let ask = !self.asked;
        self.asked = true;
        (image, ask)
    }

    /// What was asked is drawn, or could not be: the drawings let go for it, and the views to
    /// draw again. None are when it failed: they would ask for it again, and again.
    fn done(
        &mut self,
        size: (u32, u32),
        image: Option<Arc<RenderImage>>,
    ) -> (Vec<Arc<RenderImage>>, Vec<EntityId>) {
        self.asked = false;
        let waiting = std::mem::take(&mut self.waiting);
        let Some(image) = image else {
            return (Vec::new(), Vec::new());
        };
        // Shown by those that waited, until they are painted and tell.
        self.drawn.push(Drawing {
            size,
            image,
            shown: waiting.clone(),
        });
        (self.let_go(), waiting)
    }
}

#[cfg(test)]
thread_local! {
    /// How many drawings were made.
    pub(crate) static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Paints the formula or the diagram `picture`, seen at `zoom`, in `bounds`: a pixel of its drawing for each of
/// the screen's. The drawing is made off the main thread; one of another size stands in for it
/// meanwhile, if any.
pub fn paint(
    picture: &Picture,
    zoom: f32,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(sharp) = &picture.sharp else {
        return;
    };
    let natural = picture.width * zoom;
    if natural <= 0. || picture.height <= 0. {
        return;
    }
    // Wider than the page, it is shrunk to it; under a pixel, that is only rounding.
    let room = f32::from(bounds.size.width);
    let shrunk = if room > natural - 1. {
        1.
    } else {
        room / natural
    };
    let scale = window.scale_factor();
    let seen = zoom * shrunk * scale;
    let (width, height) = drawn_size(picture.width * seen, picture.height * seen);
    let view = window.current_view();
    let begins = sharp.drawings().begins(view);
    if begins {
        let sharp = sharp.clone();
        // Run once the window is drawn.
        cx.defer(move |cx| {
            let gone = sharp.drawings().ended(view);
            drop_all(gone, cx);
        });
    }
    let (image, ask) = sharp.drawings().at((width, height), view);
    if ask {
        let (sharp, svg) = (sharp.clone(), picture.image.clone());
        let renderer = cx.svg_renderer();
        let em = sharp.em * seen;
        let drawn = cx
            .background_executor()
            .spawn(async move { rasterize(&renderer, svg.bytes(), width, height, em) });
        cx.spawn(async move |cx| {
            let image = drawn.await;
            #[cfg(test)]
            MADE.set(MADE.get() + 1);
            let (gone, waiting) = sharp.drawings().done((width, height), image);
            cx.update(|cx| {
                drop_all(gone, cx);
                for view in waiting {
                    cx.notify(view);
                }
            });
        })
        .detach();
    }
    let Some(image) = image else {
        return;
    };
    // On whole device pixels, or each pixel shown would mix two of the drawing's.
    let snapped = |at: Pixels| px((f32::from(at) * scale).round() / scale);
    let side = |side: f32| px((side * seen).round().max(1.) / scale);
    let at = Bounds::new(
        point(snapped(bounds.origin.x), snapped(bounds.origin.y)),
        size(side(picture.width), side(picture.height)),
    );
    window
        .paint_image(at, at, Corners::default(), image, 0, false)
        .ok();
}

/// Lets the windows go of the drawings `gone`, their textures with them.
fn drop_all(gone: Vec<Arc<RenderImage>>, cx: &mut App) {
    for image in gone {
        cx.drop_image(image, None);
    }
}

/// The whole device pixels a formula or a diagram seen `width` by `height` of them is drawn in:
/// as many, or fewer in the same proportions past the bounds.
fn drawn_size(width: f32, height: f32) -> (u32, u32) {
    let most = MOST as f32;
    let fit = (most / width.max(height))
        .min((MOST_IN_ALL / (width * height)).sqrt())
        .min(1.);
    let side = |side: f32| ((side * fit).round() as u32).clamp(1, MOST);
    (side(width), side(height))
}

/// The formula or the diagram `svg` drawn `width` by `height` device pixels, `em` of them to an
/// em. A bar thinner than a pixel covers only a part of those it crosses, and would be as faint:
/// what is partly covered is then shown stronger, the more so the thinner the bars are, as text
/// is.
/// Draws: call it off the main thread.
fn rasterize(
    renderer: &SvgRenderer,
    svg: &[u8],
    width: u32,
    height: u32,
    em: f32,
) -> Option<Arc<RenderImage>> {
    let bar = BAR * em;
    let finer = if bar < 2. && width.max(height) <= MOST / FINER {
        FINER
    } else {
        1
    };
    let side = |side: u32| i32::try_from(side * finer).ok().map(DevicePixels);
    let exact = gpui_kit::SvgSize::ExactSize(size(side(width)?, side(height)?));
    let large = renderer
        .render_parsed(&renderer.parse_svg(svg).ok()?, exact)
        .ok()?;
    if finer == 1 {
        return Some(large);
    }
    let strength = bar.clamp(0.5, 1.);
    let from = large.as_bytes(0)?;
    let across = (width * finer) as usize;
    let finer = finer as usize;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height as usize {
        for x in 0..width as usize {
            // GPUI's pixels keep their colour apart from their alpha, which weighs it here.
            let (mut color, mut alpha) = ([0_f32; 3], 0_f32);
            for row in y * finer..(y + 1) * finer {
                let start = (row * across + x * finer) * 4;
                for pixel in from.get(start..start + finer * 4)?.chunks_exact(4) {
                    let weight = f32::from(pixel[3]);
                    alpha += weight;
                    for (sum, part) in color.iter_mut().zip(pixel) {
                        *sum += f32::from(*part) * weight;
                    }
                }
            }
            let covered = alpha / (255 * finer * finer) as f32;
            pixels.extend(color.map(|sum| (sum / alpha.max(1.)).round() as u8));
            pixels.push((covered.powf(strength) * 255.).round() as u8);
        }
    }
    let buffer = RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

/// What the screen shows of `picture` seen at `seen` device pixels per pixel: its width, and its
/// pixels from 0 to 1, blue first, the colour apart from the alpha. With no drawing of its own,
/// it is GPUI's, shrunk as the graphics card does: the four pixels around the middle of each one
/// shown, and no other.
#[cfg(test)]
pub fn on_screen(picture: &Picture, seen: f32) -> (usize, Vec<[f32; 4]>) {
    let renderer = SvgRenderer::new(Arc::new(()));
    let (width, height) = drawn_size(picture.width * seen, picture.height * seen);
    let image = match &picture.sharp {
        Some(sharp) => {
            let em = sharp.em * seen;
            rasterize(&renderer, picture.image.bytes(), width, height, em).unwrap()
        }
        None => renderer
            .render_single_frame(picture.image.bytes(), 1.)
            .unwrap(),
    };
    let (across, down) = (
        i32::from(image.size(0).width) as usize,
        i32::from(image.size(0).height) as usize,
    );
    let from = image.as_bytes(0).unwrap();
    let near = |i: usize, to: usize, from: usize| {
        let at = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).max(0.);
        let low = (at as usize).min(from - 1);
        (low, (low + 1).min(from - 1), at - low as f32)
    };
    let (width, height) = (width as usize, height as usize);
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let (top, bottom, lower) = near(y, height, down);
        for x in 0..width {
            let (left, right, along) = near(x, width, across);
            pixels.push(std::array::from_fn(|part| {
                let at = |x: usize, y: usize| f32::from(from[(y * across + x) * 4 + part]) / 255.;
                let mix = |a: f32, b: f32, t: f32| a * (1. - t) + b * t;
                mix(
                    mix(at(left, top), at(right, top), along),
                    mix(at(left, bottom), at(right, bottom), along),
                    lower,
                )
            }));
        }
    }
    (width, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratex_types::display_item::DisplayItem;

    const INK: &str = "#c0caf5";
    /// The least alpha a sign is seen at.
    const SEEN: u8 = 80;
    /// Device pixels per pixel at zoom 1: a card zoomed out, the default size, a zoom in, a
    /// scaled screen, and both.
    const SIZES: [f32; 9] = [0.4, 0.5, 0.68, 0.83, 1., 1.25, 1.46, 2., 3.];

    /// The alpha of each pixel of a formula, as shown.
    struct Shown {
        width: usize,
        height: usize,
        alpha: Vec<u8>,
    }

    impl Shown {
        fn of(image: &RenderImage) -> Self {
            let size = image.size(0);
            Self {
                width: i32::from(size.width) as usize,
                height: i32::from(size.height) as usize,
                alpha: image
                    .as_bytes(0)
                    .unwrap()
                    .chunks_exact(4)
                    .map(|p| p[3])
                    .collect(),
            }
        }

        fn at(&self, x: usize, y: usize) -> u8 {
            self.alpha[y * self.width + x]
        }

        /// Shrunk to `width` by `height` as the graphics card does: the four pixels around the
        /// middle of each one shown, and no other.
        fn shrunk(&self, width: usize, height: usize) -> Self {
            let near = |i: usize, to: usize, from: usize| {
                let at = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).max(0.);
                let low = (at as usize).min(from - 1);
                (low, (low + 1).min(from - 1), at - low as f32)
            };
            let mut alpha = Vec::new();
            for y in 0..height {
                let (top, bottom, down) = near(y, height, self.height);
                for x in 0..width {
                    let (left, right, along) = near(x, width, self.width);
                    let mix = |a: u8, b: u8, t: f32| f32::from(a) * (1. - t) + f32::from(b) * t;
                    let above = mix(self.at(left, top), self.at(right, top), along);
                    let below = mix(self.at(left, bottom), self.at(right, bottom), along);
                    alpha.push((above * (1. - down) + below * down).round() as u8);
                }
            }
            Self {
                width,
                height,
                alpha,
            }
        }
    }

    fn renderer() -> SvgRenderer {
        SvgRenderer::new(Arc::new(()))
    }

    fn shown(source: &str, display: bool, seen: f32) -> Shown {
        let picture = render(source, display, INK).unwrap();
        let (width, height) = drawn_size(picture.width * seen, picture.height * seen);
        let em = picture.sharp.as_ref().unwrap().em * seen;
        let image = rasterize(&renderer(), picture.image.bytes(), width, height, em).unwrap();
        let shown = Shown::of(&image);
        assert_eq!(
            (shown.width, shown.height),
            (width as usize, height as usize)
        );
        shown
    }

    /// How many signs `source` has, and what is not seen of them in `shown`: each of their
    /// horizontal bars, on both sides of their upright, and that upright.
    fn signs(source: &str, display: bool, shown: &Shown) -> (usize, Vec<String>) {
        let list = laid_out(source, display, INK).unwrap();
        let padding = if display {
            DISPLAY_PADDING / DISPLAY_EM
        } else {
            0.
        };
        let em = shown.width as f64 / (list.width + 2. * padding);
        // The pixels whose middle is between two places of the formula, in em.
        let between = |from: f64, to: f64, most: usize| -> Vec<usize> {
            (0..most)
                .filter(|i| (from..to).contains(&((*i as f64 + 0.5) / em - padding)))
                .collect()
        };
        let (mut count, mut lost) = (0, Vec::new());
        for item in &list.items {
            let DisplayItem::GlyphPath {
                x,
                y,
                scale,
                char_code,
                ..
            } = item
            else {
                continue;
            };
            let sign = char::from_u32(*char_code).unwrap();
            let (bars, upright) = match sign {
                '\u{2212}' => (1, false),
                '+' => (1, true),
                '±' | '∓' => (2, true),
                _ => continue,
            };
            count += 1;
            let rows = between(y - 0.8 * scale, y + 0.3 * scale, shown.height);
            for (from, to) in [(0.14, 0.31), (0.46, 0.63)] {
                let columns = between(x + from * scale, x + to * scale, shown.width);
                // Apart from each other by a row left empty, at least.
                for column in columns {
                    let seen: Vec<bool> =
                        rows.iter().map(|y| shown.at(column, *y) >= SEEN).collect();
                    let first = usize::from(seen.first() == Some(&true));
                    let found = first + seen.windows(2).filter(|w| !w[0] && w[1]).count();
                    if found != bars {
                        lost.push(format!("{sign}: {found} bars of {bars} at column {column}"));
                    }
                }
            }
            if upright {
                let columns = between(x + 0.28 * scale, x + 0.5 * scale, shown.width);
                let seen = rows
                    .iter()
                    .filter(|y| columns.iter().any(|x| shown.at(*x, **y) >= SEEN))
                    .count();
                if (seen as f64) < 0.35 * scale * em {
                    lost.push(format!("{sign}: its upright, {seen} rows"));
                }
            }
        }
        (count, lost)
    }

    fn all_seen(source: &str, count: usize) {
        for display in [false, true] {
            for size in SIZES {
                let (found, lost) = signs(source, display, &shown(source, display, size));
                assert_eq!(found, count, "{source}");
                assert!(lost.is_empty(), "{source} at {size}: {lost:?}");
            }
        }
    }

    #[test]
    fn a_minus_between_letters_is_seen_at_every_size() {
        all_seen("x-y=z", 1);
    }

    #[test]
    fn a_plus_is_seen_at_every_size() {
        all_seen("a+b", 1);
        all_seen("a^2+b^2", 1);
    }

    #[test]
    fn a_leading_minus_is_seen_at_every_size() {
        all_seen("-1", 1);
    }

    #[test]
    fn plus_minus_and_minus_plus_are_seen_at_every_size() {
        all_seen(r"\pm", 1);
        all_seen(r"\mp", 1);
        all_seen(r"a \pm b \mp c", 2);
    }

    /// Why GPUI is not given the SVG itself: what it draws, shrunk as it shows it.
    #[test]
    fn a_minus_is_lost_when_a_large_drawing_is_shrunk() {
        let picture = render("x-y=z", false, INK).unwrap();
        let large = renderer()
            .render_single_frame(picture.image.bytes(), 1.)
            .unwrap();
        let (width, height) = drawn_size(picture.width, picture.height);
        let shrunk = Shown::of(&large).shrunk(width as usize, height as usize);
        let (_, lost) = signs("x-y=z", false, &shrunk);
        assert!(!lost.is_empty());
    }

    #[test]
    fn a_formula_keeps_its_colours() {
        let picture = render(r"\color{#ff0000}{\blacksquare}", false, INK).unwrap();
        let (width, height) = drawn_size(picture.width, picture.height);
        let image = rasterize(&renderer(), picture.image.bytes(), width, height, 18.).unwrap();
        let bytes = image.as_bytes(0).unwrap();
        assert!(bytes.chunks_exact(4).any(|p| p == [0, 0, 255, 255]));
    }

    #[test]
    fn a_large_drawing_is_bounded_in_its_proportions() {
        assert_eq!(drawn_size(700.4, 120.6), (700, 121));
        assert_eq!(drawn_size(0.2, 0.2), (1, 1));
        assert_eq!(drawn_size(16384., 200.), (8192, 100));
        assert_eq!(drawn_size(8192., 4096.), (4096, 2048));
    }

    #[test]
    fn a_size_is_drawn_once_and_another_stands_in_for_it() {
        let image = || Some(Arc::new(RenderImage::new(Vec::<Frame>::new())));
        let (one, two) = (EntityId::from(1), EntityId::from(2));
        let mut drawings = Drawings::default();
        let (shown, ask) = drawings.at((10, 10), one);
        assert!(shown.is_none() && ask);
        let (shown, ask) = drawings.at((20, 20), two);
        assert!(shown.is_none() && !ask);
        let (gone, waiting) = drawings.done((10, 10), image());
        assert!(gone.is_empty());
        assert_eq!(waiting, [one, two]);
        let (shown, ask) = drawings.at((10, 10), one);
        assert!(shown.is_some() && !ask);
        let (shown, ask) = drawings.at((20, 20), two);
        assert!(shown.is_some() && ask);
        // It could not be drawn: nothing is drawn again for it, which would ask again.
        assert!(drawings.done((20, 20), None).1.is_empty());
        assert!(drawings.at((20, 20), two).1);
    }

    #[test]
    fn only_the_sizes_seen_last_are_kept() {
        let image = || Some(Arc::new(RenderImage::new(Vec::<Frame>::new())));
        let view = EntityId::from(1);
        let mut drawings = Drawings::default();
        for side in 1..=KEPT as u32 {
            assert!(drawings.done((side, side), image()).0.is_empty());
        }
        assert!(!drawings.at((1, 1), view).1);
        assert_eq!(drawings.done((9, 9), image()).0.len(), 1);
        assert!(!drawings.at((1, 1), view).1);
        assert!(drawings.at((2, 2), view).1);
    }

    /// Paints `view`, which shows a drawing at each of the `sides`, until all are drawn: how many
    /// were.
    fn painted(drawings: &mut Drawings, view: EntityId, sides: &[u32]) -> usize {
        for made in 0..20 {
            let (mut begins, mut asked) = (false, None);
            for &side in sides {
                begins |= drawings.begins(view);
                if drawings.at((side, side), view).1 {
                    asked = Some((side, side));
                }
            }
            if begins {
                drawings.ended(view);
            }
            let Some(size) = asked else {
                return made;
            };
            let image = Arc::new(RenderImage::new(Vec::<Frame>::new()));
            drawings.done(size, Some(image));
        }
        panic!("drawn without end")
    }

    #[test]
    fn every_size_shown_is_kept_and_the_others_are_let_go() {
        let (one, two) = (EntityId::from(1), EntityId::from(2));
        let mut drawings = Drawings::default();
        assert_eq!(painted(&mut drawings, one, &[1, 2, 3, 4, 5, 6]), 6);
        assert_eq!(painted(&mut drawings, one, &[1, 2, 3, 4, 5, 6]), 0);
        // Another view's are kept beside, and push none of the first's out.
        assert_eq!(painted(&mut drawings, two, &[7, 8, 9]), 3);
        assert_eq!(painted(&mut drawings, one, &[1, 2, 3, 4, 5, 6]), 0);
        assert_eq!(painted(&mut drawings, two, &[7, 8, 9]), 0);
        assert_eq!(drawings.drawn.len(), 9);
        // No longer shown by either, they go.
        assert_eq!(painted(&mut drawings, one, &[1]), 0);
        assert_eq!(drawings.drawn.len(), KEPT);
        assert_eq!(painted(&mut drawings, two, &[7, 8, 9]), 0);
    }
}
