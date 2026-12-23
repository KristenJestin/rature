//! A deck presented: the slide full screen, letterboxed to the deck's ratio, one slide after the
//! other with the transitions the deck chose; and the presenter's view, the slide, the next one, the
//! notes and the time elapsed. A show has a window, or two: with a second screen, the slide goes
//! there and the presenter's view stays here. Both follow one [`Show`], moved by the keys of either.
//!
//! Which screen: Wayland lets no application put a window of its own on one, and GPUI asks for a
//! full screen without naming any. A layer shell surface is given its screen, so the slide is one
//! where the compositor has them (Hyprland, Sway, KDE); elsewhere it is a full screen window, on
//! the screen the compositor chooses.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::render::{Drawn, Host};
use crate::slide_canvas::{Art, Boards, Spot};
use crate::slide_draw::{self, DeckFile, Plain};
use crate::slides::{Deck, Part, Play};
use gpui_design_system::motion::Motion;
use gpui_design_system::typography;

/// How long the pointer rests before it hides, with the line of keys.
const REST: Duration = Duration::from_secs(2);

actions!(
    slide_show,
    [
        Next,
        Previous,
        First,
        Last,
        /// The presenter's view in place of the slide, or back.
        Presenter,
        Leave,
        /// Nothing: a key that does something hides the pointer until it moves.
        HidePointer,
    ]
);

/// A key no keyboard sends, for [`HidePointer`].
const HIDE: &str = "f35";

pub fn bind_keys(cx: &mut App) {
    let at = Some("SlideShow");
    cx.bind_keys([
        KeyBinding::new("right", Next, at),
        KeyBinding::new("down", Next, at),
        KeyBinding::new("space", Next, at),
        KeyBinding::new("pagedown", Next, at),
        KeyBinding::new("enter", Next, at),
        KeyBinding::new("left", Previous, at),
        KeyBinding::new("up", Previous, at),
        KeyBinding::new("shift-space", Previous, at),
        KeyBinding::new("pageup", Previous, at),
        KeyBinding::new("backspace", Previous, at),
        KeyBinding::new("home", First, at),
        KeyBinding::new("end", Last, at),
        KeyBinding::new("p", Presenter, at),
        KeyBinding::new("escape", Leave, at),
        KeyBinding::new(HIDE, HidePointer, at),
    ]);
}

/// The transition from the slide `from` to `to`, and whether it goes forward: the earlier slide's,
/// played backwards when going back, as Marp does. None between a slide and itself.
pub fn turned(deck: &Deck, from: usize, to: usize) -> Option<(Play, f32, bool)> {
    if from == to {
        return None;
    }
    let transition = &deck.slides.get(from.min(to))?.look.transition;
    Some((transition.play(), transition.seconds, to > from))
}

struct Turn {
    from: usize,
    play: Play,
    forward: bool,
    motion: Motion,
}

/// The slide shown, and the one it takes the place of while the transition plays.
pub struct Stage {
    pub at: usize,
    turn: Option<Turn>,
}

impl Stage {
    pub fn at(at: usize) -> Self {
        Self { at, turn: None }
    }

    /// Goes to the slide `to`. A transition still playing is cut: the slide leaving is the one shown.
    pub fn go(&mut self, to: usize, deck: &Deck, now: Instant, reduce: bool) {
        let from = std::mem::replace(&mut self.at, to);
        self.turn = turned(deck, from, to)
            .filter(|(play, seconds, _)| !reduce && *play != Play::Cut && *seconds > 0.)
            .map(|(play, seconds, forward)| {
                let mut motion = Motion::settled(0.);
                motion.animate(1., Duration::from_secs_f32(seconds), now, false);
                Turn {
                    from,
                    play,
                    forward,
                    motion,
                }
            });
    }

    pub fn is_running(&self, now: Instant) -> bool {
        self.turn
            .as_ref()
            .is_some_and(|turn| turn.motion.is_running(now))
    }

