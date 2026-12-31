# AGENTS.md — Rature

Instructions for any coding agent working in this repository. Read this file first.

## Overview

Rature is a small native Markdown reader for Linux, written in Rust on GPUI, that can also edit
in place. It is made for proofreading what someone else wrote, an AI agent most of all: it
follows the file as it is rewritten, shows what changed since it was last read, and lets a word
be corrected where it is read. Keyboard first, no webview. It also shows JSON, YAML, CSV, images,
code, and HTML files as their page, rendered by Servo (`crates/gpui-servo`).

**The [README](README.md) is the reference for behaviour** (features, keys, config, where it
keeps things, limits); [`docs/releases.md`](docs/releases.md) for versions, CI and releases;
[`docs/writing.md`](docs/writing.md), the writing guide, for what Rature draws of a note or a
canvas written for it, each of its examples checked by a test (`src/writing.rs`). This file is
how to work.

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
| `main.rs` | The entry: arguments (`--help`, `--help-writing`, `--version`, `--new`, `canvas`, `comment`, `events`, `FILE --show IDS` with the ids checked on the canvas before anything is handed over), the hand-over to a running window, leaving the terminal, starting the window |
| `canvas_cli.rs` | `rature canvas`: a canvas read, changed and made from the command line, no window; its arguments, its `--help` (every operation with an example), `read` (nodes, edges and the pen's strokes) with `--ids` and `--summary`; JSON on stdout, an error on stderr ending with its code (`[stale]`), exit 1 (2 for a wrong command line); a regular `.canvas` file only, with the user's rights |
| `canvas_cli_edit.rs` | `rature canvas edit` and `create`: OPS (a JSON array of operations by id, or stdin) checked before any file is read, then applied all or none on the disk's canvas under its lock, written once through `canvas_board`; an operation for each change the window makes to cards, edges and the pen's strokes (a stroke's points checked and bounded as they come from outside, kept as the window keeps them; ids never taken again, the strokes' key kept by any other change), a group moved carrying the cards inside it, an image card's caption (given only to a file card whose file the window draws as an image, its header read as the window reads it; removed from any file card, and from one given a file that is no image), the outline style of several nodes and edges; a dropped image's size; a file card given a file that is not there written and named in `problems`, as is a card added or changed that shows a file out of the vault, never read; `[]` with `--if-revision`, the revision checked and nothing written |
| `comment_cli.rs` | `rature comment`: the comments on notes listed (a note's or a folder's, `--open`, `--since`), made on words quoted as they are read or written, answered, resolved and opened again from the command line, no window; its arguments, its `--help`; JSON and errors as `rature canvas` prints them; the user's drafts never shown, counted nor said to be there; who signs without `--as` (`user`, one function: the settings' name and picture, else the account's name); its tests run it in processes of their own, on a bus of their own |
| `comment_events.rs` | What is announced of the comments on the session's bus with `bugle`, as `app.rature`: the events declared (`PROGRAM`), each with when it happens, its fields and an example, which `bugle` holds what is announced to, a test on a bus failing on what it refuses; their data (never a comment's text nor its words); `announce`, the only caller of `bugle::emit`; `CommentsSent` cut to what an event holds; the window's three as functions that announce on `state.rs`'s thread, called by `comment_desk.rs` alone; never the user's bus from a test (`test_bus`) |
| `events_cli.rs` | `rature events`: what `comment_events.rs` declares printed as JSON (`--json`), no window; its arguments, its `--help`; nothing read, no bus nor running Rature reached |
| `instance.rs` | One process per user: a second `rature` hands what it asks for (a file, a new window or note, cards of a canvas to show) to the running one over a socket in the runtime folder, and exits |
| `windows.rs` | The process's windows: which one shows which file or folder, a path routed to the window showing it or to a new one, a window opened, brought forward, closed (the last ends the process) |
| `workspace.rs` | A window: its title, the reader, a folder's tree beside it, and the picker over them, the keys given back to what held them when it is dismissed; at launch with nothing asked, the draft written last, else the start page, once the drafts are read off the main thread; a rename or a deletion asked from the tree, confirmed, and followed by the reader and the state, in every window; the settings over them while they are open, then the time they fade out |
| `reader.rs` | The file being read: what it shows, where the reading stands, what changed, the search inside it (a canvas's cards, through its board), the block being edited; the passage of a note selected by a drag or by the keys (`v`), a drag told from a click, and given to the rest of the window (`Reader::passage`); the view it is shown in, drawn or raw (its text as written, read only), switched by `r` or the bar's button; a note read, or edited once asked (`edit`, the bar's `Read \| Edit`): `start_edit`, `leave_edit` and `resume`, which gives the caret back between two blocks; the block just left, its marks fading out (`Closing`), selected in meanwhile, and what is pressed before the page read what was typed in it (`Held`); what Rature wrote in it undone from Read (`Change`); what is selected, a drag and the block edited found again when the file is read again (`carry`); the line numbers beside a file's source (`line_numbers`), never a Markdown file's; the canvases its page embeds on read-only boards, the files it embeds watched |
| `render.rs` | What the reader shows, built from a file's content: GPUI elements, nothing kept; after a link that leaves Rature, its icon, and its address under `Ctrl`, cut and escaped; the hand over a link only while `Ctrl` is held, or always where a note is read (`Ctx::plain`), and a press with `Ctrl` on one noted for the canvas's board |
| `spoken.rs` | What assistive technology is told of a note's blocks (`docs/accessibility.md`), free of GPUI's elements: the role, the text and the links of each, bounded; `render.rs` puts it in the page; and of a canvas's cards and edges, which `canvas_view.rs` puts on the board |
| `document.rs` | Markdown parsed (markdown-rs) into blocks and inlines, its links and anchors; a page's wikilinks found and its embeds read with it (`parse_page`), a card's wikilinks by their path only |
| `selection.rs` | A passage of a note selected where it is read, free of GPUI: where each character drawn is written in the source (`Origin`, kept with a text's marks: entities, escapes, a quote's or a list's line starts), code, a formula, a diagram, an image or an embed taken whole; the page as it reads (`Passages`), where a selection is made and moved by word or by block, giving back one range of the source and its words; what is read of a range of the source (`within`), and a selection found again in the note changed (`carried`) |
| `account.rs` | Who signs the comments when the settings do not say, free of GPUI: the full name of the computer's account, read once off the main thread and never by a test; what a name may be; its initials |
| `comment_view.rs` | The comments beside a note, a view the reader draws over its page (`Over`, placed once the page's texts are, in the same frame), making room for its list alone: the thread open, one at a time, which never moves the text (its passage brought in sight with it, `bring`, when there is no room for both where it is), a comment or an answer typed in a `LiveBlock`, the drafts, the list and the comments without a file; its keys (`keys`), after the reader's own; the passages looked for and the messages parsed off the main thread; a message that comes in the thread being answered waiting under the field |
| `comment_desk.rs` | The comments of every note, one for the process, that the windows and the tree read: read and written on `state.rs`'s thread, one after the other, and followed as another program writes them; what is sent, and a thread resolved or opened again, done there alone (`Desk::send`, `Desk::resolve`) and announced (`comment_events.rs`), with the note and the folder shown |
| `comment_place.rs` | Where a thread stands, free of GPUI: beside a page's column where there is room as it is, else over the text, under its passage or above it where it fits whole, as it was measured (`Tall`), else over it, under its first line (`Around`); how far down the page the bar of a selection is, above it, else under it; the list's room, for which the column slides to the left, then narrows; where a passage is in a text changed around it |
| `comment_tests.rs` | The comments done as the user does them, in a window of GPUI's test platform; tests alone |
| `message.rs` | A message's text as light Markdown, free of GPUI's elements: bold, italic, code, lists and links; all else as it is written, and nothing it names looked at |
| `pictures.rs` | The comments' authors' pictures, read once for all the windows, off the main thread, and checked as a page's images are |
| `picking.rs` | Where a page's texts were painted, row by row of its list, for the pointer to find a character of the source, what a scroll moved since taken off; what is selected and the passages commented, drawn over them; where each of these starts and what it covers, known as it is laid out (`Stands`), and one held in its place while the lines above it change. A new text of a page to be selected goes through `Ctx::over_words`, a new thing taken whole through `Block::whole` |
| `dollars.rs` | Which `$` of a Markdown text open and close an inline formula, by Pandoc's rule, free of GPUI: one that opens none escaped and the text parsed again, a bounded number of times, its nodes given back their offsets in the source; what `nesting.rs` parses with |
| `nesting.rs` | How deep what a file nests is read, free of GPUI: a Markdown tree cut without recursion once parsed, before anything walks it, what is past the bound kept as its source; a text nested far deeper not parsed at all; a YAML file's depth, its aliases' counted, and how many values these copy; an SVG's, what its attributes and its `<style>` sheets name counted, and how many elements are drawn by being named, walked as usvg draws them |
| `image_kind.rs` | What the bytes of a file that should be an image are, free of GPUI, never decoded nor told from its name: meant as an SVG or no image at all; a png, a jpeg, a gif or a webp cut short |
| `wikilink.rs` | Obsidian's wikilinks and embeds, free of GPUI: `[[note]]`, `[[note\|text]]`, `[[note#Heading]]`, `[[#Heading]]`, `![[file]]` found in a text; the file found as Obsidian finds it, from the note's folder, then the vault's root, `.md` optional, else the nearest of that name in the folder shown; one whose real file, symbolic links followed, is out of the vault (else of the folder shown, else of the note's) refused, by bounds a canvas's file cards and groups' backgrounds are held to as well; the link the reader follows |
| `embed.rs` | What a page embeds (`![[note]]`, `![[board.canvas]]`, a lone `![](board.canvas)`), read with the page off the main thread: a regular file within `formats::LARGEST`, a note cut to its heading, a canvas read as a board; bounded all together (files, bytes, canvases), three deep, never one that holds itself; why one is not shown; the files watched |
| `html.rs` | The HTML of a Markdown file, free of GPUI: the few elements drawn as what they mean, their tags paired, an HTML block cut at its `<details>` sections, as many one inside the other as `nesting.rs` bounds; any other stays its source, and nothing is run |
| `live.rs` | A block's Markdown edited where it is read: its marks faint in the text, the caret, the selection, the keys; a note's block left to be read, drawn by the page while its marks fade out (`Fading`); a canvas card's, typed whole, with its headings at their size and as far from what touches them as once read (`with_headings`); a field's bytes bounded when asked, a long paste cut to fit; a paste through its owner when it takes HTML (a slide's), the clipboard then waited for off the main thread |
| `line_break.rs` | The line break typed with `Enter` in a paragraph of a note or of a canvas's card, free of GPUI: the `\` that keeps it once read, there only while the parser reads it as one (else it waits for the text under it), taken out with it; a new paragraph on the empty line; a line break neither typed nor marked never touched |
| `table.rs` | A Markdown table edited in place, cell by cell, rows and columns added and deleted |
| `list.rs` | A Markdown list edited in place, line by line beside its markers |
| `whole.rs` | The whole note selected by `Ctrl-a` in a block being edited, free of GPUI: what it holds, what the keys that follow do with it, the one undo of its replacement |
| `formats.rs` | What a file is shown as: Markdown, data (JSON, YAML) as a folding tree, CSV as a table, an image, a canvas, an HTML page, or code; or its raw view, its text as written, for the kinds drawn otherwise, read within the same bounds |
| `delimited.rs` | A CSV or TSV file read as a table, free of GPUI: its separator found from its first records, quotes kept whole, what is kept bounded (rows, cells, columns, a cell's bytes, a quote's reach), its numeric columns, its columns' widths in characters, the line under it |
| `canvas.rs` | JSON Canvas 1.0 (Obsidian's `.canvas`), read and written without losing anything: unknown fields, key order and node order kept; the pen's strokes in Rature's own top-level key, `rature.strokes`; a text's revision; where a new card goes, and its default size, or an image's; which file card shows an image (png, jpeg, svg, gif, webp), by its name; a file card's path, found from the vault's root (the nearest folder up the canvas's path, links not followed, holding a `.obsidian` of the user's or of the canvas folder's owner), else the canvas's folder, and written from it, a file not there looked for from the canvas's folder; what changed between two canvases, by id and by value, never by text; whether two texts hold the same canvas, whatever their layout |
| `pen.rs` | A stroke of the pen, free of GPUI: its points kept to a tenth of a pixel, the outline `perfect_freehand` draws around them (thinner where the hand went fast), the pointer's distance to it |
| `canvas_pen.rs` | The pen on the board (`p`, `Esc`): a drag drawn as a stroke and written as an operation; the strokes as the board draws them, their outlines worked out once, filled as one path each kept until the zoom changes, above the cards; found under the pointer; the pen's colours |
| `canvas_toolbar.rs` | The board's toolbar, centred at its foot, always there, the kit's buttons with their name and key in a tooltip: the tools (selection, hand, pen, edge, text card, image, group), one chosen at a time, the selection again once a card, an edge, a group or an image is made, and with `Esc` from any; the actions (undo, redo, delete, duplicate), greyed when they would do nothing; the group a drag frames, under the cards; above the minimap when the board is too narrow for both |
| `canvas_duplicate.rs` | The selection duplicated (`Ctrl-d`, the toolbar's button), free of GPUI: the cards, groups and strokes selected copied a step of the grid right and down with new ids, every other field kept (captions, styles, unknown fields); a group bringing the cards inside it, below them; the edges between two cards copied, and no other; the operations of one action, and the copies, the new selection |
| `canvas_selection.rs` | The tools of the cards and groups selected, free of GPUI: which the bar over them shows (what applies to all of them; a group's title, selected alone), what they all have as chosen, the operations of a colour, an order (front, back) and a title, one action each, and where the bar stands, inside the board; the board draws it in the look of an edge's tools, hidden while something is held or typed |
| `canvas_ops.rs` | Operations on a canvas by id, replayed on the disk's canvas with a field-by-field three-way merge (the disk wins a conflict), and their inverses for undo |
| `canvas_board.rs` | A canvas being edited: pending operations, undo and redo, each write the disk's text read again and the operations replayed on it, under a lock per canvas in the runtime folder; a new canvas made under the same lock |
| `canvas_edges.rs` | The geometry of a canvas's edges, free of GPUI: the sides they are attached to (the facing ones when left out), their Bézier curve, their arrows, and the pointer's distance to them, the side nearest a point; the board paints them below the cards, with the labels that have room there, the hovered one highlighted |
| `canvas_grid.rs` | The board's grid, free of GPUI: the levels drawn at a zoom (none closer than 8 px on screen, fading out before), a card's edges snapped to its step, a nudge to its next line; the board paints it below the edges, and slides cards from step to step |
| `canvas_caption.rs` | An image card's caption, free of GPUI: a file node's `"rature-caption"` string, the line drawn of it (spaces and breaks one space, bounded, cut by "…" never inside a letter and its marks), what is written of what was typed (blank, removed), how long one typed on the board may be, its operation, given only to a file card showing an image, its place under the card |
| `canvas_files.rs` | The files a canvas's file cards show, read off the main thread: a Markdown file parsed, its links checked from its own folder, and cut to the heading of the card's `subpath` (`#^block`: the whole file); of an image (png, jpeg, svg, gif, webp), its bytes read and checked once, as a page's images are, which GPUI draws instead of the path, its size, and an animation's frames decoded from them; for `rature canvas`, an image's size alone, from its header, its file read whole to refuse one cut short, decided by its content as a card decides it, an animation's frames counted from its blocks, never decoded; a folder or a file not there, broken; one out of the vault (else of the folder shown), symbolic links followed, refused, not read |
| `canvas_minimap.rs` | The board's minimap (`o`), its geometry free of GPUI: the extent drawn (every card and the view), scaled to fit a fixed size, its aspect kept; the camera centred on a press, the map held while it drags; shown by itself only while the whole board is not in sight; each card's block worked out once per file, all painted in one element |
| `canvas_find.rs` | The cards the reader's search finds on a canvas, free of GPUI: a text card by its text, a file card by its path, a group by its label, a link card by its address, whatever the case; in the board's order (top to bottom, then left to right); `n` `N` round the end; found again when the query or the file changes, never per frame |
| `canvas_sketch.rs` | The hand-drawn style, free of GPUI: a card's, a group's or a change's ghost's outline and an edge's curve and arrows, wobbling from a seed of their `id`, never from chance; chosen by `canvas_style` or a node's or edge's own `"rature-style"` string, the other one `w` gives; the shapes kept by `id`, size, line and step of zoom, so that a pan builds nothing new |
| `canvas_text.rs` | A card's text at any zoom, free of GPUI: its size, its size at zoom 1 times the zoom, never rounded; the box its text is laid out in, its card's at that zoom; its summary, its first block as the parser read it, bounded, which names it; where each group's label goes, above it or inside it, never over the label of a group holding it; how an edge's label is broken and placed, once for every zoom, so that neither card it joins hides it: moved or wrapped between them, else above them |
| `zoom_place.rs` | Where each text of a canvas is, exactly, at rest as through a zoom: GPUI rounds every length it lays out to a pixel, so a card's body is laid out once more at zoom 1, never drawn, and where its texts are there is multiplied by the zoom; a block (`held`) moved by whole pixels to its place, its texts never further than a few pixels from the box they are in; a label, a title, a caption told its place; the places kept through a gesture, laid out again at rest or when the body is no more the same. A new text on a canvas is given its place (`Scaled::placing`) |
| `zoom_picture.rs` | What a card shows (a text's, a file's, a link's), kept so that a canvas seen from afar (below 50 %) paints it again at any zoom without laying it out: its lines, shaped, the boxes around them (`Mark`), its icons, formulas, diagrams and links, noted as the card is laid out at zoom 1; what is wider than its box (code, a table) cut there, seen from its start; its links followed as where they are laid out (`render::pictured`). Laid out at every frame instead: a card with a section that folds (`render::redrawn`), one whose words are marked as changed, a deleted card's ghost. Made again as soon as what it is drawn from changes: for all the cards `Basis` in `canvas_view.rs` (the config, the theme, the search, the change marks, what is drawn off the main thread, the screen's scale), for one its `Content` (its Markdown, or its file's, as parsed, what it says of its file) and its size; let go with its card or its canvas, and, past a bound of letters for the whole board, once out of sight. A new box in a block a card can hold is noted (`Ctx::noted`), or its block left out of `redrawn` |
| `zoom_text.rs` | The element that draws every text of a canvas (a card's Markdown, a file card's, a group's title, an edge's label, a caption, and each of them being typed), on the board as in a page, and of a slide: shaped at zoom 1 whatever the zoom, its letters' and lines' places then multiplied by the zoom, never rounded, so that it stays on its card through a zoom; its lines broken for its room on the canvas, which `Ctx` carries less each indent (`across`, `inside`), never for its box on screen, which GPUI rounds: they break as at zoom 1; a text laid out word by word (a formula, a word below the line, the words changed) placed the same way; its glyphs drawn at the nearest eighth of a pixel, a quarter below 6 px, GPUI never letting go of one; lines larger than the others, with a space above them, for the headings of a card typed in (`Apart`); out of a canvas, GPUI's own `StyledText`, but for a text whose marks narrow as they fade out (`giving_way`). A new text on a canvas goes through it |
| `canvas_view.rs` | A canvas shown as a board, which the reader draws it on: its camera (pan, zoom around the pointer, kept per file), only the cards in sight built, each with its whole text at every zoom, its images tinted boxes below 50 %, every card's text through one body laid out at the board's scale (`card_body`, `body_of`), the ghosts' too, on the board as in a page that embeds it; corners and borders following the zoom at every detail, the selection's ring round as its card; a card with no colour of its own outlined at 3:1 against the board, the grid fainter than that outline; cards selected, moved, resized, nudged, duplicated (`canvas_duplicate`) and deleted on it, made by a double click, their text typed whole in a `LiveBlock`; their outline style, and an edge's, toggled by `w`, reset by `Shift-w`; edges drawn from a handle at the middle of a card's side onto another card, selected by a click, their label typed in a `LiveBlock`, their colour and ends set by their tools, deleted; all through `canvas_board`, written off the main thread; file cards showing their file (red when it is not there), its folder watched, and link cards their address, both opened by a double click or a Ctrl-click, but for a Ctrl-click on a link of a file card's preview, which follows it; image cards contained and centred, an SVG drawn again at its size once the board rests, an animation played by `canvas_animation`, a group's background image, the files read one after the other, the image cards' and backgrounds' bytes held 256 MiB at most in all, as read from their files, an animation's frames as decoded; an image dropped from outside the window made a file card, one it would not draw refused with why, as is a file dragged from the tree (any other file a file card of Obsidian's size); the camera moving to cards asked for (`--show`), to a change (`]c`) or a card found, or followed after an outside write (`f`), unless the user just moved it; the cards an outside write freshened lit, fading out; an image card's caption drawn under it, a click on its text selecting the card, typed in a `LiveBlock` of one line by `Enter` on the card or a double click on the caption; with the pen (`canvas_pen`), strokes drawn, and selected, moved, nudged and deleted with the cards; the minimap drawn and pressed, the cards found outlined; a press taken by the toolbar's tool (`canvas_toolbar`): the hand's pan, an edge from anywhere on a card, a text card by a click, a group framed; an image from the desktop's file chooser put down at the middle of the view; embedded in a page, read only and framed whole, its images within a share of the room; on a slide, in the deck's colours and framed alike at every scale; the cards and edges in sight told to assistive technology, whatever the zoom draws of them |
| `canvas_animation.rs` | An animated gif or webp played on the board, in an image card or a Markdown card, from `animation`'s frames: a view of its own each, so that its next frame builds that view alone and gpui-fast draws the board around it again from the last frame; drawn again only when its frame changes, by a timer; played only in sight, at least 24 px a side on screen and with motion on, else its first frame and no timer; its view dropped with its card out of sight, the window then letting go of its frames |
| `canvas_changes.rs` | What changed in a canvas since it was last read, as the board shows it: cards added (green), changed (yellow, the reader's marks inside a text), moved (a dashed outline where they were), deleted (their red ghost), edges and the pen's strokes likewise; the stops of `]c` `[c`; a card arriving live rises into place; Rature's own writes marked read at once; the cards an outside write added or changed, fresh whatever the change marks, and stops of `]c` when nothing is marked |
| `slides.rs` | A Markdown file read as a deck, by Marp's conventions (`docs/slides.md`), free of GPUI: `marp: true` in the front matter, the rulers (and `headingDivider`) that start slides, each slide's title, texts, background images, notes and directives as places in the text, its layout from its `class`; each change (a field typed, a directive, a layout, a slide added, moved, duplicated, deleted) a new text where nothing else moved, what is typed never reaching past its slide; two changes of a deck merged slide by slide |
| `slide_format.rs` | The slide editor's formatting bar on a field's Markdown, free of GPUI: bold, italic, headline, list, code, link, put or taken off, unavailable with why where Markdown has no form or Marp shows no difference; Enter, a new paragraph or the next item |
| `slide_paste.rs` | What is pasted in a slide's field, free of GPUI: the clipboard's HTML, bounded, never run, nothing it names fetched, turned into Markdown (bold, italics, code, links, lists, headings), what the field takes or Marp shows no difference for left out, and parsed again to check that it reads as copied; else the plain text |
| `slide_themes.rs` | A deck's themes and fonts, Rature's own, and its sizes in Marp's pixels; the colours CSS names |
| `slide_draw.rs` | A slide drawn from its Markdown at any scale, by the editor, its list and the show alike; a deck read off the main thread (`DeckFile`), the slides that did not change kept; the canvases they show read as a page's embeds are, and again once their files changed |
| `slide_canvas.rs` | The boards of the canvases a deck's slides show, a `CanvasView` for each place a slide is drawn at (the list, the editor, the show, its next slide), made as it is drawn, let go once it is not |
| `slide_editor.rs` | A deck in the reader: its slides listed, the current one typed in place in a `LiveBlock`, its notes, menus and source panel; each change an operation worked out off the main thread one after the other, undone, written through `fsio` and merged with what another program wrote; a slide added opens its place in the list and fades in |
| `slide_show.rs` | A deck presented: the slide full screen, its transitions, the presenter's view; one window, or two with a second screen, the slide's a layer surface since GPUI names no screen for a full screen window |
| `format.rs` | Formatting on the user's own save (`Ctrl-s`), never on a change made from outside |
| `load.rs` | Reading a file off the main thread: reading, parsing, formulas, link checks, the comparison; only the latest request's result is kept |
| `cache.rs` | Results worked out off the main thread (a diagram, a code block's colours), keyed by their source: pending, done or failed |
| `diff.rs` | "What changed": the file against the file as last read, block by block, word by word inside a changed paragraph |
| `edit_tests.rs` | A note read by default and edited when asked (#318), done as the user does it, in a window of GPUI's test platform; tests alone |
| `drafts.rs` | Blank notes not saved yet: a Markdown file each in the state folder's `drafts/`, named "Untitled", "Untitled 2"..., listed, dropped when empty, saved at the path the save dialog gives |
| `fsio.rs` | Writes of the files Rature shows and keeps: atomic, never over another program's write, through a link to its file; a file or folder made, renamed (`renameat2`, never over a name) or removed through the folder it is in, opened |
| `files.rs` | What the tree makes, renames and deletes: a name checked and refused in place, then written through its folder opened and checked to be inside the folder shown, never over anything, never on a pipe or a device |
| `trash.rs` | The freedesktop home trash (`$XDG_DATA_HOME/Trash`): `files/` and `info/*.trashinfo`; on another file system, refused so that the window asks before deleting for good |
| `file_manager.rs` | The desktop's file manager opened from the tree, off the main thread: on a folder by `xdg-open`, on a file's folder with the file selected by `org.freedesktop.FileManager1` (zbus), else by `xdg-open`; why it could not be; what is asked goes through a `Desktop`, one of the tests' own there, which opens nothing |
| `state.rs` | What Rature keeps between runs, in `$XDG_STATE_HOME/rature`, written by a thread of its own |
| `comments.rs` | The comments on Markdown notes, free of GPUI: threads on a passage, their messages (drafts, sent, seen), who resolved or opened them again and when; one versioned file per note in the state folder's `comments/`, its path in it, links followed, never beside the note; each change made on what the disk holds, under one lock for the folder, all of it or none; a file that cannot be read said and left as it is; nothing let go by age or number; followed when the note is renamed in the tree (on `state.rs`'s thread) or a draft saved, else kept without a note until attached to another; the authors' pictures and the user's copied in `comments/pictures/`, checked as a page's images are; never on the main thread |
| `passage.rs` | A passage of a Markdown note found again once the note changed, free of GPUI: its words as they are read, each known by where it is written; kept with it, the words around it, where it was, and how much any other place looked like it then; where nothing changed on one side of it, or its words, some of them changed, among the same others; no place when two are as likely, when what is left looked like it already, or when it was taken out; the places of words quoted as they are read or as they are written (`Reading::places`); `Reading::of` once for all the passages of a note, off the main thread |
| `watch.rs` | Watchers (notify): a file through its folder, so a rename over it is seen; the open folders of a tree |
| `hidden.rs` | What the setting `hidden` keeps out of a folder's tree and of the file finder, free of GPUI: names and patterns (`*.log`) compared with a file's or a folder's name, the default ones; why an entry is refused, the others still in use |
| `tree.rs` | A folder's tree beside the reader, without what the setting `hidden` lists, what `.gitignore` ignores greyed, by the rules above and below it, read again as they change; a folder read and watched only while it is open; the walks of the file finder, and of what looks for a link's file or a deck's images (no dotfile nor ignored file there); a dot on the Markdown files and canvases changed since they were last read (a canvas compared by what it holds, never by its layout, and not while Rature writes it); its `+` button and right-click menu, a name typed in place, `F2` and `Delete`; a file row dragged onto a canvas; the window's "Open" menu and ⚙ in its header while it is shown; what the header leaves out, in turn, so that the folder's name is whole or can be known, ⚙ and `+` being in `⋯` too |
| `picker.rs` | The pickers: a file by a few letters of its path (`Ctrl-k`), the folder's files listed as the tree shows them, but for what an ignored folder holds, and again as it changes, and matched, both off the main thread; a line of the folder (ripgrep), a heading, a file or folder to open, its recent ones checked off the main thread and shown meanwhile as last checked |
| `start.rs` | The start page, with nothing open: the files and folders read last, and the desktop's file chooser; its lists and the open menu's read off the main thread, the last ones read shown meanwhile |
| `open_menu.rs` | The "Open" menu, with a file open: the start page's drafts, recent files and chooser, a new note, and the settings; where its button and ⚙ stand, the tree's header while it is shown, else the content's bar; its button as an icon alone when that header is short of room |
| `config.rs` | `~/.config/rature/config.toml`, every key optional: read off the main thread at start and again whenever it changes (a file that does not read keeps the config in use); a key set by an edit of the file that keeps its comments, key order and unknown keys (`toml_edit`), written through `fsio` by one thread, one write after the other; a number typed checked against its bounds; the theme handed to the kit |
| `settings.rs` | The settings (`Ctrl-,`, ⚙, the "Open" menu), a modal over the window: a bar of sections, and the section's keys as compact cards, each with what it does, its default and a reset; the keys through them (`Tab`, the arrows); a font's list with its search, only the rows in sight built; the names hidden, added in a field and taken out one by one; a change written, then in use; a value refused said in its card and not written; tested in a window of GPUI's test platform |
| `fonts.rs` | The fonts installed, free of GPUI's elements: listed, and the fixed-width ones told by the width of their `i` and `M`, off the main thread; the rows of a font's list, searched, the fixed-width ones first for the code; the italics of Geist and Geist Mono, which the design system does not bundle, and the font an italic is drawn in when its own has none |
| `highlight.rs` | Code colouring, by syntect with two-face's languages, loaded once off the main thread; each line coloured up to a bound, the rest drawn plain |
| `html_page.rs` | An HTML file's page, free of GPUI: the site it is served under, and where a link of it leads (a file of its folder in Rature, a web address in the browser with `Ctrl`, nothing else); the reader makes the page (`gpui_servo::HtmlView`), gives it the theme and the keys, and `main.rs` stops Servo before the exit, which crashes without |
| `diagram.rs` | Mermaid diagrams drawn to SVG by merman, off the main thread, then in the pixels they are seen in by `math.rs`; `guard` catches the renderer's panics |
| `math.rs` | Formulas drawn to SVG by RaTeX, then, off the main thread, in the very device pixels they are seen in, so that no thin bar (a `-`, a `+`) is lost by shrinking a larger drawing, nor the line of a diagram's arrow; what is partly covered shown stronger where the bars are thinner than a pixel; the sizes shown kept per formula, diagram or SVG file of a card, and a few of those seen last, each bounded |
| `animation.rs` | An animated gif or webp decoded off the main thread into the frames GPUI plays, from the bytes read and checked: bounded in frames (1000) and in pixels, a side (8192) and in all (8192 by 8192), refused with why past them; a frame of 10 ms or less shown 100 ms; the frames of one read again unchanged, while still held, given back rather than decoded again |
| `timing.rs` | The start-up timings asked for with `RATURE_TIMING` |
| `transition.rs` | The move to another file: the page fading in as it rises, the breadcrumb's fade, the tree's highlight sliding; a row added to a list of rows all as high, opening its place, and the list gliding to it (the slide editor's); free of GPUI |
| `icons.rs` | The icons Rature adds to the kit's (Lucide) |
| `kit.rs` | What Rature adds to the design system until the kit has it: the link colour, a control's focus ring, how wide a text is, the settings' modal; the three points on which the settings widen the kit's rules (a segmented selector in a form, a search in a dropdown, a modal wider than 640 px with no Cancel) |
| `writing.rs` | The writing guide, `docs/writing.md`, built into the binary for `rature --help-writing`; its tests read each example of it (a fenced `markdown example`, `json canvas` or `json ops`, then the line `Shows:`), parse it as Rature does, and find each block, link, embed or card the guide says it shows; and check the bounds, languages and fields it names against the code |

Besides `src/`:

- `build.rs`: the version `rature --version` prints (`docs/releases.md`, "The version").
- `assets/`: the brand (`assets/brand/`, its PNGs made by `tools/brand.sh`), the italics
  of Geist and Geist Mono and the fonts' licence (`assets/fonts/`), the Mermaid syntax for
  highlighting.
- `crates/gpui-servo/`: a web page rendered by Servo in a GPUI window, knowing nothing of Rature: the
  engine on a thread of its own (`engine.rs`), what a page may reach (`sandbox.rs`), the view
  (`view.rs`), its keys (`keys.rs`), the script put first in each page (`page.js`: its inline SVGs
  given the page's paint, which Servo leaves out), when a page's frames are held for these SVGs
  to be drawn (`hold.rs`), and `examples/headless.rs`, which checks the engine without a window,
  in CI.
- `patches/`: `gpui-fast-web` and `zed-font-kit`, in place of the published ones, which Servo cannot
  be built beside, and `gpui-fast-linux`, which reads the clipboard's HTML too; each `Cargo.toml`
  says why.
- `packaging/MPL-2.0.txt`: the licence's text, which ends the archive's third-party notice.
- `packaging/Apache-2.0.txt`, `packaging/licences/`: for the archive's `LICENSE-dependencies.txt`,
  the texts the crates' own sources lack, each with its address (`docs/releases.md`, "The archive").
- `packaging/linux/`: the desktop entry and the icons, installed by `install.sh` and packaged by
  `tools/package.sh`.
- `examples/weather-station/`: a small invented project that covers every view but an HTML page
  (Markdown with links, a broken one, an alert, a table and footnotes; CSV, JSON, YAML, an image,
  code; a canvas, `station.canvas`, and a deck, `talk.md`, which tests read and write back byte for
  byte).
- `tools/`:
  - `nested.sh`: the nested headless Weston of the tools below, and the programs shown in it, kept off
    the desktop's X display by `bwrap`, or not started; `test-nested.py` checks it on each of them, in
    CI only (the `window` job);
  - `capture.sh`: the window captured into a PNG, in a nested headless Weston;
  - `screenshots.sh`: the README's images made again from the example, through `capture.sh`;
  - `a11y-tree.py`: the window's accessibility tree printed, from a nested headless Weston and a
    private bus (`docs/accessibility.md`, "Testing it again");
  - `xkeys.py`: keys typed, clicks, the wheel and drags into the nested display of these;
  - `html-window.py`: the window driven on an HTML page and each step checked, in a nested headless
    Weston; CI's `window` job runs it on the packaged binary;
  - `canvas-gen.sh`: canvases of any number of cards, for measuring the board;
  - `brand.sh`: the favicon, the marks and the social previews' icon composed from the logo, and
    the brand's PNGs from its SVGs;
  - `version.sh`, `changelog.sh`, `package.sh`: the version, the notes and the archive of a
    build (`docs/releases.md`);
  - `notice.sh`, `licences.py`, `check-package.sh`: the archive's third-party notice and the licences
    of its dependencies, made from `Cargo.lock`, and the packaged archive checked in CI
    (`docs/releases.md`, "The archive");
  - `apt-install.sh`: CI's system packages installed, another apt mirror taken when the first is slow
    or fails (`docs/releases.md`, "When apt's mirror is slow");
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
- **Never start Weston or an X server directly**, not even in a trial script: Weston can take the
  desktop's own X display and remove its socket. `tools/nested.sh` starts it, or refuses to.

## Branches and releases (non-negotiable)

See `docs/releases.md`, "Branches", "First publication", "Releasing" and "Stable lines".

- **`dev` is the integration branch and the default branch.** A branch starts from `origin/dev`,
  as `feat/<n>-<topic>` or `fix/<n>-<topic>` (`<n>` the issue), and its pull request targets
  `dev`. **These two prefixes are the only ones**, whatever the commit's type: a documentation
  change goes on `feat/<n>-<topic>` or `fix/<n>-<topic>`, and its squash keeps its `docs(...)`
  type.
- **No `feat/` or `fix/` branch is pushed or deleted before `dev` is GitHub's default branch**,
  which it now is: without that, the alpha cleanup does not run and the release cannot be started.
  The order of the first publication is in `docs/releases.md`, "First publication".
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
  `tree`, `picker`, `render`, `code`, `highlight`, `diagram`, `math`, `images`, `canvas`, `slides`,
  `mcp`, `drafts`, `comments`, `instance`, `watch`, `fsio`, `config`, `timing`, `robustness`, `tools`, `install`,
  `release`, `ci`, `repo`, `brand`, `readme`, `assets`, `html`.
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
