//! An animated gif or webp played on a canvas's board, in an image card or in a Markdown card,
//! from the frames decoded and bounded as a page's are ([`crate::animation`]). Each one is a view
//! of its own ([`Animation`]): its next frame notifies that view alone, which gpui-fast builds
//! again while it draws the views around it, the board's included, again from the last frame.
//! It is drawn again only when its frame changes, never at each frame the screen could show.
//!
//! It plays only while it lies on the board, in sight, at least [`SMALLEST`] pixels a side there,
//! and with motion on ([`plays`]); otherwise it shows its first frame and asks for none, and its
//! view goes with its card out of sight, the window then told to let go of its frames.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::canvas_view::Area;
use crate::timing;

/// The fewest pixels, on screen, an animation has across and down to play: smaller, its frames
/// are not seen changing, and each would still have the window drawn again.
pub const SMALLEST: f32 = 24.;

/// The longest the next frame is waited for at once: a frame said to last days is looked at
/// again, rather than a timer set that far.
const LONGEST: Duration = Duration::from_secs(60);

/// Where an animation is shown: in the card of index `card`, the `nth` time its frames, of id
/// `frames`, are met in it (a note may show the same image twice).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub card: usize,
    pub frames: usize,
    pub nth: usize,
}

/// An animation a card shows, and whether it plays.
pub struct Playable {
    pub key: Key,
    pub frames: Arc<RenderImage>,
    /// It fills the box it is put in (an image card's, its aspect already kept); otherwise it is
    /// as wide as its frames, no wider than what holds it, as a page's image is.
    pub fill: bool,
    pub plays: bool,
}

/// Whether an animation lying at `within` on a board `board` wide and high, its frames drawn
/// `size` there, plays: in sight, large enough to be seen, and with `motion`.
pub fn plays(within: Area, size: (f32, f32), board: (f32, f32), motion: bool) -> bool {
    let (width, height) = size;
    let in_sight = within.x < board.0
        && within.x + within.width > 0.
        && within.y < board.1
        && within.y + within.height > 0.;
    // Not finite, a size or a place compares false: never played.
    motion && in_sight && width >= SMALLEST && height >= SMALLEST
}

/// How long each frame of `frames` is shown.
pub fn delays(frames: &RenderImage) -> Vec<Duration> {
    (0..frames.frame_count())
        .map(|frame| Duration::from(frames.delay(frame)))
        .collect()
}

/// The frame shown at `now` of an animation of `delays` playing since `since`, round and round,
/// and how long it stays: none when it does not play, or has nothing to play (a frame or less,
/// or no time at all), which shows its first frame and asks for no other.
pub fn shown(
    delays: &[Duration],
    since: Option<Instant>,
    now: Instant,
) -> (usize, Option<Duration>) {
    let Some(since) = since else {
        return (0, None);
    };
    let total = delays
        .iter()
        .try_fold(Duration::ZERO, |all, delay| all.checked_add(*delay));
    let total = match total {
        Some(total) if delays.len() > 1 && !total.is_zero() => total.as_nanos(),
        _ => return (0, None),
    };
    let mut into = now.saturating_duration_since(since).as_nanos() % total;
    for (frame, delay) in delays.iter().enumerate() {
        let delay = delay.as_nanos();
        if into < delay {
            let left = u64::try_from(delay - into).unwrap_or(u64::MAX);
            return (frame, Some(Duration::from_nanos(left)));
        }
        into -= delay;
    }
    (0, None)
}

/// An animation drawn on the board: its frames, and since when it plays, while it does.
pub struct Animation {
    frames: Arc<RenderImage>,
    delays: Vec<Duration>,
    fill: bool,
    since: Option<Instant>,
    /// The frame after the one shown, asked for; dropped, it is not.
    next: Option<Task<()>>,
}

impl Animation {
    fn new(frames: Arc<RenderImage>, fill: bool, since: Option<Instant>) -> Self {
        Self {
            delays: delays(&frames),
            frames,
            fill,
            since,
            next: None,
        }
    }

    /// Plays it from `now`, or stops it, its next frame no longer asked for: whether it changed,
    /// and is to be drawn again.
    fn play(&mut self, plays: bool, now: Instant) -> bool {
        match (plays, self.since) {
            (true, None) => {
                self.since = Some(now);
                true
            }
            (false, Some(_)) => {
                self.since = None;
                self.next = None;
                true
            }
            _ => false,
        }
    }
}

