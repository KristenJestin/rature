# Writing for Rature

What Rature draws of a note or a canvas you write for it, and what it shows as source or leaves
out. It is meant for anyone who writes notes that will be read in Rature: people, and agents
writing specs, reports or plans for someone to proofread. `rature --help-writing` prints this
guide.

Each example below is checked by Rature's tests. A block marked `markdown example` is the text of
a note, `garden/page.md`; the line `Shows:` after it is what Rature makes of it, in the words the
tests use. `garden/` is an Obsidian vault (it holds a `.obsidian` folder) with these files in it:

- `plan.md`: the headings `Plan`, `Raised beds` (followed by "Four beds, a metre wide.") and
  `Tools`;
- `seeds/tomato.md`;
- `board.canvas`: two cards and an edge;
- `sky.png`, and `sprout.gif`, an animated GIF.

The canvases of the examples are in `garden/boards/`.

## In short

- Rature reads CommonMark with GitHub's additions: tables, task lists, strikethrough, footnotes
  and bare web addresses. Also math between `$` and `$$`, YAML and TOML front matter, GitHub's
  five alerts, Mermaid diagrams, and Obsidian's wikilinks and embeds.
- Write links as paths relative to the note's folder (`[plan](plan.md)`), or as wikilinks
  (`[[plan]]`).
- A few HTML elements are drawn, `<details>` among them; any other HTML is shown as its source. A
  `chart` code block is shown as code.
- A canvas is JSON Canvas 1.0, as Obsidian writes it. Make or change one without a window with
  `rature canvas` (`rature canvas --help`).
- A note whose front matter says `marp: true` is a deck, and opens as slides (see Slides).
- `r` shows the text of a note or a canvas exactly as written, beside the view it is drawn in:
  check there what Rature did not draw.

## Markdown

### Headings

```markdown example
# Garden

## Raised beds
```

Shows: heading 1 `Garden`; heading 2 `Raised beds`

Six levels, `#` to `######`, or a line underlined with `===` or `---`. Each heading gets an
anchor as GitHub makes it: lower case, spaces as `-`, punctuation dropped, a repeat numbered
(`raised-beds-1`). The outline (`o`) lists the headings.

### Text

```markdown example
Some **bold**, *italic*, ~~struck~~ and `code` words.
```

Shows: bold `bold`; italic `italic`; struck `struck`; inline code `code`

```markdown example
First line,\
second line.
```

Shows: line break

A line ending with `\` or two spaces breaks there; any other line break joins the lines, as in
any Markdown. A line of `---`, `***` or `___` alone, after a blank line, is a rule.

### Lists and tasks

```markdown example
- [x] Sow the beans
- [ ] Water them
- Mulch

3. Rake
4. Hoe
```

Shows: list; task done `Sow the beans`; task open `Water them`; item `Mulch`; numbered list from 3; item `Rake`

A numbered list starts at its first number. Lists nest by indenting. A click on a task's box
ticks it, in the file.

Lists, quotes, footnotes and `<details>` sections nest 24 deep at most, one inside the other, 12 in a note embedded:
what is deeper shows as its source.

### Quotes and alerts

```markdown example
> Plant after the last frost.

