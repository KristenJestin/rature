//! What changed in a canvas since it was last read (or since its last commit), as the board
//! shows it. Worked out off the main thread from [`model::compare`]: each text card whose text
//! changed with the reader's marks by block and by word, where each card was before it moved,
//! what was deleted, and where each change is, which `]c` and `[c` frame. Drawn on the board:
//! a card added outlined in green, one changed in yellow, the place a card left as a dashed
//! outline, a card or an edge deleted as its ghost in red, an edge's stroke in the colour of its
//! change; a card that arrives while the canvas is shown rises into place.
//!
//! What Rature writes itself is marked read at once ([`mark_written`]), and the reader holds a
//! comparison made while the board writes until it is: what stays marked is what others wrote. The
//! tree holds its check likewise ([`being_written`]).
//!
//! Whatever the change marks, a card that a write from outside the window added or changed
//! ([`outside`]) is fresh: lit for [`FRESH`], fading out, and a stop of `]c` when no change is
//! marked.
//!
//! A stroke of the pen is marked as a card is: drawn in green when added, in yellow when changed,
//! the place it left dashed, and its ghost in red when deleted.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use gpui_design_system::Palette;
use gpui_design_system::motion::{ENTER, RISE, ease_out_cubic};
use gpui_kit::*;

// Not `self`: `canvas` is GPUI's element, painted here.
use crate::canvas::{
    self as model, Canvas, Edge, EdgeChange, End, Node, NodeChange, NodeKind, Stroke,
};
use crate::canvas_edges::{self as edges, Line};
use crate::canvas_ops::{Op, Report, Target};
use crate::canvas_pen::{self, Paths};
use crate::canvas_sketch::Style;
use crate::canvas_text::{self, Summary};
use crate::canvas_view::{
    self, Area, Camera, CanvasFile, Card, CardKind, CardSketch, EdgeSketch, Part, Sketches, Stands,
};
use crate::diff::{self, Mark};
use crate::document::{self, Block, Document};
use crate::load::{Entrances, fingerprint};
use crate::pen;
use crate::render::{self, Ctx, Host};
use crate::state;

/// A deleted edge's line, in the canvas's pixels, as the board draws edges.
const EDGE_WIDTH: f32 = 2.;
/// How long a card an outside write added or changed stays lit, fading out.
pub const FRESH: Duration = Duration::from_millis(2400);

/// How a canvas differs from the one it is compared to, ready to draw.
#[derive(Default)]
pub struct BoardChanges {
    /// The cards new or changed, by id.
    cards: HashMap<String, Marked>,
    edges: HashMap<String, EdgeChange>,
    /// Where cards were before they moved or were resized.
    places: Vec<Place>,
    /// The cards deleted, where they were.
    gone: Vec<Gone>,
    /// The edges deleted, where they were.
    gone_edges: Vec<GoneEdge>,
    /// The strokes new or changed, by id.
    strokes: HashMap<String, NodeChange>,
    /// The strokes deleted, where they were.
    gone_strokes: Vec<GoneStroke>,
    /// Where each change is, top to bottom then left to right: what `]c` and `[c` frame.
    stops: Vec<Area>,
}

struct Marked {
    change: NodeChange,
    /// A text card whose text changed: its Markdown now (the card's own), as it was, and the
    /// reader's marks between the two.
    words: Option<Words>,
}

struct Words {
    now: Arc<Document>,
    before: Arc<Document>,
    changes: diff::Changes,
}

/// Where a card was before it moved, drawn as its outline: its id and its own style draw it by
/// hand as the card is.
struct Place {
    id: String,
    style: Option<Style>,
    area: Area,
}

/// A card deleted: where it was, its title (a text card's summary, at its heading's level when
/// it is one), and a text card's Markdown; its id and its own style, which draw its outline by
/// hand as the card's was.
struct Gone {
    id: String,
    style: Option<Style>,
    area: Area,
    title: String,
    level: Option<u8>,
    doc: Option<Arc<Document>>,
}

/// A stroke deleted: its outline on the canvas, and the box around it.
struct GoneStroke {
    outline: Arc<[[f64; 2]]>,
    area: Area,
}

/// An edge deleted: its line where the board drew it, its id and its own style.
struct GoneEdge {
    id: String,
    style: Option<Style>,
    line: Line,
}

