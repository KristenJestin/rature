//! Obsidian's wikilinks and embeds, free of GPUI. `[[note]]`, `[[note|text]]`,
//! `[[note#Heading]]`, `[[note#Heading|text]]` and `[[#Heading]]` link; the same with a `!`
//! before them, `![[file]]`, embed the file in the page. They are found in a paragraph's text
//! ([`pieces`]), and the file they name is found as Obsidian finds it ([`Finder`]): a path from
//! the note's folder, then from the vault's root, `.md` added when it is left out; else the
//! nearest file of that name in the folder shown. One whose real file, symbolic links followed,
//! is out of the vault is refused ([`Missing::Outside`]). What a canvas's cards show is held by the
//! same bounds ([`Bounds`]).

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use crate::canvas;

/// A wikilink or an embed, as written between `[[` and `]]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wiki {
    /// `![[...]]`: the file is shown in the page rather than linked to.
    pub embed: bool,
    /// The file, as written before any `#` or `|`: empty for a heading of the same note.
    pub file: String,
    /// What follows the first `#`, before any `|`: a heading (`Heading`, `A#B`), or a block
    /// (`^id`).
    pub subpath: Option<String>,
    /// What follows the first `|`: the text shown in place of the target, or an image's size.
    pub label: Option<String>,
}

impl Wiki {
    /// What it reads from `inner`, the text between `[[` and `]]`: none when it names nothing,
    /// or holds what a target cannot (a line break, a bracket).
    pub fn read(inner: &str, embed: bool) -> Option<Self> {
        if inner.contains(['\n', '\r', '[', ']']) {
            return None;
        }
        let (target, label) = match inner.split_once('|') {
            Some((target, label)) => (target, Some(label)),
            None => (inner, None),
        };
        let (file, subpath) = match target.split_once('#') {
            Some((file, subpath)) => (file, Some(subpath)),
            None => (target, None),
        };
        let some = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        let (file, subpath) = (file.trim().to_string(), some(subpath));
        if file.is_empty() && subpath.is_none() {
            return None;
        }
        Some(Self {
            embed,
            file,
            subpath,
            label: some(label),
        })
    }

    /// The text a link shows: its own, else its target, a heading after ` > ` as Obsidian shows
    /// it.
    pub fn text(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        let headings = |subpath: &str| {
            subpath
                .split('#')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" > ")
        };
        match (&self.subpath, self.file.is_empty()) {
            (Some(subpath), true) => headings(subpath),
            (Some(subpath), false) => format!("{} > {}", self.file, headings(subpath)),
            (None, _) => self.file.clone(),
        }
    }

    /// The heading a link leads to: the last its subpath names; none for none, or for a block
    /// (`^id`), which opens the file at its top.
    pub fn heading(&self) -> Option<&str> {
        let last = self
            .subpath
            .as_deref()?
            .rsplit('#')
            .map(str::trim)
            .find(|s| !s.is_empty())?;
        (!last.starts_with('^')).then_some(last)
    }

    /// The alternative text of an embedded image: its label, unless it is Obsidian's size
    /// (`300`, `300x200`); else the file's name.
    pub fn alt(&self) -> String {
        let size = |label: &str| {
            label
                .split('x')
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
        };
        match &self.label {
            Some(label) if !size(label) => label.clone(),
            _ => self.file.clone(),
        }
    }
}

/// A piece of a text: as it is, or a wikilink or an embed.
#[derive(Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    Wiki(Wiki),
}

/// `text` cut into its wikilinks and embeds and the text between them. A `[[` with no `]]` after
/// it, or one that names nothing, stays text; of two `[[` before one `]]`, the second opens it.
pub fn pieces(text: &str) -> Vec<Piece<'_>> {
    let placed = placed_pieces(text).into_iter();
    placed.map(|(_, piece)| piece).collect()
}

/// The same, each with where it is in `text`.
pub fn placed_pieces(text: &str) -> Vec<(Range<usize>, Piece<'_>)> {
    let mut out = Vec::new();
    // Where the text not yet given out starts, and where the next `[[` is looked for.
    let (mut start, mut at) = (0, 0);
    while let Some(found) = text[at..].find("[[") {
        let open = at + found;
        let inside = open + 2;
        let Some(close) = text[inside..].find("]]") else {
            break;
        };
        let inner = &text[inside..inside + close];
        if let Some(again) = inner.rfind("[[") {
            at = inside + again;
            continue;
        }
        let embed = open > start && text[..open].ends_with('!');
        let Some(wiki) = Wiki::read(inner, embed) else {
            at = inside;
            continue;
        };
        let begin = if embed { open - 1 } else { open };
        if begin > start {
            out.push((start..begin, Piece::Text(&text[start..begin])));
        }
        start = inside + close + 2;
        out.push((begin..start, Piece::Wiki(wiki)));
        at = start;
    }
    if start < text.len() {
        out.push((start..text.len(), Piece::Text(&text[start..])));
    }
    out
}

