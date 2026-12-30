//! `~/.config/rature/config.toml`: every key is optional.
//!
//! ```toml
//! theme = "desktop"    # or "dark", "light": the desktop's theme followed, or Rature's own
//! tree = "left"        # or "right": where a folder's tree stands
//! tree_width = 260
//! column = 760         # the reading column's width
//! font = "Geist"       # the text read; Geist and Geist Mono are bundled
//! code_font = "Geist Mono"
//! font_size = 16
//! changes = false     # true: a file or canvas read again shows what changed since
//! motion = true       # false: nothing animates, everything shows in its final state at once
//! line_numbers = true # false: no line numbers beside a file's source
//! # The names and patterns ("*.log") a folder's tree and the file finder leave out:
//! hidden = [".git", ".hg", ".svn", "node_modules", "__pycache__", ".DS_Store", "Thumbs.db"]
//! canvas_grid = "dots" # or "lines", or "none": a canvas's grid, which cards snap to
//! canvas_style = "clean" # or "draw": a canvas's outlines drawn by hand
//! comment_name = ""    # who signs the comments; empty, the computer's account
//! comment_picture = "" # the name of the picture the settings copied; empty, none
//! ```
//!
//! With `motion` left on, the desktop's own wish for reduced motion is followed.
//!
//! The settings change a key by editing the file where it stands: its comments, the order
//! of its keys and the keys Rature does not know stay as they are. The file is read again when it
//! changes; it is read and written off the main thread, one write after the other.

use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Sender};

use futures::StreamExt as _;
use gpui_design_system::appearance::{self, Appearance, Source};
use gpui_design_system::theme::Shade;
use gpui_design_system::{identity, typography};
use gpui_kit::{App, Global, SharedString};
use serde::Deserialize;

use crate::canvas_sketch::Style;
use crate::comments::{Author, Origin};
use crate::fsio::{self, Update};
use crate::{account, hidden, watch};

/// The most of `config.toml` that is read or edited: a settings file holds a few hundred bytes.
pub const MOST: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Where the window's colours come from.
    pub theme: Theme,
    pub tree: Side,
    pub tree_width: f32,
    pub column: f32,
    pub font: String,
    pub code_font: String,
    pub font_size: f32,
    /// Whether a Markdown file or a canvas read again shows what changed since it was last read
    /// (or since git's `HEAD`). Off, it shows it as it is now, with no mark at all.
    pub changes: bool,
    /// Whether anything animates: a new page, the tree's highlight, blocks and cards arriving,
    /// fades and slides. Off, everything shows in its final state at once.
    pub motion: bool,
    /// Whether a file shown as its source has its line numbers beside it: its raw view, code, an
    /// HTML file's source. Never a Markdown file's, a note or a deck.
    pub line_numbers: bool,
    /// The names and patterns of the files and folders that a folder's tree and the file finder
    /// leave out ([`crate::hidden`]).
    pub hidden: Vec<String>,
    /// The grid drawn on a canvas, whose step cards snap to when moved, resized and nudged.
    pub canvas_grid: Grid,
    /// How a canvas's cards, groups and edges are outlined, unless one chooses for itself with
    /// its own [`crate::canvas_sketch::FIELD`].
    pub canvas_style: Style,
    /// Who signs the comments typed in the window: empty, the computer's account
    /// ([`account::name`]).
    pub comment_name: String,
    /// Their picture, by the name [`crate::comments::Store::keep_picture`] gave its copy: empty,
    /// none.
    pub comment_picture: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Grid {
    Dots,
    Lines,
    /// No grid, and nothing snaps.
    None,
}

/// The window's colours: the desktop's theme, followed as it changes, or one of the kit's own
/// looks, dark or light. The kit gives Rature one look of its own, in these two shades.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Desktop,
    Dark,
    Light,
}

impl Theme {
    /// What the kit is asked to show: the first desktop source the application offers
    /// (`desktop`), or its own look (`own`) in a shade. Without a desktop source, the own look in
    /// the kit's default shade, as the kit itself shows then.
    pub fn appearance(self, desktop: Option<&str>, own: &str) -> Appearance {
        let own = || Source::Theme(SharedString::from(own.to_string()));
        let (source, shade) = match self {
            Theme::Desktop => (
                desktop.map_or_else(own, |id| Source::Desktop(id.to_string().into())),
                Shade::default(),
            ),
            Theme::Dark => (own(), Shade::Dark),
            Theme::Light => (own(), Shade::Light),
        };
        Appearance { source, shade }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: Theme::Desktop,
            tree: Side::Left,
            tree_width: 260.,
            column: 760.,
            // Both registered with the text system by `gpui_design_system::init`.
            font: typography::UI.into(),
            code_font: typography::MONO.into(),
            font_size: 16.,
            changes: false,
            motion: true,
            line_numbers: true,
            hidden: hidden::DEFAULT.map(String::from).to_vec(),
            canvas_grid: Grid::Dots,
            canvas_style: Style::Clean,
            comment_name: String::new(),
            comment_picture: String::new(),
        }
    }
}

impl Global for Config {}

/// Why `config.toml` was last not read whole, or which of its hidden names hide nothing, if any:
/// the settings say it.
#[derive(Default)]
pub struct Problem(pub Option<SharedString>);

impl Global for Problem {}

