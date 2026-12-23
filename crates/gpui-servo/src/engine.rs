//! Servo on a thread of its own, its pages drawn offscreen by GL and read back as BGRA frames.
//! Nothing here knows GPUI: [`crate::view`] shows the frames, a test or a tool can as well.
//!
//! Servo's options and preferences are the process's own, and its instance is not `Send`: one
//! engine runs per process, started by the first [`Engine::get`], on a thread that owns Servo,
//! every page's `WebView` and its GL context. The rest of the program talks to it by commands;
//! each page answers with [`PageEvent`]s on a channel of its own.
//!
//! A page is drawn into a software GL context (Mesa's llvmpipe through EGL, from surfman), each
//! new frame painted, read back to memory and sent: a copy per frame, which [`Frame`] times. Only
//! one frame of a page is ever on its way: a frame that comes while the last one is not shown yet
//! is painted, and read once that one is ([`Page::frame_shown`]). While the page's inline SVGs
//! are being drawn, its frames are painted and not sent ([`crate::hold`]).
//!
//! Servo must be stopped before the process exits ([`shutdown`]): left running, its script
//! thread is still inside SpiderMonkey when the exit tears the process's statics down, and the
//! process ends on a segmentation fault instead of its exit code.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use euclid::{Box2D, Scale, Size2D};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use servo::{
    CSSPixel, ConsoleLogLevel, Cursor, DeviceIntRect, EventLoopWaker, InputEvent, JSValue,
    LoadStatus, NavigationRequest, Opts, PermissionRequest, Preferences, RenderingContext, Servo,
    ServoBuilder, SoftwareRenderingContext, Theme, WebResourceLoad, WebResourceResponse, WebView,
    WebViewBuilder, WebViewDelegate, WebViewRect,
};
use url::Url;

use crate::hold::{self, Hold};
use crate::sandbox::{DOMAIN, Roots};

/// Where Servo's HTTP goes, should a request ever get past the delegate: a port nothing listens
/// on (discard), on the machine itself. No page reaches the network through it.
const NOWHERE: &str = "http://127.0.0.1:9";

/// What a page holds that its file does not, read before it is loaded again: its fields' values,
/// its scroll, its local and session storage. A JSON string.
const SNAPSHOT: &str = r#"(() => {
  const kept = get => {
    try {
      const s = get(), o = {};
      for (let i = 0; i < s.length; i++) { const k = s.key(i); o[k] = s.getItem(k); }
      return o;
    } catch (e) { return null; }
  };
  const fields = Array.from(document.querySelectorAll('input, textarea, select'), (el, index) =>
    ({ id: el.id || null, tag: el.tagName, index, value: el.value, checked: !!el.checked }));
  return JSON.stringify({ x: scrollX, y: scrollY, local: kept(() => localStorage),
    session: kept(() => sessionStorage), fields });
})()"#;

/// The page's state put back, given what [`SNAPSHOT`] read: the storage before its scripts run,
/// the fields and the scroll once it is loaded. A field is found by its id, else by its place
/// among the page's fields if it is of the same kind.
const RESTORE: &str = r#"(s => {
  const put = (get, o) => {
    if (!o) return;
    try { const st = get(); for (const k of Object.keys(o)) st.setItem(k, o[k]); } catch (e) {}
  };
  put(() => localStorage, s.local);
  put(() => sessionStorage, s.session);
  addEventListener('load', () => {
    const all = document.querySelectorAll('input, textarea, select');
    for (const f of s.fields) {
      let el = f.id && document.getElementById(f.id);
      if (!el && all[f.index] && all[f.index].tagName === f.tag) el = all[f.index];
      if (!el) continue;
      try {
        if (el.type === 'checkbox' || el.type === 'radio') el.checked = f.checked;
        else if (el.type !== 'file') el.value = f.value;
      } catch (e) {}
    }
    scrollTo(s.x, s.y);
  });
})"#;

/// A frame of a page, read back from GL: BGRA, its rows top to bottom, as GPUI's images are.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// Servo's paint of the frame into its GL context.
    pub paint: Duration,
    /// Its pixels read back to memory (`glReadPixels`, then turned the right way up).
    pub read: Duration,
    /// Its bytes put in GPUI's order (RGBA to BGRA).
    pub convert: Duration,
}

