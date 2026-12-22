//! A Markdown file read as a presentation, free of GPUI, by Marp's conventions: a front matter with
//! `marp: true` makes it a deck, a ruler starts a slide, an HTML comment is a directive or a
//! speaker note (`docs/slides.md`). The text is the one source of truth: a [`Deck`] only says where
//! each thing is in it, and every change gives a new text where nothing else moved, so that what
//! Rature does not know stays as it was written, in its place.

use std::ops::Range;

use markdown::mdast::Node;
use similar::{Algorithm, DiffTag, capture_diff_slices};
use yaml_rust2::{Yaml, YamlLoader};

use crate::{document, nesting};

/// The comment that starts the right column: Marp has no columns, and shows it nowhere.
const COLUMN: &str = "rature: column";
/// The deck's font, a key of Rature's own: Marp ignores the keys it does not know.
pub const FONT: &str = "rature-font";
/// How wide an image beside a text stands when Rature puts it there, against the slide.
const BESIDE: &str = "bg right:42%";

/// Marp's directives for the whole deck, with those of Marp Core and Marp CLI.
const GLOBALS: [&str; 14] = [
    "marp",
    "theme",
    "style",
    "lang",
    "headingDivider",
    "size",
    "math",
    "title",
    "description",
    "author",
    "image",
    "keywords",
    "url",
    FONT,
];

/// Marp's directives for a slide and those after it, or for one slide with `_` before.
const LOCALS: [&str; 11] = [
    "paginate",
    "header",
    "footer",
    "class",
    "backgroundColor",
    "backgroundImage",
    "backgroundPosition",
    "backgroundRepeat",
    "backgroundSize",
    "color",
    "transition",
];

/// How a slide's fields are laid out: the slide's `class`. Marp shows them in one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Title,
    Text,
    Columns,
    ImageText,
    Image,
}

impl Layout {
    pub const ALL: [Self; 5] = [
        Self::Title,
        Self::Text,
        Self::Columns,
        Self::ImageText,
        Self::Image,
    ];

    /// The class it is stored as; a title and its text need none.
    pub fn class(self) -> Option<&'static str> {
        match self {
            Self::Title => Some("title"),
            Self::Text => None,
            Self::Columns => Some("two-columns"),
            Self::ImageText => Some("image-text"),
            Self::Image => Some("image"),
        }
    }

    fn of_class(class: &str) -> Option<Self> {
        class
            .split_whitespace()
            .find_map(|word| Self::ALL.into_iter().find(|l| l.class() == Some(word)))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "Title slide",
            Self::Text => "Title and text",
            Self::Columns => "Two columns",
            Self::ImageText => "Image and text",
            Self::Image => "Full-slide image",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Title => "A big title and a line under it",
            Self::Text => "A title, then text, lists, code",
            Self::Columns => "A title, left and right",
            Self::ImageText => "Text on the left, a picture on the right",
            Self::Image => "A picture edge to edge, a caption",
        }
    }

    /// Whether it has a place for an image.
    pub fn shows_image(self) -> bool {
        matches!(self, Self::ImageText | Self::Image)
    }

    /// The fields typed on the slide, in the order they are read.
    pub fn fields(self) -> &'static [Part] {
        match self {
            Self::Title | Self::Text | Self::ImageText => &[Part::Title, Part::Body],
            Self::Columns => &[Part::Title, Part::Body, Part::Right],
            Self::Image => &[Part::Title],
        }
    }
}

/// What is typed of a slide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// Its heading: a full-slide image's caption.
    Title,
    /// Its text: a title slide's line under the title, the left one of two columns.
    Body,
    /// The right one of two columns.
    Right,
    Notes,
}

/// Whether a slide shows its page number, and is counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Paginate {
    Shown,
    #[default]
    Hidden,
    /// Shown, not counted.
    Hold,
    /// Hidden, not counted.
    Skip,
}

impl Paginate {
    fn read(value: &str) -> Self {
        match value.to_lowercase().as_str() {
            "true" => Self::Shown,
            "hold" => Self::Hold,
            "skip" => Self::Skip,
            _ => Self::Hidden,
        }
    }

    pub fn shows(self) -> bool {
        matches!(self, Self::Shown | Self::Hold)
    }

    fn counts(self) -> bool {
        matches!(self, Self::Shown | Self::Hidden)
    }
}

/// The transition played when a slide is left for the next: Marp's `transition`.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    /// Its name as written: one of Marp's that Rature does not play is kept.
    pub name: String,
    pub seconds: f32,
}

/// How Rature plays a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Play {
    Cut,
    Fade,
    Slide,
}

impl Default for Transition {
    fn default() -> Self {
        Self::new("none", Self::SECONDS)
    }
}

impl Transition {
    /// Marp's own duration, when none is written.
    pub const SECONDS: f32 = 0.5;
    /// Longer than this, a slide would hold the talk.
    const LONGEST: f32 = 5.;

    pub fn new(name: &str, seconds: f32) -> Self {
        Self {
            name: name.to_string(),
            seconds,
        }
    }

    fn read(value: &str) -> Self {
        let mut words = value.split_whitespace();
        let name = words.next().unwrap_or("none");
        let seconds = words
            .next()
            .and_then(|word| match word.strip_suffix("ms") {
                Some(ms) => ms.parse::<f32>().ok().map(|ms| ms / 1000.),
                None => word.strip_suffix('s')?.parse().ok(),
            })
            .filter(|s| s.is_finite() && *s >= 0.)
            .unwrap_or(Self::SECONDS);
        Self::new(name, seconds.min(Self::LONGEST))
    }

    /// As it is written in the file.
    pub fn written(&self) -> String {
        match (self.seconds - Self::SECONDS).abs() < 0.001 || self.play() == Play::Cut {
            true => self.name.clone(),
            false => format!("{} {}s", self.name, self.seconds),
        }
    }

    /// One Rature does not know is played as a fade, as Marp replaces them all for a viewer who
    /// wants less motion.
    pub fn play(&self) -> Play {
        match self.name.as_str() {
            "none" | "false" | "" => Play::Cut,
            "slide" => Play::Slide,
            _ => Play::Fade,
        }
    }
}

/// How a slide looks, its directives and those it inherits read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub class: String,
    pub header: String,
    pub footer: String,
    pub color: Option<String>,
    pub background: Option<String>,
    pub paginate: Paginate,
    pub transition: Transition,
}

impl Look {
    fn set(&mut self, key: &str, value: &str) {
        let given = || Some(value.to_string()).filter(|v| !v.is_empty());
        match key {
            "class" => self.class = value.to_string(),
            "header" => self.header = value.to_string(),
            "footer" => self.footer = value.to_string(),
            "color" => self.color = given(),
            "backgroundColor" => self.background = given(),
            "paginate" => self.paginate = Paginate::read(value),
            "transition" => self.transition = Transition::read(value),
            // Marp's others are kept in the file, not drawn.
            _ => {}
        }
    }
}

/// Where a background image stands on its slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    /// The whole slide.
    Whole,
    /// The share of the slide's width it takes, on its left or its right.
    Left(f32),
    Right(f32),
}

/// A background image, Marp's `![bg …](file)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub url: String,
    pub side: Side,
    /// Shown whole (`contain`, `fit`), rather than filling its place.
    pub contain: bool,
    /// The image alone, and what goes with it when it is removed (its paragraph).
    image: Range<usize>,
    block: Range<usize>,
    alt: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Heading {
    node: Range<usize>,
    /// Its text; none when it is empty or underlined, and so written again whole.
    inner: Option<Range<usize>>,
    text: Range<usize>,
    level: u8,
}

#[derive(Clone, Debug, PartialEq)]
struct Comment {
    node: Range<usize>,
    inner: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    /// The ruler before it: empty for the first one, and for one a heading starts.
    rule: Range<usize>,
    /// All it holds, the blank lines around too.
    pub span: Range<usize>,
    title: Option<Heading>,
    /// Its text, in pieces around its comments and its background images; `true` for one that
    /// goes on in the paragraph of the piece before.
    body: Vec<(Range<usize>, bool)>,
    right: Vec<(Range<usize>, bool)>,
    column: Option<Range<usize>>,
    pub media: Vec<Media>,
    notes: Vec<Comment>,
    directives: Vec<Comment>,
    /// The `_` directives written on it, without their `_`.
    pub own: Vec<(String, String)>,
    /// Its `<style>` blocks, which style Marp's page: kept, never shown.
    styles: Vec<Range<usize>>,
    pub look: Look,
    /// Its page number, and how many the deck has.
    pub page: usize,
    pub pages: usize,
}

impl Slide {
    pub fn layout(&self) -> Layout {
        if let Some(layout) = Layout::of_class(&self.look.class) {
            return layout;
        }
        // A deck written for Marp: an image beside the text is what this layout stores.
        match self.media.iter().any(|m| m.side != Side::Whole) {
            true => Layout::ImageText,
            false => Layout::Text,
        }
    }

    /// The directive `key` written on this slide alone.
    pub fn own(&self, key: &str) -> Option<&str> {
        let found = self.own.iter().rev().find(|(k, _)| k == key);
        found.map(|(_, value)| value.as_str())
    }
}

/// What the deck's front matter, or a comment for the whole deck, says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub theme: String,
    pub font: String,
    /// `size: 4:3`; 16:9 otherwise.
    pub narrow: bool,
    /// The heading levels that start a slide (`headingDivider`).
    dividers: Vec<u8>,
    /// What the slides inherit from the front matter.
    pub look: Look,
}

/// A deck: its text, and where each slide and what it holds is in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Deck {
    pub text: String,
    /// The front matter between its two lines.
    front: Range<usize>,
    pub settings: Settings,
    pub slides: Vec<Slide>,
    /// The reference links' definitions, which every slide's text may use.
    pub definitions: String,
}