    /// The slides drawn: the one shown, and the one leaving while its transition plays.
    pub fn slides(&self) -> impl Iterator<Item = usize> {
        let leaving = self.turn.as_ref().map(|turn| turn.from);
        std::iter::once(self.at).chain(leaving)
    }

    /// The slide in `width` by `height`, black around it.
    pub fn draw<H: Host>(
        &self,
        file: &DeckFile,
        width: f32,
        height: f32,
        art: Art,
        now: Instant,
        cx: &Context<H>,
    ) -> AnyElement {
        let scale = file.fit(width, height);
        let layer = |ix: usize| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(slide_draw::slide(file, ix, scale, art, &Plain, false, cx))
        };
        let last = file.deck.slides.len() - 1;
        let shown = layer(self.at.min(last));
        let stage = div().size_full().relative().overflow_hidden().bg(black());
        let turn = self
            .turn
            .as_ref()
            .filter(|turn| turn.motion.is_running(now));
        let Some(turn) = turn else {
            return stage.child(shown).into_any_element();
        };
        let at = turn.motion.value(now);
        let leaving = layer(turn.from.min(last));
        let side = if turn.forward { 1. } else { -1. };
        match turn.play {
            Play::Slide => stage
                .child(leaving.left(px(-side * at * width)))
                .child(shown.left(px(side * (1. - at) * width))),
            // Over the one leaving, so that nothing darkens halfway.
            Play::Fade | Play::Cut => stage.child(leaving).child(shown.opacity(at)),
        }
        .into_any_element()
    }
}

/// A deck being presented.
pub struct Show {
    file: Arc<DeckFile>,
    stage: Stage,
    started: Instant,
    windows: Vec<AnyWindowHandle>,
    /// One window for both views, which `p` changes.
    alone: bool,
    left: bool,
    /// The screen the slide was put on, watched: unplugged, the slide's window goes.
    _screen: Option<Subscription>,
}

pub enum ShowEvent {
    /// Left on this slide.
    Left(usize),
}

impl EventEmitter<ShowEvent> for Show {}

impl Show {
    #[cfg(test)]
    pub fn file(&self) -> &DeckFile {
        &self.file
    }

    #[cfg(test)]
    pub fn at(&self) -> usize {
        self.stage.at
    }

    fn go(&mut self, to: usize, cx: &mut Context<Self>) {
        let to = to.min(self.file.deck.slides.len() - 1);
        if to == self.stage.at {
            return;
        }
        let (now, reduce) = (cx.background_executor().now(), cx.reduce_motion());
        self.stage.go(to, &self.file.deck, now, reduce);
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let at = self.stage.at;
        let to = if forward {
            at + 1
        } else {
            at.saturating_sub(1)
        };
        self.go(to, cx);
    }

    /// The deck changed while it is presented.
    pub fn set_file(&mut self, file: Arc<DeckFile>, cx: &mut Context<Self>) {
        let last = file.deck.slides.len() - 1;
        self.file = file;
        if self.stage.at > last {
            self.stage = Stage::at(last);
        }
        cx.notify();
    }

    /// A window of the show is gone, whatever closed it. The slide's own, its screen unplugged,
    /// leaves the presenter's view going on alone; any other ends the show, so that the slide never
    /// stays over a screen with nothing to leave it by.
    fn closed(&mut self, window: WindowId, presenter: bool, cx: &mut Context<Self>) {
        if self.left {
            return;
        }
        self.windows.retain(|other| other.window_id() != window);
        if presenter || self.windows.is_empty() {
            return self.leave(cx);
        }
        self.alone = true;
        cx.notify();
    }

    /// Ends the show: every window of it closes.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.left, true) {
            return;
        }
        cx.emit(ShowEvent::Left(self.stage.at));
        for window in self.windows.drain(..) {
            // One of them may be the one the key was pressed in, being updated.
            cx.defer(move |cx| {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            });
        }
    }
}

/// Where a window of the show goes.
enum Placed {
    /// Full screen, where the compositor puts it.
    Full,
    /// Over all of this screen.
    Screen(DisplayId, Bounds<Pixels>),
    /// A window as any other.
    Window,
}