/// What a page tells the one that shows it.
pub enum PageEvent {
    Frame(Frame),
    /// The inline SVGs the page changed are drawn, Servo says: how long after the change.
    IconsDrawn(Duration),
    /// They were not drawn in [`hold::LONGEST`]: the frames are held no more.
    IconsLate,
    /// The page and its resources are loaded.
    Loaded,
    /// Where the load stands, as Servo says it (`Started`, `HeadParsed`, `Complete`).
    Status(String),
    Title(Option<String>),
    Cursor(Cursor),
    /// A line of the page's console.
    Console(String),
    /// A request the sandbox refused, and why.
    Refused(String),
    /// A link followed, a form sent or `location` set to somewhere other than the page itself:
    /// the page stays where it is, and the embedder decides. `file` is the file of the page's own
    /// folder it names, if it names one; `own`, whether `url` is under the page's host at all.
    Navigate {
        url: Url,
        file: Option<PathBuf>,
        own: bool,
    },
    /// The page could not be shown at all.
    Failed(String),
    /// The result of [`Page::eval`], as Servo describes it.
    Script(String),
}

enum Command {
    Wake,
    Open(Box<Opening>),
    Input(u64, InputEvent),
    Resize(u64, u32, u32, f32),
    Focus(u64, bool),
    Theme(u64, bool),
    Shown(u64),
    Reload(u64),
    Eval(u64, String),
    Close(u64),
    /// Files changed in a folder a page read from: it is loaded again if it read one of them.
    Changed(u64, Vec<PathBuf>),
    /// Every page closed and Servo stopped; the sender is told once it is.
    Shutdown(Sender<()>),
}

struct Opening {
    id: u64,
    url: Url,
    host: String,
    width: u32,
    height: u32,
    scale: f32,
    events: UnboundedSender<PageEvent>,
    in_flight: Arc<AtomicBool>,
}

/// The engine: a handle on Servo's thread, as cheap to clone as a channel.
#[derive(Clone)]
pub struct Engine {
    commands: Sender<Command>,
    site: &'static str,
    roots: Roots,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();
static NEXT_PAGE: AtomicU64 = AtomicU64::new(1);

impl Engine {
    /// The process's engine, started at the first call. Its pages are served under `site`, a
    /// name of the embedder's (`rature` serves `https://page-3.rature.invalid/`, a domain that
    /// never resolves; see [`crate::sandbox`]); a later call's site is not looked at.
    pub fn get(site: &'static str) -> Engine {
        ENGINE
            .get_or_init(|| {
                let (commands, receiver) = mpsc::channel();
                let roots = Roots::default();
                let waker = commands.clone();
                let thread_roots = roots.clone();
                let spawned = std::thread::Builder::new()
                    .name("servo".into())
                    .spawn(move || run(thread_roots, waker, receiver));
                if let Err(error) = spawned {
                    // The pages opened will say it: their commands find no one.
                    eprintln!("gpui-servo: the engine's thread did not start: {error}");
                }
                Engine {
                    commands,
                    site,
                    roots,
                }
            })
            .clone()
    }

    /// Opens the HTML file at `file`, `width` × `height` device pixels at `scale` device pixels
    /// per CSS pixel. Its folder, and only it, is what the page may read.
    pub fn open(
        &self,
        file: &Path,
        width: u32,
        height: u32,
        scale: f32,
    ) -> (Page, UnboundedReceiver<PageEvent>) {
        let id = NEXT_PAGE.fetch_add(1, Ordering::Relaxed);
        let host = format!("page-{id}.{}.{DOMAIN}", self.site);
        let (events, receiver) = unbounded();
        let in_flight = Arc::new(AtomicBool::new(false));
        let page = Page {
            id,
            engine: self.clone(),
            in_flight: in_flight.clone(),
        };
        let url = match self.page_url(&host, file) {
            Ok(url) => url,
            Err(why) => {
                let _ = events.unbounded_send(PageEvent::Failed(why));
                return (page, receiver);
            }
        };
        let opening = Opening {
            id,
            url,
            host,
            width,
            height,
            scale,
            events: events.clone(),
            in_flight,
        };
        if self
            .commands
            .send(Command::Open(Box::new(opening)))
            .is_err()
        {
            let _ = events.unbounded_send(PageEvent::Failed("Servo is not running".into()));
        }
        (page, receiver)
    }

