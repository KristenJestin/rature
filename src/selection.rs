//! A passage of a note selected where it is read, free of GPUI: the words as they read, and the
//! range of the file's source they are written in, which is what is kept of a passage.
//!
//! What is drawn is not what is written: `**bold**` shows without its marks, `&amp;` as `&`, `\*`
//! as `*`, and a quote's lines without their `>`. So each text drawn keeps where it is written
//! ([`Origin`]), stretch by stretch, from the moment it is read; it follows the text as this is
//! cut into words or joined. What has no words of its own to select (a block of code, a formula, a
//! diagram, an image, a file embedded) is one thing, taken whole.
//!
//! [`Passages`] is the page as it reads, from its first word to its last, with the same places: a
//! selection is made there, by the pointer or by the keys, over as many blocks as it takes, and
//! gives back the one range of the source it is written in ([`Passage`]).

use std::cmp::Reverse;
use std::ops::Range;
use std::sync::Arc;

use crate::document::{Block, Document, ImageFile, Inline};

/// A stretch of a text, and where it is written in the source.
#[derive(Clone, Debug, PartialEq)]
struct Bit {
    text: Range<usize>,
    source: Range<usize>,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Written as it reads, byte for byte.
    Exact,
    /// Written otherwise, and read as one sign: an entity, an escaped character, a line's end.
    Sign,
    /// Taken whole, whatever part of it is selected.
    Thing,
}

impl Bit {
    /// Where the part of it that `range` of its text takes is written. They must meet.
    fn source_of(&self, range: &Range<usize>) -> Range<usize> {
        if self.kind != Kind::Exact {
            return self.source.clone();
        }
        let start = range.start.max(self.text.start) - self.text.start;
        let end = range.end.min(self.text.end) - self.text.start;
        self.source.start + start..self.source.start + end
    }

    /// The same, in a text it is `by` bytes further in.
    fn moved(self, by: usize) -> Self {
        Self {
            text: self.text.start + by..self.text.end + by,
            ..self
        }
    }
}

/// How a text is written in the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// As Markdown's text, or HTML's: with entities, and characters escaped.
    Text,
    /// Between the backticks of inline code.
    Code,
    /// In a way of its own, and read as one sign: a line break.
    Sign,
    /// In a way its characters are not found in: taken whole.
    Whole,
}

/// Where a drawn text is written in the source. Any two are equal: it says nothing of how the text
/// looks, which is what the marks it is kept with are compared for.
#[derive(Clone, Debug, Default)]
pub struct Origin {
    /// In order, in the text it was read as.
    bits: Arc<[Bit]>,
    /// Where the text drawn starts in that one.
    from: usize,
}

impl PartialEq for Origin {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// What of the source the pointer is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Before the character written there.
    Before(usize),
    /// After the character whose writing ends there.
    After(usize),
    /// On what is taken whole.
    Thing(Range<usize>),
}

impl Spot {
    /// The same in a source where `by` bytes more, or less, are before it.
    pub fn moved(self, by: isize) -> Self {
        let to = |at: usize| at.saturating_add_signed(by);
        match self {
            Self::Before(at) => Self::Before(to(at)),
            Self::After(at) => Self::After(to(at)),
            Self::Thing(at) => Self::Thing(to(at.start)..to(at.end)),
        }
    }
}

impl Origin {
    fn of(bits: Vec<Bit>) -> Self {
        Self {
            bits: bits.into(),
            from: 0,
        }
    }

    /// Of a text of `len` bytes that stands for all that is written at `source`.
    pub fn whole(source: Range<usize>, len: usize) -> Self {
        Self::one(source, len, Kind::Thing)
    }

    /// Of a text drawn as it is written at `source`, byte for byte.
    pub fn exact(source: Range<usize>) -> Self {
        let len = source.len();
        Self::one(source, len, Kind::Exact)
    }

    fn one(source: Range<usize>, len: usize, kind: Kind) -> Self {
        if source.is_empty() || len == 0 {
            return Self::default();
        }
        Self::of(vec![Bit {
            text: 0..len,
            source,
            kind,
        }])
    }

    /// Of `shown`, read from what is written at `at` in `source`: whole when its characters are
    /// not found there.
    pub fn read(source: &str, at: Range<usize>, shown: &str, how: Written) -> Self {
        let Some(written) = source.get(at.clone()) else {
            return Self::default();
        };
        let exact = |start: usize| {
            vec![Bit {
                text: 0..shown.len(),
                source: start..start + shown.len(),
                kind: Kind::Exact,
            }]
        };
        let (inner, escapes) = match how {
            Written::Whole => return Self::whole(at, shown.len()),
            Written::Sign => return Self::one(at, shown.len(), Kind::Sign),
            Written::Text => (0..written.len(), true),
            Written::Code => {
                let ticks = written.bytes().take_while(|byte| *byte == b'`').count();
                let end = written.len().saturating_sub(ticks).max(ticks);
                (ticks..end, false)
            }
        };
        let start = at.start + inner.start;
        let written = &written[inner];
        if shown.is_empty() {
            return Self::default();
        }
        if written == shown {
            return Self::of(exact(start));
        }
        if let Some(bits) = aligned(written, shown, escapes) {
            let placed = bits.into_iter().map(|bit| Bit {
                source: bit.source.start + start..bit.source.end + start,
                ..bit
            });
            return Self::of(placed.collect());
        }
        let mut found = written.match_indices(shown).map(|(ix, _)| ix);
        match (found.next(), found.next()) {
            (Some(ix), None) => Self::of(exact(start + ix)),
            _ => Self::whole(at, shown.len()),
        }
    }

    /// Of the same text without its first `by` bytes.
    pub fn skip(&self, by: usize) -> Self {
        Self {
            bits: self.bits.clone(),
            from: self.from + by,
        }
    }

