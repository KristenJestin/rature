# Slides

A Markdown file can be a presentation, a deck: it opens as slides, is built in the slide editor
without typing any syntax, and is presented full screen. Rature draws it itself, with no web
engine. The file stays plain Markdown following [Marp](https://marp.app)'s conventions, so that Marp
can present it too.

The keys and the gestures are in the [README](../README.md); this page says what the file holds,
what Rature reads of it, and what it leaves as it is.

## What makes a deck

The front matter says `marp: true`, the key Marp reads. Without it a note is a note, and its `---`
stay horizontal rules. A deck embedded in a note, or shown on a canvas's card, is drawn as a note.

```markdown
---
marp: true
theme: moss
paginate: true
footer: Riverside garden club
transition: fade
---

<!-- _class: title -->
<!-- _paginate: false -->

# Growing season

Plan for July to September

<!--
Welcome everyone. Ten minutes, then questions.
-->

---

# Where we stand

- 14 beds planted out of 16
- Three new members
```

- **A horizontal rule starts a slide**: `---`, or any other Markdown has (`***`, `- - -`). One in a
  block of code, or under a line of text (which makes it a heading), does not. `headingDivider`
  starts one at headings too.
- **Speaker notes** are HTML comments in the slide. A comment that sets a directive is not a note,
  nor is one for Prettier, markdownlint or remark-lint.
- **Directives** are in the front matter, for the whole deck, or in a comment of a slide: written
  `class`, for that slide and those after it; written `_class`, for that slide alone, which is how
  the editor writes them.

## Directives

| Directive | What Rature does |
|---|---|
| `marp` | `true` makes the file a deck |
| `theme` | one of Rature's (below) is drawn; any other is drawn in Graphite, said when the deck opens |
| `size` | `4:3`, or 16:9 |
| `headingDivider` | read: a level, or a list of levels |
| `class` | one of the layouts below; another class is kept, not drawn |
| `paginate` | `true`, `false`, `hold`, `skip`, counted as Marp counts them |
| `header`, `footer` | drawn, their inline Markdown too |
| `backgroundColor`, `color` | drawn: `#rgb`, `#rrggbb`, `rgb(…)` and the most used names; any other colour is the theme's |
| `transition` | `none`, `fade` and `slide` are played, with their duration (`fade 1s`, `slide 300ms`; 0.5 s otherwise, 5 s at most); any other plays as a fade |
| `rature-font` | the deck's font: `geist`, `serif` or `mono`. Rature's own, which Marp ignores |
| `style`, `lang`, `math`, `title`, `description`, `author`, `image`, `keywords`, `url`, `backgroundImage`, `backgroundPosition`, `backgroundRepeat`, `backgroundSize` | kept, not drawn |
| any other key | kept |

**What Rature does not know stays in the file, in its place**: unknown keys, YAML comments, HTML
comments, `<style>` blocks. A change rewrites what it changes and nothing else: a deck opened and
left is the same byte for byte, and adding, moving, duplicating or deleting a slide leaves the text
of the others as it was. A deck is not formatted when it is saved.

As Marp reads it, the value of a directive is its whole line: `color: #fff` is a colour, not a YAML
comment.

## Layouts

A slide's layout is stored in its `class`. **Marp does not know these layouts: it shows such a slide
in one column**, its fields one under the other in the order below. A `class` of the same name in a
theme of yours would style them.

| Layout | `_class` | What the slide holds |
|---|---|---|
| Title slide | `title` | a heading, the line under it; no page number unless asked |
| Title and text | none | a heading, then the text |
| Two columns | `two-columns` | a heading, the left column, `<!-- rature: column -->`, the right one |
| Image and text | `image-text` | a heading, the text, an image `![bg right:42%](file)` |
| Full-slide image | `image` | an image `![bg](file)`, a heading as its caption |

- The slide's title is the heading it starts with.
- `<!-- rature: column -->` starts the right column. Marp takes it for a speaker note: those words
  show among the notes of its own presenter view, never on the slide.
- Background images, and canvases, are Marp's: `![bg](file)`, with `left` or `right` and a width (`right:42%`),
  `contain` or `fit`. A slide with one on a side and no class is laid out as an image and its text.
  Image filters, sizes (`w:200px`, `bg 150%`) and `vertical` are kept, not drawn. An image of the
  web is not fetched; one that is not there is said not to be found, by the name in its link.
- An image in the text, `![](file)`, is as large as its file says, in Marp's pixels (a slide is 1280
  wide), and no wider than the text: the same on the slide in the list, the editor and full screen.
- Changing a slide's layout loses nothing: two columns go one under the other, and an image with no
  place of its own any more stands in the text.

## Canvases

