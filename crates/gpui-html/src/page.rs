//! A page and its scripts, free of any window: what the view drives, and what the tests drive
//! without one.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Waker};
use std::time::{Duration, Instant};

use anyrender::{AntiAliasing, ImageRenderer as _, PaintScene as _, Scene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{Document as _, DocumentConfig};
use blitz_paint::paint_scene;
use blitz_traits::events::{UiEvent, UiEventData};
use blitz_traits::shell::{ColorScheme, ShellProvider, Viewport};
use blitz_traits::time::Timestamp;
use blitz_vibey_script::ScriptDocument;
use peniko::kurbo::{Affine, Rect};
use peniko::{Color, Fill};
use url::Url;

use crate::sandbox::{PageResources, PageScripts, Sandbox};

/// A loop that runs this many times without returning is stopped: the page stays usable, the
/// script that looped is cut short and its error kept.
pub const LOOP_LIMIT: u64 = 10_000_000;

/// What a page finds that a browser gives it and Blitz does not: storage that lasts as long as the
/// page, in memory only; `insertAdjacentHTML`, through `innerHTML`.
const PRELUDE: &str = r#"(function () {
  var proto = typeof Element !== "undefined" && Element.prototype;
  if (proto && typeof proto.insertAdjacentHTML !== "function") {
    proto.insertAdjacentHTML = function (where, html) {
      var box = document.createElement("div");
      box.innerHTML = html;
      var nodes = Array.prototype.slice.call(box.childNodes);
      var self = this;
      switch (String(where).toLowerCase()) {
        case "beforebegin": nodes.forEach(function (n) { self.parentNode.insertBefore(n, self); }); break;
        case "afterbegin": var first = self.firstChild; nodes.forEach(function (n) { self.insertBefore(n, first); }); break;
        case "beforeend": nodes.forEach(function (n) { self.appendChild(n); }); break;
        case "afterend": var next = self.nextSibling; nodes.forEach(function (n) { self.parentNode.insertBefore(n, next); }); break;
        default: throw new SyntaxError("insertAdjacentHTML: " + where);
      }
    };
    proto.insertAdjacentHTML.gpuiHtml = true;
  }
  function storage() {
    var items = new Map();
    return {
      getItem: function (k) { k = String(k); return items.has(k) ? items.get(k) : null; },
      setItem: function (k, v) { items.set(String(k), String(v)); },
      removeItem: function (k) { items.delete(String(k)); },
      clear: function () { items.clear(); },
      key: function (i) { var keys = Array.from(items.keys()); return i < keys.length ? keys[i] : null; },
      get length() { return items.size; }
    };
  }
  if (typeof globalThis.localStorage === "undefined") { globalThis.localStorage = storage(); }
  if (typeof globalThis.sessionStorage === "undefined") { globalThis.sessionStorage = storage(); }

  function srgb(L, A, B, alpha) {
    var l = L + 0.3963377774 * A + 0.2158037573 * B;
    var m = L - 0.1055613458 * A - 0.0638541728 * B;
    var s = L - 0.0894841775 * A - 1.291485548 * B;
    l = l * l * l; m = m * m * m; s = s * s * s;
    var rgb = [
      4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
      -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
      -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s
    ].map(function (x) {
      x = x <= 0.0031308 ? 12.92 * x : 1.055 * Math.pow(x, 1 / 2.4) - 0.055;
      return Math.round(Math.min(1, Math.max(0, x)) * 255);
    });
    return "rgba(" + rgb.join(", ") + ", " + alpha + ")";
  }
  function number(p, percent) {
    if (p === undefined || p === "none") return 0;
    return p.charAt(p.length - 1) === "%" ? parseFloat(p) / 100 * percent : parseFloat(p);
  }
  function legacy(color) {
    var m = /^(oklch|oklab)\(([^)]*)\)$/i.exec(String(color).trim());
    if (!m) return null;
    var parts = m[2].replace("/", " / ").split(/\s+/).filter(Boolean);
    var alpha = 1, slash = parts.indexOf("/");
    if (slash >= 0) { alpha = number(parts[slash + 1], 1); parts = parts.slice(0, slash); }
    var L = number(parts[0], 1);
    if (m[1].toLowerCase() === "oklab") return srgb(L, number(parts[1], 0.4), number(parts[2], 0.4), alpha);
    var C = number(parts[1], 0.4), h = number(parts[2], 360) * Math.PI / 180;
    return srgb(L, C * Math.cos(h), C * Math.sin(h), alpha);
  }
  // Blitz hands an inline SVG to usvg with its currentColor written as the CSS colour, and usvg
  // reads no oklch(): an icon in such a colour would lose its strokes and fill in black.
  globalThis.__gpuiHtmlSvgColors = function () {
    try {
      var svgs = document.querySelectorAll("svg");
      for (var i = 0; i < svgs.length; i++) {
        var rgb = legacy(getComputedStyle(svgs[i]).color);
        if (rgb && svgs[i].style.color !== rgb) svgs[i].style.color = rgb;
      }
    } catch (e) {}
  };
})();"#;