impl BoardChanges {
    /// How `file`, as read now, differs from `before`; the Markdown of a text card as it was
    /// parsed as `file`'s are, its formulas in `ink`, its links checked from `folder`, its images
    /// held as `file`'s are. Slow on
    /// a large canvas much changed: off the main thread.
    pub fn new(before: &Canvas, file: &CanvasFile, ink: &str, folder: Option<&Path>) -> Self {
        let now = &*file.canvas;
        let parse = |node: &Node| {
            let text = node.text().unwrap_or_default();
            Arc::new(document::parse_card(text, ink, folder, file.shown()))
        };
        let changes = model::compare(before, now);
        let docs: HashMap<&str, &Arc<Document>> = file
            .cards
            .iter()
            .filter_map(|card| match &card.kind {
                CardKind::Text(doc) if !card.id.is_empty() => Some((card.id.as_str(), doc)),
                _ => None,
            })
            .collect();
        let mut out = Self::default();
        for (id, &change) in &changes.nodes {
            let (Some(node), was) = (now.node(id), before.node(id)) else {
                continue;
            };
            let place = node.rect().and_then(area);
            let mut stop = place;
            let mut words = None;
            if let NodeChange::Changed { content, moved } = change
                && let Some(was) = was
            {
                let old = was.rect().and_then(area);
                if moved && let Some(old) = old {
                    out.places.push(Place {
                        id: id.clone(),
                        style: Style::of(was.style()),
                        area: old,
                    });
                    stop = Some(stop.map_or(old, |stop| stop.union(old)));
                }
                if content
                    && was.kind() == Some(NodeKind::Text)
                    && was.text() != node.text()
                    && let Some(doc) = docs.get(id.as_str())
                {
                    let old = parse(was);
                    words = Some(Words {
                        changes: diff::compare(&old, doc),
                        now: Arc::clone(doc),
                        before: old,
                    });
                }
            }
            out.stops.extend(stop);
            out.cards.insert(id.clone(), Marked { change, words });
        }
        for id in &changes.deleted_nodes {
            let Some((node, Some(place))) = before.node(id).map(|n| (n, n.rect().and_then(area)))
            else {
                continue;
            };
            out.stops.push(place);
            out.gone.push(gone(node, place, parse));
        }
        // An edge that comes or goes with its card is part of that card's change: no stop of
        // its own.
        let with_card = |edge: &Edge, card: NodeChange| {
            [edge.source_node(), edge.target_node()]
                .into_iter()
                .flatten()
                .any(|end| changes.nodes.get(end) == Some(&card))
        };
        let rects_now = rects(now);
        for (id, &change) in &changes.edges {
            out.edges.insert(id.clone(), change);
            let Some(edge) = now.edges().iter().find(|e| e.id() == Some(id.as_str())) else {
                continue;
            };
            if !with_card(edge, NodeChange::Added) {
                out.stops.extend(ends(edge, &rects_now));
            }
        }
        let rects_before = rects(before);
        let lines_before = lines(before, &rects_before);
        for id in &changes.deleted_edges {
            let Some(edge) = before.edges().iter().find(|e| e.id() == Some(id.as_str())) else {
                continue;
            };
            out.gone_edges
                .extend(lines_before.get(id.as_str()).map(|line| GoneEdge {
                    id: id.clone(),
                    style: Style::of(edge.style()),
                    line: line.clone(),
                }));
            let with_deleted = [edge.source_node(), edge.target_node()]
                .into_iter()
                .flatten()
                .any(|end| changes.deleted_nodes.iter().any(|gone| gone == end));
            if !with_deleted {
                out.stops.extend(ends(edge, &rects_before));
            }
        }
        for (id, &change) in &changes.strokes {
            let Some(stroke) = now.stroke(id) else {
                continue;
            };
            let mut stop = stroke_area(stroke);
            if let NodeChange::Changed { moved: true, .. } = change
                && let Some(old) = before.stroke(id).and_then(stroke_area)
            {
                // A stroke has no outline of its own: the place it left is a plain box.
                out.places.push(Place {
                    id: id.clone(),
                    style: None,
                    area: old,
                });
                stop = Some(stop.map_or(old, |stop| stop.union(old)));
            }
            out.stops.extend(stop);
            out.strokes.insert(id.clone(), change);
        }
        for id in &changes.deleted_strokes {
            let Some(stroke) = before.stroke(id) else {
                continue;
            };
            let (Some(place), Some(points)) = (stroke_area(stroke), stroke.points()) else {
                continue;
            };
            out.stops.push(place);
            let size = stroke.size().unwrap_or(pen::SIZE);
            let outline = pen::outline(&points, size, true);
            // On the canvas: from its origin.
            if canvas_pen::drawable((0., 0.), &outline) {
                out.gone_strokes.push(GoneStroke {
                    outline: outline.into(),
                    area: place,
                });
            }
        }
        out.stops
            .sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        out
    }

    /// How many changes there are: the stops of `]c`.
    pub fn count(&self) -> usize {
        self.stops.len()
    }

    pub fn stops(&self) -> &[Area] {
        &self.stops
    }

    /// The border of the card `id`, as its change has it, and its background unless it keeps
    /// its own: green for a card added; yellow for one changed, its background its own when it
    /// shows the marks of its text, or when only its place or size changed.
    pub fn card_colors(&self, id: &str, p: &Palette) -> Option<(Hsla, Option<Hsla>)> {
        let marked = self.cards.get(id)?;
        Some(match marked.change {
            NodeChange::Added => (p.ok, Some(p.ok_bg)),
            NodeChange::Changed { content: true, .. } if marked.words.is_none() => {
                (p.wait, Some(p.wait_bg))
            }
            NodeChange::Changed { .. } => (p.wait, None),
        })
    }

    /// The stroke of the edge `id`, as its change has it.
    pub fn edge_color(&self, id: &str, p: &Palette) -> Option<Hsla> {
        Some(match self.edges.get(id)? {
            EdgeChange::Added => p.ok,
            EdgeChange::Changed => p.wait,
        })
    }

    /// The ink of the pen's stroke `id`, as its change has it: green added, yellow changed.
    pub fn stroke_color(&self, id: &str, p: &Palette) -> Option<Hsla> {
        Some(match self.strokes.get(id)? {
            NodeChange::Added => p.ok,
            NodeChange::Changed { .. } => p.wait,
        })
    }

