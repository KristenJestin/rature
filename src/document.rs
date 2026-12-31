use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Image, RenderImage};
use markdown::mdast::Node;

use crate::embed::{self, Embed, Embedded, Page};
use crate::html::{self, Element, Meaning, What};
use crate::nesting::{self, Tree};
use crate::selection::{Origin, Passages, Written};
use crate::wikilink::{self, Finder, Missing, Piece, Wiki};
use crate::{animation, canvas_files, formats, fsio, math};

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
    /// Its drawings at the sizes it is seen at, shown instead of what GPUI would draw of its SVG.
    pub sharp: Option<Arc<math::Sharp>>,
    /// Where a formula is written in the source of its page.
    pub at: Option<Range<usize>>,
}

/// What is taken whole when it is selected has where it is written in the source (`at`).
pub enum Block {
    Heading(u8, Vec<Inline>),
    Paragraph(Vec<Inline>),
    Code {
        lang: Option<String>,
        text: String,
        at: Range<usize>,
    },
    Picture(Picture),
    /// A Mermaid diagram, by its source: drawn off the main thread, once per source.
    Diagram(String, Range<usize>),
    /// Source that could not be drawn, or is nested too deep to be ([`nesting`]), shown as code
    /// with the reason.
    Broken {
        source: String,
        error: String,
        at: Range<usize>,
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
    /// The YAML or TOML at the top of the file, as its keys and values when it is that flat: a
    /// deeper value is `…`, one that holds nothing is empty.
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
        at: Range<usize>,
    },
    /// HTML's `<details>`: a section folded under its summary.
    Details {
        /// Tells it from the file's other sections, whatever it holds: its summary, numbered
        /// when another has the same.
        key: String,
        /// Whether it is written `open`.
        open: bool,
        summary: Vec<Inline>,
        blocks: Vec<Block>,
    },
    Rule,
    /// A file shown in the page: `![[note]]`, `![[board.canvas]]`, `![[image.png]]`, or a lone
    /// `![](board.canvas)`; read with the page ([`embed`]).
    Embed(Box<Embed>),
}

impl Block {
    /// Where a block that is taken whole when it is selected is written: none for one whose words
    /// are, for a rule, and for the front matter, which is a page's first block.
    pub fn whole(&self) -> Option<&Range<usize>> {
        match self {
            Self::Code { at, .. }
            | Self::Broken { at, .. }
            | Self::Image { at, .. }
            | Self::Diagram(_, at) => Some(at),
            Self::Picture(picture) => picture.at.as_ref(),
            Self::Embed(embed) => Some(&embed.at),
            _ => None,
        }
    }
}

/// A file of this disk that an image of a page shows, and how it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageFile {
    pub path: PathBuf,
    /// Its address as the page writes it: what names it, never its full path. A page is shown to
    /// others, who are not told of the folders it is in.
    pub written: String,
    pub draw: Draw,
    /// How wide and high it is drawn at zoom 1, with room for it: none when it is not drawn.
    pub size: Option<(f32, f32)>,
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
    /// The image file at `path`, its address as `written`, read and checked as GPUI will draw it.
    /// Never reads a pipe or a device; reads a file whole, and parses an SVG: call it off the main
    /// thread.
    pub fn check(path: PathBuf, written: &str) -> Self {
        let (draw, size) = match canvas_files::checked(&path) {
            Ok((image, picture, frames)) => {
                let draw = frames.map_or_else(|| Draw::Image(Arc::new(image)), Draw::Frames);
                (draw, Some((picture.width, picture.height)))
            }
            Err(error) => {
                let why = format!("It cannot be drawn: {error}.");
                (Draw::Refused(why), None)
            }
        };
        Self {
            path,
            written: written.to_string(),
            draw,
            size,
        }
    }

    /// The image at `path`, its address as `written`, not drawn, and `why`.
    fn refused(path: PathBuf, written: &str, why: String) -> Self {
        Self {
            path,
            written: written.to_string(),
            draw: Draw::Refused(why),
            size: None,
        }
    }

    /// An image that is not at `path`, its address as `written`.
    fn missing(path: PathBuf, written: &str) -> Self {
        Self::refused(path, written, format!("{written} was not found."))
    }

    /// What an image is named by: its address as the page writes it, `url` when it shows no `file`.
    /// `url` itself may lead to a full path: a click follows it from another page's folder.
    pub fn named<'a>(file: Option<&'a Self>, url: &'a str) -> &'a str {
        file.map_or(url, |file| &file.written)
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
    /// Where it starts in the source, its marker first.
    pub at: usize,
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

#[derive(Clone, Default, PartialEq)]
pub struct Marks {
    pub strong: bool,
    pub emphasis: bool,
    pub code: bool,
    pub strike: bool,
    pub sup: bool,
    /// HTML's `<sub>` or `<sup>`, drawn below or above the line.
    pub script: Option<Script>,
    pub highlight: bool,
    pub underline: bool,
    /// Where the text leads, as written.
    pub link: Option<Arc<str>>,
    /// A relative link to a file or an anchor that is not there.
    pub broken: bool,
    /// The wikilink the text is, or the image an embed shows among text: its file is found when
    /// the links are checked, and `link`, or the image's address, leads there from then on.
    pub wiki: Option<Arc<Wiki>>,
    /// Where the text is written in the source, which no two marks differ by.
    pub origin: Origin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    Sub,
    Sup,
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
    /// The files a page embeds, at every depth, and those their links lead to: watched while it
    /// is shown. None but for a page ([`parse_page`]).
    pub embedded: Vec<PathBuf>,
    /// The page as it reads, which a selection is made in. Empty but for a page.
    pub passages: Passages,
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

/// Whether a node that is no HTML is shown as a block: what `Reader::block` reads.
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
            | Node::Toml(_)
            | Node::FootnoteDefinition(_)
            | Node::ThematicBreak(_)
    )
}

/// Where each top-level block of `source` is, as `Document::spans` has it, without drawing its
/// formulas nor checking its links: what finding a block again after a format needs.
pub fn block_spans(source: &str) -> Vec<Range<usize>> {
    let tree = Tree::read(source, &options(), nesting::MOST);
    let nodes = tree.root.children().map(Vec::as_slice).unwrap_or_default();
    html::groups(&html::pieces(nodes, Some(source), nesting::MOST))
        .into_iter()
        .filter(|group| match group[0].what {
            What::Node(node) => makes_block(node),
            _ => true,
        })
        .map(span_of)
        .collect()
}

/// Where the block `group` makes is in the source.
fn span_of(group: &[html::Piece]) -> Range<usize> {
    group[0].span.start..group[group.len() - 1].span.end
}

/// `source` parsed as a page is, nothing drawn nor checked: what finds a deck's slides.
pub(crate) fn tree(source: &str) -> Tree {
    Tree::read(source, &options(), nesting::MOST)
}

/// Whether something in `source` is nested deeper than a page draws it.
pub fn too_deep(source: &str) -> bool {
    Tree::read(source, &options(), nesting::MOST).cut
}

/// Reads `source`; formulas are drawn in `ink`. Relative links are checked against `folder`, and
/// images found there; a wikilink's file is looked for by its path only, and only an image is
/// embedded (a canvas's card). It is slow on a long file (formulas, disk): call it off the main
/// thread.
pub fn parse(source: &str, ink: &str, folder: Option<&Path>) -> Document {
    read(source, ink, folder, None, None)
}

/// Reads the text of a canvas's card as [`parse`] does, beside the folder `shown`: outside a
/// vault, its images may not lead out of it, as a page's may not.
pub fn parse_card(
    source: &str,
    ink: &str,
    folder: Option<&Path>,
    shown: Option<&Path>,
) -> Document {
    read(source, ink, folder, shown, None)
}

/// Reads the page at `path`, whose text is `source`, as [`parse`] does, beside the folder `shown`
/// (the tree's), where a wikilink's name is looked for; with the notes, canvases and images it
/// embeds read too ([`embed`]), and listed in [`Document::embedded`]. Reads every file it
/// embeds: call it off the main thread.
pub fn parse_page(source: &str, ink: &str, path: &Path, shown: Option<&Path>) -> Document {
    let page = Page::new(path, shown);
    let mut doc = read(source, ink, path.parent(), shown, Some(&page));
    doc.embedded = page.watched();
    doc.passages = Passages::of(&doc);
    doc
}

/// A note at `path` embedded in a page, within what `page` has read of it so far: its embeds
/// read in turn, and its links lead where they lead from its own folder.
pub(crate) fn parse_embedded(source: &str, ink: &str, path: &Path, page: &Page) -> Document {
    let shown = page.shown.as_deref();
    read(source, ink, path.parent(), shown, Some(page))
}

fn read(
    source: &str,
    ink: &str,
    folder: Option<&Path>,
    shown: Option<&Path>,
    page: Option<&Page>,
) -> Document {
    let most = match page {
        Some(page) if page.chain.len() > 1 => nesting::MOST_EMBEDDED,
        _ => nesting::MOST,
    };
    let tree = Tree::read(source, &options(), most);
    let (root, deep) = (tree.root, tree.plain);
    let nodes = root.children().map(Vec::as_slice).unwrap_or_default();
    let mut definitions = HashMap::new();
    collect_definitions(&root, &mut definitions);
    let alone = RefCell::default();
    let reader = Reader {
        source,
        ink,
        definitions,
        deep,
        most,
        sections: page.map_or(&alone, |page| &page.shared.sections),
        inside: Cell::new(0),
    };
    let mut doc = Document {
        source: source.to_string(),
        blocks: Vec::new(),
        spans: Vec::new(),
        lines: Vec::new(),
        texts: Vec::new(),
        headings: Vec::new(),
        anchors: HashMap::new(),
        embedded: Vec::new(),
        passages: Passages::default(),
    };
    let mut slugs = Slugs::default();
    for group in html::groups(&html::pieces(nodes, Some(source), most)) {
        let Some(block) = reader.group(group) else {
            continue;
        };
        find_anchors(&block, doc.blocks.len(), &mut slugs, &mut doc);
        doc.spans.push(span_of(group));
        doc.lines.push(group[0].line);
        doc.texts.push(plain(&block).to_lowercase());
        doc.blocks.push(block);
    }
    if let Some(folder) = folder {
        let mut links = Links::new(folder.to_path_buf(), doc.anchors.keys().cloned().collect());
        links.shown = shown.map(Path::to_path_buf);
        if let Some(page) = page {
            links = links.within(page, ink);
        }
        for block in &mut doc.blocks {
            check_links(block, &links);
        }
    }
    doc
}

/// Lists the headings and the anchors of `block`, the top-level block `index`, or a block in a
/// section of it: what a section holds is of the page as if it were not in one.
fn find_anchors(block: &Block, index: usize, slugs: &mut Slugs, doc: &mut Document) {
    match block {
        Block::Heading(level, inlines) => {
            let text = plain_inlines(inlines);
            let slug = slugs.next(&text);
            doc.anchors.insert(slug, index);
            doc.headings.push(Heading {
                level: *level,
                text,
                block: index,
            });
        }
        Block::Footnote { label, .. } => {
            doc.anchors.insert(format!("fn-{label}"), index);
        }
        Block::Details { blocks, .. } => blocks
            .iter()
            .for_each(|block| find_anchors(block, index, slugs, doc)),
        _ => {}
    }
}

