//! Keeps the pre-trade board ([`crate::model::pretrade`]): read from the store once, shared by
//! every tab and chart of the app, and written back when the user lets go of it.
//!
//! One board for the whole app is the point of it: the checklist ticked on one chart is ticked
//! on all of them, and a note written on EUR/USD is on GBP/USD too.

use crate::model::features::{self, Feature};
use crate::model::pretrade::{Board, BoardEdit, Spot};
use crate::store::SharedStore;
use crate::workspace::ChartWorkspace;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Mutex, OnceLock};

/// The `setting` key the board is saved under. Local to this Mac, as unclassified keys are.
const KEY: &str = "pretrade.board";

/// The `setting` that offers the checklist. It is the owner's own way of trading: nobody else is
/// shown it, nor its button, whatever board an earlier version saved for them.
const CHECKLIST_KEY: &str = "pretrade.checklist";

#[derive(Default)]
struct Held {
    board: Option<Board>,
    has_checklist: bool,
    /// Changed since it was last written.
    unsaved: bool,
}

fn held() -> &'static Mutex<Held> {
    static HELD: OnceLock<Mutex<Held>> = OnceLock::new();
    HELD.get_or_init(Mutex::default)
}

fn read(store: &SharedStore) -> Board {
    let mut held = lock(held());
    if held.board.is_none() {
        let store = lock(store);
        held.board = Some(store.setting::<Board>(KEY).unwrap_or_default());
        held.has_checklist = store.setting(CHECKLIST_KEY).unwrap_or(false);
    }
    let mut board = held.board.clone().unwrap_or_default();
    board.checklist.hidden |= !held.has_checklist;
    board
}

impl ChartWorkspace {
    /// The board as it is now.
    pub(in crate::workspace) fn pretrade_board(&self) -> Board {
        let mut board = read(&self.store);
        board.checklist.hidden |= !features::on(Feature::Checklist);
        board
    }

    /// Applies what the user did to the board. It is written once no button is held, so a drag
    /// is one write and not one a frame.
    pub(in crate::workspace) fn edit_pretrade(&self, ctx: &egui::Context, edits: Vec<BoardEdit>) {
        let _ = read(&self.store);
        let mut held = lock(held());
        let held = &mut *held;
        if let Some(board) = held.board.as_mut() {
            for edit in edits {
                if board.apply(edit) {
                    held.unsaved = true;
                    ctx.request_repaint();
                }
            }
        }
        if held.unsaved && !ctx.input(|input| input.pointer.any_down()) {
            let saved = held
                .board
                .as_ref()
                .is_some_and(|board| lock(&self.store).set_setting(KEY, board).is_ok());
            held.unsaved = !saved;
        }
    }

    /// Whether the checklist shows; `None` for who has none.
    pub(in crate::workspace) fn checklist_shown(&self) -> Option<bool> {
        let shown = !self.pretrade_board().checklist.hidden;
        lock(held()).has_checklist.then_some(shown)
    }

    /// Adds an empty note in the middle of the focused chart and puts the cursor in it.
    pub(in crate::workspace) fn add_anchored_note(&self, ctx: &egui::Context) {
        self.edit_pretrade(ctx, vec![BoardEdit::AddNote(Spot { x: 0.4, y: 0.35 })]);
        if let Some(id) = self.pretrade_board().newest_note() {
            let focused = self.focused.or_else(|| self.charts.first().map(|chart| chart.id));
            if let Some(chart) = focused {
                ctx.memory_mut(|memory| {
                    memory.request_focus(egui::Id::unique(("pretrade-note-text", chart, id)));
                });
            }
        }
    }
}
