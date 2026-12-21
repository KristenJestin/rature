//! The cards a search of the board finds, free of GPUI: a text card by its text, a file card by
//! its path as the canvas writes it, a group by its label, a link card by its address; whatever
//! their case, as the note's search finds its blocks. The board keeps a [`Find`], worked out
//! again when the query or the file changes, never per frame.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::rc::Rc;

use crate::canvas_view::{Area, Card, CardKind};

/// Whether `card` holds `query`, lowercased: a text card in the text it shows, block by block as
/// a note is searched, its Markdown's marks left out; a file card in its path as the canvas
/// writes it, which is what the card shows, so that its name and its folder both find it; a
/// group in its label; a link card in its address. A node of a type the board does not know
/// holds nothing.
pub fn holds(card: &Card, query: &str) -> bool {
    match &card.kind {
        CardKind::Text(doc) => doc.texts.iter().any(|text| text.contains(query)),
        CardKind::File(_) | CardKind::Group | CardKind::Link => {
            card.title.to_lowercase().contains(query)
        }
        CardKind::Other => false,
    }
}

/// Before or after in the board's order: as the board is read, by the top left corners, top to
/// bottom, then left to right; two cards at one place in the canvas's order. The canvas's own
/// order is when the cards were made, which `n` would jump around the board by.
pub fn board_order(a: &Card, b: &Card) -> Ordering {
    a.area
        .y
        .total_cmp(&b.area.y)
        .then(a.area.x.total_cmp(&b.area.x))
        .then(a.index.cmp(&b.index))
}

/// The cards of `cards` holding `query`, whatever its case, by their place in it, in the board's
/// order; none for an empty query.
pub fn matches(cards: &[Card], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<usize> = (0..cards.len())
        .filter(|&i| holds(&cards[i], &query))
        .collect();
    found.sort_by(|&a, &b| board_order(&cards[a], &cards[b]));
    found
}

/// The match after `at` (or before it), among `count`, round the end; from none, the first (or
/// the last). None without a match.
pub fn step(at: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (at.map(|at| at.min(last)), forward) {
        (None, true) => 0,
        (None, false) => last,
        (Some(at), true) => (at + 1) % count,
        (Some(at), false) => (at + last) % count,
    })
}

/// The search of a board: what it looks for, the cards found, the one the camera went to.
#[derive(Default)]
pub struct Find {
    /// What is looked for, lowercased; empty when nothing is.
    query: String,
    /// The cards found, in the board's order.
    found: Vec<Found>,
    /// The same, by their node's index: what the board marks them by.
    marked: HashSet<usize>,
    /// Where they are on the canvas: what the minimap marks.
    areas: Rc<Vec<Area>>,
    /// The match the camera went to last, by its place in `found`.
    at: Option<usize>,
}

/// A card found.
struct Found {
    /// Its place in the file's cards.
    place: usize,
    /// Its node's index.
    node: usize,
    /// Its node's id: what it is found by again once the file is read again, its index moving
    /// when a node before it goes.
    id: String,
}

impl Find {
    /// Looks for `query` among `cards`, whatever its case; `n` then starts from the first match.
    pub fn set(&mut self, query: &str, cards: &[Card]) {
        self.query = query.to_lowercase();
        self.at = None;
        self.find(cards);
    }

    /// The file read again, its `cards` searched again: `n` goes on from the card the camera
    /// went to, while it is still found.
    pub fn refresh(&mut self, cards: &[Card]) {
        let before = std::mem::take(&mut self.found);
        let id = self
            .at
            .and_then(|at| before.get(at))
            .map(|found| found.id.as_str())
            .filter(|id| !id.is_empty());
        self.find(cards);
        self.at = id.and_then(|id| self.found.iter().position(|found| found.id == id));
    }

    fn find(&mut self, cards: &[Card]) {
        self.found = matches(cards, &self.query)
            .into_iter()
            .map(|place| Found {
                place,
                node: cards[place].index,
                id: cards[place].id.clone(),
            })
            .collect();
        self.marked = self.found.iter().map(|found| found.node).collect();
        self.areas = Rc::new(
            self.found
                .iter()
                .map(|found| cards[found.place].area)
                .collect(),
        );
    }