struct Reader<'a> {
    source: &'a str,
    ink: &'a str,
    /// Where each reference's definition leads, by its identifier.
    definitions: HashMap<String, String>,
    /// Where each block nested deeper than `most` starts: its node is its source.
    deep: HashSet<usize>,
    most: usize,
    /// The keys of the sections read so far: a page's and those of the notes it embeds, which are
    /// folded on the same view.
    sections: &'a RefCell<Slugs>,
    /// How many lists, quotes, footnotes and sections hold what is being read: at most `most`, the
    /// tree being cut by its lists, quotes and footnotes only.
    inside: Cell<usize>,
}

/// The address of each definition under `node`, by its identifier, into `out`: a definition may
/// sit in a quote or a list, and the first of an identifier wins, as in CommonMark.
fn collect_definitions(node: &Node, out: &mut HashMap<String, String>) {
    if let Node::Definition(definition) = node {
        out.entry(definition.identifier.clone())
            .or_insert_with(|| definition.url.clone());
    }
    for child in node.children().map(Vec::as_slice).unwrap_or_default() {
        collect_definitions(child, out);
    }
}

/// Where HTML read apart is in the source.
struct Place {
    at: Range<usize>,
    /// Written there as it is read. Else it is somewhere in it: a quote or a list holds the HTML,
    /// and its marks were left out.
    exact: bool,
}

/// Where `node` is written.
fn written_at(node: &Node) -> Range<usize> {
    node.position()
        .map_or(0..0, |p| p.start.offset..p.end.offset)
}

impl Reader<'_> {
    /// Where `text`, HTML of `piece`, is in the source.
    fn place(&self, piece: &html::Piece, text: &str) -> Place {
        let exact = self.source.get(piece.span.clone()) == Some(text);
        let at = if exact { &piece.span } else { &piece.node };
        Place {
            at: at.clone(),
            exact,
        }
    }

    /// The inlines of `nodes`, read of the HTML at `place`.
    fn html_inlines(&self, mut nodes: Vec<Node>, place: &Place) -> Vec<Inline> {
        match place.exact {
            true => html::shift(&mut nodes, place.at.start),
            false => nodes.iter_mut().for_each(|node| node.position_set(None)),
        }
        let around = Marks {
            origin: Origin::whole(place.at.clone(), 1),
            ..Marks::default()
        };
        self.inlines(&nodes, &around)
    }

    /// `marks` of the text `shown`, which `node` is written as: where each character is. Without
    /// a place of its own, the node stands for all that the marks were placed at.
    fn placed(&self, node: &Node, shown: &str, how: Written, marks: Marks) -> Marks {
        let origin = match node.position() {
            Some(at) => {
                let at = at.start.offset..at.end.offset;
                Origin::read(self.source, at, shown, how)
            }
            None => marks.origin.over(shown.len()),
        };
        Marks { origin, ..marks }
    }

    /// Where the reference `identifier` leads. markdown-rs makes a reference only of a label
    /// that is defined, leaving any other as its text, so it is always found.
    fn defined(&self, identifier: &str) -> String {
        self.definitions
            .get(identifier)
            .cloned()
            .unwrap_or_default()
    }

    /// Whether `node` stands for a block nested too deep.
    fn too_deep(&self, node: &Node) -> bool {
        let start = node.position().map(|p| p.start.offset);
        start.is_some_and(|start| self.deep.contains(&start))
    }

    /// What a list's item, a quote or a footnote holds.
    fn blocks(&self, nodes: &[Node]) -> Vec<Block> {
        self.inside.set(self.inside.get() + 1);
        let left = self.most - self.inside.get();
        let blocks = self.groups(&html::pieces(nodes, None, left));
        self.inside.set(self.inside.get() - 1);
        blocks
    }

    /// `source` as it is written `at` its place, for a block nested too deep.
    fn as_written(&self, source: &str, at: Range<usize>) -> Block {
        Block::Broken {
            source: source.to_string(),
            error: format!(
                "Shown as it is written: nested more than {} deep.",
                self.most
            ),
            at,
        }
    }

    fn groups(&self, pieces: &[html::Piece]) -> Vec<Block> {
        html::groups(pieces)
            .into_iter()
            .filter_map(|group| self.group(group))
            .collect()
    }

    /// The block a group of pieces makes: a node's, a section, or HTML outside one.
    fn group(&self, group: &[html::Piece]) -> Option<Block> {
        match group[0].what {
            What::Node(node) => self.block(node),
            What::Open(_, open) if group.len() > 1 => {
                Some(self.section(open, &group[1..group.len() - 1]))
            }
            What::Html(text) | What::Open(text, _) | What::Close(text) => {
                Some(self.html(text, &self.place(&group[0], text)))
            }
        }
    }

    /// A `<details>` that holds `inner`. Without a summary, it is named as a browser names it.
    fn section(&self, open: bool, inner: &[html::Piece]) -> Block {
        let found = inner.first().and_then(|piece| match piece.what {
            What::Html(text) => Some((text, self.place(piece, text), html::summary(text)?)),
            _ => None,
        });
        let (mut summary, first, inner) = match found {
            Some((text, place, (title, rest))) => {
                let first = rest.map(|rest| {
                    let at = match place.exact {
                        true => place.at.start + rest.start..place.at.start + rest.end,
                        false => place.at.clone(),
                    };
                    let exact = place.exact;
                    self.html(&text[rest], &Place { at, exact })
                });
                (self.html_inlines(title, &place), first, &inner[1..])
            }
            None => (Vec::new(), None, inner),
        };
        summary = images_as_text(summary);
        if plain_inlines(&summary).trim().is_empty() {
            summary = vec![Inline::Text("Details".into(), Marks::default())];
        }
        let key = self.sections.borrow_mut().next(&plain_inlines(&summary));
        let mut blocks: Vec<Block> = first.into_iter().collect();
        self.inside.set(self.inside.get() + 1);
        blocks.extend(self.groups(inner));
        self.inside.set(self.inside.get() - 1);
        Block::Details {
            key,
            open,
            summary,
            blocks,
        }
    }

    /// HTML outside a section, at `place`: its text when all of it is known, else its source,
    /// whole.
    fn html(&self, text: &str, place: &Place) -> Block {
        let nodes = html::nodes(text);
        if html::meanings(&nodes).contains(&Meaning::Source) {
            return Block::Code {
                lang: Some("html".into()),
                text: text.to_string(),
                at: place.at.clone(),
            };
        }
        let count = nodes.len();
        let inlines = self.html_inlines(nodes, place);
        match inlines.as_slice() {
            // Not one in a link, which three nodes make.
            [Inline::Image { url, alt, .. }] if count == 1 => Block::Image {
                url: url.clone(),
                alt: alt.clone(),
                file: None,
                at: place.at.clone(),
            },
            _ => Block::Paragraph(inlines),
        }
    }

    fn block(&self, node: &Node) -> Option<Block> {
        Some(match node {
            Node::Heading(h) => Block::Heading(
                h.depth,
                images_as_text(wikis(self.inlines(&h.children, &Marks::default()))),
            ),
            Node::Paragraph(p) => match p.children.as_slice() {
                [Node::Image(image)] => Block::Image {
                    url: image.url.clone(),
                    alt: image.alt.clone(),
                    file: None,
                    at: written_at(node),
                },
                [Node::ImageReference(image)] => Block::Image {
                    url: self.defined(&image.identifier),
                    alt: image.alt.clone(),
                    file: None,
                    at: written_at(node),
                },
                children => {
                    let inlines = self.inlines(children, &Marks::default());
                    match lone_embed(&inlines) {
                        Some(wiki) => Block::Embed(Box::new(Embed {
                            alt: wiki.alt(),
                            target: wiki.file,
                            subpath: wiki.subpath,
                            wiki: true,
                            path: None,
                            shown: Embedded::Unread,
                            at: written_at(node),
                        })),
                        None => Block::Paragraph(wikis(inlines)),
                    }
                }
            },
            Node::Code(c) if self.too_deep(node) => self.as_written(&c.value, written_at(node)),
            // Within the bound of the tree, but in sections too.
            Node::List(_) | Node::Blockquote(_) | Node::FootnoteDefinition(_)
                if self.inside.get() >= self.most =>
            {
                let at = written_at(node);
                let written = self.source.get(at.clone());
                self.as_written(written.unwrap_or_default(), at)
            }
            Node::Code(c) if c.lang.as_deref() == Some("mermaid") => {
                Block::Diagram(c.value.clone(), written_at(node))
            }
            Node::Code(c) => Block::Code {
                lang: c.lang.clone(),
                text: c.value.clone(),
                at: written_at(node),
            },
            Node::Math(m) => match math::render(&m.value, true, self.ink) {
                Ok(picture) => Block::Picture(Picture {
                    at: Some(written_at(node)),
                    ..picture
                }),
                Err(error) => Block::Broken {
                    source: m.value.clone(),
                    error,
                    at: written_at(node),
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
                            at: written_at(child).start,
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
                                images_as_text(wikis(self.inlines(
                                    cell.children().map(Vec::as_slice).unwrap_or_default(),
                                    &Marks::default(),
                                )))
                            })
                            .collect()
                    })
                    .collect(),
            ),
            Node::Yaml(y) => match nesting::yaml_refused(&y.value) {
                Some(error) => Block::Broken {
                    source: y.value.clone(),
                    error,
                    at: written_at(node),
                },
                None => Block::FrontMatter(front_matter(&y.value)),
            },
            Node::Toml(t) => Block::FrontMatter(toml_front_matter(&t.value)),
            Node::FootnoteDefinition(f) => Block::Footnote {
                label: f.label.clone().unwrap_or_else(|| f.identifier.clone()),
                blocks: self.blocks(&f.children),
            },
            Node::ThematicBreak(_) => Block::Rule,
            _ => return None,
        })
    }

    fn inlines(&self, nodes: &[Node], around: &Marks) -> Vec<Inline> {
        let mut out = Vec::new();
        let meanings = html::meanings(nodes);
        // The HTML elements open where the reading is, and the marks of the text there.
        let mut open: Vec<(usize, &Element)> = Vec::new();
        let mut inside = around.clone();
        for (ix, node) in nodes.iter().enumerate() {
            let marks = &inside;
            let with = |change: fn(&mut Marks)| {
                let mut marks = marks.clone();
                change(&mut marks);
                marks
            };
            // A text of this node, and where it is written.
            let text = |shown: &str, how, marks: Marks| {
                Inline::Text(shown.to_string(), self.placed(node, shown, how, marks))
            };
            // An image is one thing, whatever stands for it.
            let image = || self.placed(node, "!", Written::Whole, marks.clone());
            match node {
                // The line of the source that ends after a `<br>` is no space.
                Node::Text(t) if ix > 0 && meanings[ix - 1] == Meaning::Break => {
                    let kept = t.value.trim_start();
                    let mut marks = self.placed(node, &t.value, Written::Text, marks.clone());
                    marks.origin = marks.origin.skip(t.value.len() - kept.len());
                    out.push(Inline::Text(kept.into(), marks))
                }
                Node::Text(t) => out.push(text(&t.value, Written::Text, marks.clone())),
                Node::InlineCode(c) => {
                    out.push(text(&c.value, Written::Code, with(|m| m.code = true)))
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
                Node::LinkReference(l) => {
                    let mut linked = marks.clone();
                    linked.link = Some(self.defined(&l.identifier).into());
                    out.extend(self.inlines(&l.children, &linked));
                }
                Node::Image(i) => out.push(Inline::Image {
                    url: i.url.clone(),
                    alt: i.alt.clone(),
                    file: None,
                    marks: image(),
                }),
                Node::ImageReference(i) => out.push(Inline::Image {
                    url: self.defined(&i.identifier),
                    alt: i.alt.clone(),
                    file: None,
                    marks: image(),
                }),
                Node::FootnoteReference(f) => {
                    let label = f.label.clone().unwrap_or_else(|| f.identifier.clone());
                    let mut linked = marks.clone();
                    linked.sup = true;
                    linked.link = Some(format!("#fn-{label}").into());
                    out.push(text(&label, Written::Whole, linked));
                }
                Node::Break(_) => out.push(text("\n", Written::Sign, marks.clone())),
                Node::InlineMath(m) => match math::render(&m.value, false, self.ink) {
                    Ok(picture) => out.push(Inline::Math(Picture {
                        at: Some(written_at(node)),
                        ..picture
                    })),
                    Err(_) => out.push(text(&m.value, Written::Whole, with(|m| m.code = true))),
                },
                Node::Html(h) => match &meanings[ix] {
                    Meaning::Hidden => {}
                    Meaning::Break => out.push(text("\n", Written::Sign, marks.clone())),
                    Meaning::Image { url, alt } => out.push(Inline::Image {
                        url: url.clone(),
                        alt: alt.clone(),
                        file: None,
                        marks: image(),
                    }),
                    Meaning::Opens(element) => {
                        open.push((ix, element));
                        inside = marks_in(around, &open);
                    }
                    Meaning::Closes(from) => {
                        open.retain(|(at, _)| at != from);
                        inside = marks_in(around, &open);
                    }
                    Meaning::Source | Meaning::Other => {
                        out.push(text(&h.value, Written::Text, with(|m| m.code = true)))
                    }
                },
                _ => {}
            }
        }
        out
    }
}

