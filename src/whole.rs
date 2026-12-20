//! The whole note selected, by `Ctrl-a` in a block being edited: what it holds, and what the
//! keys that follow do with it, free of GPUI. The reader carries out what is decided here.

use crate::list;

/// A key pressed while the whole note is selected, as the block being edited tells it.
#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    /// A key that moves the caret: towards the note's end (`end`), or its start.
    Move {
        end: bool,
    },
    Copy,
    Cut,
    /// Text typed or pasted, or a line break; nothing for Backspace and Delete.
    Replace(String),
    /// Anything else that gives the caret back to the block: a click, an undo.
    Drop,
}

/// What the reader does for a key.
#[derive(Debug, PartialEq)]
pub enum Effect {
    /// The selection ends, a caret at the start of the block `block`, or at its end.
    Leave { block: usize, end: bool },
    /// The note goes to the clipboard, and stays selected.
    Copy(String),
    /// The note is replaced as `replaced` says, `clipboard` going to the clipboard first.
    Replace {
        clipboard: Option<String>,
        replaced: Replaced,
    },
    /// The selection ends, the caret where the block has it.
    Drop,
}

impl Effect {
    pub fn keeps_selection(&self) -> bool {
        matches!(self, Effect::Copy(_))
    }
}

/// The note selected: its Markdown as written, marks and all.
#[derive(Clone, Debug, PartialEq)]
pub struct Whole {
    note: String,
}

impl Whole {
    /// The note `file`, the block being edited put in: `original`, the block as last written,
    /// holds `typed` now. None when the file changed so much around it that it is not found.
    pub fn select(file: &str, original: &str, typed: &str) -> Option<Self> {
        if original == typed {
            return Some(Self {
                note: file.to_string(),
            });
        }
        spliced(file, original, typed).map(|note| Self { note })
    }

    pub fn note(&self) -> &str {
        &self.note
    }

    /// What `key` does, in a note of `blocks` blocks.
    pub fn key(&self, key: &Key, blocks: usize) -> Effect {
        match key {
            Key::Move { end } => Effect::Leave {
                block: if *end { blocks.saturating_sub(1) } else { 0 },
                end: *end,
            },
            Key::Copy => Effect::Copy(self.note.clone()),
            Key::Cut => Effect::Replace {
                clipboard: Some(self.note.clone()),
                replaced: self.replaced(""),
            },
            Key::Replace(text) => Effect::Replace {
                clipboard: None,
                replaced: self.replaced(text),
            },
            Key::Drop => Effect::Drop,
        }
    }

    /// The note replaced by `text`: a file of it, or an empty file for nothing.
    fn replaced(&self, text: &str) -> Replaced {
        Replaced {
            before: self.note.clone(),
            after: if text.is_empty() {
                String::new()
            } else {
                whole_file(text)
            },
        }
    }
}

/// The whole note replaced: what the file held, and what it holds since. One undo writes the
/// first back over the second.
#[derive(Clone, Debug, PartialEq)]
pub struct Replaced {
    before: String,
    after: String,
}

impl Replaced {
    pub fn after(&self) -> &str {
        &self.after
    }

    /// The note as it was, to write over `now`: none once the file changed since the
    /// replacement, which an undo does not write over. A note emptied is still empty with a
    /// line break left in it, as a block written empty leaves one.
    pub fn undo(&self, now: &str) -> Option<String> {
        let same = now == self.after || (self.after.is_empty() && now.trim().is_empty());
        same.then(|| self.before.clone())
    }

    /// What replaced the note is now `after`: the line typed over it was made a list, its own
    /// undos gone with its field, so that one undo still brings the note back.
    pub fn retype(&mut self, after: String) {
        self.after = after;
    }
}

/// How the line typed over the whole note is edited.
#[derive(Debug, PartialEq)]
pub enum Typed {
    Paragraph,
    /// A list's item, the caret at `caret` in its text.
    Item {
        caret: usize,
    },
}

