mod account;
mod animation;
mod cache;
mod canvas;
mod canvas_animation;
mod canvas_board;
mod canvas_caption;
mod canvas_changes;
mod canvas_cli;
mod canvas_cli_edit;
mod canvas_duplicate;
mod canvas_edges;
mod canvas_files;
mod canvas_find;
mod canvas_grid;
mod canvas_minimap;
mod canvas_ops;
mod canvas_pen;
mod canvas_selection;
mod canvas_sketch;
mod canvas_text;
mod canvas_toolbar;
mod canvas_view;
mod comment_cli;
mod comment_desk;
mod comment_events;
mod comment_place;
#[cfg(test)]
mod comment_tests;
mod comment_view;
mod comments;
mod config;
mod delimited;
mod diagram;
mod diff;
mod document;
mod dollars;
mod drafts;
#[cfg(test)]
mod edit_tests;
mod embed;
mod events_cli;
mod file_manager;
mod files;
mod fonts;
mod format;
mod formats;
mod fsio;
mod hidden;
mod highlight;
mod html;
mod html_page;
mod icons;
mod image_kind;
mod instance;
mod kit;
mod line_break;
mod list;
mod live;
mod load;
mod math;
mod message;
mod nesting;
mod open_menu;
mod passage;
mod pen;
mod picker;
mod picking;
mod pictures;
mod reader;
mod render;
mod selection;
mod settings;
mod slide_canvas;
mod slide_draw;
mod slide_editor;
mod slide_format;
mod slide_paste;
mod slide_show;
mod slide_themes;
mod slides;
mod spoken;
mod start;
mod state;
mod table;
mod timing;
mod transition;
mod trash;
mod tree;
mod watch;
mod whole;
mod wikilink;
mod windows;
mod workspace;
mod writing;
mod zoom_picture;
mod zoom_place;
mod zoom_text;

use std::cell::Cell;
use std::ffi::OsString;
use std::io::IsTerminal as _;
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui_kit::*;

use instance::Ask;

/// Set on the copy of Rature that runs the window, so it does not leave the terminal again.
const FOREGROUND: &str = "RATURE_FOREGROUND";

/// How long Servo is waited for as Rature ends.
const SERVO_STOPS: Duration = Duration::from_secs(5);

const USAGE: &str = "usage: rature [file or folder]
       rature FILE.canvas --show ID[,ID...]
       rature --new
       rature canvas read|edit|create FILE ...
       rature comment list|add|reply|resolve|reopen ...
       rature events --json
       rature --help-writing
       rature --version

Reads Markdown (and canvases, HTML pages, JSON, YAML, CSV, images, code) and follows its changes.
`rt` is the same. While Rature runs, each `rature` opens a new window in it, or brings forward
the window that shows the file already; `Ctrl-Shift-n` opens one from the window. Keys: see the README, or `f` `s` `o` `t` `Ctrl-f` `]c` `m` `i` `e` `q` in the
window.

`rature --new` (`-n`), or `Ctrl-n` in the window, opens a blank note tied to no file: `Ctrl-s`
saves it where the dialog says. Until then it is a draft, kept in Rature's state folder as it is
typed, opened again at the next launch, and listed on the start page.

`rature canvas` reads, changes and makes canvases (.canvas) from the command line, in JSON
(`rature canvas --help`): no window opens. A file named `canvas` opens as `./canvas`.

`rature comment` lists, makes, answers and resolves the comments on notes from the command line,
in JSON (`rature comment --help`): no window opens. A file named `comment` opens as `./comment`.

`rature events --json` describes the events Rature announces on the session's bus
(`rature events --help`): no window opens. A file named `events` opens as `./events`.