/// The size a page is laid out at: in the window's logical pixels, and the window's scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

impl PageSize {
    fn physical(&self) -> (u32, u32) {
        (
            (self.width * self.scale).round().max(1.) as u32,
            (self.height * self.scale).round().max(1.) as u32,
        )
    }
}

/// Rung when the page wants to be polled or drawn again: a timer is due, a file it asked for came.
/// Rung many times before it is answered, it calls once.
struct Bell {
    rung: AtomicBool,
    call: Box<dyn Fn() + Send + Sync>,
}

impl Bell {
    fn ring(&self) {
        if !self.rung.swap(true, Ordering::SeqCst) {
            (self.call)();
        }
    }
}

impl std::task::Wake for Bell {
    fn wake(self: Arc<Self>) {
        self.ring();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.ring();
    }
}

struct Shell {
    bell: Arc<Bell>,
}

impl ShellProvider for Shell {
    fn request_redraw(&self) {
        self.bell.ring();
    }
}

/// A page laid out and painted into a scene, ready to be rasterised off the main thread.
pub struct Recorded {
    pub scene: Scene,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// A transition, an animation or a smooth scroll goes on: draw again.
    pub animating: bool,
    pub resolve: Duration,
    pub record: Duration,
}

pub struct Page {
    doc: ScriptDocument,
    origin: Instant,
    bell: Arc<Bell>,
    waker: Waker,
    size: PageSize,
    dark: bool,
    errors: Vec<String>,
}

impl Page {
    /// Opens `path`, whose scripts may read the files of its folder and nothing else. `call` is
    /// called, from any thread, when the page needs `poll` or a new frame. The scripts run at the
    /// first `poll`.
    pub fn open(
        path: &Path,
        size: PageSize,
        dark: bool,
        call: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let html = std::fs::read_to_string(path)?;
        let path = path.canonicalize()?;
        let folder = path.parent().unwrap_or(Path::new("/"));
        let base = Url::from_file_path(&path)
            .map_err(|_| std::io::Error::other("the page's path is not absolute"))?;
        Self::from_html(&html, base, Sandbox::new(folder)?, size, dark, call)
    }

    pub fn from_html(
        html: &str,
        base: Url,
        sandbox: Sandbox,
        size: PageSize,
        dark: bool,
        call: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let sandbox = Arc::new(sandbox);
        let bell = Arc::new(Bell {
            rung: AtomicBool::new(false),
            call: Box::new(call),
        });
        let (width, height) = size.physical();
        let config = DocumentConfig {
            base_url: Some(base.to_string()),
            net_provider: Some(Arc::new(PageResources(Arc::clone(&sandbox)))),
            shell_provider: Some(Arc::new(Shell {
                bell: Arc::clone(&bell),
            })),
            viewport: Some(Viewport::new(width, height, size.scale, scheme(dark))),
            ..Default::default()
        };
        let mut doc = ScriptDocument::from_html(html, config).with_fetcher(PageScripts(sandbox));
        doc.runtime_limits_mut()
            .set_loop_iteration_limit(LOOP_LIMIT);
        doc.eval(PRELUDE);
        let waker = Waker::from(Arc::clone(&bell));
        let mut page = Self {
            doc,
            origin: Instant::now(),
            bell,
            waker,
            size,
            dark,
            errors: Vec::new(),
        };
        page.keep_errors();
        Ok(page)
    }

    fn now(&self) -> Timestamp {
        Timestamp::from_duration(self.origin.elapsed())
    }

    pub fn size(&self) -> PageSize {
        self.size
    }

    /// Whether the page rang since it was last polled or drawn, and forgets it.
    pub fn take_rung(&self) -> bool {
        self.bell.rung.swap(false, Ordering::SeqCst)
    }

    /// Runs the scripts the first time, then the timers due and the events the page queued.
    /// Whether anything ran.
    pub fn poll(&mut self) -> bool {
        self.bell.rung.store(false, Ordering::SeqCst);
        let ran = self.doc.poll(Some(TaskContext::from_waker(&self.waker)));
        self.keep_errors();
        ran
    }

    pub fn resize(&mut self, size: PageSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        let (width, height) = size.physical();
        let viewport = Viewport::new(width, height, size.scale, scheme(self.dark));
        self.doc.inner_mut().set_viewport(viewport);
    }

    /// A pointer, wheel or key event, its coordinates in the page's CSS pixels.
    pub fn handle(&mut self, event: UiEventData) {
        let now = self.now();
        self.doc.handle_ui_event(UiEvent::new(event, now));
        // Answered by the frame this event leads to.
        self.bell.rung.store(false, Ordering::SeqCst);
        self.keep_errors();
    }

    /// How far the page is scrolled, in CSS pixels.
    pub fn scroll(&self) -> (f32, f32) {
        let scroll = self.doc.inner().viewport_scroll();
        (scroll.x as f32, scroll.y as f32)
    }

    /// The cursor the element under the pointer asks for.
    pub fn cursor(&self) -> Option<cursor_icon::CursorIcon> {
        self.doc.inner().get_cursor()
    }

