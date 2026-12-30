use std::cell::Cell;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use gpui_kit::{Image, ImageFormat};
use merman::svg::SvgPipeline;
use merman::{
    MermaidEngine, OperationControl, RenderOutput, RenderRequest, Renderer,
    SourcePresentationConfig, SvgRequest,
};

use crate::document::Picture;
use crate::math::Sharp;
use crate::render::hex;
use gpui_design_system::Palette;

/// GPUI draws an SVG at its own size: drawn this many times larger and shown at its size, it
/// stays sharp on a scaled screen.
pub const SCALE: f32 = 2.0;

/// How thick Mermaid's thinnest lines are, in pixels: an arrow's, a box's border.
const THINNEST: f32 = 1.0;

/// The theme's colours a diagram is drawn in, as `#rrggbb`.
#[derive(Clone)]
pub struct Colors {
    pub dark: bool,
    /// The font family its labels ask for: the text's own (`config.font`).
    pub font: String,
    pub background: String,
    pub fill: String,
    pub border: String,
    pub text: String,
    pub line: String,
}

impl Colors {
    pub fn of(p: &Palette) -> Self {
        Self {
            dark: p.bg.l < 0.5,
            font: gpui_design_system::typography::UI.into(),
            background: hex(p.bg),
            fill: hex(p.card),
            border: hex(p.line2),
            text: hex(p.text),
            line: hex(p.mute),
        }
    }
}

/// The longest diagram drawn, in bytes: Mermaid's own limit.
const LONGEST: usize = 50_000;
/// How long merman may take on a diagram. It looks at the clock between steps, so a step that
/// never ends is not cut short.
const PATIENCE: Duration = Duration::from_secs(5);

/// Draws `source` in the colours of the theme.
pub fn render(source: &str, colors: &Colors) -> Result<Picture, String> {
    if source.len() > LONGEST {
        return Err(format!(
            "The diagram is too long to draw ({} KB, at most {} KB)",
            source.len() / 1000,
            LONGEST / 1000
        ));
    }
    guard("diagram", source, || draw(source, colors))
}

fn draw(source: &str, colors: &Colors) -> Result<Picture, String> {
    let site = SourcePresentationConfig::from_value(serde_json::json!({
        "theme": "base",
        "fontFamily": format!("{}, sans-serif", colors.font),
        "themeVariables": {
            "darkMode": colors.dark,
            "background": colors.background,
            "primaryColor": colors.fill,
            "secondaryColor": colors.fill,
            "tertiaryColor": colors.fill,
            "primaryBorderColor": colors.border,
            "primaryTextColor": colors.text,
            "textColor": colors.text,
            "lineColor": colors.line,
            "edgeLabelBackground": colors.background,
            "clusterBkg": "transparent",
            "clusterBorder": colors.border,
        }
    }));
    let renderer =
        Renderer::new().with_presentation_engine(MermaidEngine::new().with_site_config(site));
    // GPUI draws SVG with resvg, which shows no HTML labels: this pipeline turns them into text.
    let request = SvgRequest {
        pipeline: Some(SvgPipeline::resvg_safe()),
        ..SvgRequest::default()
    };
    let output = renderer
        .render(RenderRequest::svg(
            source,
            OperationControl::new().with_deadline(PATIENCE),
            request,
        ))
        .map_err(|e| e.to_string())?;
    let RenderOutput::Svg(Some(svg)) = output else {
        return Err("Not a Mermaid diagram".into());
    };
    let svg = svg.svg();
    let (width, height) = size(svg).ok_or("The diagram has no size")?;
    let scaled = svg.replacen(
        "width=\"100%\"",
        &format!("width=\"{}\" height=\"{}\"", width * SCALE, height * SCALE),
        1,
    );
    let mut picture = picture(scaled, width, height);
    picture.sharp = Some(Arc::new(Sharp::of_lines(THINNEST)));
    Ok(picture)
}

thread_local! {
    /// Set while a guarded library draws: its panics are said once by `guard`, not by the hook.
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// Runs `draw`, a library's drawing of `source`, and turns its panic into an error: a formula or
/// a diagram a library cannot handle must not take the window down. The panic is told on stderr
/// once per source, however often it is drawn again.
pub fn guard<T>(
    what: &str,
    source: &str,
    draw: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !QUIET.with(Cell::get) {
                previous(info);
            }
        }));
    });
    let was = QUIET.replace(true);
    let drawn = std::panic::catch_unwind(AssertUnwindSafe(draw));
    QUIET.set(was);
    drawn.unwrap_or_else(|panic| {
        let message = panic
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("no reason given");
        if first_panic(what, source) {
            eprintln!("rature: a {what} could not be drawn, its library failed: {message}");
        }
        Err(format!("This {what} could not be drawn: {message}"))
    })
}

