//! One process per user: a second `rature` hands what it asks for to the running one, over a
//! socket in the runtime folder, and exits; the running one opens a window for it
//! (`windows`).
//!
//! The protocol is one message per connection: the path's raw bytes, then a NUL (a path never
//! holds one). A lone NUL asks for a new window; [`NEW`] then a NUL, for a new window on a blank
//! note (a path handed over is absolute: it never starts with that byte). Cards of a canvas to be
//! framed are the canvas's path and its NUL, then [`SHOW`], the cards' ids as a JSON array (which
//! holds no NUL: JSON escapes it), a NUL: a Rature of an earlier build, which reads up to the
//! first NUL, opens the canvas. A message is read whole, up to the end of its connection, since
//! its first NUL may not be its end.

use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The longest message read: a path is far shorter.
const MOST: usize = 64 * 1024;
/// How long a connection may take to say what it asks.
const PATIENCE: Duration = Duration::from_secs(2);
/// What asks for a blank note (`rature --new`).
const NEW: &[u8] = b"\x01new";
/// What asks for cards of a canvas to be framed (`rature FILE --show ID,...`), after the canvas's
/// path and its NUL; its own NUL included.
const SHOW: &[u8] = b"\x02show\0";

/// What another `rature` asks of the running one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// A new window, nothing named (`rature` alone).
    Window,
    /// A file or a folder: the window that shows it, else a new one.
    Open(PathBuf),
    /// A new window on a blank note.
    New,
    /// The cards `ids` of the canvas `path` framed: in the window that shows it, else in a new
    /// one. The ids are known to be the canvas's when they are asked for.
    Show { path: PathBuf, ids: Vec<String> },
}

/// Where the socket is: in the user's runtime folder ([`runtime_folder`]).
pub fn socket() -> PathBuf {
    runtime_folder(
        std::env::var_os("XDG_RUNTIME_DIR"),
        uid(),
        Path::new("/run/user"),
        &std::env::temp_dir(),
    )
    .join("rature.sock")
}

/// The user's runtime folder, where the socket and the canvases' locks are: the one `variable`
/// (`XDG_RUNTIME_DIR`) names; without it, the one the system gives the user
/// (`<user_runs>/<uid>`), when it is a private folder of theirs, so that a Rature started with
/// its environment cleaned (as a program may start `rature canvas`) meets the others there;
/// else a folder of the user's own in `temp`, that no other user can write in.
fn runtime_folder(
    variable: Option<OsString>,
    uid: Option<u32>,
    user_runs: &Path,
    temp: &Path,
) -> PathBuf {
    if let Some(folder) = variable.filter(|f| !f.is_empty()) {
        return PathBuf::from(folder);
    }
    if let Some(uid) = uid {
        // Never made: the system makes it, at the user's first login.
        let system = user_runs.join(uid.to_string());
        if is_private(&system, uid) {
            return system;
        }
        let folder = temp.join(format!("rature-{uid}"));
        if private_folder(&folder, uid) {
            return folder;
        }
        eprintln!(
            "rature: {} is not a private folder: other windows will open beside this one",
            folder.display()
        );
    }
    // No folder to trust: a socket of this process alone, so nobody can take it over.
    let folder = temp.join(format!("rature-{}", std::process::id()));
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&folder);
    folder
}

/// The user this process runs as: the owner of its `/proc` entry.
fn uid() -> Option<u32> {
    std::fs::metadata("/proc/self").ok().map(|m| m.uid())
}

/// Makes `folder` if need be, and says whether it is a real folder of `uid` that only it can use.
fn private_folder(folder: &Path, uid: u32) -> bool {
    let _ = std::fs::DirBuilder::new().mode(0o700).create(folder);
    is_private(folder, uid)
}

/// Whether `folder` is a real folder of `uid` that only it can use.
fn is_private(folder: &Path, uid: u32) -> bool {
    std::fs::symlink_metadata(folder)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
}

/// What a client sends for `ask`.
fn encode(ask: &Ask) -> Vec<u8> {
    let mut message = match ask {
        Ask::Window => Vec::new(),
        Ask::Open(path) => path.as_os_str().as_bytes().to_vec(),
        Ask::New => NEW.to_vec(),
        Ask::Show { path, ids } => {
            let mut message = path.as_os_str().as_bytes().to_vec();
            message.push(0);
            message.extend_from_slice(SHOW);
            message.extend(serde_json::to_vec(ids).expect("a list of strings is JSON"));
            message
        }
    };
    message.push(0);
    message
}

/// What a whole message asks for; `None` when it asks nothing whole.
fn decode(message: &[u8]) -> Option<Ask> {
    let end = message.iter().position(|&b| b == 0)?;
    let (first, rest) = (&message[..end], &message[end + 1..]);
    if !first.is_empty()
        && let Some(rest) = rest.strip_prefix(SHOW)
    {
        let ids = &rest[..rest.iter().position(|&b| b == 0)?];
        let path = PathBuf::from(std::ffi::OsString::from_vec(first.to_vec()));
        // Never sent by a `rature`: the canvas is opened all the same, framed as it was.
        return Some(match serde_json::from_slice(ids) {
            Ok(ids) => Ask::Show { path, ids },
            Err(_) => Ask::Open(path),
        });
    }
    Some(match first {
        [] => Ask::Window,
        bytes if bytes == NEW => Ask::New,
        bytes => Ask::Open(PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec()))),
    })
}

