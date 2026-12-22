//! A slide as it is drawn: from its Markdown, in the deck's theme and font, at any size. The slide
//! editor, its list, the full screen and the presenter's view all draw it here, so that what is
//! edited is what is shown. A slide is laid out in Marp's own pixels (1280 by 720, or 960 by 720),
//! then drawn at the scale asked for: GPUI has no transform for a subtree, so every length is
//! multiplied.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::config::Config;
use crate::document::{self, Block, Document, Draw, ImageFile, Inline};
use crate::render::{self, Ctx, Drawn, Host, Wanted};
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

/// What a slide shows, read from its Markdown off the main thread.
pub struct SlideDoc {
    /// What it was read from: the same text read again is not read twice.
    key: Vec<String>,
    title: Document,
    body: Document,
    right: Document,
    header: Document,
    footer: Document,
    /// The files of its background images, found and checked.
    images: Vec<Option<ImageFile>>,
}

/// A deck and all its slides show.
pub struct DeckFile {
    pub deck: Deck,
    pub docs: Vec<Arc<SlideDoc>>,
}

impl DeckFile {
    /// Reads the deck `text`, its images looked for from `folder`, not outside `shown` nor the
    /// vault, as a page's are. The slides `before` had already are kept. It parses, draws formulas
    /// and reads images: call it off the main thread.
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
                    .find(|doc| doc.key == key);
                if let Some(doc) = kept {
                    return doc.clone();
                }
                let read = |text: &str| {
                    let text = format!("{text}\n\n{}", deck.definitions);
                    document::parse_card(&text, &ink, folder, shown)
                };
                let image = |media: &Media| {
                    let page = read(&format!("![]({})", bracketed(&media.url)));
                    page.blocks.into_iter().find_map(|block| match block {
                        Block::Image { file, .. } => file,
                        _ => None,
                    })
                };
                Arc::new(SlideDoc {
                    title: read(&key[1]),
                    body: read(&key[2]),
                    right: read(&key[3]),
                    header: read(&key[4]),
                    footer: read(&key[5]),
                    images: slide.media.iter().map(image).collect(),
                    key,
                })
            })
            .collect();
        Self { deck, docs }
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
    /// The field `part`, `drawn` from its Markdown, none when it is empty.
    fn field(&self, _part: Part, drawn: Option<AnyElement>) -> Option<AnyElement> {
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
    drawn: &Drawn,
    dress: &dyn Dress,
    telling: bool,
    cx: &Context<H>,
) -> AnyElement {
    let (slide, doc) = (&file.deck.slides[ix], &file.docs[ix]);
    let theme = file.palette(ix);
    let config = file.face().config(cx.global::<Config>(), cx.text_system());
    let ctx = Ctx::new(&theme, &config, scale, drawn, None, cx).telling(telling);
    let layout = slide.layout();
    let (width, height) = file.size();
    let at = |v: f32| px(v * scale);
    let set_as = |part: Part| {
        let (size, line) = lettering(part, layout);
        ctx.set_in(size, line);
    };

    let title = (!doc.title.blocks.is_empty()).then(|| {
        set_as(Part::Title);
        styled(Part::Title, layout, file, scale, cx)
            .children(doc.title.blocks.iter().map(|block| match block {
                Block::Heading(_, inlines) => {
                    let text = render::flow(&ctx, inlines).into_any_element();
                    render::tell(&ctx, block, None, text)
                }
                other => render::block(&ctx, other),
            }))
            .into_any_element()
    });
    let text = |part: Part, page: &Document| {
        let content = (!page.blocks.is_empty()).then(|| {
            set_as(part);
            styled(part, layout, file, scale, cx)
                .flex()
                .flex_col()
                .gap(at(16.))
                .children(page.blocks.iter().map(|block| {
                    let headline = match block {
                        Block::Heading(level, inlines) => (*level, inlines),
                        other => return render::block(&ctx, other),
                    };
                    let element = self::headline(&ctx, file, headline.0, headline.1, cx);
                    set_as(part);
                    render::tell(&ctx, block, None, element)
                }))
                .into_any_element()
        });
        dress.field(part, content)
    };
    let title = dress.field(Part::Title, title);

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
                text(Part::Body, &doc.body)
                    .map(|line| div().w_full().text_color(theme.mute).child(line)),
            ),
        Layout::Image => inner
            .bottom(at(TOP))
            .w(at((room - 2. * pad).min(760.)))
            .when(!slide.media.is_empty(), |d| d.text_color(white()))
            .children(title),
        Layout::Columns => {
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
                        .gap(at(56.))
                        .child(column(text(Part::Body, &doc.body)))
                        .child(column(text(Part::Right, &doc.right))),
                )
        }
        Layout::Text | Layout::ImageText => inner
            .top(at(TOP))
            .h(at(height - TOP - FOOT))
            .gap(at(34.))
            .children(title)
            .children(text(Part::Body, &doc.body))
            // A marker for columns left in a slide of another layout loses nothing.
            .children(match doc.right.blocks.is_empty() {
                true => None,
                false => text(Part::Right, &doc.right),
            }),
    };

    let over_image = layout == Layout::Image && !slide.media.is_empty();
    let quiet = match over_image {
        true => white().opacity(0.78),
        false => theme.mute,
    };
    let margin = |page: &Document| {
        let line = page.blocks.iter().find_map(|block| match block {
            Block::Paragraph(inlines) | Block::Heading(_, inlines) => Some(inlines),
            _ => None,
        })?;
        ctx.set_in(themes::FOOTER, themes::FOOTER * LINE);
        Some(render::flow(&ctx, line))
    };
    let number = slide
        .look
        .paginate
        .shows()
        .then(|| format!("{} / {}", slide.page, slide.pages));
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
        .child(div().min_w_0().children(margin(&doc.footer)))
        .child(div().flex_none().children(number));
    let header = margin(&doc.header).map(|line| {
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
        .children(backgrounds(file, ix, scale, &theme, dress))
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
    theme: &Palette,
    dress: &dyn Dress,
) -> Vec<AnyElement> {
    let (slide, doc) = (&file.deck.slides[ix], &file.docs[ix]);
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
    // Marp takes the last `left` or `right` for all of them.
    let side = slide
        .media
        .iter()
        .rev()
        .map(|media| media.side)
        .find(|side| *side != Side::Whole)
        .unwrap_or(Side::Whole);
    let images = slide.media.iter().zip(&doc.images).enumerate();
    let row = place(side).children(images.map(|(nth, (media, image))| {
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(picture(nth, media, image.as_ref(), scale, theme))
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
    let why = match image.map(|image| &image.draw) {
        Some(Draw::Image(image)) => {
            return img(image.clone())
                .size_full()
                .object_fit(fit)
                .into_any_element();
        }
        Some(Draw::Frames(frames)) => {
            return img(frames.clone())
                .size_full()
                .object_fit(fit)
                .id(("background", nth))
                .into_any_element();
        }
        Some(Draw::Refused(why)) => why.clone(),
        None => "An image of the web is not fetched.".to_string(),
    };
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
        .child(div().text_color(theme.fail).child(media.url.clone()))
        .child(div().text_color(theme.mute).child(why))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui_kit's own `test` attribute would come with it.
    use super::{Arc, DeckFile, Draw};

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
        let draw = |ix: usize| file.docs[ix].images[0].as_ref().map(|image| &image.draw);
        assert!(matches!(draw(0), Some(Draw::Image(_))));
        assert!(!matches!(draw(1), Some(Draw::Image(_) | Draw::Frames(_))));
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