/// The front matter of `text`: what is between its two lines, and where the second one ends.
fn front_matter(text: &str) -> Option<(Range<usize>, usize)> {
    let first = text.split_inclusive('\n').next()?;
    if first.trim_end() != "---" || !first.ends_with('\n') {
        return None;
    }
    let mut at = first.len();
    for line in text[at..].split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((first.len()..at, at + 3));
        }
        at += line.len();
    }
    None
}

/// Whether `text` is a deck: its front matter says `marp: true`. A note without it is a note, its
/// rulers rulers.
pub fn is_deck(text: &str) -> bool {
    front_matter(text)
        .and_then(|(front, _)| pairs(&text[front]))
        .is_some_and(|pairs| pairs.iter().any(|(k, v)| k == "marp" && v == "true"))
}

/// The text of a new deck: a title slide to be typed.
pub fn blank() -> String {
    "---\nmarp: true\ntheme: graphite\npaginate: true\n---\n\n<!-- _class: title -->\n<!-- _paginate: false -->\n".into()
}

/// The YAML `text` as its keys and their values as text, read as Marp reads it: loosely, the value
/// of a known key being its line whatever it holds (`color: #fff`). None when it is no map.
fn pairs(text: &str) -> Option<Vec<(String, String)>> {
    let loose = loosen(text);
    if nesting::yaml_refused(&loose).is_some() {
        return None;
    }
    let docs = YamlLoader::load_from_str(&loose).ok()?;
    let Some(Yaml::Hash(map)) = docs.into_iter().next() else {
        return None;
    };
    Some(
        map.into_iter()
            .filter_map(|(key, value)| {
                let key = scalar(&key)?;
                // A list of levels is these alone, a level is those above it too.
                let value = match (&value, key.as_str()) {
                    (Yaml::Array(_), "headingDivider") => format!("[{}]", joined(&value)),
                    _ => joined(&value),
                };
                Some((key, value))
            })
            .collect(),
    )
}

fn scalar(value: &Yaml) -> Option<String> {
    match value {
        Yaml::String(s) | Yaml::Real(s) => Some(s.clone()),
        Yaml::Integer(n) => Some(n.to_string()),
        Yaml::Boolean(b) => Some(b.to_string()),
        Yaml::Null => Some(String::new()),
        _ => None,
    }
}

/// A value as text, a list's items beside each other: a `class` may be one.
fn joined(value: &Yaml) -> String {
    match value {
        Yaml::Array(items) => {
            let items: Vec<String> = items.iter().filter_map(scalar).collect();
            items.join(" ")
        }
        other => scalar(other).unwrap_or_default(),
    }
}

/// The key a line of YAML sets, at the line's start, and where its value starts.
fn key_of(line: &str) -> Option<(&str, usize)> {
    let colon = line.find(':')?;
    let key = line[..colon].trim_end();
    let bare = ['"', '\'']
        .into_iter()
        .find_map(|q| key.strip_prefix(q)?.strip_suffix(q))
        .unwrap_or(key);
    let known = !bare.is_empty()
        && bare
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    known.then_some((bare, colon + 1))
}

fn is_global(key: &str) -> bool {
    GLOBALS.contains(&key)
}

fn is_local(key: &str) -> bool {
    LOCALS.contains(&key)
}

/// Marp's `looseYAML`: the value of a known key is quoted, unless it starts as YAML's own.
fn loosen(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for line in text.lines() {
        let loose = key_of(line).and_then(|(key, at)| {
            let bare = key.strip_prefix('_').unwrap_or(key);
            let value = line[at..].trim();
            let special = value.starts_with(['[', '"', '\'', '{', '|', '>', '~', '&', '*']);
            ((is_global(key) || is_local(bare)) && !value.is_empty() && !special).then(|| {
                let quoted = value.replace('"', "\\\"");
                format!("{} \"{quoted}\"", &line[..at])
            })
        });
        out.push_str(loose.as_deref().unwrap_or(line));
        out.push('\n');
    }
    out
}

/// What a comment says.
enum Said {
    Directives(Vec<(String, String)>),
    Column,
    /// For another program: Prettier, a linter.
    Magic,
    Note,
}

fn said(inner: &str) -> Said {
    let text = inner.trim();
    if text == COLUMN {
        return Said::Column;
    }
    let magic = ["prettier-ignore", "markdownlint-", "lint "];
    if !text.contains('\n') && magic.iter().any(|m| text.starts_with(m)) {
        return Said::Magic;
    }
    // A note such as `Remember: smile` is a map too: only Marp's own keys make a directive.
    match pairs(text) {
        Some(pairs)
            if pairs.iter().any(|(key, _)| {
                is_global(key) || is_local(key.strip_prefix('_').unwrap_or(key))
            }) =>
        {
            Said::Directives(pairs)
        }
        _ => Said::Note,
    }
}

/// The comments of `html`, which starts at `at` in the text.
fn comments(html: &str, at: usize) -> Vec<Comment> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(open) = html[from..].find("<!--").map(|i| i + from) {
        let Some(close) = html[open + 4..].find("-->").map(|i| i + open + 4) else {
            break;
        };
        let raw = &html[open + 4..close];
        let inner = raw.trim_matches('-').trim();
        let start = match inner.is_empty() {
            true => open + 4,
            false => open + 4 + raw.find(inner).unwrap_or(0),
        };
        found.push(Comment {
            node: at + open..at + close + 3,
            inner: at + start..at + start + inner.len(),
        });
        from = close + 3;
    }
    found
}

fn range(node: &Node) -> Range<usize> {
    node.position()
        .map_or(0..0, |p| p.start.offset..p.end.offset)
}

/// What Marp's `![bg …]` says, when the image is a background.
fn background(alt: &str) -> Option<(Side, bool)> {
    let words: Vec<&str> = alt.split_whitespace().collect();
    if !words.contains(&"bg") {
        return None;
    }
    let share = |size: Option<&str>| {
        size.and_then(|s| s.strip_suffix('%')?.parse::<f32>().ok())
            .map_or(0.5, |percent| (percent / 100.).clamp(0.05, 0.95))
    };
    let mut side = Side::Whole;
    let mut contain = false;
    for word in words {
        let (name, size) = match word.split_once(':') {
            Some((name, size)) => (name, Some(size)),
            None => (word, None),
        };
        match name {
            "left" => side = Side::Left(share(size)),
            "right" => side = Side::Right(share(size)),
            "contain" | "fit" => contain = true,
            _ => {}
        }
    }
    Some((side, contain))
}

/// `alt` without what makes the image a background: the words left describe it.
fn described(alt: &str) -> String {
    let ours = |word: &&str| {
        let name = word.split(':').next().unwrap_or_default();
        !["bg", "left", "right", "contain", "fit", "cover", "auto"].contains(&name)
    };
    alt.split_whitespace()
        .filter(ours)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The levels `headingDivider` names: a number is that level and those above it.
fn dividers(value: &str) -> Vec<u8> {
    let level = |word: &str| {
        let level = word.trim().parse::<u8>().ok();
        level.filter(|level| (1..=6).contains(level))
    };
    match value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        Some(list) => list.split_whitespace().filter_map(level).collect(),
        None => level(value).map_or_else(Vec::new, |level| (1..=level).collect()),
    }
}

impl Settings {
    /// A setting for the whole deck, wherever it is written.
    fn set(&mut self, key: &str, value: &str) {
        match key {
            "theme" => self.theme = value.to_string(),
            FONT => self.font = value.to_string(),
            "size" => self.narrow = value == "4:3",
            "headingDivider" => self.dividers = dividers(value),
            _ => {}
        }
    }
}

impl Deck {
    /// Reads `text`, a deck or not: a text without front matter is one slide at least.
    pub fn read(text: String) -> Self {
        let tree = document::tree(&text);
        let nodes = tree.root.children().map(Vec::as_slice).unwrap_or_default();
        let (front, begins) = front_matter(&text).unwrap_or((0..0, 0));
        let mut settings = Settings::default();
        let head = pairs(&text[front.clone()]).unwrap_or_default();
        for (key, value) in &head {
            settings.set(key, value);
        }
        // A setting for the whole deck counts wherever it is written, the last one winning.
        for node in nodes {
            for comment in comments_in(&text, node) {
                if let Said::Directives(pairs) = said(&text[comment.inner]) {
                    for (key, value) in &pairs {
                        settings.set(key, value);
                    }
                }
            }
        }
        for (key, value) in &head {
            settings.look.set(key, value);
        }

        let mut slides = Vec::new();
        let mut open = Reading::new(begins..begins, begins);
        let mut anything = false;
        let mut definitions = String::new();
        for node in nodes {
            let at = range(node);
            match node {
                Node::Yaml(_) | Node::Toml(_) => continue,
                Node::ThematicBreak(_) => {
                    let next = Reading::new(at.clone(), at.end);
                    slides.push(std::mem::replace(&mut open, next).end(at.start));
                    anything = true;
                    continue;
                }
                Node::Heading(heading)
                    if anything && settings.dividers.contains(&heading.depth) =>
                {
                    let next = Reading::new(at.start..at.start, at.start);
                    slides.push(std::mem::replace(&mut open, next).end(at.start));
                }
                Node::Definition(_) => {
                    definitions.push_str(&text[at.clone()]);
                    definitions.push('\n');
                }
                _ => {}
            }
            open.take(&text, node);
            anything |= !is_comment(&text, node) && !is_style(&text, node);
        }
        slides.push(open.end(text.len()));

        // Each slide's look: what the deck gives, what the slides before it left, its own.
        let mut flowing = settings.look.clone();
        let mut spot: Vec<(String, String)> = head
            .iter()
            .filter_map(|(k, v)| Some((k.strip_prefix('_')?.to_string(), v.clone())))
            .collect();
        let mut page = 0;
        for slide in &mut slides {
            for comment in &slide.directives {
                let Said::Directives(pairs) = said(&text[comment.inner.clone()]) else {
                    continue;
                };
                for (key, value) in pairs {
                    match key.strip_prefix('_') {
                        Some(key) => slide.own.push((key.to_string(), value)),
                        None => flowing.set(&key, &value),
                    }
                }
            }
            slide.look = flowing.clone();
            for (key, value) in spot.drain(..).chain(slide.own.iter().cloned()) {
                slide.look.set(&key, &value);
            }
            page += usize::from(slide.look.paginate.counts());
            slide.page = page.max(1);
        }
        let pages = page.max(1);
        for slide in &mut slides {
            slide.pages = pages;
        }
        let mut deck = Self {
            text,
            front,
            settings,
            slides,
            definitions,
        };
        deck.find_titles();
        deck
    }

