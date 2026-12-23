//! Custom build: when a replay ends with trades, a dialog asks whether to keep that backtest
//! (under a name, for the dashboard's backtest picker) or discard its trades.

use crate::backtest::journal::TradeRecord;
use crate::backtest::{BacktestState, stats};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, dialog};
use crate::ui::theme;
use eframe::egui::{self, Id};

pub fn show(ctx: &egui::Context, state: &mut BacktestState) {
    // The checklists of the trades that closed come first.
    if state.closing_now().is_some() {
        return;
    }
    let Some(review) = state.review.as_mut() else {
        return;
    };
    let mut trades: Vec<&TradeRecord> = state.journal.trades_of(review.run_id).collect();
    trades.sort_by_key(|trade| trade.exit_ms);
    let summary = stats::summary(&trades, state.journal.settings.risk_percent);
    let message = format!(
        "{} {} · {} · winrate {} · PF {}",
        summary.trades,
        if summary.trades == 1 { "operazione" } else { "operazioni" },
        super::widgets::r_text(summary.net_r),
        super::widgets::percent_text(summary.win_rate),
        super::widgets::pf_text(summary.profit_factor),
    );
    let mut spec = dialog::Dialog::new(
        Icon::ChartUptrend,
        theme::up(),
        "Salvare questo backtest?",
        &message,
        "Salva",
    );
    spec.dismiss = "";
    spec.leading = Some("Scarta");
    spec.focus_body = true;
    let name = &mut review.name;
    let outcome = dialog::show(ctx, Id::unique("backtest_review"), &spec, |ui| {
        ui.add_space(14.0);
        kit::field(ui, "backtest_review_name", "Nome", None, "Es. Oro London dicembre", name, false);
        ui.add_space(6.0);
        kit::field_hint(ui, "Scarta toglie queste operazioni dalle statistiche.");
    });
    match outcome {
        Some(dialog::Outcome::Leading) => state.settle_review(false),
        // Closing the dialog any other way keeps the trades: nothing is lost by a stray Esc.
        Some(dialog::Outcome::Accepted | dialog::Outcome::Dismissed) => state.settle_review(true),
        None => {}
    }
}
