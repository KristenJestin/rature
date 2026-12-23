//! A page shown in a GPUI window: Servo's frames drawn as images, the mouse, the wheel, the keys
//! and the input method's text sent to it.
//!
//! The page is opened at the view's first layout, at its size: Servo starts then, not before.
//! A click gives it the keyboard; `Esc` gives the keyboard back ([`HtmlViewEvent::ReleaseKeyboard`],
//! for the embedder to focus what it will). Each frame is a new image in GPUI's atlas, the last
//! one dropped from it.
//!
//! `GPUI_SERVO_TIMING=1` prints each frame's cost on the standard error.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, Context, Corners, CursorStyle, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyDownEvent,
    KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection,
    ParentElement as _, Pixels, Point, Render, RenderImage, ScrollWheelEvent, SharedString,
    Styled as _, Subscription, Task, UTF16Selection, Window, canvas, div, px, rgb, size,
};
use servo::{
    CompositionEvent, CompositionState, Cursor, DevicePoint, ImeEvent, InputEvent, Key, KeyState,
    KeyboardEvent, MouseButtonAction, MouseButtonEvent, MouseMoveEvent as ServoMove, WebViewPoint,
    WheelDelta, WheelEvent, WheelMode,
};

use crate::engine::{Engine, Frame, Page, PageEvent};
use crate::keys;

/// What the view tells the one that embeds it.
pub enum HtmlViewEvent {
    /// `Esc` was pressed in the page: the keyboard goes back to the embedder.
    ReleaseKeyboard,
    /// A request the sandbox refused.
    Refused(String),
    /// The page would go elsewhere: a link followed, a form sent, `location` set. It stays where
    /// it is; the embedder may open `file`, the file of the page's own folder `url` names (at its
    /// `fragment`), or the address. `own`: `url` is under the page's own host, yet names no file
    /// of its folder when `file` is `None`. `ctrl`: Ctrl was held at the last click.
    Navigate {
        url: String,
        file: Option<PathBuf>,
        fragment: Option<String>,
        own: bool,
        ctrl: bool,
    },
    Title(Option<String>),
    Console(String),
}

enum Status {
    Starting,
    Shown,
    Failed(SharedString),
}

/// What a frame cost, for `GPUI_SERVO_TIMING`.
struct Cost {
    width: u32,
    height: u32,
    paint: Duration,
    read: Duration,
    convert: Duration,
    /// From Servo's thread to the window's.
    arrived: Instant,
}

pub struct HtmlView {
    file: PathBuf,
    site: &'static str,
    page: Option<Page>,
    frame: Option<Arc<RenderImage>>,
    /// Frames replaced, dropped from the atlas at the next render, where the window is known.
    retired: Vec<Arc<RenderImage>>,
    /// The last frame is not on the screen yet: once painted, the engine may read the next.
    unshown: Option<Cost>,
    bounds: Option<Bounds<Pixels>>,
    /// The size and scale last given to the page.
    sent: Option<(u32, u32, f32)>,
    dark: bool,
    focus: FocusHandle,
    /// The input method is composing: its text is marked in the page.
    composing: Option<String>,
    cursor: CursorStyle,
    /// Ctrl was held at the last click or key: a link it followed opens elsewhere.
    ctrl: bool,
    status: Status,
    timing: bool,
    _events: Option<Task<()>>,
    _focus: Vec<Subscription>,
}

impl EventEmitter<HtmlViewEvent> for HtmlView {}