    /// Which heading is each slide's title: the first thing of its text. A layout of Rature's has
    /// its own as a level 1, so that a column starting with a headline keeps it.
    fn find_titles(&mut self) {
        for slide in &mut self.slides {
            let deepest = match slide.layout() {
                Layout::Title | Layout::Text | Layout::Image => 6,
                _ if Layout::of_class(&slide.look.class).is_none() => 6,
                _ => 1,
            };
            let Some(title) = &slide.title else {
                continue;
            };
            let first = slide.body.first().map(|(piece, _)| piece.start);
            let is_first = first.is_none_or(|first| title.node.start < first);
            if title.level > deepest || !is_first {
                // Back among the text, where it was written.
                let node = title.node.clone();
                slide.title = None;
                let ix = slide.body.partition_point(|(p, _)| p.start < node.start);
                slide.body.insert(ix, (node, false));
            }
        }
    }

    fn eol(&self) -> &'static str {
        match self.text.contains("\r\n") {
            true => "\r\n",
            false => "\n",
        }
    }

    /// What is written of the slide `ix`, without the blank lines around.
    pub fn source(&self, ix: usize) -> &str {
        self.text[self.slides[ix].span.clone()].trim()
    }

    /// The slide `ix` as its Markdown alone: its directives, which have their controls, and its
    /// notes, which have their field, left out.
    pub fn content(&self, ix: usize) -> String {
        let slide = &self.slides[ix];
        let mut parts: Vec<(usize, String)> = Vec::new();
        if let Some(title) = &slide.title {
            parts.push((title.node.start, self.text[title.node.clone()].to_string()));
        }
        for media in &slide.media {
            parts.push((
                media.image.start,
                self.text[media.image.clone()].to_string(),
            ));
        }
        for (piece, _) in slide.body.iter().chain(&slide.right) {
            parts.push((piece.start, self.text[piece.clone()].trim_end().to_string()));
        }
        if let Some(column) = &slide.column {
            parts.push((column.start, self.text[column.clone()].to_string()));
        }
        parts.sort_by_key(|(at, _)| *at);
        let parts: Vec<String> = parts.into_iter().map(|(_, text)| text).collect();
        parts.join("\n\n").replace("\r\n", "\n")
    }

    /// The field `part` of the slide `ix`, as it is typed.
    pub fn field(&self, ix: usize, part: Part) -> String {
        self.mapped(ix, part).text
    }

    fn mapped(&self, ix: usize, part: Part) -> Mapped {
        let slide = &self.slides[ix];
        let mut mapped = Mapped::default();
        match part {
            Part::Title => {
                if let Some(title) = &slide.title {
                    mapped.push(&self.text, title.text.clone(), "");
                }
            }
            Part::Body | Part::Right => {
                let pieces = match part {
                    Part::Right => &slide.right,
                    _ => &slide.body,
                };
                for (piece, goes_on) in pieces {
                    let end = piece.start + self.text[piece.clone()].trim_end().len();
                    let between = if *goes_on { "" } else { "\n\n" };
                    mapped.push(&self.text, piece.start..end, between);
                }
            }
            Part::Notes => {
                for note in &slide.notes {
                    mapped.push(&self.text, note.inner.clone(), "\n\n");
                }
            }
        }
        mapped
    }

    /// The deck's text with `value` typed in the field `part` of the slide `ix`. What would start
    /// a slide, open a comment or swallow what follows (a ruler, `<!--`, a fence left open) is
    /// written so that it does not. None when the other slides could not be kept as they are.
    pub fn typed(&self, ix: usize, part: Part, value: &str) -> Option<String> {
        let value = value.trim_end().trim_start_matches('\n');
        let value = match part {
            Part::Title => value.split_whitespace().collect::<Vec<_>>().join(" "),
            Part::Notes => note_written(value),
            _ => value.to_string(),
        };
        if self.field(ix, part) == value {
            return Some(self.text.clone());
        }
        let tame = tamed(&value, !self.settings.dividers.is_empty());
        [value, tame]
            .into_iter()
            .map(|value| self.put(ix, part, &value))
            .find(|text| self.keeps_the_rest(ix, part, text))
    }

    /// Whether `text`, this deck with the field `part` of the slide `ix` typed, has every other
    /// slide and every other field as it was.
    fn keeps_the_rest(&self, ix: usize, part: Part, text: &str) -> bool {
        let now = Self::read(text.to_string());
        if now.slides.len() != self.slides.len()
            || now.text[now.front.clone()] != self.text[self.front.clone()]
        {
            return false;
        }
        let same = |other: usize| other == ix || now.source(other) == self.source(other);
        let (was, is) = (&self.slides[ix], &now.slides[ix]);
        (0..self.slides.len()).all(same)
            && was.own == is.own
            && was.look == is.look
            && was.styles.len() == is.styles.len()
            && was.media.len() <= is.media.len()
            && was.column.is_some() <= is.column.is_some()
            && (part == Part::Notes || self.field(ix, Part::Notes) == now.field(ix, Part::Notes))
    }

    fn put(&self, ix: usize, part: Part, value: &str) -> String {
        let slide = &self.slides[ix];
        let mapped = self.mapped(ix, part);
        if part == Part::Title {
            return self.put_title(slide, value);
        }
        if mapped.text.is_empty() {
            let mut edit = Edit::of(self);
            if value.is_empty() {
                return self.text.clone();
            }
            match part {
                Part::Notes => match slide.notes.first() {
                    // An empty comment waits for them.
                    Some(note) => edit.replace(note.node.clone(), &commented(value)),
                    None => edit.block(self.end_of(slide), &commented(value)),
                },
                Part::Right => match &slide.column {
                    Some(column) => edit.block(column.end, value),
                    None => {
                        let both = format!("<!-- {COLUMN} -->\n\n{value}");
                        edit.block(self.content_end(slide), &both);
                    }
                },
                _ => edit.block(self.body_place(slide), value),
            }
            return edit.done();
        }
        if value.is_empty() {
            let mut edit = Edit::of(self);
            match part {
                Part::Notes => slide.notes.iter().for_each(|n| edit.remove(n.node.clone())),
                Part::Right => slide.right.iter().for_each(|(p, _)| edit.remove(p.clone())),
                _ => slide.body.iter().for_each(|(p, _)| edit.remove(p.clone())),
            }
            return edit.done();
        }
        mapped.replaced(&self.text, value, self.eol())
    }

    fn put_title(&self, slide: &Slide, value: &str) -> String {
        let mut edit = Edit::of(self);
        // A `#` at its end would be read as the heading's own.
        let value = match value.trim_end_matches('#') {
            rest if rest.len() < value.len() && (rest.is_empty() || rest.ends_with(' ')) => {
                format!("{rest}\\{}", &value[rest.len()..])
            }
            _ => value.to_string(),
        };
        match &slide.title {
            Some(title) if value.is_empty() => edit.remove(title.node.clone()),
            Some(Heading {
                inner: Some(inner), ..
            }) => edit.replace(inner.clone(), &value),
            Some(title) => {
                let marks = "#".repeat(usize::from(title.level));
                edit.replace(title.node.clone(), &format!("{marks} {value}"));
            }
            None if value.is_empty() => {}
            None => {
                let first = slide.body.first().map(|(piece, _)| piece.start);
                let column = slide.column.as_ref().map(|c| c.start);
                let at = first
                    .into_iter()
                    .chain(column)
                    .min()
                    .unwrap_or_else(|| self.content_end(slide));
                edit.block(at, &format!("# {value}"));
            }
        }
        edit.done()
    }

    /// Where the slide's text ends, before the notes that follow it.
    fn content_end(&self, slide: &Slide) -> usize {
        let title = slide.title.iter().map(|t| t.node.end);
        let texts = slide.body.iter().chain(&slide.right).map(|(p, _)| p.end);
        let media = slide.media.iter().map(|m| m.block.end);
        let directives = slide.directives.iter().map(|c| c.node.end);
        title
            .chain(texts)
            .chain(media)
            .chain(directives)
            .chain(slide.column.iter().map(|c| c.end))
            .max()
            .unwrap_or(slide.span.start)
    }

    /// Where a text is put when the slide has none: under its title, before its right column.
    fn body_place(&self, slide: &Slide) -> usize {
        match (&slide.title, &slide.column) {
            (Some(title), _) => title.node.end,
            (None, Some(column)) => column.start,
            (None, None) => self.content_end(slide),
        }
    }

    /// The end of what is written on the slide.
    fn end_of(&self, slide: &Slide) -> usize {
        slide.span.start + self.text[slide.span.clone()].trim_end().len()
    }

    /// The deck's text with the setting `key` of the whole deck: where it is written last, else in
    /// the front matter. None removes it.
    pub fn set(&self, key: &str, value: Option<&str>) -> String {
        let comments = self.slides.iter().flat_map(|slide| &slide.directives);
        let place = comments
            .filter(|_| is_global(key))
            .map(|comment| comment.inner.clone())
            .rfind(|inner| line_of(&self.text, inner.clone(), key).is_some())
            .unwrap_or(self.front.clone());
        let mut edit = Edit::of(self);
        match (line_of(&self.text, place.clone(), key), value) {
            (Some(line), Some(value)) => {
                edit.replace(line, &format!("{key}: {}", yaml_written(value)))
            }
            (Some(line), None) => edit.remove_line(line),
            (None, Some(value)) => {
                let line = format!("{key}: {}{}", yaml_written(value), self.eol());
                edit.insert(self.front.end, &line);
            }
            (None, None) => {}
        }
        edit.done()
    }

    /// The deck's text with the directive `key` of the slide `ix` alone, written `_key`. None gives
    /// the slide back what the deck says.
    pub fn set_own(&self, ix: usize, key: &str, value: Option<&str>) -> String {
        let slide = &self.slides[ix];
        let key = format!("_{key}");
        let mut edit = Edit::of(self);
        let mut written = false;
        for comment in slide.directives.iter().rev() {
            let Some(line) = line_of(&self.text, comment.inner.clone(), &key) else {
                continue;
            };
            match value {
                Some(value) if !written => {
                    edit.replace(line, &format!("{key}: {}", yaml_written(value)));
                    written = true;
                }
                // The comment held nothing else.
                _ if self.text[comment.inner.clone()].trim() == self.text[line.clone()].trim() => {
                    edit.remove_comment(comment.node.clone());
                }
                _ => edit.remove_line(line),
            }
        }
        if let (Some(value), false) = (value, written) {
            let comment = format!("<!-- {key}: {} -->", yaml_written(value));
            // Among those at the top of the slide, one under the other.
            let content = slide
                .title
                .iter()
                .map(|t| t.node.start)
                .chain(slide.body.iter().map(|(p, _)| p.start))
                .chain(slide.media.iter().map(|m| m.block.start))
                .chain(slide.notes.iter().map(|n| n.node.start))
                .chain(slide.column.iter().map(|c| c.start))
                .min();
            let last = slide
                .directives
                .iter()
                .rfind(|c| content.is_none_or(|content| c.node.end <= content));
            match last {
                Some(last) => edit.insert(last.node.end, &format!("{}{comment}", self.eol())),
                None => edit.block(content.unwrap_or(slide.span.start), &comment),
            }
        }
        edit.done()
    }

    /// The deck's text with the slide `ix` in `layout`. Nothing typed is lost: a right column goes
    /// under the left one, and an image with no place of its own any more stands in the text.
    pub fn set_layout(&self, ix: usize, layout: Layout) -> String {
        let was = self.slides[ix].layout();
        let kept = self.slides[ix]
            .own("class")
            .unwrap_or_default()
            .split_whitespace()
            .filter(|word| Layout::of_class(word).is_none());
        let classes: Vec<&str> = kept.chain(layout.class()).collect();
        let classes = classes.join(" ");
        let value = Some(classes.as_str()).filter(|c| !c.is_empty());
        let mut deck = Self::read(self.set_own(ix, "class", value));

        let slide = &deck.slides[ix];
        let mut edit = Edit::of(&deck);
        match (&slide.column, layout) {
            (Some(column), layout) if layout != Layout::Columns => edit.remove(column.clone()),
            (None, Layout::Columns) => {
                edit.block(deck.content_end(slide), &format!("<!-- {COLUMN} -->"))
            }
            _ => {}
        }
        let text = edit.done();
        deck = Self::read(text);

        let slide = &deck.slides[ix];
        let mut edit = Edit::of(&deck);
        if layout.shows_image() {
            let alt = |alt: &str| {
                let marks = if layout == Layout::Image {
                    "bg"
                } else {
                    BESIDE
                };
                format!("{marks} {}", described(alt)).trim_end().to_string()
            };
            match slide.media.first() {
                // Marp's own `left` and `right` are kept where they mean the same.
                Some(media) if (media.side == Side::Whole) == (layout == Layout::Image) => {}
                Some(media) => {
                    edit.replace(media.image.clone(), &image(&alt(&media.alt), &media.url))
                }
                None => {
                    if let Some((node, words, url)) = deck.lone_image(slide) {
                        edit.replace(node, &image(&alt(&words), &url));
                    }
                }
            }
        } else if was.shows_image() {
            for media in &slide.media {
                edit.replace(
                    media.image.clone(),
                    &image(&described(&media.alt), &media.url),
                );
            }
        }
        deck = Self::read(edit.done());

        // A title slide shows no number unless asked; the others as the deck says.
        let slide = &deck.slides[ix];
        match (layout, slide.own("paginate")) {
            (Layout::Title, None) if deck.settings.look.paginate.shows() => {
                deck.set_own(ix, "paginate", Some("false"))
            }
            (other, Some("false")) if other != Layout::Title && was == Layout::Title => {
                deck.set_own(ix, "paginate", None)
            }
            _ => deck.text,
        }
    }

    /// An image alone in its paragraph, in the slide's text: where it is, its words and its file.
    fn lone_image(&self, slide: &Slide) -> Option<(Range<usize>, String, String)> {
        slide.body.iter().find_map(|(piece, _)| {
            let tree = document::tree(&self.text[piece.clone()]);
            let [Node::Paragraph(paragraph)] = tree.root.children()?.as_slice() else {
                return None;
            };
            let [Node::Image(image)] = paragraph.children.as_slice() else {
                return None;
            };
            Some((piece.clone(), image.alt.clone(), image.url.clone()))
        })
    }

    /// The deck's text with the file `url` as the slide's image, in the place its layout has for
    /// one: a slide without is laid out as an image and its text. None removes the image.
    pub fn set_media(&self, ix: usize, url: Option<&str>) -> String {
        let slide = &self.slides[ix];
        let mut edit = Edit::of(self);
        match (slide.media.first(), url) {
            (Some(media), Some(url)) => edit.replace(media.image.clone(), &image(&media.alt, url)),
            (Some(media), None) => edit.remove(media.block.clone()),
            (None, None) => {}
            (None, Some(url)) if slide.layout().shows_image() => {
                let whole = slide.layout() == Layout::Image;
                let alt = if whole { "bg" } else { BESIDE };
                let at = match (&slide.title, whole) {
                    // Under a caption it would be read after it: Marp does not mind.
                    (Some(title), true) => title.node.start,
                    _ => self.content_end(slide),
                };
                edit.block(at, &image(alt, url));
            }
            (None, Some(url)) => {
                let laid = Self::read(self.set_layout(ix, Layout::ImageText));
                // An image of the text may have taken the place: it is the one replaced.
                return laid.set_media(ix, Some(url));
            }
        }
        edit.done()
    }

    /// Whether the slide written `core` starts by itself, without a ruler (`headingDivider`).
    fn starts_alone(&self, core: &str) -> bool {
        let level = core.bytes().take_while(|b| *b == b'#').count() as u8;
        self.settings.dividers.contains(&level)
            && core[usize::from(level)..].starts_with([' ', '\t'])
    }

    /// The deck's text with a slide written `core` after the slide `ix`.
    fn insert_after(&self, ix: usize, core: &str) -> String {
        let eol = self.eol();
        let slide = &self.slides[ix];
        let rule = match self.starts_alone(core) {
            true => String::new(),
            false => format!("---{eol}{eol}"),
        };
        let at = self.end_of(slide).max(slide.span.start);
        let last = ix + 1 == self.slides.len();
        let mut out = self.text[..at].to_string();
        out.push_str(&eol.repeat(if out.is_empty() { 0 } else { 2 }));
        out.push_str(&rule);
        out.push_str(core);
        match last {
            true => {
                if !out.ends_with('\n') {
                    out.push_str(eol);
                }
            }
            false => {
                // What stood between this slide and the next one stands before the next one.
                while out.ends_with(['\n', '\r']) {
                    out.pop();
                }
                out.push_str(&eol.repeat(2));
                out.push_str(self.text[at..].trim_start_matches(['\n', '\r', ' ', '\t']));
            }
        }
        out
    }

    /// The deck's text with an empty slide in `layout` after the slide `ix`.
    pub fn add(&self, ix: usize, layout: Layout) -> String {
        let eol = self.eol();
        let mut core: Vec<String> = layout
            .class()
            .map(|class| format!("<!-- _class: {class} -->"))
            .into_iter()
            .collect();
        if layout == Layout::Title && self.settings.look.paginate.shows() {
            core.push("<!-- _paginate: false -->".into());
        }
        if layout == Layout::Columns {
            core.push(format!("{eol}<!-- {COLUMN} -->"));
        }
        self.insert_after(ix, &core.join(eol))
    }

    pub fn duplicate(&self, ix: usize) -> String {
        self.insert_after(ix, self.source(ix))
    }

    /// The deck's text without the slide `ix`; the last one left stays.
    pub fn delete(&self, ix: usize) -> String {
        if self.slides.len() < 2 {
            return self.text.clone();
        }
        let slide = &self.slides[ix];
        match self.slides.get(ix + 1) {
            Some(next) => {
                // One its heading starts keeps the blank lines before it.
                let written = &self.text[slide.span.clone()];
                let start = match next.rule.is_empty() {
                    true => slide.span.start + written.len() - written.trim_start().len(),
                    false => slide.span.start,
                };
                format!("{}{}", &self.text[..start], &self.text[next.span.start..])
            }
            None => {
                let before = self.text[..slide.rule.start].trim_end();
                format!("{before}{}", self.eol())
            }
        }
    }

    /// The deck's text with the slide `from` at the place `to`: what is written of each slide
    /// moves, the rulers and the blank lines between them stay.
    pub fn move_slide(&self, from: usize, to: usize) -> String {
        let mut order: Vec<usize> = (0..self.slides.len()).collect();
        let moved = order.remove(from);
        order.insert(to.min(order.len()), moved);
        let eol = self.eol();
        let mut out = self.text[..self.slides[0].span.start].to_string();
        for (place, which) in order.into_iter().enumerate() {
            let slot = &self.slides[place];
            let core = self.source(which);
            let written = &self.text[slot.span.clone()];
            let lead = &written[..written.len() - written.trim_start().len()];
            let trail = &written[lead.len() + written.trim().len()..];
            if place > 0 {
                let rule = &self.text[slot.rule.clone()];
                // A slide its heading started, now without it, needs a ruler; the other way, the
                // ruler written stays, as the maintainer of the file put it.
                match rule.is_empty() && !self.starts_alone(core) {
                    true => out.push_str(&format!("---{eol}{eol}")),
                    false => out.push_str(rule),
                }
            }
            let newlines = |s: &str| s.matches('\n').count();
            out.push_str(lead);
            if place > 0 && !slot.rule.is_empty() && newlines(lead) == 0 {
                out.push_str(&eol.repeat(2));
            }
            out.push_str(core);
            out.push_str(trail);
            if place + 1 < self.slides.len() && newlines(trail) < 2 && !core.is_empty() {
                out.push_str(&eol.repeat(2 - newlines(trail)));
            }
        }
        out
    }
}

