//! The fixture page driven without a window: its scripts, its timers, a click through the pointer
//! events the view sends, its pixels, its sandbox, and what a frame costs.
//!
//! `GPUI_HTML_SHOTS=<folder>` saves the frames rasterised as PNG files there.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use blitz_traits::events::{MouseEventButton, MouseEventButtons, UiEventData};
use gpui_html::input::{At, pointer};
use gpui_html::page::{Raster, Recorded};
use gpui_html::sandbox::Sandbox;
use gpui_html::{Page, PageSize};
use keyboard_types::Modifiers;
use url::Url;

const SIZE: PageSize = PageSize {
    width: 1024.,
    height: 700.,
    scale: 1.,
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/html/garden.html")
        .canonicalize()
        .unwrap()
}

fn open(size: PageSize) -> Page {
    let mut page = Page::open(&fixture(), size, false, || {}).unwrap();
    page.poll();
    page
}

/// The page as the owner's build makes it: the script put inside the HTML.
fn open_inline(size: PageSize) -> Page {
    let path = fixture();
    let folder = path.parent().unwrap();
    let html = std::fs::read_to_string(&path).unwrap();
    let script = std::fs::read_to_string(folder.join("proto.js")).unwrap();
    let html = html.replace(
        "<script src=\"proto.js\"></script>",
        &format!("<script>\n{script}\n</script>"),
    );
    assert!(!html.contains("proto.js\""));
    let base = Url::from_file_path(&path).unwrap();
    let mut page = Page::from_html(
        &html,
        base,
        Sandbox::new(folder).unwrap(),
        size,
        false,
        || {},
    )
    .unwrap();
    page.poll();
    page
}

fn ask(page: &mut Page, js: &str) -> String {
    page.eval(&format!("__blitz_send_message(String({js}))"));
    page.take_messages()
        .pop()
        .unwrap_or_else(|| panic!("no answer to {js}; errors: {:?}", page.errors()))
}

/// The centre of an element, in CSS pixels.
fn centre(page: &mut Page, selector: &str) -> (f32, f32) {
    let found = ask(
        page,
        &format!(
            "(function () {{ var r = document.querySelector({selector:?}).getBoundingClientRect(); \
             return (r.left + r.width / 2) + ',' + (r.top + r.height / 2) + ',' + r.width + ',' + r.height; }})()"
        ),
    );
    let parts: Vec<f32> = found.split(',').map(|p| p.parse().unwrap()).collect();
    assert!(
        parts[2] > 0. && parts[3] > 0.,
        "{selector} has no size: {found}"
    );
    (parts[0], parts[1])
}

