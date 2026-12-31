//! `rature comment`: the comments on Markdown notes listed, made, answered and resolved from the
//! command line, with no window. It works on `comments` alone, under its lock, as the window does.
//!
//! What it prints on stdout is JSON, and nothing else; an error goes to stderr, ending with its
//! code in brackets (`[not_found]`), and the exit status is not 0.
//!
//! The user's drafts are theirs: they are never shown, nor counted, nor said to be there, and a
//! thread that holds nothing else does not exist here. What is written here is sent at once, and
//! announced (`comment_events`).

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::canvas_cli::{self, Failure};
use crate::comment_events::{self, Event};
use crate::comments::{Author, Comments, Message, Origin, Sent, Store, Thread};
use crate::passage::Reading;
use crate::{config, formats, fsio};

/// The most bytes read of a comment's text, from a file or from stdin.
const LONGEST_TEXT: u64 = 1024 * 1024;
/// The most characters of a name given with `--as`: it is shown on one line, and is in the events.
const LONGEST_NAME: usize = 100;

/// The command that reads a note's comments, as `USAGE` writes it.
pub const LIST: &str = "rature comment list FILE [--open] [--since TIME]";

pub const USAGE: &str = r##"usage: rature comment list FILE [--open] [--since TIME]
       rature comment list --folder FOLDER [--open] [--since TIME]
       rature comment add FILE --quote WORDS [--line N] --text TEXT [--as NAME] [--picture IMAGE]
       rature comment reply THREAD --text TEXT [--as NAME] [--picture IMAGE]
       rature comment resolve THREAD [--as NAME]
       rature comment reopen THREAD [--as NAME]

Takes part in the comments on Markdown notes: threads, each on some words of a note. Rature keeps
them in its own folder; the note is never changed. No window opens. What is written here is sent
at once.
FILE, FOLDER and IMAGE are relative to the current folder, or absolute. THREAD is a thread's id,
as list gives it. What is printed is JSON; an error goes to stderr, ending with its code in
brackets, and the exit status is 1 (2 for a wrong command line).

list FILE
  Prints {"file", "there", "threads"}. "there" is false when the note is no longer there: its
  comments are kept. Each thread is {"id", "words", "line", "open", "messages", "turns"}:
  "words" as they were read when they were commented, "line" the one they start on now, null when
  they are no longer in the note. "messages" are {"id", "author", "origin", "text", "sent"}, in
  the order they were sent; "turns" are {"resolved", "author", "origin", "at"}, each time the
  thread was resolved or opened again. "origin" is "window" or "command-line". What could not be
  read is said in "problems".
  --folder FOLDER  every note under FOLDER that has comments, those no longer there included:
                   {"folder", "files"}, each file as above
  --open           only the threads that are open
  --since TIME     only the threads, whole, with something sent, resolved or opened again after
                   TIME, written as list writes one (2026-10-31T14:05:00Z) or with an offset
                   (2026-10-31T15:05:00+01:00)

add FILE --quote WORDS --text TEXT
  Makes a thread on WORDS, as they are read in the note or as they are written in Markdown. Not
  there, they are refused; there several times, too, with the lines they start on.
  Prints {"file", "thread", "message", "line"}.
  --line N         the ones that start on line N

reply THREAD --text TEXT
  Answers in a thread. Prints {"file", "thread", "message"}.

resolve THREAD, reopen THREAD
  Resolves a thread, or opens it again. Prints {"file", "thread", "open", "changed"}: "changed"
  is false when it was so already.

  --text-file FILE in place of --text: the text is read from FILE, or from stdin when it is -. The
                   line breaks at its end are left out.
  --as NAME        the name shown, 100 characters at most; without it, the user's own. It is a
                   label, not a proof.
  --picture IMAGE  the picture shown, copied by Rature: a png, jpeg, gif, webp or svg

Events are announced on the session's bus, from app.rature, for any program that listens. Each has
"file" and "folder" (absolute, links followed), never the text of a comment nor its words:
  CommentsSent       the user sent comments from the window: "count", "comments", each
                     {"thread", "message"}, and "cut", true when they were too many to fit and
                     "comments" is cut, else false
  CommentResolved, CommentReopened
                     the user did, from the window: "thread"
  CommentAdded, CommentAnswered
                     add and reply did: "thread", "message", "as"
  CommentResolvedBy, CommentReopenedBy
                     resolve and reopen did: "thread", "as"
`rature events --json` describes each, with an example. An event no program was listening for is
gone: list --since gives what it told of.

Examples:
  rature comment list notes/plan.md --open
  rature comment list --folder notes --since 2026-10-31T14:05:00Z
  rature comment add notes/plan.md --quote "three weeks" --text "Two are enough." --as Robin
  rature comment reply 6f0c2a91d4e83b57 --text-file answer.md --as Robin
  rature comment resolve 6f0c2a91d4e83b57 --as Robin

Error codes: usage, invalid, not_found, ambiguous, unreadable, io, busy."##;

/// Runs `rature comment` on the arguments after `comment`; the process's exit code.
pub fn main(args: impl Iterator<Item = OsString>) -> i32 {
    let mut input = io::stdin();
    let mut around = Around {
        store: Store::open(),
        announce: &comment_events::announce,
        input: &mut input,
    };
    execute(args, &mut around)
}

/// What a command works with: the user's own, or a test's.
struct Around<'a> {
    store: Store,
    announce: &'a dyn Fn(Event),
    input: &'a mut dyn Read,
}

fn execute(args: impl Iterator<Item = OsString>, around: &mut Around<'_>) -> i32 {
    match parse(args) {
        Ok(Some(asked)) => canvas_cli::finish("comment", run(asked, around)),
        Ok(None) => {
            println!("{USAGE}");
            0
        }
        Err(error) => {
            eprintln!("rature comment: {error} (see `rature comment --help`) [usage]");
            2
        }
    }
}

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Asked {
    List {
        place: Place,
        filter: Filter,
    },
    Add {
        file: PathBuf,
        quote: String,
        line: Option<usize>,
        text: Text,
        by: Signature,
    },
    Reply {
        thread: String,
        text: Text,
        by: Signature,
    },
    Turn {
        thread: String,
        resolved: bool,
        by: Signature,
    },
}

#[derive(Debug, PartialEq)]
enum Place {
    File(PathBuf),
    Folder(PathBuf),
}

/// Which threads are listed.
#[derive(Debug, Default, PartialEq)]
struct Filter {
    open: bool,
    /// In milliseconds since the epoch.
    since: Option<u64>,
}

/// Where a comment's text comes from.
#[derive(Debug, PartialEq)]
enum Text {
    Given(String),
    File(PathBuf),
    Stdin,
}

/// Who writes, as asked: nothing is the user.
#[derive(Debug, Default, PartialEq)]
struct Signature {
    name: Option<String>,
    picture: Option<PathBuf>,
}