    /// What assistive technology is told happened to the card `id`.
    pub fn card_change(&self, id: &str) -> Option<&'static str> {
        Some(match self.cards.get(id)?.change {
            NodeChange::Added => "Added",
            NodeChange::Changed { content: true, .. } => "Changed",
            NodeChange::Changed { .. } => "Moved or resized",
        })
    }

    /// What it is told happened to the edge `id`.
    pub fn edge_change(&self, id: &str) -> Option<&'static str> {
        Some(match self.edges.get(id)? {
            EdgeChange::Added => "Added",
            EdgeChange::Changed => "Changed",
        })
    }

    /// The blocks of the text card `id`, its Markdown `doc`, with the reader's marks of what
    /// changed in its text, the blocks removed struck where they were; `None` when its text did
    /// not change, or when `doc` is not the Markdown it was compared as (being edited).
    pub fn blocks<H: Host>(
        &self,
        ctx: &Ctx<H>,
        id: &str,
        doc: &Arc<Document>,
    ) -> Option<Vec<AnyElement>> {
        let words = self.cards.get(id)?.words.as_ref()?;
        if !Arc::ptr_eq(&words.now, doc) {
            return None;
        }
        let t = ctx.theme;
        let removed = |at: usize| {
            words
                .changes
                .removed
                .iter()
                .filter(move |(before, _)| *before == at)
                .filter_map(|(_, gone)| words.before.blocks.get(*gone))
                .map(|gone| render::ghost(ctx, gone))
        };
        let mut out = Vec::new();
        for (ix, block) in doc.blocks.iter().enumerate() {
            out.extend(removed(ix));
            let mark = words.changes.marks.get(ix);
            let inner = match (block, mark) {
                (Block::Paragraph(_), Some(Mark::Changed(Some(changed)))) => {
                    render::changed_words(ctx, changed).into_any_element()
                }
                (Block::Heading(level, _), Some(Mark::Changed(Some(changed)))) => {
                    render::heading(ctx, *level, render::changed_words(ctx, changed))
                        .into_any_element()
                }
                _ => render::block(ctx, block),
            };
            out.push(match mark {
                Some(Mark::Added) => render::marked(ctx, t.ok, t.ok_bg, inner),
                Some(Mark::Changed(_)) => render::marked(ctx, t.wait, t.wait_bg, inner),
                _ => inner,
            });
        }
        out.extend(removed(doc.blocks.len()));
        Some(out)
    }

    /// What is no more where it was, in the canvas's area `seen`, to go below the cards: the
    /// places cards left, dashed; the edges and cards deleted, in red, a card's text struck as
    /// the board draws a card's ([`canvas_view::card_body`]): its Markdown when `whole`, else its
    /// summary; no text without `ctx`, as rectangles. Each drawn by hand when its own style, or
    /// `style` for one without, says so, from the shapes `sketches` keeps, and its text where
    /// `stands` has it.
    #[allow(clippy::too_many_arguments)]
    pub fn ghosts<H: Host>(
        &self,
        ctx: Option<&Ctx<H>>,
        whole: bool,
        camera: Camera,
        seen: &Area,
        p: &Palette,
        style: Style,
        (sketches, stands): (&Sketches, &Stands),
    ) -> Vec<AnyElement> {
        let zoom = camera.zoom;
        let drawn = |own: Option<Style>| own.unwrap_or(style) == Style::Draw;
        let width = |zoom: f32| (2. * zoom).max(1.);
        let places: Vec<(Area, Option<CardSketch>)> = self
            .places
            .iter()
            .filter(|place| place.area.meets(seen))
            .map(|place| {
                let sketch = drawn(place.style)
                    .then(|| CardSketch::new(&place.id, place.area, zoom, width, true));
                (camera.on_screen(place.area), sketch)
            })
            .collect();
        let lines: Vec<(Line, Option<EdgeSketch>)> = self
            .gone_edges
            .iter()
            .filter(|gone| area_of(gone.line.bounds).meets(seen))
            .map(|gone| {
                let sketch = drawn(gone.style).then(|| {
                    EdgeSketch::new(&gone.id, &gone.line, zoom, |zoom| {
                        (EDGE_WIDTH * zoom).max(1.)
                    })
                });
                (gone.line.clone(), sketch)
            })
            .collect();
        let mut out = Vec::new();
        if !places.is_empty() || !lines.is_empty() {
            let (wait, fail, clear) = (p.wait, p.fail, hsla(0., 0., 0., 0.));
            let sketches = sketches.clone();
            let layer = canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let at = |point: edges::Point| {
                        let (x, y) = camera.to_screen(point.x, point.y);
                        bounds.origin + gpui_kit::point(px(x), px(y))
                    };
                    for (line, sketch) in &lines {
                        if let Some(sketch) = sketch {
                            let origin = at(edges::Point::new(0., 0.));
                            sketch.paint(&sketches, origin, fail, window);
                            continue;
                        }
                        let mut stroke = PathBuilder::stroke(px((EDGE_WIDTH * zoom).max(1.)));
                        stroke.move_to(at(line.from));
                        stroke.cubic_bezier_to(at(line.to), at(line.c1), at(line.c2));
                        if let Ok(path) = stroke.build() {
                            window.paint_path(path, fail);
                        }
                        for arrow in line.from_arrow.iter().chain(&line.to_arrow) {
                            let mut fill = PathBuilder::fill();
                            fill.add_polygon(&arrow.map(at), true);
                            if let Ok(path) = fill.build() {
                                window.paint_path(path, fail);
                            }
                        }
                    }
                    for (place, sketch) in places {
                        if let Some(sketch) = sketch {
                            let origin = bounds.origin + gpui_kit::point(px(place.x), px(place.y));
                            sketch.paint(&sketches, Part::Stroke, origin, wait, window);
                            continue;
                        }
                        window.paint_quad(quad(
                            Bounds::new(
                                bounds.origin + gpui_kit::point(px(place.x), px(place.y)),
                                size(px(place.width.max(1.)), px(place.height.max(1.))),
                            ),
                            px(8. * zoom),
                            clear,
                            px((2. * zoom).max(1.)),
                            wait,
                            BorderStyle::Dashed,
                        ));
                    }
                },
            )
            .absolute()
            .size_full();
            out.push(layer.into_any_element());
        }
        for (ix, gone) in self.gone.iter().enumerate() {
            if !gone.area.meets(seen) {
                continue;
            }
            let place = camera.on_screen(gone.area);
            let sketch =
                drawn(gone.style).then(|| CardSketch::new(&gone.id, gone.area, zoom, width, false));
            let frame = div()
                .id(("gone", ix))
                .absolute()
                .left(px(place.x))
                .top(px(place.y))
                .w(px(place.width))
                .h(px(place.height))
                .overflow_hidden();
            // By hand, its background below what it shows, its outline above.
            let (frame, outline) = match &sketch {
                Some(sketch) => (
                    frame.child(sketch.layer(sketches, Part::Fill, p.fail_bg)),
                    Some(sketch.layer(sketches, Part::Stroke, p.fail)),
                ),
                None => (
                    frame
                        .rounded(px(canvas_view::CARD_RADIUS * zoom))
                        .border(px(width(zoom)))
                        .border_color(p.fail)
                        .bg(p.fail_bg),
                    None,
                ),
            };
            let area = gone.area;
            let text = |ctx: &Ctx<H>| {
                let struck = div().opacity(0.55).line_through().text_color(p.text);
                match &gone.doc {
                    Some(doc) if whole => {
                        let blocks = doc.blocks.iter().map(|block| render::block(ctx, block));
                        let room = canvas_view::body_room(area);
                        ctx.across(room, || struck.children(blocks))
                    }
                    _ => {
                        let (title, level) = (&gone.title, gone.level);
                        struck.child(canvas_view::summary(ctx, area, title, level, p.text))
                    }
                }
            };
            let inset = if sketch.is_some() { 0. } else { width(zoom) };
            let shown = frame.children(ctx.map(|ctx| {
                let stand = stands.stand((true, whole, ix), (place.x + inset, place.y + inset));
                canvas_view::card_body(ctx, area, stand, text)
            }));
            out.push(shown.children(outline).into_any_element());
        }
        out
    }

    /// The ghosts of the strokes deleted, in the canvas's area `seen`, in red, to go below the
    /// cards with the other ghosts: their paths kept among the strokes' (`paths`), so that a
    /// frame builds none.
    pub fn stroke_ghosts(
        &self,
        camera: Camera,
        seen: &Area,
        p: &Palette,
        paths: &Paths,
    ) -> Option<AnyElement> {
        let strokes: Vec<Arc<[[f64; 2]]>> = self
            .gone_strokes
            .iter()
            .filter(|gone| gone.area.meets(seen))
            .map(|gone| Arc::clone(&gone.outline))
            .collect();
        if strokes.is_empty() {
            return None;
        }
        let (paths, color) = (paths.clone(), p.fail.opacity(0.6));
        let layer = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                // Its outline is on the canvas: from its origin.
                for outline in &strokes {
                    paths.paint(outline, (0., 0.), camera, bounds.origin, color, window);
                }
            },
        )
        .absolute()
        .size_full();
        Some(layer.into_any_element())
    }
}

