//! A slide as it is drawn: from its Markdown, in the deck's theme and font, at any size. The slide
//! editor, its list, the full screen and the presenter's view all draw it here, so that what is
//! edited is what is shown. A slide is laid out in Marp's own pixels (1280 by 720, or 960 by 720),
//! then drawn at the scale asked for: GPUI has no transform for a subtree, so every length is
//! multiplied.
//!
//! A canvas a slide shows is read as one a note embeds is ([`crate::embed`]), and drawn on a board
//! of its own at each place the slide is ([`crate::slide_canvas`]).

use std::cell::RefCell;
use std::collections::HashSet;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::canvas_view::{Area, CanvasFile};
use crate::config::Config;
use crate::document::{self, Block, Document, Draw, ImageFile, Inline};
use crate::embed::{Embed, Embedded, Page};
use crate::render::{self, Ctx, Drawn, Host, Wanted};
use crate::slide_canvas::Art;
use crate::slide_themes::{self as themes, Face, Theme};
use crate::slides::{Deck, Layout, Media, Part, Side, Slide};
use gpui_design_system::Palette;

/// The room on each side of a slide's text, above it, and under it, where the footer is.
const PAD: f32 = 84.;
const TOP: f32 = 70.;
const FOOT: f32 = 96.;
/// The lines' height, against the text's size.
const LINE: f32 = 1.42;
const TITLE_LINE: f32 = 1.12;
/// The room between a title and the text under it, and between two columns.
const UNDER_TITLE: f32 = 34.;
const BETWEEN: f32 = 56.;
/// The widest the caption of a full-slide image is, and the room on each side of its text over a
/// canvas.
const CAPTION_WIDE: f32 = 760.;
const CAPTION_PAD: f32 = 18.;
/// The lowest a canvas in the text is drawn, and its share of the text's height when it is not
/// alone in it.
const CANVAS_LOWEST: f32 = 180.;
const CANVAS_SHARED: f32 = 0.6;

/// What a slide shows, read from its Markdown off the main thread.
pub struct SlideDoc {
    /// What it was read from: the same text read again is not read twice.
    key: Vec<String>,
    title: Document,
    body: Document,
    right: Document,
    header: Document,
    footer: Document,
    /// What its background images show, in their order.
    behind: Vec<Behind>,
    /// Its canvases that are drawn: the place of each among them, its file, and what it holds.
    pub canvases: Vec<(usize, PathBuf, Arc<CanvasFile>)>,
    /// The canvases' files as they were when they were read, an empty path for one refused: another
    /// now, and the slide is read again.
    seen: Vec<(PathBuf, Stamp)>,
    /// The files watched for its canvases, those their links lead to with them.
    watched: Vec<PathBuf>,
}

/// What a background image shows.
enum Behind {
    /// None for one of the web.
    Image(Option<ImageFile>),
    Canvas(Box<Embed>),
}

/// What tells a file from what it was: its device and inode, its size, and when it last changed;
/// none when it is not there.
type Stamp = Option<(u64, u64, u64, i64, i64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((
        meta.dev(),
        meta.ino(),
        meta.size(),
        meta.ctime(),
        meta.ctime_nsec(),
    ))
}

impl SlideDoc {
    /// Whether its canvases are still what was read.
    fn is_fresh(&self) -> bool {
        let mut seen = self.seen.iter();
        seen.all(|(path, was)| !path.as_os_str().is_empty() && stamp(path) == *was)
    }
}

/// A deck and all its slides show.
pub struct DeckFile {
    pub deck: Deck,
    pub docs: Vec<Arc<SlideDoc>>,
}

impl DeckFile {
    /// Reads the deck `text`, its images and its canvases looked for from `folder`, not outside
    /// `shown` nor the vault, as a page's are. The slides `before` had already are kept, unless a
    /// canvas of theirs changed on disk. It parses, draws formulas and reads files: call it off the
    /// main thread.
    pub fn read(
        text: String,
        folder: Option<&Path>,
        shown: Option<&Path>,
        before: Option<&Self>,
    ) -> Self {
        let deck = Deck::read(text);
        let theme = Theme::of(&deck.settings.theme).0;
        let docs = (0..deck.slides.len())
            .map(|ix| {
                let slide = &deck.slides[ix];
                let ink = render::hex(palette(theme, slide).text);
                let title = deck.field(ix, Part::Title);
                let title = match title.is_empty() {
                    true => title,
                    false => format!("# {title}"),
                };
                let mut key = vec![
                    ink.clone(),
                    title,
                    deck.field(ix, Part::Body),
                    deck.field(ix, Part::Right),
                    slide.look.header.clone(),
                    slide.look.footer.clone(),
                    deck.definitions.clone(),
                ];
                key.extend(slide.media.iter().map(|media| media.url.clone()));
                let kept = before
                    .into_iter()
                    .flat_map(|before| &before.docs)
                    .find(|doc| doc.key == key && doc.is_fresh());
                if let Some(doc) = kept {
                    return doc.clone();
                }
                // Its canvases are bounded as a page's are, the slide being one.
                let page = folder.map(|folder| Page::new(folder, shown));
                let seen = RefCell::new(Vec::new());
                let read = |text: &str| {
                    let text = format!("{text}\n\n{}", deck.definitions);
                    let mut doc = document::parse_card(&text, &ink, folder, shown);
                    if let Some(page) = &page {
                        // As it is before it is read: changed meanwhile, it is read again.
                        let mut note = |path: Option<&Path>| {
                            let path = path.unwrap_or(Path::new(""));
                            seen.borrow_mut().push((path.to_path_buf(), stamp(path)));
                        };
                        document::read_canvases(&mut doc.blocks, &ink, page, &mut note);
                    }
                    doc
                };
                let behind = |media: &Media| {
                    let page = read(&format!("![]({})", bracketed(&media.url)));
                    let shown = page.blocks.into_iter().find_map(|block| match block {
                        Block::Image { file, .. } => Some(Behind::Image(file)),
                        Block::Embed(embed) => Some(Behind::Canvas(embed)),
                        _ => None,
                    });
                    shown.unwrap_or(Behind::Image(None))
                };
                let (title, body, right) = (read(&key[1]), read(&key[2]), read(&key[3]));
                let (header, footer) = (read(&key[4]), read(&key[5]));
                let behind: Vec<Behind> = slide.media.iter().map(behind).collect();
                let mut canvases = Vec::new();
                document::canvases(&body.blocks, &mut canvases);
                document::canvases(&right.blocks, &mut canvases);
                canvases.extend(behind.iter().filter_map(|behind| match behind {
                    Behind::Canvas(embed) => match (&embed.shown, &embed.path) {
                        (Embedded::Canvas { file, board }, Some(path)) => {
                            Some((*board, path.clone(), file.clone()))
                        }
                        _ => None,
                    },
                    Behind::Image(_) => None,
                }));
                Arc::new(SlideDoc {
                    title,
                    body,
                    right,
                    header,
                    footer,
                    behind,
                    canvases,
                    seen: seen.take(),
                    watched: page.as_ref().map(Page::watched).unwrap_or_default(),
                    key,
                })
            })
            .collect();
        Self { deck, docs }
    }

    /// The files of its canvases: one of them changed, and the deck is read again.
    pub fn watched(&self) -> HashSet<PathBuf> {
        let watched = self.docs.iter().flat_map(|doc| &doc.watched);
        watched.cloned().collect()
    }

    /// This deck with the canvases of its slides as `read`, the file read again since, has them;
    /// none when they are the same.
    pub fn with_canvases_of(&self, read: &Self) -> Option<Self> {
        let mut changed = false;
        let docs = self.docs.iter().map(|doc| {
            let mut others = read.docs.iter();
            match others.find(|other| other.key == doc.key && other.seen != doc.seen) {
                Some(newer) => {
                    changed = true;
                    newer.clone()
                }
                None => doc.clone(),
            }
        });
        let docs = docs.collect();
        changed.then(|| Self {
            deck: self.deck.clone(),
            docs,
        })
    }

    /// The size of the place the `nth` canvas of the slide `ix` has, in Marp's pixels, when it is
    /// a background: one in the text has the height the text leaves it.
    pub fn place(&self, ix: usize, nth: usize) -> Option<(f32, f32)> {
        let behind = &self.docs[ix].behind;
        behind.iter().find(|behind| match behind {
            Behind::Canvas(embed) => {
                matches!(embed.shown, Embedded::Canvas { board, .. } if board == nth)
            }
            Behind::Image(_) => false,
        })?;
        let (width, height) = self.size();
        let share = match side_of(&self.deck.slides[ix]) {
            Side::Whole => 1.,
            Side::Left(share) | Side::Right(share) => share,
        };
        Some((width * share / behind.len() as f32, height))
    }

