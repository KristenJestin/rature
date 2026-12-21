//! A CSV or TSV file read as a table, free of GPUI: its separator found from its first records,
//! its fields split with their quotes, what is kept of them bounded, its numeric columns and the
//! width of each column worked out. The file is someone else's: nothing in it is trusted to be
//! small, well formed or closed.

/// The separators a CSV file is tried with, in the order a tie between them is settled.
const SEPARATORS: [Separator; 4] = [
    Separator::Comma,
    Separator::Semicolon,
    Separator::Tab,
    Separator::Pipe,
];

/// How many records the separator is found from.
const SAMPLE: usize = 20;

/// The narrowest a column is, in characters.
pub const NARROWEST: usize = 6;
/// The widest a column is, in characters: a longer cell is cut, and read whole by hovering or
/// selecting it.
pub const WIDEST: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Separator {
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

impl Separator {
    fn byte(self) -> u8 {
        match self {
            Self::Comma => b',',
            Self::Semicolon => b';',
            Self::Tab => b'\t',
            Self::Pipe => b'|',
        }
    }

    /// How the table's summary names it.
    pub fn plural(self) -> &'static str {
        match self {
            Self::Comma => "commas (,)",
            Self::Semicolon => "semicolons (;)",
            Self::Tab => "tabs",
            Self::Pipe => "pipes (|)",
        }
    }
}

/// What is kept of a file at most. The file itself is no larger than `formats::LARGEST`.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Rows kept: the records past them are counted, not kept.
    pub rows: usize,
    /// Cells kept, all rows together: the records past them are counted, not kept.
    pub cells: usize,
    /// Columns kept: the fields of a record past them are counted, not kept.
    pub columns: usize,
    /// Bytes kept of a cell, cut at a character and ended by `…`.
    pub cell: usize,
    /// Bytes a quoted field may run over: a quote not closed within them is a plain character,
    /// so that a quote never closed does not take the rest of the file into one cell.
    pub quoted: usize,
}

pub const LIMITS: Limits = Limits {
    rows: 100_000,
    cells: 1_000_000,
    columns: 256,
    cell: 4096,
    quoted: 64 * 1024,
};

/// A CSV or TSV file as its table shows it.
#[derive(Debug)]
pub struct Sheet {
    /// The rows kept, the first one the head.
    pub rows: Vec<Vec<String>>,
    /// The most cells a row kept has.
    pub columns: usize,
    pub separator: Separator,
    /// The separator was found in the file, rather than taken for want of one.
    pub found: bool,
    /// The records of the file, kept or not.
    pub records: usize,
    /// The most fields a record of the file has, kept or not.
    pub fields: usize,
    /// For each column kept: every cell under the head that is not empty is a number.
    pub numeric: Vec<bool>,
    /// For each column kept: its width in characters, `NARROWEST` to `WIDEST`.
    pub widths: Vec<usize>,
}

impl Sheet {
    /// The line under the table: its rows under the head, its columns, its separator; what is
    /// not kept said.
    pub fn summary(&self) -> String {
        let body = self.records.saturating_sub(1);
        let shown = self.rows.len().saturating_sub(1);
        let rows = if shown < body {
            format!("the first {shown} of {body} rows")
        } else {
            counted(body, "row")
        };
        let columns = if self.columns < self.fields {
            format!("the first {} of {} columns", self.columns, self.fields)
        } else {
            counted(self.columns, "column")
        };
        let separator = if self.found {
            format!("separated by {}", self.separator.plural())
        } else {
            format!("no separator found, split on {}", self.separator.plural())
        };
        format!("{rows} · {columns} · {separator}")
    }
}