/// A node's place and size as an area of the canvas; none past what the board draws.
fn area(rect: model::Rect) -> Option<Area> {
    canvas_view::board_area(rect)
}

/// Where a stroke of the pen lies, as the board draws it; none without a place or past what
/// the board draws.
fn stroke_area(stroke: &Stroke) -> Option<Area> {
    let (x, y) = stroke.place()?;
    let size = stroke.size().unwrap_or(pen::SIZE);
    let (bx, by, width, height) = pen::bounds(&stroke.offsets(), size)?;
    area(model::Rect {
        x: x + bx,
        y: y + by,
        width,
        height,
    })
}

fn area_of(rect: edges::Rect) -> Area {
    Area {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

/// A deleted card as its ghost shows it, a text card's Markdown read by `parse`.
fn gone(node: &Node, place: Area, parse: impl Fn(&Node) -> Arc<Document>) -> Gone {
    let named = |name: &str| Summary {
        text: name.to_string(),
        level: None,
    };
    let (title, doc) = match node.kind() {
        Some(NodeKind::Text) => {
            let doc = parse(node);
            (canvas_text::summary(&doc), Some(doc))
        }
        Some(NodeKind::Group) => (named(node.label().unwrap_or_default()), None),
        Some(NodeKind::File) => (named(node.file().unwrap_or_default()), None),
        Some(NodeKind::Link) => (named(node.url().unwrap_or_default()), None),
        Some(NodeKind::Other(kind)) => (named(kind), None),
        None => (Summary::default(), None),
    };
    Gone {
        id: node.id().unwrap_or_default().to_string(),
        style: Style::of(node.style()),
        area: place,
        title: title.text,
        level: title.level,
        doc,
    }
}

/// The place and size of each node of `canvas` that has them, by id: the first of an id.
fn rects(canvas: &Canvas) -> HashMap<&str, model::Rect> {
    let mut rects = HashMap::new();
    for node in canvas.nodes() {
        if let (Some(id), Some(rect)) = (node.id(), node.rect()) {
            rects.entry(id).or_insert(rect);
        }
    }
    rects
}

/// The area holding the two cards an edge joins, those of them `rects` has.
fn ends(edge: &Edge, rects: &HashMap<&str, model::Rect>) -> Option<Area> {
    [edge.source_node(), edge.target_node()]
        .into_iter()
        .flatten()
        .filter_map(|end| rects.get(end).copied().and_then(area))
        .reduce(Area::union)
}

/// The lines of `canvas`'s edges between two cards of `rects`, by id (the first of an id), as
/// the board lays them: those sharing a side of a card fanned out together.
fn lines<'a>(canvas: &'a Canvas, rects: &HashMap<&str, model::Rect>) -> HashMap<&'a str, Line> {
    let anchor = |card: &'a str, side, end| {
        let a = area(*rects.get(card)?)?;
        Some(edges::Anchor {
            card,
            rect: edges::Rect {
                x: a.x,
                y: a.y,
                width: a.width,
                height: a.height,
            },
            side: edges::Side::of(side),
            arrow: end == End::Arrow,
        })
    };
    let tied: Vec<_> = canvas
        .edges()
        .iter()
        .filter_map(|edge| {
            let from = anchor(edge.source_node()?, edge.source_side(), edge.source_end())?;
            let to = anchor(edge.target_node()?, edge.target_side(), edge.target_end())?;
            Some((edge.id(), (from, to)))
        })
        .collect();
    let ends: Vec<_> = tied.iter().map(|(_, ends)| *ends).collect();
    let mut lines = HashMap::new();
    for ((id, _), line) in tied.into_iter().zip(edges::fan(&ends)) {
        if let Some(id) = id {
            lines.entry(id).or_insert(line);
        }
    }
    lines
}

/// The cards, by id in `after`'s order, that `after` has and `before` had not, or held
/// otherwise: moved, resized, or changed in any field. Given the canvas as the board showed it
/// and as it shows it once the file is read again, what the board has not written replayed on
/// both, its own changes cancel out: what is left is what a write from outside did.
pub fn outside(before: &Canvas, after: &Canvas) -> Vec<String> {
    let changed = model::compare(before, after).nodes;
    // A set beside the list: a canvas rewritten whole has every card fresh.
    let mut seen: HashSet<&str> = HashSet::new();
    after
        .nodes()
        .iter()
        .filter_map(Node::id)
        .filter(|id| changed.contains_key(*id) && seen.insert(*id))
        .map(str::to_string)
        .collect()
}

