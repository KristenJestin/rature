//! When a page's frames are held back: while Servo draws the inline SVGs the page just made or
//! changed. It draws them as images, a few frames after the page's change, with nothing in their
//! place meanwhile: sent as they come, these frames make the icons blink. The last frame stays
//! shown instead, until Servo says that every image of the page is there, never for long.
//! Nothing here knows Servo: [`crate::engine`] tells what happens, and asks what to do.

use std::time::{Duration, Instant};

/// What `page.js` says in the console when an SVG is to be drawn again. A page that says it
/// itself only has its own frames held, for [`LONGEST`].
pub const CHANGED: &str = "gpui-servo: icons changed";

/// The longest the frames are held: icons that are not there by then come when they can.
pub const LONGEST: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Frames {
    /// Each is sent as it comes.
    #[default]
    Sent,
    /// None is sent, until then at the latest.
    Held(Instant),
    /// Held for as long as they may be, the images still not there: sent again, and held no
    /// more until they are, so that a page whose icons never settle keeps moving.
    Overdue,
}

#[derive(Debug, Default)]
pub struct Hold {
    frames: Frames,
    /// Servo is to be asked for the images.
    to_ask: bool,
    /// It was, and did not answer yet.
    asked: bool,
    /// The page changed its SVGs again since: the answer to come may not be about them.
    again: bool,
    /// When the page changed its SVGs, until Servo answers for them.
    since: Option<Instant>,
}

impl Hold {
    /// The page changed its SVGs.
    pub fn changed(&mut self, now: Instant) {
        self.since.get_or_insert(now);
        if self.asked {
            self.again = true;
        } else {
            self.to_ask = true;
        }
        if self.frames == Frames::Sent {
            self.frames = Frames::Held(now + LONGEST);
        }
    }

    /// Whether Servo is to be asked now to say when the images are there: once per question.
    pub fn ask(&mut self) -> bool {
        let ask = std::mem::take(&mut self.to_ask);
        self.asked |= ask;
        ask
    }

    /// Servo's answer: the images it was asked for are in the frame it just drew. When the page
    /// changed them, unless it did again since and another answer is to come.
    pub fn settled(&mut self) -> Option<Instant> {
        self.asked = false;
        if std::mem::take(&mut self.again) {
            self.to_ask = true;
            None
        } else {
            self.frames = Frames::Sent;
            self.since.take()
        }
    }

    /// Whether a frame that comes now is held back.
    pub fn holds(&self) -> bool {
        matches!(self.frames, Frames::Held(_))
    }

    /// When the frames held are to be sent whatever happens.
    pub fn until(&self) -> Option<Instant> {
        match self.frames {
            Frames::Held(until) => Some(until),
            _ => None,
        }
    }

    /// Whether the frames were held for too long, which ends here: the last one is to be sent.
    pub fn expired(&mut self, now: Instant) -> bool {
        let expired = self.until().is_some_and(|until| until <= now);
        if expired {
            self.frames = Frames::Overdue;
        }
        expired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_held_from_a_change_until_its_images_are_there() {
        let now = Instant::now();
        let mut hold = Hold::default();
        assert!(!hold.holds());
        assert!(!hold.ask());
        hold.changed(now);
        assert!(hold.holds());
        assert!(hold.ask());
        assert!(!hold.ask(), "asked once");
        assert_eq!(hold.settled(), Some(now));
        assert!(!hold.holds());
        assert_eq!(hold.until(), None);
    }

    #[test]
    fn a_change_made_meanwhile_is_waited_for_too_and_no_longer() {
        let now = Instant::now();
        let mut hold = Hold::default();
        hold.changed(now);
        assert!(hold.ask());
        hold.changed(now + LONGEST / 2);
        assert!(!hold.ask(), "an answer is still to come");
        assert_eq!(hold.settled(), None);
        assert!(hold.holds());
        assert!(hold.ask());
        assert_eq!(hold.until(), Some(now + LONGEST));
        assert_eq!(hold.settled(), Some(now));
        assert!(!hold.holds());
    }

    #[test]
    fn icons_that_never_settle_hold_the_page_once() {
        let now = Instant::now();
        let mut hold = Hold::default();
        hold.changed(now);
        assert!(hold.ask());
        assert!(!hold.expired(now + LONGEST / 2));
        assert!(hold.expired(now + LONGEST));
        assert!(!hold.holds());
        assert!(!hold.expired(now + LONGEST * 2), "said once");
        hold.changed(now + LONGEST);
        assert!(!hold.holds(), "not held again before they settle");
        hold.settled();
        assert!(hold.ask());
        hold.settled();
        hold.changed(now + LONGEST * 3);
        assert!(hold.holds());
    }

    #[test]
    fn the_page_script_says_the_same_words() {
        assert!(include_str!("page.js").contains(&format!("\"{CHANGED}\"")));
    }
}
