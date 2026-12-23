//! Custom build: the backtest panel at the right of the charts while the replay bar is up:
//! where the replay stands, the jumps to a session, this run's figures, the strategy checklist,
//! the break-even, partial and risk settings and the trades with their buttons.

use degenview_market_core::market::custom;
use super::widgets::{self, GAP};
use crate::backtest::journal::TradeRecord;
use crate::backtest::session;
use crate::backtest::trade::{AutoPartial, Status};
use crate::backtest::{BacktestState, Request, insights, news, stats};
use crate::service::calendar_news::News;
use crate::model::forecast::position::Side;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Align2, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

pub const WIDTH: f32 = 312.0;

#[derive(Default)]
pub struct PanelState {
    coach: insights::Cached,
}

pub struct PanelInput {
    /// The time the replay says it stands at, once it has a start.
    pub cursor_ms: Option<i64>,
    /// The moment the replay has reached (the end of the bar it stands on).
    pub moment_ms: Option<i64>,
    /// The news of the replay's market around the moment ([`news::around_moment`]).
    pub news: Vec<News>,
}

const BREAK_EVEN: [(&str, Option<f64>); 5] = [
    ("Off", None),
    ("0.5R", Some(0.5)),
    ("1R", Some(1.0)),
    ("1.5R", Some(1.5)),
    ("2R", Some(2.0)),
];

const BALANCE: [(&str, f64); 5] = [
    ("5k", 5_000.0),
    ("10k", 10_000.0),
    ("25k", 25_000.0),
    ("50k", 50_000.0),
    ("100k", 100_000.0),
];

const RISK: [(&str, f64); 4] = [("0.25%", 0.25), ("0.5%", 0.5), ("1%", 1.0), ("2%", 2.0)];

const PARTIAL_AT: [(&str, Option<f64>); 4] = [("Off", None), ("1R", Some(1.0)), ("1.5R", Some(1.5)), ("2R", Some(2.0))];

const PARTIAL_SHARE: [(&str, f64); 3] = [("25%", 0.25), ("50%", 0.5), ("75%", 0.75)];

pub fn show(ui: &mut Ui, state: &mut BacktestState, input: &PanelInput) -> Vec<Request> {
    let mut requests = Vec::new();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(14, 14))
                .show(ui, |ui| {
                    let width = ui.available_width();
                    ui.spacing_mut().item_spacing = vec2(GAP, GAP);
                    header(ui, state, width);
                    if let Some(notice) = &state.journal.notice {
                        widgets::wrapped(ui, kit::text(notice, size::CALLOUT, MEDIUM, widgets::down()));
                    }
                    clock(ui, input);
                    // The jumps to a session or a news are in the floating replay controls.
                    ui.add_space(6.0);
                    calendar(ui, input, width);
                    run_figures(ui, state, width);
                    ui.add_space(6.0);
                    coach(ui, state, width);
                    strategy(ui, state, width);
                    ui.add_space(6.0);
                    settings(ui, state, width);
                    ui.add_space(6.0);
                    trades(ui, state, input, width, &mut requests);
                });
        });
    requests
}

fn header(ui: &mut Ui, state: &mut BacktestState, width: f32) {
    ui.horizontal(|ui| {
        ui.set_width(width);
        ui.label(kit::text("Backtest", size::TITLE2, SEMIBOLD, theme::text_primary()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let open = state.dashboard.open;
            if widgets::flat_button(ui, if open { "Chiudi dashboard" } else { "Dashboard" }, None, true, None)
                .on_hover_text("Tutte le statistiche del backtest, sotto il grafico")
                .clicked()
            {
                state.dashboard.open = !open;
            }
        });
    });
}

fn clock(ui: &mut Ui, input: &PanelInput) {
    let Some(ms) = input.cursor_ms else {
        widgets::caption(
            ui,
            "Scegli dove parte il replay (barra in alto) per iniziare il backtest.",
        );
        return;
    };
    let current = session::session_at(ms);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 4.0, widgets::session_color(current));
        ui.label(kit::text(
            format!("{} · {}", current.label(), session::local_text(ms)),
            size::CALLOUT,
            MEDIUM,
            theme::text_secondary(),
        ))
        .on_hover_text(current.hours());
    });
}