/// A canvas as the board showed it: the file as read, with the board's own operations replayed
/// on it. Owned, for [`fresh`] off the main thread.
pub struct Replayed {
    pub read: Arc<Canvas>,
    pub ops: Vec<Op>,
}

impl Replayed {
    /// The file as read, with no board.
    pub fn read(read: Arc<Canvas>) -> Self {
        Self {
            read,
            ops: Vec::new(),
        }
    }

    fn with_ops(&self) -> Option<Canvas> {
        if self.ops.is_empty() {
            return None;
        }
        let mut canvas = (*self.read).clone();
        for op in &self.ops {
            op.apply(&mut canvas, &mut Report::default());
        }
        Some(canvas)
    }
}

/// The cards a write from outside added or changed: the board as it shows the file read again
/// (`after`) against how it showed it `before`, so that its own operations, written or not,
/// cancel out ([`outside`]). The whole canvas is replayed and compared: off the main thread.
pub fn fresh(before: &Replayed, after: &Replayed) -> Vec<String> {
    let (was, is) = (before.with_ops(), after.with_ops());
    outside(
        was.as_ref().unwrap_or(&*before.read),
        is.as_ref().unwrap_or(&*after.read),
    )
}

/// What the board keeps of the changes: those shown, the change `]c` last framed, the cards
/// that rise into place, and those fresh from an outside write.
pub struct OnBoard {
    changes: Option<Arc<BoardChanges>>,
    /// The change `]c` or `[c` last framed, by its place in the stops.
    at: Option<usize>,
    entrances: Entrances,
    /// The cards rising this frame, by id, and how far they rose (0 to 1).
    rising: HashMap<String, f32>,
    /// The cards an outside write added or changed since the board was shown, by id, and when
    /// it was read.
    fresh: HashMap<String, Instant>,
}

impl OnBoard {
    /// None shown yet; the cards there now are simply there.
    pub fn new(now: Instant) -> Self {
        Self {
            changes: None,
            at: None,
            entrances: Entrances::quiet(now, ENTER),
            rising: HashMap::new(),
            fresh: HashMap::new(),
        }
    }

    /// The cards `ids`, just added or changed by an outside write read at `now`, are fresh.
    pub fn freshen(&mut self, ids: &[String], now: Instant) {
        for id in ids {
            self.fresh.insert(id.clone(), now);
        }
    }

    /// No card is fresh any more: what changed is read.
    pub fn forget_fresh(&mut self) {
        self.fresh.clear();
        self.at = None;
    }

    /// How lit the card `id` is at `now`: from 1 as it arrives down to 0 after [`FRESH`]; at 1
    /// all along without motion. `None` once it is not, or for a card no outside write touched.
    pub fn glow(&self, id: &str, now: Instant, still: bool) -> Option<f32> {
        let since = now.saturating_duration_since(*self.fresh.get(id)?);
        if since >= FRESH {
            return None;
        }
        if still {
            return Some(1.);
        }
        let t = since.as_secs_f32() / FRESH.as_secs_f32();
        // Lit fully for a moment, then fading out.
        Some(1. - ease_out_cubic(((t - 0.25) / 0.75).clamp(0., 1.)))
    }

    /// Whether a card is lit at `now`, and the board is drawn again.
    pub fn glowing(&self, now: Instant) -> bool {
        self.fresh
            .values()
            .any(|at| now.saturating_duration_since(*at) < FRESH)
    }

    pub fn set(&mut self, changes: Option<Arc<BoardChanges>>) {
        let count = changes.as_ref().map_or(0, |c| c.count());
        self.at = self.at.filter(|at| *at < count);
        self.changes = changes;
    }

    pub fn changes(&self) -> Option<&BoardChanges> {
        self.changes.as_deref()
    }

    /// The canvas was read again, from `before` to `after`: the cards it did not have rise.
    pub fn arrived(&mut self, before: &CanvasFile, after: &CanvasFile, now: Instant) {
        let prints = |file: &CanvasFile| -> Vec<u64> {
            file.cards
                .iter()
                .filter(|card| !card.id.is_empty())
                .map(|card| fingerprint(&card.id))
                .collect()
        };
        self.entrances.changed(&prints(before), &prints(after), now);
    }

    /// Which of `cards`, drawn now, rise; whether any does, and the board is drawn again.
    pub fn rise(&mut self, cards: &[&Card], now: Instant) -> bool {
        self.rising.clear();
        for card in cards.iter().filter(|card| !card.id.is_empty()) {
            if let Some(t) = self.entrances.progress(fingerprint(&card.id), now) {
                self.rising.insert(card.id.clone(), t);
            }
        }
        !self.rising.is_empty()
    }

    /// Where the card `id`, at `place` on screen, is drawn while it rises, and how opaque.
    pub fn risen(&self, id: &str, place: Area) -> (Area, f32) {
        match self.rising.get(id) {
            Some(&t) => {
                let shown = ease_out_cubic(t);
                let y = place.y + RISE * (1. - shown);
                (Area { y, ..place }, shown)
            }
            None => (place, 1.),
        }
    }

    /// The next change (or the one before), round the end: what the camera frames. With no
    /// change marked (change marks off, or all read), the fresh cards among `cards`, top to
    /// bottom.
    pub fn step(&mut self, forward: bool, cards: &[Card]) -> Option<Area> {
        let marked = self.changes.as_ref().map(|c| c.stops()).unwrap_or_default();
        let mut fresh = Vec::new();
        let stops = if marked.is_empty() {
            fresh.extend(
                cards
                    .iter()
                    .filter(|card| !card.id.is_empty() && self.fresh.contains_key(&card.id))
                    .map(|card| card.area),
            );
            fresh.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
            &fresh[..]
        } else {
            marked
        };
        let count = stops.len();
        if count == 0 {
            return None;
        }
        // `at` may be of other stops, as many or more: it is brought within these.
        let at = match (self.at, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at % count + count - 1) % count,
        };
        self.at = Some(at);
        Some(stops[at])
    }
}

