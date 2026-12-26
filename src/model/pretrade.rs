//! The pre-trade board: the "Prima del limit" checklist and the anchored notes.
//!
//! Both float over every chart and belong to no market: the same checklist and the same notes
//! are on EUR/USD and on GBP/USD. Where each sits is a fraction of the chart it is drawn on, so
//! it keeps its corner when the window or the grid changes size.

use serde::{Deserialize, Serialize};

/// The checklist's lines: what is checked before a limit order. The trader's own words, so they
/// are kept as written and not translated.
pub const ITEMS: [ChecklistItem; 5] = [
    ChecklistItem {
        title: "Clear directional bias",
        short: "Bias",
    },
    ChecklistItem {
        title: "Protected zone defined and intact",
        short: "Zone",
    },
    ChecklistItem {
        title: "Internal liquidity already taken",
        short: "Liquidity",
    },
    ChecklistItem {
        title: "M15 key level inside H4",
        short: "Key level",
    },
    ChecklistItem {
        title: "Kill zone active",
        short: "Kill zone",
    },
];

/// The checklist's heading.
pub const CHECKLIST_TITLE: &str = "Before the limit";

/// The longest note kept, in characters.
pub const MAX_NOTE_CHARS: usize = 2000;

/// The most notes kept: enough for any chart, few enough to never cover it.
pub const MAX_NOTES: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChecklistItem {
    pub title: &'static str,
    /// What the footer calls it when it is the next one to check.
    pub short: &'static str,
}

/// A place on a chart: the top-left corner of what sits there, as fractions of the chart's width
/// and height.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}

impl Spot {
    /// The spot brought back onto the chart, so nothing can be dragged out of reach.
    pub fn clamped(self) -> Self {
        let keep = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        Self {
            x: keep(self.x),
            y: keep(self.y),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Checklist {
    pub checked: [bool; ITEMS.len()],
    /// Where the user dragged it; `None` keeps it in the top-right corner.
    pub at: Option<Spot>,
    pub hidden: bool,
}

impl Checklist {
    /// How many lines are checked.
    pub fn done(&self) -> usize {
        self.checked.iter().filter(|checked| **checked).count()
    }

    /// The first line still to check; `None` when all are.
    pub fn next(&self) -> Option<&'static ChecklistItem> {
        self.checked
            .iter()
            .position(|checked| !checked)
            .map(|index| &ITEMS[index])
    }
}

/// A note that stays where it was put on the screen, on every market.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AnchoredNote {
    pub id: u64,
    pub text: String,
    pub at: Spot,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Board {
    pub checklist: Checklist,
    pub notes: Vec<AnchoredNote>,
}

/// What the user did on the board.
#[derive(Clone, Debug, PartialEq)]
pub enum BoardEdit {
    Toggle(usize),
    ResetChecklist,
    MoveChecklist(Spot),
    SetChecklistHidden(bool),
    AddNote(Spot),
    SetNoteText(u64, String),
    MoveNote(u64, Spot),
    RemoveNote(u64),
}

impl Board {
    /// Applies `edit`; returns whether anything changed, so an edit that changes nothing is not
    /// written.
    pub fn apply(&mut self, edit: BoardEdit) -> bool {
        let before = self.clone();
        match edit {
            BoardEdit::Toggle(index) => {
                if let Some(checked) = self.checklist.checked.get_mut(index) {
                    *checked = !*checked;
                }
            }
            BoardEdit::ResetChecklist => self.checklist.checked = Default::default(),
            BoardEdit::MoveChecklist(at) => self.checklist.at = Some(at.clamped()),
            BoardEdit::SetChecklistHidden(hidden) => self.checklist.hidden = hidden,
            BoardEdit::AddNote(at) => {
                if self.notes.len() < MAX_NOTES {
                    let id = self.notes.iter().map(|note| note.id).max().unwrap_or(0) + 1;
                    self.notes.push(AnchoredNote {
                        id,
                        text: String::new(),
                        at: at.clamped(),
                    });
                }
            }
            BoardEdit::SetNoteText(id, text) => {
                if let Some(note) = self.note_mut(id) {
                    note.text = text.chars().take(MAX_NOTE_CHARS).collect();
                }
            }
            BoardEdit::MoveNote(id, at) => {
                if let Some(note) = self.note_mut(id) {
                    note.at = at.clamped();
                }
            }
            BoardEdit::RemoveNote(id) => self.notes.retain(|note| note.id != id),
        }
        *self != before
    }

    /// The newest note: the one just added.
    pub fn newest_note(&self) -> Option<u64> {
        self.notes.iter().map(|note| note.id).max()
    }

    fn note_mut(&mut self, id: u64) -> Option<&mut AnchoredNote> {
        self.notes.iter_mut().find(|note| note.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_footer_names_the_first_line_left_to_check() {
        let mut board = Board::default();
        assert_eq!(board.checklist.next().map(|item| item.short), Some("Bias"));
        board.apply(BoardEdit::Toggle(0));
        board.apply(BoardEdit::Toggle(2));
        assert_eq!(board.checklist.done(), 2);
        assert_eq!(board.checklist.next().map(|item| item.short), Some("Zone"));
        for index in [1, 3, 4] {
            board.apply(BoardEdit::Toggle(index));
        }
        assert_eq!(board.checklist.next(), None);
        assert!(board.apply(BoardEdit::ResetChecklist));
        assert_eq!(board.checklist.done(), 0);
    }

    #[test]
    fn a_line_that_does_not_exist_changes_nothing() {
        let mut board = Board::default();
        assert!(!board.apply(BoardEdit::Toggle(ITEMS.len())));
    }

    #[test]
    fn nothing_is_dragged_off_the_chart() {
        let mut board = Board::default();
        board.apply(BoardEdit::MoveChecklist(Spot { x: 1.4, y: -0.2 }));
        assert_eq!(board.checklist.at, Some(Spot { x: 1.0, y: 0.0 }));
        board.apply(BoardEdit::AddNote(Spot {
            x: f32::NAN,
            y: 0.5,
        }));
        assert_eq!(board.notes[0].at, Spot { x: 0.0, y: 0.5 });
    }

    #[test]
    fn notes_take_new_ids_and_keep_their_text_short() {
        let mut board = Board::default();
        board.apply(BoardEdit::AddNote(Spot { x: 0.1, y: 0.1 }));
        board.apply(BoardEdit::AddNote(Spot { x: 0.2, y: 0.2 }));
        assert_eq!(board.newest_note(), Some(2));
        board.apply(BoardEdit::RemoveNote(1));
        board.apply(BoardEdit::AddNote(Spot { x: 0.3, y: 0.3 }));
        assert_eq!(board.newest_note(), Some(3));
        board.apply(BoardEdit::SetNoteText(3, "x".repeat(MAX_NOTE_CHARS + 10)));
        let note = board.notes.iter().find(|note| note.id == 3).unwrap();
        assert_eq!(note.text.chars().count(), MAX_NOTE_CHARS);
    }

    #[test]
    fn a_board_saved_by_an_older_build_still_reads() {
        let board: Board = serde_json::from_str(r#"{"checklist":{"checked":[true,false,false,false,false]}}"#).unwrap();
        assert_eq!(board.checklist.done(), 1);
        assert!(board.notes.is_empty());
    }
}