    /// The page's address: its host made the root of the file's folder.
    fn page_url(&self, host: &str, file: &Path) -> Result<Url, String> {
        let file = file
            .canonicalize()
            .map_err(|e| format!("{}: {e}", file.display()))?;
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            return Err(format!("{}: not a file", file.display()));
        };
        self.roots
            .insert(host, folder)
            .map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut url = Url::parse(&format!("https://{host}/"))
            .map_err(|e| format!("the page's address: {e}"))?;
        url.path_segments_mut()
            .map_err(|()| "the page's address has no path".to_string())?
            .pop_if_empty()
            .push(&name.to_string_lossy());
        Ok(url)
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

/// Stops the process's engine, if one was started: its pages closed, Servo's constellation told
/// to exit and waited for, its threads joined and SpiderMonkey shut down, on the engine's thread
/// as Servo needs. Call it before the process exits, once nothing shows a page any more.
///
/// Whether the engine stopped within `timeout` (true when none was started). When it did not,
/// the process should end with [`exit_now`]: its usual exit would crash under Servo's threads.
/// Servo is not started again: a page opened after this fails.
pub fn shutdown(timeout: Duration) -> bool {
    let Some(engine) = ENGINE.get() else {
        return true;
    };
    let started = Instant::now();
    let (done, stopped) = mpsc::channel();
    if engine.commands.send(Command::Shutdown(done)).is_err() {
        // The thread is gone already (never started, or ended): nothing of Servo runs.
        return true;
    }
    let stopped = stopped.recv_timeout(timeout).is_ok();
    if debug() {
        eprintln!(
            "gpui-servo: Servo {} after {:?}",
            if stopped { "stopped" } else { "still running" },
            started.elapsed()
        );
    }
    stopped
}

/// Ends the process at once with `code`, without the exit handlers and static destructors that
/// would run into Servo's threads: for when [`shutdown`] did not stop it in time. Nothing is
/// flushed: what must be kept is written before.
pub fn exit_now(code: i32) -> ! {
    // SAFETY: `_exit` takes no pointer and does not return; skipping the exit handlers is its
    // purpose here.
    unsafe { libc::_exit(code) }
}

/// A page open in the engine. Dropped, it is closed.
pub struct Page {
    id: u64,
    engine: Engine,
    in_flight: Arc<AtomicBool>,
}

impl Page {
    /// Mouse, wheel, keys and the input method's text, as Servo takes them.
    pub fn input(&self, event: InputEvent) {
        self.engine.send(Command::Input(self.id, event));
    }

    /// The page made `width` × `height` device pixels, at `scale` device pixels per CSS pixel.
    pub fn resize(&self, width: u32, height: u32, scale: f32) {
        self.engine
            .send(Command::Resize(self.id, width.max(1), height.max(1), scale));
    }

    /// Whether the page has the keyboard: its caret blinks, its `:focus` shows.
    pub fn focus(&self, focused: bool) {
        self.engine.send(Command::Focus(self.id, focused));
    }

    /// The page's `prefers-color-scheme`.
    pub fn theme(&self, dark: bool) {
        self.engine.send(Command::Theme(self.id, dark));
    }

    /// The last frame sent is on the screen: the next one may be read.
    pub fn frame_shown(&self) {
        self.in_flight.store(false, Ordering::Release);
        self.engine.send(Command::Shown(self.id));
    }

    /// The file read again, from the start, its scripts run again; what the page held that the
    /// file does not (its fields' values, its scroll, its storage) is put back.
    pub fn reload(&self) {
        self.engine.send(Command::Reload(self.id));
    }

    /// Runs `script` in the page; its result comes as [`PageEvent::Script`].
    pub fn eval(&self, script: impl Into<String>) {
        self.engine.send(Command::Eval(self.id, script.into()));
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.engine.send(Command::Close(self.id));
    }
}

/// Servo's waker: it wakes the engine's thread, which spins Servo's event loop.
struct Waker(Sender<Command>);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(Waker(self.0.clone()))
    }

    fn wake(&self) {
        let _ = self.0.send(Command::Wake);
    }
}

struct Open {
    webview: WebView,
    delegate: Rc<PageDelegate>,
}

