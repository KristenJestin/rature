//! A passage of a Markdown note, and how it is found again once the note changed, free of GPUI:
//! what a comment is on (`comments`). It is known by the words read, not by how they are written,
//! so that a mark added or a line broken elsewhere changes nothing; and it keeps enough of its own
//! to be found with nothing else: its words, the words around them, where they were, and how much
//! any other place of the note looked like it.
//!
//! A passage is never put on another one by guess: where two places are as likely, where what is
//! left may be what looked like it from the start, or where its two sides now touch, it has no
//! place. Its words back in the note, it has one again.
//!
//! The words read are those of the Markdown: a wikilink is read as it is written, and an HTML tag
//! inside a line not at all.

use std::collections::HashMap;
use std::ops::Range;

use markdown::mdast::Node;
use serde::{Deserialize, Serialize};

use crate::document;

/// How many words are kept on each side of a passage.
const AROUND: usize = 24;
/// How much likelier than any other a place must be, out of 1000: about three of the words around.
const LIKELIER: usize = 25;
/// How many places that hold some of a passage's words are looked at closely, the likeliest.
const LOOKED_AT: usize = 32;
/// How far ahead, in characters, a character read is looked for in what is written.
const AHEAD: usize = 64;
/// The words that tell a text on its own, wherever it is: as many at least, of so many bytes.
const TELLING: (usize, usize) = (4, 16);
/// How many words, the same as they were on one side of a passage up to the note's end, tell that
/// nothing changed there.
const UNCHANGED: usize = 8;
/// A word the note does not hold.
const UNKNOWN: u32 = u32::MAX;

/// A passage as it was when it was commented, and what finds it again ([`Reading::find`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passage {
    /// Its words, as they were read.
    pub words: String,
    /// What was read just before them, and just after.
    before: String,
    after: String,
    /// How many words the note had above it, and below.
    pub above: usize,
    below: usize,
    /// What all the words above it were known by, and all those below: the same ones, and the
    /// passage is where it was, whatever changed on its other side.
    head: u64,
    tail: u64,
    /// How many other places held the very same words, and how much the likeliest was like this
    /// one, out of 1000.
    twins: usize,
    twin: usize,
    /// How much the likeliest of the places that held some of its words was like this one.
    rival: usize,
}

/// A note as it is read: its words, and where each is written.
pub struct Reading {
    /// The text read, its blocks apart.
    text: String,
    runs: Vec<Run>,
    words: Vec<Word>,
    /// Each word once, by its number.
    ids: HashMap<Box<str>, u32>,
    /// By a word's number, whether it is made of letters or digits.
    lettered: Vec<bool>,
    /// What the words before each one are known by, then all of them; and those from each one on.
    above: Vec<u64>,
    below: Vec<u64>,
}

/// A part of the text read, and where it is written: byte for byte when both are as long, else as
/// one (an entity).
#[derive(Debug)]
struct Run {
    read: Range<usize>,
    source: Range<usize>,
}

struct Word {
    id: u32,
    /// Where it is in the text read.
    at: Range<usize>,
}

/// A passage in the numbers of a note's words.
struct Sought {
    before: Vec<u32>,
    words: Vec<u32>,
    after: Vec<u32>,
    /// How many of its words are made of letters or digits.
    lettered: usize,
    /// The bytes left out of its first word and of its last: it may start or end inside one.
    cut: (usize, usize),
}

/// A place of the note that may be the passage's.
#[derive(Clone, Debug)]
struct Spot {
    /// Its words, by their places among the note's.
    words: Range<usize>,
    /// How many of the passage's words it holds, and how many of those have letters or digits.
    kept: usize,
    lettered: usize,
    /// How much what is around it is what was around the passage, out of 1000.
    around: usize,
    /// How much it is like the passage, its words and what is around them, out of 1000.
    like: usize,
}

impl Run {
    fn is_exact(&self) -> bool {
        self.read.len() == self.source.len()
    }
}

/// The words of `text`: letters and digits together, any other sign alone, and each letter of the
/// scripts that put no space between words.
fn cut(text: &str) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    let mut open = false;
    for (at, c) in text.char_indices() {
        let end = at + c.len_utf8();
        let joins = c.is_alphanumeric() && !stands_alone(c);
        if open && joins {
            if let Some(word) = words.last_mut() {
                word.end = end;
            }
        } else if !c.is_whitespace() {
            words.push(at..end);
        }
        open = joins;
    }
    words
}

/// Whether `c` is a letter of a script written without spaces (Chinese, Japanese).
fn stands_alone(c: char) -> bool {
    matches!(
        c,
        '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}'
    )
}

fn is_lettered(word: &str) -> bool {
    word.starts_with(char::is_alphanumeric)
}