/// The anchor of a heading named by its text, as the reader names its headings (GitHub's): what
/// a link to it jumps to.
pub fn anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// A link to `path`, and to `anchor` in it, as the reader follows a link: the characters a link
/// reads otherwise (`%`, `#`, and `:` that would read as a scheme) written as `%XX`.
pub fn link_to(path: &Path, anchor: Option<&str>) -> String {
    let mut link = String::new();
    for c in path.to_string_lossy().chars() {
        match c {
            '%' => link.push_str("%25"),
            '#' => link.push_str("%23"),
            ':' => link.push_str("%3A"),
            c => link.push(c),
        }
    }
    if let Some(anchor) = anchor {
        link.push('#');
        link.push_str(anchor);
    }
    link
}

/// What a refused wikilink's address starts with, before its file as written: a scheme, so that
/// following it opens no file, and the reader says why.
pub const OUTSIDE: &str = "outside:";

/// The address of a wikilink to `file`, refused.
pub fn refused(file: &str) -> String {
    format!("{OUTSIDE}{}", link_to(Path::new(file.trim()), None))
}

/// Why a wikilink has no file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// None is found.
    Nowhere,
    /// It leads out of what holds the note ([`Finder`]), by its path or through a symbolic link.
    Outside,
}

/// What holds a note, which no wikilink nor embed of it leads out of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bound {
    Vault,
    /// Outside a vault, the folder shown, when it holds the note.
    Shown,
    /// With neither, the note's folder.
    Folder,
}

/// What holds a note or a canvas, and tells the files out of it: a page's wikilinks and embeds
/// ([`Finder`]), a canvas's file cards and groups' backgrounds are refused by it alike.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// What a path may not lead out of, and which folder it is.
    top: PathBuf,
    bound: Bound,
    /// `top` as the disk names it, symbolic links followed.
    real: PathBuf,
    /// The folder shown, when it holds the note.
    shown: Option<PathBuf>,
}

impl Bounds {
    /// For a note or a canvas in `folder`, the folder `shown` beside the reader. Looks for the
    /// vault on disk: call it off the main thread.
    pub fn new(folder: &Path, shown: Option<&Path>) -> Self {
        let folder = clean(folder);
        let root = canvas::vault_root(&folder, Path::new("/")).map(|root| clean(&root));
        Self::of(&folder, root.as_deref(), shown)
    }

    /// For a note in `folder`, in the vault whose root is `root`, both [`clean`].
    fn of(folder: &Path, root: Option<&Path>, shown: Option<&Path>) -> Self {
        let shown = shown.map(clean).filter(|shown| folder.starts_with(shown));
        let (top, bound) = match (root, &shown) {
            (Some(root), _) => (root.to_path_buf(), Bound::Vault),
            (None, Some(shown)) => (shown.clone(), Bound::Shown),
            (None, None) => (folder.to_path_buf(), Bound::Folder),
        };
        let real = std::fs::canonicalize(&top).unwrap_or_else(|_| top.clone());
        Self {
            top,
            bound,
            real,
            shown,
        }
    }

    /// The folder shown, when it holds the note or the canvas.
    pub fn shown(&self) -> Option<&Path> {
        self.shown.as_deref()
    }

    /// Whether the real file at `path`, symbolic links followed, is in what holds the note.
    fn holds(&self, path: &Path) -> bool {
        std::fs::canonicalize(path).is_ok_and(|real| real.starts_with(&self.real))
    }

    /// Whether the file at `path`, there, may be shown from an address: see [`Finder::shows`].
    fn shows(&self, path: &Path) -> bool {
        self.bound == Bound::Folder || self.holds(path)
    }

    /// Why the file at `path`, a canvas's card's, is refused; none when it may be shown, as an
    /// image's address may ([`Finder::shows`]). One not there is judged by the nearest folder
    /// above it that is: its folder would be watched for it. Looks on disk, and never opens the
    /// file: call it off the main thread.
    pub fn refuses(&self, path: &Path) -> Option<String> {
        if self.bound == Bound::Folder {
            return None;
        }
        let path = clean(path);
        let there = path.ancestors().find(|at| at.exists()).unwrap_or(&path);
        (!self.shows(there)).then(|| self.why_outside())
    }