/// The engine's thread: Servo started, then each command handled and Servo's loop spun.
fn run(roots: Roots, waker: Sender<Command>, commands: Receiver<Command>) {
    let followers = waker.clone();
    let servo = start(waker);
    let mut pages: HashMap<u64, Open> = HashMap::new();
    let mut stopped = None;
    // Servo's waker holds a sender: the channel never closes, only `Shutdown` ends the loop.
    'commands: loop {
        // Woken by a command, or by the end of the longest a page's frames may be held.
        let until = pages
            .values()
            .filter_map(|open| open.delegate.hold.borrow().until())
            .min();
        let mut next = match until {
            None => match commands.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            },
            Some(until) => {
                match commands.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        };
        while let Some(command) = next {
            if let Command::Shutdown(done) = command {
                stopped = Some(done);
                break 'commands;
            }
            handle(&servo, &roots, &followers, &mut pages, command);
            next = commands.try_recv().ok();
        }
        servo.spin_event_loop();
        // A page's state read, during the spin: it is loaded again now.
        for open in pages.values() {
            if let Some(state) = open.delegate.reload_with.take() {
                reload(&roots, open, state);
            }
            open.delegate.follow_icons(&open.webview);
        }
    }
    // The pages first: their webviews hold Servo. Its last handle dropped, Servo asks its
    // constellation to exit, spins until it has, then shuts SpiderMonkey down.
    for (_, open) in pages.drain() {
        roots.remove(&open.delegate.host);
    }
    drop(servo);
    if let Some(done) = stopped {
        let _ = done.send(());
    }
}

fn start(waker: Sender<Command>) -> Servo {
    // Nothing kept between runs: no profile folder, storage that ends with the process.
    let opts = Opts {
        config_dir: None,
        temporary_storage: true,
        multiprocess: false,
        ..Opts::default()
    };
    let preferences = Preferences {
        network_http_proxy_uri: NOWHERE.into(),
        network_https_proxy_uri: NOWHERE.into(),
        ..Preferences::default()
    };
    if debug() {
        eprintln!("gpui-servo: starting Servo");
    }
    let servo = ServoBuilder::default()
        .opts(opts)
        .preferences(preferences)
        .event_loop_waker(Box::new(Waker(waker)))
        .build();
    // Servo's log, to the standard error, when asked for as env_logger is.
    if std::env::var_os("RUST_LOG").is_some() {
        servo.setup_logging();
    }
    if debug() {
        eprintln!("gpui-servo: Servo started");
    }
    servo
}

/// `GPUI_SERVO_DEBUG=1`: what the engine does, on the standard error.
pub(crate) fn debug() -> bool {
    static DEBUG: OnceLock<bool> = OnceLock::new();
    *DEBUG.get_or_init(|| std::env::var_os("GPUI_SERVO_DEBUG").is_some())
}

fn handle(
    servo: &Servo,
    roots: &Roots,
    followers: &Sender<Command>,
    pages: &mut HashMap<u64, Open>,
    command: Command,
) {
    match command {
        Command::Wake => {}
        Command::Open(opening) => {
            let id = opening.id;
            if let Some(open) = open(servo, roots.clone(), followers, *opening) {
                pages.insert(id, open);
            }
        }
        Command::Close(id) => {
            if let Some(open) = pages.remove(&id) {
                roots.remove(&open.delegate.host);
            }
        }
        command => {
            let id = match &command {
                Command::Input(id, _)
                | Command::Resize(id, ..)
                | Command::Focus(id, _)
                | Command::Theme(id, _)
                | Command::Shown(id)
                | Command::Reload(id)
                | Command::Changed(id, _)
                | Command::Eval(id, _) => *id,
                Command::Wake | Command::Open(_) | Command::Close(_) | Command::Shutdown(_) => {
                    return;
                }
            };
            let Some(open) = pages.get(&id) else {
                return;
            };
            let webview = &open.webview;
            match command {
                Command::Input(_, event) => {
                    webview.notify_input_event(event);
                }
                Command::Resize(_, width, height, scale) => {
                    webview.set_hidpi_scale_factor(Scale::new(scale));
                    webview.resize(PhysicalSize::new(width, height));
                }
                Command::Focus(_, focused) => webview.set_focused(focused),
                Command::Theme(_, dark) => {
                    webview.notify_theme_change(if dark { Theme::Dark } else { Theme::Light });
                    // The SVGs' paint read again under the new theme (`page.js`).
                    webview.evaluate_javascript(
                        "globalThis[Symbol.for('gpui-servo.paint')]?.()",
                        |_| {},
                    );
                }
                Command::Shown(_) => {
                    if open.delegate.dirty.get() {
                        open.delegate.frame(webview);
                    }
                }
                Command::Reload(_) => ask_reload(open),
                Command::Changed(_, paths) => {
                    let read = open.delegate.follow.borrow();
                    if let Some(path) = paths.iter().find(|path| read.files.contains(*path)) {
                        if debug() {
                            eprintln!("gpui-servo: page {id}: {} changed", path.display());
                        }
                        drop(read);
                        ask_reload(open);
                    }
                }
                Command::Eval(_, script) => {
                    let events = open.delegate.events.clone();
                    webview.evaluate_javascript(script, move |result| {
                        let _ = events.unbounded_send(PageEvent::Script(format!("{result:?}")));
                    });
                }
                Command::Wake | Command::Open(_) | Command::Close(_) | Command::Shutdown(_) => {}
            }
        }
    }
}

