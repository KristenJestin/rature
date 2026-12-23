//! A page rendered without a window: the engine alone, as the view drives it. It measures what
//! each frame costs, sends a click, keys, the input method's text and the wheel, and checks the
//! sandbox's refusals. Each result is a line: `MEASURE …`, `CHECK <what>: ok` or `FAIL <what>: …`.
//!
//! usage: headless <page.html> [frame.png]
//! The page is `tests/fixtures/html/greenhouse/index.html`: the checks name its elements, and open
//! `icons/index.html` and `icons/many.html` beside its folder, whose every frame is looked at. It
//! exits with 1 when the page shows no frame or a check fails, with 3 when Servo does not stop.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedReceiver;
use gpui_servo::servo::{
    CompositionEvent, CompositionState, DevicePoint, ImeEvent, InputEvent, Key, KeyState,
    KeyboardEvent, MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, WebViewPoint,
    WheelDelta, WheelEvent, WheelMode,
};
use gpui_servo::{Engine, Frame, Page, PageEvent};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;

struct Run {
    page: Page,
    events: UnboundedReceiver<PageEvent>,
    costs: Vec<(Duration, Duration, Duration)>,
    last: Option<Frame>,
    /// Every frame, while they are asked for.
    every: Option<Vec<Frame>>,
    loaded: bool,
    script: Option<String>,
    refused: Vec<String>,
    /// Where the page would have gone, and the file of its folder that is.
    navigated: Vec<(String, Option<PathBuf>)>,
    failed: Option<String>,
}

impl Run {
    fn new(page: Page, events: UnboundedReceiver<PageEvent>) -> Run {
        Run {
            page,
            events,
            costs: Vec::new(),
            last: None,
            every: None,
            loaded: false,
            script: None,
            refused: Vec::new(),
            navigated: Vec::new(),
            failed: None,
        }
    }

    fn pump(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                PageEvent::Frame(frame) => {
                    self.costs.push((frame.paint, frame.read, frame.convert));
                    if let Some(last) = self.last.replace(frame)
                        && let Some(every) = &mut self.every
                    {
                        every.push(last);
                    }
                    // As the view does once the frame is drawn.
                    self.page.frame_shown();
                }
                PageEvent::Loaded => self.loaded = true,
                PageEvent::Status(status) => println!("status: {status}"),
                PageEvent::Script(result) => self.script = Some(result),
                PageEvent::Refused(what) => self.refused.push(what),
                PageEvent::Navigate { url, file, .. } => self.navigated.push((url.into(), file)),
                PageEvent::Failed(why) => self.failed = Some(why),
                PageEvent::Console(line) => println!("console: {line}"),
                PageEvent::Title(_) | PageEvent::Cursor(_) => {}
            }
        }
    }

    fn until(&mut self, timeout: Duration, done: impl Fn(&Run) -> bool) -> bool {
        let end = Instant::now() + timeout;
        loop {
            self.pump();
            if done(self) {
                return true;
            }
            if Instant::now() > end || self.failed.is_some() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait(&mut self, time: Duration) {
        self.until(time, |_| false);
    }

    /// The script's result as Servo describes it (`Ok(String("…"))`), or what went wrong.
    fn eval(&mut self, script: &str) -> String {
        self.script = None;
        self.page.eval(script);
        if self.until(Duration::from_secs(10), |run| run.script.is_some()) {
            self.script.take().unwrap_or_default()
        } else {
            "no answer in 10 s".into()
        }
    }

    /// The centre of the element `selector` selects, in CSS pixels (device pixels at scale 1).
    fn centre(&mut self, selector: &str) -> Option<(f32, f32)> {
        let answer = self.eval(&format!(
            "(() => {{ const r = document.querySelector('{selector}').getBoundingClientRect(); \
             return (r.x + r.width / 2) + ',' + (r.y + r.height / 2); }})()"
        ));
        let inner = quoted(&answer)?;
        let (x, y) = inner.split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    }

    /// The frames that come while `act` is done and until `done`, then for half a second more,
    /// after the one shown when it starts.
    fn frames(&mut self, act: impl Fn(&Run), done: impl Fn(&Run) -> bool) -> Vec<Frame> {
        self.every = Some(Vec::new());
        act(self);
        self.until(Duration::from_secs(5), done);
        self.wait(Duration::from_millis(500));
        let mut every = self.every.take().unwrap_or_default();
        // Each is kept once the next one comes: the first is the one shown before.
        if !every.is_empty() {
            every.remove(0);
        }
        if let Some(last) = &self.last {
            every.push(Frame {
                bgra: last.bgra.clone(),
                ..*last
            });
        }
        every
    }

    fn point(&self, (x, y): (f32, f32)) {
        let point = WebViewPoint::Device(DevicePoint::new(x, y));
        self.page
            .input(InputEvent::MouseMove(MouseMoveEvent::new(point)));
    }

    fn click(&self, (x, y): (f32, f32)) {
        self.point((x, y));
        let point = WebViewPoint::Device(DevicePoint::new(x, y));
        for action in [MouseButtonAction::Down, MouseButtonAction::Up] {
            self.page
                .input(InputEvent::MouseButton(MouseButtonEvent::new(
                    action,
                    MouseButton::Primary,
                    point,
                )));
        }
    }

    fn type_text(&self, text: &str) {
        for c in text.chars() {
            for state in [KeyState::Down, KeyState::Up] {
                self.page
                    .input(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                        state,
                        Key::Character(c.to_string()),
                    )));
            }
        }
    }
}