/// The news of the replay's market: the ones just out with their result, and the ones still to
/// come that day, a high-impact one close ahead in red.
fn calendar(ui: &mut Ui, input: &PanelInput, width: f32) {
    let Some(moment) = input.moment_ms else {
        return;
    };
    if input.news.is_empty() {
        return;
    }
    widgets::heading(ui, "News");
    if let Some(soon) = input
        .news
        .iter()
        .find(|item| item.is_high() && item.t > moment && item.t - moment <= news::SOON_MS)
    {
        let minutes = ((soon.t - moment) + 59_999) / 60_000;
        widgets::wrapped(
            ui,
            kit::text(
                format!("News ad alto impatto tra {minutes} min: {}", soon.name),
                size::CALLOUT,
                MEDIUM,
                widgets::down(),
            ),
        );
    }
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for item in &input.news {
            news_row(ui, item, moment, width);
        }
    });
    ui.add_space(6.0);
}

fn news_row(ui: &mut Ui, item: &News, moment: i64, width: f32) {
    let out = item.t <= moment;
    let ring = if item.is_high() { widgets::down() } else { theme::ORANGE };
    ui.horizontal(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.x = 6.0;
        let (dot, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
        ui.painter().circle_stroke(dot.center(), 3.5, Stroke::new(1.5, ring));
        let when = session::local_clock(item.t, moment);
        ui.label(kit::text(
            format!("{when} {}", item.cur),
            size::CAPTION + 1.0,
            MEDIUM,
            if out { theme::text_tertiary() } else { theme::text_secondary() },
        ));
        let result = if out {
            item.a.as_deref().map(|actual| format!(" · {actual}")).unwrap_or_default()
        } else {
            String::new()
        };
        ui.add(
            egui::Label::new(kit::text(
                format!("{}{result}", item.name),
                size::CAPTION + 1.0,
                REGULAR,
                if out { theme::text_tertiary() } else { theme::text_primary() },
            ))
            .truncate(),
        )
        .on_hover_text(news_hover(item, out));
    });
}

fn news_hover(item: &News, out: bool) -> String {
    let value = |text: &Option<String>| text.clone().unwrap_or_else(|| "—".to_owned());
    let actual = if out { value(&item.a) } else { "non ancora uscito".to_owned() };
    format!(
        "{} · {}\nAttuale {actual} · Previsto {} · Precedente {}",
        item.cur,
        item.name,
        value(&item.f),
        value(&item.p)
    )
}

fn run_figures(ui: &mut Ui, state: &BacktestState, width: f32) {
    widgets::heading(ui, "Questo replay");
    let run = state.run_id();
    let mut trades: Vec<&TradeRecord> = state
        .journal
        .trades
        .iter()
        .filter(|trade| Some(trade.run_id) == run)
        .collect();
    trades.sort_by_key(|trade| trade.exit_ms);
    let summary = stats::summary(&trades, state.journal.settings.risk_percent);
    let cell = (width - GAP) / 2.0;
    let rows = [
        [
            ("Trade chiusi", summary.trades.to_string(), theme::text_primary()),
            (
                "Winrate",
                widgets::percent_text(summary.win_rate),
                theme::text_primary(),
            ),
        ],
        [
            (
                "Profit factor",
                widgets::pf_text(summary.profit_factor),
                theme::text_primary(),
            ),
            (
                "Netto",
                widgets::r_text(summary.net_r),
                widgets::result_color(summary.net_r),
            ),
        ],
    ];
    for row in rows {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for (title, value, color) in row {
                mini_figure(ui, cell, title, &value, color);
            }
        });
    }
}

/// The coach's two most important findings over every saved trade.
fn coach(ui: &mut Ui, state: &mut BacktestState, width: f32) {
    let mut trades: Vec<&TradeRecord> = state.journal.trades.iter().collect();
    if trades.len() < 5 {
        return;
    }
    trades.sort_by_key(|trade| (trade.exit_ms, trade.uid));
    let top: Vec<insights::Insight> = state
        .panel
        .coach
        .get(&trades, state.journal.settings.risk_percent)
        .iter()
        .filter(|item| item.tone != insights::Tone::Info)
        .take(2)
        .cloned()
        .collect();
    if top.is_empty() {
        return;
    }
    ui.horizontal(|ui| {
        ui.set_width(width);
        widgets::heading(ui, "Coach");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::flat_button(ui, "Tutti i consigli", None, true, None).clicked() {
                state.dashboard.open_coach();
            }
        });
    });
    for item in &top {
        widgets::insight(ui, width, item);
    }
    ui.add_space(6.0);
}

/// The checklist in short: its name, how much is ticked, and the way to edit it.
fn strategy(ui: &mut Ui, state: &mut BacktestState, width: f32) {
    ui.horizontal(|ui| {
        ui.set_width(width);
        widgets::heading(ui, "Strategia");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::flat_button(ui, "Modifica", None, true, None)
                .on_hover_text("Nome e punti della checklist")
                .clicked()
            {
                state.editing_strategy = true;
            }
        });
    });
    let strategy = &state.journal.strategy;
    let line = if strategy.items.is_empty() {
        "Nessun punto: aggiungine con Modifica.".to_owned()
    } else {
        format!(
            "{} · {} punti · si apre a ogni TP, SL e BE",
            strategy.name,
            strategy.items.len(),
        )
    };
    widgets::caption(ui, &line);
}

