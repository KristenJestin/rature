//! What the owner saw on his own pages, each reproduced on an invented one: an animation frame
//! counter, a table's rows hovered, a page rebuilt by `innerHTML` at each click, its icons, the
//! frames drawn in part against the same frames drawn whole, and text as each look draws it.
//! Lines `gpui-html check:` go to the workflow's summary.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use blitz_traits::events::{MouseEventButton, MouseEventButtons, UiEventData};
use gpui_html::input::{At, pointer};
use gpui_html::page::{Raster, RasterOptions, Recorded, Steps, TextLook};
use gpui_html::sandbox::Sandbox;
use gpui_html::{Page, PageSize};
use keyboard_types::Modifiers;
use url::Url;

const CADENCE: Duration = Duration::from_millis(16);

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/html")
        .canonicalize()
        .unwrap()
}

fn open(name: &str, size: PageSize) -> Page {
    let mut page = Page::open(&folder().join(name), size, false, || {}).unwrap();
    page.poll();
    page
}

fn ask(page: &mut Page, js: &str) -> String {
    page.eval(&format!("__blitz_send_message(String({js}))"));
    page.take_messages()
        .pop()
        .unwrap_or_else(|| panic!("no answer to {js}; errors: {:?}", page.errors()))
}

/// An element's box, in CSS pixels: left, top, width, height.
fn rect(page: &mut Page, js_element: &str) -> (f32, f32, f32, f32) {
    let found = ask(
        page,
        &format!(
            "(function () {{ var r = ({js_element}).getBoundingClientRect(); \
             return r.left + ',' + r.top + ',' + r.width + ',' + r.height; }})()"
        ),
    );
    let p: Vec<f32> = found.split(',').map(|p| p.parse().unwrap()).collect();
    (p[0], p[1], p[2], p[3])
}

fn centre(page: &mut Page, js_element: &str) -> (f32, f32) {
    let (x, y, w, h) = rect(page, js_element);
    (x + w / 2., y + h / 2.)
}

fn move_to(page: &mut Page, (x, y): (f32, f32)) {
    let scroll = page.scroll();
    page.handle(UiEventData::PointerMove(pointer(
        At { x, y },
        scroll,
        MouseEventButton::Main,
        MouseEventButtons::None,
        Modifiers::empty(),
    )));
}

