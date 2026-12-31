//! `rature events`: the events Rature announces, described for the programs that listen, with no
//! window. It only prints what `comment_events` lists: no bus, no running Rature, no file is
//! looked at.

use std::ffi::OsString;

use serde_json::{Value, json};

use crate::{canvas_cli, comment_cli, comment_events};

const USAGE: &str = r##"usage: rature events --json

Describes the events Rature announces on the session's bus with bugle, for any program that
listens. No window opens, and nothing is read: it answers whether Rature runs or not.

  --json  prints {"source", "title", "events", "more"}. "source" is the name the events come from.
          Each event is {"name", "when", "data", "example"}: when it happens, what each field of its
          data is, and its data as it could be. "more" is the command that reads the comments of a
          note, whose text is never in an event.

The exit status is 2 for a wrong command line. A file named `events` opens as `./events`."##;

/// Runs `rature events` on the arguments after `events`; the process's exit code.
pub fn main(args: impl Iterator<Item = OsString>) -> i32 {
    let args: Vec<OsString> = args.collect();
    let args: Vec<Option<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    let wrong = match args.as_slice() {
        [Some("--json")] => return canvas_cli::finish("events", Ok(described())),
        [Some("-h" | "--help")] => {
            println!("{USAGE}");
            return 0;
        }
        [] => "--json is required",
        _ => "only --json is taken, alone",
    };
    eprintln!("rature events: {wrong} (see `rature events --help`) [usage]");
    2
}

fn described() -> Value {
    let events = comment_events::events().map(|event| {
        json!({
            "name": event.name,
            "when": event.when,
            "data": event.data,
            "example": event.example,
        })
    });
    json!({
        "source": comment_events::SOURCE,
        "title": "Rature",
        "events": events,
        "more": comment_cli::LIST,
    })
}
