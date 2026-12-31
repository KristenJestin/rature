<p align="center">
  <img src="assets/brand/icon.svg" alt="Rature" width="96">
</p>

<h1 align="center">Rature</h1>

<p align="center"><em>Read what changed, and fix it where you read it.</em></p>

Rature is a small native Markdown reader for Linux that you can also edit in place. It is made
for proofreading what someone else wrote, an AI agent most of all: it follows the file as it is
rewritten, shows what changed since you last read it, and lets you correct a word right where
you read it. Keyboard first, no webview: the window is native, and only an HTML file's page is
drawn by a browser engine.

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

- Tables, task lists, footnotes, YAML and TOML front matter, GitHub alerts, highlighted code with
  a copy button, Mermaid diagrams, and math, inline and display.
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
- In a folder, a dot in the tree marks the Markdown files and the canvases changed since you last
  read them. A canvas only laid out another way (its spaces, the order of its keys) has none.

**Selecting a passage**

- A note is read by default: a click, a double click (a word), a triple click (a paragraph) and a
  drag only select, and no letter changes the text. A click on a link follows it, on an image
  selects it whole, on a task's box ticks it, in the file.
- A drag over the text selects it, from any block to any other, or from the margin beside one. Past
  the top or the bottom of the page, it scrolls it. A block of code, a formula, a diagram, an image
  or an embedded file in it is taken whole.
- **Comment**, **Copy** and **Edit** are in a small bar just above what is selected, or just below
  it at the top of the page. They act on the words as they are read, without their Markdown.
- By the keys: `v` selects the first word in sight, the arrows (or `h` `j` `k` `l`) then go by word
  and by block, a list's item and a table's row being one each, and `Shift` extends. `Ctrl-c`
  copies the words as they are read; `Esc`, a click elsewhere or another file ends the selection.
  The file changed on disk, by another program too, keeps it while its words are still there.

**Commenting**

- A passage selected offers **Comment** (`c`, or `Enter`): it is typed beside the passage, and the
  file is never touched. The passage has a quiet mark, and a button at the end of its line opens its
  thread; `]t` and `[t` go from one to the next. The text never moves for it: the thread is to the
  right of the text where there is room, else over it: just under its passage if it fits there whole,
  else above it, else over the passage, under its first line, as high as what it holds. The page
  scrolls for it only when it opens or is answered too low in the window. Taller than its room, it
  scrolls. `Esc`, the cross in its corner or a click beside the text closes it. While the
  note is edited, the marks, the buttons and an open thread stay; it is answered and resolved where
  the note is read.
- **Send** (`Ctrl-Enter`) sends the comment you type, or the answer (`Enter`) in a thread, alone.
  **Keep as draft**, `Esc` or a click elsewhere keeps it as a draft instead, seen by you alone until
  it is sent. **Send 4 comments** in the bar (`Ctrl-Shift-Enter`) sends all the note's drafts, the
  arrow on one sends it alone. A draft is changed and deleted freely; a message sent is not changed,
  and a whole thread is deleted once confirmed (`Delete`).
- `x` resolves a thread, or opens it again, at once. A resolved one leaves the page and stays in the
  list (`C`, or the button in the bar): the open threads, those whose passage is no longer in the
  note, with the words it had, then the resolved ones.
- A message is light Markdown: bold, italic, code, lists and links are drawn; anything else, an image,
  HTML, a table, shows as it is written, and nothing is loaded.
- Messages are signed with a name, the computer's account's unless the settings give another, and a
  picture if you choose one. One that another program wrote is new until its thread was open for
  three seconds; new ones on another note show in the tree. In a resolved thread it is new in the
  list alone: neither the bar nor the tree counts it, unless the thread is opened again. One that
  comes in the thread you are answering waits under what you type.
- The passage is found again when the note changes. The comments of a note renamed or deleted outside
  Rature are in the list's second tab, **Without a file**, from where they are attached to another:
  one of the folder open, or, on a blank note with none, of the folder they were in, else the one
  you choose in the desktop's file chooser.

**Editing in place**

- `i`, `Read | Edit` in the bar or "Edit" by what is selected starts editing: the caret lands
  on the word selected, still selected, else where you last clicked, else on the first block in
  sight. So a word is corrected by a double click, `i`, and typing. The bar always shows which of
  the two the note is in; a new, empty note opens in Edit, any other file in Read.
- Edit lasts, from block to block, until `Esc`, `Ctrl-Enter` or "Read". What is selected in a
  paragraph, a heading or code then stays selected as it is read: `Esc`, then `c`, comments it.
- The block with the caret still looks as it reads: a Markdown mark (`##`, `**`, backticks, a link's
  address) shows, faint, only where the caret touches it. A click puts the caret, on a link too:
  `Ctrl`-click follows it. `Ctrl-c` and `Ctrl-x` take the Markdown, its marks included.
- `Ctrl-z` undoes what you wrote in the note from Read too, a block at a time, and shows it; what
  another program wrote elsewhere is kept.