/// The embed a paragraph is, when its text is one `![[...]]` and nothing else.
fn lone_embed(inlines: &[Inline]) -> Option<Wiki> {
    let mut text = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(piece, marks) if *marks == Marks::default() => text.push_str(piece),
            _ => return None,
        }
    }
    match wikilink::pieces(text.trim()).as_slice() {
        [Piece::Wiki(wiki)] if wiki.embed && !wiki.file.is_empty() => Some(wiki.clone()),
        _ => None,
    }
}

/// The wikilinks and embeds of the text of `inlines` ([`wikilink::pieces`]): a wikilink a link,
/// found when the links are checked; an image embedded among text an image; a note or a canvas
/// embedded among text a link to it, since only a paragraph of its own shows it. Text of the same
/// marks is read as one, Markdown having cut it at its brackets; code and a link's text are left
/// as they are.
fn wikis(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(inlines.len());
    let mut run: Vec<(String, Marks)> = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Text(text, marks) if marks.link.is_none() && !marks.code => {
                if run.last().is_some_and(|(_, last)| *last != marks) {
                    wiki_run(&mut run, &mut out);
                }
                run.push((text, marks));
            }
            other => {
                wiki_run(&mut run, &mut out);
                out.push(other);
            }
        }
    }
    wiki_run(&mut run, &mut out);
    out
}

/// Texts of the same marks, `run`, read for their wikilinks into `out`; left as they were when
/// they hold none.
fn wiki_run(run: &mut Vec<(String, Marks)>, out: &mut Vec<Inline>) {
    let Some((_, marks)) = run.first() else {
        return;
    };
    let marks = marks.clone();
    let joined: String = run.iter().map(|(text, _)| text.as_str()).collect();
    if !joined.contains("[[") {
        out.extend(run.drain(..).map(|(text, marks)| Inline::Text(text, marks)));
        return;
    }
    let texts = run.iter();
    let origin = Origin::joined(texts.map(|(text, marks)| (&marks.origin, text.len())));
    run.clear();
    for (at, piece) in wikilink::placed_pieces(&joined) {
        let origin = origin.skip(at.start);
        let wiki = match piece {
            Piece::Text(text) => {
                let marks = marks.clone();
                out.push(Inline::Text(text.to_string(), Marks { origin, ..marks }));
                continue;
            }
            Piece::Wiki(wiki) => wiki,
        };
        let whole = |len| match origin.range(at.len()) {
            Some(written) => Origin::whole(written, len),
            None => Origin::default(),
        };
        if wiki.embed && formats::is_image(Path::new(&wiki.file)) {
            out.push(Inline::Image {
                url: wiki.file.clone(),
                alt: wiki.alt(),
                file: None,
                marks: Marks {
                    wiki: Some(Arc::new(wiki)),
                    origin: whole(1),
                    ..marks.clone()
                },
            });
            continue;
        }
        // Until it is found: where it is written to lead, as the reader would follow it.
        let anchor = wiki.heading().map(wikilink::anchor);
        let link = match wiki.file.is_empty() {
            true => format!("#{}", anchor.unwrap_or_default()),
            false => wikilink::link_to(Path::new(&wiki.file), anchor.as_deref()),
        };
        // Its text is there as it reads, but for a heading's after ` > `.
        let shown = wiki.text();
        let found = match &wiki.label {
            Some(_) => joined[at.clone()].rfind(&shown),
            None => joined[at.clone()].find(&shown),
        };
        let origin = match found {
            Some(from) => origin.skip(from),
            None => whole(shown.len()),
        };
        out.push(Inline::Text(
            shown,
            Marks {
                link: Some(link.into()),
                wiki: Some(Arc::new(wiki)),
                origin,
                ..marks.clone()
            },
        ));
    }
}

/// The marks of a text inside the HTML elements `open`, itself in a text marked `around`.
fn marks_in(around: &Marks, open: &[(usize, &Element)]) -> Marks {
    let mut marks = around.clone();
    for (_, element) in open {
        match element {
            Element::Key => marks.code = true,
            Element::Sub => marks.script = Some(Script::Sub),
            Element::Sup => marks.script = Some(Script::Sup),
            Element::Highlight => marks.highlight = true,
            Element::Underline => marks.underline = true,
            Element::Strike => marks.strike = true,
            Element::Link(url) => marks.link = Some(url.as_str().into()),
        }
    }
    marks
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
                let shown = format!("[{alt}]");
                marks.origin = marks.origin.over(shown.len());
                Inline::Text(shown, marks)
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
        // Where what is left is written: past the marker, `[!`, its name and `]`.
        if let Some(position) = &mut text.position {
            position.start.offset += name.len() + 3;
        }
    }
    let mut rest: Vec<Node> = Vec::new();
    if !first.children.is_empty() {
        rest.push(Node::Paragraph(first));
    }
    rest.extend(children[1..].iter().cloned());
    Some((kind, rest))
}

