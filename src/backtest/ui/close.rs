//! Custom build: the sheet that opens when a replay trade closes (TP, SL, break-even, or closed by
//! hand): what happened, the strategy checklist to tick and "Salva nel journal". The number keys
//! tick the points; Enter saves. "Riguarda il grafico", Esc and the X put it aside without filing
//! anything: a strip over the charts keeps it waiting until the person has seen again why they took
//! the trade. A click outside leaves it open.

use crate::backtest::BacktestState;
use crate::backtest::journal::TradeRecord;
use crate::backtest::trade::ExitKind;
use crate::model::forecast::position::Side;
use crate::ui::kit::{self, REGULAR, sheet, size};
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
    if state.close_is_aside() {
        strip(ctx, state, &trade);
        return;
    }
    let waiting = state.closing.len() - 1;
    let side = match trade.side {
        Side::Long => "long",
        Side::Short => "short",
    };
    let mut message = format!("{}, {} {} {side}", title(&trade), custom::shown(&trade.symbol), trade.timeframe);
    match waiting {
        0 => {}
        1 => message.push_str(" (un'altra in attesa)"),
        more => message.push_str(&format!(" (altre {more} in attesa)")),
    }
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
    let entered = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let strategy = state.journal.strategy.clone();
    let ticks = &mut state.ticks;
    let (mut save, mut aside) = (entered, false);
    let (_, escaped) = sheet::show_escapable(ctx, Id::unique("backtest_close_checklist"), WIDTH, |ui| {
        sheet::inset(ui, |ui| {
            ui.add_space(22.0);
            ui.label(kit::text(&message, size::BODY, REGULAR, theme::text_secondary()));
            ui.add_space(2.0);
            ui.label(kit::text(super::widgets::r_text(trade.r), 38.0, REGULAR, super::widgets::result_color(trade.r)));
            ui.add_space(12.0);
            kit::divider(ui);
            ui.add_space(10.0);
            if strategy.items.is_empty() {
                kit::field_hint(ui, "La checklist è vuota: aggiungi i punti da Conto, Modifica checklist.");
            }
            let width = ui.available_width();
            let next = ticks.next();
            for (index, item) in strategy.items.iter().enumerate() {
                if super::checklist::row(ui, width, index, item, ticks.is_checked(index), next == Some(index)).clicked() {
                    ticks.toggle(index);
                }
            }
            ui.add_space(8.0);
            let picture = if trade.screenshot.is_some() { ", con la foto del grafico" } else { "" };
            ui.label(kit::text(
                format!("{} su {count}{picture}", ticks.done()),
                size::CALLOUT,
                REGULAR,
                theme::text_secondary(),
            ));
            ui.add_space(14.0);
        });
        sheet::footer_split(
            ui,
            |ui| {
                aside = super::widgets::line_button(ui, None, "Riguarda il grafico", true)
                    .on_hover_text("Nasconde la checklist: la compili dopo aver rivisto l'entrata")
                    .clicked();
            },
            |ui| save |= super::widgets::ink_button(ui, "Salva", true).clicked(),
        );
    });
    if save {
        state.save_close();
    } else if aside || escaped {
        state.put_close_aside();
    }
}

const WIDTH: f32 = 460.0;

/// Under the window's bars, over the charts.
const STRIP_TOP: f32 = 150.0;

/// A checklist put aside: what closed, how far the ticks are, the way to the entry and the way back.
/// It takes no key, so the chart keeps them all.
fn strip(ctx: &egui::Context, state: &mut BacktestState, trade: &TradeRecord) {
    let of = state.journal.strategy.items.len();
    let result = super::widgets::r_text(trade.r);
    let waiting = match state.closing.len() - 1 {
        0 => String::new(),
        1 => " · un'altra in attesa".to_owned(),
        more => format!(" · altre {more} in attesa"),
    };
    egui::Area::new(Id::unique("backtest_close_strip"))
        .order(egui::Order::Middle)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, STRIP_TOP))
        .show(ctx, |ui| {
            kit::menu_frame()
                .inner_margin(egui::Margin::symmetric(12, 7))
                .shadow(egui::Shadow::NONE)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.label(kit::text(&result, size::BODY, REGULAR, super::widgets::result_color(trade.r)));
                        ui.label(kit::text(
                            format!(
                                "{}, {} · checklist {}/{of}{waiting}",
                                title(trade),
                                custom::shown(&trade.symbol),
                                state.ticks.done(),
                            ),
                            size::BODY,
                            REGULAR,
                            crate::ui::theme::text_primary(),
                        ));
                        ui.add_space(4.0);
                        if super::widgets::line_button(ui, None, "Vai all'entrata", true)
                            .on_hover_text("Porta il grafico dove sei entrato, senza muovere il replay")
                            .clicked()
                        {
                            state.dashboard.go_to = Some(Box::new(trade.clone()));
                        }
                        if super::widgets::ink_button(ui, "Compila la checklist", true)
                            .clicked()
                        {
                            state.resume_close();
                        }
                    });
                });
        });
}