- `Enter` in a paragraph, in a quote too, starts a line that is still one once read, `Enter` again
  a new paragraph; in a quote, a third one goes out of it. Markdown needs a mark to keep a line
  break: a `\` at the end of the line, which `Backspace` at the start of the next one takes out
  with the break. The line breaks a file already has are left as they are: one without a mark
  still reads as a space.
- Tables keep their grid: each cell is edited in place, `Tab` moves to the next one, and rows and
  columns are added or deleted from the toolbar over the table or with `Alt-Shift` and an arrow,
  `Backspace` or `Delete`.
- Lists keep their markers: `Enter` starts the next item (or leaves the list on an empty one),
  `Tab` and `Shift-Tab` nest and un-nest, `Backspace` at an item's start removes its bullet, a
  click ticks a task box.
- Saved 800 ms after you stop typing. `Ctrl-s` saves and formats (Markdown with dprint, JSON
  pretty-printed).
- Writes are atomic: a new file is renamed over the old one, its permissions kept, and a
  symbolic link is followed to its file. A file written by another program leaves you in Edit, the
  caret and what is selected in place. If it wrote the file in the meantime, it is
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
  `Shift-Delete`, or the bin in the bar, throws a draft away for good, once confirmed. A draft
  picked on the start page while another window shows it brings that window forward instead.

**Canvas**

A `.canvas` file, JSON Canvas as Obsidian writes it, opens as a board you can read and edit. What
Rature draws of each field, and the fields of its own it adds, are in the writing guide's
[Canvases](docs/writing.md#canvases).

- Text cards show their Markdown, file cards their note (cut to the heading they name) or their
  image, link cards their address, groups their label and background image; edges join them
  with their arrows and labels. A file card whose file is not there is red; a group whose
  background image is not there, or cannot be drawn, says why at its foot. A double click or a
  `Ctrl`-click opens a file card's file in the reader (back returns to the board) or a link
  card's address; a `Ctrl`-click on a link or an image of a text card, or of a file card's
  preview, follows that link (or opens the image) instead.
- The wheel pans (sideways with `Shift`); `Ctrl` and the wheel, a pinch, or `Ctrl-=` `Ctrl--`
  zoom around the pointer, and `Ctrl-0` goes back to 100 %. A drag on empty space pans, and so
  does one anywhere with `Space` held. Only the cards in sight are built. Every text
  of the board, a card's, a group's label, an edge's label, a caption, follows the zoom: what
  fits a card at 100 % fits it at every zoom, and it is drawn whole at every zoom, even too small
  to read. A card's images follow the zoom with its text; below 50 %, they are tinted boxes. A nested group's label never lies over its parent's. An edge's label its two cards
  would hide is wrapped to the gap between them, or drawn whole above them when the gap is
  narrower than one of its words. Each file keeps its camera.
- A double click on empty space makes a text card; `Enter` or a double click types a text card's
  Markdown where it is read, its headings at their size. A click selects a card, an edge or a
  stroke, `Shift`-click adds or
  takes one from the selection; a drag moves the cards selected (a group carries the cards
  inside it), a corner of the card selected resizes it, `Delete` deletes them, `Ctrl-d`
  duplicates them a step of the grid away, with the edges between them, and selects the copies
  (a group brings the cards inside it; an edge to a card not copied stays behind). An edge is
  drawn from the handle at the middle of a card's side onto another card; selected, its tools
  give it a colour and its arrows, and a double click or `Enter` types its label. `Ctrl-z`
  undoes each change.
- Cards and groups selected have a bar of tools above them: a colour of the six presets or none;
  their outline clean, hand-drawn, or as the canvas's setting has it; **Front** and **Back**,
  above or below all the other cards (groups stay below cards on the board); for a group
  selected alone, **Title**, typed where it is drawn (`Enter` or `Esc` ends it, a blank one is
  removed); duplicate and delete. Each press is one change, undone by one `Ctrl-z`. With a
  stroke among the selection, only what a stroke has too is shown: colour, duplicate, delete.
  The bar hides while something is dragged or typed.
- A toolbar stands at the foot of the board, centred, always there: what a press on the board
  does, one tool at a time, the one chosen filled, its name and its key in its tooltip.
  **Select** (`Esc`), the default, selects, moves and resizes, and draws an edge from a side's
  handle; **Hand** pans with a drag wherever it starts, as `Space` held does; **Pen** (`p`)
  draws; **Edge** adds an edge by a drag from a card onto another, from the side of the first
  nearest where it was pressed to the side of the other nearest where it is let go; **Text
  card** puts a text card down where it is clicked and types in it; **Image** opens the
  desktop's file chooser, the image chosen put down at the middle of the view as one dropped
  there; **Group** frames a group by a drag, 40 pixels a side at least, under the cards it
  holds. Once a card, an edge, a group or an image is made, the selection is chosen again; the
  pen and the hand stay until `Esc`. Beside the tools, undo, redo, delete and duplicate the
  selection, each greyed when it would do nothing. The bar stays clear of the
  pen's colours, at the top, and of the minimap, rising above it when the board is too narrow
  for both side by side.
- Each change is written as it is made (typing and nudges once they rest 800 ms), merged with the
  file as it is on disk, under a lock the window and `rature canvas` share: neither loses the
  other's changes. When both changed the same field, the disk's change wins, and a text you were
  typing then goes to the clipboard. What Rature does not know in the file is kept: unknown
  fields, the order of the keys and of the nodes, Obsidian's layout.

Images:

- A file card whose file is a png, jpeg, gif, webp or svg image, by its name, shows the image,
  contained and centred; an SVG is drawn again at its size once the board rests, so that it
  stays sharp. An animated GIF or WebP plays, round and round, while it is in sight and at least
  24 pixels a side on screen, as does one in a Markdown card's text; further out, behind a
  group, or with `motion = false`, it shows its first frame.
- An image dragged from the file manager, or any file dragged from the tree, makes a card where
  it is dropped: an image 400 wide and as high as its aspect, another file of the tree a file
  card of Obsidian's size. The card is selected and the canvas has the keys: `Ctrl-z` takes it
  away, `Delete` deletes it. An image that would not be drawn (too large, not a regular file...),
  and any file its card would refuse (see below), make no card, and the window says why; nor does another file from the file manager.
- A file card or a group's background whose real file, symbolic links followed, is outside the
  vault, or without one outside the folder shown, is refused, as an embed of a note is: neither
  read nor watched, on the board as on a canvas embedded in a note. The card shows its name in
  red and why, and opens nothing; the group says why at its foot. A link to a file inside is
  followed. In a canvas opened with neither, a card may show any file.
- An image card may have a caption: one line under the image, small, centred, in the card's
  colour, cut by "…" at the card's width, at every zoom. `Enter` on the image card, or a double
  click on its caption, types it (a click on it selects the card); `Enter` or `Esc` ends it, and
  a blank caption is removed. It is the card's own field, `"rature-caption"`, which Obsidian
  keeps and does not show. Only a file card that shows an image takes one: its file named as a
  png, jpeg, gif, webp or svg, and an image the window draws, by its content. `rature canvas
  edit` reads the file's header as the window does, counts an animation's frames without
  decoding them, refuses one past the window's bounds, and refuses to give a caption to any other
  card; it removes the caption of a card it gives a file that is not such an image. It removes
  it with `""` or `null` from a file card, whatever its file, and refuses to name it on a text,
  link or group card. A caption left on a card that shows no image, written by another program,
  is not drawn, and `rature canvas read` shows it. Spaces and line breaks in it show as one
  space, and no more than its first 200 characters are drawn; line breaks it already has are
  kept, unseen. A caption longer than 4096 bytes is not typed on the board, and a paste is cut
  so that it holds no more.

Grid, style and pen:

- Cards moved, resized or nudged snap to the board's grid, of dots by default (`canvas_grid`,
  see Config); `Alt` held while dragging, or `Ctrl` with the arrows, places them freely.
- A card, a group or a link with no colour of its own stands out from the board, dark theme or
  light: its outline at a contrast of at least 3:1 against the board, its fill a step above it,
  the grid fainter than that outline. A card with a colour of its own keeps it.
- Outlines are ruled, or drawn by hand with `canvas_style = "draw"`. `w` gives the cards or the
  edge selected a style of their own, drawn and clean in turn; `W` gives them back to the
  setting.
- The pen (`p`) draws freehand over the cards: thinner where the hand goes fast, in the colour
  chosen in its tools (red at first); `Esc` or `p` puts it down. A stroke is selected, moved,
  nudged and deleted as a card is. Strokes are kept in the canvas itself, in a key of their own
  beside `nodes` and `edges`, `"rature": {"strokes": [...]}`, as the points the pen recorded:
  Obsidian keeps that key when it writes the file, but does not draw it.

What changed, and changes made from outside:

- With `changes = true`, a canvas read again shows what changed since: cards added in green,
  changed in yellow (inside a text, its changed words marked as in a note), moved with a dashed
  outline where they were, deleted as a red ghost; edges and strokes likewise. `]c` `[c` go from
  one to the next, `m` marks the canvas read, `D` compares it with git `HEAD`. A card that
  arrives while the canvas is open rises into place.
- A canvas changed from outside the window (by `rature canvas`, another program, or by hand) is
  read again at once. The cards an outside write added or changed are lit for a moment, fading
  out, whatever `changes` says; `]c` `[c` go through them when no change is marked.
- With `f`, the camera follows them: it moves to the cards each outside write adds or changes,
  unless you moved it in the last few seconds. Off by default; your own edits meanwhile are
  kept as always.
- `rature trip.canvas --show ID[,ID...]` frames those cards, in the window that shows the
  canvas, else in a new window. An id the canvas does not have, or a card with no place on the
  board, is an error, and nothing moves or opens. It never changes the file.

A large board:

- The minimap, at the board's bottom right corner, shows every card in its colour and the part
  of the board in sight as a frame. A click in it moves the view there, a drag goes on moving
  it. It shows by itself while the whole board is not in sight; `o` shows or hides it.
- `Ctrl-f` finds cards: a text card by its text, a file card by its path, a group by its label,
  a link card by its address, whatever the case. `Enter` frames the first one found, `n` and `N`
  the next and the previous, round the end, in the board's order: top to bottom, then left to
  right. The cards found are outlined, on the board and in the minimap, until `Esc`.
- The camera moves smoothly to a card found, a change, or the cards of `--show`.

**Slides**

A Markdown file whose front matter says `marp: true` is a presentation: it opens as slides, built
there without typing any syntax, and shown full screen. The file stays plain Markdown following
[Marp](https://marp.app)'s conventions, so Marp presents it too; what Rature reads of it, and what
it keeps as it is, are in [docs/slides.md](docs/slides.md).

- "New presentation", in the tree's `+` or a right click on a folder, makes one; so does the button
  the bar shows over an empty note.
- The slides are listed on the left: `+` adds one after the current one, in the layout chosen (a
  title slide, a title and text, two columns, an image and text, a full-slide image); a drag
  reorders them, a right click duplicates, moves, deletes one or changes its layout.
- The current slide is typed in place: a click on its title or a text, and type. `Enter` in a
  title goes on to its text; in a text, it starts a paragraph or a list's next item. The bar gives
  bold, italic, a headline, a list, code and a link, each unavailable, with why, where Markdown has
  no form for it or where Marp would show no difference. A click on the picture's place, or an
  image dropped on the slide, sets it.
- A text pasted from a web page keeps its bold, italics, code, links, lists and headings, as
  Markdown, where the field takes them; colours, fonts and sizes go, their text stays.
- "Image or canvas" puts an image or a canvas of the folder on the slide. A canvas is drawn as its
  board draws it, whole, and follows its file; it is stored as an image's link
  (`![bg right:42%](plan.canvas)`), so elsewhere, Marp included, it is a broken image.
- Speaker notes are typed under the slide. The theme and the font are chosen in the bar; page
  numbers, footer and transitions (none, fade, slide, and how long), for the deck or for one slide,
  in the source panel (`Ctrl-Shift-u`), beside the slide's Markdown and the whole file's.
- `F5` presents from the current slide, letterboxed to the deck's ratio; the pointer hides once it
  rests. `p`, or `Shift-F5` from the editor, shows the presenter's view: the slide, the next one,
  the notes and the time elapsed. With a second screen, `Shift-F5` puts the slide there and the
  presenter's view here.
- Each change is written as it is made (typing once it rests 800 ms) and touches nothing else of the
  file; a change made on disk meanwhile is merged slide by slide. `Ctrl-z` undoes it.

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
- An HTML file (`.html`, `.htm`) opens as its page: see below.
- A file shown as its source has its line numbers on the left: a raw view, code, an HTML file's
  source. A line that wraps has one, on its first row, and they are neither selected nor copied. A
  Markdown file's raw text, a note's or a deck's, has none. `line_numbers = false` turns them off.
- Text that is not valid UTF-8 is shown read only. Binary files and text files over 10 MB are not
  opened; `e` hands them to nvim.

**HTML pages**

- A local HTML file is rendered with its CSS and its JavaScript, by [Servo](https://servo.org)
  inside the window. `r`, or the button in the bar, switches between the page and its source, which
  is edited in place as code is; each file opens in the view it was left in.
- The page is offline, and closed in: it reads the files of its own folder and of the folders in
  it, and nothing else, a symbolic link that leads out refused; never the network, never a
  `file://` address, no camera, microphone or place. It has an address of its own
  (`https://page-1.rature.invalid/`), so its storage works; nothing of it is kept once the page is
  left.
- A click in it, or `i`, gives it the keyboard, every key then being its own; `Esc` gives the keys
  back to Rature.
- It is told whether Rature's theme is dark or light (`prefers-color-scheme`), as it changes.
- A link to a file of its folder opens that file in Rature, at its heading, and back returns to
  the page. A web link opens in the browser with `Ctrl`-click.
- A file the page read (itself, its scripts, its styles, its images) rewritten loads it again: its
  fields, its scroll, its `localStorage` and `sessionStorage` are kept.

**Navigation and search**

- A folder opens with its tree beside the page (left or right), and shows its README. The tree
  has every file, dotfiles too, but those the setting `hidden` lists; what `.gitignore` ignores is
  greyed, a folder with all it holds. A click on the folder's name at the top of the tree, or its
  `⋯` button, copies its path or opens it in the file manager, and has what `+` makes and the
  settings too.
- New notes, presentations, canvases and folders from the tree: its `+` button, or a right click on a folder
  or under the rows. The name is typed in place (`.md` and `.canvas` are added); a note opens
  to be written, a canvas as an empty board. A right click on a file or a folder renames it
  (`F2`) or deletes it (`Delete`): once confirmed, it goes to the desktop's trash, whence it can
  be restored. On another file system than the trash, the dialog says it is removed for good
  instead. A renamed file stays open where you were, in every window that shows it; a deleted
  one leaves them all. Links to it are not rewritten.
- "Open folder", in the same right click, opens the file manager: on a folder, that folder; on a
  file, the folder that holds it, the file selected when the desktop can do it
  (`org.freedesktop.FileManager1`); under the rows, the folder shown, as `⋯` does. When nothing
  opens, or the file is gone, the window says so.
- Relative links to files and anchors, back and forward, an outline of the headings. Broken links
  show in red. Clicking a heading copies its link (`file.md#slug`).
- A plain click on a link edits it like any text; `Ctrl`-click follows it, and the pointer turns
  to a hand over a link only while `Ctrl` is held. Over an image it is an arrow, a hand with
  `Ctrl` held: `Ctrl`-click follows the link it sits in, or opens the image. On a canvas, a card's
  text and a file card's preview do the same, a plain click selecting the card: a `Ctrl`-click
  on a link of the preview follows it, beside one it opens the card's file. Outside Rature, only
  `http`, `https` and `mailto` links open.
- A link that leaves Rature (`http`, `https`, `mailto` or any other scheme, whether it opens or
  not) shows an arrow out of a box after its text, which goes to the next line with its last
  word. With `Ctrl` held over it, a tooltip that follows the pointer shows its address, cut in
  its middle when it is long, and characters that would not show (controls, right-to-left marks) written as their
  `%XX` bytes. Links to files, anchors and canvases show none, nor does a block being edited.
- Obsidian's wikilinks are links: `[[note]]`, `[[note|text]]`, `[[note#Heading]]`,
  `[[note#Heading|text]]` and `[[#Heading]]` (a heading of the same note). They show their text,
  else their target (`note > Heading`), are followed with `Ctrl`-click to the file and its
  heading, and show in red when nothing is found. The file is looked for as Obsidian does: a path
  from the note's folder, then from the vault's root (the nearest folder up holding a
  `.obsidian`), each as written and then with `.md` added; else, in any case, the file of that
  name, or whose path ends with it, nearest the note in the folder shown (the tree's, inside the
  vault; else the vault, else the note's folder), dotfiles and what `.gitignore` ignores left out. None leads
  out of the vault, or without one out of the folder shown (with neither, the note's folder): a
  file whose real place, symbolic links followed, is outside is refused, its wikilink in red and
  opening nothing. A symbolic link to a file inside is followed. `#^block` opens the note at its
  top. In a canvas's card, a wikilink's file is looked for by its path only.
- A paragraph that is only `![[file]]` shows the file in the page, read only: `![[note]]` (or
  `![[note#Heading]]`, cut to that heading) its text in a frame; `![[board.canvas]]`, and a lone
  `![](board.canvas)`, the canvas drawn as its board draws it, framed whole to the page's width
  and 160 to 420 px high, which a click opens; `![[image.png]]` (`|300` for a size is ignored)
  the image, as `![](image.png)`. A file changed on disk changes in the page. A note embedded
  embeds in turn, three deep at most; a page embeds 32 notes and canvases, 10 MB of them and 8
  canvases at most, the images it embeds held within its own images' room. One not found, refused, too deep, or
  holding the note that embeds it shows in red, with why. So does one outside the vault, or
  without one outside the folder shown, as for a wikilink, and an image `![](image.png)` too, in a
  canvas's text card as in a note; but in a note or a canvas opened with neither, an image's
  address may lead anywhere. Among other text, `![[image.png]]`
  is an image and any other embed a link. A block being edited shows its Markdown as written.
- Search in the file (`Ctrl-f`), across the folder with ripgrep (`s`), or find a file by a few
  letters of its path (`Ctrl-k`, or `f`): `ca tes` finds `canvas/test.canvas`. It lists the files
  the tree shows, in closed folders too but not in those `.gitignore` ignores, the ones read last
  first until you type; with a file opened alone, those of its folder.

**Live reload**

- Written in place or replaced by a rename, as agents do, the file is read again and you stay
  where you were.

**Themes**

- The colours of [gpui-design-system](https://github.com/KristenJestin/gpui-design-system), or,
  on [Omarchy](https://omarchy.org) (an Arch Linux and Hyprland setup), its current theme,
  followed live: a theme change cross-fades the window, and formulas and diagrams are drawn again
  in the new colours.

**Settings**

- The settings, the ⚙ button beside "Open" or `Ctrl-,`, open over the window in five sections:
  Look, Layout, Reading, Canvas and Comments. Every key of the config is there with what it does and its
  default; a change is in use at once, written into `config.toml` with the rest of the file kept
  as it is (see Config).
- The fonts are chosen among those installed, each shown in its own face, with a search; the
  fixed-width ones come first for the code.

## Install

Rature is installed from a built release: no Rust, no build, no root.

```sh
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/main/install.sh | sh
```

`main` holds the latest stable release, its script included. For a beta, an alpha or a given
version, take the script from `dev` (`…/rature/dev/install.sh`), as below, or the line a release's
notes give. The same script runs from a clone as `./install.sh`.

Requirements:

- Linux x86_64, with `curl`, `tar`, `sha256sum` and GNU `sort`.
- To start at all, the C library, glibc 2.35 or later, and these: `libstdc++` and `libgcc_s` (GCC's
  runtime), `libz` (zlib), `libfontconfig`, `libxkbcommon`, `libxkbcommon-x11` and `libxcb` (on
  Wayland too).
- To open its window, a Vulkan loader with a driver, and on Wayland `libwayland-client`. For HTML
  pages, and them alone, `libEGL` (Mesa).
- Room: about 70 MiB to download and 180 MiB once installed, over half of it Servo, the engine
  that draws HTML pages.
- Optional: [ripgrep](https://github.com/BurntSushi/ripgrep) (`rg`) to search a folder, and
  `nvim` with `xdg-terminal-exec` for the `e` key.

It downloads the release's archive, checks its SHA-256 sum (a wrong one installs nothing),
installs it as `~/.local/bin/rature`, with `rt` as a link to it, and adds Rature to the
application launcher (its desktop entry and icons go to `$XDG_DATA_HOME`). Then it prints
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
rature notes.md                            # a file
rature docs/                               # a folder: its tree and its README
rt notes.md                                # the same, shorter
rature FILE.canvas --show ID[,ID...]       # a canvas, framed on those cards
rature --new                               # a blank note (or -n)
rature canvas read|edit|create FILE ...    # a canvas from the command line, no window
rature comment list|add|reply|resolve|reopen ...  # the comments on notes, no window
rature events --json                       # the events announced, described for a program
rature --help-writing                      # the writing guide
rature --version                           # the version, its channel and its commit
rature --help                              # these, in short
```

Writing a note or a canvas for Rature, by hand or as an agent? The writing guide,
[docs/writing.md](docs/writing.md), says what it draws (Markdown, links and wikilinks, embeds,
images, a canvas's fields), what it shows as source or leaves out, each with an example;
`rature --help-writing` prints it.

The window opens and the terminal is given back. Every window runs in one Rature process per
user: while it runs, another `rature notes.md` opens a new window on that file, unless a window
shows it already, which is then asked to come to the front (on Wayland the compositor decides,
and may only mark it as asking for attention). `rature` alone, `rature --new` and `Ctrl-Shift-n`
open a new window too, on the start page or a blank note. Each window has its own file, tree,
history and canvas camera; closing the last one ends Rature. The windows are not opened again at
the next launch. A window's title is the name of the file it shows, or of the folder when no file
is, then ` — Rature`; `Rature` alone on the start page.

Started without a file (from the launcher, say), Rature opens the draft written last if one is
kept, else lists the drafts and the recent files and folders, with a new note and buttons to the
desktop's file chooser. With a file open, the "Open" menu of each window offers the same: the
drafts, the recent files and folders (those shown left out), a new note, and a file or a folder
through the chooser. Its button, with the settings' ⚙ beside it, stands in the tree's header,
beside `+` and `⋯`; with no tree (a file opened alone) or the tree hidden, both are in the bar
over the page, beside the path. In a narrow tree, the header makes room for the folder's name:
"Open" becomes its icon, then the folder's icon, ⚙ and `+` leave in turn, the last two still in
`⋯`. A name too long to be whole even so is cut, and takes no more of them away once about a
dozen letters show. A draft another window shows is not opened twice: that window is
asked to come to the front. The recent ones are what you opened this way, or from
the command line, `O` or a save under a new name: a file you go to from the folder or the file
shown (its tree, `f`, `s`, a link, back and forward) stays out of them, and leaves the folder
where it is. Both lists are read without holding the window: on a slow disk, the page and the
menu show them as last read, or only what opens something else, until they are read again. So
are the drafts at launch, the window empty until they are, and the recent ones `O` lists, shown
meanwhile as the last `O` found them.

**`rature canvas`** reads, changes and makes canvases (`.canvas`) from the command line. It needs
no window and opens none, and works whether Rature runs or not: a window open on the canvas
shows each change at once. Everything the window does to a canvas's cards, edges and pen strokes
has an operation, named by id in a JSON array. It prints JSON; an error goes to stderr, ending
with its code in brackets (`[stale]`, `[busy]`...), and the exit status is 1 (2 for a wrong
command line). It reads and writes only regular `.canvas` files, with your rights.

```sh
rature canvas read trip.canvas --summary          # every node, edge and stroke, texts cut to a line
rature canvas read trip.canvas --ids ID,ID        # only those
rature canvas edit trip.canvas '[{"op":"add_node","type":"text","text":"Day two: the harbour"}]'
rature canvas edit trip.canvas - --if-revision REV < ops.json
rature canvas create ideas.canvas                 # a new canvas, never over a file
rature canvas --help                              # every operation, with an example
```

- `read` prints the canvas's `revision` (a hash of its text), its `nodes`, `edges` and `strokes`
  with all their fields, in the file's order, and `problems` when it has flaws (a duplicate id,
  an edge to a missing node): such a canvas is not changed until it is mended. `--ids` keeps to
  the nodes, edges and strokes of those ids, `--summary` cuts each card's text to its first
  line. In a vault, a file card or a group whose file or background image is outside it is named
  in `problems` too, as the window refuses to show it (no folder is shown beside the command:
  outside a vault, none is refused). So is, in a vault or not, a group whose background image is
  not there or cannot be drawn. That does not keep the canvas from being changed.
- `edit` applies the operations (`-` reads them from stdin) in order, all or none, in one write.
  Each touches only the fields it names, replayed by id on the file as it is when it is written,
  under the same lock as the window's own writes: what changed meanwhile, in the window too,
  stays. It prints the new `revision`, and the ids it `created` (by the `ref` each operation
  gave), `changed` and `deleted`. A file card given a file that is not there is written all the
  same, and named in `problems`, beside them (`create` too); so is a card added or changed that
  shows a file outside the vault, whose file is never read (its size and its caption are then not
  an image's). Positions and sizes are rounded to
  whole pixels (199.3 is written 199), a stroke's points to a tenth of a pixel.
- `--if-revision REV`: `edit` is refused as `[stale]`, and writes nothing, if the file's
  revision is no longer `REV`, the one `read` gave: a change is made only to the canvas as you
  read it. With the operations `[]`, it checks the revision and writes nothing.
- `create` makes a new canvas, empty or with operations applied; never over a file that exists,
  and it makes no folder.
- The operations: `add_node`, `update_node`, `delete_node`, `add_edge`, `update_edge`,
  `delete_edge`, `to_front`, `to_back`, `set_style` (the hand-drawn style), `add_stroke`,
  `move_stroke`, `delete_stroke`. A stroke's points are checked before anything is written: two
  numbers each, 4096 at most, as many as the window draws a stroke through. `rature canvas
  --help` gives each operation with its fields and an example; the writing guide's
  [`rature canvas`](docs/writing.md#rature-canvas-a-canvas-without-a-window) shows a list of them
  applied to a canvas.

A file card's path starts from the root of the Obsidian vault the canvas is in, as Obsidian
writes it: the nearest folder, up the path the canvas was opened by (links not followed), that
holds a `.obsidian` folder of yours or of the canvas folder's owner. Outside a vault, it starts
from the canvas's folder. The window and `rature canvas` read it so, and write a card they add
so. A file not found from the vault's root is looked for from
the canvas's folder, where Rature named files before 0.2: such a card keeps showing its file in
Rature, but Obsidian does not find it.

**`rature comment`** takes part in the comments on Markdown notes from the command line, with no
window: a program lists them, comments some words of a note, answers in a thread, resolves it or
opens it again. The note itself is never changed. As `rature canvas`, it prints JSON; an error goes
to stderr, ending with its code in brackets (`[not_found]`, `[ambiguous]`...), and the exit status
is 1 (2 for a wrong command line).

```sh
rature comment list notes/plan.md --open          # the threads still open on a note
rature comment list --folder notes --since 2026-10-31T14:05:00Z
rature comment add notes/plan.md --quote "three weeks" --text "Two are enough." --as Robin
rature comment reply THREAD --text-file answer.md --as Robin --picture robin.png
rature comment resolve THREAD --as Robin
rature comment reopen THREAD --as Robin
rature comment --help                             # every option
```

- `list` gives each thread with its id, its words, the line they start on now (`null` when they are
  no longer in the note), whether it is open, its messages (id, author, origin, text, when it was
  sent), and each time it was resolved or opened again. `--folder` takes every note under a folder,
  those deleted since included (`"there": false`); `--open` leaves out what is resolved; `--since`
  keeps the threads, whole, with something sent, resolved or opened again after a time.
- `add` starts a thread on the words `--quote` gives, as they are read in the note or as they are
  written in Markdown. Not there, they are refused; there several times, they are refused with their
  lines, and `--line` chooses.
- `--text-file` takes the text from a file, or from stdin (`-`), in place of `--text`.
- `--as` and `--picture` are the name and the picture shown; without them, those of
  your settings, your computer account's name when they give none. The name is a label, not a proof: any program of yours can take any.
- What it writes is sent at once. Your own drafts are never shown to it, nor counted, nor said to
  be there: a thread that holds only drafts does not exist for it.

**Events**: Rature announces what happens to the comments on the session's D-Bus, as `app.rature`,
with [bugle](https://github.com/KristenJestin/bugle), for any program that listens. It knows none of
them, and none is needed: with nobody listening, or no bus, nothing changes.

| Event | When | Data, besides `file` and `folder` |
|---|---|---|
| `CommentsSent` | you send comments from the window: one event a sending | `count`, `comments`: `{thread, message}` each, `cut` |
| `CommentResolved`, `CommentReopened` | you resolve a thread from the window, or open it again | `thread` |
| `CommentAdded`, `CommentAnswered` | `rature comment add`, `reply` | `thread`, `message`, `as` |
| `CommentResolvedBy`, `CommentReopenedBy` | `rature comment resolve`, `reopen` | `thread`, `as` |

`file` and `folder` are absolute, links followed; `folder` is the one open in the window, or the
file's. Neither the text of a comment nor the words it is on are ever in an event. One holds 16 KiB
at most: past that, `comments` is cut, `cut` is `true` (else `false`), and `count` stays the whole
number. An event nobody was listening for is gone: a program that starts catches up with
`list --since`, from a little before it last listed; what it has already, it knows by its ids. A
window open on the note shows at once what `rature comment` writes.

**`rature events --json`** prints this list for a program: when each event happens, what each field
is, an example, and the command that reads a note's comments. It answers whether Rature runs or not,
and opens no window.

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
| `o` | outline (on a canvas: the minimap) |
| `Ctrl-=` (or `Ctrl-+`) `Ctrl--` `Ctrl-0` | zoom in, out, reset |
| `zM` `zR` | fold, unfold every JSON or YAML node, or every `<details>` section of a note |
| `za` | open or close the first `<details>` section in sight |
| `r` | the file's raw text, or back to the view it is drawn in (a canvas too); an HTML file's source, or its page. In a note's raw text, `i` goes back to edit it |
| on an HTML page: a click or `i`, `Esc` | give the page the keyboard, take it back |
| a double, a triple click, a drag, `v` | in a note: select a word, a paragraph, a passage; the first word in sight |
| click | in a note: follow a link, tick a task, select an image, open or fold a section |
| `Ctrl-z`, `Ctrl-Shift-z` or `Ctrl-y` | in a note: undo what you wrote in it, redo |
| with a passage selected: `j` `k`, `Down` `Up` | the next block, the one before |
| with a passage selected: `h` `l`, `Left` `Right` | the word before, the next one |
| with a passage selected: `Shift` and one of these | extend it |
| with a passage selected: `Ctrl-c`, `Esc` | copy its words, end the selection |
| with a passage selected: `c`, `Enter`; `i` | comment it; edit it |
| `]t` `[t` | next, previous thread of the note |
| with a thread open: `Enter`, `x`, `Delete`, `Esc` | answer, or go on with the draft; resolve it, or open it again; delete it, once confirmed; close it |
| `C` | the list of the note's comments; `j` `k`, `Enter` in it |
| `Ctrl-Shift-Enter` | send all the note's drafts |
| typing a comment: `Ctrl-Enter` | send it, alone |
| typing a comment: `Esc` | keep it as a draft |
| `e` | open the file in nvim, in a new terminal (`xdg-terminal-exec`) |
| `q` | close the window (the last one quits) |

**Search and open**

| Keys | Action |
|---|---|
| `Ctrl-f`, `n` `N`, `Esc` | search the file, next and previous hit, clear (on a canvas: its cards) |
| `Ctrl-k`, `Ctrl-p`, `f` | find a file in the folder (with nothing open: open one); the first two from anywhere in the window, a canvas too, where `f` follows its changes instead |
| `s`, `Ctrl-Shift-f` | search the folder (ripgrep) |
| `O` | open a recent file or folder, or a path (`Tab` completes it) |
| in a picker (`Ctrl-k` `s` `o` `O`): `Up` `Down`, `Ctrl-p` `Ctrl-n`, `Ctrl-k` `Ctrl-j`, `Esc` | previous, next, close (the keys go back where they were) |
| on the start page: `j` `k`, `Enter` or `l`, `n` | move, open, new note |
| `Ctrl-n` | a blank note, from anywhere in the window |
| `Ctrl-Shift-n` | a new window, on the start page |
| `Ctrl-,` | the settings, from anywhere in the window (or the ⚙ button beside "Open"); again, or `Esc`, closes them |
| the settings: `↑` `↓`, `Tab` `Shift-Tab` | the section before, the next one; into the settings and through them, round to the sections |
| on a setting: `←` `→`, `Space`, `Enter` | the choice beside; a switch turned, a font's list opened, a reset done (in the list: `↑` `↓`, `Enter`, `Esc`) |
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
| `i` | edit the note, from what is selected, else the last click, else the first block in sight |
| click, double click | put the caret, in any block; select a word |
| `Ctrl`-click | follow a link |
| `Esc`, `Ctrl-Enter` | read again |
| `Enter`, `Enter` twice | in a paragraph: a new line, kept once read; a new paragraph (a third time in a quote: out of it) |
| `Ctrl-z`, `Ctrl-Shift-z` or `Ctrl-y` | undo, redo |
| `Ctrl-a` | select the whole note: `Ctrl-c` `Ctrl-x` copy or cut its Markdown, typing replaces it (`Ctrl-z` undoes what was typed, then brings the note back), an arrow ends the selection |
| `Ctrl-s` | save and format; a blank note: save it as a file, through the dialog |
| `Ctrl-Shift-s` | save as another file, which the window follows |
| `Shift-Delete` | throw the draft shown (or selected on the start page) away, once confirmed |
| table: `Tab` `Shift-Tab` | next, previous cell |
| table: `Alt-Shift` and an arrow | add a row above or below, a column left or right |
| table: `Alt-Shift-Backspace`, `Alt-Shift-Delete` | delete the row, the column |
| list: `Tab` `Shift-Tab` | nest, un-nest the item |

**Canvas**

| Keys | Action |
|---|---|
| click, `Shift`-click | select a card, an edge or a stroke; add it to the selection, or take it out |
| drag, `Alt` drag | move or resize cards on the grid, freely; on empty space, pan |
| the wheel, `Shift` and the wheel, `Space` held and a drag | pan, sideways, anywhere |
| `Ctrl` and the wheel, a pinch, `Ctrl-=` (or `Ctrl-+`) `Ctrl--`, `Ctrl-0` | zoom around the pointer, back to 100 % |
| arrows, `Shift` and an arrow | nudge the cards and strokes selected a step of the grid, five steps; with nothing selected, pan |
| `Ctrl` and an arrow, `Ctrl-Shift` and an arrow | nudge them 1 or 10 pixels, off the grid |
| double click | on empty space or a group: a new text card; on a text card: type it; on a file or link card: open it; on an edge: type its label |
| `Ctrl`-click | open a file or link card; on a link or an image of a card's text or a file card's preview, follow it |
| a drag from the handle at the middle of a card's side | an edge to the card it is let go on |
| `Enter` | type the text card selected, or the edge's label |
| `Esc`, `Ctrl-Enter`, `Ctrl-s` | stop typing; write what was typed now |
| `Enter` on an image card, a double click on its caption | type its caption (a click on it selects the card); `Enter` or `Esc` stops, a blank caption is removed |
| `Delete` | delete the cards, the strokes or the edge selected |
| `Ctrl-d` | duplicate the cards, groups and strokes selected, with the edges between them, a step of the grid away; the copies selected, one `Ctrl-z` takes them away |
| a file dragged from the tree, an image from the file manager | a card where it is dropped: a png, jpeg, gif, webp or svg shows its image, 400 wide; another file from the tree is a file card |
| `Ctrl-z`, `Ctrl-Shift-z` | undo, redo |
| `p`, `Esc` | the pen on, off: a drag draws a stroke in the colour of its tools |
| `Esc` | the selection again, from any tool of the toolbar |
| `f` | follow the changes written from outside, or stop (`Ctrl-k` finds a file) |
| `w` | draw the outline of the cards or the edge selected by hand, or ruled, in turn (see Config) |
| `W` | give their outline back to the canvas's setting |
| `]c` `[c` | next, previous change, or card just written from outside |
| `m`, `D` | mark read; compare with the last read, or with git `HEAD` |
| `o` | show or hide the minimap; in it, a click or a drag moves the view |
| `Ctrl-f`, `Enter`, `n` `N`, `Esc` | find a card, frame the first one found, the next and previous, clear |

**Slides**

| Keys | Action |
|---|---|
| `j` `k`, arrows, `Space` `Shift-Space`, `PageDown` `PageUp` | next, previous slide |
| `gg` `G`, `Home` `End` | first, last slide |
| `Enter`, `i`, click | type the title; the text clicked |
| `Esc`, `Ctrl-Enter` | stop typing |
| `Ctrl-b` `Ctrl-i` `Ctrl-k` | bold, italic, a link, on what is selected or the word at the caret |
| `Ctrl-m` | a slide after this one, its layout chosen |
| `Ctrl-d`, `Delete` | duplicate, delete the slide |
| `Alt-Up` `Alt-Down` | move the slide up, down |
| `Ctrl-z`, `Ctrl-Shift-z` or `Ctrl-y` | undo, redo |
| `Ctrl-Shift-u` | the source panel: the slide's settings and Markdown, or the whole file |
| `r` | the whole file's raw text, or back to the slides |
| `F5`, `Shift-F5` | present from this slide; with the presenter's view |
| presenting: `Right` `Down` `Space` `PageDown` `Enter`, a click | next slide |
| presenting: `Left` `Up` `Shift-Space` `PageUp` `Backspace` | previous slide |
| presenting: `Home` `End` | first, last slide |
| presenting: `p`, `Esc` | the presenter's view or the slide (on one screen); leave |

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
| right click, `+` | a new note, presentation, canvas or folder; by a right click, open the folder in the file manager, rename, delete |
| in a menu of the tree (right click, `+`, `⋯`): `Esc` | close (the keys go back where they were) |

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
line_numbers = true      # false: no line numbers beside a file's source
# The names and patterns ("*.log") a folder's tree and the file finder leave out:
hidden = [".git", ".hg", ".svn", "node_modules", "__pycache__", ".DS_Store", "Thumbs.db"]
canvas_grid = "dots"     # or "lines", or "none": a canvas's grid, which cards snap to
canvas_style = "clean"   # or "draw": a canvas's outlines drawn by hand
comment_name = ""        # who signs the comments you write; empty, the computer's account
comment_picture = ""     # the name of the picture the settings copied; empty, your initials
```

Opening another file fades its page in as it rises into place, and the tree's highlight slides
to it. A slide added to a deck, or duplicated, opens its place in the list, which scrolls to it,
and fades in. `motion = false` turns off these and every other animation: blocks and cards arriving,
folders opening and closing, fades and slides. Left on, the desktop's wish for reduced motion is
followed.

`hidden` lists what a folder's tree and the file finder leave out, files and folders alike, in any
folder opened: whole names, or patterns as in a `.gitignore` (`*.log`), without `/`. It replaces
the default list: `[]` hides nothing, not even `.git`. An entry that is no pattern hides nothing,
and the settings say it. In the settings, a field adds an entry and each has a button that removes
it.

A canvas's grid has a step of 20, a stronger line every 5; it thins out as the board zooms out.
Cards moved, resized or nudged on the board snap to it (`Alt` held while dragging, or `Ctrl`
with the arrows, places them freely); with `canvas_grid = "none"` nothing snaps. The grid is the
window's alone: `rature canvas` writes positions as they are given.

Whatever the theme, dark or light, a card, a group or a link with no colour of its own is
outlined at a contrast of at least 3:1 against the board (WCAG's for the parts of an interface),
its fill a step above the board's, and the grid stays fainter than that outline. A card with a
colour of its own keeps it.

With `canvas_style = "draw"`, the outlines of a canvas's cards, groups and edges are drawn by
hand: a small wobble along each side, corners that do not quite meet, an edge's curve and its
arrows wobbling likewise; so are the green and yellow outlines and the ghosts of what changed
(the light of cards an outside write just touched stays ruled). Each keeps its own outline, the
same at every frame. A card or an edge may choose for itself with a field of its own in the canvas,
`"rature-style": "draw"` or `"clean"`, which Obsidian keeps as it is. `w` on a canvas sets it on
the cards (groups too) or the edge selected, drawn and clean in turn, the first press giving
the other style than the one seen; `W` removes it, giving them back to the setting. Each press
is one change, undone by `Ctrl-z`. `rature canvas edit` sets or removes it with `set_style`,
and `rature canvas read` shows it. Another value of the field is drawn as the setting says, and
kept by any other change; `w` replaces it, `W` removes it.

`theme = "desktop"` follows Omarchy's current theme as it changes; elsewhere, or with a theme
Rature cannot use, the window shows its own dark colours. `"dark"` and `"light"` are Rature's own,
whatever the desktop.

The settings (`Ctrl-,`, the ⚙ button beside "Open", or "Settings" in the "Open" menu) open over
the window, on the section Look; a bar on their left goes to Layout, Reading, Canvas and Comments. They show
every key with what it does and its default, and the arrow beside a key that is not at its default
brings it back. There is nothing to confirm: a change is in use at once, on the page or the canvas
behind too. It is written into `config.toml` as an edit of that one value, so the file's comments,
the order of its keys and the keys Rature does not know stay as they are; a link to the file is
written through.
A font is chosen in the list of those installed, which a search narrows by name; for the code, the
fonts whose `i` is as wide as their `M` come first. A font installed while Rature runs is listed
at its next start.
`comment_name` signs the comments you write from then on, those already sent keeping their name:
one line of 60 characters at most. The picture beside it is chosen in the settings, which copy it
with the comments, so that the original may go: a file that is no image is refused.
A value refused says why in its card and is not written: a width or a size out of its bounds
(tree 120 to 800 pixels, column 320 to 2400, text 8 to 48), a hidden entry that is no pattern. The
file edited by hand while the window is open is read again; one that does not read keeps the
settings in use, and they say why. A file over 64 KB, or not UTF-8, is neither read nor
written.

## Where it keeps things

Rature writes nothing next to the files you read. Besides its config, it keeps its state in
`$XDG_STATE_HOME/rature` (`~/.local/state/rature` by default): reading positions, the files left
in their raw view, recent files and folders, the files shown last, a snapshot of each file as you
last read it, which "what changed" compares to, the drafts of the blank notes not saved yet
(`drafts/`, one Markdown file each), and the comments on your notes (`comments/`, one JSON file per
note, and a copy of the authors' pictures).

- The folder is readable by you alone (`0700`, its files `0600`), so a copy of a private note
  stays private.
- It does not grow for ever: snapshots are kept for the 500 most recent files and 90 days at
  most, reading positions for 1000 files and 90 days, and so are the files left raw. Drafts stay
  until saved or discarded; an empty one goes, and one is always drawn when it opens.
- The files shown last are the last 200 files shown and folders opened, however you reached
  them: `f` lists them first, and a blank note's save dialog opens in the folder of the latest.
  A file or folder renamed in the tree is followed; one deleted there is forgotten.
- Comments never go by age or number. They follow a note renamed in the tree, alone or with its
  folder, and a blank note once it is saved; those of a note deleted, or moved by another program,
  stay, and can be given to another note. A file of comments that cannot be read is left as it is.

## Limits

- A deck's layouts are Rature's own: elsewhere, Marp included, a slide shows its content in one
  column. Marp's CSS themes are not drawn, and there is no export: see
  [docs/slides.md](docs/slides.md#limits).
- A canvas on a slide is drawn by Rature alone: elsewhere, Marp included, its link shows as a broken
  image, or as nothing.
- A deck's transitions are none, fade and slide. Another of Marp's is kept in the file and shown by
  its name, but played as a fade, where Marp plays it as written.
- The slide goes to a second screen by itself only on a Wayland compositor with layer surfaces
  (Hyprland, Sway, KDE Plasma). On GNOME it opens where the desktop chooses, to be moved; on X11,
  the slide and the presenter's view share one window (`p`).
- The file finder lists the first 50,000 files of a folder and shows the 200 best matches.
- Linux only: one process per user through a Unix socket, the XDG file chooser, nvim through
  `xdg-terminal-exec`.
- Editing is per block: nothing is selected over several. A heading shows its marks while you edit it,
  as bold text or a link does at the caret, so the text shifts by their width. `Enter` splits a block
  only once it is saved. Of a table's cell and a list's item, nothing stays selected once read.
- A link follows the first click: its words are selected by a drag or by `v`, not by a double click.
- A passage is selected in a note only, and not from its raw view, a card or a slide. It is copied as
  it reads, without its Markdown: a list's items without their bullets, a row's cells apart by a
  tab, a formula as its source. `Ctrl` held, a drag selects nothing. HTML in a quote or a list is
  taken whole, and what a folded section holds is taken with it when the passage goes over it.
- A comment is on a Markdown note drawn: not on its raw view, a canvas, slides, a source or an HTML
  page.
- A `<details>` section is one block: edited whole, as its source, and shown old and new when
  something in it changed. Text in it with no blank line after its tags is read as HTML, not as
  Markdown. A comment, never shown, is edited in the raw file (`e`).
- "What changed" covers Markdown files and canvases only. A paragraph holding math is shown old
  and new, not word by word. Your own edits in a note count as changes until you mark it read; a
  canvas marks its own writes read at once.
- Lists, quotes, footnotes and `<details>` sections are drawn 24 deep, one inside the other, and
  12 deep in a note embedded in a page: what is nested deeper is shown as it is written, with a
  line saying so (of a section, its tags only). A
  note nested more than 100 deep is shown so whole. Bold, italic, struck text and links past 32
  one inside the other keep their marks as text. `Ctrl-s` saves a note nested that deep without
  formatting it. A YAML file nested more than 128 deep is shown as its text, as a JSON file is; so
  is one whose aliases copy more than 250,000 values (64 bytes of a long text count as one), with a
  line saying why, in a note's front matter too.
- A JSON or YAML value stays on one line: a long value scrolls sideways. A CSV cell stays on one
  line too, its line breaks shown as `↵`, cut to its column (40 characters at most): hovering or
  selecting it shows it whole. Columns are sized by counting characters, not measuring them.
- A CSV file shows its first 100,000 rows, 1,000,000 cells and 256 columns, and 4 KB of each
  cell; the line under the table says what is left out. A quote not closed within 64 KB is read
  as a plain character.
- An image in a page, opened on its own, in a canvas's file card or behind a canvas's group, is
  not drawn when it is not a regular file (a pipe, a device), when it is larger than 10 MiB, or
  when it is larger than 8192 pixels a side; nor are the images of a page past 256 MiB in all, as
  read from their files, nor those of a canvas's image cards and groups together (those read
  last; one is tried again when its file changes). A Markdown card's images count as its page's,
  apart. The images decoded to be drawn take more: up to four bytes a pixel. What is wrong is
  said by what the file holds, not by its name: it is empty, it is not an image, it is a broken
  SVG, or it is a PNG, a JPEG, a GIF or a WebP whose end is missing; a group says it at its foot.
  A JPEG is said so only when it ends before its pixels: cut among them, it is drawn. An SVG
  that names an image file (`<image href="photo.png">`) is not drawn either, only its own images,
  in `data:` addresses, are; nor is a compressed SVG (`.svgz`), or one that holds a compressed
  SVG; nor one whose elements nest more than 100 deep, or that holds images three deep; nor one
  whose elements draw one another (`<use>`, a pattern, a marker, a clip, a mask, a filter) more
  than 500,000 times. What a `<style>` sheet names counts as what an attribute does. In a page,
  QOI, OpenEXR, HDR, DDS and Farbfeld images are not drawn.
- An animated GIF or WebP plays in a page and opened on its own, round and round, and on a
  canvas in an image card or a Markdown card, close up. On a canvas it plays only while it is in
  sight and at least 24 pixels a side on screen (a Markdown card's image counted at its own size,
  no wider than its card, and in sight with its card), and only while the window draws: it shows
  its first frame otherwise, further out, behind a group, and with `motion = false`. A frame said
  to last 10 ms or less lasts 100 ms, as in a browser. One of more than 1000 frames, or of more
  than 8192 by 8192 pixels in all its frames together, is not drawn, wherever it is. Its frames
  are decoded once read, four bytes a pixel, and count as such against the 256 MiB of a page's
  images, or of a canvas's image cards and groups.
- Obsidian does not show the pen's strokes, the hand-drawn style or the captions.
- On the board, a double click or the toolbar makes a text card, a group or an image's file
  card, and a drop a file card: a link card is made with `rature canvas` (or Obsidian). The
  board gives a card or an edge a colour of the presets, not another (`#RRGGBB`), does not move
  an edge's end to another card or side, nor change a card's file, heading or address; `rature
  canvas edit` does all of these (`update_node`, `update_edge`).
- On the board, cards are selected by clicks only, not by a box drawn around them (a drag on
  empty space pans), and they are duplicated (`Ctrl-d`) but not copied or pasted. `Ctrl-z`
  undoes the window's own changes, not those written from outside.
- A canvas embedded in a page is a picture of it, its cards drawn as the board draws them at the
  same zoom: it is not moved, zoomed nor edited there, and its images take 32 MiB at most. A note embedded among other text, or in a heading or a table's
  cell, is a link to it; in a canvas's card, only an image is embedded. Obsidian's block
  references (`#^id`) show the whole note. A wikilink's name not yet found is not looked for
  again until the page is read again; the folder listed for names holds 50,000 files at most.
- An image dropped onto a canvas that would not be drawn makes no card, and the window says why
  (too large, not a regular file...). `rature canvas edit` adds a file card for any file it is
  given: the board then shows such an image's card with the reason it is not drawn.
- A raw view opens at its top and keeps no reading position of its own: an anchor or a line of
  the folder search does not scroll it, and the drawn view's position stays as it was. It shows
  no change marks; back in the drawn view, they are there again. `Ctrl-f` does not search it.
- The column of line numbers has room for three digits at least. The empty line after a file's last
  line break has a number too. Code that is not valid UTF-8 has no line numbers, nor has a
  canvas's card showing a file's source.
- An HTML page is drawn by Servo 0.8, which is not a whole browser: what it does not support yet
  is missing or drawn otherwise. Without libEGL, the page is not shown; its source is.
- Rature's own keys do not scroll an HTML page, search it (`Ctrl-f`) or zoom it: the wheel scrolls
  it, and so do its own keys once it has the keyboard. It has no outline and no change marks, and
  keeps no reading position once left. A link to an anchor of another HTML file opens it at its
  top. A page has no clipboard and plays no video, its frames and the forms it sends are refused,
  and a file over 64 MiB is not given to it (the page itself: 10 MB). An input method's window
  stands at the page's corner, not at its caret.
- When an SVG written in an HTML page is made again or changes colour, the page stays as it was
  until the new one is drawn, for a quarter of a second at most. Under the pointer (`:hover`), an SVG
  takes its new colour when it is inside the element pointed at, not beside it, and at the end of
  a transition, not along it; it does not follow `:focus`, `:active` or `:checked`.
- Assistive technology is told the name of an HTML page's file, and nothing of what it holds: its
  source has to be read from the file.
- On a canvas, an HTML file's card shows its source.
- Italic text in a font that has no italic is drawn in Geist's (Geist Mono's for inline code). In
  a script Geist does not have (Chinese, Arabic...), it may stay upright.
- Code is coloured up to 4 KB of each line, in a raw view, a code file or a code block: the rest
  of a longer line is drawn plain.

## Development

Building from source needs a Rust toolchain, 1.95 or later, the window's system libraries with
their headers, and what Servo's build takes: clang with libclang, cmake, python3 and the libraries
`.github/workflows/ci.yml` installs. Servo makes a first build long (about 20 minutes more) and
needs several gigabytes of disk:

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

CI checks every pull request, and every push to `dev`, `main`, `stable/*` and `next/*`; a push to
another branch runs nothing until it has a pull request. Once the checks pass, it publishes a build
of `main` (stable), `dev` (beta), `stable/X.Y` (rc), `next/X.Y` (next) and each pull request from a
`feat/` or `fix/` branch (alpha): see [docs/releases.md](docs/releases.md).

[`examples/weather-station/`](examples/weather-station/) is a small invented project that
covers every view but an HTML page: Markdown with links, a broken one, an alert, a table and
footnotes, plus CSV, JSON, YAML, an image, code, a canvas (`station.canvas`) and slides
(`talk.md`).

[`tools/capture.sh`](tools/capture.sh) captures the window into a PNG, inside a nested headless
Weston with its own `HOME`, XDG folders and X display, never your session:

```sh
tools/capture.sh examples/weather-station out.png
```

Environment variables tune it: `KEYS` types keys into the window first, `THEN` runs a command
afterwards (to change the file, say), `STATE` starts from a given state folder, `OMARCHY=1` uses
a copy of the current Omarchy theme, `W` and `H` set the size. It needs `weston` (with
Xwayland), `bwrap` (bubblewrap), `weston-screenshooter`, `dbus-daemon` and ImageMagick.

[`tools/nested.sh`](tools/nested.sh) is how this tool and the two below start Weston. Left to
itself, Weston can take your desktop's X display and remove its socket when it stops, so it gets,
through `bwrap`, a `/tmp` and a network of its own, and the programs it shows see its X socket
alone. They have no network. Where `bwrap` may not make user namespaces, as on Ubuntu 24.04 by
default, the tools stop and say so, and nothing is started.
[`tools/test-nested.py`](tools/test-nested.py) checks all this, in CI only.

[`tools/a11y-tree.py`](tools/a11y-tree.py) prints what assistive technology is told of the window,
isolated the same way: see [docs/accessibility.md](docs/accessibility.md), "Testing it again".

[`tools/html-window.py`](tools/html-window.py) drives the window on an HTML page and checks each
step, isolated the same way; CI runs it on the binary it packages.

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
[dprint](https://dprint.dev); the pen's strokes outlined by
[perfect_freehand](https://crates.io/crates/perfect_freehand); HTML pages rendered by
[Servo](https://servo.org), shown by [`crates/gpui-servo`](crates/gpui-servo) (MPL-2.0).

## License

Rature is free software under the GNU Affero General Public License, version 3 only
(`AGPL-3.0-only`). See [LICENSE](LICENSE).

The default fonts, Geist and Geist Mono, are by
[The Geist Project Authors](https://github.com/vercel/geist-font), under the SIL Open Font
License 1.1. They are embedded through gpui-design-system, their italics by Rature itself
([assets/fonts/](assets/fonts/)); the licence text is kept in
[assets/fonts/OFL.txt](assets/fonts/OFL.txt).

Servo and a few other components built into the binary are under the Mozilla Public License 2.0.
Each release's archive names them in `LICENSE-third-party.txt`, with their versions, where their
source is and the licence's text; `tools/notice.sh <version>` prints it from a clone.

The other components are under licences of their own (MIT, Apache-2.0, BSD, ISC, Unicode...). The
archive gives them all in `LICENSE-dependencies.txt`, each with its version, its licence and the
text of it; `tools/notice.sh --dependencies <version>` prints it. Portions of this software are
copyright © The FreeType Project ([freetype.org](https://www.freetype.org)), all rights reserved.
