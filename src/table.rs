//! A Markdown table edited where it is read: its grid stays, each cell is a line edited in
//! place, rows and columns are added and deleted, and the table is written back as Markdown.

use std::cmp::Ordering;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::document::Links;
use crate::icons;
use crate::live::{Caret, Commented, Edge, LiveBlock, LiveEvent};
use crate::render;
use gpui_design_system::{Button, Icon, Type, enter, palette, space};

actions!(
    table,
    [
        NextCell,
        PreviousCell,
        RowAbove,
        RowBelow,
        ColumnLeft,
        ColumnRight,
        DeleteRow,
        DeleteColumn
    ]
);

pub fn bind_keys(cx: &mut App) {
    let at = Some("TableEdit");
    cx.bind_keys([
        KeyBinding::new("tab", NextCell, at),
        KeyBinding::new("shift-tab", PreviousCell, at),
        KeyBinding::new("alt-shift-up", RowAbove, at),
        KeyBinding::new("alt-shift-down", RowBelow, at),
        KeyBinding::new("alt-shift-left", ColumnLeft, at),
        KeyBinding::new("alt-shift-right", ColumnRight, at),
        KeyBinding::new("alt-shift-backspace", DeleteRow, at),
        KeyBinding::new("alt-shift-delete", DeleteColumn, at),
    ]);
}

pub struct TableEdit {
    /// The header first, then the rows.
    cells: Vec<Vec<Entity<LiveBlock>>>,
    /// Each column's cell of the line under the header: `---`, `:-:`, its alignment.
    rule: Vec<String>,
    /// The table as last given: written back as it is while nothing changed.
    source: String,
    changed: bool,
    /// The cell that takes the caret first, then the one that last had it.
    at: (usize, usize),
    closing: bool,
    links: Rc<Links>,
    focus: FocusHandle,
    subscriptions: Vec<Subscription>,
}

impl EventEmitter<LiveEvent> for TableEdit {}

impl TableEdit {
    pub fn new(
        source: String,
        caret: Caret,
        links: Rc<Links>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut lines = source.lines();
        let header = lines.next().map(cells).unwrap_or_default();
        let width = header.len().max(1);
        let mut rule = lines.next().map(cells).unwrap_or_default();
        rule.resize(width, "---".into());
        let rows: Vec<Vec<String>> = std::iter::once(header)
            .chain(lines.map(cells))
            .map(|mut row| {
                row.resize(width, String::new());
                row
            })
            .collect();
        let last = (rows.len() - 1, width - 1);
        // The cell a place of the source falls in, and where in its text.
        let within = match caret {
            Caret::Offset(at) => cell_of(&source, width, &(at..at)),
            Caret::Range(start, end) => cell_of(&source, width, &(start..end)),
            _ => None,
        };
        let focus = cx.focus_handle();
        let blur = cx.on_focus_out(&focus, window, |this: &mut Self, _, _, cx| {
            if !this.closing {
                cx.emit(LiveEvent::Blur)
            }
        });
        let mut this = Self {
            cells: Vec::new(),
            rule,
            source,
            changed: false,
            at: match (caret, &within) {
                (Caret::End, _) => last,
                (_, Some((at, _))) => *at,
                _ => (0, 0),
            },
            closing: false,
            links,
            focus,
            subscriptions: vec![blur],
        };
        this.cells = rows
            .into_iter()
            .enumerate()
            .map(|(r, row)| {
                row.into_iter()
                    .enumerate()
                    .map(|(c, text)| {
                        let at = match caret {
                            Caret::At(position) | Caret::Inside(position) => {
                                Caret::Inside(position)
                            }
                            Caret::Start if (r, c) == (0, 0) => Caret::Start,
                            Caret::End if (r, c) == last => Caret::End,
                            Caret::Offset(_) | Caret::Range(..) => match &within {
                                Some((at, range)) if *at == (r, c) => {
                                    Caret::Range(range.start, range.end)
                                }
                                None if (r, c) == (0, 0) => Caret::Start,
                                _ => Caret::Nowhere,
                            },
                            _ => Caret::Nowhere,
                        };
                        this.cell(text, at, window, cx)
                    })
                    .collect()
            })
            .collect();
        this
    }

