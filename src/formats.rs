//! What a file is shown as: Markdown, data (JSON, YAML) as a tree that folds, a table (CSV), an
//! image, a canvas, an HTML page, or code; or, beside the one it is drawn in, its raw view: its text exactly as
//! it is written.

use std::path::Path;
use std::sync::Arc;

use crate::canvas_view::CanvasFile;
use crate::delimited::{self, Sheet};
use crate::document::{self, Document, ImageFile};
use crate::slide_draw::DeckFile;
use crate::{fsio, icons, nesting, slides};
use gpui_design_system::Icon;

/// Larger than this, a file is not read: Rature is for reading, not for logs.
pub const LARGEST: u64 = 10 * 1024 * 1024;

pub enum Content {
    /// Shared with the work done off the main thread: "what changed" compares it there.
    Markdown(Arc<Document>),
    Code {
        lang: String,
        text: String,
        /// Why its text is shown, when a bound keeps it from being drawn as its kind is.
        why: Option<String>,
    },
    Data(Vec<Node>),
    /// A CSV or TSV file.
    Table(Sheet),
    /// An image, checked as a page's are.
    Image(ImageFile),
    /// A JSON Canvas, shown as a board.
    Canvas(Arc<CanvasFile>),
    /// A Markdown file whose front matter says it is a deck, shown as slides.
    Slides(Arc<DeckFile>),
    /// An HTML file, shown as its page: Servo reads the file itself (`gpui_servo`).
    Html,
    /// A file's text as it is written, read only, coloured as `lang`: its raw view. Shared, so
    /// that the same text read again is known without being compared.
    Raw {
        lang: &'static str,
        text: Arc<str>,
    },
    /// No file open.
    Empty,
    /// Why the file is not shown.
    Message(String),
}

pub struct Node {
    pub key: Option<String>,
    pub value: Value,
}

pub enum Value {
    Scalar(String, Kind),
    List(Vec<Node>),
    Map(Vec<Node>),
}

#[derive(Clone, Copy)]
pub enum Kind {
    Text,
    Number,
    Bool,
    Null,
}

const IMAGES: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico"];

/// Whether the file at `path` is shown as an image, by its name: a page shows it as one.
pub fn is_image(path: &Path) -> bool {
    IMAGES.contains(&extension(path).as_str())
}

/// How a file is shown: drawn as its kind says, or raw, its text as it is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Drawn,
    Raw,
}

impl View {
    pub fn other(self) -> Self {
        match self {
            View::Drawn => View::Raw,
            View::Raw => View::Drawn,
        }
    }
}

/// The language the raw view of `path` is coloured in, when the file has one: a file drawn as
/// something else than its text (Markdown, JSON, YAML, CSV, an SVG image, a canvas, an HTML page,
/// whose raw view is its source, typed in as code is). None for a
/// binary image, which has no text, and for a file shown as its text already (code, TOML, plain
/// text).
pub fn raw_language(path: &Path) -> Option<&'static str> {
    match extension(path).as_str() {
        "md" | "markdown" | "mdx" | "mdown" => Some("md"),
        "json" | "canvas" => Some("json"),
        "yaml" | "yml" => Some("yaml"),
        "csv" => Some("csv"),
        "tsv" => Some("tsv"),
        "svg" => Some("svg"),
        "html" | "htm" => Some("html"),
        _ => None,
    }
}

/// Whether the file at `path`, showing `content`, has two views to switch between. A JSON or a
/// YAML file that does not parse is shown as its text already, and a file not read (too large,
/// not text) has nothing to show but why.
pub fn has_raw_view(path: &Path, content: &Content) -> bool {
    raw_language(path).is_some()
        && matches!(
            content,
            Content::Markdown(_)
                | Content::Data(_)
                | Content::Table(_)
                | Content::Canvas(_)
                | Content::Slides(_)
                | Content::Html
                // An image with a raw language is an SVG.
                | Content::Image(_)
                | Content::Raw { .. }
        )
}