`rature --help-writing` prints the writing guide: what Rature draws of a note or a canvas
written for it (Markdown, links and wikilinks, embeds, images, canvases' fields), and what it
shows as source or leaves out, each with an example.

`rature FILE.canvas --show ID[,ID...]` frames those cards of the canvas, in the window that shows
it, else in a new one; it never changes the file. An id the canvas does not have is an error,
and so is a card with no place on the board (no position or size, or too far out): nothing
moves or opens.";

/// What `--version` prints: the version, the channel and the commit (`build.rs`).
fn version() -> String {
    format!("rature {}", env!("RATURE_VERSION"))
}

fn main() {
    // A canvas or the comments read or changed, or the events described: no window, no hand-over to
    // one, the terminal kept.
    let mut args = std::env::args_os();
    match args.nth(1) {
        Some(arg) if arg == "canvas" => std::process::exit(canvas_cli::main(args)),
        Some(arg) if arg == "comment" => std::process::exit(comment_cli::main(args)),
        Some(arg) if arg == "events" => std::process::exit(events_cli::main(args)),
        _ => {}
    }
    let started = Instant::now();
    let timed = std::env::var_os("RATURE_TIMING").is_some();
    if timed {
        timing::start(started);
        timing::mark("main entered");
    }
    // Read once, then taken out of the environment, so that what Rature starts (nvim in a
    // terminal, and what that starts) does not inherit it.
    let foreground = std::env::var_os(FOREGROUND).is_some();
    if foreground {
        // SAFETY: edition 2024 makes this unsafe because the environment is process-global and
        // not synchronised. This runs at the top of `main`, before any thread is started (GPUI's,
        // the watcher's, the socket's), so nothing can read the environment concurrently.
        unsafe { std::env::remove_var(FOREGROUND) };
    }
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let ask = match parse(&args) {
        Command::Help => {
            println!("{USAGE}");
            return;
        }
        Command::Version => {
            println!("{}", version());
            return;
        }
        Command::HelpWriting => {
            // Read through `head`, the pipe may close before the guide's end: no error, and no
            // panic as `print!` would.
            let _ = std::io::stdout()
                .lock()
                .write_all(writing::GUIDE.as_bytes());
            return;
        }
        Command::Unknown(command) => {
            eprintln!(
                "rature: unknown command {command}: canvases are read and changed with `rature canvas` (a file named {command} opens as ./{command})\n{USAGE}"
            );
            std::process::exit(2);
        }
        Command::Wrong(why) => {
            eprintln!("rature: {why}\n{USAGE}");
            std::process::exit(2);
        }
        Command::Window(Ask::Open(path)) => Ask::Open(canonical(&path)),
        Command::Window(Ask::Show { path, ids }) => {
            let path = canonical(&path);
            // Checked here, before any window hears of it: a wrong id moves and opens nothing.
            if let Err(why) = check_show(&path, &ids) {
                eprintln!("rature: {}: {why}", path.display());
                std::process::exit(1);
            }
            Ask::Show { path, ids }
        }
        Command::Window(ask) => ask,
    };
    let socket = instance::socket();
    if instance::hand_over(&socket, &ask) {
        return;
    }
    timing::mark("no other Rature to hand over to");
    // From a terminal, the window runs on its own and the prompt comes back at once.
    if std::io::stdin().is_terminal() && !foreground && !timed {
        let spawned = std::process::Command::new(
            std::env::current_exe().expect("a running binary has a path"),
        )
        .args(arguments(&ask))
        .env(FOREGROUND, "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn();
        if let Err(error) = spawned {
            eprintln!("rature: cannot start the window: {error}");
            std::process::exit(1);
        }
        return;
    }

    // Read while GPUI starts its platform, which takes far longer: the window needs them only
    // then.
    let state = std::thread::Builder::new()
        .name("rature-state-load".into())
        .spawn(|| {
            let config = timing::time("config read", config::load);
            // Before any draft is open: a note just made is empty too.
            drafts::prune();
            // Kept from then on: who signs the comments is asked for on the main thread.
            account::name();
            (config, state::State::load())
        });
    let application = gpui_kit::application().with_assets(icons::Assets);
    timing::mark("application created (platform up)");
    let serving = Rc::new(Cell::new(false));
    let (served, at) = (serving.clone(), socket.clone());
    application.run(move |cx| {
        timing::mark("application running");
        let desktop = timing::time("Omarchy theme read", || {
            gpui_design_system::omarchy::Omarchy::from_system()
        });
        timing::time("design system init (kit, fonts, theme)", || {
            gpui_design_system::init(
                gpui_design_system::Identity::new("Rature").desktop(desktop),
                cx,
            )
        });
        if let Err(error) = fonts::register_italics(cx.text_system()) {
            eprintln!("rature: the bundled italics could not be loaded: {error}");
        }
        let (loaded, state) = timing::time("config and state loaded", || match state {
            Ok(loading) => loading
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => (config::load(), state::State::load()),
        });
        // After the design system's init: its theme and its motion are the config's from then on.
        config::start(loaded, cx);
        cx.set_global(state);
        cx.background_executor()
            .spawn(async { timing::time("syntect warmed (off the main thread)", highlight::warm) })
            .detach();
        timing::time("keys bound", || {
            reader::bind_keys(cx);
            canvas_view::bind_keys(cx);
            slide_editor::bind_keys(cx);
            slide_show::bind_keys(cx);
            live::bind_keys(cx);
            list::bind_keys(cx);
            table::bind_keys(cx);
            tree::bind_keys(cx);
            picker::bind_keys(cx);
            start::bind_keys(cx);
            settings::bind_keys(cx);
            workspace::bind_keys(cx);
        });
        windows::init(cx);
        // Before any window: each follows the comments of the note it shows.
        comment_desk::init(cx);
        timing::mark("open_window called");
        let opened = windows::open(ask, true, cx, |window| {
            timing::mark("window created");
            if timed {
                window.on_next_frame(move |window, _| {
                    timing::mark("first frame requested");
                    eprintln!("rature: first frame at {:?}", started.elapsed());
                    // Asked for once the compositor has shown the first frame.
                    window.on_next_frame(|_, _| {
                        timing::mark("second frame requested (first one shown)");
                        timing::end();
                    });
                });
            }
        });
        timing::mark("open_window returned (its first draw done)");
        let Some((_, workspace)) = opened else {
            cx.quit();
            return;
        };
        // The file asked for is read off the main thread, and so are the drafts with nothing
        // asked: the timings wait for the file, or for the drafts to show none.
        let reading =
            workspace.read(cx).reader().read(cx).path().is_some() || workspace.read(cx).launching();
        timing::expect(1 + usize::from(reading));
        let (tell, mut asked) = futures::channel::mpsc::unbounded();
        match instance::serve(&at, move |ask| {
            let _ = tell.unbounded_send(ask);
        }) {
            Ok(()) => served.set(true),
            Err(error) => {
                eprintln!("rature: another `rature` will open a process of its own: {error}")
            }
        }
        cx.spawn(async move |cx| {
            while let Some(ask) = asked.next().await {
                cx.update(|cx| windows::ask(ask, cx));
            }
        })
        .detach();
    });
    // A `rature` started while Servo stops opens a process of its own: this one shows nothing more.
    if serving.get() {
        let _ = std::fs::remove_file(&socket);
    }
    // Servo, if a page was shown, stopped before the exit's handlers run: left going, its script
    // thread crashes in them. What Rature keeps was written before it quit.
    if !gpui_servo::shutdown(SERVO_STOPS) {
        eprintln!("rature: Servo did not stop in time: leaving without the exit handlers");
        gpui_servo::exit_now(0);
    }
}

/// The path as the running Rature routes it: absolute, its links followed.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|error| {
        eprintln!("rature: {}: {error}", path.display());
        std::process::exit(1);
    })
}