fn quoted(answer: &str) -> Option<&str> {
    let start = answer.find('"')? + 1;
    let end = answer.rfind('"')?;
    (end > start).then(|| &answer[start..end])
}

static FAILED: AtomicBool = AtomicBool::new(false);

fn check(what: &str, ok: bool, detail: impl std::fmt::Display) {
    if ok {
        println!("CHECK {what}: ok ({detail})");
    } else {
        FAILED.store(true, Ordering::Relaxed);
        println!("FAIL {what}: {detail}");
    }
}

fn stats(name: &str, mut values: Vec<Duration>) {
    if values.is_empty() {
        return;
    }
    values.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.;
    let median = values[values.len() / 2];
    let p95 = values[(values.len() * 95 / 100).min(values.len() - 1)];
    let max = values[values.len() - 1];
    println!(
        "MEASURE {name}: median {:.2} ms, p95 {:.2} ms, max {:.2} ms over {} frames",
        ms(median),
        ms(p95),
        ms(max),
        values.len()
    );
}

/// Servo stopped, then the process ended with `code`: an exit with Servo still running would
/// crash in SpiderMonkey, and the code be lost.
fn leave(code: i32) -> ! {
    let started = Instant::now();
    let stopped = gpui_servo::shutdown(Duration::from_secs(10));
    println!(
        "MEASURE shutdown: {:.0} ms, Servo {}",
        started.elapsed().as_secs_f64() * 1000.,
        if stopped { "stopped" } else { "still running" }
    );
    if !stopped {
        println!("FAIL shutdown: Servo did not stop in 10 s");
        gpui_servo::exit_now(3);
    }
    std::process::exit(code);
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(file) = args.next().map(PathBuf::from) else {
        eprintln!("usage: headless <page.html> [frame.png]");
        std::process::exit(2);
    };
    let png = args.next().map(PathBuf::from);

    let started = Instant::now();
    let (page, events) = Engine::get("rature").open(&file, WIDTH, HEIGHT, 1.0);
    let mut run = Run::new(page, events);
    let shown = run.until(Duration::from_secs(120), |run| {
        run.loaded && run.last.is_some()
    });
    if let Some(why) = &run.failed {
        println!("FAIL start: {why}");
        leave(1);
    }
    if !shown {
        println!(
            "FAIL start: loaded {}, {} frame(s) in 120 s",
            run.loaded,
            run.costs.len()
        );
        leave(1);
    }
    println!(
        "MEASURE first frame: {:.0} ms from the engine's start (Servo started, page loaded and drawn)",
        started.elapsed().as_secs_f64() * 1000.
    );

    // The page's clock changes ten times a second: its frames, as they come.
    run.costs.clear();
    let counted = Instant::now();
    run.until(Duration::from_secs(10), |run| run.costs.len() >= 60);
    let rate = run.costs.len() as f64 / counted.elapsed().as_secs_f64();
    let frame = run.last.as_ref().expect("a frame was shown");
    println!(
        "MEASURE frames: {} in {:.1} s ({rate:.1}/s), {}x{} device px, {:.1} MB each",
        run.costs.len(),
        counted.elapsed().as_secs_f64(),
        frame.width,
        frame.height,
        frame.bgra.len() as f64 / 1e6
    );
    stats("paint", run.costs.iter().map(|c| c.0).collect());
    stats("read back", run.costs.iter().map(|c| c.1).collect());
    stats("RGBA to BGRA", run.costs.iter().map(|c| c.2).collect());
    stats(
        "paint + read + convert",
        run.costs.iter().map(|c| c.0 + c.1 + c.2).collect(),
    );

    // The page's script built its list and put its icons in.
    let beds = run.eval("document.querySelectorAll('#beds .card').length");
    check("script built the list", beds.contains("Number(4"), &beds);
    let icons = run.eval("document.querySelectorAll('svg').length");
    check("inline SVG icons", !icons.contains("Number(0"), &icons);
    // Their paint is the page's CSS (`svg.i`, a colour on their parent), which Servo's image of
    // an <svg> never sees: the header's leaf is stroked in the accent green, not filled black.
    // `page.js` writes it in the XML namespace.
    run.wait(Duration::from_millis(500));
    let written = run.eval(
        "(() => { const s = document.querySelector('header svg'); \
         return ['fill', 'stroke', 'stroke-width'].map(n => \
           s.getAttributeNS('http://www.w3.org/XML/1998/namespace', n)).join('|') })()",
    );
    let rect = run.eval(
        "(() => { const r = document.querySelector('header svg').getBoundingClientRect(); \
         return [r.x, r.y, r.width, r.height].map(Math.round).join(',') })()",
    );
    let (green, dark) = quoted(&rect)
        .zip(run.last.as_ref())
        .map(|(rect, frame)| icon_pixels(frame, rect))
        .unwrap_or((0, 0));
    check(
        "icons take the page's paint",
        quoted(&written).is_some_and(|w| w.starts_with("none|rgb(")) && green > 0 && dark == 0,
        format!("attributes {written}; in {rect}: {green} accent pixel(s), {dark} black one(s)"),
    );
    let refused_data = run.refused.iter().filter(|r| r.contains("data:")).count();
    check(
        "data: images not refused",
        refused_data == 0,
        format!("{refused_data} refused"),
    );

    // A click on the button toggles the page's class.
    match run.centre("#toggle") {
        Some(at) => {
            run.click(at);
            run.wait(Duration::from_millis(500));
            let dark = run.eval("document.body.classList.contains('dark')");
            check(
                "click toggles a class",
                dark.contains("Boolean(true)"),
                &dark,
            );
        }
        None => check("click toggles a class", false, "the button was not found"),
    }

    // Keys typed into the field, after a click on it, then Enter submits the form.
    match run.centre("#name") {
        Some(at) => {
            run.click(at);
            run.wait(Duration::from_millis(300));
            run.type_text("Leeks");
            run.wait(Duration::from_millis(300));
            let value = run.eval("document.getElementById('name').value");
            check("keys typed", quoted(&value) == Some("Leeks"), &value);
            // The input method composes, then commits.
            for (state, data) in [
                (CompositionState::Start, ""),
                (CompositionState::Update, "e"),
                (CompositionState::Update, "é"),
                (CompositionState::End, "é"),
            ] {
                run.page
                    .input(InputEvent::Ime(ImeEvent::Composition(CompositionEvent {
                        state,
                        data: data.into(),
                    })));
            }
            run.wait(Duration::from_millis(300));
            let value = run.eval("document.getElementById('name').value");
            check("input method", quoted(&value) == Some("Leeksé"), &value);
            for state in [KeyState::Down, KeyState::Up] {
                run.page
                    .input(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                        state,
                        Key::Named(gpui_servo::servo::NamedKey::Enter),
                    )));
            }
            run.wait(Duration::from_millis(500));
            let beds = run.eval("document.querySelectorAll('#beds .card').length");
            check("Enter submits the form", beds.contains("Number(5"), &beds);
        }
        None => check("keys typed", false, "the field was not found"),
    }
    if let (Some(png), Some(frame)) = (&png, &run.last) {
        save(frame, png);
    }

    // The wheel scrolls the page.
    let point = WebViewPoint::Device(DevicePoint::new(640., 400.));
    let delta = WheelDelta {
        x: 0.,
        y: -300.,
        z: 0.,
        mode: WheelMode::DeltaPixel,
    };
    run.page
        .input(InputEvent::MouseMove(MouseMoveEvent::new(point)));
    run.page
        .input(InputEvent::Wheel(WheelEvent::new(delta, point)));
    run.wait(Duration::from_millis(800));
    let scrolled = run.eval("window.scrollY");
    check(
        "wheel scrolls",
        !scrolled.contains("Number(0.0)") && scrolled.contains("Number("),
        &scrolled,
    );

    // The sandbox: the network, another scheme, out of the folder, away from the page.
    run.eval(
        "window.__probe = 'pending'; \
         Promise.allSettled([fetch('https://example.com/'), fetch('file:///etc/hostname'), \
           fetch('beds.js'), fetch('../README.md'), fetch('http://127.0.0.1:9/')]) \
         .then(r => { window.__probe = r.map(x => x.status).join(','); })",
    );
    let mut probe = String::new();
    for _ in 0..15 {
        run.wait(Duration::from_secs(1));
        probe = run.eval("window.__probe");
        if !probe.contains("pending") {
            break;
        }
    }
    check(
        "only the page's own files are fetched",
        quoted(&probe) == Some("rejected,rejected,fulfilled,rejected,rejected"),
        &probe,
    );
    let before = run.navigated.len();
    run.eval("location.href = 'https://example.com/'");
    run.wait(Duration::from_secs(2));
    let here = run.eval("location.href");
    check(
        "navigation away refused",
        quoted(&here).is_some_and(|url| url.starts_with("https://page-1.rature.invalid/")),
        format!(
            "{here}; {} navigation(s) told",
            run.navigated.len() - before
        ),
    );

    // Links: one to a file of the page's folder, one to the web. The page stays; the embedder
    // is told where each leads.
    run.navigated.clear();
    run.eval("document.getElementById('notes').click()");
    run.eval("document.getElementById('catalogue').click()");
    run.until(Duration::from_secs(5), |run| run.navigated.len() >= 2);
    let told = format!("{:?}", run.navigated);
    let local = run.navigated.iter().any(|(url, file)| {
        url.ends_with("/notes.md#watering")
            && file.as_ref().is_some_and(|f| f.ends_with("notes.md"))
    });
    let web = run
        .navigated
        .iter()
        .any(|(url, file)| url == "https://example.com/seeds" && file.is_none());
    let here = run.eval("location.pathname");
    check(
        "links told, the page kept",
        local && web && quoted(&here) == Some("/index.html"),
        format!("{told}; at {here}"),
    );
    let csp = run.eval(
        "(() => { try { const s = document.createElement('iframe'); s.src = 'file:///etc/hostname'; \
         document.body.append(s); return 'iframe added'; } catch (e) { return String(e); } })()",
    );
    println!("note: iframe of file:// -> {csp}");
    for refusal in run.refused.iter().take(10) {
        println!("refused: {refusal}");
    }

    // A reload keeps what the page holds that its file does not: a field's value, the scroll,
    // the storage. Its scripts run again: the bed Enter added is gone.
    let state = "(() => { const s = k => { try { return String(k()) } catch (e) { return 'none' } }; \
         return [document.getElementById('name').value, Math.round(scrollY), \
           s(() => localStorage.getItem('beds')), s(() => sessionStorage.getItem('bed')), \
           document.querySelectorAll('#beds .card').length].join('|') })()";
    run.eval(
        "document.getElementById('name').value = 'Kept'; scrollTo(0, 120); \
         try { localStorage.setItem('beds', '5') } catch (e) {} \
         try { sessionStorage.setItem('bed', 'leeks') } catch (e) {} 'set'",
    );
    let before = run.eval(state);
    run.loaded = false;
    run.page.reload();
    let reloaded = run.until(Duration::from_secs(10), |run| run.loaded);
    run.wait(Duration::from_millis(500));
    let after = run.eval(state);
    let kept =
        |s: &str| quoted(s).map(|s| s.rsplit_once('|').map_or(s, |(kept, _)| kept).to_owned());
    check(
        "a reload keeps fields, scroll and storage",
        reloaded
            && kept(&before).as_deref() == Some("Kept|120|5|leeks")
            && kept(&after) == kept(&before),
        format!("before: {before}; after: {after}"),
    );
    // A real origin, and a secure context, though nothing resolves its host.
    let origin = run.eval("location.origin + '|' + isSecureContext");
    check(
        "the page has an origin of its own",
        quoted(&origin) == Some("https://page-1.rature.invalid|true"),
        &origin,
    );

    // The embedder's theme is the page's `prefers-color-scheme`.
    let query = "matchMedia('(prefers-color-scheme: dark)').matches";
    run.page.theme(true);
    run.wait(Duration::from_millis(500));
    let dark = run.eval(query);
    run.page.theme(false);
    run.wait(Duration::from_millis(500));
    let light = run.eval(query);
    check(
        "prefers-color-scheme follows the theme",
        dark.contains("Boolean(true)") && light.contains("Boolean(false)"),
        format!("dark: {dark}, light: {light}"),
    );

    // A page follows the files it read: its script rewritten, it is loaded again, what was
    // typed in it kept. Another page, in a folder of its own.
    let folder = std::env::temp_dir().join(format!("gpui-servo-follow-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&folder);
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).is_ok();
    let written = write(
        "follow.html",
        "<!doctype html><title>follow</title><body><input id=f><script src=follow.js></script>",
    ) && write("follow.js", "document.body.dataset.v = '1';");
    let (page, events) = Engine::get("rature").open(&folder.join("follow.html"), 400, 300, 1.0);
    let mut other = Run::new(page, events);
    let first = other.until(Duration::from_secs(10), |run| run.loaded);
    other.eval("document.getElementById('f').value = 'typed'");
    other.loaded = false;
    let rewritten = write("follow.js", "document.body.dataset.v = '2';");
    let again = other.until(Duration::from_secs(10), |run| run.loaded);
    other.wait(Duration::from_millis(500));
    let seen = other.eval("document.body.dataset.v + '|' + document.getElementById('f').value");
    check(
        "a script rewritten loads the page again, its field kept",
        written && first && rewritten && again && quoted(&seen) == Some("2|typed"),
        format!("loaded {first}, again {again}: {seen}"),
    );
    drop(other);
    let _ = std::fs::remove_dir_all(&folder);

    match file.parent().and_then(|folder| folder.parent()) {
        Some(pages) => {
            look_at_icons(&pages.join("icons/index.html"));
            look_at_many(&pages.join("icons/many.html"));
        }
        None => check("icons", false, "their page was not found"),
    }

    // A resize: the next frame comes at the new size.
    run.page.resize(800, 600, 2.0);
    let resized = run.until(Duration::from_secs(10), |run| {
        run.last
            .as_ref()
            .is_some_and(|f| f.width == 800 && f.height == 600)
    });
    check(
        "resize",
        resized,
        run.last
            .as_ref()
            .map(|f| format!("{}x{}", f.width, f.height))
            .unwrap_or_default(),
    );

    println!("DONE");
    // The page closed first, as a view going away does; Servo then stopped before the exit.
    drop(run);
    leave(i32::from(FAILED.load(Ordering::Relaxed)));
}