/// `mine` and `theirs`, two changes of the deck `base`, together: slide by slide, each taken from
/// who changed it. None when both changed the same slide, or when either changed how many there
/// are.
pub fn merged(base: &str, mine: &str, theirs: &str) -> Option<String> {
    if mine == base || mine == theirs {
        return Some(theirs.to_string());
    }
    if theirs == base {
        return Some(mine.to_string());
    }
    let [base, mine, theirs] = [base, mine, theirs].map(|text| Deck::read(text.to_string()));
    let count = base.slides.len();
    if mine.slides.len() != count || theirs.slides.len() != count {
        return None;
    }
    let pick = |base: &str, mine: &str, theirs: &str| -> Option<Option<String>> {
        if mine == base || mine == theirs {
            return Some(None);
        }
        (theirs == base).then(|| Some(mine.to_string()))
    };
    let mut edit = Edit::of(&theirs);
    let head = |deck: &Deck| deck.text[deck.front.clone()].to_string();
    if let Some(front) = pick(&head(&base), &head(&mine), &head(&theirs))? {
        edit.replace(theirs.front.clone(), &front);
    }
    for ix in 0..count {
        let Some(core) = pick(base.source(ix), mine.source(ix), theirs.source(ix))? else {
            continue;
        };
        let slide = &theirs.slides[ix];
        let written = &theirs.text[slide.span.clone()];
        let start = slide.span.start + written.len() - written.trim_start().len();
        match written.trim().is_empty() {
            true => edit.block(slide.span.start, &core),
            false => edit.replace(start..start + written.trim().len(), &core),
        }
    }
    let text = edit.done();
    (Deck::read(text.clone()).slides.len() == count).then_some(text)
}