impl Focusable for HtmlView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HtmlView {
    /// A view of the HTML file at `file`, served under `site` (see [`Engine::get`]).
    pub fn new(
        file: impl AsRef<Path>,
        site: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus(&focus, window, |this, _, _| {
                if let Some(page) = &this.page {
                    page.focus(true);
                }
            }),
            cx.on_blur(&focus, window, |this, _, _| {
                this.end_composition();
                if let Some(page) = &this.page {
                    page.focus(false);
                }
            }),
            // Its frames leave GPUI's atlas with it.
            cx.on_release(|this, cx| {
                for image in this.frame.take().into_iter().chain(this.retired.drain(..)) {
                    cx.drop_image(image, None);
                }
            }),
        ];
        Self {
            file: file.as_ref().to_path_buf(),
            site,
            page: None,
            frame: None,
            retired: Vec::new(),
            unshown: None,
            bounds: None,
            sent: None,
            dark: false,
            focus,
            composing: None,
            cursor: CursorStyle::Arrow,
            ctrl: false,
            status: Status::Starting,
            timing: std::env::var_os("GPUI_SERVO_TIMING").is_some(),
            _events: None,
            _focus: subscriptions,
        }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The file read again, as it is on the disk now.
    pub fn reload(&mut self) {
        if let Some(page) = &self.page {
            page.reload();
        }
    }

