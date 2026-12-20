//! The cards a search of the board finds, free of GPUI: a text card by its text, a file card by
//! its path as the canvas writes it, a group by its label, a link card by its address; whatever
//! their case, as the note's search finds its blocks. The board keeps a [`Find`], worked out
//! again when the query or the file changes, never per frame.
// Stubs until the board uses them.
#![cfg_attr(not(test), allow(dead_code))]

use std::cmp::Ordering;

use crate::canvas_view::Card;

/// Before or after in the board's order.
pub fn board_order(_a: &Card, _b: &Card) -> Ordering {
    Ordering::Equal
}

/// The cards of `cards` holding `query`, by their place in it, in the board's order.
pub fn matches(_cards: &[Card], _query: &str) -> Vec<usize> {
    Vec::new()
}

/// The match after `at` (or before it), among `count`, round the end.
pub fn step(_at: Option<usize>, _count: usize, _forward: bool) -> Option<usize> {
    None
}

/// The search of a board: what it looks for, the cards found, the one the camera went to.
#[derive(Default)]
pub struct Find {}

impl Find {
    /// Looks for `query` among `cards`.
    pub fn set(&mut self, _query: &str, _cards: &[Card]) {}

    /// The file read again: its cards found again.
    pub fn refresh(&mut self, _cards: &[Card]) {}

    /// What is looked for, lowercased; none when nothing is.
    pub fn query(&self) -> Option<&str> {
        None
    }

    /// How many cards are found.
    pub fn count(&self) -> usize {
        0
    }

    /// Enter: the first match (or the last).
    pub fn first(&mut self, _forward: bool) -> Option<usize> {
        None
    }

    /// `n` (or `Shift-N`): the next match (or the one before).
    pub fn step(&mut self, _forward: bool) -> Option<usize> {
        None
    }

    /// Whether `card` is found, and whether it is the match the camera went to.
    pub fn marks(&self, _card: &Card) -> Option<bool> {
        None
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