/// What the command line asks for, `canvas`, `comment` and `events` put aside.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Help,
    /// The writing guide.
    HelpWriting,
    Version,
    /// A command Rature no longer has.
    Unknown(&'static str),
    /// A command line that asks for nothing Rature does, and why.
    Wrong(String),
    /// The window, with what it is asked to show.
    Window(Ask),
}

/// What the arguments ask for; a path as it was typed. Past the first, only `--show` is read.
fn parse(args: &[OsString]) -> Command {
    let first = args.first();
    match first.and_then(|a| a.to_str()) {
        Some("-h" | "--help") => return Command::Help,
        Some("--help-writing") => return Command::HelpWriting,
        Some("-V" | "--version") => return Command::Version,
        Some("-n" | "--new") => return Command::Window(Ask::New),
        // The MCP server, which `rature canvas` replaced.
        Some("mcp") => return Command::Unknown("mcp"),
        _ => {}
    }
    let Some(first) = first else {
        return Command::Window(Ask::Window);
    };
    let path = PathBuf::from(first);
    let rest: Vec<Option<&str>> = args[1..].iter().map(|a| a.to_str()).collect();
    let ids = match rest.as_slice() {
        [] => return Command::Window(Ask::Open(path)),
        [Some("--show"), Some(ids)] => *ids,
        [Some("--show")] => return Command::Wrong("--show needs the cards' ids".into()),
        [Some(arg)] if arg.starts_with("--show=") => arg.strip_prefix("--show=").unwrap_or(*arg),
        _ => {
            return Command::Wrong("only `--show ID[,ID...]` may follow the file".into());
        }
    };
    let ids: Vec<String> = ids.split(',').map(str::to_owned).collect();
    if ids.iter().any(String::is_empty) {
        return Command::Wrong("--show takes ids separated by commas, none of them empty".into());
    }
    Command::Window(Ask::Show { path, ids })
}