/// What a row of words is known by, `word` added to it (FNV-1a): the same from one build to the
/// next.
fn mixed(known: u64, word: &str) -> u64 {
    word.bytes().chain([0xff]).fold(known, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

const NOTHING: u64 = 0xcbf2_9ce4_8422_2325;

/// The words of `words` that come first and last in `within`, the second excluded.
fn overlapping(words: &[Range<usize>], within: &Range<usize>) -> Range<usize> {
    let first = words.partition_point(|word| word.end <= within.start);
    let last = words.partition_point(|word| word.start < within.end);
    first..last
}

/// `text`, each run of its blank space being one space, and where each byte left of it was.
fn flat(text: &str) -> (String, Vec<usize>) {
    let (mut flat, mut from) = (String::new(), Vec::new());
    for (at, c) in text.char_indices() {
        if !c.is_whitespace() {
            flat.push(c);
            from.extend(at..at + c.len_utf8());
        } else if !flat.ends_with(' ') {
            flat.push(' ');
            from.push(at);
        }
    }
    (flat, from)
}

/// Where `quote`, flat and with no blank space around it, is in `text`, whatever the blank space
/// between its words.
fn occurrences(text: &str, quote: &str) -> Vec<Range<usize>> {
    let (flat, from) = flat(text);
    flat.match_indices(quote)
        .map(|(at, _)| from[at]..from[at + quote.len() - 1] + 1)
        .collect()
}

/// How many words `a`, 64 at most, and `b` have in common in the same order (Hyyrö's way, a bit
/// for each word of `a`).
fn common(a: &[u32], b: &[u32]) -> usize {
    let mut left = u64::MAX;
    for word in b {
        let mut same = 0u64;
        for (ix, other) in a.iter().take(64).enumerate() {
            same |= u64::from(other == word) << ix;
        }
        let both = left & same;
        left = left.wrapping_add(both) | (left - both);
    }
    let unused = 64 - a.len().min(64);
    let used = u64::MAX.checked_shr(unused as u32).unwrap_or(0);
    (!left & used).count_ones() as usize
}

/// The length of the entity (`&amp;`, `&#38;`) `rest` starts with.
fn entity(rest: &str) -> Option<usize> {
    let name = rest.strip_prefix('&')?;
    let end = name.bytes().take(33).position(|byte| byte == b';')?;
    let named = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'#';
    (end > 0 && name[..end].bytes().all(named)).then_some(end + 2)
}

/// Adds `value` to `text`, what is written at `written` of `source` being read so, and to `runs`
/// where each part of it is written: past the marks, the escapes and the starts of lines that are
/// not read.
fn follow(
    source: &str,
    written: Range<usize>,
    value: &str,
    text: &mut String,
    runs: &mut Vec<Run>,
) {
    if source.get(written.clone()).is_none() {
        return;
    }
    let mut at = written.start;
    for (ix, c) in value.char_indices() {
        let rest = &source[at..written.end];
        let amp = c == '&' && rest.starts_with("&amp;") && !value[ix..].starts_with("&amp;");
        let place = if rest.starts_with(c) && !amp {
            at..at + c.len_utf8()
        } else if let Some(length) = entity(rest) {
            at..at + length
        } else {
            let mut ahead = rest.char_indices().take(AHEAD);
            match ahead.find(|(_, other)| *other == c) {
                Some((past, _)) => at + past..at + past + c.len_utf8(),
                // Read, but not as it is written: at the place it would be.
                None => at..at,
            }
        };
        at = place.end;
        let read = text.len()..text.len() + c.len_utf8();
        text.push(c);
        if let Some(run) = runs.last_mut()
            && run.is_exact()
            && read.len() == place.len()
            && run.read.end == read.start
            && run.source.end == place.start
        {
            run.read.end = read.end;
            run.source.end = place.end;
        } else {
            runs.push(Run {
                read,
                source: place,
            });
        }
    }
}

/// Where what `node`, written at `written`, reads as starts: past the line that opens a block of
/// code, a formula or a front matter.
fn opened(source: &str, written: Range<usize>, value: &str) -> Range<usize> {
    let Some(block) = source.get(written.clone()) else {
        return written;
    };
    let fence = ["```", "~~~", "$$", "---", "+++"];
    let line = block.split_inclusive('\n').next().unwrap_or_default();
    let opens = fence.iter().any(|fence| line.starts_with(*fence)) && !value.starts_with(line);
    if opens {
        written.start + line.len()..written.end
    } else {
        written
    }
}

/// The text read of `source`, and where each part of it is written.
fn read(source: &str) -> (String, Vec<Run>) {
    enum Step<'a> {
        Node(&'a Node),
        Apart,
    }
    let tree = document::tree(source);
    let (mut text, mut runs) = (String::new(), Vec::new());
    let mut left = vec![Step::Node(&tree.root)];
    while let Some(step) = left.pop() {
        let node = match step {
            Step::Node(node) => node,
            Step::Apart => {
                text.push('\n');
                continue;
            }
        };
        let (value, block) = match node {
            Node::Text(text) => (text.value.as_str(), false),
            Node::InlineCode(code) => (code.value.as_str(), false),
            Node::InlineMath(math) => (math.value.as_str(), false),
            Node::Image(image) => (image.alt.as_str(), false),
            Node::ImageReference(image) => (image.alt.as_str(), false),
            Node::Html(html) => (html.value.as_str(), false),
            Node::Code(code) => (code.value.as_str(), true),
            Node::Math(math) => (math.value.as_str(), true),
            Node::Yaml(yaml) => (yaml.value.as_str(), true),
            Node::Toml(toml) => (toml.value.as_str(), true),
            Node::Break(_) => ("\n", false),
            _ => ("", false),
        };
        if let Some(position) = node.position()
            && !value.is_empty()
        {
            let mut written = position.start.offset..position.end.offset;
            if block {
                written = opened(source, written, value);
            }
            follow(source, written, value, &mut text, &mut runs);
        }
        let blocks = matches!(
            node,
            Node::Root(_)
                | Node::List(_)
                | Node::ListItem(_)
                | Node::Blockquote(_)
                | Node::Table(_)
                | Node::TableRow(_)
                | Node::FootnoteDefinition(_)
        );
        for child in node.children().into_iter().flatten().rev() {
            match child {
                // A tag inside a line is not read, but a line it breaks is.
                Node::Html(html) if !blocks => {
                    if html.value.starts_with("<br") {
                        left.push(Step::Apart);
                    }
                }
                _ => {
                    if blocks {
                        left.push(Step::Apart);
                    }
                    left.push(Step::Node(child));
                }
            }
        }
    }
    (text, runs)
}

impl Sought {
    /// `passage` in the numbers of `note`'s words; none when it holds no word.
    fn new(note: &Reading, passage: &Passage) -> Option<Self> {
        let text = [
            passage.before.as_str(),
            passage.words.as_str(),
            passage.after.as_str(),
        ]
        .concat();
        let within = passage.before.len()..passage.before.len() + passage.words.len();
        let words = cut(&text);
        let own = overlapping(&words, &within);
        let (Some(first), Some(last)) = (words.get(own.start), words[..own.end].last()) else {
            return None;
        };
        if own.is_empty() {
            return None;
        }
        let numbers = |words: &[Range<usize>]| -> Vec<u32> {
            words
                .iter()
                .map(|word| note.ids.get(&text[word.clone()]).copied())
                .map(|id| id.unwrap_or(UNKNOWN))
                .collect()
        };
        let lettered = |word: &&Range<usize>| is_lettered(&text[(*word).clone()]);
        Some(Self {
            before: numbers(&words[own.start.saturating_sub(AROUND)..own.start]),
            after: numbers(&words[own.end..words.len().min(own.end + AROUND)]),
            lettered: words[own.clone()].iter().filter(lettered).count(),
            cut: (
                within.start.saturating_sub(first.start),
                last.end.saturating_sub(within.end),
            ),
            words: numbers(&words[own]),
        })
    }
}

impl Reading {
    /// Reads `source`, a Markdown note. It is parsed whole: call it off the main thread, and find
    /// every passage of the note in the same one.
    pub fn of(source: &str) -> Self {
        let (text, runs) = read(source);
        let mut ids: HashMap<Box<str>, u32> = HashMap::new();
        let mut lettered = Vec::new();
        let mut words = Vec::new();
        for at in cut(&text) {
            let word = &text[at.clone()];
            let id = match ids.get(word) {
                Some(id) => *id,
                None => {
                    let id = lettered.len() as u32;
                    ids.insert(word.into(), id);
                    lettered.push(is_lettered(word));
                    id
                }
            };
            words.push(Word { id, at });
        }
        let mut above = vec![NOTHING; words.len() + 1];
        let mut below = above.clone();
        for (ix, word) in words.iter().enumerate() {
            above[ix + 1] = mixed(above[ix], &text[word.at.clone()]);
        }
        for (ix, word) in words.iter().enumerate().rev() {
            below[ix] = mixed(below[ix + 1], &text[word.at.clone()]);
        }
        Self {
            text,
            runs,
            words,
            ids,
            lettered,
            above,
            below,
        }
    }

    /// The passage written at `written` of the source, a range between two of its characters: the
    /// words read there, their marks or not. None when nothing is read there.
    pub fn passage(&self, written: Range<usize>) -> Option<Passage> {
        let read = self.read_at(&written)?;
        let shown = &self.text[read.clone()];
        let start = read.end - shown.trim_start().len();
        let end = start + shown.trim().len();
        let first = self.words.partition_point(|word| word.at.end <= start);
        let last = self.words.partition_point(|word| word.at.start < end);
        if start >= end || first >= last {
            return None;
        }
        let own = first..last;
        let from = self.words[first.saturating_sub(AROUND)].at.start;
        let to = self.words[(last + AROUND).min(self.words.len()) - 1].at.end;
        let mut passage = Passage {
            words: self.text[start..end].to_string(),
            before: self.text[from..start].to_string(),
            after: self.text[end..to].to_string(),
            above: first,
            below: self.words.len() - last,
            head: self.above[first],
            tail: self.below[last],
            twins: 0,
            twin: 0,
            rival: 0,
        };
        // What looks like it already: what it must never be taken for.
        let sought = Sought::new(self, &passage)?;
        let likeliest = |spots: &[Spot]| spots.iter().map(|spot| spot.like).max().unwrap_or(0);
        let twins: Vec<Spot> = self
            .same_words(&sought)
            .into_iter()
            .filter(|spot| spot.words.start != first)
            .collect();
        passage.twins = twins.len();
        passage.twin = likeliest(&twins);
        passage.rival = likeliest(&self.some_words(&sought, std::slice::from_ref(&own)));
        Some(passage)
    }

    /// Each place where `quote` is, as it is written in `source`, the note read here: its words as
    /// they are read, or as they are written with their marks, whatever the blank space between
    /// them. Inside longer words only when it is nowhere on its own.
    pub fn places(&self, source: &str, quote: &str) -> Vec<Range<usize>> {
        let (quote, _) = flat(quote.trim());
        if quote.is_empty() {
            return Vec::new();
        }
        let mut places = occurrences(&self.text, &quote);
        for written in occurrences(source, &quote) {
            let Some(read) = self.read_at(&written) else {
                continue;
            };
            let shown = &self.text[read.clone()];
            let start = read.end - shown.trim_start().len();
            let read = start..start + shown.trim().len();
            if read.is_empty() {
                continue;
            }
            // A part of an entity is not what the entity reads as.
            let whole = self.written(read.clone());
            if written.start <= whole.start && whole.end <= written.end {
                places.push(read);
            }
        }
        places.sort_unstable_by_key(|read| (read.start, read.end));
        places.dedup();
        let joins = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() && !stands_alone(c));
        let cuts_a_word = |at: usize| {
            let (before, after) = self.text.split_at(at);
            joins(before.chars().next_back()) && joins(after.chars().next())
        };
        let on_its_own = |read: &Range<usize>| !cuts_a_word(read.start) && !cuts_a_word(read.end);
        if places.iter().any(on_its_own) {
            places.retain(on_its_own);
        }
        places.into_iter().map(|read| self.written(read)).collect()
    }

    /// Where `passage` is now, as it is written in the source. None when it is no more there, or
    /// when it cannot be told from another.
    pub fn find(&self, passage: &Passage) -> Option<Range<usize>> {
        let sought = Sought::new(self, passage)?;
        let same = self.same_words(&sought);
        // How like the passage a place must be, not to be one of those that had its words already.
        // One of them gone, it may be the passage: it is then nearer to it than to them.
        let floor = match passage.twins {
            0 => 0,
            twins if same.len() > twins => passage.twin + LIKELIER,
            _ => (1000 + passage.twin) / 2 + LIKELIER,
        };
        let found = match self.unmoved(passage, &same) {
            Some(spot) => Some(spot),
            None => {
                let mut likely: Vec<&Spot> = same
                    .iter()
                    .filter(|spot| spot.like > floor)
                    .filter(|spot| spot.around >= 500 || self.is_told(&sought, spot))
                    .filter(|spot| !self.is_beside(&sought, spot))
                    .collect();
                likely.sort_by_key(|spot| std::cmp::Reverse(spot.like));
                match likely.as_slice() {
                    [] => None,
                    [one] => Some(*one),
                    [one, two, ..] if one.like > two.like + LIKELIER => Some(*one),
                    // Its very words, in two places as likely.
                    _ => return None,
                }
            }
        };
        if let Some(spot) = found {
            let start = self.words[spot.words.start].at.start + sought.cut.0;
            let end = self.words[spot.words.end - 1].at.end - sought.cut.1;
            return Some(self.written(start..end));
        }
        let spot = self.changed(passage, &sought, &same)?;
        let read = self.words[spot.words.start].at.start..self.words[spot.words.end - 1].at.end;
        Some(self.written(read))
    }

    /// The one of `same`, the places of the passage's very words, where nothing changed above it,
    /// or nothing below: no other can be meant, unless one of those that were there is gone. On one
    /// side alone, there must have been something to change.
    fn unmoved<'a>(&self, passage: &Passage, same: &'a [Spot]) -> Option<&'a Spot> {
        let total = self.words.len();
        let by_head = same.iter().find(|spot| {
            spot.words.start == passage.above && self.above[spot.words.start] == passage.head
        });
        let by_tail = same.iter().find(|spot| {
            total - spot.words.end == passage.below && self.below[spot.words.end] == passage.tail
        });
        if let (Some(one), Some(other)) = (by_head, by_tail) {
            return (one.words == other.words).then_some(one);
        }
        by_head
            .filter(|_| passage.above >= UNCHANGED)
            .or(by_tail.filter(|_| passage.below >= UNCHANGED))
            .filter(|_| same.len() > passage.twins)
    }

    /// The place where some words of the passage changed, `same` being those of its very words,
    /// none of them it.
    fn changed(&self, passage: &Passage, sought: &Sought, same: &[Spot]) -> Option<Spot> {
        if sought.lettered < 2 || self.is_closed(sought) {
            return None;
        }
        let others: Vec<Range<usize>> = same.iter().map(|spot| spot.words.clone()).collect();
        let rival = passage.rival.max(passage.twin);
        let mut likely = self.some_words(sought, &others);
        likely.retain(|spot| {
            let told = spot.lettered >= TELLING.0 && spot.kept * 3 >= sought.words.len() * 2;
            spot.lettered * 2 >= sought.lettered
                && spot.like > rival + 2 * LIKELIER
                && (spot.around >= 500 || told)
                && !self.is_beside(sought, spot)
        });
        likely.sort_by_key(|spot| std::cmp::Reverse(spot.like));
        match likely.as_slice() {
            [one] => Some(one.clone()),
            [one, two, ..] if one.like > two.like + LIKELIER => Some(one.clone()),
            _ => None,
        }
    }

    fn ids_in(&self, words: Range<usize>) -> impl DoubleEndedIterator<Item = u32> {
        self.words[words].iter().map(|word| word.id)
    }

    /// The places of the passage's very words.
    fn same_words(&self, sought: &Sought) -> Vec<Spot> {
        let (count, all) = (sought.words.len(), self.words.len());
        if count > all {
            return Vec::new();
        }
        (0..=all - count)
            .filter(|&start| self.words[start].id == sought.words[0])
            .filter(|&start| {
                self.ids_in(start..start + count)
                    .eq(sought.words.iter().copied())
            })
            .map(|start| {
                let around = self.around(sought, start, start + count);
                Spot {
                    words: start..start + count,
                    kept: count,
                    lettered: sought.lettered,
                    around,
                    like: (1000 + around) / 2,
                }
            })
            .collect()
    }

    /// The likeliest places that hold half of the passage's words or more, out of `others`.
    fn some_words(&self, sought: &Sought, others: &[Range<usize>]) -> Vec<Spot> {
        let count = sought.words.len().min(self.words.len());
        if count == 0 || sought.lettered == 0 {
            return Vec::new();
        }
        let mut wanted = Wanted::new(self, sought, true);
        let enough = sought.lettered.div_ceil(2);
        // The best window of each group of overlapping ones: how many words it has, its start.
        let mut windows: Vec<(usize, usize)> = Vec::new();
        for (end, word) in self.words.iter().enumerate() {
            wanted.add(word.id);
            if end + 1 < count {
                continue;
            }
            let start = end + 1 - count;
            let met = others
                .iter()
                .any(|other| start < other.end && other.start <= end);
            if wanted.found >= enough && !met {
                match windows.last_mut() {
                    Some(last) if start < last.1 + count => {
                        if wanted.found > last.0 {
                            *last = (wanted.found, start);
                        }
                    }
                    _ => windows.push((wanted.found, start)),
                }
            }
            wanted.remove(self.words[start].id);
        }
        windows.sort_by_cached_key(|&(found, start)| {
            let around = self.around(sought, start, start + count);
            std::cmp::Reverse(found * 1000 / sought.lettered + around)
        });
        windows.truncate(LOOKED_AT);
        let mut spots: Vec<Spot> = windows
            .into_iter()
            .map(|(_, start)| self.fitted(sought, start..start + count))
            .filter(|spot| {
                let words = &spot.words;
                !others
                    .iter()
                    .any(|other| words.start < other.end && other.start < words.end)
            })
            .collect();
        // Two windows near each other may be brought to the same place, which is one, not two as
        // likely.
        spots.sort_by_key(|spot| (spot.words.start, spot.words.end));
        spots.dedup_by(|one, other| one.words == other.words);
        spots
    }

    /// `window`, which holds some of the passage's words, brought to the passage as it is now:
    /// from what was before it to what was after, when they are still near, else from the first
    /// word it kept to the last.
    fn fitted(&self, sought: &Sought, window: Range<usize>) -> Spot {
        let reach = window.len() / 2 + 4;
        let all = self.words.len();
        let is_before = |at: usize| {
            let count = sought.before.len().min(2);
            let near = &sought.before[sought.before.len() - count..];
            match count {
                0 => at == 0,
                _ => at >= count && self.ids_in(at - count..at).eq(near.iter().copied()),
            }
        };
        let is_after = |at: usize| {
            let count = sought.after.len().min(2);
            let near = &sought.after[..count];
            match count {
                0 => at == all,
                _ => at + count <= all && self.ids_in(at..at + count).eq(near.iter().copied()),
            }
        };
        // The nearest first.
        let nearest = |from: usize, is: &dyn Fn(usize) -> bool| {
            (0..=reach)
                .flat_map(|by| [from.checked_sub(by), from.checked_add(by)])
                .flatten()
                .find(|&at| at <= all && is(at))
        };
        let keeps = |at: &usize| sought.words.contains(&self.words[*at].id);
        let first = window.clone().find(keeps).unwrap_or(window.start);
        let last = window.clone().rev().find(keeps).unwrap_or(first) + 1;
        let start = nearest(window.start, &is_before)
            .filter(|&start| start < last)
            .unwrap_or(first);
        let end = nearest(window.end, &is_after)
            .filter(|&end| end > first && end > start)
            .unwrap_or(last);
        let words = start..end;
        let held = |lettered: bool| {
            let mut wanted = Wanted::new(self, sought, lettered);
            self.ids_in(words.clone()).for_each(|id| wanted.add(id));
            wanted.found
        };
        let (kept, lettered) = (held(false), held(true));
        let around = self.around(sought, start, end);
        Spot {
            kept,
            lettered,
            around,
            // Longer than the passage was, what was added to it counts against it.
            like: (kept * 1000 / words.len().max(sought.words.len()) + around) / 2,
            words,
        }
    }

    /// The numbers of the words before `at`, as many as are kept around a passage, and after it.
    fn sides(&self, at: usize) -> (Vec<u32>, Vec<u32>) {
        (
            self.ids_in(at.saturating_sub(AROUND)..at).collect(),
            self.ids_in(at..(at + AROUND).min(self.words.len()))
                .collect(),
        )
    }

    /// How much what is around the words from `start` to `end` is what was around the passage,
    /// out of 1000.
    fn around(&self, sought: &Sought, start: usize, end: usize) -> usize {
        let total = sought.before.len() + sought.after.len();
        if total == 0 {
            return 1000;
        }
        let before = common(&sought.before, &self.sides(start).0);
        let after = common(&sought.after, &self.sides(end).1);
        (before + after) * 1000 / total
    }

    /// Whether `spot` is a neighbour of the passage rather than the passage: what followed it
    /// starts with the spot, or what came before ends with it.
    fn is_beside(&self, sought: &Sought, spot: &Spot) -> bool {
        let (to_start, from_start) = self.sides(spot.words.start);
        let (to_end, from_end) = self.sides(spot.words.end);
        let nearer = |side: &[u32], with: &[u32], without: &[u32]| {
            let with = common(side, with);
            with >= 3 && with * 2 >= side.len() && with > common(side, without)
        };
        let follows = nearer(&sought.after, &from_start, &from_end);
        follows || nearer(&sought.before, &to_end, &to_start)
    }

    /// Whether what was just before the passage and what was just after now touch: it was taken
    /// out.
    fn is_closed(&self, sought: &Sought) -> bool {
        let before = &sought.before[sought.before.len().saturating_sub(3)..];
        let after = &sought.after[..sought.after.len().min(3)];
        let sides: Vec<u32> = before.iter().chain(after).copied().collect();
        sides.len() >= 4
            && self
                .words
                .windows(sides.len())
                .any(|words| words.iter().map(|word| word.id).eq(sides.iter().copied()))
    }

    /// Whether `spot`, which holds the passage's very words, is told by them, and by those that
    /// still touch them on each side: long enough to be no chance.
    fn is_told(&self, sought: &Sought, spot: &Spot) -> bool {
        let before = self
            .ids_in(0..spot.words.start)
            .rev()
            .zip(sought.before.iter().rev())
            .take_while(|(now, then)| now == *then)
            .count();
        let after = self
            .ids_in(spot.words.end..self.words.len())
            .zip(&sought.after)
            .take_while(|(now, then)| now == *then)
            .count();
        let words = &self.words[spot.words.start - before..spot.words.end + after];
        let lettered = words.iter().filter(|word| self.lettered[word.id as usize]);
        let (count, bytes) = lettered.fold((0, 0), |(count, bytes), word| {
            (count + 1, bytes + word.at.len())
        });
        count >= TELLING.0 && bytes >= TELLING.1
    }

    /// The part of the text read that is written at `written` of the source.
    fn read_at(&self, written: &Range<usize>) -> Option<Range<usize>> {
        let first = self
            .runs
            .partition_point(|run| run.source.end <= written.start);
        let last = self
            .runs
            .partition_point(|run| run.source.start < written.end);
        if first >= last {
            return None;
        }
        let (first, last) = (&self.runs[first], &self.runs[last - 1]);
        let start = match first.is_exact() {
            true => first.read.start + written.start.saturating_sub(first.source.start),
            false => first.read.start,
        };
        let end = match last.is_exact() {
            true => last.read.end - last.source.end.saturating_sub(written.end),
            false => last.read.end,
        };
        // A range that cuts a character takes it whole.
        let start = self.text.floor_char_boundary(start);
        let end = self.text.ceil_char_boundary(end);
        (start < end).then_some(start..end)
    }

    /// Where `read`, a part of the text read that starts and ends in words, is written.
    fn written(&self, read: Range<usize>) -> Range<usize> {
        let run = |at: usize| {
            let ix = self.runs.partition_point(|run| run.read.end <= at);
            &self.runs[ix]
        };
        let (first, last) = (run(read.start), run(read.end - 1));
        let start = match first.is_exact() {
            true => first.source.start + (read.start - first.read.start),
            false => first.source.start,
        };
        let end = match last.is_exact() {
            true => last.source.start + (read.end - last.read.start),
            false => last.source.end,
        };
        start..end.max(start)
    }
}

