//! A web page rendered by Servo, shown and driven inside a GPUI window.
//!
//! - [`engine`]: Servo on a thread of its own, each page drawn offscreen and read back as frames.
//!   It knows nothing of GPUI.
//! - [`sandbox`]: what a page may reach: its own folder's files under a host of its own that
//!   never resolves, nothing from the network, no navigation away.
//! - [`view`]: [`HtmlView`], a GPUI view of a page: its frames drawn, the mouse, the wheel, the
//!   keys and the input method sent to it.

pub mod engine;
mod hold;
mod keys;
pub mod sandbox;
pub mod view;

pub use engine::{Engine, Frame, Page, PageEvent, exit_now, shutdown};
pub use view::{HtmlView, HtmlViewEvent};

/// The crates the views are made with, for an embedder that has no direct dependency on them.
pub use gpui;
pub use servo;
