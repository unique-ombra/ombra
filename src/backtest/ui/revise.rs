//! Custom build: the trades of a backtest looked at again on the chart, one after the other, once it
//! is over: where in the list this one is, what it brought, and its checklist to tick again with a
//! cool head. A tick is kept at once; what was ticked during the replay stays beside it.

use super::{checklist, widgets};
use crate::backtest::BacktestState;
use crate::backtest::journal::TradeRecord;
use crate::backtest::language::{Language, say};
use crate::backtest::session;
use crate::model::forecast::position::Side;
use crate::ui::kit::{self, REGULAR, size};
use crate::ui::theme;
use degenview_market_core::market::custom;
use eframe::egui::{self, Ui, vec2};

const WIDTH: f32 = 310.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Act {
    /// To the trade at this place of the list.
    Step(usize),
    Hide,
}

/// The panel of `trade`, the one at `place.0` of `place.1`.
pub fn panel(ui: &mut Ui, state: &mut BacktestState, trade: &TradeRecord, place: (usize, usize), loading: bool) -> Option<Act> {
    let mut act = None;
    let lang = state.language();
    ui.set_width(WIDTH);
    ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
    let (at, of) = place;
    ui.horizontal(|ui| {
        ui.label(kit::text(say!(lang, "Trade {} di {of}", "Trade {} of {of}", at + 1), size::CALLOUT, REGULAR, theme::text_secondary()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::line_button(ui, None, lang.say("Chiudi", "Close"), true).clicked() {
                act = Some(Act::Hide);
            }
        });
    });
    ui.add_space(8.0);
    let side = match trade.side {
        Side::Long => "Long",
        Side::Short => "Short",
    };
    ui.label(kit::text(widgets::r_text(trade.r), 26.0, REGULAR, widgets::result_color(trade.r)));
    ui.add_space(2.0);
    let said = if loading {
        lang.say("Carico le candele del trade\u{2026}", "Loading the trade's candles\u{2026}").to_owned()
    } else {
        format!("{side} {}, {}", custom::shown(&trade.symbol), session::local_text(trade.entry_ms))
    };
    ui.label(kit::text(said, size::BODY, REGULAR, theme::text_primary()));
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if widgets::line_button(ui, None, lang.say("Precedente", "Previous"), at > 0).clicked() {
            act = Some(Act::Step(at - 1));
        }
        if widgets::ink_button(ui, lang.say("Prossimo", "Next"), at + 1 < of).clicked() {
            act = Some(Act::Step(at + 1));
        }
    });
    // A friend's trade is not mine to tick.
    let Some(record) = state.journal.trades.iter().find(|one| one.uid == trade.uid).cloned() else {
        return act;
    };
    ui.add_space(12.0);
    kit::divider(ui);
    ui.add_space(10.0);
    ui.label(kit::text(lang.say("Checklist a mente fredda", "Checklist with a cool head"), size::CALLOUT, REGULAR, theme::text_secondary()));
    ui.add_space(4.0);
    let items = state.journal.strategy.items.clone();
    for (index, item) in items.iter().enumerate() {
        let checked = record.checked.contains(&item.title);
        if checklist::row(ui, WIDTH, index, item, checked, false).clicked() {
            state.tick_again(record.uid, &item.title);
        }
    }
    ui.add_space(6.0);
    if let Some(line) = compared(&record, lang) {
        widgets::wrapped(ui, kit::text(line, size::CALLOUT, REGULAR, theme::text_secondary()));
        ui.add_space(8.0);
    }
    if widgets::line_button(ui, None, lang.say("Modifica i punti", "Edit the points"), true)
        .on_hover_text(lang.say("Aggiungi o cambia i punti della checklist", "Add or change the points of the checklist"))
        .clicked()
    {
        state.editing_strategy = true;
    }
    act
}

/// What changed since the replay: "Nel backtest 5/5, ora 3/5. Tolti: Bias."
fn compared(record: &TradeRecord, lang: Language) -> Option<String> {
    let now = record.checklist?;
    let Some(first) = &record.first_checklist else {
        return Some(say!(lang, "{} di {}, come nel backtest", "{} of {}, as in the backtest", now.done, now.of));
    };
    let mut text = say!(
        lang,
        "Nel backtest {} di {}, ora {} di {}.",
        "In the backtest {} of {}, now {} of {}.",
        first.mark.done,
        first.mark.of,
        now.done,
        now.of
    );
    let missing = |from: &[String], other: &[String]| -> Vec<String> {
        from.iter().filter(|one| !other.contains(one)).cloned().collect()
    };
    for (word, points) in [
        (lang.say("Tolti", "Removed"), missing(&first.checked, &record.checked)),
        (lang.say("Aggiunti", "Added"), missing(&record.checked, &first.checked)),
    ] {
        if !points.is_empty() {
            text.push_str(&format!(" {word}: {}.", points.join(", ")));
        }
    }
    Some(text)
}