    /// A cell holding `text`, whose events lead to where it stands when they come.
    fn cell(
        &mut self,
        text: String,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<LiveBlock> {
        let links = self.links.clone();
        let cell = cx.new(|cx| {
            LiveBlock::new(text, caret, links, window, cx)
                .single_line()
                .in_note()
        });
        self.subscriptions.push(cx.subscribe_in(
            &cell,
            window,
            |this, cell, event: &LiveEvent, window, cx| match event {
                LiveEvent::Change => this.change(cx),
                LiveEvent::Leave(edge) => {
                    if let Some((r, c)) = this.position(cell) {
                        this.go(r, c, *edge, window, cx)
                    }
                }
                LiveEvent::Break(_) => {
                    if let Some((r, c)) = this.position(cell) {
                        this.go(r, c, Edge::Below, window, cx)
                    }
                }
                LiveEvent::Join | LiveEvent::Blur => {}
                LiveEvent::Follow(_)
                | LiveEvent::SelectNote
                | LiveEvent::Note(_)
                | LiveEvent::NothingToUndo => cx.emit(event.clone()),
            },
        ));
        cell
    }

    fn position(&self, cell: &Entity<LiveBlock>) -> Option<(usize, usize)> {
        self.cells
            .iter()
            .enumerate()
            .find_map(|(r, row)| row.iter().position(|other| other == cell).map(|c| (r, c)))
    }

    fn change(&mut self, cx: &mut Context<Self>) {
        self.changed = true;
        cx.emit(LiveEvent::Change);
        cx.notify();
    }

    /// The handle of the cell that takes the caret first.
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        let (r, c) = self.at;
        self.cells[r][c].read(cx).focus_handle().clone()
    }

    /// Where the caret is in the table's Markdown, or in the cell that last had it.
    pub fn caret(&self, cx: &App) -> usize {
        let (r, c) = self.at;
        let texts = texts(&self.value(cx), self.cells[0].len());
        let text = texts.get(r).and_then(|row| row.get(c));
        let within = self.cells[r][c].read(cx).caret();
        text.map_or(0, |text| (text.start + within).min(text.end))
    }

    /// The left button held since it was pressed beside the table is at `position`.
    pub fn drag_to(&mut self, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        for cell in self.cells.iter().flatten() {
            cell.update(cx, |cell, cx| cell.drag_to(position, window, cx));
        }
    }

    /// What of the table's Markdown is commented, drawn in its cells.
    pub fn mark(&mut self, marks: &[Commented], cx: &mut Context<Self>) {
        let texts = texts(&self.value(cx), self.cells[0].len());
        for (cells, texts) in self.cells.iter().zip(texts) {
            for (cell, text) in cells.iter().zip(texts) {
                let within = marks.iter().filter_map(|mark| mark.within(&text)).collect();
                cell.update(cx, |cell, cx| cell.mark(within, cx));
            }
        }
    }