    /// Of texts put end to end, each given with its length.
    pub fn joined<'a>(texts: impl IntoIterator<Item = (&'a Self, usize)>) -> Self {
        let (mut bits, mut at) = (Vec::new(), 0);
        for (origin, len) in texts {
            bits.extend(origin.bits(0..len).map(|bit| bit.moved(at)));
            at += len;
        }
        Self::of(bits)
    }

    /// Of another text, `len` bytes long, that stands for the same source.
    pub fn over(&self, len: usize) -> Self {
        match self.range(1) {
            Some(source) => Self::whole(source, len),
            None => Self::default(),
        }
    }

    /// The stretches of `range` of the text, their places those in the text.
    fn bits(&self, range: Range<usize>) -> impl Iterator<Item = Bit> + '_ {
        let from = self.from;
        let (start, end) = (from + range.start, from + range.end);
        let first = self.bits.partition_point(|bit| bit.text.end <= start);
        self.bits[first..]
            .iter()
            .take_while(move |bit| bit.text.start < end)
            .map(move |bit| {
                let text = bit.text.start.max(start)..bit.text.end.min(end);
                Bit {
                    source: bit.source_of(&text),
                    text: text.start - from..text.end - from,
                    kind: bit.kind,
                }
            })
    }

    /// Where the first `len` bytes of the text are written, from the first to the last.
    pub fn range(&self, len: usize) -> Option<Range<usize>> {
        let first = self.bits(0..len).next()?;
        let last = self.bits(0..len).last()?;
        Some(first.source.start..last.source.end)
    }

    /// What is before the character at `at` of the text, `len` bytes long.
    pub fn before(&self, at: usize, len: usize) -> Option<Spot> {
        let bit = self.bits(at..len).next()?;
        Some(match bit.kind {
            Kind::Exact | Kind::Sign => Spot::Before(bit.source.start),
            Kind::Thing => Spot::Thing(bit.source),
        })
    }

    /// What is after the last character of the text, `len` bytes long.
    pub fn after(&self, len: usize) -> Option<Spot> {
        let bit = self.bits(0..len).last()?;
        Some(match bit.kind {
            Kind::Exact | Kind::Sign => Spot::After(bit.source.end),
            Kind::Thing => Spot::Thing(bit.source),
        })
    }

    /// The ranges of the text, `len` bytes long, that are written within `source`.
    pub fn within(&self, len: usize, source: &Range<usize>) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for bit in self.bits(0..len) {
            let start = bit.source.start.max(source.start);
            let end = bit.source.end.min(source.end);
            if start >= end {
                continue;
            }
            let text = match bit.kind {
                Kind::Exact => {
                    let from = bit.text.start;
                    from + start - bit.source.start..from + end - bit.source.start
                }
                Kind::Sign | Kind::Thing => bit.text,
            };
            match out.last_mut() {
                Some(last) if last.end == text.start => last.end = text.end,
                _ => out.push(text),
            }
        }
        out
    }

    /// Where the text, `len` bytes long, shows what is written at `source`.
    pub fn find(&self, len: usize, source: usize) -> Option<usize> {
        let bit = self.bits(0..len).find(|bit| bit.source.contains(&source))?;
        Some(match bit.kind {
            Kind::Exact => bit.text.start + source - bit.source.start,
            Kind::Sign | Kind::Thing => bit.text.start,
        })
    }
}

/// Where each character of `shown` is in `written`, read as Markdown reads it: its escaped
/// characters and its entities (`escapes`), its lines without what a quote or a list starts them
/// with, its spaces at a line's end left out. None when it does not read so.
fn aligned(written: &str, shown: &str, escapes: bool) -> Option<Vec<Bit>> {
    let mut bits: Vec<Bit> = Vec::new();
    let (mut from, mut at) = (0, 0);
    while let Some(next) = shown[at..].chars().next() {
        let rest = &written[from..];
        let first = rest.chars().next()?;
        // How much is written, how much is read of it, and whether it is written as it is read.
        let (took, gave, kind) = if let Some((took, read)) =
            sign(rest, escapes).filter(|(_, read)| shown[at..].starts_with(read.as_str()))
        {
            (took, read.len(), Kind::Sign)
        } else if matches!(first, '\n' | '\r') {
            let end = if rest.starts_with("\r\n") { 2 } else { 1 };
            // What holds the text starts its next line: a quote's marks, an indent.
            let line = rest[end..].trim_start_matches([' ', '\t', '>']);
            let gave = match shown[at..].starts_with("\r\n") {
                true => 2,
                false => usize::from(matches!(next, '\n' | '\r' | ' ')),
            };
            (rest.len() - line.len(), gave, Kind::Sign)
        } else if first == next {
            (first.len_utf8(), next.len_utf8(), Kind::Exact)
        } else if !escapes && rest.starts_with("\\|") && next == '|' {
            // In a table's cell, even in code.
            (2, 1, Kind::Sign)
        } else if first == '\0' && next == char::REPLACEMENT_CHARACTER {
            (1, next.len_utf8(), Kind::Sign)
        } else if first.is_whitespace() {
            (first.len_utf8(), 0, Kind::Exact)
        } else {
            return None;
        };
        if gave > 0 {
            let bit = Bit {
                text: at..at + gave,
                source: from..from + took,
                kind,
            };
            match bits.last_mut() {
                Some(last)
                    if kind == Kind::Exact
                        && last.kind == Kind::Exact
                        && last.source.end == bit.source.start =>
                {
                    last.text.end = bit.text.end;
                    last.source.end = bit.source.end;
                }
                _ => bits.push(bit),
            }
        }
        from += took;
        at += gave;
    }
    Some(bits)
}

/// The escaped character or the entity `written` starts with: how long it is, and what it reads as.
fn sign(written: &str, escapes: bool) -> Option<(usize, String)> {
    if !escapes {
        return None;
    }
    if let Some(escaped) = written.strip_prefix('\\') {
        let c = escaped.chars().next().filter(char::is_ascii_punctuation)?;
        return Some((2, c.to_string()));
    }
    let name = written.strip_prefix('&')?;
    // The longest name is of 31 letters.
    let end = name.bytes().take(32).position(|byte| byte == b';')?;
    let name = &name[..end];
    let read = match name.strip_prefix('#') {
        Some(number) => {
            let (digits, radix) = match number.strip_prefix(['x', 'X']) {
                Some(digits) => (digits, 16),
                None => (number, 10),
            };
            // As many as the parser takes: it would panic on a number too large.
            let number = (1..=7).contains(&digits.len());
            if !number || !digits.chars().all(|c| c.is_digit(radix)) {
                return None;
            }
            markdown::decode_numeric(digits, radix)
        }
        None => markdown::decode_named(name, true)?,
    };
    Some((end + 2, read))
}

/// A text of the page: a paragraph's, a heading's, a cell's, or a thing taken whole.
#[derive(Debug)]
struct Leaf {
    /// The top-level block it is in.
    block: usize,
    /// What a move by block takes with it: all the cells of a table's row have the same.
    line: usize,
    /// In what a section folds.
    folded: bool,
    text: Range<usize>,
}

/// A page as it reads, from its first word to its last, and where each is written.
#[derive(Debug, Default)]
pub struct Passages {
    /// Its texts, a line for each, the cells of a row apart by a tab.
    text: String,
    /// In order, in the text and in the source alike.
    bits: Vec<Bit>,
    leaves: Vec<Leaf>,
    lines: usize,
}

