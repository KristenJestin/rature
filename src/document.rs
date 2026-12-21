use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{Image, RenderImage};
use markdown::mdast::Node;

use crate::{animation, canvas_files, math};

/// A picture drawn from source (a diagram, a formula): its SVG decoded by GPUI, and the size it
/// takes on screen. The SVG is drawn at `diagram::SCALE` times that size, so it stays sharp on a
/// scaled screen.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<gpui_kit::Image>,
    pub width: f32,
    pub height: f32,
    /// How far below its bottom edge the baseline of a formula sits: 0 for anything else.
    pub depth: f32,
}

pub enum Block {
    Heading(u8, Vec<Inline>),
    Paragraph(Vec<Inline>),
    Code {
        lang: Option<String>,
        text: String,
    },
    Picture(Picture),
    /// A Mermaid diagram, by its source: drawn off the main thread, once per source.
    Diagram(String),
    /// Source that could not be drawn, shown as code with the reason.
    Broken {
        source: String,
        error: String,
    },
    List {
        ordered: bool,
        start: u32,
        items: Vec<Item>,
    },
    Quote(Vec<Block>),
    /// A GitHub alert, `> [!NOTE]` and its kin.
    Alert(Alert, Vec<Block>),
    Table(Vec<Vec<Vec<Inline>>>),
    /// The YAML at the top of the file, as its keys and values when it is that flat.
    FrontMatter(Vec<(String, String)>),
    Footnote {
        label: String,
        blocks: Vec<Block>,
    },
    Image {
        url: String,
        alt: String,
        /// The file it shows, found and checked when the document was read: drawing it looks
        /// at no disk.
        file: Option<ImageFile>,
    },
    Rule,
}

/// A file of this disk that an image of a page shows, and how it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageFile {
    pub path: PathBuf,
    pub draw: Draw,
}

/// How an image's file is drawn, decided from its content when the document was read. GPUI is
/// never given its path: it would read the file when it first draws it, whatever it has become
/// by then, draw as an SVG whatever it does not know as another kind of image, whatever its
/// name, and its SVG parser reads every file an SVG names, whatever it is (`/dev/zero`).
#[derive(Clone, Debug, PartialEq)]
pub enum Draw {
    /// Its bytes, read once and checked ([`canvas_files::checked`]): a png, a jpeg... of at most
    /// [`canvas_files::MOST_PIXELS`] a side, or an SVG that names no file. GPUI decodes these,
    /// and never reads the file.
    Image(Arc<Image>),
    /// The frames of an animated gif or webp, decoded from its bytes as they were checked, and
    /// bounded ([`animation::frames`]): GPUI plays them. Given those bytes, it would draw a
    /// webp's first frame only.
    Frames(Arc<RenderImage>),
    /// Not drawn, and why.
    Refused(String),
}

impl ImageFile {
    /// The image file at `path`, read and checked as GPUI will draw it. Never reads a pipe or a
    /// device; reads a file whole, and parses an SVG: call it off the main thread.
    pub fn check(path: PathBuf) -> Self {
        let draw = match canvas_files::checked_frames(&path) {
            Ok((_, _, Some(frames))) => Draw::Frames(frames),
            Ok((image, _, None)) => Draw::Image(Arc::new(image)),
            Err(error) => Draw::Refused(format!("It cannot be drawn: {error}.")),
        };
        Self { path, draw }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Alert {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

pub struct Item {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone)]
pub enum Inline {
    Text(String, Marks),
    Math(Picture),
    /// An image among the text of a paragraph, shown as a lone image is.
    Image {
        url: String,
        alt: String,
        /// The file it shows, found and checked when the document was read, as `Block::Image`'s.
        file: Option<ImageFile>,
        /// The marks of the text around it: its `link` is the link it sits in, if any.
        marks: Marks,
    },
}

#[derive(Clone, Default)]
pub struct Marks {
    pub strong: bool,
    pub emphasis: bool,
    pub code: bool,
    pub strike: bool,
    pub sup: bool,
    /// Where the text leads, as written.
    pub link: Option<Arc<str>>,
    /// A relative link to a file or an anchor that is not there.
    pub broken: bool,
}

pub struct Heading {
    pub level: u8,
    pub text: String,
    pub block: usize,
}

/// A Markdown file read: its blocks, and for each top-level block where it is in the source.
pub struct Document {
    pub source: String,
    pub blocks: Vec<Block>,
    /// Byte range of each top-level block in `source`.
    pub spans: Vec<Range<usize>>,
    /// First line (from 1) of each top-level block.
    pub lines: Vec<usize>,
    /// Plain text of each top-level block, lowercased: what a search looks into.
    pub texts: Vec<String>,
    pub headings: Vec<Heading>,
    /// Heading slugs and footnote anchors (`fn-<label>`), to the top-level block they are in.
    pub anchors: HashMap<String, usize>,
}

impl Document {
    pub fn source_of(&self, block: usize) -> &str {
        &self.source[self.spans[block].clone()]
    }

    /// The top-level block at line `line`, or the last before it.
    pub fn block_at_line(&self, line: usize) -> usize {
        self.lines
            .partition_point(|&start| start <= line)
            .saturating_sub(1)
    }
}

fn options() -> markdown::ParseOptions {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    options.constructs.frontmatter = true;
    options
}

/// Whether a top-level node is shown as a block: what `Reader::block` reads.
fn makes_block(node: &Node) -> bool {
    matches!(
        node,
        Node::Heading(_)
            | Node::Paragraph(_)
            | Node::Code(_)
            | Node::Math(_)
            | Node::List(_)
            | Node::Blockquote(_)
            | Node::Table(_)
            | Node::Yaml(_)
            | Node::FootnoteDefinition(_)
            | Node::Html(_)
            | Node::ThematicBreak(_)
    )
}

/// Where each top-level block of `source` is, as `Document::spans` has it, without drawing its
/// formulas nor checking its links: what finding a block again after a format needs.
pub fn block_spans(source: &str) -> Vec<Range<usize>> {
    let root = markdown::to_mdast(source, &options()).expect("Markdown without MDX never fails");
    root.children()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|node| makes_block(node))
        .filter_map(|node| node.position().map(|p| p.start.offset..p.end.offset))
        .collect()
}

/// Reads `source`; formulas are drawn in `ink`. Relative links are checked against `folder`, and
/// images found there. It is slow on a long file (formulas, disk): call it off the main thread.
pub fn parse(source: &str, ink: &str, folder: Option<&Path>) -> Document {
    let root = markdown::to_mdast(source, &options()).expect("Markdown without MDX never fails");
    let nodes = root.children().map(Vec::as_slice).unwrap_or_default();
    let reader = Reader { ink };
    let mut doc = Document {
        source: source.to_string(),
        blocks: Vec::new(),
        spans: Vec::new(),
        lines: Vec::new(),
        texts: Vec::new(),
        headings: Vec::new(),
        anchors: HashMap::new(),
    };
    let mut slugs = Slugs::default();
    for node in nodes {
        let Some(block) = reader.block(node) else {
            continue;
        };
        let index = doc.blocks.len();
        if let Block::Heading(level, inlines) = &block {
            let text = plain_inlines(inlines);
            let slug = slugs.next(&text);
            doc.anchors.insert(slug, index);
            doc.headings.push(Heading {
                level: *level,
                text,
                block: index,
            });
        }
        if let Block::Footnote { label, .. } = &block {
            doc.anchors.insert(format!("fn-{label}"), index);
        }
        let position = node.position().expect("parsed nodes have a position");
        doc.spans.push(position.start.offset..position.end.offset);
        doc.lines.push(position.start.line);
        doc.texts.push(plain(&block).to_lowercase());
        doc.blocks.push(block);
    }
    if let Some(folder) = folder {
        let links = Links::new(folder.to_path_buf(), doc.anchors.keys().cloned().collect());
        for block in &mut doc.blocks {
            check_links(block, &links);
        }
    }
    doc
}

struct Reader<'a> {
    ink: &'a str,
}