/// The comments a top-level node is, or holds among its text.
fn comments_in(text: &str, node: &Node) -> Vec<Comment> {
    if let Node::Html(_) = node {
        let at = range(node);
        let html = &text[at.clone()];
        return match html.trim_start().starts_with("<!--") {
            true => comments(html, at.start),
            false => Vec::new(),
        };
    }
    if !matches!(node, Node::Paragraph(_) | Node::Heading(_)) {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut left: Vec<&Node> = node.children().into_iter().flatten().rev().collect();
    while let Some(node) = left.pop() {
        if let Node::Html(_) = node {
            let at = range(node);
            found.extend(comments(&text[at.clone()], at.start));
        }
        left.extend(node.children().into_iter().flatten().rev());
    }
    found
}

fn is_comment(text: &str, node: &Node) -> bool {
    matches!(node, Node::Html(_)) && !comments_in(text, node).is_empty()
}

/// A `<style>` block: Marp takes it for its page's style wherever it stands, and shows none.
fn is_style(text: &str, node: &Node) -> bool {
    let html = text[range(node)].trim_start().as_bytes();
    matches!(node, Node::Html(_))
        && html.len() > 6
        && html[..6].eq_ignore_ascii_case(b"<style")
        && (html[6] == b'>' || html[6].is_ascii_whitespace())
}

/// A slide being read, node after node.
struct Reading(Slide);

impl Reading {
    fn new(rule: Range<usize>, start: usize) -> Self {
        Self(Slide {
            rule,
            span: start..start,
            title: None,
            body: Vec::new(),
            right: Vec::new(),
            column: None,
            media: Vec::new(),
            notes: Vec::new(),
            directives: Vec::new(),
            own: Vec::new(),
            styles: Vec::new(),
            look: Look::default(),
            page: 1,
            pages: 1,
        })
    }

    fn end(mut self, at: usize) -> Slide {
        self.0.span.end = at;
        self.0
    }

    fn text(&mut self, piece: Range<usize>, goes_on: bool) {
        match self.0.column {
            Some(_) => self.0.right.push((piece, goes_on)),
            None => self.0.body.push((piece, goes_on)),
        }
    }

    fn take(&mut self, text: &str, node: &Node) {
        let block = is_comment(text, node);
        for comment in comments_in(text, node) {
            match said(&text[comment.inner.clone()]) {
                Said::Directives(_) => self.0.directives.push(comment),
                Said::Column if block && self.0.column.is_none() => {
                    self.0.column = Some(comment.node)
                }
                Said::Column | Said::Magic => {}
                Said::Note => self.0.notes.push(comment),
            }
        }
        if block {
            return;
        }
        let at = range(node);
        if is_style(text, node) {
            return self.0.styles.push(at);
        }
        match node {
            Node::Heading(heading) if self.0.title.is_none() && self.0.column.is_none() => {
                self.0.title = Some(title(text, node, heading.depth));
            }
            Node::Paragraph(paragraph) => self.paragraph(text, at, &paragraph.children),
            _ => self.text(at, false),
        }
    }

    /// A paragraph, its background images taken out of it.
    fn paragraph(&mut self, text: &str, at: Range<usize>, children: &[Node]) {
        let images: Vec<(Range<usize>, &markdown::mdast::Image, Side, bool)> = children
            .iter()
            .filter_map(|child| {
                let Node::Image(image) = child else {
                    return None;
                };
                let (side, contain) = background(&image.alt)?;
                Some((range(child), image, side, contain))
            })
            .collect();
        if images.is_empty() {
            return self.text(at, false);
        }
        let mut from = at.start;
        let mut pieces = Vec::new();
        for (image, ..) in &images {
            pieces.push(from..image.start);
            from = image.end;
        }
        pieces.push(from..at.end);
        pieces.retain(|piece| !text[piece.clone()].trim().is_empty());
        let alone = images.len() == 1 && pieces.is_empty();
        for (image, node, side, contain) in images {
            self.0.media.push(Media {
                url: node.url.clone(),
                side,
                contain,
                block: if alone { at.clone() } else { image.clone() },
                image,
                alt: node.alt.clone(),
            });
        }
        for (ix, piece) in pieces.into_iter().enumerate() {
            self.text(piece, ix > 0);
        }
    }
}

fn title(text: &str, node: &Node, level: u8) -> Heading {
    let at = range(node);
    let children = node.children().map(Vec::as_slice).unwrap_or_default();
    let inside = match (children.first(), children.last()) {
        (Some(first), Some(last)) => range(first).start..range(last).end,
        _ => at.end..at.end,
    };
    let marked = text[at.clone()].trim_start().starts_with('#');
    Heading {
        inner: Some(inside.clone()).filter(|inside| marked && !inside.is_empty()),
        text: inside,
        node: at,
        level,
    }
}

/// A field's text, and where each of its bytes is written: none for what only stands between two
/// pieces.
#[derive(Default)]
struct Mapped {
    text: String,
    from: Vec<Option<Range<usize>>>,
}

impl Mapped {
    fn push(&mut self, source: &str, piece: Range<usize>, between: &str) {
        if piece.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text.push_str(between);
            self.from.extend(between.bytes().map(|_| None));
        }
        let mut chars = source[piece.clone()].char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let at = piece.start + at;
            // Typed with a `\n` alone, whatever the file's line ends are.
            if c == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                chars.next();
                self.text.push('\n');
                self.from.push(Some(at..at + 2));
                continue;
            }
            self.text.push(c);
            let bytes = at..at + c.len_utf8();
            self.from.extend(bytes.map(|b| Some(b..b + 1)));
        }
    }

    /// `source` where this field became `value`: only what differs is written, line by line, so
    /// that a comment between two pieces stays between them.
    fn replaced(&self, source: &str, value: &str, eol: &str) -> String {
        let lines = |text: &str| -> (Vec<String>, Vec<usize>) {
            let lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
            let mut starts = vec![0];
            for line in &lines {
                starts.push(starts[starts.len() - 1] + line.len());
            }
            (lines, starts)
        };
        let ((olds, old_at), (news, new_at)) = (lines(&self.text), lines(value));
        let mut out = source.to_string();
        // From the end: what is before a change stays where it was.
        for op in capture_diff_slices(Algorithm::Myers, &olds, &news)
            .into_iter()
            .rev()
        {
            let (tag, was, is) = op.as_tag_tuple();
            if tag != DiffTag::Equal {
                let was = old_at[was.start]..old_at[was.end];
                self.change(
                    &mut out,
                    source,
                    was,
                    &value[new_at[is.start]..new_at[is.end]],
                    eol,
                );
            }
        }
        out
    }

    /// Writes `new` in `out`, still `source` up to there, in place of the bytes `lines` of the
    /// field.
    fn change(&self, out: &mut String, source: &str, lines: Range<usize>, new: &str, eol: &str) {
        let old = &self.text[lines.clone()];
        let mut start = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
            start -= 1;
        }
        let room = old.len().min(new.len()) - start;
        let mut end = old
            .bytes()
            .rev()
            .zip(new.bytes().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
            end -= 1;
        }
        let gone = lines.start + start..lines.end - end;
        let mut typed = new[start..new.len() - end].to_string();
        let start = gone.start;
        // After the last byte written before it; what only stood between is written then.
        let before = self.from[..start].iter().rposition(Option::is_some);
        let at = match (before, self.from.get(start)) {
            (Some(ix), next) => {
                let written = self.from[ix].clone().map_or(0, |r| r.end);
                match next {
                    // The start of a piece, with nothing typed before it.
                    Some(Some(next)) if ix + 1 < start => next.start,
                    _ => {
                        if !typed.is_empty() {
                            typed.insert_str(0, &self.text[ix + 1..start]);
                        }
                        written
                    }
                }
            }
            (None, Some(Some(next))) => next.start,
            _ => return,
        };
        let mut cuts: Vec<Range<usize>> = Vec::new();
        for byte in self.from[gone].iter().flatten() {
            match cuts.last_mut() {
                // The blank lines between two pieces go with them, a comment there does not.
                Some(cut) if source[cut.end..byte.start].trim().is_empty() => cut.end = byte.end,
                _ => cuts.push(byte.clone()),
            }
        }
        for cut in cuts.into_iter().rev() {
            out.replace_range(cut, "");
        }
        // Everything cut is after it.
        out.insert_str(at, &typed.replace('\n', eol));
    }
}