    pub fn theme(&self) -> &'static Theme {
        Theme::of(&self.deck.settings.theme).0
    }

    pub fn face(&self) -> &'static Face {
        Face::of(&self.deck.settings.font)
    }

    /// A slide's size, in Marp's pixels.
    pub fn size(&self) -> (f32, f32) {
        let width = match self.deck.settings.narrow {
            true => themes::NARROW,
            false => themes::WIDE,
        };
        (width, themes::HEIGHT)
    }

    /// The scale that shows a slide whole in `width` by `height`.
    pub fn fit(&self, width: f32, height: f32) -> f32 {
        let (w, h) = self.size();
        (width / w).min(height / h).max(0.01)
    }

    /// The colours of the slide `ix`.
    pub fn palette(&self, ix: usize) -> Palette {
        palette(self.theme(), &self.deck.slides[ix])
    }

    /// Asks for what the slides show that is drawn off the main thread: `of` finds it in the view.
    pub fn fill<T: 'static>(
        &self,
        drawn: &mut Drawn,
        of: fn(&mut T) -> &mut Drawn,
        cx: &mut Context<T>,
    ) {
        let mut wanted = Wanted::default();
        for doc in &self.docs {
            for page in [&doc.body, &doc.right] {
                document::diagrams(&page.blocks, &mut wanted.diagrams);
                document::code_blocks(&page.blocks, &mut wanted.code);
            }
        }
        let font = self.face().families(cx.text_system()).1.to_string();
        let theme = self.theme().palette(None, None);
        drawn.fill_in(wanted, &[], of, &theme, font, cx);
    }
}

/// How high a canvas in a text `wide` is drawn, in Marp's pixels: as its cards are, `all`, within
/// `most`.
fn canvas_height(all: Option<Area>, wide: f32, most: f32) -> f32 {
    let aspect = all.map_or(0., |all| all.height / all.width.max(1.));
    let height = wide * aspect;
    match height.is_finite() {
        true => height.clamp(CANVAS_LOWEST.min(most), most),
        false => most,
    }
}

/// Where the slide's background images are: Marp takes the last `left` or `right` for all of them.
fn side_of(slide: &Slide) -> Side {
    let mut sides = slide.media.iter().rev().map(|media| media.side);
    sides
        .find(|side| *side != Side::Whole)
        .unwrap_or(Side::Whole)
}

fn bracketed(url: &str) -> String {
    match url.contains([' ', '(', ')']) {
        true => format!("<{url}>"),
        false => url.to_string(),
    }
}

fn palette(theme: &Theme, slide: &Slide) -> Palette {
    let color = |css: &Option<String>| css.as_deref().and_then(themes::color);
    theme.palette(color(&slide.look.color), color(&slide.look.background))
}

/// What the slide editor puts around the pieces of the slide it edits; nothing elsewhere.
pub trait Dress {
    /// The field `part`, `wide` in Marp's pixels, `drawn` from its Markdown, none when it is empty.
    fn field(&self, _part: Part, _wide: f32, drawn: Option<AnyElement>) -> Option<AnyElement> {
        drawn
    }

    /// The place of the slide's image, `drawn` when it has one.
    fn image(&self, drawn: Option<AnyElement>) -> Option<AnyElement> {
        drawn
    }
}

/// A slide shown, not edited.
pub struct Plain;

impl Dress for Plain {}

/// The size of a field's text, and its line's height, in Marp's pixels.
fn lettering(part: Part, layout: Layout) -> (f32, f32) {
    let (size, line) = match (part, layout) {
        (Part::Title, Layout::Title) => (themes::BIG_TITLE, TITLE_LINE),
        (Part::Title, Layout::Image) => (themes::CAPTION, TITLE_LINE),
        (Part::Title, _) => (themes::TITLE, TITLE_LINE),
        (_, Layout::Title) => (themes::SUBTITLE, LINE),
        _ => (themes::TEXT, LINE),
    };
    (size, size * line)
}

/// The text of a field, as it is typed too: its size, its font, its weight and its line.
pub fn styled(part: Part, layout: Layout, file: &DeckFile, scale: f32, cx: &App) -> Div {
    let (head, text) = file.face().families(cx.text_system());
    let font = match part {
        Part::Title => head,
        _ => text,
    };
    let (size, line) = lettering(part, layout);
    div()
        .w_full()
        .font_family(font)
        .text_size(px(size * scale))
        .line_height(px(line * scale))
        .when(part == Part::Title, |d| d.font_weight(FontWeight::SEMIBOLD))
}

/// The slide `ix` of `file` at `scale`, its size in window pixels being the deck's times it.
pub fn slide<H: Host>(
    file: &DeckFile,
    ix: usize,
    scale: f32,
    art: Art,
    dress: &dyn Dress,
    telling: bool,
    cx: &Context<H>,
) -> AnyElement {
    let (slide, doc) = (&file.deck.slides[ix], &file.docs[ix]);
    let theme = file.palette(ix);
    let config = file.face().config(cx.global::<Config>(), cx.text_system());
    let mut ctx = Ctx::new(&theme, &config, scale, art.drawn, None, cx).telling(telling);
    ctx.boards = art.boards.of(art.spot, ix);
    ctx.grows = true;
    let ctx = ctx;
    let layout = slide.layout();
    let (width, height) = file.size();
    let at = |v: f32| px(v * scale);
    let set_as = |part: Part| {
        let (size, line) = lettering(part, layout);
        ctx.set_in(size, line);
    };

    // The room the text has beside an image.
    let (mut left, mut right) = (0., 0.);
    if layout != Layout::Image {
        for media in &slide.media {
            match media.side {
                Side::Left(share) => left = width * share,
                Side::Right(share) => right = width * share,
                Side::Whole => {}
            }
        }
        if layout == Layout::ImageText && slide.media.is_empty() {
            right = width * 0.42;
        }
    }
    let room = width - left - right;
    let pad = PAD.min(room * 0.12);
    let wide = room - 2. * pad;
    let over_canvas =
        layout == Layout::Image && matches!(doc.behind.first(), Some(Behind::Canvas(_)));
    let over_image = layout == Layout::Image && !slide.media.is_empty() && !over_canvas;
    // Each text is told its room (`Ctx::across`): broken for its box on screen, a line that just
    // fits it would break in a thumbnail and not full screen.
    let title_wide = match layout {
        Layout::Image if over_canvas => wide.min(CAPTION_WIDE) - 2. * CAPTION_PAD,
        Layout::Image => wide.min(CAPTION_WIDE),
        _ => wide,
    };

    let title = (!doc.title.blocks.is_empty()).then(|| {
        set_as(Part::Title);
        let blocks = doc.title.blocks.iter().map(|block| match block {
            Block::Heading(_, inlines) => {
                let text = render::flow(&ctx, inlines).into_any_element();
                render::tell(&ctx, block, None, text)
            }
            other => render::block(&ctx, other),
        });
        let styled = styled(Part::Title, layout, file, scale, cx);
        ctx.across(Some(title_wide), || styled.children(blocks))
            .into_any_element()
    });
    let under = match doc.title.blocks.is_empty() {
        true => 0.,
        false => themes::TITLE * TITLE_LINE + UNDER_TITLE,
    };
    let text = |part: Part, page: &Document, wide: f32| {
        // A canvas alone in the text has all its height.
        let most = (height - TOP - FOOT - under)
            * match page.blocks.len() {
                1 => 1.,
                _ => CANVAS_SHARED,
            };
        let content = (!page.blocks.is_empty()).then(|| {
            set_as(part);
            let blocks = page.blocks.iter().map(|block| {
                let headline = match block {
                    Block::Heading(level, inlines) => (*level, inlines),
                    Block::Embed(embed) => {
                        let Embedded::Canvas { file, board } = &embed.shown else {
                            return render::block(&ctx, block);
                        };
                        let high = ctx.px(canvas_height(file.all, wide, most));
                        let board = render::board(&ctx, embed, *board, high);
                        return render::tell(&ctx, block, None, board.into_any_element());
                    }
                    other => return render::block(&ctx, other),
                };
                let element = self::headline(&ctx, file, headline.0, headline.1, cx);
                set_as(part);
                render::tell(&ctx, block, None, element)
            });
            let column = styled(part, layout, file, scale, cx)
                .flex()
                .flex_col()
                .gap(at(16.));
            ctx.across(Some(wide), || column.children(blocks))
                .into_any_element()
        });
        dress.field(part, wide, content)
    };
    let title = dress.field(Part::Title, title_wide, title);

    let inner = div()
        .absolute()
        .left(at(left + pad))
        .w(at(room - 2. * pad))
        .flex()
        .flex_col();

    let content = match layout {
        Layout::Title => inner
            .top_0()
            .h(at(height))
            .justify_center()
            .gap(at(26.))
            .child(
                div()
                    .flex_none()
                    .w(at(72.))
                    .h(at(5.))
                    .rounded(at(3.))
                    .bg(theme.acc),
            )
            .children(title)
            .children(
                text(Part::Body, &doc.body, wide)
                    .map(|line| div().w_full().text_color(theme.mute).child(line)),
            ),
        Layout::Image => inner
            .bottom(at(TOP))
            .w(at(wide.min(CAPTION_WIDE)))
            .when(over_image, |d| d.text_color(white()))
            // On a canvas, it would be read among the cards.
            .when(over_canvas && title.is_some(), |d| {
                d.px(at(CAPTION_PAD))
                    .py(at(10.))
                    .rounded(at(10.))
                    .bg(theme.bg.opacity(0.88))
            })
            .children(title),
        Layout::Columns => {
            let half = (wide - BETWEEN) / 2.;
            let column = |field: Option<AnyElement>| {
                div()
                    .flex_1()
                    .min_w_0()
                    .border_t(at(2.))
                    .border_color(theme.line)
                    .pt(at(22.))
                    .children(field)
            };
            inner
                .top(at(TOP))
                .h(at(height - TOP - FOOT))
                .gap(at(36.))
                .children(title)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .gap(at(BETWEEN))
                        .child(column(text(Part::Body, &doc.body, half)))
                        .child(column(text(Part::Right, &doc.right, half))),
                )
        }
        Layout::Text | Layout::ImageText => inner
            .top(at(TOP))
            .h(at(height - TOP - FOOT))
            .gap(at(UNDER_TITLE))
            .children(title)
            .children(text(Part::Body, &doc.body, wide))
            // A marker for columns left in a slide of another layout loses nothing.
            .children(match doc.right.blocks.is_empty() {
                true => None,
                false => text(Part::Right, &doc.right, wide),
            }),
    };

    let quiet = match over_image {
        true => white().opacity(0.78),
        false => theme.mute,
    };
    let margin = |page: &Document, wide: f32| {
        let line = page.blocks.iter().find_map(|block| match block {
            Block::Paragraph(inlines) | Block::Heading(_, inlines) => Some(inlines),
            _ => None,
        })?;
        ctx.set_in(themes::FOOTER, themes::FOOTER * LINE);
        Some(ctx.across(Some(wide), || render::flow(&ctx, line)))
    };
    let number = slide
        .look
        .paginate
        .shows()
        .then(|| format!("{} / {}", slide.page, slide.pages));
    let beside = number.as_ref().map_or(0., |number| {
        ctx.wide(number, &config.font, themes::FOOTER / config.font_size)
    });
    let foot = div()
        .absolute()
        .left(at(left + pad))
        .w(at(room - 2. * pad))
        .bottom(at(30.))
        .flex()
        .justify_between()
        .text_size(at(themes::FOOTER))
        .line_height(at(themes::FOOTER * 1.4))
        .text_color(quiet)
        .child(div().min_w_0().children(margin(&doc.footer, wide - beside)))
        .child(div().flex_none().children(number));
    let header = margin(&doc.header, wide).map(|line| {
        div()
            .absolute()
            .left(at(left + pad))
            .w(at(room - 2. * pad))
            .top(at(26.))
            .text_size(at(themes::FOOTER))
            .line_height(at(themes::FOOTER * 1.4))
            .text_color(quiet)
            .child(line)
    });

    let page = div()
        .id(("slide", ix))
        .relative()
        .flex_none()
        .w(at(width))
        .h(at(height))
        .overflow_hidden()
        .bg(theme.bg)
        .text_color(theme.text)
        .font_family(config.font.clone())
        .children(backgrounds(file, ix, scale, art, dress, H::STILL))
        .when(over_image, |d| {
            // A caption reads on any picture.
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .w_full()
                    .h(at(height * 0.4))
                    .bg(linear_gradient(
                        0.,
                        linear_color_stop(black().opacity(0.6), 0.),
                        linear_color_stop(black().opacity(0.), 1.),
                    )),
            )
        })
        .child(content)
        .children(header)
        .child(foot);
    render::scaled(scale, page).into_any_element()
}

