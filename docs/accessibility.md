# The window's accessibility tree

What an agent or a screen reader sees of Rature's window through AT-SPI, Linux's accessibility
bus, and what it would take for it to see more. Findings of #149, on 2026-12-22. They answer
[flottille#2104](https://github.com/KristenJestin/flottille/issues/2104) too, which has the same
GPUI stack (see "What this says of Flottille").

## In short

1. **The adapter is in the build**: it comes with the X11 and Wayland features, both on.
2. **The window shows up and stays**, for as long as accessibility is on. What removes it is
   `at-spi-bus-launcher`: it turns accessibility off when the last program listening to AT-SPI
   events leaves. Each `agent-desktop` command is such a program, so the window goes when the
   command ends.
3. **The window was empty**: a frame with no name and no child, in every view tried. No element
   Rature drew had a role, and GPUI leaves out an element without one. Since then #172, #173,
   #174 and #175 gave some of them one ("What has a role"), and #171 gave the frame its name.

## What was tested

Rature 0.2.0-next.155, `agent-desktop` 1.4.1, at-spi2-core 2.62.2, in a nested headless Weston
15.0.1, on a private session bus. That the window stays, and leaves with the last listener, was
seen through X11 and through Wayland; the rest was tried through X11 only. Rature 0.4.0 still locks
`gpui-fast` 0.1.10 and `gpui-design-system` v0.1.0. Not tested: Hyprland, the user's own
session, a screen reader. Slides came later, in 0.4.0, and were not part of this ("Slides").

## 1. Is the adapter enabled?

Yes. In `gpui-fast-linux` 0.1.10, `accesskit_unix` is an optional dependency that the `x11` feature
and the `wayland` feature each turn on (`"dep:accesskit_unix"`). `gpui-kit` 0.8.0 asks
`gpui-fast-platform` for both. `Cargo.lock` has it at 0.22.1, and the released binary holds its
code. Both of its windows, X11 and Wayland, make the adapter (`a11y_init`), and GPUI calls
it for each window it opens, unless the application was made with `Application::new_inaccessible`,
which Rature does not use.

The adapter sleeps until `org.a11y.Status.IsEnabled` is true, and follows it: false takes the
application off the bus, true puts it back. No restart is needed.

## 2. Does the window show up, and stay?

With accessibility on and nothing else running, the tree was the same for 20 seconds:

```
application 'rature'
  frame '' active,showing,visible,focused,focusable
```

It stayed too when another window took the focus, then closed. So the adapter is not dropped, and
the window is marked `visible` and `showing`.

It leaves when `IsEnabled` goes back to false. Set to true by hand, then:

```
$ agent-desktop list-apps      -> rature
  IsEnabled                    -> false
$ agent-desktop list-apps      -> (empty)
```

No program asks for that `false`: the session bus shows no `Set` call. The launcher does it itself
(`bus/at-spi-bus-launcher.c`, 2.62.2, `event_listener_vanished_callback`): when a program that had
registered an event listener leaves, `IsEnabled` becomes "is any listener left?", whatever was set
by hand. The next command registers a listener, which turns accessibility on again, but it reads
the list before the application is back.

With one listener held open by another program, everything stays:

```
$ agent-desktop list-apps                    -> rature, three times out of three
$ agent-desktop list-windows --app rature    -> one window, "title":""
$ agent-desktop snapshot --app rature        -> {"role":"window","states":["focused"]}, "ref_count":0
```

**So an agent needs a listener held open for its whole session**, not `IsEnabled` set to true.
This does it (python-gobject and at-spi2-core):

```python
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi

Atspi.init()
listener = Atspi.EventListener.new(lambda event: None)
listener.register("window:activate")
Atspi.event_main()
```

A screen reader left running should have the same effect (not tested).

## 3. Why is it empty?

GPUI adds an element to the tree when it has an id **and** a role
(`gpui-fast`, `src/element.rs`, `prepaint`). Then:

- Rature's `src/` set no role, and no `aria_*` property.
- `gpui-design-system` gives its controls an `aria_label` and no role, so the labels are dropped.
  The settings page was open during the test, and nothing of it was exposed.
- Rature's text fields are `gpui-base`'s bare `Input`, which has no role. `gpui-component`'s has
  one, but Rature does not use it.
- The note's text is drawn by `StyledText`, which makes no node.

The frame had no name because Rature gave its window no title. Since #171 it has one: the file's
name, or the folder's when no file is shown, then ` — Rature`; `Rature` alone on the start page.
It has no size either (`-1x-1`): GPUI sets no bounds on the root node. That did not stop `agent-desktop` from listing
it. It is `gpui-fast`'s to fix.

## 4. What the views would have to expose

GPUI has what is needed: `.role()`, `.aria_label()`, `.aria_value()`, `.aria_level()`,
`.aria_expanded()`, `.aria_selected()`, `.aria_toggled()`, `.on_a11y_action()`. An element with an
`on_click` advertises the `Click` action by itself, and GPUI answers it with a click on the
element's centre.

| To | Roles | Name | Value and state | Action |
|---|---|---|---|---|
| read a note | `Document`; `Heading`, `Paragraph`, `ListItem`, `Table`, `Code`, `Image`; `Link` | the file; a link's text | the block's text, the heading's level | `Click` on a link and on a task, declared for them: the block's own click looks for what is under the pointer |
| click a tree row | `Tree`, `TreeItem` | the file or folder | level, expanded, selected | `Click`, already there |
| read a canvas | `Canvas` or `Group`; `Article` for a card | the card's title or file | the card's text, selected | `Click`, to declare: the board takes the pointer itself |
| change a setting | `Switch`, `RadioGroup` and `RadioButton`, `ComboBox`, `TextInput` | the setting | toggled, or the value; its hint as description | `Click`; `Focus` and `SetValue` on a field, to declare |

Traps:

- **Ids are unique within a window's tree.** A second node with the same id is dropped without a
  word in a release build, and panics in a debug build.
- **Only what is built is exposed.** The page is a virtual list and the board builds only the
  cards in sight: an agent would see the part on screen, unless the text is given from the
  document rather than from what is drawn.

- **AT-SPI cannot set a text.** `accesskit_atspi_common` 0.19.1 has no `EditableText`: a field's
  `SetValue` is reached for a number only, through the `Value` interface, which needs
  `.aria_numeric_value()`. A text is given by focusing the field, then typing.
- **A field's `.aria_value()` is not read either**: its `Text` interface is made from `TextRun`
  nodes inside it, given by `.a11y_synthetic_children()`.
- **A `Label`'s name is read from its value**, never from its `.aria_label()`: without
  `.aria_value()`, it has none on the bus.
- **AT-SPI is not told a row's level, nor whether it is expanded**, and an element's only action
  there is `click`: `accesskit_atspi_common` 0.19.1 passes on none of `.aria_level()`,
  `.aria_expanded()`, `Expand` and `Collapse`. What it does pass on is `.accessibility_id()`.
- **A focus handle tracked twice breaks `Shift-Tab`**, by the reading of GPUI's tab order: an
  element around the kit's `Input` cannot track the field's handle. So the field that has the keys
  is not said to be focused.

To read a canvas, `rature canvas read` (0.2) needs no window. Accessibility is for what is on
screen, and for acting on it.

## What has a role

Since #172, and #173 for the tree, read on a private bus from an alpha of each pull request:

| Element | Said | Can be done |
|---|---|---|
| a setting typed in a field | `entry`: its name, its text, its hint, and why a value is refused | focus; set, for the three numbers, and written at once |
| any other setting | `panel`: its name and its hint; its control says nothing until the kit has roles | nothing |
| the finder's field, the search in the file, a name typed in the tree, the search in a list of fonts | `entry`: its name and its text | focus |
| the finder's rows | `list item`: the file, its folder, the one selected | click |
| the folder's tree | `tree`: the folder's name | focus, not tried |
| its rows, those out of sight too | `tree item`: the name; its path from the folder as its accessible id; `selected`, the file being read; `focused`, the row the keys are on; described when it changed since it was last read | click: opens the file, or opens or closes the folder |

The tree's rows are all children of the `tree`, whatever their folder. AT-SPI says neither their
level nor whether a folder is open (see the traps above): the accessible id gives the first
(`docs/plan.md`), and a folder's rows are there only while it is open. The menu of a right click in
the tree (`Menu`, `MenuItem`) has roles too, tested without a bus.

### The open note

Since #174 (`src/spoken.rs`), the page is a `Document` named after the file, whatever the file but
a canvas. In a note, each block in sight is a node in it:

| Block | Role | Name | Description |
|---|---|---|---|
| heading | `Heading`, its level | its text | |
| paragraph | `Paragraph` | its text | |
| list, its items | `List`, `ListItem` | an item's own text; its task done or not | |
| quote, alert | `Blockquote` | its text, after `Warning:` and its kin for an alert | |
| code | `Code` | its text | its language |
| table | `Table`, `Row`, `ColumnHeader`, `Cell` | a cell's text | |
| image | `Image` | its alt text, else its address | its address, when it is not shown, and why when its file was refused |
| embedded note or canvas | `Section`, a note's blocks or the canvas's board ("The canvas") in it | its name | which of the two it is, or why it is not shown |
| diagram, formula | `Image`, `Math` | what it is: a formula's source is not kept | a diagram's source |
| front matter, footnote | `Section`, `DocFootnote` | its text | |
| `<details>` section | `Details`, expanded or not | its summary | `Folded` or `Unfolded`, AT-SPI not being told the state |
| link, inside its block | `Link` | its text | where it leads, and whether that is not there |
| the block being edited | `MultilineTextInput`, or `TextInput` for a cell or a list's line | `Text being edited`; its Markdown as its text | |

- **A block's text is its name**, not its value: AT-SPI does not read the value of these roles.
- **`Click` on a link follows it**, without `Ctrl`, whether the note is read or edited. A link's bounds
  are those of the text it is in: a click of the pointer there may fall beside it.
- **`Click` on a task's `ListItem` ticks it, or unticks it** (#318), as a click on its box does.
- **`Read | Edit`**, the control of the bar, is drawn by the kit, which gives it no role: each half
  has its name and whether it is selected. A block being edited says the note is.
- **`Click` on a `<details>` section opens or closes it** (#74). What it holds is told, each block
  by itself, only while it is open.
- **What changed** comes first in a block's description: `Added`, `Changed`, or `Deleted` for a
  block shown struck.
- **The passage selected is told twice** (#306): the `Document`, which holds the keys, has
  `Selected: ` and its words as its description, and each block in sight that it takes a part of
  has the same with its own part, after what changed. What these nodes are given is tested; they
  were not read on a bus, nor with a screen reader.
- **Only the blocks in sight are told**, as only they are built: an agent scrolls to read on. A text
  is cut at 10,000 characters, and one block tells 2,000 nodes at most, then says so.
- Nothing is worked out while no program reads the tree.

JSON, YAML and CSV files, and the editors of code and of the raw view, tell only the `Document`.

So does an HTML file shown as its page (#28): the `Document` is named after the file and nothing is
in it. Servo draws the page as an image, and what it could tell of its text, links and fields is
not passed on: there is no bridge between its accessibility tree and GPUI's.

### The canvas

Since #175, the board is a `Canvas` named after the file. Each card and edge in sight is a node
in it:

| On the board | Role | Name | Description |
|---|---|---|---|
| text card | `Article` | the text of its first block that has one | its Markdown, as the canvas holds it; its value too |
| file card | `Article` | its path, and its heading | `File`, `Image`, `File not found`, or why the board does not show it |
| link card | `Article` | its address | `Link` |
| group | `Group` | its label | why its background is not drawn, when it is not |
| edge | `Label` | `First card, leads to, Second card`; `leads to and from` with two arrows, `linked to` with none | its label |

- **The text is the canvas's, not what is drawn**: it is the same at every zoom, however small it is
  drawn there, and it includes what is typed and not yet written. It is the
  description because AT-SPI does not read a value.
- **Only what is in sight is told**, 2,000 cards and edges at most, then the board says so. A text
  is cut at 10,000 characters. To read a whole canvas, `rature canvas read` stays the better way.
- **`Click` on a card or a group selects it alone** and gives the page the keys: `Enter` then types
  in a text card. The pen is left then. A selected one is `selected`. A card without an id cannot be
  selected.
- **A canvas a note embeds tells its cards and edges too**, within bounds of its own, but is read
  only: they have no `Click`.
- **What changed** comes first in the description: `Added`, `Changed`, or `Moved or resized`.
- Not told: the Markdown a file card shows (its file, opened, tells it), an image card's caption, the
  pen's strokes, what was deleted, and the board's tools, which wait for the kit's roles.
- Nothing is worked out while no program reads the tree.

### Slides

**Nothing of a deck was tried with a screen reader**, nor read on a private bus. This is what the
code gives:

- **In the editor**, the page is a `Document` named after the file, and the blocks of the current
  slide are nodes in it, as a note's are. A canvas on that slide tells its cards and edges, as one
  a note embeds does. The text being typed is a `MultilineTextInput` or a `TextInput`, `Text being
  edited`.
- **Not told**: the list of slides, which slide is the current one, a slide's background images, and
  its speaker notes unless they are being typed.
- **While presenting**, neither the slide nor the presenter's view, its notes included, tells
  anything.
- The editor's menus are a `Menu`, the layouts to choose from are `MenuItem`s, the "Deck" line of the
  source panel is a `Button`, and the fields of the footer and of a link's address are `TextInput`s.
  What the kit draws has no role here either.

The raw view of a deck (`r`) tells only the `Document`, as any raw view does.

### The rest

The start page's rows (`ListBoxOption`) and the box of a task in a list being edited (`CheckBox`)
have a role too, tested without a bus. What the kit draws (`Button`, `Switch`, `RadioChoices`,
dialogs) has none yet.

## The fix proposed

| Ticket | What |
|---|---|
| #172 | Roles in the design kit and on the text fields: opens the settings. **First**: it is what will prove that a role reaches AT-SPI |
| #171 | The window's title |
| #173 | The tree's rows |
| #174 | The note's text and links |
| #175 | The canvas's cards |
| #176 | A tool that prints the tree on a private bus, to check the others: `tools/a11y-tree.py` ("Testing it again") |

Nothing is to change in the adapter. Holding the listener is the agent's side, not Rature's.

## What this says of Flottille

Flottille was not run for this. What flottille#2104 saw has the same shape: found once by
`agent-desktop wait`, then no window, `WINDOW_NOT_FOUND`, and gone from `list-apps`. The launcher's
behaviour above explains each step, and depends on nothing of Rature's. To confirm it there: hold a
listener open, then run the same commands.

Its three questions, then:

1. The adapter is enabled if Flottille takes `gpui-fast` with its `x11` or `wayland` feature: it
   could not open a window without one.
2. The window drops out because accessibility is turned off when `agent-desktop` ends.
3. Its views need roles, as here. #172's part in `gpui-design-system` would serve both; the
   conversation is like the note (#174), and the sidebar's rows like the tree's (#173).

## Testing it again

Never on the user's session. One command prints the tree of the window on a file, a folder, or the
start page when none is given, and closes all it started (#176):

```
$ RATURE_BIN=path/to/rature tools/a11y-tree.py garden.canvas
application "rature"
  frame "garden.canvas — Rature" states=active,enabled,focusable,focused,sensitive,showing,visible
    canvas "garden.canvas" states=enabled,sensitive,showing,visible
      article "Plan" description="# Plan\n\nSow the **beans** in May." actions=click states=enabled,selectable,sensitive,showing,visible
```

- Each line has the role and the name, then what the element has of a value, a description, an
  accessible id, actions and states. The roles are named as AT-SPI names them.
- `KEYS` types keys first, as for `tools/capture.sh`: `KEYS="ctrl+comma"` reads the settings page.
- `W` and `H` set the window's size: only what is in sight of a note or a canvas is told.
- The tree is printed once it has stayed the same for 1.5 seconds.
- It reads only: it does not call an element's action.

`tools/capture.sh` cannot do it: its private bus offers no service, so the accessibility bus cannot
start there. What makes it work, for a check that needs more than this command:

- The nested Weston of `tools/nested.sh`, never one started directly, which can take the desktop's X
  display; the programs shown in it started by `tools/nested.sh DIR run`, which alone gives them its
  `DISPLAY`; and a private `HOME`, XDG folders and `XDG_RUNTIME_DIR`.
- A `dbus-daemon` whose configuration has a `<servicedir>` holding one file:

  ```
  [D-BUS Service]
  Name=org.a11y.Bus
  Exec=/usr/lib/at-spi-bus-launcher
  ```

- `ATSPI_DBUS_IMPLEMENTATION=dbus-daemon`. Without it the launcher picks `dbus-broker`, which
  starts the registry through the user's systemd, and fails: `Could not activate remote peer
  'org.a11y.atspi.Registry': unit failed`.
- `GSETTINGS_BACKEND=memory`: the launcher writes the desktop's `toolkit-accessibility` setting
  when accessibility is turned on.
- The listener above, held for the whole run.
- None of the user's `DISPLAY`, `WAYLAND_DISPLAY`, `AT_SPI_BUS_ADDRESS` or bus addresses in the
  environment of any of these programs, the launcher and the listener included.
- For `agent-desktop`, `AGENT_DESKTOP_HOME` on a folder in mode `0700`.

## Not verified

- That GPUI's own answer to a `Click`, a press on the element's centre, works in Rature: the
  finder's rows, clicked from AT-SPI in #172, answer it themselves.
- Slides, with a screen reader or on a bus: read in the code only ("Slides").
- `Shift-Tab` with a focus handle tracked twice: read in GPUI's code, not tried.
- The cost of the tree on a large canvas, and of a note's in milliseconds: what is told is bounded
  instead ("The open note", "The canvas").
