//! What changed between two frames' scenes, as rectangles of pixels, so that a frame redraws them
//! alone; and a scene replayed without the commands a predicate leaves out.
//!
//! Two scenes are aligned command by command; a command of either that has no equal across is
//! changed, and the pixels it can touch are damaged: a shape's bounds, a glyph run's, a shadow's
//! blur, a layer's clip (what is inside a layer is clipped to it). Any pixel outside them sees the
//! same commands, in the same order, in both frames.

use anyrender::recording::RenderCommand;
use anyrender::{PaintScene, Scene};
use peniko::kurbo::{Affine, Rect, Shape as _};

/// Damage is counted in tiles of this many pixels a side: a few rectangles, never hundreds.
pub const TILE: u32 = 64;

/// How far past a difference the alignment looks for the two scenes to agree again.
const LOOK: usize = 16;

/// Past this share of the frame damaged, the whole frame is drawn: cheaper than cutting.
const MOSTLY: f64 = 0.5;

/// Anti-aliasing reaches a pixel past a shape's bounds.
const BLEED: f64 = 2.;

#[derive(Clone, Debug, PartialEq)]
pub enum Damage {
    None,
    Full,
    /// Rectangles of whole pixels inside the frame, none overlapping.
    Rects(Vec<Rect>),
}

impl Damage {
    /// The share of a `width` by `height` frame it redraws.
    pub fn share(&self, width: u32, height: u32) -> f64 {
        match self {
            Damage::None => 0.,
            Damage::Full => 1.,
            Damage::Rects(rects) => {
                rects.iter().map(Rect::area).sum::<f64>() / (f64::from(width) * f64::from(height))
            }
        }
    }
}

/// The pixels of a `width` by `height` frame that differ between `old` and `new`.
pub fn between(old: &Scene, new: &Scene, width: u32, height: u32) -> Damage {
    if old.commands == new.commands {
        return Damage::None;
    }
    // A filter (a blur, a drop shadow) reads pixels around what changed: not followed.
    if has_filters(old) || has_filters(new) {
        return Damage::Full;
    }
    let frame = Rect::new(0., 0., f64::from(width), f64::from(height));
    let mut tiles = Tiles::new(width, height);
    let old_openers = openers(&old.commands);
    let new_openers = openers(&new.commands);
    let mut mark = |commands: &[RenderCommand], openers: &[Option<usize>], at: usize| {
        let reach = match &commands[at] {
            // A layer's end moved: what it encloses changed, inside its clip.
            RenderCommand::PopLayer => openers[at].and_then(|push| bounds(&commands[push])),
            command => bounds(command),
        };
        // A pop with no push is malformed: drawn whole rather than guessed.
        let reach = reach.unwrap_or(frame);
        tiles.mark(reach.inflate(BLEED, BLEED).intersect(frame));
    };
    align(&old.commands, &new.commands, |side, at| match side {
        Side::Old => mark(&old.commands, &old_openers, at),
        Side::New => mark(&new.commands, &new_openers, at),
    });
    tiles.rects(MOSTLY)
}

fn has_filters(scene: &Scene) -> bool {
    scene.commands.iter().any(|command| {
        matches!(command, RenderCommand::PushLayer(layer)
            if layer.filter.is_some() || layer.backdrop_filter.is_some())
    })
}

/// For each pop, the push it closes.
fn openers(commands: &[RenderCommand]) -> Vec<Option<usize>> {
    let mut open = Vec::new();
    commands
        .iter()
        .enumerate()
        .map(|(at, command)| match command {
            RenderCommand::PushLayer(_)
            | RenderCommand::PushClipLayer(_)
            | RenderCommand::PushMaskLayer(_) => {
                open.push(at);
                None
            }
            RenderCommand::PopLayer => open.pop(),
            _ => None,
        })
        .collect()
}

enum Side {
    Old,
    New,
}

/// Walks both lists, matching equal commands in order; `changed` is told of every command left
/// without its equal. Where they part, the nearest place they agree again, within `LOOK`.
fn align(old: &[RenderCommand], new: &[RenderCommand], mut changed: impl FnMut(Side, usize)) {
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            i += 1;
            j += 1;
            continue;
        }
        let (a, b) = again(old, new, i, j).unwrap_or((1, 1));
        (i..i + a).for_each(|at| changed(Side::Old, at));
        (j..j + b).for_each(|at| changed(Side::New, at));
        i += a;
        j += b;
    }
    (i..old.len()).for_each(|at| changed(Side::Old, at));
    (j..new.len()).for_each(|at| changed(Side::New, at));
}