fn counted(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// Reads `text` as a table: a TSV file (`tsv`) by its tabs, a CSV file by the separator its first
/// records agree on, by commas when they agree on none. Worked out off the main thread.
pub fn read(text: &str, tsv: bool) -> Sheet {
    read_with(text, tsv, LIMITS)
}

fn read_with(text: &str, tsv: bool, limits: Limits) -> Sheet {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (separator, found) = if tsv {
        (Separator::Tab, true)
    } else {
        match detect(text, limits) {
            Some(separator) => (separator, true),
            None => (Separator::Comma, false),
        }
    };
    let mut split = Split::new(text, separator, limits);
    let (mut rows, mut records, mut fields, mut cells) = (Vec::new(), 0, 0, 0);
    let mut full = false;
    loop {
        let mut row = Vec::new();
        let keep = if full { 0 } else { limits.columns };
        let Some(count) = split.record(&mut row, keep) else {
            break;
        };
        records += 1;
        fields = fields.max(count);
        if !full {
            cells += row.len();
            rows.push(row);
            full = rows.len() >= limits.rows || cells >= limits.cells;
        }
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    Sheet {
        numeric: numeric(&rows, columns),
        widths: widths(&rows, columns),
        rows,
        columns,
        separator,
        found,
        records,
        fields,
    }
}

/// The separator the first records of `text` agree on: the one that splits each of them into
/// the same number of fields, two at least, quotes kept whole; the most fields if several do.
fn detect(text: &str, limits: Limits) -> Option<Separator> {
    let mut best: Option<(Separator, usize)> = None;
    for separator in SEPARATORS {
        let mut split = Split::new(text, separator, limits);
        let mut first = None;
        let mut regular = true;
        for _ in 0..SAMPLE {
            let Some(count) = split.record(&mut Vec::new(), 0) else {
                break;
            };
            match first {
                None => first = Some(count),
                Some(n) if n != count => {
                    regular = false;
                    break;
                }
                Some(_) => {}
            }
        }
        if regular
            && let Some(count) = first
            && count >= 2
            && best.is_none_or(|(_, most)| count > most)
        {
            best = Some((separator, count));
        }
    }
    best.map(|(separator, _)| separator)
}

/// The records of a text, one after the other. Every position it stops at is an ASCII byte's or
/// the end, so its slices of the text always fall between characters.
struct Split<'a> {
    text: &'a str,
    at: usize,
    separator: u8,
    limits: Limits,
}

impl<'a> Split<'a> {
    fn new(text: &'a str, separator: Separator, limits: Limits) -> Self {
        Self {
            text,
            at: 0,
            separator: separator.byte(),
            limits,
        }
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.text.as_bytes().get(at).copied()
    }

    /// The next record, its first `keep` fields pushed onto `row`: how many fields it has, kept
    /// or not; `None` at the end. Blank lines are passed over.
    fn record(&mut self, row: &mut Vec<String>, keep: usize) -> Option<usize> {
        while let Some(b'\n' | b'\r') = self.byte(self.at) {
            self.at += 1;
        }
        self.byte(self.at)?;
        let mut count = 0;
        loop {
            if let Some(cell) = self.field(count < keep) {
                row.push(cell);
            }
            count += 1;
            match self.byte(self.at) {
                Some(b) if b == self.separator => self.at += 1,
                Some(b'\r') => {
                    self.at += 1;
                    if self.byte(self.at) == Some(b'\n') {
                        self.at += 1;
                    }
                    return Some(count);
                }
                Some(b'\n') => {
                    self.at += 1;
                    return Some(count);
                }
                _ => return Some(count),
            }
        }
    }

    /// The field at the current position, read up to the separator or the line's end that ends
    /// it, and returned if `kept`. A field opening with a quote holds what lies up to its closing
    /// quote, separators and line breaks too, a doubled quote standing for one; what follows its
    /// closing quote is kept as it is.
    fn field(&mut self, kept: bool) -> Option<String> {
        let mut cell = kept.then(String::new);
        let mut cut = false;
        if self.byte(self.at) == Some(b'"')
            && let Some(close) = self.closing(self.at + 1)
        {
            if let Some(cell) = cell.as_mut() {
                let inner = &self.text[self.at + 1..close];
                for (ix, part) in inner.split("\"\"").enumerate() {
                    if ix > 0 {
                        cut |= push(cell, "\"", self.limits.cell);
                    }
                    cut |= push(cell, part, self.limits.cell);
                }
            }
            self.at = close + 1;
        }
        let start = self.at;
        while let Some(b) = self.byte(self.at) {
            if b == self.separator || b == b'\n' || b == b'\r' {
                break;
            }
            self.at += 1;
        }
        if let Some(cell) = cell.as_mut() {
            cut |= push(cell, &self.text[start..self.at], self.limits.cell);
            if cut {
                cell.push('…');
            }
        }
        cell
    }

    /// Where a quoted field whose text starts at `from` closes: at its next quote that is not
    /// doubled, if there is one within `limits.quoted` bytes.
    fn closing(&self, from: usize) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let end = from.saturating_add(self.limits.quoted).min(bytes.len());
        let mut at = from;
        while at < end {
            if bytes[at] == b'"' {
                if bytes.get(at + 1) == Some(&b'"') {
                    at += 2;
                    continue;
                }
                return Some(at);
            }
            at += 1;
        }
        None
    }
}

