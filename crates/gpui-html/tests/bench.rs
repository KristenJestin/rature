//! Not a check: what a frame of a page full of animations costs, step by step, and what each way
//! of cutting the raster's cost saves; printed as `gpui-html bench:` lines for the workflow's
//! summary. The raster's threads are vello_cpu's own: as many as the process may use, less one,
//! eight at most (`taskset` narrows them).
//!
//! `GPUI_HTML_SHOTS=<folder>` saves a frame of each size there.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyrender::recording::RenderCommand;
use anyrender::{ImageRenderer as _, Scene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_traits::events::{MouseEventButton, MouseEventButtons, UiEventData};
use gpui_html::damage::{Choice, Damage, replay_where};
use gpui_html::input::{At, pointer};
use gpui_html::page::{Raster, RasterOptions};
use gpui_html::{Page, PageSize};
use keyboard_types::Modifiers;
use peniko::kurbo::Affine;

const CADENCE: Duration = Duration::from_millis(16);

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/html")
        .join(name)
        .canonicalize()
        .unwrap()
}

fn ask(page: &mut Page, js: &str) -> String {
    page.eval(&format!("__blitz_send_message(String({js}))"));
    page.take_messages()
        .pop()
        .unwrap_or_else(|| panic!("no answer to {js}; errors: {:?}", page.errors()))
}

