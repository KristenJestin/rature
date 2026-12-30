//! The files a canvas's file cards show. A card's path is found from the vault's root, else the
//! canvas's folder ([`crate::canvas::CardRoot`]); its file is read off the main thread, a
//! Markdown file parsed
//! with its links checked from its own folder, and cut to the heading the card's `subpath`
//! names; of an image (png, jpeg, svg, gif, webp), its bytes, read once and checked as a page's
//! images are ([`checked`]), and its size, with an animation's frames decoded from them: GPUI is
//! only ever given those bytes or frames, never the path. A file whose real place is out of the
//! vault is refused, and not read ([`Bounds`]). The board
//! keeps what was read by path, and reads and checks a file again when the watch on its folder
//! says it changed.

use std::ffi::OsStr;
use std::io::{self, Cursor, ErrorKind};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use gpui_kit::{Image, ImageFormat, RenderImage};
use image::ImageDecoder as _;
use image::metadata::Orientation;

use crate::animation;
use crate::document::{Document, Heading};
use crate::formats::{self, Content, Loaded};
use crate::fsio;
use crate::image_kind;
use crate::nesting;
use crate::wikilink::Bounds;

/// What a file card shows of its file.
#[derive(Clone)]
pub enum Preview {
    /// Not there: the card is broken.
    Missing,
    /// A folder, not a file: broken too.
    Folder,
    /// Out of the vault, or outside one of the folder shown, symbolic links followed: refused,
    /// neither read nor watched, and why.
    Refused(String),
    /// A Markdown file, parsed.
    Markdown(Arc<Document>),
    /// An image: its size, and its bytes as they were read and checked ([`checked`]), which GPUI
    /// draws in the card, its aspect kept, or behind a group; an animated gif's or webp's frames
    /// decoded from them, bounded ([`animation::frames`]), which the card plays instead.
    Image(Picture, Arc<Image>, Option<Arc<RenderImage>>),
    /// Any other file: its icon and its name.
    Other,
    /// A file that is not shown, and why: a Markdown file too large, not text or not readable;
    /// an image its checks refuse ([`checked`]), or one past the room a canvas's images have.
    Unread(String),
}

impl Preview {
    /// Whether the card leads nowhere, or where it may not: drawn in red, as a broken link is.
    pub fn is_broken(&self) -> bool {
        matches!(self, Self::Missing | Self::Folder | Self::Refused(_))
    }
}

/// An image's size, in its own pixels, and whether it is an SVG, drawn again at each size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub width: f32,
    pub height: f32,
    pub svg: bool,
}

/// Reads the file at `path` as a file card shows it, its formulas drawn in `ink`, unless
/// `bounds`, its canvas's, refuse it: looked at again each time it is read, a link on the way may
/// lead elsewhere by then. Only a Markdown file is read, and an image, checked; of any other, its
/// name says enough. Reads and parses: call it off the main thread.
pub fn read_within(path: &Path, ink: &str, bounds: Option<&Bounds>) -> Preview {
    match bounds.and_then(|bounds| bounds.refuses(path)) {
        Some(why) => Preview::Refused(why),
        None => read_held(path, ink, bounds.and_then(Bounds::shown)),
    }
}

/// As [`read_within`], nothing bounding it.
#[cfg(test)]
pub fn read(path: &Path, ink: &str) -> Preview {
    read_within(path, ink, None)
}

/// The file at `path`, not refused, its images held in the folder `shown` outside a vault.
fn read_held(path: &Path, ink: &str, shown: Option<&Path>) -> Preview {
    let gone = |kind: ErrorKind| matches!(kind, ErrorKind::NotFound | ErrorKind::NotADirectory);
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if gone(error.kind()) => return Preview::Missing,
        Err(error) => return Preview::Unread(format!("It cannot be read: {error}.")),
    };
    if meta.is_dir() {
        return Preview::Folder;
    }
    if crate::canvas::is_card_image(path) {
        // A pipe would hold the read waiting.
        if let Some(what) = fsio::not_a_file(&meta) {
            return Preview::Unread(format!("It is {what}: only regular files are read here."));
        }
        return match checked(path) {
            Ok((image, picture, frames)) => Preview::Image(picture, Arc::new(image), frames),
            Err(error) if gone(error.kind()) => Preview::Missing,
            // Said as a page says an image it does not draw.
            Err(error) => Preview::Unread(format!("It cannot be drawn: {error}.")),
        };
    }
    if !formats::is_markdown(path) {
        return Preview::Other;
    }
    match formats::load_card(path, ink, shown) {
        Ok(Loaded {
            content: Content::Markdown(doc),
            ..
        }) => Preview::Markdown(doc),
        Ok(Loaded {
            content: Content::Message(why),
            ..
        }) => Preview::Unread(why),
        Ok(_) => Preview::Other,
        // Removed between the two looks.
        Err(error) if gone(error.kind()) => Preview::Missing,
        Err(error) => Preview::Unread(format!("It cannot be read: {error}.")),
    }
}

/// The most pixels a raster image a card or a page shows has across or down: GPUI decodes the
/// whole image, four bytes a pixel, and one of 8192 by 8192 already takes 256 MiB. An animated
/// gif's or webp's frames are each that large, and are bounded in all apart
/// ([`animation::MOST_PIXELS`]).
pub const MOST_PIXELS: u32 = 8192;

fn invalid(error: String) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, error)
}