/// How many commands of each to pass for `old` and `new` to agree again, fewest first.
fn again(
    old: &[RenderCommand],
    new: &[RenderCommand],
    i: usize,
    j: usize,
) -> Option<(usize, usize)> {
    for skipped in 1..=2 * LOOK {
        for a in skipped.saturating_sub(LOOK)..=skipped.min(LOOK) {
            let b = skipped - a;
            if i + a < old.len() && j + b < new.len() && old[i + a] == new[j + b] {
                return Some((a, b));
            }
        }
    }
    None
}

/// The pixels a command can touch, in the frame's coordinates; none for a pop.
pub fn bounds(command: &RenderCommand) -> Option<Rect> {
    let rect = match command {
        RenderCommand::PushLayer(layer) => layer
            .transform
            .transform_rect_bbox(layer.clip.bounding_box()),
        RenderCommand::PushClipLayer(clip) => {
            clip.transform.transform_rect_bbox(clip.clip.bounding_box())
        }
        RenderCommand::PushMaskLayer(mask) => {
            mask.transform.transform_rect_bbox(mask.clip.bounding_box())
        }
        RenderCommand::PopLayer => return None,
        RenderCommand::Stroke(stroke) => {
            // A miter can reach past half the width; its limit, capped.
            let reach = stroke.style.width * stroke.style.miter_limit.clamp(1., 10.) / 2. + 1.;
            stroke
                .transform
                .transform_rect_bbox(stroke.shape.bounding_box().inflate(reach, reach))
        }
        RenderCommand::Fill(fill) => fill
            .transform
            .transform_rect_bbox(fill.shape.bounding_box()),
        RenderCommand::GlyphRun(run) => {
            let first = run.glyphs.first()?;
            let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x, first.y);
            for glyph in &run.glyphs {
                x0 = x0.min(glyph.x);
                x1 = x1.max(glyph.x);
                y0 = y0.min(glyph.y);
                y1 = y1.max(glyph.y);
            }
            // From the pen's position: a glyph's advance, its ascent and descent, a slant, a
            // synthetic bold; each well within an em or two.
            let em = f64::from(run.font_size);
            let rect = Rect::new(
                f64::from(x0) - 2. * em,
                f64::from(y0) - 2. * em,
                f64::from(x1) + 3. * em,
                f64::from(y1) + 2. * em,
            );
            run.transform.transform_rect_bbox(rect)
        }
        RenderCommand::BoxShadow(shadow) => {
            let rect = shadow.box_shape.rect;
            // A Gaussian blur fades out within three deviations.
            let reach = shadow.spread.abs() + 3. * shadow.std_dev.abs() + 1.;
            let cast = (rect + shadow.offset).inflate(reach, reach);
            shadow.transform.transform_rect_bbox(cast.union(rect))
        }
    };
    Some(rect)
}

/// The tiles of a frame touched by damage.
struct Tiles {
    width: u32,
    height: u32,
    columns: usize,
    rows: usize,
    marked: Vec<bool>,
}

impl Tiles {
    fn new(width: u32, height: u32) -> Self {
        let columns = width.div_ceil(TILE).max(1) as usize;
        let rows = height.div_ceil(TILE).max(1) as usize;
        Self {
            width,
            height,
            columns,
            rows,
            marked: vec![false; columns * rows],
        }
    }

    fn mark(&mut self, rect: Rect) {
        if !(rect.width() > 0. && rect.height() > 0.) {
            return;
        }
        let tile = f64::from(TILE);
        let column = |x: f64| ((x / tile).floor().max(0.) as usize).min(self.columns - 1);
        let row = |y: f64| ((y / tile).floor().max(0.) as usize).min(self.rows - 1);
        let (c0, c1) = (column(rect.x0), column(rect.x1));
        let (r0, r1) = (row(rect.y0), row(rect.y1));
        for r in r0..=r1 {
            self.marked[r * self.columns + c0..=r * self.columns + c1].fill(true);
        }
    }