/// How `line`, typed or pasted over the whole note, is edited: as a list's item when it reads
/// as one, else as the paragraph it is. `caret` is where the caret stands in the line: in the
/// item it stays right after what was typed, so that typing goes on there.
pub fn typed(line: &str, caret: usize) -> Typed {
    if !list::is_item(line) {
        return Typed::Paragraph;
    }
    let first = line.lines().next().unwrap_or("");
    Typed::Item {
        caret: caret
            .min(first.len())
            .saturating_sub(list::text_start(first)),
    }
}

/// `now` with the block `original` in it replaced by `text`, when it is found there once. An
/// empty `original` is an empty page: `text` is then the whole file, while it is still empty.
pub fn spliced(now: &str, original: &str, text: &str) -> Option<String> {
    if original.is_empty() {
        return now.trim().is_empty().then(|| whole_file(text));
    }
    (now.matches(original).count() == 1).then(|| now.replacen(original, text, 1))
}

/// A whole file made of `text`, which ends its last line.
fn whole_file(text: &str) -> String {
    if text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A heading, a paragraph and a list of three items.
    const NOTE: &str = "# Groceries\n\nWhat the week needs.\n\n- bread\n- milk\n- eggs\n";
    const LIST: &str = "- bread\n- milk\n- eggs";
    const BLOCKS: usize = 3;

    fn selected() -> Whole {
        Whole::select(NOTE, LIST, LIST).expect("the list is in the note")
    }

    #[test]
    fn ctrl_a_in_a_list_item_selects_the_whole_note_and_copies_it() {
        let copied = selected().key(&Key::Copy, BLOCKS);
        assert_eq!(copied, Effect::Copy(NOTE.to_string()));
        assert!(copied.keeps_selection());
        // What was typed in the second item and not written yet is part of it.
        let typed = "- bread\n- oat milk\n- eggs";
        let whole = Whole::select(NOTE, LIST, typed).unwrap();
        assert_eq!(
            whole.note(),
            "# Groceries\n\nWhat the week needs.\n\n- bread\n- oat milk\n- eggs\n"
        );
    }

    #[test]
    fn cutting_copies_the_note_and_empties_it() {
        let Effect::Replace {
            clipboard,
            replaced,
        } = selected().key(&Key::Cut, BLOCKS)
        else {
            panic!("a cut replaces the note");
        };
        assert_eq!(clipboard.as_deref(), Some(NOTE));
        assert_eq!(replaced.after(), "");
    }

    #[test]
    fn a_letter_typed_replaces_the_note_and_one_undo_brings_it_back() {
        let typed = selected().key(&Key::Replace("x".into()), BLOCKS);
        assert!(!typed.keeps_selection());
        let Effect::Replace {
            clipboard: None,
            replaced,
        } = typed
        else {
            panic!("typing replaces the note: {typed:?}");
        };
        assert_eq!(replaced.after(), "x\n");
        assert_eq!(replaced.undo("x\n").as_deref(), Some(NOTE));
    }

    #[test]
    fn backspace_empties_the_note() {
        let Effect::Replace { replaced, .. } = selected().key(&Key::Replace(String::new()), BLOCKS)
        else {
            panic!("backspace replaces the note");
        };
        assert_eq!(replaced.after(), "");
        assert_eq!(replaced.undo("").as_deref(), Some(NOTE));
    }

    #[test]
    fn an_undo_never_writes_over_a_note_changed_since() {
        let Effect::Replace { replaced, .. } = selected().key(&Key::Replace("x".into()), BLOCKS)
        else {
            panic!("typing replaces the note");
        };
        assert_eq!(replaced.undo("x and more\n"), None);
    }

    #[test]
    fn an_emptied_note_is_brought_back_after_its_line_is_written_empty() {
        let Effect::Replace { replaced, .. } = selected().key(&Key::Cut, BLOCKS) else {
            panic!("a cut replaces the note");
        };
        // A letter typed, written, then undone: the block is written back empty.
        assert_eq!(replaced.undo("\n").as_deref(), Some(NOTE));
        assert_eq!(replaced.undo("a\n"), None);
    }

    #[test]
    fn a_line_made_a_list_still_brings_the_note_back() {
        let Effect::Replace { mut replaced, .. } =
            selected().key(&Key::Replace("-".into()), BLOCKS)
        else {
            panic!("typing replaces the note");
        };
        assert_eq!(replaced.undo("- \n"), None);
        replaced.retype("- \n".into());
        assert_eq!(replaced.undo("- \n").as_deref(), Some(NOTE));
    }

    /// The note once `text` is typed in the item that `line`, a bullet's typed over the note,
    /// is edited as, the caret where `typed` puts it.
    fn typed_in_item(line: &str, caret: usize, text: &str) -> String {
        let Typed::Item { caret: at } = typed(line, caret) else {
            panic!("{line:?} is edited as a list's item");
        };
        let mut item = line
            .strip_prefix("- ")
            .expect("a bullet's line")
            .to_string();
        item.insert_str(at, text);
        whole_file(&format!("- {item}"))
    }

    #[test]
    fn a_line_typed_over_the_note_and_made_a_list_keeps_what_is_typed_then_undoes_it() {
        // Ctrl-a, "-": the note is replaced by a paragraph.
        let Effect::Replace { mut replaced, .. } =
            selected().key(&Key::Replace("-".into()), BLOCKS)
        else {
            panic!("typing replaces the note");
        };
        assert_eq!(typed("-", 1), Typed::Paragraph);
        // " ": an item, edited as one at once, its text empty; written as it is.
        assert_eq!(typed("- ", 2), Typed::Item { caret: 0 });
        replaced.retype("- \n".into());
        // "milk" typed in it: the note is "- milk".
        let note = typed_in_item("- ", 2, "milk");
        assert_eq!(note, "- milk\n");
        // The first Ctrl-z undoes the typing in the item: the note is not brought back over it.
        assert_eq!(replaced.undo(&note), None);
        // The next, with the item as it was made, brings the note back.
        assert_eq!(replaced.undo("- \n").as_deref(), Some(NOTE));
    }

    #[test]
    fn an_item_pasted_over_the_note_keeps_the_caret_after_it() {
        // Ctrl-a, "- milk" pasted: an item at once, the caret after "milk".
        let Effect::Replace { replaced, .. } =
            selected().key(&Key::Replace("- milk".into()), BLOCKS)
        else {
            panic!("a paste replaces the note");
        };
        assert_eq!(replaced.after(), "- milk\n");
        assert_eq!(typed("- milk", 6), Typed::Item { caret: 4 });
        // "shake" typed: "- milkshake", never "- hakemilks".
        assert_eq!(typed_in_item("- milk", 6, "shake"), "- milkshake\n");
        // Typed while it was still a paragraph, then made an item: the caret stays after it.
        assert_eq!(typed("- milks", 7), Typed::Item { caret: 5 });
        assert_eq!(typed("milk", 4), Typed::Paragraph);
        // Typed before the bullet, "- " made it an item: the caret is at the text's start.
        assert_eq!(typed("- milk", 2), Typed::Item { caret: 0 });
        assert_eq!(typed("1. [ ] milk", 11), Typed::Item { caret: 4 });
    }

    #[test]
    fn an_arrow_ends_the_selection_with_a_caret() {
        let left = selected().key(&Key::Move { end: false }, BLOCKS);
        assert_eq!(
            left,
            Effect::Leave {
                block: 0,
                end: false
            }
        );
        assert!(!left.keeps_selection());
        let right = selected().key(&Key::Move { end: true }, BLOCKS);
        assert_eq!(
            right,
            Effect::Leave {
                block: 2,
                end: true
            }
        );
        assert!(!right.keeps_selection());
        assert!(!selected().key(&Key::Drop, BLOCKS).keeps_selection());
    }

    #[test]
    fn a_note_rewritten_around_the_block_is_not_selected() {
        let elsewhere = "# Groceries\n\n- rice\n";
        assert_eq!(Whole::select(elsewhere, LIST, "- bread\n- oat"), None);
        // Nothing typed: the note is the file as it is.
        assert_eq!(
            Whole::select(elsewhere, LIST, LIST).unwrap().note(),
            elsewhere
        );
    }

    #[test]
    fn an_empty_page_is_selected_as_it_is() {
        assert_eq!(Whole::select("", "", "").unwrap().note(), "");
        assert_eq!(Whole::select("", "", "Hello").unwrap().note(), "Hello\n");
    }
}
