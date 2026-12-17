mod cache;
mod canvas;
mod canvas_board;
mod canvas_changes;
mod canvas_cli;
mod canvas_cli_edit;
mod canvas_edges;
mod canvas_files;
mod canvas_ops;
mod canvas_view;
mod config;
mod diagram;
mod diff;
mod document;
mod drafts;
mod files;
mod format;
mod formats;
mod fsio;
mod highlight;
mod icons;
mod instance;
mod kit;
mod list;
mod live;
mod load;
mod math;
mod picker;
mod reader;
mod render;
mod start;
mod state;
mod table;
mod timing;
mod transition;
mod trash;
mod tree;
mod watch;
mod workspace;

use std::ffi::OsString;
use std::io::IsTerminal as _;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::time::Instant;

use futures::StreamExt as _;
use gpui_kit::*;

use instance::Ask;

/// Set on the copy of Rature that runs the window, so it does not leave the terminal again.
const FOREGROUND: &str = "RATURE_FOREGROUND";

const USAGE: &str = "usage: rature [file or folder]
       rature --new
       rature canvas read|edit|create FILE ...
       rature --version

Reads Markdown (and JSON, YAML, CSV, images, code) and follows its changes.
`rt` is the same. Keys: see the README, or `f` `s` `o` `t` `Ctrl-f` `]c` `m` `i` `e` `q` in the
window.

`rature --new` (`-n`), or `Ctrl-n` in the window, opens a blank note tied to no file: `Ctrl-s`
saves it where the dialog says. Until then it is a draft, kept in Rature's state folder as it is
typed, opened again at the next launch, and listed on the start page.

`rature canvas` reads, changes and makes canvases (.canvas) from the command line, in JSON
(`rature canvas --help`): no window opens. A file named `canvas` opens as `./canvas`.";

/// What `--version` prints: the version, the channel and the commit (`build.rs`).
fn version() -> String {
    format!("rature {}", env!("RATURE_VERSION"))
}

fn main() {
    // A canvas read or changed: no window, no hand-over to one, the terminal kept.
    let mut args = std::env::args_os();
    if args.nth(1).is_some_and(|arg| arg == "canvas") {
        std::process::exit(canvas_cli::main(args));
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
    let ask = match parse(std::env::args_os().nth(1)) {
        Command::Help => {
            println!("{USAGE}");
            return;
        }
        Command::Version => {
            println!("{}", version());
            return;
        }
        Command::Unknown(command) => {
            eprintln!(
                "rature: unknown command {command}: canvases are read and changed with `rature canvas` (a file named {command} opens as ./{command})\n{USAGE}"
            );
            std::process::exit(2);
        }
        Command::Window(Ask::Open(path)) => {
            Ask::Open(std::fs::canonicalize(&path).unwrap_or_else(|error| {
                eprintln!("rature: {}: {error}", path.display());
                std::process::exit(1);
            }))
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

    // Read while GPUI starts its platform, which takes far longer: the window needs it only then.
    let state = std::thread::Builder::new()
        .name("rature-state-load".into())
        .spawn(|| {
            // Before any draft is open: a note just made is empty too.
            drafts::prune();
            state::State::load()
        });
    let application = gpui_kit::application().with_assets(icons::Assets);
    timing::mark("application created (platform up)");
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
        cx.set_global(timing::time("config loaded", config::Config::load));
        // Every animation, the design system's and Rature's own, asks this flag. Set here, after
        // the design system's init, it is ours: the desktop's later readings leave it alone.
        if !cx.global::<config::Config>().motion {
            cx.set_reduce_motion(true);
        }
        cx.set_global(timing::time("state loaded", || match state {
            Ok(loading) => loading
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => state::State::load(),
        }));
        cx.background_executor()
            .spawn(async { timing::time("syntect warmed (off the main thread)", highlight::warm) })
            .detach();
        timing::time("keys bound", || {
            reader::bind_keys(cx);
            canvas_view::bind_keys(cx);
            live::bind_keys(cx);
            list::bind_keys(cx);
            table::bind_keys(cx);
            tree::bind_keys(cx);
            picker::bind_keys(cx);
            start::bind_keys(cx);
            workspace::bind_keys(cx);
        });
        let bounds = Bounds::centered(None, size(px(1180.), px(900.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("rature".into()),
            ..Default::default()
        };
        timing::mark("open_window called");
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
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
            let workspace = timing::time("workspace made", || {
                cx.new(|cx| workspace::Workspace::new(window, cx))
            });
            timing::time("workspace opened its path", || {
                workspace.update(cx, |workspace, cx| workspace.launch(ask, window, cx))
            });
            let reader = workspace.read(cx).reader().clone();
            // The file asked for is read off the main thread: the timings wait for it too.
            timing::expect(1 + usize::from(reader.read(cx).path().is_some()));
            window.on_window_should_close(cx, move |_, cx| {
                reader.update(cx, |reader, cx| reader.put_down(cx));
                cx.global::<state::State>().save();
                state::flush();
                cx.quit();
                true
            });
            workspace
        });
        timing::mark("open_window returned (its first draw done)");
        let (window, workspace) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("rature: the window cannot open: {error}");
                cx.quit();
                return;
            }
        };
        let (tell, mut asked) = futures::channel::mpsc::unbounded();
        if let Err(error) = instance::serve(&socket, move |ask| {
            let _ = tell.unbounded_send(ask);
        }) {
            eprintln!("rature: other windows will open beside this one: {error}");
        }
        cx.spawn(async move |cx| {
            while let Some(ask) = asked.next().await {
                let _ = window.update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| match ask {
                        Ask::Window => {}
                        Ask::Open(path) => workspace.open(Some(path), window, cx),
                        Ask::New => workspace.new_note(window, cx),
                    });
                    window.activate_window();
                });
            }
        })
        .detach();
    });
}