impl Config {
    /// A file's text, its widths and text size numbers Rature can draw: a text size within the
    /// settings' bounds (a canvas's zoom divides by it, and a huge one lays nothing out), one
    /// that is not a number the smallest; a width that is not a number or not above nothing is the
    /// default one. A name that is none ([`account::check`]) is the default one too.
    pub(crate) fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let mut config: Self = toml::from_str(text)?;
        let fallback = Self::default();
        if !(config.tree_width.is_finite() && config.tree_width > 0.) {
            config.tree_width = fallback.tree_width;
        }
        if !(config.column.is_finite() && config.column > 0.) {
            config.column = fallback.column;
        }
        let (low, high) = Key::FontSize.bounds().unwrap_or((1., f64::MAX));
        let (low, high) = (low as f32, high as f32);
        config.font_size = match config.font_size.is_nan() {
            true => low,
            false => config.font_size.clamp(low, high),
        };
        config.comment_name = account::check(&config.comment_name).unwrap_or_default();
        Ok(config)
    }

    /// The value of `key`, as the file would hold it.
    pub fn value(&self, key: Key) -> Value {
        match key {
            Key::Theme => Value::Text(
                match self.theme {
                    Theme::Desktop => "desktop",
                    Theme::Dark => "dark",
                    Theme::Light => "light",
                }
                .into(),
            ),
            Key::Tree => Value::Text(
                match self.tree {
                    Side::Left => "left",
                    Side::Right => "right",
                }
                .into(),
            ),
            Key::TreeWidth => Value::Number(self.tree_width.into()),
            Key::Column => Value::Number(self.column.into()),
            Key::Font => Value::Text(self.font.clone()),
            Key::CodeFont => Value::Text(self.code_font.clone()),
            Key::FontSize => Value::Number(self.font_size.into()),
            Key::Changes => Value::Switch(self.changes),
            Key::Motion => Value::Switch(self.motion),
            Key::LineNumbers => Value::Switch(self.line_numbers),
            Key::Hidden => Value::List(self.hidden.clone()),
            Key::CanvasGrid => Value::Text(
                match self.canvas_grid {
                    Grid::Dots => "dots",
                    Grid::Lines => "lines",
                    Grid::None => "none",
                }
                .into(),
            ),
            Key::CanvasStyle => Value::Text(
                match self.canvas_style {
                    Style::Clean => "clean",
                    Style::Draw => "draw",
                }
                .into(),
            ),
            Key::CommentName => Value::Text(self.comment_name.clone()),
            Key::CommentPicture => Value::Text(self.comment_picture.clone()),
        }
    }

    /// Whether `key` already holds `value`: a number as Rature uses it, in single precision.
    pub fn holds(&self, key: Key, value: &Value) -> bool {
        match (self.value(key), value) {
            (Value::Number(now), Value::Number(asked)) => now as f32 == *asked as f32,
            (now, asked) => now == *asked,
        }
    }

    pub fn is_default(&self, key: Key) -> bool {
        self.holds(key, &Config::default().value(key))
    }

    /// The user's name and picture, that sign their comments: without a name of their own, the
    /// computer's account's ([`account::name`]); a picture by the name its copy is kept under.
    pub fn signature(&self) -> (String, Option<String>) {
        let picture = Some(self.comment_picture.clone());
        (
            self.shown(Key::CommentName),
            picture.filter(|name| !name.is_empty()),
        )
    }

    /// The value of `key` as a person reads and types it: `260`, `16.5`, `Geist`, `on`; the name in
    /// use when none is set.
    pub fn shown(&self, key: Key) -> String {
        match self.value(key) {
            Value::Text(text) if text.is_empty() && key == Key::CommentName => account::name(),
            Value::Text(text) if text.is_empty() && key == Key::CommentPicture => "none".into(),
            Value::Text(text) => text,
            // An `f32` widened: written back in single precision, `16.1` stays `16.1`.
            Value::Number(number) => format!("{}", number as f32),
            Value::Switch(true) => "on".into(),
            Value::Switch(false) => "off".into(),
            Value::List(entries) if entries.is_empty() => "nothing".into(),
            Value::List(entries) => entries.join(", "),
        }
    }
}

/// A key of the file, as the settings change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Theme,
    Tree,
    TreeWidth,
    Column,
    Font,
    CodeFont,
    FontSize,
    Changes,
    Motion,
    LineNumbers,
    Hidden,
    CanvasGrid,
    CanvasStyle,
    CommentName,
    CommentPicture,
}

impl Key {
    pub const ALL: [Key; 15] = [
        Key::Theme,
        Key::Tree,
        Key::TreeWidth,
        Key::Column,
        Key::Font,
        Key::CodeFont,
        Key::FontSize,
        Key::Changes,
        Key::Motion,
        Key::LineNumbers,
        Key::Hidden,
        Key::CanvasGrid,
        Key::CanvasStyle,
        Key::CommentName,
        Key::CommentPicture,
    ];

    /// Its name in the file.
    pub fn name(self) -> &'static str {
        match self {
            Key::Theme => "theme",
            Key::Tree => "tree",
            Key::TreeWidth => "tree_width",
            Key::Column => "column",
            Key::Font => "font",
            Key::CodeFont => "code_font",
            Key::FontSize => "font_size",
            Key::Changes => "changes",
            Key::Motion => "motion",
            Key::LineNumbers => "line_numbers",
            Key::Hidden => "hidden",
            Key::CanvasGrid => "canvas_grid",
            Key::CanvasStyle => "canvas_style",
            Key::CommentName => "comment_name",
            Key::CommentPicture => "comment_picture",
        }
    }

    /// The bounds of a number, in pixels: what the settings accept. A file written by hand
    /// may hold another: a width is used as it is, a text size brought within them.
    pub fn bounds(self) -> Option<(f64, f64)> {
        match self {
            Key::TreeWidth => Some((120., 800.)),
            Key::Column => Some((320., 2400.)),
            Key::FontSize => Some((8., 48.)),
            _ => None,
        }
    }
}