/// The page whose clicks rebuild its icons, and whose cards change their icon's colour under the
/// pointer, looked at frame by frame: none shows an icon black, or missing.
fn look_at_icons(file: &std::path::Path) {
    const REBUILT: [u32; 4] = [20, 100, 360, 40];
    let (page, events) = Engine::get("rature").open(file, 400, 300, 1.0);
    let mut run = Run::new(page, events);
    let green = |run: &Run, rect| run.last.as_ref().map_or(0, |f| Ink::of(f, rect).green);
    let shown = run.until(Duration::from_secs(20), |run| {
        run.loaded && green(run, REBUILT) > 0 && green(run, [340, 200, 40, 40]) > 0
    });
    run.wait(Duration::from_millis(500));
    let full = green(&run, REBUILT);
    check(
        "icons styled by a class are drawn",
        shown && full > 0,
        format!("{full} green pixel(s)"),
    );

    // The mark at the page's corner changes with each rebuild, in the same change of the DOM.
    fn mark(frame: &Frame) -> bool {
        Ink::of(frame, [5, 5, 10, 10]).red > 0
    }
    for (button, how) in [
        ((60., 45.), "innerHTML"),
        ((150., 45.), "insertAdjacentHTML"),
    ] {
        let (mut firsts, mut all) = (Vec::new(), Vec::new());
        for _ in 0..5 {
            let before = run.last.as_ref().is_some_and(mark);
            let frames = run.frames(
                |run| run.click(button),
                |run| run.last.as_ref().is_some_and(|f| mark(f) != before),
            );
            let after: Vec<Ink> = frames
                .iter()
                .skip_while(|frame| mark(frame) == before)
                .map(|frame| Ink::of(frame, REBUILT))
                .collect();
            firsts.extend(after.first().copied());
            all.extend(after);
        }
        let good = |ink: &&Ink| ink.black == 0 && ink.green >= full;
        check(
            &format!("the first frame after {how} has its icons, none black"),
            firsts.len() == 5 && firsts.iter().filter(good).count() == 5,
            format!("{full} green pixel(s) before; {firsts:?}"),
        );
        let bad: Vec<&Ink> = all.iter().filter(|ink| !good(ink)).collect();
        check(
            &format!("no frame after {how} without its icons"),
            !all.is_empty() && bad.is_empty(),
            format!("{} frame(s), {} without: {bad:?}", all.len(), bad.len()),
        );
    }

    // Under the pointer: a colour the icon inherits, a rule on the icon, a colour that changes
    // little by little, an icon with attributes of its own, one whose attribute a rule overrides.
    for (x, card) in [
        (20, "inherits"),
        (100, "ruled"),
        (180, "slow"),
        (260, "own"),
        (340, "both"),
    ] {
        let rect = [x, 200, 40, 40];
        let full = green(&run, rect);
        let purple = |run: &Run| run.last.as_ref().map_or(0, |f| Ink::of(f, rect).purple);
        let over = run.frames(
            |run| run.point((x as f32 + 20., 220.)),
            |run| purple(run) >= full,
        );
        let hovered = purple(&run);
        let away = run.frames(
            |run| run.point((390., 280.)),
            |run| green(run, rect) >= full,
        );
        let left = green(&run, rect);
        let missing = over
            .iter()
            .chain(&away)
            .map(|frame| Ink::of(frame, rect))
            .filter(|ink| ink.black > 0 || ink.any < full)
            .count();
        check(
            &format!("an icon follows :hover ({card})"),
            full > 0 && hovered >= full && left >= full && missing == 0,
            format!(
                "{full} green pixel(s), {hovered} purple under the pointer, {left} green after; \
                 {missing} frame(s) of {} without it",
                over.len() + away.len()
            ),
        );
    }
    let own = run.eval("document.querySelector('#own svg').getAttribute('stroke')");
    check(
        "an icon keeps its own attributes",
        quoted(&own) == Some("currentColor"),
        &own,
    );
}