/// A write of Rature's own to a canvas, from before it touches the disk until it is marked read.
pub struct OwnWrite(PathBuf);

/// Rature writes the canvas at `path`, in whichever window, until what this gives is dropped.
#[must_use]
pub fn own_write(path: &Path) -> OwnWrite {
    own_writes().push(path.to_path_buf());
    OwnWrite(path.to_path_buf())
}

impl Drop for OwnWrite {
    fn drop(&mut self) {
        let mut writes = own_writes();
        if let Some(at) = writes.iter().position(|path| *path == self.0) {
            writes.swap_remove(at);
        }
    }
}

/// Whether Rature writes the canvas at `path` now: what the disk holds may not be marked read yet.
pub fn being_written(path: &Path) -> bool {
    own_writes().iter().any(|written| written == path)
}

/// The canvases being written, once for each write.
fn own_writes() -> MutexGuard<'static, Vec<PathBuf>> {
    static WRITES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    WRITES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Rature's own operations, just written to the canvas at `path`: replayed on the canvas as it
/// was last read, so that what the user did there never shows as changed, while what others
/// wrote stays marked. A field they set takes Rature's value whatever the canvas read held.
/// Reads and writes the state: off the window's thread.
pub fn mark_written(path: &Path, ops: &[Op]) {
    let Some(read) = state::last_read(path) else {
        return;
    };
    let mut canvas = Canvas::read(&read);
    for op in ops {
        as_read(op, &mut canvas);
    }
    state::mark_read(path, &canvas.snapshot());
}