/// Adds `text` to `cell` as far as `limit` bytes, cut between characters: whether it was cut.
fn push(cell: &mut String, text: &str, limit: usize) -> bool {
    let room = limit.saturating_sub(cell.len());
    if text.len() <= room {
        cell.push_str(text);
        return false;
    }
    let mut end = room;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    cell.push_str(&text[..end]);
    true
}

/// Whether `cell` reads as a number: a sign, digits, a decimal comma or point, a percent sign.
pub fn is_number(cell: &str) -> bool {
    let cell = cell.trim();
    let cell = match cell.strip_suffix('%') {
        Some(rest) => rest.trim_end_matches([' ', '\u{a0}', '\u{202f}']),
        None => cell,
    };
    let cell = cell.strip_prefix(['-', '+', '−']).unwrap_or(cell);
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    match cell.split_once(['.', ',']) {
        Some((whole, fraction)) => !fraction.is_empty() && digits(whole) && digits(fraction),
        None => !cell.is_empty() && digits(cell),
    }
}

/// For each column: whether every cell under the head that is not empty is a number, one at
/// least.
fn numeric(rows: &[Vec<String>], columns: usize) -> Vec<bool> {
    (0..columns)
        .map(|column| {
            let mut any = false;
            for cell in rows.iter().skip(1).filter_map(|row| row.get(column)) {
                if cell.trim().is_empty() {
                    continue;
                }
                if !is_number(cell) {
                    return false;
                }
                any = true;
            }
            any
        })
        .collect()
}

/// For each column: the characters of its longest cell, head included, `NARROWEST` to
/// `WIDEST`. No cell is counted past `WIDEST`.
fn widths(rows: &[Vec<String>], columns: usize) -> Vec<usize> {
    let mut widths = vec![NARROWEST; columns];
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            if *width < WIDEST {
                *width = (*width).max(cell.chars().take(WIDEST).count());
            }
        }
    }
    widths
}