/// The page's state read, then the page loaded again with it ([`reload`]), once the read is back.
/// A reload already on its way takes this one in.
fn ask_reload(open: &Open) {
    if open.delegate.reloading.replace(true) {
        return;
    }
    let delegate = open.delegate.clone();
    open.webview.evaluate_javascript(SNAPSHOT, move |result| {
        let state = match result {
            Ok(JSValue::String(state)) => Some(state),
            _ => None,
        };
        delegate.reload_with.replace(Some(state));
    });
}

/// The page loaded again, its `state` (read by [`SNAPSHOT`]) put back from the head of its
/// document; without one, as it is on the disk.
fn reload(roots: &Roots, open: &Open, state: Option<String>) {
    let delegate = &open.delegate;
    delegate.reloading.set(false);
    if let Some(state) = state {
        // JSON is a script's expression; `<` escaped, it cannot close the element it is in.
        let script = format!("{RESTORE}({});", state.replace('<', "\\u003c"));
        roots.set_prelude(&delegate.host, &delegate.path, script);
    }
    if debug() {
        eprintln!("gpui-servo: page {}: loaded again", delegate.id);
    }
    open.webview.reload();
}

/// A watcher for the folders `page` reads from: their changes, a burst of them read once, come
/// back to the engine as [`Command::Changed`].
fn follower(page: u64, commands: Sender<Command>) -> Option<RecommendedWatcher> {
    let (paths, changed) = mpsc::channel::<PathBuf>();
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            && !matches!(event.kind, EventKind::Access(_))
        {
            for path in event.paths {
                let _ = paths.send(path);
            }
        }
    });
    let watcher = match watcher {
        Ok(watcher) => watcher,
        Err(error) => {
            eprintln!("gpui-servo: page {page}: its files are not followed: {error}");
            return None;
        }
    };
    // Ends with the watcher, whose handler holds the only sender.
    let spawned = std::thread::Builder::new()
        .name("gpui-servo-follow".into())
        .spawn(move || {
            while let Ok(first) = changed.recv() {
                let mut burst = vec![first];
                // An editor's write, an atomic rename: a burst of events, read once.
                while let Ok(path) = changed.recv_timeout(Duration::from_millis(150)) {
                    burst.push(path);
                }
                if commands.send(Command::Changed(page, burst)).is_err() {
                    break;
                }
            }
        });
    spawned.ok().map(|_| watcher)
}

fn open(
    servo: &Servo,
    roots: Roots,
    followers: &Sender<Command>,
    opening: Opening,
) -> Option<Open> {
    let Opening {
        id,
        url,
        host,
        width,
        height,
        scale,
        events,
        in_flight,
    } = opening;
    let size = PhysicalSize::new(width.max(1), height.max(1));
    let context = match SoftwareRenderingContext::new(size) {
        Ok(context) => Rc::new(context),
        Err(error) => {
            let _ = events.unbounded_send(PageEvent::Failed(format!(
                "no offscreen GL context (Mesa's EGL is needed): {error:?}"
            )));
            return None;
        }
    };
    let scheme = url.scheme().to_owned();
    let delegate = Rc::new(PageDelegate {
        id,
        host,
        scheme,
        path: url.path().to_owned(),
        roots,
        reload_with: RefCell::new(None),
        reloading: Cell::new(false),
        follow: RefCell::new(Follow {
            watcher: follower(id, followers.clone()),
            folders: HashSet::new(),
            files: HashSet::new(),
        }),
        context: context.clone(),
        events,
        in_flight,
        dirty: Cell::new(false),
        loaded: Cell::new(false),
        hold: Rc::default(),
    });
    if debug() {
        eprintln!("gpui-servo: page {id}: {url}, {width}x{height} at {scale}");
    }
    let webview = WebViewBuilder::new(servo, context)
        .delegate(delegate.clone())
        .hidpi_scale_factor(Scale::new(scale))
        .url(url)
        .build();
    webview.show();
    webview.set_focused(false);
    Some(Open { webview, delegate })
}