/// A value of a key, as it is written.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Number(f64),
    Switch(bool),
    List(Vec<String>),
}

impl Value {
    /// In TOML: a whole number as an integer, as a person writes it (`260`, not `260.0`).
    fn toml(&self) -> toml_edit::Value {
        match self {
            Value::Text(text) => text.as_str().into(),
            Value::Number(number) if number.fract() == 0. && number.abs() < 1e15 => {
                (*number as i64).into()
            }
            Value::Number(number) => (*number).into(),
            Value::Switch(on) => (*on).into(),
            Value::List(entries) => entries
                .iter()
                .map(String::as_str)
                .collect::<toml_edit::Array>()
                .into(),
        }
    }
}

/// The value typed for `key`, or why it is refused: a number outside its bounds or not one, a name
/// that is none. The other keys are chosen among what they can be, never typed.
pub fn check(key: Key, typed: &str) -> Result<Value, String> {
    let typed = typed.trim();
    match key {
        Key::TreeWidth | Key::Column | Key::FontSize => {
            let Ok(number) = typed.parse::<f64>() else {
                return Err(format!("“{typed}” is not a number of pixels."));
            };
            let (low, high) = key.bounds().unwrap_or((f64::MIN, f64::MAX));
            if !number.is_finite() || number < low || number > high {
                return Err(format!("From {low} to {high} pixels."));
            }
            Ok(Value::Number(number))
        }
        Key::CommentName => {
            let name = account::check(typed)?;
            // The account's is the default: followed, not written.
            let own = name == account::name();
            Ok(Value::Text(if own { String::new() } else { name }))
        }
        _ => Err(format!("`{}` is chosen, not typed.", key.name())),
    }
}

/// `text` with `key` set to `value`, everything else kept as it is written: the comments, the
/// order of the keys, the keys Rature does not know, the spaces, and the comment after the value
/// itself. A key not there is added after the others of the top. A file that does not read as
/// TOML is not edited.
pub fn edit(text: &str, key: Key, value: &Value) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|error: toml_edit::TomlError| unreadable(text, error.message(), error.span()))?;
    let new = value.toml();
    match doc.get_mut(key.name()) {
        Some(toml_edit::Item::Value(old)) => {
            if let (toml_edit::Value::Array(array), Value::List(entries)) = (&mut *old, value)
                && edit_list(array, entries)
            {
                return Ok(doc.to_string());
            }
            let decor = old.decor().clone();
            *old = new;
            *old.decor_mut() = decor;
        }
        Some(toml_edit::Item::None) | None => {
            doc.insert(key.name(), toml_edit::Item::Value(new));
        }
        Some(_) => {
            return Err(format!(
                "`{}` is a table in config.toml, not a value: nothing was written.",
                key.name()
            ));
        }
    }
    Ok(doc.to_string())
}

/// `array` with the entries not in `entries` taken out and the new ones at its end, the others left
/// as they are written, with their comments. `false`, and nothing changed, when that does not give
/// `entries` in their order.
fn edit_list(array: &mut toml_edit::Array, entries: &[String]) -> bool {
    let mut edited = array.clone();
    edited.retain(|value| {
        value
            .as_str()
            .is_some_and(|text| entries.iter().any(|entry| entry == text))
    });
    for entry in entries {
        if !edited
            .iter()
            .any(|value| value.as_str() == Some(entry.as_str()))
        {
            edited.push(entry.as_str());
        }
    }
    let same = edited
        .iter()
        .map(|value| value.as_str())
        .eq(entries.iter().map(|entry| Some(entry.as_str())));
    if same {
        *array = edited;
    }
    same
}

/// Why a text does not read: its parser's message and the line it stopped at.
fn unreadable(text: &str, message: &str, span: Option<std::ops::Range<usize>>) -> String {
    let line = span.map(|span| {
        let end = span.start.min(text.len());
        1 + text.as_bytes()[..end]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
    });
    let message = message.trim();
    match line {
        Some(line) => format!("config.toml does not read as TOML (line {line}): {message}"),
        None => format!("config.toml does not read as TOML: {message}"),
    }
}

/// The folder of `config.toml` for the test running on this thread: its own, never the user's.
#[cfg(test)]
pub fn use_folder(folder: &Path) {
    TEST_FOLDER.set(Some(folder.to_path_buf()));
}

#[cfg(test)]
thread_local! {
    static TEST_FOLDER: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// The file's path.
pub fn path() -> PathBuf {
    folder().join("config.toml")
}

/// The text of the file at `path`, `None` when there is none, or why it is not read: not a
/// regular file (a pipe is never opened, it would wait), larger than [`MOST`], not UTF-8. A link
/// is followed.
pub fn read(path: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("config.toml cannot be read: {error}")),
    };
    if let Some(what) = fsio::not_a_file(&meta) {
        return Err(format!("config.toml is {what}: it is not read."));
    }
    if meta.len() > MOST {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MOST + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("config.toml cannot be read: {error}"))?;
    // Grown since it was looked at.
    if bytes.len() as u64 > MOST {
        return Err(too_large());
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "config.toml is not UTF-8 text: it is not read.".into())
}

