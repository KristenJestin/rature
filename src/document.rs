use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use markdown::mdast::Node;

use crate::html::{self, Element, Meaning, Piece, What};
use crate::math;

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
        /// The file it shows, found when the document was read: drawing it looks at no disk.
        path: Option<PathBuf>,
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
        /// The file it shows, found when the document was read, as `Block::Image`'s.
        path: Option<PathBuf>,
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
    /// HTML's `<sub>` or `<sup>`, drawn below or above the line.
    pub script: Option<Script>,
    pub highlight: bool,
    pub underline: bool,
    /// Where the text leads, as written.
    pub link: Option<Arc<str>>,
    /// A relative link to a file or an anchor that is not there.
    pub broken: bool,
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
            | Node::FootnoteDefinition(_)
            | Node::ThematicBreak(_)
    )
}

/// Where each top-level block of `source` is, as `Document::spans` has it, without drawing its
/// formulas nor checking its links: what finding a block again after a format needs.
pub fn block_spans(source: &str) -> Vec<Range<usize>> {
    let root = markdown::to_mdast(source, &options()).expect("Markdown without MDX never fails");
    let nodes = root.children().map(Vec::as_slice).unwrap_or_default();
    html::groups(&html::pieces(nodes, Some(source)))
        .into_iter()
        .filter(|group| match group[0].what {
            What::Node(node) => makes_block(node),
            _ => true,
        })
        .map(span_of)
        .collect()
}

/// Where the block `group` makes is in the source.
fn span_of(group: &[Piece]) -> Range<usize> {
    group[0].span.start..group[group.len() - 1].span.end
}

/// Reads `source`; formulas are drawn in `ink`. Relative links are checked against `folder`, and
/// images found there. It is slow on a long file (formulas, disk): call it off the main thread.
pub fn parse(source: &str, ink: &str, folder: Option<&Path>) -> Document {
    let root = markdown::to_mdast(source, &options()).expect("Markdown without MDX never fails");
    let nodes = root.children().map(Vec::as_slice).unwrap_or_default();
    let reader = Reader {
        ink,
        sections: RefCell::default(),
    };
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
    for group in html::groups(&html::pieces(nodes, Some(source))) {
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
        let links = Links::new(folder.to_path_buf(), doc.anchors.keys().cloned().collect());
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
    ink: &'a str,
    /// The keys of the sections read so far.
    sections: RefCell<Slugs>,
}

impl Reader<'_> {
    fn blocks(&self, nodes: &[Node]) -> Vec<Block> {
        self.groups(&html::pieces(nodes, None))
    }

    fn groups(&self, pieces: &[Piece]) -> Vec<Block> {
        html::groups(pieces)
            .into_iter()
            .filter_map(|group| self.group(group))
            .collect()
    }

    /// The block a group of pieces makes: a node's, a section, or HTML outside one.
    fn group(&self, group: &[Piece]) -> Option<Block> {
        match group[0].what {
            What::Node(node) => self.block(node),
            What::Open(_, open) if group.len() > 1 => {
                Some(self.section(open, &group[1..group.len() - 1]))
            }
            What::Html(text) | What::Open(text, _) | What::Close(text) => Some(self.html(text)),
        }
    }

    /// A `<details>` that holds `inner`. Without a summary, it is named as a browser names it.
    fn section(&self, open: bool, inner: &[Piece]) -> Block {
        let found = match inner.first().map(|piece| &piece.what) {
            Some(What::Html(text)) => html::summary(text),
            _ => None,
        };
        let (title, first, inner) = match found {
            Some((title, first)) => (title, first, &inner[1..]),
            None => (Vec::new(), None, inner),
        };
        let mut summary = images_as_text(self.inlines(&title, &Marks::default()));
        if plain_inlines(&summary).trim().is_empty() {
            summary = vec![Inline::Text("Details".into(), Marks::default())];
        }
        let key = self.sections.borrow_mut().next(&plain_inlines(&summary));
        let mut blocks: Vec<Block> = first.map(|text| self.html(text)).into_iter().collect();
        blocks.extend(self.groups(inner));
        Block::Details {
            key,
            open,
            summary,
            blocks,
        }
    }

    /// HTML outside a section: its text when all of it is known, else its source, whole.
    fn html(&self, text: &str) -> Block {
        let nodes = html::nodes(text);
        if html::meanings(&nodes).contains(&Meaning::Source) {
            return Block::Code {
                lang: Some("html".into()),
                text: text.to_string(),
            };
        }
        let inlines = self.inlines(&nodes, &Marks::default());
        match inlines.as_slice() {
            // Not one in a link, which three nodes make.
            [Inline::Image { url, alt, .. }] if nodes.len() == 1 => Block::Image {
                url: url.clone(),
                alt: alt.clone(),
                path: None,
            },
            _ => Block::Paragraph(inlines),
        }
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
                    path: None,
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
            match node {
                // The line of the source that ends after a `<br>` is no space.
                Node::Text(t) if ix > 0 && meanings[ix - 1] == Meaning::Break => {
                    out.push(Inline::Text(t.value.trim_start().into(), marks.clone()))
                }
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
                    path: None,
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
                Node::Html(h) => match &meanings[ix] {
                    Meaning::Hidden => {}
                    Meaning::Break => out.push(Inline::Text("\n".into(), marks.clone())),
                    Meaning::Image { url, alt } => out.push(Inline::Image {
                        url: url.clone(),
                        alt: alt.clone(),
                        path: None,
                        marks: marks.clone(),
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
                        out.push(Inline::Text(h.value.clone(), with(|m| m.code = true)))
                    }
                },
                _ => {}
            }
        }
        out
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
                Inline::Image { url, path, .. } => *path = links.image(url),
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
        Block::Image { url, path, .. } => *path = links.image(url),
        Block::Details {
            summary, blocks, ..
        } => {
            check(summary);
            blocks.iter_mut().for_each(|b| check_links(b, links));
        }
        _ => {}
    }
}