/// The files a page read, and the folders watched for them: one changed, the page is loaded
/// again, as a browser's live reload would.
struct Follow {
    watcher: Option<RecommendedWatcher>,
    folders: HashSet<PathBuf>,
    files: HashSet<PathBuf>,
}

/// A page's delegate: its frames read and sent, the sandbox's refusals made.
struct PageDelegate {
    id: u64,
    host: String,
    scheme: String,
    /// The page's own path under its host: a navigation to it is an anchor or a reload.
    path: String,
    roots: Roots,
    /// A reload asked for, its page's state read (`None`: it could not be): done after the spin.
    reload_with: RefCell<Option<Option<String>>>,
    /// A reload is on its way: its state is being read.
    reloading: Cell<bool>,
    follow: RefCell<Follow>,
    context: Rc<SoftwareRenderingContext>,
    events: UnboundedSender<PageEvent>,
    in_flight: Arc<AtomicBool>,
    /// A frame was painted and not read: the last one sent was not shown yet, or it is held.
    dirty: Cell<bool>,
    /// The page is loaded: its frames may be held.
    loaded: Cell<bool>,
    /// Whether its frames are held, its inline SVGs being drawn.
    hold: Rc<RefCell<Hold>>,
}

impl PageDelegate {
    fn send(&self, event: PageEvent) {
        let _ = self.events.unbounded_send(event);
    }

    /// `file` was read by the page: followed from now on, its folder watched.
    fn served(&self, file: &Path) {
        let mut follow = self.follow.borrow_mut();
        if !follow.files.insert(file.to_path_buf()) {
            return;
        }
        let Some(folder) = file.parent().map(Path::to_path_buf) else {
            return;
        };
        if follow.folders.contains(&folder) {
            return;
        }
        let watched = match &mut follow.watcher {
            Some(watcher) => watcher.watch(&folder, RecursiveMode::NonRecursive),
            None => return,
        };
        match watched {
            Ok(()) => {
                follow.folders.insert(folder);
            }
            Err(error) => eprintln!("gpui-servo: {}: not followed: {error}", folder.display()),
        }
    }

    /// Whether `url` is one of this page's own files.
    fn own(&self, url: &Url) -> bool {
        url.scheme() == self.scheme && url.host_str() == Some(self.host.as_str())
    }

    /// Servo asked, when the page changed its inline SVGs, to say when they are drawn; the frame
    /// held sent when it took too long. Called between two spins of Servo's loop.
    fn follow_icons(&self, webview: &WebView) {
        if self.hold.borrow_mut().ask() {
            // Servo takes a screenshot once every image of the page is loaded and drawn, and at
            // the end of a paint, so within `frame`: a corner is enough, only the moment counts.
            let corner = Box2D::<f32, CSSPixel>::from_size(Size2D::new(4., 4.));
            let (hold, events) = (self.hold.clone(), self.events.clone());
            webview.take_screenshot(Some(WebViewRect::from(corner)), move |_| {
                if let Some(changed) = hold.borrow_mut().settled() {
                    let _ = events.unbounded_send(PageEvent::IconsDrawn(changed.elapsed()));
                }
            });
        }
        if self.hold.borrow_mut().expired(Instant::now()) {
            self.send(PageEvent::IconsLate);
            if debug() {
                eprintln!(
                    "gpui-servo: page {}: its icons are late, shown without",
                    self.id
                );
            }
            if self.dirty.get() {
                self.frame(webview);
            }
        }
    }