/// Changes of a deck's text, made at once from its end to its start.
struct Edit<'a> {
    text: &'a str,
    eol: &'static str,
    changes: Vec<(Range<usize>, String)>,
}

impl<'a> Edit<'a> {
    fn of(deck: &'a Deck) -> Self {
        Self {
            text: &deck.text,
            eol: deck.eol(),
            changes: Vec::new(),
        }
    }

    fn replace(&mut self, at: Range<usize>, with: &str) {
        self.changes.push((at, with.replace('\n', self.eol)));
    }

    fn insert(&mut self, at: usize, text: &str) {
        self.changes.push((at..at, text.to_string()));
    }

    /// `block` put at `at`, a blank line on each side.
    fn block(&mut self, at: usize, block: &str) {
        let (before, after) = (&self.text[..at], &self.text[at..]);
        let blank = |c: char| c.is_whitespace();
        let above = &before[before.trim_end_matches(blank).len()..];
        let below = &after[..after.len() - after.trim_start_matches(blank).len()];
        let missing = |s: &str| 2usize.saturating_sub(s.matches('\n').count());
        let lead = match before.trim().is_empty() {
            true => 0,
            false => missing(above),
        };
        let trail = match after.trim().is_empty() {
            true => usize::from(below.is_empty()),
            false => missing(below),
        };
        let block = block.replace('\n', self.eol);
        let (lead, trail) = (self.eol.repeat(lead), self.eol.repeat(trail));
        self.changes.push((at..at, format!("{lead}{block}{trail}")));
    }

    /// Takes a block out, with the blank lines after it; at the end of the text, those before.
    fn remove(&mut self, at: Range<usize>) {
        let after = &self.text[at.end..];
        let below = after.len() - after.trim_start().len();
        match after.trim().is_empty() {
            true => {
                let start = self.text[..at.start].trim_end().len();
                self.changes.push((start..at.end, String::new()));
            }
            false => self.changes.push((at.start..at.end + below, String::new())),
        }
    }

    /// Takes a comment out with its line, those around it left one under the other.
    fn remove_comment(&mut self, at: Range<usize>) {
        let after = &self.text[at.end..];
        let line = after.len() - after.trim_start_matches([' ', '\t']).len();
        let end = after[line..]
            .strip_prefix("\r\n")
            .or(after[line..].strip_prefix('\n'));
        match end {
            Some(rest) if rest.starts_with("<!--") => {
                self.changes
                    .push((at.start..self.text.len() - rest.len(), String::new()));
            }
            _ if self.text[..at.start].trim_end().ends_with("-->") => {
                let start = self.text[..at.start].trim_end().len();
                self.changes.push((start..at.end, String::new()));
            }
            _ => self.remove(at),
        }
    }

    fn remove_line(&mut self, at: Range<usize>) {
        let after = &self.text[at.end..];
        let end = match after.strip_prefix("\r\n").or(after.strip_prefix('\n')) {
            Some(rest) => self.text.len() - rest.len(),
            None => at.end,
        };
        self.changes.push((at.start..end, String::new()));
    }

    fn done(mut self) -> String {
        self.changes.sort_by_key(|(at, _)| (at.start, at.end));
        let mut out = self.text.to_string();
        // Two blocks taken out side by side both take the blank lines between them.
        let mut limit = out.len();
        for (at, with) in self.changes.into_iter().rev() {
            out.replace_range(at.start..at.end.min(limit).max(at.start), &with);
            limit = at.start;
        }
        out
    }
}

/// Where the YAML in `place` sets `key`: its line, with the lines its value goes on.
fn line_of(text: &str, place: Range<usize>, key: &str) -> Option<Range<usize>> {
    let mut at = place.start;
    let mut found: Option<Range<usize>> = None;
    for line in text[place].split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        let end = at + bare.len();
        match (&mut found, bare.starts_with([' ', '\t'])) {
            (Some(found), true) => found.end = end,
            (Some(_), false) => break,
            (None, _) if key_of(bare).is_some_and(|(k, _)| k == key) => found = Some(at..end),
            (None, _) => {}
        }
        at += line.len();
    }
    found
}

/// `value` as YAML: quoted when it would be read as something else.
fn yaml_written(value: &str) -> String {
    let plain = value.starts_with(|c: char| c.is_alphanumeric())
        && value.trim() == value
        && !value.contains([':', '#', '"', '\\', '\n']);
    match plain {
        true => value.to_string(),
        false => {
            let value = value.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{}\"", value.replace('\n', " "))
        }
    }
}

fn image(alt: &str, url: &str) -> String {
    let url = match url.contains([' ', '(', ')', '\t']) {
        true => format!("<{url}>"),
        false => url.to_string(),
    };
    format!("![{alt}]({url})")
}

fn commented(notes: &str) -> String {
    format!("<!--\n{notes}\n-->")
}

/// Notes as a comment may hold them: never its end, nor what Marp would read as directives.
fn note_written(notes: &str) -> String {
    let notes = notes.replace("-->", "-- >").replace("<!--", "< !--");
    match said(&notes) {
        Said::Note => notes,
        _ => format!("- {notes}"),
    }
}