/// Presents `file` from the slide `at`: full screen from the window it is asked in, or, with
/// `presenter`, with the presenter's view, on a screen of its own when there are two. None, and why
/// on the standard error, when no window opens.
pub fn start(
    file: Arc<DeckFile>,
    at: usize,
    presenter: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<Show>> {
    let here = window.display(cx).map(|display| display.id());
    let other = cx
        .displays()
        .into_iter()
        .find(|display| here.is_some_and(|here| display.id() != here))
        .filter(|_| presenter)
        .map(|display| (display.id(), display.bounds()));
    let show = cx.new(|_| Show {
        file,
        stage: Stage::at(at),
        started: Instant::now(),
        windows: Vec::new(),
        alone: other.is_none(),
        left: false,
        _screen: None,
    });
    let opened = match other {
        Some((id, bounds)) => {
            let audience = open(&show, false, Placed::Screen(id, bounds), cx)
                .map(|()| watch(&show, id, cx))
                // No layer shell here: the compositor chooses, and the window can be moved.
                .or_else(|_| open(&show, false, Placed::Full, cx));
            audience.and_then(|_| open(&show, true, Placed::Window, cx))
        }
        None => open(&show, presenter, Placed::Full, cx),
    };
    match opened {
        Ok(()) => Some(show),
        Err(error) => {
            eprintln!("rature: the slides cannot be presented: {error}");
            show.update(cx, |show, cx| show.leave(cx));
            None
        }
    }
}

/// Closes the slide's window once its screen is unplugged, were the compositor to keep it.
fn watch(show: &Entity<Show>, screen: DisplayId, cx: &mut App) {
    let Some(slide) = show.read(cx).windows.first().copied() else {
        return;
    };
    let watched = cx.observe_displays(move |event, cx| {
        if event == DisplayEvent::Removed(screen) {
            slide.update(cx, |_, window, _| window.remove_window()).ok();
        }
    });
    show.update(cx, |show, _| show._screen = Some(watched));
}

fn open(show: &Entity<Show>, presenter: bool, placed: Placed, cx: &mut App) -> Result<()> {
    let title = match presenter {
        true => "Presenter — Rature",
        false => "Slides — Rature",
    };
    let titled = Some(TitlebarOptions {
        title: Some(title.into()),
        ..Default::default()
    });
    let windowed = Bounds::centered(None, size(px(1180.), px(760.)), cx);
    let options = match placed {
        Placed::Full => WindowOptions {
            window_bounds: Some(WindowBounds::Fullscreen(windowed)),
            titlebar: titled,
            ..Default::default()
        },
        Placed::Window => WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(windowed)),
            titlebar: titled,
            ..Default::default()
        },
        Placed::Screen(id, bounds) => WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            display_id: Some(id),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "rature-slides".into(),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                // Over the desktop's bars too.
                exclusive_zone: Some(px(-1.)),
                keyboard_interactivity: KeyboardInteractivity::OnDemand,
                ..Default::default()
            }),
            ..Default::default()
        },
    };
    let options = WindowOptions {
        app_id: Some("rature".into()),
        ..options
    };
    let (window, _) = gpui_kit::open_window(options, cx, |window, cx| {
        let screen = cx.new(|cx| Screen::new(show.clone(), presenter, window, cx));
        let show = show.downgrade();
        // Closed by the desktop: the other one goes with it.
        window.on_window_should_close(cx, move |_, cx| {
            show.update(cx, |show, cx| show.leave(cx)).ok();
            true
        });
        screen
    })?;
    show.update(cx, |show, _| show.windows.push(window));
    Ok(())
}

/// A window of the show: the slide, or the presenter's view.
struct Screen {
    show: Entity<Show>,
    presenter: bool,
    drawn: Drawn,
    boards: Boards,
    /// The pointer moved a moment ago: it shows, with the line of keys.
    awake: bool,
    clock: Entity<Clock>,
    focus: FocusHandle,
    _rest: Option<Task<()>>,
    _follows: [Subscription; 2],
}