    /// The page's `prefers-color-scheme`.
    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        if let Some(page) = &self.page {
            page.theme(dark);
        }
    }

    /// Where the view is and at what scale: the page opened at that size, or resized to it.
    fn laid_out(&mut self, bounds: Bounds<Pixels>, scale: f32, cx: &mut Context<Self>) {
        self.bounds = Some(bounds);
        let width = (f32::from(bounds.size.width) * scale).round().max(1.) as u32;
        let height = (f32::from(bounds.size.height) * scale).round().max(1.) as u32;
        if self.sent == Some((width, height, scale)) {
            return;
        }
        self.sent = Some((width, height, scale));
        if let Some(page) = &self.page {
            page.resize(width, height, scale);
            return;
        }
        let (page, mut events) = Engine::get(self.site).open(&self.file, width, height, scale);
        page.theme(self.dark);
        self.page = Some(page);
        self._events = Some(cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update(cx, |this, cx| this.event(event, cx)).is_err() {
                    return;
                }
            }
            // The engine's thread ended under the page (no libEGL to load, say).
            this.update(cx, |this, cx| this.ended(cx)).ok();
        }));
    }

    fn event(&mut self, event: PageEvent, cx: &mut Context<Self>) {
        match event {
            PageEvent::Frame(frame) => self.frame(frame, cx),
            PageEvent::Loaded | PageEvent::Status(_) => {}
            PageEvent::IconsDrawn(_) | PageEvent::IconsLate => {}
            PageEvent::Title(title) => cx.emit(HtmlViewEvent::Title(title)),
            PageEvent::Cursor(cursor) => {
                self.cursor = cursor_style(cursor);
                cx.notify();
            }
            PageEvent::Console(line) => cx.emit(HtmlViewEvent::Console(line)),
            PageEvent::Refused(what) => cx.emit(HtmlViewEvent::Refused(what)),
            PageEvent::Navigate { url, file, own } => cx.emit(HtmlViewEvent::Navigate {
                fragment: url.fragment().filter(|f| !f.is_empty()).map(str::to_owned),
                url: url.into(),
                file,
                own,
                ctrl: self.ctrl,
            }),
            PageEvent::Failed(why) => {
                self.status = Status::Failed(why.into());
                cx.notify();
            }
            PageEvent::Script(_) => {}
        }
    }

    /// Nothing more comes of the page: said, unless why was already.
    fn ended(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.status, Status::Failed(_)) {
            self.status = Status::Failed("Servo stopped: the page cannot be shown".into());
            cx.notify();
        }
    }

    fn frame(&mut self, frame: Frame, cx: &mut Context<Self>) {
        let Frame {
            width,
            height,
            bgra,
            paint,
            read,
            convert,
        } = frame;
        let Some(buffer) = image::RgbaImage::from_raw(width, height, bgra) else {
            return;
        };
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(old) = self.frame.replace(image) {
            self.retired.push(old);
        }
        self.unshown = Some(Cost {
            width,
            height,
            paint,
            read,
            convert,
            arrived: Instant::now(),
        });
        self.status = Status::Shown;
        cx.notify();
    }

    /// The window drew the view: the frame it holds is on the screen.
    fn painted(&mut self, upload: Duration) {
        let Some(cost) = self.unshown.take() else {
            return;
        };
        if let Some(page) = &self.page {
            page.frame_shown();
        }
        if self.timing {
            let ms = |d: Duration| d.as_secs_f64() * 1000.;
            eprintln!(
                "gpui-servo: frame {}x{}: paint {:.2} ms, read {:.2} ms, convert {:.2} ms, \
                 to the window {:.2} ms, upload {:.2} ms",
                cost.width,
                cost.height,
                ms(cost.paint),
                ms(cost.read),
                ms(cost.convert),
                ms(cost.arrived.elapsed().saturating_sub(upload)),
                ms(upload),
            );
        }
    }

    /// Where `position` is on the page, in device pixels.
    fn point(&self, position: Point<Pixels>, window: &Window) -> Option<WebViewPoint> {
        let bounds = self.bounds?;
        let scale = window.scale_factor();
        let x = f32::from(position.x - bounds.origin.x) * scale;
        let y = f32::from(position.y - bounds.origin.y) * scale;
        Some(WebViewPoint::Device(DevicePoint::new(x, y)))
    }

    fn send(&self, event: InputEvent) {
        if let Some(page) = &self.page {
            page.input(event);
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.ctrl = event.modifiers.secondary();
        self.button(
            event.button,
            MouseButtonAction::Down,
            event.position,
            window,
        );
        cx.stop_propagation();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.button(event.button, MouseButtonAction::Up, event.position, window);
        cx.stop_propagation();
    }

    fn button(
        &self,
        button: MouseButton,
        action: MouseButtonAction,
        position: Point<Pixels>,
        window: &Window,
    ) {
        let Some(point) = self.point(position, window) else {
            return;
        };
        let button = match button {
            MouseButton::Left => servo::MouseButton::Primary,
            MouseButton::Middle => servo::MouseButton::Auxiliary,
            MouseButton::Right => servo::MouseButton::Secondary,
            MouseButton::Navigate(NavigationDirection::Back) => servo::MouseButton::Back,
            MouseButton::Navigate(NavigationDirection::Forward) => servo::MouseButton::Forward,
        };
        self.send(InputEvent::MouseButton(MouseButtonEvent::new(
            action, button, point,
        )));
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, _: &mut Context<Self>) {
        if let Some(point) = self.point(event.position, window) {
            self.send(InputEvent::MouseMove(ServoMove::new(point)));
        }
    }

    fn wheel(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(point) = self.point(event.position, window) else {
            return;
        };
        let scale = window.scale_factor();
        let delta = event.delta.pixel_delta(window.line_height());
        // GPUI's sign is the DOM's: a positive y shows what is above.
        let delta = WheelDelta {
            x: f64::from(f32::from(delta.x) * scale),
            y: f64::from(f32::from(delta.y) * scale),
            z: 0.,
            mode: WheelMode::DeltaPixel,
        };
        self.send(InputEvent::Wheel(WheelEvent::new(delta, point)));
        cx.stop_propagation();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // Stopped here, the key goes neither to the embedder's bindings nor, as text, to the
        // input method's handler below: Servo types it itself.
        cx.stop_propagation();
        self.ctrl = event.keystroke.modifiers.secondary();
        if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
            self.end_composition();
            cx.emit(HtmlViewEvent::ReleaseKeyboard);
            return;
        }
        if let Some(key) = keys::event(&event.keystroke, true, event.is_held) {
            self.send(InputEvent::Keyboard(key));
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if event.keystroke.key == "escape" {
            return;
        }
        if let Some(key) = keys::event(&event.keystroke, false, false) {
            self.send(InputEvent::Keyboard(key));
        }
    }

    fn compose(&self, state: CompositionState, data: String) {
        self.send(InputEvent::Ime(ImeEvent::Composition(CompositionEvent {
            state,
            data,
        })));
    }

    fn end_composition(&mut self) {
        if self.composing.take().is_some() {
            self.send(InputEvent::Ime(ImeEvent::Dismissed));
        }
    }
}