    /// Runs of marked tiles along each row, a run joined to the one above when they span the same
    /// columns; the whole frame past `mostly` of it.
    fn rects(&self, mostly: f64) -> Damage {
        let marked = self.marked.iter().filter(|m| **m).count();
        if marked == 0 {
            return Damage::None;
        }
        if marked as f64 > mostly * (self.columns * self.rows) as f64 {
            return Damage::Full;
        }
        // (first column, last column, first row, last row)
        let mut runs: Vec<(usize, usize, usize, usize)> = Vec::new();
        for r in 0..self.rows {
            let mut c = 0;
            while c < self.columns {
                if !self.marked[r * self.columns + c] {
                    c += 1;
                    continue;
                }
                let start = c;
                while c < self.columns && self.marked[r * self.columns + c] {
                    c += 1;
                }
                let end = c - 1;
                match runs
                    .iter_mut()
                    .find(|run| run.0 == start && run.1 == end && run.3 + 1 == r)
                {
                    Some(run) => run.3 = r,
                    None => runs.push((start, end, r, r)),
                }
            }
        }
        let tile = f64::from(TILE);
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let rects = runs
            .into_iter()
            .map(|(c0, c1, r0, r1)| {
                Rect::new(
                    c0 as f64 * tile,
                    r0 as f64 * tile,
                    ((c1 + 1) as f64 * tile).min(width),
                    ((r1 + 1) as f64 * tile).min(height),
                )
            })
            .collect();
        Damage::Rects(rects)
    }
}

/// What a replay does with a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Draw,
    /// A drawing left out; a layer left out with all it encloses.
    Skip,
    /// A layer's push and pop left out, what it encloses drawn.
    Unwrap,
}

/// `scene` drawn into `painter`, each command as `choose` says.
pub fn replay_where<S: PaintScene>(
    scene: &Scene,
    painter: &mut S,
    transform: Affine,
    mut choose: impl FnMut(&RenderCommand) -> Choice,
) {
    // For each open layer, what became of its push.
    let mut open: Vec<Choice> = Vec::new();
    // Inside a layer left out: how deep.
    let mut skipping = 0usize;
    for command in &scene.commands {
        let is_push = matches!(
            command,
            RenderCommand::PushLayer(_)
                | RenderCommand::PushClipLayer(_)
                | RenderCommand::PushMaskLayer(_)
        );
        if skipping > 0 {
            if is_push {
                skipping += 1;
            } else if matches!(command, RenderCommand::PopLayer) {
                skipping -= 1;
            }
            continue;
        }
        if matches!(command, RenderCommand::PopLayer) {
            if open.pop() == Some(Choice::Draw) {
                painter.pop_layer();
            }
            continue;
        }
        let choice = choose(command);
        if is_push {
            match choice {
                Choice::Skip => {
                    skipping = 1;
                    continue;
                }
                Choice::Unwrap => {
                    open.push(Choice::Unwrap);
                    continue;
                }
                Choice::Draw => open.push(Choice::Draw),
            }
        } else if choice != Choice::Draw {
            continue;
        }
        draw(command, painter, transform);
    }
    // A scene that left a layer open: closed, as the renderer insists.
    for choice in open.into_iter().rev() {
        if choice == Choice::Draw {
            painter.pop_layer();
        }
    }
}

/// One command, as `Scene::replay` draws it.
fn draw<S: PaintScene>(command: &RenderCommand, painter: &mut S, transform: Affine) {
    match command {
        RenderCommand::PushLayer(cmd) => painter.push_layer(
            cmd.fill,
            cmd.blend,
            cmd.alpha,
            transform * cmd.transform,
            &cmd.clip,
            cmd.filter.clone(),
            cmd.backdrop_filter.clone(),
        ),
        RenderCommand::PushClipLayer(cmd) => {
            painter.push_clip_layer(cmd.fill, transform * cmd.transform, &cmd.clip)
        }
        RenderCommand::PushMaskLayer(cmd) => {
            painter.push_mask_layer(cmd.fill, cmd.mode, transform * cmd.transform, &cmd.clip)
        }
        RenderCommand::PopLayer => painter.pop_layer(),
        RenderCommand::Stroke(cmd) => painter.stroke(
            &cmd.style,
            transform * cmd.transform,
            cmd.brush.as_ref(),
            cmd.brush_transform,
            &cmd.shape,
            cmd.anti_aliasing,
        ),
        RenderCommand::Fill(cmd) => painter.fill(
            cmd.fill,
            transform * cmd.transform,
            cmd.brush.as_ref(),
            cmd.brush_transform,
            &cmd.shape,
            cmd.anti_aliasing,
        ),
        RenderCommand::GlyphRun(cmd) => painter.draw_glyphs(
            &cmd.font_data,
            cmd.font_size,
            cmd.pixel_snap,
            &cmd.normalized_coords,
            cmd.embolden,
            &cmd.style,
            cmd.brush.as_ref(),
            cmd.brush_alpha,
            transform * cmd.transform,
            cmd.glyph_transform,
            cmd.glyphs.iter().copied(),
            cmd.anti_aliasing,
        ),
        RenderCommand::BoxShadow(cmd) => painter.draw_box_shadow(
            transform * cmd.transform,
            &cmd.box_shape,
            cmd.offset,
            cmd.spread,
            cmd.std_dev,
            cmd.color,
            cmd.kind,
        ),
    }
}

