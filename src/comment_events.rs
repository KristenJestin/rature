//! What Rature announces of the comments to whoever listens on the user's session (`bugle`), as
//! `app.rature`: comments sent, resolved or opened again from the window, and what `rature comment`
//! did, each under a name of its own, so that a program hears the user apart from the others and
//! from itself.
//!
//! An event says where to look, never what was written: neither the text of a comment nor its words
//! are in it. Nobody listening, no bus, or one that does not answer changes nothing.
//!
//! [`announce`] may take a quarter of a second: never on the main thread. The window's own
//! functions ([`sent`], [`resolved`], [`reopened`]) return at once, and may be called there.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::comments::Sent;
use crate::state;

/// Who announces.
const SOURCE: &str = "app.rature";
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub name: &'static str,
    pub data: Value,
}

/// Announces `event`, and waits until the bus has it, a quarter of a second at most. What goes
/// wrong is no matter: the comments are kept, and `rature comment list --since` gives them.
pub fn announce(event: Event) {
    let emit = || bugle::emit(SOURCE, event.name, &event.data);
    #[cfg(test)]
    test_bus::announce(emit);
    #[cfg(not(test))]
    let _ = emit();
}

/// The event `name` on `file`, in the folder `folder`, or in its own: both absolute, links
/// followed. `said` is what it says besides.
fn event(name: &'static str, file: &Path, folder: Option<&Path>, said: Value) -> Event {
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let file = real(file);
    let folder = match folder {
        Some(folder) => real(folder),
        None => file.parent().unwrap_or(&file).to_path_buf(),
    };
    let mut data = Map::new();
    data.insert("file".into(), file.to_string_lossy().into());
    data.insert("folder".into(), folder.to_string_lossy().into());
    if let Value::Object(said) = said {
        data.extend(said);
    }
    Event {
        name,
        data: Value::Object(data),
    }
}

/// How many bytes `value` takes in an event.
fn written(value: &Value) -> usize {
    value.to_string().len()
}

/// One event for all of `sent`, none when it is empty. Past what an event holds, `comments` is cut
/// and `cut` says so; `count` is always all of them.
fn sent_event(file: &Path, folder: Option<&Path>, sent: &[Sent]) -> Option<Event> {
    if sent.is_empty() {
        return None;
    }
    let said = json!({ "count": sent.len(), "comments": [] });
    let mut event = event("CommentsSent", file, folder, said);
    let taken = written(&event.data) + r#","cut":true"#.len();
    let mut left = bugle::MAX_DATA.saturating_sub(taken);
    let mut comments = Vec::new();
    for Sent { thread, message } in sent {
        let comment = json!({ "thread": thread, "message": message });
        // With its comma.
        let size = written(&comment) + 1;
        if size > left {
            break;
        }
        left -= size;
        comments.push(comment);
    }
    let cut = comments.len() < sent.len();
    event.data["comments"] = comments.into();
    if cut {
        event.data["cut"] = true.into();
    }
    Some(event)
}

fn turned_event(file: &Path, folder: Option<&Path>, thread: &str, resolved: bool) -> Event {
    let name = match resolved {
        true => "CommentResolved",
        false => "CommentReopened",
    };
    event(name, file, folder, json!({ "thread": thread }))
}

/// Announces what `event` gives, if it gives one, off the main thread: on the one that writes the
/// state, which is waited for before Rature ends.
fn later(
    file: &Path,
    folder: Option<&Path>,
    event: impl FnOnce(&Path, Option<&Path>) -> Option<Event> + Send + 'static,
) {
    let (file, folder) = (file.to_path_buf(), folder.map(PathBuf::from));
    state::later(move || {
        if let Some(event) = event(&file, folder.as_deref()) {
            announce(event);
        }
    });
}

// The window's three: these `allow` go with #304, which calls them.

