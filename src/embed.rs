//! What a page embeds: `![[note]]`, `![[board.canvas]]`, `![[image.png]]`, and a lone
//! `![](board.canvas)`. Its file is found when the page is read ([`crate::document::Links`]), and
//! read there, off the main thread, as a page's own files are: a regular file of at most
//! [`formats::LARGEST`] bytes, never a pipe or a device; an image checked as a page's images are
//! (#57), the canvas's own images bounded once it is drawn (#65). A page's embeds are bounded all
//! together ([`MOST_FILES`], [`MOST_BYTES`], [`MOST_BOARDS`]); one embedded inside another no
//! deeper than [`MOST_DEPTH`], and never one that holds it. One whose real file, symbolic links
//! followed, is out of the vault is refused before it comes here ([`crate::wikilink::Finder`]);
//! so is what the cards of a canvas embedded show ([`crate::wikilink::Bounds`]).
//! What is not shown says why. A slide's canvases are read here too, each slide a page of its own
//! ([`crate::slide_draw`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::canvas_view::CanvasFile;
use crate::document::{self, Document, ImageFile};
use crate::{canvas_files, formats, fsio};

/// The most notes and canvases a page embeds, at every depth: past them, an embed says so. Its
/// images are bounded by the room of its images ([`document::IMAGES_MOST`]).
pub const MOST_FILES: usize = 32;
/// The most bytes the notes and canvases a page embeds take, all together.
pub const MOST_BYTES: u64 = formats::LARGEST;
/// The most canvases a page draws: each is a board of its own, which reads its cards' files.
pub const MOST_BOARDS: usize = 8;
/// How deep a note embedded in a note embedded in the page goes: the page's own embeds are 1.
pub const MOST_DEPTH: usize = 3;

/// A file a page embeds.
pub struct Embed {
    /// What it names, as written: a wikilink's file (`board.canvas`, `notes/plan`), or an
    /// image's address (`![](board.canvas)`).
    pub target: String,
    /// The heading of a note it is cut to (`![[note#Beds]]`), as written after the `#`.
    pub subpath: Option<String>,
    /// What an image shows when it is not drawn.
    pub alt: String,
    /// Written as a wikilink: found as Obsidian finds it ([`crate::wikilink::Finder`]); else
    /// from the page's folder, as a link is.
    pub wiki: bool,
    /// The file found, once the page is read.
    pub path: Option<PathBuf>,
    pub shown: Embedded,
    /// Where it is written in the page's source.
    pub at: Range<usize>,
}

impl Embed {
    /// What the frame of the embed names it by: its target, its heading after ` > `.
    pub fn name(&self) -> String {
        match &self.subpath {
            Some(subpath) => format!("{} > {}", self.target, subpath.replace('#', " > ")),
            None => self.target.clone(),
        }
    }

    /// What the page links to through it: its file, opened at its heading.
    pub fn link(&self) -> Option<String> {
        let path = self.path.as_deref()?;
        let anchor = match &self.shown {
            Embedded::Note { anchor, .. } => anchor.as_deref(),
            _ => None,
        };
        Some(crate::wikilink::link_to(path, anchor))
    }
}

/// What an embed shows.
pub enum Embedded {
    /// Not read: the page was read without its folder (a version it is compared to), or the
    /// text is a canvas's card, where only an image is embedded.
    Unread,
    Image(ImageFile),
    /// A note: its blocks, cut to the heading the embed names.
    Note {
        doc: Arc<Document>,
        blocks: Range<usize>,
        /// The anchor of that heading: where the note opens.
        anchor: Option<String>,
        /// It names a heading the note does not have: all of it is shown.
        missing: bool,
    },
    /// A canvas, and which of the page's canvases it is, in the order they were read: the board
    /// it is drawn on, kept while the page is read again.
    Canvas {
        file: Arc<CanvasFile>,
        board: usize,
    },
    /// Not shown, and why.
    Broken(String),
}

/// What a page's embeds are read within, shared by every note it embeds, at every depth.
#[derive(Clone)]
pub struct Page {
    /// The page and the notes embedded down to the one read, their files as the disk names
    /// them: one of them embedded again would never end.
    pub chain: Vec<PathBuf>,
    /// The folder shown beside the reader: where a wikilink's name is looked for.
    pub shown: Option<PathBuf>,
    pub shared: std::rc::Rc<Shared>,
}

