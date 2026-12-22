//! An HTML file's page, rendered by Servo (`gpui_servo`, in `crates/gpui-servo`) in place of its
//! source: what the reader does of what the page asks, free of GPUI's elements. The page itself is
//! drawn by `gpui_servo::HtmlView`; the reader makes it, and gives it the theme and the keys.

use std::path::{Path, PathBuf};

use crate::document;

/// The site a page is served under (`https://page-3.rature.invalid/`): its folder, and nothing
/// else.
pub const SITE: &str = "rature";

/// What following a link of the page does. The page itself always stays where it is.
#[derive(Debug, PartialEq, Eq)]
pub enum Leads {
    /// A file of the page's folder, opened in Rature at its anchor, if the link names one.
    File(PathBuf, Option<String>),
    /// An address the browser opens.
    Browser,
    /// Nothing yet: why, said in passing.
    Hint(String),
    /// Nothing, ever: why.
    Refused(String),
}

/// Where a link of the page to `url` leads: `file` is the file of the page's folder it names, if
/// it names one, `own` whether it is under the page's own host, and `ctrl` whether Ctrl was held
/// when it was followed, which a web address needs, as a note's does.
pub fn leads(
    url: &str,
    file: Option<&Path>,
    fragment: Option<&str>,
    own: bool,
    ctrl: bool,
) -> Leads {
    if let Some(file) = file {
        return Leads::File(file.to_path_buf(), fragment.map(document::decode));
    }
    // The page's own host, and yet no file of its folder: not there, or out of it.
    if own {
        return Leads::Refused(format!("Not opened: {url} is no file of the page's folder"));
    }
    match document::target(url) {
        document::Target::Web if ctrl => Leads::Browser,
        document::Target::Web => Leads::Hint(format!("{url}: Ctrl-click opens it in the browser")),
        _ => Leads::Refused(format!(
            "Not opened: {url}. Only http, https and mailto links open from here"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_the_folder_opens_here_at_its_anchor() {
        let file = Path::new("/site/notes.md");
        let url = "https://page-1.rature.invalid/notes.md";
        assert_eq!(
            leads(url, Some(file), None, true, false),
            Leads::File(file.into(), None)
        );
        assert_eq!(
            leads(url, Some(file), Some("l%27eau"), true, true),
            Leads::File(file.into(), Some("l'eau".into()))
        );
    }

    #[test]
    fn a_web_link_opens_in_the_browser_with_ctrl_only() {
        for url in ["https://example.com/seeds", "mailto:someone@example.com"] {
            assert_eq!(leads(url, None, None, false, true), Leads::Browser);
            assert!(matches!(
                leads(url, None, None, false, false),
                Leads::Hint(why) if why.contains("Ctrl-click")
            ));
        }
    }

    #[test]
    fn nothing_else_opens_with_ctrl_or_not() {
        for ctrl in [true, false] {
            for (url, own) in [
                ("https://page-1.rature.invalid/missing.html", true),
                ("file:///etc/hostname", false),
                ("vscode://open", false),
            ] {
                let led = leads(url, None, None, own, ctrl);
                assert!(matches!(led, Leads::Refused(_)), "{url}: {led:?}");
            }
        }
    }
}
