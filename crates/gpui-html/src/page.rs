//! A page and its scripts, free of any window: what the view drives, and what the tests drive
//! without one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Waker};
use std::time::{Duration, Instant};

use anyrender::{AntiAliasing, ImageRenderer as _, PaintScene as _, Scene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{Document as _, DocumentConfig};
use blitz_paint::paint_scene;
use blitz_traits::events::{UiEvent, UiEventData};
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::shell::{ColorScheme, ShellProvider, Viewport};
use blitz_traits::time::Timestamp;
use blitz_vibey_script::ScriptDocument;
use peniko::kurbo::{Affine, Rect};
use peniko::{Color, Fill};
use url::Url;

use crate::damage::{Choice, Damage};
use crate::sandbox::{PageResources, PageScripts, Sandbox};

/// A loop that runs this many times without returning is stopped: the page stays usable, the
/// script that looped is cut short and its error kept.
pub const LOOP_LIMIT: u64 = 10_000_000;

/// What a page finds that a browser gives it and Blitz does not: storage that lasts as long as the
/// page, in memory only; `insertAdjacentHTML`, through `innerHTML`.
const PRELUDE: &str = r##"(function () {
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
  // Blitz's events climb the page's elements and then reach the window, never the document node
  // itself: a listener on `document`, the usual place for delegation, would hear no click, key
  // or change. It is heard on the window too, which they reach right after the elements, as the
  // document would; one dispatched at the document itself is heard there alone.
  (function () {
    var add = document.addEventListener, remove = document.removeEventListener;
    if (typeof add !== "function" || typeof window.addEventListener !== "function") return;
    var OWN = { DOMContentLoaded: 1, readystatechange: 1, visibilitychange: 1 };
    var routed = [];
    function find(type, listener) {
      for (var i = 0; i < routed.length; i++) {
        if (routed[i].type === type && routed[i].listener === listener) return i;
      }
      return -1;
    }
    document.addEventListener = function (type, listener, options) {
      add.call(document, type, listener, options);
      if (!listener || OWN[type] || find(type, listener) >= 0) return;
      var wrapper = function (ev) {
        if (ev.target === document || ev.target === window) return;
        var e = asElement(ev);
        return typeof listener === "function" ? listener.call(document, e) : listener.handleEvent(e);
      };
      routed.push({ type: type, listener: listener, wrapper: wrapper });
      window.addEventListener(type, wrapper, options);
    };
    document.removeEventListener = function (type, listener, options) {
      remove.call(document, type, listener, options);
      var i = find(type, listener);
      if (i < 0) return;
      window.removeEventListener(type, routed[i].wrapper, options);
      routed.splice(i, 1);
    };
  })();
  // A click on text targets the text node: delegation (`ev.target.closest(...)`) wants an
  // element, as a browser gives it.
  function asElement(ev) {
    var t = ev && ev.target;
    if (!t || t.nodeType !== 3 || !t.parentNode || typeof Proxy !== "function") return ev;
    var parent = t.parentNode;
    return new Proxy(ev, {
      get: function (o, p) {
        if (p === "target" || p === "srcElement") return parent;
        var v = o[p];
        return typeof v === "function" ? v.bind(o) : v;
      }
    });
  }
  try {
    var text = document.createTextNode("");
    var textProto = Object.getPrototypeOf(text);
    if (textProto && typeof text.closest !== "function") {
      textProto.closest = function (s) {
        var p = this.parentNode;
        return p && typeof p.closest === "function" ? p.closest(s) : null;
      };
    }
    if (textProto && typeof text.matches !== "function") {
      textProto.matches = function () { return false; };
    }
  } catch (e) {}

  // The page is shown while it lives: a visible tab's.
  try {
    if (typeof document.hidden === "undefined") {
      Object.defineProperty(document, "hidden", { value: false, configurable: true });
    }
    if (typeof document.visibilityState === "undefined") {
      Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    }
  } catch (e) {}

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
  // Blitz hands an inline SVG to usvg as XML: its attributes go, the document's CSS does not
  // (`svg.icon { fill: none; stroke: currentColor }` would be lost, the icon filled in black),
  // and its currentColor is written as the CSS colour, which usvg cannot read when it is
  // oklch(). Stylo has the right style of each of its elements, attributes and CSS together:
  // written back as attributes, in colours usvg reads. Done again for an icon whose colour,
  // class, parent's class or content changed.
  var PAINT = ["fill", "fill-opacity", "fill-rule", "stroke", "stroke-width", "stroke-opacity",
    "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-dasharray",
    "stroke-dashoffset"];
  var NOT_PAINTED = { defs: 1, clippath: 1, mask: 1, lineargradient: 1, radialgradient: 1,
    stop: 1, pattern: 1, filter: 1, marker: 1, symbol: 1, style: 1, title: 1, desc: 1 };
  var done = typeof WeakMap === "function" ? new WeakMap() : null;
  function inline(el) {
    var cs = getComputedStyle(el);
    if (!cs || typeof cs.getPropertyValue !== "function") return;
    for (var j = 0; j < PAINT.length; j++) {
      var v = String(cs.getPropertyValue(PAINT[j]) || "").trim();
      // A gradient's url() resolved against the page would no longer name it inside the SVG.
      if (!v || v.indexOf("url(") >= 0) continue;
      if (v.toLowerCase() === "currentcolor") { v = "currentColor"; } else { v = legacy(v) || v; }
      if (el.getAttribute(PAINT[j]) !== v) el.setAttribute(PAINT[j], v);
    }
  }
  globalThis.__gpuiHtmlSvgColors = function () {
    try {
      var svgs = document.querySelectorAll("svg");
      for (var i = 0; i < svgs.length; i++) {
        var svg = svgs[i];
        var color = getComputedStyle(svg).color;
        var rgb = legacy(color);
        if (rgb) {
          if (svg.style.color !== rgb) svg.style.color = rgb;
          color = rgb;
        }
        var all = svg.querySelectorAll("*");
        var parent = svg.parentNode && svg.parentNode.getAttribute ? svg.parentNode.getAttribute("class") : "";
        var key = color + "|" + svg.getAttribute("class") + "|" + parent + "|" + all.length;
        if (done && done.get(svg) === key) continue;
        inline(svg);
        for (var k = 0; k < all.length; k++) {
          if (!NOT_PAINTED[String(all[k].tagName || "").toLowerCase()]) inline(all[k]);
        }
        if (done) done.set(svg, key);
      }
    } catch (e) {}
  };

  // What a page keeps when its file is rewritten and it is opened again: its storage, and the
  // values of its fields, found again by id, else by name and rank, else by rank.
  function eachField(visit) {
    var counts = {};
    var all = document.querySelectorAll("input, textarea, select");
    for (var i = 0; i < all.length; i++) {
      var f = all[i];
      var type = String(f.getAttribute("type") || "").toLowerCase();
      if (type === "file" || type === "password") continue;
      var key = "idx:" + i;
      var name = f.getAttribute("name");
      if (f.id) {
        key = "#" + f.id;
      } else if (name) {
        var n = f.tagName + ":" + name;
        counts[n] = (counts[n] || 0) + 1;
        key = "name:" + n + ":" + counts[n];
      }
      visit(f, key, type);
    }
  }
  function dump(s) {
    var o = {};
    for (var i = 0; i < s.length; i++) { var k = s.key(i); o[k] = s.getItem(k); }
    return o;
  }
  globalThis.__gpuiHtmlKeep = function () {
    var fields = [];
    try {
      eachField(function (f, key) { fields.push({ key: key, value: String(f.value), checked: !!f.checked }); });
    } catch (e) {}
    return JSON.stringify({ local: dump(localStorage), session: dump(sessionStorage), fields: fields });
  };
  globalThis.__gpuiHtmlRestoreStorage = function (kept) {
    var o = JSON.parse(kept);
    Object.keys(o.local || {}).forEach(function (k) { localStorage.setItem(k, o.local[k]); });
    Object.keys(o.session || {}).forEach(function (k) { sessionStorage.setItem(k, o.session[k]); });
  };
  globalThis.__gpuiHtmlRestoreFields = function (kept) {
    var by = {};
    (JSON.parse(kept).fields || []).forEach(function (f) { by[f.key] = f; });
    var restored = 0;
    eachField(function (f, key, type) {
      var k = by[key];
      if (!k) return;
      if (type === "checkbox" || type === "radio") { f.checked = k.checked; } else { f.value = k.value; }
      restored++;
    });
    return restored;
  };
  // A change of the file's <style> elements alone: their new text, in place, no script run again.
  globalThis.__gpuiHtmlSetStyles = function (texts) {
    var all = document.querySelectorAll("style");
    var styles = [];
    for (var j = 0; j < all.length; j++) { if (all[j].id !== REDUCE) styles.push(all[j]); }
    if (styles.length !== texts.length) return false;
    for (var i = 0; i < styles.length; i++) {
      if (styles[i].textContent !== texts[i]) styles[i].textContent = texts[i];
    }
    return true;
  };
  // Reduced motion: Blitz tells every page `prefers-reduced-motion: no-preference`, so the page
  // cannot be asked; its animations and transitions are made to end at once instead.
  var REDUCE = "__gpui-html-reduce-motion";
  globalThis.__gpuiHtmlReduceMotion = function (on) {
    var style = document.getElementById(REDUCE);
    if (on && !style) {
      style = document.createElement("style");
      style.id = REDUCE;
      style.textContent = "*, *::before, *::after { animation-duration: 0s !important; " +
        "animation-delay: 0s !important; animation-iteration-count: 1 !important; " +
        "transition-duration: 0s !important; transition-delay: 0s !important; }";
      (document.head || document.documentElement).appendChild(style);
    } else if (!on && style) {
      style.parentNode.removeChild(style);
    }
  };
  // A style sheet changed on disk: each <link> to it loads it again. How many did.
  globalThis.__gpuiHtmlReloadSheet = function (url, n) {
    var count = 0;
    var links = document.querySelectorAll("link");
    for (var i = 0; i < links.length; i++) {
      var link = links[i];
      var rel = String(link.getAttribute("rel") || "").toLowerCase();
      var href = link.getAttribute("href");
      if (rel.indexOf("stylesheet") < 0 || !href) continue;
      var plain = href.split("#")[0].split("?")[0];
      var full;
      try { full = new URL(plain, location.href).href; } catch (e) { continue; }
      if (full !== url) continue;
      link.setAttribute("href", plain + "?gpui-html=" + n);
      count++;
    }
    return count;
  };
})();"##;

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
    /// A timer is due: answered by a poll alone, never by a frame drawn meanwhile.
    due: AtomicBool,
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
        self.due.store(true, Ordering::SeqCst);
        self.ring();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.due.store(true, Ordering::SeqCst);
        self.ring();
    }
}