/// `value` with what would reach past its slide written as text: a ruler, a comment, a fence or a
/// formula left open; the headings too in a deck they divide (`divided`).
fn tamed(value: &str, divided: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    // The fence open, or `$$`.
    let mut open: Option<String> = None;
    for line in value.split('\n') {
        let bare = line.trim_start();
        let mark = ['`', '~']
            .into_iter()
            .map(|c| bare.chars().take_while(|x| *x == c).collect::<String>())
            .find(|run| run.len() >= 3)
            .or_else(|| bare.starts_with("$$").then(|| "$$".to_string()));
        match (&open, mark) {
            (Some(fence), Some(mark))
                if mark.starts_with(fence.as_str()) && bare.trim_end() == mark =>
            {
                open = None;
                out.push(line.to_string());
                continue;
            }
            (Some(_), _) => {
                out.push(line.to_string());
                continue;
            }
            // `$$x$$` on a line of its own is closed there.
            (None, Some(mark)) if mark != "$$" || !bare[2..].contains("$$") => {
                open = Some(mark);
                out.push(line.to_string());
                continue;
            }
            _ => {}
        }
        let packed: String = bare.chars().filter(|c| !c.is_whitespace()).collect();
        let ruler = packed.len() >= 3
            && ['-', '*', '_']
                .into_iter()
                .any(|c| packed.chars().all(|x| x == c));
        let heading = divided && bare.starts_with('#');
        let html = bare.starts_with('<') && !bare.starts_with("<http");
        let line = match ruler || heading || html {
            true => format!("{}\\{bare}", &line[..line.len() - bare.len()]),
            false => line.to_string(),
        };
        let line = line.replace("<!--", "\\<!--").replace("\\\\<!--", "\\<!--");
        out.push(line);
    }
    out.extend(open);
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DECK: &str = "---\nmarp: true\ntheme: moss\npaginate: true\nfooter: Garden club\ntransition: fade\n---\n\n<!-- _class: title -->\n<!-- _paginate: false -->\n\n# Growing season\n\nPlan for July\n\n<!--\nWelcome everyone.\n-->\n\n---\n\n# Where we stand\n\n- 14 beds\n- Three members\n\nThe **blight** stayed.\n\n---\n\n<!-- _class: two-columns -->\n\n# Watering\n\n## Before\n\n- Whoever came\n\n<!-- rature: column -->\n\n## After\n\n- A rota\n\n---\n\n<!-- _class: image-text -->\n<!-- _transition: slide 0.8s -->\n\n# The shelf\n\nSown in March.\n\n![bg right](shelf.jpg)\n";

    fn deck(text: &str) -> Deck {
        Deck::read(text.to_string())
    }

    /// The slides as they are written, without the blank lines around them.
    fn sources(text: &str) -> Vec<String> {
        let deck = deck(text);
        (0..deck.slides.len())
            .map(|ix| deck.source(ix).to_string())
            .collect()
    }

    #[test]
    fn only_a_front_matter_with_marp_makes_a_deck() {
        assert!(is_deck(DECK));
        assert!(is_deck("---\ntitle: x\nmarp: true\n---\n"));
        assert!(is_deck("---\r\nmarp: true\r\n---\r\n# A\r\n"));
        assert!(!is_deck("# A\n\n---\n\n# B\n"));
        assert!(!is_deck("---\ntitle: A note\n---\n\nOne\n\n---\n\nTwo\n"));
        assert!(!is_deck("---\nmarp: false\n---\n"));
        assert!(!is_deck("\n---\nmarp: true\n---\n"));
        assert!(!is_deck("---\nmarp: true\n"));
        assert!(is_deck(&blank()));
    }

    #[test]
    fn a_ruler_starts_a_slide_but_not_in_code_nor_under_a_text() {
        let text = "---\nmarp: true\n---\n\n# A\n\n```yaml\n---\na: 1\n---\n```\n\n---\n\nUnderlined\n---\n\n- - -\n\n***\nB\n";
        let deck = deck(text);
        assert_eq!(deck.slides.len(), 4);
        assert!(deck.source(0).contains("a: 1"));
        assert_eq!(deck.field(1, Part::Title), "Underlined");
        assert_eq!(deck.source(2), "");
        assert_eq!(deck.source(3), "B");
    }

    #[test]
    fn headings_start_slides_where_the_deck_says_so() {
        let text = "---\nmarp: true\nheadingDivider: 2\n---\n\n# A\n\n### In A\n\n## B\n\n# C\n";
        assert_eq!(sources(text), ["# A\n\n### In A", "## B", "# C"]);
        let only = text.replace("headingDivider: 2", "headingDivider: [2]");
        assert_eq!(sources(&only), ["# A\n\n### In A", "## B\n\n# C"]);
        // Moved, duplicated and deleted, each still starts by itself.
        let deck = deck(text);
        assert_eq!(
            sources(&deck.move_slide(2, 0)),
            ["# C", "# A\n\n### In A", "## B"]
        );
        assert_eq!(sources(&deck.duplicate(1)).len(), 4);
        assert_eq!(sources(&deck.delete(0)), ["## B", "# C"]);
    }

    #[test]
    fn directives_are_told_from_notes() {
        let text = "---\nmarp: true\ncolor: #eee\n---\n\n<!-- backgroundColor: #123456 -->\n<!-- Remember: smile -->\n<!-- prettier-ignore -->\n\nOne\n\n<!-- first\n\nsecond -->\n\n---\n\n<!-- _color: red -->\n\nTwo <!-- aside -->\n\n---\n\nThree\n";
        let deck = deck(text);
        assert_eq!(
            deck.field(0, Part::Notes),
            "Remember: smile\n\nfirst\n\nsecond"
        );
        assert_eq!(deck.field(1, Part::Notes), "aside");
        let look = |ix: usize| {
            let look = &deck.slides[ix].look;
            (look.color.as_deref(), look.background.as_deref())
        };
        // `color: #eee` is read as Marp reads it, not as a YAML comment.
        assert_eq!(look(0), (Some("#eee"), Some("#123456")));
        // Written with `_`, for one slide; without, for those after it too.
        assert_eq!(look(1), (Some("red"), Some("#123456")));
        assert_eq!(look(2), (Some("#eee"), Some("#123456")));
    }

    #[test]
    fn pages_are_counted_as_marp_counts_them() {
        let text = "---\nmarp: true\npaginate: true\n_paginate: skip\n---\n\nA\n\n---\n\nB\n\n---\n\n<!-- _paginate: hold -->\n\nC\n\n---\n\n<!-- _paginate: false -->\n\nD\n";
        let deck = deck(text);
        let pages: Vec<(bool, usize)> = deck
            .slides
            .iter()
            .map(|s| (s.look.paginate.shows(), s.page))
            .collect();
        assert_eq!(pages, [(false, 1), (true, 1), (true, 1), (false, 2)]);
        assert_eq!(deck.slides[0].pages, 2);
    }

    #[test]
    fn a_slide_s_fields_are_its_markdown() {
        let deck = deck(DECK);
        let layouts: Vec<Layout> = deck.slides.iter().map(Slide::layout).collect();
        assert_eq!(
            layouts,
            [
                Layout::Title,
                Layout::Text,
                Layout::Columns,
                Layout::ImageText
            ]
        );
        assert_eq!(deck.field(0, Part::Title), "Growing season");
        assert_eq!(deck.field(0, Part::Body), "Plan for July");
        assert_eq!(deck.field(0, Part::Notes), "Welcome everyone.");
        assert_eq!(
            deck.field(1, Part::Body),
            "- 14 beds\n- Three members\n\nThe **blight** stayed."
        );
        assert_eq!(deck.field(2, Part::Body), "## Before\n\n- Whoever came");
        assert_eq!(deck.field(2, Part::Right), "## After\n\n- A rota");
        assert_eq!(deck.field(3, Part::Body), "Sown in March.");
        assert_eq!(deck.slides[3].media[0].url, "shelf.jpg");
        assert_eq!(deck.slides[3].media[0].side, Side::Right(0.5));
        assert_eq!(
            deck.slides[3].look.transition,
            Transition::new("slide", 0.8)
        );
        assert_eq!(deck.slides[1].look.transition, Transition::new("fade", 0.5));
        // What the source panel shows: neither directives nor notes.
        assert_eq!(deck.content(0), "# Growing season\n\nPlan for July");
        assert!(deck.content(2).contains("<!-- rature: column -->"));
    }

    #[test]
    fn a_field_written_back_as_it_was_read_changes_nothing() {
        for text in [DECK.to_string(), DECK.replace('\n', "\r\n")] {
            let deck = deck(&text);
            assert_eq!(deck.text, text);
            for ix in 0..deck.slides.len() {
                for part in [Part::Title, Part::Body, Part::Right, Part::Notes] {
                    let value = deck.field(ix, part);
                    assert!(!value.contains('\r'));
                    assert_eq!(deck.typed(ix, part, &value).as_deref(), Some(&*text));
                }
            }
        }
    }

    #[test]
    fn typing_in_a_field_changes_only_that_slide() {
        for (ix, part, value) in [
            (0, Part::Title, "Été"),
            (0, Part::Body, "Another line"),
            (0, Part::Notes, "Say hello.\n\nThen begin."),
            (
                1,
                Part::Body,
                "- 15 beds\n- Three members\n\nThe *blight* stayed.",
            ),
            (1, Part::Notes, "New notes"),
            (2, Part::Right, "Nothing yet"),
            (2, Part::Body, "## Before\n\n- Whoever came\n- Nobody"),
            (3, Part::Title, "The other shelf"),
        ] {
            for text in [DECK.to_string(), DECK.replace('\n', "\r\n")] {
                let before = deck(&text);
                let after = before.typed(ix, part, value).expect("typed");
                let now = deck(&after);
                assert_eq!(now.field(ix, part), value);
                assert_eq!(now.slides.len(), before.slides.len());
                for other in (0..4).filter(|other| *other != ix) {
                    assert_eq!(now.source(other), before.source(other));
                }
                // One kind of line end, the file's.
                let bare = after.matches('\n').count() - after.matches("\r\n").count();
                assert_eq!(bare == 0, text.contains("\r\n"), "{part:?}");
            }
        }
    }

    #[test]
    fn a_field_emptied_goes_and_comes_back() {
        for part in [Part::Title, Part::Body, Part::Notes] {
            let before = deck(DECK);
            let empty = before.typed(0, part, "").expect("typed");
            assert_eq!(deck(&empty).field(0, part), "");
            let back = deck(&empty)
                .typed(0, part, &before.field(0, part))
                .expect("typed");
            assert_eq!(back, DECK, "{part:?}");
        }
    }

    #[test]
    fn what_would_reach_past_its_slide_stays_in_it() {
        for value in [
            "One\n\n---\n\nTwo",
            "One\n\n***",
            "```rust\nlet a = 1;",
            "~~~~\nopen",
            "$$\nx^2",
            "<!-- open",
            "a <!-- closed --> b",
            "<!-- _class: title -->",
            "<pre>\nopen",
        ] {
            let before = deck(DECK);
            let after = deck(&before.typed(1, Part::Body, value).expect(value));
            assert_eq!(after.slides.len(), 4, "{value}");
            assert_eq!(after.field(1, Part::Notes), "", "{value}");
            for other in [0, 2, 3] {
                assert_eq!(after.source(other), before.source(other), "{value}");
            }
        }
        // A fence closed is left as typed.
        let fenced = "```\n---\n```";
        let after = deck(DECK).typed(1, Part::Body, fenced).expect("typed");
        assert_eq!(deck(&after).field(1, Part::Body), fenced);
    }

    #[test]
    fn notes_never_close_their_comment_nor_become_directives() {
        let before = deck(DECK);
        for notes in ["a --> b", "color: red", "class: the front row"] {
            let after = deck(&before.typed(1, Part::Notes, notes).expect(notes));
            assert!(!after.field(1, Part::Notes).is_empty(), "{notes}");
            assert_eq!(after.slides[1].look, before.slides[1].look);
            assert_eq!(after.slides.len(), 4);
        }
    }

    #[test]
    fn a_style_is_kept_and_never_shown() {
        let text = "---\nmarp: true\nheadingDivider: 1\n---\n\n<style scoped>\nh1 { color: red; }\n</style>\n\n# A\n\nOne\n\n<STYLE>p { margin: 0 }</STYLE>\n\nTwo\n";
        let before = deck(text);
        // Nor does it make a slide of its own before the first heading.
        assert_eq!(before.slides.len(), 1);
        assert_eq!(before.field(0, Part::Title), "A");
        assert_eq!(before.field(0, Part::Body), "One\n\nTwo");
        let after = before
            .typed(0, Part::Body, "One\n\nTwo more")
            .expect("typed");
        assert_eq!(after, text.replace("Two\n", "Two more\n"));
        // Typed on a slide, it is text: it would vanish from it otherwise.
        let typed = "<style>p {}</style>";
        let after = deck(DECK).typed(1, Part::Body, typed).expect("typed");
        assert!(deck(&after).field(1, Part::Body).contains("style"));
    }

    #[test]
    fn what_is_not_known_stays_in_its_place() {
        let text = "---\nmarp: true\nunknown: [a, b]\n# a comment\nstyle: |\n  section { color: red }\n---\n\n<!-- _backgroundImage: url(a.png) -->\n\n# A\n\nOne\n\n<!-- a note -->\n\n<div class=\"x\">Two</div>\n\nThree\n\n<!-- markdownlint-disable -->\n";
        let before = deck(text);
        assert_eq!(
            before.field(0, Part::Body),
            "One\n\n<div class=\"x\">Two</div>\n\nThree"
        );
        // Typed on both sides of a comment: it stays where it is.
        let value = "One!\n\n<div class=\"x\">Two</div>\n\nThree more";
        let after = before.typed(0, Part::Body, value).expect("typed");
        assert_eq!(
            after,
            text.replace("One\n", "One!\n")
                .replace("Three\n", "Three more\n")
        );
        let themed = before.set("theme", Some("dusk"));
        assert_eq!(
            themed,
            text.replace("red }\n---", "red }\ntheme: dusk\n---")
        );
        assert_eq!(deck(&themed).set("theme", None), text);
    }

    #[test]
    fn a_deck_s_settings_are_written_on_their_line() {
        let before = deck(DECK);
        assert_eq!(
            before.set("theme", Some("paper")),
            DECK.replace("theme: moss", "theme: paper")
        );
        let footer = deck(&before.set("footer", Some("Plan: \"July\" #3")));
        assert_eq!(footer.settings.look.footer, "Plan: \"July\" #3");
        let font = deck(&before.set(FONT, Some("serif")));
        assert_eq!(font.settings.font, "serif");
        // Written in a comment, a setting of the whole deck is changed there.
        let text = "---\nmarp: true\ntheme: moss\n---\n\n<!-- theme: dusk -->\n\n# A\n";
        assert_eq!(deck(text).settings.theme, "dusk");
        assert_eq!(
            deck(&deck(text).set("theme", Some("paper"))).settings.theme,
            "paper"
        );
    }

    #[test]
    fn a_slide_s_own_directives_are_written_and_taken_back() {
        let before = deck(DECK);
        let slide = before.set_own(1, "transition", Some("none"));
        assert_eq!(deck(&slide).slides[1].look.transition.play(), Play::Cut);
        assert_eq!(deck(&slide).slides[2].look, before.slides[2].look);
        assert_eq!(deck(&slide).set_own(1, "transition", None), DECK);
        // One among others: under them, and theirs left alone.
        let both = before.set_own(2, "paginate", Some("false"));
        assert!(both.contains("<!-- _class: two-columns -->\n<!-- _paginate: false -->\n\n# W"));
        assert_eq!(deck(&both).set_own(2, "paginate", None), DECK);
        let first = before.set_own(0, "class", None);
        assert!(first.contains("---\n\n<!-- _paginate: false -->\n\n# Growing"));
        // In a comment of several lines, its line alone.
        let text = "---\nmarp: true\n---\n\n<!--\n_class: title\n_color: red\n-->\n\n# A\n";
        assert_eq!(
            deck(text).set_own(0, "class", None),
            text.replace("_class: title\n", "")
        );
    }

    #[test]
    fn a_layout_changed_keeps_all_that_was_typed() {
        let before = deck(DECK);
        // Two columns one under the other, and back.
        let text = deck(&before.set_layout(2, Layout::Text));
        assert_eq!(text.slides[2].layout(), Layout::Text);
        assert_eq!(
            text.field(2, Part::Body),
            "## Before\n\n- Whoever came\n\n## After\n\n- A rota"
        );
        let columns = deck(&before.set_layout(1, Layout::Columns));
        assert_eq!(columns.field(1, Part::Body), before.field(1, Part::Body));
        assert!(columns.slides[1].column.is_some());
        // An image beside the text, full slide, in the text, and beside it again.
        let whole = deck(&before.set_layout(3, Layout::Image));
        assert_eq!(whole.slides[3].media[0].side, Side::Whole);
        let inside = deck(&before.set_layout(3, Layout::Text));
        assert!(inside.slides[3].media.is_empty());
        assert!(inside.field(3, Part::Body).contains("![](shelf.jpg)"));
        let beside = deck(&inside.set_layout(3, Layout::ImageText));
        assert_eq!(beside.slides[3].media[0].url, "shelf.jpg");
        assert_eq!(beside.field(3, Part::Body), "Sown in March.");
        // A title slide shows no number, and shows it again as another.
        let title = deck(&before.set_layout(1, Layout::Title));
        assert!(!title.slides[1].look.paginate.shows());
        assert_eq!(title.set_layout(1, Layout::Text), DECK);
        // A class of the author's own stays.
        let text = "---\nmarp: true\n---\n\n<!-- _class: invert title -->\n\n# A\n";
        let own = deck(&deck(text).set_layout(0, Layout::Columns));
        assert_eq!(own.slides[0].look.class, "invert two-columns");
    }

    #[test]
    fn an_image_is_put_changed_and_removed() {
        let before = deck(DECK);
        let changed = before.set_media(3, Some("my shelf.png"));
        assert_eq!(
            changed,
            DECK.replace("![bg right](shelf.jpg)", "![bg right](<my shelf.png>)")
        );
        assert!(deck(&before.set_media(3, None)).slides[3].media.is_empty());
        // On a slide without a place for one, it makes the place.
        let put = deck(&before.set_media(1, Some("a.png")));
        assert_eq!(put.slides[1].layout(), Layout::ImageText);
        assert_eq!(put.slides[1].media[0].url, "a.png");
        assert_eq!(put.field(1, Part::Body), before.field(1, Part::Body));
    }

    #[test]
    fn adding_a_slide_leaves_the_others_as_they_are() {
        for layout in Layout::ALL {
            for ix in 0..4 {
                let after = deck(DECK).add(ix, layout);
                let (mut now, was) = (sources(&after), sources(DECK));
                now.remove(ix + 1);
                assert_eq!(now, was);
                assert_eq!(deck(&after).slides[ix + 1].layout(), layout);
                assert!(!after.contains("\n\n\n"), "{after}");
                // Deleted again, the file is what it was.
                assert_eq!(deck(&after).delete(ix + 1), DECK);
            }
        }
    }

    #[test]
    fn duplicating_moving_and_deleting_move_whole_slides() {
        let was = sources(DECK);
        for ix in 0..4 {
            let twice = sources(&deck(DECK).duplicate(ix));
            assert_eq!((&twice[ix], &twice[ix + 1]), (&was[ix], &was[ix]));
            assert_eq!(twice.len(), 5);
            let mut left = was.clone();
            left.remove(ix);
            assert_eq!(sources(&deck(DECK).delete(ix)), left);
            for to in 0..4 {
                let moved = deck(DECK).move_slide(ix, to);
                let mut order = was.clone();
                let slide = order.remove(ix);
                order.insert(to, slide);
                assert_eq!(sources(&moved), order);
                assert_eq!(deck(&moved).move_slide(to, ix), DECK);
            }
        }
        // The last one left stays.
        assert_eq!(
            deck("---\nmarp: true\n---\n\n# A\n").delete(0),
            "---\nmarp: true\n---\n\n# A\n"
        );
    }

    /// The example's deck: a dozen slides of every layout, read and written back.
    #[test]
    fn the_example_deck_is_written_back_byte_for_byte() {
        let text = include_str!("../examples/weather-station/talk.md");
        assert!(is_deck(text));
        let before = deck(text);
        assert_eq!(before.slides.len(), 12);
        for layout in Layout::ALL {
            assert!(before.slides.iter().any(|slide| slide.layout() == layout));
        }
        for ix in 0..12 {
            for part in [Part::Title, Part::Body, Part::Right, Part::Notes] {
                let value = before.field(ix, part);
                assert_eq!(before.typed(ix, part, &value).as_deref(), Some(text));
                // Changed and changed back.
                if !value.is_empty() {
                    let more = format!("{value} more");
                    let changed = before.typed(ix, part, &more).expect("typed");
                    let back = deck(&changed).typed(ix, part, &value).expect("typed");
                    assert_eq!(back, text, "slide {ix}, {part:?}");
                }
            }
            let there = before.move_slide(ix, 11 - ix);
            assert_eq!(deck(&there).move_slide(11 - ix, ix), text);
            assert_eq!(deck(&before.duplicate(ix)).delete(ix + 1), text);
        }
    }

    #[test]
    fn a_new_deck_is_built_without_typing_any_syntax() {
        let mut text = blank();
        let steps: [(usize, Part, &str); 3] = [
            (0, Part::Title, "Open day"),
            (0, Part::Body, "At the garden"),
            (0, Part::Notes, "Smile"),
        ];
        for (ix, part, value) in steps {
            text = deck(&text).typed(ix, part, value).expect("typed");
        }
        text = deck(&text).add(0, Layout::Columns);
        text = deck(&text).typed(1, Part::Right, "Right").expect("typed");
        text = deck(&text).typed(1, Part::Body, "Left").expect("typed");
        text = deck(&text).typed(1, Part::Title, "Both").expect("typed");
        assert_eq!(
            text,
            "---\nmarp: true\ntheme: graphite\npaginate: true\n---\n\n<!-- _class: title -->\n<!-- _paginate: false -->\n\n# Open day\n\nAt the garden\n\n<!--\nSmile\n-->\n\n---\n\n<!-- _class: two-columns -->\n\n# Both\n\nLeft\n\n<!-- rature: column -->\n\nRight\n"
        );
    }

    #[test]
    fn two_changes_of_a_deck_are_merged_slide_by_slide() {
        let base = deck(DECK);
        let mine = base.typed(1, Part::Title, "Mine").expect("typed");
        let theirs = base.typed(2, Part::Title, "Theirs").expect("typed");
        let both = deck(&merged(DECK, &mine, &theirs).expect("merged"));
        assert_eq!(both.field(1, Part::Title), "Mine");
        assert_eq!(both.field(2, Part::Title), "Theirs");
        // The same slide, or slides added meanwhile: not decided here.
        let same = base.typed(1, Part::Title, "Theirs").expect("typed");
        assert_eq!(merged(DECK, &mine, &same), None);
        assert_eq!(merged(DECK, &mine, &base.add(0, Layout::Text)), None);
        assert_eq!(merged(DECK, DECK, &theirs), Some(theirs.clone()));
        assert_eq!(merged(DECK, &mine, DECK), Some(mine));
    }

    #[test]
    fn a_transition_is_written_as_marp_writes_it() {
        for (text, name, seconds) in [
            ("fade", "fade", 0.5),
            ("fade 1s", "fade", 1.),
            ("slide 300ms", "slide", 0.3),
            ("cube 0.8s", "cube", 0.8),
        ] {
            assert_eq!(Transition::read(text), Transition::new(name, seconds));
        }
        assert_eq!(Transition::new("fade", 0.5).written(), "fade");
        assert_eq!(Transition::new("slide", 0.3).written(), "slide 0.3s");
        assert_eq!(Transition::new("none", 1.2).written(), "none");
        assert_eq!(Transition::read("cube").play(), Play::Fade);
    }
}