    /// The frame Servo has ready painted, then read and sent unless one is still on its way or
    /// it is held.
    fn frame(&self, webview: &WebView) {
        let started = Instant::now();
        // It may end the hold: the frame painted is then the first with its icons.
        webview.paint();
        let paint = started.elapsed();
        if self.in_flight.load(Ordering::Acquire) || self.hold.borrow().holds() {
            self.dirty.set(true);
            self.context.present();
            return;
        }
        let started = Instant::now();
        let size = self.context.size2d().to_i32();
        let image = self.context.read_to_image(DeviceIntRect::from_size(size));
        let read = started.elapsed();
        self.context.present();
        let Some(image) = image else {
            return;
        };
        let started = Instant::now();
        let (width, height) = (image.width(), image.height());
        let mut bgra = image.into_raw();
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let convert = started.elapsed();
        self.dirty.set(false);
        self.in_flight.store(true, Ordering::Release);
        self.send(PageEvent::Frame(Frame {
            width,
            height,
            bgra,
            paint,
            read,
            convert,
        }));
    }
}

impl WebViewDelegate for PageDelegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        if debug() {
            eprintln!("gpui-servo: page {}: a frame is ready", self.id);
        }
        self.frame(&webview);
    }

    fn notify_load_status_changed(&self, _: WebView, status: LoadStatus) {
        if debug() {
            eprintln!("gpui-servo: page {}: {status:?}", self.id);
        }
        self.loaded.set(matches!(status, LoadStatus::Complete));
        self.send(PageEvent::Status(format!("{status:?}")));
        if matches!(status, LoadStatus::Complete) {
            self.send(PageEvent::Loaded);
        }
    }

    fn notify_page_title_changed(&self, _: WebView, title: Option<String>) {
        self.send(PageEvent::Title(title));
    }

    fn notify_cursor_changed(&self, _: WebView, cursor: Cursor) {
        self.send(PageEvent::Cursor(cursor));
    }

    fn show_console_message(&self, _: WebView, level: ConsoleLogLevel, message: String) {
        // Said by `page.js` before Servo lays the page out, so before the frame without the icons.
        // A page still loading is shown as it comes.
        if message == hold::CHANGED {
            if self.loaded.get() {
                self.hold.borrow_mut().changed(Instant::now());
            }
            return;
        }
        self.send(PageEvent::Console(format!("{level:?}: {message}")));
    }

    fn notify_crashed(&self, _: WebView, reason: String, _: Option<String>) {
        self.send(PageEvent::Failed(format!("the page crashed: {reason}")));
    }

    /// Only the page itself, to an anchor or read again: anything else, another file of its
    /// folder as much as a web address, is refused and told to the embedder, which may open it.
    fn request_navigation(&self, _: WebView, request: NavigationRequest) {
        let url = request.url.clone();
        let own = self.own(&url);
        if own && url.path() == self.path {
            return request.allow();
        }
        request.deny();
        let file = own
            .then(|| self.roots.resolve(&self.host, url.path()))
            .flatten();
        if debug() {
            eprintln!(
                "gpui-servo: page {}: navigation to {url} ({file:?})",
                self.id
            );
        }
        self.send(PageEvent::Navigate { url, file, own });
    }

    /// The page's own files are answered here, from its folder; every other request is
    /// cancelled: a page is read offline, and its host never resolves anyway.
    fn load_web_resource(&self, _: WebView, load: WebResourceLoad) {
        let url = load.request().url.clone().into_url();
        if debug() {
            eprintln!("gpui-servo: page {}: load of {url}", self.id);
        }
        // `data:` and `blob:` never leave the process: an inline <svg> is drawn as a `data:`
        // image. Left alone, the load goes on.
        if matches!(url.scheme(), "data" | "blob") {
            return;
        }
        let method = &load.request().method;
        let read = *method == http::Method::GET || *method == http::Method::HEAD;
        if read
            && self.own(&url)
            && let Some(served) = self.roots.serve(&self.host, url.path())
        {
            if debug() {
                eprintln!("gpui-servo: {url} -> {}", served.file.display());
            }
            self.served(&served.file);
            let mut answer = load.intercept(WebResourceResponse::new(url).headers(served.headers));
            answer.send_body_data(served.body);
            answer.finish();
            return;
        }
        self.send(PageEvent::Refused(format!(
            "page {}: request to {url}",
            self.id
        )));
        load.intercept(WebResourceResponse::new(url)).cancel();
    }

    /// No camera, microphone, location, notification or anything else a page may ask for.
    fn request_permission(&self, _: WebView, request: PermissionRequest) {
        request.deny();
    }
}