    /// The cell nearest to `position` hears `event`, pressed beside the table.
    pub fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let cells = self.cells.iter().flatten();
        let away = |cell: &&Entity<LiveBlock>| cell.read(cx).away(event.position);
        let nearest = cells.min_by(|a, b| away(a).partial_cmp(&away(b)).unwrap_or(Ordering::Equal));
        if let Some(cell) = nearest.cloned() {
            cell.update(cx, |cell, cx| cell.mouse_down(event, window, cx));
        }
    }

    pub fn let_go(&mut self, cx: &mut Context<Self>) {
        for cell in self.cells.iter().flatten() {
            cell.update(cx, |cell, _| cell.let_go());
        }
    }

    /// The table as Markdown: one line per row, the cells between pipes.
    pub fn value(&self, cx: &App) -> String {
        if !self.changed {
            return self.source.clone();
        }
        let line = |cells: Vec<&str>| format!("| {} |", cells.join(" | "));
        let row = |row: &Vec<Entity<LiveBlock>>| {
            line(row.iter().map(|cell| cell.read(cx).value()).collect())
        };
        let mut lines = vec![
            row(&self.cells[0]),
            line(self.rule.iter().map(String::as_str).collect()),
        ];
        lines.extend(self.cells[1..].iter().map(row));
        lines.join("\n")
    }

    /// The table as the file now holds it, formatted: its cells are the same.
    pub fn set_value(&mut self, source: String) {
        self.source = source;
        self.changed = false;
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        for cell in self.cells.iter().flatten() {
            cell.update(cx, |cell, cx| cell.close(cx));
        }
        cx.notify();
    }

    /// The whole note is selected, or no more: every cell is told, whichever has the caret.
    pub fn set_whole(&mut self, whole: bool, cx: &mut Context<Self>) {
        for cell in self.cells.iter().flatten() {
            cell.update(cx, |cell, cx| cell.set_whole(whole, cx));
        }
    }

    /// Gives the caret to the first cell at its start, or to the last at its end.
    pub fn enter_edge(&mut self, end: bool, window: &mut Window, cx: &mut Context<Self>) {
        let last = (self.cells.len() - 1, self.cells[0].len() - 1);
        self.enter(if end { last } else { (0, 0) }, end, window, cx);
    }

    /// Gives the caret to the cell `(r, c)`, at its start or its end.
    fn enter(&mut self, (r, c): (usize, usize), end: bool, window: &mut Window, cx: &mut App) {
        self.at = (r, c);
        self.cells[r][c].update(cx, |cell, cx| cell.enter(end, window, cx));
    }

    /// Moves the caret from the cell `(r, c)` past its `edge`: to the next cell, or out of the
    /// table.
    fn go(&mut self, r: usize, c: usize, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, columns) = (self.cells.len(), self.cells[0].len());
        let (to, end) = match edge {
            Edge::Above if r > 0 => ((r - 1, c), true),
            Edge::Below if r + 1 < rows => ((r + 1, c), false),
            Edge::Before if c > 0 => ((r, c - 1), true),
            Edge::Before if r > 0 => ((r - 1, columns - 1), true),
            Edge::After if c + 1 < columns => ((r, c + 1), false),
            Edge::After if r + 1 < rows => ((r + 1, 0), false),
            _ => return cx.emit(LiveEvent::Leave(edge)),
        };
        self.enter(to, end, window, cx);
    }

    /// The cell with the caret, else the one that last had it.
    fn current(&mut self, window: &Window, cx: &App) -> (usize, usize) {
        let focused = self.cells.iter().enumerate().find_map(|(r, row)| {
            row.iter()
                .position(|cell| cell.read(cx).focus_handle().is_focused(window))
                .map(|c| (r, c))
        });
        if let Some(at) = focused {
            self.at = at;
        }
        self.at
    }

    fn next_cell(&mut self, _: &NextCell, window: &mut Window, cx: &mut Context<Self>) {
        let (r, c) = self.current(window, cx);
        self.go(r, c, Edge::After, window, cx);
    }

    fn previous_cell(&mut self, _: &PreviousCell, window: &mut Window, cx: &mut Context<Self>) {
        let (r, c) = self.current(window, cx);
        self.go(r, c, Edge::Before, window, cx);
    }

    /// Adds an empty row at `index`, the header staying first, and gives it the caret.
    fn add_row(
        &mut self,
        index: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = index.clamp(1, self.cells.len());
        let row = (0..self.cells[0].len())
            .map(|_| self.cell(String::new(), Caret::Nowhere, window, cx))
            .collect();
        self.cells.insert(index, row);
        self.enter((index, column), false, window, cx);
        self.change(cx);
    }

    /// Adds an empty column at `index` and gives the caret to its cell in the row `row`.
    fn add_column(
        &mut self,
        index: usize,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for r in 0..self.cells.len() {
            let cell = self.cell(String::new(), Caret::Nowhere, window, cx);
            self.cells[r].insert(index, cell);
        }
        self.rule.insert(index, "---".into());
        self.enter((row, index), false, window, cx);
        self.change(cx);
    }

    fn row_above(&mut self, _: &RowAbove, window: &mut Window, cx: &mut Context<Self>) {
        let (r, c) = self.current(window, cx);
        self.add_row(r, c, window, cx);
    }

    fn row_below(&mut self, _: &RowBelow, window: &mut Window, cx: &mut Context<Self>) {
        let (r, c) = self.current(window, cx);
        self.add_row(r + 1, c, window, cx);
    }

    fn column_left(&mut self, _: &ColumnLeft, window: &mut Window, cx: &mut Context<Self>) {
        let (r, c) = self.current(window, cx);
        self.add_column(c, r, window, cx);
    }

    fn column_right(&mut self, _: &ColumnRight, window: &mut Window, cx: &mut Context<Self>) {
        let (r, c) = self.current(window, cx);
        self.add_column(c + 1, r, window, cx);
    }

    /// Deletes the row with the caret: the header stays, a table needs one.
    fn delete_row(&mut self, _: &DeleteRow, window: &mut Window, cx: &mut Context<Self>) {
        let (r, c) = self.current(window, cx);
        if r == 0 {
            return;
        }
        self.cells.remove(r);
        let r = r.min(self.cells.len() - 1);
        self.enter((r, c), false, window, cx);
        self.change(cx);
    }

    /// Deletes the column with the caret, unless it is the last one.
    fn delete_column(&mut self, _: &DeleteColumn, window: &mut Window, cx: &mut Context<Self>) {
        let (r, c) = self.current(window, cx);
        if self.cells[0].len() == 1 {
            return;
        }
        for row in &mut self.cells {
            row.remove(c);
        }
        self.rule.remove(c);
        let c = c.min(self.cells[0].len() - 1);
        self.enter((r, c), false, window, cx);
        self.change(cx);
    }
}