/// Why the file at `path`, whose bytes are no known image, is not drawn, with the extension its
/// name claims. Only a plain one: a file's name may hold anything.
fn not_an_image(path: &Path) -> io::Error {
    let plain = |extension: &&str| {
        extension.len() <= 16 && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    let claimed = path.extension().and_then(OsStr::to_str).filter(plain);
    invalid(match claimed {
        Some(extension) => format!("it is not an image, its name ending in .{extension}"),
        None => "it is not an image".into(),
    })
}

/// The bytes of the image at `path`, its kind and its size, decided by its content, never by its
/// name, without decoding it: a regular file of at most [`formats::LARGEST`] bytes, opened
/// without waiting; a png, a jpeg... that is not cut short ([`image_kind::cut_short`]), its size
/// read from its header and turned as its EXIF orientation turns it, refused past
/// [`MOST_PIXELS`] a side ([`raster_size`]); anything else read as an SVG, from its `width`,
/// `height` and `viewBox`, parsed but never drawn ([`svg_size`]). What is no image is said to be
/// none, rather than an SVG that does not parse. Reads and parses: call it off the main thread.
fn examined(path: &Path) -> io::Result<(Vec<u8>, ImageFormat, Picture)> {
    let bytes = fsio::read_regular(path, formats::LARGEST)?;
    if bytes.is_empty() {
        return Err(invalid("it is empty".into()));
    }
    let Ok(known) = image::guess_format(&bytes) else {
        // What GPUI would try as an SVG.
        let (width, height) = match svg_size(&bytes) {
            Err(_) if !bytes.starts_with(GZIP) && !image_kind::is_svg(&bytes) => {
                return Err(not_an_image(path));
            }
            size => size?,
        };
        let picture = Picture {
            width,
            height,
            svg: true,
        };
        return Ok((bytes, ImageFormat::Svg, picture));
    };
    let format = raster(known)
        .ok_or_else(|| invalid(format!("{known:?} is not a kind of image drawn here")))?;
    if let Some(kind) = image_kind::cut_short(&bytes) {
        return Err(invalid(format!("it is a damaged {kind}, its end missing")));
    }
    let (width, height) = raster_size(&bytes)?;
    let picture = Picture {
        width: width as f32,
        height: height as f32,
        svg: false,
    };
    Ok((bytes, format, picture))
}

/// The size of the image at `path`, refused as [`checked`] refuses it ([`examined`]), without
/// decoding it: a gif or a webp past the bounds of an animation is refused by its frames counted
/// from its blocks ([`animation::check`]), which [`checked`] decodes. Reads and parses: call it
/// off the main thread.
pub fn picture(path: &Path) -> io::Result<Picture> {
    picture_read(path).map(|(_, picture)| picture)
}

/// [`picture`], with the bytes it was told from: what is copied is what was checked, whatever the
/// file becomes meanwhile.
pub fn picture_read(path: &Path) -> io::Result<(Vec<u8>, Picture)> {
    let (bytes, _, picture) = examined(path)?;
    animation::check(&bytes, (picture.width as u32, picture.height as u32))?;
    Ok((bytes, picture))
}

/// The image at `path`, read once and checked as GPUI will draw it, by its content and never by
/// its name, with its size: a regular file of at most [`formats::LARGEST`] bytes, opened without
/// waiting; a png, a jpeg... of at most [`MOST_PIXELS`] a side ([`raster_size`]), or else an SVG
/// that names no file and is not compressed ([`svg_size`]), either looked at by [`examined`],
/// which says what is wrong with what is neither. GPUI is given these bytes, never the
/// path: it would read the file again when it first draws it, whatever it has become by then (a
/// pipe, `/dev/zero`). A page's images and a canvas's are checked here alike, an animated gif or
/// webp decoded too, and refused past its bounds ([`animation::frames`]): GPUI, given a gif's
/// bytes, would decode every one of its frames. With the bytes and the size, the frames of an
/// animated gif or webp, which GPUI is given to play instead: none for any other image. Reads,
/// parses and decodes: call it off the main thread.
pub fn checked(path: &Path) -> io::Result<(Image, Picture, Option<Arc<RenderImage>>)> {
    let (bytes, format, picture) = examined(path)?;
    let frames = animation::frames(&bytes)?;
    Ok((Image::from_bytes(format, bytes), picture, frames))
}

/// GPUI's name of a kind of image it decodes.
fn raster(format: image::ImageFormat) -> Option<ImageFormat> {
    use image::ImageFormat as Known;
    Some(match format {
        Known::Png => ImageFormat::Png,
        Known::Jpeg => ImageFormat::Jpeg,
        Known::WebP => ImageFormat::Webp,
        Known::Gif => ImageFormat::Gif,
        Known::Bmp => ImageFormat::Bmp,
        Known::Tiff => ImageFormat::Tiff,
        Known::Ico => ImageFormat::Ico,
        Known::Pnm => ImageFormat::Pnm,
        _ => return None,
    })
}

/// The size of the png, jpeg... whose first bytes are `head`, read from its header and turned as
/// its EXIF orientation turns it. Refused when it is larger than [`MOST_PIXELS`] a side, and when
/// its kind cannot be read here: its size would not be known before GPUI decodes it whole.
pub fn raster_size(head: &[u8]) -> io::Result<(u32, u32)> {
    let image_error = |error: image::ImageError| match error {
        image::ImageError::IoError(error) => error,
        other => invalid(other.to_string()),
    };
    let mut decoder = image::ImageReader::new(Cursor::new(head))
        .with_guessed_format()?
        .into_decoder()
        .map_err(image_error)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(invalid("it has no size".into()));
    }
    if width > MOST_PIXELS || height > MOST_PIXELS {
        return Err(invalid(format!(
            "it is {width} by {height} pixels, larger than {MOST_PIXELS} a side"
        )));
    }
    Ok(turned(
        width,
        height,
        decoder.orientation().map_err(image_error)?,
    ))
}