/// `---` front matter as its keys and values: a list of plain values joined, its empty items left
/// out, a deeper value `…`, one that holds nothing (null, `""`, `[]`, `{}`) empty, and the whole
/// text when it is no mapping.
fn front_matter(yaml: &str) -> Vec<(String, String)> {
    use yaml_rust2::{Yaml, YamlLoader};
    fn scalar(value: &Yaml) -> Option<String> {
        match value {
            Yaml::String(s) | Yaml::Real(s) => Some(s.clone()),
            Yaml::Integer(i) => Some(i.to_string()),
            Yaml::Boolean(b) => Some(b.to_string()),
            Yaml::Null => Some(String::new()),
            Yaml::Hash(hash) if hash.is_empty() => Some(String::new()),
            Yaml::Array(items) => items
                .iter()
                .map(|item| match item {
                    Yaml::Array(_) | Yaml::Hash(_) => None,
                    item => scalar(item),
                })
                .filter(|item| item.as_deref() != Some(""))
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

/// `+++` front matter, read as [`front_matter`] reads YAML's: its keys in their order, a list of
/// plain values joined, a deeper value `…`, one that holds nothing empty, and the whole text when
/// it does not parse.
fn toml_front_matter(toml: &str) -> Vec<(String, String)> {
    use toml_edit::{DocumentMut, Item, Value};
    fn scalar(value: &Value) -> Option<String> {
        match value {
            Value::String(s) => Some(s.value().clone()),
            Value::Integer(i) => Some(i.value().to_string()),
            Value::Float(f) => Some(f.value().to_string()),
            Value::Boolean(b) => Some(b.value().to_string()),
            Value::Datetime(d) => Some(d.value().to_string()),
            Value::Array(items) => items
                .iter()
                .map(|item| match item {
                    Value::Array(_) | Value::InlineTable(_) => None,
                    item => scalar(item),
                })
                .filter(|item| item.as_deref() != Some(""))
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join(", ")),
            Value::InlineTable(table) if table.is_empty() => Some(String::new()),
            Value::InlineTable(_) => None,
        }
    }
    match toml.parse::<DocumentMut>() {
        Ok(doc) => doc
            .iter()
            .map(|(key, item)| {
                let value = match item {
                    Item::Value(value) => scalar(value),
                    Item::Table(table) if table.is_empty() => Some(String::new()),
                    Item::None | Item::Table(_) | Item::ArrayOfTables(_) => None,
                };
                (key.to_string(), value.unwrap_or_else(|| "…".into()))
            })
            .collect(),
        Err(_) => vec![(String::new(), toml.to_string())],
    }
}

/// Marks the relative links that lead nowhere: a file that is not there, or an anchor of this
/// file that no heading or footnote has. Finds the file each wikilink leads to, and each image
/// shows; reads what the page embeds, when it is a page's.
fn check_links(block: &mut Block, links: &Links) {
    if let Block::Image { url, alt, at, .. } = block
        && shows_canvas(url)
    {
        *block = Block::Embed(Box::new(Embed {
            target: url.clone(),
            subpath: None,
            alt: alt.clone(),
            wiki: false,
            path: None,
            shown: Embedded::Unread,
            at: at.clone(),
        }));
    }
    let check = |inlines: &mut Vec<Inline>| {
        for inline in inlines {
            match inline {
                Inline::Text(_, marks) => match marks.wiki.clone() {
                    Some(wiki) => {
                        let (link, broken) = links.wiki(&wiki);
                        marks.link = Some(link.into());
                        marks.broken = broken;
                    }
                    None => {
                        if let Some(link) = &marks.link {
                            marks.broken = links.broken(link);
                            if let Some(rebased) = links.rebased(link) {
                                marks.link = Some(rebased.into());
                            }
                        }
                    }
                },
                Inline::Image {
                    url, file, marks, ..
                } => match marks.wiki.clone() {
                    Some(wiki) => match links.find(&wiki.file) {
                        Ok(path) => {
                            *url = wikilink::link_to(&path, None);
                            *file = Some(links.image_at(path, &wiki.file));
                        }
                        Err(Missing::Outside) => {
                            *url = wikilink::refused(&wiki.file);
                            let path = PathBuf::from(&wiki.file);
                            *file = Some(links.image_outside(path, &wiki.file));
                        }
                        Err(Missing::Nowhere) => {
                            let path = links.folder.join(&wiki.file);
                            *file = Some(ImageFile::missing(path, &wiki.file));
                        }
                    },
                    None => {
                        *file = links.image(url);
                        // Without a file, its address is all that names it.
                        if file.is_some()
                            && let Some(rebased) = links.rebased(url)
                        {
                            *url = rebased;
                        }
                        if let Some(rebased) = marks.link.as_deref().and_then(|l| links.rebased(l))
                        {
                            marks.link = Some(rebased.into());
                        }
                    }
                },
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
        Block::Image { url, file, .. } => {
            *file = links.image(url);
            // Without a file, its address is all that names it.
            if file.is_some()
                && let Some(rebased) = links.rebased(url)
            {
                *url = rebased;
            }
        }
        Block::Embed(embed) => links.embed(embed),
        Block::Details {
            summary, blocks, ..
        } => {
            check(summary);
            blocks.iter_mut().for_each(|b| check_links(b, links));
        }
        _ => {}
    }
}

/// Reads, within `page`, the canvases `blocks` embed, which [`parse_card`] found and only named: a
/// slide's, where a note embedded stays its name. `seen` is told of each file before it is read;
/// of none for one that was not found, or was refused.
pub fn read_canvases(
    blocks: &mut [Block],
    ink: &str,
    page: &Page,
    seen: &mut dyn FnMut(Option<&Path>),
) {
    for block in blocks {
        match block {
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. }
            | Block::Details { blocks: inner, .. } => read_canvases(inner, ink, page, seen),
            Block::List { items, .. } => items
                .iter_mut()
                .for_each(|item| read_canvases(&mut item.blocks, ink, page, seen)),
            Block::Embed(embed) => match &embed.path {
                Some(path) if formats::is_canvas(path) => {
                    seen(Some(path));
                    embed.shown = embed::read(path, &embed.target, None, ink, page);
                }
                Some(_) => {}
                None => seen(None),
            },
            _ => {}
        }
    }
}

/// Whether an image's `url` names a canvas of this disk: a lone `![](board.canvas)` embeds it.
fn shows_canvas(url: &str) -> bool {
    if target(url) != Target::Local {
        return false;
    }
    let file = url.split(['#', '?']).next().unwrap_or_default();
    formats::is_canvas(Path::new(&decode(file)))
}

/// What a document's links are checked against. Each file is looked for once, and each image
/// read once, however its address is written: a document that links or shows the same file a
/// hundred times, or a block edited and drawn again with these links, asks the disk once.
pub struct Links {
    pub folder: PathBuf,
    pub anchors: Vec<String>,
    found: RefCell<HashMap<PathBuf, bool>>,
    /// How the images read are drawn, by their file's device and inode: they share their bytes;
    /// and the bytes the images still drawable may take, all together: [`IMAGES_MOST`] at first.
    /// A page shares them with the notes it embeds.
    shared: Rc<embed::Shared>,
    /// What finds a wikilink's file, made when one is first looked for.
    finder: OnceCell<Finder>,
    /// The folder shown beside the reader, which nothing leads out of outside a vault.
    shown: Option<PathBuf>,
    /// A page's ([`parse_page`]): what it embeds is read, and a wikilink's name looked for in
    /// the folder shown.
    page: Option<Page>,
    /// The ink of the page's formulas, which the notes it embeds are drawn in.
    ink: String,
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
            shared: Rc::new(embed::Shared::new()),
            finder: OnceCell::new(),
            shown: None,
            page: None,
            ink: String::new(),
        }
    }

    /// The links of the page, or of a note it embeds, that `page` is read within, its formulas
    /// in `ink`.
    fn within(self, page: &Page, ink: &str) -> Self {
        Self {
            shared: page.shared.clone(),
            page: Some(page.clone()),
            ink: ink.to_string(),
            ..self
        }
    }

    fn finder(&self) -> &Finder {
        self.finder.get_or_init(|| {
            let shown = self.shown.as_deref();
            Finder::new(&self.folder, shown)
        })
    }

    /// The file a wikilink's `file` names: by its path, then, in a page, by its name.
    fn find(&self, file: &str) -> Result<PathBuf, Missing> {
        match self.page {
            Some(_) => self.finder().find(file),
            None => self.finder().find_path(file),
        }
    }

    /// Where the wikilink `wiki` leads, as the reader follows a link, and whether it is broken:
    /// its file not found, or refused, out of the vault; or a heading of this note it does not
    /// have.
    fn wiki(&self, wiki: &Wiki) -> (String, bool) {
        let anchor = wiki.heading().map(wikilink::anchor);
        if wiki.file.is_empty() {
            let anchor = anchor.unwrap_or_default();
            let broken = !anchor.is_empty() && !self.anchors.contains(&anchor);
            return match self.note() {
                Some(note) => (wikilink::link_to(note, Some(&anchor)), broken),
                None => (format!("#{anchor}"), broken),
            };
        }
        match self.find(&wiki.file) {
            Ok(path) => (wikilink::link_to(&path, anchor.as_deref()), false),
            Err(Missing::Outside) => (wikilink::refused(&wiki.file), true),
            Err(Missing::Nowhere) => {
                let written = wiki.file.trim().trim_start_matches('/');
                (wikilink::link_to(&self.folder.join(written), None), true)
            }
        }
    }

    /// The note embedded these links are of: none for the page itself, whose links lead from its
    /// own folder, and from where the reader shows it.
    fn note(&self) -> Option<&Path> {
        let page = self.page.as_ref()?;
        (page.chain.len() > 1).then(|| page.chain.last().map(PathBuf::as_path))?
    }

    /// A relative link of a note embedded in a page, written to lead where it leads from the
    /// note: the reader follows a link from the page's folder. None for the page's own.
    fn rebased(&self, link: &str) -> Option<String> {
        let note = self.note()?;
        if target(link) != Target::Local || link.starts_with('/') {
            return None;
        }
        let (file, anchor) = match link.split_once('#') {
            Some((file, anchor)) => (file, Some(anchor)),
            None => (link, None),
        };
        let path = match file.is_empty() {
            true => note.to_path_buf(),
            false => self.folder.join(decode(file)),
        };
        Some(wikilink::link_to(&path, anchor))
    }

    /// Finds and reads what `embed` shows: an image as an image of the page is; a note or a
    /// canvas in a page only ([`embed::read`]). One out of the vault is refused, not read.
    fn embed(&self, embed: &mut Embed) {
        let found = match embed.wiki {
            true => self.find(&embed.target),
            false => {
                let file = embed.target.split(['#', '?']).next().unwrap_or_default();
                let path = self.folder.join(decode(file));
                match self.outside(&path) {
                    true => Err(Missing::Outside),
                    false => Ok(path),
                }
            }
        };
        let path = match found {
            Ok(path) => path,
            Err(missing) => {
                embed.shown = Embedded::Broken(match missing {
                    Missing::Outside => self.finder().why_outside(),
                    Missing::Nowhere if embed.target.trim().is_empty() => {
                        "Not shown: it is the page itself.".into()
                    }
                    Missing::Nowhere => format!("Not shown: {} is not found.", embed.target),
                });
                return;
            }
        };
        embed.path = Some(path.clone());
        if formats::is_image(&path) {
            if !self.exists(&path) {
                embed.shown = Embedded::Broken(format!("{} is not there.", embed.target));
                return;
            }
            if let Some(page) = &self.page {
                page.watch(&path);
            }
            embed.shown = Embedded::Image(self.image_at(path, &embed.target));
            return;
        }
        embed.shown = match &self.page {
            Some(page) => {
                let subpath = embed.subpath.as_deref();
                embed::read(&path, &embed.target, subpath, &self.ink, page)
            }
            None => Embedded::Unread,
        };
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

    /// Whether an image's address leads to a file there, out of the vault, or outside one of the
    /// folder shown, symbolic links followed.
    fn outside(&self, path: &Path) -> bool {
        self.exists(path) && !self.finder().shows(path)
    }

    /// An image whose file is refused, out of the vault: not read.
    fn image_outside(&self, path: PathBuf, written: &str) -> ImageFile {
        ImageFile::refused(path, written, self.finder().why_outside())
    }

    /// The file an image shows, checked, or that it was not found; none for one that is not of this
    /// disk, as one of the web, never fetched.
    fn image(&self, url: &str) -> Option<ImageFile> {
        if url.contains("://") {
            return None;
        }
        let file = self.folder.join(decode(url));
        if !self.exists(&file) {
            // `//host/a.png` is of the web too, without its scheme.
            let local = target(url) == Target::Local && !url.starts_with("//");
            return local.then(|| ImageFile::missing(file, url));
        }
        if self.outside(&file) {
            return Some(self.image_outside(file, url));
        }
        Some(self.image_at(file, url))
    }

    /// The image at `file`, found there, its address as `written`: read and checked once, within
    /// the room of the images.
    fn image_at(&self, file: PathBuf, written: &str) -> ImageFile {
        let meta = std::fs::metadata(&file).ok();
        // Said here, by its address: the read would say it by its full path.
        if let Some(what) = meta.as_ref().and_then(fsio::not_a_file) {
            let why = format!("It cannot be drawn: {written} is {what}.");
            return ImageFile::refused(file, written, why);
        }
        let key = meta.map(|meta| (meta.dev(), meta.ino()));
        if let Some(key) = key
            && let Some(known) = self.shared.images.borrow().get(&key)
        {
            return ImageFile {
                path: file,
                written: written.to_string(),
                ..known.clone()
            };
        }
        let mut checked = ImageFile::check(file, written);
        let taken = match &checked.draw {
            Draw::Image(image) => Some(image.bytes.len() as u64),
            // Held decoded: they take far more than the file they come from.
            Draw::Frames(frames) => Some(animation::size(frames)),
            Draw::Refused(_) => None,
        };
        if let Some(taken) = taken {
            let room = &self.shared.room;
            match room.get().checked_sub(taken) {
                Some(left) => room.set(left),
                None => {
                    checked.draw = Draw::Refused(format!(
                        "It is not drawn: the images of this document take more than {} MiB.",
                        IMAGES_MOST / (1024 * 1024)
                    ));
                    checked.size = None;
                }
            }
        }
        if let Some(key) = key {
            let images = &self.shared.images;
            images.borrow_mut().insert(key, checked.clone());
        }
        checked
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
pub(crate) struct Slugs(HashMap<String, usize>);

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
        Block::Diagram(source, _) | Block::Broken { source, .. } => source.clone(),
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
        Block::Embed(embed) => embed.name(),
        Block::Details {
            summary, blocks, ..
        } => join(
            std::iter::once(plain_inlines(summary))
                .chain(blocks.iter().map(plain))
                .collect(),
        ),
        Block::Picture(_) | Block::Rule => String::new(),
    }
}

/// The blocks a note embedded in `block` shows: none when it is not one.
fn embedded(block: &Block) -> &[Block] {
    match block {
        Block::Embed(embed) => match &embed.shown {
            Embedded::Note { doc, blocks, .. } => &doc.blocks[blocks.clone()],
            _ => &[],
        },
        _ => &[],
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
        Block::Image { url, alt, file, .. } => vec![Shown {
            url,
            alt,
            file: file.as_ref(),
            link: None,
        }],
        Block::Embed(embed) => match &embed.shown {
            Embedded::Image(file) => vec![Shown {
                url: &embed.target,
                alt: &embed.alt,
                file: Some(file),
                link: None,
            }],
            _ => Vec::new(),
        },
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

/// The sections in `blocks`, at any depth and in the notes they embed: their keys, and whether each is written `open`.
pub fn sections<'a>(blocks: &'a [Block], out: &mut Vec<(&'a str, bool)>) {
    for block in blocks {
        match block {
            Block::Details {
                key, open, blocks, ..
            } => {
                out.push((key.as_str(), *open));
                sections(blocks, out);
            }
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. } => sections(inner, out),
            Block::List { items, .. } => items.iter().for_each(|item| sections(&item.blocks, out)),
            Block::Embed(_) => sections(embedded(block), out),
            _ => {}
        }
    }
}

/// The sources of the diagrams in `blocks`, at any depth.
pub fn diagrams(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Diagram(source, _) => out.push(source.clone()),
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. }
            | Block::Details { blocks: inner, .. } => diagrams(inner, out),
            Block::List { items, .. } => items.iter().for_each(|item| diagrams(&item.blocks, out)),
            Block::Embed(_) => diagrams(embedded(block), out),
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
            | Block::Footnote { blocks: inner, .. }
            | Block::Details { blocks: inner, .. } => animations(inner, out),
            Block::List { items, .. } => {
                items.iter().for_each(|item| animations(&item.blocks, out))
            }
            Block::Embed(embed) if !matches!(embed.shown, Embedded::Image(_)) => {
                animations(embedded(block), out)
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

/// The canvases embedded in `blocks`, at any depth and in the notes they embed: the place of each
/// among the page's canvases, its file and the canvas read.
pub fn canvases(
    blocks: &[Block],
    out: &mut Vec<(usize, PathBuf, Arc<crate::canvas_view::CanvasFile>)>,
) {
    for block in blocks {
        match block {
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. }
            | Block::Details { blocks: inner, .. } => canvases(inner, out),
            Block::List { items, .. } => items.iter().for_each(|item| canvases(&item.blocks, out)),
            Block::Embed(embed) => match (&embed.shown, &embed.path) {
                (Embedded::Canvas { file, board }, Some(path)) => {
                    out.push((*board, path.clone(), file.clone()))
                }
                _ => canvases(embedded(block), out),
            },
            _ => {}
        }
    }
}

/// The code blocks in `blocks`, at any depth, as (language, text).
pub fn code_blocks(blocks: &[Block], out: &mut Vec<(String, String)>) {
    for block in blocks {
        match block {
            Block::Code { lang, text, .. } => {
                out.push((lang.clone().unwrap_or_default(), text.clone()))
            }
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. }
            | Block::Details { blocks: inner, .. } => code_blocks(inner, out),
            Block::List { items, .. } => {
                items.iter().for_each(|item| code_blocks(&item.blocks, out))
            }
            Block::Embed(_) => code_blocks(embedded(block), out),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats;
    use crate::nesting::samples;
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
        assert_eq!(count(&doc, |b| matches!(b, Block::Diagram(..))), 1);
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

    /// The text of the first block of `doc`, a paragraph, and how many formulas it holds.
    fn text_and_formulas(doc: &Document) -> (String, usize) {
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("not a paragraph")
        };
        let formulas = inlines.iter().filter(|i| matches!(i, Inline::Math(_)));
        (plain_inlines(inlines), formulas.count())
    }

    #[test]
    fn amounts_in_dollars_are_text_in_a_note_a_card_and_an_embed() {
        let folder = images_folder("dollars");
        for (source, text, formulas) in [
            ("5$ and 6$", "5$ and 6$", 0),
            ("costs $5 and $6", "costs $5 and $6", 0),
            ("$ x $", "$ x $", 0),
            ("$x$", "", 1),
            ("$a+b$", "", 1),
            ("$$x$$", "", 1),
            ("$5 for $x$", "$5 for ", 1),
        ] {
            let expected = (text.to_string(), formulas);
            let note = parse(source, INK, None);
            assert_eq!(text_and_formulas(&note), expected, "note: {source}");
            let card = parse_card(source, INK, Some(&folder), None);
            assert_eq!(text_and_formulas(&card), expected, "card: {source}");
            std::fs::write(folder.join("price.md"), source).unwrap();
            let page = parse_page("![[price]]", INK, &folder.join("page.md"), None);
            let Block::Embed(embed) = &page.blocks[0] else {
                panic!("not an embed")
            };
            let Embedded::Note { doc, .. } = &embed.shown else {
                panic!("not a note")
            };
            assert_eq!(text_and_formulas(doc), expected, "embed: {source}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn amounts_in_dollars_leave_the_blocks_where_they_are() {
        let source = "5$, 6$\n\n- $5, $6\n\n| $5 | $6 $ |\n|---|---|\n\nend\n";
        let doc = parse(source, INK, None);
        assert_eq!(doc.spans.len(), 4);
        assert_eq!(doc.spans, block_spans(&source.replace('$', "x")));
        assert_eq!(doc.spans, block_spans(source));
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

    /// Each link of the first paragraph of `doc`: its text, where it leads, whether it is broken.
    fn links_of(doc: &Document) -> Vec<(String, String, bool)> {
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("not a paragraph")
        };
        inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Text(text, marks) => marks
                    .link
                    .as_ref()
                    .map(|link| (text.clone(), link.to_string(), marks.broken)),
                _ => None,
            })
            .collect()
    }

    fn wiki_folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("rature-doc-wiki-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn each_form_of_wikilink_finds_its_file_and_heading_and_one_not_found_is_broken() {
        let folder = wiki_folder("forms");
        std::fs::write(folder.join("plan.md"), "# Plan\n\n## Raised beds\n").unwrap();
        std::fs::create_dir_all(folder.join("far/away")).unwrap();
        std::fs::write(folder.join("far/away/seeds.md"), "# Seeds\n").unwrap();
        let page = folder.join("page.md");
        let source = "[[plan]], [[plan|Our plan]], [[plan#Raised beds]], \
            [[plan#Raised beds|beds]], [[#Top]], [[#Nowhere]], [[seeds]], [[nowhere]], \
            `[[code]]`.\n\n# Top\n";
        let doc = parse_page(source, INK, &page, Some(&folder));
        let plan = wikilink::link_to(&folder.join("plan.md"), None);
        let beds = wikilink::link_to(&folder.join("plan.md"), Some("raised-beds"));
        let seeds = wikilink::link_to(&folder.join("far/away/seeds.md"), None);
        let missing = wikilink::link_to(&folder.join("nowhere"), None);
        let found = |text: &str, link: &str| (text.to_string(), link.to_string(), false);
        assert_eq!(
            links_of(&doc),
            [
                found("plan", &plan),
                found("Our plan", &plan),
                found("plan > Raised beds", &beds),
                found("beds", &beds),
                found("Top", "#top"),
                ("Nowhere".into(), "#nowhere".into(), true),
                found("seeds", &seeds),
                ("nowhere".into(), missing, true),
            ]
        );
        // Code keeps its brackets.
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("not a paragraph")
        };
        assert!(inlines.iter().any(
            |inline| matches!(inline, Inline::Text(text, marks) if marks.code && text == "[[code]]")
        ));
        // Followed as the reader follows a link: the file, then its heading.
        let (file, anchor) = beds.split_once('#').unwrap();
        assert_eq!(decode(file), folder.join("plan.md").to_string_lossy());
        assert_eq!(anchor, "raised-beds");
        let read = parse("# Plan\n\n## Raised beds\n", INK, None);
        assert!(read.anchors.contains_key(anchor));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_wikilink_in_a_canvas_card_is_found_by_its_path_only() {
        let folder = wiki_folder("card");
        std::fs::write(folder.join("plan.md"), "# Plan\n").unwrap();
        std::fs::create_dir_all(folder.join("far")).unwrap();
        std::fs::write(folder.join("far/seeds.md"), "# Seeds\n").unwrap();
        let doc = parse("[[plan]] [[seeds]]\n", INK, Some(&folder));
        let links = links_of(&doc);
        assert!(!links[0].2, "by its path");
        assert!(links[1].2, "no folder is listed for a name");
        // And a note or a canvas embedded in a card is not read.
        let doc = parse("![[plan]]\n", INK, Some(&folder));
        let Block::Embed(embed) = &doc.blocks[0] else {
            panic!("not an embed")
        };
        assert!(matches!(embed.shown, Embedded::Unread));
        assert!(doc.embedded.is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// In a folder of its own, `private/` and beside it `garden/`, a vault or not, whose
    /// `notes/` holds symbolic links to both: `leak.*` and `away` lead out to `private/`, `near.*`
    /// to the files of `garden/`.
    fn linked_garden(name: &str, vault: bool) -> PathBuf {
        use std::os::unix::fs::symlink;
        let top = wiki_folder(name);
        let (garden, private) = (top.join("garden"), top.join("private"));
        let notes = garden.join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::create_dir_all(&private).unwrap();
        if vault {
            std::fs::create_dir_all(garden.join(".obsidian")).unwrap();
        }
        for (folder, link) in [(&private, "leak"), (&garden, "near")] {
            std::fs::write(folder.join("a.md"), "# A\n").unwrap();
            std::fs::write(folder.join("a.png"), png(4, 2)).unwrap();
            std::fs::write(folder.join("a.canvas"), r#"{"nodes":[],"edges":[]}"#).unwrap();
            for ext in ["md", "png", "canvas"] {
                let file = folder.join(format!("a.{ext}"));
                symlink(file, notes.join(format!("{link}.{ext}"))).unwrap();
            }
        }
        symlink(&private, notes.join("away")).unwrap();
        top
    }

    /// Why the embed or the image `block` shows is refused; none when it is shown.
    fn why_not(block: &Block) -> Option<String> {
        if let Block::Embed(embed) = block
            && let Embedded::Broken(why) = &embed.shown
        {
            return Some(why.clone());
        }
        for shown in block_images(block) {
            if let Some(Draw::Refused(why)) = shown.file.map(|file| &file.draw) {
                return Some(why.clone());
            }
        }
        None
    }

    /// The page of `linked_garden` refuses what leads out of it, for the reason `why`, and shows
    /// what stays in it.
    fn refuses_what_leads_out(top: &Path, why: &str) {
        let garden = top.join("garden");
        let notes = garden.join("notes");
        let page = notes.join("page.md");
        let every = |name: &str| {
            format!(
                "[[{name}]]\n\n![[{name}]]\n\n![[{name}.canvas]]\n\n![]({name}.canvas)\n\n\
                 ![[{name}.png]]\n\n![]({name}.png)\n\nA ![[{name}.png]].\n\nA ![]({name}.png).\n"
            )
        };
        let read = |source: &str| parse_page(source, INK, &page, Some(&garden));
        let doc = read(&every("leak"));
        assert_eq!(
            links_of(&doc),
            [("leak".into(), wikilink::refused("leak"), true)]
        );
        // Followed, it opens no file.
        assert_eq!(target(&wikilink::refused("leak")), Target::Foreign);
        assert_eq!(doc.blocks.len(), 8);
        for block in &doc.blocks[1..] {
            assert_eq!(why_not(block).as_deref(), Some(why));
            if let Block::Embed(embed) = block {
                assert_eq!(embed.link(), None);
            }
        }
        // Not read: nothing outside is watched.
        assert!(doc.embedded.is_empty(), "{:?}", doc.embedded);
        // Through a folder that leads out, and by an address that goes up.
        let source = "![[away/a]]\n\n![](away/a.png)\n\n![](../../private/a.png)\n";
        let doc = read(source);
        assert_eq!(doc.blocks.len(), 3);
        for block in &doc.blocks {
            assert_eq!(why_not(block).as_deref(), Some(why));
        }

        let doc = read(&every("near"));
        let near = wikilink::link_to(&notes.join("near.md"), None);
        assert_eq!(links_of(&doc), [("near".into(), near, false)]);
        assert_eq!(doc.blocks.len(), 8);
        for block in &doc.blocks[1..] {
            assert_eq!(why_not(block), None);
        }
        for (ix, block) in doc.blocks[1..4].iter().enumerate() {
            let Block::Embed(embed) = block else {
                panic!("not an embed")
            };
            match &embed.shown {
                Embedded::Note { .. } => assert_eq!(ix, 0),
                Embedded::Canvas { .. } => assert!(ix > 0),
                _ => panic!("{} is not shown", embed.target),
            }
        }
        for image in &doc.blocks[4..] {
            assert!(matches!(draws(image).as_slice(), [Some(Draw::Image(_))]));
        }
    }

    #[test]
    fn what_leads_out_of_the_vault_through_a_symbolic_link_is_refused() {
        let top = linked_garden("vault", true);
        refuses_what_leads_out(&top, "Not shown: it is outside the vault.");
        // In a canvas's card too.
        let notes = top.join("garden/notes");
        let doc = parse("[[leak]] [[near]]\n\n![[leak.png]]\n", INK, Some(&notes));
        let broken: Vec<bool> = links_of(&doc).into_iter().map(|link| link.2).collect();
        assert_eq!(broken, [true, false]);
        let why = why_not(&doc.blocks[1]).unwrap();
        assert!(why.contains("outside the vault"), "{why}");
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn without_a_vault_what_leads_out_of_the_folder_shown_is_refused() {
        let top = linked_garden("no-vault", false);
        refuses_what_leads_out(&top, "Not shown: it is outside the folder shown.");
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn an_image_beside_the_folder_of_a_note_opened_alone_is_drawn() {
        let top = linked_garden("alone", false);
        let page = top.join("garden/notes/page.md");
        let doc = parse_page("![](../a.png)\n\n![[leak.png]]\n", INK, &page, None);
        assert_eq!(why_not(&doc.blocks[0]), None);
        let why = why_not(&doc.blocks[1]).unwrap();
        assert!(why.contains("outside the note's folder"), "{why}");
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn an_image_embedded_is_drawn_as_a_markdown_image_is() {
        let folder = wiki_folder("image");
        std::fs::write(folder.join("sky.png"), png(4, 2)).unwrap();
        let page = folder.join("page.md");
        let doc = parse_page(
            "![[sky.png]]\n\nA ![[sky.png|300]] among text.\n\n![](sky.png)\n",
            INK,
            &page,
            None,
        );
        let Block::Embed(embed) = &doc.blocks[0] else {
            panic!("not an embed")
        };
        let Embedded::Image(file) = &embed.shown else {
            panic!("not an image")
        };
        assert!(matches!(file.draw, Draw::Image(_)));
        assert_eq!(file.path, folder.join("sky.png"));
        let shown = block_images(&doc.blocks[1]);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].alt, "sky.png");
        assert!(matches!(
            shown[0].file.map(|f| &f.draw),
            Some(Draw::Image(_))
        ));
        let Block::Image {
            file: Some(own), ..
        } = &doc.blocks[2]
        else {
            panic!("not an image")
        };
        assert_eq!(own.draw, file.draw);
        // Its file is watched with the page.
        assert_eq!(doc.embedded, [folder.join("sky.png")]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_link_of_a_note_embedded_leads_where_it_leads_from_the_note() {
        let folder = wiki_folder("rebased");
        std::fs::create_dir_all(folder.join("notes")).unwrap();
        std::fs::write(
            folder.join("notes/beds.md"),
            "See [tools](tools.md) and [below](#below).\n\n# Below\n",
        )
        .unwrap();
        std::fs::write(folder.join("notes/tools.md"), "# Tools\n").unwrap();
        let page = folder.join("page.md");
        let doc = parse_page("![[notes/beds]]\n", INK, &page, None);
        let Block::Embed(embed) = &doc.blocks[0] else {
            panic!("not an embed")
        };
        let Embedded::Note { doc: note, .. } = &embed.shown else {
            panic!("not a note")
        };
        let beds = folder.join("notes/beds.md");
        assert_eq!(
            links_of(note),
            [
                (
                    "tools".into(),
                    wikilink::link_to(&folder.join("notes/tools.md"), None),
                    false
                ),
                (
                    "below".into(),
                    wikilink::link_to(&beds, Some("below")),
                    false
                ),
            ]
        );
        std::fs::remove_dir_all(folder).unwrap();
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

    /// The value of each key of the front matter `text` starts with, in order.
    fn front_values(text: &str) -> Vec<String> {
        let doc = parse(text, INK, None);
        let Block::FrontMatter(pairs) = &doc.blocks[0] else {
            panic!("no front matter")
        };
        pairs.iter().map(|(_, value)| value.clone()).collect()
    }

    #[test]
    fn a_yaml_value_that_holds_nothing_is_empty_not_a_deeper_one() {
        for empty in ["", " \"\"", " ''", " ~", " null", " []", " {}", "\n  -"] {
            let text = format!("---\ntitle: Garden\nkey:{empty}\nlast: 1\n---\n");
            assert_eq!(front_values(&text), ["Garden", "", "1"], "key:{empty}");
        }
        let nested = "---\nnested:\n  a: 1\nkey:\n---\n";
        assert_eq!(front_values(nested), ["…", ""]);
        assert_eq!(front_values("---\nkey: [[a], b]\n---\n"), ["…"]);
    }

    #[test]
    fn a_toml_value_that_holds_nothing_is_empty_not_a_deeper_one() {
        for empty in ["\"\"", "''", "[]", "{}"] {
            let text = format!("+++\nkey = {empty}\nlast = 1\n+++\n");
            assert_eq!(front_values(&text), ["", "1"], "key = {empty}");
        }
        let tables = "+++\ninline = { a = 1 }\n[none]\n[deep]\na = 1\n+++\n";
        assert_eq!(front_values(tables), ["…", "", "…"]);
    }

    #[test]
    fn an_empty_item_of_a_front_matter_list_is_left_out_with_its_comma() {
        for list in ["[a, ~]", "[~, a]", "[a, \"\"]", "\n  - a\n  -"] {
            let text = format!("---\nkey: {list}\n---\n");
            assert_eq!(front_values(&text), ["a"], "key: {list}");
        }
        assert_eq!(front_values("---\nkey: [a, ~, b]\n---\n"), ["a, b"]);
        assert_eq!(front_values("---\nkey: [~, ~]\n---\n"), [""]);
        assert_eq!(front_values("---\nkey: [~, [a]]\n---\n"), ["…"]);
        let toml = "+++\nkey = [\"a\", \"\", \"b\", \"\"]\n+++\n";
        assert_eq!(front_values(toml), ["a, b"]);
    }

    #[test]
    fn a_long_front_matter_value_and_a_written_ellipsis_are_kept_whole() {
        let long = "beans ".repeat(200).trim_end().to_string();
        let yaml = format!("---\nlong: {long}\ndots: …\n---\n");
        assert_eq!(front_values(&yaml), [long.as_str(), "…"]);
        let toml = format!("+++\nlong = \"{long}\"\ndots = \"…\"\n+++\n");
        assert_eq!(front_values(&toml), [long.as_str(), "…"]);
    }

    #[test]
    fn toml_front_matter_reads_as_yaml_s_does() {
        let doc = parse("+++\ntitle = \"x\"\n+++\n\n# Heading\n", INK, None);
        let Block::FrontMatter(pairs) = &doc.blocks[0] else {
            panic!("no front matter")
        };
        assert_eq!(pairs, &[("title".to_string(), "x".to_string())]);
        assert!(matches!(&doc.blocks[1], Block::Heading(1, _)));
        assert_eq!(doc.blocks.len(), 2);
        // Its source is a block of its own, as YAML's is: the heading keeps its line.
        assert_eq!(doc.lines, [1, 5]);
        assert_eq!(block_spans(&doc.source), doc.spans);
        let doc = parse(
            "+++\ntags = [\"seeds\", \"soil\"]\nn = 3\n[deep]\na = 1\n+++\n",
            INK,
            None,
        );
        let Block::FrontMatter(pairs) = &doc.blocks[0] else {
            panic!("no front matter")
        };
        let pairs: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(pairs, [("tags", "seeds, soil"), ("n", "3"), ("deep", "…")]);
        // TOML that does not parse shows whole, as YAML that does not.
        let doc = parse("+++\nnot toml\n+++\n", INK, None);
        let Block::FrontMatter(pairs) = &doc.blocks[0] else {
            panic!("no front matter")
        };
        assert_eq!(pairs, &[(String::new(), "not toml".to_string())]);
    }

    #[test]
    fn a_reference_link_leads_to_its_definition_and_an_undefined_one_stays_text() {
        let doc = parse(
            "[text][ref], [Ref][], [ref] and [none][missing].\n\n[ref]: https://example.com\n",
            INK,
            None,
        );
        assert_eq!(doc.blocks.len(), 1, "a definition shows nothing");
        let site = |text: &str| (text.to_string(), "https://example.com".to_string(), false);
        assert_eq!(links_of(&doc), [site("text"), site("Ref"), site("ref")]);
        assert_eq!(plain(&doc.blocks[0]), "text, Ref, ref and [none][missing].");
        // An image by reference is an image.
        let doc = parse("![sky][s]\n\n[s]: sky.png\n", INK, None);
        let Block::Image { url, alt, .. } = &doc.blocks[0] else {
            panic!("not an image")
        };
        assert_eq!((url.as_str(), alt.as_str()), ("sky.png", "sky"));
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
        assert_eq!(
            paths,
            [Some(folder.join("a.png")), Some(folder.join("gone.png"))]
        );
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
            written: "a.png".into(),
            draw: Draw::Image(Arc::new(Image::from_bytes(ImageFormat::Png, png(2, 1)))),
            size: Some((2., 1.)),
        };
        let b = ImageFile::missing(folder.join("b.png"), "b.png");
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
                    file: Some(&b),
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
        let ([Some(Draw::Image(valve)), Some(Draw::Refused(_))], [Some(Draw::Image(tank))]) =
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
                ("b".into(), Some(folder.join("gone.png")), None),
                ("c".into(), None, None),
            ]
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_missing_image_in_a_note_is_not_found_and_one_of_the_web_is_its_address() {
        let folder = images_folder("missing");
        let text = "![b](far%20away/gone.png)\n\nSee ![b](gone.png).\n\nSee ![[gone.png]].\n\n\
                    ![c](https://x.org/c.png)\n\n![c](//x.org/c.png)\n";
        let doc = parse(text, INK, Some(&folder));
        let written = ["far%20away/gone.png", "gone.png", "gone.png"];
        for (block, written) in doc.blocks.iter().zip(written) {
            assert_eq!(refused(block), format!("{written} was not found."));
        }
        // Of the web, there is no message: its address alone, as before.
        assert_eq!(draws(&doc.blocks[3]), [None]);
        assert_eq!(draws(&doc.blocks[4]), [None]);
        // Read without its folder, nothing was looked for, and nothing is said to be missing.
        let unread = parse(text, INK, None);
        assert_eq!(draws(&unread.blocks[0]), [None]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// What names the one image of `block`, and why it is not drawn: neither says where `folder`
    /// is.
    fn named_in(folder: &Path, block: &Block) -> (String, String) {
        let shown = &block_images(block)[0];
        let name = ImageFile::named(shown.file, shown.url).to_string();
        let why = refused(block);
        for said in [&name, &why] {
            assert!(!said.contains(&*folder.to_string_lossy()), "{said}");
        }
        (name, why)
    }

    #[test]
    fn an_image_that_is_a_folder_in_a_note_is_named_as_it_is_written() {
        let folder = images_folder("is-folder");
        std::fs::create_dir_all(folder.join("art/my shelf.png")).unwrap();
        // One folder written in several ways: each is named by its own.
        let text = "![s](art/my%20shelf.png)\n\nSee ![s](./art/my%20shelf.png).\n";
        let doc = parse_page(text, INK, &folder.join("page.md"), None);
        let written = ["art/my%20shelf.png", "./art/my%20shelf.png"];
        assert_eq!(doc.blocks.len(), written.len());
        for (block, written) in doc.blocks.iter().zip(written) {
            let why = format!("It cannot be drawn: {written} is a folder.");
            assert_eq!(named_in(&folder, block), (written.to_string(), why));
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_not_drawn_in_an_embedded_note_is_named_as_the_note_writes_it() {
        let folder = images_folder("embedded-missing");
        std::fs::create_dir_all(folder.join("notes/dir.png")).unwrap();
        std::fs::write(folder.join("notes/empty.png"), b"").unwrap();
        let text = "![b](art/gone.png)\n\nSee ![b](art/gone.png).\n\nSee ![[gone.png]].\n\n\
                    ![b](dir.png)\n\n![b](empty.png)\n\nSee ![[empty.png]].\n\n\
                    ![b](a.png?from=https://x.org)\n";
        std::fs::write(folder.join("notes/beds.md"), text).unwrap();
        let page = folder.join("page.md");
        let doc = parse_page("![[notes/beds]]\n", INK, &page, None);
        let blocks = embedded(&doc.blocks[0]);
        let empty = "It cannot be drawn: it is empty.";
        let expected = [
            ("art/gone.png", "art/gone.png was not found."),
            ("art/gone.png", "art/gone.png was not found."),
            ("gone.png", "gone.png was not found."),
            ("dir.png", "It cannot be drawn: dir.png is a folder."),
            ("empty.png", empty),
            ("empty.png", empty),
        ];
        assert_eq!(blocks.len(), expected.len() + 1);
        for (block, (name, why)) in blocks.iter().zip(expected) {
            assert_eq!(named_in(&folder, block), (name.into(), why.into()));
        }
        // A click still leads where the note means.
        let missing = wikilink::link_to(&folder.join("notes/art/gone.png"), None);
        assert_eq!(block_images(&blocks[0])[0].url, missing);
        // Taken for one of the web, it has no file: its address stays the note's.
        let web = &block_images(&blocks[6])[0];
        assert_eq!(web.file, None);
        assert_eq!(
            ImageFile::named(web.file, web.url),
            "a.png?from=https://x.org"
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
        links.shared.room.set(png(2, 1).len() as u64);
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

    /// What a note says of an image `name` holding `bytes`, and of the same embedded.
    fn said_of(folder: &Path, name: &str, bytes: &[u8]) -> String {
        std::fs::write(folder.join(name), bytes).unwrap();
        let source = format!("![A]({name})\n\n![[{name}]]\n");
        let doc = parse_page(&source, INK, &folder.join("page.md"), None);
        let why = refused(&doc.blocks[0]);
        let Block::Embed(embed) = &doc.blocks[1] else {
            panic!("{name}: not an embed")
        };
        let Embedded::Image(file) = &embed.shown else {
            panic!("{name}: not an image")
        };
        assert_eq!(file.draw, Draw::Refused(why.clone()), "{name}");
        why
    }

    #[test]
    fn an_empty_image_in_a_note_is_said_to_be_empty() {
        let folder = images_folder("page-empty");
        let why = said_of(&folder, "empty.gif", b"");
        assert_eq!(why, "It cannot be drawn: it is empty.");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_that_is_no_image_in_a_note_is_said_to_be_none() {
        let folder = images_folder("page-no-image");
        let why = said_of(&folder, "notes.gif", b"# Notes\n");
        assert!(why.contains("it is not an image"), "{why}");
        assert!(why.contains(".gif"), "{why}");
        // A note shown as an image.
        std::fs::write(folder.join("basics.md"), "# Basics\n").unwrap();
        let doc = parse("![Note](basics.md)\n", INK, Some(&folder));
        let why = refused(&doc.blocks[0]);
        assert!(why.contains("it is not an image"), "{why}");
        assert!(why.contains(".md"), "{why}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_broken_svg_in_a_note_is_said_to_be_a_broken_svg() {
        let folder = images_folder("page-broken-svg");
        let broken = crate::image_kind::samples::BROKEN_SVG;
        let why = said_of(&folder, "broken.svg", broken.as_bytes());
        assert!(why.contains("it is a broken SVG ("), "{why}");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_image_cut_short_in_a_note_is_said_to_be_damaged() {
        let folder = images_folder("page-cut");
        for (kind, extension, bytes) in crate::image_kind::samples::cut() {
            let why = said_of(&folder, &format!("cut.{extension}"), &bytes);
            assert!(why.contains(&format!("it is a damaged {kind}")), "{why}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_jpeg_in_a_note_that_lacks_only_its_end_marker_is_drawn() {
        let folder = images_folder("page-endless");
        let bytes = crate::image_kind::samples::endless_jpeg();
        std::fs::write(folder.join("endless.jpg"), bytes).unwrap();
        let doc = parse("![A](endless.jpg)\n", INK, Some(&folder));
        assert!(matches!(
            draws(&doc.blocks[0]).as_slice(),
            [Some(Draw::Image(image))] if image.format == ImageFormat::Jpeg
        ));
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
        links.shared.room.set(decoded - 1);
        let pump = links.image("pump.webp").unwrap();
        assert!(
            matches!(&pump.draw, Draw::Refused(why) if why.contains("256 MiB")),
            "{:?}",
            pump.draw
        );
        let links = Links::new(folder.clone(), Vec::new());
        links.shared.room.set(decoded + 1);
        let pump = links.image("pump.webp").unwrap();
        assert!(matches!(pump.draw, Draw::Frames(_)), "{:?}", pump.draw);
        assert_eq!(links.shared.room.get(), 1);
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

    /// The source of the block shown as it is written somewhere in `block`, with the reason.
    fn written(block: &Block) -> Option<(&str, &str)> {
        match block {
            Block::Broken { source, error, .. } => Some((source.as_str(), error.as_str())),
            Block::List { items, .. } => {
                let mut inside = items.iter().flat_map(|item| &item.blocks);
                inside.find_map(written)
            }
            Block::Quote(blocks) | Block::Alert(_, blocks) | Block::Footnote { blocks, .. } => {
                blocks.iter().find_map(written)
            }
            Block::Details { blocks, .. } => blocks.iter().find_map(written),
            Block::Embed(_) => embedded(block).iter().find_map(written),
            _ => None,
        }
    }

    #[test]
    fn a_note_nested_too_deep_shows_its_text_and_why() {
        for source in [
            samples::list(300),
            samples::list(1000),
            samples::quote(5000),
            samples::quote(100_000),
        ] {
            let doc = parse(&source, INK, None);
            assert_eq!(doc.blocks.len(), 1);
            let (text, why) = written(&doc.blocks[0]).expect("drawn");
            assert_eq!(text, source.trim_end());
            assert!(why.contains("nested more than 24 deep"), "{why}");
            assert_eq!(doc.source_of(0), source.trim_end());
            assert_eq!(block_spans(&source), doc.spans);
        }
    }

    #[test]
    fn a_list_past_the_bound_is_drawn_down_to_it_and_the_rest_of_the_note_too() {
        let source = format!("# Beds\n\n{}\nAfter.\n", samples::list(60));
        let doc = parse(&source, INK, None);
        assert_eq!(doc.blocks.len(), 3);
        let (text, _) = written(&doc.blocks[1]).expect("drawn");
        assert!(text.starts_with("- level 24\n"), "{text}");
        assert!(text.contains("- level 59"), "{text}");
        // A search finds what is past the bound.
        assert!(doc.texts[1].contains("level 59"));
        assert_eq!(plain(&doc.blocks[2]), "After.");
    }

    #[test]
    fn quotes_marks_and_front_matter_nested_deep_are_read() {
        let doc = parse(&samples::hidden_quote(2000), INK, None);
        assert!(doc.blocks.iter().any(|block| written(block).is_some()));
        let doc = parse(&samples::marks(500), INK, None);
        assert!(plain(&doc.blocks[0]).contains('x'));
        let nested = |levels: usize| format!("a: {}{}", "[".repeat(levels), "]".repeat(levels));
        // So deep that the parser itself says no: its text, as any that does not parse.
        let yaml = nested(5000);
        let doc = parse(&format!("---\n{yaml}\n---\n"), INK, None);
        let Block::FrontMatter(pairs) = &doc.blocks[0] else {
            panic!("not front matter")
        };
        assert_eq!(*pairs, [(String::new(), yaml)]);
        let yaml = nested(200);
        let doc = parse(&format!("---\n{yaml}\n---\n"), INK, None);
        let (text, why) = written(&doc.blocks[0]).expect("drawn");
        assert_eq!(text, yaml);
        assert!(why.contains("nested more than 128 deep"), "{why}");
    }

    #[test]
    fn front_matter_whose_aliases_copy_too_much_shows_its_text_and_why() {
        let start = std::time::Instant::now();
        let laughs = samples::laughs(12);
        let doc = parse(&format!("---\n{laughs}---\n\n# Beds\n"), INK, None);
        let (text, why) = written(&doc.blocks[0]).expect("drawn");
        assert_eq!(text, laughs.trim_end());
        assert!(why.contains("aliases copy more than 250000"), "{why}");
        assert_eq!(doc.headings[0].text, "Beds");
        assert!(start.elapsed().as_secs() < 10);
        // A few aliases are read as what they name.
        let doc = parse("---\na: &a [x, y]\nb: *a\n---\n", INK, None);
        let Block::FrontMatter(pairs) = &doc.blocks[0] else {
            panic!("not front matter")
        };
        assert_eq!(pairs[1], ("b".to_string(), "x, y".to_string()));
    }

    #[test]
    fn a_note_nested_deep_shows_its_text_where_it_is_embedded() {
        let folder = images_folder("deep-embed");
        for (name, source) in [
            ("list.md", samples::list(300)),
            ("quote.md", samples::quote(5000)),
            ("less.md", samples::list(20)),
        ] {
            std::fs::write(folder.join(name), source).unwrap();
        }
        let page = "![[list]]\n\n![[quote]]\n\n![[less]]\n";
        let doc = parse_page(page, INK, &folder.join("page.md"), None);
        assert_eq!(doc.blocks.len(), 3);
        for block in &doc.blocks {
            // An embed is drawn half as deep as the page.
            let (_, why) = written(block).expect("drawn");
            assert!(why.contains("nested more than 12 deep"), "{why}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn block_spans_are_the_parsed_documents() {
        let source = "---\na: 1\n---\n\n# T\n\n[x]: https://x.org\n\n$$\nx\n$$\n\n- a\n\n> q\n";
        assert_eq!(block_spans(source), parse(source, INK, None).spans);
        let source = "<!-- c -->\n\n<div>\n<details>\n\n[x]: y\n\n# T\n\n</details>\n<br>\n\nEnd\n";
        let doc = parse(source, INK, None);
        assert_eq!(block_spans(source), doc.spans);
        let sources: Vec<&str> = (0..doc.blocks.len()).map(|ix| doc.source_of(ix)).collect();
        assert_eq!(
            sources,
            [
                "<div>",
                "<details>\n\n[x]: y\n\n# T\n\n</details>",
                "<br>",
                "End"
            ]
        );
        assert_eq!(doc.lines, [3, 4, 11, 13]);
    }

    const SECTION: &str = "<details>\n<summary>Original <b>notes</b></summary>\n\n\
        ![Scan](a.png)\n\n## Part\n\n- [one](gone.md)\n\n</details>\n";

    #[test]
    fn a_details_is_one_folded_block_with_its_summary_and_its_markdown() {
        let folder = images_folder("details");
        let doc = parse(&format!("{SECTION}\nAfter.\n"), INK, Some(&folder));
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.source_of(0), SECTION.trim_end());
        let Block::Details {
            open,
            summary,
            blocks,
            ..
        } = &doc.blocks[0]
        else {
            panic!("not a section")
        };
        assert!(!open, "folded");
        assert_eq!(plain_inlines(summary), "Original <b>notes</b>");
        assert_eq!(blocks.len(), 3);
        let Block::Image { file, .. } = &blocks[0] else {
            panic!("not an image")
        };
        let path = file.as_ref().map(|file| file.path.clone());
        assert_eq!(path, Some(folder.join("a.png")), "found when read");
        assert!(matches!(blocks[1], Block::Heading(2, _)));
        let Block::List { items, .. } = &blocks[2] else {
            panic!("not a list")
        };
        let Block::Paragraph(link) = &items[0].blocks[0] else {
            panic!("not a paragraph")
        };
        let Inline::Text(_, marks) = &link[0] else {
            panic!("not text")
        };
        assert!(marks.broken, "its links are checked");
        // What it holds is found from the page: its headings, its text.
        assert_eq!(doc.anchors["part"], 0);
        assert_eq!(doc.headings[0].text, "Part");
        assert!(doc.texts[0].contains("scan"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn sections_side_by_side_nested_open_or_unfinished_are_told_apart() {
        let keys = |source: &str| {
            let doc = parse(source, INK, None);
            let mut found = Vec::new();
            sections(&doc.blocks, &mut found);
            found
                .into_iter()
                .map(|(key, open)| (key.to_string(), open))
                .collect::<Vec<_>>()
        };
        let one = |key: &str, open| (key.to_string(), open);
        // No blank line between the two, and the same summary.
        let two = "<details>\n<summary>A</summary>\n\nx\n</details>\n<details open>\n\
                   <summary>A</summary>\n\ny\n</details>\n";
        assert_eq!(keys(two), [one("a", false), one("a-1", true)]);
        let nested = "<details>\n<summary>Out</summary>\n\n<details>\n\nx\n\n\
                      </details>\n\n</details>\n";
        assert_eq!(keys(nested), [one("out", false), one("details", false)]);
        let quoted = "> <details>\n> <summary>In</summary>\n>\n> x\n>\n> </details>\n";
        assert_eq!(keys(quoted), [one("in", false)]);
        // Never closed: its tag alone is source, and the page goes on.
        let doc = parse("<details>\n\n# T\n", INK, None);
        assert!(matches!(doc.blocks[0], Block::Code { .. }));
        assert_eq!(plain(&doc.blocks[0]), "<details>");
        assert!(matches!(doc.blocks[1], Block::Heading(..)));
        // Any depth is read, the deepest as source.
        let (opens, closes) = ("<details>\n\n", "</details>\n\n");
        let deep = format!("{}x\n\n{}", opens.repeat(500), closes.repeat(500));
        assert_eq!(keys(&deep).len(), nesting::MOST);
        // Lists and sections count together: one list and two sections a round.
        let mut listed = String::from("x\n");
        for _ in 0..20 {
            let inside: String = samples::sections(2, &listed)
                .lines()
                .map(|line| format!("  {line}\n"))
                .collect();
            listed = format!("- {}", inside.trim_start());
        }
        assert_eq!(keys(&listed).len(), nesting::MOST / 3 * 2);
        // A list past the bound for the sections around it is its source.
        let doc = parse(&samples::sections(nesting::MOST, "- a\n- b\n"), INK, None);
        let (text, why) = written(&doc.blocks[0]).expect("drawn");
        assert_eq!(text.trim_end(), "- a\n- b");
        assert!(why.contains("nested more than 24 deep"), "{why}");
    }

    #[test]
    fn a_section_holds_what_a_page_embeds_and_is_told_from_an_embedded_note_s() {
        let folder = images_folder("details-embed");
        let board = r#"{"nodes":[],"edges":[]}"#;
        std::fs::write(folder.join("board.canvas"), board).unwrap();
        std::fs::write(folder.join("note.md"), SECTION).unwrap();
        let page = "<details>\n<summary>Original <b>notes</b></summary>\n\n\
                    ![[board.canvas]]\n\n![[note]]\n\n[[note]]\n\n</details>\n";
        let doc = parse_page(page, INK, &folder.join("page.md"), None);
        let mut found = Vec::new();
        sections(&doc.blocks, &mut found);
        let keys: Vec<&str> = found.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys.len(), 2);
        assert_ne!(keys[0], keys[1], "each folds by itself");
        let mut boards = Vec::new();
        canvases(&doc.blocks, &mut boards);
        assert_eq!(boards.len(), 1);
        let Block::Details { blocks, .. } = &doc.blocks[0] else {
            panic!("not a section")
        };
        let Block::Paragraph(link) = &blocks[2] else {
            panic!("not a paragraph")
        };
        let Inline::Text(_, marks) = &link[0] else {
            panic!("not text")
        };
        assert!(marks.wiki.is_some() && !marks.broken);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_section_without_blank_lines_reads_its_html() {
        let doc = parse(
            "<details><summary>S</summary>\none &lt;\n<kbd>two</kbd>\n</details>\n",
            INK,
            None,
        );
        let Block::Details { blocks, .. } = &doc.blocks[0] else {
            panic!("not a section")
        };
        let [Block::Paragraph(inlines)] = blocks.as_slice() else {
            panic!("not a paragraph")
        };
        assert_eq!(plain_inlines(inlines), "one < two");
    }

    /// The texts of the first block of `source`, a paragraph, with their marks.
    fn texts(source: &str) -> Vec<(String, Marks)> {
        let doc = parse(source, INK, None);
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!("not a paragraph: {source}")
        };
        inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Text(text, marks) => Some((text.clone(), marks.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn each_html_element_known_is_read_as_what_it_means() {
        type Marked = fn(&Marks) -> bool;
        fn leads(marks: &Marks) -> bool {
            marks.link.as_deref() == Some("b.md")
        }
        let known: [(&str, Marked); 7] = [
            ("a <kbd>x</kbd> b", |m| m.code),
            ("a <sub>x</sub> b", |m| m.script == Some(Script::Sub)),
            ("a <sup>x</sup> b", |m| m.script == Some(Script::Sup)),
            ("a <mark>x</mark> b", |m| m.highlight),
            ("a <u>x</u> b", |m| m.underline),
            ("a <s>x</s> b", |m| m.strike),
            ("a <a href=\"b.md\">x</a> b", leads),
        ];
        for (source, marked) in known {
            let texts = texts(source);
            let read: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
            assert_eq!(read, ["a ", "x", " b"], "{source}");
            let marked: Vec<bool> = texts.iter().map(|(_, marks)| marked(marks)).collect();
            assert_eq!(marked, [false, true, false], "{source}");
        }
        let read = |source: &str| -> Vec<String> {
            texts(source).into_iter().map(|(text, _)| text).collect()
        };
        assert_eq!(read("a<br>\nb<br/>c"), ["a", "\n", "b", "\n", "c"]);
        assert_eq!(read("a <!-- b --> c"), ["a ", " c"]);
        // Markdown inside an element, and one inside another.
        let (text, marks) = &texts("<u>**x**</u>")[0];
        assert!(text == "x" && marks.strong && marks.underline);
        let (text, marks) = &texts("<mark><s>x</s></mark>")[0];
        assert!(text == "x" && marks.highlight && marks.strike);
    }

    #[test]
    fn an_html_image_is_checked_as_a_markdown_one() {
        let folder = images_folder("html-image");
        let doc = parse(
            "<img src=\"a.png\" alt=\"A\" onerror=\"alert(1)\">\n\n\
             See <img src=\"gone.png\"> and <a href=\"b.md\"><img src=\"a.png\"></a>\n\n\
             <img src=\"https://x.org/c.png\" alt=\"C\">\n",
            INK,
            Some(&folder),
        );
        let a = Some(folder.join("a.png"));
        let lone = |ix: usize| match &doc.blocks[ix] {
            Block::Image { alt, file, .. } => {
                (alt.clone(), file.as_ref().map(|file| file.path.clone()))
            }
            _ => panic!("not an image"),
        };
        assert_eq!(lone(0), ("A".into(), a.clone()));
        assert_eq!(
            images(&doc.blocks[1]),
            [
                (String::new(), Some(folder.join("gone.png")), None),
                (String::new(), a, Some("b.md".into()))
            ]
        );
        assert_eq!(lone(2), ("C".into(), None), "the web is not fetched");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn html_not_known_or_that_would_run_stays_its_source() {
        for source in [
            "<div align=\"center\">\n  <kbd>x</kbd>\n</div>",
            "<script>\nalert('<kbd>x</kbd>')\n\nmore()\n</script>",
            "<style>\np { color: red }\n</style>",
            "<iframe src=\"https://x.org\"></iframe>",
        ] {
            let doc = parse(source, INK, None);
            assert_eq!(doc.blocks.len(), 1, "{source}");
            let Block::Code { lang, text, .. } = &doc.blocks[0] else {
                panic!("not its source: {source}")
            };
            assert_eq!((lang.as_deref(), text.as_str()), (Some("html"), source));
        }
        // Among a text: its tags in the look of code, its text as it was.
        let told = texts("a <b onclick=\"alert(1)\">x</b>");
        let told: Vec<(&str, bool)> = told.iter().map(|(t, m)| (t.as_str(), m.code)).collect();
        assert_eq!(
            told,
            [
                ("a ", false),
                ("<b onclick=\"alert(1)\">", true),
                ("x", false),
                ("</b>", true)
            ]
        );
        // A script's address is a link like any other, which no click opens; an attribute that
        // would run is not kept.
        let told = texts("<a href=\"javascript:alert(1)\" onclick=\"alert(2)\">x</a>");
        let link = told[0].1.link.as_deref().expect("a link");
        assert_eq!(link, "javascript:alert(1)");
        assert_eq!(target(link), Target::Foreign);
    }
}