struct Shell {
    bell: Arc<Bell>,
}

/// Where a link of the page, or a script setting `location`, asks to go: kept for the embedder,
/// never followed here. A link to `#anchor` of the page itself is not one: Blitz scrolls to it.
struct Navigator {
    asked: Arc<Mutex<Vec<Url>>>,
    bell: Arc<Bell>,
}

impl NavigationProvider for Navigator {
    fn navigate_to(&self, options: NavigationOptions) {
        self.asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(options.url);
        self.bell.ring();
    }
}

/// What a page keeps across its file being rewritten: its `localStorage` and `sessionStorage`,
/// the values of its fields, and how far it was scrolled.
#[derive(Clone, Debug, Default)]
pub struct Kept {
    state: String,
    scroll: (f32, f32),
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
    url: Url,
    html: String,
    sandbox: Arc<Sandbox>,
    origin: Instant,
    bell: Arc<Bell>,
    waker: Waker,
    asked: Arc<Mutex<Vec<Url>>>,
    size: PageSize,
    dark: bool,
    errors: Vec<String>,
    /// What the page kept before it was opened again: its fields filled once its scripts ran,
    /// its scroll once it is laid out.
    fields: Option<String>,
    scroll_to: Option<(f32, f32)>,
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
        Self::open_kept(path, size, dark, None, call)
    }

    /// Opens `path` again, with what the page kept before (`keep`).
    pub fn open_kept(
        path: &Path,
        size: PageSize,
        dark: bool,
        kept: Option<Kept>,
        call: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let html = std::fs::read_to_string(path)?;
        let path = path.canonicalize()?;
        let folder = path.parent().unwrap_or(Path::new("/"));
        let base = Url::from_file_path(&path)
            .map_err(|_| std::io::Error::other("the page's path is not absolute"))?;
        let mut page = Self::from_html(&html, base, Sandbox::new(folder)?, size, dark, call)?;
        if let Some(kept) = kept {
            page.restore(kept);
        }
        Ok(page)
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
            due: AtomicBool::new(false),
            call: Box::new(call),
        });
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (width, height) = size.physical();
        let config = DocumentConfig {
            base_url: Some(base.to_string()),
            net_provider: Some(Arc::new(PageResources(Arc::clone(&sandbox)))),
            navigation_provider: Some(Arc::new(Navigator {
                asked: Arc::clone(&asked),
                bell: Arc::clone(&bell),
            })),
            shell_provider: Some(Arc::new(Shell {
                bell: Arc::clone(&bell),
            })),
            viewport: Some(Viewport::new(width, height, size.scale, scheme(dark))),
            ..Default::default()
        };
        let mut doc =
            ScriptDocument::from_html(html, config).with_fetcher(PageScripts(Arc::clone(&sandbox)));
        doc.runtime_limits_mut()
            .set_loop_iteration_limit(LOOP_LIMIT);
        doc.eval(PRELUDE);
        let waker = Waker::from(Arc::clone(&bell));
        let mut page = Self {
            doc,
            url: base,
            html: html.to_string(),
            sandbox,
            origin: Instant::now(),
            bell,
            waker,
            asked,
            size,
            dark,
            errors: Vec::new(),
            fields: None,
            scroll_to: None,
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

    /// The page's own URL, `file:`.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The text the page was opened from, or last restyled from.
    pub fn html(&self) -> &str {
        &self.html
    }

    /// The files the page read besides itself: scripts, style sheets, images, what it fetched.
    pub fn files_read(&self) -> Vec<PathBuf> {
        self.sandbox.files_read()
    }

    /// Where the page asked to go since this was last called: links followed, `location` set.
    pub fn take_navigations(&self) -> Vec<Url> {
        std::mem::take(&mut *self.asked.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Reduced motion: the page's CSS animations and transitions end at once.
    pub fn set_reduced_motion(&mut self, reduce: bool) {
        self.doc.eval(&format!("__gpuiHtmlReduceMotion({reduce})"));
        self.keep_errors();
    }

    /// What `prefers-color-scheme` tells the page.
    pub fn set_dark(&mut self, dark: bool) {
        if dark == self.dark {
            return;
        }
        self.dark = dark;
        let mut viewport = self.doc.inner().viewport().clone();
        viewport.color_scheme = scheme(dark);
        self.doc.inner_mut().set_viewport(viewport);
    }

    /// An expression's value, as a string, from the page.
    fn ask(&mut self, expression: &str) -> Option<String> {
        self.doc
            .eval(&format!("__blitz_send_message(String({expression}))"));
        self.keep_errors();
        self.doc.take_messages().pop()
    }

    /// What the page would lose if opened again: kept for `open_kept`.
    pub fn keep(&mut self) -> Kept {
        Kept {
            state: self.ask("__gpuiHtmlKeep()").unwrap_or_else(|| "{}".into()),
            scroll: self.scroll(),
        }
    }

    /// Storage at once, before the scripts run; fields once they ran; the scroll once laid out.
    fn restore(&mut self, kept: Kept) {
        // JSON has its control characters escaped: as a Rust string literal it is a JS one.
        self.doc
            .eval(&format!("__gpuiHtmlRestoreStorage({:?})", kept.state));
        self.keep_errors();
        self.fields = Some(kept.state);
        self.scroll_to = Some(kept.scroll).filter(|&(x, y)| x != 0. || y != 0.);
    }

    /// The file changed in its `<style>` elements alone: their new text goes in place, no script
    /// runs again. False when the page's `<style>` elements are not the file's, one added by a
    /// script say: the page is then opened again instead.
    pub fn restyle(&mut self, html: &str) -> bool {
        let Some(styles) = css_only_change(&self.html, html) else {
            return false;
        };
        let texts: Vec<String> = styles.iter().map(|s| format!("{s:?}")).collect();
        let done = self.ask(&format!("__gpuiHtmlSetStyles([{}])", texts.join(", ")));
        if done.as_deref() != Some("true") {
            return false;
        }
        self.html = html.to_string();
        true
    }

    /// A style sheet the page links to changed on disk: loaded again by each `<link>` to it.
    /// False when no `<link>` names it (an `@import`, say).
    pub fn reload_sheet(&mut self, sheet: &Url, nth: u64) -> bool {
        let count = self.ask(&format!(
            "__gpuiHtmlReloadSheet({:?}, {nth})",
            sheet.as_str()
        ));
        count.is_some_and(|c| c != "0")
    }

    /// Whether the page rang since it was last polled or drawn, and forgets it.
    pub fn take_rung(&self) -> bool {
        let rung = self.bell.rung.swap(false, Ordering::SeqCst);
        let due = self.bell.due.swap(false, Ordering::SeqCst);
        rung || due
    }

    /// Runs the scripts the first time, then the timers due and the events the page queued.
    /// Whether anything ran.
    pub fn poll(&mut self) -> bool {
        self.bell.rung.store(false, Ordering::SeqCst);
        self.bell.due.store(false, Ordering::SeqCst);
        let ran = self.doc.poll(Some(TaskContext::from_waker(&self.waker)));
        // The first poll ran the scripts, which may have made the fields.
        if let Some(state) = self.fields.take() {
            self.doc
                .eval(&format!("__gpuiHtmlRestoreFields({state:?})"));
        }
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
        // Laid out, a page opened again goes back where it was.
        if let Some((x, y)) = self.scroll_to.take() {
            self.doc.eval(&format!("scrollTo({x}, {y})"));
        }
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
        let new = self.doc.take_js_errors();
        // Seen from a terminal too: a page that does nothing says why.
        for error in &new {
            eprintln!("gpui-html: {}: {error}", self.url);
        }
        self.errors.extend(new);
        let extra = self.errors.len().saturating_sub(100);
        self.errors.drain(..extra);
    }
}

/// The `<style>` elements' texts of `new`, when it differs from `old` in them alone.
pub fn css_only_change(old: &str, new: &str) -> Option<Vec<String>> {
    let (old_rest, old_styles) = split_styles(old);
    let (new_rest, new_styles) = split_styles(new);
    (old_rest == new_rest && old_styles.len() == new_styles.len() && old_styles != new_styles)
        .then_some(new_styles)
}

/// The text of each `<style>` element, and the file without them.
fn split_styles(html: &str) -> (String, Vec<String>) {
    let lower = html.to_ascii_lowercase();
    let (mut rest, mut styles) = (String::new(), Vec::new());
    let mut at = 0;
    while let Some(open) = lower[at..].find("<style").map(|i| at + i) {
        let after = lower.as_bytes().get(open + 6).copied();
        let Some(end_of_tag) = lower[open..].find('>').map(|i| open + i + 1) else {
            break;
        };
        if !matches!(after, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')) {
            rest.push_str(&html[at..end_of_tag]);
            at = end_of_tag;
            continue;
        }
        let Some(close) = lower[end_of_tag..].find("</style").map(|i| end_of_tag + i) else {
            break;
        };
        rest.push_str(&html[at..end_of_tag]);
        styles.push(html[end_of_tag..close].to_string());
        at = close;
    }
    rest.push_str(&html[at..]);
    (rest, styles)
}

fn scheme(dark: bool) -> ColorScheme {
    if dark {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

/// How a raster draws each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RasterOptions {
    /// Every frame drawn whole, never only what changed.
    pub whole: bool,
    /// vello_cpu's glyph atlas: a glyph's coverage kept from one frame to the next.
    pub glyph_cache: bool,
}

impl RasterOptions {
    /// From the environment: `GPUI_HTML_WHOLE=1`, `GPUI_HTML_GLYPH_CACHE=1`.
    pub fn from_env() -> Self {
        let set = |name: &str| std::env::var_os(name).is_some_and(|v| v != "0" && !v.is_empty());
        Self {
            whole: set("GPUI_HTML_WHOLE"),
            glyph_cache: set("GPUI_HTML_GLYPH_CACHE"),
        }
    }
}

/// Turns recorded scenes into pixels, keeping its buffers from one frame to the next, and the
/// last frame: what did not change since is not drawn again.
pub struct Raster {
    options: RasterOptions,
    renderer: Option<(VelloCpuImageRenderer, u32, u32)>,
    /// The last frame's scene and pixels, 4 bytes each, red first, premultiplied.
    last: Option<Scene>,
    frame: Vec<u8>,
    /// What a frame drawn in part is drawn into, before its damage is copied to `frame`.
    scratch: Vec<u8>,
}

impl Default for Raster {
    fn default() -> Self {
        Self::new()
    }
}

impl Raster {
    pub fn new() -> Self {
        Self::with(RasterOptions::default())
    }

    pub fn with(options: RasterOptions) -> Self {
        Self {
            options,
            renderer: None,
            last: None,
            frame: Vec::new(),
            scratch: Vec::new(),
        }
    }

    fn renderer(&mut self, width: u32, height: u32) -> &mut VelloCpuImageRenderer {
        let fits = matches!(&self.renderer, Some((_, w, h)) if (*w, *h) == (width, height));
        if !fits {
            let mut renderer = VelloCpuImageRenderer::new(width, height);
            renderer.set_glyph_caching(self.options.glyph_cache);
            self.renderer = Some((renderer, width, height));
        }
        let renderer = &mut self.renderer.as_mut().expect("made above").0;
        // anyrender's renderer keeps what it was told to draw until it is reset: without this,
        // each frame draws again every frame before it, and costs more than the last.
        renderer.reset();
        renderer
    }

    /// The scene's pixels, 4 bytes each, red first, premultiplied: drawn whole.
    pub fn rgba(&mut self, recorded: &Recorded) -> Vec<u8> {
        let (width, height) = (recorded.width.max(1), recorded.height.max(1));
        let mut pixels = vec![0; width as usize * height as usize * 4];
        self.renderer(width, height).render(
            |painter| recorded.scene.replay(painter, Affine::IDENTITY),
            &mut pixels,
        );
        pixels
    }

    /// The frame of `scene`, drawn where it differs from the last one: its pixels, as `rgba`'s,
    /// and what was drawn.
    pub fn draw(&mut self, scene: Scene, width: u32, height: u32) -> (&[u8], Damage) {
        let (width, height) = (width.max(1), height.max(1));
        let size = width as usize * height as usize * 4;
        let damage = match &self.last {
            Some(last) if self.frame.len() == size && !self.options.whole => {
                crate::damage::between(last, &scene, width, height)
            }
            _ => Damage::Full,
        };
        match &damage {
            Damage::None => {}
            Damage::Full => {
                let mut frame = std::mem::take(&mut self.frame);
                frame.resize(size, 0);
                self.renderer(width, height).render(
                    |painter| scene.replay(painter, Affine::IDENTITY),
                    &mut frame,
                );
                self.frame = frame;
            }
            Damage::Rects(rects) => {
                let mut scratch = std::mem::take(&mut self.scratch);
                scratch.resize(size, 0);
                // Only what reaches into the damage: the rest is the last frame's.
                self.renderer(width, height).render(
                    |painter| {
                        crate::damage::replay_where(&scene, painter, Affine::IDENTITY, |command| {
                            match crate::damage::bounds(command) {
                                Some(b) if !crate::damage::touches(b.inflate(2., 2.), rects) => {
                                    Choice::Skip
                                }
                                _ => Choice::Draw,
                            }
                        })
                    },
                    &mut scratch,
                );
                let stride = width as usize * 4;
                for rect in rects {
                    let (x0, x1) = (rect.x0 as usize * 4, rect.x1 as usize * 4);
                    for y in rect.y0 as usize..rect.y1 as usize {
                        let row = y * stride;
                        self.frame[row + x0..row + x1]
                            .copy_from_slice(&scratch[row + x0..row + x1]);
                    }
                }
                self.scratch = scratch;
            }
        }
        self.last = Some(scene);
        (&self.frame, damage)
    }
}

/// One frame rasterised off the main thread, in the order GPUI's images want: blue first.
pub struct Painted {
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// Empty when nothing changed since the last frame: that one stays.
    pub bgra: Vec<u8>,
    /// The share of the frame drawn again, 0 to 1.
    pub drawn: f32,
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
    pub fn spawn(
        options: RasterOptions,
        call: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let (jobs, todo) = std::sync::mpsc::channel::<(u64, Recorded)>();
        let done: Arc<Mutex<Option<Painted>>> = Arc::new(Mutex::new(None));
        let out = Arc::clone(&done);
        std::thread::Builder::new()
            .name("gpui-html-raster".into())
            .spawn(move || {
                let mut raster = Raster::with(options);
                while let Ok(mut job) = todo.recv() {
                    while let Ok(newer) = todo.try_recv() {
                        job = newer;
                    }
                    let (generation, recorded) = job;
                    let started = Instant::now();
                    let Recorded {
                        scene,
                        width,
                        height,
                        scale,
                        animating,
                        resolve,
                        record,
                    } = recorded;
                    let (rgba, damage) = raster.draw(scene, width, height);
                    let (width, height) = (width.max(1), height.max(1));
                    let drawn = damage.share(width, height) as f32;
                    let bgra = if damage == Damage::None {
                        Vec::new()
                    } else {
                        let mut bgra = rgba.to_vec();
                        for pixel in bgra.chunks_exact_mut(4) {
                            pixel.swap(0, 2);
                        }
                        bgra
                    };
                    let painted = Painted {
                        generation,
                        width,
                        height,
                        scale,
                        bgra,
                        drawn,
                        animating,
                        resolve,
                        record,
                        raster: started.elapsed(),
                    };
                    let mut slot = out.lock().unwrap_or_else(|e| e.into_inner());
                    // A frame with nothing new never hides one not yet shown.
                    let painted = match slot.take() {
                        Some(waiting) if painted.bgra.is_empty() && !waiting.bgra.is_empty() => {
                            Painted {
                                bgra: waiting.bgra,
                                drawn: waiting.drawn,
                                ..painted
                            }
                        }
                        _ => painted,
                    };
                    *slot = Some(painted);
                    drop(slot);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_inside_the_style_elements_alone_is_told_apart() {
        let old =
            "<html><STYLE>a { color: red }</STYLE><style media=\"x\">b {}</style><p>Hi</p></html>";
        let new = old.replace("red", "blue");
        assert_eq!(
            css_only_change(old, &new),
            Some(vec!["a { color: blue }".to_string(), "b {}".to_string()])
        );
        assert_eq!(css_only_change(old, old), None);
        assert_eq!(css_only_change(old, &new.replace("Hi", "Ho")), None);
        // A <styles> element is not a <style> one.
        let odd = "<styles>x</styles><p>a</p>";
        assert_eq!(css_only_change(odd, &odd.replace('x', "y")), None);
    }
}