impl Screen {
    fn new(
        show: Entity<Show>,
        presenter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let started = show.read(cx).started;
        let shown = cx.observe(&show, |this, _, cx| this.follow_deck(cx));
        // The compositor closes a layer surface without asking, its screen unplugged for one.
        let own = window.window_handle().window_id();
        let gone = cx.on_release(move |this, cx| {
            let presenter = this.presenter;
            this.show
                .update(cx, |show, cx| show.closed(own, presenter, cx));
        });
        let mut screen = Self {
            show,
            presenter,
            drawn: Drawn::default(),
            boards: Boards::default(),
            awake: true,
            clock: cx.new(|cx| Clock::new(started, cx)),
            focus,
            _rest: None,
            _follows: [shown, gone],
        };
        screen.follow_deck(cx);
        screen.wake(window, cx);
        screen
    }

    /// The slide or the deck changed.
    fn follow_deck(&mut self, cx: &mut Context<Self>) {
        let file = self.show.read(cx).file.clone();
        file.fill(&mut self.drawn, |this: &mut Self| &mut this.drawn, cx);
        self.boards.follow(&file, cx);
        cx.notify();
    }

    /// Makes the boards of the slides about to be drawn in `width` by `height`, and those of the
    /// slide after them, so that it comes with its canvases' files read.
    fn ready(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        let show = self.show.read(cx);
        let (file, at) = (show.file.clone(), show.stage.at);
        let mut drawn: Vec<usize> = show.stage.slides().collect();
        drawn.push(at + 1);
        let (stage, next) = match self.presenter {
            true => {
                let sizes = Halves::of(&file, width, height);
                (sizes.now, Some(sizes.next))
            }
            false => ((width, height), None),
        };
        let scale = file.fit(stage.0, stage.1);
        for ix in &drawn {
            self.boards.ready(&file, *ix, Spot::Show, scale, cx);
        }
        // The one before stays, to be come back to.
        let kept = |ix: usize| ix + 1 == at || drawn.contains(&ix);
        self.boards.keep(Spot::Show, kept);
        if let Some((width, height)) = next {
            let scale = file.fit(width, height);
            self.boards.ready(&file, at + 1, Spot::Next, scale, cx);
        }
        let next = next.map(|_| at + 1);
        self.boards.keep(Spot::Next, |ix| Some(ix) == next);
    }

