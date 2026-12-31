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
pub const SOURCE: &str = "app.rature";

/// An event as `rature events --json` describes it.
pub struct Described {
    pub name: &'static str,
    /// When it happens, in one sentence.
    pub when: &'static str,
    /// What each field of its data is, by the field's name.
    pub data: Value,
    /// Its data as it could be, whole, each value of the type it always has.
    pub example: Value,
}

/// Every event Rature announces: one that is not here is not announced ([`announce`]), and the
/// tests hold what is announced to its example, field by field.
pub fn events() -> [Described; 7] {
    let file = "the note's path, absolute, links followed";
    let open = "the folder open in the window, else the note's own, absolute, links followed";
    let own = "the note's own folder, absolute, links followed";
    let thread = "the thread's id";
    let name = "the name it is signed with, a label and not a proof";
    let turned = |name, when| Described {
        name,
        when,
        data: json!({ "file": file, "folder": open, "thread": thread }),
        example: json!({
            "file": "/home/robin/garden/notes/plan.md",
            "folder": "/home/robin/garden",
            "thread": "6f0c2a91d4e83b57",
        }),
    };
    let signed = |event, when, message: &str| Described {
        name: event,
        when,
        data: json!({
            "file": file,
            "folder": own,
            "thread": thread,
            "message": message,
            "as": name,
        }),
        example: json!({
            "file": "/home/robin/garden/notes/plan.md",
            "folder": "/home/robin/garden/notes",
            "thread": "6f0c2a91d4e83b57",
            "message": "b81d5e07c3f2964a",
            "as": "Robin",
        }),
    };
    let turned_by = |event, when| Described {
        name: event,
        when,
        data: json!({ "file": file, "folder": own, "thread": thread, "as": name }),
        example: json!({
            "file": "/home/robin/garden/notes/plan.md",
            "folder": "/home/robin/garden/notes",
            "thread": "6f0c2a91d4e83b57",
            "as": "Robin",
        }),
    };
    [
        Described {
            name: "CommentsSent",
            when: "The user sent one or more comments or answers from the window, in one go.",
            data: json!({
                "file": file,
                "folder": open,
                "count": "how many were sent, those cut from comments included",
                "comments": "those sent, in order, each {thread, message}: the thread's id, the message's id",
                "cut": "whether comments leaves some out, as an event holds 16 KiB at most",
            }),
            example: json!({
                "file": "/home/robin/garden/notes/plan.md",
                "folder": "/home/robin/garden",
                "count": 2,
                "comments": [
                    { "thread": "6f0c2a91d4e83b57", "message": "b81d5e07c3f2964a" },
                    { "thread": "02e7d95b1ac8f364", "message": "9a46f1c08d3be275" },
                ],
                "cut": false,
            }),
        },
        turned(
            "CommentResolved",
            "The user resolved a thread from the window.",
        ),
        turned(
            "CommentReopened",
            "The user opened a resolved thread again from the window.",
        ),
        signed(
            "CommentAdded",
            "A thread was made with `rature comment add`.",
            "the id of the thread's first message",
        ),
        signed(
            "CommentAnswered",
            "A thread was answered with `rature comment reply`.",
            "the answer's id",
        ),
        turned_by(
            "CommentResolvedBy",
            "A thread was resolved with `rature comment resolve`.",
        ),
        turned_by(
            "CommentReopenedBy",
            "A resolved thread was opened again with `rature comment reopen`.",
        ),
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub name: &'static str,
    pub data: Value,
}

/// Announces `event`, and waits until the bus has it, a quarter of a second at most. What goes
/// wrong is no matter: the comments are kept, and `rature comment list --since` gives them.
///
/// The only place that calls `bugle`. An event that is not one of [`events`] goes no further.
pub fn announce(event: Event) {
    if !events().iter().any(|listed| listed.name == event.name) {
        return;
    }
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
/// and `cut` is true; `count` is always all of them.
fn sent_event(file: &Path, folder: Option<&Path>, sent: &[Sent]) -> Option<Event> {
    if sent.is_empty() {
        return None;
    }
    // `false` takes more room than `true`.
    let said = json!({ "count": sent.len(), "comments": [], "cut": false });
    let mut event = event("CommentsSent", file, folder, said);
    let mut left = bugle::MAX_DATA.saturating_sub(written(&event.data));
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
    event.data["cut"] = (comments.len() < sent.len()).into();
    event.data["comments"] = comments.into();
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

/// The user sent `sent` from the window, in one go: what `comments::Store::send` gave. `folder` is
/// the folder open in the window, if one is.
pub fn sent(file: &Path, folder: Option<&Path>, sent: Vec<Sent>) {
    later(file, folder, move |file, folder| {
        sent_event(file, folder, &sent)
    });
}

/// The user resolved `thread` from the window.
pub fn resolved(file: &Path, folder: Option<&Path>, thread: &str) {
    let thread = thread.to_owned();
    later(file, folder, move |file, folder| {
        Some(turned_event(file, folder, &thread, true))
    });
}

/// The user opened `thread` again from the window.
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

/// Whether the event `name` is one of `listed`, its `data` having the fields of its example and
/// no other, each of the same type, inside lists too; else what is wrong.
#[cfg(test)]
pub fn as_listed(listed: &[Described], name: &str, data: &Value) -> Result<(), String> {
    fn same(at: &str, example: &Value, value: &Value) -> Result<(), String> {
        match (example, value) {
            (Value::Object(example), Value::Object(value)) => {
                if let Some(key) = example.keys().find(|&key| !value.contains_key(key)) {
                    return Err(format!("{at}.{key} is missing"));
                }
                value.iter().try_for_each(|(key, value)| {
                    let example = example.get(key);
                    let example = example.ok_or_else(|| format!("{at}.{key} is not listed"))?;
                    same(&format!("{at}.{key}"), example, value)
                })
            }
            (Value::Array(example), Value::Array(value)) => {
                let example = example.first();
                let example = example.ok_or_else(|| format!("{at} has an empty example"))?;
                let at = format!("{at}[]");
                value.iter().try_for_each(|value| same(&at, example, value))
            }
            (Value::String(_), Value::String(_)) | (Value::Bool(_), Value::Bool(_)) => Ok(()),
            (Value::Number(example), Value::Number(value))
                if example.is_u64() == value.is_u64() =>
            {
                Ok(())
            }
            _ => Err(format!("{at} is {value}, of another type than {example}")),
        }
    }
    let event = listed.iter().find(|event| event.name == name);
    let event = event.ok_or_else(|| format!("{name} is not listed"))?;
    same(name, &event.example, data)
}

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

    use super::as_listed;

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

        /// The events heard since the last look, of the processes that ended, each as it is listed.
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
                for (name, data) in &events {
                    as_listed(&super::events(), name, data).unwrap();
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
                let names = super::events().map(|event| event.name);
                let name = names.iter().find(|name| holds(name)).unwrap();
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
                "cut": false,
            })
        );
        // The most that fits whole, and one more.
        let all = |count: usize| sent_event(file, None, &many(count)).unwrap().data;
        let most = (1..1000).rfind(|&count| all(count)["cut"] == false);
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
        // Whatever room the path leaves for the last one.
        for longer in 0..80 {
            let file = format!("/nowhere/{}.md", "a".repeat(longer));
            for count in most - 3..=most + 1 {
                let event = sent_event(Path::new(&file), None, &many(count)).unwrap();
                assert!(written(&event.data) <= bugle::MAX_DATA, "{longer} {count}");
                let kept = event.data["comments"].as_array().unwrap().len();
                assert_eq!(event.data["cut"], kept < count, "{longer} {count}");
            }
        }
    }

    #[test]
    fn the_list_holds_the_seven_events_each_described_whole() {
        let listed = events();
        assert_eq!(
            listed.each_ref().map(|event| event.name),
            [
                "CommentsSent",
                "CommentResolved",
                "CommentReopened",
                "CommentAdded",
                "CommentAnswered",
                "CommentResolvedBy",
                "CommentReopenedBy",
            ]
        );
        for event in &listed {
            let name = event.name;
            assert!(event.when.len() > 10 && event.when.ends_with('.'), "{name}");
            let fields = event.data.as_object().unwrap();
            let example = event.example.as_object().unwrap();
            assert!(fields.keys().eq(example.keys()), "{name}");
            for (field, what) in fields {
                assert!(!what.as_str().unwrap().is_empty(), "{name}.{field}");
            }
            for field in ["file", "folder"] {
                assert!(example.contains_key(field), "{name}.{field}");
            }
            // Each item of its lists is as the first.
            assert_eq!(as_listed(&listed, name, &event.example), Ok(()));
            assert!(written(&event.example) <= bugle::MAX_DATA);
        }
    }

    /// Each event, by the functions that make the window's and the command line's.
    #[test]
    fn every_event_announced_is_as_the_list_describes_it() {
        let file = Path::new("/nowhere/notes/a.md");
        let folder = Some(Path::new("/nowhere"));
        let one = &many(1)[0];
        let (whole, cut) = (many(3), many(5000));
        let whole = sent_event(file, folder, &whole).unwrap();
        let cut = sent_event(file, folder, &cut).unwrap();
        assert_eq!(
            (&whole.data["cut"], &cut.data["cut"]),
            (&json!(false), &json!(true))
        );
        assert!(!cut.data["comments"].as_array().unwrap().is_empty());
        let made = [
            whole,
            turned_event(file, folder, "t", true),
            turned_event(file, folder, "t", false),
            added(file, one, "Robin"),
            answered(file, one, "Robin"),
            turned_by(file, "t", true, "Robin"),
            turned_by(file, "t", false, "Robin"),
        ];
        let listed = events();
        assert_eq!(
            made.each_ref().map(|event| event.name),
            listed.each_ref().map(|event| event.name)
        );
        for event in made.iter().chain([&cut]) {
            assert_eq!(as_listed(&listed, event.name, &event.data), Ok(()));
        }
    }

    #[test]
    fn an_event_that_is_not_as_listed_is_told() {
        let listed = [Described {
            name: "PlantWatered",
            when: "A plant was watered.",
            data: json!({}),
            example: json!({ "bed": "north", "litres": 2, "plants": [{ "id": "a" }], "dry": false }),
        }];
        let check = |name: &str, data: Value| as_listed(&listed, name, &data);
        let right = json!({
            "bed": "south", "litres": 5, "plants": [{ "id": "b" }, { "id": "c" }], "dry": true,
        });
        assert_eq!(check("PlantWatered", right.clone()), Ok(()));
        let with = |field: &str, value: Value| {
            let mut data = right.clone();
            data[field] = value;
            data
        };
        let mut missing = right.clone();
        missing.as_object_mut().unwrap().remove("dry");
        for (name, data, why) in [
            ("PlantPicked", right.clone(), "PlantPicked is not listed"),
            ("PlantWatered", missing, "dry is missing"),
            ("PlantWatered", with("rain", json!(1)), "rain is not listed"),
            ("PlantWatered", with("litres", json!("5")), "another type"),
            ("PlantWatered", with("litres", json!(5.5)), "another type"),
            ("PlantWatered", with("dry", Value::Null), "another type"),
            (
                "PlantWatered",
                with("plants", json!([{ "id": "b" }, {}])),
                "plants[].id is missing",
            ),
            (
                "PlantWatered",
                with("plants", json!([{ "id": "b", "row": 1 }])),
                "plants[].row is not listed",
            ),
            (
                "PlantWatered",
                with("plants", json!([{ "id": 1 }])),
                "another type",
            ),
        ] {
            let said = check(name, data).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
    }

    #[test]
    fn bugle_is_called_in_one_place_and_stays_at_its_version() {
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        // Not written whole: this file is read too.
        let (call, import) = (concat!("bugle::", "emit("), concat!("use ", "bugle"));
        let mut calls = Vec::new();
        for entry in fs::read_dir(sources).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = fs::read_to_string(&path).unwrap();
            assert!(!text.contains(import), "{name} calls it by another name");
            calls.extend(text.matches(call).map(|_| name.clone()));
        }
        assert_eq!(calls, ["comment_events.rs"]);
        let manifest: toml::Table = include_str!("../Cargo.toml").parse().unwrap();
        assert_eq!(
            manifest["dependencies"]["bugle"]["tag"].as_str(),
            Some("v0.1.0")
        );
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