fn click(page: &mut Page, (x, y): (f32, f32)) {
    let at = At { x, y };
    let scroll = page.scroll();
    let none = MouseEventButtons::None;
    let main = MouseEventButton::Main;
    let mods = Modifiers::empty();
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

struct Frame {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    scale: f32,
}

impl Frame {
    fn of(page: &mut Page, raster: &mut Raster) -> (Self, Recorded) {
        let recorded = page.record();
        let rgba = raster.rgba(&recorded);
        let frame = Frame {
            rgba,
            width: recorded.width,
            height: recorded.height,
            scale: recorded.scale,
        };
        (frame, recorded)
    }

    /// The colour at a point in CSS pixels.
    fn at(&self, (x, y): (f32, f32)) -> [u8; 4] {
        let x = ((x * self.scale) as u32).min(self.width - 1);
        let y = ((y * self.scale) as u32).min(self.height - 1);
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    fn save(&self, name: &str) {
        let Some(folder) = std::env::var_os("GPUI_HTML_SHOTS") else {
            return;
        };
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        image::save_buffer(
            folder.join(format!("{name}.png")),
            &self.rgba,
            self.width,
            self.height,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    }
}

fn is_white([r, g, b, _]: [u8; 4]) -> bool {
    r > 245 && g > 245 && b > 245
}

#[test]
fn the_scripts_build_the_page() {
    for (how, mut page) in [("src", open(SIZE)), ("inline", open_inline(SIZE))] {
        assert_eq!(page.errors(), &[] as &[String], "{how}");
        assert_eq!(
            ask(&mut page, "document.querySelectorAll('#list li').length"),
            "3",
            "{how}"
        );
        assert_eq!(
            ask(&mut page, "document.querySelectorAll('#icons svg').length"),
            "5",
            "{how}"
        );
        assert_eq!(
            ask(
                &mut page,
                "document.querySelectorAll('#icons path, #icons polyline, #icons circle, #icons rect').length"
            ),
            "6",
            "{how}"
        );
        assert_eq!(
            ask(&mut page, "localStorage.getItem('opened')"),
            "yes",
            "{how}"
        );
    }
}

#[test]
fn timers_run_when_polled() {
    let mut page = open(SIZE);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(30));
        page.poll();
        if ask(&mut page, "document.getElementById('ticks').textContent") == "3" {
            break;
        }
    }
    assert_eq!(
        ask(&mut page, "document.getElementById('ticks').textContent"),
        "3"
    );
    assert_eq!(
        ask(&mut page, "document.getElementById('status').textContent"),
        "Ready: 3 seeds"
    );
}

#[test]
fn a_click_runs_the_page_s_listener_and_the_frame_shows_it() {
    let mut page = open(SIZE);
    let mut raster = Raster::new();
    let (before, _) = Frame::of(&mut page, &mut raster);
    before.save("garden-before");

    // The header's green, the page's own background, the SVG sun drawn in red.
    let header = before.at((5., 5.));
    assert!(
        header[1] > header[0] && header[1] > header[2],
        "header {header:?}"
    );
    let sun = centre(&mut page, "#icons svg:nth-child(3)");
    let [r, g, b, _] = before.at(sun);
    assert!(
        r > g.saturating_add(40) && r > b.saturating_add(40),
        "sun {:?}",
        [r, g, b]
    );
    // The same shape, its `currentColor` an oklch() colour: drawn, in which colour is reported.
    let dot = centre(&mut page, "#icons svg:nth-child(5)");
    let drawn = before.at(dot);
    assert!(!is_white(drawn), "dot {drawn:?}");
    println!(
        "gpui-html cost: an inline SVG whose currentColor is oklch(55% 0.2 25), turned into rgb by the prelude, \
         is drawn in rgba{drawn:?} (a browser: about rgb(190, 40, 45)); with rgb(205, 60, 40): rgba{:?}",
        [r, g, b, 255]
    );
    assert!(
        drawn[0] > drawn[1].saturating_add(40),
        "oklch dot {drawn:?}"
    );
    // A stroked icon in that colour: the left side of the box's rounded square, 4 of 24 units in.
    let (bx, by) = centre(&mut page, "#icons svg:nth-child(4)");
    let stroke = before.at((bx - 20. + 40. * 4. / 24., by));
    assert!(!is_white(stroke), "box stroke {stroke:?}");

    let toggle = centre(&mut page, "#toggle");
    click(&mut page, toggle);
    assert_eq!(
        ask(&mut page, "document.getElementById('panel').className"),
        "card open"
    );
    let (after, _) = Frame::of(&mut page, &mut raster);
    after.save("garden-panel-open");
    let panel = centre(&mut page, "#panel");
    let clay = after.at(panel);
    assert!(!is_white(clay) && clay[0] > clay[2], "panel {clay:?}");

    let add = centre(&mut page, "#add");
    click(&mut page, add);
    assert_eq!(
        ask(&mut page, "document.querySelectorAll('#list li').length"),
        "4"
    );
    let seed = centre(&mut page, "#list li:nth-child(4)");
    click(&mut page, seed);
    assert_eq!(
        ask(
            &mut page,
            "document.querySelector('#list li:nth-child(4)').className"
        ),
        "picked"
    );
    let (last, _) = Frame::of(&mut page, &mut raster);
    last.save("garden-seed-picked");
}

#[test]
fn a_loop_that_never_ends_is_stopped_and_the_page_goes_on() {
    let mut page = open(SIZE);
    let started = Instant::now();
    page.eval("while (true) {}");
    let took = started.elapsed();
    println!("gpui-html cost: an endless loop stopped after {took:?}");
    assert!(
        page.errors()
            .iter()
            .any(|e| e.contains("RuntimeLimitError")),
        "{:?}",
        page.errors()
    );
    assert_eq!(ask(&mut page, "1 + 1"), "2");
}

#[test]
fn a_page_cannot_fetch_outside_its_folder_nor_the_network() {
    let mut page = open(SIZE);
    page.eval(
        "fetch('../../../Cargo.toml').then(function () { __blitz_send_message('outside loaded'); }, \
         function () { __blitz_send_message('outside refused'); }); \
         fetch('https://example.com/').then(function () { __blitz_send_message('network loaded'); }, \
         function () { __blitz_send_message('network refused'); }); \
         fetch('proto.js').then(function (r) { return r.text(); }).then(function (t) { \
         __blitz_send_message('own ' + (t.indexOf('seed') >= 0)); });",
    );
    let mut said = page.take_messages();
    for _ in 0..10 {
        if said.len() >= 3 {
            break;
        }
        page.poll();
        said.extend(page.take_messages());
    }
    said.sort();
    assert_eq!(said, ["network refused", "outside refused", "own true"]);
}

/// Not a check: which of the APIs prototypes often use the page does not have, printed for the
/// workflow's summary. A polyfill of the prelude counts as missing from Blitz.
#[test]
fn what_the_page_lacks() {
    let mut page = open(SIZE);
    let probes = [
        (
            "insertAdjacentHTML",
            "typeof Element.prototype.insertAdjacentHTML === 'function' && !Element.prototype.insertAdjacentHTML.gpuiHtml",
        ),
        (
            "Element.closest",
            "typeof Element.prototype.closest === 'function'",
        ),
        (
            "Element.matches",
            "typeof Element.prototype.matches === 'function'",
        ),
        (
            "Element.toggleAttribute",
            "typeof Element.prototype.toggleAttribute === 'function'",
        ),
        (
            "Element.scrollIntoView",
            "typeof Element.prototype.scrollIntoView === 'function'",
        ),
        (
            "Element.animate",
            "typeof Element.prototype.animate === 'function'",
        ),
        (
            "HTMLElement.dataset",
            "typeof document.body.dataset === 'object'",
        ),
        (
            "HTMLElement.focus",
            "typeof document.body.focus === 'function'",
        ),
        (
            "classList.toggle",
            "typeof document.body.classList.toggle === 'function'",
        ),
        (
            "document.createElementNS",
            "typeof document.createElementNS === 'function'",
        ),
        (
            "template.content",
            "typeof document.createElement('template').content === 'object'",
        ),
        ("getComputedStyle", "typeof getComputedStyle === 'function'"),
        (
            "requestAnimationFrame",
            "typeof requestAnimationFrame === 'function'",
        ),
        ("queueMicrotask", "typeof queueMicrotask === 'function'"),
        ("structuredClone", "typeof structuredClone === 'function'"),
        ("CustomEvent", "typeof CustomEvent === 'function'"),
        ("MutationObserver", "typeof MutationObserver === 'function'"),
        ("ResizeObserver", "typeof ResizeObserver === 'function'"),
        (
            "IntersectionObserver",
            "typeof IntersectionObserver === 'function'",
        ),
        ("matchMedia", "typeof matchMedia === 'function'"),
        (
            "Intl.DateTimeFormat",
            "typeof Intl === 'object' && typeof Intl.DateTimeFormat === 'function'",
        ),
        (
            "navigator.clipboard",
            "typeof navigator === 'object' && typeof navigator.clipboard === 'object'",
        ),
        (
            "history.pushState",
            "typeof history === 'object' && typeof history.pushState === 'function'",
        ),
        ("XMLHttpRequest", "typeof XMLHttpRequest === 'function'"),
        ("WebSocket", "typeof WebSocket === 'function'"),
    ];
    let mut missing = Vec::new();
    for (name, probe) in probes {
        let asked = format!(
            "(function () {{ try {{ return {probe}; }} catch (e) {{ return false; }} }})()"
        );
        if ask(&mut page, &asked) != "true" {
            missing.push(name);
        }
    }
    println!(
        "gpui-html cost: APIs missing from the page (Blitz + vibey, before any polyfill): {}",
        missing.join(", ")
    );
}

/// Not a check: what each step costs, printed for the workflow's summary.
#[test]
fn what_a_frame_costs() {
    for scale in [1., 2.] {
        let size = PageSize {
            width: 1280.,
            height: 800.,
            scale,
        };
        let started = Instant::now();
        let mut page = open(size);
        let opened = started.elapsed();
        let mut raster = Raster::new();
        let started = Instant::now();
        let first = page.record();
        let first_record = started.elapsed();
        let started = Instant::now();
        let _ = raster.rgba(&first);
        let first_raster = started.elapsed();
        let toggle = centre(&mut page, "#toggle");
        let frames = 20;
        let (mut resolve, mut paint, mut rast) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        for _ in 0..frames {
            click(&mut page, toggle);
            let recorded = page.record();
            resolve += recorded.resolve;
            paint += recorded.record;
            let started = Instant::now();
            let _ = raster.rgba(&recorded);
            rast += started.elapsed();
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000. / f64::from(frames);
        println!(
            "gpui-html cost: {}x{} at scale {scale}: open and scripts {:.1} ms; first frame: resolve and paint {:.1} ms, raster {:.1} ms; \
             after a click, per frame over {frames}: resolve {:.2} ms, paint {:.2} ms, raster {:.2} ms",
            size.width,
            size.height,
            opened.as_secs_f64() * 1000.,
            first_record.as_secs_f64() * 1000.,
            first_raster.as_secs_f64() * 1000.,
            ms(resolve),
            ms(paint),
            ms(rast),
        );
    }
}