    fn art(&self, spot: Spot) -> Art<'_> {
        Art {
            drawn: &self.drawn,
            boards: &self.boards,
            spot,
        }
    }

    /// The pointer moved: it hides once it rests, over a slide.
    fn wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.awake {
            self.awake = true;
            cx.notify();
        }
        let window = window.window_handle();
        self._rest = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let hides = this.update(cx, |this, cx| {
                this.awake = false;
                cx.notify();
                !this.presenter
            });
            if matches!(hides, Ok(true))
                && let Ok(key) = Keystroke::parse(HIDE)
            {
                // GPUI hides the pointer for a key that does something, and in no other way.
                cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx))
                    .ok();
            }
        }));
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.show.update(cx, |show, cx| show.step(forward, cx));
    }

    fn leave(&mut self, _: &Leave, _: &mut Window, cx: &mut Context<Self>) {
        self.show.update(cx, |show, cx| show.leave(cx));
    }

    fn toggle(&mut self, _: &Presenter, _: &mut Window, cx: &mut Context<Self>) {
        if self.show.read(cx).alone {
            self.presenter = !self.presenter;
            cx.notify();
        }
    }

    fn slide_view(&self, width: f32, height: f32, now: Instant, cx: &Context<Self>) -> AnyElement {
        let show = self.show.read(cx);
        let keys = format!(
            "{} / {}  ·  ← → to move  ·  {}Esc to leave",
            show.stage.at + 1,
            show.file.deck.slides.len(),
            if show.alone {
                "p presenter view  ·  "
            } else {
                ""
            }
        );
        div()
            .size_full()
            .relative()
            .child(
                show.stage
                    .draw(&show.file, width, height, self.art(Spot::Show), now, cx),
            )
            .when(self.awake, |d| {
                d.child(
                    div()
                        .id("show-keys")
                        .absolute()
                        .bottom(px(18.))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(rgba(0x1e1e1ed9))
                                .text_size(px(12.))
                                .text_color(rgb(0xbbbbbb))
                                .child(keys),
                        )
                        .test_support(),
                )
            })
            .into_any_element()
    }

    fn presenter_view(
        &self,
        width: f32,
        height: f32,
        now: Instant,
        cx: &Context<Self>,
    ) -> AnyElement {
        let show = self.show.read(cx);
        let (file, at) = (&show.file, show.stage.at);
        let count = file.deck.slides.len();
        let sizes = Halves::of(file, width, height);
        let ((left, now_height), (right, next_height)) = (sizes.now, sizes.next);
        let label = |text: &'static str| {
            div()
                .flex_none()
                .pb(px(6.))
                .text_size(px(12.))
                .text_color(rgb(0x9a9a9a))
                .child(text)
        };
        let frame = |width: f32, height: f32| {
            div()
                .flex_none()
                .relative()
                .w(px(width))
                .h(px(height))
                .overflow_hidden()
                .rounded(px(6.))
                .bg(black())
        };
        let next = match at + 1 < count {
            true => frame(right, next_height).child(Stage::at(at + 1).draw(
                file,
                right,
                next_height,
                self.art(Spot::Next),
                now,
                cx,
            )),
            false => frame(right, next_height)
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0x8a8a8a))
                .child("End of the deck"),
        };
        let notes = file.deck.field(at, Part::Notes);
        let (notes, ink) = match notes.is_empty() {
            true => ("No notes for this slide.".to_string(), rgb(0x8a8a8a)),
            false => (notes, rgb(0xe2e2e2)),
        };
        let hint = match show.alone {
            true => "p shows the slide alone  ·  Esc to leave",
            false => "The slide alone is on the other screen  ·  Esc to leave",
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(18.))
            .px(px(22.))
            .pt(px(18.))
            .pb(px(22.))
            .bg(rgb(0x0d0d0d))
            .text_size(px(13.))
            .text_color(rgb(0x9a9a9a))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(22.))
                    .child(self.clock.clone())
                    .child("elapsed")
                    .child(format!("Slide {} of {count}", at + 1))
                    .child(div().flex_1())
                    .child(hint),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(18.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(left))
                            .flex()
                            .flex_col()
                            .child(label("NOW"))
                            .child(frame(left, now_height).child(show.stage.draw(
                                file,
                                left,
                                now_height,
                                self.art(Spot::Show),
                                now,
                                cx,
                            ))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(label("NEXT"))
                            .child(next)
                            .child(label("NOTES").pt(px(18.)))
                            .child(
                                div()
                                    .id(("notes", at))
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .px(px(16.))
                                    .py(px(14.))
                                    .rounded(px(8.))
                                    .bg(rgb(0x151515))
                                    .border_1()
                                    .border_color(rgb(0x262626))
                                    .text_size(px(21.))
                                    .line_height(px(31.))
                                    .text_color(ink)
                                    .child(notes),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// The rooms of the presenter's view: the slide's, and the next one's.
struct Halves {
    now: (f32, f32),
    next: (f32, f32),
}

impl Halves {
    fn of(file: &DeckFile, width: f32, height: f32) -> Self {
        let (slide_width, slide_height) = file.size();
        let ratio = slide_height / slide_width;
        // Two columns, the slide shown in the wider one.
        let inside = (width - 44. - 18.).max(1.);
        let left = inside * 0.6;
        let right = inside - left;
        Self {
            now: (left, (left * ratio).min(height - 120.).max(1.)),
            next: (right, (right * ratio).min(height * 0.4).max(1.)),
        }
    }
}

impl Host for Screen {
    const STILL: bool = true;

    fn link_clicked(&mut self, _: String) {}

    fn follow(&mut self, _: &str, _: &mut Window, _: &mut Context<Self>) {}

    fn summary_clicked(&mut self, key: &str, cx: &mut Context<Self>) {
        self.drawn.toggle(key);
        cx.notify();
    }

    fn copy(&mut self, _: String, _: &str, _: &mut Context<Self>) {}
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = cx.background_executor().now();
        if self.show.read(cx).stage.is_running(now) {
            window.request_animation_frame();
        }
        let viewport = window.viewport_size();
        let (width, height) = (f32::from(viewport.width), f32::from(viewport.height));
        self.ready(width, height, cx);
        let view = match self.presenter {
            true => self.presenter_view(width, height, now, cx),
            false => self.slide_view(width, height, now, cx),
        };
        let presenter = self.presenter;
        div()
            .id("slide-show")
            .key_context("SlideShow")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &First, _, cx| {
                this.show.update(cx, |show, cx| show.go(0, cx));
            }))
            .on_action(cx.listener(|this, _: &Last, _, cx| {
                this.show.update(cx, |show, cx| show.go(usize::MAX, cx));
            }))
            .on_action(cx.listener(Self::toggle))
            .on_action(cx.listener(Self::leave))
            .on_action(|_: &HidePointer, _, _| {})
            .on_mouse_move(
                cx.listener(|this, _: &MouseMoveEvent, window, cx| this.wake(window, cx)),
            )
            .when(!presenter, |d| {
                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.step(true, cx)))
            })
            .size_full()
            .bg(black())
            .font_family(typography::UI)
            .child(view)
            .test_support()
    }
}