    /// Styles and lays out the page as it is now, and paints it into a scene.
    pub fn record(&mut self) -> Recorded {
        let started = Instant::now();
        let now = self.now();
        self.doc.resolve_and_settle(now, Some(&self.waker));
        // Its colours are known once styled; changed, the page is styled again.
        self.doc.eval("__gpuiHtmlSvgColors()");
        self.doc.resolve_and_settle(now, Some(&self.waker));
        let resolved = Instant::now();
        let mut inner = self.doc.inner_mut();
        let (width, height) = inner.viewport().window_size;
        let scale = inner.viewport().scale_f64();
        let mut scene = Scene::new();
        // A page with no background of its own is on white, as in a browser.
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::WHITE,
            None,
            &Rect::new(0., 0., f64::from(width), f64::from(height)),
            AntiAliasing::Enabled,
        );
        paint_scene(&mut scene, &mut inner, scale, width, height, 0, 0);
        let animating = inner.is_animating() || inner.needs_wakeup_at().is_some();
        drop(inner);
        // What resolving asked for is in this frame.
        self.bell.rung.store(false, Ordering::SeqCst);
        self.keep_errors();
        Recorded {
            scene,
            width,
            height,
            scale: scale as f32,
            animating,
            resolve: resolved - started,
            record: resolved.elapsed(),
        }
    }

    /// Runs `code` in the page, as a console would.
    pub fn eval(&mut self, code: &str) {
        self.doc.eval(code);
        self.keep_errors();
    }

    /// What scripts sent through `__blitz_send_message`.
    pub fn take_messages(&mut self) -> Vec<String> {
        self.doc.take_messages()
    }

    /// The scripts' uncaught errors, oldest first; at most the last 100.
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    fn keep_errors(&mut self) {
        self.errors.extend(self.doc.take_js_errors());
        let extra = self.errors.len().saturating_sub(100);
        self.errors.drain(..extra);
    }
}

fn scheme(dark: bool) -> ColorScheme {
    if dark {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

/// Turns recorded scenes into pixels, keeping its buffers from one frame to the next.
pub struct Raster {
    renderer: Option<(VelloCpuImageRenderer, u32, u32)>,
}

impl Default for Raster {
    fn default() -> Self {
        Self::new()
    }
}

impl Raster {
    pub fn new() -> Self {
        Self { renderer: None }
    }

    /// The scene's pixels, 4 bytes each, red first, premultiplied.
    pub fn rgba(&mut self, recorded: &Recorded) -> Vec<u8> {
        let (width, height) = (recorded.width.max(1), recorded.height.max(1));
        let fits = matches!(&self.renderer, Some((_, w, h)) if (*w, *h) == (width, height));
        if !fits {
            self.renderer = Some((VelloCpuImageRenderer::new(width, height), width, height));
        }
        let (renderer, _, _) = self.renderer.as_mut().expect("made above");
        let mut pixels = vec![0; width as usize * height as usize * 4];
        renderer.render(
            |painter| recorded.scene.replay(painter, Affine::IDENTITY),
            &mut pixels,
        );
        pixels
    }
}

/// One frame rasterised off the main thread, in the order GPUI's images want: blue first.
pub struct Painted {
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub bgra: Vec<u8>,
    pub animating: bool,
    pub resolve: Duration,
    pub record: Duration,
    pub raster: Duration,
}

/// A thread that rasterises the scenes it is sent, the latest first: a frame overtaken before it
/// started is dropped.
pub struct Rasterizer {
    jobs: std::sync::mpsc::Sender<(u64, Recorded)>,
    done: Arc<Mutex<Option<Painted>>>,
}

impl Rasterizer {
    /// `call` is called, on the raster thread, each time a frame is ready.
    pub fn spawn(call: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (jobs, todo) = std::sync::mpsc::channel::<(u64, Recorded)>();
        let done = Arc::new(Mutex::new(None));
        let out = Arc::clone(&done);
        std::thread::Builder::new()
            .name("gpui-html-raster".into())
            .spawn(move || {
                let mut raster = Raster::new();
                while let Ok(mut job) = todo.recv() {
                    while let Ok(newer) = todo.try_recv() {
                        job = newer;
                    }
                    let (generation, recorded) = job;
                    let started = Instant::now();
                    let mut bgra = raster.rgba(&recorded);
                    for pixel in bgra.chunks_exact_mut(4) {
                        pixel.swap(0, 2);
                    }
                    let painted = Painted {
                        generation,
                        width: recorded.width.max(1),
                        height: recorded.height.max(1),
                        scale: recorded.scale,
                        bgra,
                        animating: recorded.animating,
                        resolve: recorded.resolve,
                        record: recorded.record,
                        raster: started.elapsed(),
                    };
                    *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(painted);
                    call();
                }
            })?;
        Ok(Self { jobs, done })
    }

    pub fn send(&self, generation: u64, recorded: Recorded) {
        // The thread ends only with this sender.
        let _ = self.jobs.send((generation, recorded));
    }

    pub fn take(&self) -> Option<Painted> {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}
