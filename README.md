<p align="center">
  <img src="assets/brand/icon.svg" alt="Rature" width="96">
</p>

<h1 align="center">Rature</h1>

<p align="center"><em>Read what changed, and fix it where you read it.</em></p>

Rature is a small native Markdown reader for Linux that you can also edit in place. It is made
for proofreading what someone else wrote, an AI agent most of all: it follows the file as it is
rewritten, shows what changed since you last read it, and lets you correct a word right where
you read it. Keyboard first, no webview.

<table>
  <tr>
    <td width="33%"><img src="docs/images/start.png" alt="The start page: recent files and folders, and buttons to open one"></td>
    <td width="33%"><img src="docs/images/folder.png" alt="A folder: its tree on the left, its README on the right"></td>
    <td width="33%"><img src="docs/images/changed.png" alt="A file rewritten since the last read: added, changed and removed blocks"></td>
  </tr>
  <tr>
    <td align="center">Started with nothing open</td>
    <td align="center">A folder and its README</td>
    <td align="center">What changed since the last read</td>
  </tr>
</table>

## Features

**Reading**

- Tables, task lists, footnotes, YAML front matter, GitHub alerts, highlighted code with a copy
  button, Mermaid diagrams, and math, inline and display.
- The HTML most used in notes is drawn as what it means: `<details>` is a section folded under its
  `<summary>` (unless written `open`), opened and closed by a click on it or by `za`; `<br>`,
  `<kbd>`, `<sub>`, `<sup>`, `<mark>`, `<u>` and `<s>`; `<a href>` and `<img src>` as Markdown's
  links and images. Comments are hidden. Anything else shows as its source, and nothing is run.
- Parsing, formulas, diagrams, highlighting, link checks and diffs are worked out in the
  background; only the blocks in sight are built.
- Your reading position is kept for each file.

**What changed**

Off by default: a Markdown file or a canvas read again shows as it is now, with no mark.
`changes = true` in the config turns it on.

- Compared block by block with the last time you read the file, or with git `HEAD` (`D`): new
  blocks in green, changed ones in yellow with their changed words, removed ones struck in red.
- The first opening takes a snapshot. Leaving the file (for another one, or by quitting) marks
  what you saw as read; `m` does it at once.
- In a folder, a dot in the tree marks the Markdown files changed since you last read them.

**Editing in place**