    /// What is looked for, lowercased; none when nothing is.
    pub fn query(&self) -> Option<&str> {
        (!self.query.is_empty()).then_some(self.query.as_str())
    }

    /// How many cards are found.
    pub fn count(&self) -> usize {
        self.found.len()
    }

    /// Where the cards found are on the canvas.
    pub fn areas(&self) -> Rc<Vec<Area>> {
        Rc::clone(&self.areas)
    }

    /// Enter: the first match (or the last), by its card's place in the file's cards.
    pub fn first(&mut self, forward: bool) -> Option<usize> {
        self.go(step(None, self.found.len(), forward))
    }

    /// `n` (or `Shift-N`): the match after the one the camera went to (or before it), round the
    /// end, by its card's place in the file's cards.
    pub fn step(&mut self, forward: bool) -> Option<usize> {
        self.go(step(self.at, self.found.len(), forward))
    }

    fn go(&mut self, at: Option<usize>) -> Option<usize> {
        let place = self.found.get(at?)?.place;
        self.at = at;
        Some(place)
    }

    /// Whether `card` is found, and whether it is the match the camera went to.
    pub fn marks(&self, card: &Card) -> Option<bool> {
        let current = self.at.and_then(|at| self.found.get(at));
        self.marked
            .contains(&card.index)
            .then(|| current.is_some_and(|found| found.node == card.index))
    }
}

#[cfg(test)]
mod tests {
    use super::{Find, matches, step};
    use crate::canvas_view::CanvasFile;

    fn read(text: &str) -> CanvasFile {
        CanvasFile::read(text, "#000000", None).unwrap()
    }

    fn ids(file: &CanvasFile, found: &[usize]) -> Vec<String> {
        found.iter().map(|&i| file.cards[i].id.clone()).collect()
    }