/// What is selected of a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passage {
    /// Where it is written in the file: from its first character to its last, all that stands
    /// between them included.
    pub source: Range<usize>,
    /// Its words, as they are read.
    pub words: String,
}

/// Where a selection was started and where it goes to, in the page as it reads. Each is a place
/// between two characters, or what is taken whole there: a word the keys went to, an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    anchor: Range<usize>,
    head: Range<usize>,
}

impl Selection {
    /// All of `range`.
    pub fn of(range: Range<usize>) -> Self {
        Self {
            anchor: range.clone(),
            head: range,
        }
    }

    pub fn between(anchor: Range<usize>, head: Range<usize>) -> Self {
        Self { anchor, head }
    }

    fn range(&self) -> Range<usize> {
        self.anchor.start.min(self.head.start)..self.anchor.end.max(self.head.end)
    }
}

/// A move of the selection by the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    NextBlock,
    PreviousBlock,
    NextWord,
    PreviousWord,
}

/// Where a selection goes to: what the page scrolls to, to show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub block: usize,
    /// It is in what a section folds.
    pub folded: bool,
    /// Where the character there is written.
    pub source: usize,
}

impl Passages {
    /// The page `doc`. Walks all of it: call it off the main thread.
    pub fn of(doc: &Document) -> Self {
        let mut all = Self::default();
        for (ix, block) in doc.blocks.iter().enumerate() {
            all.read(doc, ix, block, false);
        }
        all
    }

    /// Reads `block`, in the top-level block `ix`.
    fn read(&mut self, doc: &Document, ix: usize, block: &Block, folded: bool) {
        self.lines += 1;
        let written = |at: &Range<usize>| doc.source.get(at.clone()).unwrap_or_default();
        match block {
            Block::Heading(_, inlines) | Block::Paragraph(inlines) => {
                self.inlines(doc, ix, inlines, folded)
            }
            Block::Table(rows) => {
                for row in rows {
                    self.lines += 1;
                    for cell in row {
                        self.inlines(doc, ix, cell, folded);
                    }
                }
            }
            Block::List { items, .. } => {
                for block in items.iter().flat_map(|item| &item.blocks) {
                    self.read(doc, ix, block, folded);
                }
            }
            Block::Quote(blocks) | Block::Alert(_, blocks) | Block::Footnote { blocks, .. } => {
                for block in blocks {
                    self.read(doc, ix, block, folded);
                }
            }
            Block::Details {
                summary, blocks, ..
            } => {
                self.inlines(doc, ix, summary, folded);
                for block in blocks {
                    self.read(doc, ix, block, true);
                }
            }
            Block::Code { text, at, .. } => self.thing(ix, at, text, folded),
            Block::Broken { source, at, .. } | Block::Diagram(source, at) => {
                self.thing(ix, at, source, folded)
            }
            Block::Picture(picture) => {
                if let Some(at) = &picture.at {
                    self.thing(ix, at, written(at), folded);
                }
            }
            Block::Image { url, alt, file, at } => {
                self.thing(ix, at, image_name(url, alt, file.as_ref()), folded)
            }
            Block::Embed(embed) => self.thing(ix, &embed.at, &embed.name(), folded),
            Block::FrontMatter(pairs) => {
                let lines: Vec<String> = pairs
                    .iter()
                    .map(|(key, value)| match key.is_empty() {
                        true => value.clone(),
                        false => format!("{key}: {value}"),
                    })
                    .collect();
                self.thing(ix, &doc.spans[ix], &lines.join("\n"), folded);
            }
            Block::Rule => {}
        }
    }

    /// Reads a text as it is laid out: its line breaks kept, those of its source only spaces.
    fn inlines(&mut self, doc: &Document, ix: usize, inlines: &[Inline], folded: bool) {
        let (mut text, mut bits) = (String::new(), Vec::new());
        for inline in inlines {
            let start = text.len();
            let mut thing = |source: Option<Range<usize>>, name: &str| {
                let source = source.filter(|_| !name.is_empty());
                let whole = source.map(|source| Origin::whole(source, name.len()));
                for bit in whole.iter().flat_map(|origin| origin.bits(0..name.len())) {
                    bits.push(bit.moved(start));
                    text.push_str(name);
                }
            };
            match inline {
                Inline::Text(piece, marks) => {
                    let found = marks.origin.bits(0..piece.len());
                    let known = bits.len();
                    bits.extend(found.map(|bit| bit.moved(start)));
                    // What Rature says by itself is written nowhere.
                    if bits.len() == known {
                        continue;
                    }
                    match piece == "\n" {
                        true => text.push('\n'),
                        false => text.push_str(&piece.replace('\n', " ")),
                    }
                }
                Inline::Image {
                    url,
                    alt,
                    file,
                    marks,
                } => thing(marks.origin.range(1), image_name(url, alt, file.as_ref())),
                Inline::Math(picture) => {
                    let source = picture.at.clone();
                    let name = source.clone().and_then(|at| doc.source.get(at));
                    thing(source, name.unwrap_or_default());
                }
            }
        }
        self.leaf(ix, &text, bits, folded);
    }

    /// Reads what is written at `at`, taken whole, and reads as `words`.
    fn thing(&mut self, ix: usize, at: &Range<usize>, words: &str, folded: bool) {
        let origin = Origin::whole(at.clone(), words.len());
        self.leaf(ix, words, origin.bits(0..words.len()).collect(), folded);
    }

