//! Custom build: the sheet that opens when a replay trade closes (TP, SL, break-even, or closed by
//! hand): what happened, the strategy checklist to tick and "Salva nel journal". The number keys
//! tick the points; Enter saves. Esc and the X save too, so nothing is lost; a click outside
//! leaves it open.

use crate::backtest::BacktestState;
use crate::backtest::journal::{Outcome, TradeRecord};
use crate::backtest::trade::ExitKind;
use crate::model::forecast::position::Side;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, dialog, size};
use crate::ui::theme;
use degenview_market_core::market::custom;
use eframe::egui::{self, Id};

/// What the sheet's title says of the way `trade` closed.
pub fn title(trade: &TradeRecord) -> &'static str {
    match trade.kind {
        ExitKind::Target => "Take profit preso",
        ExitKind::Stop => "Stop loss preso",
        ExitKind::BreakEven => "Break-even",
        ExitKind::ProfitStop => "Stop in profitto",
        ExitKind::Manual => "Operazione chiusa",
    }
}

pub fn show(ctx: &egui::Context, state: &mut BacktestState) {
    let Some(trade) = state.closing_now() else {
        return;
    };
    state.ticks.fit(&state.journal.strategy);
    let waiting = state.closing.len() - 1;
    let side = match trade.side {
        Side::Long => "Long",
        Side::Short => "Short",
    };
    let mut message = format!(
        "{} {} · {} · {}",
        custom::shown(&trade.symbol),
        trade.timeframe,
        side,
        super::widgets::r_text(trade.r)
    );
    if waiting > 0 {
        message.push_str(&format!(
            " · {waiting} {} in attesa",
            if waiting == 1 { "altra" } else { "altre" }
        ));
    }
    let (icon, tint) = match trade.outcome() {
        Outcome::Win => (Icon::ChartUptrend, theme::up()),
        Outcome::Loss => (Icon::ArrowDownRight, theme::down()),
        Outcome::BreakEven => (Icon::Check, theme::text_secondary()),
    };
    let mut spec = dialog::Dialog::new(icon, tint, title(&trade), &message, "Salva nel journal");
    spec.dismiss = "";
    spec.stays_on_outside_click = true;
    let id = Id::unique("backtest_close_checklist");
    // The number keys tick the points, as on the checklist page.
    let count = state.journal.strategy.items.len();
    const KEYS: [egui::Key; 9] = [
        egui::Key::Num1,
        egui::Key::Num2,
        egui::Key::Num3,
        egui::Key::Num4,
        egui::Key::Num5,
        egui::Key::Num6,
        egui::Key::Num7,
        egui::Key::Num8,
        egui::Key::Num9,
    ];
    for (index, key) in KEYS.iter().enumerate().take(count) {
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, *key)) {
            state.ticks.toggle(index);
        }
    }
    // Enter saves whatever has the focus: a click outside (which leaves the sheet open) takes
    // it off the button.
    let entered = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let strategy = state.journal.strategy.clone();
    let ticks = &mut state.ticks;
    let outcome = dialog::show(ctx, id, &spec, |ui| {
        ui.add_space(14.0);
        let width = ui.available_width();
        if strategy.items.is_empty() {
            kit::field_hint(ui, "La checklist è vuota: aggiungi i punti da Backtest ▸ Strategia ▸ Modifica.");
            return;
        }
        ui.label(kit::text(
            format!("{} · {}/{}", strategy.name, ticks.done(), strategy.items.len()),
            size::CALLOUT,
            REGULAR,
            theme::text_tertiary(),
        ));
        ui.add_space(6.0);
        let next = ticks.next();
        for (index, item) in strategy.items.iter().enumerate() {
            if super::checklist::row(ui, width, index, item, ticks.is_checked(index), next == Some(index)).clicked() {
                ticks.toggle(index);
            }
        }
        if trade.screenshot.is_some() {
            ui.add_space(8.0);
            kit::field_hint(ui, "Lo screenshot del grafico va nel journal con il trade.");
        }
    });
    if outcome.is_some() || entered {
        state.save_close();
    }
}