/// The cells of a table's line, their Markdown as written: split at the pipes that are neither
/// escaped nor in code.
fn cells(line: &str) -> Vec<String> {
    let cells = spans(line).into_iter();
    cells.map(|cell| line[cell].to_string()).collect()
}

/// Where the cells of a table's line are in it, without the spaces around them.
fn spans(line: &str) -> Vec<Range<usize>> {
    let mut from = line.len() - line.trim_start().len();
    let mut inner = line.trim();
    if let Some(rest) = inner.strip_prefix('|') {
        inner = rest;
        from += 1;
    }
    if let Some(rest) = inner.strip_suffix('|')
        && !inner.ends_with("\\|")
    {
        inner = rest;
    }
    let bare = |cell: Range<usize>| {
        let text = &inner[cell.clone()];
        let start = from + cell.start + text.len() - text.trim_start().len();
        start..start + text.trim().len()
    };
    let mut cells = Vec::new();
    let (mut start, mut code, mut escaped) = (0, false, false);
    for (ix, c) in inner.char_indices() {
        if c == '|' && !code && !escaped {
            cells.push(bare(start..ix));
            start = ix + 1;
        }
        if c == '`' {
            code = !code;
        }
        escaped = c == '\\' && !escaped;
    }
    cells.push(bare(start..inner.len()));
    cells
}

/// Where the texts of the cells are in the table `source`, `width` cells wide: its header's, then
/// its rows'.
fn texts(source: &str, width: usize) -> Vec<Vec<Range<usize>>> {
    let mut start = 0;
    let mut rows = Vec::new();
    for (ix, raw) in source.split_inclusive('\n').enumerate() {
        // The line under the header holds no text.
        if ix != 1 {
            let line = raw.trim_end_matches(['\n', '\r']);
            let cells = spans(line).into_iter().take(width);
            rows.push(cells.map(|at| start + at.start..start + at.end).collect());
        }
        start += raw.len();
    }
    rows
}

/// The cell of the table `source` that `range` starts in, and what of the cell's text it takes.
fn cell_of(
    source: &str,
    width: usize,
    range: &Range<usize>,
) -> Option<((usize, usize), Range<usize>)> {
    let rows = texts(source, width);
    let mut cells = rows
        .iter()
        .enumerate()
        .flat_map(|(r, row)| row.iter().enumerate().map(move |(c, text)| ((r, c), text)));
    let (at, text) = cells.find(|(_, text)| range.start <= text.end)?;
    let within = |place: usize| place.clamp(text.start, text.end) - text.start;
    Some((at, within(range.start)..within(range.end)))
}