    /// Adds a text after the others; nothing when it is written nowhere.
    fn leaf(&mut self, block: usize, text: &str, bits: Vec<Bit>, folded: bool) {
        if bits.is_empty() {
            return;
        }
        if let Some(last) = self.leaves.last() {
            self.text.push_str(if last.line == self.lines {
                "\t"
            } else if last.block == block {
                "\n"
            } else {
                "\n\n"
            });
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.bits
            .extend(bits.into_iter().map(|bit| bit.moved(start)));
        self.leaves.push(Leaf {
            block,
            line: self.lines,
            folded,
            text: start..self.text.len(),
        });
    }

    /// Where `spot` is in the page as it reads.
    pub fn place(&self, spot: &Spot) -> Option<Range<usize>> {
        match spot {
            Spot::Before(at) => {
                let ix = self.bits.partition_point(|bit| bit.source.end <= *at);
                let bit = self.bits.get(ix)?;
                let place = match bit.kind {
                    Kind::Exact => bit.text.start + at.saturating_sub(bit.source.start),
                    Kind::Sign | Kind::Thing => bit.text.start,
                };
                Some(place..place)
            }
            Spot::After(at) => {
                let ix = self.bits.partition_point(|bit| bit.source.start < *at);
                let bit = &self.bits[ix.checked_sub(1)?];
                let place = match bit.kind {
                    Kind::Exact => (bit.text.start + at - bit.source.start).min(bit.text.end),
                    Kind::Sign | Kind::Thing => bit.text.end,
                };
                Some(place..place)
            }
            Spot::Thing(source) => {
                let first = self
                    .bits
                    .partition_point(|bit| bit.source.end <= source.start);
                let last = self
                    .bits
                    .partition_point(|bit| bit.source.start < source.end);
                let bits = self.bits.get(first..last)?;
                Some(bits.first()?.text.start..bits.last()?.text.end)
            }
        }
    }

    /// `range` of the text without what it holds of the lines' ends around it, what is taken
    /// whole there whole; and where it is written.
    fn taken(&self, range: &Range<usize>) -> Option<(Range<usize>, Range<usize>)> {
        if range.is_empty() {
            return None;
        }
        let first = self.bits.partition_point(|bit| bit.text.end <= range.start);
        let last = self.bits.partition_point(|bit| bit.text.start < range.end);
        let bits = self.bits.get(first..last)?;
        let (first, last) = (bits.first()?, bits.last()?);
        let within = |bit: &Bit| match bit.kind {
            Kind::Exact => bit.text.start.max(range.start)..bit.text.end.min(range.end),
            Kind::Sign | Kind::Thing => bit.text.clone(),
        };
        let (start, end) = (within(first), within(last));
        let source = first.source_of(&start).start..last.source_of(&end).end;
        Some((start.start..end.end, source))
    }

    /// What `selection` takes; none when it takes nothing.
    pub fn passage(&self, selection: &Selection) -> Option<Passage> {
        let (text, source) = self.taken(&selection.range())?;
        Some(Passage {
            source,
            words: self.text[text].to_string(),
        })
    }

    /// The words `selection` takes of the top-level block `block`; none when it takes none.
    pub fn part(&self, selection: &Selection, block: usize) -> Option<&str> {
        let first = self.leaves.partition_point(|leaf| leaf.block < block);
        let last = self.leaves.partition_point(|leaf| leaf.block <= block);
        let leaves = self.leaves.get(first..last).filter(|all| !all.is_empty())?;
        let own = self.text_of(first..first + leaves.len());
        let range = selection.range();
        let (text, _) = self.taken(&(range.start.max(own.start)..range.end.min(own.end)))?;
        Some(&self.text[text])
    }

    /// The first word that ends after `place`: what a selection by the keys starts on.
    pub fn word_at(&self, place: usize) -> Option<Range<usize>> {
        let leaves = self.leaves[self.leaf_from(place)?..].iter();
        let mut words = leaves.flat_map(|leaf| self.words(leaf));
        words.find(|word| word.end > place)
    }

    /// The word at `place`, what a double click selects: the one it is in or right after, else the
    /// first of its text. What is taken whole is one.
    pub fn word_on(&self, place: &Range<usize>) -> Option<Range<usize>> {
        if !place.is_empty() {
            return Some(place.clone());
        }
        let words = self.words(self.leaf_on(place.start)?);
        let started = words.partition_point(|word| word.start <= place.start);
        words.get(started.saturating_sub(1)).cloned()
    }

    /// All of the text `place` is in, what a triple click selects: a paragraph, an item's, a cell's.
    pub fn text_on(&self, place: &Range<usize>) -> Option<Range<usize>> {
        Some(self.leaf_on(place.start)?.text.clone())
    }

    /// The text `place` is in, its end included.
    fn leaf_on(&self, place: usize) -> Option<&Leaf> {
        let ix = self.leaves.partition_point(|leaf| leaf.text.end < place);
        self.leaves.get(ix)
    }

    /// What the page reads of what is written at `source`; none when it reads nothing of it, as of a
    /// link's address.
    pub fn within(&self, source: &Range<usize>) -> Option<Selection> {
        let first = self
            .bits
            .partition_point(|bit| bit.source.end <= source.start);
        let last = self
            .bits
            .partition_point(|bit| bit.source.start < source.end);
        let bits = self.bits.get(first..last)?;
        let (first, last) = (bits.first()?, bits.last()?);
        let start = match first.kind {
            Kind::Exact => first.text.start + source.start.saturating_sub(first.source.start),
            Kind::Sign | Kind::Thing => first.text.start,
        };
        let end = match last.kind {
            Kind::Exact => last.text.end - last.source.end.saturating_sub(source.end),
            Kind::Sign | Kind::Thing => last.text.end,
        };
        (start < end).then(|| Selection::between(start..start, end..end))
    }

    /// Where the character at `place` is written, or the end of the one before it.
    pub fn written_at(&self, place: usize) -> Option<usize> {
        let next = self.text.get(place..)?.chars().next();
        let next = next.and_then(|c| self.taken(&(place..place + c.len_utf8())));
        if let Some((_, source)) = next {
            return Some(source.start);
        }
        let last = self.text[..place].chars().next_back()?;
        let (_, source) = self.taken(&(place - last.len_utf8()..place))?;
        Some(source.end)
    }

    /// `selection`, made in the page `was`, in this one, read since: `carry` says where what was
    /// written somewhere is written now. None when its words are not all there any more.
    pub fn carried(
        &self,
        was: &Self,
        selection: &Selection,
        carry: impl Fn(&Range<usize>) -> Option<Range<usize>>,
    ) -> Option<Selection> {
        let (text, now) = self.same(was, &selection.range(), &carry)?;
        let moved = |place: &Range<usize>| {
            let to = |at: usize| at.clamp(text.start, text.end) - text.start + now.start;
            to(place.start)..to(place.end)
        };
        Some(Selection::between(
            moved(&selection.anchor),
            moved(&selection.head),
        ))
    }

    /// [`Self::carried`], of the place a selection is being made from.
    pub fn carried_place(
        &self,
        was: &Self,
        place: &Range<usize>,
        carry: impl Fn(&Range<usize>) -> Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        if !place.is_empty() {
            return Some(self.same(was, place, &carry)?.1);
        }
        let at = place.start;
        if let Some(c) = was.text.get(at..)?.chars().next()
            && let Some((_, now)) = self.same(was, &(at..at + c.len_utf8()), &carry)
        {
            return Some(now.start..now.start);
        }
        let c = was.text[..at].chars().next_back()?;
        let (_, now) = self.same(was, &(at - c.len_utf8()..at), &carry)?;
        Some(now.end..now.end)
    }

    /// What `range` takes of the page `was`, and where the same words are in this one.
    fn same(
        &self,
        was: &Self,
        range: &Range<usize>,
        carry: &impl Fn(&Range<usize>) -> Option<Range<usize>>,
    ) -> Option<(Range<usize>, Range<usize>)> {
        let (text, source) = was.taken(range)?;
        let start = self.place(&Spot::Before(carry(&source)?.start))?.start;
        let now = start..start + text.len();
        let same = self.text.get(now.clone())? == &was.text[text.clone()];
        same.then_some((text, now))
    }

    /// `from` moved, or its head alone when it `extends`; none when there is nothing further.
    pub fn step(&self, from: &Selection, step: Step, extends: bool) -> Option<Selection> {
        if !extends {
            let range = from.range();
            return Some(Selection::of(match step {
                Step::NextWord => self.word_after(range.end)?,
                Step::PreviousWord => self.word_before(range.start)?,
                Step::NextBlock => self.line_after(self.leaf_to(range.end)?)?,
                Step::PreviousBlock => self.line_before(self.leaf_from(range.start)?)?,
            }));
        }
        let Selection { anchor, head } = from;
        let end_of = |line: Range<usize>| line.end..line.end;
        let start_of = |line: Range<usize>| line.start..line.start;
        let head = match step {
            Step::NextWord => self.word_after(head.end)?,
            Step::PreviousWord => self.word_before(head.start)?,
            // Back towards where it was started, no further.
            Step::NextBlock if head.start < anchor.start => {
                let next = self.line_after(self.leaf_from(head.start)?)?;
                match next.start < anchor.start {
                    true => start_of(next),
                    false => anchor.clone(),
                }
            }
            Step::PreviousBlock if head.end > anchor.end => {
                let before = self.line_before(self.leaf_to(head.end)?);
                match before.filter(|line| line.end > anchor.end) {
                    Some(line) => end_of(line),
                    None => anchor.clone(),
                }
            }
            // To the edge of its own block first.
            Step::NextBlock => {
                let leaf = self.leaf_to(head.end)?;
                let own = self.text_of(self.line(leaf));
                match head.end < own.end {
                    true => end_of(own),
                    false => end_of(self.line_after(leaf)?),
                }
            }
            Step::PreviousBlock => {
                let leaf = self.leaf_from(head.start)?;
                let own = self.text_of(self.line(leaf));
                match head.start > own.start {
                    true => start_of(own),
                    false => start_of(self.line_before(leaf)?),
                }
            }
        };
        Some(Selection::between(anchor.clone(), head))
    }

    /// Where `selection` goes to.
    pub fn head(&self, selection: &Selection) -> Option<Head> {
        let head = &selection.head;
        let at = head.start;
        // A place at the end of a text is after its last character.
        let ends = self
            .leaf_to(at)
            .is_some_and(|leaf| at <= self.leaves[leaf].text.end);
        let long = |c: Option<char>| c.map_or(0, char::len_utf8);
        let range = match (head.is_empty(), ends) {
            (false, _) => head.clone(),
            (true, true) => at - long(self.text[..at].chars().next_back())..at,
            (true, false) => at..at + long(self.text[at..].chars().next()),
        };
        let (text, source) = self.taken(&range)?;
        let leaf = &self.leaves[self.leaf_from(text.start)?];
        Some(Head {
            block: leaf.block,
            folded: leaf.folded,
            source: source.start,
        })
    }

    /// The first text that ends after `place`.
    fn leaf_from(&self, place: usize) -> Option<usize> {
        let ix = self.leaves.partition_point(|leaf| leaf.text.end <= place);
        (ix < self.leaves.len()).then_some(ix)
    }

    /// The last text that starts before `place`.
    fn leaf_to(&self, place: usize) -> Option<usize> {
        self.leaves
            .partition_point(|leaf| leaf.text.start < place)
            .checked_sub(1)
    }

    /// The texts on the line of the text `leaf`: itself, or its row's cells.
    fn line(&self, leaf: usize) -> Range<usize> {
        let line = self.leaves[leaf].line;
        let first = self.leaves.partition_point(|leaf| leaf.line < line);
        first..self.leaves.partition_point(|leaf| leaf.line <= line)
    }

    fn text_of(&self, leaves: Range<usize>) -> Range<usize> {
        self.leaves[leaves.start].text.start..self.leaves[leaves.end - 1].text.end
    }

    fn line_after(&self, leaf: usize) -> Option<Range<usize>> {
        let next = self.line(leaf).end;
        (next < self.leaves.len()).then(|| self.text_of(self.line(next)))
    }

    fn line_before(&self, leaf: usize) -> Option<Range<usize>> {
        let last = self.line(leaf).start.checked_sub(1)?;
        Some(self.text_of(self.line(last)))
    }

    /// The first word that starts at `place` or after it.
    fn word_after(&self, place: usize) -> Option<Range<usize>> {
        let leaves = self.leaves[self.leaf_from(place)?..].iter();
        let mut words = leaves.flat_map(|leaf| self.words(leaf));
        words.find(|word| word.start >= place)
    }

    /// The last word that ends at `place` or before it.
    fn word_before(&self, place: usize) -> Option<Range<usize>> {
        let last = self.leaf_to(place)?;
        let leaves = self.leaves[..=last].iter().rev();
        let mut words = leaves.flat_map(|leaf| self.words(leaf).into_iter().rev());
        words.find(|word| word.end <= place)
    }

    /// The words of a text, what is taken whole one of them.
    fn words(&self, leaf: &Leaf) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut from = leaf.text.start;
        let first = self.bits.partition_point(|bit| bit.text.end <= from);
        let bits = self.bits[first..].iter();
        let bits = bits.take_while(|bit| bit.text.start < leaf.text.end);
        for thing in bits.filter(|bit| bit.kind == Kind::Thing) {
            self.words_in(from..thing.text.start, &mut out);
            out.push(thing.text.clone());
            from = thing.text.end;
        }
        self.words_in(from..leaf.text.end, &mut out);
        out
    }