    /// Where a file out of what holds the note is, said within a sentence.
    pub fn outside(&self) -> String {
        let bound = match self.bound {
            Bound::Vault => "the vault",
            Bound::Shown => "the folder shown",
            Bound::Folder => "the note's folder",
        };
        format!("it is outside {bound}")
    }

    /// Why a file out of what holds the note is not shown.
    fn why_outside(&self) -> String {
        format!("Not shown: {}.", self.outside())
    }
}

/// Finds the file a wikilink names, from a note's folder, as Obsidian does: a path from the
/// note's folder, then from the vault's root ([`canvas::vault_root`]), each as written, then with
/// `.md` added when it does not end with it; else the file of that name, or ending with that
/// path, nearest the note in the folder searched. None leads out of the vault, or outside one of
/// the folder shown, or with neither of the note's folder: `..` and a leading `/` are read on the
/// path's text, then the real file, symbolic links followed, is looked at. Looks on disk, and
/// lists the folder searched the first time a name is looked for: call it off the main thread.
pub struct Finder {
    folder: PathBuf,
    root: Option<PathBuf>,
    /// Where a name is looked for: the folder shown when it holds the note and is in its vault,
    /// else the vault's root, else the note's folder.
    scope: PathBuf,
    /// What a path may not lead out of.
    bounds: Bounds,
    /// The files of `scope`, listed once ([`crate::picker::regular_files`]), by their name in
    /// lower case.
    names: OnceCell<HashMap<String, Vec<PathBuf>>>,
}

impl Finder {
    /// For a note in `folder`, the folder `shown` beside the reader.
    pub fn new(folder: &Path, shown: Option<&Path>) -> Self {
        Self::within(folder, shown, Path::new("/"))
    }

    /// As [`Finder::new`], the vault looked for no higher than `top`: a test's own folder.
    pub fn within(folder: &Path, shown: Option<&Path>, top: &Path) -> Self {
        let folder = clean(folder);
        let root = canvas::vault_root(&folder, top).map(|root| clean(&root));
        let bounds = Bounds::of(&folder, root.as_deref(), shown);
        let scope = bounds
            .shown()
            .filter(|shown| shown.starts_with(&bounds.top))
            .unwrap_or(&bounds.top)
            .to_path_buf();
        Self {
            folder,
            root,
            scope,
            bounds,
            names: OnceCell::new(),
        }
    }

    /// The file `file`, a wikilink's, names: by its path, else by its name.
    pub fn find(&self, file: &str) -> Result<PathBuf, Missing> {
        match self.find_path(file) {
            // What its path names is refused: another file of that name is not what it means.
            Err(Missing::Nowhere) => {}
            found => return found,
        }
        let relative = file.trim().trim_start_matches('/');
        if relative.is_empty() || relative.contains('\0') {
            return Err(Missing::Nowhere);
        }
        match self.by_name(relative) {
            Some(path) => self.held(path),
            None => Err(Missing::Nowhere),
        }
    }

    /// The file `file` names by its path alone, from the note's folder or the vault's root: what
    /// a canvas's card looks for, which lists no folder for a name. The first there decides.
    pub fn find_path(&self, file: &str) -> Result<PathBuf, Missing> {
        let file = file.trim();
        // A path in the vault, never from the disk's root.
        let relative = file.trim_start_matches('/');
        if relative.is_empty() || relative.contains('\0') {
            return Err(Missing::Nowhere);
        }
        let plain = !relative.to_lowercase().ends_with(".md");
        let bases = std::iter::once(&self.folder).chain(self.root.as_ref());
        let mut missing = Missing::Outside;
        for base in bases {
            let path = canvas::resolve(base, relative);
            let md = plain.then(|| with_md(&path));
            for path in std::iter::once(path).chain(md) {
                // Out by its text: not even looked for.
                if !path.starts_with(&self.bounds.top) {
                    continue;
                }
                if is_file(&path) {
                    return self.held(path);
                }
                missing = Missing::Nowhere;
            }
        }
        Err(missing)
    }

    /// `path`, unless its real file is out of what holds the note.
    fn held(&self, path: PathBuf) -> Result<PathBuf, Missing> {
        match self.bounds.holds(&path) {
            true => Ok(path),
            false => Err(Missing::Outside),
        }
    }