fn too_large() -> String {
    format!(
        "config.toml holds more than {} KB, far more than settings: it is not read.",
        MOST / 1024
    )
}

/// What the file at `path` gives: the defaults when there is none, and why it gave nothing
/// otherwise.
pub fn load_from(path: &Path) -> Result<Config, String> {
    let Some(text) = read(path)? else {
        return Ok(Config::default());
    };
    Config::parse(&text).map_err(|error| unreadable(&text, error.message(), error.span()))
}

/// The file's config, read where it is called: off the main thread, at start.
pub fn load() -> Result<Config, String> {
    load_from(&path())
}

/// Sets `key` to `value` in the file at `path`, made with its folder when there is none: the
/// file's text after, or why nothing was written. The file's latest text is edited and read again
/// just before it is replaced (`fsio::update`), whole or not at all: what another program wrote
/// meanwhile is kept. A link is written through, and stays a link.
pub fn write(path: &Path, key: Key, value: &Value) -> Result<String, String> {
    let cannot = |error: io::Error| format!("config.toml cannot be written: {error}");
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let text = edit("", key, value)?;
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder).map_err(cannot)?;
            }
            match fsio::create(path, text.as_bytes()) {
                Ok(()) => return Ok(text),
                // Made meanwhile: it is edited as it is.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(cannot(error)),
            }
        }
        Err(error) => return Err(cannot(error)),
        Ok(_) => {}
    }
    if fsio::regular(path).map_err(cannot)?.len() > MOST {
        return Err(too_large());
    }
    let mut refused = None;
    let update = fsio::update(path, |text| {
        if text.len() as u64 > MOST {
            refused = Some(too_large());
            return None;
        }
        match edit(text, key, value) {
            Ok(after) => (after != text).then_some(after),
            Err(why) => {
                refused = Some(why);
                None
            }
        }
    })
    .map_err(cannot)?;
    if let Some(why) = refused {
        return Err(why);
    }
    match update {
        Update::Written { after, .. } => Ok(after),
        Update::Left(text) => Ok(text),
        Update::Busy => Err("config.toml kept changing as it was written: nothing was.".into()),
    }
}

/// [`write`] on the thread that writes the config, after the writes asked before it: two writes
/// asked close together are made one after the other, each on the text the one before left. The
/// receiver has its result.
pub fn write_later(
    path: PathBuf,
    key: Key,
    value: Value,
) -> futures::channel::oneshot::Receiver<Result<String, String>> {
    let (done, result) = futures::channel::oneshot::channel();
    later(move || {
        let _ = done.send(write(&path, key, &value));
    });
    result
}