/// Whether the file at `path` is a canvas that has a card for each of `ids`, each with a place
/// the board can frame; else why not.
fn check_show(path: &Path, ids: &[String]) -> Result<(), String> {
    if path.extension().is_none_or(|e| e != "canvas") {
        return Err("only a canvas (.canvas) has cards to show".into());
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let canvas = crate::canvas::Canvas::read(&text);
    let unknown: Vec<&str> = ids
        .iter()
        .filter(|id| canvas.node(id).is_none())
        .map(String::as_str)
        .collect();
    match unknown.as_slice() {
        [] => {}
        [id] => return Err(format!("no card has the id {id}")),
        ids => return Err(format!("no card has the ids {}", ids.join(", "))),
    }
    // A node without a place or a size, or one past what the board holds, is left off it: the
    // camera would have nothing to frame.
    let placeless: Vec<&str> = ids
        .iter()
        .filter(|id| {
            canvas
                .node(id)
                .and_then(|node| node.rect())
                .and_then(crate::canvas_view::board_area)
                .is_none()
        })
        .map(String::as_str)
        .collect();
    match placeless.as_slice() {
        [] => Ok(()),
        [id] => Err(format!("the card {id} has no place on the board")),
        ids => Err(format!(
            "the cards {} have no place on the board",
            ids.join(", ")
        )),
    }
}

/// The arguments that ask the window, started on its own, for `ask`.
fn arguments(ask: &Ask) -> Vec<OsString> {
    match ask {
        Ask::Window => Vec::new(),
        Ask::Open(path) => vec![path.clone().into_os_string()],
        Ask::New => vec!["--new".into()],
        Ask::Show { path, ids } => vec![
            path.clone().into_os_string(),
            "--show".into(),
            ids.join(",").into(),
        ],
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui_kit's own `test` attribute would come with it.
    use super::{Ask, Command, USAGE, arguments, check_show, parse, version};
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn parse_all(args: &[&str]) -> Command {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        parse(&args)
    }

    #[test]
    fn new_asks_for_a_blank_note_and_is_passed_on_as_it_came() {
        let parsed = |arg: Option<&str>| parse_all(arg.as_slice());
        assert_eq!(parsed(Some("--new")), Command::Window(Ask::New));
        assert_eq!(parsed(Some("-n")), Command::Window(Ask::New));
        assert_eq!(parsed(None), Command::Window(Ask::Window));
        assert_eq!(parsed(Some("-h")), Command::Help);
        assert_eq!(parsed(Some("--help-writing")), Command::HelpWriting);
        assert_eq!(parsed(Some("--version")), Command::Version);
        assert_eq!(parsed(Some("mcp")), Command::Unknown("mcp"));
        assert_eq!(
            parsed(Some("./mcp")),
            Command::Window(Ask::Open(PathBuf::from("./mcp")))
        );
        assert_eq!(
            parsed(Some("notes/a.md")),
            Command::Window(Ask::Open(PathBuf::from("notes/a.md")))
        );
        // A file named like a command is reached by its path.
        assert_eq!(
            parsed(Some("./events")),
            Command::Window(Ask::Open(PathBuf::from("./events")))
        );
        // A file named like the option is reached as `./--new`.
        assert_eq!(
            parsed(Some("./--new")),
            Command::Window(Ask::Open(PathBuf::from("./--new")))
        );
        // The window started on its own is asked the same.
        let show = Ask::Show {
            path: "/notes/a.canvas".into(),
            ids: vec!["x".into(), "y".into()],
        };
        for ask in [Ask::New, Ask::Window, Ask::Open("/notes/a.md".into()), show] {
            assert_eq!(parse(&arguments(&ask)), Command::Window(ask));
        }
    }

    #[test]
    fn show_takes_the_cards_ids_after_the_file() {
        let show = |ids: &[&str]| {
            Command::Window(Ask::Show {
                path: "trip.canvas".into(),
                ids: ids.iter().map(|id| id.to_string()).collect(),
            })
        };
        assert_eq!(
            parse_all(&["trip.canvas", "--show", "a1,b2"]),
            show(&["a1", "b2"])
        );
        assert_eq!(parse_all(&["trip.canvas", "--show=a1"]), show(&["a1"]));
        let wrong = |args: &[&str]| matches!(parse_all(args), Command::Wrong(_));
        assert!(wrong(&["trip.canvas", "--show"]), "no ids");
        assert!(wrong(&["trip.canvas", "--show", "a,,b"]), "an empty id");
        assert!(wrong(&["trip.canvas", "--show", ""]), "an empty id");
        assert!(wrong(&["trip.canvas", "--frame", "a"]), "anything else");
        assert!(wrong(&["trip.canvas", "--show", "a", "b"]), "anything more");
    }

    #[test]
    fn show_refuses_ids_the_canvas_does_not_have() {
        let folder = std::env::temp_dir().join(format!("rature-main-show-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let canvas = folder.join("trip.canvas");
        std::fs::write(
            &canvas,
            r#"{"nodes":[{"id":"a","type":"text","text":"A","x":0,"y":0,"width":10,"height":10},
                {"id":"b","type":"text","text":"B","x":0,"y":50,"width":10,"height":10},
                {"id":"far","type":"text","text":"F","x":1e39,"y":0,"width":10,"height":10},
                {"id":"nowhere","type":"text","text":"N"}],
               "edges":[{"id":"e","fromNode":"a","toNode":"b"}]}"#,
        )
        .unwrap();
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let before = std::fs::read(&canvas).unwrap();
        assert_eq!(check_show(&canvas, &ids(&["a", "b"])), Ok(()));
        assert_eq!(
            check_show(&canvas, &ids(&["a", "zz"])),
            Err(String::from("no card has the id zz"))
        );
        assert_eq!(
            check_show(&canvas, &ids(&["y", "e"])),
            Err(String::from("no card has the ids y, e")),
            "an edge is no card"
        );
        // A card the board leaves off: nothing would be framed.
        assert_eq!(
            check_show(&canvas, &ids(&["a", "far"])),
            Err(String::from("the card far has no place on the board"))
        );
        assert_eq!(
            check_show(&canvas, &ids(&["nowhere", "far"])),
            Err(String::from(
                "the cards nowhere, far have no place on the board"
            ))
        );
        assert!(check_show(&folder.join("gone.canvas"), &ids(&["a"])).is_err());
        let note = folder.join("a.md");
        std::fs::write(&note, "# A").unwrap();
        assert!(check_show(&note, &ids(&["a"])).is_err(), "not a canvas");
        assert_eq!(std::fs::read(&canvas).unwrap(), before, "never changed");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_help_names_both_refusals_of_show() {
        let (_, show) = USAGE
            .rsplit_once("`rature FILE.canvas --show")
            .expect("the help tells of --show");
        let show = show.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            show.contains("An id the canvas does not have"),
            "an unknown id: {show}"
        );
        assert!(
            show.contains("a card with no place on the board"),
            "a card left off the board: {show}"
        );
        assert!(show.contains("nothing moves or opens"), "{show}");
    }

    #[test]
    fn the_help_names_the_writing_guide() {
        assert_eq!(
            parse_all(&["--help-writing"]),
            Command::HelpWriting,
            "not a file to open"
        );
        assert!(USAGE.contains("rature --help-writing"), "{USAGE}");
    }

    /// The README's list of commands, in its Usage, gives each form the help gives, as written.
    #[test]
    fn the_readme_lists_every_command_the_help_gives() {
        let readme = include_str!("../README.md");
        let usage = readme.split_once("\n## Usage\n").expect("a Usage part").1;
        let (_, block) = usage.split_once("```sh\n").expect("its commands");
        let (block, _) = block.split_once("```").expect("their end");
        let forms: Vec<&str> = USAGE
            .lines()
            .take_while(|line| !line.is_empty())
            .map(|line| line.trim_start_matches("usage:").trim())
            .collect();
        assert_eq!(forms[0], "rature [file or folder]");
        assert_eq!(forms.len(), 8, "{forms:?}");
        // Each command on a line of its own.
        let block = format!("\n{block}");
        // The first is shown by examples, a file and a folder.
        assert!(block.contains("\nrature notes.md "), "{block}");
        assert!(block.contains("\nrature docs/ "), "{block}");
        for form in &forms[1..] {
            assert!(
                block.contains(&format!("\n{form} ")),
                "{form} is not in the README's Usage:{block}"
            );
        }
        assert!(block.contains("\nrature --help "), "{block}");
    }

    #[test]
    fn the_version_names_its_channel_and_commit() {
        let number = env!("RATURE_VERSION_NUMBER");
        let channel = env!("RATURE_CHANNEL");
        let rest = version()
            .strip_prefix(&format!("rature {number} ({channel}"))
            .expect("the number, then the channel")
            .to_owned();
        let commit = rest
            .strip_prefix(", ")
            .and_then(|rest| rest.strip_suffix(')'));
        match commit {
            Some(commit) => {
                assert_eq!(commit.len(), 12, "{commit}");
                assert!(commit.bytes().all(|b| b.is_ascii_hexdigit()), "{commit}");
            }
            None => assert_eq!(rest, ")"),
        }
        // A build CI did not make is a local one, at the crate's version.
        if option_env!("RATURE_BUILD_CHANNEL").is_none_or(str::is_empty) {
            assert_eq!(channel, "local");
        }
        if option_env!("RATURE_BUILD_VERSION").is_none_or(str::is_empty) {
            assert_eq!(number, env!("CARGO_PKG_VERSION"));
        }
    }
}