/// What a page's embeds take, all together.
pub struct Shared {
    files: Cell<usize>,
    bytes: Cell<u64>,
    boards: Cell<usize>,
    /// The files embedded, and the files their links lead to: watched while the page is shown.
    pub watched: RefCell<Vec<PathBuf>>,
    /// The images read for the page's embeds and its own, by device and inode, and the room
    /// left: see [`document::Links`].
    pub images: RefCell<HashMap<(u64, u64), ImageFile>>,
    pub room: Cell<u64>,
    /// The keys of the `<details>` sections of the page and of the notes it embeds.
    pub(crate) sections: RefCell<document::Slugs>,
}

impl Shared {
    /// Nothing read yet: the images have [`document::IMAGES_MOST`] bytes.
    pub fn new() -> Self {
        Self {
            files: Cell::new(0),
            bytes: Cell::new(0),
            boards: Cell::new(0),
            watched: RefCell::default(),
            images: RefCell::default(),
            room: Cell::new(document::IMAGES_MOST),
            sections: RefCell::default(),
        }
    }
}

impl Page {
    /// The page at `path`, read beside the folder `shown`, whose embeds are read from now on.
    pub fn new(path: &Path, shown: Option<&Path>) -> Self {
        let shared = Shared::new();
        Self {
            chain: vec![std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())],
            shown: shown.map(Path::to_path_buf),
            shared: std::rc::Rc::new(shared),
        }
    }

    /// The files watched for the page: those it embeds, at every depth.
    pub fn watched(&self) -> Vec<PathBuf> {
        self.shared.watched.borrow().clone()
    }

    /// Watches `path` while the page is shown, and the file it leads to when it is a link.
    pub(crate) fn watch(&self, path: &Path) {
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut watched = self.shared.watched.borrow_mut();
        for path in [path, &real] {
            if !watched.iter().any(|seen| seen == path) {
                watched.push(path.to_path_buf());
            }
        }
    }
}