A slide shows a canvas of the deck's folder (a [JSON Canvas](https://jsoncanvas.org) file, `.canvas`)
as it shows an image. "Image or canvas", in the editor's bar, lists those of the folder; one dropped
on the slide does too. It is stored as an image's link, nothing of Rature's own:

| Written | Drawn |
|---|---|
| `![bg right:42%](plan.canvas)` | in the place of the layout's image |
| `![bg](plan.canvas)` | on the whole slide |
| `![](plan.canvas)`, alone in its paragraph | in the text, as high as its cards are, within the slide |

- **Elsewhere it is an image that does not load**: Marp, or another Markdown reader, cannot draw a
  canvas, and shows a broken image or nothing in its place. A deck to be presented there needs a
  picture instead.
- It is drawn as its board draws it, in the deck's colours, whole and read only, at the size of the
  slide on the screen; `cover`, `contain` and `fit` change nothing to it. A board larger than its
  place is drawn smaller: past a point, its cards show their first lines, then none.
- It follows its file: changed on disk, on its board in another window for one, it changes on the
  slide, in the list and on the screen being presented.
- While presenting, a click on a canvas does nothing: the keys, or a click beside it, go on.
- One out of the folder shown, or of the deck's vault, is refused, even through a symbolic link, as
  an image is; for a deck opened alone, with neither, one beside its folder is drawn, as an image
  is. One that is missing, or is no canvas, says so in its place, by the name in its link, never by
  its full path; so does a card whose file is missing, by the name in the canvas. A slide draws 8 at
  most.

## Themes and fonts

Four themes, Rature's own: **Graphite** (`graphite`), **Paper** (`paper`, light), **Moss** (`moss`)
and **Dusk** (`dusk`). Three fonts: **Geist** (`geist`), **Serif** (`serif`, the first book serif
found among those installed, since none comes with Rature) and **Geist Mono headings** (`mono`).
They are in [`src/slide_themes.rs`](../src/slide_themes.rs).

Marp's themes are CSS, which Rature does not draw. Marp does not know Rature's: it presents such a
deck in its default theme.

## Transitions

As in Marp, a slide's transition is played when leaving it for the next, and backwards when coming
back to it; there is none after the last. Rature plays `none`, `fade` and `slide`. Another of Marp's
(`cover`, `zoom`...) stays in the file as it is and is shown by its name, but **Rature plays it as a
fade, where Marp plays it as written**. With `motion = false` in the config, slides change with no
transition at all.

## What is pasted

A text copied with its formatting, from a web page for example, is pasted in a slide's field as the
Markdown that stores it:

- **Kept**: bold, italics, inline code and blocks of code, links to a web page or a mail address,
  lists, headings (from `##` down: `#` is the slide's title).
- **Dropped, their text kept**: colours, fonts, sizes, underline, tables (a paragraph per row),
  quotes, any other link. Images are left out, and nothing is fetched.
- **Dropped where they would show no difference, or have no form**: bold in a heading, a list or a
  heading in a title. In a list, each paragraph or heading is an item. In code, in a table and in the
  speaker notes, the plain text is pasted.

The plain text is pasted too when the other program gives no HTML, gives more than 1 MiB of it, or
takes more than a second to.

## What another program writes

A deck changed on disk while it is open changes on the slides. What was changed on both sides is
merged slide by slide. When both changed the same slide, or one added or removed some while the
other was typing, the file on disk stays and the deck as it was typed goes to the clipboard.

## Presenting on two screens

"Present with the presenter's view" puts the slide on another screen when there is one, and the
presenter's view on this one. Wayland lets no program choose the screen of an ordinary full screen
window; the slide is put on its screen as a layer surface (`wlr-layer-shell`), which Hyprland, Sway
and KDE Plasma have. Without it (GNOME), it is a full screen window on the screen the compositor
chooses, to be moved with the desktop's own keys. On X11, GPUI tells of one screen whatever is
plugged: the show has one window, as with a single screen.

| Desktop | A second screen |
|---|---|
| Hyprland, Sway, KDE Plasma (Wayland) | the slide goes to it by itself |
| GNOME (Wayland) | the slide opens where GNOME chooses, to be moved |
| any, on X11 | one window: `p` changes between the slide and the presenter's view |

The arrows move the slide from either window, and `Esc` in either closes both. The presenter's view
closed, the slide goes too; the slide's screen unplugged, the presenter's view goes on alone.

## Limits

- No export to PDF or images: present the file with Marp for these.
- A canvas is always shown whole: no part of it can be chosen, nor its zoom.
- No text formatting Markdown has no form for (colours, sizes, underline): what the editor offers is
  what Marp would show.
- A text longer than its slide is cut at its foot, as in Marp.
- A background SVG is drawn at its own size, then scaled: a small one is blurred full screen. One in
  the text is drawn at the size it is seen at.