/// The user sent `sent` from the window, in one go: what `comments::Store::send` gave. `folder` is
/// the folder open in the window, if one is.
#[allow(dead_code)]
pub fn sent(file: &Path, folder: Option<&Path>, sent: Vec<Sent>) {
    later(file, folder, move |file, folder| {
        sent_event(file, folder, &sent)
    });
}

/// The user resolved `thread` from the window.
#[allow(dead_code)]
pub fn resolved(file: &Path, folder: Option<&Path>, thread: &str) {
    let thread = thread.to_owned();
    later(file, folder, move |file, folder| {
        Some(turned_event(file, folder, &thread, true))
    });
}

/// The user opened `thread` again from the window.
#[allow(dead_code)]
pub fn reopened(file: &Path, folder: Option<&Path>, thread: &str) {
    let thread = thread.to_owned();
    later(file, folder, move |file, folder| {
        Some(turned_event(file, folder, &thread, false))
    });
}

/// `rature comment add` made a thread, signed `name`.
pub fn added(file: &Path, made: &Sent, name: &str) -> Event {
    let said = json!({ "thread": made.thread, "message": made.message, "as": name });
    event("CommentAdded", file, None, said)
}

/// `rature comment reply` answered in a thread.
pub fn answered(file: &Path, answer: &Sent, name: &str) -> Event {
    let said = json!({ "thread": answer.thread, "message": answer.message, "as": name });
    event("CommentAnswered", file, None, said)
}

/// `rature comment resolve` resolved `thread`, or `reopen` opened it again.
pub fn turned_by(file: &Path, thread: &str, resolved: bool, name: &str) -> Event {
    let event_name = match resolved {
        true => "CommentResolvedBy",
        false => "CommentReopenedBy",
    };
    event(
        event_name,
        file,
        None,
        json!({ "thread": thread, "as": name }),
    )
}

/// Every event, for the tests that look for them.
#[cfg(test)]
pub const NAMES: [&str; 7] = [
    "CommentsSent",
    "CommentResolved",
    "CommentReopened",
    "CommentAdded",
    "CommentAnswered",
    "CommentResolvedBy",
    "CommentReopenedBy",
];

/// A session bus of the test's own, as much of one as `bugle::emit` asks for: it says hello,
/// answers each call, and gives the events it is sent. The bus is told by the environment, so what
/// announces is this test binary started again.
///
/// `emit` gives up after a quarter of a second, which a loaded machine may let pass before this bus
/// has its turn. What is announced on it is then announced again, and what was given up is not
/// heard: each event is heard once for each time it was announced, however slow the machine.
#[cfg(test)]
pub mod test_bus {
    use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use serde_json::Value;

    use super::NAMES;

    /// Set in the processes the tests start on a bus of their own: a test never announces on the
    /// user's.
    const TEST_BUS: &str = "RATURE_TEST_BUS";
    /// Its value when that bus is a [`Bus`], which always answers in the end.
    const ANSWERS: &str = "answers";
    /// What [`Bus::heard`] sends, which no client of a bus does.
    const LAST: &[u8] = b"last\n";