impl Reader<'_> {
    fn blocks(&self, nodes: &[Node]) -> Vec<Block> {
        nodes.iter().filter_map(|node| self.block(node)).collect()
    }

    fn block(&self, node: &Node) -> Option<Block> {
        Some(match node {
            Node::Heading(h) => Block::Heading(
                h.depth,
                images_as_text(self.inlines(&h.children, &Marks::default())),
            ),
            Node::Paragraph(p) => match p.children.as_slice() {
                [Node::Image(image)] => Block::Image {
                    url: image.url.clone(),
                    alt: image.alt.clone(),
                    file: None,
                },
                children => Block::Paragraph(self.inlines(children, &Marks::default())),
            },
            Node::Code(c) if c.lang.as_deref() == Some("mermaid") => {
                Block::Diagram(c.value.clone())
            }
            Node::Code(c) => Block::Code {
                lang: c.lang.clone(),
                text: c.value.clone(),
            },
            Node::Math(m) => match math::render(&m.value, true, self.ink) {
                Ok(picture) => Block::Picture(picture),
                Err(error) => Block::Broken {
                    source: m.value.clone(),
                    error,
                },
            },
            Node::List(l) => Block::List {
                ordered: l.ordered,
                start: l.start.unwrap_or(1),
                items: l
                    .children
                    .iter()
                    .filter_map(|child| match child {
                        Node::ListItem(item) => Some(Item {
                            checked: item.checked,
                            blocks: self.blocks(&item.children),
                        }),
                        _ => None,
                    })
                    .collect(),
            },
            Node::Blockquote(q) => match alert(&q.children) {
                Some((kind, rest)) => Block::Alert(kind, self.blocks(&rest)),
                None => Block::Quote(self.blocks(&q.children)),
            },
            Node::Table(t) => Block::Table(
                t.children
                    .iter()
                    .map(|row| {
                        row.children()
                            .into_iter()
                            .flatten()
                            .map(|cell| {
                                images_as_text(self.inlines(
                                    cell.children().map(Vec::as_slice).unwrap_or_default(),
                                    &Marks::default(),
                                ))
                            })
                            .collect()
                    })
                    .collect(),
            ),
            Node::Yaml(y) => Block::FrontMatter(front_matter(&y.value)),
            Node::FootnoteDefinition(f) => Block::Footnote {
                label: f.label.clone().unwrap_or_else(|| f.identifier.clone()),
                blocks: self.blocks(&f.children),
            },
            Node::Html(h) => Block::Code {
                lang: Some("html".into()),
                text: h.value.clone(),
            },
            Node::ThematicBreak(_) => Block::Rule,
            _ => return None,
        })
    }

    fn inlines(&self, nodes: &[Node], marks: &Marks) -> Vec<Inline> {
        let mut out = Vec::new();
        for node in nodes {
            let with = |change: fn(&mut Marks)| {
                let mut marks = marks.clone();
                change(&mut marks);
                marks
            };
            match node {
                Node::Text(t) => out.push(Inline::Text(t.value.clone(), marks.clone())),
                Node::InlineCode(c) => {
                    out.push(Inline::Text(c.value.clone(), with(|m| m.code = true)))
                }
                Node::Strong(s) => {
                    out.extend(self.inlines(&s.children, &with(|m| m.strong = true)))
                }
                Node::Emphasis(e) => {
                    out.extend(self.inlines(&e.children, &with(|m| m.emphasis = true)))
                }
                Node::Delete(d) => {
                    out.extend(self.inlines(&d.children, &with(|m| m.strike = true)))
                }
                Node::Link(l) => {
                    let mut linked = marks.clone();
                    linked.link = Some(l.url.as_str().into());
                    out.extend(self.inlines(&l.children, &linked));
                }
                Node::Image(i) => out.push(Inline::Image {
                    url: i.url.clone(),
                    alt: i.alt.clone(),
                    file: None,
                    marks: marks.clone(),
                }),
                Node::FootnoteReference(f) => {
                    let label = f.label.clone().unwrap_or_else(|| f.identifier.clone());
                    let mut linked = marks.clone();
                    linked.sup = true;
                    linked.link = Some(format!("#fn-{label}").into());
                    out.push(Inline::Text(label, linked));
                }
                Node::Break(_) => out.push(Inline::Text("\n".into(), marks.clone())),
                Node::InlineMath(m) => match math::render(&m.value, false, self.ink) {
                    Ok(picture) => out.push(Inline::Math(picture)),
                    Err(_) => out.push(Inline::Text(m.value.clone(), with(|m| m.code = true))),
                },
                Node::Html(h) => out.push(Inline::Text(h.value.clone(), with(|m| m.code = true))),
                _ => {}
            }
        }
        out
    }
}