    /// Whether the file at `path`, there, may be shown from an image's address (`![](path)`):
    /// not out of the vault, or of the folder shown. With neither, nothing says what holds the
    /// note, and an address may lead beside its folder (`../images/sky.png`).
    pub fn shows(&self, path: &Path) -> bool {
        self.bounds.shows(path)
    }

    /// Why a file out of what holds the note is not shown.
    pub fn why_outside(&self) -> String {
        self.bounds.why_outside()
    }

    /// The file of the folder searched whose path ends with `relative`, `.md` optional, in any
    /// case, nearest the note: fewest folders between them, then the shorter path, then the
    /// first by name.
    fn by_name(&self, relative: &str) -> Option<PathBuf> {
        let wanted: Vec<String> = Path::new(relative)
            .components()
            .map(|part| match part {
                Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let (last, before) = wanted.split_last()?;
        let names = self.names.get_or_init(|| {
            let mut names: HashMap<String, Vec<PathBuf>> = HashMap::new();
            for path in crate::picker::regular_files(&self.scope) {
                if let Some(name) = path.file_name() {
                    let name = name.to_string_lossy().to_lowercase();
                    names.entry(name).or_default().push(path);
                }
            }
            names
        });
        let named = [last.clone(), format!("{last}.md")];
        named
            .iter()
            .filter_map(|name| names.get(name))
            .flatten()
            .filter(|path| {
                let folders: Vec<String> = path
                    .parent()
                    .into_iter()
                    .flat_map(Path::components)
                    .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
                    .collect();
                folders.ends_with(before)
            })
            .min_by_key(|path| {
                let parent = path.parent().unwrap_or(path);
                (
                    distance(&self.folder, parent),
                    path.components().count(),
                    (*path).clone(),
                )
            })
            .cloned()
    }
}

/// `path` absolute, its `.` and `..` worked out on its text.
fn clean(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    canvas::resolve(&absolute, "")
}

fn with_md(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".md");
    PathBuf::from(name)
}

/// Whether something that is not a folder is at `path`: a pipe or a device too, which an embed
/// then says it does not read.
fn is_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| !meta.is_dir())
}