/// The size of an image `width` by `height` once its EXIF `orientation` is applied: a quarter
/// turn swaps its sides.
fn turned(width: u32, height: u32, orientation: Orientation) -> (u32, u32) {
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (height, width),
        _ => (width, height),
    }
}

/// What gzip, which compresses an SVG (svgz), starts with.
const GZIP: &[u8] = &[0x1f, 0x8b];

/// How many `data:` images of an SVG are read one inside the other.
const MOST_INSIDE: usize = 2;

/// The size of the SVG `bytes`, parsed without reading any file it names; refused when it names
/// one (`<image href="other.png">`, not a `data:` one: GPUI's parser, which draws it, would read
/// that file, whatever it is, `/dev/zero`), and when it is compressed (svgz), or holds a
/// compressed one in a `data:` image: usvg would inflate it without bound. Refused too when its
/// elements nest too deep for a worker's stack or draw one another too many times
/// ([`nesting::svg_refused`]), or those of its `data:` SVGs.
pub fn svg_size(bytes: &[u8]) -> io::Result<(f32, f32)> {
    if bytes.starts_with(GZIP) {
        return Err(invalid("it is compressed, which is not read".into()));
    }
    let past = |bytes: &[u8]| {
        let text = std::str::from_utf8(bytes).ok()?;
        nesting::svg_refused(text)
    };
    if let Some(why) = past(bytes) {
        return Err(invalid(why));
    }
    // Why a `data:` SVG is refused, and how many the one being parsed is inside of.
    let refused = Arc::new(OnceLock::new());
    let inside = AtomicUsize::new(0);
    let named = Arc::new(AtomicBool::new(false));
    let compressed = Arc::new(AtomicBool::new(false));
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new({
        let named = named.clone();
        move |_, _| {
            named.store(true, Ordering::Relaxed);
            None
        }
    });
    // An SVG inside it is parsed with these same options, its own inside it too.
    options.image_href_resolver.resolve_data = Box::new({
        let compressed = compressed.clone();
        let refused = refused.clone();
        let resolve = usvg::ImageHrefResolver::default_data_resolver();
        move |mime: &str, data: Arc<Vec<u8>>, options: &usvg::Options| {
            if data.starts_with(GZIP) {
                compressed.store(true, Ordering::Relaxed);
                return None;
            }
            let why = if inside.load(Ordering::Relaxed) >= MOST_INSIDE {
                Some(nesting::svg_too_deep())
            } else {
                past(&data)
            };
            if let Some(why) = why {
                // The first one says why.
                let _ = refused.set(why);
                return None;
            }
            inside.fetch_add(1, Ordering::Relaxed);
            let image = resolve(mime, data, options);
            inside.fetch_sub(1, Ordering::Relaxed);
            image
        }
    });
    let tree = usvg::Tree::from_data(bytes, &options)
        .map_err(|error| invalid(format!("it is a broken SVG ({error})")))?;
    if let Some(why) = refused.get() {
        return Err(invalid(why.clone()));
    }
    if compressed.load(Ordering::Relaxed) {
        return Err(invalid(
            "it holds a compressed image, which is not read".into(),
        ));
    }
    if named.load(Ordering::Relaxed) {
        return Err(invalid(
            "it names an image outside itself, which is not read".into(),
        ));
    }
    let size = tree.size();
    Ok((size.width(), size.height()))
}

/// The part of a Markdown file a file card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// The top-level blocks shown.
    pub blocks: Range<usize>,
    /// The anchor of the heading it starts at: where the file opens.
    pub anchor: Option<String>,
    /// The subpath names a heading the file does not have: all of it is shown.
    pub missing: bool,
}

/// What a card whose `subpath` is this shows of `doc`. `#Heading` shows that heading up to the
/// next one of its level or above, the deeper ones it holds included; `#A#B`, the heading `B`
/// within `A`'s. A heading is named by its text, by its text in another case, or by its anchor.
/// Obsidian's block, `#^id`, shows the whole file for now; so does a heading the file does not
/// have, said `missing`.
pub fn section(doc: &Document, subpath: Option<&str>) -> Section {
    let whole = Section {
        blocks: 0..doc.blocks.len(),
        anchor: None,
        missing: false,
    };
    let Some(subpath) = subpath.map(str::trim).filter(|s| !s.is_empty()) else {
        return whole;
    };
    let subpath = subpath.strip_prefix('#').unwrap_or(subpath);
    if subpath.starts_with('^') {
        return whole;
    }
    let mut blocks = whole.blocks.clone();
    let mut start = None;
    let names = subpath
        .split('#')
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.starts_with('^'));
    for name in names {
        let Some(found) = heading(doc, &blocks, name) else {
            return Section {
                missing: true,
                ..whole
            };
        };
        let end = doc
            .headings
            .iter()
            .find(|h| h.block > found.block && h.block < blocks.end && h.level <= found.level)
            .map_or(blocks.end, |h| h.block);
        blocks = found.block..end;
        start = Some(found.block);
    }
    let anchor = start.and_then(|block| {
        doc.anchors
            .iter()
            .find(|(anchor, at)| **at == block && !anchor.starts_with("fn-"))
            .map(|(anchor, _)| anchor.clone())
    });
    Section {
        blocks,
        anchor,
        missing: false,
    }
}

