//! An HTML page, with its JavaScript, shown in a GPUI element.
//!
//! [Blitz](https://github.com/DioxusLabs/blitz) parses the page, styles it (Stylo), lays it out
//! (Taffy, Parley) and paints it; its `blitz-vibey-script` runs the page's scripts on Boa. The
//! page is painted into a scene on the main thread, rasterised by vello_cpu on a thread of its
//! own, and shown as an image; the element's pointer, wheel and key events go to the page.
//!
//! The page reads the files of its own folder and `data:` URLs, nothing from the network, and
//! writes nothing: `localStorage` lasts as long as the page. A loop that never ends is stopped
//! after [`page::LOOP_LIMIT`] turns.
//!
//! [`Page`] is the page without a window; [`HtmlView`] shows it.

pub mod damage;
pub mod input;
pub mod page;
pub mod sandbox;
mod view;

pub use page::{Kept, Page, PageSize};
pub use view::{FrameCost, HtmlEvent, HtmlView};
