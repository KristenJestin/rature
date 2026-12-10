//! What a page may reach: the files of its own folder, served under a scheme of the embedder's
//! (`rature://page-3/index.html`), never `file://`; nothing from the network; no other page.
//!
//! Each page has a host of its own, which names its folder. A request is answered only with a
//! regular file inside that folder, once its path is resolved (`..` and links included). Every
//! response carries a strict Content-Security-Policy: the page's scripts and styles run inline or
//! from its scheme, nothing else is fetched, framed, submitted or navigated to.

use std::collections::HashMap;
use std::future::{Future, ready};
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use http::{HeaderValue, header};
use servo::protocol_handler::{
    DoneChannel, FetchContext, NetworkError, ProtocolHandler, Request, ResourceFetchTiming,
    Response, ResponseBody,
};

/// Larger than this, a file is not served: a page's own folder holds pages, not videos.
const LARGEST: u64 = 64 * 1024 * 1024;

/// The policy each response carries. `'unsafe-inline'` and `'unsafe-eval'` stay: the pages are
/// self-contained prototypes, their scripts and styles inline. Everything comes from the page's
/// own scheme, `data:` or `blob:`; nothing connects out, nothing is framed or submitted.
pub fn policy(scheme: &str) -> String {
    format!(
        "default-src {scheme}: data: blob: 'unsafe-inline' 'unsafe-eval'; \
         connect-src {scheme}: data: blob:; \
         frame-src 'none'; child-src 'none'; worker-src {scheme}: blob:; \
         object-src 'none'; form-action 'none'; base-uri {scheme}:"
    )
}

/// The folders the pages may read, by host. Shared by the engine, which adds and removes a
/// page's folder, and the scheme's handler, which reads them on Servo's network threads.
#[derive(Clone, Default)]
pub struct Roots(Arc<RwLock<HashMap<String, PathBuf>>>);

impl Roots {
    /// `folder` resolved: a link to it is followed once, here, and nowhere out of it later.
    pub fn insert(&self, host: &str, folder: &Path) -> std::io::Result<()> {
        let folder = folder.canonicalize()?;
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(host.to_owned(), folder);
        Ok(())
    }

    pub fn remove(&self, host: &str) {
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(host);
    }

    fn get(&self, host: &str) -> Option<PathBuf> {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(host)
            .cloned()
    }

    /// The file a request's host and path name, if it is a regular file inside the host's
    /// folder; `None` for anything else.
    pub fn resolve(&self, host: &str, url_path: &str) -> Option<PathBuf> {
        let root = self.get(host)?;
        let decoded = percent_encoding::percent_decode_str(url_path)
            .decode_utf8()
            .ok()?;
        let mut path = root.clone();
        for component in Path::new(decoded.trim_start_matches('/')).components() {
            match component {
                Component::Normal(part) => path.push(part),
                Component::CurDir => {}
                // `..` is never followed, even where it would stay inside.
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        // A link inside the folder that leads out of it is refused too.
        let resolved = path.canonicalize().ok()?;
        if !resolved.starts_with(&root) {
            return None;
        }
        let meta = std::fs::metadata(&resolved).ok()?;
        (meta.is_file() && meta.len() <= LARGEST).then_some(resolved)
    }
}

/// The content type a file is served with, by its extension.
pub fn mime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" | "md" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// The handler of the embedder's scheme: a page's files, read from its folder.
pub struct PageScheme {
    scheme: String,
    roots: Roots,
}

impl PageScheme {
    pub fn new(scheme: &str, roots: Roots) -> Self {
        Self {
            scheme: scheme.to_owned(),
            roots,
        }
    }
}

impl ProtocolHandler for PageScheme {
    fn load<'a>(
        &'a self,
        request: &'a mut Request,
        _done_chan: &mut DoneChannel,
        _context: &FetchContext,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + 'a>> {
        let url = request.current_url();
        let refused = |why: &str| {
            Box::pin(ready(Response::network_error(
                NetworkError::ResourceLoadError(why.into()),
            ))) as Pin<Box<dyn Future<Output = Response> + Send + 'a>>
        };
        if request.method != http::Method::GET && request.method != http::Method::HEAD {
            return refused("only GET and HEAD are served");
        }
        let host = url.host_str().unwrap_or_default().to_owned();
        let resolved = self.roots.resolve(&host, url.path());
        if crate::engine::debug() {
            eprintln!("gpui-servo: {url} -> {resolved:?}");
        }
        let Some(file) = resolved else {
            return refused("not a file of the page's folder");
        };
        let Ok(bytes) = std::fs::read(&file) else {
            return refused("the file could not be read");
        };
        let mut response = Response::new(url, ResourceFetchTiming::new(request.timing_type()));
        let headers = &mut response.headers;
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime(&file)));
        if let Ok(policy) = HeaderValue::from_str(&policy(&self.scheme)) {
            headers.insert(header::CONTENT_SECURITY_POLICY, policy);
        }
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        // The page's origin is opaque (a scheme of our own): its module scripts and `fetch()`s
        // of its own files are cross-origin, and allowed.
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
        *response.body.lock() = ResponseBody::Done(bytes);
        Box::pin(ready(response))
    }

    fn is_fetchable(&self) -> bool {
        true
    }

    // A secure context: the page's `crypto.subtle` and the like work as they would on https.
    fn is_secure(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("gpui-servo-sandbox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("page/assets")).unwrap();
        std::fs::write(folder.join("page/index.html"), "<p>hi</p>").unwrap();
        std::fs::write(folder.join("page/assets/proto.js"), "1").unwrap();
        std::fs::write(folder.join("page/a b.css"), "p{}").unwrap();
        std::fs::write(folder.join("secret.txt"), "no").unwrap();
        folder
    }

    #[test]
    fn only_the_files_of_the_page_folder_are_served() {
        let folder = folder("resolve");
        let roots = Roots::default();
        roots.insert("page-1", &folder.join("page")).unwrap();
        assert!(roots.resolve("page-1", "/index.html").is_some());
        assert!(roots.resolve("page-1", "/assets/proto.js").is_some());
        assert!(roots.resolve("page-1", "/a%20b.css").is_some());
        // Out of the folder, a folder itself, another host, nothing there.
        assert!(roots.resolve("page-1", "/../secret.txt").is_none());
        assert!(roots.resolve("page-1", "/assets/../index.html").is_none());
        assert!(roots.resolve("page-1", "/%2e%2e/secret.txt").is_none());
        assert!(roots.resolve("page-1", "/assets").is_none());
        assert!(roots.resolve("page-2", "/index.html").is_none());
        assert!(roots.resolve("page-1", "/missing.html").is_none());
        // A link inside the folder that leads out of it.
        std::os::unix::fs::symlink(folder.join("secret.txt"), folder.join("page/leak.txt"))
            .unwrap();
        assert!(roots.resolve("page-1", "/leak.txt").is_none());
        roots.remove("page-1");
        assert!(roots.resolve("page-1", "/index.html").is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_policy_allows_only_the_page_scheme() {
        let policy = policy("rature");
        assert!(policy.starts_with("default-src rature: data: blob:"));
        assert!(policy.contains("connect-src rature: data: blob:;"));
        assert!(policy.contains("form-action 'none'"));
        assert!(!policy.contains("http"));
        assert!(!policy.contains("file:"));
    }

    #[test]
    fn a_script_is_served_as_javascript() {
        assert_eq!(
            mime(Path::new("proto.js")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(mime(Path::new("INDEX.HTML")), "text/html; charset=utf-8");
        assert_eq!(mime(Path::new("x")), "application/octet-stream");
    }
}
