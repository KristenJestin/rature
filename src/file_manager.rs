//! The desktop's file manager, opened on a folder, or on the folder of a file with the file
//! selected.
//!
//! A file is shown by `org.freedesktop.FileManager1`, on the session's bus, which alone selects it;
//! on a desktop without it, its folder is opened as any folder is, by `xdg-open`. What is asked
//! goes through a [`Desktop`], another one in the tests: they never open a file manager.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use futures::future::BoxFuture;

use crate::trash::escaped;

/// The name `org.freedesktop.FileManager1` has on the bus, its interface's too.
const FILE_MANAGER: &str = "org.freedesktop.FileManager1";

/// How long a file manager has to answer, one the bus starts for it included.
const ANSWER: Duration = Duration::from_secs(25);

/// Past it, `xdg-open` failing is the file manager it opened that ended, which some wait for.
const OPENED: Duration = Duration::from_secs(10);

/// What is asked of the desktop.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// The folder of the file at this `file://` address, the file selected.
    Select(String),
    /// This folder.
    Folder(PathBuf),
}

/// What answers an [`Ask`]: done, or why not.
pub type Desktop = Arc<dyn Fn(Ask) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

/// The user's desktop; in the tests, one that opens nothing.
pub fn desktop() -> Desktop {
    Arc::new(|ask| {
        Box::pin(async move {
            if cfg!(test) {
                return Err("no desktop in the tests".to_string());
            }
            match ask {
                Ask::Select(address) => select(address).await,
                Ask::Folder(folder) => open_folder(folder).await,
            }
        })
    })
}

/// Opens the file manager on `path`, a folder (`dir`), or a file's folder with the file selected
/// where the desktop can; else says why not. To be run off the main thread.
pub async fn open(path: PathBuf, dir: bool, desktop: Desktop) -> Result<(), String> {
    if let Some(why) = not_openable(&path, dir) {
        return Err(why);
    }
    let folder = if dir {
        path
    } else {
        if desktop(Ask::Select(address(&path))).await.is_ok() {
            return Ok(());
        }
        path.parent().unwrap_or(&path).to_path_buf()
    };
    let opened = desktop(Ask::Folder(folder.clone())).await;
    opened.map_err(|why| format!("{} not opened: {why}", folder.display()))
}

/// Why `path`, a folder (`dir`) or a file, cannot be handed to the desktop, if it cannot.
fn not_openable(path: &Path, dir: bool) -> Option<String> {
    // A link is shown where it is, wherever it leads.
    let found = match dir {
        true => std::fs::metadata(path),
        false => std::fs::symlink_metadata(path),
    };
    match found {
        Ok(meta) if !dir || meta.is_dir() => None,
        Ok(_) => Some(format!("{} is not a folder", path.display())),
        Err(_) => Some(format!("{} is not there", path.display())),
    }
}

/// The `file://` address of `path`.
fn address(path: &Path) -> String {
    format!("file://{}", escaped(path.as_os_str()))
}

/// Has the file manager on the bus show the folder of the file at `address`, the file selected.
async fn select(address: String) -> Result<(), String> {
    let asked = async {
        let bus = zbus::connection::Builder::session()?
            .method_timeout(ANSWER)
            .build()
            .await?;
        bus.call_method(
            Some(FILE_MANAGER),
            "/org/freedesktop/FileManager1",
            Some(FILE_MANAGER),
            "ShowItems",
            // No start-up notification's id: GPUI gives none.
            &(vec![address], ""),
        )
        .await
    };
    match asked.await {
        Ok(_) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// Opens `folder` with `xdg-open`, on a thread of its own: it may last as long as what it opened.
async fn open_folder(folder: PathBuf) -> Result<(), String> {
    let (said, ended) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = said.send(run("xdg-open", &folder, OPENED));
    });
    ended
        .await
        .unwrap_or_else(|_| Err("xdg-open was not run".to_string()))
}

/// Runs `program` on `folder` until it ends: why it failed, unless it lasted `opened`.
fn run(program: &str, folder: &Path, opened: Duration) -> Result<(), String> {
    let started = Instant::now();
    let ended = Command::new(program)
        .arg(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match ended {
        Ok(status) if status.success() || started.elapsed() >= opened => Ok(()),
        Ok(status) => Err(format!("{program} failed ({status})")),
        Err(error) => Err(format!("{program}: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{address, not_openable, run};
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn only_what_is_there_is_handed_to_the_desktop() {
        let root = std::env::temp_dir().join(format!("rature-open-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.md");
        std::fs::write(&file, "# A\n").unwrap();
        assert_eq!(not_openable(&root, true), None);
        assert_eq!(not_openable(&file, false), None);
        assert_eq!(
            not_openable(&file, true),
            Some(format!("{} is not a folder", file.display()))
        );
        let gone = root.join("gone");
        for dir in [true, false] {
            assert_eq!(
                not_openable(&gone, dir),
                Some(format!("{} is not there", gone.display()))
            );
        }
        // A link that leads nowhere is still in its folder, to be shown there.
        let link = root.join("link.md");
        std::os::unix::fs::symlink(&gone, &link).unwrap();
        assert_eq!(not_openable(&link, false), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_address_escapes_the_spaces_the_accents_and_the_signs() {
        assert_eq!(
            address(Path::new("/home/someone/mes notes/été #1 50%.md")),
            "file:///home/someone/mes%20notes/%C3%A9t%C3%A9%20%231%2050%25.md"
        );
    }

    #[test]
    fn a_program_that_opens_nothing_says_why() {
        let (folder, long) = (Path::new("/"), Duration::from_secs(60));
        assert_eq!(run("true", folder, long), Ok(()));
        let failed = run("false", folder, long).unwrap_err();
        assert!(failed.starts_with("false failed"), "{failed}");
        let missing = run("rature-no-such-program", folder, long).unwrap_err();
        assert!(missing.starts_with("rature-no-such-program: "), "{missing}");
        // One that lasted had opened its window: how it ends says nothing.
        assert_eq!(run("false", folder, Duration::ZERO), Ok(()));
    }
}