/// The text the input method gives: what it composes, marked in the page, then what it
/// commits. Text it commits with no composition (a key the window's input method took whole)
/// is typed, key by key, as the keyboard would.
impl EntityInputHandler for HtmlView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self
            .composing
            .as_ref()
            .map_or(0, |text| text.encode_utf16().count());
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing
            .as_ref()
            .map(|text| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        if let Some(text) = self.composing.take() {
            self.compose(CompositionState::End, text);
        }
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        if self.composing.take().is_some() {
            self.compose(CompositionState::End, text.to_owned());
            return;
        }
        for c in text.chars() {
            for state in [KeyState::Down, KeyState::Up] {
                self.send(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(
                    state,
                    Key::Character(c.to_string()),
                )));
            }
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        if self.composing.is_none() {
            self.compose(CompositionState::Start, String::new());
        }
        self.composing = Some(text.to_owned());
        self.compose(CompositionState::Update, text.to_owned());
    }

    // The page's caret is not known here: the input method's window goes at the view's corner.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(element_bounds.origin, size(px(1.), px(18.))))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn cursor_style(cursor: Cursor) -> CursorStyle {
    match cursor {
        Cursor::Pointer => CursorStyle::PointingHand,
        Cursor::Text | Cursor::VerticalText => CursorStyle::IBeam,
        Cursor::Crosshair | Cursor::Cell => CursorStyle::Crosshair,
        Cursor::Grab | Cursor::Move | Cursor::AllScroll => CursorStyle::OpenHand,
        Cursor::Grabbing => CursorStyle::ClosedHand,
        Cursor::NotAllowed | Cursor::NoDrop => CursorStyle::OperationNotAllowed,
        Cursor::EResize | Cursor::WResize | Cursor::EwResize | Cursor::ColResize => {
            CursorStyle::ResizeLeftRight
        }
        Cursor::NResize | Cursor::SResize | Cursor::NsResize | Cursor::RowResize => {
            CursorStyle::ResizeUpDown
        }
        _ => CursorStyle::Arrow,
    }
}

impl Render for HtmlView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) {
            window.drop_image(image).ok();
        }
        let entity = cx.entity();
        let laid = entity.downgrade();
        let frame = self.frame.clone();
        let focus = self.focus.clone();
        let page = canvas(
            move |bounds, window, cx| {
                let scale = window.scale_factor();
                laid.update(cx, |this, cx| this.laid_out(bounds, scale, cx))
                    .ok();
            },
            move |bounds, _, window, cx| {
                let mut upload = Duration::ZERO;
                if let Some(frame) = frame {
                    let scale = window.scale_factor();
                    let pixels = frame.size(0);
                    let image_bounds = Bounds::new(
                        bounds.origin,
                        size(
                            px(pixels.width.0 as f32 / scale),
                            px(pixels.height.0 as f32 / scale),
                        ),
                    );
                    let started = Instant::now();
                    window
                        .paint_image(bounds, image_bounds, Corners::default(), frame, 0, false)
                        .ok();
                    upload = started.elapsed();
                }
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                entity.update(cx, |this, _| this.painted(upload));
            },
        )
        .absolute()
        .size_full();
        let message = match &self.status {
            Status::Starting => Some(SharedString::from("Starting Servo…")),
            Status::Failed(why) => Some(why.clone()),
            Status::Shown => None,
        };
        div()
            .id("gpui-servo-page")
            .key_context("HtmlView")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor(self.cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll_wheel(cx.listener(Self::wheel))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .child(page)
            .when_some(message, |d, message| {
                d.child(
                    div()
                        .absolute()
                        .top(px(16.))
                        .left(px(16.))
                        .text_color(rgb(0x8a8a8a))
                        .child(message),
                )
            })
    }
}
