//! The page in a GPUI element: drawn as an image of its pixels, sent the element's pointer, wheel
//! and key events.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use blitz_traits::events::{MouseEventButtons, UiEventData};
use futures::StreamExt as _;
use gpui::*;

use crate::input::{self, At};
use crate::page::{Page, PageSize, Painted, Rasterizer};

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
}

struct Shown {
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    scale: f32,
}

pub struct HtmlView {
    path: PathBuf,
    page: Option<Page>,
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
}

impl HtmlView {
    /// Opens the page at `path`, laid out at the window's size until the element's is known, and
    /// runs its scripts.
    pub fn new(path: &Path, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (bell, mut rung) = futures::channel::mpsc::unbounded::<()>();
        let wake = cx.spawn(async move |this, cx| {
            while rung.next().await.is_some() {
                if this.update(cx, |this, cx| this.woken(cx)).is_err() {
                    break;
                }
            }
        });
        let viewport = window.viewport_size();
        let size = PageSize {
            width: f32::from(viewport.width).max(1.),
            height: f32::from(viewport.height).max(1.),
            scale: window.scale_factor(),
        };
        // Rung from any thread: the timers', a file read's.
        let page_bell = std::sync::Mutex::new(bell.clone());
        let opened = Page::open(path, size, false, move || {
            if let Ok(bell) = page_bell.lock() {
                let _ = bell.unbounded_send(());
            }
        });
        let raster = Rasterizer::spawn(move || {
            let _ = bell.unbounded_send(());
        });
        let (page, raster, failed) = match (opened, raster) {
            (Ok(mut page), Ok(raster)) => {
                page.poll();
                (Some(page), Some(raster), None)
            }
            (Err(e), _) => (
                None,
                None,
                Some(format!("The page could not be opened: {e}")),
            ),
            (_, Err(e)) => (None, None, Some(format!("The page cannot be drawn: {e}"))),
        };
        Self {
            path: path.to_path_buf(),
            page,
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
        }
        if let Some(painted) = self.raster.as_ref().and_then(Rasterizer::take) {
            self.in_flight = false;
            self.show(painted);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn show(&mut self, painted: Painted) {
        let cost = FrameCost {
            resolve: painted.resolve.as_secs_f32() * 1000.,
            record: painted.record.as_secs_f32() * 1000.,
            raster: painted.raster.as_secs_f32() * 1000.,
            width: painted.width,
            height: painted.height,
        };
        if self.timing {
            eprintln!(
                "gpui-html: frame {} {}x{}: resolve {:.1} ms, paint {:.1} ms, raster {:.1} ms (off the main thread)",
                painted.generation, cost.width, cost.height, cost.resolve, cost.record, cost.raster
            );
        }
        self.last = Some(cost);
        if painted.animating {
            self.dirty = true;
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
        page.handle(event);
        self.cursor = cursor(page.cursor());
        self.dirty = true;
        cx.notify();
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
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