/// The words of a passage looked for in a part of a note, each as many times as it has it.
struct Wanted {
    /// By a word's number, how many of it are still wanted; below zero, had in excess.
    left: Vec<i32>,
    found: usize,
}

impl Wanted {
    /// The words of `sought`, all of them or those made of letters or digits.
    fn new(note: &Reading, sought: &Sought, lettered: bool) -> Self {
        let mut left = vec![0; note.lettered.len()];
        for &id in &sought.words {
            if id != UNKNOWN && (!lettered || note.lettered[id as usize]) {
                left[id as usize] += 1;
            }
        }
        Self { left, found: 0 }
    }

    fn add(&mut self, id: u32) {
        let left = &mut self.left[id as usize];
        if *left > 0 {
            self.found += 1;
        }
        *left -= 1;
    }

    fn remove(&mut self, id: u32) {
        let left = &mut self.left[id as usize];
        if *left >= 0 {
            self.found -= 1;
        }
        *left += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::time::{Duration, Instant};

    const NOTE: &str = "\
# Rain gauge

The gauge stands behind the shed, away from the trees. It is emptied every morning at eight, before \
the wind rises.

The wind vane turns freely since it was oiled in March. Its readings go to the second column of the \
log.

## Frost

A cover is put on the pipes once the night falls below two degrees.
";

    /// Two items with the same words.
    const WEEK: &str = "\
# Week

- Monday: check the pump and note the level in the log.
- Tuesday: clean the north filter.
- Wednesday: check the pump and note the level in the log.
- Thursday: nothing.
";

    fn at(note: &str, written: Range<usize>) -> Passage {
        Reading::of(note).passage(written).unwrap()
    }

    /// The passage of the first `words` written in `note`.
    fn on(note: &str, words: &str) -> Passage {
        let start = note.find(words).unwrap();
        at(note, start..start + words.len())
    }

    /// What is written in `note` where `passage` is now.
    fn found<'a>(note: &'a str, passage: &Passage) -> Option<&'a str> {
        Reading::of(note).find(passage).map(|at| &note[at])
    }

    /// Where `words` are first in `note`, or last.
    fn place(note: &str, words: &str, first: bool) -> Option<usize> {
        match first {
            true => note.find(words),
            false => note.rfind(words),
        }
    }

    #[test]
    fn a_passage_is_known_by_its_words_as_they_are_read() {
        let note = "The **north gate** and [the *old* pump](pump.md) stay shut.\n\n\
                    Fish &amp; chips cost 5\\* a plate, `a && b` too.\n\n\
                    ```rust\nlet rust = 1;\n```\n\n\
                    | station | rain |\n|---|---|\n| north | 12 mm |\n\n\
                    > A quote\n> on two lines.\n\n- one\n  - two inside\n";
        for (written, read) in [
            ("gate** and [the *old* pump", "gate and the old pump"),
            ("&amp; chips", "& chips"),
            ("cost 5\\*", "cost 5*"),
            ("a && b", "a && b"),
            ("rust = 1", "rust = 1"),
            ("12 mm", "12 mm"),
            ("quote\n> on two", "quote\non two"),
            ("two inside", "two inside"),
            // Inside a word.
            ("ish", "ish"),
        ] {
            let passage = on(note, written);
            assert_eq!(passage.words, read);
            assert_eq!(found(note, &passage), Some(written), "{read}");
        }
        // The marks around it are not read, nor the blank space.
        let passage = on(note, " **north gate** ");
        assert_eq!(passage.words, "north gate");
        assert_eq!(found(note, &passage), Some("north gate"));
        let start = note.find("**").unwrap();
        assert_eq!(Reading::of(note).passage(start..start + 2), None);
        assert_eq!(Reading::of("").passage(0..0), None);
    }

    #[test]
    fn a_quote_is_found_as_it_is_read_or_as_it_is_written() {
        let note = "The **old shed** and [the pump](pump.md) stay\nshut.\n\n\
                    Fish &amp; chips, not raincoats: rain.\n\n\
                    > It leaks\n> at night.\n\nThe pump again.\n";
        let places = |quote: &str| -> Vec<&str> {
            let places = Reading::of(note).places(note, quote);
            places.into_iter().map(|at| &note[at]).collect()
        };
        // Read or written, one place is one place.
        assert_eq!(places("old shed"), ["old shed"]);
        assert_eq!(places("**old shed**"), ["old shed"]);
        assert_eq!(places("The old shed and"), ["The **old shed** and"]);
        assert_eq!(places("The **old shed** and"), ["The **old shed** and"]);
        assert_eq!(places("& chips"), ["&amp; chips"]);
        assert_eq!(places("&amp; chips"), ["&amp; chips"]);
        // Whatever the blank space, over a line and over two blocks.
        assert_eq!(places("  stay   shut. "), ["stay\nshut."]);
        assert_eq!(places("leaks at night"), ["leaks\n> at night"]);
        assert_eq!(places("shut. Fish"), ["shut.\n\nFish"]);
        // Each place, in order.
        assert_eq!(places("pump"), ["pump", "pump"]);
        // Inside a longer word only when it is nowhere else.
        assert_eq!(places("rain"), ["rain"]);
        assert_eq!(places("coat"), ["coat"]);
        // What is not read is not there: a link's address, marks, a part of an entity.
        for nothing in ["pump.md", "**", "amp", "barn", " ", ""] {
            assert!(places(nothing).is_empty(), "{nothing:?}");
        }
    }

    #[test]
    fn a_passage_over_two_blocks_holds_the_words_of_both() {
        let start = NOTE.find("the wind rises").unwrap();
        let end = NOTE.find(" turns freely").unwrap();
        let passage = at(NOTE, start..end);
        assert_eq!(passage.words, "the wind rises.\nThe wind vane");
        assert_eq!(found(NOTE, &passage), Some(&NOTE[start..end]));
    }

    #[test]
    fn a_passage_that_moved_is_followed() {
        let passage = on(NOTE, "emptied every morning");
        // Blocks added above and below.
        let added = format!("A line about the weather.\n\n{NOTE}\nAnd one more, at the end.\n");
        assert_eq!(found(&added, &passage), Some("emptied every morning"));
        let written = Reading::of(&added).find(&passage).unwrap();
        assert_eq!(Some(written.start), added.find("emptied"));
        // Its paragraph put at the end.
        let start = NOTE.find("The gauge").unwrap();
        let end = NOTE.find("The wind vane").unwrap();
        let moved = [&NOTE[..start], &NOTE[end..], "\n", &NOTE[start..end]].concat();
        assert_eq!(found(&moved, &passage), Some("emptied every morning"));
        // Written another way: its marks, its lines.
        let marked = NOTE.replace("emptied every morning", "**emptied** every\nmorning");
        assert_eq!(found(&marked, &passage), Some("emptied** every\nmorning"));
    }

    #[test]
    fn a_passage_with_a_word_changed_is_followed() {
        let passage = on(NOTE, "emptied every morning");
        for now in [
            "emptied each morning",
            "drained every morning",
            "emptied every evening",
            "emptied almost every morning",
        ] {
            let changed = NOTE.replace("emptied every morning", now);
            assert_eq!(found(&changed, &passage), Some(now));
            // And moved down as well.
            let moved = format!("A line about the weather.\n\n{changed}\nAnd one more.\n");
            assert_eq!(found(&moved, &passage), Some(now));
        }
    }

    /// One of its words is also just before it and just after: its place is seen from both sides,
    /// and is one place all the same.
    #[test]
    fn a_passage_whose_words_are_beside_it_too_is_followed() {
        let note = "On the first day of the week they open close open drain fill then open the \
                    valves of the north field before noon.\n";
        let passage = on(note, "close open drain fill");
        let changed = note.replace("close open", "close shut");
        assert_eq!(found(&changed, &passage), Some("close shut drain fill"));
    }

    #[test]
    fn a_passage_taken_out_has_no_place_until_its_words_are_back() {
        let passage = on(NOTE, "emptied every morning");
        let sentence = " It is emptied every morning at eight, before the wind rises.";
        for (whole, left) in [
            ("emptied every morning ", ""),
            (sentence, ""),
            ("emptied every morning", "read twice a day"),
        ] {
            assert!(NOTE.contains(whole), "{whole}");
            let gone = NOTE.replace(whole, left);
            assert_eq!(found(&gone, &passage), None, "{left:?} for {whole:?}");
        }
        assert_eq!(found("", &passage), None);
        assert_eq!(found("Another note, about bread.\n", &passage), None);
        assert_eq!(found(NOTE, &passage), Some("emptied every morning"));
        assert_eq!(passage.words, "emptied every morning");
    }

    #[test]
    fn of_two_passages_with_the_same_words_the_right_one_is_found() {
        let words = "check the pump";
        for first in [true, false] {
            let start = place(WEEK, words, first).unwrap();
            let passage = at(WEEK, start..start + words.len());
            let above = format!("Read this first, every week.\n\n{WEEK}");
            let below = format!("{WEEK}- Friday: rest.\n");
            let inside = WEEK.replace("north filter", "south filter");
            for note in [WEEK, &above, &below, &inside] {
                let now = Reading::of(note).find(&passage).map(|at| at.start);
                assert_eq!(now, place(note, words, first), "{note}");
            }
        }
    }

    #[test]
    fn a_passage_is_never_put_on_another_with_the_same_words() {
        // Its item gone, the other one is left.
        let words = "check the pump";
        for (gone, first) in [("Monday", true), ("Wednesday", false)] {
            let start = place(WEEK, words, first).unwrap();
            let passage = at(WEEK, start..start + words.len());
            let left: Vec<&str> = WEEK.lines().filter(|line| !line.contains(gone)).collect();
            let left = left.join("\n");
            assert!(left.contains(words));
            assert_eq!(found(&left, &passage), None, "{gone}");
        }
        // Nothing around tells one from another: only the note left as it was does.
        let list = "- yes\n".repeat(6);
        let passage = at(&list, 8..11);
        assert_eq!(Reading::of(&list).find(&passage), Some(8..11));
        for count in [5, 7] {
            assert_eq!(found(&"- yes\n".repeat(count), &passage), None, "{count}");
        }
    }

    #[test]
    fn a_passage_is_never_put_on_one_that_looks_like_it() {
        let steps = "\
# Steps

- Step one: run the tests on the old server.
- Step two: run the tests on the new server.
- Step three: write the report.

Then go home early and rest well, until the next week begins again.
";
        let passage = on(steps, "run the tests on the old server");
        let gone = steps.replace("- Step one: run the tests on the old server.\n", "");
        assert_eq!(found(&gone, &passage), None);
        let changed = steps.replace("old server", "spare server");
        assert_eq!(
            found(&changed, &passage),
            Some("run the tests on the spare server")
        );
    }

    #[test]
    fn what_is_kept_of_a_passage_is_read_back_whole() {
        let passage = on(NOTE, "emptied every morning");
        let kept = serde_json::to_string(&passage).unwrap();
        let back: Passage = serde_json::from_str(&kept).unwrap();
        assert_eq!(back, passage);
    }

    /// A long note of invented words, always the same: its paragraphs' words, `changed` given the
    /// number of each, and where each paragraph is written.
    fn long(paragraphs: usize, changed: impl Fn(usize) -> bool) -> (String, Vec<Range<usize>>) {
        const PARTS: [&str; 6] = ["ba", "de", "fi", "lo", "mu", "ra"];
        let (mut note, mut places) = (String::new(), Vec::new());
        let mut seed = 7u64;
        for paragraph in 0..paragraphs {
            let start = note.len();
            for ix in 0..20 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let drawn = (seed >> 33) as usize;
                if ix > 0 {
                    note.push(' ');
                }
                if ix == 9 && changed(paragraph) {
                    note.push_str("changed");
                } else {
                    note.push_str(PARTS[drawn % 6]);
                    note.push_str(PARTS[drawn / 6 % 6]);
                    note.push_str(PARTS[drawn / 36 % 6]);
                }
            }
            places.push(start..note.len());
            note.push_str(".\n\n");
        }
        (note, places)
    }

    /// The words of a paragraph of [`long`] a thread is on: the ninth to the twelfth.
    fn commented(note: &str, paragraph: &Range<usize>) -> Range<usize> {
        let text = &note[paragraph.clone()];
        let spaces: Vec<usize> = text.match_indices(' ').map(|(at, _)| at).collect();
        paragraph.start + spaces[7] + 1..paragraph.start + spaces[11]
    }

    /// The time is said, on a passing run too: written straight to the standard error, which the
    /// test harness does not hold back as it does `eprintln!`.
    #[test]
    fn hundreds_of_passages_are_found_in_a_long_note() {
        const PARAGRAPHS: usize = 2000;
        const THREADS: usize = 300;
        let (note, places) = long(PARAGRAPHS, |_| false);
        let paragraph = |thread: usize| thread * 6 + 3;
        let started = Instant::now();
        let reading = Reading::of(&note);
        let passages: Vec<Passage> = (0..THREADS)
            .map(|thread| commented(&note, &places[paragraph(thread)]))
            .map(|written| reading.passage(written).unwrap())
            .collect();
        let made = started.elapsed();
        // A word changed in a passage out of three, and lines added at both ends.
        let changed = |thread: usize| thread.is_multiple_of(3);
        let (now, places) = long(PARAGRAPHS, |ix| {
            ix % 6 == 3 && ix / 6 < THREADS && changed(ix / 6)
        });
        let top = "A line added at the top.\n\n";
        let now = format!("{top}{now}And one at the end.\n");
        let started = Instant::now();
        let reading = Reading::of(&now);
        let read = started.elapsed();
        let found: Vec<Option<Range<usize>>> = passages
            .iter()
            .map(|passage| reading.find(passage))
            .collect();
        let all = started.elapsed();
        let size = now.len() / 1024;
        let _ = writeln!(
            std::io::stderr(),
            "{THREADS} passages, a note of {size} KiB: made in {made:?}; \
             read again in {read:?}, all found in {all:?}, reading included"
        );
        for (thread, found) in found.into_iter().enumerate() {
            let place = &places[paragraph(thread)];
            let place = place.start + top.len()..place.end + top.len();
            assert_eq!(found, Some(commented(&now, &place)), "thread {thread}");
        }
        // Far more than it takes, even unoptimised on a busy machine: a guard, not a measure.
        assert!(all < Duration::from_secs(60), "{all:?}");
    }
}