/// Whether `cell` is not shown whole in a column `width` characters wide: longer than it, or
/// on more than one line.
pub fn is_cut(cell: &str, width: usize) -> bool {
    cell.chars().nth(width).is_some() || cell.contains(['\n', '\r'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(sheet: &Sheet) -> Vec<Vec<&str>> {
        sheet
            .rows
            .iter()
            .map(|row| row.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn each_separator_is_found() {
        for (text, separator) in [
            ("a,b,c\n1,2,3\n", Separator::Comma),
            ("a;b;c\n1;2;3\n", Separator::Semicolon),
            ("a\tb\tc\n1\t2\t3\n", Separator::Tab),
            ("a|b|c\n1|2|3\n", Separator::Pipe),
        ] {
            let sheet = read(text, false);
            assert_eq!(sheet.separator, separator, "{text:?}");
            assert!(sheet.found);
            assert_eq!(rows(&sheet), [["a", "b", "c"], ["1", "2", "3"]]);
        }
    }

    #[test]
    fn a_semicolon_file_keeps_the_commas_of_its_values() {
        let text = "time;temperature;note\n06:00;8,4;calm, clear\n06:30;8,9;wind, then rain\n";
        let sheet = read(text, false);
        assert_eq!(sheet.separator, Separator::Semicolon);
        assert_eq!(sheet.rows[1], ["06:00", "8,4", "calm, clear"]);
        assert_eq!(sheet.columns, 3);
    }

    #[test]
    fn a_tsv_file_is_split_on_its_tabs_whatever_else_would_fit() {
        let sheet = read("a,b\tc\n1,2\t3\n", true);
        assert_eq!(sheet.separator, Separator::Tab);
        assert_eq!(rows(&sheet), [["a,b", "c"], ["1,2", "3"]]);
    }

    #[test]
    fn a_quoted_field_keeps_its_separators_line_breaks_and_quotes() {
        let text = "name,note\r\n\"Smith, J.\",\"first line\nsecond, line\"\r\nLee,\"said \"\"hi\"\"\"\r\n";
        let sheet = read(text, false);
        assert_eq!(sheet.separator, Separator::Comma);
        assert_eq!(
            rows(&sheet),
            [
                vec!["name", "note"],
                vec!["Smith, J.", "first line\nsecond, line"],
                vec!["Lee", "said \"hi\""],
            ]
        );
        assert_eq!(sheet.records, 3);
    }

    #[test]
    fn quotes_count_when_finding_the_separator() {
        // Split on semicolons outside the quotes, every record has three fields; inside them
        // too, the second record would have four.
        let text = "a;b;c\n1;\"x;y\";3\n4;5;6\n";
        let sheet = read(text, false);
        assert_eq!(sheet.separator, Separator::Semicolon);
        assert_eq!(sheet.rows[1], ["1", "x;y", "3"]);
    }

    #[test]
    fn an_irregular_file_is_split_on_commas_its_rows_as_they_are() {
        let text = "a;b,c\n1\n2;3;4,5,6\n";
        let sheet = read(text, false);
        assert!(!sheet.found);
        assert_eq!(sheet.separator, Separator::Comma);
        assert_eq!(
            rows(&sheet),
            [vec!["a;b", "c"], vec!["1"], vec!["2;3;4", "5", "6"]]
        );
        assert_eq!(sheet.columns, 3);
        assert!(sheet.summary().contains("no separator found"));
    }

    #[test]
    fn a_single_column_is_split_on_commas() {
        let sheet = read("name\nbasil\nmint\n", false);
        assert!(!sheet.found);
        assert_eq!(rows(&sheet), [["name"], ["basil"], ["mint"]]);
    }

    #[test]
    fn blank_lines_and_a_byte_order_mark_are_passed_over() {
        let sheet = read("\u{feff}a;b\n\n1;2\r\n\r\n", false);
        assert_eq!(sheet.separator, Separator::Semicolon);
        assert_eq!(rows(&sheet), [["a", "b"], ["1", "2"]]);
        assert_eq!(read("", false).rows.len(), 0);
    }

    #[test]
    fn numbers_are_told_from_text() {
        for number in [
            "1,5", "2.25", "-3", "40 %", "40%", "+7", "−2,5", " 12 ", "0.5 %",
        ] {
            assert!(is_number(number), "{number:?}");
        }
        for text in [
            "", "-", "1,", ",5x", "1.2.3", "n/a", "12 kg", "%", "1 234", "1e5", "--1",
        ] {
            assert!(!is_number(text), "{text:?}");
        }
    }

    #[test]
    fn a_numeric_column_is_found_under_its_head() {
        let text = "station;rain;temp;share;count;note;empty\n\
                    a;1,5;2.25;40 %;-3;12;\n\
                    b;;-0,5;5%;4;n/a;\n";
        let sheet = read(text, false);
        assert_eq!(
            sheet.numeric,
            [false, true, true, true, true, false, false],
            "the head is text, an empty cell is passed over, a mixed column stays text"
        );
    }

    #[test]
    fn a_column_is_as_wide_as_its_longest_cell_within_bounds() {
        let long = "x".repeat(WIDEST * 3);
        let text = format!("id,name,note\n1,Hillside station,{long}\n");
        let sheet = read(&text, false);
        assert_eq!(sheet.widths, [NARROWEST, "Hillside station".len(), WIDEST]);
        assert!(is_cut(&long, sheet.widths[2]));
        assert!(!is_cut("Hillside station", sheet.widths[1]));
        assert!(is_cut("two\nlines", WIDEST));
    }

    #[test]
    fn the_example_reads_as_its_table() {
        let sheet = read(
            include_str!("../examples/weather-station/data/daily.csv"),
            false,
        );
        assert_eq!(sheet.separator, Separator::Semicolon);
        assert_eq!(sheet.numeric, [false, true, true, true, true, true, false]);
        assert_eq!(
            sheet.rows[3][6],
            "heavy rain; the funnel overflowed, emptied at 18:00"
        );
        assert_eq!(sheet.rows[6][6], "cleaned the solar panel, \"dusty\" again");
        assert_eq!(sheet.widths[6], WIDEST);
        assert_eq!(
            sheet.summary(),
            "7 rows · 7 columns · separated by semicolons (;)"
        );
    }

    #[test]
    fn the_summary_says_rows_columns_and_separator() {
        let sheet = read("a;b\n1;2\n3;4\n", false);
        assert_eq!(
            sheet.summary(),
            "2 rows · 2 columns · separated by semicolons (;)"
        );
        let sheet = read("a\tb\n1\t2\n", true);
        assert_eq!(sheet.summary(), "1 row · 2 columns · separated by tabs");
    }

    fn small() -> Limits {
        Limits {
            rows: 3,
            cells: 100,
            columns: 2,
            cell: 8,
            quoted: 32,
        }
    }

    #[test]
    fn what_is_kept_is_bounded_and_what_is_not_is_counted() {
        let text = "a,b,c\n1,2,3\n4,5,6\n7,8,9\n10,11,12\n";
        let sheet = read_with(text, false, small());
        assert_eq!(rows(&sheet), [["a", "b"], ["1", "2"], ["4", "5"]]);
        assert_eq!((sheet.records, sheet.fields, sheet.columns), (5, 3, 2));
        assert_eq!(
            sheet.summary(),
            "the first 2 of 4 rows · the first 2 of 3 columns · separated by commas (,)"
        );
        let cells = Limits {
            cells: 4,
            ..small()
        };
        assert_eq!(read_with(text, false, cells).rows.len(), 2);
    }

    #[test]
    fn a_long_cell_is_cut_between_characters() {
        let sheet = read_with("a,b\nééééé,\"0123456789\"\n", false, small());
        assert_eq!(sheet.rows[1], ["éééé…", "01234567…"]);
    }

    #[test]
    fn a_quote_never_closed_is_a_plain_character() {
        // Closed nowhere: the rest of the file is still read as records.
        let text = "a,b\n\"open,1\n2,3\n4,5\n";
        let sheet = read(text, false);
        assert_eq!(sheet.separator, Separator::Comma);
        assert_eq!(
            rows(&sheet),
            [["a", "b"], ["\"open", "1"], ["2", "3"], ["4", "5"]]
        );
        // Closed past the bound: the same.
        let far = format!("a,b\n\"open,1\n{}2,\"\n", "x,y\n".repeat(20));
        let sheet = read_with(&far, false, small());
        assert_eq!(sheet.rows[1], ["\"open", "1"]);
        assert_eq!(sheet.rows[2], ["x", "y"]);
        // A lone quote at the very end.
        assert_eq!(rows(&read("a,b\n1,\"", false))[1], ["1", "\""]);
    }

    #[test]
    fn hostile_input_neither_panics_nor_loops() {
        for text in [
            "\"",
            "\"\"",
            "\"\"\"",
            ",",
            "\r",
            "\n\r\n",
            "\"a\"b,c",
            "|||",
            "é\"\"\"é",
        ] {
            let sheet = read(text, false);
            assert!(sheet.rows.len() <= sheet.records);
        }
        // Quotes and separators only, on one line: its fields kept to the bound, read in one
        // pass.
        let text = "\",".repeat(200_000);
        let sheet = read(&text, false);
        assert_eq!(sheet.records, 1);
        assert_eq!(sheet.columns, LIMITS.columns);
    }
}