/// The command line after `comment`: `None` for the help; an error says what is wrong with it.
fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Option<Asked>, String> {
    const COMMANDS: &str = "list, add, reply, resolve or reopen";
    let Some(command) = args.next() else {
        return Err(format!("a command is required: {COMMANDS}"));
    };
    let command = match command.to_str() {
        Some("-h" | "--help" | "help") => return Ok(None),
        Some(command @ ("list" | "add" | "reply" | "resolve" | "reopen")) => command.to_owned(),
        _ => {
            return Err(format!(
                "unknown command {}: {COMMANDS}",
                Path::new(&command).display()
            ));
        }
    };
    let mut positional = Vec::new();
    let mut filter = Filter::default();
    let mut folder = None;
    let mut quote = None;
    let mut line = None;
    let mut text = None;
    let mut by = Signature::default();
    let mut options_end = false;
    while let Some(arg) = args.next() {
        let option = arg.to_str();
        if options_end || option.is_none_or(|option| !option.starts_with('-')) {
            positional.push(arg);
            continue;
        }
        let option = option.unwrap_or_default();
        let (name, inline) = match option.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(OsString::from(value))),
            _ => (option, None),
        };
        let mut value = || -> Result<OsString, String> {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        let words = |value: OsString| -> Result<String, String> {
            value
                .into_string()
                .map_err(|_| format!("the value of {name} is not UTF-8 text"))
        };
        match (command.as_str(), name) {
            (_, "--") => options_end = true,
            (_, "-h" | "--help") => return Ok(None),
            ("list", "--open") if inline.is_none() => filter.open = true,
            ("list", "--since") => {
                let asked = words(value()?)?;
                let Some(since) = instant(&asked) else {
                    return Err(format!(
                        "--since takes a time as 2026-10-31T14:05:00Z or 2026-10-31T15:05:00+01:00, not {asked}"
                    ));
                };
                filter.since = Some(since);
            }
            ("list", "--folder") => folder = Some(PathBuf::from(value()?)),
            ("add", "--quote") => quote = Some(words(value()?)?),
            ("add", "--line") => {
                let asked = words(value()?)?;
                line = match asked.parse::<usize>() {
                    Ok(number) if number > 0 => Some(number),
                    _ => return Err(format!("--line takes a line's number, not {asked}")),
                };
            }
            ("add" | "reply", "--text" | "--text-file") if text.is_some() => {
                return Err("give the text once, by --text or by --text-file".into());
            }
            ("add" | "reply", "--text") => text = Some(Text::Given(words(value()?)?)),
            ("add" | "reply", "--text-file") => {
                let file = value()?;
                text = Some(match file == "-" {
                    true => Text::Stdin,
                    false => Text::File(file.into()),
                });
            }
            ("add" | "reply" | "resolve" | "reopen", "--as") => {
                by.name = Some(shown_name(&words(value()?)?)?);
            }
            ("add" | "reply", "--picture") => by.picture = Some(value()?.into()),
            _ => {
                return Err(format!(
                    "unknown option {option} for `rature comment {command}`"
                ));
            }
        }
    }
    let needs = |what: &str| format!("`rature comment {command}` needs {what}");
    let mut positional = positional.into_iter();
    let first = positional.next();
    if let Some(extra) = positional.next() {
        return Err(format!(
            "one argument too many: {}",
            Path::new(&extra).display()
        ));
    }
    if command == "list" {
        let place = match (first, folder) {
            (Some(file), None) => Place::File(file.into()),
            (None, Some(folder)) => Place::Folder(folder),
            (Some(_), Some(_)) => return Err("give a FILE or --folder, not both".into()),
            (None, None) => return Err(needs("a FILE, or --folder FOLDER")),
        };
        return Ok(Some(Asked::List { place, filter }));
    }
    if command == "add" {
        return Ok(Some(Asked::Add {
            file: first.ok_or_else(|| needs("a FILE"))?.into(),
            quote: quote.ok_or_else(|| needs("--quote WORDS, the words to comment"))?,
            line,
            text: text.ok_or_else(|| needs("--text TEXT, or --text-file FILE"))?,
            by,
        }));
    }
    let thread = first
        .and_then(|thread| thread.into_string().ok())
        .ok_or_else(|| needs("a THREAD, an id `rature comment list` gives"))?;
    Ok(Some(match command.as_str() {
        "reply" => Asked::Reply {
            thread,
            text: text.ok_or_else(|| needs("--text TEXT, or --text-file FILE"))?,
            by,
        },
        command => Asked::Turn {
            thread,
            resolved: command == "resolve",
            by,
        },
    }))
}

/// `name` as it can be shown, on one line; an error says why it cannot.
fn shown_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err("--as takes a name, on one line".into());
    }
    if name.chars().count() > LONGEST_NAME {
        return Err(format!(
            "--as takes a name of {LONGEST_NAME} characters at most"
        ));
    }
    Ok(name.to_owned())
}

/// The day `days` after 1970-01-01, as a year, a month and a day of the Gregorian calendar (Howard
/// Hinnant's `civil_from_days`).
fn date_of(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    // From the first of March, so that a leap day ends its year.
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let first = (153 * month + 2) / 5;
    let (month, next) = match month < 10 {
        true => (month + 3, 0),
        false => (month - 9, 1),
    };
    (year + era * 400 + next, month, day - first + 1)
}