/// How many folders lie between `a` and `b`: up from one to what they share, then down.
fn distance(a: &Path, b: &Path) -> usize {
    let (a, b): (Vec<_>, Vec<_>) = (a.components().collect(), b.components().collect());
    let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    (a.len() - shared) + (b.len() - shared)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wiki(file: &str, subpath: Option<&str>, label: Option<&str>, embed: bool) -> Piece<'static> {
        Piece::Wiki(Wiki {
            embed,
            file: file.into(),
            subpath: subpath.map(String::from),
            label: label.map(String::from),
        })
    }

    #[test]
    fn each_form_of_wikilink_is_read_from_the_text_around_it() {
        assert_eq!(
            pieces("See [[note]], [[note|the note]] and [[note#Beds]]."),
            [
                Piece::Text("See "),
                wiki("note", None, None, false),
                Piece::Text(", "),
                wiki("note", None, Some("the note"), false),
                Piece::Text(" and "),
                wiki("note", Some("Beds"), None, false),
                Piece::Text("."),
            ]
        );
        assert_eq!(
            pieces("[[plans/note#Beds|beds]][[#Tools]]"),
            [
                wiki("plans/note", Some("Beds"), Some("beds"), false),
                wiki("", Some("Tools"), None, false),
            ]
        );
        // An embed, alone or among text.
        assert_eq!(
            pieces("![[board.canvas]]"),
            [wiki("board.canvas", None, None, true)]
        );
        assert_eq!(
            pieces("a ![[sky.png|300]] b"),
            [
                Piece::Text("a "),
                wiki("sky.png", None, Some("300"), true),
                Piece::Text(" b"),
            ]
        );
    }

    #[test]
    fn what_is_not_a_wikilink_stays_text() {
        for text in [
            "[[]]", "[[ | x]]", "[[a\nb]]", "[[open", "a]] b", "[[a]b]]", "[single]",
        ] {
            let kept: Vec<Piece> = pieces(text);
            assert_eq!(kept, [Piece::Text(text)], "{text:?}");
        }
        // Of two `[[`, the second opens the link.
        assert_eq!(
            pieces("[[a [[b]]"),
            [Piece::Text("[[a "), wiki("b", None, None, false)]
        );
    }

    #[test]
    fn a_link_shows_its_label_else_its_target_and_heading() {
        let read = |inner: &str| Wiki::read(inner, false).unwrap();
        assert_eq!(read("note").text(), "note");
        assert_eq!(read("note|Our plan").text(), "Our plan");
        assert_eq!(read("note#Beds").text(), "note > Beds");
        assert_eq!(read("note#Garden#Beds").text(), "note > Garden > Beds");
        assert_eq!(read("#Beds").text(), "Beds");
        assert_eq!(read("note#Garden#Beds").heading(), Some("Beds"));
        assert_eq!(read("note#^a1b2").heading(), None);
        assert_eq!(read("note").heading(), None);
        assert_eq!(anchor("What's next?"), "whats-next");
        let image = |inner: &str| Wiki::read(inner, true).unwrap().alt();
        assert_eq!(image("sky.png|300"), "sky.png");
        assert_eq!(image("sky.png|300x200"), "sky.png");
        assert_eq!(image("sky.png|The sky"), "The sky");
    }

    #[test]
    fn a_link_is_written_so_that_the_reader_follows_it_to_its_file() {
        let link = link_to(Path::new("/v/50% done#2:a.md"), Some("beds"));
        assert_eq!(link, "/v/50%25 done%232%3Aa.md#beds");
        let (file, anchor) = link.split_once('#').unwrap();
        assert_eq!(crate::document::decode(file), "/v/50% done#2:a.md");
        assert_eq!(anchor, "beds");
        assert_eq!(
            crate::document::target(&link),
            crate::document::Target::Local
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let top = std::env::temp_dir().join(format!("rature-wiki-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(&top).unwrap();
        top
    }

    fn write(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "# A\n").unwrap();
    }

    #[test]
    fn a_wikilink_finds_its_file_from_the_note_then_the_vault_then_by_name() {
        let top = scratch("find");
        let vault = top.join("v");
        std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
        let notes = vault.join("notes");
        for file in [
            "notes/beside.md",
            "notes/board.canvas",
            "plans/root.md",
            "plans/v1.2.md",
            "far/deep/named.md",
            "notes/sub/named.md",
            "elsewhere/twice.md",
            "notes/twice.md",
        ] {
            write(&vault.join(file));
        }
        let finder = Finder::within(&notes, Some(&vault), &top);
        // From the note's folder, `.md` optional, another extension as written.
        assert_eq!(finder.find("beside"), Ok(notes.join("beside.md")));
        assert_eq!(finder.find("beside.md"), Ok(notes.join("beside.md")));
        assert_eq!(finder.find("board.canvas"), Ok(notes.join("board.canvas")));
        // From the vault's root; a dot in the name is not an extension.
        assert_eq!(finder.find("plans/root"), Ok(vault.join("plans/root.md")));
        assert_eq!(finder.find("/plans/root"), Ok(vault.join("plans/root.md")));
        assert_eq!(finder.find("plans/v1.2"), Ok(vault.join("plans/v1.2.md")));
        // By name, the nearest; by the end of its path; in any case.
        assert_eq!(finder.find("named"), Ok(notes.join("sub/named.md")));
        assert_eq!(
            finder.find("deep/named"),
            Ok(vault.join("far/deep/named.md"))
        );
        assert_eq!(finder.find("ROOT"), Ok(vault.join("plans/root.md")));
        assert_eq!(finder.find("twice"), Ok(notes.join("twice.md")));
        // Not found; a folder is no note.
        assert_eq!(finder.find("nowhere"), Err(Missing::Nowhere));
        assert_eq!(finder.find("plans"), Err(Missing::Nowhere));
        // Nothing out of the vault, by `..` or from the disk's root.
        write(&top.join("outside.md"));
        assert_eq!(finder.find("../../outside"), Err(Missing::Outside));
        assert_eq!(finder.find("../outside"), Err(Missing::Nowhere));
        assert_eq!(finder.find("/etc/hostname"), Err(Missing::Nowhere));
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_symbolic_link_out_of_the_vault_is_refused_and_one_inside_it_followed() {
        use std::os::unix::fs::symlink;
        let top = scratch("links");
        let vault = top.join("v");
        std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
        write(&vault.join("plans/root.md"));
        write(&vault.join("far/leak.md"));
        write(&top.join("private/secret.md"));
        symlink(top.join("private/secret.md"), vault.join("leak.md")).unwrap();
        symlink(top.join("private"), vault.join("away")).unwrap();
        symlink(vault.join("plans/root.md"), vault.join("alias.md")).unwrap();
        symlink(vault.join("plans"), vault.join("near")).unwrap();
        // The folder shown, wider than the vault, lets nothing more out of it.
        for shown in [None, Some(vault.as_path()), Some(top.as_path())] {
            let finder = Finder::within(&vault, shown, &top);
            // Refused, whatever other file has that name.
            assert_eq!(finder.find("leak"), Err(Missing::Outside));
            assert_eq!(finder.find_path("leak.md"), Err(Missing::Outside));
            assert_eq!(finder.find("away/secret"), Err(Missing::Outside));
            assert_eq!(finder.find("secret"), Err(Missing::Nowhere));
            assert!(!finder.shows(&vault.join("leak.md")));
            assert!(finder.why_outside().contains("outside the vault"));
            // Found by the link's own path.
            assert_eq!(finder.find("alias"), Ok(vault.join("alias.md")));
            assert_eq!(finder.find("near/root"), Ok(vault.join("near/root.md")));
            assert!(finder.shows(&vault.join("near/root.md")));
        }
        // A vault opened through a link to it holds its files.
        symlink(&vault, top.join("opened")).unwrap();
        let opened = top.join("opened");
        let finder = Finder::within(&opened, None, &top);
        assert_eq!(finder.find("alias"), Ok(opened.join("alias.md")));
        assert_eq!(finder.find("leak"), Err(Missing::Outside));
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_canvas_s_file_is_refused_out_of_its_vault_even_when_it_is_not_there() {
        use std::os::unix::fs::symlink;
        let top = scratch("bounds");
        let vault = top.join("v");
        write(&vault.join("plans/root.md"));
        write(&top.join("private/secret.md"));
        symlink(top.join("private"), vault.join("away")).unwrap();
        symlink(vault.join("plans"), vault.join("near")).unwrap();
        let out = [
            "away/secret.md",
            "away/gone.md",
            "../private/secret.md",
            "../gone.md",
        ];
        let within = [
            "near/root.md",
            "near/gone.md",
            "gone/gone.md",
            "plans/root.md",
        ];
        let refused = |bounds: &Bounds, file: &str| bounds.refuses(&vault.join(file));
        // Without a vault nor a folder shown, nothing says what holds the canvas.
        let alone = Bounds::new(&vault, None);
        for file in out.iter().chain(&within) {
            assert_eq!(refused(&alone, file), None, "{file}");
        }
        let shown = Bounds::new(&vault, Some(&vault));
        std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
        let held = Bounds::new(&vault, Some(&top));
        for (bounds, why) in [(&shown, "the folder shown"), (&held, "the vault")] {
            let why = format!("Not shown: it is outside {why}.");
            for file in out {
                assert_eq!(refused(bounds, file).as_ref(), Some(&why), "{file}");
            }
            for file in within {
                assert_eq!(refused(bounds, file), None, "{file}");
            }
        }
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn outside_a_vault_a_name_is_looked_for_in_the_folder_shown() {
        let top = scratch("shown");
        let shown = top.join("project");
        let notes = shown.join("docs/notes");
        write(&notes.join("a.md"));
        write(&shown.join("specs/plan.md"));
        let finder = Finder::within(&notes, Some(&shown), &top);
        assert_eq!(finder.find("plan"), Ok(shown.join("specs/plan.md")));
        // A path up from the note, inside the folder shown.
        assert_eq!(
            finder.find("../../specs/plan"),
            Ok(shown.join("specs/plan.md"))
        );
        // Nor out of it through a symbolic link.
        write(&top.join("outside.md"));
        std::os::unix::fs::symlink(top.join("outside.md"), notes.join("leak.md")).unwrap();
        std::os::unix::fs::symlink(shown.join("specs"), notes.join("near")).unwrap();
        assert_eq!(finder.find("leak"), Err(Missing::Outside));
        assert_eq!(finder.find("near/plan"), Ok(notes.join("near/plan.md")));
        assert!(finder.why_outside().contains("outside the folder shown"));
        // Without the folder shown, only the note's own folder.
        let alone = Finder::within(&notes, None, &top);
        assert_eq!(alone.find("plan"), Err(Missing::Nowhere));
        assert_eq!(alone.find("a"), Ok(notes.join("a.md")));
        assert_eq!(alone.find("leak"), Err(Missing::Outside));
        // But an image's address may lead beside it: nothing says what holds the note.
        assert!(alone.shows(&shown.join("specs/plan.md")));
        // A folder shown that does not hold the note is not searched.
        let other = Finder::within(&notes, Some(&top.join("other")), &top);
        assert_eq!(other.find("plan"), Err(Missing::Nowhere));
        std::fs::remove_dir_all(top).unwrap();
    }
}
