//! The page in a GPUI element: drawn as an image of its pixels, sent the element's pointer, wheel
//! and key events.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use blitz_traits::events::{MouseEventButtons, UiEventData};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::*;
use notify::Watcher as _;
use url::Url;

use crate::input::{self, At};
use crate::page::{Kept, Page, PageSize, Painted, RasterOptions, Rasterizer};

/// What the view tells the application showing it.
#[derive(Clone, Debug)]
pub enum HtmlEvent {
    /// A link of the page, or a script setting `location`, asks to go to `url`; `ctrl` says
    /// whether Ctrl (or Super) was held at the click or key that led there. Never followed by
    /// the view: a link to `#anchor` of the page itself scrolls it, and is not one of these.
    Navigate { url: Url, ctrl: bool },
}

impl EventEmitter<HtmlEvent> for HtmlView {}

/// How long the files a page read rest after a change before it is shown: an editor's save, a
/// burst of writes, is taken once.
const SETTLE: Duration = Duration::from_millis(150);

/// While a page animates, a frame at most this often: a display's refresh.
const FRAME: Duration = Duration::from_millis(16);

/// Set, each frame's cost goes to the standard error.
const TIMING: &str = "GPUI_HTML_TIMING";

/// What each step of the last frame cost, in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameCost {
    pub resolve: f32,
    pub record: f32,
    pub raster: f32,
    pub width: u32,
    pub height: u32,
    /// The share of the frame drawn again, 0 to 1: the rest was the last frame's.
    pub drawn: f32,
}

struct Shown {
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    scale: f32,
}

pub struct HtmlView {
    path: PathBuf,
    /// `path` with its links resolved: what the watcher names.
    real_path: PathBuf,
    page: Option<Page>,
    bell: UnboundedSender<()>,
    size: PageSize,
    dark: bool,
    /// Ctrl or Super held at the last press: a link it follows opens outside.
    ctrl: bool,
    watcher: Option<notify::RecommendedWatcher>,
    watched: HashSet<PathBuf>,
    /// Style sheets loaded again: each time a new query, so that Blitz loads it.
    reloads: u64,
    /// The application's reduced motion, which the page's animations follow.
    reduce: bool,
    /// The next frame of an animation, waited for.
    ticking: Option<Task<()>>,
    frame_started: Option<std::time::Instant>,
    /// When the last frame came back from the raster.
    shown_at: Option<std::time::Instant>,
    failed: Option<String>,
    focus: FocusHandle,
    raster: Option<Rasterizer>,
    /// A frame is being rasterised: the next waits for it, and starts from the page as it is then.
    in_flight: bool,
    /// The page changed since it was last recorded.
    dirty: bool,
    generation: u64,
    shown: Option<Shown>,
    retired: Vec<Arc<RenderImage>>,
    buttons: MouseEventButtons,
    origin: Point<Pixels>,
    cursor: CursorStyle,
    last: Option<FrameCost>,
    timing: bool,
    release: Option<Subscription>,
    _wake: Task<()>,
    _changes: Task<()>,
}