/// A headline of a slide's text, in the titles' font and the theme's accent.
fn headline<H: Host>(
    ctx: &Ctx<H>,
    file: &DeckFile,
    level: u8,
    inlines: &[Inline],
    cx: &App,
) -> AnyElement {
    let size = if level == 1 { 42. } else { 34. };
    ctx.set_in(size, size * 1.2);
    render::flow(ctx, inlines)
        .font_family(file.face().families(cx.text_system()).0)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(ctx.px(size))
        .line_height(ctx.px(size * 1.2))
        .text_color(ctx.theme.acc)
        .into_any_element()
}

/// The slide's background images, side by side when several share a place, as Marp puts them; an
/// empty place where the layout waits for one.
fn backgrounds(
    file: &DeckFile,
    ix: usize,
    scale: f32,
    art: Art,
    dress: &dyn Dress,
    still: bool,
) -> Vec<AnyElement> {
    let (slide, doc) = (&file.deck.slides[ix], &file.docs[ix]);
    let theme = &file.palette(ix);
    let (width, _) = file.size();
    let layout = slide.layout();
    let place = |side: Side| {
        let share = match side {
            Side::Whole => 1.,
            Side::Left(share) | Side::Right(share) => share,
        };
        div()
            .absolute()
            .top_0()
            .h_full()
            .w(px(width * share * scale))
            .map(|d| match side {
                Side::Right(_) => d.right_0(),
                _ => d.left_0(),
            })
            .flex()
            .overflow_hidden()
    };
    if slide.media.is_empty() {
        let side = match layout {
            Layout::Image => Side::Whole,
            Layout::ImageText => Side::Right(0.42),
            _ => return Vec::new(),
        };
        let empty = dress.image(None);
        return empty
            .map(|empty| place(side).bg(theme.card).child(empty).into_any_element())
            .into_iter()
            .collect();
    }
    let boards = art.boards.of(art.spot, ix);
    let images = slide.media.iter().zip(&doc.behind).enumerate();
    let row = place(side_of(slide)).children(images.map(|(nth, (media, behind))| {
        let shown = match behind {
            Behind::Image(image) => picture(nth, media, image.as_ref(), scale, theme),
            Behind::Canvas(embed) => match &embed.shown {
                Embedded::Canvas { board, .. } => {
                    let board = boards.and_then(|boards| boards.get(board));
                    div()
                        .id(("behind", nth))
                        .relative()
                        .size_full()
                        .children(board.map(|(_, board)| board.clone()))
                        .when(still, |d| d.child(render::still()))
                        .into_any_element()
                }
                Embedded::Broken(why) => not_drawn(&media.url, why.clone(), scale, theme),
                _ => not_drawn(&media.url, "It is not shown here.".into(), scale, theme),
            },
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(shown)
    }));
    dress
        .image(Some(row.into_any_element()))
        .into_iter()
        .collect()
}

/// A background image, filling its place or whole in it; why it is not drawn when it is not.
fn picture(
    nth: usize,
    media: &Media,
    image: Option<&ImageFile>,
    scale: f32,
    theme: &Palette,
) -> AnyElement {
    let fit = match media.contain {
        true => ObjectFit::Contain,
        false => ObjectFit::Cover,
    };
    match image.map(|image| &image.draw) {
        Some(Draw::Image(image)) => img(image.clone())
            .size_full()
            .object_fit(fit)
            .into_any_element(),
        Some(Draw::Frames(frames)) => img(frames.clone())
            .size_full()
            .object_fit(fit)
            .id(("background", nth))
            .into_any_element(),
        Some(Draw::Refused(_)) | None => not_drawn(&media.url, why_not(image), scale, theme),
    }
}

/// Why the background `image` is not drawn; none was read of one of the web.
fn why_not(image: Option<&ImageFile>) -> String {
    match image.map(|image| &image.draw) {
        Some(Draw::Refused(why)) => why.clone(),
        _ => "An image of the web is not fetched.".to_string(),
    }
}

/// In the place of what the slide's `url` names, `why` it is not drawn.
fn not_drawn(url: &str, why: String, scale: f32, theme: &Palette) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p(px(24. * scale))
        .gap(px(8. * scale))
        .bg(theme.card)
        .text_size(px(20. * scale))
        .line_height(px(28. * scale))
        .child(div().text_color(theme.fail).child(url.to_string()))
        .child(div().text_color(theme.mute).child(why))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui_kit's own `test` attribute would come with it.
    use super::{Arc, Behind, Block, DeckFile, Draw, Embedded, canvas_height, why_not};
    use crate::canvas_view::Area;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    const PLAN: &str = r#"{"nodes":[{"id":"a","type":"text","text":"Seeds","x":0,"y":0,"width":200,"height":100}],"edges":[]}"#;
    const GROWN: &str = r#"{"nodes":[{"id":"a","type":"text","text":"Seeds","x":0,"y":0,"width":200,"height":100},{"id":"b","type":"text","text":"Beds","x":300,"y":0,"width":200,"height":100}],"edges":[]}"#;

    /// A deck of a slide for each of `slides`.
    fn deck(slides: &[&str]) -> String {
        format!("---\nmarp: true\n---\n\n{}\n", slides.join("\n\n---\n\n"))
    }

    /// How many cards each canvas of the slide `ix` has.
    fn cards(file: &DeckFile, ix: usize) -> Vec<usize> {
        let canvases = file.docs[ix].canvases.iter();
        canvases.map(|(.., canvas)| canvas.cards.len()).collect()
    }

    /// Why the canvas of the slide `ix` is not drawn, behind it or in its text.
    fn why(file: &DeckFile, ix: usize) -> Option<String> {
        let doc = &file.docs[ix];
        let shown = match (doc.behind.first(), doc.body.blocks.first()) {
            (Some(Behind::Canvas(embed)), _) | (None, Some(Block::Embed(embed))) => &embed.shown,
            _ => panic!("no canvas on {ix}"),
        };
        match shown {
            Embedded::Broken(why) => Some(why.clone()),
            _ => None,
        }
    }

    #[test]
    fn a_canvas_s_link_is_read_as_a_canvas_from_the_deck_s_folder() {
        let folder = folder("canvas");
        std::fs::create_dir_all(folder.join("boards")).unwrap();
        std::fs::write(folder.join("boards/my plan.canvas"), PLAN).unwrap();
        let link = "(<boards/my plan.canvas>)";
        let text = deck(&[
            &format!("![]{link}"),
            &format!("![bg]{link}"),
            &format!("# Plan\n\n![bg right:42%]{link}\n\nBeside it"),
            &format!("- One\n\n  ![]{link}\n\n![]{link}"),
            "![](boards/my%20plan.canvas)",
            "![[boards/my plan.canvas]]",
            "# None",
        ]);
        let file = DeckFile::read(text, Some(&folder), None, None);
        for (ix, shown) in [1, 1, 1, 2, 1, 1, 0].into_iter().enumerate() {
            assert_eq!(cards(&file, ix), vec![1; shown], "slide {ix}");
        }
        // The places of a slide's canvases among them are not the same one.
        let canvases = &file.docs[3].canvases;
        assert_ne!(canvases[0].0, canvases[1].0);
        // In the place its layout has for an image; in the text, as high as the text lets it.
        assert_eq!(file.place(1, 0), Some((1280., 720.)));
        assert_eq!(file.place(2, 0), Some((1280. * 0.42, 720.)));
        assert_eq!(file.place(0, 0), None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_canvas_out_of_the_folder_is_refused_even_through_a_link() {
        let top = folder("outside");
        let garden = top.join("garden");
        std::fs::create_dir_all(&garden).unwrap();
        std::fs::write(top.join("private.canvas"), PLAN).unwrap();
        std::fs::write(garden.join("plan.canvas"), PLAN).unwrap();
        symlink(top.join("private.canvas"), garden.join("leak.canvas")).unwrap();
        symlink(garden.join("plan.canvas"), garden.join("near.canvas")).unwrap();
        let text = deck(&[
            "![bg](../private.canvas)",
            "![](../private.canvas)",
            "![bg](leak.canvas)",
            "![](leak.canvas)",
            "![bg](near.canvas)",
            "![](near.canvas)",
        ]);
        // Beside the folder shown, then in a vault.
        for vault in [false, true] {
            let shown = (!vault).then_some(garden.as_path());
            if vault {
                std::fs::create_dir(garden.join(".obsidian")).unwrap();
            }
            let file = DeckFile::read(text.clone(), Some(&garden), shown, None);
            for ix in 0..4 {
                let why = why(&file, ix).expect("refused");
                assert!(why.contains("outside"), "{ix}: {why}");
                assert!(cards(&file, ix).is_empty());
            }
            for ix in 4..6 {
                assert_eq!(why(&file, ix), None);
                assert_eq!(cards(&file, ix), [1]);
            }
            // Nor is its folder watched.
            let real = std::fs::canonicalize(&garden).unwrap();
            let inside = |path: &Path| path.starts_with(&garden) || path.starts_with(&real);
            assert!(file.watched().iter().all(|path| inside(path)));
        }
        // With neither, nothing says what holds the deck: beside it, as an image is.
        std::fs::remove_dir(garden.join(".obsidian")).unwrap();
        let alone = DeckFile::read(text, Some(&garden), None, None);
        assert_eq!(cards(&alone, 0), [1]);
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_canvas_missing_or_that_is_none_says_so_in_its_place() {
        let folder = folder("broken");
        std::fs::write(folder.join("torn.canvas"), "{\"nodes\": [").unwrap();
        std::fs::write(folder.join("bytes.canvas"), [0, 159, 146, 150]).unwrap();
        std::fs::write(folder.join("empty.canvas"), "{}").unwrap();
        std::fs::create_dir(folder.join("folder.canvas")).unwrap();
        let names = ["gone", "torn", "bytes", "folder"];
        let behind = names.map(|name| format!("![bg]({name}.canvas)"));
        let inside = names.map(|name| format!("![]({name}.canvas)"));
        let mut slides: Vec<&str> = behind.iter().chain(&inside).map(String::as_str).collect();
        slides.push("![bg](empty.canvas)");
        let file = DeckFile::read(deck(&slides), Some(&folder), None, None);
        for ix in 0..8 {
            // By the name in its link: the audience is not told of the folders it is in.
            let why = why(&file, ix).expect("not drawn");
            assert!(why.contains(&format!("{}.canvas", names[ix % 4])), "{why}");
            assert!(!why.contains(&*folder.to_string_lossy()), "{why}");
            assert!(cards(&file, ix).is_empty());
        }
        // Nothing on it is no fault.
        assert_eq!(cards(&file, 8), [0]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_slide_is_read_again_once_its_canvas_changed_and_no_other() {
        let folder = folder("follows");
        let plan = folder.join("plan.canvas");
        std::fs::write(&plan, PLAN).unwrap();
        let text = deck(&["![bg](plan.canvas)", "# Beds", "![](later.canvas)"]);
        let read =
            |before: Option<&DeckFile>| DeckFile::read(text.clone(), Some(&folder), None, before);
        let before = read(None);
        assert!(before.watched().contains(&plan));
        assert!(before.watched().contains(&folder.join("later.canvas")));
        let same = read(Some(&before));
        for ix in 0..3 {
            assert!(Arc::ptr_eq(&before.docs[ix], &same.docs[ix]));
        }
        assert!(before.with_canvases_of(&read(None)).is_none());
        std::fs::write(&plan, GROWN).unwrap();
        std::fs::write(folder.join("later.canvas"), PLAN).unwrap();
        let now = read(Some(&before));
        assert_eq!((cards(&now, 0), cards(&now, 2)), (vec![2], vec![1]));
        assert!(Arc::ptr_eq(&before.docs[1], &now.docs[1]));
        // The deck open takes them from the file read again.
        let open = before.with_canvases_of(&read(None)).expect("changed");
        assert_eq!((cards(&open, 0), cards(&open, 2)), (vec![2], vec![1]));
        assert!(Arc::ptr_eq(&before.docs[1], &open.docs[1]));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_canvas_in_the_text_is_as_high_as_its_cards_within_its_slide() {
        let all = |width, height| {
            Some(Area {
                x: 0.,
                y: 0.,
                width,
                height,
            })
        };
        assert_eq!(canvas_height(all(1000., 300.), 1000., 554.), 300.);
        assert_eq!(canvas_height(all(1000., 10.), 1000., 554.), 180.);
        assert_eq!(canvas_height(all(100., 4000.), 1000., 554.), 554.);
        assert_eq!(canvas_height(all(1., f32::INFINITY), 1000., 554.), 554.);
        assert_eq!(canvas_height(None, 1000., 554.), 180.);
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let folder =
            std::env::temp_dir().join(format!("rature-slides-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_slide_s_images_are_found_and_checked_from_its_folder() {
        let folder = folder("images");
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"/>";
        std::fs::write(folder.join("my shelf.svg"), svg).unwrap();
        let text =
            "---\nmarp: true\n---\n\n![bg right](<my shelf.svg>)\n\n---\n\n![bg](gone.png)\n";
        let file = DeckFile::read(text.into(), Some(&folder), None, None);
        let draw = |ix: usize| match &file.docs[ix].behind[0] {
            Behind::Image(image) => image.as_ref().map(|image| &image.draw),
            Behind::Canvas(_) => None,
        };
        assert!(matches!(draw(0), Some(Draw::Image(_))));
        assert!(!matches!(draw(1), Some(Draw::Image(_) | Draw::Frames(_))));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_missing_image_of_a_slide_is_not_found_and_one_of_the_web_is_not_fetched() {
        let folder = folder("missing");
        let text = deck(&[
            "![bg](art/gone.png)",
            "![](art/gone.png)",
            "![bg](https://x.org/c.png)",
            "![](https://x.org/c.png)",
        ]);
        let file = DeckFile::read(text, Some(&folder), None, None);
        let behind = |ix: usize| match &file.docs[ix].behind[0] {
            Behind::Image(image) => why_not(image.as_ref()),
            Behind::Canvas(_) => panic!("a canvas"),
        };
        let inside = |ix: usize| match &file.docs[ix].body.blocks[0] {
            Block::Image { file, .. } => file.as_ref().map(|file| file.draw.clone()),
            _ => panic!("no image"),
        };
        let missing = "art/gone.png was not found.";
        assert_eq!(behind(0), missing);
        assert_eq!(inside(1), Some(Draw::Refused(missing.into())));
        // In the text, one of the web is its address alone, as in a note.
        assert_eq!(behind(2), "An image of the web is not fetched.");
        assert_eq!(inside(3), None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_of_a_slide_that_is_a_folder_is_named_as_its_link_writes_it() {
        let folder = folder("image-folder");
        std::fs::create_dir_all(folder.join("art/shelf.png")).unwrap();
        let text = deck(&["![bg](art/shelf.png)", "![](art/shelf.png)"]);
        let file = DeckFile::read(text, Some(&folder), None, None);
        let Behind::Image(behind) = &file.docs[0].behind[0] else {
            panic!("a canvas")
        };
        let Block::Image { file: inside, .. } = &file.docs[1].body.blocks[0] else {
            panic!("no image")
        };
        for image in [behind, inside] {
            let why = why_not(image.as_ref());
            assert_eq!(why, "It cannot be drawn: art/shelf.png is a folder.");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_card_of_a_slide_s_canvas_names_its_missing_file_as_the_canvas_does() {
        let folder = folder("card-missing");
        let board = r##"{"nodes":[{"id":"a","type":"file","file":"notes/gone.md","subpath":"#Beds","x":0,"y":0,"width":200,"height":100}],"edges":[]}"##;
        std::fs::write(folder.join("plan.canvas"), board).unwrap();
        let text = deck(&["![bg](plan.canvas)", "![](plan.canvas)"]);
        let file = DeckFile::read(text, Some(&folder), None, None);
        for ix in 0..2 {
            let (.., canvas) = &file.docs[ix].canvases[0];
            assert_eq!(canvas.cards[0].not_there(), "notes/gone.md is not there.");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_the_slide_that_changed_is_read_again() {
        let text = "---\nmarp: true\n---\n\n# A\n\n---\n\n# B\n";
        let before = DeckFile::read(text.into(), None, None, None);
        let now = DeckFile::read(text.replace("# B", "# C"), None, None, Some(&before));
        assert!(Arc::ptr_eq(&before.docs[0], &now.docs[0]));
        assert!(!Arc::ptr_eq(&before.docs[1], &now.docs[1]));
        // In another theme, its formulas take another ink.
        let paper = text.replace("marp: true", "marp: true\ntheme: paper");
        let now = DeckFile::read(paper, None, None, Some(&before));
        assert!(!Arc::ptr_eq(&before.docs[0], &now.docs[0]));
    }

    #[test]
    fn a_deck_keeps_its_ratio_whatever_the_screen() {
        let text = "---\nmarp: true\n---\n\n# A\n";
        let wide = DeckFile::read(text.into(), None, None, None);
        assert_eq!(wide.fit(1920., 1200.), 1.5);
        assert_eq!(wide.fit(2560., 1080.), 1.5);
        let narrow = text.replace("marp: true", "marp: true\nsize: 4:3");
        let narrow = DeckFile::read(narrow, None, None, None);
        assert_eq!(narrow.size(), (960., 720.));
        assert_eq!(narrow.fit(1920., 1080.), 1.5);
    }
}

/// A slide at the sizes it is drawn at, its text read back from the letters a window of GPUI's test
/// platform painted.
#[cfg(test)]
mod size_tests {
    use super::{Art, BETWEEN, DeckFile, Drawn, Host, PAD, Plain, slide, themes};
    use crate::cache::Slot;
    use crate::canvas_view::zoom_tests::{BOLD, Letters, letter, scenes, sum, words};
    use crate::config::Config;
    use crate::diagram::{DOWN, down};
    use crate::document::{Block, Document, Inline, Picture, parse};
    use crate::icons::Assets;
    use crate::render::cell_tests::{self, BESIDE, Middle, Row, SHORT, Set, TALL, misplaced};
    use crate::slide_canvas::{Boards, Spot};
    use gpui_kit::test::TestWindowExt as _;
    // Not the glob: gpui_kit's own `test` attribute would come with it.
    use gpui_kit::{
        AppContext as _, Context, HeadlessAppContext, IntoElement, ParentElement as _, Render,
        Styled as _, Window, WindowHandle, div, px, size,
    };
    use std::collections::BTreeMap;
    use std::sync::Arc;

    /// A thumbnail of the list, the slide edited, a full screen of 1920 px.
    const SIZES: [(Spot, f32); 3] = [(Spot::List, 0.125), (Spot::Stage, 0.703), (Spot::Show, 1.5)];

    /// A view that draws one slide.
    struct Screen {
        file: DeckFile,
        boards: Boards,
        drawn: Drawn,
        ix: usize,
        spot: Spot,
        scale: f32,
    }

    impl Host for Screen {
        fn link_clicked(&mut self, _: String) {}
        fn follow(&mut self, _: &str, _: &mut Window, _: &mut Context<Self>) {}
        fn summary_clicked(&mut self, _: &str, _: &mut Context<Self>) {}
        fn copy(&mut self, _: String, _: &str, _: &mut Context<Self>) {}
    }

    impl Render for Screen {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (ix, spot, scale) = (self.ix, self.spot, self.scale);
            self.boards.ready(&self.file, ix, spot, scale, cx);
            let art = Art {
                drawn: &self.drawn,
                boards: &self.boards,
                spot,
            };
            let slide = slide(&self.file, ix, scale, art, &Plain, false, cx);
            div().size_full().child(slide)
        }
    }

    /// Where each letter is painted, in the window's pixels: its left and its line's foot, by
    /// letter, in the order they are read.
    type Places = BTreeMap<char, Vec<(f32, f32)>>;

    struct Slides {
        cx: HeadlessAppContext,
        handle: WindowHandle<Screen>,
    }

    impl Slides {
        fn new(file: DeckFile) -> Self {
            let mut cx = HeadlessAppContext::with_asset_source(Arc::new(Letters), Arc::new(Assets));
            // A canvas's folder is watched on a thread of the system's.
            cx.allow_parking();
            cx.update(|cx| {
                gpui_design_system::init(gpui_design_system::Identity::new("Rature"), cx);
                cx.set_global(Config::default());
                cx.set_reduce_motion(true);
            });
            let screen = Screen {
                file,
                boards: Boards::default(),
                drawn: Drawn::default(),
                ix: 0,
                spot: Spot::Show,
                scale: 1.,
            };
            let handle = cx
                .open_window(size(px(2000.), px(1200.)), |_, cx| cx.new(|_| screen))
                .expect("a window");
            Self { cx, handle }
        }

        /// The slide `ix` at `scale`, once drawn `frames` times.
        fn at(&mut self, ix: usize, (spot, scale): (Spot, f32), frames: usize) -> Places {
            self.handle
                .update(&mut self.cx, |screen, _, cx| {
                    (screen.ix, screen.spot, screen.scale) = (ix, spot, scale);
                    cx.notify();
                })
                .expect("the slide");
            for _ in 0..frames {
                self.cx.run_until_parked();
                self.cx
                    .update_window(self.handle.into(), |_, window, cx| window.render_frame(cx))
                    .expect("the window");
            }
            let places = self.handle.update(&mut self.cx, |_, window, _| {
                let (mut places, pixel) = (Places::new(), window.scale_factor());
                for scene in scenes(window.painted_scene()) {
                    let mono = scene.monochrome_sprites.iter().map(|s| s.bounds);
                    let subpixel = scene.subpixel_sprites.iter().map(|s| s.bounds);
                    for bounds in mono.chain(subpixel) {
                        let (c, face) = letter(bounds.size);
                        // An icon is a sprite too, of no face a slide's text is written in.
                        if face > BOLD {
                            continue;
                        }
                        let foot = bounds.origin.y.0 + bounds.size.height.0;
                        let place = (bounds.origin.x.0 / pixel, foot / pixel);
                        places.entry(c).or_default().push(place);
                    }
                }
                for places in places.values_mut() {
                    places.sort_by(|a, b| (a.1, a.0).partial_cmp(&(b.1, b.0)).unwrap());
                }
                places
            });
            places.expect("the slide")
        }

        /// Where each formula of the slide drawn last is painted, in the window's pixels.
        fn formulas(&mut self) -> Vec<Painted> {
            let formulas = self.handle.update(&mut self.cx, |_, window, _| {
                let pixel = window.scale_factor();
                let scenes = scenes(window.painted_scene());
                let images = scenes.iter().flat_map(|scene| &scene.polychrome_sprites);
                // What a box clips is painted as an image too, of no size of its own.
                let images = images.filter(|image| image.tile.bounds.size.width.0 > 0);
                let painted = images.map(|image| Painted {
                    left: image.bounds.origin.x.0 / pixel,
                    top: image.bounds.origin.y.0 / pixel,
                    width: image.bounds.size.width.0 / pixel,
                    height: image.bounds.size.height.0 / pixel,
                });
                painted.collect()
            });
            formulas.expect("the slide")
        }
    }

    /// An image as it is painted: where, how many pixels wide what it is painted from is, and which
    /// drawing that is.
    #[derive(Debug)]
    struct Shown {
        at: Painted,
        from: f32,
        drawing: String,
    }

    /// The images of the slide drawn last, from the top down.
    fn images(screen: &mut Slides) -> Vec<Shown> {
        let images = screen.handle.update(&mut screen.cx, |_, window, _| {
            let pixel = window.scale_factor();
            let scenes = scenes(window.painted_scene());
            let images = scenes.iter().flat_map(|scene| &scene.polychrome_sprites);
            let images = images.filter(|image| image.tile.bounds.size.width.0 > 0);
            let shown = images.map(|image| Shown {
                at: Painted {
                    left: image.bounds.origin.x.0 / pixel,
                    top: image.bounds.origin.y.0 / pixel,
                    width: image.bounds.size.width.0 / pixel,
                    height: image.bounds.size.height.0 / pixel,
                },
                from: image.tile.bounds.size.width.0 as f32,
                drawing: format!("{:?}", image.tile.tile_id),
            });
            shown.collect::<Vec<_>>()
        });
        let mut images = images.expect("the slide");
        images.sort_by(|a, b| a.at.top.total_cmp(&b.at.top));
        images
    }

    /// A folder with the images the tests below put in a slide's text: `chip`, small, and `quay`,
    /// wider than the slide, each a PNG and an SVG, `pump.gif`, animated, and `torn.png`, which is
    /// no image.
    fn pictures(name: &str) -> std::path::PathBuf {
        use crate::animation::samples::{BLUE, RED, gif};
        let folder = std::env::temp_dir().join(format!("rature-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for (file, (wide, high)) in [("chip", CHIP), ("quay", QUAY)] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{wide}" height="{high}"><rect width="{wide}" height="{high}"/></svg>"#
            );
            std::fs::write(folder.join(format!("{file}.svg")), svg).unwrap();
            let png = image::RgbaImage::new(wide as u32, high as u32);
            png.save(folder.join(format!("{file}.png"))).unwrap();
        }
        let pump = gif(PUMP.0 as u32, PUMP.1 as u32, &[(RED, 100), (BLUE, 100)]);
        std::fs::write(folder.join("pump.gif"), pump).unwrap();
        std::fs::write(folder.join("torn.png"), "no image").unwrap();
        folder
    }

    /// How wide and high the images of [`pictures`] are.
    const CHIP: (f32, f32) = (160., 48.);
    const QUAY: (f32, f32) = (1600., 120.);
    const PUMP: (f32, f32) = (64., 48.);

    /// Checks that on a slide whose text is `text`, in a room `room` wide, its image is `size`
    /// times the scale at every scale, shrunk whole to its room if it is wider, or none if there
    /// is no `size`; and that it and the letters `v` are where they are at scale 1, times the
    /// scale: a pixel away at most.
    fn follows_its_image(name: &str, text: &str, room: f32, size: Option<(f32, f32)>) {
        let folder = pictures(name);
        let deck = format!("---\nmarp: true\n---\n\n{text}\n");
        let mut screen = Slides::new(DeckFile::read(deck, Some(&folder), None, None));
        let one = screen.at(0, (Spot::Preview, 1.), 4);
        let first = images(&mut screen);
        assert_eq!(first.len(), usize::from(size.is_some()), "{first:?}");
        assert!(!one[&'v'].is_empty(), "no text");
        let mut far = Vec::new();
        for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
            let places = screen.at(0, (spot, scale), 4);
            let (now, before) = (lines(&places, 'v'), lines(&one, 'v'));
            if now != before {
                far.push(format!("the text at {scale}: {now:?}, not {before:?}"));
            }
            let letters = places.get(&'v').into_iter().flatten();
            for (now, before) in letters.zip(&one[&'v']) {
                let place = (before.0 * scale, before.1 * scale);
                let away = (now.0 - place.0).abs().max((now.1 - place.1).abs());
                if away > 1. {
                    far.push(format!("the text at {scale}: at {now:?}, not {place:?}"));
                    break;
                }
            }
            let Some((width, height)) = size else {
                continue;
            };
            let shrunk = (room / width).min(1.) * scale;
            let shown = images(&mut screen);
            let [Shown { at, .. }] = &shown[..] else {
                panic!("at {scale}: {shown:?}");
            };
            let is = [at.left, at.top, at.width, at.height];
            let should = [
                first[0].at.left * scale,
                first[0].at.top * scale,
                width * shrunk,
                height * shrunk,
            ];
            if is
                .iter()
                .zip(should)
                .any(|(is, should)| (is - should).abs() > 1.)
            {
                far.push(format!("the image at {scale}: {is:?}, not {should:?}"));
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
        assert!(far.is_empty(), "{text:?}: {far:#?}");
    }

    #[test]
    fn a_png_in_a_slide_s_text_follows_the_slide_s_scale() {
        follows_its_image(
            "slide-png",
            "![](chip.png)\n\nvvvv vvvv",
            ACROSS,
            Some(CHIP),
        );
    }

    #[test]
    fn an_svg_in_a_slide_s_text_follows_the_slide_s_scale() {
        follows_its_image(
            "slide-svg",
            "![](chip.svg)\n\nvvvv vvvv",
            ACROSS,
            Some(CHIP),
        );
    }

    #[test]
    fn an_image_among_a_slide_s_text_follows_the_slide_s_scale() {
        let text = "# yyyy\n\noooo ![](chip.png) oooo\n\nvvvv vvvv";
        follows_its_image("slide-among", text, ACROSS, Some(CHIP));
    }

    #[test]
    fn an_image_wider_than_a_slide_s_text_is_as_wide_as_it_at_every_scale() {
        for file in ["quay.png", "quay.svg"] {
            let text = format!("![]({file})\n\nvvvv vvvv");
            follows_its_image("slide-wide", &text, ACROSS, Some(QUAY));
            let text = format!(
                "<!-- _class: two-columns -->\n\n![]({file})\n\nvvvv\n\n<!-- rature: column -->\n\njj"
            );
            follows_its_image("slide-column", &text, COLUMN, Some(QUAY));
        }
    }

    #[test]
    fn an_animation_in_a_slide_s_text_follows_the_slide_s_scale() {
        follows_its_image(
            "slide-gif",
            "![](pump.gif)\n\nvvvv vvvv",
            ACROSS,
            Some(PUMP),
        );
    }

    #[test]
    fn an_animation_in_a_slide_s_text_plays_at_every_scale() {
        let folder = pictures("slide-plays");
        let deck = "---\nmarp: true\n---\n\n![](pump.gif)\n";
        for size in SIZES {
            let file = DeckFile::read(deck.into(), Some(&folder), None, None);
            let mut screen = Slides::new(file);
            screen.cx.update(|cx| cx.set_reduce_motion(false));
            // GPUI plays nothing in a window left for another.
            let active = screen.handle.update(&mut screen.cx, |_, window, _| {
                window.activate_window();
            });
            active.expect("the window");
            screen.at(0, size, 2);
            let first = images(&mut screen).remove(0).drawing;
            // GPUI tells the frame to show from the time it is.
            let plays = (0..40).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(50));
                screen.at(0, size, 1);
                images(&mut screen).remove(0).drawing != first
            });
            assert!(plays, "still on its first frame at {}", size.1);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_text_under_an_image_a_slide_cannot_open_stays_under_it_at_every_scale() {
        for file in ["torn.png", "gone.png"] {
            let text = format!("![]({file})\n\nvvvv vvvv");
            follows_its_image("slide-torn", &text, ACROSS, None);
        }
    }

    #[test]
    fn an_svg_in_a_slide_s_text_is_drawn_in_the_pixels_it_is_seen_in() {
        let folder = pictures("slide-sharp");
        // The last slide shows one file at five widths at once.
        let deck = "---\nmarp: true\n---\n\n![](chip.svg)\n\n---\n\n![](quay.svg)\n\n---\n\n![](quay.svg)\n\n> ![](quay.svg)\n>\n> > ![](quay.svg)\n> >\n> > > ![](quay.svg)\n> > >\n> > > > ![](quay.svg)\n";
        let mut screen = Slides::new(DeckFile::read(deck.into(), Some(&folder), None, None));
        let mut blurred = Vec::new();
        for (ix, count) in [(0, 1), (1, 1), (2, 5)] {
            for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
                screen.at(ix, (spot, scale), 12);
                let shown = images(&mut screen);
                assert_eq!(shown.len(), count, "slide {ix} at {scale}: {shown:?}");
                for Shown { at, from, .. } in shown {
                    // Two of the screen's pixels to one of the window's.
                    let seen = at.width * 2.;
                    if (seen - from).abs() > 1. {
                        blurred.push(format!(
                            "slide {ix} at {scale}: {seen} pixels wide, from {from}"
                        ));
                    }
                }
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
        assert!(blurred.is_empty(), "{blurred:#?}");
    }

    /// The rows of the table `screen` shows, under its head.
    fn rows(screen: &mut Slides) -> Vec<Row> {
        let rows = screen.handle.update(&mut screen.cx, |_, window, _| {
            cell_tests::rows(&scenes(window.painted_scene()), window.scale_factor())
        });
        rows.expect("the slide")
    }

    /// A formula as it is painted.
    #[derive(Debug)]
    struct Painted {
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    }

    /// How far above the foot of the letters beside it the baseline of a formula is, at scale 1:
    /// [`Letters`] sit lower on their line than a real font's.
    const ABOVE: f32 = 7.6;

    impl Painted {
        /// How far its baseline is from where the letters beside it, whose foot is at `foot`, put
        /// it, when `picture` is drawn at `scale`.
        fn off_its_line(&self, picture: &Picture, foot: f32, scale: f32) -> f32 {
            let depth = picture.depth * self.width / picture.width;
            (foot - ABOVE * scale - (self.top + self.height - depth)).abs()
        }
    }

    /// The formula in a paragraph of `page`.
    fn formula(page: &Document) -> Option<&Picture> {
        page.blocks.iter().find_map(|block| match block {
            Block::Paragraph(inlines) => inlines.iter().find_map(|inline| match inline {
                Inline::Math(picture) => Some(picture),
                _ => None,
            }),
            _ => None,
        })
    }

    /// How many times larger a formula is in a slide's text than in a page's.
    const LARGER: f32 = themes::TEXT / 16.;
    /// How wide a slide's text is, and each of its two columns.
    const ACROSS: f32 = themes::WIDE - 2. * PAD;
    const COLUMN: f32 = (ACROSS - BETWEEN) / 2.;

    #[test]
    fn a_formula_wider_than_its_slide_or_its_column_is_drawn_whole_within_it_at_every_size() {
        let (long, medium) = (sum(30), sum(12));
        let columns = "<!-- _class: two-columns -->\n\n";
        let cases = [
            (long.clone(), PAD, ACROSS),
            (format!("qq {long}. qq"), PAD, ACROSS),
            (
                format!("{columns}qq {medium}. qq\n\n<!-- rature: column -->\n\njj"),
                PAD,
                COLUMN,
            ),
            (
                format!("{columns}jj\n\n<!-- rature: column -->\n\nqq {medium}. qq"),
                PAD + COLUMN + BETWEEN,
                COLUMN,
            ),
        ];
        let slides = cases.each_ref().map(|(slide, ..)| slide.as_str());
        let text = format!("---\nmarp: true\n---\n\n{}\n", slides.join("\n\n---\n\n"));
        let file = DeckFile::read(text, None, None, None);
        assert_eq!(file.docs.len(), cases.len());
        let docs = file.docs.clone();
        let mut screen = Slides::new(file);
        let mut wrong = Vec::new();
        for (ix, (_, left, room)) in cases.iter().enumerate() {
            let picture = formula(&docs[ix].body).or_else(|| formula(&docs[ix].right));
            let picture = picture.expect("a formula");
            assert!(picture.width * LARGER > room * 1.2, "slide {ix}: it fits");
            if *room == COLUMN {
                assert!(picture.width * LARGER < ACROSS, "slide {ix}: too wide");
            }
            for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
                let places = screen.at(ix, (spot, scale), 3);
                let drawn = screen.formulas();
                let [formula] = &drawn[..] else {
                    panic!("slide {ix} at {scale}: {drawn:?}");
                };
                let (start, end) = (left * scale - 1., (left + room) * scale + 1.);
                let mut check = |right: bool, what: &str| {
                    if !right {
                        wrong.push(format!(
                            "slide {ix} at {scale}: {what}: {formula:?} in {start}..{end}"
                        ));
                    }
                };
                check(
                    formula.left >= start && formula.left + formula.width <= end,
                    "out of its room",
                );
                // As large as its room lets it, but for the point after it.
                let most = (room - themes::TEXT) * scale - 1.;
                check(formula.width >= most, "smaller than its room");
                let high = formula.width * picture.height / picture.width;
                check((formula.height - high).abs() <= 1., "out of proportion");
                if let Some(&(x, foot)) = places.get(&'.').and_then(|points| points.first()) {
                    check(
                        x + themes::TEXT / 2. * scale <= end,
                        "its point out of its room",
                    );
                    check(
                        formula.off_its_line(picture, foot, scale) <= 2.,
                        "off its line",
                    );
                }
            }
        }
        assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
    }

    #[test]
    fn a_formula_that_fits_its_slide_or_its_column_keeps_its_size_and_its_place() {
        let slides = [
            "qqq $x+y$ qqq".to_string(),
            format!("qqq {} qqq", sum(10)),
            format!(
                "<!-- _class: two-columns -->\n\nqqq {} qqq\n\n<!-- rature: column -->\n\njj",
                sum(4)
            ),
        ];
        let text = format!("---\nmarp: true\n---\n\n{}\n", slides.join("\n\n---\n\n"));
        let file = DeckFile::read(text, None, None, None);
        assert_eq!(file.docs.len(), slides.len());
        let docs = file.docs.clone();
        let mut screen = Slides::new(file);
        for (ix, doc) in docs.iter().enumerate() {
            let picture = formula(&doc.body).expect("a formula");
            for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
                let places = screen.at(ix, (spot, scale), 3);
                let drawn = screen.formulas();
                let [formula] = &drawn[..] else {
                    panic!("slide {ix} at {scale}: {drawn:?}");
                };
                let said = format!("slide {ix} at {scale}: {formula:?}");
                let seen = LARGER * scale;
                assert!((formula.width - picture.width * seen).abs() <= 1., "{said}");
                assert!(
                    (formula.height - picture.height * seen).abs() <= 1.,
                    "{said}"
                );
                // After three letters and a space, each half as wide as the text is high.
                let left = (PAD + 2. * themes::TEXT) * scale;
                assert!((formula.left - left).abs() <= 1., "{said}, not at {left}");
                let foot = places[&'q'][0].1;
                let off = formula.off_its_line(picture, foot, scale);
                assert!(off <= 2., "{said}: {off} px off its line");
            }
        }
    }

    /// A diagram's text is of its own size: it does not grow with the slide's, as a formula does.
    #[test]
    fn a_diagram_on_a_slide_follows_the_slide_s_zoom_alone() {
        let text = format!("---\nmarp: true\n---\n\n# Down\n\n```mermaid\n{DOWN}\n```\n");
        let file = DeckFile::read(text, None, None, None);
        let high = file.size().1;
        let picture = down();
        let mut screen = Slides::new(file);
        let pixel = screen.handle.update(&mut screen.cx, |screen, window, _| {
            let done = Slot::Done(picture.clone());
            screen.drawn.diagrams.insert(DOWN.into(), done);
            window.scale_factor()
        });
        let pixel = pixel.expect("the slide");
        for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
            screen.at(0, (spot, scale), 3);
            let drawn = screen.formulas();
            let [diagram] = &drawn[..] else {
                panic!("at {scale}: {drawn:?}");
            };
            let said = format!("at {scale}: {diagram:?}");
            let (across, down) = (picture.width * scale, picture.height * scale);
            assert!((diagram.width - across).abs() <= 1., "{said}, not {across}");
            assert!((diagram.height - down).abs() <= 1., "{said}, not {down}");
            assert!(diagram.top + diagram.height <= high * scale, "{said}: cut");
            // Drawn in the very pixels it is seen in, which keeps its thin lines.
            let side = |side: f32| (side * pixel).round() as u32;
            let sharp = picture.sharp.as_ref().expect("its drawings");
            assert_eq!(
                sharp.last_size(),
                Some((side(across), side(down))),
                "{said}"
            );
        }
    }

    #[test]
    fn a_wide_formula_stays_in_a_slide_s_title_its_headline_its_list_and_its_table() {
        let long = sum(60);
        // What holds it, how far in from the slide's text it is, and its room.
        let marker = 1.4 * themes::TEXT + 8.;
        let column = (ACROSS - 2.) / 2.;
        let cases = [
            (format!("# {long}\n\njj"), 0., ACROSS),
            (format!("# jj\n\njj\n\n## {long}"), 0., ACROSS),
            (format!("- {long}"), marker, ACROSS - marker),
            (
                format!("| j | j |\n|---|---|\n| {long} | j |"),
                13.,
                column - 24.,
            ),
        ];
        let slides = cases.each_ref().map(|(slide, ..)| slide.as_str());
        let text = format!("---\nmarp: true\n---\n\n{}\n", slides.join("\n\n---\n\n"));
        let file = DeckFile::read(text, None, None, None);
        assert_eq!(file.docs.len(), cases.len());
        let mut screen = Slides::new(file);
        let mut wrong = Vec::new();
        for (ix, (_, inside, room)) in cases.iter().enumerate() {
            for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
                screen.at(ix, (spot, scale), 3);
                let drawn = screen.formulas();
                let [formula] = &drawn[..] else {
                    panic!("slide {ix} at {scale}: {drawn:?}");
                };
                let start = (PAD + inside) * scale;
                let end = start + room * scale;
                let stays = (formula.left - start).abs() <= 1.5
                    && formula.left + formula.width <= end + 1.5
                    && formula.width >= room * scale - 2.5;
                if !stays {
                    wrong.push(format!(
                        "slide {ix} at {scale}: {formula:?} in {start}..{end}"
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
    }

    #[test]
    fn a_formula_alone_on_a_slide_s_line_is_where_it_is_after_text() {
        let text = format!("---\nmarp: true\n---\n\nq {SHORT}\n\nz\n\n---\n\n{SHORT}\n\nz\n");
        let mut screen = Slides::new(DeckFile::read(text, None, None, None));
        let mut wrong = Vec::new();
        for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
            let [beside, alone] = [0, 1].map(|ix| {
                let after = screen.at(ix, (spot, scale), 3)[&'z'][0].1;
                (screen.formulas()[0].top, after)
            });
            // It, and what is under it.
            let (off, under) = (alone.0 - beside.0, alone.1 - beside.1);
            if off.abs() > 0.5 || under.abs() > 0.5 {
                wrong.push(format!("at {scale}: {off} px off, {under} px under it"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_formula_alone_in_a_slide_s_cell_is_on_the_line_of_the_text_beside_it() {
        let long = sum(30);
        let pictures = [SHORT, SHORT, SHORT, &long, TALL].map(|source| {
            let doc = parse(source, "#000000", None);
            formula(&doc).expect("a formula").clone()
        });
        let text = format!("---\nmarp: true\n---\n\n{}", cell_tests::table(&long));
        let mut screen = Slides::new(DeckFile::read(text, None, None, None));
        let mut wrong = Vec::new();
        for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
            let places = screen.at(0, (spot, scale), 3);
            let rows = rows(&mut screen);
            let mut formulas = screen.formulas();
            formulas.sort_by(|a, b| a.top.total_cmp(&b.top));
            assert_eq!(
                (rows.len(), formulas.len()),
                (4, 5),
                "{rows:?} {formulas:?}"
            );
            assert!(
                formulas[3].width < pictures[3].width * LARGER * scale * 0.9,
                "it fits"
            );
            let set = |ix: usize| {
                let (formula, picture) = (&formulas[ix], &pictures[ix]);
                let depth = picture.depth * formula.width / picture.width;
                let foot = formula.top + formula.height;
                Set {
                    top: formula.top,
                    foot,
                    baseline: foot - depth,
                    letter: places[&BESIDE[ix]][0].1,
                }
            };
            let sets: Vec<_> = (0..5).map(set).collect();
            let size = themes::TEXT * scale;
            let wrongs = misplaced(&rows, &sets, (size, 1.42 * size, 4. * scale), 1.);
            wrong.extend(
                wrongs
                    .into_iter()
                    .map(|wrong| format!("at {scale}: {wrong}")),
            );
        }
        assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
    }

    #[test]
    fn a_formula_higher_than_a_line_touches_no_other_line_of_a_slide() {
        let count = (ACROSS / (themes::TEXT / 2.)) as usize - 1;
        let middles = cell_tests::middles();
        let slide = |middle: &Middle| cell_tests::wrapped(&middle.text, count);
        let slides: Vec<_> = middles.iter().map(slide).collect();
        let text = format!("---\nmarp: true\n---\n\n{}\n", slides.join("\n\n---\n\n"));
        let mut screen = Slides::new(DeckFile::read(text, None, None, None));
        let mut wrong = Vec::new();
        for (ix, middle) in middles.iter().enumerate() {
            for (spot, scale) in [(Spot::Preview, 1.)].into_iter().chain(SIZES) {
                let places = screen.at(ix, (spot, scale), 3);
                let size = themes::TEXT * scale;
                let why = astray(&mut screen, &places, middle, (size, 1.42 * size));
                wrong.extend(why.map(|why| format!("at {scale}: {}: {why}", middle.text)));
            }
        }
        assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
    }

    /// What is wrong with the formulas of `middle` on what `screen` shows, its letters at `places`,
    /// in a text of the size and on lines of the height `set`.
    fn astray(
        screen: &mut Slides,
        places: &Places,
        middle: &Middle,
        set: (f32, f32),
    ) -> Option<String> {
        let whole = (lines(places, 'q').len(), lines(places, 'z').len());
        assert_eq!(whole, (1, 1), "{}", middle.text);
        let beside = places.get(&'j').map(|places| places[0].1);
        assert_eq!(beside.is_some(), middle.beside, "{}", middle.text);
        let mut formulas = screen.formulas();
        formulas.sort_by(|a, b| a.left.total_cmp(&b.left));
        let ends = formulas.iter().map(|f| (f.top, f.top + f.height));
        let ends: Vec<_> = ends.collect();
        let around = (places[&'q'][0].1, beside, places[&'z'][0].1);
        cell_tests::touching(&middle.pictures, &ends, around, set)
    }

    /// A canvas's card, drawn by the board a slide shows.
    #[test]
    fn a_formula_higher_than_a_line_touches_no_other_line_of_a_card() {
        let folder = std::env::temp_dir().join(format!("rature-card-wrap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let middles = cell_tests::middles();
        let mut slides = Vec::new();
        // Its text is 40 px narrower than the card, and a border.
        let cards = [(300, 31), (420, 46)];
        for (width, count) in cards {
            for middle in &middles {
                let name = format!("{}.canvas", slides.len());
                let card = serde_json::json!({
                    "id": "a", "type": "text", "text": cell_tests::wrapped(&middle.text, count),
                    "x": 0, "y": 0, "width": width, "height": 220,
                });
                let board = serde_json::json!({ "nodes": [card], "edges": [] });
                std::fs::write(folder.join(&name), board.to_string()).unwrap();
                slides.push(format!("![]({name})"));
            }
        }
        let text = format!("---\nmarp: true\n---\n\n{}\n", slides.join("\n\n---\n\n"));
        let mut screen = Slides::new(DeckFile::read(text, Some(&folder), None, None));
        let mut wrong = Vec::new();
        for ix in 0..slides.len() {
            let middle = &middles[ix % middles.len()];
            let (width, count) = cards[ix / middles.len()];
            for (spot, scale) in [(Spot::Preview, 1.), SIZES[1], SIZES[2]] {
                let places = screen.at(ix, (spot, scale), 5);
                // The board's zoom, from how far apart its letters are.
                let letters = &places[&'q'];
                let size = 2. * (letters[count - 1].0 - letters[0].0) / (count - 1) as f32;
                let why = astray(&mut screen, &places, middle, (size, 1.6 * size));
                let said = format!("a card {width} px wide at {scale}: {}", middle.text);
                wrong.extend(why.map(|why| format!("{said}: {why}, text {size:.1} px high")));
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
        assert!(wrong.is_empty(), "{} {wrong:#?}", wrong.len());
    }

    /// How many letters `c` each line holds.
    fn lines(places: &Places, c: char) -> Vec<usize> {
        let places = places.get(&c).into_iter().flatten().collect::<Vec<_>>();
        let lines = places.chunk_by(|a, b| a.1 == b.1);
        lines.map(<[_]>::len).collect()
    }

    #[test]
    fn a_slide_s_text_breaks_its_lines_alike_in_the_list_the_editor_and_full_screen() {
        // Written in letters that what stands for the image is not.
        let (text, other) = (words('q', 99), words('j', 99));
        let title = words('y', 47);
        let mut slides = Vec::new();
        // Beside an image a little wider each time: lines fill some of these places.
        for share in 30..45 {
            let beside = format!("![bg right:{share}%](gone.png)");
            for start in [
                "",
                "## ",
                "- ",
                "10. ",
                "> ",
                "> [!NOTE]\n> ",
                "| z |\n|---|\n| ",
                "H<sub>z</sub>O ",
                "$x$ ",
            ] {
                slides.push(format!("# {title}\n\n{start}{text}\n\n{beside}"));
            }
            // Shorter: under a title this large, a third line would leave the slide.
            let under = words('q', 59);
            slides.push(format!(
                "<!-- _class: title -->\n\n# {title}\n\n{under}\n\n{beside}"
            ));
            slides.push(format!(
                "<!-- _class: two-columns -->\n\n# {title}\n\n{text}\n\n{beside}\n\n<!-- rature: column -->\n\n{other}"
            ));
            // Its caption is as wide whatever the image: longer each time instead.
            let caption = words('q', share + 60);
            slides.push(format!(
                "<!-- _class: image -->\n\n# {caption}\n\n![bg](gone.png)"
            ));
        }
        let text = format!(
            "---\nmarp: true\npaginate: true\nheader: {}\nfooter: {}\n---\n\n{}\n",
            words('v', 159),
            words('k', 159),
            slides.join("\n\n---\n\n")
        );
        let file = DeckFile::read(text, None, None, None);
        assert_eq!(file.docs.len(), slides.len());
        let mut screen = Slides::new(file);
        let mut broken = Vec::new();
        for (ix, slide) in slides.iter().enumerate() {
            let one = screen.at(ix, (Spot::Preview, 1.), 2);
            for c in ['v', 'k', 'q'] {
                assert!(lines(&one, c).len() > 1, "{c} of {slide}");
            }
            // A line out of the slide is painted at one size and not at another.
            for c in ['y', 'q', 'j'] {
                let painted: usize = lines(&one, c).iter().sum();
                assert_eq!(painted, slide.matches(c).count(), "{c} of {slide}");
            }
            for size in SIZES {
                let seen = screen.at(ix, size, 2);
                for c in ['v', 'k', 'y', 'q', 'j', 'z'] {
                    let (now, before) = (lines(&seen, c), lines(&one, c));
                    if now != before {
                        broken.push(format!(
                            "{c} at {}: {now:?}, not {before:?}: {slide:?}",
                            size.1
                        ));
                    }
                }
            }
        }
        let some = &broken[..broken.len().min(20)];
        assert!(broken.is_empty(), "{} {some:#?}", broken.len());
    }

    #[test]
    fn a_slide_s_canvas_has_the_same_text_at_the_same_places_at_every_size() {
        let folder = std::env::temp_dir().join(format!("rature-slide-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        // Eight cards, each a pixel wider than the one before: lines fill some of them.
        let card = |i: usize| {
            let c = char::from(b'a' + i as u8);
            let (text, x, y) = (words(c, 49), i % 4 * 270, i / 4 * 220);
            format!(
                r#"{{"id":"{c}","type":"text","text":"{text}","x":{x},"y":{y},"width":{},"height":200}}"#,
                232 + i
            )
        };
        let cards: Vec<_> = (0..8).map(card).collect();
        let board = format!(r#"{{"nodes":[{}],"edges":[]}}"#, cards.join(","));
        std::fs::write(folder.join("plan.canvas"), board).unwrap();
        let text = "---\nmarp: true\n---\n\n![](plan.canvas)\n\n---\n\n![bg](plan.canvas)\n";
        let file = DeckFile::read(text.into(), Some(&folder), None, None);
        let mut screen = Slides::new(file);
        for ix in 0..2 {
            let one = screen.at(ix, (Spot::Preview, 1.), 4);
            for (spot, scale) in SIZES {
                let seen = screen.at(ix, (spot, scale), 4);
                for c in 'a'..='h' {
                    assert!(lines(&one, c).len() > 1, "{c} of {ix}");
                    assert_eq!(lines(&seen, c), lines(&one, c), "{c} of {ix} at {scale}");
                    for (now, before) in seen[&c].iter().zip(&one[&c]) {
                        let far = (now.0 - before.0 * scale).abs();
                        let far = far.max((now.1 - before.1 * scale).abs());
                        assert!(far <= 2., "{c} of {ix} at {scale}: {far} px away");
                    }
                }
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