/// `op` done on the canvas as read: a field set takes its value there, whatever it held.
fn as_read(op: &Op, canvas: &mut Canvas) {
    let Op::Set { target, id, fields } = op else {
        return op.apply(canvas, &mut Report::default());
    };
    let entry = match target {
        Target::Node => canvas.node_mut(id).map(Node::fields_mut),
        Target::Edge => canvas
            .edges_mut()
            .iter_mut()
            .find(|edge| edge.id() == Some(id.as_str()))
            .map(Edge::fields_mut),
        Target::Stroke => canvas
            .strokes_mut()
            .iter_mut()
            .find(|stroke| stroke.id() == Some(id.as_str()))
            .map(Stroke::fields_mut),
    };
    let Some(entry) = entry else {
        return;
    };
    for field in fields {
        match &field.value {
            Some(value) => {
                entry.insert(field.key.clone(), value.clone());
            }
            None => {
                entry.shift_remove(&field.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BoardChanges, FRESH, OnBoard, Replayed, as_read, fresh, outside};
    use crate::canvas::{Canvas, NodeChange};
    use crate::canvas_ops::{Op, Report};
    use crate::canvas_sketch::Style;
    use crate::canvas_view::CanvasFile;
    use crate::diff::Mark;
    use gpui_design_system::Palette;
    use std::sync::Arc;
    use std::time::Instant;

    const READ: &str = r##"{"nodes":[
        {"id":"a","type":"text","text":"# Title\n\nThe oven is high.","x":0,"y":0,"width":100,"height":50},
        {"id":"b","type":"text","text":"B","x":0,"y":300,"width":100,"height":50},
        {"id":"c","type":"text","text":"C","x":400,"y":0,"width":100,"height":50}
    ],"edges":[
        {"id":"bc","fromNode":"b","toNode":"c"}
    ]}"##;

    /// Card `a` reworded, `b` deleted with its edge, `c` moved, `d` added with an edge from `c`.
    const NOW: &str = r##"{"nodes":[
        {"id":"a","type":"text","text":"# Title\n\nThe oven is low.","x":0,"y":0,"width":100,"height":50},
        {"id":"c","type":"text","text":"C","x":420,"y":20,"width":100,"height":50},
        {"id":"d","type":"text","text":"D","x":0,"y":600,"width":100,"height":50}
    ],"edges":[
        {"id":"cd","fromNode":"c","toNode":"d"}
    ]}"##;

    fn board(before: &str, now: &str) -> BoardChanges {
        let file = CanvasFile::read(now, "#000000", None).unwrap();
        BoardChanges::new(&Canvas::read(before), &file, "#000000", None)
    }

    #[test]
    fn a_ghost_is_drawn_in_the_style_its_card_or_edge_had() {
        let styled = |text: &str, id: &str, style: &str| {
            let id = format!("{{\"id\":\"{id}\",");
            text.replace(&id, &format!("{id}\"rature-style\":\"{style}\","))
        };
        // b drawn by hand, c clean, bc drawn: as they were, whatever they are now.
        let read = styled(
            &styled(&styled(READ, "b", "draw"), "c", "clean"),
            "bc",
            "draw",
        );
        let now = styled(NOW, "c", "draw");
        let changes = board(&read, &now);
        assert_eq!(changes.gone.len(), 1);
        assert_eq!(changes.gone[0].id, "b");
        assert_eq!(changes.gone[0].style, Some(Style::Draw));
        assert_eq!(changes.places.len(), 1);
        assert_eq!(changes.places[0].id, "c");
        assert_eq!(changes.places[0].style, Some(Style::Clean));
        assert_eq!(changes.gone_edges.len(), 1);
        assert_eq!(changes.gone_edges[0].id, "bc");
        assert_eq!(changes.gone_edges[0].style, Some(Style::Draw));
        // None of its own: the configuration's.
        let changes = board(READ, NOW);
        assert_eq!(changes.gone[0].style, None);
        assert_eq!(changes.places[0].style, None);
    }

    #[test]
    fn each_change_is_a_stop_top_to_bottom_an_edge_with_its_card_none() {
        let changes = board(READ, NOW);
        // a (y 0), c and where it was (y 0 to 70), b deleted (y 300), d added (y 600); the edges
        // come and go with d and b.
        let tops: Vec<(f32, f32)> = changes.stops().iter().map(|s| (s.y, s.x)).collect();
        assert_eq!(tops, [(0., 0.), (0., 400.), (300., 0.), (600., 0.)]);
        assert_eq!(changes.count(), 4);
        let c = changes.stops()[1];
        assert_eq!(
            (c.width, c.height),
            (120., 70.),
            "where it was and where it is"
        );
        assert_eq!(changes.places.len(), 1);
        assert_eq!(changes.gone.len(), 1);
        assert_eq!(changes.gone[0].title, "B");
        assert_eq!(changes.gone_edges.len(), 1);
        assert_eq!(changes.cards["d"].change, NodeChange::Added);
        // Nothing changed: nothing to stop at.
        assert_eq!(board(READ, READ).count(), 0);
        // An edge relabelled between two cards that stayed: a stop of its own.
        let relabelled = READ.replace(r#""toNode":"c"}"#, r#""toNode":"c","label":"x"}"#);
        assert_eq!(board(READ, &relabelled).count(), 1);
    }

    /// Three strokes: one that stays, one moved, one deleted; then one drawn.
    const INKED: &str = r##"{"nodes":[],"edges":[],"rature":{"strokes":[
        {"id":"s","x":0,"y":0,"size":4,"points":[[0,0],[100,0]]},
        {"id":"m","x":0,"y":200,"size":4,"points":[[0,0],[100,0]]},
        {"id":"g","x":0,"y":400,"size":4,"points":[[0,0],[100,0]]}
    ]}}"##;

    #[test]
    fn a_stroke_is_marked_as_a_card_is() {
        let now = INKED
            .replace(r#""x":0,"y":200"#, r#""x":50,"y":200"#)
            .replace(
                r#",
        {"id":"g","x":0,"y":400,"size":4,"points":[[0,0],[100,0]]}"#,
                r#",
        {"id":"n","x":0,"y":600,"size":4,"color":"1","points":[[0,0],[10,10]]}"#,
            );
        assert_ne!(now, INKED);
        let changes = board(INKED, &now);
        let p = Palette::own(gpui_design_system::theme::Shade::Dark);
        assert_eq!(changes.stroke_color("n", &p), Some(p.ok));
        assert_eq!(changes.stroke_color("m", &p), Some(p.wait));
        assert_eq!(changes.stroke_color("s", &p), None);
        // Where `m` was, dashed; `g`'s ghost; a stop for each, top to bottom.
        assert_eq!(changes.places.len(), 1);
        assert_eq!(
            (changes.places[0].id.as_str(), changes.places[0].area.x),
            ("m", -4.)
        );
        assert_eq!(changes.gone_strokes.len(), 1);
        assert!(!changes.gone_strokes[0].outline.is_empty());
        let tops: Vec<f32> = changes.stops().iter().map(|s| s.y).collect();
        assert_eq!(tops, [196., 396., 596.]);
        assert_eq!(board(INKED, INKED).count(), 0);
    }

    #[test]
    fn a_deleted_edge_s_ghost_is_where_the_board_drew_it_in_its_fan() {
        // Two edges leave a's right side together; one is deleted.
        let before = r##"{"nodes":[
            {"id":"a","type":"text","text":"A","x":0,"y":0,"width":100,"height":60},
            {"id":"b","type":"text","text":"B","x":300,"y":-200,"width":100,"height":60},
            {"id":"c","type":"text","text":"C","x":300,"y":200,"width":100,"height":60}
        ],"edges":[
            {"id":"ab","fromNode":"a","toNode":"b"},
            {"id":"ac","fromNode":"a","toNode":"c"}
        ]}"##;
        let now = before.replace(
            r#",
            {"id":"ac","fromNode":"a","toNode":"c"}"#,
            "",
        );
        assert_ne!(now, before);
        let drawn = CanvasFile::read(before, "#000000", None).unwrap();
        let ac = drawn.edges.iter().find(|edge| edge.id == "ac").unwrap();
        let gone = board(before, &now).gone_edges;
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].line, ac.line);
        assert_eq!(gone[0].id, "ac");
    }

    #[test]
    fn a_reworded_card_carries_the_readers_marks_by_word() {
        let changes = board(READ, NOW);
        let words = changes.cards["a"].words.as_ref().expect("its words");
        // The heading stays, the paragraph changed by a word.
        assert!(matches!(words.changes.marks[0], Mark::Same));
        let Mark::Changed(Some(changed)) = &words.changes.marks[1] else {
            panic!("not a word change")
        };
        assert!(changed.iter().any(|w| w.text.starts_with("low")));
        // Moved only: no words; its colours are a yellow border on its own background.
        assert!(changes.cards["c"].words.is_none());
        let p = Palette::own(gpui_design_system::theme::Shade::Dark);
        assert_eq!(changes.card_colors("c", &p), Some((p.wait, None)));
        assert_eq!(changes.card_colors("a", &p), Some((p.wait, None)));
        assert_eq!(changes.card_colors("d", &p), Some((p.ok, Some(p.ok_bg))));
        assert_eq!(changes.card_colors("x", &p), None);
        assert_eq!(changes.edge_color("cd", &p), Some(p.ok));
    }

    #[test]
    fn what_happened_to_a_card_or_an_edge_is_said() {
        let changes = board(READ, NOW);
        assert_eq!(changes.card_change("a"), Some("Changed"));
        assert_eq!(changes.card_change("c"), Some("Moved or resized"));
        assert_eq!(changes.card_change("d"), Some("Added"));
        assert_eq!(changes.card_change("x"), None);
        assert_eq!(changes.edge_change("cd"), Some("Added"));
        let relabelled = READ.replace(r#""toNode":"c"}"#, r#""toNode":"c","label":"x"}"#);
        let changes = board(READ, &relabelled);
        assert_eq!(changes.edge_change("bc"), Some("Changed"));
        assert_eq!(changes.card_change("b"), None);
    }

    #[test]
    fn rature_s_own_writes_are_read_already() {
        // As read, then moved by the user (an operation made on what the board shows, which
        // another program changed meanwhile: `c` reworded).
        let read = Canvas::read(READ);
        let shown = Canvas::read(&READ.replace(r#""text":"C""#, r#""text":"C2""#));
        let moved = Op::move_node(&shown, "c", 450., 0.).unwrap();
        let deleted = Op::delete_node(&shown, "b").unwrap();
        let mut disk = shown.clone();
        for op in [&moved, &deleted] {
            op.apply(&mut disk, &mut Report::default());
        }
        let mut as_read_now = read.clone();
        for op in [&moved, &deleted] {
            as_read(op, &mut as_read_now);
        }
        // What the user did is read; the rewording another program did is still a change.
        let file = CanvasFile::read(&disk.snapshot(), "#000000", None).unwrap();
        let changes = BoardChanges::new(&as_read_now, &file, "#000000", None);
        assert_eq!(changes.count(), 1);
        assert_eq!(
            changes.cards["c"].change,
            NodeChange::Changed {
                content: true,
                moved: false
            }
        );
    }

    #[test]
    fn the_changes_are_gone_through_round_the_end() {
        let mut shown = OnBoard::new(Instant::now());
        assert_eq!(shown.step(true, &[]), None);
        shown.set(Some(std::sync::Arc::new(board(READ, NOW))));
        let ys: Vec<f32> = (0..5).map(|_| shown.step(true, &[]).unwrap().y).collect();
        assert_eq!(ys, [0., 0., 300., 600., 0.]);
        assert_eq!(shown.step(false, &[]).unwrap().y, 600.);
        // Fewer changes once read again: from the start.
        shown.set(Some(std::sync::Arc::new(board(READ, READ))));
        assert_eq!(shown.step(true, &[]), None);
    }

    #[test]
    fn an_outside_write_freshens_the_cards_it_added_or_changed() {
        // `a` reworded, `c` moved, `d` added; `b` deleted is not there to light.
        assert_eq!(
            outside(&Canvas::read(READ), &Canvas::read(NOW)),
            ["a", "c", "d"]
        );
        assert!(outside(&Canvas::read(READ), &Canvas::read(READ)).is_empty());
        // A field the board does not draw changed: the card is fresh all the same.
        let tagged = READ.replace(r#""text":"B""#, r#""text":"B","tag":1"#);
        assert_eq!(outside(&Canvas::read(READ), &Canvas::read(&tagged)), ["b"]);
    }

    #[test]
    fn the_fresh_cards_are_worked_out_off_the_main_thread_the_boards_own_ops_cancelling() {
        let read = Arc::new(Canvas::read(READ));
        // The board moved `c` where the write then put it; it wrote that, nothing waits.
        let moved = Op::move_node(&read, "c", 420., 20.).unwrap();
        let before = Replayed {
            read: Arc::clone(&read),
            ops: vec![moved.clone()],
        };
        let after = Replayed::read(Arc::new(Canvas::read(NOW)));
        // What the view hands over is owned: compared on a thread of its own, the ids back.
        let ids = std::thread::spawn(move || fresh(&before, &after))
            .join()
            .unwrap();
        assert_eq!(ids, ["a", "d"], "`c` moved by the board is not fresh");
        // Its move not written yet, replayed on the file read again: the same.
        let before = Replayed {
            read: Arc::clone(&read),
            ops: vec![moved.clone()],
        };
        let disk = NOW.replace(r#""x":420,"y":20"#, r#""x":400,"y":0"#);
        assert_ne!(disk, NOW);
        let after = Replayed {
            read: Arc::new(Canvas::read(&disk)),
            ops: vec![moved],
        };
        assert_eq!(fresh(&before, &after), ["a", "d"]);
        // Without a board, the file as read against the file read again.
        let before = Replayed::read(read);
        let after = Replayed::read(Arc::new(Canvas::read(NOW)));
        assert_eq!(fresh(&before, &after), ["a", "c", "d"]);
    }

    #[test]
    fn a_fresh_card_is_lit_then_fades_and_is_a_stop_with_no_change_marked() {
        let start = Instant::now();
        let mut shown = OnBoard::new(start);
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        shown.freshen(&ids(&["d", "a"]), start);
        assert_eq!(shown.glow("d", start, false), Some(1.));
        let half = shown.glow("d", start + FRESH / 2, false).unwrap();
        assert!(0. < half && half < 1., "{half}");
        assert!(shown.glow("d", start + FRESH * 9 / 10, false).unwrap() < half);
        assert_eq!(shown.glow("d", start + FRESH, false), None, "gone out");
        // Without motion, lit as long, never fading.
        assert_eq!(shown.glow("d", start + FRESH / 2, true), Some(1.));
        assert_eq!(
            shown.glow("c", start, false),
            None,
            "not written from outside"
        );
        assert!(shown.glowing(start + FRESH / 2));
        assert!(!shown.glowing(start + FRESH));
        // With change marks off: `]c` goes through them, top to bottom, round the end.
        let cards = CanvasFile::read(NOW, "#000000", None).unwrap().cards;
        let ys: Vec<f32> = (0..3)
            .map(|_| shown.step(true, &cards).unwrap().y)
            .collect();
        assert_eq!(ys, [0., 600., 0.]);
        assert_eq!(shown.step(false, &cards).unwrap().y, 600.);
        // Faded out, still a stop: they were written all the same.
        shown.set(None);
        assert!(shown.step(true, &cards).is_some());
        // Changes marked come first.
        shown.set(Some(std::sync::Arc::new(board(READ, NOW))));
        let ys: Vec<f32> = (0..4)
            .map(|_| shown.step(true, &cards).unwrap().y)
            .collect();
        assert_eq!(ys.len(), 4);
        assert!(
            ys.contains(&300.),
            "the deleted card's stop: a marked change"
        );
        // Read: nothing is fresh any more.
        shown.set(Some(std::sync::Arc::default()));
        shown.forget_fresh();
        assert_eq!(shown.step(true, &cards), None);
        assert_eq!(shown.glow("a", start, false), None);
    }
}