fn mini_figure(ui: &mut Ui, width: f32, title: &str, value: &str, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 54.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, kit::CARD_RADIUS, theme::card_fill(false));
    painter.rect_stroke(
        rect,
        kit::CARD_RADIUS,
        Stroke::new(1.0, theme::card_border(false)),
        StrokeKind::Inside,
    );
    widgets::paint_text(
        ui,
        pos2(rect.left() + 12.0, rect.top() + 9.0),
        Align2::LEFT_TOP,
        title,
        size::CAPTION,
        MEDIUM,
        theme::text_secondary(),
    );
    widgets::paint_text(
        ui,
        pos2(rect.left() + 12.0, rect.bottom() - 8.0),
        Align2::LEFT_BOTTOM,
        value,
        17.0,
        SEMIBOLD,
        color,
    );
}

fn settings(ui: &mut Ui, state: &mut BacktestState, width: f32) {
    widgets::heading(ui, "Gestione");
    widgets::caption(ui, "Break-even automatico: lo stop va all'entry a");
    let current = BREAK_EVEN
        .iter()
        .position(|(_, value)| *value == state.journal.settings.break_even_r)
        .unwrap_or(0);
    let labels: Vec<&str> = BREAK_EVEN.iter().map(|(label, _)| *label).collect();
    if let Some(index) = widgets::segmented(ui, &labels, current, width) {
        state.journal.settings.break_even_r = BREAK_EVEN[index].1;
        state.save_settings();
    }
    widgets::caption(ui, "Rischio per trade (per i risultati in %)");
    let current = RISK
        .iter()
        .position(|(_, value)| (*value - state.journal.settings.risk_percent).abs() < 1e-9)
        .unwrap_or(2);
    let labels: Vec<&str> = RISK.iter().map(|(label, _)| *label).collect();
    if let Some(index) = widgets::segmented(ui, &labels, current, width) {
        state.journal.settings.risk_percent = RISK[index].1;
        state.save_settings();
    }
    widgets::caption(ui, "Conto simulato (saldo iniziale, per i risultati in $)");
    let current = BALANCE
        .iter()
        .position(|(_, value)| (*value - state.journal.settings.balance).abs() < 0.5)
        .unwrap_or(1);
    let labels: Vec<&str> = BALANCE.iter().map(|(label, _)| *label).collect();
    if let Some(index) = widgets::segmented(ui, &labels, current, width) {
        state.journal.settings.balance = BALANCE[index].1;
        state.save_settings();
    }
    widgets::caption(
        ui,
        "Parziale automatico: a questo profitto il replay chiude da solo una parte di ogni trade (Off = mai)",
    );
    let partial = state.journal.settings.auto_partial;
    let current = PARTIAL_AT
        .iter()
        .position(|(_, at)| *at == partial.map(|rule| rule.at_r))
        .unwrap_or(0);
    let labels: Vec<&str> = PARTIAL_AT.iter().map(|(label, _)| *label).collect();
    if let Some(index) = widgets::segmented(ui, &labels, current, width) {
        state.journal.settings.auto_partial = PARTIAL_AT[index].1.map(|at_r| AutoPartial {
            at_r,
            fraction: partial.map_or(0.5, |rule| rule.fraction),
        });
        state.save_settings();
    }
    if let Some(rule) = state.journal.settings.auto_partial {
        widgets::caption(ui, "Quanta parte chiude il parziale automatico");
        let current = PARTIAL_SHARE
            .iter()
            .position(|(_, share)| (*share - rule.fraction).abs() < 1e-9)
            .unwrap_or(1);
        let labels: Vec<&str> = PARTIAL_SHARE.iter().map(|(label, _)| *label).collect();
        if let Some(index) = widgets::segmented(ui, &labels, current, width) {
            state.journal.settings.auto_partial = Some(AutoPartial {
                fraction: PARTIAL_SHARE[index].1,
                ..rule
            });
            state.save_settings();
        }
    }
}