    /// What `announce` does in a test: nothing, but in a process started on a test's own bus.
    pub fn announce(emit: impl Fn() -> Option<bugle::Error>) {
        let Some(bus) = std::env::var_os(TEST_BUS) else {
            return;
        };
        let mut error = emit();
        // A minute at most: bugle asks nothing of a bus for five seconds once it was late.
        for _ in 0..60 {
            if bus != ANSWERS || !matches!(error, Some(bugle::Error::TimedOut)) {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
            error = emit();
        }
    }

    type Heard = (String, Value);

    pub struct Bus {
        socket: PathBuf,
        /// The events of each client, once it left.
        events: Receiver<Vec<Heard>>,
    }

    impl Bus {
        /// Listens in `folder`.
        pub fn start(folder: &Path) -> Self {
            let socket = folder.join("bus");
            let listener = UnixListener::bind(&socket).unwrap();
            let (say, events) = channel();
            std::thread::spawn(move || {
                for client in listener.incoming().map_while(Result::ok) {
                    let mut events = Vec::new();
                    let left = serve(client, &mut events).unwrap_err();
                    // One that gave up left before its answer, or without reading it, which is an
                    // error of another kind (`ConnectionReset`, `BrokenPipe`).
                    if left.kind() != io::ErrorKind::UnexpectedEof {
                        events.clear();
                    }
                    if say.send(events).is_err() {
                        break;
                    }
                }
            });
            Self { socket, events }
        }

        /// This test binary, to run its test `test` alone, on this bus.
        pub fn again(&self, test: &str) -> Command {
            let mut command = again(test, &self.address());
            command.env(TEST_BUS, ANSWERS);
            command
        }

        pub fn address(&self) -> String {
            address(&self.socket)
        }

        /// The events heard since the last look, of the processes that ended.
        pub fn heard(&self) -> Vec<Heard> {
            // The clients are served one after the other: once this one is, which says one thing
            // no other does, all those before it are.
            let mut last = UnixStream::connect(&self.socket).unwrap();
            last.write_all(LAST).unwrap();
            drop(last);
            let mut heard = Vec::new();
            loop {
                let events = self.events.recv().unwrap();
                if events.first().is_some_and(|(name, _)| name.is_empty()) {
                    return heard;
                }
                heard.extend(events);
            }
        }
    }

    pub fn address(socket: &Path) -> String {
        format!("unix:path={}", socket.display())
    }

    /// Waits until what the state's thread was asked for is done, however long `announce` takes.
    pub fn flush() {
        for _ in 0..12 {
            crate::state::flush();
        }
    }

    /// This test binary, to run its test `test` alone, its session bus being at `address`.
    pub fn again(test: &str, address: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([test, "--exact", "--test-threads=1", "--nocapture"])
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env(TEST_BUS, "1");
        command
    }

    /// Serves `client` until it leaves, the error being how it did; what it sends goes to `events`.
    fn serve(client: UnixStream, events: &mut Vec<Heard>) -> io::Result<()> {
        const SIGNAL: u8 = 4;
        let mut answers = client.try_clone()?;
        let mut asked = BufReader::new(client);
        for answer in ["DATA\r\n", "OK 0123456789abcdef\r\n", ""] {
            let mut line = Vec::new();
            asked.read_until(b'\n', &mut line)?;
            if line == LAST {
                events.push((String::new(), Value::Null));
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            answers.write_all(answer.as_bytes())?;
        }
        loop {
            let mut start = [0u8; 16];
            asked.read_exact(&mut start)?;
            assert_eq!(start[0], b'l', "little endian");
            let number = |at: usize| {
                u32::from_le_bytes([start[at], start[at + 1], start[at + 2], start[at + 3]])
            };
            let mut fields = vec![0; (number(12) as usize).next_multiple_of(8)];
            asked.read_exact(&mut fields)?;
            let mut body = vec![0; number(4) as usize];
            asked.read_exact(&mut body)?;
            if start[1] == SIGNAL {
                // A string ends with a zero in it.
                let holds = |text: &str| {
                    let text = [text.as_bytes(), &[0]].concat();
                    fields.windows(text.len()).any(|part| part == text)
                };
                assert!(holds("app.rature") && holds("/app/rature"));
                let name = NAMES.iter().find(|name| holds(name)).unwrap();
                // Its one string: its length, its text, a zero.
                let data = serde_json::from_slice(&body[4..body.len() - 1]).unwrap();
                events.push((name.to_string(), data));
            } else {
                // "A return, to that call": nothing else, which is all that is waited for.
                let mut answer = vec![b'l', 2, 1, 1];
                for number in [0, 1, 8] {
                    answer.extend(u32::to_le_bytes(number));
                }
                answer.extend([5, 1, b'u', 0]);
                answer.extend(&start[8..12]);
                answers.write_all(&answer)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_bus::{self, Bus};
    use super::*;

    fn many(count: usize) -> Vec<Sent> {
        let id = |n: usize| format!("{n:016x}");
        (0..count)
            .map(|n| Sent {
                thread: id(n),
                message: id(n + count),
            })
            .collect()
    }

    #[test]
    fn comments_sent_together_are_one_event_cut_when_they_do_not_fit() {
        let file = Path::new("/nowhere/notes/a.md");
        assert_eq!(sent_event(file, None, &[]), None);
        let four = sent_event(file, Some(Path::new("/nowhere")), &many(4)).unwrap();
        assert_eq!(four.name, "CommentsSent");
        assert_eq!(
            four.data,
            json!({
                "file": "/nowhere/notes/a.md",
                "folder": "/nowhere",
                "count": 4,
                "comments": [
                    {"thread": "0000000000000000", "message": "0000000000000004"},
                    {"thread": "0000000000000001", "message": "0000000000000005"},
                    {"thread": "0000000000000002", "message": "0000000000000006"},
                    {"thread": "0000000000000003", "message": "0000000000000007"},
                ],
            })
        );
        // The most that fits whole, and one more.
        let all = |count: usize| sent_event(file, None, &many(count)).unwrap().data;
        let most = (1..1000).rfind(|&count| all(count).get("cut").is_none());
        let most = most.unwrap();
        assert!(most > 200, "{most}");
        assert!(written(&all(most)) <= bugle::MAX_DATA);
        for count in [most + 1, 5000] {
            let cut = all(count);
            assert!(written(&cut) <= bugle::MAX_DATA);
            assert_eq!(cut["count"], count);
            assert_eq!(cut["cut"], true);
            let kept = cut["comments"].as_array().unwrap();
            assert!(kept.len() >= most - 1 && kept.len() < count);
            // The first ones, in order.
            assert_eq!(kept[0]["thread"], "0000000000000000");
        }
    }

    #[test]
    fn a_file_and_its_folder_are_told_links_followed() {
        let folder = std::env::temp_dir().join(format!("rature-events-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("notes")).unwrap();
        let folder = fs::canonicalize(folder).unwrap();
        let (note, link) = (folder.join("notes/a.md"), folder.join("link.md"));
        fs::write(&note, "# A\n").unwrap();
        std::os::unix::fs::symlink(&note, &link).unwrap();
        let alone = turned_event(&link, None, "t", true).data;
        let notes = folder.join("notes");
        assert_eq!(alone["file"], note.to_str().unwrap());
        assert_eq!(alone["folder"], notes.to_str().unwrap());
        let open = turned_event(&link, Some(&notes.join("..")), "t", true).data;
        assert_eq!(open["folder"], folder.to_str().unwrap());
        fs::remove_dir_all(folder).unwrap();
    }

    /// Set in the process the test below starts.
    const WINDOW: &str = "RATURE_TEST_EVENTS_WINDOW";

    /// The window's functions, on a bus of the test's own.
    #[test]
    fn the_window_announces_what_the_user_does() {
        let file = Path::new("/nowhere/notes/a.md");
        if std::env::var_os(WINDOW).is_some() {
            let folder = Some(Path::new("/nowhere"));
            sent(file, folder, many(4));
            sent(file, folder, Vec::new());
            resolved(file, folder, "t");
            reopened(file, None, "t");
            test_bus::flush();
            return;
        }
        let folder = std::env::temp_dir().join(format!("rature-window-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let bus = Bus::start(&folder);
        let test = "comment_events::tests::the_window_announces_what_the_user_does";
        let window = bus.again(test).env(WINDOW, "1").status();
        assert!(window.unwrap().success());
        let heard = bus.heard();
        let names: Vec<&str> = heard.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["CommentsSent", "CommentResolved", "CommentReopened"]
        );
        assert_eq!(heard[0].1["count"], 4);
        let place = json!({"file": file, "folder": "/nowhere", "thread": "t"});
        assert_eq!(heard[1].1, place);
        assert_eq!(heard[2].1["folder"], "/nowhere/notes");
        fs::remove_dir_all(folder).unwrap();
    }
}