fn centre(page: &mut Page, selector: &str) -> (f32, f32) {
    let found = ask(
        page,
        &format!(
            "(function () {{ var r = document.querySelector({selector:?}).getBoundingClientRect(); \
             return (r.left + r.width / 2) + ',' + (r.top + r.height / 2); }})()"
        ),
    );
    let (x, y) = found.split_once(',').unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

fn click(page: &mut Page, (x, y): (f32, f32)) {
    let at = At { x, y };
    let scroll = page.scroll();
    let (none, main, mods) = (
        MouseEventButtons::None,
        MouseEventButton::Main,
        Modifiers::empty(),
    );
    page.handle(UiEventData::PointerMove(pointer(
        at, scroll, main, none, mods,
    )));
    page.handle(UiEventData::PointerDown(pointer(
        at,
        scroll,
        main,
        main.into(),
        mods,
    )));
    page.handle(UiEventData::PointerUp(pointer(
        at, scroll, main, none, mods,
    )));
    page.poll();
}

/// Milliseconds: the median and the 90th percentile.
fn spread(mut samples: Vec<f64>) -> (f64, f64) {
    if samples.is_empty() {
        return (0., 0.);
    }
    samples.sort_by(f64::total_cmp);
    let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
    (at(0.5), at(0.9))
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

/// What each of three rasters costs over `frames` frames drawn at a display's pace, the page
/// going on meanwhile; and whether the one that draws only what changed draws what the others do.
struct Run {
    resolve: Vec<f64>,
    paint: Vec<f64>,
    whole: Vec<f64>,
    atlas: Vec<f64>,
    damage: Vec<f64>,
    drawn: Vec<f64>,
    rects: Vec<f64>,
    differing: usize,
    worst: u8,
    last: Option<Scene>,
}

fn run(page: &mut Page, rasters: &mut [Raster; 3], frames: usize, measured: bool) -> Run {
    let mut out = Run {
        resolve: vec![],
        paint: vec![],
        whole: vec![],
        atlas: vec![],
        damage: vec![],
        drawn: vec![],
        rects: vec![],
        differing: 0,
        worst: 0,
        last: None,
    };
    let [whole, atlas, damage] = rasters;
    for _ in 0..frames {
        let started = Instant::now();
        page.poll();
        let recorded = page.record();
        let t = Instant::now();
        let reference = whole.rgba(&recorded);
        let whole_ms = ms(t.elapsed());
        let t = Instant::now();
        let _ = atlas.rgba(&recorded);
        let atlas_ms = ms(t.elapsed());
        let t = Instant::now();
        let (pixels, drawn) = damage.draw(recorded.scene.clone(), recorded.width, recorded.height);
        let damage_ms = ms(t.elapsed());
        if measured {
            out.resolve.push(ms(recorded.resolve));
            out.paint.push(ms(recorded.record));
            out.whole.push(whole_ms);
            out.atlas.push(atlas_ms);
            out.damage.push(damage_ms);
            out.drawn
                .push(drawn.share(recorded.width, recorded.height) * 100.);
            out.rects.push(match &drawn {
                Damage::Rects(r) => r.len() as f64,
                _ => 0.,
            });
            for (a, b) in reference.chunks_exact(4).zip(pixels.chunks_exact(4)) {
                let diff = a
                    .iter()
                    .zip(b)
                    .map(|(x, y)| x.abs_diff(*y))
                    .max()
                    .unwrap_or(0);
                if diff > 2 {
                    out.differing += 1;
                }
                out.worst = out.worst.max(diff);
            }
        }
        out.last = Some(recorded.scene);
        if let Some(rest) = CADENCE.checked_sub(started.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    out
}

fn report(label: &str, run: &Run) {
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let (resolve, _) = spread(run.resolve.clone());
    let (paint, _) = spread(run.paint.clone());
    let (whole, whole90) = spread(run.whole.clone());
    let (atlas, atlas90) = spread(run.atlas.clone());
    let (damage, damage90) = spread(run.damage.clone());
    println!(
        "gpui-html bench: {label}, {} frames: resolve {resolve:.2} ms, paint {paint:.2} ms (medians); \
         raster whole {whole:.2} ms (p90 {whole90:.2}), whole with the glyph atlas {atlas:.2} ms (p90 {atlas90:.2}), \
         only what changed {damage:.2} ms (p90 {damage90:.2}), drawing {:.0}% of the frame in {:.1} rectangles on average; \
         pixels that differ from the whole raster: {} (largest difference {})",
        run.whole.len(),
        mean(&run.drawn),
        mean(&run.rects),
        run.differing,
        run.worst,
    );
}

/// What the scene is made of.
fn census(label: &str, scene: &Scene) {
    let (
        mut fills,
        mut strokes,
        mut runs,
        mut glyphs,
        mut layers,
        mut clips,
        mut masks,
        mut shadows,
    ) = (0, 0, 0, 0, 0, 0, 0, 0);
    for command in &scene.commands {
        match command {
            RenderCommand::Fill(_) => fills += 1,
            RenderCommand::Stroke(_) => strokes += 1,
            RenderCommand::GlyphRun(run) => {
                runs += 1;
                glyphs += run.glyphs.len();
            }
            RenderCommand::PushLayer(_) => layers += 1,
            RenderCommand::PushClipLayer(_) => clips += 1,
            RenderCommand::PushMaskLayer(_) => masks += 1,
            RenderCommand::BoxShadow(_) => shadows += 1,
            RenderCommand::PopLayer => {}
        }
    }
    println!(
        "gpui-html bench: {label}, the scene: {} commands: {fills} fills, {strokes} strokes, {runs} glyph runs ({glyphs} glyphs), \
         {layers} layers (opacity, blend), {clips} clip layers, {masks} mask layers, {shadows} box shadows",
        scene.commands.len()
    );
}

/// The same scene rasterised whole, each time without one kind of command: what that kind costs.
fn attribution(label: &str, scene: &Scene, width: u32, height: u32) {
    let mut renderer = VelloCpuImageRenderer::new(width, height);
    let mut buffer = vec![0u8; width as usize * height as usize * 4];
    let mut time = |choose: &dyn Fn(&RenderCommand) -> Choice| {
        let mut samples = vec![];
        for _ in 0..9 {
            let t = Instant::now();
            renderer.reset();
            renderer.render(
                |painter| replay_where(scene, painter, Affine::IDENTITY, |c| choose(c)),
                &mut buffer,
            );
            samples.push(ms(t.elapsed()));
        }
        spread(samples).0
    };
    let all = time(&|_| Choice::Draw);
    let no_glyphs = time(&|c| match c {
        RenderCommand::GlyphRun(_) => Choice::Skip,
        _ => Choice::Draw,
    });
    let no_layers = time(&|c| match c {
        RenderCommand::PushLayer(_) => Choice::Unwrap,
        _ => Choice::Draw,
    });
    let no_clips = time(&|c| match c {
        RenderCommand::PushClipLayer(_) | RenderCommand::PushMaskLayer(_) => Choice::Unwrap,
        _ => Choice::Draw,
    });
    let no_shadows = time(&|c| match c {
        RenderCommand::BoxShadow(_) => Choice::Skip,
        _ => Choice::Draw,
    });
    let no_strokes = time(&|c| match c {
        RenderCommand::Stroke(_) => Choice::Skip,
        _ => Choice::Draw,
    });
    let background = {
        let first = std::sync::atomic::AtomicBool::new(true);
        time(&move |_| {
            if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                Choice::Draw
            } else {
                Choice::Skip
            }
        })
    };
    println!(
        "gpui-html bench: {label}, where the raster goes (medians of 9): the whole scene {all:.2} ms; without its glyphs {no_glyphs:.2} ms; \
         its opacity layers unwrapped {no_layers:.2} ms; its clip layers unwrapped {no_clips:.2} ms; without box shadows {no_shadows:.2} ms; \
         without strokes {no_strokes:.2} ms; its white background alone {background:.2} ms"
    );
}

/// The same scene drawn again and again by one renderer, never reset then reset each time: what
/// the frames cost as they go.
fn growth(label: &str, scene: &Scene, width: u32, height: u32) {
    let mut buffer = vec![0u8; width as usize * height as usize * 4];
    for reset in [false, true] {
        let mut renderer = VelloCpuImageRenderer::new(width, height);
        let mut costs = vec![];
        for _ in 0..60 {
            let t = Instant::now();
            if reset {
                renderer.reset();
            }
            renderer.render(
                |painter| scene.replay(painter, Affine::IDENTITY),
                &mut buffer,
            );
            costs.push(ms(t.elapsed()));
        }
        println!(
            "gpui-html bench: {label}, one renderer {}: frame 1 {:.2} ms, frame 10 {:.2} ms, frame 30 {:.2} ms, frame 60 {:.2} ms",
            if reset {
                "reset before each frame"
            } else {
                "never reset (as anyrender's ImageRenderer::render leaves it)"
            },
            costs[0],
            costs[9],
            costs[29],
            costs[59],
        );
    }
}

#[test]
fn a_page_full_of_animations_frame_by_frame() {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    println!(
        "gpui-html bench: this process may use {threads} processors; vello_cpu rasterises on {} worker threads",
        threads.saturating_sub(1).min(8)
    );
    let sizes = [
        (
            "943x976 at scale 1 (the owner's window)",
            PageSize {
                width: 943.,
                height: 976.,
                scale: 1.,
            },
        ),
        (
            "1280x800 at scale 1",
            PageSize {
                width: 1280.,
                height: 800.,
                scale: 1.,
            },
        ),
        (
            "1280x800 at scale 2 (2560x1600 pixels)",
            PageSize {
                width: 1280.,
                height: 800.,
                scale: 2.,
            },
        ),
    ];
    for (name, size) in sizes {
        let label = format!("animations.html, {name}, {threads} processors");
        let mut page = Page::open(&fixture("animations.html"), size, false, || {}).unwrap();
        page.poll();
        let mut rasters = [
            Raster::new(),
            Raster::with(RasterOptions {
                glyph_cache: true,
                ..Default::default()
            }),
            Raster::with(RasterOptions {
                partial: true,
                ..Default::default()
            }),
        ];
        // Its timers and first transitions under way, every raster warm.
        let _ = run(&mut page, &mut rasters, 40, false);
        let resting = run(&mut page, &mut rasters, 90, true);
        report(&format!("{label}, its loops running"), &resting);
        // Five cards clicked: a switch, a panel, a flip, a list in cascade, a ripple.
        for selector in ["#switch", "#open", "#flip", "#stagger-btn", "#ripple"] {
            let at = centre(&mut page, selector);
            click(&mut page, at);
        }
        let clicked = run(&mut page, &mut rasters, 45, true);
        report(&format!("{label}, five cards just clicked"), &clicked);
        if let Some(scene) = &resting.last {
            let (width, height) = (
                (size.width * size.scale).round() as u32,
                (size.height * size.scale).round() as u32,
            );
            census(&label, scene);
            growth(&label, scene, width, height);
            attribution(&label, scene, width, height);
            if let Some(folder) = std::env::var_os("GPUI_HTML_SHOTS") {
                let mut raster = Raster::new();
                let (pixels, _) = raster.draw(scene.clone(), width, height);
                std::fs::create_dir_all(&folder).unwrap();
                image::save_buffer(
                    PathBuf::from(folder).join(format!("animations-{width}x{height}.png")),
                    pixels,
                    width,
                    height,
                    image::ExtendedColorType::Rgba8,
                )
                .unwrap();
            }
        }
        if !page.errors().is_empty() {
            println!(
                "gpui-html bench: {label}: script errors {:?}",
                page.errors()
            );
        }
    }
}
