# AGENTS.md — Rature

Instructions for any coding agent working in this repository. Read this file first.

## Overview

Rature is a small native Markdown reader for Linux, written in Rust on GPUI, that can also edit
in place. It is made for proofreading what someone else wrote, an AI agent most of all: it
follows the file as it is rewritten, shows what changed since it was last read, and lets a word
be corrected where it is read. Keyboard first, no webview. It also shows JSON, YAML, CSV, images
and code.

**The [README](README.md) is the reference for behaviour** (features, keys, config, where it
keeps things, limits); [`docs/releases.md`](docs/releases.md) for versions, CI and releases. This
file is how to work.

## Commands

```
cargo build
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check
```

The last three are CI's `verify` job (`.github/workflows/ci.yml`), on Rust 1.95, the crate's
`rust-version`.

- **Release builds run at low priority, one at a time**: `nice -n 19 cargo build --release`. The
  machine is the maintainer's own, in use while you work: no parallel builds, no stress loops.
- **`RATURE_TIMING=1`** prints the start-up timings on the standard error once the window has
  shown its first frame (`src/timing.rs`), and on a canvas each frame's cost as it is painted
  (`src/canvas_view.rs`). `tools/capture.sh` sets it and prints them: use it rather than opening
  a window (see Testing).

## Where things live

`src/` is flat, one module per file:

| File | What it is |
|---|---|
| `main.rs` | The entry: arguments (`--help`, `--version`, `--new`, `mcp`), the hand-over to a running window, leaving the terminal, starting the window |
| `mcp.rs` | `rature mcp`: an MCP server on stdin and stdout, both eras (2026-07-28 stateless, 2025-11-25 with `initialize`), `canvas_read`, reading and writing only inside its allowed folders; no window |
| `mcp_edit.rs` | `canvas_edit` and `canvas_create`: a call's operations checked, then applied all or none on the disk's canvas under its lock, written once through `canvas_board` |
| `instance.rs` | One window per user: a second `rature` hands its file to the running one over a socket in the runtime folder, and exits |
| `workspace.rs` | The window: its title, the reader, a folder's tree beside it, and the picker over them, the keys given back to what held them when it is dismissed; at launch with nothing asked, the draft written last, else the start page, once the drafts are read off the main thread; a rename or a deletion asked from the tree, confirmed, and followed by the reader and the state; the settings page in their place while it is open |
| `reader.rs` | The file being read: what it shows, where the reading stands, what changed, the search inside it, the block being edited; the view it is shown in, drawn or raw (its text as written, read only), switched by `r` or the bar's button |
| `render.rs` | What the reader shows, built from a file's content: GPUI elements, nothing kept; after a link that leaves Rature, its icon, and its address under `Ctrl`, cut and escaped |
| `spoken.rs` | What assistive technology is told of a note's blocks (`docs/accessibility.md`), free of GPUI's elements: the role, the text and the links of each, bounded; `render.rs` puts it in the page; and of a canvas's cards and edges, which `canvas_view.rs` puts on the board |
| `document.rs` | Markdown parsed (markdown-rs) into blocks and inlines, its links and anchors |
| `html.rs` | The HTML of a Markdown file, free of GPUI: the few elements drawn as what they mean, their tags paired, an HTML block cut at its `<details>` sections; any other stays its source, and nothing is run |
| `live.rs` | A block's Markdown edited where it is read: its marks faint in the text, the caret, the selection, the keys |
| `table.rs` | A Markdown table edited in place, cell by cell, rows and columns added and deleted |
| `list.rs` | A Markdown list edited in place, line by line beside its markers |
| `whole.rs` | The whole note selected by `Ctrl-a` in a block being edited, free of GPUI: what it holds, what the keys that follow do with it, the one undo of its replacement |
| `formats.rs` | What a file is shown as: Markdown, data (JSON, YAML) as a folding tree, CSV as a table, an image, a canvas, or code; or its raw view, its text as written, for the kinds drawn otherwise, read within the same bounds |
| `delimited.rs` | A CSV or TSV file read as a table, free of GPUI: its separator found from its first records, quotes kept whole, what is kept bounded (rows, cells, columns, a cell's bytes, a quote's reach), its numeric columns, its columns' widths in characters, the line under it |
| `canvas.rs` | JSON Canvas 1.0 (Obsidian's `.canvas`), read and written without losing anything: unknown fields, key order and node order kept; a text's revision; where a new card goes, and its default size, or an image's; a file card's path, found from the canvas's folder and written from it; what changed between two canvases, by id and by value, never by text |
| `canvas_ops.rs` | Operations on a canvas by id, replayed on the disk's canvas with a field-by-field three-way merge (the disk wins a conflict), and their inverses for undo |
| `canvas_board.rs` | A canvas being edited: pending operations, undo and redo, each write the disk's text read again and the operations replayed on it, under a lock per canvas in the runtime folder; a new canvas made under the same lock |
| `canvas_edges.rs` | The geometry of a canvas's edges, free of GPUI: the sides they are attached to (the facing ones when left out), their Bézier curve, their arrows, and the pointer's distance to them, the side nearest a point; the board paints them below the cards, with their labels, the hovered one highlighted |
| `canvas_view.rs` | A canvas shown as a board, which the reader draws it on: its camera (pan, zoom around the pointer, kept per file), only the cards in sight built, at a detail that follows the zoom (the whole Markdown, a box and its title, rectangles); cards selected, moved, resized, nudged and deleted on it, made by a double click, their text typed whole in a `LiveBlock`; edges drawn from a handle at the middle of a card's side onto another card, selected by a click, their label typed in a `LiveBlock`, their colour and ends set by their tools, deleted; all through `canvas_board`, written off the main thread; file cards showing their file (red when it is not there), its folder watched, and link cards their address, both opened by a double click or a Ctrl-click; image cards contained and centred, an SVG drawn again at its size once the board rests, a group's background image; an image dropped from outside the window made a file card; the cards and edges in sight told to assistive technology, whatever the zoom draws of them |
| `canvas_files.rs` | The files a canvas's file cards show, read off the main thread: a Markdown file parsed, its links checked from its own folder, and cut to the heading of the card's `subpath` (`#^block`: the whole file); of an image (png, jpeg, svg), its size from its header; a folder or a file not there, broken |
| `canvas_changes.rs` | What changed in a canvas since it was last read, as the board shows it: cards added (green), changed (yellow, the reader's marks inside a text), moved (a dashed outline where they were), deleted (their red ghost), edges likewise; the stops of `]c` `[c`; a card arriving live rises into place; Rature's own writes marked read at once |
| `format.rs` | Formatting on the user's own save (`Ctrl-s`), never on a change made from outside |
| `load.rs` | Reading a file off the main thread: reading, parsing, formulas, link checks, the comparison; only the latest request's result is kept |
| `cache.rs` | Results worked out off the main thread (a diagram, a code block's colours), keyed by their source: pending, done or failed |
| `diff.rs` | "What changed": the file against the file as last read, block by block, word by word inside a changed paragraph |
| `drafts.rs` | Blank notes not saved yet: a Markdown file each in the state folder's `drafts/`, named "Untitled", "Untitled 2"..., listed, dropped when empty, saved at the path the save dialog gives |
| `fsio.rs` | Writes of the files Rature shows and keeps: atomic, never over another program's write, through a link to its file; a file or folder made, renamed (`renameat2`, never over a name) or removed through the folder it is in, opened |
| `files.rs` | What the tree makes, renames and deletes: a name checked and refused in place, then written through its folder opened and checked to be inside the folder shown, never over anything, never on a pipe or a device |
| `trash.rs` | The freedesktop home trash (`$XDG_DATA_HOME/Trash`): `files/` and `info/*.trashinfo`; on another file system, refused so that the window asks before deleting for good |
| `state.rs` | What Rature keeps between runs, in `$XDG_STATE_HOME/rature`, written by a thread of its own |
| `watch.rs` | Watchers (notify): a file through its folder, so a rename over it is seen; the open folders of a tree |
| `tree.rs` | A folder's tree beside the reader, without what `.gitignore` hides, a dot on changed Markdown files; its `+` button and right-click menu, a name typed in place, `F2` and `Delete`; the window's "Open" menu and ⚙ in its header while it is shown |
| `picker.rs` | The pickers: a file by a few letters of its path (`Ctrl-k`), the folder's files listed as the tree shows them, and again as it changes, and matched, both off the main thread; a line of the folder (ripgrep), a heading, a file or folder to open, its recent ones checked off the main thread and shown meanwhile as last checked |
| `start.rs` | The start page, with nothing open: the files and folders read last, and the desktop's file chooser; its lists and the open menu's read off the main thread, the last ones read shown meanwhile |
| `open_menu.rs` | The "Open" menu, with a file open: the start page's drafts, recent files and chooser, a new note, and the settings page; where its button and ⚙ stand, the tree's header while it is shown, else the content's bar |
| `config.rs` | `~/.config/rature/config.toml`, every key optional: read off the main thread at start and again whenever it changes (a file that does not read keeps the config in use); a key set by an edit of the file that keeps its comments, key order and unknown keys (`toml_edit`), written through `fsio` by one thread, one write after the other; a value typed checked against its bounds or the fonts installed; the theme handed to the kit |
| `settings.rs` | The settings page (`Ctrl-,`, the "Open" menu): each key with what it does, its default and a reset, built from the kit's components; a change written, then in use; a value refused said under its field and not written |
| `highlight.rs` | Code colouring, by syntect with two-face's languages, loaded once off the main thread |
| `diagram.rs` | Mermaid diagrams drawn to SVG by merman, off the main thread; `guard` catches the renderer's panics |
| `math.rs` | Formulas drawn to SVG by RaTeX |
| `timing.rs` | The start-up timings asked for with `RATURE_TIMING` |
| `transition.rs` | The move to another file: the page fading in as it rises, the breadcrumb's fade, the tree's highlight sliding; free of GPUI |
| `icons.rs` | The icons Rature adds to the kit's (Lucide) |
| `kit.rs` | What Rature adds to the design system until the kit has it: the link colour, a text field's focus ring |

Besides `src/`:

- `build.rs`: the version `rature --version` prints (`docs/releases.md`, "The version").
- `assets/`: the brand (`assets/brand/`, its PNGs made by `tools/brand.sh`), the fonts' licence,
  the Mermaid syntax for highlighting.
- `packaging/linux/`: the desktop entry and the icon, installed by `install.sh` and packaged by
  `tools/package.sh`.
- `examples/weather-station/`: a small invented project that covers every view (Markdown with
  links, a broken one, an alert, a table and footnotes; CSV, JSON, YAML, an image, code).
- `tools/`:
  - `capture.sh`: the window captured into a PNG, in a nested headless Weston;
  - `screenshots.sh`: the README's images made again from the example, through `capture.sh`;
  - `a11y-tree.py`: the window's accessibility tree printed, from a nested headless Weston and a
    private bus (`docs/accessibility.md`, "Testing it again");
  - `xkeys.py`: keys typed, clicks, the wheel and drags into the nested display of these;
  - `canvas-gen.sh`: canvases of any number of cards, for measuring the board;
  - `brand.sh`: the brand's PNGs from its SVGs;
  - `version.sh`, `changelog.sh`, `package.sh`: the version, the notes and the archive of a
    build (`docs/releases.md`);
  - `commit-message.sh`: the Angular convention of "Commits" checked, on a message or a range;
  - `test-install.sh`: `install.sh` run against fake releases from a local server, in temporary
    `HOME` and XDG folders.
- `.github/workflows/`: `ci.yml`, `release.yml`, `alpha-cleanup.yml`, `beta-cleanup.yml`,
  `forward.yml`, `backport.yml` (`docs/releases.md`).

## Rules of the code

- **Rature writes nothing next to the files it reads.**
- **Its state goes only to `$XDG_STATE_HOME/rature`**, the folder `0700`, its files `0600`.
- **Every write of a user's file goes through `fsio`**: atomic (a new file renamed over the old
  one), never over what another program wrote since the file was read.
- **Parsing and any other slow work stay off the main thread**; the main thread only puts the
  result in place.
- **Linux only.**
- Never `panic = "abort"`: `diagram::guard` relies on catching the renderer's panics.
- Code, identifiers, comments and docs are in English. Rust 2024. A comment says why, not what.
- Touch only what the task needs; match the existing style.
- A new dependency of weight is said in the pull request.

## Testing

- **Tests never use the real config, state or home**: a temporary `HOME` and temporary XDG
  folders.
- **Never open a window on the user's screen.** No test opens one (GPUI's tests use its own test
  platform). A screenshot, or a look at the running window, goes through `tools/capture.sh`: a
  nested headless Weston with its own bus, `HOME` and XDG folders, never the user's session. What
  assistive technology is told is read with `tools/a11y-tree.py`, isolated the same way.

## Branches and releases (non-negotiable)

See `docs/releases.md`, "Branches", "First publication", "Releasing" and "Stable lines".

- **`dev` is the integration branch and the default branch.** A branch starts from `origin/dev`,
  as `feat/<n>-<topic>` or `fix/<n>-<topic>` (`<n>` the issue), and its pull request targets
  `dev`. **These two prefixes are the only ones**, whatever the commit's type: a documentation
  change goes on `feat/<n>-<topic>` or `fix/<n>-<topic>`, and its squash keeps its `docs(...)`
  type.
- **No `feat/` or `fix/` branch is pushed or deleted before `dev` is GitHub's default branch**:
  until then the alpha cleanup does not run and the release cannot be started. The order of the
  first publication is in `docs/releases.md`, "First publication".
- **Never commit, merge, rebase, push or force-push on `main` or `dev` directly.** On one of them,
  create a branch first.
- **`dev` is reached by the squash of a pull request only.** The title is a plain Angular
  subject, since it becomes the commit, and CI checks it with the branch's commits
  (`tools/commit-message.sh`); the description ends with `Closes #<n>`.
- **A push to a `feat/` or `fix/` branch runs nothing by itself**: its pull request's run checks
  it, and publishes its alpha once that run's `verify` passed. Each squash into `dev` publishes a
  beta. A branch's alphas are deleted with it.
- **`stable/X.Y` is the fix line of a released `X.Y`** (`docs/releases.md`, "Stable lines"): it
  takes only fixes already merged into `dev`, brought by the label `backport X.Y` on their pull
  request (`backport.yml`) or, when that does not apply, by hand on `backport/<pr>-X.Y` from
  `origin/stable/X.Y`, its pull request merged by squash. Its pushes publish `X.Y.Z-rc.N`;
  `release.yml`, started from `dev` with `branch=stable/X.Y`, tags its release without moving
  `main`. `Release-As` is refused there.
- **`main` gets no squash and no merge commit.** The release pull request `dev → main` is opened
  for review, and the `Release` workflow (`release.yml`, run from `dev`), not the merge button,
  closes it by moving `main` forward to a commit of `dev`.
- **`next/X.Y` is the version after `dev`'s** (`docs/releases.md`, "The next version"): work
  aimed at it starts from `origin/next/X.Y` and its pull request targets `next/X.Y`, merged by
  squash; `dev` reaches it by `forward.yml` alone, and a `forward/*` pull request is merged with a
  merge commit. A commit of `next/*` is never released.
- **No tag is pushed by hand**: CI makes them.
- **The version is computed from the commits' types**: `feat` bumps the minor, `fix` and `perf`
  the patch, a `!` after the type or a `BREAKING CHANGE:` footer the major, each one level less
  before 1.0. So a type is chosen for what the change does. A `Release-As: X.Y.Z` footer in a
  squash's body raises the next version.

## Commits

- The Angular convention: `<type>(<scope>): <subject>`, **the scope required**, the subject
  starting lowercase, with no final period, 72 characters at most. `tools/commit-message.sh`
  checks it in CI, on the new commits and the pull request's title.
- Types: `feat`, `fix`, `refactor`, `perf`, `style`, `test`, `docs`, `chore`, `build`, `ci`.
- Scopes: `reader`, `edit`, `changes`, `files`, `state`, `theme`, `ui`, `start`, `workspace`,
  `tree`, `picker`, `render`, `code`, `highlight`, `diagram`, `math`, `images`, `canvas`, `mcp`,
  `drafts`, `instance`, `watch`, `fsio`, `config`, `timing`, `robustness`, `tools`, `install`,
  `release`, `ci`, `repo`, `brand`, `readme`, `assets`.
- **The list of scopes is closed**: the commit-message check reads it from the line above. A new
  scope is added to it in the same pull request as its first commit.
- **Subjects and bodies are in English**: the release notes are made from them. The history
  before 0.1 is in French; everything from now on is in English.
- One intent per commit. No `wip` commit. Published history is never rewritten.

## Public repository

This repository is public. No private path, host, account or token goes into the code, an
issue, a pull request, a commit or an example. Examples use invented data.

## When done

Run the four checks of Commands (`cargo build`, `cargo test --locked`,
`cargo clippy --all-targets --locked -- -D warnings`, `cargo fmt --check`), plus the checks the
issue asks for, and report their real output. If something fails, say so; don't claim green.