impl HtmlView {
    /// Opens the page at `path`, laid out at the window's size until the element's is known, and
    /// runs its scripts. `dark` is what `prefers-color-scheme` tells it. The files it reads are
    /// followed: one rewritten, the page shows it, keeping what it can (`files_changed`).
    pub fn new(path: &Path, dark: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (bell, mut rung) = unbounded::<()>();
        let wake = cx.spawn(async move |this, cx| {
            while rung.next().await.is_some() {
                if this.update(cx, |this, cx| this.woken(cx)).is_err() {
                    break;
                }
            }
        });
        let (changed, mut changes) = unbounded::<PathBuf>();
        let follow = cx.spawn(async move |this, cx| {
            while let Some(first) = changes.next().await {
                let mut paths = HashSet::from([first]);
                cx.background_executor().timer(SETTLE).await;
                while let Ok(path) = changes.try_recv() {
                    paths.insert(path);
                }
                if this
                    .update(cx, |this, cx| this.files_changed(paths, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event {
                for path in event.paths {
                    let _ = changed.unbounded_send(path);
                }
            }
        })
        .ok();
        let viewport = window.viewport_size();
        let size = PageSize {
            width: f32::from(viewport.width).max(1.),
            height: f32::from(viewport.height).max(1.),
            scale: window.scale_factor(),
        };
        let raster_bell = bell.clone();
        let raster = Rasterizer::spawn(RasterOptions::from_env(), move || {
            let _ = raster_bell.unbounded_send(());
        });
        let (raster, failed) = match raster {
            Ok(raster) => (Some(raster), None),
            Err(e) => (None, Some(format!("The page cannot be drawn: {e}"))),
        };
        let mut view = Self {
            path: path.to_path_buf(),
            real_path: path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
            page: None,
            bell,
            size,
            dark,
            ctrl: false,
            watcher,
            watched: HashSet::new(),
            reloads: 0,
            reduce: cx.reduce_motion(),
            ticking: None,
            frame_started: None,
            shown_at: None,
            failed,
            focus: cx.focus_handle(),
            raster,
            in_flight: false,
            dirty: true,
            generation: 0,
            shown: None,
            retired: Vec::new(),
            buttons: MouseEventButtons::None,
            origin: Point::default(),
            cursor: CursorStyle::Arrow,
            last: None,
            timing: std::env::var_os(TIMING).is_some(),
            release: None,
            _wake: wake,
            _changes: follow,
        };
        if view.raster.is_some() {
            view.open(None);
        }
        view
    }

    /// Opens the page, with what it kept before, and runs its scripts.
    fn open(&mut self, kept: Option<Kept>) {
        // Rung from any thread: the timers', a file read's.
        let bell = std::sync::Mutex::new(self.bell.clone());
        let opened = Page::open_kept(&self.path, self.size, self.dark, kept, move || {
            if let Ok(bell) = bell.lock() {
                let _ = bell.unbounded_send(());
            }
        });
        match opened {
            Ok(mut page) => {
                if self.reduce {
                    page.set_reduced_motion(true);
                }
                page.poll();
                self.page = Some(page);
                self.failed = None;
            }
            Err(e) => {
                self.page = None;
                self.failed = Some(format!("The page could not be opened: {e}"));
            }
        }
        self.dirty = true;
        self.watch();
    }

    /// Follows the folders of the files the page read, itself included.
    fn watch(&mut self) {
        let Some(watcher) = &mut self.watcher else {
            return;
        };
        let read = self.page.as_ref().map(Page::files_read).unwrap_or_default();
        for file in read.iter().chain([&self.real_path]) {
            if let Some(folder) = file.parent()
                && self.watched.insert(folder.to_path_buf())
            {
                let _ = watcher.watch(folder, notify::RecursiveMode::NonRecursive);
            }
        }
    }

    /// Files the page read changed on disk. Its own `<style>` elements alone, or a style sheet it
    /// links to: the new style goes in place, nothing else changes. Anything else (its HTML, a
    /// script, an image): the page is opened again, keeping its storage, the values of its fields
    /// and its scroll; whatever else its scripts held is lost.
    fn files_changed(&mut self, paths: HashSet<PathBuf>, cx: &mut Context<Self>) {
        let Some(page) = &mut self.page else {
            // A page that could not be opened is tried again.
            if paths.contains(&self.real_path) && self.raster.is_some() {
                self.open(None);
                cx.notify();
            }
            return;
        };
        let read: HashSet<PathBuf> = page.files_read().into_iter().collect();
        let mut again = false;
        let mut changed = false;
        for path in &paths {
            if *path == self.real_path {
                // Gone between the removal and the rename of an atomic write: the next event.
                let Ok(html) = std::fs::read_to_string(path) else {
                    continue;
                };
                if html == page.html() {
                    continue;
                }
                changed = true;
                again |= !page.restyle(&html);
            } else if read.contains(path) {
                changed = true;
                let is_css = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("css"));
                self.reloads += 1;
                let reloaded = is_css
                    && Url::from_file_path(path)
                        .is_ok_and(|url| page.reload_sheet(&url, self.reloads));
                again |= !reloaded;
            }
        }
        if !changed {
            return;
        }
        if again {
            let kept = page.keep();
            self.open(Some(kept));
        }
        self.dirty = true;
        cx.notify();
    }

    /// What `prefers-color-scheme` tells the page: dark or light. Its own colours stay its own.
    pub fn set_dark(&mut self, dark: bool, cx: &mut Context<Self>) {
        if dark == self.dark {
            return;
        }
        self.dark = dark;
        if let Some(page) = &mut self.page {
            page.set_dark(dark);
        }
        self.dirty = true;
        cx.notify();
    }

    /// Where the page asked to go, told to the application.
    fn navigate(&mut self, cx: &mut Context<Self>) {
        let Some(page) = &self.page else {
            return;
        };
        for url in page.take_navigations() {
            cx.emit(HtmlEvent::Navigate {
                url,
                ctrl: self.ctrl,
            });
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The cost of the last frame shown.
    pub fn last_frame(&self) -> Option<FrameCost> {
        self.last
    }

    /// The scripts' uncaught errors, oldest first.
    pub fn errors(&self) -> &[String] {
        self.page.as_ref().map_or(&[], |page| page.errors())
    }

    /// The page rang, or a frame is ready.
    fn woken(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(page) = &mut self.page
            && page.take_rung()
        {
            page.poll();
            self.dirty = true;
            changed = true;
            // What it loads later (an image, a fetch) is followed too.
            self.watch();
            self.navigate(cx);
        }
        if let Some(painted) = self.raster.as_ref().and_then(Rasterizer::take) {
            self.in_flight = false;
            let animating = painted.animating;
            self.show(painted);
            changed = true;
            if animating {
                self.next_frame(cx);
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// An animation or a transition goes on: the next frame, no sooner than a display's refresh
    /// after the last one began. At rest, none.
    fn next_frame(&mut self, cx: &mut Context<Self>) {
        let wait = FRAME.saturating_sub(self.frame_started.map_or(FRAME, |t| t.elapsed()));
        self.ticking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this.dirty = true;
                cx.notify();
            })
            .ok();
        }));
    }

    fn show(&mut self, painted: Painted) {
        let cost = FrameCost {
            resolve: painted.resolve.as_secs_f32() * 1000.,
            record: painted.record.as_secs_f32() * 1000.,
            raster: painted.raster.as_secs_f32() * 1000.,
            width: painted.width,
            height: painted.height,
            drawn: painted.drawn,
        };
        let now = std::time::Instant::now();
        let since = self
            .shown_at
            .replace(now)
            .map(|t| (now - t).as_secs_f32() * 1000.);
        if self.timing {
            eprintln!(
                "gpui-html: frame {} {}x{}: resolve {:.1} ms (frame callbacks {:.1}, style and layout {:.1}, icons {:.1}, restyle {:.1}), paint {:.1} ms, raster {:.1} ms (off the main thread, {:.0}% of the frame drawn), {} since the last",
                painted.generation,
                cost.width,
                cost.height,
                cost.resolve,
                painted.steps.scripts.as_secs_f32() * 1000.,
                painted.steps.style.as_secs_f32() * 1000.,
                painted.steps.svg.as_secs_f32() * 1000.,
                painted.steps.restyle.as_secs_f32() * 1000.,
                cost.record,
                cost.raster,
                cost.drawn * 100.,
                since.map_or("nothing".into(), |ms| format!("{ms:.1} ms")),
            );
        }
        self.last = Some(cost);
        // Nothing changed: the frame shown stays.
        if painted.bgra.is_empty() {
            return;
        }
        let Some(pixels) =
            ::image::RgbaImage::from_raw(painted.width, painted.height, painted.bgra)
        else {
            return;
        };
        let image = Arc::new(RenderImage::new(vec![::image::Frame::new(pixels)]));
        let shown = Shown {
            image,
            width: painted.width,
            height: painted.height,
            scale: painted.scale,
        };
        if let Some(old) = self.shown.replace(shown) {
            self.retired.push(old.image);
        }
    }

    /// Records the page as it is now and sends it to be rasterised, unless a frame is on its way.
    fn draw(&mut self) {
        if !self.dirty || self.in_flight {
            return;
        }
        let (Some(page), Some(raster)) = (&mut self.page, &self.raster) else {
            return;
        };
        self.frame_started = Some(std::time::Instant::now());
        let recorded = page.record();
        self.generation += 1;
        raster.send(self.generation, recorded);
        self.in_flight = true;
        self.dirty = false;
    }

    /// The element's place in the window; whether its size changed.
    fn laid_out(&mut self, bounds: Bounds<Pixels>, scale: f32) -> bool {
        self.origin = bounds.origin;
        let Some(page) = &mut self.page else {
            return false;
        };
        let size = PageSize {
            width: f32::from(bounds.size.width).max(1.),
            height: f32::from(bounds.size.height).max(1.),
            scale,
        };
        self.size = size;
        if page.size() == size {
            return false;
        }
        page.resize(size);
        self.dirty = true;
        true
    }

    fn at(&self, position: Point<Pixels>) -> At {
        At {
            x: f32::from(position.x - self.origin.x),
            y: f32::from(position.y - self.origin.y),
        }
    }

    fn send(&mut self, event: UiEventData, cx: &mut Context<Self>) {
        let Some(page) = &mut self.page else {
            return;
        };
        let started = std::time::Instant::now();
        let moved = matches!(event, UiEventData::PointerMove(_));
        page.handle(event);
        let took = started.elapsed().as_secs_f32() * 1000.;
        // The page's listeners run here, on the main thread: what a click costs before its frame.
        if self.timing && (!moved || took > 4.) {
            eprintln!(
                "gpui-html: {} handled in {took:.1} ms (its listeners included)",
                if moved { "a pointer move" } else { "an event" }
            );
        }
        self.cursor = cursor(page.cursor());
        self.dirty = true;
        self.navigate(cx);
        cx.notify();
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.ctrl = e.modifiers.control || e.modifiers.platform;
        let Some(page) = &self.page else {
            return;
        };
        let button = input::button(e.button);
        self.buttons |= button.into();
        let event = input::pointer(
            self.at(e.position),
            page.scroll(),
            button,
            self.buttons,
            input::modifiers(&e.modifiers),
        );
        self.send(UiEventData::PointerDown(event), cx);
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &self.page else {
            return;
        };
        let button = input::button(e.button);
        self.buttons.remove(button.into());
        let event = input::pointer(
            self.at(e.position),
            page.scroll(),
            button,
            self.buttons,
            input::modifiers(&e.modifiers),
        );
        self.send(UiEventData::PointerUp(event), cx);
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &self.page else {
            return;
        };
        // A button let go outside the element is let go here too.
        self.buttons = e
            .pressed_button
            .map(|b| input::button(b).into())
            .unwrap_or(MouseEventButtons::None);
        let event = input::pointer(
            self.at(e.position),
            page.scroll(),
            Default::default(),
            self.buttons,
            input::modifiers(&e.modifiers),
        );
        self.send(UiEventData::PointerMove(event), cx);
    }

    fn wheel(&mut self, e: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &self.page else {
            return;
        };
        let event = input::wheel(
            self.at(e.position),
            page.scroll(),
            e.delta,
            window.scale_factor(),
            self.buttons,
            input::modifiers(&e.modifiers),
        );
        self.send(UiEventData::Wheel(event), cx);
        cx.stop_propagation();
    }

    fn key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.ctrl = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
        let event = input::key(&e.keystroke, true, e.is_held);
        self.send(UiEventData::KeyDown(event), cx);
        cx.stop_propagation();
    }

    fn key_up(&mut self, e: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let event = input::key(&e.keystroke, false, false);
        self.send(UiEventData::KeyUp(event), cx);
        cx.stop_propagation();
    }
}

fn cursor(icon: Option<cursor_icon::CursorIcon>) -> CursorStyle {
    use cursor_icon::CursorIcon as C;
    match icon {
        Some(C::Pointer) => CursorStyle::PointingHand,
        Some(C::Text | C::VerticalText) => CursorStyle::IBeam,
        Some(C::Crosshair) => CursorStyle::Crosshair,
        Some(C::Grab) => CursorStyle::OpenHand,
        Some(C::Grabbing) => CursorStyle::ClosedHand,
        Some(C::NotAllowed | C::NoDrop) => CursorStyle::OperationNotAllowed,
        _ => CursorStyle::Arrow,
    }
}

impl Render for HtmlView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) {
            window.drop_image(image).ok();
        }
        if self.release.is_none() {
            self.release = Some(cx.on_release_in(window, |this, window, _| {
                let shown = this.shown.take().map(|shown| shown.image);
                for image in this.retired.drain(..).chain(shown) {
                    window.drop_image(image).ok();
                }
            }));
        }
        let reduce = cx.reduce_motion();
        if reduce != self.reduce {
            self.reduce = reduce;
            if let Some(page) = &mut self.page {
                page.set_reduced_motion(reduce);
            }
            self.dirty = true;
        }
        self.draw();
        if let Some(failed) = &self.failed {
            return div()
                .size_full()
                .p(px(24.))
                .child(failed.clone())
                .into_any_element();
        }
        let this = cx.entity().downgrade();
        let again = this.clone();
        let shown = self
            .shown
            .as_ref()
            .map(|s| (s.image.clone(), s.width, s.height, s.scale));
        let layer = canvas(
            move |bounds, window, cx| {
                let scale = window.scale_factor();
                let resized = this
                    .update(cx, |this, _| this.laid_out(bounds, scale))
                    .unwrap_or(false);
                // A notify while the window draws is lost: the next frame asks for it.
                if resized {
                    window.on_next_frame(move |_, cx| {
                        again.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            move |bounds, _, window, _| {
                let Some((image, width, height, scale)) = shown else {
                    return;
                };
                let image_bounds = Bounds::new(
                    bounds.origin,
                    size(px(width as f32 / scale), px(height as f32 / scale)),
                );
                window
                    .paint_image(bounds, image_bounds, Corners::default(), image, 0, false)
                    .ok();
            },
        )
        .size_full();
        let errors = self.errors();
        let error_bar = (!errors.is_empty()).then(|| {
            let last = errors.last().cloned().unwrap_or_default();
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .px(px(12.))
                .py(px(6.))
                .bg(hsla(0., 0.7, 0.35, 0.92))
                .text_color(white())
                .text_size(px(12.))
                .child(format!(
                    "{} script error(s), the last: {last}",
                    errors.len()
                ))
        });
        let mut page = div()
            .id("gpui-html-page")
            .key_context("HtmlPage")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(white())
            .cursor(self.cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll_wheel(cx.listener(Self::wheel))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .child(layer);
        if let Some(bar) = error_bar {
            page = page.child(bar);
        }
        page.into_any_element()
    }
}