/// A heading or a table's cell keeps to one line of text, and an image is drawn on a line of
/// its own: there, its alt text stands for it, linked to the image.
fn images_as_text(inlines: Vec<Inline>) -> Vec<Inline> {
    inlines
        .into_iter()
        .map(|inline| match inline {
            Inline::Image {
                url,
                alt,
                mut marks,
                ..
            } => {
                marks.link = Some(url.as_str().into());
                let alt = if alt.is_empty() { "image" } else { &alt };
                Inline::Text(format!("[{alt}]"), marks)
            }
            inline => inline,
        })
        .collect()
}

/// `> [!NOTE]` and its kin: the kind, and the quote without its marker.
fn alert(children: &[Node]) -> Option<(Alert, Vec<Node>)> {
    let Some(Node::Paragraph(first)) = children.first() else {
        return None;
    };
    let Some(Node::Text(text)) = first.children.first() else {
        return None;
    };
    let rest = text.value.strip_prefix("[!")?;
    let (name, after) = rest.split_once(']')?;
    let kind = match name.to_ascii_uppercase().as_str() {
        "NOTE" => Alert::Note,
        "TIP" => Alert::Tip,
        "IMPORTANT" => Alert::Important,
        "WARNING" => Alert::Warning,
        "CAUTION" => Alert::Caution,
        _ => return None,
    };
    let mut first = first.clone();
    let after = after.trim_start_matches([' ', '\n']);
    if after.is_empty() {
        first.children.remove(0);
        // The break that followed the marker.
        if matches!(first.children.first(), Some(Node::Break(_))) {
            first.children.remove(0);
        }
    } else if let Some(Node::Text(text)) = first.children.first_mut() {
        text.value = after.to_string();
    }
    let mut rest: Vec<Node> = Vec::new();
    if !first.children.is_empty() {
        rest.push(Node::Paragraph(first));
    }
    rest.extend(children[1..].iter().cloned());
    Some((kind, rest))
}

fn front_matter(yaml: &str) -> Vec<(String, String)> {
    use yaml_rust2::{Yaml, YamlLoader};
    fn scalar(value: &Yaml) -> Option<String> {
        match value {
            Yaml::String(s) | Yaml::Real(s) => Some(s.clone()),
            Yaml::Integer(i) => Some(i.to_string()),
            Yaml::Boolean(b) => Some(b.to_string()),
            Yaml::Array(items) => items
                .iter()
                .map(|item| match item {
                    Yaml::Array(_) | Yaml::Hash(_) => None,
                    item => scalar(item),
                })
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join(", ")),
            _ => None,
        }
    }
    match YamlLoader::load_from_str(yaml)
        .ok()
        .and_then(|docs| docs.into_iter().next())
    {
        Some(Yaml::Hash(hash)) => hash
            .iter()
            .map(|(key, value)| {
                let key = scalar(key).unwrap_or_default();
                let value = scalar(value).unwrap_or_else(|| "…".into());
                (key, value)
            })
            .collect(),
        _ => vec![(String::new(), yaml.to_string())],
    }
}

/// Marks the relative links that lead nowhere: a file that is not there, or an anchor of this
/// file that no heading or footnote has. Finds the file each image shows.
fn check_links(block: &mut Block, links: &Links) {
    let check = |inlines: &mut Vec<Inline>| {
        for inline in inlines {
            match inline {
                Inline::Text(_, marks) => {
                    if let Some(link) = &marks.link {
                        marks.broken = links.broken(link);
                    }
                }
                Inline::Image { url, file, .. } => *file = links.image(url),
                Inline::Math(_) => {}
            }
        }
    };
    match block {
        Block::Heading(_, inlines) | Block::Paragraph(inlines) => check(inlines),
        Block::Table(rows) => rows.iter_mut().flatten().for_each(check),
        Block::Quote(blocks) | Block::Alert(_, blocks) | Block::Footnote { blocks, .. } => {
            blocks.iter_mut().for_each(|b| check_links(b, links))
        }
        Block::List { items, .. } => items
            .iter_mut()
            .flat_map(|item| item.blocks.iter_mut())
            .for_each(|b| check_links(b, links)),
        Block::Image { url, file, .. } => *file = links.image(url),
        _ => {}
    }
}

/// What a document's links are checked against. Each file is looked for once, and each image
/// read once, however its address is written: a document that links or shows the same file a
/// hundred times, or a block edited and drawn again with these links, asks the disk once.
pub struct Links {
    pub folder: PathBuf,
    pub anchors: Vec<String>,
    found: RefCell<HashMap<PathBuf, bool>>,
    /// How the images read are drawn, by their file's device and inode: they share their bytes.
    images: RefCell<HashMap<(u64, u64), Draw>>,
    /// The bytes the images still drawable may take, all together: [`IMAGES_MOST`] at first.
    room: Cell<u64>,
}

/// The most bytes a document's images take, all together, or a canvas's: each is held whole,
/// up to [`crate::formats::LARGEST`], and an animation of a document as its frames, decoded.
pub const IMAGES_MOST: u64 = 256 * 1024 * 1024;

impl Links {
    pub fn new(folder: PathBuf, anchors: Vec<String>) -> Self {
        Self {
            folder,
            anchors,
            found: RefCell::default(),
            images: RefCell::default(),
            room: Cell::new(IMAGES_MOST),
        }
    }

    pub fn broken(&self, link: &str) -> bool {
        if target(link) != Target::Local {
            return false;
        }
        let (file, anchor) = link.split_once('#').unwrap_or((link, ""));
        if file.is_empty() {
            return !anchor.is_empty() && !self.anchors.iter().any(|a| a == anchor);
        }
        !self.exists(&self.folder.join(decode(file)))
    }