/// Whether `rect` reaches into any of `rects`.
pub fn touches(rect: Rect, rects: &[Rect]) -> bool {
    rects
        .iter()
        .any(|r| rect.x0 < r.x1 && r.x0 < rect.x1 && rect.y0 < r.y1 && r.y0 < rect.y1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyrender::AntiAliasing;
    use peniko::{Color, Fill};

    fn square(scene: &mut Scene, x: f64, y: f64, color: Color) {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            color,
            None,
            &Rect::new(x, y, x + 10., y + 10.),
            AntiAliasing::Enabled,
        );
    }

    #[test]
    fn a_moved_square_damages_where_it_was_and_where_it_is() {
        let mut old = Scene::new();
        square(&mut old, 0., 0., Color::WHITE);
        square(&mut old, 10., 10., Color::BLACK);
        let mut new = Scene::new();
        square(&mut new, 0., 0., Color::WHITE);
        square(&mut new, 300., 300., Color::BLACK);
        let Damage::Rects(rects) = between(&old, &new, 1024, 1024) else {
            panic!("expected rectangles");
        };
        assert!(touches(Rect::new(12., 12., 13., 13.), &rects));
        assert!(touches(Rect::new(305., 305., 306., 306.), &rects));
        assert!(!touches(Rect::new(600., 600., 601., 601.), &rects));
        assert_eq!(between(&new, &new, 1024, 1024), Damage::None);
    }

    #[test]
    fn a_square_moved_into_a_layer_damages_the_layer() {
        let clip = Rect::new(500., 0., 600., 100.);
        let mut old = Scene::new();
        old.push_layer(
            Fill::NonZero,
            peniko::Mix::Normal,
            0.5,
            Affine::IDENTITY,
            &clip,
            None,
            None,
        );
        old.pop_layer();
        square(&mut old, 520., 20., Color::BLACK);
        let mut new = Scene::new();
        new.push_layer(
            Fill::NonZero,
            peniko::Mix::Normal,
            0.5,
            Affine::IDENTITY,
            &clip,
            None,
            None,
        );
        square(&mut new, 520., 20., Color::BLACK);
        new.pop_layer();
        let Damage::Rects(rects) = between(&old, &new, 1024, 1024) else {
            panic!("expected rectangles");
        };
        assert!(touches(Rect::new(525., 25., 526., 26.), &rects));
    }

    #[test]
    fn a_layer_left_out_takes_what_it_encloses() {
        let mut scene = Scene::new();
        let clip = Rect::new(0., 0., 50., 50.);
        scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &clip);
        square(&mut scene, 0., 0., Color::BLACK);
        scene.pop_layer();
        square(&mut scene, 100., 100., Color::WHITE);
        let mut out = Scene::new();
        replay_where(
            &scene,
            &mut out,
            Affine::IDENTITY,
            |command| match command {
                RenderCommand::PushClipLayer(_) => Choice::Skip,
                _ => Choice::Draw,
            },
        );
        assert_eq!(out.commands.len(), 1);
        let mut out = Scene::new();
        replay_where(
            &scene,
            &mut out,
            Affine::IDENTITY,
            |command| match command {
                RenderCommand::PushClipLayer(_) => Choice::Unwrap,
                _ => Choice::Draw,
            },
        );
        assert_eq!(out.commands.len(), 2);
    }
}
