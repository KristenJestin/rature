//! The authors' pictures (`comments::Store::keep_picture`), read once for all the windows, off the
//! main thread, and checked as a page's images are: GPUI is given their bytes, never their path.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{App, Global, Image};

use crate::canvas_files;
use crate::comments::Store;

/// The pictures by the name they are kept under: none for one being read, or that cannot be, which
/// is not tried again.
#[derive(Default)]
struct Pictures(HashMap<String, Option<Arc<Image>>>);

impl Global for Pictures {}

/// The picture kept as `name`: none while it is being read, the windows drawn again once it is, and
/// none when it cannot be.
pub fn get(name: &str, cx: &mut App) -> Option<Arc<Image>> {
    let known = cx.try_global::<Pictures>();
    if let Some(picture) = known.and_then(|pictures| pictures.0.get(name)) {
        return picture.clone();
    }
    let path = Store::open().picture(name)?;
    let name = name.to_string();
    cx.default_global::<Pictures>().0.insert(name.clone(), None);
    let reading = cx
        .background_executor()
        .spawn(async move { canvas_files::checked(&path) });
    cx.spawn(async move |cx| {
        if let Ok((image, ..)) = reading.await {
            cx.update(|cx| {
                let pictures = cx.default_global::<Pictures>();
                pictures.0.insert(name, Some(Arc::new(image)));
                cx.refresh_windows();
            });
        }
    })
    .detach();
    None
}