fn trades(
    ui: &mut Ui,
    state: &BacktestState,
    input: &PanelInput,
    width: f32,
    requests: &mut Vec<Request>,
) {
    widgets::heading(ui, "Operazioni");
    if state.tracked.is_empty() {
        let text = if input.cursor_ms.is_some() {
            "Disegna una posizione Long o Short sul grafico: entry, SL, TP e break-even \
             vengono gestiti da soli mentre il replay avanza, come gli alert."
        } else {
            "Le posizioni disegnate durante il replay compaiono qui."
        };
        widgets::wrapped(ui, kit::text(text, size::CALLOUT, REGULAR, theme::text_tertiary()));
        return;
    }
    // Newest first.
    for trade in state.tracked.iter().rev() {
        let levels = trade.levels();
        let evaluation = &trade.evaluation;
        let (status, color) = match evaluation.status {
            Status::Waiting => ("In attesa dell'entry".to_owned(), theme::text_secondary()),
            Status::Invalid => ("Stop dal lato sbagliato".to_owned(), theme::ORANGE),
            Status::Open => {
                let r = evaluation.r(trade.side).unwrap_or(0.0);
                let taken = 1.0 - evaluation.remaining();
                (
                    format!(
                        "Aperta · {}{}{}",
                        widgets::r_text(r),
                        if evaluation.at_break_even { " · BE" } else { "" },
                        if taken > 1e-9 { format!(" · chiuso {:.0}%", taken * 100.0) } else { String::new() }
                    ),
                    widgets::result_color(r),
                )
            }
            Status::Closed { kind, .. } => {
                let r = evaluation.r(trade.side).unwrap_or(0.0);
                let parts = evaluation.partials.len();
                (
                    format!(
                        "{} · {}{}",
                        kind.label(),
                        widgets::r_text(r),
                        match parts {
                            0 => String::new(),
                            1 => " · con un parziale".to_owned(),
                            n => format!(" · con {n} parziali"),
                        }
                    ),
                    widgets::result_color(r),
                )
            }
        };
        widgets::card(ui, width, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            let inner = ui.available_width();
            ui.horizontal(|ui| {
                let (arrow, side_color) = match trade.side {
                    Side::Long => ("▲ Long", widgets::up()),
                    Side::Short => ("▼ Short", widgets::down()),
                };
                ui.label(kit::text(arrow, size::CALLOUT, SEMIBOLD, side_color));
                ui.label(kit::text(
                    format!("{} · {}", custom::shown(&trade.symbol), trade.timeframe),
                    size::CALLOUT,
                    MEDIUM,
                    theme::text_primary(),
                ));
            });
            ui.label(kit::text(status, size::CALLOUT, MEDIUM, color));
            let rr = levels
                .planned_rr()
                .map_or("—".to_owned(), |rr| format!("{rr:.2}"));
            ui.label(kit::text(
                format!("R:R {rr} · Entry {}", trim(levels.entry)),
                size::CAPTION + 1.0,
                REGULAR,
                theme::text_tertiary(),
            ));
            if trade.frozen {
                // On coarser bars than the replay's moment: shown as it stood, managed on them.
                ui.label(kit::text(
                    "In pausa su questo timeframe: torna a quello del replay per gestirla",
                    size::CAPTION + 1.0,
                    REGULAR,
                    theme::text_tertiary(),
                ));
            } else if evaluation.status == Status::Open {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let half = (inner - 6.0) / 2.0;
                    if widgets::flat_button(ui, "Break-even", Some(half), evaluation.can_break_even(trade.side), None)
                        .on_hover_text(if evaluation.at_break_even || evaluation.can_break_even(trade.side) {
                            "Sposta lo stop all'entry da questa candela in poi"
                        } else {
                            "Si può solo quando il trade è in profitto"
                        })
                        .clicked()
                    {
                        requests.push(Request::BreakEven(trade.uid));
                    }
                    if widgets::flat_button(ui, "Chiudi ora", Some(half), true, None)
                        .on_hover_text("Chiude al prezzo di chiusura dell'ultima candela")
                        .clicked()
                    {
                        requests.push(Request::Close(trade.uid));
                    }
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let half = (inner - 6.0) / 2.0;
                    let left = evaluation.remaining();
                    for share in [0.25, 0.5] {
                        if widgets::flat_button(
                            ui,
                            &format!("Parziale {:.0}%", share * 100.0),
                            Some(half),
                            left > share + 1e-9,
                            None,
                        )
                        .on_hover_text(format!(
                            "Chiude il {:.0}% della posizione alla chiusura dell'ultima candela",
                            share * 100.0
                        ))
                        .clicked()
                        {
                            requests.push(Request::Partial(trade.uid, share));
                        }
                    }
                });
            }
        });
    }
}

/// A price to the places a quote of its size is written in: gold and indices to 2, JPY pairs to
/// 3, other forex to 5.
pub fn trim(price: f64) -> String {
    let magnitude = price.abs();
    let places = if magnitude >= 500.0 {
        2
    } else if magnitude >= 20.0 {
        3
    } else {
        5
    };
    format!("{price:.places$}")
}