impl Render for Animation {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = timing::on().then(Instant::now);
        let now = cx.background_executor().now();
        // Turned off while it played: its first frame, at once.
        let since = self.since.filter(|_| !cx.reduce_motion());
        let (frame, stays) = shown(&self.delays, since, now);
        // The next frame notifies this view alone; one asked for before is dropped.
        self.next = stays.map(|stays| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(stays.min(LONGEST)).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
        });
        let frames = self.frames.clone();
        let count = frames.frame_count();
        let size = frames.size(0);
        let (width, height) = (
            (size.width.0 as f32).max(1.),
            (size.height.0 as f32).max(1.),
        );
        let painted = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                window
                    .paint_image(bounds, bounds, Corners::default(), frames, frame, false)
                    .ok();
                if let Some(started) = started {
                    eprintln!(
                        "rature: canvas animation frame: {} of {count}, {:.0} by {:.0} on screen: built and painted in {:.2} ms",
                        frame + 1,
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height),
                        started.elapsed().as_secs_f64() * 1000.,
                    );
                }
            },
        );
        if self.fill {
            painted.size_full()
        } else {
            // As wide as the room the card gives it, which follows the zoom.
            painted.w_full().aspect_ratio(width / height)
        }
    }
}

/// An animation's view, as the board last asked for it: its frames, and whether it plays.
struct Played {
    view: Entity<Animation>,
    frames: Arc<RenderImage>,
    plays: bool,
}

/// The animations the board shows, a view each, by where they are; and while a card is drawn,
/// which it is, and how many times it met each animation so far.
///
/// The board never reads, changes nor makes a view while it draws: gpui-fast would count the
/// view as something the board read, and build the whole board again at each of its frames.
/// What the board asks of them is done right after the frame it drew.
#[derive(Default)]
pub struct Players {
    views: HashMap<Key, Played>,
    card: Cell<Option<usize>>,
    met: RefCell<HashMap<usize, usize>>,
    /// Frames no view shows any more: the window lets go of them at its next frame.
    retired: Vec<Arc<RenderImage>>,
}

impl Players {
    /// The animations `wanted` now, as the board `cx` draws them: each played or stopped as it
    /// says, right after this frame; a view made then for each new one, its first frame drawn
    /// meanwhile, and the board drawn again with it; the views of the others dropped, their next
    /// frames with them. `of` finds these players in the board.
    pub fn show<V: 'static>(
        &mut self,
        wanted: Vec<Playable>,
        window: &Window,
        cx: &mut Context<V>,
        of: fn(&mut V) -> &mut Players,
    ) {
        let mut kept = HashMap::with_capacity(wanted.len());
        let mut new = Vec::new();
        for wanted in wanted {
            let Some(mut played) = self.views.remove(&wanted.key) else {
                new.push(wanted);
                continue;
            };
            if played.plays != wanted.plays {
                played.plays = wanted.plays;
                let (view, plays) = (played.view.downgrade(), wanted.plays);
                window.on_next_frame(move |_, cx| {
                    let now = cx.background_executor().now();
                    view.update(cx, |view, cx| {
                        if view.play(plays, now) {
                            cx.notify();
                        }
                    })
                    .ok();
                });
            }
            kept.insert(wanted.key, played);
        }
        let still: HashSet<usize> = (kept.keys().chain(new.iter().map(|wanted| &wanted.key)))
            .map(|key| key.frames)
            .collect();
        let mut gone = HashSet::new();
        for (key, played) in std::mem::replace(&mut self.views, kept) {
            if !still.contains(&key.frames) && gone.insert(key.frames) {
                self.retired.push(played.frames);
            }
        }
        if new.is_empty() {
            return;
        }
        let board = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            board
                .update(cx, |board, cx| {
                    let now = cx.background_executor().now();
                    let views = &mut of(board).views;
                    for wanted in new {
                        if views.contains_key(&wanted.key) {
                            continue;
                        }
                        let (frames, fill, plays) = (wanted.frames, wanted.fill, wanted.plays);
                        let since = plays.then_some(now);
                        let view = cx.new(|_| Animation::new(frames.clone(), fill, since));
                        views.insert(
                            wanted.key,
                            Played {
                                view,
                                frames,
                                plays,
                            },
                        );
                    }
                    cx.notify();
                })
                .ok();
        });
    }

    /// Has `window` let go of the frames no view shows any more: GPUI keeps each frame it drew.
    pub fn let_go(&mut self, window: &mut Window) {
        for frames in self.retired.drain(..) {
            window.drop_image(frames).ok();
        }
    }

    /// Lets go of every animation, and has `window` let go of their frames: the board is let go.
    pub fn clear(&mut self, window: &mut Window) {
        let mut gone = HashSet::new();
        for (key, played) in self.views.drain() {
            if gone.insert(key.frames) {
                self.retired.push(played.frames);
            }
        }
        self.let_go(window);
    }

    /// The view of the animation at `key`, when there is one: its handle only, never read.
    pub fn view(&self, key: Key) -> Option<AnyElement> {
        self.views
            .get(&key)
            .map(|played| played.view.clone().into_any_element())
    }

    /// The card of index `card` is drawn: the animations met until [`Players::leave`] are its.
    pub fn enter(&self, card: usize) {
        self.card.set(Some(card));
        self.met.borrow_mut().clear();
    }

    pub fn leave(&self) {
        self.card.set(None);
    }

    /// The view of `frames` met in the card being drawn, in the order they are met: none outside
    /// a card, or past what the card was found to show, which keeps a view from being drawn in
    /// two places.
    pub fn met(&self, frames: &Arc<RenderImage>) -> Option<AnyElement> {
        let card = self.card.get()?;
        let mut met = self.met.borrow_mut();
        let nth = met.entry(frames.id.0).or_default();
        let key = Key {
            card,
            frames: frames.id.0,
            nth: *nth,
        };
        *nth += 1;
        self.view(key)
    }
}

