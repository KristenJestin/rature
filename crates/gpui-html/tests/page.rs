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

/// The fixture's files copied to a folder of the test's own, to be rewritten there.
fn copied(name: &str) -> PathBuf {
    let from = fixture();
    let from = from.parent().unwrap();
    let folder = std::env::temp_dir().join(format!("gpui-html-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    for file in ["garden.html", "proto.js", "garden.css", "other.html"] {
        std::fs::copy(from.join(file), folder.join(file)).unwrap();
    }
    folder.canonicalize().unwrap()
}

/// Draws the page until `js` says `want`, the files it loads coming on threads of their own.
fn until(page: &mut Page, js: &str, want: &str) -> String {
    let started = Instant::now();
    loop {
        let _ = page.record();
        page.poll();
        let got = ask(page, js);
        if got.contains(want) || started.elapsed() > Duration::from_secs(5) {
            return got;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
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

#[test]
fn a_link_asks_to_go_and_an_anchor_scrolls_the_page() {
    let mut page = open(SIZE);
    let _ = page.record();
    let other = centre(&mut page, "#other");
    click(&mut page, other);
    let asked = page.take_navigations();
    assert!(
        asked
            .iter()
            .any(|u| u.path().ends_with("/other.html") && u.fragment() == Some("tools")),
        "{asked:?}"
    );
    let web = centre(&mut page, "#web");
    click(&mut page, web);
    let asked = page.take_navigations();
    assert!(
        asked
            .iter()
            .any(|u| u.as_str() == "https://example.com/seeds"),
        "{asked:?}"
    );
    // Still the same page: a link is the embedder's to follow.
    assert_eq!(
        ask(&mut page, "document.querySelectorAll('#list li').length"),
        "3"
    );
    let before = page.scroll();
    let jump = centre(&mut page, "#jump");
    click(&mut page, jump);
    let _ = page.record();
    let _ = page.record();
    assert_eq!(page.take_navigations(), Vec::<Url>::new());
    println!(
        "gpui-html cost: a link to #swap-log scrolled the page from {before:?} to {:?}",
        page.scroll()
    );
    assert!(page.scroll().1 > before.1 + 500., "{:?}", page.scroll());
}

fn open_named(name: &str) -> Page {
    let path = fixture().parent().unwrap().join(name);
    let mut page = Page::open(&path, SIZE, false, || {}).unwrap();
    page.poll();
    let _ = page.record();
    page
}

fn key(named: keyboard_types::NamedKey) -> UiEventData {
    UiEventData::KeyDown(blitz_traits::events::BlitzKeyEvent {
        key: keyboard_types::Key::Named(named),
        code: keyboard_types::Code::Unidentified,
        modifiers: Modifiers::empty(),
        location: keyboard_types::Location::Standard,
        is_auto_repeating: false,
        is_composing: false,
        state: blitz_traits::events::KeyState::Pressed,
        text: None,
    })
}

/// A page listening once, on the document, its buttons made again by innerHTML at each change.
#[test]
fn a_page_that_listens_on_the_document_hears_its_clicks_and_keys() {
    let mut page = open_named("delegated.html");
    assert_eq!(page.errors(), &[] as &[String]);
    // On the text of a button: the listener sees an element, and `closest` finds the button.
    let text = centre(&mut page, "#more span");
    click(&mut page, text);
    let _ = page.record();
    let log = ask(&mut page, "S.log.join(' ')");
    println!("gpui-html cost: a click on a button's text, heard on the document: {log}");
    assert_eq!(ask(&mut page, "S.count"), "2", "{log}; {:?}", page.errors());
    // On its icon, a fresh button made by innerHTML.
    let icon = centre(&mut page, "#more svg");
    click(&mut page, icon);
    let _ = page.record();
    assert_eq!(ask(&mut page, "S.count"), "4", "{:?}", page.errors());
    // The panel opened by a click, closed by Escape heard on the document.
    let labels = centre(&mut page, "#panel-button");
    click(&mut page, labels);
    let _ = page.record();
    assert_eq!(ask(&mut page, "S.panel"), "true");
    page.handle(key(keyboard_types::NamedKey::Escape));
    page.poll();
    assert_eq!(ask(&mut page, "S.panel"), "false", "{:?}", page.errors());
    // Opened again, closed by a click outside it.
    let labels = centre(&mut page, "#panel-button");
    click(&mut page, labels);
    let _ = page.record();
    click(&mut page, (600., 600.));
    assert_eq!(ask(&mut page, "S.panel"), "false");
    // A checkbox ticked: its `change` reaches the document, once (not by the window too).
    let ripe = centre(&mut page, "#ripe");
    click(&mut page, ripe);
    let log = ask(&mut page, "S.log.join(' ')");
    println!("gpui-html cost: what the document heard: {log}");
    assert_eq!(log.matches("change:ripe:true").count(), 1, "{log}");
    // The page is shown: `document.hidden` is false, as a visible tab's.
    assert_eq!(
        ask(
            &mut page,
            "document.hidden + ' ' + document.visibilityState"
        ),
        "false visible"
    );
    // What delegation reads.
    assert_eq!(
        ask(
            &mut page,
            "document.getElementById('more').dataset.maxCount + ' ' + document.getElementById('more').tagName + ' ' + document.getElementById('more').matches('[data-a]')"
        ),
        "9 BUTTON true"
    );
    // A listener that throws: kept, and said (on the standard error too).
    let fail = centre(&mut page, "#fail");
    click(&mut page, fail);
    assert!(
        page.errors()
            .iter()
            .any(|e| e.contains("the shelf is full")),
        "{:?}",
        page.errors()
    );
}

fn between(value: u8, low: u8, high: u8) -> bool {
    (low..=high).contains(&value)
}

/// The top left of an element, in CSS pixels.
fn corner(page: &mut Page, selector: &str) -> (f32, f32) {
    let found = ask(
        page,
        &format!(
            "(function () {{ var r = document.querySelector({selector:?}).getBoundingClientRect(); return r.left + ',' + r.top; }})()"
        ),
    );
    let (x, y) = found.split_once(',').unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

/// The fixture's transitions and animation last seconds, linear: a frame 4 s in is halfway.
#[test]
fn css_transitions_and_animations_are_drawn_between_their_ends() {
    let mut page = open_named("motion.html");
    let mut raster = Raster::new();
    let pulse = centre(&mut page, "#pulse");
    let (first, recorded) = Frame::of(&mut page, &mut raster);
    assert!(
        recorded.animating,
        "an endless animation keeps the page drawing"
    );
    let before = first.at(pulse);
    // A class added by a script starts two transitions; the pointer over a box, a third.
    let go = centre(&mut page, "#go");
    click(&mut page, go);
    let _ = page.record();
    let hover = centre(&mut page, "#hover");
    let scroll = page.scroll();
    page.handle(UiEventData::PointerMove(pointer(
        At {
            x: hover.0,
            y: hover.1,
        },
        scroll,
        MouseEventButton::Main,
        MouseEventButtons::None,
        Modifiers::empty(),
    )));
    let started = Instant::now();
    let _ = page.record();
    std::thread::sleep(Duration::from_millis(4000));
    let (halfway, recorded) = Frame::of(&mut page, &mut raster);
    halfway.save("motion-halfway");
    let after = halfway.at(pulse);
    let fade = halfway.at(centre(&mut page, "#fade"));
    let hovered = halfway.at(hover);
    let (left, top) = corner(&mut page, "#track");
    let slid_in = halfway.at((left + 200., top + 30.));
    let slid_from = halfway.at((left + 50., top + 30.));
    // The switch's knob, a ::after moved by `transition: 8s linear`: halfway, 100 px in.
    let (sx, sy) = corner(&mut page, "#switch");
    let knob_halfway = halfway.at((sx + 120., sy + 20.));
    let knob_start = halfway.at((sx + 10., sy + 20.));
    println!(
        "gpui-html cost: a ::after knob by a shorthand transition: rgba{knob_start:?} where it was, rgba{knob_halfway:?} halfway"
    );
    assert!(
        knob_halfway[0] < 180 && knob_halfway[1] < 60,
        "knob not halfway: {knob_halfway:?}"
    );
    assert!(
        knob_start[1] > 180,
        "knob still at its start: {knob_start:?}"
    );
    println!(
        "gpui-html cost: {:?} into the transitions: @keyframes rgba{before:?} then rgba{after:?}; \
         opacity by a class rgba{fade:?}; :hover background rgba{hovered:?}; \
         transform by a class: rgba{slid_from:?} where it was, rgba{slid_in:?} halfway",
        started.elapsed()
    );
    assert!(recorded.animating);
    assert_ne!(before, after, "the @keyframes animation did not move");
    assert!(between(fade[0], 40, 215), "opacity not halfway: {fade:?}");
    assert!(
        between(hovered[0], 40, 215) && between(hovered[2], 40, 215),
        "hover not halfway: {hovered:?}"
    );
    assert!(
        slid_in[1] > slid_in[0].saturating_add(40) && is_white(slid_from),
        "transform not halfway: {slid_from:?} {slid_in:?}"
    );
}

#[test]
fn a_page_at_rest_asks_for_no_frame() {
    let mut page = open(SIZE);
    let _ = page.record();
    let recorded = page.record();
    assert!(!recorded.animating);
}

#[test]
fn with_reduced_motion_transitions_and_animations_end_at_once() {
    let mut page = open_named("motion.html");
    page.set_reduced_motion(true);
    let mut raster = Raster::new();
    let _ = Frame::of(&mut page, &mut raster);
    let go = centre(&mut page, "#go");
    click(&mut page, go);
    let _ = page.record();
    let (frame, recorded) = Frame::of(&mut page, &mut raster);
    let fade = frame.at(centre(&mut page, "#fade"));
    assert!(fade[0] < 20, "the fade did not end at once: {fade:?}");
    assert!(!recorded.animating, "still animating with reduced motion");
}

#[test]
fn an_icon_styled_by_a_class_alone_is_drawn_as_its_class_says() {
    let mut page = open(SIZE);
    let mut raster = Raster::new();
    let (frame, _) = Frame::of(&mut page, &mut raster);
    frame.save("garden-classed-icons");
    let (cx, cy) = centre(&mut page, "#classed svg:nth-child(1)");
    // `fill: none`: inside the ring, away from its tick, the card shows through.
    let inside = frame.at((cx - 9., cy - 9.));
    // `stroke: currentColor`, 1.8 of 24 units: the ring itself, 18 px right of the centre.
    let ring = frame.at((cx + 18., cy));
    println!(
        "gpui-html cost: a Lucide-like icon styled by its class alone: inside rgba{inside:?}, its stroke rgba{ring:?}"
    );
    assert!(is_white(inside), "filled: {inside:?}");
    assert!(
        ring[0] < 150 && ring[1] < 150 && ring[2] < 150,
        "no stroke: {ring:?}"
    );
}

#[test]
fn dates_are_formatted_for_their_locale() {
    let mut page = open(SIZE);
    let when = ask(&mut page, "document.getElementById('when').textContent");
    let number = ask(
        &mut page,
        "new Intl.NumberFormat('fr-FR').format(1234.5) + ' / ' + new Date(2026, 11, 4).toLocaleDateString('en-GB')",
    );
    println!(
        "gpui-html cost: toLocaleDateString('fr-FR', …) gives {when:?}; Intl.NumberFormat and en-GB: {number:?}"
    );
    assert!(
        when.contains("décembre") && when.contains("09:00"),
        "{when}"
    );
}

#[test]
fn the_page_hears_the_window_s_dark_theme() {
    let mut page = open(SIZE);
    let mut raster = Raster::new();
    let below = (600., 650.);
    let (light, _) = Frame::of(&mut page, &mut raster);
    let [r, g, b, _] = light.at(below);
    assert!(r > 200 && g > 200 && b > 200, "light {:?}", [r, g, b]);
    page.set_dark(true);
    let (dark, _) = Frame::of(&mut page, &mut raster);
    dark.save("garden-dark");
    let [r, g, b, _] = dark.at(below);
    assert!(r < 80 && g < 80 && b < 80, "dark {:?}", [r, g, b]);
}

#[test]
fn a_rewritten_style_element_applies_without_running_the_scripts_again() {
    let folder = copied("restyle");
    let path = folder.join("garden.html");
    let mut page = Page::open(&path, SIZE, false, || {}).unwrap();
    page.poll();
    let mut raster = Raster::new();
    let _ = Frame::of(&mut page, &mut raster);
    let add = centre(&mut page, "#add");
    click(&mut page, add);
    assert_eq!(
        ask(&mut page, "document.querySelectorAll('#list li').length"),
        "4"
    );
    let html = std::fs::read_to_string(&path)
        .unwrap()
        .replace("--leaf: oklch(62% 0.17 145);", "--leaf: rgb(20, 40, 200);");
    assert!(page.restyle(&html));
    // The scripts did not run again: the seed added is still there.
    assert_eq!(
        ask(&mut page, "document.querySelectorAll('#list li').length"),
        "4"
    );
    let (frame, _) = Frame::of(&mut page, &mut raster);
    let [r, g, b, _] = frame.at((5., 5.));
    assert!(b > 150 && r < 80 && g < 80, "header {:?}", [r, g, b]);
    // A change outside the <style> elements is not a restyle.
    let html = html.replace("Seed swap planner</h1>", "Seed swap</h1>");
    assert!(!page.restyle(&html));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_rewritten_style_sheet_is_loaded_again() {
    let folder = copied("sheet");
    let mut page = Page::open(&folder.join("garden.html"), SIZE, false, || {}).unwrap();
    page.poll();
    let colour = "getComputedStyle(document.getElementById('status')).color";
    let first = until(&mut page, colour, "30, 90, 60");
    assert!(first.contains("30, 90, 60"), "{first}");
    let sheet = folder.join("garden.css");
    assert!(
        page.files_read().contains(&sheet),
        "{:?}",
        page.files_read()
    );
    std::fs::write(&sheet, "#status { color: rgb(200, 10, 10); }\n").unwrap();
    assert!(page.reload_sheet(&Url::from_file_path(&sheet).unwrap(), 1));
    let second = until(&mut page, colour, "200, 10, 10");
    assert!(second.contains("200, 10, 10"), "{second}");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn opened_again_it_keeps_its_storage_its_fields_and_its_scroll() {
    let mut page = open(SIZE);
    let _ = page.record();
    page.eval(
        "localStorage.setItem('plan', 'beans'); sessionStorage.setItem('tab', 'log'); \
         document.getElementById('name').value = 'Ada'; \
         document.querySelector('input[name=bring]').checked = true; \
         scrollTo(0, 600);",
    );
    let _ = page.record();
    let _ = page.record();
    let scrolled = page.scroll();
    assert!(scrolled.1 > 300., "{scrolled:?}");
    let kept = page.keep();

    let mut again = Page::open_kept(&fixture(), SIZE, false, Some(kept), || {}).unwrap();
    again.poll();
    let _ = again.record();
    let _ = again.record();
    assert_eq!(ask(&mut again, "localStorage.getItem('plan')"), "beans");
    assert_eq!(ask(&mut again, "sessionStorage.getItem('tab')"), "log");
    assert_eq!(
        ask(&mut again, "document.getElementById('name').value"),
        "Ada"
    );
    assert_eq!(
        ask(
            &mut again,
            "document.querySelector('input[name=bring]').checked"
        ),
        "true"
    );
    assert!(
        (again.scroll().1 - scrolled.1).abs() < 2.,
        "{:?} for {scrolled:?}",
        again.scroll()
    );
    // The scripts ran again from the start: what they held is theirs to keep.
    assert_eq!(
        ask(&mut again, "document.querySelectorAll('#list li').length"),
        "3"
    );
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
        ("new Event()", "typeof new Event('x') === 'object'"),
        (
            "new CustomEvent()",
            "typeof new CustomEvent('x') === 'object'",
        ),
        (
            "EventTarget.dispatchEvent",
            "typeof document.body.dispatchEvent === 'function'",
        ),
        (
            "HTMLElement.click()",
            "typeof document.body.click === 'function'",
        ),
        (
            "document.createEvent",
            "typeof document.createEvent === 'function'",
        ),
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