/// True the first time `source` panics.
fn first_panic(what: &str, source: &str) -> bool {
    static SEEN: Mutex<Option<HashSet<u64>>> = Mutex::new(None);
    let mut hasher = DefaultHasher::new();
    (what, source).hash(&mut hasher);
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let seen = seen.get_or_insert_with(HashSet::new);
    if seen.len() > 1000 {
        seen.clear();
    }
    seen.insert(hasher.finish())
}

/// The width and height of the root `viewBox`.
fn size(svg: &str) -> Option<(f32, f32)> {
    let start = svg.find("viewBox=\"")? + "viewBox=\"".len();
    let end = start + svg[start..].find('"')?;
    let mut numbers = svg[start..end].split_whitespace().skip(2);
    Some((numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?))
}

pub fn picture(svg: String, width: f32, height: f32) -> Picture {
    Picture {
        image: Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())),
        width,
        height,
        depth: 0.,
        sharp: None,
        at: None,
    }
}

/// A diagram of four boxes, one under the other.
#[cfg(test)]
pub const DOWN: &str =
    "flowchart TD\n    A[One] --> B[Two]\n    B -.-> C[Three]\n    C ==> D[Four]";

/// [`DOWN`] as a window of the default config draws it.
#[cfg(test)]
pub fn down() -> Picture {
    let colors = Colors {
        font: crate::config::Config::default().font,
        ..Colors::of(&Palette::base())
    };
    render(DOWN, &colors).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_panic_becomes_an_error() {
        let drawn: Result<(), String> = guard("diagram", "graph TD; boom", || panic!("boom"));
        assert_eq!(drawn.unwrap_err(), "This diagram could not be drawn: boom");
        let drawn: Result<(), String> = guard("formula", "\\x", || panic!("{} {}", "at", 3));
        assert_eq!(drawn.unwrap_err(), "This formula could not be drawn: at 3");
        assert_eq!(guard("formula", "x", || Ok(2)), Ok(2));
    }

    #[test]
    fn a_panic_is_told_once_per_source() {
        assert!(first_panic("diagram", "once-a"));
        assert!(!first_panic("diagram", "once-a"));
        assert!(first_panic("formula", "once-a"));
    }

    fn colors() -> Colors {
        Colors {
            dark: false,
            font: "Geist".into(),
            background: "#ffffff".into(),
            fill: "#eeeeee".into(),
            border: "#888888".into(),
            text: "#000000".into(),
            line: "#444444".into(),
        }
    }

    /// merman bounds what it nests (256), which a worker's stack holds.
    #[test]
    fn a_diagram_nested_deep_is_drawn_or_refused() {
        let nested = |levels: usize| {
            let open: Vec<String> = (0..levels).map(|n| format!("subgraph s{n}")).collect();
            let source = format!(
                "graph TD\n{}\nA-->B\n{}",
                open.join("\n"),
                "end\n".repeat(levels)
            );
            render(&source, &colors())
        };
        // Drawn, or given up on a slow machine: the process is still there.
        let _ = nested(200);
        assert!(nested(2000).is_err());
    }

    #[test]
    fn a_huge_diagram_is_refused_before_drawing() {
        let huge = format!("graph TD\n{}", "A-->B\n".repeat(LONGEST / 6 + 1));
        let error = render(&huge, &colors()).err().expect("too long");
        assert!(error.contains("too long"), "{error}");
    }

    /// Device pixels per pixel a diagram is seen at: shrunk to the page or in a card zoomed out,
    /// at its size, zoomed in, on a scaled screen.
    const SIZES: [f32; 10] = [0.4, 0.5, 0.66, 0.75, 0.9, 1., 1.25, 1.5, 2., 3.];
    /// The grey of the page and of the lines on it, from 0 to 1: the dark theme's.
    const PAGE: f32 = 20. / 255.;
    const LINE: f32 = 163. / 255.;
    /// How much of a line's contrast with the page it is seen at, at least.
    const SEEN: f32 = 0.35;

    /// A diagram as the screen shows it, and its edges.
    struct Shown {
        picture: Picture,
        tree: usvg::Tree,
    }

    impl Shown {
        fn new(source: &str) -> Self {
            let colors = Colors {
                dark: true,
                background: "#141414".into(),
                fill: "#1b1b1b".into(),
                border: "#2e2e2e".into(),
                text: "#ffffff".into(),
                line: "#a3a3a3".into(),
                ..colors()
            };
            let picture = render(source, &colors).unwrap();
            let options = usvg::Options::default();
            let tree = usvg::Tree::from_data(picture.image.bytes(), &options).unwrap();
            Self { picture, tree }
        }

        /// The points each edge goes through, in pixels of the diagram at its size: none of its
        /// arrow's, which has no id.
        fn edges(&self) -> Vec<Vec<(f32, f32)>> {
            fn walk(group: &usvg::Group, edges: &mut Vec<Vec<(f32, f32)>>) {
                for node in group.children() {
                    match node {
                        usvg::Node::Group(group) => walk(group, edges),
                        usvg::Node::Path(path) if path.id().contains("-edge-") => {
                            use usvg::tiny_skia_path::PathSegment::*;
                            let points = path.data().segments().filter_map(|s| match s {
                                MoveTo(p) | LineTo(p) | QuadTo(_, p) | CubicTo(_, _, p) => Some(p),
                                Close => None,
                            });
                            let placed = points.map(|mut p| {
                                path.abs_transform().map_point(&mut p);
                                (p.x / SCALE, p.y / SCALE)
                            });
                            edges.push(placed.collect());
                        }
                        _ => {}
                    }
                }
            }
            let mut edges = Vec::new();
            walk(self.tree.root(), &mut edges);
            edges
        }

        /// How much of a line's contrast with the page is seen around each of `points`, the
        /// diagram shown at `size`.
        fn contrasts(&self, size: f32, points: &[(f32, f32)]) -> Vec<f32> {
            let (width, pixels) = crate::math::on_screen(&self.picture, size);
            let around = |at: f32| {
                let at = (at * size).floor() as usize;
                at.saturating_sub(1)..at + 2
            };
            let contrast = |x: usize, y: usize| {
                let [grey, _, _, alpha] = pixels.get(y * width + x).copied().unwrap_or_default();
                (grey - PAGE) * alpha / (LINE - PAGE)
            };
            let seen = |(x, y): &(f32, f32)| {
                around(*y)
                    .flat_map(|y| around(*x).map(move |x| (x, y)))
                    .map(|(x, y)| contrast(x, y))
                    .fold(0., f32::max)
            };
            points.iter().map(seen).collect()
        }
    }

    /// The straight edge of two boxes, joined by `arrow`, is seen along its whole length at every
    /// size, but for the gaps of a dotted one.
    fn is_seen(direction: &str, arrow: &str) {
        let source = format!("flowchart {direction}\nA[One] {arrow} B[Two]");
        let shown = Shown::new(&source);
        let svg = std::str::from_utf8(shown.picture.image.bytes()).unwrap();
        let edges = shown.edges();
        assert_eq!(edges.len(), 1, "{svg}");
        let (from, to) = (edges[0][0], *edges[0].last().unwrap());
        let (across, down) = (to.0 - from.0, to.1 - from.1);
        assert!(across.abs().min(down.abs()) < 0.01, "not straight: {svg}");
        assert!(across.max(down) > 20., "short: {svg}");
        // Away from the boxes and from the arrow.
        let points: Vec<(f32, f32)> = (10..=70)
            .map(|part| part as f32 / 100.)
            .map(|t| (from.0 + across * t, from.1 + down * t))
            .collect();
        let mut lost = Vec::new();
        for size in SIZES {
            let contrasts = shown.contrasts(size, &points);
            let seen = contrasts.iter().filter(|c| **c >= SEEN).count();
            let wanted = if arrow == "-.->" {
                points.len() / 3
            } else {
                points.len()
            };
            if seen < wanted {
                let most = contrasts.iter().copied().fold(0., f32::max);
                lost.push(format!("at {size}: {seen} of {wanted}, {most:.2} at most"));
            }
        }
        assert!(lost.is_empty(), "{source}: {lost:#?}\n{svg}");
    }

    #[test]
    fn a_horizontal_arrow_has_its_line() {
        is_seen("LR", "-->");
    }

    #[test]
    fn a_vertical_arrow_has_its_line() {
        is_seen("TD", "-->");
    }

    #[test]
    fn a_dotted_arrow_has_its_line() {
        is_seen("LR", "-.->");
        is_seen("TD", "-.->");
    }

    #[test]
    fn a_thick_arrow_has_its_line() {
        is_seen("LR", "==>");
        is_seen("TD", "==>");
    }

    #[test]
    fn slanted_and_curved_edges_stay_where_they_are() {
        let shown = Shown::new("flowchart LR\nA --> B\nA --> C\nB --> D\nC --> D");
        let edges = shown.edges();
        assert_eq!(edges.len(), 4);
        for edge in edges {
            let points = &edge[1..edge.len() - 1];
            assert!(points.iter().any(|p| (p.1 - edge[0].1).abs() > 1.));
            for size in SIZES {
                let contrasts = shown.contrasts(size, points);
                assert!(
                    contrasts.iter().all(|c| *c >= SEEN),
                    "at {size}: {contrasts:?}"
                );
            }
        }
    }
}