- Click a block, or press `i` for the block at the top, and type. The block still looks as it
  reads: a Markdown mark (`##`, `**`, backticks, a link's address) shows, faint, only where the
  caret touches it.
- Tables keep their grid: each cell is edited in place, `Tab` moves to the next one, and rows and
  columns are added or deleted from the toolbar over the table or with `Alt-Shift` and an arrow,
  `Backspace` or `Delete`.
- Lists keep their markers: `Enter` starts the next item (or leaves the list on an empty one),
  `Tab` and `Shift-Tab` nest and un-nest, `Backspace` at an item's start removes its bullet, a
  click ticks a task box.
- Saved 800 ms after you stop typing. `Ctrl-s` saves and formats (Markdown with dprint, JSON
  pretty-printed).
- Writes are atomic: a new file is renamed over the old one, its permissions kept, and a
  symbolic link is followed to its file. If another program wrote the file in the meantime, it is
  not overwritten: a Markdown block is merged into the new text, otherwise what you typed goes to
  the clipboard.

**Blank notes**

- `Ctrl-n` (anywhere in the window), `rature --new`, or the start page's "New note" opens a
  blank Markdown note tied to no file, "Untitled" (then "Untitled 2"...), ready to type in.
- `Ctrl-s` saves it where the desktop's save dialog says, `.md` proposed: it becomes that file,
  followed, listed among the recent ones, like any file you open. `Ctrl-Shift-s` saves any text
  file as a copy elsewhere, the window following the copy.
- Until then it is a draft, kept in Rature's state folder as you type (never next to your files)
  with no question on closing. The draft written last opens again at the next launch, and the
  start page lists them all above the recent files. An empty one is dropped; a saved one goes.
  `Shift-Delete`, or the bin in the bar, throws a draft away for good, once confirmed.

**Other formats**

- JSON and YAML as foldable trees, CSV as a table, images: read only.
- A CSV file's separator (`,`, `;`, tab or `|`) is found from its first rows, quotes kept whole;
  a `.tsv` file is split on tabs. Each column is as wide as its content, within bounds, and a
  numeric one (`1,5`, `2.25`, `-3`, `40 %`) is aligned right. The head stays in sight as the rows
  scroll, and the table scrolls sideways. A cell cut to its column is read whole by hovering it,
  or by clicking it: it shows under the table until clicked again or `Esc`. The line under the
  table gives its rows, its columns and its separator.
- Code opens in an editor, highlighted by its extension.
- A file drawn as something else than its text (Markdown, JSON, YAML, CSV, an SVG image, a
  canvas) also has a raw view: its text exactly as it is written, in the code font, with its own
  line breaks, wrapped at the window's width, highlighted, to select and copy. `r`, or the button
  in the bar, switches between the two views, and each file opens in the one it was left in. The
  raw view is read only, and reads the file within the same bounds. A binary image has none; code,
  TOML and plain text are shown as their text already.
- Text that is not valid UTF-8 is shown read only. Binary files and text files over 10 MB are not
  opened; `e` hands them to nvim.

**Navigation and search**

- A folder opens with its tree beside the page (left or right), without what `.gitignore`
  ignores, and shows its README. A click on the folder's name at the top of the tree, or its
  `⋯` button, copies its path or opens it in the file manager.
- New notes, canvases and folders from the tree: its `+` button, or a right click on a folder
  or under the rows. The name is typed in place (`.md` and `.canvas` are added); a note opens
  to be written, a canvas as an empty board. A right click on a file or a folder renames it
  (`F2`) or deletes it (`Delete`): once confirmed, it goes to the desktop's trash, whence it can
  be restored. On another file system than the trash, the dialog says it is removed for good
  instead. A renamed file stays open where you were; links to it are not rewritten.
- Relative links to files and anchors, back and forward, an outline of the headings. Broken links
  show in red. Clicking a heading copies its link (`file.md#slug`).
- A plain click on a link edits it like any text; `Ctrl`-click follows it, and the pointer turns
  to a hand over a link only while `Ctrl` is held. Over an image it is an arrow, a hand with
  `Ctrl` held: `Ctrl`-click follows the link it sits in, or opens the image. Outside Rature, only
  `http`, `https` and `mailto` links open.
- A link that leaves Rature (`http`, `https`, `mailto` or any other scheme, whether it opens or
  not) shows an arrow out of a box after its text, which goes to the next line with its last
  word. With `Ctrl` held over it, a tooltip shows its address, cut in its middle when it is
  long, and characters that would not show (controls, right-to-left marks) written as their
  `%XX` bytes. Links to files, anchors and canvases show none, nor does a block being edited.
- Search in the file (`Ctrl-f`), across the folder with ripgrep (`s`), or find a file by a few
  letters of its path (`Ctrl-k`, or `f`): `ca tes` finds `canvas/test.canvas`. It lists the files
  the tree shows, in closed folders too, the ones read last first until you type; with a file
  opened alone, those of its folder.

**Live reload**

- Written in place or replaced by a rename, as agents do, the file is read again and you stay
  where you were.

**Themes**

- The colours of [gpui-design-system](https://github.com/KristenJestin/gpui-design-system), or,
  on [Omarchy](https://omarchy.org) (an Arch Linux and Hyprland setup), its current theme,
  followed live: a theme change cross-fades the window, and formulas and diagrams are drawn again
  in the new colours.

## Install

Rature is installed from a built release: no Rust, no build, no root.

```sh
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/main/install.sh | sh
```

Until the first stable release, take the script from `dev` (`…/rature/dev/install.sh`), or the
line a release's notes give. The same script runs from a clone as `./install.sh`.

Requirements:

- Linux x86_64, with `curl`, `tar`, `sha256sum` and GNU `sort`.
- The window's system libraries: fontconfig, freetype, xkbcommon (and xkbcommon-x11),
  wayland-client or libxcb, and a Vulkan loader with a driver.
- Optional: [ripgrep](https://github.com/BurntSushi/ripgrep) (`rg`) to search a folder, and
  `nvim` with `xdg-terminal-exec` for the `e` key.

It downloads the release's archive, checks its SHA-256 sum (a wrong one installs nothing),
installs it as `~/.local/bin/rature`, with `rt` as a link to it, and adds Rature to the
application launcher (its desktop entry and icon go to `$XDG_DATA_HOME`). Then it prints
`rature --version`. Run it again to update; a window already open keeps the former version until
it is closed.

Three channels (see [docs/releases.md](docs/releases.md)):

```sh
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/main/install.sh | sh                          # stable
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/dev/install.sh | sh -s -- --channel beta       # dev's last build
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/dev/install.sh | sh -s -- --channel alpha --branch feat/12-search
```

| Option | |
|---|---|
| `--channel stable\|beta\|alpha` | the channel, `stable` by default |
| `--branch <name>` | the branch whose alpha to install; required by `alpha` |
| `--version X.Y.Z[-pre]` | that release exactly, of any channel; not with `--channel` or `--branch` |
| `--no-rt` | install without the `rt` link |
| `--uninstall` | remove what it installed; config and state are kept |
| `--help` | show the options |

If `~/.local/bin/rt` already exists and is not Rature's link, the install stops before
downloading anything and leaves it alone: remove it, or use `--no-rt`.

## Usage

```sh
rature notes.md     # a file
rature docs/        # a folder: its tree and its README
rt notes.md         # the same, shorter
rature --new        # a blank note (or -n)
rature --version    # the version, its channel and its commit
```

The window opens and the terminal is given back. There is one window per user: opening another
file, or a blank note, while Rature runs sends it to that window. Started without a file (from
the launcher, say), Rature opens the draft written last if one is kept, else lists the drafts and
the recent files and folders, with a new note and buttons to the desktop's file chooser. With a
file open, the "Open" menu offers the same: the drafts, the recent files and folders (the one
shown left out), a new note, and a file or a folder through the chooser. Its button, with the
settings' ⚙ beside it, stands in the tree's header, beside `+` and `⋯`; with no tree (a file
opened alone) or the tree hidden, both are in the bar over the page, beside the path.
The window's title is the name of the file shown, or of the folder when no file is, then
` — Rature`; `Rature` alone on the start page.
The recent ones are what you opened this way, or from the command line, `O` or a save under a
new name: a file you go to from the folder or the file shown (its tree, `f`, `s`, a link, back
and forward) stays out of them, and leaves the folder where it is. Both lists are read without
holding the window: on a slow disk, the page and the menu show them as last read, or only what
opens something else, until they are read again. So are the drafts at launch, the window empty
until they are, and the recent ones `O` lists, shown meanwhile as the last `O` found them.

## Keys

**Reading**

| Keys | Action |
|---|---|
| `j` `k`, `Down` `Up` | line down, up |
| `Ctrl-d` `Ctrl-u` | half a page down, up |
| `Space`, `PageDown` | a page down |
| `Shift-Space`, `PageUp`, `Ctrl-b` | a page up |
| `gg` `G`, `Home` `End` | top, bottom |
| `Ctrl-o` `Ctrl-i`, `Alt-Left` `Alt-Right` | back, forward |
| the mouse's back and forward buttons | back, forward, from anywhere in the window: the page, the tree, a canvas |
| `o` | outline |
| `Ctrl-=` (or `Ctrl-+`) `Ctrl--` `Ctrl-0` | zoom in, out, reset |
| `zM` `zR` | fold, unfold every JSON or YAML node, or every `<details>` section of a note |
| `za` | open or close the first `<details>` section in sight |
| `r` | the file's raw text, or back to the view it is drawn in (a canvas too) |
| `e` | open the file in nvim, in a new terminal (`xdg-terminal-exec`) |
| `q` | quit |

**Search and open**

| Keys | Action |
|---|---|
| `Ctrl-f`, `n` `N`, `Esc` | search the file, next and previous hit, clear |
| `Ctrl-k`, `Ctrl-p`, `f` | find a file in the folder (with nothing open: open one); the first two from anywhere in the window |
| `s`, `Ctrl-Shift-f` | search the folder (ripgrep) |
| `O` | open a recent file or folder, or a path (`Tab` completes it) |
| in a picker (`Ctrl-k` `s` `o` `O`): `Up` `Down`, `Ctrl-p` `Ctrl-n`, `Ctrl-k` `Ctrl-j`, `Esc` | previous, next, close (the keys go back where they were) |
| on the start page: `j` `k`, `Enter` or `l`, `n` | move, open, new note |
| `Ctrl-n` | a blank note, from anywhere in the window |
| `Ctrl-,` | the settings page, from anywhere in the window (or the ⚙ button beside "Open"); again, or `Esc`, goes back |
| the "Open" menu, `Esc` | a draft, a recent file or folder, a new note, the file chooser, the settings; close |
| in the "Open" menu: `j` `k`, `Down` `Up`, `Ctrl-n` `Ctrl-p`, `Enter` | next, previous, open |

**What changed** (with `changes = true`)

| Keys | Action |
|---|---|
| `]c` `[c` | next, previous change |
| `m` | mark read |
| `D` | compare with the last read, or with git `HEAD` |

**Editing**

| Keys | Action |
|---|---|
| `i`, click | edit a block |
| `Esc`, `Ctrl-Enter` | stop editing |
| `Ctrl-z`, `Ctrl-Shift-z` or `Ctrl-y` | undo, redo |
| `Ctrl-a` | select the whole note: `Ctrl-c` `Ctrl-x` copy or cut its Markdown, typing replaces it (`Ctrl-z` undoes what was typed, then brings the note back), an arrow ends the selection |
| `Ctrl-s` | save and format; a blank note: save it as a file, through the dialog |
| `Ctrl-Shift-s` | save as another file, which the window follows |
| `Shift-Delete` | throw the draft shown (or selected on the start page) away, once confirmed |
| table: `Tab` `Shift-Tab` | next, previous cell |
| table: `Alt-Shift` and an arrow | add a row above or below, a column left or right |
| table: `Alt-Shift-Backspace`, `Alt-Shift-Delete` | delete the row, the column |
| list: `Tab` `Shift-Tab` | nest, un-nest the item |

**Folder tree**

| Keys | Action |
|---|---|
| `t` | show or hide the tree (or the button at the corner of the bar) |
| `Ctrl-h` `Ctrl-l` | focus the tree, the page |
| `j` `k` (or arrows) | move |
| `l`, `Enter`, `Right` | open |
| `h`, `Left` | close |
| `gg` `G` | first, last |
| `F2` | rename the file or folder selected; `Enter` or a click elsewhere gives the name, `Esc` leaves it |
| `Delete` | move the file or folder selected to the trash, once confirmed |
| right click, `+` | a new note, canvas or folder; rename, delete |

## Config

`~/.config/rature/config.toml` (or under `$XDG_CONFIG_HOME`). Every key is optional; these are
the defaults:

```toml
theme = "desktop"        # or "dark", "light": the desktop's theme (Omarchy's), or Rature's own
tree = "left"            # or "right": where a folder's tree stands
tree_width = 260
column = 760             # the reading column's width
font = "Geist"           # the text; Geist and Geist Mono are bundled
code_font = "Geist Mono"
font_size = 16
changes = false          # true: a file or canvas read again shows what changed since
motion = true            # false: nothing animates, everything shows in its final state at once
```

Opening another file fades its page in as it rises into place, and the tree's highlight slides
to it. `motion = false` turns off these and every other animation: blocks and cards arriving,
folders opening and closing, fades and slides. Left on, the desktop's wish for reduced motion is
followed.

`theme = "desktop"` follows Omarchy's current theme as it changes; elsewhere, or with a theme
Rature cannot use, the window shows its own dark colours. `"dark"` and `"light"` are Rature's own,
whatever the desktop.

The settings page (`Ctrl-,`, the ⚙ button beside "Open", or "Settings" in the "Open" menu) shows every key with what it does and its default, and "Reset" brings a key back to
it. A change is in use at once: it is written into `config.toml` as an edit of that one value, so
the file's comments, the order of its keys and the keys Rature does not know stay as they are; a
link to the file is written through.
A value refused says why under its field and is not written: a font that is not installed, a
width or a size out of its bounds (tree 120 to 800 pixels, column 320 to 2400, text 8 to 48). The
file edited by hand while the window is open is read again; one that does not read keeps the
settings in use, and the page says why. A file over 64 KB, or not UTF-8, is neither read nor
written.

## Where it keeps things

Rature writes nothing next to the files you read. Besides its config, it keeps its state in
`$XDG_STATE_HOME/rature` (`~/.local/state/rature` by default): reading positions, the files left
in their raw view, recent files and folders, the files shown last, a snapshot of each file as you
last read it, which "what changed" compares to, and the drafts of the blank notes not saved yet
(`drafts/`, one Markdown file each).

- The folder is readable by you alone (`0700`, its files `0600`), so a copy of a private note
  stays private.
- It does not grow for ever: snapshots are kept for the 500 most recent files and 90 days at
  most, reading positions for 1000 files and 90 days, and so are the files left raw. Drafts stay
  until saved or discarded; an empty one goes, and one is always drawn when it opens.
- The files shown last are the last 200 files shown and folders opened, however you reached
  them: `f` lists them first, and a blank note's save dialog opens in the folder of the latest.
  A file or folder renamed in the tree is followed; one deleted there is forgotten.

## Limits

- The file finder lists the first 50,000 files of a folder and shows the 200 best matches.
- Linux only: one window per user through a Unix socket, the XDG file chooser, nvim through
  `xdg-terminal-exec`.
- Editing is per block. A heading or a list item shows its marks while you edit it, so its text
  shifts by their width. `Enter` splits a block only once it is saved.
- A `<details>` section is one block: edited whole, as its source, and shown old and new when
  something in it changed. Text in it with no blank line after its tags is read as HTML, not as
  Markdown. A comment, never shown, is edited in the raw file (`e`).
- "What changed" covers Markdown files only. A paragraph holding math is shown old and new, not
  word by word. Your own edits count as changes until you mark the file read.
- A JSON or YAML value stays on one line: a long value scrolls sideways. A CSV cell stays on one
  line too, its line breaks shown as `↵`, cut to its column (40 characters at most): hovering or
  selecting it shows it whole. Columns are sized by counting characters, not measuring them.
- A CSV file shows its first 100,000 rows, 1,000,000 cells and 256 columns, and 4 KB of each
  cell; the line under the table says what is left out. A quote not closed within 64 KB is read
  as a plain character.
- A raw view opens at its top and keeps no reading position of its own: an anchor or a line of
  the folder search does not scroll it, and the drawn view's position stays as it was. It shows
  no change marks; back in the drawn view, they are there again. `Ctrl-f` does not search it.

## Development

Building from source needs a Rust toolchain, 1.95 or later, and the window's system libraries
with their headers:

```sh
cargo test
cargo build --release              # target/release/rature
```

To use your build in place of the installed one, copy it beside it then rename it over it (a
running window keeps its own file), after `./install.sh` once for `rt` and the launcher's entry:

```sh
install -m 0755 target/release/rature ~/.local/bin/.rature.new && mv -f ~/.local/bin/.rature.new ~/.local/bin/rature
```

[`tools/test-install.sh`](tools/test-install.sh) runs `install.sh` against fake releases served
on `127.0.0.1` (it needs `python3`), in a temporary home: never GitHub, never your `~/.local`.
`TEST_SH=dash tools/test-install.sh` runs it under another shell.

CI checks every push and pull request, and publishes a build of `main` (stable), `dev` (beta)
and each `feat/` or `fix/` branch (alpha): see [docs/releases.md](docs/releases.md).

[`examples/weather-station/`](examples/weather-station/) is a small invented project that
covers every view: Markdown with links, a broken one, an alert, a table and footnotes, plus CSV,
JSON, YAML, an image and code.

[`tools/capture.sh`](tools/capture.sh) captures the window into a PNG, inside a nested headless
Weston with its own `HOME` and XDG folders, never your session:

```sh
tools/capture.sh examples/weather-station out.png
```

Environment variables tune it: `KEYS` types keys into the window first, `THEN` runs a command
afterwards (to change the file, say), `STATE` starts from a given state folder, `OMARCHY=1` uses
a copy of the current Omarchy theme, `W` and `H` set the size. It needs `weston` (with
Xwayland), `weston-screenshooter`, `dbus-daemon` and ImageMagick.

[`tools/a11y-tree.py`](tools/a11y-tree.py) prints what assistive technology is told of the window,
isolated the same way: see [docs/accessibility.md](docs/accessibility.md), "Testing it again".

[`tools/screenshots.sh`](tools/screenshots.sh) makes the images of this README again from the
example, through `capture.sh`. It needs a release build.

## Built with

Rust and [GPUI](https://github.com/zed-industries/zed), Zed's UI framework, through
[gpui-kit](https://crates.io/crates/gpui-kit). The window is built from
[gpui-design-system](https://github.com/KristenJestin/gpui-design-system), shared with the
author's agent runner, Flottille: its colours, fonts, icons, components and motion. Markdown is
parsed by [markdown-rs](https://github.com/wooorm/markdown-rs) and drawn by Rature's own
elements; Mermaid diagrams by [Merman](https://crates.io/crates/merman) and math by
[RaTeX](https://crates.io/crates/ratex-svg), both to SVG; code highlighted by
[syntect](https://github.com/trishume/syntect) with [two-face](https://crates.io/crates/two-face);
diffs by [similar](https://crates.io/crates/similar); files followed by
[notify](https://github.com/notify-rs/notify); the file finder matched by
[nucleo](https://github.com/helix-editor/nucleo); Markdown formatted by
[dprint](https://dprint.dev).

## License

Rature is free software under the GNU Affero General Public License, version 3 only
(`AGPL-3.0-only`). See [LICENSE](LICENSE).

The default fonts, Geist and Geist Mono, are by
[The Geist Project Authors](https://github.com/vercel/geist-font), under the SIL Open Font
License 1.1. They are embedded through gpui-design-system; the licence text is kept in
[assets/fonts/OFL.txt](assets/fonts/OFL.txt).