/// What a document's links are checked against. Each file is looked for once: a document that
/// links the same file a hundred times, or a block edited and drawn again, asks the disk once.
pub struct Links {
    pub folder: PathBuf,
    pub anchors: Vec<String>,
    found: RefCell<HashMap<PathBuf, bool>>,
}

impl Links {
    pub fn new(folder: PathBuf, anchors: Vec<String>) -> Self {
        Self {
            folder,
            anchors,
            found: RefCell::default(),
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

    /// The file an image shows, when it is on this disk; never one on the web.
    fn image(&self, url: &str) -> Option<PathBuf> {
        if url.contains("://") {
            return None;
        }
        let file = self.folder.join(decode(url));
        self.exists(&file).then_some(file)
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

/// An image a block shows, as it is drawn: from `url`, its file `path` when found, inside the
/// link `link` when it sits in one.
#[derive(Debug, PartialEq, Eq)]
pub struct Shown<'a> {
    pub url: &'a str,
    pub alt: &'a str,
    pub path: Option<&'a Path>,
    pub link: Option<&'a str>,
}

/// The images a paragraph or a lone image shows, in order: what stays drawn under the block's
/// source while it is edited. None for any other block, whose editor shows it otherwise.
pub fn block_images(block: &Block) -> Vec<Shown<'_>> {
    match block {
        Block::Image { url, alt, path } => vec![Shown {
            url,
            alt,
            path: path.as_deref(),
            link: None,
        }],
        Block::Paragraph(inlines) => inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Image {
                    url,
                    alt,
                    path,
                    marks,
                } => Some(Shown {
                    url,
                    alt,
                    path: path.as_deref(),
                    link: marks.link.as_deref(),
                }),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The sections in `blocks`, at any depth: their keys, and whether each is written `open`.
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
            _ => {}
        }
    }
}

/// The sources of the diagrams in `blocks`, at any depth.
pub fn diagrams(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Diagram(source) => out.push(source.clone()),
            Block::Quote(inner)
            | Block::Alert(_, inner)
            | Block::Footnote { blocks: inner, .. }
            | Block::Details { blocks: inner, .. } => diagrams(inner, out),
            Block::List { items, .. } => items.iter().for_each(|item| diagrams(&item.blocks, out)),
            _ => {}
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
            | Block::Footnote { blocks: inner, .. }
            | Block::Details { blocks: inner, .. } => code_blocks(inner, out),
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
                Block::Image { path, .. } => path.clone(),
                _ => panic!("not an image"),
            })
            .collect();
        assert_eq!(paths, [Some(folder.join("a.png")), None]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A folder of its own with `a.png` in it, for a test named `name`.
    fn images_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("rature-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.png"), b"png").unwrap();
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
                    alt, path, marks, ..
                } => Some((
                    alt.clone(),
                    path.clone(),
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
        let a = folder.join("a.png");
        assert_eq!(
            block_images(&doc.blocks[0]),
            [
                Shown {
                    url: "a.png",
                    alt: "Valve",
                    path: Some(&a),
                    link: None,
                },
                Shown {
                    url: "b.png",
                    alt: "Gauge",
                    path: None,
                    link: Some("notes.md"),
                },
            ]
        );
        assert_eq!(
            block_images(&doc.blocks[1]),
            [Shown {
                url: "a.png",
                alt: "Tank",
                path: Some(&a),
                link: None,
            }]
        );
        assert!(block_images(&doc.blocks[2]).is_empty());
        assert!(block_images(&doc.blocks[3]).is_empty());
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
        let Block::Image { path, .. } = &blocks[0] else {
            panic!("not an image")
        };
        assert_eq!(path, &Some(folder.join("a.png")), "found when read");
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
        assert_eq!(keys(&deep).len(), 32);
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
            Block::Image { alt, path, .. } => (alt.clone(), path.clone()),
            _ => panic!("not an image"),
        };
        assert_eq!(lone(0), ("A".into(), a.clone()));
        assert_eq!(
            images(&doc.blocks[1]),
            [
                (String::new(), None, None),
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
            let Block::Code { lang, text } = &doc.blocks[0] else {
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