    /// The words of `range`: what stands between spaces, without the punctuation around it,
    /// unless it is nothing else.
    fn words_in(&self, range: Range<usize>, out: &mut Vec<Range<usize>>) {
        let text = &self.text[range.clone()];
        let mut at = range.start;
        for piece in text.split_inclusive(char::is_whitespace) {
            let word = piece.trim_end();
            let mark = |c: char| c.is_ascii_punctuation();
            let bare = word.trim_start_matches(mark);
            let (skipped, bare) = match bare.is_empty() {
                true => (0, word),
                false => (word.len() - bare.len(), bare.trim_end_matches(mark)),
            };
            if !bare.is_empty() {
                out.push(at + skipped..at + skipped + bare.len());
            }
            at += piece.len();
        }
    }
}

/// How much must be the same, what is looked for and around it, for it to be found among several
/// changes.
const ALIKE: usize = 24;

/// Where what is written at `range` of the text `was` is in `now`, the same text changed: moved by
/// what changed before it; else, among several changes, where it is written with the most of what was
/// around it. None when it changed itself, or is not known from another alike.
pub fn carried(was: &str, now: &str, range: &Range<usize>) -> Option<Range<usize>> {
    let (old, new) = (was.as_bytes(), now.as_bytes());
    let most = old.len().min(new.len());
    let head = alike(old.iter().zip(new), most);
    if range.end <= head {
        return Some(range.clone());
    }
    let tail = alike(old.iter().rev().zip(new.iter().rev()), most - head);
    if range.start >= old.len() - tail {
        let moved = |at: usize| at + new.len() - old.len();
        return Some(moved(range.start)..moved(range.end));
    }
    let written = was.get(range.clone()).filter(|text| !text.is_empty())?;
    let around = |at: usize| {
        let before = old[..range.start].iter().rev().zip(new[..at].iter().rev());
        let end = at + written.len();
        let after = old[range.end..].iter().zip(&new[end..]);
        alike(before, ALIKE) + alike(after, ALIKE)
    };
    let found = now.match_indices(written).map(|(at, _)| (around(at), at));
    let (around, at) =
        found.max_by_key(|(around, at)| (*around, Reverse(at.abs_diff(range.start))))?;
    (around + written.len() >= ALIKE).then(|| at..at + written.len())
}