/// How many days after 1970-01-01 a date is, the other way round.
fn days_to(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let from_march = (month + 9) % 12;
    let of_year = (153 * from_march + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// `at`, in milliseconds since the epoch, as `list` prints a time and `--since` takes one.
fn time(at: u64) -> String {
    let (seconds, millis) = (at / 1000, at % 1000);
    let (days, second) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = date_of(days as i64);
    let (hour, minute, second) = (second / 3600, second / 60 % 60, second % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// The time `text` says (RFC 3339: a date, a time, and `Z` or an offset), in milliseconds since the
/// epoch.
fn instant(text: &str) -> Option<u64> {
    fn number(digits: &str, count: usize) -> Option<i64> {
        let plain = digits.len() == count && digits.bytes().all(|byte| byte.is_ascii_digit());
        plain.then(|| digits.parse().ok()).flatten()
    }
    let (date, clock) = text.split_once(['T', 't'])?;
    let mut date = date.splitn(3, '-');
    let (year, month, day) = (date.next()?, date.next()?, date.next()?);
    let (year, month, day) = (number(year, 4)?, number(month, 2)?, number(day, 2)?);
    let days = days_to(year, month, day);
    // The 31st of a month that has 30 days is a day of the next one.
    if !(1..=12).contains(&month) || date_of(days) != (year, month, day) {
        return None;
    }
    let (clock, zone) = clock.split_at(clock.find(['Z', 'z', '+', '-'])?);
    let offset = match zone {
        "Z" | "z" => 0,
        _ => {
            let (hours, minutes) = zone[1..].split_once(':')?;
            let minutes = number(hours, 2)? * 60 + number(minutes, 2)?;
            if zone.starts_with('-') {
                -minutes
            } else {
                minutes
            }
        }
    };
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    let mut clock = clock.splitn(3, ':');
    let (hour, minute, second) = (clock.next()?, clock.next()?, clock.next()?);
    let (hour, minute, second) = (number(hour, 2)?, number(minute, 2)?, number(second, 2)?);
    number(fraction, fraction.len())?;
    let millis = number(format!("{fraction:0<3}").get(..3)?, 3)?;
    if fraction.is_empty() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let seconds = days * 86_400 + hour * 3600 + (minute - offset) * 60 + second;
    // Before the epoch, everything is after it.
    Some(u64::try_from(seconds * 1000 + millis).unwrap_or(0))
}

fn run(asked: Asked, around: &mut Around<'_>) -> Result<Value, Failure> {
    match asked {
        Asked::List { place, filter } => match place {
            Place::File(file) => list(&around.store, &file, &filter),
            Place::Folder(folder) => list_folder(&around.store, &folder, &filter),
        },
        Asked::Add {
            file,
            quote,
            line,
            text,
            by,
        } => {
            let note = fs::canonicalize(&file).map_err(|e| Failure::io_doing(&file, "read", &e))?;
            is_note(&file, &note)?;
            let text = text.read(around.input)?;
            let source = source_of(&note).map_err(|e| Failure::io_doing(&file, "read", &e))?;
            let reading = Reading::of(&source);
            let (line, place) = chosen(&source, &file, reading.places(&source, &quote), line)?;
            let passage = reading.passage(place).ok_or_else(|| not_there(&file))?;
            let by = author(&around.store, by)?;
            let name = by.name.clone();
            let made = around.store.comment(&note, passage, by, &text, false);
            let made = made.map_err(|error| failed(&error))?;
            (around.announce)(comment_events::added(&note, &made, &name));
            Ok(json!({
                "file": note.to_string_lossy(),
                "thread": made.thread,
                "message": made.message,
                "line": line,
            }))
        }
        Asked::Reply { thread, text, by } => {
            let text = text.read(around.input)?;
            let note = note_of(&around.store, &thread)?;
            let by = author(&around.store, by)?;
            let name = by.name.clone();
            let message = around.store.answer(&note, &thread, by, &text, false);
            let message = message.map_err(|error| failed(&error))?;
            let answer = Sent { thread, message };
            (around.announce)(comment_events::answered(&note, &answer, &name));
            Ok(json!({
                "file": note.to_string_lossy(),
                "thread": answer.thread,
                "message": answer.message,
            }))
        }
        Asked::Turn {
            thread,
            resolved,
            by,
        } => {
            let note = note_of(&around.store, &thread)?;
            let by = author(&around.store, by)?;
            let name = by.name.clone();
            let changed = around.store.resolve(&note, &thread, resolved, by);
            let changed = changed.map_err(|error| failed(&error))?;
            if changed {
                let event = comment_events::turned_by(&note, &thread, resolved, &name);
                (around.announce)(event);
            }
            Ok(json!({
                "file": note.to_string_lossy(),
                "thread": thread,
                "open": !resolved,
                "changed": changed,
            }))
        }
    }
}

/// Who writes from the command line when it does not say: the user, by the name and the picture of
/// their settings, as in the window. Without a name there, or with a config that does not read, the
/// computer's account's: its full name, else its login, else `$USER`, else "You".
fn user() -> (String, Option<String>) {
    config::load().unwrap_or_default().signature()
}

/// What `args`, after `comment`, do to the comments of `store`, announced to no one.
#[cfg(test)]
pub fn run_in(store: Store, args: &[&str]) -> Value {
    let asked = parse(args.iter().map(OsString::from)).unwrap().unwrap();
    let mut around = Around {
        store,
        announce: &|_| {},
        input: &mut io::empty(),
    };
    run(asked, &mut around).unwrap()
}

/// Who signs what is written, their picture copied; one that cannot be is refused with why.
fn author(store: &Store, by: Signature) -> Result<Author, Failure> {
    let picture = match &by.picture {
        None => None,
        Some(path) => Some(store.keep_picture(path).map_err(|error| {
            if error.kind() == io::ErrorKind::TimedOut {
                return failed(&error);
            }
            Failure::invalid(format!(
                "The picture {} is refused: {error}. Nothing was written.",
                path.display()
            ))
        })?),
    };
    let (name, picture) = match by.name {
        Some(name) => (name, picture),
        None => {
            let (name, own) = user();
            (name, picture.or(own))
        }
    };
    Ok(Author {
        name,
        picture,
        origin: Origin::CommandLine,
    })
}

impl Text {
    /// The text itself, stdin being `input`; an empty one is refused.
    fn read(self, input: &mut dyn Read) -> Result<String, Failure> {
        let (bytes, from) = match self {
            Self::Given(text) => return written(text),
            Self::File(path) => {
                let bytes = fsio::read_regular(&path, LONGEST_TEXT);
                let bytes = bytes.map_err(|e| Failure::io_doing(&path, "read", &e))?;
                (bytes, path.display().to_string())
            }
            Self::Stdin => {
                let mut bytes = Vec::new();
                let read = input.take(LONGEST_TEXT + 1).read_to_end(&mut bytes);
                read.map_err(|e| Failure::new("io", format!("stdin cannot be read: {e}.")))?;
                if bytes.len() as u64 > LONGEST_TEXT {
                    return Err(Failure::invalid(format!(
                        "The text on stdin is too large: {LONGEST_TEXT} bytes at most."
                    )));
                }
                (bytes, "stdin".into())
            }
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| Failure::invalid(format!("The text of {from} is not UTF-8.")))?;
        written(text.trim_end_matches(['\n', '\r']).to_owned())
    }
}

fn written(text: String) -> Result<String, Failure> {
    match text.trim().is_empty() {
        true => Err(Failure::invalid(
            "The text is empty: nothing was written.".into(),
        )),
        false => Ok(text),
    }
}

/// Refuses `real`, which `asked` leads to, when it is no Markdown note by its name.
fn is_note(asked: &Path, real: &Path) -> Result<(), Failure> {
    match formats::is_markdown(real) {
        true => Ok(()),
        false => Err(Failure::invalid(format!(
            "FILE must be a Markdown note, and {} is not: only notes have comments.",
            asked.display()
        ))),
    }
}

/// The text of `note`, as the window reads it.
fn source_of(note: &Path) -> io::Result<String> {
    let bytes = fsio::read_regular(note, formats::LARGEST)?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
}

/// Where each line of a text starts, to number them.
struct Lines(Vec<usize>);

impl Lines {
    fn of(source: &str) -> Self {
        let next = source.match_indices('\n').map(|(at, _)| at + 1);
        Self(std::iter::once(0).chain(next).collect())
    }

    /// The line the byte `at` is on, from 1.
    fn number(&self, at: usize) -> usize {
        self.0.partition_point(|start| *start <= at)
    }
}

fn not_there(file: &Path) -> Failure {
    Failure::new(
        "not_found",
        format!(
            "These words are not in {}: quote them as they are read, or as they are written in Markdown.",
            file.display()
        ),
    )
}

/// The one of `places`, those of the words quoted in `file`, that starts on `line` when it is
/// given, and its line. Refused when there is none, or when it is not the only one.
fn chosen(
    source: &str,
    file: &Path,
    places: Vec<Range<usize>>,
    line: Option<usize>,
) -> Result<(usize, Range<usize>), Failure> {
    let lines = Lines::of(source);
    let mut places: Vec<(usize, Range<usize>)> = places
        .into_iter()
        .map(|place| (lines.number(place.start), place))
        .collect();
    let mut all: Vec<usize> = places.iter().map(|(line, _)| *line).collect();
    all.dedup();
    let on_one_line = all.len() == 1;
    let all = match all.as_slice() {
        [] => return Err(not_there(file)),
        [one] => format!("line {one}"),
        [first @ .., last] => {
            let first: Vec<String> = first.iter().map(usize::to_string).collect();
            format!("lines {} and {last}", first.join(", "))
        }
    };
    let file = file.display();
    if let Some(line) = line {
        places.retain(|(on, _)| *on == line);
        if places.is_empty() {
            return Err(Failure::new(
                "not_found",
                format!("These words do not start on line {line} of {file}, but on {all}."),
            ));
        }
    }
    let count = places.len();
    match places.pop() {
        Some(place) if count == 1 => Ok(place),
        _ => Err(Failure::new(
            "ambiguous",
            match line {
                Some(line) => format!(
                    "These words are {count} times on line {line} of {file}: quote more of the words around them."
                ),
                // `--line` would not tell them apart.
                None if on_one_line => format!(
                    "These words are {count} times in {file}, on {all}: quote more of the words around them."
                ),
                None => format!(
                    "These words are {count} times in {file}, on {all}: choose with --line, or quote more of the words around them."
                ),
            },
        )),
    }
}

/// Why the comments could not be read or written. What a damaged file holds is not repeated: it
/// may be a draft.
fn failed(error: &io::Error) -> Failure {
    match error.kind() {
        io::ErrorKind::TimedOut => Failure::new(
            "busy",
            "Another program is writing comments. Nothing was written: try again.".into(),
        ),
        io::ErrorKind::InvalidData => Failure::new(
            "unreadable",
            "The comments of this note cannot be read, and are left as they are: their file is damaged, or of another version of Rature.".into(),
        ),
        io::ErrorKind::NotFound => Failure::new(
            "not_found",
            "The thread is no longer there: list the comments again. Nothing was written.".into(),
        ),
        _ => Failure::new(
            "io",
            format!("The comments cannot be read or written: {error}."),
        ),
    }
}

/// The messages of `thread` there are for the command line, each with when it was sent.
fn sent(thread: &Thread) -> impl Iterator<Item = (&Message, u64)> {
    let messages = thread.messages.iter();
    messages.filter_map(|message| Some((message, message.sent?)))
}

/// Whether `thread` is there for the command line: a thread of drafts alone is not.
fn is_there(thread: &Thread) -> bool {
    sent(thread).next().is_some()
}

impl Filter {
    fn keeps(&self, thread: &Thread) -> bool {
        let after = |since: u64| {
            let turned = thread.turns.iter().map(|turn| turn.at);
            sent(thread)
                .map(|(_, at)| at)
                .chain(turned)
                .any(|at| at > since)
        };
        is_there(thread) && !(self.open && thread.is_resolved()) && self.since.is_none_or(after)
    }
}

/// The note the thread `id` is on.
fn note_of(store: &Store, id: &str) -> Result<PathBuf, Failure> {
    let kept = store.all().map_err(|error| failed(&error))?;
    let holds = |note: &Comments| {
        let mut threads = note.threads.iter();
        threads.any(|thread| thread.id == id && is_there(thread))
    };
    if let Some(note) = kept.notes.into_iter().find(holds) {
        return Ok(note.note);
    }
    let unread = match kept.unread.len() {
        0 => "",
        _ => " Some files of comments cannot be read, and may hold it.",
    };
    Err(Failure::new(
        "not_found",
        format!("No thread has the id {id}: `rature comment list` gives them.{unread}"),
    ))
}

/// The threads of `comments` that `filter` keeps, with where their words are now: what `list`
/// prints of a note. What cannot be read of it is added to `problems`.
fn listed(comments: &Comments, filter: &Filter, problems: &mut Vec<Value>) -> Map<String, Value> {
    let kept = comments
        .threads
        .iter()
        .filter(|thread| filter.keeps(thread));
    let kept: Vec<&Thread> = kept.collect();
    let there = !comments.is_without_note();
    let mut source = None;
    if there && !kept.is_empty() {
        match source_of(&comments.note) {
            Ok(text) => source = Some(text),
            Err(error) => problems.push(
                format!(
                    "{} cannot be read, nor where its comments are now: {error}.",
                    comments.note.display()
                )
                .into(),
            ),
        }
    }
    let read = source
        .as_deref()
        .map(|source| (Reading::of(source), Lines::of(source)));
    let threads: Vec<Value> = kept
        .into_iter()
        .map(|thread| {
            let line = read.as_ref().and_then(|(reading, lines)| {
                let place = reading.find(&thread.passage)?;
                Some(lines.number(place.start))
            });
            let messages: Vec<Value> = sent(thread)
                .map(|(message, at)| {
                    json!({
                        "id": message.id,
                        "author": message.by.name,
                        "origin": message.by.origin,
                        "text": message.text,
                        "sent": time(at),
                    })
                })
                .collect();
            let turns: Vec<Value> = thread
                .turns
                .iter()
                .map(|turn| {
                    json!({
                        "resolved": turn.resolved,
                        "author": turn.by.name,
                        "origin": turn.by.origin,
                        "at": time(turn.at),
                    })
                })
                .collect();
            json!({
                "id": thread.id,
                "words": thread.passage.words,
                "line": line,
                "open": !thread.is_resolved(),
                "messages": messages,
                "turns": turns,
            })
        })
        .collect();
    let mut note = Map::new();
    note.insert("file".into(), comments.note.to_string_lossy().into());
    note.insert("there".into(), there.into());
    note.insert("threads".into(), threads.into());
    note
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `rature comment list FILE`.
fn list(store: &Store, asked: &Path, filter: &Filter) -> Result<Value, Failure> {
    let comments = store
        .read(&absolute(asked))
        .map_err(|error| failed(&error))?;
    is_note(asked, &comments.note)?;
    // Gone, a note is listed as long as it has comments.
    if !comments.threads.iter().any(is_there) {
        fsio::regular(&comments.note).map_err(|e| Failure::io_doing(asked, "read", &e))?;
    }
    let mut problems = Vec::new();
    let mut output = listed(&comments, filter, &mut problems);
    if !problems.is_empty() {
        output.insert("problems".into(), problems.into());
    }
    Ok(Value::Object(output))
}

/// `rature comment list --folder FOLDER`.
fn list_folder(store: &Store, asked: &Path, filter: &Filter) -> Result<Value, Failure> {
    let real = fs::canonicalize(asked);
    let folder = match &real {
        Ok(real) => real.clone(),
        Err(_) => absolute(asked),
    };
    if folder.is_file() {
        return Err(Failure::invalid(format!(
            "FOLDER must be a folder, and {} is a file: list it without --folder.",
            asked.display()
        )));
    }
    let kept = store.all().map_err(|error| failed(&error))?;
    let mut notes = kept.notes;
    notes.retain(|note| note.note.starts_with(&folder) && note.threads.iter().any(is_there));
    // Gone, a folder is listed as long as a note that was in it has comments.
    if let Err(error) = &real
        && notes.is_empty()
    {
        return Err(Failure::io_doing(asked, "read", error));
    }
    let mut problems: Vec<Value> = Vec::new();
    for (file, _) in &kept.unread {
        let said = format!(
            "The comments in {} cannot be read, and are left as they are: they may be on a note of this folder.",
            file.display()
        );
        problems.push(said.into());
    }
    notes.retain(|note| note.threads.iter().any(|thread| filter.keeps(thread)));
    let files: Vec<Value> = notes
        .iter()
        .map(|note| Value::Object(listed(note, filter, &mut problems)))
        .collect();
    let mut output = Map::new();
    output.insert("folder".into(), folder.to_string_lossy().into());
    output.insert("files".into(), files.into());
    if !problems.is_empty() {
        output.insert("problems".into(), problems.into());
    }
    Ok(Value::Object(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::RefCell;
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use crate::comment_events::test_bus::{self, Bus};
    use crate::comments::Drafts;
    use crate::image_kind::samples;

    const NOTE: &str = "\
# Rain gauge

The gauge stands behind the **old shed**, near the pump.

It is emptied every morning.

Oil the pump in March, then the pump house.

> Nobody said
> that it leaks.
";

    /// A folder of its own for each test, removed at its end: the notes, and the comments in a
    /// state of their own (never the user's).
    struct Desk(PathBuf);

    /// What a command run in a process of its own gave.
    struct Ended {
        status: i32,
        stdout: String,
        stderr: String,
    }

    impl Ended {
        /// What it printed, which is JSON alone.
        fn json(&self) -> Value {
            assert_eq!(self.status, 0, "{}", self.stderr);
            serde_json::from_str(&self.stdout).unwrap()
        }
    }

    impl Desk {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("rature-comment-cli-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("notes")).unwrap();
            let path = fs::canonicalize(path).unwrap();
            fs::write(path.join("notes/a.md"), NOTE).unwrap();
            Self(path)
        }

        fn note(&self) -> String {
            self.path("notes/a.md")
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).to_str().unwrap().to_owned()
        }

        fn store(&self) -> Store {
            Store::at(self.0.join("state/comments"))
        }

        /// Runs a command here, `stdin` on its stdin, with what it announced.
        fn told(&self, args: &[&str], stdin: &str) -> (Result<Value, Failure>, Vec<Event>) {
            let asked = parse(args.iter().map(OsString::from)).unwrap().unwrap();
            let events = RefCell::new(Vec::new());
            let mut input = stdin.as_bytes();
            let mut around = Around {
                store: self.store(),
                announce: &|event| events.borrow_mut().push(event),
                input: &mut input,
            };
            let done = run(asked, &mut around);
            let events = events.into_inner();
            for event in &events {
                let listed = comment_events::events();
                comment_events::as_listed(&listed, event.name, &event.data).unwrap();
            }
            (done, events)
        }

        fn run(&self, args: &[&str]) -> Value {
            self.told(args, "").0.unwrap()
        }

        /// The failure's code, and what it says.
        fn refused(&self, args: &[&str]) -> (&'static str, String) {
            let (done, events) = self.told(args, "");
            assert!(events.is_empty(), "nothing is announced");
            let failure = done.unwrap_err();
            (failure.code, failure.message)
        }

        /// The id of a thread made by the command line on `quote`.
        fn thread(&self, quote: &str) -> String {
            let note = self.note();
            let made = self.run(&["add", &note, "--quote", quote, "--text", "Why?"]);
            made["thread"].as_str().unwrap().to_owned()
        }

        /// The user's draft on `words`, from the window.
        fn draft(&self, words: &str, text: &str) -> Sent {
            let reading = Reading::of(NOTE);
            let place = reading.places(NOTE, words).remove(0);
            let passage = reading.passage(place).unwrap();
            let note = PathBuf::from(self.note());
            let made = self.store().comment(&note, passage, ada(), text, true);
            made.unwrap()
        }

        /// A command to start in a process of its own: `child` is `CHILD` on some bus.
        fn start(&self, args: &[&str], mut child: Command) -> Command {
            child
                .env(ARGS, serde_json::to_string(args).unwrap())
                .env(DESK, &self.0)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            child
        }

        fn process(&self, args: &[&str], child: Command, stdin: &str) -> Ended {
            let mut child = self.start(args, child).spawn().unwrap();
            let mut input = child.stdin.take().unwrap();
            // A command that reads none of it may have ended.
            let _ = input.write_all(stdin.as_bytes());
            drop(input);
            ended(child)
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn ended(child: std::process::Child) -> Ended {
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        Ended {
            status: output.status.code().unwrap(),
            // What the test binary says before it runs its test is not the command's.
            stdout: stdout.find('{').map_or("", |at| &stdout[at..]).to_owned(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }

    fn ada() -> Author {
        Author {
            name: "Ada".into(),
            picture: None,
            origin: Origin::Window,
        }
    }

    fn texts(thread: &Value) -> Vec<&str> {
        let messages = thread["messages"].as_array().unwrap().iter();
        messages.map(|m| m["text"].as_str().unwrap()).collect()
    }

    /// The process the tests below start: the command itself, as `main` runs it, on a test's
    /// comments.
    const CHILD: &str = "comment_cli::tests::a_command_in_a_process_of_its_own";
    const ARGS: &str = "RATURE_TEST_COMMENT_ARGS";
    const DESK: &str = "RATURE_TEST_COMMENT_DESK";

    #[test]
    fn a_command_in_a_process_of_its_own() {
        let Ok(args) = std::env::var(ARGS) else {
            return;
        };
        let args: Vec<String> = serde_json::from_str(&args).unwrap();
        let desk = PathBuf::from(std::env::var_os(DESK).unwrap());
        let mut input = io::stdin();
        let mut around = Around {
            store: Store::at(desk.join("state/comments")),
            announce: &comment_events::announce,
            input: &mut input,
        };
        let code = execute(args.into_iter().map(OsString::from), &mut around);
        std::process::exit(code);
    }

    #[test]
    fn the_command_line_is_read_or_refused_with_why() {
        let parsed = |args: &[&str]| parse(args.iter().map(OsString::from));
        assert_eq!(
            parsed(&["list", "--open", "a.md", "--since=1970-01-01T00:00:01Z"]),
            Ok(Some(Asked::List {
                place: Place::File("a.md".into()),
                filter: Filter {
                    open: true,
                    since: Some(1000),
                },
            }))
        );
        assert_eq!(
            parsed(&[
                "add", "a.md", "--quote", "- one", "--line", "3", "--text=x", "--as", " R "
            ]),
            Ok(Some(Asked::Add {
                file: "a.md".into(),
                quote: "- one".into(),
                line: Some(3),
                text: Text::Given("x".into()),
                by: Signature {
                    name: Some("R".into()),
                    picture: None,
                },
            }))
        );
        assert_eq!(
            parsed(&["reply", "t", "--text-file", "-", "--picture", "me.png"]),
            Ok(Some(Asked::Reply {
                thread: "t".into(),
                text: Text::Stdin,
                by: Signature {
                    name: None,
                    picture: Some("me.png".into()),
                },
            }))
        );
        for (command, resolved) in [("resolve", true), ("reopen", false)] {
            assert_eq!(
                parsed(&[command, "t"]),
                Ok(Some(Asked::Turn {
                    thread: "t".into(),
                    resolved,
                    by: Signature::default(),
                }))
            );
        }
        for help in [&["--help"][..], &["help"], &["add", "-h"]] {
            assert_eq!(parsed(help), Ok(None));
        }
        let long = "x".repeat(LONGEST_NAME + 1);
        let nothing: &[&str] = &[];
        for (wrong, why) in [
            (nothing, "a command is required"),
            (&["delete", "t"], "unknown command delete"),
            (&["list"], "needs a FILE, or --folder"),
            (&["list", "a.md", "--folder", "b"], "not both"),
            (&["list", "a.md", "b.md"], "one argument too many: b.md"),
            (&["list", "a.md", "--since", "yesterday"], "not yesterday"),
            (&["list", "a.md", "--text", "x"], "unknown option --text"),
            (&["add", "a.md", "--text", "x"], "needs --quote"),
            (&["add", "a.md", "--quote", "x"], "needs --text"),
            (&["add", "--quote", "x", "--text", "x"], "needs a FILE"),
            (&["add", "a.md", "--line", "0"], "not 0"),
            (&["reply", "--text", "x"], "needs a THREAD"),
            (&["reply", "t"], "needs --text"),
            (&["reply", "t", "--text"], "--text needs a value"),
            (&["reply", "t", "--text", "x", "--text-file", "-"], "once"),
            (&["reply", "t", "--as", " "], "a name"),
            (&["reply", "t", "--as", "a\nb"], "on one line"),
            (&["reply", "t", "--as", &long], "100 characters"),
            (&["resolve", "t", "--picture", "a.png"], "unknown option"),
        ] {
            let said = parsed(wrong).unwrap_err();
            assert!(said.contains(why), "{wrong:?}: {said}");
        }
    }

    #[test]
    fn a_time_is_read_as_it_is_printed() {
        for (at, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (1_709_251_199_999, "2024-02-29T23:59:59.999Z"),
            (1_793_455_500_123, "2026-10-31T14:05:00.123Z"),
        ] {
            assert_eq!(time(at), text);
            assert_eq!(instant(text), Some(at));
        }
        let same = Some(1_793_455_500_000);
        for text in [
            "2026-10-31T14:05:00Z",
            "2026-10-31t14:05:00.0z",
            "2026-10-31T15:35:00+01:30",
            "2026-10-31T09:05:00-05:00",
        ] {
            assert_eq!(instant(text), same, "{text}");
        }
        for wrong in [
            "",
            "2026-10-31",
            "2026-10-31T14:05:00",
            "2026-10-31T14:05Z",
            "2026-02-29T14:05:00Z",
            "2026-13-01T14:05:00Z",
            "2026-00-01T14:05:00Z",
            "2026-10-31T24:05:00Z",
            "2026-10-31T14:05:00.Z",
            "2026-10-31T14:05:00.é00Z",
            "2026-10-31T14:05:00+1",
            "1793455500",
        ] {
            assert_eq!(instant(wrong), None, "{wrong}");
        }
    }

    /// Point 1: each command in a process of its own, with no window, on a bus of the test's own.
    #[test]
    fn each_command_prints_json_alone_and_says_what_it_did_on_the_bus() {
        let desk = Desk::new("each");
        let bus = Bus::start(&desk.0);
        let note = desk.note();
        let run = |args: &[&str]| desk.process(args, bus.again(CHILD), "");
        let made = run(&[
            "add",
            &note,
            "--quote",
            "every morning",
            "--text",
            "Evening.",
            "--as",
            "Robin",
        ])
        .json();
        assert_eq!(made["line"], 5);
        assert_eq!(made["file"], note);
        let thread = made["thread"].as_str().unwrap();
        let answer = run(&["reply", thread, "--text", "Both.", "--as", "Kit"]).json();
        assert_eq!(answer["thread"], thread);
        let resolved = run(&["resolve", thread, "--as", "Robin"]).json();
        assert_eq!(
            (&resolved["open"], &resolved["changed"]),
            (&json!(false), &json!(true))
        );
        // Resolved already: nothing changes, nor is announced.
        let again = run(&["resolve", thread, "--as", "Kit"]).json();
        assert_eq!(
            (&again["open"], &again["changed"]),
            (&json!(false), &json!(false))
        );
        // Answered all the same, and still resolved.
        let late = run(&["reply", thread, "--text", "Noon.", "--as", "Kit"]).json();
        let listed = run(&["list", &note]).json();
        assert_eq!(listed["threads"][0]["open"], false);
        assert_eq!(texts(&listed["threads"][0]), ["Evening.", "Both.", "Noon."]);
        let reopened = run(&["reopen", thread, "--as", "Kit"]).json();
        assert_eq!(reopened["open"], true);
        let listed = run(&["list", &note]).json();
        assert_eq!(listed["file"], note);
        assert_eq!(listed["there"], true);
        assert_eq!(listed.get("problems"), None);
        let [one] = listed["threads"].as_array().unwrap().as_slice() else {
            panic!("{listed}");
        };
        assert_eq!(one["id"], thread);
        assert_eq!(one["words"], "every morning");
        assert_eq!(one["line"], 5);
        assert_eq!(one["open"], true);
        assert_eq!(texts(one), ["Evening.", "Both.", "Noon."]);
        assert_eq!(one["messages"][1]["id"], answer["message"]);
        assert_eq!(one["messages"][1]["author"], "Kit");
        assert_eq!(one["messages"][1]["origin"], "command-line");
        assert_eq!(one["turns"][0]["resolved"], true);
        assert_eq!(one["turns"][1]["author"], "Kit");
        let folder = desk.path("notes");
        let under = run(&["list", "--folder", &folder]).json();
        assert_eq!(under, json!({"folder": folder, "files": [listed]}));

        let heard = bus.heard();
        let place = |said: Value| {
            let mut all = json!({"file": note, "folder": folder, "thread": thread});
            all.as_object_mut()
                .unwrap()
                .extend(said.as_object().unwrap().clone());
            all
        };
        let expected = [
            (
                "CommentAdded",
                json!({"message": made["message"], "as": "Robin"}),
            ),
            (
                "CommentAnswered",
                json!({"message": answer["message"], "as": "Kit"}),
            ),
            ("CommentResolvedBy", json!({"as": "Robin"})),
            (
                "CommentAnswered",
                json!({"message": late["message"], "as": "Kit"}),
            ),
            ("CommentReopenedBy", json!({"as": "Kit"})),
        ]
        .map(|(name, said)| (name.to_owned(), place(said)));
        assert_eq!(heard, expected);

        // A failure: nothing on stdout, its code at the end of stderr, a status that is not 0.
        let failed = run(&["reply", "nothing", "--text", "x"]);
        assert_eq!((failed.status, failed.stdout.as_str()), (1, ""));
        assert!(
            failed.stderr.trim_end().ends_with("[not_found]"),
            "{}",
            failed.stderr
        );
        let wrong = run(&["reply"]);
        assert_eq!((wrong.status, wrong.stdout.as_str()), (2, ""));
        assert!(
            wrong.stderr.trim_end().ends_with("[usage]"),
            "{}",
            wrong.stderr
        );
        assert_eq!(fs::read_to_string(&note).unwrap(), NOTE);
    }

    /// Point 2.
    #[test]
    fn drafts_are_never_shown_counted_nor_said_to_be_there() {
        let desk = Desk::new("drafts");
        let (note, folder) = (desk.note(), desk.path("notes"));
        let since = "1970-01-01T00:00:00Z";
        let none = json!({"file": note, "there": true, "threads": []});
        let empty = json!({"folder": folder, "files": []});
        let drafted = desk.draft("old shed", "A secret");
        let nothing: &[&str] = &[];
        for filter in [nothing, &["--open"], &["--since", since]] {
            let file = [&["list", note.as_str()][..], filter].concat();
            assert_eq!(desk.run(&file), none, "{filter:?}");
            let under = [&["list", "--folder", folder.as_str()][..], filter].concat();
            assert_eq!(desk.run(&under), empty, "{filter:?}");
        }
        // Its thread is refused as one that never was.
        for command in [
            &["reply", drafted.thread.as_str(), "--text", "x"][..],
            &["resolve", &drafted.thread],
            &["reopen", &drafted.thread],
        ] {
            let (code, said) = desk.refused(command);
            assert_eq!(code, "not_found");
            let unknown = desk.refused(&["resolve", "0"]).1;
            assert_eq!(said.replace(&drafted.thread, "0"), unknown);
        }
        let kept = desk.store().read(Path::new(&note)).unwrap();
        assert_eq!(kept.threads[0].messages.len(), 1);
        assert!(kept.threads[0].turns.is_empty());
        // A draft in a thread that is there: the thread without it, and not dated by it.
        let thread = desk.thread("every morning");
        std::thread::sleep(Duration::from_millis(5));
        let text = "Another secret";
        let answer = desk
            .store()
            .answer(Path::new(&note), &thread, ada(), text, true);
        answer.unwrap();
        let listed = desk.run(&["list", &note]);
        assert_eq!(listed["threads"].as_array().unwrap().len(), 1);
        assert_eq!(texts(&listed["threads"][0]), ["Why?"]);
        assert!(!listed.to_string().contains("secret"), "{listed}");
        let last = listed["threads"][0]["messages"][0]["sent"]
            .as_str()
            .unwrap();
        assert_eq!(desk.run(&["list", &note, "--since", last]), none);
        // The note gone: a draft is not a reason to list it, nor to say that it was.
        let other = desk.path("notes/b.md");
        fs::rename(&note, &other).unwrap();
        let gone = desk.run(&["list", "--folder", &folder]);
        assert_eq!(gone["files"][0]["threads"].as_array().unwrap().len(), 1);
        desk.store().delete(Path::new(&note), &thread).unwrap();
        assert!(desk.store().has(Path::new(&note)), "the draft is kept");
        assert_eq!(desk.refused(&["list", &note]).0, "io");
        assert_eq!(desk.run(&["list", "--folder", &folder]), empty);
    }

    /// Point 3.
    #[test]
    fn a_name_and_a_picture_are_kept_and_a_picture_that_cannot_be_read_refused() {
        let desk = Desk::new("author");
        let note = desk.note();
        let [(_, _, png), ..] = samples::whole();
        let [(_, _, cut), ..] = samples::cut();
        fs::write(desk.path("me.png"), &png).unwrap();
        fs::write(desk.path("cut.png"), cut).unwrap();
        let add = |more: &[&str]| -> Vec<String> {
            let args = ["add", &note, "--quote", "old shed", "--text", "Why?"];
            let args = [&args[..], more].concat();
            args.into_iter().map(str::to_owned).collect()
        };
        for (picture, why) in [("cut.png", "damaged"), ("none.png", "No such file")] {
            let picture = desk.path(picture);
            let args = add(&["--as", "Robin", "--picture", &picture]);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let (code, said) = desk.refused(&args);
            assert_eq!(code, "invalid");
            assert!(said.contains(why) && said.contains(&picture), "{said}");
        }
        assert!(!desk.store().has(Path::new(&note)), "nothing is written");
        let picture = desk.path("me.png");
        for more in [
            &["--as", "Robin", "--picture", &picture][..],
            &["--picture", &picture],
            &[],
        ] {
            let args = add(more);
            desk.run(&args.iter().map(String::as_str).collect::<Vec<_>>());
        }
        let threads = desk.store().read(Path::new(&note)).unwrap().threads;
        let by: Vec<&Author> = threads
            .iter()
            .map(|thread| &thread.messages[0].by)
            .collect();
        assert_eq!(by[0].name, "Robin");
        let kept = desk.store().picture(by[0].picture.as_ref().unwrap());
        assert_eq!(fs::read(kept.unwrap()).unwrap(), png);
        // Without a name, the user's own.
        assert_eq!(by[1].name, user().0);
        assert_eq!(by[1].picture, by[0].picture);
        assert_eq!((&by[2].name, &by[2].picture), (&user().0, &user().1));
        assert!(by.iter().all(|by| by.origin == Origin::CommandLine));
        assert!(threads.iter().all(|thread| !thread.messages[0].seen));
    }

    #[test]
    fn the_user_is_named_as_in_the_settings_else_by_the_account() {
        let desk = Desk::new("named");
        let note = desk.note();
        let write = |text: &str| fs::write(desk.path("config.toml"), text).unwrap();
        config::use_folder(&desk.0);
        // What signs a comment made without `--as`.
        let signed = || {
            let made = ["add", &note, "--quote", "old shed", "--text", "Why?"];
            let (made, events) = desk.told(&made, "");
            made.unwrap();
            let mut threads = desk.store().read(Path::new(&note)).unwrap().threads;
            let by = threads.pop().unwrap().messages.remove(0).by;
            assert_eq!(events[0].data["as"], *by.name);
            assert_eq!(by.origin, Origin::CommandLine);
            (by.name, by.picture)
        };
        let account = crate::account::name();
        assert_eq!(signed(), (account.clone(), None), "no config");
        let picture = Some("00000000000000ab".to_owned());
        write("comment_name = \"Nora Vale\"\ncomment_picture = \"00000000000000ab\"\n");
        assert_eq!(signed(), ("Nora Vale".to_owned(), picture.clone()));
        write("comment_picture = \"00000000000000ab\"\n");
        assert_eq!(signed(), (account.clone(), picture), "no name");
        write("comment_name = \n");
        assert_eq!(signed(), (account, None), "it does not read");
    }

    /// Point 4.
    #[test]
    fn a_quote_is_found_refused_or_chosen_by_its_line() {
        let desk = Desk::new("quote");
        let note = desk.note();
        let add = |quote: &str, more: &[&str]| -> Vec<String> {
            let args = ["add", &note, "--quote", quote, "--text", "Why?"];
            let args = [&args[..], more].concat();
            args.into_iter().map(str::to_owned).collect()
        };
        let refused = |quote: &str, more: &[&str]| {
            let args = add(quote, more);
            desk.refused(&args.iter().map(String::as_str).collect::<Vec<_>>())
        };
        let (code, said) = refused("the barn", &[]);
        assert_eq!(code, "not_found");
        assert!(said.contains("not in"), "{said}");
        // On line 3, and twice on line 7.
        let (code, said) = refused("the pump", &[]);
        assert_eq!(code, "ambiguous");
        assert!(
            said.contains("3 times") && said.contains("lines 3 and 7"),
            "{said}"
        );
        assert!(said.contains("--line"), "{said}");
        // Twice on the same line: its number would not choose.
        let twice = desk.path("notes/twice.md");
        fs::write(&twice, "A shed, then a shed.\n").unwrap();
        let (code, said) = desk.refused(&["add", &twice, "--quote", "shed", "--text", "Why?"]);
        assert_eq!(code, "ambiguous");
        assert!(
            said.contains("2 times") && said.contains("on line 1: quote more"),
            "{said}"
        );
        let (code, said) = refused("the pump", &["--line", "7"]);
        assert_eq!(code, "ambiguous");
        assert!(said.contains("2 times on line 7"), "{said}");
        let (code, said) = refused("the pump", &["--line", "5"]);
        assert_eq!(code, "not_found");
        assert!(
            said.contains("not start on line 5") && said.contains("lines 3 and 7"),
            "{said}"
        );
        assert!(!desk.store().has(Path::new(&note)), "nothing is written");

        for (quote, more, words, line) in [
            ("the pump", &["--line", "3"][..], "the pump", 3),
            ("the pump house", &[], "the pump house", 7),
            // Over bold, as it is read and as it is written.
            ("behind the old shed", &[], "behind the old shed", 3),
            ("the **old shed**,", &[], "the old shed,", 3),
            // Over a line, in a quote.
            ("said that it", &[], "said\nthat it", 9),
        ] {
            let args = add(quote, more);
            let made = desk.run(&args.iter().map(String::as_str).collect::<Vec<_>>());
            assert_eq!(made["line"], line, "{quote}");
            let listed = desk.run(&["list", &note]);
            let thread = listed["threads"].as_array().unwrap().last().unwrap();
            assert_eq!(thread["words"], words);
            assert_eq!(thread["line"], line);
        }
        // The note changed: where the words are now, or that they are there no more.
        let changed = NOTE
            .replace("# Rain gauge\n", "# Rain gauge\n\nA line more.\n")
            .replace("> Nobody said\n> that it leaks.\n", "");
        fs::write(&note, changed).unwrap();
        let listed = desk.run(&["list", &note]);
        let threads = listed["threads"].as_array().unwrap().iter();
        let lines: Vec<&Value> = threads.map(|thread| &thread["line"]).collect();
        assert_eq!(
            lines,
            [&json!(5), &json!(9), &json!(5), &json!(5), &Value::Null]
        );
        // Only a note has comments.
        fs::write(desk.path("notes/a.txt"), NOTE).unwrap();
        let other = desk.path("notes/a.txt");
        let args = ["add", &other, "--quote", "old shed", "--text", "x"];
        assert_eq!(desk.refused(&args).0, "invalid");
        assert_eq!(desk.refused(&["list", &other]).0, "invalid");
        assert_eq!(desk.refused(&["list", &desk.path("notes/none.md")]).0, "io");
    }

    /// Point 5.
    #[test]
    fn a_text_of_several_lines_comes_from_a_file_or_from_stdin() {
        let desk = Desk::new("text");
        let note = desk.note();
        let text = "He said \"no\", it's `$HOME`:\n\n- one\n- \\two\\\n\tthree é";
        let thread = desk.thread("old shed");
        let file = desk.path("answer.md");
        fs::write(&file, format!("{text}\n")).unwrap();
        desk.run(&["reply", &thread, "--text-file", &file]);
        // By the real stdin, of a process of its own.
        let nowhere = test_bus::address(&desk.0.join("nowhere"));
        let nowhere = test_bus::again(CHILD, &nowhere);
        let reply = ["reply", &thread, "--text-file", "-"];
        desk.process(&reply, nowhere, &format!("{text}\r\n\n"))
            .json();
        desk.run(&["reply", &thread, "--text", text]);
        let listed = desk.run(&["list", &note]);
        assert_eq!(texts(&listed["threads"][0]), ["Why?", text, text, text]);

        for (args, stdin, why) in [
            (&["reply", &thread, "--text", " \n"][..], "", "empty"),
            (&reply, "\n", "empty"),
            (
                &["reply", &thread, "--text-file", &desk.path("no")],
                "",
                "No such file",
            ),
            (
                &["reply", &thread, "--text-file", &desk.path("notes")],
                "",
                "a folder",
            ),
            (&reply, &"x".repeat(LONGEST_TEXT as usize + 1), "too large"),
        ] {
            let (done, events) = desk.told(args, stdin);
            let said = done.unwrap_err().message;
            assert!(said.contains(why), "{said}");
            assert!(events.is_empty());
        }
        fs::write(&file, b"\xff\xfe").unwrap();
        assert_eq!(
            desk.refused(&["reply", &thread, "--text-file", &file]).0,
            "invalid"
        );
        assert_eq!(desk.run(&["list", &note]), listed);
    }

    /// Set in the process the test below starts.
    const SENDER: &str = "RATURE_TEST_COMMENT_SENDER";

    /// Points 6 and 7: what the user does in the window, and what the command line does, on a bus
    /// of the test's own.
    #[test]
    fn four_drafts_sent_are_one_event_and_the_command_line_has_names_of_its_own() {
        if let Some(desk) = std::env::var_os(SENDER) {
            let desk = PathBuf::from(desk);
            let store = Store::at(desk.join("state/comments"));
            let (note, folder) = (desk.join("notes/a.md"), Some(desk.as_path()));
            let sent = store.send(&note, Drafts::All, &ada()).unwrap();
            let thread = sent[0].thread.clone();
            comment_events::sent(&note, folder, sent);
            assert!(store.resolve(&note, &thread, true, ada()).unwrap());
            comment_events::resolved(&note, folder, &thread);
            test_bus::flush();
            return;
        }
        let desk = Desk::new("four");
        let bus = Bus::start(&desk.0);
        let places = ["old shed", "every morning", "Oil", "leaks"];
        let drafts = places.map(|words| desk.draft(words, &format!("Secret of {words}")));
        let test = "comment_cli::tests::four_drafts_sent_are_one_event_and_the_command_line_has_names_of_its_own";
        let window = bus.again(test).env(SENDER, &desk.0).status();
        assert!(window.unwrap().success());
        let heard = bus.heard();
        let comments = drafts
            .each_ref()
            .map(|sent| json!({"thread": sent.thread, "message": sent.message}));
        let (file, folder) = (desk.note(), desk.0.to_str().unwrap());
        let thread = drafts[0].thread.as_str();
        assert_eq!(
            heard,
            [
                (
                    "CommentsSent".to_owned(),
                    json!({"file": file, "folder": folder, "count": 4, "comments": comments, "cut": false}),
                ),
                (
                    "CommentResolved".to_owned(),
                    json!({"file": file, "folder": folder, "thread": thread}),
                ),
            ]
        );
        let said = format!("{heard:?}");
        assert!(!said.contains("Secret"), "{said}");
        assert!(places.iter().all(|words| !said.contains(words)), "{said}");

        // The command line answers, opens again and resolves: no `CommentsSent`, and names the
        // window does not have.
        for command in [
            &["reply", thread, "--text", "Mine", "--as", "Robin"][..],
            &["reopen", thread, "--as", "Robin"],
            &["resolve", thread, "--as", "Robin"],
        ] {
            desk.process(command, bus.again(CHILD), "").json();
        }
        let names: Vec<String> = bus.heard().into_iter().map(|(name, _)| name).collect();
        let own = ["CommentAnswered", "CommentReopenedBy", "CommentResolvedBy"];
        assert_eq!(names, own);
    }

    /// Point 8.
    #[test]
    fn since_gives_what_a_program_that_was_not_running_missed() {
        let desk = Desk::new("since");
        let (note, folder) = (desk.note(), desk.path("notes"));
        let quiet = desk.thread("old shed");
        let (answered, resolved) = (desk.thread("every morning"), desk.thread("Oil"));
        let reopened = desk.thread("leaks");
        desk.run(&["resolve", &reopened]);
        let latest = |listed: &Value| -> String {
            let threads = listed["threads"].as_array().unwrap().iter();
            let times = threads.flat_map(|thread| {
                let sent = thread["messages"].as_array().unwrap().iter();
                let turned = thread["turns"].as_array().unwrap().iter();
                sent.map(|m| &m["sent"]).chain(turned.map(|t| &t["at"]))
            });
            // Written so, the times sort as they follow one another.
            times
                .map(|at| at.as_str().unwrap())
                .max()
                .unwrap()
                .to_owned()
        };
        let seen = latest(&desk.run(&["list", &note]));
        std::thread::sleep(Duration::from_millis(5));
        let missed = |more: &[&str]| -> Vec<String> {
            let args = [
                &["list", "--folder", folder.as_str(), "--since", &seen][..],
                more,
            ];
            let listed = desk.run(&args.concat());
            let files = listed["files"].as_array().unwrap().iter();
            let threads = files.flat_map(|file| file["threads"].as_array().unwrap());
            threads
                .map(|t| t["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert!(missed(&[]).is_empty());
        desk.run(&["reply", &answered, "--text", "Done."]);
        desk.run(&["resolve", &resolved]);
        desk.run(&["reopen", &reopened]);
        assert_eq!(missed(&[]), [&*answered, &*resolved, &*reopened]);
        assert_eq!(missed(&["--open"]), [&*answered, &*reopened]);
        assert!(!missed(&[]).contains(&quiet));
        // Whole, what was known before included.
        let listed = desk.run(&["list", &note, "--since", &seen]);
        assert_eq!(texts(&listed["threads"][0]), ["Why?", "Done."]);
        // A note deleted meanwhile, and its folder, are still told of.
        fs::remove_file(&note).unwrap();
        assert_eq!(missed(&[]).len(), 3);
        let listed = desk.run(&["list", &note]);
        assert_eq!(listed["there"], false);
        assert_eq!(listed["threads"].as_array().unwrap().len(), 4);
        assert_eq!(listed["threads"][0]["line"], Value::Null);
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(missed(&[]).len(), 3);
        assert_eq!(
            desk.refused(&["list", "--folder", &desk.path("no")]).0,
            "io"
        );
    }

    /// Point 9.
    #[test]
    fn without_a_bus_or_with_one_that_does_not_answer_everything_works() {
        let desk = Desk::new("silent");
        let thread = desk.thread("old shed");
        let socket = desk.0.join("silent");
        // It takes the call, and never says a word.
        let _silent = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        for (bus, text) in [("nowhere", "No bus"), ("silent", "A silent one")] {
            let child = test_bus::again(CHILD, &test_bus::address(&desk.0.join(bus)));
            let reply = desk.process(&["reply", &thread, "--text", text], child, "");
            reply.json();
            assert_eq!(reply.stderr, "", "{bus}");
        }
        let listed = desk.run(&["list", &desk.note()]);
        let texts = texts(&listed["threads"][0]);
        assert_eq!(texts, ["Why?", "No bus", "A silent one"]);
    }

    /// Point 10.
    #[test]
    fn two_programs_answering_at_the_same_moment_are_both_kept() {
        let desk = Desk::new("both");
        let thread = desk.thread("old shed");
        let nowhere = test_bus::address(&desk.0.join("nowhere"));
        let mut expected = vec!["Why?".to_owned()];
        for round in 0..5 {
            let texts = ["p", "q"].map(|name| format!("{name}{round}"));
            let programs = texts.each_ref().map(|text| {
                let reply = ["reply", &thread, "--text", text];
                let child = test_bus::again(CHILD, &nowhere);
                desk.start(&reply, child).spawn().unwrap()
            });
            for program in programs {
                ended(program).json();
            }
            expected.extend(texts);
        }
        let listed = desk.run(&["list", &desk.note()]);
        let mut kept = texts(&listed["threads"][0]);
        kept.sort_unstable();
        expected.sort_unstable();
        assert_eq!(kept, expected);
    }

    #[test]
    fn comments_that_cannot_be_read_are_said_without_what_they_hold() {
        let desk = Desk::new("damaged");
        let (note, folder) = (desk.note(), desk.path("notes"));
        desk.draft("old shed", "A secret");
        let kept = fs::read_dir(desk.0.join("state/comments")).unwrap();
        let mut kept = kept.map(|entry| entry.unwrap().path());
        let file = kept.find(|path| path.extension().is_some_and(|e| e == "json"));
        let file = file.unwrap();
        // The draft's text where a date should be: the error of the JSON would repeat it.
        let damaged = fs::read_to_string(&file)
            .unwrap()
            .replace("\"sent\": null", "\"sent\": \"A secret\"");
        fs::write(&file, &damaged).unwrap();
        let (code, said) = desk.refused(&["list", &note]);
        assert_eq!(code, "unreadable");
        assert!(!said.contains("secret"), "{said}");
        let (code, said) = desk.refused(&["resolve", "0"]);
        assert_eq!(code, "not_found");
        assert!(said.contains("cannot be read"), "{said}");
        let listed = desk.run(&["list", "--folder", &folder]);
        assert_eq!(listed["files"], json!([]));
        let problems = listed["problems"].to_string();
        assert!(problems.contains("cannot be read"), "{problems}");
        assert!(!problems.contains("secret"), "{problems}");
        assert_eq!(fs::read_to_string(&file).unwrap(), damaged);
    }

    /// The help, the README and the writing guide name every command and every event.
    #[test]
    fn the_help_and_the_docs_name_each_command_and_each_event() {
        let readme = include_str!("../README.md");
        for (name, text) in [
            ("the help", USAGE),
            ("the README", readme),
            ("the guide", crate::writing::GUIDE),
        ] {
            for command in ["list", "add", "reply", "resolve", "reopen"] {
                let command = format!("rature comment {command} ");
                assert!(text.contains(&command), "{command} in {name}");
            }
            for event in comment_events::events() {
                assert!(text.contains(event.name), "{} in {name}", event.name);
            }
            assert!(text.contains("rature events --json"), "{name}");
            assert!(text.contains("app.rature"), "{name}");
        }
    }
}