    /// The file an image shows, when it is on this disk, checked; never one on the web.
    fn image(&self, url: &str) -> Option<ImageFile> {
        if url.contains("://") {
            return None;
        }
        let file = self.folder.join(decode(url));
        if !self.exists(&file) {
            return None;
        }
        let key = std::fs::metadata(&file)
            .ok()
            .map(|meta| (meta.dev(), meta.ino()));
        if let Some(key) = key
            && let Some(draw) = self.images.borrow().get(&key)
        {
            return Some(ImageFile {
                path: file,
                draw: draw.clone(),
            });
        }
        let mut checked = ImageFile::check(file);
        let taken = match &checked.draw {
            Draw::Image(image) => Some(image.bytes.len() as u64),
            // Held decoded: they take far more than the file they come from.
            Draw::Frames(frames) => Some(animation::size(frames)),
            Draw::Refused(_) => None,
        };
        if let Some(taken) = taken {
            match self.room.get().checked_sub(taken) {
                Some(left) => self.room.set(left),
                None => {
                    checked.draw = Draw::Refused(format!(
                        "It is not drawn: the images of this document take more than {} MiB.",
                        IMAGES_MOST / (1024 * 1024)
                    ))
                }
            }
        }
        if let Some(key) = key {
            self.images.borrow_mut().insert(key, checked.draw.clone());
        }
        Some(checked)
    }

    fn exists(&self, path: &Path) -> bool {
        *self
            .found
            .borrow_mut()
            .entry(path.to_path_buf())
            .or_insert_with(|| path.exists())
    }

    /// How many files were looked for on disk.
    #[cfg(test)]
    fn looked_for(&self) -> usize {
        self.found.borrow().len()
    }
}

/// Where a link leads.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    /// A page on the web or a mail to write: opened by the desktop.
    Web,
    /// Any other scheme (`file:`, `smb:`, `vscode:`...): a file read is not trusted to open it.
    Foreign,
    /// A file beside this one, or an anchor of it.
    Local,
}

/// Where `link` leads: its scheme, if it has one, says it.
pub fn target(link: &str) -> Target {
    let link = link.trim();
    let scheme = link
        .split_once(':')
        .map(|(scheme, _)| scheme)
        .filter(|scheme| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        });
    match scheme.map(str::to_ascii_lowercase).as_deref() {
        None => Target::Local,
        Some("http" | "https" | "mailto") => Target::Web,
        Some(_) => Target::Foreign,
    }
}

/// Whether `link` leaves Rature: any scheme, the web's and mail's as the others, whether a click
/// opens it or not. A file of the folder, an anchor or a canvas is Rature's own.
pub fn external(link: &str) -> bool {
    target(link) != Target::Local
}

/// `%20` and its kin, as a link to a file writes them.
pub fn decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%' && i + 2 < bytes.len())
            .then(|| std::str::from_utf8(&bytes[i + 1..i + 3]).ok())
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// GitHub's anchors: lowercase, punctuation dropped, spaces as dashes, a repeat numbered.
#[derive(Default)]
struct Slugs(HashMap<String, usize>);

impl Slugs {
    fn next(&mut self, text: &str) -> String {
        let base: String = text
            .trim()
            .to_lowercase()
            .chars()
            .filter_map(|c| match c {
                ' ' => Some('-'),
                c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
                _ => None,
            })
            .collect();
        let seen = self.0.entry(base.clone()).or_insert(0);
        let slug = if *seen == 0 {
            base
        } else {
            format!("{base}-{seen}")
        };
        *seen += 1;
        slug
    }
}

pub fn plain_inlines(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(text, _) => text.as_str(),
            Inline::Image { alt, .. } => alt.as_str(),
            Inline::Math(_) => "",
        })
        .collect()
}

/// A block's text, without its marks: what a search reads.
pub fn plain(block: &Block) -> String {
    let join = |parts: Vec<String>| parts.join("\n");
    match block {
        Block::Heading(_, inlines) | Block::Paragraph(inlines) => plain_inlines(inlines),
        Block::Code { text, .. } => text.clone(),
        Block::Diagram(source) | Block::Broken { source, .. } => source.clone(),
        Block::List { items, .. } => join(
            items
                .iter()
                .flat_map(|item| item.blocks.iter().map(plain))
                .collect(),
        ),
        Block::Quote(blocks) | Block::Alert(_, blocks) | Block::Footnote { blocks, .. } => {
            join(blocks.iter().map(plain).collect())
        }
        Block::Table(rows) => join(
            rows.iter()
                .map(|row| {
                    row.iter()
                        .map(|cell| plain_inlines(cell))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect(),
        ),
        Block::FrontMatter(pairs) => join(pairs.iter().map(|(k, v)| format!("{k} {v}")).collect()),
        Block::Image { alt, .. } => alt.clone(),
        Block::Picture(_) | Block::Rule => String::new(),
    }
}

/// An image a block shows, as it is drawn: from `url`, its `file` when found, inside the link
/// `link` when it sits in one.
#[derive(Debug, PartialEq)]
pub struct Shown<'a> {
    pub url: &'a str,
    pub alt: &'a str,
    pub file: Option<&'a ImageFile>,
    pub link: Option<&'a str>,
}

/// The images a paragraph or a lone image shows, in order: what stays drawn under the block's
/// source while it is edited. None for any other block, whose editor shows it otherwise.
pub fn block_images(block: &Block) -> Vec<Shown<'_>> {
    match block {
        Block::Image { url, alt, file } => vec![Shown {
            url,
            alt,
            file: file.as_ref(),
            link: None,
        }],
        Block::Paragraph(inlines) => inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Image {
                    url,
                    alt,
                    file,
                    marks,
                } => Some(Shown {
                    url,
                    alt,
                    file: file.as_ref(),
                    link: marks.link.as_deref(),
                }),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The sources of the diagrams in `blocks`, at any depth.
pub fn diagrams(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Diagram(source) => out.push(source.clone()),
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. } => diagrams(inner, out),
            Block::List { items, .. } => items.iter().for_each(|item| diagrams(&item.blocks, out)),
            _ => {}
        }
    }
}