/// How many of the first `most` pairs are of the same byte.
fn alike<'a>(pairs: impl Iterator<Item = (&'a u8, &'a u8)>, most: usize) -> usize {
    pairs.take(most).take_while(|(a, b)| a == b).count()
}

/// What an image reads as: its alt text, else its address as the page writes it.
fn image_name<'a>(url: &'a str, alt: &'a str, file: Option<&'a ImageFile>) -> &'a str {
    match alt.is_empty() {
        true => ImageFile::named(file, url),
        false => alt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::parse;

    fn page(source: &str) -> Passages {
        Passages::of(&parse(source, "#c0caf5", None))
    }

    /// What is written in `source` where the page reads `words`, once.
    fn written<'a>(source: &'a str, words: &str) -> &'a str {
        let page = page(source);
        let mut found = page.text.match_indices(words);
        let at = found
            .next()
            .unwrap_or_else(|| panic!("no {words:?} in {:?}", page.text))
            .0;
        assert!(found.next().is_none(), "{words:?} twice in {source:?}");
        let selection = Selection::of(at..at + words.len());
        let passage = page.passage(&selection).expect("a passage");
        assert_eq!(passage.words, words, "in {source:?}");
        &source[passage.source]
    }

    fn all_written(cases: &[(&str, &str, &str)]) {
        for (source, words, expected) in cases {
            assert_eq!(written(source, words), *expected, "{words:?} of {source:?}");
        }
    }

    #[test]
    fn words_are_found_inside_their_marks() {
        all_written(&[
            ("Sow **beans** now", "beans", "beans"),
            ("Sow **beans** now", "ean", "ean"),
            ("Sow **beans** now", "Sow beans now", "Sow **beans** now"),
            ("Sow **beans** now", "beans now", "beans** now"),
            ("Sow ***~~all~~*** now", "all", "all"),
            ("## The *late* beds", "late beds", "late* beds"),
            ("See [the plan](plan.md).", "the plan", "the plan"),
            ("See [the plan](plan.md).", "See the", "See [the"),
            ("See [the plan][p].\n\n[p]: plan.md", "plan", "plan"),
            ("See <https://example.org/a>.", "example", "example"),
            ("See https://example.org/a now", "org/a now", "org/a now"),
            ("Run `sow --all` now", "sow --all", "sow --all"),
            ("Run ``a`b`` now", "a`b", "a`b"),
            ("Run `` `a` `` now", "`a`", "`a`"),
        ]);
    }

    #[test]
    fn entities_and_escaped_characters_are_written_longer_than_they_read() {
        all_written(&[
            ("Salt &amp; pepper", "&", "&amp;"),
            ("Salt &amp; pepper", "Salt & pep", "Salt &amp; pep"),
            ("Salt &amp;amp; pepper", "&amp;", "&amp;amp;"),
            ("A caf&eacute; noir", "café", "caf&eacute;"),
            ("Up &#x1F331; it goes", "🌱 it", "&#x1F331; it"),
            ("Up &#127793; it goes", "🌱", "&#127793;"),
            ("Not &one; here", "&one; here", "&one; here"),
            ("5 \\* 3", "*", "\\*"),
            ("5 \\* 3 \\\\ 2", "3 \\ 2", "3 \\\\ 2"),
            ("It costs $5 and $6", "$5 and $6", "$5 and $6"),
        ]);
    }

    #[test]
    fn accents_and_emoji_are_whole_characters() {
        all_written(&[
            ("Été à Évry", "à Évry", "à Évry"),
            ("Caf**é** noir", "Café", "Caf**é"),
            ("Cafe\u{301} noir", "e\u{301} n", "e\u{301} n"),
            ("A 🌱 grows 👩‍🌾 here", "🌱 grows 👩‍🌾", "🌱 grows 👩‍🌾"),
        ]);
    }

    #[test]
    fn lines_are_read_without_what_holds_them() {
        all_written(&[
            ("one\ntwo", "one two", "one\ntwo"),
            ("one\r\ntwo three", "two", "two"),
            ("one  \ntwo", "one\ntwo", "one  \ntwo"),
            ("one\\\ntwo", "one\ntwo", "one\\\ntwo"),
            ("> one\\\n> two", "two", "two"),
            ("one<br>\ntwo", "two", "two"),
            ("> one\n> two **six**", "one two six", "one\n> two **six"),
            ("> - one\n>   two", "two", "two"),
            ("- one\n  two\n- six", "one two\nsix", "one\n  two\n- six"),
            ("- [x] done\n- [ ] not yet", "done", "done"),
            (
                "A[^n].\n\n[^n]: Far,\n    off.",
                "Far, off",
                "Far,\n    off",
            ),
        ]);
    }

    #[test]
    fn an_alert_leaves_its_marker_out() {
        all_written(&[
            ("> [!NOTE]\n> Sow **now**.", "Sow now", "Sow **now"),
            ("> [!TIP]\n> One\n> two.", "One two", "One\n> two"),
        ]);
    }

    #[test]
    fn cells_are_read_row_by_row() {
        let table = "| a | b |\n|---|---|\n| **c** | `d\\|e` |";
        assert_eq!(page(table).text, "a\tb\nc\td|e");
        all_written(&[
            (table, "c", "c"),
            (table, "d|e", "d\\|e"),
            (table, "b\nc", "b |\n|---|---|\n| **c"),
        ]);
    }

    #[test]
    fn a_wikilink_is_its_text() {
        let source = "See [[beds|the beds]], [[plan]] and [[plan#Sow]].";
        all_written(&[
            (source, "the beds", "the beds"),
            (source, "See the", "See [[beds|the"),
            (source, "and", "and"),
            // Not written as it reads: whole.
            (source, "plan > Sow", "[[plan#Sow]]"),
        ]);
    }

    #[test]
    fn html_is_read_where_it_is_written() {
        let section = "<details>\n<summary>The plan &amp; more</summary>\nfirst\n\n\
                       Water **daily**.\n\n</details>";
        all_written(&[
            ("Press <kbd>Esc</kbd> now", "Esc now", "Esc</kbd> now"),
            (section, "plan & more", "plan &amp; more"),
            (section, "first", "first"),
            (section, "daily", "daily"),
            ("<div>x</div>", "<div>x</div>", "<div>x</div>"),
        ]);
        // Read without the marks of the quote it is in: whole, where it is written there.
        let quoted = "> <details>\n> <summary>Two\n> words</summary>\n>\n> Text.\n> </details>";
        assert_eq!(
            written(quoted, "Two words"),
            "<details>\n> <summary>Two\n> words</summary>"
        );
        assert_eq!(written(quoted, "Text"), "Text");
    }

    #[test]
    fn what_has_no_words_is_taken_whole() {
        let code = "```rust\nlet a;\nlet b;\n```";
        let indented = code.replace('\n', "\n  ");
        let nested = format!("- one\n\n  {indented}\n");
        let diagram = "```mermaid\ngraph TD\n```";
        let front = "---\na: 1\nb: 2\n---";
        let note = format!("{front}\n\nText");
        // A few of its characters are enough.
        for (source, words, expected) in [
            (code, "let a", code),
            (nested.as_str(), "let b", indented.as_str()),
            ("$$\nx+1\n$$", "x+1", "$$\nx+1\n$$"),
            ("Let $x+1$ be", "x+1", "$x+1$"),
            ("Let $x+1$ be", "Let $", "Let $x+1$"),
            (diagram, "graph", diagram),
            ("![A box](box.svg)", "box", "![A box](box.svg)"),
            ("Its ![A box](box.svg) is", "A", "![A box](box.svg)"),
            ("![[note]]", "note", "![[note]]"),
            (note.as_str(), "b: 2", front),
        ] {
            let page = page(source);
            let at = page.text.find(words).expect("the words");
            let passage = page.passage(&Selection::of(at..at + words.len()));
            let taken = &source[passage.expect("a passage").source];
            assert_eq!(taken, expected, "{words:?} of {source:?}");
        }
    }

    /// The words a double and a triple click select on the first letter of `on`.
    fn clicked(source: &str, on: &str) -> (String, String) {
        let page = page(source);
        let at = page.text.find(on).expect("read");
        let words = |range: Option<Range<usize>>| page.text[range.expect("a text")].to_string();
        (
            words(page.word_on(&(at..at))),
            words(page.text_on(&(at..at))),
        )
    }

    #[test]
    fn a_word_and_its_text_are_found_where_a_click_falls() {
        let source = "# Beds\n\nSow (**beans**), now.\n\n- one item\n- two\n\n| a b | c |\n|---|---|\n| d | e |";
        for (on, word, text) in [
            ("Beds", "Beds", "Beds"),
            ("eans", "beans", "Sow (beans), now."),
            // On the mark or the space after a word, that word; before the first, the first.
            ("), now", "beans", "Sow (beans), now."),
            (" now", "beans", "Sow (beans), now."),
            ("item", "item", "one item"),
            ("b\tc", "b", "a b"),
        ] {
            assert_eq!(clicked(source, on), (word.into(), text.into()), "on {on:?}");
        }
        // At a text's end, still in it.
        let page = page(source);
        assert_eq!(&page.text[page.word_on(&(4..4)).unwrap()], "Beds");
    }

    #[test]
    fn what_is_selected_as_written_is_read_without_its_marks() {
        let source = "See **the** [beds](beds.md) `now`.\n\n```\nlet a;\n```\n";
        let page = page(source);
        let read = |written: &str| {
            let at = source.find(written).expect("written");
            let places = page.within(&(at..at + written.len()))?;
            Some(page.passage(&places)?.words)
        };
        for (written, words) in [
            ("See **the**", Some("See the")),
            ("e** [be", Some("e be")),
            ("[beds](beds.md) `now`", Some("beds now")),
            ("](beds.md) ", Some(" ")),
            ("beds.md", None),
            ("**", None),
            // Taken whole.
            ("let", Some("let a;")),
        ] {
            assert_eq!(read(written).as_deref(), words, "{written:?}");
        }
        assert_eq!(page.within(&(5..5)), None);
    }

    #[test]
    fn a_selection_follows_its_words_while_they_are_there() {
        let was = "# Beds\n\nSow **beans** early now.\n\nWater the beans daily.\n\nThe end.\n";
        let follow = |now: &str, words: &str, nth: usize| {
            let (old, new) = (page(was), page(now));
            let at = old.text.match_indices(words).nth(nth).unwrap().0;
            let selection = Selection::between(at..at, at + words.len()..at + words.len());
            let carry = |range: &Range<usize>| carried(was, now, range);
            let places = new.carried(&old, &selection, carry)?;
            let passage = new.passage(&places)?;
            assert_eq!(passage.words, words);
            let anchor = new.carried_place(&old, &(at..at), carry);
            assert_eq!(anchor, Some(places.range().start..places.range().start));
            Some(passage.source.start)
        };
        // The same place, whatever comes after it.
        assert_eq!(
            follow(&was.replace("daily", "twice"), "beans early", 0),
            Some(14)
        );
        // Moved by what comes before.
        let above = was.replace("# Beds\n", "# Beds\n\nNew.\n");
        assert_eq!(follow(&above, "beans early", 0), Some(20));
        // Between two changes, the one of the two that had the same around it.
        let both = above.replace("The end", "An end");
        let second = both.rfind("beans");
        assert_eq!(follow(&both, "beans", 1), second);
        // Its own words changed, or gone with their paragraph.
        assert_eq!(
            follow(&both.replace("early", "late"), "beans early", 0),
            None
        );
        let gone = both.replace("Water the beans daily.\n\n", "");
        assert_eq!(follow(&gone, "the beans", 0), None);
    }

    #[test]
    fn a_selection_over_blocks_is_one_range_of_the_source() {
        let source = "# Beds\n\nSow **beans**.\n\n- one\n- two\n\nEnd.";
        let words = "Beds\n\nSow beans.\n\none\ntwo";
        let expected = "Beds\n\nSow **beans**.\n\n- one\n- two";
        assert_eq!(written(source, words), expected);
    }

    #[test]
    fn the_same_place_is_found_from_the_source_and_from_the_text() {
        let source = "Sow **beans** &amp; peas";
        let page = page(source);
        let place = |spot| page.place(&spot).expect("a place");
        let beans = source.find("beans").unwrap();
        assert_eq!(place(Spot::Before(beans)), 4..4);
        assert_eq!(place(Spot::Before(beans + 2)), 6..6);
        assert_eq!(place(Spot::After(beans + 5)), 9..9);
        let amp = source.find("&amp;").unwrap();
        assert_eq!(place(Spot::Before(amp)), 10..10);
        assert_eq!(place(Spot::After(amp + 5)), 11..11);
        assert_eq!(place(Spot::After(source.len())), 16..16);
        // From the start of a word to its end, its marks are left out on both sides.
        let selection = Selection::between(4..4, 9..9);
        let passage = page.passage(&selection).expect("a passage");
        assert_eq!(&source[passage.source], "beans");
        assert_eq!(page.passage(&Selection::of(4..4)), None, "nothing");
    }

    #[test]
    fn a_text_cut_or_joined_keeps_its_places() {
        let source = "one &amp; two";
        let whole = Origin::read(source, 0..source.len(), "one & two", Written::Text);
        let cut = whole.skip(4);
        assert_eq!(cut.before(0, 5), Some(Spot::Before(4)));
        assert_eq!(cut.before(2, 5), Some(Spot::Before(10)));
        assert_eq!(cut.after(5), Some(Spot::After(13)));
        assert_eq!(cut.after(1), Some(Spot::After(9)));
        let joined = Origin::joined([(&cut, 2), (&whole, 3)]);
        assert_eq!(joined.before(2, 5), Some(Spot::Before(0)));
        // What is drawn of a range of the source.
        let drawn = |written: Range<usize>| -> Vec<(usize, usize)> {
            let ranges = whole.within(9, &written).into_iter();
            ranges.map(|range| (range.start, range.end)).collect()
        };
        assert_eq!(drawn(0..9), [(0, 5)]);
        assert_eq!(drawn(11..13), [(7, 9)]);
        assert_eq!(whole.find(9, 11), Some(7));
    }

    /// The words the keys select, `steps` from the first word: `+` before one extends.
    fn stepped(source: &str, steps: &str) -> Vec<String> {
        let page = page(source);
        let mut selection = Selection::of(page.word_at(0).expect("a word"));
        let mut out = Vec::new();
        for step in steps.split_whitespace() {
            let (extends, step) = match step.strip_prefix('+') {
                Some(step) => (true, step),
                None => (false, step),
            };
            let step = match step {
                "j" => Step::NextBlock,
                "k" => Step::PreviousBlock,
                "l" => Step::NextWord,
                _ => Step::PreviousWord,
            };
            if let Some(next) = page.step(&selection, step, extends) {
                selection = next;
            }
            out.push(page.passage(&selection).expect("a passage").words);
        }
        out
    }

    const GARDEN: &str = "# The beds\n\nSow (early), then water.\n\n- one\n- two\n\n\
                          | a | b |\n|---|---|\n| c | d |\n";

    #[test]
    fn keys_go_by_word_and_by_block() {
        assert_eq!(
            stepped(GARDEN, "l l l h h h h"),
            ["beds", "Sow", "early", "Sow", "beds", "The", "The"]
        );
        assert_eq!(
            stepped(GARDEN, "j j j j j j k"),
            [
                "Sow (early), then water.",
                "one",
                "two",
                "a\tb",
                "c\td",
                "c\td",
                "a\tb"
            ]
        );
        assert_eq!(
            stepped("A `b c` ![d e](f.svg) g", "l l l l"),
            ["b", "c", "d e", "g"]
        );
    }

    #[test]
    fn shift_extends_and_comes_back() {
        assert_eq!(
            stepped(GARDEN, "l +l +l +h +h +h"),
            [
                "beds",
                "beds\n\nSow",
                "beds\n\nSow (early",
                "beds\n\nSow",
                "beds",
                "The beds"
            ]
        );
        assert_eq!(
            stepped(GARDEN, "+j +j +j +k +k"),
            [
                "The beds",
                "The beds\n\nSow (early), then water.",
                "The beds\n\nSow (early), then water.\n\none",
                "The beds\n\nSow (early), then water.",
                "The beds",
            ]
        );
        // From inside a block, up to its edge first, then back down to where it started.
        assert_eq!(
            stepped(GARDEN, "j l h +k +k +j +j"),
            [
                "Sow (early), then water.",
                "one",
                "water",
                "Sow (early), then water",
                "The beds\n\nSow (early), then water",
                "Sow (early), then water",
                "water",
            ]
        );
    }

    #[test]
    fn a_selection_says_the_part_each_block_has_of_it() {
        let page = page(GARDEN);
        let start = page.text.find("water").unwrap();
        let end = page.text.find("two").unwrap() + 3;
        let selection = Selection::of(start..end);
        let parts: Vec<Option<&str>> = (0..5).map(|ix| page.part(&selection, ix)).collect();
        assert_eq!(parts, [None, Some("water."), Some("one\ntwo"), None, None]);
    }

    #[test]
    fn a_selection_says_where_it_goes_to() {
        let source = "One.\n\n<details>\n<summary>Two</summary>\n\nThree.\n\n</details>";
        let page = page(source);
        let head = |place: Range<usize>| page.head(&Selection::of(place)).expect("a head");
        let (two, three) = (
            page.text.find("Two").unwrap(),
            page.text.find("Three").unwrap(),
        );
        let at = |word: &str| source.find(word).unwrap();
        assert_eq!(head(4..4).source, 3, "after the last character");
        let summary = head(two..two);
        assert_eq!((summary.block, summary.folded), (1, false));
        assert_eq!(summary.source, at("Two"));
        let inside = head(three..three + 5);
        assert_eq!((inside.block, inside.folded), (1, true));
        assert_eq!(inside.source, at("Three"));
    }
}