#[cfg(test)]
mod tests {
    // Not the glob: GPUI's own `test` attribute would come with it.
    use super::{Area, SMALLEST, plays, shown};
    use std::time::{Duration, Instant};

    const BOARD: (f32, f32) = (800., 600.);

    fn at(x: f32, y: f32, width: f32, height: f32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    fn ms(all: &[u64]) -> Vec<Duration> {
        all.iter().copied().map(Duration::from_millis).collect()
    }

    #[test]
    fn an_animation_plays_in_sight_large_enough_and_with_motion_only() {
        let size = (100., 50.);
        assert!(plays(at(10., 10., 100., 50.), size, BOARD, true));
        // A corner in sight is enough.
        assert!(plays(at(-90., -40., 100., 50.), size, BOARD, true));
        assert!(plays(at(790., 590., 100., 50.), size, BOARD, true));
        // Out of sight, on each side, touching the edge included.
        assert!(!plays(at(-100., 10., 100., 50.), size, BOARD, true));
        assert!(!plays(at(800., 10., 100., 50.), size, BOARD, true));
        assert!(!plays(at(10., -50., 100., 50.), size, BOARD, true));
        assert!(!plays(at(10., 600., 100., 50.), size, BOARD, true));
        // Too small to be seen, on either side.
        assert!(plays(
            at(10., 10., 24., 24.),
            (SMALLEST, SMALLEST),
            BOARD,
            true
        ));
        assert!(!plays(at(10., 10., 23., 50.), (23., 50.), BOARD, true));
        assert!(!plays(at(10., 10., 50., 23.), (50., 23.), BOARD, true));
        // Motion off.
        assert!(!plays(at(10., 10., 100., 50.), size, BOARD, false));
        // Nothing that is not a number plays.
        assert!(!plays(at(f32::NAN, 10., 100., 50.), size, BOARD, true));
        assert!(!plays(
            at(10., 10., 100., 50.),
            (f32::NAN, 50.),
            BOARD,
            true
        ));
        // Nor what has a negative size.
        assert!(!plays(at(10., 10., -100., 50.), (-100., 50.), BOARD, true));
    }

    #[test]
    fn each_frame_is_shown_its_delay_round_and_round_and_the_next_asked_for_when_it_ends() {
        let delays = ms(&[100, 200, 300]);
        let since = Instant::now();
        let after = |n: u64| since + Duration::from_millis(n);
        assert_eq!(
            shown(&delays, Some(since), after(0)),
            (0, Some(Duration::from_millis(100)))
        );
        assert_eq!(
            shown(&delays, Some(since), after(99)),
            (0, Some(Duration::from_millis(1)))
        );
        assert_eq!(
            shown(&delays, Some(since), after(100)),
            (1, Some(Duration::from_millis(200)))
        );
        assert_eq!(
            shown(&delays, Some(since), after(450)),
            (2, Some(Duration::from_millis(150)))
        );
        // Round again.
        assert_eq!(
            shown(&delays, Some(since), after(600)),
            (0, Some(Duration::from_millis(100)))
        );
        assert_eq!(
            shown(&delays, Some(since), after(6_000_700)),
            (1, Some(Duration::from_millis(200)))
        );
    }

    #[test]
    fn an_animation_that_does_not_play_shows_its_first_frame_and_asks_for_no_other() {
        let now = Instant::now();
        assert_eq!(shown(&ms(&[100, 200]), None, now), (0, None));
        // Nothing to play: one frame, none, or no time at all.
        assert_eq!(shown(&ms(&[100]), Some(now), now), (0, None));
        assert_eq!(shown(&[], Some(now), now), (0, None));
        assert_eq!(shown(&ms(&[0, 0]), Some(now), now), (0, None));
        // Started after now, as a clock may say: its first frame, waited for whole.
        let later = now + Duration::from_secs(1);
        assert_eq!(
            shown(&ms(&[100, 200]), Some(later), now),
            (0, Some(Duration::from_millis(100)))
        );
    }

    #[test]
    fn frames_said_to_last_for_ages_never_overflow() {
        let now = Instant::now();
        // The longest a webp says (2^24 - 1 ms), a thousand times over.
        let ages = vec![Duration::from_millis((1 << 24) - 1); 1000];
        let (frame, stays) = shown(&ages, Some(now), now + Duration::from_secs(20_000));
        assert_eq!(frame, 1);
        assert!(stays.is_some_and(|stays| stays <= ages[0]));
        // Past what a duration holds in all: nothing plays.
        let endless = vec![Duration::MAX, Duration::MAX];
        assert_eq!(shown(&endless, Some(now), now), (0, None));
    }
}