/// The first heading among `blocks` that `name` names: by its text, then in any case, then by
/// its anchor.
fn heading<'a>(doc: &'a Document, blocks: &Range<usize>, name: &str) -> Option<&'a Heading> {
    let inside = || doc.headings.iter().filter(|h| blocks.contains(&h.block));
    let lower = name.to_lowercase();
    inside()
        .find(|h| h.text.trim() == name)
        .or_else(|| inside().find(|h| h.text.trim().to_lowercase() == lower))
        .or_else(|| {
            let block = *doc.anchors.get(name)?;
            inside().find(|h| h.block == block)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document;
    use std::path::PathBuf;

    const INK: &str = "#000000";

    fn doc(source: &str) -> Document {
        document::parse(source, INK, None)
    }

    #[test]
    fn an_svg_nested_deep_is_read_down_to_the_bound_and_refused_past_it() {
        let svg = |inside: &str| {
            let head = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">"#;
            format!("{head}{inside}</svg>")
        };
        let rect = r#"<rect width="20" height="10"/>"#;
        let groups = |levels: usize| {
            let open = r#"<g opacity="0.5">"#.repeat(levels);
            svg(&format!("{open}{rect}{}", "</g>".repeat(levels)))
        };
        // The image itself and the rectangle are two of the levels.
        let within = groups(nesting::MOST_SVG - 2);
        assert_eq!(svg_size(within.as_bytes()).unwrap(), (20., 10.));
        // Each group shows the one before it, none written inside another.
        let uses = |levels: usize| {
            let each = (1..levels).map(|n| {
                let before = n - 1;
                format!("<g id=\"g{n}\"><use href=\"#g{before}\"/></g>")
            });
            let first = format!("<g id=\"g0\">{rect}</g>");
            svg(&(first + &each.collect::<String>()))
        };
        assert_eq!(svg_size(uses(10).as_bytes()).unwrap(), (20., 10.));
        let past = nesting::MOST_SVG - 1;
        for deep in [groups(past), groups(1000), groups(100_000), uses(500)] {
            let error = svg_size(deep.as_bytes()).unwrap_err().to_string();
            assert!(error.contains("nest more than 100 deep"), "{error}");
        }
    }

    /// An SVG with a style sheet, `sheet`.
    fn styled(sheet: &str, inside: &str) -> String {
        let head = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">"#;
        format!("{head}<style>{sheet}</style>{inside}</svg>")
    }

    /// `levels` masks, each holding `rects` rectangles masked by the one before it, by a class.
    fn masks(levels: usize, rects: usize) -> String {
        let rect = |class: usize| format!("<rect class=\"m{class}\" width=\"9\" height=\"9\"/>");
        let sheet: String = (1..=levels)
            .map(|n| format!(".m{n} {{ mask: url(#m{n}) }}"))
            .collect();
        let each: String = (1..=levels)
            .map(|n| format!("<mask id=\"m{n}\">{}</mask>", rect(n - 1).repeat(rects)))
            .collect();
        styled(&sheet, &(each + &rect(levels)))
    }

    #[test]
    fn an_svg_whose_style_sheet_names_too_deep_is_refused() {
        // The image and the rectangle, then a mask and its rectangle each time.
        assert_eq!(svg_size(masks(49, 1).as_bytes()).unwrap(), (20., 10.));
        let rect = r#"<rect width="9" height="9"/>"#;
        let pattern = |id: &str, inside: &str| {
            format!(r#"<pattern id="{id}" width="2" height="2">{inside}</pattern>"#)
        };
        // A pattern whose rectangle takes from the image the fill that is the pattern.
        let inherited = styled("svg { fill: url(#p) }", &(pattern("p", rect) + rect));
        let classed = |class: &str| format!(r#"<rect class="{class}" width="9" height="9"/>"#);
        let in_turn: String = [("a", "b"), ("b", "c"), ("c", "a")]
            .map(|(id, next)| pattern(id, &classed(next)))
            .concat();
        let in_turn = styled(
            ".a { fill: url(#a) } .b { fill: url('#b') } .c { fill: url( \"#c\" ) }",
            &(in_turn + &classed("a")),
        );
        for deep in [masks(50, 1), masks(500, 1), inherited, in_turn] {
            let error = svg_size(deep.as_bytes()).unwrap_err().to_string();
            assert!(error.contains("nest more than 100 deep"), "{error}");
        }
    }

    #[test]
    fn an_svg_whose_style_sheet_names_too_many_times_is_refused() {
        assert_eq!(svg_size(masks(3, 9).as_bytes()).unwrap(), (20., 10.));
        // A marker of ten elements at each point of a line.
        let marked = |points: usize| {
            let marker = r#"<rect width="1" height="1"/>"#.repeat(10);
            let line = "1,2 3,4 ".repeat(points / 2);
            styled(
                "polyline { marker-mid: url(#m) }",
                &format!(r#"<marker id="m">{marker}</marker><polyline points="{line}"/>"#),
            )
        };
        assert_eq!(svg_size(marked(100).as_bytes()).unwrap(), (20., 10.));
        let start = std::time::Instant::now();
        for repeated in [masks(9, 9), masks(40, 9), marked(100_000)] {
            let error = svg_size(repeated.as_bytes()).unwrap_err().to_string();
            assert!(
                error.contains("draw one another more than 500000 times"),
                "{error}"
            );
        }
        assert!(start.elapsed().as_secs() < 30);
    }

    #[test]
    fn ordinary_svgs_with_styles_are_read() {
        let rect = r#"<rect width="9" height="9"/>"#;
        let line = r#"<path d="M0 0L5 5L9 0"/>"#;
        let shapes = |name: &str, tag: &str, inside: &str| {
            format!(r#"<{tag} id="{name}" width="4" height="4">{inside}</{tag}>"#)
        };
        for (sheet, inside) in [
            (
                ".sky { fill: url(#sky); stroke: #123 }",
                r##"<linearGradient id="sky"><stop stop-color="#fff"/><stop offset="1"/></linearGradient><rect class="sky" width="9" height="9"/>"##.to_string(),
            ),
            // Each rule reaches the shape inside what it names too, which usvg leaves out.
            (
                "path { marker-end: url(#arrow) }",
                shapes("arrow", "marker", line) + &line.repeat(200),
            ),
            (
                "rect { clip-path: url(#cut) }",
                shapes("cut", "clipPath", rect) + &rect.repeat(200),
            ),
            (
                "rect { fill: url(#hatch) } path { fill: none }",
                shapes("hatch", "pattern", &(line.to_string() + rect)) + &rect.repeat(200),
            ),
        ] {
            let svg = styled(sheet, &inside);
            assert_eq!(svg_size(svg.as_bytes()).unwrap(), (20., 10.), "{sheet}");
        }
    }

    /// Blocks: 0 `# Garden`, 1 intro, 2 `## Beds`, 3 text, 4 `### Raised`, 5 text, 6 `## Tools`,
    /// 7 text, 8 `# Notes`, 9 text.
    const GARDEN: &str = "# Garden\n\nIntro.\n\n## Beds\n\nFour beds.\n\n### Raised\n\nTwo of them.\n\n## Tools\n\nA spade.\n\n# Notes\n\nLater.\n";

    #[test]
    fn a_heading_shows_up_to_the_next_of_its_level() {
        let doc = doc(GARDEN);
        let tools = section(&doc, Some("#Tools"));
        assert_eq!(tools.blocks, 6..8);
        assert_eq!(tools.anchor.as_deref(), Some("tools"));
        assert!(!tools.missing);
        // The last heading of its level goes up to the next one above it.
        assert_eq!(section(&doc, Some("#Garden")).blocks, 0..8);
        assert_eq!(section(&doc, Some("#Notes")).blocks, 8..10);
    }

    #[test]
    fn a_heading_followed_by_a_deeper_one_holds_it() {
        let doc = doc(GARDEN);
        let beds = section(&doc, Some("#Beds"));
        assert_eq!(beds.blocks, 2..6, "Raised and its text are in Beds");
        assert_eq!(beds.anchor.as_deref(), Some("beds"));
        // Named within another, in another case, or by its anchor.
        assert_eq!(section(&doc, Some("#Garden#Raised")).blocks, 4..6);
        assert_eq!(section(&doc, Some("#raised")).blocks, 4..6);
        let by_anchor = doc_with_punctuation();
        assert_eq!(section(&by_anchor, Some("#whats-next")).blocks, 1..3);
    }

    fn doc_with_punctuation() -> Document {
        doc("Before.\n\n## What's next?\n\nSoon.\n\n## Done\n")
    }

    #[test]
    fn a_block_shows_the_whole_file() {
        let doc = doc(GARDEN);
        let block = section(&doc, Some("#^a1b2c3"));
        assert_eq!(block.blocks, 0..10);
        assert_eq!(block.anchor, None);
        assert!(!block.missing);
        // No subpath, or an empty one: the whole file.
        assert_eq!(section(&doc, None).blocks, 0..10);
        assert_eq!(section(&doc, Some("")).blocks, 0..10);
    }

    #[test]
    fn a_heading_that_is_not_there_shows_the_whole_file_and_says_so() {
        let doc = doc(GARDEN);
        let nope = section(&doc, Some("#Orchard"));
        assert_eq!(nope.blocks, 0..10);
        assert_eq!(nope.anchor, None);
        assert!(nope.missing);
        // Within a heading that does not hold it.
        assert!(section(&doc, Some("#Notes#Raised")).missing);
    }

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("rature-canvas-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_file_is_read_as_its_card_shows_it() {
        let root = folder("read");
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::write(
            root.join("notes/plan.md"),
            "# Plan\n\nSee [beds](beds.md).\n",
        )
        .unwrap();
        std::fs::write(root.join("notes/beds.md"), "# Beds\n").unwrap();
        std::fs::write(root.join("data.json"), "{}").unwrap();
        let canvas_folder = root.join("boards");
        // Found from the canvas's folder, up and down again.
        let plan = crate::canvas::resolve(&canvas_folder, "../notes/plan.md");
        let Preview::Markdown(doc) = read(&plan, INK) else {
            panic!("not read as Markdown")
        };
        // Its links checked from its own folder, not the canvas's.
        let document::Block::Paragraph(inlines) = &doc.blocks[1] else {
            panic!("not a paragraph")
        };
        assert!(inlines.iter().any(|inline| matches!(
            inline,
            document::Inline::Text(_, marks) if marks.link.is_some() && !marks.broken
        )));
        let missing = crate::canvas::resolve(&canvas_folder, "plan.md");
        assert!(read(&missing, INK).is_broken());
        assert!(matches!(read(&missing, INK), Preview::Missing));
        assert!(matches!(read(&root.join("notes"), INK), Preview::Folder));
        assert!(read(&root.join("notes"), INK).is_broken());
        assert!(matches!(read(&root.join("data.json"), INK), Preview::Other));
        // Through a file, as if it were a folder: not there either.
        let through = root.join("data.json/x.md");
        assert!(matches!(read(&through, INK), Preview::Missing));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_image_is_read_as_its_size() {
        let root = folder("images");
        // The brand's mark, 512 by 512.
        let mark = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/brand/png/mark-512.png");
        std::fs::copy(mark, root.join("mark.PNG")).unwrap();
        let image = |name: &str| match read(&root.join(name), INK) {
            Preview::Image(picture, ..) => picture,
            _ => panic!("{name} not read as an image"),
        };
        assert_eq!(
            image("mark.PNG"),
            Picture {
                width: 512.,
                height: 512.,
                svg: false
            }
        );
        std::fs::write(
            root.join("wide.svg"),
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 100"><rect width="300" height="100"/></svg>"#,
        )
        .unwrap();
        assert_eq!(
            image("wide.svg"),
            Picture {
                width: 300.,
                height: 100.,
                svg: true
            }
        );
        // Not an image after all, or not there: said, or broken.
        std::fs::write(root.join("fake.png"), "not a picture").unwrap();
        assert!(matches!(
            read(&root.join("fake.png"), INK),
            Preview::Unread(_)
        ));
        std::fs::write(root.join("fake.svg"), "<svg").unwrap();
        assert!(matches!(
            read(&root.join("fake.svg"), INK),
            Preview::Unread(_)
        ));
        assert!(matches!(
            read(&root.join("gone.jpg"), INK),
            Preview::Missing
        ));
        // A pipe is not read: it would hold the read waiting.
        let pipe = root.join("pipe.png");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        assert!(matches!(read(&pipe, INK), Preview::Unread(_)));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// What `read` says of a file it does not show as an image.
    fn unread(path: &Path) -> String {
        match read(path, INK) {
            Preview::Unread(why) => why,
            _ => panic!("{} read", path.display()),
        }
    }

    #[test]
    fn an_svg_that_names_a_file_is_refused_without_reading_it() {
        let root = folder("svg-href");
        // Read, this one would never end.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10"><image href="/dev/zero" width="10" height="10"/><image xlink:href="/dev/zero" width="10" height="10"/></svg>"#;
        std::fs::write(root.join("zero.svg"), svg).unwrap();
        let why = unread(&root.join("zero.svg"));
        assert!(why.contains("names an image outside itself"), "{why}");
        // An image of its own, in a `data:` address, is no file.
        let own = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="data:image/png;base64,AAAA" width="10" height="10"/></svg>"#;
        std::fs::write(root.join("own.svg"), own).unwrap();
        assert!(matches!(
            read(&root.join("own.svg"), INK),
            Preview::Image(Picture { svg: true, .. }, ..)
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A jpeg `width` by `height`, its EXIF orientation `orientation` (1 to 8).
    fn jpeg(width: u32, height: u32, orientation: u8) -> Vec<u8> {
        let mut encoded = Vec::new();
        let pixels = vec![128u8; (width * height * 3) as usize];
        image::codecs::jpeg::JpegEncoder::new(&mut encoded)
            .encode(&pixels, width, height, image::ExtendedColorType::Rgb8)
            .unwrap();
        // APP1: `Exif`, a little-endian TIFF header, one IFD of one entry, Orientation (0x0112),
        // a SHORT.
        let mut app1 = vec![0xFF, 0xE1, 0x00, 0x22];
        app1.extend_from_slice(b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0");
        app1.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(app1.len(), 2 + 0x22);
        // Right after the start of the image.
        encoded.splice(2..2, app1);
        encoded
    }

    #[test]
    fn a_jpeg_turned_by_its_exif_orientation_is_read_turned() {
        let root = folder("exif");
        let size = |orientation: u8| {
            let path = root.join(format!("turned-{orientation}.jpg"));
            std::fs::write(&path, jpeg(4, 2, orientation)).unwrap();
            match read(&path, INK) {
                Preview::Image(picture, ..) => (picture.width, picture.height),
                _ => panic!("orientation {orientation} not read as an image"),
            }
        };
        // A quarter turn (6: 90°, 8: 270°, 5 and 7 flipped too) swaps the sides.
        for orientation in [5, 6, 7, 8] {
            assert_eq!(size(orientation), (2., 4.), "{orientation}");
        }
        for orientation in [1, 2, 3, 4] {
            assert_eq!(size(orientation), (4., 2.), "{orientation}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_image_larger_than_8192_a_side_is_refused_from_its_header() {
        let root = folder("large");
        std::fs::write(root.join("wide.png"), png(MOST_PIXELS + 1, 1)).unwrap();
        std::fs::write(root.join("tall.png"), png(1, MOST_PIXELS + 1)).unwrap();
        std::fs::write(root.join("most.png"), png(MOST_PIXELS, 1)).unwrap();
        let why = unread(&root.join("wide.png"));
        assert!(why.contains("8193 by 1 pixels"), "{why}");
        unread(&root.join("tall.png"));
        assert!(matches!(
            read(&root.join("most.png"), INK),
            Preview::Image(Picture { width: 8192., .. }, ..)
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A grey png `width` by `height`.
    fn png(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder as _;
        let mut encoded = Vec::new();
        let pixels = vec![0u8; (width * height) as usize];
        image::codecs::png::PngEncoder::new(&mut encoded)
            .write_image(&pixels, width, height, image::ExtendedColorType::L8)
            .unwrap();
        encoded
    }

    /// An SVG that names `/dev/zero`: GPUI's parser, drawing it, would read it forever.
    const ZERO_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="/dev/zero" width="10" height="10"/></svg>"#;

    /// The size and the bytes `read` gives of a file it shows as an image.
    fn drawn(path: &Path) -> (Picture, Arc<Image>) {
        match read(path, INK) {
            Preview::Image(picture, image, _) => (picture, image),
            _ => panic!("{} not read as an image", path.display()),
        }
    }

    #[test]
    fn a_cards_image_is_drawn_from_the_bytes_read_never_from_its_file_again() {
        let root = folder("bytes");
        let file = root.join("a.png");
        std::fs::write(&file, png(2, 1)).unwrap();
        let (picture, image) = drawn(&file);
        assert_eq!(
            picture,
            Picture {
                width: 2.,
                height: 1.,
                svg: false
            }
        );
        // Changed after it was read: what GPUI is given is what was checked.
        std::fs::write(&file, ZERO_SVG).unwrap();
        assert_eq!(image.format, ImageFormat::Png);
        assert_eq!(image.bytes(), png(2, 1).as_slice());
        // An SVG's bytes too, whatever its name says.
        let own = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10"/></svg>"#;
        let named = root.join("own.png");
        std::fs::write(&named, own).unwrap();
        let (picture, image) = drawn(&named);
        assert!(picture.svg);
        assert_eq!((picture.width, picture.height), (30., 10.));
        assert_eq!(image.format, ImageFormat::Svg);
        assert_eq!(image.bytes(), own.as_bytes());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_cards_image_is_refused_with_its_reason_as_a_pages_is() {
        let root = folder("refused");
        // A pipe: read, it would wait for a writer forever.
        let pipe = root.join("pipe.png");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        let why = unread(&pipe);
        assert!(why.contains("named pipe"), "{why}");
        // Larger than 10 MiB, though its header is a png's.
        let mut huge = png(2, 1);
        huge.resize(formats::LARGEST as usize + 1, 0);
        std::fs::write(root.join("huge.png"), huge).unwrap();
        let why = unread(&root.join("huge.png"));
        assert!(why.contains("too large"), "{why}");
        // Compressed: usvg would inflate it without bound, whatever its name.
        let gzip = b"\x1f\x8b\x08\x00\x00\x00\x00\x00";
        for name in ["big.svg", "big.png", "big.jpg"] {
            std::fs::write(root.join(name), gzip).unwrap();
            let why = unread(&root.join(name));
            assert!(why.contains("compressed"), "{name}: {why}");
        }
        // Larger than the side a page's images have at most.
        std::fs::write(root.join("wide.png"), png(MOST_PIXELS + 1, 1)).unwrap();
        let why = unread(&root.join("wide.png"));
        assert!(why.contains("8193 by 1 pixels"), "{why}");
        // An SVG naming a file, under a png's name.
        std::fs::write(root.join("zero.png"), ZERO_SVG).unwrap();
        let why = unread(&root.join("zero.png"));
        assert!(why.contains("names an image outside itself"), "{why}");
        // Each said as a page says it.
        assert!(why.starts_with("It cannot be drawn: "), "{why}");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// What a card says of a file `name` holding `bytes`, which `rature canvas` refuses alike.
    fn said_of(folder: &Path, name: &str, bytes: &[u8]) -> String {
        let path = folder.join(name);
        std::fs::write(&path, bytes).unwrap();
        let why = unread(&path);
        let refused = picture(&path).unwrap_err();
        assert_eq!(why, format!("It cannot be drawn: {refused}."), "{name}");
        why
    }

    #[test]
    fn a_cards_empty_image_is_said_to_be_empty() {
        let root = folder("empty");
        for name in ["a.gif", "a.png", "a.svg"] {
            let why = said_of(&root, name, b"");
            assert_eq!(why, "It cannot be drawn: it is empty.", "{name}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_cards_file_that_is_no_image_is_said_to_be_none() {
        let root = folder("no-image");
        let files: [(&str, &[u8]); 4] = [
            ("a.gif", b"# Notes\n"),
            ("a.svg", b"not a picture"),
            ("a.png", b"\x00\x01\x02\xff"),
            ("a.webp", b"<!DOCTYPE html><html><svg></svg></html>"),
        ];
        for (name, bytes) in files {
            let why = said_of(&root, name, bytes);
            let extension = name.strip_prefix('a').unwrap();
            assert!(why.contains("it is not an image"), "{name}: {why}");
            assert!(why.contains(extension), "{name}: {why}");
            assert!(!why.contains("SVG"), "{name}: {why}");
        }
        // An extension that is not plain is not repeated.
        let odd = not_an_image(Path::new("a.\u{202e}gnp")).to_string();
        assert_eq!(odd, "it is not an image");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_cards_broken_svg_is_said_to_be_a_broken_svg() {
        let root = folder("broken-svg");
        // By what it holds, whatever its name.
        for name in ["a.svg", "a.png"] {
            let why = said_of(&root, name, image_kind::samples::BROKEN_SVG.as_bytes());
            assert!(why.contains("it is a broken SVG ("), "{name}: {why}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_cards_image_cut_short_is_said_to_be_damaged() {
        let root = folder("cut");
        for (kind, extension, bytes) in image_kind::samples::cut() {
            let why = said_of(&root, &format!("a.{extension}"), &bytes);
            assert!(why.contains(&format!("it is a damaged {kind}")), "{why}");
        }
        // Whole, each is drawn.
        for (_, extension, bytes) in image_kind::samples::whole() {
            let path = root.join(format!("a.{extension}"));
            std::fs::write(&path, bytes).unwrap();
            drawn(&path);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_cards_jpeg_that_lacks_only_its_end_marker_is_drawn() {
        let root = folder("endless");
        let path = root.join("a.jpg");
        std::fs::write(&path, image_kind::samples::endless_jpeg()).unwrap();
        let (size, _) = drawn(&path);
        assert_eq!((size.width, size.height), (32., 32.));
        assert_eq!(picture(&path).unwrap(), size);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_cards_animated_gif_is_bounded_as_a_pages_is() {
        use crate::animation::{MOST_FRAMES, samples};
        let root = folder("animated");
        // GPUI, given its bytes, would decode every frame: past the bound, it is refused.
        let many = samples::gif(1, 1, &vec![(samples::RED, 100); MOST_FRAMES + 1]);
        std::fs::write(root.join("many.png"), many).unwrap();
        let why = unread(&root.join("many.png"));
        assert!(why.contains("more than 1000 frames"), "{why}");
        // Within it, a card shows the image GPUI draws from those bytes.
        let three = samples::gif(3, 2, &[(samples::RED, 100); 3]);
        std::fs::write(root.join("three.png"), &three).unwrap();
        let (picture, image) = drawn(&root.join("three.png"));
        assert_eq!((picture.width, picture.height), (3., 2.));
        assert_eq!(image.format, ImageFormat::Gif);
        assert_eq!(image.bytes(), three.as_slice());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_cards_animated_gif_or_webp_keeps_its_frames_to_play_and_a_still_one_none() {
        use crate::animation::samples::*;
        let root = folder("frames");
        let frames = |name: &str| match read(&root.join(name), INK) {
            Preview::Image(_, _, frames) => frames,
            _ => panic!("{name} not read as an image"),
        };
        std::fs::write(root.join("pump.gif"), gif(3, 2, &[(RED, 100), (BLUE, 200)])).unwrap();
        std::fs::write(
            root.join("pump.WEBP"),
            webp(3, 2, &[(RED, 100), (BLUE, 200)]),
        )
        .unwrap();
        std::fs::write(root.join("still.gif"), gif(3, 2, &[(RED, 100)])).unwrap();
        std::fs::write(root.join("still.webp"), still_webp(3, 2, RED)).unwrap();
        for name in ["pump.gif", "pump.WEBP"] {
            let played = frames(name).unwrap_or_else(|| panic!("{name} not played"));
            assert_eq!(played.frame_count(), 2, "{name}");
        }
        assert!(frames("still.gif").is_none());
        assert!(frames("still.webp").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_images_size_is_read_from_its_content_as_its_card_decides_it() {
        use crate::animation::{MOST_FRAMES, samples};
        let root = folder("picture");
        let frames = |count: usize| vec![(samples::RED, 100u32); count];
        let own = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10"/></svg>"#;
        let mut huge = png(2, 1);
        huge.resize(formats::LARGEST as usize + 1, 0);
        let mut long_svg = own.as_bytes().to_vec();
        long_svg.resize(formats::LARGEST as usize + 1, b' ');
        let files: [(&str, Vec<u8>); 14] = [
            ("a.png", png(2, 1)),
            ("svg-named-png.png", own.into()),
            ("png-named-svg.svg", png(4, 3)),
            ("text.png", b"not a picture".to_vec()),
            ("half.svg", b"<svg".to_vec()),
            ("zero.png", ZERO_SVG.into()),
            ("gzip.svg", b"\x1f\x8b\x08\x00\x00\x00\x00\x00".to_vec()),
            ("wide.png", png(MOST_PIXELS + 1, 1)),
            ("huge.png", huge),
            ("long.svg", long_svg),
            ("pump.gif", samples::gif(3, 2, &frames(3))),
            ("pump.webp", samples::webp(3, 2, &frames(3))),
            ("many.gif", samples::gif(1, 1, &frames(MOST_FRAMES + 1))),
            ("many.webp", samples::webp(1, 1, &frames(MOST_FRAMES + 1))),
        ];
        for (name, bytes) in &files {
            std::fs::write(root.join(name), bytes).unwrap();
        }
        let pipe = root.join("pipe.png");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        let names = files.iter().map(|(name, _)| *name);
        for name in names.chain(["pipe.png", "gone.png"]) {
            let path = root.join(name);
            match (picture(&path), read(&path, INK)) {
                (Ok(sized), Preview::Image(drawn, ..)) => assert_eq!(sized, drawn, "{name}"),
                (Err(_), Preview::Image(..)) => panic!("{name} is drawn, but has no size"),
                (Ok(_), _) => panic!("{name} has a size, but is not drawn"),
                (Err(_), _) => {}
            }
        }
        assert_eq!(
            picture(&root.join("svg-named-png.png")).unwrap(),
            Picture {
                width: 30.,
                height: 10.,
                svg: true
            }
        );
        assert!(!picture(&root.join("png-named-svg.svg")).unwrap().svg);
        // An animation the window refuses, its frames counted, never decoded.
        for name in ["many.gif", "many.webp"] {
            let why = picture(&root.join(name)).unwrap_err().to_string();
            assert!(why.contains("more than 1000 frames"), "{name}: {why}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_cards_image_changed_on_disk_is_read_and_checked_again() {
        let root = folder("changed");
        let file = root.join("a.png");
        std::fs::write(&file, png(2, 1)).unwrap();
        let (_, before) = drawn(&file);
        // Another image: its own bytes, and its own size.
        std::fs::write(&file, png(1, 3)).unwrap();
        let (picture, after) = drawn(&file);
        assert_eq!((picture.width, picture.height), (1., 3.));
        assert_eq!(after.bytes(), png(1, 3).as_slice());
        assert_ne!(before.id(), after.id());
        // Something it refuses now: refused, not drawn.
        std::fs::write(&file, ZERO_SVG).unwrap();
        let why = unread(&file);
        assert!(why.contains("names an image outside itself"), "{why}");
        std::fs::remove_file(&file).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(&file)
            .status()
            .unwrap();
        assert!(made.success());
        let why = unread(&file);
        assert!(why.contains("named pipe"), "{why}");
        std::fs::remove_dir_all(root).unwrap();
    }
}