/// Brings the running Rature to the front, with what `ask` says in it. False when none runs.
pub fn hand_over(socket: &Path, ask: &Ask) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(PATIENCE));
    stream.write_all(&encode(ask)).is_ok()
}

/// Reads one message from `stream`, whole once the client is done with the connection (as every
/// `rature`, of any build, is once it has written), giving up after `PATIENCE` or `MOST` bytes.
fn receive(mut stream: UnixStream) -> Option<Ask> {
    let deadline = Instant::now() + PATIENCE;
    let mut message = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        if left.is_zero() {
            return None;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut buffer) {
            Ok(0) => return decode(&message),
            Ok(read) => {
                message.extend_from_slice(&buffer[..read]);
                if message.len() > MOST {
                    return None;
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// Takes the socket: a file left there by a dead instance is removed, a live one's is not.
fn bind(socket: &Path) -> std::io::Result<UnixListener> {
    // Two Rature starting at once take turns, so neither removes the socket the other just made.
    let mut lock = socket.as_os_str().to_owned();
    lock.push(".lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(PathBuf::from(lock))?;
    lock.lock()?;
    match UnixListener::bind(socket) {
        Err(error) if error.kind() == ErrorKind::AddrInUse => {}
        bound => return bound,
    }
    match UnixStream::connect(socket) {
        // Another Rature answers there (it started at the same time as this one).
        Ok(_) => return Err(ErrorKind::AddrInUse.into()),
        Err(error) if error.kind() == ErrorKind::ConnectionRefused => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    // Nobody listens: a dead instance's socket.
    match std::fs::remove_file(socket) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    UnixListener::bind(socket)
}

/// Listens for what other `rature` ask, on a thread of its own.
pub fn serve(socket: &Path, on_ask: impl Fn(Ask) + Send + 'static) -> std::io::Result<()> {
    let listener = bind(socket)?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // A client that says nothing is let go after a while: it cannot hold the others.
            if let Some(asked) = receive(stream) {
                on_ask(asked);
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::sync::mpsc;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("rature-instance-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_second_rature_hands_its_file_to_the_first() {
        let folder = folder("hand");
        let socket = folder.join("rature.sock");
        assert!(!hand_over(&socket, &Ask::Window), "nobody listens yet");
        assert!(!hand_over(&socket, &Ask::New), "nobody listens yet");

        let (tx, rx) = mpsc::channel();
        serve(&socket, move |ask| tx.send(ask).unwrap()).unwrap();
        assert!(hand_over(&socket, &Ask::Open("/notes/a.md".into())));
        assert!(hand_over(&socket, &Ask::Window));
        assert!(hand_over(&socket, &Ask::New));
        let wait = Duration::from_secs(2);
        assert_eq!(
            rx.recv_timeout(wait).unwrap(),
            Ask::Open("/notes/a.md".into())
        );
        assert_eq!(rx.recv_timeout(wait).unwrap(), Ask::Window);
        assert_eq!(rx.recv_timeout(wait).unwrap(), Ask::New);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn cards_to_show_go_to_the_running_rature_with_their_canvas() {
        let folder = folder("show");
        let socket = folder.join("rature.sock");
        let show = Ask::Show {
            path: "/notes/trip.canvas".into(),
            ids: vec!["a1".into(), "day two".into()],
        };
        assert!(!hand_over(&socket, &show), "nobody listens yet");
        let (tx, rx) = mpsc::channel();
        serve(&socket, move |ask| tx.send(ask).unwrap()).unwrap();
        assert!(hand_over(&socket, &show));
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), show);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn cards_to_show_are_the_path_then_their_ids_in_json() {
        let show = |path: &str, ids: &[&str]| Ask::Show {
            path: path.into(),
            ids: ids.iter().map(|id| id.to_string()).collect(),
        };
        assert_eq!(
            encode(&show("/notes/a.canvas", &["x", "y"])),
            b"/notes/a.canvas\0\x02show\0[\"x\",\"y\"]\0"
        );
        // Any id, a NUL or a comma in it, and any path go through whole.
        let odd = show("/notes/two\nlines.canvas", &["a\0b", "c,d", "é", ""]);
        assert_eq!(decode(&encode(&odd)), Some(odd.clone()));
        // Cut short anywhere, it asks for its canvas at most.
        let whole = encode(&odd);
        let canvas = Ask::Open("/notes/two\nlines.canvas".into());
        for end in 0..whole.len() {
            let asked = decode(&whole[..end]);
            assert!(asked.is_none() || asked == Some(canvas.clone()), "{end}");
        }
        // Ids that are not a list of strings: the canvas opens all the same.
        assert_eq!(
            decode(b"/notes/a.canvas\0\x02show\0{}\0"),
            Some(Ask::Open("/notes/a.canvas".into()))
        );
    }

    /// What asks for a window is fixed: a running Rature of another build reads it alike.
    #[test]
    fn a_window_is_asked_for_in_a_few_fixed_bytes() {
        assert_eq!(encode(&Ask::Window), b"\0");
        assert_eq!(encode(&Ask::New), b"\x01new\0");
        assert_eq!(encode(&Ask::Open("/notes/a.md".into())), b"/notes/a.md\0");
        assert_eq!(decode(b"\0"), Some(Ask::Window));
        assert_eq!(decode(b"\x01new\0"), Some(Ask::New));
        // What follows the NUL is not read.
        assert_eq!(decode(b"\0/notes/a.md\0"), Some(Ask::Window));
        assert_eq!(decode(b""), None);
        // Cards to show, read up to their first NUL as a Rature of an earlier build reads: their
        // canvas, which it opens.
        let show = encode(&Ask::Show {
            path: "/notes/a.canvas".into(),
            ids: vec!["x".into()],
        });
        let first = show.iter().position(|&b| b == 0).unwrap();
        assert_eq!(&show[..first], b"/notes/a.canvas");
    }

    #[test]
    fn any_path_goes_through_whole() {
        let odd = [
            PathBuf::from("/notes/two\nlines.md"),
            PathBuf::from(OsStr::from_bytes(b"/notes/caf\xe9.md")),
            PathBuf::from("/notes/a:b.md"),
        ];
        for path in odd {
            let ask = Ask::Open(path);
            assert_eq!(decode(&encode(&ask)), Some(ask));
        }
        assert_eq!(decode(&encode(&Ask::Window)), Some(Ask::Window));
        assert_eq!(decode(&encode(&Ask::New)), Some(Ask::New));
        // A file named as the note's word is a path, not the word.
        let named = Ask::Open("/notes/\x01new".into());
        assert_eq!(decode(&encode(&named)), Some(named));
        assert_eq!(
            decode(b"/notes/half"),
            None,
            "a message cut short asks nothing"
        );
    }

    #[test]
    fn a_silent_client_does_not_hold_the_others() {
        let folder = folder("silent");
        let socket = folder.join("rature.sock");
        let (tx, rx) = mpsc::channel();
        serve(&socket, move |ask| tx.send(ask).unwrap()).unwrap();
        let _silent = UnixStream::connect(&socket).unwrap();
        let path = PathBuf::from(OsStr::from_bytes(b"/notes/\xff\nb.md"));
        assert!(hand_over(&socket, &Ask::Open(path.clone())));
        assert_eq!(
            rx.recv_timeout(PATIENCE * 3).unwrap(),
            Ask::Open(path),
            "heard once the silent one is let go"
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_live_socket_is_kept_and_a_dead_one_replaced() {
        let folder = folder("bind");
        let socket = folder.join("rature.sock");
        // A dead instance's socket: bound, then dropped, the file left behind.
        drop(UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        let live = bind(&socket).expect("a dead socket is taken over");
        assert_eq!(
            bind(&socket).unwrap_err().kind(),
            ErrorKind::AddrInUse,
            "a live one is left alone"
        );
        drop(live);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_private_folder_refuses_one_open_to_others() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = folder("private");
        let uid = uid().unwrap();
        let mine = folder.join("mine");
        assert!(private_folder(&mine, uid));
        let open = folder.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!private_folder(&open, uid));
        let link = folder.join("link");
        std::os::unix::fs::symlink(&mine, &link).unwrap();
        assert!(!private_folder(&link, uid), "a link may lead anywhere");
        assert!(!private_folder(&mine, uid + 1));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Every Rature of a user finds the same folder, with the variable or without it. The
    /// system's folders are stood in for by the test's own: none is read.
    #[test]
    fn the_runtime_folder_is_the_same_without_the_variable() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = folder("runtime");
        let uid = uid().unwrap();
        let (runs, temp) = (folder.join("run-user"), folder.join("tmp"));
        std::fs::create_dir_all(&runs).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        let chosen = |variable: Option<&str>| {
            runtime_folder(variable.map(OsString::from), Some(uid), &runs, &temp)
        };
        assert_eq!(chosen(Some("/elsewhere")), PathBuf::from("/elsewhere"));
        // No folder of the system's: a private one in the temporary folder, the same each time.
        let private = temp.join(format!("rature-{uid}"));
        assert_eq!(chosen(None), private);
        assert_eq!(chosen(Some("")), private);
        assert_eq!(chosen(None), private);
        // The system's, once it is there: the one a session's variable names.
        let system = runs.join(uid.to_string());
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&system)
            .unwrap();
        assert_eq!(chosen(None), system);
        assert_eq!(chosen(Some(system.to_str().unwrap())), system);
        // Open to others, it is not the user's own.
        std::fs::set_permissions(&system, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(chosen(None), private);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