/// The page that rebuilds its thirty icons whole at each click, looked at frame by frame: icons
/// drawn once already are in the first frame of a rebuild, the same to the pixel.
fn look_at_many(file: &std::path::Path) {
    const AGAIN: (f32, f32) = (60., 45.);
    const RECOLOUR: (f32, f32) = (150., 45.);
    const FRESH: (f32, f32) = (240., 45.);
    /// Where the icons are, under the line of text.
    const ICONS: [u32; 4] = [20, 100, 360, 108];
    let (page, events) = Engine::get("rature").open(file, 400, 300, 1.0);
    let mut run = Run::new(page, events);
    let missing = |frame: &Frame| {
        (0..30u32)
            .filter(|i| Ink::of(frame, [20 + i % 10 * 36, 100 + i / 10 * 36, 24, 24]).any < 20)
            .count()
    };
    let shown = run.until(Duration::from_secs(20), |run| {
        run.loaded && run.last.as_ref().is_some_and(|f| missing(f) == 0)
    });
    // What is drawn once is drawn, and the page at rest.
    run.wait(Duration::from_secs(2));
    check("thirty icons are drawn", shown, format!("shown: {shown}"));
    let first = run.last.as_ref().map_or(Vec::new(), |f| part(f, ICONS));

    /// What a click's rebuild showed.
    struct Rebuild {
        /// The frames of the new page, and how many of them lack an icon.
        frames: usize,
        without: usize,
        /// From the click: the first frame of the new page, the first with all its icons.
        first: Duration,
        whole: Option<Duration>,
        icons: Vec<u8>,
    }
    fn mark(frame: &Frame) -> bool {
        Ink::of(frame, [5, 5, 10, 10]).red > 0
    }
    let mut rebuild = |at: (f32, f32)| {
        let before = run.last.as_ref().is_some_and(mark);
        run.wait(Duration::from_millis(500));
        let clicked = Instant::now();
        let mut seen = Vec::new();
        run.costs.clear();
        run.click(at);
        let mut counted = 0;
        while clicked.elapsed() < Duration::from_secs(1) {
            run.pump();
            if run.costs.len() > counted {
                counted = run.costs.len();
                if let Some(frame) = run.last.as_ref().filter(|f| mark(f) != before) {
                    seen.push((clicked.elapsed(), missing(frame)));
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Rebuild {
            frames: seen.len(),
            without: seen.iter().filter(|(_, missing)| *missing > 0).count(),
            first: seen.first().map_or(Duration::MAX, |(at, _)| *at),
            whole: seen.iter().find(|(_, missing)| *missing == 0).map(|s| s.0),
            icons: run.last.as_ref().map_or(Vec::new(), |f| part(f, ICONS)),
        }
    };
    let say = |rebuilds: &[Rebuild]| {
        rebuilds
            .iter()
            .map(|r| {
                format!(
                    "{} of {} frame(s) without, new page at {} ms, whole at {}",
                    r.without,
                    r.frames,
                    r.first.as_millis(),
                    r.whole
                        .map_or("never".into(), |at| format!("{} ms", at.as_millis())),
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    let good = |r: &Rebuild| r.frames > 0 && r.without == 0;

    let same: Vec<Rebuild> = (0..5).map(|_| rebuild(AGAIN)).collect();
    check(
        "icons rebuilt the same stay in sight",
        same.iter().all(good),
        say(&same),
    );
    // Not held back until the icons are drawn: the rest of the page is not made to wait.
    check(
        "a rebuild of icons drawn already is not held",
        same.iter().all(|r| r.first < Duration::from_millis(250)),
        say(&same),
    );
    // Each colour drawn once, then again.
    let mut turns: Vec<Rebuild> = (0..2).map(|_| rebuild(RECOLOUR)).collect();
    println!("MEASURE icons in a new colour: {}", say(&turns));
    turns = (0..4).map(|_| rebuild(RECOLOUR)).collect();
    check(
        "icons whose class changes their colour stay in sight",
        turns.iter().all(good),
        say(&turns),
    );
    check(
        "their colour is the class's",
        turns[0].icons != turns[1].icons && turns[0].icons == turns[2].icons,
        "two colours, in turn",
    );
    check(
        "an icon kept is drawn as it was",
        same.iter().all(|r| r.icons == first) && turns[1].icons == first,
        "the same pixels as the first time",
    );
    // Never drawn before: they may come late, but they come.
    let fresh: Vec<Rebuild> = (0..5).map(|_| rebuild(FRESH)).collect();
    println!("MEASURE icons never drawn: {}", say(&fresh));
    check(
        "icons never drawn come",
        fresh.iter().all(|r| r.whole.is_some()),
        say(&fresh),
    );

    // What is kept is bounded: neither a large drawing, nor more than 512 (`page.js`), whose rules
    // are the last style sheet's, after the one they share.
    let rules = "[...document.styleSheets].at(-1).cssRules.length";
    let before = run.eval(rules);
    let large = "(() => { const lot = document.getElementById('lot') || \
         document.body.appendChild(document.createElement('div')); lot.id = 'lot'; \
         lot.innerHTML = '<svg viewBox=\"0 0 24 24\" style=\"width: 200px; height: 200px\">\
         <path d=\"M4 4h16v16H4z\"/></svg>'; })()";
    run.eval(large);
    run.wait(Duration::from_secs(2));
    run.eval(large);
    run.wait(Duration::from_millis(500));
    let worn = run.eval("document.querySelector('#lot svg').hasAttribute('data-gpui-servo-kept')");
    let after = run.eval(rules);
    check(
        "a large drawing is not kept",
        worn.contains("Boolean(false)") && before == after,
        format!("worn: {worn}; rules: {before}, then {after}"),
    );
    run.eval(
        "document.getElementById('lot').innerHTML = Array.from({ length: 700 }, (_, i) => \
         `<svg class=\"i\" viewBox=\"0 0 24 24\"><path d=\"M${i / 100} 4h9\"/></svg>`).join('')",
    );
    let mut kept = String::new();
    for _ in 0..20 {
        run.wait(Duration::from_secs(1));
        kept = run.eval(rules);
        if kept.contains("Number(513") {
            break;
        }
    }
    run.wait(Duration::from_secs(2));
    kept = format!("{kept}, then {}", run.eval(rules));
    check(
        "the drawings kept are bounded",
        kept.matches("Number(513").count() == 2,
        format!("rules after 700 more: {kept}"),
    );
}

/// The bytes of a part of a frame.
fn part(frame: &Frame, [x, y, w, h]: [u32; 4]) -> Vec<u8> {
    (y..(y + h).min(frame.height))
        .flat_map(|row| {
            let at = ((row * frame.width + x) * 4) as usize;
            &frame.bgra[at..at + (w * 4) as usize]
        })
        .copied()
        .collect()
}

/// The pixels of a part of a frame, by colour: those of the pages of `icons/`.
#[derive(Clone, Copy, Debug, Default)]
struct Ink {
    black: usize,
    green: usize,
    purple: usize,
    red: usize,
    /// Any colour but the page's white.
    any: usize,
}

impl Ink {
    fn of(frame: &Frame, [x, y, w, h]: [u32; 4]) -> Ink {
        let mut ink = Ink::default();
        for row in y..(y + h).min(frame.height) {
            for col in x..(x + w).min(frame.width) {
                let at = ((row * frame.width + col) * 4) as usize;
                let [b, g, r] = [0, 1, 2].map(|c| i32::from(frame.bgra[at + c]));
                ink.black += usize::from(r < 60 && g < 60 && b < 60);
                ink.green += usize::from(g > r + 40 && g > b + 20);
                ink.purple += usize::from(r > g + 60 && b > g + 60);
                ink.red += usize::from(r > g + 100 && r > b + 100);
                ink.any += usize::from(r.min(g).min(b) < 200);
            }
        }
        ink
    }
}

/// In the frame, inside `rect` (`x,y,width,height`), the pixels of the accent green and the
/// near-black ones.
fn icon_pixels(frame: &Frame, rect: &str) -> (usize, usize) {
    let v: Vec<u32> = rect
        .split(',')
        .filter_map(|n| n.trim().parse::<f64>().ok())
        .map(|n| n.max(0.) as u32)
        .collect();
    let [x, y, w, h] = v[..] else {
        return (0, 0);
    };
    let (mut green, mut dark) = (0, 0);
    for row in y..(y + h).min(frame.height) {
        for col in x..(x + w).min(frame.width) {
            let at = ((row * frame.width + col) * 4) as usize;
            let (b, g, r) = (
                i32::from(frame.bgra[at]),
                i32::from(frame.bgra[at + 1]),
                i32::from(frame.bgra[at + 2]),
            );
            if g > r + 40 && g > b + 20 {
                green += 1;
            }
            if r < 60 && g < 60 && b < 60 {
                dark += 1;
            }
        }
    }
    (green, dark)
}

/// The frame as a PNG, its bytes put back in RGBA order.
fn save(frame: &Frame, png: &std::path::Path) {
    let mut rgba = frame.bgra.clone();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    match image::RgbaImage::from_raw(frame.width, frame.height, rgba).map(|image| image.save(png)) {
        Some(Ok(())) => println!("wrote {}", png.display()),
        Some(Err(error)) => println!("note: {}: {error}", png.display()),
        None => println!("note: the frame's size is not its bytes'"),
    }
}