/// The animations the images of `blocks` play, at any depth: what GPUI holds of each frame it
/// drew is let go of once a page no longer shows them.
pub fn animations(blocks: &[Block], out: &mut Vec<Arc<RenderImage>>) {
    for block in blocks {
        match block {
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. } => animations(inner, out),
            Block::List { items, .. } => {
                items.iter().for_each(|item| animations(&item.blocks, out))
            }
            _ => out.extend(block_images(block).into_iter().filter_map(|shown| {
                match shown.file.map(|file| &file.draw) {
                    Some(Draw::Frames(frames)) => Some(frames.clone()),
                    _ => None,
                }
            })),
        }
    }
}

/// The code blocks in `blocks`, at any depth, as (language, text).
pub fn code_blocks(blocks: &[Block], out: &mut Vec<(String, String)>) {
    for block in blocks {
        match block {
            Block::Code { lang, text } => {
                out.push((lang.clone().unwrap_or_default(), text.clone()))
            }
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. } => code_blocks(inner, out),
            Block::List { items, .. } => {
                items.iter().for_each(|item| code_blocks(&item.blocks, out))
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats;
    use gpui_kit::ImageFormat;

    const SAMPLE: &str = include_str!("../examples/sample.md");
    const INK: &str = "#c0caf5";

    fn count(doc: &Document, f: fn(&Block) -> bool) -> usize {
        doc.blocks.iter().filter(|b| f(b)).count()
    }

    #[test]
    fn a_display_formula_becomes_a_picture_and_a_mermaid_block_a_diagram() {
        let doc = parse(SAMPLE, INK, None);
        assert_eq!(count(&doc, |b| matches!(b, Block::Broken { .. })), 0);
        assert_eq!(count(&doc, |b| matches!(b, Block::Picture(_))), 1);
        assert_eq!(count(&doc, |b| matches!(b, Block::Diagram(_))), 1);
    }

    #[test]
    fn inline_math_sits_in_its_paragraph() {
        let doc = parse(SAMPLE, INK, None);
        let inline = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(inlines) => Some(inlines),
                _ => None,
            })
            .flatten()
            .filter(|i| matches!(i, Inline::Math(_)))
            .count();
        assert_eq!(inline, 2);
    }

    #[test]
    fn a_diagram_is_drawn_larger_than_it_shows() {
        let picture = crate::diagram::render(
            "flowchart LR\n A --> B",
            &crate::diagram::Colors::of(&gpui_design_system::Palette::base()),
        )
        .unwrap();
        let svg = std::str::from_utf8(picture.image.bytes()).unwrap();
        let drawn = format!("width=\"{}\"", picture.width * crate::diagram::SCALE);
        assert!(
            svg[..svg.find('>').unwrap()].contains(&drawn),
            "{}",
            &svg[..200]
        );
    }

    #[test]
    fn headings_get_github_anchors_and_each_block_its_source() {
        let doc = parse("# One two!\n\ntext\n\n# One two!\n", INK, None);
        assert_eq!(doc.anchors["one-two"], 0);
        assert_eq!(doc.anchors["one-two-1"], 2);
        assert_eq!(doc.source_of(1), "text");
        assert_eq!(doc.lines, [1, 3, 5]);
        assert_eq!(doc.block_at_line(4), 1);
    }

    #[test]
    fn an_alert_loses_its_marker_and_keeps_its_text() {
        let doc = parse("> [!WARNING]\n> Mind the gap.\n", INK, None);
        let Block::Alert(Alert::Warning, blocks) = &doc.blocks[0] else {
            panic!("not an alert")
        };
        assert_eq!(plain(&blocks[0]).trim(), "Mind the gap.");
    }

    #[test]
    fn front_matter_reads_as_keys_and_values() {
        let doc = parse(
            "---\ntitle: Gardening\ntags: [seeds, soil]\n---\n\n# T\n",
            INK,
            None,
        );
        let Block::FrontMatter(pairs) = &doc.blocks[0] else {
            panic!("no front matter")
        };
        assert_eq!(pairs[0], ("title".into(), "Gardening".into()));
        assert_eq!(pairs[1], ("tags".into(), "seeds, soil".into()));
    }

    #[test]
    fn only_the_web_and_mail_open_outside() {
        for web in [
            "https://x.org",
            "http://x.org/a",
            "mailto:a@b.c",
            "HTTPS://X.ORG",
        ] {
            assert_eq!(target(web), Target::Web, "{web}");
        }
        for foreign in [
            "file:///etc/passwd",
            "file:/etc/passwd",
            "smb://host/share",
            "vscode://file/x",
            "javascript:alert(1)",
            "ftp://x.org",
        ] {
            assert_eq!(target(foreign), Target::Foreign, "{foreign}");
        }
        for local in [
            "a.md",
            "../b.md#c",
            "#anchor",
            "docs/x y.md",
            "/abs/path.md",
        ] {
            assert_eq!(target(local), Target::Local, "{local}");
        }
    }

    #[test]
    fn links_that_leave_rature_are_told_from_the_others() {
        // The web and mail, and any other scheme, however a click treats them.
        for link in [
            "https://x.org/a?b=c#d",
            "HTTP://X.ORG",
            "mailto:a@b.c",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "vscode://file/x",
            "made-up+scheme.1:anything",
            " https://x.org ",
        ] {
            assert!(external(link), "{link}");
        }
        // A file of the folder, an anchor, a canvas: Rature opens them itself.
        for link in [
            "note.md",
            "../x.md",
            "#heading",
            "file.canvas",
            "docs/x y.md#part",
            "/abs/path.md",
            "",
            "1:2.md",
        ] {
            assert!(!external(link), "{link}");
        }
    }

    #[test]
    fn links_to_missing_files_and_anchors_are_broken() {
        let folder = std::env::temp_dir().join(format!("rature-links-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("there.md"), "# There\n").unwrap();
        let doc = parse(
            "# Here\n\n[a](there.md) [b](gone.md) [c](#here) [d](#nowhere) [e](https://x.org)\n",
            INK,
            Some(&folder),
        );
        let Block::Paragraph(inlines) = &doc.blocks[1] else {
            panic!("not a paragraph")
        };
        let broken: Vec<bool> = inlines
            .iter()
            .filter_map(|i| match i {
                Inline::Text(_, m) if m.link.is_some() => Some(m.broken),
                _ => None,
            })
            .collect();
        assert_eq!(broken, [false, true, false, true, false]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn each_file_is_looked_for_once_and_images_are_found_when_read() {
        let folder = std::env::temp_dir().join(format!("rature-images-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.png"), b"png").unwrap();
        let links = Links::new(folder.clone(), Vec::new());
        for _ in 0..3 {
            assert!(!links.broken("a.png"));
            assert!(links.broken("gone.md"));
        }
        assert_eq!(links.looked_for(), 2);
        let doc = parse("![a](a.png)\n\n![b](gone.png)\n", INK, Some(&folder));
        let paths: Vec<Option<PathBuf>> = doc
            .blocks
            .iter()
            .map(|b| match b {
                Block::Image { file, .. } => file.as_ref().map(|file| file.path.clone()),
                _ => panic!("not an image"),
            })
            .collect();
        assert_eq!(paths, [Some(folder.join("a.png")), None]);
        std::fs::remove_dir_all(folder).unwrap();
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

    /// A folder of its own with `a.png` in it, for a test named `name`.
    fn images_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("rature-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.png"), png(2, 1)).unwrap();
        folder
    }

    /// The images of a paragraph, in order: (alt, file found, link it sits in).
    fn images(block: &Block) -> Vec<(String, Option<PathBuf>, Option<String>)> {
        let Block::Paragraph(inlines) = block else {
            panic!("not a paragraph")
        };
        inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Image {
                    alt, file, marks, ..
                } => Some((
                    alt.clone(),
                    file.as_ref().map(|file| file.path.clone()),
                    marks.link.as_deref().map(str::to_string),
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_image_after_text_is_an_image_of_its_paragraph() {
        let folder = images_folder("after-text");
        let doc = parse(
            "**The greenhouse** (north side). ![Seedlings](a.png)\n",
            INK,
            Some(&folder),
        );
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("not a paragraph")
        };
        assert!(matches!(inlines.last(), Some(Inline::Image { .. })));
        assert_eq!(
            images(&doc.blocks[0]),
            [("Seedlings".into(), Some(folder.join("a.png")), None)]
        );
        assert_eq!(doc.texts[0], "the greenhouse (north side). seedlings");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_images_kept_under_an_edited_block_are_those_it_shows() {
        let folder = images_folder("kept");
        let doc = parse(
            "**The pump** (east well). ![Valve](a.png) and [![Gauge](b.png)](notes.md)\n\n\
             ![Tank](a.png)\n\n\
             Only words here.\n\n\
             # A title\n",
            INK,
            Some(&folder),
        );
        let a = ImageFile {
            path: folder.join("a.png"),
            draw: Draw::Image(Arc::new(Image::from_bytes(ImageFormat::Png, png(2, 1)))),
        };
        assert_eq!(
            block_images(&doc.blocks[0]),
            [
                Shown {
                    url: "a.png",
                    alt: "Valve",
                    file: Some(&a),
                    link: None,
                },
                Shown {
                    url: "b.png",
                    alt: "Gauge",
                    file: None,
                    link: Some("notes.md"),
                },
            ]
        );
        assert_eq!(
            block_images(&doc.blocks[1]),
            [Shown {
                url: "a.png",
                alt: "Tank",
                file: Some(&a),
                link: None,
            }]
        );
        assert!(block_images(&doc.blocks[2]).is_empty());
        assert!(block_images(&doc.blocks[3]).is_empty());
        // Read once: the two images of `a.png` share its bytes.
        let (first, second) = (draws(&doc.blocks[0]), draws(&doc.blocks[1]));
        let ([Some(Draw::Image(valve)), None], [Some(Draw::Image(tank))]) =
            (first.as_slice(), second.as_slice())
        else {
            panic!("a.png not drawn")
        };
        assert!(Arc::ptr_eq(valve, tank));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn two_images_in_a_paragraph_keep_their_order_and_the_web_is_not_looked_for() {
        let folder = images_folder("two");
        let doc = parse(
            "![a](a.png) then ![b](gone.png) and ![c](https://x.org/c.png)\n",
            INK,
            Some(&folder),
        );
        assert_eq!(
            images(&doc.blocks[0]),
            [
                ("a".into(), Some(folder.join("a.png")), None),
                ("b".into(), None, None),
                ("c".into(), None, None),
            ]
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_in_a_list_item_is_an_image() {
        let folder = images_folder("list");
        let doc = parse("- Sow them: ![Trays](a.png)\n", INK, Some(&folder));
        let Block::List { items, .. } = &doc.blocks[0] else {
            panic!("not a list")
        };
        assert_eq!(
            images(&items[0].blocks[0]),
            [("Trays".into(), Some(folder.join("a.png")), None)]
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_in_a_link_is_drawn_and_keeps_the_link() {
        let folder = images_folder("link");
        let doc = parse(
            "[![a](a.png)](https://x.org)\n\nSee [![b](a.png)](other.md).\n",
            INK,
            Some(&folder),
        );
        assert_eq!(
            images(&doc.blocks[0]),
            [(
                "a".into(),
                Some(folder.join("a.png")),
                Some("https://x.org".into())
            )]
        );
        assert_eq!(
            images(&doc.blocks[1]),
            [(
                "b".into(),
                Some(folder.join("a.png")),
                Some("other.md".into())
            )]
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// An SVG that names `/dev/zero`: GPUI's parser, given its path, would read that until
    /// Rature is killed.
    const ZERO_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10"><image href="/dev/zero" width="10" height="10"/><image xlink:href="/dev/zero" width="10" height="10"/></svg>"#;

    /// An SVG with an image of its own, in a `data:` address: no file.
    const OWN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="data:image/png;base64,AAAA" width="10" height="10"/></svg>"#;

    /// How the file each image of `block` shows is drawn, in order; none when it is not found.
    fn draws(block: &Block) -> Vec<Option<Draw>> {
        block_images(block)
            .into_iter()
            .map(|shown| shown.file.map(|file| file.draw.clone()))
            .collect()
    }

    /// Why the file of the one image of `block` is not drawn.
    fn refused(block: &Block) -> String {
        match draws(block).as_slice() {
            [Some(Draw::Refused(why))] => why.clone(),
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn an_svg_in_a_page_that_names_a_file_is_refused_without_reading_it() {
        let folder = images_folder("svg-href");
        std::fs::write(folder.join("zero.svg"), ZERO_SVG).unwrap();
        std::fs::write(folder.join("own.svg"), OWN_SVG).unwrap();
        // Parsed at once: `/dev/zero` is never read.
        let doc = parse(
            "![Zero](zero.svg)\n\nSee ![Zero](zero.svg) here.\n\n![Own](own.svg)\n",
            INK,
            Some(&folder),
        );
        for block in &doc.blocks[..2] {
            let why = refused(block);
            assert!(why.contains("names an image outside itself"), "{why}");
        }
        // A `data:` image is drawn, from the bytes read and checked, never from the file again.
        let own = draws(&doc.blocks[2]);
        let [Some(Draw::Image(image))] = own.as_slice() else {
            panic!("own.svg not drawn from its bytes")
        };
        assert_eq!(image.format, ImageFormat::Svg);
        assert_eq!(image.bytes(), OWN_SVG.as_bytes());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_is_drawn_as_its_content_says_not_as_its_name_says() {
        let folder = images_folder("content");
        // GPUI draws as an SVG whatever it does not know as another image, whatever its name.
        std::fs::write(folder.join("zero.png"), ZERO_SVG).unwrap();
        std::fs::write(folder.join("own.png"), OWN_SVG).unwrap();
        let doc = parse(
            "![A](a.png)\n\n![Zero](zero.png)\n\n![Own](own.png)\n",
            INK,
            Some(&folder),
        );
        let first = draws(&doc.blocks[0]);
        let [Some(Draw::Image(a))] = first.as_slice() else {
            panic!("a.png not drawn")
        };
        assert_eq!(a.format, ImageFormat::Png);
        let why = refused(&doc.blocks[1]);
        assert!(why.contains("names an image outside itself"), "{why}");
        assert!(matches!(
            draws(&doc.blocks[2]).as_slice(),
            [Some(Draw::Image(image))] if image.format == ImageFormat::Svg
        ));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_is_drawn_from_the_bytes_read_never_from_its_file_again() {
        let folder = images_folder("page-bytes");
        let doc = parse("![A](a.png)\n", INK, Some(&folder));
        // Changed after the page was read: what is drawn is what was checked.
        std::fs::write(folder.join("a.png"), ZERO_SVG).unwrap();
        let first = draws(&doc.blocks[0]);
        let [Some(Draw::Image(a))] = first.as_slice() else {
            panic!("a.png not drawn")
        };
        assert_eq!(a.format, ImageFormat::Png);
        assert_eq!(a.bytes(), png(2, 1).as_slice());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_png_larger_than_8192_a_side_is_refused_from_its_header() {
        let folder = images_folder("page-large");
        std::fs::write(
            folder.join("wide.png"),
            png(canvas_files::MOST_PIXELS + 1, 1),
        )
        .unwrap();
        std::fs::write(folder.join("most.png"), png(canvas_files::MOST_PIXELS, 1)).unwrap();
        let doc = parse("![W](wide.png)\n\n![M](most.png)\n", INK, Some(&folder));
        let why = refused(&doc.blocks[0]);
        assert!(why.contains("8193 by 1 pixels"), "{why}");
        assert!(matches!(
            draws(&doc.blocks[1]).as_slice(),
            [Some(Draw::Image(_))]
        ));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_written_in_several_ways_is_read_once() {
        let folder = images_folder("page-spellings");
        std::fs::create_dir(folder.join("sub")).unwrap();
        let doc = parse(
            "![A](a.png)\n\n![B](./a.png)\n\n![C](sub/../a.png)\n",
            INK,
            Some(&folder),
        );
        let drawn: Vec<Arc<Image>> = doc
            .blocks
            .iter()
            .map(|block| match draws(block).as_slice() {
                [Some(Draw::Image(image))] => image.clone(),
                other => panic!("not drawn: {other:?}"),
            })
            .collect();
        assert!(Arc::ptr_eq(&drawn[0], &drawn[1]));
        assert!(Arc::ptr_eq(&drawn[0], &drawn[2]));
        // Each keeps its own address, which a click opens.
        let Block::Image {
            file: Some(file), ..
        } = &doc.blocks[2]
        else {
            panic!("not an image")
        };
        assert_eq!(file.path, folder.join("sub/../a.png"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_images_of_a_document_past_their_room_are_refused() {
        let folder = images_folder("page-room");
        std::fs::write(folder.join("b.png"), png(1, 2)).unwrap();
        let links = Links::new(folder.clone(), Vec::new());
        links.room.set(png(2, 1).len() as u64);
        let a = links.image("a.png").unwrap();
        assert!(matches!(a.draw, Draw::Image(_)), "{:?}", a.draw);
        let b = links.image("b.png").unwrap();
        assert!(
            matches!(&b.draw, Draw::Refused(why) if why.contains("256 MiB")),
            "{:?}",
            b.draw
        );
        // Already read, `a.png` takes no more room.
        assert_eq!(links.image("./a.png").unwrap().draw, a.draw);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_animated_image_in_a_page_plays_and_one_past_the_bound_is_refused_with_why() {
        use crate::animation::{MOST_FRAMES, samples::*};
        let folder = images_folder("page-animated");
        let webp = webp(3, 2, &[(RED, 100), (GREEN, 200), (BLUE, 300)]);
        std::fs::write(folder.join("pump.webp"), &webp).unwrap();
        let many = gif(1, 1, &vec![(RED, 100); MOST_FRAMES + 1]);
        std::fs::write(folder.join("many.gif"), many).unwrap();
        std::fs::write(folder.join("still.gif"), gif(2, 2, &[(RED, 100)])).unwrap();
        let doc = parse(
            "![Pump](pump.webp)\n\n![Many](many.gif)\n\nSee ![Still](still.gif).\n",
            INK,
            Some(&folder),
        );
        // Changed after the page was read: what plays is what was checked.
        std::fs::write(folder.join("pump.webp"), ZERO_SVG).unwrap();
        let first = draws(&doc.blocks[0]);
        let [Some(Draw::Frames(frames))] = first.as_slice() else {
            panic!("pump.webp not played: {first:?}")
        };
        assert_eq!(frames.frame_count(), 3);
        let delays: Vec<_> = (0..3)
            .map(|frame| std::time::Duration::from(frames.delay(frame)))
            .collect();
        assert_eq!(
            delays,
            [100, 200, 300].map(std::time::Duration::from_millis)
        );
        let why = refused(&doc.blocks[1]);
        assert!(why.starts_with("It cannot be drawn: "), "{why}");
        assert!(why.contains("more than 1000 frames"), "{why}");
        // One frame: drawn by GPUI from its bytes, as before.
        assert!(matches!(
            draws(&doc.blocks[2]).as_slice(),
            [Some(Draw::Image(image))] if image.format == ImageFormat::Gif
        ));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_animation_takes_its_decoded_frames_from_the_room_of_its_document() {
        use crate::animation::samples::*;
        let folder = images_folder("page-animated-room");
        // Three frames of 64 by 64, four bytes a pixel: far more than their file.
        let decoded = 3 * 64 * 64 * 4;
        let webp = webp(64, 64, &[(RED, 100), (GREEN, 100), (BLUE, 100)]);
        assert!((webp.len() as u64) < decoded / 2);
        std::fs::write(folder.join("pump.webp"), &webp).unwrap();
        let links = Links::new(folder.clone(), Vec::new());
        links.room.set(decoded - 1);
        let pump = links.image("pump.webp").unwrap();
        assert!(
            matches!(&pump.draw, Draw::Refused(why) if why.contains("256 MiB")),
            "{:?}",
            pump.draw
        );
        let links = Links::new(folder.clone(), Vec::new());
        links.room.set(decoded + 1);
        let pump = links.image("pump.webp").unwrap();
        assert!(matches!(pump.draw, Draw::Frames(_)), "{:?}", pump.draw);
        assert_eq!(links.room.get(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_animations_of_a_page_are_found_at_any_depth() {
        use crate::animation::samples::*;
        let folder = images_folder("page-animations");
        let webp = webp(2, 2, &[(RED, 100), (BLUE, 100)]);
        std::fs::write(folder.join("pump.webp"), &webp).unwrap();
        let doc = parse(
            "> ![A](pump.webp)\n\n- See ![B](./pump.webp)\n\n![C](a.png)\n\n# ![D](pump.webp)\n",
            INK,
            Some(&folder),
        );
        let mut found = Vec::new();
        animations(&doc.blocks, &mut found);
        // A heading shows its image's alt text, and a png does not play.
        assert_eq!(found.len(), 2);
        // Read once: both play the same frames.
        assert!(Arc::ptr_eq(&found[0], &found[1]));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_svg_holding_a_compressed_svg_is_refused_without_inflating_it() {
        let folder = images_folder("page-nested-svgz");
        // `H4sI...`: a gzip header, in a `data:` SVG that usvg would inflate without bound.
        let nested = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="data:image/svg+xml;base64,H4sIAAAAAAAA" width="10" height="10"/></svg>"#;
        std::fs::write(folder.join("nested.svg"), nested).unwrap();
        let doc = parse("![Nested](nested.svg)\n", INK, Some(&folder));
        let why = refused(&doc.blocks[0]);
        assert!(why.contains("holds a compressed image"), "{why}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_compressed_svg_is_refused_without_inflating_it() {
        let folder = images_folder("page-svgz");
        // A gzip header: usvg would inflate whatever follows, without bound.
        std::fs::write(folder.join("big.svg"), b"\x1f\x8b\x08\x00\x00\x00\x00\x00").unwrap();
        let doc = parse("![Big](big.svg)\n", INK, Some(&folder));
        let why = refused(&doc.blocks[0]);
        assert!(why.contains("compressed"), "{why}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_svg_larger_than_10_mib_is_refused() {
        let folder = images_folder("page-huge-svg");
        let mut huge = OWN_SVG.as_bytes().to_vec();
        huge.resize(formats::LARGEST as usize + 1, b' ');
        std::fs::write(folder.join("huge.svg"), huge).unwrap();
        let doc = parse("![Huge](huge.svg)\n", INK, Some(&folder));
        let why = refused(&doc.blocks[0]);
        assert!(why.contains("too large"), "{why}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_that_is_a_device_or_a_pipe_is_refused_without_reading_it() {
        let folder = images_folder("device");
        let made = std::process::Command::new("mkfifo")
            .arg(folder.join("pipe.png"))
            .status()
            .unwrap();
        assert!(made.success());
        // Read, the one would never end and the other would wait for a writer forever.
        let doc = parse(
            "![Zero](/dev/zero)\n\n![Pipe](pipe.png)\n",
            INK,
            Some(&folder),
        );
        let why = refused(&doc.blocks[0]);
        assert!(why.contains("device"), "{why}");
        let why = refused(&doc.blocks[1]);
        assert!(why.contains("named pipe"), "{why}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_in_a_heading_or_a_table_stays_its_alt_text() {
        let doc = parse(
            "# Title ![logo](a.png)\n\n| a |\n|---|\n| ![cell](b.png) |\n",
            INK,
            None,
        );
        assert_eq!(doc.headings[0].text, "Title [logo]");
        let Block::Table(rows) = &doc.blocks[1] else {
            panic!("not a table")
        };
        let Inline::Text(text, marks) = &rows[1][0][0] else {
            panic!("not text")
        };
        assert_eq!(text, "[cell]");
        assert_eq!(marks.link.as_deref(), Some("b.png"));
    }

    #[test]
    fn block_spans_are_the_parsed_documents() {
        let source = "---\na: 1\n---\n\n# T\n\n[x]: https://x.org\n\n$$\nx\n$$\n\n- a\n\n> q\n";
        assert_eq!(block_spans(source), parse(source, INK, None).spans);
    }
}