> [!WARNING]
> Mind the slugs.
```

Shows: quote; paragraph `Plant after the last frost.`; alert Warning; paragraph `Mind the slugs.`

The alerts are GitHub's five: `[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` and
`[!CAUTION]`, in any case, each in its colour with its name above. Obsidian's other callouts are
plain quotes, their marker kept as text:

```markdown example
> [!todo] Buy seeds
```

Shows: quote; paragraph `[!todo] Buy seeds`

### Tables

```markdown example
| Bed | Crop |
|:----|-----:|
| 1 | Beans |
| 2 | [[seeds/tomato\|Tomatoes]] |
```

Shows: table 3 rows 2 columns; wikilink `Tomatoes` to `seeds/tomato.md`

The first row is the head. The colons of the second row are not followed: every cell is aligned
left. A cell stays on one line; an image in it shows as its alternative text, a link to the
image. In a table, a wikilink's `|` is written `\|`.

### Code

````markdown example
```rust
fn main() {}
```

```
plain text
```
````

Shows: code `rust`, coloured; code, plain

A fenced block is coloured when its language is known, by its name or its usual file extension.
Coloured languages include `rust`, `python`, `py`, `js`, `ts`, `tsx`, `sh`, `bash`, `json`, `yaml`, `toml`, `html`, `css`, `sql`, `go`, `c`, `cpp`, `java`, `diff`, `markdown` and `mermaid`.
A language it does not know is shown as plain code. So is a `chart` block: Rature draws no chart.

````markdown example
```chart
{"type": "bar", "x": ["May"], "series": [{"name": "Beans", "values": [3]}]}
```
````

Shows: code `chart`, plain

Every code block has a Copy button. An indented block (four spaces) is code too, plain.

### Diagrams

````markdown example
```mermaid
flowchart LR
  Sow --> Water
```
````

Shows: diagram

A `mermaid` block is drawn as its diagram, in the theme's colours. One that cannot be drawn shows
the error above its source.

### Math

```markdown example
Area: $w \times l$.

$$
\sum_{i=1}^{n} b_i
$$
```

Shows: inline formula; formula

TeX between `$` sits in its line; between `$$`, on its own. A formula that cannot be drawn is
shown as its source, with the error for a block.

No space follows the `$` that opens a formula in a line; none comes before the `$` that closes it,
and no digit after. So amounts stay text:

```markdown example
Beans cost $5 and peas $6.

Seeds: 5$ and 6$.
```

Shows: paragraph `Beans cost $5 and peas $6.`; paragraph `Seeds: 5$ and 6$.`

Two amounts written both ways may still read as a formula (`$6 or 5$`): write each `$` as `\$`.

### Footnotes

```markdown example
Beans fix nitrogen.[^1]

[^1]: In their roots.
```

Shows: footnote reference `1`; footnote `1`; paragraph `In their roots.`

The reference is a raised link to its note, which stays where it is written.

### Front matter

```markdown example
---
title: Garden
tags: [beans, peas]
aliases:
---
```

Shows: front matter `title`: `Garden`; front matter `tags`: `beans, peas`; front matter `aliases`, empty

YAML at the very top of the file shows as a small table of keys and values; a list of plain
values is joined by commas, its empty items left out, a deeper value shows as `…`, and a key with
no value (nothing, `null`, `~`, `""`, `[]` or `{}`) as a dimmed `—`. YAML that is not a mapping
shows whole. TOML front matter, between `+++` lines, shows as YAML's does; TOML that does not
parse shows whole:

```markdown example
+++
title = "Garden"
tags = ["beans", "peas"]
+++
```

Shows: front matter `title`: `Garden`; front matter `tags`: `beans, peas`

### Slides

A Markdown file whose front matter says `marp: true` is a deck: it opens as slides rather than as a
page, each horizontal rule (`---`) starting a new one. Embedded in a note, or on a canvas's card, it
is drawn as a note. How to write one (the directives, the layouts, the themes, speaker notes, what is
kept and not drawn) is in
[docs/slides.md](https://github.com/KristenJestin/rature/blob/main/docs/slides.md).

### HTML

```markdown example
<details>
<summary>More</summary>

Beans *climb*.

</details>

Press <kbd>Ctrl</kbd>, water with H<sub>2</sub>O, pick what is <mark>ripe</mark>.

<div>As written</div>

A <b>tag</b>.
```

Shows: section `More`, folded; paragraph `Beans climb.`; italic `climb`; inline code `Ctrl`; below the line `2`; highlighted `ripe`; code `html`, coloured; inline code `<b>`; inline code `</b>`

- `<details>` is a section folded under its `<summary>`, or open when written `<details open>`; a
  click on the summary or `za` opens and folds it. Leave a blank line after its tags: text right
  under them is read as HTML, not as Markdown. One never closed shows as its source.
- `<br>`, `<kbd>`, `<sub>`, `<sup>`, `<mark>`, `<u>` and `<s>` are drawn as what they mean, and
  `<a href>` and `<img src>` as Markdown's links and images. Comments are hidden.
- Any other block of HTML is shown as its source, coloured as HTML, and any other tag among text
  as inline code. Nothing is run. Write Markdown where it says the same.

## Links

### Markdown links

```markdown example
[The plan](plan.md), [its beds](plan.md#raised-beds), [no such part](plan.md#orchard), [below](#garden), [gone](gone.md), [a site](https://example.org).

# Garden
```

Shows: link `The plan` to `plan.md`; link `its beds` to `plan.md#raised-beds`; link `no such part` to `plan.md#orchard`; link `below` to `#garden`; broken link `gone`; web link `a site` to `https://example.org`

- A path is relative to the note's folder, or absolute; `%20` stands for a space. An anchor is
  a heading's (as above) or a footnote's (`#fn-1`).
- A link to a file that is not there, or to an anchor this note does not have, shows in red. An
  anchor in another file is not checked.
- A click on a link follows it where the note is read, `Ctrl`-click where it is edited: a file opens
  in Rature, at its heading.
- Only `http`, `https` and `mailto` links open outside Rature, in the desktop's browser or mail.
  These and any other scheme (`file:`, `vscode:`...) show an arrow out of a box after their text;
  the other schemes never open.
- A bare `https://...` address is a link too.

A reference link leads where its definition says; the definition itself shows nothing. One
whose label is not defined is plain text, brackets and all:

```markdown example
See [the plan][p], [p][] or [p], not [the orchard][o].

[p]: plan.md
```

Shows: link `the plan` to `plan.md`; link `p` to `plan.md`; paragraph `See the plan, p or p, not [the orchard][o].`

An image by reference, `![alt][ref]`, is an image as `![alt](address)` is.

### Wikilinks

```markdown example
[[plan]], [[plan|our plan]], [[plan#Raised beds]], [[plan#Raised beds|beds]], [[plan#^first]], [[tomato]], [[seeds/tomato]], [[#Wikilinks]], [[orchard]].

# Wikilinks
```

Shows: wikilink `plan` to `plan.md`; wikilink `our plan` to `plan.md`; wikilink `plan > Raised beds` to `plan.md#raised-beds`; wikilink `beds` to `plan.md#raised-beds`; wikilink `plan > ^first` to `plan.md`; wikilink `tomato` to `seeds/tomato.md`; wikilink `seeds/tomato` to `seeds/tomato.md`; wikilink `Wikilinks` to `#wikilinks`; broken wikilink `orchard`

A wikilink shows its text after `|`, else its target, a heading after ` > `. A click follows
it to the file, then to its heading (of `[[note#A#B]]`, the last one, `B`). `#^block` opens the
note at its top. One that finds nothing shows in red.

How its file is found, as Obsidian finds it:

1. as a path from the note's folder, then from the vault's root, each as written and then with
   `.md` added (`[[plan]]` is `plan.md`; another extension is written: `[[board.canvas]]`). The
   vault's root is the nearest folder up the note's path, links not followed, that holds a
   `.obsidian` folder of yours;
2. else by its name, or the end of its path (`[[seeds/tomato]]`), in any case: the file nearest
   the note in the folder shown beside it (the tree's, when it holds the note and is inside its
   vault; else the vault; else the note's folder), what `.gitignore` hides left out, 50,000 files
   at most.

None leads out of the vault; without a vault, out of the folder shown; with neither, out of the
note's folder. What counts is the real file, symbolic links followed: a link in the vault to a
file outside it is refused, its wikilink in red and opening nothing; a link to a file inside it is
followed. A name not found is not looked for again until the page is read again.

Wikilinks are read in paragraphs, headings, list items and table cells; not in code, nor in the
text of a Markdown link. Marks inside one break it:

```markdown example
`[[plan]]` and [[plan *now*]].
```

Shows: inline code `[[plan]]`; italic `now`; paragraph `[[plan]] and [[plan now]].`

### Embeds

A paragraph that is only `![[file]]` shows the file in the page, read only:

```markdown example
![[plan#Raised beds]]

![[plan#Orchard]]

![[board.canvas]]

![](board.canvas)

![[sky.png|300]]

![[orchard]]
```

Shows: embedded note `plan > Raised beds`; in `plan > Raised beds`: paragraph `Four beds, a metre wide.`; embedded note `plan > Orchard`, all of it; embedded canvas `board.canvas` of 2 cards; embedded image `sky.png`; embed `orchard` not shown

- `![[note]]` shows the note's blocks in a frame, its name above; `![[note#Heading]]` only that
  heading's part, down to the next heading of its level or above. A heading it does not have
  shows all of it, said in orange. `Ctrl`-click opens the note; a link in it is followed as the
  page's own are.
- `![[board.canvas]]`, or a lone `![](board.canvas)`, draws the canvas whole, to the page's
  width and between 160 and 420 pixels high. It is not moved, zoomed nor edited there: a click
  opens it.
- `![[image.png]]` is the image, as `![](image.png)` is (below). A size after `|` (`|300`,
  `|300x200`) is not followed; other text there is its alternative text.
- Its file is found as a wikilink's is, and refused as a wikilink's is when its real place is
  outside the vault. One not found, refused, or that cannot be shown, shows its name in red and
  why.
- A note embedded embeds in turn, 3 deep at most, and never the note that holds it. A page embeds
  32 notes and canvases at most, 10 MiB of them, and 8 canvases. A file it embeds, changed on
  disk, changes in the page.
- Only a note (`.md`), a canvas or an image is embedded; `![](note.md)` is an image that cannot
  be drawn.

Among other text, an embedded image is an image, and an embedded note or canvas a link to it:

```markdown example
A sky ![[sky.png]] and a plan ![[plan]].
```

Shows: image `sky.png` among text; wikilink `plan` to `plan.md`

## Images

```markdown example
![A clear sky](sky.png)

![Sprouting](sprout.gif)

Before ![the sky](sky.png) after.

![Far away](https://example.org/sun.png)

![Not here](cloud.png)

# The sky ![s](sky.png)
```

Shows: image `A clear sky`; animated image `Sprouting`; image `the sky` among text; image `Far away` shown as its address; image `Not here` not drawn; link `[s]` to `sky.png`

- An image alone in its paragraph is drawn centred, as wide as the column at most; among text,
  on its own line in its paragraph. In a heading or a table's cell, its alternative text in
  brackets stands for it, a link to the image.
- An image whose real file, symbolic links followed, is outside the vault, or without one outside
  the folder shown, is refused, and says why; so is a lone `![](board.canvas)`. In a note opened
  with neither, the address may lead anywhere. A canvas's text card follows the same rule.
- Rature never fetches an image from the web: it shows its alternative text and address. An image
  whose file is not there shows them in red, and says that it was not found.
- An image is drawn by what its file holds, not by its name: PNG, JPEG, GIF, WebP, BMP, TIFF,
  ICO, PNM or SVG. Others (QOI, OpenEXR, HDR, DDS, Farbfeld) are not.
- It is not drawn, and says why, when it is not a regular file (a pipe, a device), when it is
  empty, not an image, a broken SVG or an image cut short, when it is larger than 10 MiB, or
  larger than 8192 pixels a side. Nor are the images of a page past
  256 MiB in all, as read from their files, the notes it embeds included. An SVG that names
  another file (`<image href="photo.png">`) is not drawn, nor is a compressed one (`.svgz`).
- An animated GIF or WebP plays in a page, round and round, and on a canvas in an image card or
  a text card, close up: while it is in sight and at least 24 pixels a side on screen, its first
  frame otherwise (and with `motion = false`). One of more than 1000 frames, or of more than
  8192 by 8192 pixels in all its frames together, is not drawn. Its frames count against the
  256 MiB of a page's images, or of a canvas's image cards and groups, as they are decoded, four
  bytes a pixel. A frame said to last 10 ms or less lasts 100 ms.

## Not drawn

Shown as text, as written:

```markdown example
==Ripe== #harvest %%note to self%% :seedling:
```

Shows: paragraph `==Ripe== #harvest %%note to self%% :seedling:`

Obsidian's highlights, tags, comments and emoji codes are plain text. So are block ids (`^id`),
and superscript and subscript but HTML's (`<sup>`, `<sub>`).

Whatever is drawn, `r` (or the button in the bar) switches a note, a canvas, JSON, YAML, CSV or
an SVG to its raw view: its text exactly as it is in the file, in the code font, read only, to
select and copy; `r` again goes back. Each file opens in the view it was left in.

The rest, said above: HTML of any other element shows as its source; a `chart` block, or any language Rature does
not draw, as code; an embed of anything but a note, a canvas or an image, its name in red. A table's alignment is not followed.

## Canvases

A `.canvas` file is [JSON Canvas 1.0](https://jsoncanvas.org/spec/1.0/), as Obsidian writes it.
Rature draws it as a board, and writes it back without losing anything of it.

```json canvas
{
	"nodes":[
		{"id":"beds","type":"group","label":"Beds","x":-40,"y":-40,"width":800,"height":400},
		{"id":"note","type":"text","text":"# Sow\n\nBeans, [[plan|the plan]].","x":0,"y":0,"width":300,"height":160,"color":"4"},
		{"id":"plan","type":"file","file":"plan.md","subpath":"#Raised beds","x":360,"y":0,"width":360,"height":300},
		{"id":"sky","type":"file","file":"sky.png","x":0,"y":500,"width":400,"height":200,"rature-caption":"The sky at dawn"},
		{"id":"site","type":"link","url":"https://example.org","x":500,"y":500,"width":300,"height":200,"rature-style":"draw"},
		{"id":"sprout","type":"file","file":"sprout.gif","x":900,"y":500,"width":200,"height":200},
		{"id":"later","type":"text","text":"No place yet"}
	],
	"edges":[
		{"id":"to-plan","fromNode":"note","fromSide":"right","toNode":"plan","toSide":"left","label":"see"}
	],
	"rature":{"strokes":[{"id":"ring","x":0,"y":800,"size":4,"color":"1","points":[[0,0],[30,10],[0,20]]}]}
}
```

Shows: group `beds` labelled `Beds`; text card `note`; in `note`: heading 1 `Sow`; in `note`: wikilink `the plan` to `plan.md`; `note` in colour 4; note card `plan` of `plan.md`; `plan` cut to `#Raised beds`; image card `sky` of `sky.png`; caption `The sky at dawn` under `sky`; link card `site` to `https://example.org`; `site` drawn by hand; animated image card `sprout` of `sprout.gif`; `later` left off the board; edge `to-plan` labelled `see`; stroke `ring`

### The fields Rature reads

- The top level: `nodes` and `edges`, the first node drawn below the others. Groups are drawn
  below every other card.
- Every node: `id`, `type`, `x`, `y`, `width`, `height` (canvas pixels, `y` growing downwards),
  and `color`: `"1"` to `"6"` (red, orange, yellow, green, cyan, purple) or `"#RRGGBB"`; another
  value is kept, and drawn with no colour. A node without its four numbers is left off the board.
- `text`: `text`, its Markdown, drawn as a note is. Its links are relative to the canvas's
  folder; its wikilinks are found by their path only (from the canvas's folder, then the vault's
  root), never by a name; only an image is embedded in it, a note or a canvas showing as its
  `![[name]]`. Its text is laid out at the board's scale, on the board as in a page that embeds
  the canvas: what fits the card at 100 % fits it at every zoom, so size a card for its text at
  100 %. It is drawn whole at every zoom, smaller as the board is seen from further: begin a
  card with a short heading, larger than its text, that says what it holds. Below 50 %, its
  images are tinted boxes.
- `file`: `file`, a path from the vault's root (the nearest folder up the canvas's path holding
  a `.obsidian`), else from the canvas's folder; a file not found there is looked for from the
  canvas's folder. A Markdown file shows its blocks, cut to the heading `subpath` names
  (`"#Heading"`, `"#A#B"`; `"#^id"` shows it whole). A `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp` or
  `.svg` file shows its image, contained and centred, within the bounds of a page's images; an
  animated GIF or WebP plays (see Images). Any other file shows its name.
  A file that is not there, or a folder, shows in red. So does one whose real place, symbolic
  links followed, is outside the vault, or without one outside the folder shown: it is refused,
  neither read nor watched, and the card says why, in a canvas embedded in a note too. In a
  canvas opened with neither, a card may show any file.
- `link`: `url`, shown as its address; a double click or a `Ctrl`-click opens it.
- `group`: `label`, and `background`, an image found as a file card's is, drawn to cover the
  group, below the edges and the cards, when `backgroundStyle` is `cover` or left out (`ratio`
  and `repeat` are not drawn). It is refused as a file card's file is. Refused, not there, or an
  image that cannot be drawn, the group says why at its foot.
- A node of another `type` is drawn as a card bearing its type's name.
- Every edge: `id`, `fromNode` and `toNode`; `fromSide` and `toSide` (`top`, `right`, `bottom`,
  `left`; the facing sides when left out); `fromEnd` and `toEnd` (`none` or `arrow`; when left
  out, `none` where it starts and `arrow` where it ends); `label`; `color`. An edge is drawn between two cards on the board only.

A canvas that is not JSON is shown as its JSON text. One with a node or an edge without an id,
two things of one id, or an edge to a node that is not there, is drawn as far as it goes but is
never written, by the window or by `rature canvas`, until it is mended.

### What Rature writes

Obsidian's layout: a tab indent, one node or edge a line, no line break at the end. Every field
it does not know, the order of the keys and the order of the nodes are kept; a number is kept
as written until it changes; a place or a size Rature changes is a whole number. A new id is 16 hexadecimal digits, as
Obsidian makes them; ids are unique across nodes, edges and strokes.

### Rature's own fields

Obsidian keeps them, and does not draw them.

- `"rature": {"strokes": [...]}` at the top level: the pen's strokes, drawn above the cards.
  Each is `{"id", "x", "y", "size", "color", "points"}`: `points` are `[x, y]` pairs from `x`
  and `y`, to a tenth of a pixel; `size` is the thickness (the pen draws 4); without `color`, a
  stroke is in the text's colour. The key goes when the last stroke goes and it holds nothing
  else.
- `"rature-style": "draw"` or `"rature-style": "clean"` on a node or an edge: its outline drawn
  by hand or ruled, whatever `canvas_style` says in the config. Another value is kept, and
  drawn as the config says. `w` on the board sets it; `W` removes it.
- `"rature-caption": "The sky at dawn"` on a file card whose file is named as a png, jpeg,
  gif, webp or svg image, and is one Rature draws, by its content: one line under the image, small, centred, in the card's colour, cut by "…" at
  the card's width. Spaces and line breaks in it show as one space, and its first 200 characters
  at most are drawn. On any other card it is kept, and not drawn.

### The board's toolbar

In the window, a toolbar at the foot of the board makes what a canvas holds without a key:
Select (`Esc`), Hand (a drag pans), Pen (`p`, a stroke), Edge (a drag from a card onto
another), Text card (a click puts one down), Image (a png, jpeg, gif, webp or svg chosen
through the desktop's file chooser, put down as a file card) and Group (a drag frames one);
beside them, undo, redo, delete and duplicate. What they make is written as the fields above, as `rature canvas` writes
them.

### `rature canvas`: a canvas without a window

`rature canvas` reads, changes and makes canvases from the command line; no window opens, and a
window open on the canvas shows each change at once. It prints JSON; an error goes to stderr,
ending with its code in brackets (`[stale]`, `[busy]`...), and the exit status is 1 (2 for a
wrong command line).

```sh
rature canvas read trip.canvas                        # every node, edge and stroke, all fields
rature canvas read trip.canvas --ids note --summary   # those ids, each text cut to its first line
rature canvas edit trip.canvas '[{"op":"update_node","id":"note","x":0,"y":0}]'
rature canvas edit trip.canvas - --if-revision REV < ops.json
rature canvas create trip.canvas '[{"op":"add_node","type":"text","text":"Day one"}]'
rature canvas --help                                  # every operation, with an example
```

- `read` prints `revision` (a hash of the file's text), `nodes`, `edges` and `strokes`, and
  `problems` when the canvas has flaws, or, in a vault, when a file card's file or a group's
  background is outside it, which the window refuses to show; also when a group's background is
  not there or cannot be drawn.
- `edit` applies a JSON array of operations, in order, all or none, in one write, replayed by id
  on the file as it is then: what changed meanwhile, in the window too, stays. With
  `--if-revision`, it is refused as stale if the file changed since that revision; with `[]`
  and `--if-revision`, it checks the revision and writes nothing. A file card given a file that
  is not there is written, and named in `problems`, as is a card added or changed that shows a
  file outside the vault. Positions and sizes are rounded to whole
  pixels.
- `create` makes a new canvas, never over a file that exists, and no folder.
- The operations: `add_node`, `update_node`, `delete_node`, `add_edge`, `update_edge`,
  `delete_edge`, `to_front`, `to_back`, `set_style`, `add_stroke`, `move_stroke`,
  `delete_stroke`. An operation that adds something may name it with `ref`, for the operations
  after it; `edit` prints the id each `ref` was given, in `created`. `null` removes an optional
  field.
- A node added without `x` and `y` is placed where it overlaps no card, right of `near` or of
  all the cards; without a size, one that fits its text, or its image's aspect.

These operations, applied to the canvas above:

```json ops
[
	{"op":"add_node","ref":"idea","type":"text","text":"# Peas\n\nNext spring.","near":"note"},
	{"op":"add_edge","ref":"then","from":"note","to":"idea","label":"then"},
	{"op":"update_node","id":"note","replace":{"old":"Beans","new":"Broad beans"}},
	{"op":"set_style","ids":["idea"],"style":"draw"},
	{"op":"add_stroke","ref":"tick","x":0,"y":900,"points":[[0,0],[10,10],[30,-10]]},
	{"op":"delete_node","id":"site"}
]
```

Shows: text card `idea`; in `idea`: heading 1 `Peas`; `idea` drawn by hand; edge `then` labelled `then`; in `note`: paragraph `Broad beans, the plan.`; stroke `tick`; changed `note`; deleted `site`

## Comments

Comments on a note's words are kept by Rature in its own folder, never in the note.

### `rature comment`: the comments without a window

A program takes part in them from the command line; no window opens. It prints JSON; an error goes
to stderr, ending with its code in brackets (`[not_found]`, `[ambiguous]`...), and the exit status
is 1 (2 for a wrong command line).

```sh
rature comment list garden/plan.md --open              # the open threads of a note
rature comment list --folder garden --since 2026-10-31T14:05:00Z
rature comment add garden/plan.md --quote "Four beds" --text "Three are enough." --as Robin
rature comment add garden/plan.md --quote "beds" --line 3 --text "Oak?" --as Robin
rature comment reply THREAD --text-file - --as Robin < answer.md
rature comment resolve THREAD --as Robin
rature comment reopen THREAD --as Robin
rature comment --help                                  # every option, every event
```

- `list` prints `file`, `there` (false when the note is no longer there) and `threads`, each with
  `id`, `words`, `line` (where the words start now, `null` when they are no longer in the note),
  `open`, `messages` (`id`, `author`, `origin`, `text`, `sent`) and `turns` (`resolved`, `author`,
  `origin`, `at`: each time it was resolved or opened again). `origin` is `window` for the user,
  `command-line` for a program. With `--folder`, it prints `folder` and `files`, one of these for
  each note that has threads to list. What could not be read is said in `problems`.
- `--since` keeps the threads, whole, with something sent, resolved or opened again after a time,
  written as `list` writes one.
- `--quote` takes words as they are read in the note, or as they are written in Markdown, whatever
  the line breaks between them. Several places are refused with their lines: `--line` chooses, or
  quote more words.
- `--text` is light Markdown. `--text-file` reads it from a file, or from stdin (`-`): prefer it for
  a text of several lines, or with quotes.
- `--as` is the name shown, and `--picture` an image: say who you are, as without `--as` you sign as
  the user, by the name and the picture of their settings. What is written is sent at once, and cannot be changed. The user's drafts are not shown.

### The events

Rature announces what happens to the comments on the session's D-Bus, as
[bugle](https://github.com/KristenJestin/bugle) events from `app.rature`: a signal of the interface
`app.rature`, on the path `/app/rature`, whose one string is JSON. Each has `file` and `folder`,
absolute, links followed, and:

- `CommentsSent`: the user sent comments from the window, one event a sending: `count`, `comments`,
  each `{"thread", "message"}`, and `cut`. An event holds 16 KiB at most: past that, `comments` is
  cut and `cut` is `true`, else `false`; `count` is always all of them.
- `CommentResolved` and `CommentReopened`: the user did, from the window: `thread`.
- `CommentAdded` and `CommentAnswered`: `rature comment` did: `thread`, `message`, `as`.
- `CommentResolvedBy` and `CommentReopenedBy`: `rature comment` did: `thread`, `as`.

`rature events --json` prints this list for a program: `source` (`app.rature`), `title`, `events`,
each with its `name`, `when` it happens, its `data` (what each field is) and an `example` of it, and
`more`, the command that reads a note's comments. An event always has the fields of its example, of
the same types. It answers whether Rature runs or not, with no bus, and opens no window.

The text of a comment and its words are never in an event: read them with `rature comment list`. An
event nobody was listening for is gone. A program that starts catches up with `--since`, from a
little before it last listed: what it has already, it knows by its ids. A window open on the note
shows at once what `rature comment` writes.

## For agents

- Write links Rature can check: a relative Markdown link or a wikilink that leads nowhere shows
  in red; an anchor in another file is not checked.
- Prefer Markdown to HTML, and `mermaid` to any other diagram language.
- To show a file in a note, put `![[file]]` alone in its paragraph.
- To answer a comment, use `rature comment reply` with `--as` and your name, rather than writing
  in the note.
- To change a canvas someone has open, use `rature canvas edit` rather than writing the file: it
  merges with their changes, under the same lock as the window.