/// What the note or the canvas at `path` shows embedded in the page `page` is read within, its
/// formulas in `ink`, cut to the heading `subpath` names. Why it is not shown names it as
/// `written` in the page, never by its path: a page is shown to others, who are not told of the
/// folders it is in. Reads and parses: call it off the main thread, as the page is read.
pub fn read(path: &Path, written: &str, subpath: Option<&str>, ink: &str, page: &Page) -> Embedded {
    let shared = &page.shared;
    if shared.files.get() >= MOST_FILES {
        return Embedded::Broken(format!(
            "Not shown: this page embeds more than {MOST_FILES} notes and canvases."
        ));
    }
    shared.files.set(shared.files.get() + 1);
    let canvas = formats::is_canvas(path);
    if !canvas && !formats::is_markdown(path) {
        return Embedded::Broken(
            "Not shown: only a note, a canvas or an image is embedded in a page.".into(),
        );
    }
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    page.watch(path);
    if page.chain.contains(&real) {
        return Embedded::Broken(match page.chain.first() == Some(&real) {
            true => "Not shown: it is the page itself, which would hold itself without end.".into(),
            false => "Not shown: it holds the note that embeds it, without end.".into(),
        });
    }
    if page.chain.len() > MOST_DEPTH {
        return Embedded::Broken(format!("Not shown: embedded more than {MOST_DEPTH} deep."));
    }
    if canvas && shared.boards.get() >= MOST_BOARDS {
        return Embedded::Broken(format!(
            "Not shown: this page draws more than {MOST_BOARDS} canvases."
        ));
    }
    let left = MOST_BYTES.saturating_sub(shared.bytes.get());
    let bytes = match fsio::read_regular(path, left) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Embedded::Broken(format!("{written} is not there."));
        }
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
            return Embedded::Broken(format!(
                "Not shown: the files this page embeds take more than {} MiB.",
                MOST_BYTES / (1024 * 1024)
            ));
        }
        Err(error) => {
            // What is not a file is said by its path ("/home/ada/plan.canvas is a folder").
            let why = error.to_string();
            let why = why.replace(&path.display().to_string(), "it");
            return Embedded::Broken(format!("{written} cannot be read: {why}."));
        }
    };
    shared.bytes.set(shared.bytes.get() + bytes.len() as u64);
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Embedded::Broken(format!("Not shown: {written} is not text."));
    }
    // Shown, never written back: a bad byte is shown replaced.
    let text = String::from_utf8_lossy(&bytes);
    if canvas {
        let shown = page.shown.as_deref();
        return match CanvasFile::read_beside(&text, ink, path.parent(), shown) {
            Some(file) => {
                let board = shared.boards.get();
                shared.boards.set(board + 1);
                Embedded::Canvas {
                    file: Arc::new(file),
                    board,
                }
            }
            None => Embedded::Broken(format!(
                "Not shown: {written} is not a canvas, its text not JSON."
            )),
        };
    }
    let mut inner = page.clone();
    inner.chain.push(real);
    let doc = document::parse_embedded(&text, ink, path, &inner);
    let section = canvas_files::section(&doc, subpath);
    Embedded::Note {
        blocks: section.blocks,
        anchor: section.anchor,
        missing: section.missing,
        doc: Arc::new(doc),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Block;

    const INK: &str = "#000000";

    fn scratch(name: &str) -> PathBuf {
        let top = std::env::temp_dir().join(format!("rature-embed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(&top).unwrap();
        top
    }

    /// The embeds of the page `name` in `folder`, at the top of its blocks.
    fn embeds(folder: &Path, name: &str) -> Vec<Embed> {
        let path = folder.join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        let doc = document::parse_page(&text, INK, &path, None);
        doc.blocks
            .into_iter()
            .filter_map(|block| match block {
                Block::Embed(embed) => Some(*embed),
                _ => None,
            })
            .collect()
    }

    const BOARD: &str = r#"{"nodes":[{"id":"a","type":"text","text":"Seeds","x":0,"y":0,"width":200,"height":100},{"id":"b","type":"text","text":"Beds","x":300,"y":0,"width":200,"height":100}],"edges":[{"id":"e","fromNode":"a","toNode":"b"}]}"#;

    #[test]
    fn a_canvas_embedded_either_way_is_a_board_of_its_cards_and_a_missing_one_is_broken() {
        let folder = scratch("canvas");
        std::fs::write(folder.join("board.canvas"), BOARD).unwrap();
        std::fs::write(
            folder.join("page.md"),
            "# Plan\n\n![[board.canvas]]\n\n![](board.canvas)\n\n![[gone.canvas]]\n\n![](gone.canvas)\n",
        )
        .unwrap();
        let shown = embeds(&folder, "page.md");
        assert_eq!(shown.len(), 4);
        for embed in &shown[..2] {
            let Embedded::Canvas { file, .. } = &embed.shown else {
                panic!("{} is no board", embed.target)
            };
            let ids: Vec<&str> = file.cards.iter().map(|card| card.id.as_str()).collect();
            assert_eq!(ids, ["a", "b"]);
            assert_eq!(file.edges.len(), 1);
            assert_eq!(
                embed.path.as_deref(),
                Some(folder.join("board.canvas").as_path())
            );
            // A click opens the canvas: what it follows is its file.
            let link = embed.link().unwrap();
            assert_eq!(
                document::decode(&link),
                folder.join("board.canvas").to_string_lossy()
            );
        }
        for embed in &shown[2..] {
            let Embedded::Broken(why) = &embed.shown else {
                panic!("{} is not broken", embed.target)
            };
            assert!(why.contains("not"), "{why}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_note_embedded_shows_its_blocks_cut_to_its_heading() {
        let folder = scratch("note");
        std::fs::write(
            folder.join("beds.md"),
            "# Beds\n\nFour beds.\n\n## Raised\n\nTwo of them.\n\n# Tools\n\nA spade.\n",
        )
        .unwrap();
        std::fs::write(
            folder.join("page.md"),
            "![[beds]]\n\n![[beds#Raised]]\n\n![[beds#Orchard]]\n",
        )
        .unwrap();
        let shown = embeds(&folder, "page.md");
        let texts = |embed: &Embed| match &embed.shown {
            Embedded::Note { doc, blocks, .. } => doc.blocks[blocks.clone()]
                .iter()
                .map(document::plain)
                .collect::<Vec<_>>(),
            _ => panic!("{} is no note", embed.target),
        };
        assert_eq!(
            texts(&shown[0]),
            [
                "Beds",
                "Four beds.",
                "Raised",
                "Two of them.",
                "Tools",
                "A spade."
            ]
        );
        assert_eq!(texts(&shown[1]), ["Raised", "Two of them."]);
        assert_eq!(
            shown[1].link().unwrap(),
            format!("{}#raised", folder.join("beds.md").display())
        );
        assert!(matches!(
            shown[2].shown,
            Embedded::Note { missing: true, .. }
        ));
        assert_eq!(texts(&shown[2]).len(), 6);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_note_that_embeds_itself_or_its_embedder_stops_there() {
        let folder = scratch("loop");
        std::fs::write(folder.join("self.md"), "Before.\n\n![[self]]\n").unwrap();
        let shown = embeds(&folder, "self.md");
        assert!(
            matches!(&shown[0].shown, Embedded::Broken(why) if why.contains("page itself")),
            "the page in itself"
        );
        // a embeds b, which embeds a: a shows b, whose embed of a stops.
        std::fs::write(folder.join("a.md"), "A.\n\n![[b]]\n").unwrap();
        std::fs::write(folder.join("b.md"), "B.\n\n![[a]]\n").unwrap();
        let shown = embeds(&folder, "a.md");
        let Embedded::Note { doc, .. } = &shown[0].shown else {
            panic!("b is not shown in a")
        };
        let Block::Embed(inner) = &doc.blocks[1] else {
            panic!("b's embed of a is no embed")
        };
        assert!(
            matches!(&inner.shown, Embedded::Broken(why) if why.contains("page itself")),
            "a, back in b"
        );
        // A chain of notes stops past its depth.
        for (name, next) in [("n1", "n2"), ("n2", "n3"), ("n3", "n4"), ("n4", "n5")] {
            std::fs::write(folder.join(format!("{name}.md")), format!("![[{next}]]\n")).unwrap();
        }
        std::fs::write(folder.join("n5.md"), "End.\n").unwrap();
        let mut embed = embeds(&folder, "n1.md").remove(0);
        for _ in 0..MOST_DEPTH {
            let Embedded::Note { doc, .. } = embed.shown else {
                panic!("stopped too soon")
            };
            let mut doc = Arc::try_unwrap(doc).ok().unwrap();
            let Block::Embed(inner) = doc.blocks.remove(0) else {
                panic!("no embed")
            };
            embed = *inner;
        }
        assert!(
            matches!(&embed.shown, Embedded::Broken(why) if why.contains("deep")),
            "the fourth is not read"
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_embed_that_is_no_note_canvas_or_image_or_cannot_be_read_says_why() {
        let folder = scratch("refused");
        std::fs::write(folder.join("data.json"), "{}").unwrap();
        std::fs::write(folder.join("bad.canvas"), "{not json").unwrap();
        std::fs::write(folder.join("zero.md"), b"a\0b").unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(folder.join("pipe.md"))
            .status()
            .unwrap();
        assert!(made.success());
        std::fs::write(
            folder.join("page.md"),
            "![[data.json]]\n\n![[bad.canvas]]\n\n![[zero]]\n\n![[pipe]]\n\n![[nowhere]]\n",
        )
        .unwrap();
        let why: Vec<String> = embeds(&folder, "page.md")
            .into_iter()
            .map(|embed| match embed.shown {
                Embedded::Broken(why) => why,
                _ => panic!("{} is shown", embed.target),
            })
            .collect();
        assert!(why[0].contains("only a note"), "{}", why[0]);
        assert!(why[1].contains("not a canvas"), "{}", why[1]);
        assert!(why[2].contains("not text"), "{}", why[2]);
        assert!(why[3].contains("named pipe"), "{}", why[3]);
        assert!(why[4].contains("not found"), "{}", why[4]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_canvas_missing_or_invalid_in_a_note_is_named_as_its_link_writes_it() {
        let folder = scratch("named");
        std::fs::create_dir_all(folder.join("boards/dir.canvas")).unwrap();
        std::fs::write(folder.join("boards/torn.canvas"), "{\"nodes\": [").unwrap();
        std::fs::write(folder.join("boards/bytes.canvas"), [0, 159, 146, 150]).unwrap();
        for name in ["gone", "torn", "bytes", "dir"] {
            let written = format!("boards/{name}.canvas");
            let page = format!("![]({written})\n\n![[{written}]]\n");
            std::fs::write(folder.join("page.md"), page).unwrap();
            let shown = embeds(&folder, "page.md");
            assert_eq!(shown.len(), 2);
            for embed in shown {
                let Embedded::Broken(why) = embed.shown else {
                    panic!("{written} is shown")
                };
                assert!(why.contains(&written), "{why}");
                assert!(!why.contains(&*folder.to_string_lossy()), "{why}");
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_page_s_embeds_are_bounded_all_together() {
        let folder = scratch("bounded");
        std::fs::write(folder.join("small.md"), "Small.\n").unwrap();
        let many: String = (0..MOST_FILES + 2).map(|_| "![[small]]\n\n").collect();
        std::fs::write(folder.join("page.md"), many).unwrap();
        let shown = embeds(&folder, "page.md");
        assert!(matches!(shown[MOST_FILES - 1].shown, Embedded::Note { .. }));
        assert!(
            matches!(&shown[MOST_FILES].shown, Embedded::Broken(why) if why.contains("more than")),
        );
        // The files watched are those embedded, once each.
        let path = folder.join("page.md");
        let text = std::fs::read_to_string(&path).unwrap();
        let doc = document::parse_page(&text, INK, &path, None);
        assert_eq!(doc.embedded, [folder.join("small.md")]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