/// The time elapsed, a view of its own: its seconds do not draw the slides again.
struct Clock {
    started: Instant,
    _tick: Task<()>,
}

impl Clock {
    fn new(started: Instant, cx: &mut Context<Self>) -> Self {
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            started,
            _tick: tick,
        }
    }
}

/// `04:09`, or `1:04:09` past an hour.
fn elapsed(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes:02}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

impl Render for Clock {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family(typography::MONO)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(30.))
            .text_color(rgb(0xececec))
            .child(elapsed(self.started.elapsed().as_secs()))
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui_kit's own `test` attribute would come with it.
    use super::{Stage, elapsed, turned};
    use crate::slides::{Deck, Play};
    use std::time::{Duration, Instant};

    const DECK: &str = "---\nmarp: true\ntransition: fade\n---\n\nA\n\n---\n\n<!-- _transition: slide 1s -->\n\nB\n\n---\n\n<!-- _transition: none -->\n\nC\n\n---\n\nD\n";

    #[test]
    fn a_transition_is_the_earlier_slide_s_and_goes_back_the_same_way() {
        let deck = Deck::read(DECK.into());
        assert_eq!(turned(&deck, 0, 1), Some((Play::Fade, 0.5, true)));
        assert_eq!(turned(&deck, 1, 2), Some((Play::Slide, 1., true)));
        assert_eq!(turned(&deck, 2, 1), Some((Play::Slide, 1., false)));
        assert_eq!(turned(&deck, 2, 3), Some((Play::Cut, 0.5, true)));
        assert_eq!(turned(&deck, 2, 2), None);
    }

    #[test]
    fn a_transition_plays_its_time_and_not_at_all_with_less_motion() {
        let deck = Deck::read(DECK.into());
        let start = Instant::now();
        let mut stage = Stage::at(1);
        stage.go(2, &deck, start, false);
        assert_eq!(stage.at, 2);
        assert!(stage.is_running(start + Duration::from_millis(900)));
        assert!(!stage.is_running(start + Duration::from_millis(1100)));
        let mut stage = Stage::at(1);
        stage.go(2, &deck, start, true);
        assert_eq!(stage.at, 2);
        assert!(!stage.is_running(start));
        // Written `none`: the next one is there at once.
        stage.go(3, &deck, start, false);
        assert!(!stage.is_running(start));
    }

    #[test]
    fn the_time_elapsed_is_read_at_a_glance() {
        assert_eq!(elapsed(0), "00:00");
        assert_eq!(elapsed(249), "04:09");
        assert_eq!(elapsed(3849), "1:04:09");
    }
}