pub fn is_markdown(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "md" | "markdown" | "mdx" | "mdown"
    )
}

pub fn is_html(path: &Path) -> bool {
    matches!(extension(path).as_str(), "html" | "htm")
}

pub fn is_canvas(path: &Path) -> bool {
    extension(path) == "canvas"
}

/// The icon a file or a folder is listed with. It looks at the disk: drawing a file known to be
/// one takes `file_icon`.
pub fn icon(path: &Path) -> Icon {
    if path.is_dir() {
        return Icon::Folder;
    }
    file_icon(path)
}

/// The icon a file is listed with, by its name alone.
pub fn file_icon(path: &Path) -> Icon {
    let ext = extension(path);
    match ext.as_str() {
        _ if is_markdown(path) => Icon::Text,
        "json" | "yaml" | "yml" | "toml" => icons::DATA,
        "csv" | "tsv" => icons::TABLE,
        _ if IMAGES.contains(&ext.as_str()) => icons::IMAGE,
        "" | "txt" | "log" => Icon::File,
        _ => icons::CODE,
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// A file read, and whether Rature may write it back.
pub struct Loaded {
    pub content: Content,
    /// Its text is UTF-8: what is shown is what it holds. Text that is not is shown with its
    /// bad bytes replaced, and never edited, so it is never written back with them lost.
    pub editable: bool,
}

impl Loaded {
    fn shown(content: Content) -> Self {
        Self {
            content,
            editable: false,
        }
    }
}

/// Reads the file at `path`, as its kind says, or as its text in its raw view (`view`), within
/// the same bounds. Formulas are drawn in `ink`. Only a regular file is read: a pipe or a device
/// would hold the window waiting. It reads, parses and draws: call it off the main thread. A
/// Markdown file is read as a canvas's card shows it: [`load_page`] reads the page the reader
/// shows.
#[cfg(test)]
pub fn load(path: &Path, ink: &str, view: View) -> std::io::Result<Loaded> {
    load_in(path, ink, view, false, None)
}

/// The file at `path` read as it is drawn, a Markdown file as a canvas's card shows it, beside
/// the folder `shown`: outside a vault, its images may not lead out of it. Within the bounds of
/// [`load_page`], and off the main thread as it is.
pub fn load_card(path: &Path, ink: &str, shown: Option<&Path>) -> std::io::Result<Loaded> {
    load_in(path, ink, View::Drawn, false, shown)
}

/// Reads the file at `path`, as its kind says, or as its text in its raw view (`view`), within
/// the same bounds; a Markdown file as the page the reader shows, beside the folder `shown`:
/// what it embeds read too, its wikilinks' names looked for in `shown`
/// ([`document::parse_page`]). Only a regular file is read, off the main thread.
pub fn load_page(
    path: &Path,
    ink: &str,
    view: View,
    shown: Option<&Path>,
) -> std::io::Result<Loaded> {
    load_in(path, ink, view, true, shown)
}

fn load_in(
    path: &Path,
    ink: &str,
    view: View,
    page: bool,
    shown: Option<&Path>,
) -> std::io::Result<Loaded> {
    use std::io::Read as _;
    if let Some(what) = fsio::not_a_file(&std::fs::metadata(path)?) {
        return Ok(Loaded::shown(not_read(what)));
    }
    let ext = extension(path);
    let raw = match view {
        View::Raw => raw_language(path),
        View::Drawn => None,
    };
    // A binary image is never read as text, whatever the view asked for.
    if raw.is_none() && IMAGES.contains(&ext.as_str()) {
        let name = path.file_name().unwrap_or(path.as_os_str());
        return Ok(Loaded::shown(Content::Image(ImageFile::check(
            path.to_path_buf(),
            &name.to_string_lossy(),
        ))));
    }
    let file = std::fs::File::open(path)?;
    // Looked at again through the file opened: the path may have changed meanwhile.
    let meta = file.metadata()?;
    if let Some(what) = fsio::not_a_file(&meta) {
        return Ok(Loaded::shown(not_read(what)));
    }
    let too_large = |size: u64| {
        Loaded::shown(Content::Message(format!(
            "It is {} MB: too large to read here. e opens it in nvim.",
            size / 1024 / 1024
        )))
    };
    if meta.len() > LARGEST {
        return Ok(too_large(meta.len()));
    }
    // No more than the limit, even from a file that grows while it is read.
    let mut bytes = Vec::new();
    file.take(LARGEST + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LARGEST {
        return Ok(too_large(bytes.len() as u64));
    }
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Ok(Loaded::shown(Content::Message("It is not text.".into())));
    }
    let (text, editable) = match String::from_utf8(bytes) {
        Ok(text) => (text, true),
        Err(error) => (
            String::from_utf8_lossy(error.as_bytes()).into_owned(),
            false,
        ),
    };
    let content = match (raw, page) {
        // The source of a page is edited where it is read, as code is, not read only.
        (Some(lang), _) if is_html(path) => code(lang, text),
        // Beside the reader's page, a canvas's card shows its source.
        (None, true) if is_html(path) => Content::Html,
        (Some(lang), _) => Content::Raw {
            lang,
            text: text.into(),
        },
        // A deck is read as slides on the page the reader shows; embedded or on a card, as a note.
        (None, true) if is_markdown(path) && slides::is_deck(&text) => {
            Content::Slides(Arc::new(DeckFile::read(text, path.parent(), shown, None)))
        }
        (None, true) if is_markdown(path) => {
            Content::Markdown(Arc::new(document::parse_page(&text, ink, path, shown)))
        }
        (None, _) => read(path, &ext, text, ink, shown),
    };
    Ok(Loaded { content, editable })
}

fn not_read(what: &str) -> Content {
    Content::Message(format!("It is {what}: only regular files are read here."))
}

fn read(path: &Path, ext: &str, text: String, ink: &str, shown: Option<&Path>) -> Content {
    match ext {
        "md" | "markdown" | "mdx" | "mdown" => {
            let doc = document::parse_card(&text, ink, path.parent(), shown);
            Content::Markdown(Arc::new(doc))
        }
        "canvas" => match CanvasFile::read_beside(&text, ink, path.parent(), shown) {
            Some(file) => Content::Canvas(Arc::new(file)),
            None => code("json", text),
        },
        "json" => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(value) => Content::Data(vec![from_json(None, value)]),
            Err(_) => code("json", text),
        },
        // Its reader calls itself a level down, as serde_json does, but without a bound; and it
        // copies what an alias names.
        "yaml" | "yml" => match nesting::yaml_refused(&text) {
            Some(why) => Content::Code {
                lang: "yaml".into(),
                text,
                why: Some(why),
            },
            None => match yaml_rust2::YamlLoader::load_from_str(&text) {
                Ok(docs) if !docs.is_empty() => {
                    Content::Data(docs.into_iter().map(|d| from_yaml(None, d)).collect())
                }
                _ => code("yaml", text),
            },
        },
        "csv" | "tsv" => Content::Table(delimited::read(&text, ext == "tsv")),
        _ => {
            let lang = if ext.is_empty() {
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                ext.to_string()
            };
            code(&lang, text)
        }
    }
}

fn code(lang: &str, text: String) -> Content {
    Content::Code {
        lang: lang.to_string(),
        text,
        why: None,
    }
}

fn from_json(key: Option<String>, value: serde_json::Value) -> Node {
    use serde_json::Value as J;
    let value = match value {
        J::Null => Value::Scalar("null".into(), Kind::Null),
        J::Bool(b) => Value::Scalar(b.to_string(), Kind::Bool),
        J::Number(n) => Value::Scalar(n.to_string(), Kind::Number),
        J::String(s) => Value::Scalar(s, Kind::Text),
        J::Array(items) => Value::List(items.into_iter().map(|v| from_json(None, v)).collect()),
        J::Object(map) => Value::Map(
            map.into_iter()
                .map(|(k, v)| from_json(Some(k), v))
                .collect(),
        ),
    };
    Node { key, value }
}

fn from_yaml(key: Option<String>, value: yaml_rust2::Yaml) -> Node {
    use yaml_rust2::Yaml as Y;
    let value = match value {
        Y::Null | Y::BadValue => Value::Scalar("null".into(), Kind::Null),
        Y::Boolean(b) => Value::Scalar(b.to_string(), Kind::Bool),
        Y::Integer(i) => Value::Scalar(i.to_string(), Kind::Number),
        Y::Real(r) => Value::Scalar(r, Kind::Number),
        Y::String(s) => Value::Scalar(s, Kind::Text),
        Y::Alias(a) => Value::Scalar(format!("*{a}"), Kind::Text),
        Y::Array(items) => Value::List(items.into_iter().map(|v| from_yaml(None, v)).collect()),
        Y::Hash(hash) => Value::Map(
            hash.into_iter()
                .map(|(k, v)| {
                    let key = match k {
                        Y::String(s) | Y::Real(s) => s,
                        Y::Integer(i) => i.to_string(),
                        Y::Boolean(b) => b.to_string(),
                        _ => "?".into(),
                    };
                    from_yaml(Some(key), v)
                })
                .collect(),
        ),
    };
    Node { key, value }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn kind(name: &str, text: &str) -> Content {
        let path = Path::new(name);
        read(path, &extension(path), text.to_string(), "#ffffff", None)
    }

    #[test]
    fn data_nested_deep_is_shown_as_its_text() {
        for name in ["a.json", "a.yaml"] {
            let lists = |levels: usize| "[".repeat(levels) + &"]".repeat(levels);
            assert!(matches!(kind(name, &lists(100)), Content::Data(_)));
            for text in [lists(5000), "[".repeat(20_000)] {
                let shown = kind(name, &text);
                assert!(matches!(shown, Content::Code { text: kept, .. } if kept == text));
            }
        }
    }

    #[test]
    fn yaml_whose_aliases_copy_too_much_is_shown_as_its_text_with_why() {
        let start = std::time::Instant::now();
        let laughs = nesting::samples::laughs(12);
        let Content::Code { text, why, .. } = kind("a.yaml", &laughs) else {
            panic!("not its text")
        };
        assert_eq!(text, laughs);
        assert!(why.unwrap().contains("aliases copy more than 250000"));
        assert!(start.elapsed().as_secs() < 10);
        let deep = "[".repeat(200) + &"]".repeat(200);
        let Content::Code { why, .. } = kind("a.yml", &deep) else {
            panic!("not its text")
        };
        assert!(why.unwrap().contains("nested more than 128 deep"));
    }

    #[test]
    fn ordinary_yaml_with_aliases_is_a_tree() {
        let services: String = (0..500)
            .map(|n| format!("  bed{n}:\n    <<: *defaults\n    row: {n}\n"))
            .collect();
        let text = format!("defaults: &defaults\n  water: 2\n  sun: [am, pm]\nbeds:\n{services}");
        let Content::Data(nodes) = kind("a.yaml", &text) else {
            panic!("not a tree")
        };
        let Value::Map(top) = &nodes[0].value else {
            panic!("not a map")
        };
        let Value::Map(beds) = &top[1].value else {
            panic!("not a map")
        };
        assert_eq!(beds.len(), 500);
        let Value::Map(bed) = &beds[499].value else {
            panic!("not a map")
        };
        assert!(matches!(&bed[0].value, Value::Map(copied) if copied.len() == 2));
    }

    #[test]
    fn each_kind_of_file_is_shown_as_its_kind() {
        assert!(matches!(kind("a.md", "# A\n"), Content::Markdown(_)));
        assert!(matches!(
            kind("a.json", "{\"a\": [1, 2]}"),
            Content::Data(_)
        ));
        assert!(matches!(kind("a.json", "{broken"), Content::Code { .. }));
        assert!(matches!(
            kind("a.canvas", "{\"nodes\":[],\"edges\":[]}"),
            Content::Canvas(_)
        ));
        assert!(
            matches!(kind("a.canvas", "{broken"), Content::Code { lang, .. } if lang == "json")
        );
        assert!(matches!(kind("a.yaml", "a:\n  b: 1\n"), Content::Data(_)));
        assert!(matches!(kind("a.rs", "fn main() {}"), Content::Code { lang, .. } if lang == "rs"));
        let Content::Table(sheet) = kind("a.csv", "herb;grams\nbasil;120\n") else {
            panic!("not a table")
        };
        assert_eq!(sheet.rows[1], ["basil", "120"]);
        let Content::Table(sheet) = kind("a.tsv", "herb;grams\tnote\n") else {
            panic!("not a table")
        };
        assert_eq!(sheet.rows[0], ["herb;grams", "note"]);
    }

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("rature-formats-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn text_that_is_not_utf8_is_shown_but_not_editable() {
        let folder = folder("utf8");
        let bad = folder.join("a.rs");
        std::fs::write(&bad, b"// caf\xe9\nfn main() {}\n").unwrap();
        let loaded = load(&bad, "#ffffff", View::Drawn).unwrap();
        assert!(!loaded.editable);
        let Content::Code { text, .. } = loaded.content else {
            panic!("not code")
        };
        assert!(text.contains("caf\u{fffd}"));
        let good = folder.join("b.md");
        std::fs::write(&good, "# Café ü 🎉\n").unwrap();
        assert!(load(&good, "#ffffff", View::Drawn).unwrap().editable);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_pipe_or_a_device_is_not_read() {
        let folder = folder("pipe");
        let pipe = folder.join("p.md");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        // Read, it would wait for a writer forever: this returns at once.
        // Nor in its raw view.
        for view in [View::Drawn, View::Raw] {
            let loaded = load(&pipe, "#ffffff", view).unwrap();
            assert!(matches!(loaded.content, Content::Message(m) if m.contains("named pipe")));
        }
        let loaded = load(Path::new("/dev/zero"), "#ffffff", View::Drawn).unwrap();
        assert!(matches!(loaded.content, Content::Message(m) if m.contains("device")));
        assert!(!loaded.editable);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_svg_opened_that_names_a_file_is_refused_without_reading_it() {
        use crate::document::Draw;
        let folder = folder("svg-href");
        let zero = folder.join("zero.svg");
        std::fs::write(
            &zero,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><image href="/dev/zero" width="10" height="10"/></svg>"#,
        )
        .unwrap();
        let Content::Image(file) = load(&zero, "#ffffff", View::Drawn).unwrap().content else {
            panic!("not an image")
        };
        assert_eq!(file.path, zero);
        assert!(
            matches!(&file.draw, Draw::Refused(why) if why.contains("names an image outside itself")),
            "{:?}",
            file.draw
        );
        let plain = folder.join("plain.svg");
        std::fs::write(
            &plain,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#,
        )
        .unwrap();
        let Content::Image(file) = load(&plain, "#ffffff", View::Drawn).unwrap().content else {
            panic!("not an image")
        };
        assert!(
            matches!(&file.draw, Draw::Image(image) if image.format == gpui_kit::ImageFormat::Svg),
            "{:?}",
            file.draw
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn json_keeps_the_order_of_its_keys() {
        let Content::Data(nodes) = kind("a.json", "{\"z\": 1, \"a\": 2}") else {
            panic!("not data")
        };
        let Value::Map(entries) = &nodes[0].value else {
            panic!("not a map")
        };
        let keys: Vec<&str> = entries.iter().filter_map(|n| n.key.as_deref()).collect();
        assert_eq!(keys, ["z", "a"]);
    }

    /// The file at `path`, read in `view`.
    fn shown(path: &Path, view: View) -> Content {
        load(path, "#ffffff", view).unwrap().content
    }

    #[test]
    fn each_kind_drawn_has_a_raw_view_that_is_its_bytes_line_for_line() {
        let folder = folder("raw");
        // A value holding line breaks, which the tree shows on one line; Windows line ends, a
        // tab, a line with nothing but spaces, no line break at the end.
        let files: [(&str, &str, &str); 9] = [
            ("a.md", "# Notes\r\n\r\nSome *text*.\r\n   \r\n", "md"),
            ("b.markdown", "- one\n- two", "md"),
            (
                "c.json",
                "{\n  \"note\": \"first\\nsecond\",\n\t\"n\": 1\n}\n",
                "json",
            ),
            ("d.yaml", "note: |\n  first\n  second\nn: 1\n", "yaml"),
            ("e.yml", "- a\n- b\n", "yaml"),
            ("f.csv", "herb;grams\r\n\"basil\nfresh\";120\r\n", "csv"),
            ("g.tsv", "herb\tgrams\nbasil\t120\n", "tsv"),
            (
                "h.svg",
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\">\n  <rect width=\"4\" height=\"4\"/>\n</svg>\n",
                "svg",
            ),
            (
                "i.canvas",
                "{\"nodes\":[{\"id\":\"a\",\"type\":\"text\",\"text\":\"one\\ntwo\",\"x\":0,\"y\":0,\"width\":100,\"height\":50}],\n\"edges\":[]}\n",
                "json",
            ),
        ];
        for (name, text, language) in files {
            let path = folder.join(name);
            std::fs::write(&path, text).unwrap();
            let drawn = shown(&path, View::Drawn);
            let kind_drawn = matches!(
                (&drawn, name.rsplit('.').next().unwrap()),
                (Content::Markdown(_), "md" | "markdown")
                    | (Content::Data(_), "json" | "yaml" | "yml")
                    | (Content::Table(_), "csv" | "tsv")
                    | (Content::Image(_), "svg")
                    | (Content::Canvas(_), "canvas")
            );
            assert!(kind_drawn, "{name} is not drawn as its kind");
            assert!(has_raw_view(&path, &drawn), "{name}");
            let Content::Raw { lang, text: raw } = shown(&path, View::Raw) else {
                panic!("{name} has no raw view")
            };
            assert_eq!(lang, language, "{name}");
            // The file's bytes, as they are: its line ends, its spaces, its last line.
            assert_eq!(raw.as_bytes(), std::fs::read(&path).unwrap(), "{name}");
            assert!(raw.split('\n').eq(text.split('\n')), "{name}");
            // And back: the view it is drawn in again.
            let again = shown(&path, View::Drawn);
            assert_eq!(
                std::mem::discriminant(&again),
                std::mem::discriminant(&drawn),
                "{name}"
            );
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_html_file_is_its_page_or_its_source_to_edit() {
        let folder = folder("html");
        let text = "<!doctype html>\n<p>hi</p>\n";
        for name in ["a.html", "b.htm", "C.HTML"] {
            let path = folder.join(name);
            std::fs::write(&path, text).unwrap();
            let page = load_page(&path, "#ffffff", View::Drawn, None).unwrap();
            assert!(matches!(page.content, Content::Html), "{name}");
            assert!(has_raw_view(&path, &page.content), "{name}");
            let source = load_page(&path, "#ffffff", View::Raw, None).unwrap();
            assert!(source.editable, "{name}");
            let Content::Code { lang, text: t, .. } = &source.content else {
                panic!("{name} has no source")
            };
            assert_eq!((lang.as_str(), t.as_str()), ("html", text), "{name}");
            // On a canvas, its card shows its source.
            let card = load_card(&path, "#ffffff", None).unwrap();
            assert!(matches!(card.content, Content::Code { .. }), "{name}");
        }
        // Within the same bounds as any file.
        let large = folder.join("large.html");
        let file = std::fs::File::create(&large).unwrap();
        file.set_len(LARGEST + 1).unwrap();
        let refused = load_page(&large, "#ffffff", View::Drawn, None).unwrap();
        assert!(matches!(&refused.content, Content::Message(m) if m.contains("too large")));
        assert!(!has_raw_view(&large, &refused.content));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Each opens drawn, its text a key away: a page's source typed in, a deck's read only.
    #[test]
    fn an_html_page_and_a_deck_open_drawn_with_their_source_a_key_away() {
        let folder = folder("page-and-deck");
        let page = folder.join("beds.html");
        std::fs::write(&page, "<h1>Beds</h1>\n").unwrap();
        let deck = folder.join("beds.md");
        std::fs::write(&deck, "---\nmarp: true\n---\n\n# Beds\n").unwrap();
        let shown = |path: &Path, view| load_page(path, "#ffffff", view, None).unwrap().content;
        let (drawn, raw) = (shown(&page, View::Drawn), shown(&page, View::Raw));
        assert!(matches!(drawn, Content::Html) && has_raw_view(&page, &drawn));
        assert!(matches!(raw, Content::Code { .. }));
        let (drawn, raw) = (shown(&deck, View::Drawn), shown(&deck, View::Raw));
        assert!(matches!(drawn, Content::Slides(_)) && has_raw_view(&deck, &drawn));
        assert!(matches!(raw, Content::Raw { .. }) && has_raw_view(&deck, &raw));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_raw_view_keeps_what_is_not_utf8_shown_and_never_edited() {
        let folder = folder("raw-utf8");
        let path = folder.join("a.md");
        std::fs::write(&path, b"caf\xe9\n").unwrap();
        let loaded = load(&path, "#ffffff", View::Raw).unwrap();
        assert!(!loaded.editable);
        let Content::Raw { text, .. } = loaded.content else {
            panic!("no raw view")
        };
        assert_eq!(&*text, "caf\u{fffd}\n");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_binary_image_has_no_raw_view() {
        let folder = folder("raw-image");
        for name in [
            "a.png", "b.jpg", "c.jpeg", "d.gif", "e.webp", "f.bmp", "g.ico",
        ] {
            let path = folder.join(name);
            // Bytes that are not an image's: never read, either way.
            std::fs::write(&path, b"\x89PNG\r\n\x1a\n\0\0").unwrap();
            assert_eq!(raw_language(&path), None, "{name}");
            for view in [View::Drawn, View::Raw] {
                let content = shown(&path, view);
                assert!(matches!(content, Content::Image(_)), "{name}");
                assert!(!has_raw_view(&path, &content), "{name}");
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_shown_as_its_text_already_has_only_that_view() {
        let folder = folder("raw-text");
        let files = [
            ("a.rs", "fn main() {}\n"),
            ("b.toml", "a = 1\n"),
            ("c.txt", "plain\n"),
            ("Makefile", "all:\n"),
            // Does not parse: shown as its text.
            ("d.json", "{broken\n"),
            ("e.canvas", "{broken\n"),
        ];
        for (name, text) in files {
            let path = folder.join(name);
            std::fs::write(&path, text).unwrap();
            let drawn = shown(&path, View::Drawn);
            let as_text = matches!(&drawn, Content::Code { text: t, .. } if t == text);
            assert!(as_text, "{name} is not shown as its text");
            assert!(!has_raw_view(&path, &drawn), "{name}");
        }
        // A raw view asked for a file that has none shows it as it is.
        for name in ["a.rs", "b.toml"] {
            let path = folder.join(name);
            assert!(matches!(shown(&path, View::Raw), Content::Code { .. }));
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_past_the_bound_says_so_in_its_raw_view_too() {
        let folder = folder("raw-large");
        let path = folder.join("big.json");
        // Sparse: as large as asked, nothing written.
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(LARGEST + 1).unwrap();
        for view in [View::Raw, View::Drawn] {
            let loaded = load(&path, "#ffffff", view).unwrap();
            assert!(
                matches!(&loaded.content, Content::Message(m) if m.contains("too large")),
                "{view:?}"
            );
            assert!(!has_raw_view(&path, &loaded.content));
        }
        // At the bound, it is shown.
        file.set_len(LARGEST).unwrap();
        assert!(matches!(
            shown(&path, View::Raw),
            Content::Message(m) if m.contains("not text")
        ));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
