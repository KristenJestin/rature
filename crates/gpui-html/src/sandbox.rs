//! What a page may load: files inside its own folder and `data:` URLs, nothing from the network,
//! nothing written anywhere.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_vibey_script::{FetchError, ScriptFetcher};
use url::Url;

/// Larger than this, a file is not handed to the page.
const LARGEST: u64 = 32 * 1024 * 1024;

/// Why a URL was not loaded.
#[derive(Debug)]
pub enum Refused {
    /// Not `file:` nor `data:`: there is no network.
    Network(String),
    /// A file outside the page's folder, through `..` or a link.
    Outside(PathBuf),
    Missing(PathBuf),
    Unreadable(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(url) => write!(f, "no network: {url} was not loaded"),
            Self::Outside(path) => write!(f, "{} is outside the page's folder", path.display()),
            Self::Missing(path) => write!(f, "{} does not exist", path.display()),
            Self::Unreadable(why) => f.write_str(why),
        }
    }
}

/// The folder a page may read from. Its path is resolved once, links included, so that a link
/// inside it pointing out of it is caught.
#[derive(Debug)]
pub struct Sandbox {
    root: PathBuf,
    /// Each file handed to the page, as its real path: what to watch.
    read: Mutex<BTreeSet<PathBuf>>,
}

impl Sandbox {
    pub fn new(root: &Path) -> io::Result<Self> {
        Ok(Self {
            root: root.canonicalize()?,
            read: Mutex::new(BTreeSet::new()),
        })
    }

    /// The real paths of the files handed to the page so far, missing ones included.
    pub fn files_read(&self) -> Vec<PathBuf> {
        let read = self.read.lock().unwrap_or_else(|e| e.into_inner());
        read.iter().cloned().collect()
    }

    fn note(&self, path: &Path) {
        let mut read = self.read.lock().unwrap_or_else(|e| e.into_inner());
        if !read.contains(path) {
            read.insert(path.to_path_buf());
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The bytes `url` stands for, if the page may have them.
    pub fn read(&self, url: &Url) -> Result<Vec<u8>, Refused> {
        match url.scheme() {
            "data" => {
                let data = data_url::DataUrl::process(url.as_str())
                    .map_err(|e| Refused::Unreadable(format!("bad data URL: {e:?}")))?;
                let (bytes, _) = data
                    .decode_to_vec()
                    .map_err(|e| Refused::Unreadable(format!("bad data URL: {e:?}")))?;
                Ok(bytes)
            }
            "file" => {
                let path = url
                    .to_file_path()
                    .map_err(|_| Refused::Unreadable(format!("bad file URL: {url}")))?;
                let real = match path.canonicalize() {
                    Ok(real) => real,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        // Watched too: the page changes once it is made.
                        if path.starts_with(&self.root) {
                            self.note(&path);
                        }
                        return Err(Refused::Missing(path));
                    }
                    Err(e) => return Err(Refused::Unreadable(e.to_string())),
                };
                if !real.starts_with(&self.root) {
                    return Err(Refused::Outside(path));
                }
                let meta =
                    std::fs::metadata(&real).map_err(|e| Refused::Unreadable(e.to_string()))?;
                if !meta.is_file() {
                    return Err(Refused::Unreadable(format!(
                        "{} is not a regular file",
                        path.display()
                    )));
                }
                if meta.len() > LARGEST {
                    return Err(Refused::Unreadable(format!(
                        "{} is too large",
                        path.display()
                    )));
                }
                self.note(&real);
                std::fs::read(&real).map_err(|e| Refused::Unreadable(e.to_string()))
            }
            _ => Err(Refused::Network(url.to_string())),
        }
    }
}

/// How scripts are loaded: `<script src>`, `import` and `fetch()`.
pub struct PageScripts(pub Arc<Sandbox>);

impl ScriptFetcher for PageScripts {
    fn fetch(&self, url: &Url) -> Result<String, FetchError> {
        let bytes = self.0.read(url).map_err(|refused| match refused {
            // A missing file is a 404 to `fetch()`, as a server would say.
            Refused::Missing(_) => FetchError::Io(io::Error::from(io::ErrorKind::NotFound)),
            Refused::Network(_) | Refused::Outside(_) => FetchError::Forbidden(url.clone()),
            Refused::Unreadable(why) => FetchError::InvalidData(why),
        })?;
        String::from_utf8(bytes).map_err(|_| FetchError::InvalidData(format!("{url} is not UTF-8")))
    }
}

/// How the document loads the rest: style sheets, images, fonts. Each file is read on a thread of
/// its own, never on the thread that draws.
pub struct PageResources(pub Arc<Sandbox>);

impl NetProvider for PageResources {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let sandbox = Arc::clone(&self.0);
        let url = request.url;
        let spawned = std::thread::Builder::new()
            .name("gpui-html-read".into())
            .spawn(move || match sandbox.read(&url) {
                Ok(bytes) => handler.bytes(url.to_string(), Bytes::from(bytes)),
                Err(refused) => handler.error(url.to_string(), refused.to_string()),
            });
        // Without a thread the request is dropped: the page shows without it.
        drop(spawned);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("gpui-html-sandbox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("page")).unwrap();
        folder
    }

    #[test]
    fn a_page_reads_its_own_folder_and_nothing_else() {
        let folder = folder("reads");
        let page = folder.join("page");
        std::fs::write(page.join("a.js"), "1").unwrap();
        std::fs::write(folder.join("secret.txt"), "no").unwrap();
        std::os::unix::fs::symlink(folder.join("secret.txt"), page.join("link.txt")).unwrap();
        let sandbox = Sandbox::new(&page).unwrap();
        let url = |p: &Path| Url::from_file_path(p).unwrap();

        assert_eq!(sandbox.read(&url(&page.join("a.js"))).unwrap(), b"1");
        assert!(matches!(
            sandbox.read(&url(&folder.join("secret.txt"))),
            Err(Refused::Outside(_))
        ));
        assert!(matches!(
            sandbox.read(&Url::parse(&format!("{}/../secret.txt", url(&page))).unwrap()),
            Err(Refused::Outside(_))
        ));
        assert!(matches!(
            sandbox.read(&url(&page.join("link.txt"))),
            Err(Refused::Outside(_))
        ));
        assert!(matches!(
            sandbox.read(&url(&page.join("none.js"))),
            Err(Refused::Missing(_))
        ));
        assert!(matches!(
            sandbox.read(&Url::parse("https://example.com/a.js").unwrap()),
            Err(Refused::Network(_))
        ));
        assert_eq!(
            sandbox
                .read(&Url::parse("data:text/plain,hello").unwrap())
                .unwrap(),
            b"hello"
        );
        std::fs::remove_dir_all(folder).unwrap();
    }
}