/// A click; how long the page took to handle it, its listeners included.
fn click(page: &mut Page, (x, y): (f32, f32)) -> Duration {
    let at = At { x, y };
    let scroll = page.scroll();
    let (none, main, mods) = (
        MouseEventButtons::None,
        MouseEventButton::Main,
        Modifiers::empty(),
    );
    let started = Instant::now();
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
    started.elapsed()
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

fn steps(s: &Steps) -> String {
    format!(
        "frame callbacks {:.1} ms, style and layout {:.1} ms, icons {:.1} ms, restyle {:.1} ms",
        ms(s.scripts),
        ms(s.style),
        ms(s.svg),
        ms(s.restyle)
    )
}

/// Frames drawn at a display's pace, whole and in part, until the page rests or `limit` passes.
struct Frames {
    count: usize,
    elapsed: Duration,
    first: Option<(Duration, Steps)>,
    slowest: Duration,
    resting: bool,
    /// Pixels the frames drawn in part got wrong, over all frames.
    wrong: usize,
    rgba: Vec<u8>,
    width: u32,
    scale: f32,
}

impl Frames {
    fn at(&self, (x, y): (f32, f32)) -> [u8; 4] {
        let i = ((y * self.scale) as usize * self.width as usize + (x * self.scale) as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

fn frames(page: &mut Page, whole: &mut Raster, partial: &mut Raster, limit: Duration) -> Frames {
    let started = Instant::now();
    let mut out = Frames {
        count: 0,
        elapsed: Duration::ZERO,
        first: None,
        slowest: Duration::ZERO,
        resting: false,
        wrong: 0,
        rgba: vec![],
        width: 0,
        scale: 1.,
    };
    loop {
        let frame_started = Instant::now();
        page.poll();
        let recorded: Recorded = page.record();
        out.count += 1;
        out.first.get_or_insert((recorded.resolve, recorded.steps));
        out.slowest = out.slowest.max(recorded.resolve);
        let rgba = whole.rgba(&recorded);
        let (drawn, _) = partial.draw(recorded.scene.clone(), recorded.width, recorded.height);
        out.wrong += rgba
            .chunks_exact(4)
            .zip(drawn.chunks_exact(4))
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
            .count();
        out.rgba = rgba;
        out.width = recorded.width;
        out.scale = recorded.scale;
        if !recorded.animating {
            out.resting = true;
            break;
        }
        if started.elapsed() > limit {
            break;
        }
        if let Some(rest) = CADENCE.checked_sub(frame_started.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    out.elapsed = started.elapsed();
    out
}

fn rasters() -> (Raster, Raster) {
    (
        Raster::new(),
        Raster::with(RasterOptions {
            partial: true,
            ..Default::default()
        }),
    )
}

#[test]
fn request_animation_frame_runs_with_each_frame_and_its_time() {
    let size = PageSize {
        width: 943.,
        height: 1200.,
        scale: 1.,
    };
    let mut page = open("animations.html", size);
    let (mut whole, mut partial) = rasters();
    let _ = frames(
        &mut page,
        &mut whole,
        &mut partial,
        Duration::from_millis(300),
    );
    let first: i64 = ask(&mut page, "document.getElementById('count').textContent")
        .parse()
        .unwrap();
    let _ = frames(
        &mut page,
        &mut whole,
        &mut partial,
        Duration::from_millis(300),
    );
    let second: i64 = ask(&mut page, "document.getElementById('count').textContent")
        .parse()
        .unwrap();
    let now = ask(
        &mut page,
        "typeof performance.now() + ' ' + Math.round(performance.now())",
    );
    println!(
        "gpui-html check: the requestAnimationFrame counter (card 13) reads {first}, then {second} 300 ms later; performance.now(): {now}"
    );
    assert!(
        second != first && (first > 0 || second > 0),
        "{first} {second}"
    );

    // A page that asks for three frames is drawn three times, then rests.
    let html = "<p id=n>0</p><script>var n = 0; function f() { n++; document.getElementById('n').textContent = n; \
                if (n < 3) requestAnimationFrame(f); } requestAnimationFrame(f);</script>";
    let base = Url::from_file_path(folder().join("inline.html")).unwrap();
    let mut page = Page::from_html(
        html,
        base,
        Sandbox::new(&folder()).unwrap(),
        size,
        false,
        || {},
    )
    .unwrap();
    page.poll();
    let run = frames(&mut page, &mut whole, &mut partial, Duration::from_secs(2));
    let n = ask(&mut page, "n");
    println!(
        "gpui-html check: a page asking for three animation frames: n = {n} after {} frames, at rest: {}",
        run.count, run.resting
    );
    assert_eq!(n, "3");
    assert!(run.resting, "the page still asks for frames");
}

#[test]
fn a_table_s_rows_hovered_one_then_the_other_then_left() {
    let size = PageSize {
        width: 943.,
        height: 1200.,
        scale: 1.,
    };
    let mut page = open("animations.html", size);
    // A swatch of the same colour, still: Stylo's color-mix, without hover nor transition.
    page.eval(
        "var sw = document.createElement('div'); sw.id = 'sw'; \
         sw.style.cssText = 'position:absolute;left:0;top:0;width:24px;height:24px;background:color-mix(in oklch, oklch(65% 0.22 25) 20%, #fff)'; \
         document.body.appendChild(sw);",
    );
    let (mut whole, mut partial) = rasters();
    let wait = Duration::from_millis(700);
    let mut run = frames(&mut page, &mut whole, &mut partial, wait);
    let cells = "document.querySelectorAll('table td')";
    let first = format!("{cells}[0]");
    let second = format!("{cells}[2]");
    // Inside each cell, clear of its text.
    let probe = |page: &mut Page, cell: &str| {
        let (x, y, _, h) = rect(page, cell);
        (x + 3., y + h / 2.)
    };
    let (p1, p2) = (probe(&mut page, &first), probe(&mut page, &second));
    let computed = |page: &mut Page| {
        ask(
            page,
            &format!(
                "getComputedStyle({cells}[0]).backgroundColor + ' | ' + getComputedStyle({cells}[2]).backgroundColor"
            ),
        )
    };
    let swatch = ask(
        &mut page,
        "getComputedStyle(document.getElementById('sw')).backgroundColor",
    );
    println!(
        "gpui-html check: color-mix(in oklch, oklch(65% 0.22 25) 20%, #fff), still: computed {swatch}, drawn rgba{:?} (a browser: about rgb(250, 221, 218))",
        run.at((10., 10.))
    );
    let mut report = vec![format!(
        "before: rows 1 and 2 drawn rgba{:?} rgba{:?}",
        run.at(p1),
        run.at(p2)
    )];
    for (label, to) in [
        ("over row 1", centre(&mut page, &first)),
        ("over row 2", centre(&mut page, &second)),
        ("outside", (5., 5.)),
    ] {
        move_to(&mut page, to);
        let mid = frames(
            &mut page,
            &mut whole,
            &mut partial,
            Duration::from_millis(200),
        );
        let mid_colours = (mid.at(p1), mid.at(p2));
        run = frames(&mut page, &mut whole, &mut partial, wait);
        report.push(format!(
            "{label}: 200 ms in, rows drawn rgba{:?} rgba{:?}; 900 ms in, rgba{:?} rgba{:?}, computed {}; pixels the partial frames got wrong: {}",
            mid_colours.0,
            mid_colours.1,
            run.at(p1),
            run.at(p2),
            computed(&mut page),
            mid.wrong + run.wrong
        ));
    }
    for line in report {
        println!("gpui-html check: table hover (card 14), {line}");
    }
}

#[test]
fn a_page_rebuilt_by_inner_html_at_each_click() {
    // The owner's window.
    let size = PageSize {
        width: 943.,
        height: 460.,
        scale: 1.,
    };
    let started = Instant::now();
    let mut page = open("app.html", size);
    let opened = started.elapsed();
    let (mut whole, mut partial) = rasters();
    let limit = Duration::from_secs(3);
    let run = frames(&mut page, &mut whole, &mut partial, limit);
    let svgs = ask(&mut page, "document.querySelectorAll('svg').length");
    let (first, first_steps) = run.first.unwrap();
    println!(
        "gpui-html check: app.html ({svgs} inline icons) opened in {:.1} ms; first frame resolved in {:.1} ms ({}); at rest after {} frames, {:.0} ms",
        ms(opened),
        ms(first),
        steps(&first_steps),
        run.count,
        ms(run.elapsed)
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());

    let mut lines = vec![];
    let mut wrong = run.wrong;
    // Hovering a menu entry changes its background and its icon's colour.
    let entry = "document.querySelectorAll('#side a')[2]";
    let (ex, ey, _, eh) = rect(&mut page, entry);
    let probe = (ex + 4., ey + eh / 2.);
    let before = run.at(probe);
    let over = centre(&mut page, entry);
    move_to(&mut page, over);
    let hovered = frames(&mut page, &mut whole, &mut partial, limit);
    wrong += hovered.wrong;
    lines.push(format!(
        "a menu entry hovered: rgba{before:?} then rgba{:?}, {} frames to rest, slowest resolve {:.1} ms",
        hovered.at(probe),
        hovered.count,
        ms(hovered.slowest)
    ));
    let mut resting = hovered.resting;

    for (label, target) in [
        ("a menu entry clicked", entry.to_string()),
        (
            "a table row clicked (tr.hl, transition 1 s)",
            "document.querySelectorAll('tbody tr')[1]".to_string(),
        ),
        (
            "the bell clicked (a panel)",
            "document.querySelector('[data-a=bell]')".to_string(),
        ),
        (
            "a row's button clicked",
            "document.querySelectorAll('[data-a=edit]')[0]".to_string(),
        ),
    ] {
        let at = centre(&mut page, &target);
        let handled = click(&mut page, at);
        let after = frames(&mut page, &mut whole, &mut partial, limit);
        wrong += after.wrong;
        resting &= after.resting;
        let (first, first_steps) = after.first.unwrap();
        lines.push(format!(
            "{label}: handled in {:.1} ms (its listener rebuilding the page), next frame resolved in {:.1} ms ({}), slowest {:.1} ms, at rest after {} frames, {:.0} ms",
            ms(handled),
            ms(first),
            steps(&first_steps),
            ms(after.slowest),
            after.count,
            ms(after.elapsed)
        ));
    }
    for line in lines {
        println!("gpui-html check: app.html at 943x460, {line}");
    }
    println!(
        "gpui-html check: app.html, pixels the frames drawn in part got wrong against the same frames drawn whole: {wrong}"
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
    assert!(resting, "the page never came to rest");
}

/// Background transitions of 2 s, linear, drawn halfway: from which colour to which the cyan of
/// the table's rows comes.
#[test]
fn colour_transitions_halfway() {
    let size = PageSize {
        width: 200.,
        height: 300.,
        scale: 1.,
    };
    let cases = [
        (
            "transparent",
            "color-mix(in oklch, oklch(65% 0.22 25) 20%, #fff)",
        ),
        ("transparent", "oklch(0.93 0.044 25)"),
        ("transparent", "rgb(255, 221, 217)"),
        ("white", "color-mix(in oklch, oklch(65% 0.22 25) 20%, #fff)"),
        ("rgba(255, 221, 217, 0)", "oklch(0.93 0.044 25)"),
        ("oklch(0.93 0.044 25 / 0)", "oklch(0.93 0.044 25)"),
    ];
    let mut css = String::from(
        "body { margin: 0 } div { width: 40px; height: 40px; transition: background 2s linear }",
    );
    let mut divs = String::new();
    for (i, (from, to)) in cases.iter().enumerate() {
        css.push_str(&format!(
            " #c{i} {{ background: {from} }} #c{i}.on {{ background: {to} }}"
        ));
        divs.push_str(&format!("<div id=c{i}></div>"));
    }
    let html = format!("<style>{css}</style>{divs}");
    let base = Url::from_file_path(folder().join("inline.html")).unwrap();
    let mut page = Page::from_html(
        &html,
        base,
        Sandbox::new(&folder()).unwrap(),
        size,
        false,
        || {},
    )
    .unwrap();
    page.poll();
    let (mut whole, mut partial) = rasters();
    let _ = frames(
        &mut page,
        &mut whole,
        &mut partial,
        Duration::from_millis(100),
    );
    page.eval("document.querySelectorAll('div').forEach(function (d) { d.classList.add('on'); })");
    let run = frames(
        &mut page,
        &mut whole,
        &mut partial,
        Duration::from_millis(1000),
    );
    for (i, (from, to)) in cases.iter().enumerate() {
        let drawn = run.at((20., 20. + 40. * i as f32));
        let computed = ask(
            &mut page,
            &format!("getComputedStyle(document.getElementById('c{i}')).backgroundColor"),
        );
        println!(
            "gpui-html check: background from {from} to {to}, about halfway: drawn rgba{drawn:?}, computed {computed}"
        );
    }
}

#[test]
fn text_as_each_look_draws_it() {
    let size = PageSize {
        width: 800.,
        height: 320.,
        scale: 1.,
    };
    for look in [TextLook::Hinted, TextLook::Plain, TextLook::Darkened] {
        let mut page = open("text.html", size);
        let recorded = page.record();
        let mut raster = Raster::with(RasterOptions {
            text: look,
            ..Default::default()
        });
        let rgba = raster.rgba(&recorded);
        // Ink: how dark the page is on average, 0 for white.
        let ink: f64 = rgba
            .chunks_exact(4)
            .map(|p| 1. - (f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2])) / 765.)
            .sum::<f64>()
            / (rgba.len() / 4) as f64;
        let name = format!("{look:?}").to_lowercase();
        println!("gpui-html check: text.html drawn {name}: ink {ink:.5}");
        if let Some(folder) = std::env::var_os("GPUI_HTML_SHOTS") {
            std::fs::create_dir_all(&folder).unwrap();
            image::save_buffer(
                PathBuf::from(folder).join(format!("text-{name}.png")),
                &rgba,
                recorded.width,
                recorded.height,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        }
    }
}