/// What the command line asks for, `canvas` put aside.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Help,
    Version,
    /// A command Rature no longer has.
    Unknown(&'static str),
    /// The window, with what it is asked to show.
    Window(Ask),
}

/// What the first argument asks for; a path as it was typed.
fn parse(arg: Option<OsString>) -> Command {
    match arg.as_deref().and_then(|a| a.to_str()) {
        Some("-h" | "--help") => Command::Help,
        Some("-V" | "--version") => Command::Version,
        Some("-n" | "--new") => Command::Window(Ask::New),
        // The MCP server, which `rature canvas` replaced.
        Some("mcp") => Command::Unknown("mcp"),
        _ => Command::Window(arg.map_or(Ask::Window, |arg| Ask::Open(PathBuf::from(arg)))),
    }
}

/// The arguments that ask the window, started on its own, for `ask`.
fn arguments(ask: &Ask) -> Vec<OsString> {
    match ask {
        Ask::Window => Vec::new(),
        Ask::Open(path) => vec![path.clone().into_os_string()],
        Ask::New => vec!["--new".into()],
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui_kit's own `test` attribute would come with it.
    use super::{Ask, Command, arguments, parse, version};
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn new_asks_for_a_blank_note_and_is_passed_on_as_it_came() {
        let parsed = |arg: Option<&str>| parse(arg.map(OsString::from));
        assert_eq!(parsed(Some("--new")), Command::Window(Ask::New));
        assert_eq!(parsed(Some("-n")), Command::Window(Ask::New));
        assert_eq!(parsed(None), Command::Window(Ask::Window));
        assert_eq!(parsed(Some("-h")), Command::Help);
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
        // A file named like the option is reached as `./--new`.
        assert_eq!(
            parsed(Some("./--new")),
            Command::Window(Ask::Open(PathBuf::from("./--new")))
        );
        // The window started on its own is asked the same.
        for ask in [Ask::New, Ask::Window, Ask::Open("/notes/a.md".into())] {
            let again = arguments(&ask).into_iter().next();
            assert_eq!(parse(again), Command::Window(ask));
        }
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