    const HARBOUR: &str = r##"{"nodes":[
        {"id":"far","type":"text","text":"Nothing to see","x":0,"y":900,"width":200,"height":100},
        {"id":"text","type":"text","text":"The **Harbour** at dawn","x":400,"y":0,"width":200,"height":100},
        {"id":"file","type":"file","file":"notes/harbour-plan.md","x":0,"y":300,"width":200,"height":100},
        {"id":"group","type":"group","label":"Harbour","x":-100,"y":-100,"width":800,"height":600},
        {"id":"link","type":"link","url":"https://example.org/harbour","x":0,"y":0,"width":200,"height":100},
        {"id":"plain","type":"text","text":"Boats and nets","x":0,"y":600,"width":200,"height":100}
    ],"edges":[]}"##;

    /// A text card by its text, a file card by its path, a group by its label, a link card by its
    /// address, whatever the case; in the board's order, top to bottom then left to right.
    #[test]
    fn the_search_finds_texts_file_names_and_group_labels_in_board_order() {
        let file = read(HARBOUR);
        let found = matches(&file.cards, "harbour");
        assert_eq!(ids(&file, &found), ["group", "link", "text", "file"]);
        assert_eq!(
            ids(&file, &matches(&file.cards, "HarBour")),
            ids(&file, &found)
        );
        // The text as it is read, its marks left out, as in a note.
        assert_eq!(ids(&file, &matches(&file.cards, "harbour at")), ["text"]);
        assert!(matches(&file.cards, "**harbour").is_empty());
        // A file card by its name, or its folder: the path the card shows.
        assert_eq!(ids(&file, &matches(&file.cards, "plan.md")), ["file"]);
        assert_eq!(ids(&file, &matches(&file.cards, "notes/")), ["file"]);
        assert_eq!(ids(&file, &matches(&file.cards, "nets")), ["plain"]);
        assert!(matches(&file.cards, "").is_empty());
        assert!(matches(&file.cards, "lighthouse").is_empty());
    }

    /// The board's order: by the top left corners, top to bottom, then left to right; two cards
    /// at one place in the canvas's order. Not the canvas's own order, which is when the cards
    /// were made, nor the board's, which puts the groups first.
    #[test]
    fn the_board_order_reads_the_board_top_to_bottom_then_left_to_right() {
        let file = read(
            r##"{"nodes":[
            {"id":"right","type":"text","text":"x","x":100,"y":0,"width":50,"height":50},
            {"id":"lower","type":"text","text":"x","x":-20,"y":50,"width":50,"height":50},
            {"id":"left","type":"text","text":"x","x":0,"y":0,"width":50,"height":50},
            {"id":"twin-a","type":"text","text":"x","x":300,"y":50,"width":50,"height":50},
            {"id":"twin-b","type":"text","text":"x","x":300,"y":50,"width":50,"height":50},
            {"id":"group","type":"group","label":"x","x":0,"y":20,"width":500,"height":500},
            {"id":"top","type":"text","text":"x","x":900,"y":-10,"width":50,"height":50}
        ],"edges":[]}"##,
        );
        assert_eq!(
            ids(&file, &matches(&file.cards, "x")),
            ["top", "left", "right", "group", "lower", "twin-a", "twin-b"]
        );
    }

    /// `n` and `Shift-N` go round the matches, from the first or the last.
    #[test]
    fn n_and_shift_n_wrap_around_the_matches() {
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(Some(0), 3, true), Some(1));
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(step(Some(1), 3, false), Some(0));
        assert_eq!(step(Some(0), 1, true), Some(0));
        assert_eq!(step(None, 0, true), None);
        assert_eq!(step(Some(2), 0, false), None);

        let file = read(HARBOUR);
        let id = |at: Option<usize>| at.map(|i| file.cards[i].id.clone());
        let mut find = Find::default();
        find.set("Harbour", &file.cards);
        assert_eq!(find.query(), Some("harbour"));
        assert_eq!(find.count(), 4);
        // Enter: the first; `n` from there, round the end; `Shift-N` back round it.
        assert_eq!(id(find.first(true)).as_deref(), Some("group"));
        let forward: Vec<_> = (0..4).filter_map(|_| id(find.step(true))).collect();
        assert_eq!(forward, ["link", "text", "file", "group"]);
        assert_eq!(id(find.step(false)).as_deref(), Some("file"));
        // `Shift-N` before any move: the last.
        find.set("harbour", &file.cards);
        assert_eq!(id(find.step(false)).as_deref(), Some("file"));
        // Shift-Enter: the last.
        assert_eq!(id(find.first(false)).as_deref(), Some("file"));
        // Nothing found: nowhere to go.
        find.set("lighthouse", &file.cards);
        assert_eq!(find.count(), 0);
        assert_eq!(find.first(true), None);
        assert_eq!(find.step(true), None);
        find.set("", &file.cards);
        assert_eq!(find.query(), None);
    }

    /// The board marks the cards found, and the one the camera went to.
    #[test]
    fn the_cards_found_are_marked_and_the_current_one_stands_out() {
        let file = read(HARBOUR);
        let card = |id: &str| file.cards.iter().find(|card| card.id == id).unwrap();
        let mut find = Find::default();
        find.set("harbour", &file.cards);
        assert_eq!(find.marks(card("link")), Some(false));
        assert_eq!(find.marks(card("plain")), None);
        find.first(true);
        find.step(true);
        assert_eq!(find.marks(card("link")), Some(true));
        assert_eq!(find.marks(card("group")), Some(false));
        find.set("", &file.cards);
        assert_eq!(find.marks(card("link")), None);
    }

    /// The canvas read again: found again, `n` going on from the card the camera went to.
    #[test]
    fn a_canvas_read_again_is_searched_again_from_the_same_card() {
        let file = read(HARBOUR);
        let mut find = Find::default();
        find.set("harbour", &file.cards);
        find.first(true);
        find.step(true);
        // A card added above the others, another matching card deleted.
        let again = read(
            &HARBOUR
                .replace(
                    r#"{"id":"plain""#,
                    r#"{"id":"new","type":"text","text":"harbour","x":0,"y":-500,"width":200,"height":100},
                    {"id":"plain""#,
                )
                .replace("notes/harbour-plan.md", "notes/plan.md"),
        );
        find.refresh(&again.cards);
        assert_eq!(find.count(), 4);
        let id = |at: Option<usize>| at.map(|i| again.cards[i].id.clone());
        assert_eq!(id(find.step(true)).as_deref(), Some("text"));
        assert_eq!(id(find.step(true)).as_deref(), Some("new"));
    }
}