/// Who signs what is written in the window from now on.
pub fn author(cx: &App) -> Author {
    let config = cx.try_global::<Config>();
    let (name, picture) = match config {
        Some(config) => config.signature(),
        None => Config::default().signature(),
    };
    Author {
        name,
        picture,
        origin: Origin::Window,
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` on the thread that writes the config, after the jobs asked for before it; here, if
/// that thread cannot be had.
fn later(job: impl FnOnce() + Send + 'static) {
    static WRITER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (jobs, queue) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("rature-config".into())
            .spawn(move || {
                for job in queue {
                    job();
                }
            })
            .ok()
            .map(|_| jobs)
    });
    let job: Job = Box::new(job);
    let left = match writer {
        Some(jobs) => jobs.send(job).err().map(|failed| failed.0),
        None => Some(job),
    };
    if let Some(job) = left {
        job();
    }
}

/// Puts the config read at start in place, its theme and its motion with it, and follows the
/// file from then on. A file that does not read gives the defaults, and the page says why.
pub fn start(loaded: Result<Config, String>, cx: &mut App) {
    let (config, problem) = match loaded {
        Ok(config) => {
            let problem = hidden::problem(&config.hidden);
            if let Some(why) = &problem {
                eprintln!("rature: {why}");
            }
            (config, problem.map(SharedString::from))
        }
        Err(why) => {
            eprintln!("rature: {}: {why}", path().display());
            (Config::default(), Some(SharedString::from(why)))
        }
    };
    // Every animation, the design system's and Rature's own, asks this flag. Set here, after the
    // design system's init, it is ours: the desktop's later readings leave it alone.
    if !config.motion {
        cx.set_reduce_motion(true);
    }
    show_theme(config.theme, cx);
    cx.set_global(config);
    cx.set_global(Problem(problem));
    follow(cx);
}

/// Uses `config` from now on, if it differs from the one in use: the theme cross-fades to its
/// colours, the motion follows it, and every window is drawn again.
pub fn set(config: Config, cx: &mut App) {
    let old = cx.try_global::<Config>().cloned();
    if old.as_ref() == Some(&config) {
        return;
    }
    if old.as_ref().is_none_or(|old| old.motion != config.motion) {
        // Back on, animations play again; the desktop's wish for reduced motion is read again
        // only at the next start (gpui-base gives the flag back to it never once taken).
        cx.set_reduce_motion(!config.motion);
    }
    if old.as_ref().is_none_or(|old| old.theme != config.theme) {
        show_theme(config.theme, cx);
    }
    cx.set_global(config);
    cx.refresh_windows();
}

/// What the file holds now put in use, or why it does not read said, the config in use kept: a
/// file caught half written by another program does not flash the defaults.
pub fn put(read: Result<Config, String>, cx: &mut App) {
    let problem = match read {
        Ok(config) => {
            let problem = hidden::problem(&config.hidden).map(SharedString::from);
            set(config, cx);
            problem
        }
        Err(why) => Some(SharedString::from(why)),
    };
    if cx.try_global::<Problem>().map(|p| &p.0) != Some(&problem) {
        cx.set_global(Problem(problem));
        cx.refresh_windows();
    }
}

/// [`put`] of a text the file held.
pub fn put_text(text: &str, cx: &mut App) {
    put(
        Config::parse(text).map_err(|error| unreadable(text, error.message(), error.span())),
        cx,
    );
}

/// The kit's appearance for `theme`, with the desktop source and the own look the application
/// gave the kit.
fn show_theme(theme: Theme, cx: &mut App) {
    let identity = identity(cx);
    let desktop = identity.desktops.first().map(|desktop| desktop.id());
    let own = identity.themes[0].id.clone();
    appearance::appear(theme.appearance(desktop, &own), cx);
}

/// Whether the file is followed: its folder watched.
struct Following(bool);

impl Global for Following {}

/// Reads the file again each time it changes, off the main thread, and puts what it gives in
/// place. Its folder is watched, so an editor's rename over it is seen; with no folder yet,
/// nothing is, until the settings make it (`follow` is asked again then).
pub fn follow(cx: &mut App) {
    if cx.try_global::<Following>().is_some_and(|f| f.0) {
        return;
    }
    cx.set_global(Following(true));
    let path = path();
    let (send, mut reads) = futures::channel::mpsc::unbounded::<Option<Result<Config, String>>>();
    cx.background_executor()
        .spawn(async move {
            let Ok((_watch, mut changes)) = watch::file(&path) else {
                let _ = send.unbounded_send(None);
                return;
            };
            while changes.next().await.is_some() {
                // The events of one write are read once.
                while changes.try_recv().is_ok() {}
                if send.unbounded_send(Some(load_from(&path))).is_err() {
                    return;
                }
            }
        })
        .detach();
    cx.spawn(async move |cx| {
        while let Some(read) = reads.next().await {
            cx.update(|cx| match read {
                Some(read) => put(read, cx),
                None => cx.set_global(Following(false)),
            });
        }
    })
    .detach();
}

/// Never the user's own from a test, which may ask who they are.
#[cfg(test)]
fn folder() -> PathBuf {
    let own = format!("rature-config-{}", std::process::id());
    let folder = TEST_FOLDER.with_borrow(Clone::clone);
    folder.unwrap_or_else(|| std::env::temp_dir().join(own))
}

#[cfg(not(test))]
fn folder() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("rature")
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_file_keeps_the_other_defaults() {
        let config: Config = toml::from_str("tree = \"right\"\nfont_size = 18\n").unwrap();
        assert!(config.tree == Side::Right);
        assert_eq!(config.font_size, 18.);
        assert_eq!(config.column, 760.);
        assert_eq!(config.font, "Geist");
    }

    #[test]
    fn a_text_size_written_by_hand_is_brought_within_the_settings_bounds() {
        assert_eq!(Config::parse("font_size = 1e30\n").unwrap().font_size, 48.);
        assert_eq!(Config::parse("font_size = inf\n").unwrap().font_size, 48.);
        assert_eq!(Config::parse("font_size = 4\n").unwrap().font_size, 8.);
        assert_eq!(Config::parse("font_size = 0\n").unwrap().font_size, 8.);
        assert_eq!(Config::parse("font_size = -4\n").unwrap().font_size, 8.);
        assert_eq!(Config::parse("font_size = -inf\n").unwrap().font_size, 8.);
        assert_eq!(Config::parse("font_size = nan\n").unwrap().font_size, 8.);
        assert_eq!(Config::parse("font_size = 15\n").unwrap().font_size, 15.);
    }

    #[test]
    fn widths_that_are_not_numbers_or_not_above_nothing_are_the_defaults() {
        let config = Config::parse("tree_width = nan\ncolumn = -inf\n").unwrap();
        assert_eq!((config.tree_width, config.column), (260., 760.));
        let config = Config::parse("tree_width = 0\ncolumn = inf\n").unwrap();
        assert_eq!((config.tree_width, config.column), (260., 760.));
        let config = Config::parse("tree_width = 90\ncolumn = 3000\n").unwrap();
        assert_eq!((config.tree_width, config.column), (90., 3000.));
    }

    #[test]
    fn the_fonts_can_be_overridden() {
        let config: Config = toml::from_str("font = \"Noto Sans\"\n").unwrap();
        assert_eq!(config.font, "Noto Sans");
        assert_eq!(config.code_font, "Geist Mono");
    }

    #[test]
    fn change_marks_are_off_unless_asked_for() {
        let config: Config = toml::from_str("").unwrap();
        assert!(!config.changes);
        let config: Config = toml::from_str("changes = true\n").unwrap();
        assert!(config.changes);
        assert_eq!(config.font_size, 16.);
    }

    #[test]
    fn motion_is_on_unless_turned_off() {
        assert!(Config::parse("").unwrap().motion);
        assert!(Config::default().motion);
        let config = Config::parse("motion = false\n").unwrap();
        assert!(!config.motion);
        assert_eq!(config.column, 760.);
        assert!(Config::parse("motion = true\n").unwrap().motion);
    }

    #[test]
    fn line_numbers_are_on_unless_turned_off() {
        assert!(Config::parse("").unwrap().line_numbers);
        assert!(Config::default().line_numbers);
        let config = Config::parse("line_numbers = false\n").unwrap();
        assert!(!config.line_numbers);
        assert!(config.motion);
        assert!(Config::parse("line_numbers = \"no\"\n").is_err());
    }

    #[test]
    fn the_hidden_names_are_the_defaults_unless_listed() {
        let default = Config::parse("").unwrap().hidden;
        assert_eq!(default, hidden::DEFAULT);
        let listed = |text: &str| Config::parse(text).unwrap().hidden;
        assert_eq!(listed("hidden = [\"*.log\"]\n"), ["*.log"]);
        assert!(listed("hidden = []\n").is_empty());
        // One that is no pattern is kept, for the settings to show it, and said.
        let config = Config::parse("hidden = [\"[a\", \".git\"]\n").unwrap();
        assert_eq!(config.hidden, ["[a", ".git"]);
        assert!(hidden::problem(&config.hidden).is_some());
        assert!(Config::parse("hidden = \".git\"\n").is_err());
    }

    #[test]
    fn a_list_changed_keeps_the_comments_of_the_entries_left() {
        let text = "hidden = [\n    \".git\",\n    # Too many.\n    \"*.log\",\n    \"dist\",\n]\n";
        let list = |entries: &[&str]| Value::List(entries.iter().map(|e| e.to_string()).collect());
        let after = edit(text, Key::Hidden, &list(&[".git", "*.log", "target"])).unwrap();
        assert!(after.contains("    # Too many.\n    \"*.log\""), "{after}");
        let hidden = Config::parse(&after).unwrap().hidden;
        assert_eq!(hidden, [".git", "*.log", "target"]);
        // Another order, or nothing left: written as asked.
        for entries in [&["dist", ".git"][..], &[]] {
            let after = edit(text, Key::Hidden, &list(entries)).unwrap();
            assert_eq!(Config::parse(&after).unwrap().hidden, entries, "{after}");
        }
    }

    #[test]
    fn a_canvas_has_a_grid_of_dots_unless_set() {
        assert_eq!(Config::parse("").unwrap().canvas_grid, Grid::Dots);
        for (text, grid) in [("lines", Grid::Lines), ("none", Grid::None)] {
            let config = Config::parse(&format!("canvas_grid = \"{text}\"\n")).unwrap();
            assert_eq!(config.canvas_grid, grid);
        }
        assert!(Config::parse("canvas_grid = \"squares\"\n").is_err());
    }

    #[test]
    fn a_canvas_is_outlined_clean_unless_drawn_by_hand() {
        assert_eq!(Config::parse("").unwrap().canvas_style, Style::Clean);
        let config = Config::parse("canvas_style = \"draw\"\n").unwrap();
        assert_eq!(config.canvas_style, Style::Draw);
        assert_eq!(config.canvas_grid, Grid::Dots);
        let config = Config::parse("canvas_style = \"clean\"\n").unwrap();
        assert_eq!(config.canvas_style, Style::Clean);
        assert!(Config::parse("canvas_style = \"sketch\"\n").is_err());
    }

    #[test]
    fn the_theme_follows_the_desktop_by_default() {
        assert_eq!(Config::default().theme, Theme::Desktop);
        assert_eq!(Config::parse("").unwrap().theme, Theme::Desktop);
        assert_eq!(
            Config::parse("font_size = 18\n").unwrap().theme,
            Theme::Desktop
        );
        // The desktop source the application offers first, Omarchy's, in the kit's own shade:
        // what the kit shows when nothing is chosen, so the start asks nothing of it.
        let followed = Config::default().theme.appearance(Some("omarchy"), "own");
        assert_eq!(followed.source, Source::Desktop("omarchy".into()));
        assert_eq!(followed.shade, Shade::default());
        // Without a desktop source, Rature's own look.
        let own = Theme::Desktop.appearance(None, "own");
        assert_eq!(own.source, Source::Theme("own".into()));
        // The two others are the kit's own look, in either shade.
        let dark = Config::parse("theme = \"dark\"\n").unwrap().theme;
        assert_eq!(
            dark.appearance(Some("omarchy"), "own"),
            Appearance {
                source: Source::Theme("own".into()),
                shade: Shade::Dark
            }
        );
        let light = Config::parse("theme = \"light\"\n").unwrap().theme;
        assert_eq!(light.appearance(Some("omarchy"), "own").shade, Shade::Light);
        assert!(Config::parse("theme = \"solarized\"\n").is_err());
    }

    /// A file of the user's own, with a comment above a key, one after a value, a key Rature does
    /// not know, and a table.
    const WRITTEN: &str = "# My reader.\n\
        theme = \"dark\"   # the evening one\n\
        \n\
        # Wider than the default.\n\
        column = 900\n\
        unknown = \"kept\"\n\
        font_size = 16 # read from afar\n\
        \n\
        [later]\n\
        flag = true\n";

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("rature-config-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What each key is set to in the tests: never its value in `WRITTEN`.
    fn other_value(key: Key) -> Value {
        match key {
            Key::Theme => Value::Text("light".into()),
            Key::Tree => Value::Text("right".into()),
            Key::TreeWidth => Value::Number(300.),
            Key::Column => Value::Number(1024.),
            Key::Font => Value::Text("Noto Sans".into()),
            Key::CodeFont => Value::Text("Fira Code".into()),
            Key::FontSize => Value::Number(18.5),
            Key::Changes => Value::Switch(true),
            Key::Motion => Value::Switch(false),
            Key::LineNumbers => Value::Switch(false),
            Key::Hidden => Value::List(vec![".git".into(), "*.log".into()]),
            Key::CanvasGrid => Value::Text("lines".into()),
            Key::CanvasStyle => Value::Text("draw".into()),
            Key::CommentName => Value::Text("Ada Lune".into()),
            Key::CommentPicture => Value::Text("00000000000000ab".into()),
        }
    }

    #[test]
    fn the_comments_are_signed_by_the_account_unless_named() {
        let named = |text: &str| Config::parse(text).unwrap().comment_name;
        assert_eq!(named(""), "");
        assert_eq!(named("comment_name = \" Ada  Lune \"\n"), "Ada Lune");
        assert_eq!(named("comment_name = \"Ada\\nLune\"\n"), "", "two lines");
        assert_eq!(
            named(&format!("comment_name = \"{}\"\n", "a".repeat(61))),
            ""
        );
        let default = Config::default();
        assert_eq!(default.shown(Key::CommentName), account::name());
        assert_eq!(default.shown(Key::CommentPicture), "none");
        let text = |text: &str| Ok(Value::Text(text.into()));
        assert_eq!(check(Key::CommentName, " Ada  Lune "), text("Ada Lune"));
        assert_eq!(check(Key::CommentName, &account::name()), text(""));
    }

    #[test]
    fn each_key_changed_writes_the_file_and_keeps_its_comments_and_unknown_keys() {
        let folder = Folder::new("each-key");
        let path = folder.0.join("config.toml");
        for key in Key::ALL {
            std::fs::write(&path, WRITTEN).unwrap();
            let value = other_value(key);
            let after = write(&path, key, &value).unwrap();
            let file = std::fs::read_to_string(&path).unwrap();
            assert_eq!(after, file, "{key:?}: what is said is what is written");
            for kept in [
                "# My reader.\n",
                "# Wider than the default.\n",
                "unknown = \"kept\"\n",
                "[later]\nflag = true\n",
            ] {
                assert!(file.contains(kept), "{key:?} lost {kept:?}:\n{file}");
            }
            // Read back, the key holds the value; the others theirs.
            let config = Config::parse(&file).unwrap();
            assert!(config.holds(key, &value), "{key:?}:\n{file}");
            let before = Config::parse(WRITTEN).unwrap();
            for other in Key::ALL.into_iter().filter(|other| *other != key) {
                assert_eq!(config.value(other), before.value(other), "{other:?}");
            }
            // In the file's order: the keys before it, then the table.
            let unknown = file.find("unknown").unwrap();
            let table = file.find("[later]").unwrap();
            let at = file.find(&format!("{} =", key.name())).unwrap();
            assert!(at < table, "{key:?} above the table:\n{file}");
            if matches!(key, Key::Theme | Key::Column | Key::FontSize) {
                // A key that was there stays in its place, with its own comment.
                let place = WRITTEN.find(&format!("{} =", key.name())).unwrap();
                assert_eq!(
                    at < unknown,
                    place < WRITTEN.find("unknown").unwrap(),
                    "{key:?}"
                );
            } else {
                assert!(at > unknown, "{key:?} added after the others:\n{file}");
            }
        }
        // The comment after a value stays after the new one.
        std::fs::write(&path, WRITTEN).unwrap();
        let file = write(&path, Key::Theme, &Value::Text("light".into())).unwrap();
        assert!(
            file.contains("theme = \"light\"   # the evening one\n"),
            "{file}"
        );
        let file = write(&path, Key::FontSize, &Value::Number(18.)).unwrap();
        assert!(file.contains("font_size = 18 # read from afar\n"), "{file}");
        // Only that line changed.
        let changed: Vec<(&str, &str)> = WRITTEN
            .lines()
            .zip(file.lines())
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(
            changed,
            [
                (
                    "theme = \"dark\"   # the evening one",
                    "theme = \"light\"   # the evening one"
                ),
                (
                    "font_size = 16 # read from afar",
                    "font_size = 18 # read from afar"
                ),
            ]
        );
    }

    #[test]
    fn a_file_not_there_is_made_with_its_folder() {
        let folder = Folder::new("made");
        let path = folder.0.join("rature/config.toml");
        let text = write(&path, Key::Tree, &Value::Text("right".into())).unwrap();
        assert_eq!(text, "tree = \"right\"\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert_eq!(load_from(&path).unwrap().tree, Side::Right);
    }

    #[test]
    fn a_value_refused_is_not_written() {
        let folder = Folder::new("refused");
        let path = folder.0.join("config.toml");
        std::fs::write(&path, WRITTEN).unwrap();
        let refused = [
            (Key::TreeWidth, "5000"),
            (Key::TreeWidth, "20"),
            (Key::Column, "wide"),
            (Key::Column, ""),
            (Key::FontSize, "nan"),
            (Key::FontSize, "inf"),
            (Key::FontSize, "-16"),
            // Chosen in a list, never typed.
            (Key::Font, "Comic Neue"),
            (Key::CanvasGrid, "dots"),
            (Key::CommentPicture, "00000000000000ab"),
            (Key::CommentName, " "),
            (Key::CommentName, "Ada\nLune"),
        ];
        for (key, typed) in refused {
            let why = check(key, typed).unwrap_err();
            assert!(!why.is_empty(), "{key:?} {typed:?}");
        }
        assert_eq!(
            check(Key::TreeWidth, "5000").unwrap_err(),
            "From 120 to 800 pixels."
        );
        assert_eq!(check(Key::FontSize, " 17.5 "), Ok(Value::Number(17.5)));
        // Nothing reached the file: what is refused is never asked to be written.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), WRITTEN);
        // A file that does not read as TOML is not edited, and says where it stops.
        let broken = "font_size = 16\ntree = \n";
        std::fs::write(&path, broken).unwrap();
        let why = write(&path, Key::Motion, &Value::Switch(false)).unwrap_err();
        assert!(why.contains("line 2"), "{why}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        // Nor a key Rature writes that the file holds as a table.
        std::fs::write(&path, "[font]\nname = \"x\"\n").unwrap();
        assert!(write(&path, Key::Font, &Value::Text("Geist".into())).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[font]\nname = \"x\"\n"
        );
    }

    #[test]
    fn hostile_files_are_neither_read_nor_written() {
        let folder = Folder::new("hostile");
        let path = folder.0.join("config.toml");
        // Far too large.
        let huge = format!("# {}\nfont_size = 18\n", "x".repeat(MOST as usize));
        std::fs::write(&path, &huge).unwrap();
        assert!(load_from(&path).unwrap_err().contains("KB"));
        assert!(write(&path, Key::Changes, &Value::Switch(true)).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), huge);
        // Not UTF-8.
        std::fs::write(&path, b"font = \"\xff\"\n").unwrap();
        assert!(load_from(&path).is_err());
        assert!(write(&path, Key::Changes, &Value::Switch(true)).is_err());
        // Not a file: a folder.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(load_from(&path).is_err());
        assert!(write(&path, Key::Changes, &Value::Switch(true)).is_err());
        std::fs::remove_dir(&path).unwrap();
        // A link to a file elsewhere: read and written through, the link left a link.
        let real = folder.0.join("dotfiles.toml");
        std::fs::write(&real, "column = 900\n").unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        assert_eq!(load_from(&path).unwrap().column, 900.);
        write(&path, Key::Column, &Value::Number(1000.)).unwrap();
        assert!(std::fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "column = 1000\n");
        // A link to nothing is not made into a file.
        std::fs::remove_file(&real).unwrap();
        assert!(write(&path, Key::Column, &Value::Number(900.)).is_err());
        assert!(!real.exists());
        // No file: the defaults, nothing said.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(load_from(&path), Ok(Config::default()));
    }

    #[test]
    fn two_writes_close_together_both_land_whole() {
        let folder = Folder::new("two-writes");
        let path = folder.0.join("config.toml");
        std::fs::write(&path, WRITTEN).unwrap();
        // Asked one right after the other, on the writer thread, as the page asks them.
        let first = write_later(path.clone(), Key::Column, Value::Number(1100.));
        let second = write_later(path.clone(), Key::Tree, Value::Text("right".into()));
        let third = write_later(path.clone(), Key::Column, Value::Number(1200.));
        let results: Vec<Result<String, String>> = [first, second, third]
            .into_iter()
            .map(|mut result| {
                let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
                loop {
                    if let Some(result) = result.try_recv().unwrap() {
                        return result;
                    }
                    assert!(std::time::Instant::now() < until, "written in time");
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            })
            .collect();
        assert!(results.iter().all(Result::is_ok));
        let file = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            results[2].as_ref().unwrap(),
            &file,
            "the last one is the file"
        );
        let config = Config::parse(&file).unwrap();
        assert_eq!((config.column, config.tree), (1200., Side::Right));
        assert!(file.contains("unknown = \"kept\"") && file.contains("# My reader."));
        // Nothing of a temporary file is left beside it.
        let names: Vec<String> = std::fs::read_dir(&folder.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["config.toml"]);
    }

    #[test]
    fn a_file_changed_by_hand_is_read_again() {
        let folder = Folder::new("by-hand");
        let path = folder.0.join("config.toml");
        std::fs::write(&path, "font_size = 16\n").unwrap();
        // What `follow` does off the main thread: the file's folder watched, the file read again
        // at each change.
        let (_watch, mut changes) = watch::file(&path).unwrap();
        let read_again = |changes: &mut futures::channel::mpsc::UnboundedReceiver<()>| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while std::time::Instant::now() < until {
                if changes.try_recv().is_ok() {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    while changes.try_recv().is_ok() {}
                    return Some(load_from(&path));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            None
        };
        std::fs::write(&path, "font_size = 21\ntheme = \"light\"\n").unwrap();
        let config = read_again(&mut changes).expect("seen").unwrap();
        assert_eq!((config.font_size, config.theme), (21., Theme::Light));
        // An editor's rename over it.
        let next = folder.0.join(".config.toml.swp");
        std::fs::write(&next, "changes = true\n").unwrap();
        std::fs::rename(&next, &path).unwrap();
        let config = read_again(&mut changes).expect("seen").unwrap();
        assert!(config.changes);
        assert_eq!(config.font_size, 16.);
        // Broken by hand: said, not taken for the defaults (`put` keeps the config in use).
        std::fs::write(&path, "font_size = \n").unwrap();
        assert!(read_again(&mut changes).expect("seen").is_err());
    }
}