/// The table's tools, floating over its top edge so the table does not move for them.
fn tools(cx: &mut Context<TableEdit>) -> impl IntoElement {
    let p = palette(cx);
    let this = cx.entity().downgrade();
    let tool = move |id: &'static str, glyph: Icon, tip: &'static str, action: Box<dyn Action>| {
        let this = this.clone();
        Button::icon(id, glyph, tip).on_click(move |_, window, cx| {
            // The cell keeps the caret: the action goes where it is.
            if let Some(this) = this.upgrade() {
                let focus = this.update(cx, |this, cx| this.focus_handle(cx));
                window.focus(&focus, cx);
            }
            window.dispatch_action(action.boxed_clone(), cx);
        })
    };
    let label = |text: &'static str| {
        div()
            .px(space::XS)
            .mono(11.)
            .text_color(p.faint)
            .child(text)
    };
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(3.))
        .rounded(px(10.))
        .border_1()
        .border_color(p.line2)
        .bg(p.card)
        .shadow_md()
        .child(label("ROW"))
        .child(tool(
            "row-above",
            icons::ROW_ABOVE,
            "Row above  Alt-Shift-↑",
            Box::new(RowAbove),
        ))
        .child(tool(
            "row-below",
            icons::ROW_BELOW,
            "Row below  Alt-Shift-↓",
            Box::new(RowBelow),
        ))
        .child(tool(
            "delete-row",
            Icon::Trash,
            "Delete the row  Alt-Shift-Backspace",
            Box::new(DeleteRow),
        ))
        .child(div().w(px(1.)).h(px(18.)).mx(space::XS).bg(p.line2))
        .child(label("COLUMN"))
        .child(tool(
            "column-left",
            icons::COLUMN_LEFT,
            "Column on the left  Alt-Shift-←",
            Box::new(ColumnLeft),
        ))
        .child(tool(
            "column-right",
            icons::COLUMN_RIGHT,
            "Column on the right  Alt-Shift-→",
            Box::new(ColumnRight),
        ))
        .child(tool(
            "delete-column",
            Icon::Trash,
            "Delete the column  Alt-Shift-Delete",
            Box::new(DeleteColumn),
        ))
}

#[cfg(test)]
impl TableEdit {
    /// What is selected of the cell with the caret.
    pub fn chosen(&self, cx: &App) -> String {
        let (r, c) = self.at;
        self.cells[r][c].read(cx).chosen().to_string()
    }
}

impl Render for TableEdit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.current(window, cx);
        let p = palette(cx);
        // As narrow as the table read, at the zoom the page's text is at.
        let size = window.text_style().font_size.to_pixels(window.rem_size());
        let zoom = f32::from(size) / cx.global::<crate::config::Config>().font_size;
        let rows = self
            .cells
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| cell.clone().into_any_element())
                    .collect()
            })
            .collect();
        div()
            .key_context("TableEdit")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::next_cell))
            .on_action(cx.listener(Self::previous_cell))
            .on_action(cx.listener(Self::row_above))
            .on_action(cx.listener(Self::row_below))
            .on_action(cx.listener(Self::column_left))
            .on_action(cx.listener(Self::column_right))
            .on_action(cx.listener(Self::delete_row))
            .on_action(cx.listener(Self::delete_column))
            .relative()
            .child(render::grid(
                "table-edit".into(),
                &p,
                px(render::TABLE_CELL * zoom),
                rows,
                |row| row.into_any_element(),
                false,
                None,
            ))
            .when(!self.closing, |d| {
                d.child(div().absolute().top(px(-46.)).right_0().child(enter(
                    "table-tools",
                    0,
                    tools(cx),
                )))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{cell_of, cells};

    #[test]
    fn a_line_is_cut_at_its_pipes_but_not_in_code_or_escaped() {
        assert_eq!(cells("| `a|b` | c \\| d |  |"), ["`a|b`", "c \\| d", ""]);
        assert_eq!(cells("| --- | :-: |"), ["---", ":-:"]);
        assert_eq!(cells("  a | b"), ["a", "b"]);
    }

    #[test]
    fn a_place_of_the_table_falls_in_its_cell() {
        let table = "| bed | sown |\n|---|---|\n| **one** | March |\n";
        for (words, cell) in [("sown", (0, 1)), ("one", (1, 0)), ("March", (1, 1))] {
            let at = table.find(words).unwrap();
            let (found, within) = cell_of(table, 2, &(at..at + words.len())).unwrap();
            assert_eq!(found, cell, "{words}");
            let start = if words == "one" { 2 } else { 0 };
            assert_eq!(within, start..start + words.len(), "{words}");
        }
        // On a cell's edge, the text after it; past the last one, none.
        assert_eq!(cell_of(table, 2, &(0..0)), Some(((0, 0), 0..0)));
        assert_eq!(cell_of(table, 2, &(99..99)), None);
    }
}
