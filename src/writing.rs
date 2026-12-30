//! The writing guide, `docs/writing.md`: what Rature draws of a note or a canvas written for it,
//! for the people and the agents who write them. Built into the binary, which prints it for
//! `rature --help-writing`; each of its examples is checked by a test against what Rature reads
//! of it.

/// The guide, as `docs/writing.md` holds it.
pub const GUIDE: &str = include_str!("../docs/writing.md");

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};

    use super::GUIDE;
    use crate::canvas::Canvas;
    use crate::canvas_files::{self, Preview};
    use crate::canvas_sketch::Style;
    use crate::canvas_view::{CanvasFile, CardKind, Tint};
    use crate::document::{self, Alert, Block, Document, Draw, ImageFile, Inline, Script, Target};
    use crate::embed::Embedded;
    use crate::{animation, canvas_caption, embed, formats, highlight};

    const INK: &str = "#000000";

    /// What an example of the guide is, by its fence's info string.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Kind {
        /// `markdown example`: the text of a note, `garden/page.md`.
        Markdown,
        /// `json canvas`: a canvas, in `garden/boards/`.
        Canvas,
        /// `json ops`: operations of `rature canvas edit`, on the canvas of the example before.
        Ops,
    }

    /// An example of the guide: its text, and what the line `Shows:` after it says it shows.
    struct Example {
        kind: Kind,
        /// Its fence's line in the guide, from 1.
        line: usize,
        source: String,
        shows: Vec<String>,
    }

    /// The examples of `guide`, in order. Each is a fenced block whose info string names its kind,
    /// followed by a paragraph that starts with `Shows:` and lists what it shows, `; ` between
    /// them, or `nothing`. A fence of another kind is no example, and is skipped whole.
    fn examples(guide: &str) -> Vec<Example> {
        let lines: Vec<&str> = guide.lines().collect();
        let mut out = Vec::new();
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at];
            let ticks = line.len() - line.trim_start_matches('`').len();
            if ticks < 3 {
                at += 1;
                continue;
            }
            let fence = &line[..ticks];
            let kind = match line[ticks..].trim() {
                "markdown example" => Some(Kind::Markdown),
                "json canvas" => Some(Kind::Canvas),
                "json ops" => Some(Kind::Ops),
                _ => None,
            };
            let open = at;
            let close = lines[open + 1..]
                .iter()
                .position(|line| line.trim_end() == fence)
                .map(|found| open + 1 + found)
                .unwrap_or_else(|| panic!("line {}: a fence never closed", open + 1));
            at = close + 1;
            let Some(kind) = kind else {
                continue;
            };
            let source = lines[open + 1..close]
                .iter()
                .map(|line| format!("{line}\n"))
                .collect();
            while lines.get(at).is_some_and(|line| line.trim().is_empty()) {
                at += 1;
            }
            let mut said = String::new();
            while let Some(line) = lines.get(at).filter(|line| !line.trim().is_empty()) {
                said.push_str(line.trim());
                said.push(' ');
                at += 1;
            }
            let said = said.strip_prefix("Shows:").unwrap_or_else(|| {
                panic!(
                    "line {}: an example is followed by what it shows, `Shows: ...`",
                    open + 1
                )
            });
            let shows = said
                .trim()
                .trim_end_matches('.')
                .split("; ")
                .map(|claim| claim.trim().to_string())
                .collect();
            out.push(Example {
                kind,
                line: open + 1,
                source,
                shows,
            });
        }
        out
    }

    /// A PNG of `width` by `height` grey pixels.
    fn png(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder as _;
        let mut encoded = Vec::new();
        let pixels = vec![0u8; (width * height) as usize];
        image::codecs::png::PngEncoder::new(&mut encoded)
            .write_image(&pixels, width, height, image::ExtendedColorType::L8)
            .unwrap();
        encoded
    }

    /// The canvas `garden/board.canvas`: two cards and an edge.
    const BOARD: &str = r#"{"nodes":[{"id":"a","type":"text","text":"Seeds","x":0,"y":0,"width":200,"height":100},{"id":"b","type":"text","text":"Beds","x":300,"y":0,"width":200,"height":100}],"edges":[{"id":"e","fromNode":"a","toNode":"b"}]}"#;

    /// A folder of the test's own, holding the vault `garden/` the guide's examples are written
    /// in, as the guide says it is.
    fn garden(name: &str) -> (PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("rature-writing-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let garden = root.join("garden");
        for folder in [".obsidian", "seeds", "boards"] {
            std::fs::create_dir_all(garden.join(folder)).unwrap();
        }
        let write = |file: &str, bytes: &[u8]| std::fs::write(garden.join(file), bytes).unwrap();
        write(
            "plan.md",
            b"# Plan\n\n## Raised beds\n\nFour beds, a metre wide.\n\n## Tools\n\nA spade and a fork.\n",
        );
        write("seeds/tomato.md", b"# Tomato\n\nSow in March.\n");
        write("board.canvas", BOARD.as_bytes());
        write("sky.png", &png(4, 2));
        use animation::samples::{GREEN, RED, gif};
        write("sprout.gif", &gif(2, 2, &[(RED, 100), (GREEN, 100)]));
        (root, garden)
    }

    /// `link` as the guide writes it: from the vault's root when it leads into it.
    fn relative(link: &str, garden: &Path) -> String {
        let decoded = document::decode(link);
        let root = format!("{}/", garden.display());
        match decoded.strip_prefix(&root) {
            Some(inside) => inside.to_string(),
            None => link.to_string(),
        }
    }

    fn image(alt: &str, file: Option<&ImageFile>) -> String {
        match file.map(|file| &file.draw) {
            None => format!("image `{alt}` shown as its address"),
            Some(Draw::Image(_)) => format!("image `{alt}`"),
            Some(Draw::Frames(_)) => format!("animated image `{alt}`"),
            Some(Draw::Refused(_)) => format!("image `{alt}` not drawn"),
        }
    }

    /// What a note shows, as the guide's `Shows:` says it, block by block.
    fn shown(doc: &Document, garden: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for block in &doc.blocks {
            block_shown(block, garden, &mut out);
        }
        out
    }

    fn block_shown(block: &Block, garden: &Path, out: &mut Vec<String>) {
        match block {
            Block::Heading(level, inlines) => {
                out.push(format!(
                    "heading {level} `{}`",
                    document::plain_inlines(inlines)
                ));
                inlines_shown(inlines, garden, out);
            }
            Block::Paragraph(inlines) => {
                out.push(format!("paragraph `{}`", document::plain_inlines(inlines)));
                inlines_shown(inlines, garden, out);
            }
            Block::Code { lang, text, .. } => out.push(match lang.as_deref() {
                Some(lang) if highlight::highlight(lang, text, true).is_some() => {
                    format!("code `{lang}`, coloured")
                }
                Some(lang) => format!("code `{lang}`, plain"),
                None => "code, plain".into(),
            }),
            Block::Picture(_) => out.push("formula".into()),
            Block::Diagram(source, _) => {
                let colors = crate::diagram::Colors::of(&gpui_design_system::Palette::base());
                out.push(match crate::diagram::render(source, &colors) {
                    Ok(_) => "diagram".into(),
                    Err(_) => "broken diagram".into(),
                });
            }
            Block::Broken { .. } => out.push("broken formula".into()),
            Block::List {
                ordered,
                start,
                items,
            } => {
                out.push(match ordered {
                    true => format!("numbered list from {start}"),
                    false => "list".into(),
                });
                for item in items {
                    let text = item.blocks.first().map(document::plain).unwrap_or_default();
                    out.push(match item.checked {
                        Some(true) => format!("task done `{text}`"),
                        Some(false) => format!("task open `{text}`"),
                        None => format!("item `{text}`"),
                    });
                    for block in &item.blocks {
                        block_shown(block, garden, out);
                    }
                }
            }
            Block::Quote(blocks) => {
                out.push("quote".into());
                blocks.iter().for_each(|b| block_shown(b, garden, out));
            }
            Block::Alert(kind, blocks) => {
                let kind = match kind {
                    Alert::Note => "Note",
                    Alert::Tip => "Tip",
                    Alert::Important => "Important",
                    Alert::Warning => "Warning",
                    Alert::Caution => "Caution",
                };
                out.push(format!("alert {kind}"));
                blocks.iter().for_each(|b| block_shown(b, garden, out));
            }
            Block::Table(rows) => {
                let columns = rows.first().map_or(0, Vec::len);
                out.push(format!("table {} rows {columns} columns", rows.len()));
                for cell in rows.iter().flatten() {
                    inlines_shown(cell, garden, out);
                }
            }
            Block::FrontMatter(pairs) => {
                for (key, value) in pairs {
                    out.push(match value.as_str() {
                        "" => format!("front matter `{key}`, empty"),
                        value => format!("front matter `{key}`: `{value}`"),
                    });
                }
            }
            Block::Footnote { label, blocks } => {
                out.push(format!("footnote `{label}`"));
                blocks.iter().for_each(|b| block_shown(b, garden, out));
            }
            Block::Details {
                open,
                summary,
                blocks,
                ..
            } => {
                let state = if *open { "open" } else { "folded" };
                let name = document::plain_inlines(summary);
                out.push(format!("section `{name}`, {state}"));
                inlines_shown(summary, garden, out);
                blocks.iter().for_each(|b| block_shown(b, garden, out));
            }
            Block::Image { alt, file, .. } => out.push(image(alt, file.as_ref())),
            Block::Rule => out.push("rule".into()),
            Block::Embed(embed) => {
                let name = embed.name();
                match &embed.shown {
                    Embedded::Image(file) => {
                        out.push(format!("embedded {}", image(&embed.target, Some(file))))
                    }
                    Embedded::Note {
                        doc,
                        blocks,
                        missing,
                        ..
                    } => {
                        out.push(match missing {
                            true => format!("embedded note `{name}`, all of it"),
                            false => format!("embedded note `{name}`"),
                        });
                        let mut inside = Vec::new();
                        for block in &doc.blocks[blocks.clone()] {
                            block_shown(block, garden, &mut inside);
                        }
                        out.extend(
                            inside
                                .into_iter()
                                .map(|said| format!("in `{name}`: {said}")),
                        );
                    }
                    Embedded::Canvas { file, .. } => out.push(format!(
                        "embedded canvas `{}` of {} cards",
                        embed.target,
                        file.cards.len()
                    )),
                    Embedded::Broken(_) => out.push(format!("embed `{name}` not shown")),
                    Embedded::Unread => out.push(format!("embed `{name}` not read")),
                }
            }
        }
    }

    fn inlines_shown(inlines: &[Inline], garden: &Path, out: &mut Vec<String>) {
        // A link's text cut by the marks inside it is one link.
        let mut links: Vec<(String, &Inline)> = Vec::new();
        let mut linked = false;
        for inline in inlines {
            match inline {
                Inline::Math(_) => out.push("inline formula".into()),
                Inline::Image { alt, file, .. } => {
                    out.push(format!("{} among text", image(alt, file.as_ref())))
                }
                Inline::Text(text, marks) => {
                    if text == "\n" {
                        out.push("line break".into());
                    }
                    for (mark, name) in [
                        (marks.strong, "bold"),
                        (marks.emphasis, "italic"),
                        (marks.strike, "struck"),
                        (marks.code, "inline code"),
                        (marks.highlight, "highlighted"),
                        (marks.underline, "underlined"),
                        (marks.script == Some(Script::Sub), "below the line"),
                        (marks.script == Some(Script::Sup), "above the line"),
                    ] {
                        if mark {
                            out.push(format!("{name} `{text}`"));
                        }
                    }
                }
            }
            match inline {
                Inline::Text(text, marks) if marks.link.is_some() => {
                    match links.last_mut() {
                        Some((joined, Inline::Text(_, last)))
                            if linked && last.link == marks.link =>
                        {
                            joined.push_str(text)
                        }
                        _ => links.push((text.clone(), inline)),
                    }
                    linked = true;
                }
                _ => linked = false,
            }
        }
        for (text, inline) in links {
            let Inline::Text(_, marks) = inline else {
                continue;
            };
            let link = marks.link.as_deref().unwrap_or_default();
            out.push(match (&marks.wiki, document::target(link)) {
                (Some(_), _) if marks.broken => format!("broken wikilink `{text}`"),
                (Some(_), _) => format!("wikilink `{text}` to `{}`", relative(link, garden)),
                (None, _) if marks.sup => format!("footnote reference `{text}`"),
                (None, Target::Web) => format!("web link `{text}` to `{link}`"),
                (None, Target::Foreign) => format!("link `{text}` to `{link}`, not opened"),
                (None, Target::Local) if marks.broken => format!("broken link `{text}`"),
                (None, Target::Local) => {
                    format!("link `{text}` to `{}`", relative(link, garden))
                }
            });
        }
    }

    /// What a canvas shows, as the guide's `Shows:` says it, its ids named by `names` when they
    /// are there (the refs of the operations that added them).
    fn canvas_shown(
        text: &str,
        folder: &Path,
        garden: &Path,
        names: &HashMap<String, String>,
    ) -> Vec<String> {
        let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
        let canvas = Canvas::read(text);
        let mut out: Vec<String> = canvas
            .problems()
            .iter()
            .map(|problem| format!("invalid: {problem}"))
            .collect();
        let Some(file) = CanvasFile::read(text, INK, Some(folder)) else {
            out.push("not a canvas".into());
            return out;
        };
        let bounds = file.bounds.as_ref();
        let on_board: HashSet<&str> = file.cards.iter().map(|card| card.id.as_str()).collect();
        for node in canvas.nodes() {
            if let Some(id) = node.id().filter(|id| !on_board.contains(id)) {
                out.push(format!("`{}` left off the board", name(id)));
            }
        }
        for card in &file.cards {
            let id = name(&card.id);
            match &card.kind {
                CardKind::Text(doc) => {
                    out.push(format!("text card `{id}`"));
                    let inside = shown(doc, garden);
                    out.extend(inside.into_iter().map(|said| format!("in `{id}`: {said}")));
                }
                CardKind::Group => out.push(format!("group `{id}` labelled `{}`", card.title)),
                CardKind::Link => out.push(format!("link card `{id}` to `{}`", card.title)),
                CardKind::Other => {
                    out.push(format!("card `{id}` of unknown type `{}`", card.title))
                }
                CardKind::File(file) => {
                    let preview = file
                        .path
                        .as_deref()
                        .map(|path| canvas_files::read_within(path, INK, bounds));
                    let what = match &preview {
                        Some(Preview::Markdown(_)) => "note",
                        Some(Preview::Image(_, _, Some(_))) => "animated image",
                        Some(Preview::Image(..)) => "image",
                        Some(Preview::Missing) | None => "missing",
                        Some(Preview::Folder) => "folder",
                        Some(Preview::Refused(_)) => "refused",
                        Some(Preview::Other) => "other",
                        Some(Preview::Unread(_)) => "unread",
                    };
                    let path = file
                        .path
                        .as_deref()
                        .map(|path| relative(&path.to_string_lossy(), garden))
                        .unwrap_or_default();
                    out.push(format!("{what} card `{id}` of `{path}`"));
                    if let (Some(Preview::Markdown(doc)), Some(subpath)) = (&preview, &file.subpath)
                    {
                        out.push(match canvas_files::section(doc, Some(subpath)).missing {
                            true => format!("`{id}` shows all of its note"),
                            false => format!("`{id}` cut to `{subpath}`"),
                        });
                    }
                }
            }
            if let Some(background) = &card.background {
                let background = relative(&background.to_string_lossy(), garden);
                out.push(format!("`{id}` on `{background}`"));
            }
            if let Some(caption) = &card.caption {
                out.push(format!("caption `{caption}` under `{id}`"));
            }
            style_and_tint(&id, card.style, card.tint.as_ref(), &mut out);
        }
        let drawn: HashSet<&str> = file.edges.iter().map(|edge| edge.id.as_str()).collect();
        for edge in &file.edges {
            let id = name(&edge.id);
            out.push(format!("edge `{id}`"));
            if let Some(label) = &edge.label {
                out.push(format!("edge `{id}` labelled `{label}`"));
            }
            style_and_tint(&id, edge.style, edge.tint.as_ref(), &mut out);
        }
        for edge in canvas.edges() {
            if let Some(id) = edge.id().filter(|id| !drawn.contains(id)) {
                out.push(format!("edge `{}` not drawn", name(id)));
            }
        }
        for stroke in canvas.strokes() {
            out.push(format!(
                "stroke `{}`",
                name(stroke.id().unwrap_or_default())
            ));
        }
        out
    }

    fn style_and_tint(id: &str, style: Option<Style>, tint: Option<&Tint>, out: &mut Vec<String>) {
        match style {
            Some(Style::Draw) => out.push(format!("`{id}` drawn by hand")),
            Some(Style::Clean) => out.push(format!("`{id}` ruled")),
            None => {}
        }
        match tint {
            Some(Tint::Preset(n)) => out.push(format!("`{id}` in colour {n}")),
            Some(Tint::Rgb([r, g, b])) => out.push(format!("`{id}` in `#{r:02x}{g:02x}{b:02x}`")),
            None => {}
        }
    }

    /// Whether what an example shows, `shown`, holds each thing its guide says it shows.
    fn check(example: &Example, shown: &[String]) {
        if example.shows == ["nothing"] {
            assert!(
                shown.is_empty(),
                "line {}: shows {shown:#?}, not nothing",
                example.line
            );
            return;
        }
        for claim in &example.shows {
            assert!(
                shown.contains(claim),
                "line {}: the guide says it shows {claim:?}; it shows {shown:#?}",
                example.line
            );
        }
    }

    #[test]
    fn each_example_of_the_guide_shows_what_the_guide_says() {
        let (root, garden) = garden("examples");
        let boards = garden.join("boards");
        let mut canvas: Option<String> = None;
        let examples = examples(GUIDE);
        for example in &examples {
            let shown = match example.kind {
                Kind::Markdown => {
                    let page = garden.join("page.md");
                    let doc = document::parse_page(&example.source, INK, &page, None);
                    shown(&doc, &garden)
                }
                Kind::Canvas => {
                    canvas = Some(example.source.clone());
                    canvas_shown(&example.source, &boards, &garden, &HashMap::new())
                }
                Kind::Ops => {
                    let before = canvas.as_deref().unwrap_or_else(|| {
                        panic!("line {}: no canvas before these operations", example.line)
                    });
                    let (after, printed) =
                        crate::canvas_cli_edit::replayed(before, &example.source, &boards)
                            .unwrap_or_else(|error| {
                                panic!("line {}: refused: {error}", example.line)
                            });
                    let names: HashMap<String, String> = printed["created"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(name, id)| Some((id.as_str()?.to_string(), name.clone())))
                        .collect();
                    let mut shown = canvas_shown(&after, &boards, &garden, &names);
                    for (key, said) in [("changed", "changed"), ("deleted", "deleted")] {
                        for id in printed[key].as_array().into_iter().flatten() {
                            let id = id.as_str().unwrap_or_default();
                            let id = names.get(id).map_or(id, String::as_str);
                            shown.push(format!("{said} `{id}`"));
                        }
                    }
                    shown
                }
            };
            check(example, &shown);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_guide_has_examples_of_notes_canvases_and_operations() {
        let examples = examples(GUIDE);
        let count = |kind: Kind| examples.iter().filter(|e| e.kind == kind).count();
        assert!(count(Kind::Markdown) >= 20, "{}", count(Kind::Markdown));
        assert!(count(Kind::Canvas) >= 1);
        assert!(count(Kind::Ops) >= 1);
        for example in &examples {
            assert!(
                example.shows.iter().all(|claim| !claim.is_empty()),
                "line {}: an empty claim",
                example.line
            );
        }
    }

    #[test]
    fn an_example_says_what_it_shows_or_the_guide_is_refused() {
        let guide = "Text.\n\n```markdown example\n# A\n```\n\nShows: heading 1 `A`; \
                     paragraph\n`B`.\n\n```sh\nShows: no example\n```\n\n````markdown example\n\
                     ```rust\nfn main() {}\n```\n````\nShows: nothing\n";
        let found = examples(guide);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].source, "# A\n");
        assert_eq!(found[0].shows, ["heading 1 `A`", "paragraph `B`"]);
        assert_eq!(found[1].source, "```rust\nfn main() {}\n```\n");
        assert_eq!(found[1].shows, ["nothing"]);
        let silent = std::panic::catch_unwind(|| examples("```markdown example\n# A\n```\n\nA.\n"));
        assert!(silent.is_err(), "an example says what it shows");
    }

    #[test]
    fn the_languages_the_guide_names_are_coloured() {
        let line = GUIDE
            .lines()
            .find(|line| line.starts_with("Coloured languages include"))
            .expect("the guide names the languages it colours");
        let names: Vec<&str> = line.split('`').skip(1).step_by(2).collect();
        assert!(names.len() >= 10, "{names:?}");
        for name in names {
            assert!(
                highlight::highlight(name, "x\n", true).is_some(),
                "{name} is not coloured"
            );
        }
    }

    #[test]
    fn the_bounds_the_guide_gives_are_the_code_s() {
        let mib = 1024 * 1024;
        let side = canvas_files::MOST_PIXELS;
        assert_eq!(animation::MOST_PIXELS, u64::from(side) * u64::from(side));
        for said in [
            format!("{side} pixels a side"),
            format!("{side} by {side} pixels"),
            format!("{} frames", animation::MOST_FRAMES),
            format!("{} MiB", formats::LARGEST / mib),
            format!("{} MiB", document::IMAGES_MOST / mib),
            format!("{} notes and canvases", embed::MOST_FILES),
            format!("{} MiB of them", embed::MOST_BYTES / mib),
            format!("{} canvases", embed::MOST_BOARDS),
            format!("{} deep", embed::MOST_DEPTH),
            format!("nest {} deep at most", crate::nesting::MOST),
            format!("{} in a note embedded", crate::nesting::MOST_EMBEDDED),
            format!("{} characters", canvas_caption::MOST),
        ] {
            assert!(GUIDE.contains(&said), "the guide does not say {said:?}");
        }
    }

    #[test]
    fn the_guide_names_rature_s_own_fields_as_the_code_does() {
        let sketch = crate::canvas_sketch::FIELD;
        for said in [
            format!("\"{sketch}\": \"{}\"", Style::Draw.name()),
            format!("\"{sketch}\": \"{}\"", Style::Clean.name()),
            format!("\"{}\": \"", canvas_caption::FIELD),
            "\"rature\": {\"strokes\": [".to_string(),
        ] {
            assert!(GUIDE.contains(&said), "the guide does not say {said}");
        }
    }
}
