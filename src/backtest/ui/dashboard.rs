//! Custom build: the backtest dashboard, a panel that rises from the bottom of the charts the way
//! TradingView's Strategy Tester does. A header with four tabs and the filters, then one tab at a
//! time: the overview (the headline figures and the equity curve), the analysis (sessions, days,
//! hours, sides, symbols, the spread of results), the list of trades and the coach.
//!
//! Quiet chrome, one bright element: the equity curve. Figures are numbers on the panel, not
//! boxes; the analysis is short ranked lists with thin bars; colour only for results and sessions.

use degenview_market_core::market::custom;
use super::widgets::{self, Cell, Column};
use crate::backtest::journal::{Journal, TradeRecord};
use crate::backtest::session::{self, Session, WEEKDAYS};
use crate::backtest::stats::{self, Summary};
use crate::backtest::{BacktestState, insights};
use crate::model::forecast::position::Side;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use crate::ui::trade::panel_header;
use eframe::egui::{self, Align2, Color32, Id, Rect, Sense, Stroke, Ui, pos2, vec2};

/// The panel's height when it first opens.
pub const DEFAULT_HEIGHT: f32 = 400.0;
pub const MIN_HEIGHT: f32 = 240.0;

/// The side margin of everything in the panel.
const MARGIN: f32 = 16.0;
/// Between blocks.
const SECTION: f32 = 20.0;
/// One row of a list.
const ROW: f32 = 28.0;
/// The least room a headline figure needs for its note, and the height of a row of them.
const FIGURE_MIN: f32 = 146.0;
const FIGURE_HEIGHT: f32 = 62.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Overview,
    Analysis,
    Trades,
    Calendar,
    Coach,
}

#[derive(Default)]
pub struct DashboardState {
    pub open: bool,
    tab: Tab,
    /// The backtest shown; `None` for all of them.
    pub run: Option<u64>,
    /// 0 every side, 1 long, 2 short.
    side: usize,
    /// `None` for every symbol.
    symbol: Option<String>,
    /// `None` for every session.
    session: Option<Session>,
    /// "Azzera storico" was pressed: its confirmation is up.
    confirm_reset: bool,
    notice: Option<String>,
    coach: insights::Cached,
    /// Custom build: the month the calendar shows (its first day); `None` for the last trade's.
    month: Option<jiff::civil::Date>,
    /// Custom build: a trade row was clicked: its symbol and entry, for the workspace to take a
    /// chart of that symbol there.
    pub go_to: Option<(String, i64)>,
}

impl DashboardState {
    /// Opens the dashboard on tab `index` (0 overview … 3 coach), for the pictures.
    #[cfg(test)]
    pub fn show_tab(&mut self, index: usize) {
        self.open = true;
        self.tab = [Tab::Overview, Tab::Analysis, Tab::Trades, Tab::Calendar, Tab::Coach][index.min(4)];
    }

    /// Opens the dashboard on the coach's findings.
    pub fn open_coach(&mut self) {
        self.open = true;
        self.tab = Tab::Coach;
    }
}

/// The dashboard's body, inside the bottom panel the workspace gives it.
pub fn show(ui: &mut Ui, state: &mut BacktestState) {
    state.journal.refresh();
    let owned: Vec<TradeRecord> = selected(state).into_iter().cloned().collect();
    let trades: Vec<&TradeRecord> = owned.iter().collect();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    header(ui, state, &trades);
    filters(ui, state, &trades);
    kit::divider(ui);
    let risk = state.journal.settings.risk_percent;
    let balance = state.journal.settings.balance;
    egui::ScrollArea::vertical()
        .id_salt("backtest_dashboard_body")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(MARGIN as i8, 16))
                .show(ui, |ui| {
                    let width = ui.available_width();
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    if trades.is_empty() {
                        empty(ui, state);
                        return;
                    }
                    match state.dashboard.tab {
                        Tab::Overview => overview(ui, &trades, risk, balance, width),
                        Tab::Analysis => analysis(ui, &trades, risk, width),
                        Tab::Trades => {
                            let (removed, go_to) = trade_list(ui, &trades, width);
                            if let Some(uid) = removed {
                                state.delete_trade(uid);
                            }
                            if go_to.is_some() {
                                state.dashboard.go_to = go_to;
                            }
                        }
                        Tab::Calendar => {
                            calendar(ui, &mut state.dashboard.month, &trades, risk, balance, width);
                        }
                        Tab::Coach => coach(ui, state, &trades, risk, width),
                    }
                });
        });
    confirm_reset(ui.ctx(), state);
}

fn selected(state: &BacktestState) -> Vec<&TradeRecord> {
    let filter = &state.dashboard;
    let mut trades: Vec<&TradeRecord> = state
        .journal
        .trades
        .iter()
        .filter(|trade| filter.run.is_none_or(|run| trade.run_id == run))
        .filter(|trade| match filter.side {
            1 => trade.side == Side::Long,
            2 => trade.side == Side::Short,
            _ => true,
        })
        .filter(|trade| filter.symbol.as_ref().is_none_or(|symbol| *symbol == trade.symbol))
        .filter(|trade| filter.session.is_none_or(|session| session == trade.session))
        .collect();
    trades.sort_by_key(|trade| (trade.exit_ms, trade.uid));
    trades
}

// MARK: Header

fn header(ui: &mut Ui, state: &mut BacktestState, trades: &[&TradeRecord]) {
    let height = 44.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(MARGIN, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.spacing_mut().item_spacing = vec2(8.0, 0.0);
    // A narrow window drops the title first (the panel beside says Backtest), then tightens the
    // tabs, so the tabs never run under the buttons at the right.
    let room = row.max_rect().width();
    if room >= 860.0 {
        row.label(kit::text("Backtest", size::HEADLINE, SEMIBOLD, theme::text_primary()));
        row.add_space(12.0);
    }
    let tabs = [
        kit::TabItem {
            value: Tab::Overview,
            title: "Panoramica",
            icon: Icon::ChartUptrend,
            count: 0,
        },
        kit::TabItem {
            value: Tab::Analysis,
            title: "Analisi",
            icon: Icon::BarChart,
            count: 0,
        },
        kit::TabItem {
            value: Tab::Trades,
            title: "Operazioni",
            icon: Icon::List,
            count: trades.len(),
        },
        kit::TabItem {
            value: Tab::Calendar,
            title: "Calendario",
            icon: Icon::Calendar,
            count: 0,
        },
        kit::TabItem {
            value: Tab::Coach,
            title: "Coach",
            icon: Icon::Target,
            count: 0,
        },
    ];
    let tabs_id = row.scope_id().with("tabs");
    if room >= 720.0 {
        kit::tab_bar_slim(&mut row, tabs_id, &tabs, &mut state.dashboard.tab);
    } else {
        kit::tab_bar_tight(&mut row, tabs_id, &tabs, &mut state.dashboard.tab);
    }
    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
        if panel_header::glyph_response(ui, ui.scope_id().with("backtest_dashboard_close"), Icon::Xmark, false, "Chiudi")
            .clicked()
        {
            state.dashboard.open = false;
        }
        if !state.journal.trades.is_empty()
            && panel_header::glyph_response(ui, ui.scope_id().with("backtest_dashboard_reset"),
                Icon::Trash,
                false,
                "Azzera storico: cancella tutte le operazioni salvate",
            )
            .clicked()
        {
            state.dashboard.confirm_reset = true;
        }
        if !trades.is_empty()
            && panel_header::glyph_response(ui, ui.scope_id().with("backtest_dashboard_export"),
                Icon::Download,
                false,
                "Esporta CSV in Download (con i filtri scelti)",
            )
            .clicked()
        {
            state.dashboard.notice = Some(export(trades));
        }
        if let Some(notice) = &state.dashboard.notice {
            ui.add_space(8.0);
            ui.label(kit::text(notice, size::CAPTION, REGULAR, theme::text_secondary()));
        }
    });
}

fn export(trades: &[&TradeRecord]) -> String {
    let Some(home) = std::env::var_os("HOME") else {
        return "Cartella Download non trovata".to_owned();
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let path = std::path::PathBuf::from(home)
        .join("Downloads")
        .join(format!("backtest-{stamp}.csv"));
    match std::fs::write(&path, Journal::csv(trades)) {
        Ok(()) => format!("Salvato in Download: {}", path.file_name().unwrap_or_default().to_string_lossy()),
        Err(error) => format!("Non salvato: {error}"),
    }
}

fn confirm_reset(ctx: &egui::Context, state: &mut BacktestState) {
    if !state.dashboard.confirm_reset {
        return;
    }
    let answer = kit::confirm(
        ctx,
        Id::unique("backtest_reset_confirm"),
        &kit::Confirm {
            icon: Icon::Trash,
            title: "Azzerare lo storico del backtest?",
            message: "Tutte le operazioni e i backtest salvati vengono cancellati. La checklist e \
                      le impostazioni restano.",
            destructive: "Azzera",
        },
    );
    match answer {
        Some(kit::ConfirmOutcome::Confirmed) => {
            state.reset_history();
            state.dashboard.run = None;
            state.dashboard.confirm_reset = false;
            state.dashboard.notice = Some("Storico azzerato".to_owned());
        }
        Some(kit::ConfirmOutcome::Cancelled) => state.dashboard.confirm_reset = false,
        None => {}
    }
}

/// The filters on one row, with what they select said at the right.
/// The filters, in one row that wraps onto a second in a narrow window.
fn filters(ui: &mut Ui, state: &mut BacktestState, trades: &[&TradeRecord]) {
    let width = ui.available_width() - MARGIN * 2.0;
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: MARGIN as i8,
            right: MARGIN as i8,
            top: 0,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(width);
            ui.horizontal_wrapped(|row| {
                row.spacing_mut().item_spacing = vec2(8.0, 8.0);
                filter_pickers(row, state, trades);
            });
        });
}

fn filter_pickers(mut row: &mut Ui, state: &mut BacktestState, trades: &[&TradeRecord]) {
    let journal = &state.journal;
    let filter = &mut state.dashboard;

    // The backtest: every one, or one run.
    let runs = journal.runs_with_trades();
    let mut labels = vec!["Tutti i backtest".to_owned()];
    labels.extend(runs.iter().map(|run| {
        if run.saved { run.label() } else { format!("{} (in corso)", run.label()) }
    }));
    let current = filter
        .run
        .and_then(|id| runs.iter().position(|run| run.id == id))
        .map_or(0, |index| index + 1);
    if let Some(index) = kit::menu_picker_fitted(&mut row, 120.0, &labels, current, true) {
        filter.run = index.checked_sub(1).map(|index| runs[index].id);
    }

    let sides = ["Long e Short".to_owned(), "Solo Long".to_owned(), "Solo Short".to_owned()];
    if let Some(index) = kit::menu_picker_fitted(&mut row, 100.0, &sides, filter.side, true) {
        filter.side = index;
    }

    let mut sessions = vec!["Tutte le sessioni".to_owned()];
    sessions.extend(Session::ALL.iter().map(|session| session.label().to_owned()));
    let current = filter
        .session
        .and_then(|session| Session::ALL.iter().position(|s| *s == session))
        .map_or(0, |index| index + 1);
    if let Some(index) = kit::menu_picker_fitted(&mut row, 100.0, &sessions, current, true) {
        filter.session = index.checked_sub(1).map(|index| Session::ALL[index]);
    }

    let mut symbols: Vec<String> = Vec::new();
    for trade in &journal.trades {
        if !symbols.contains(&trade.symbol) {
            symbols.push(trade.symbol.clone());
        }
    }
    if symbols.len() > 1 || filter.symbol.is_some() {
        let mut labels = vec!["Tutti i simboli".to_owned()];
        labels.extend(symbols.iter().cloned());
        let current = filter
            .symbol
            .as_ref()
            .and_then(|symbol| symbols.iter().position(|s| s == symbol))
            .map_or(0, |index| index + 1);
        if let Some(index) = kit::menu_picker_fitted(&mut row, 100.0, &labels, current, true) {
            filter.symbol = index.checked_sub(1).map(|index| symbols[index].clone());
        }
    }

    // The span the trades cover, at the right when the row has room for it.
    let span = match (trades.first(), trades.last()) {
        (Some(first), Some(last)) => format!(
            "{} operazioni · dal {} al {}",
            trades.len(),
            session::local_text(first.entry_ms),
            session::local_text(last.exit_ms)
        ),
        _ => return,
    };
    let galley = kit::galley(row, &span, size::CAPTION, REGULAR, theme::text_tertiary(), f32::INFINITY);
    if row.available_size_before_wrap().x >= galley.size().x + 16.0 {
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(kit::text(span, size::CAPTION, REGULAR, theme::text_tertiary()));
        });
    }
}

fn empty(ui: &mut Ui, state: &BacktestState) {
    let filtered = !state.journal.trades.is_empty();
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(kit::text(
            if filtered {
                "Nessuna operazione con questi filtri"
            } else {
                "Ancora nessuna operazione chiusa"
            },
            size::BODY,
            MEDIUM,
            theme::text_primary(),
        ));
        ui.add_space(6.0);
        ui.label(kit::text(
            if filtered {
                "Cambia backtest, lato, sessione o simbolo qui sopra."
            } else {
                "Avvia il replay e disegna una posizione Long o Short: ogni trade che tocca TP, SL \
                 o break-even finisce qui."
            },
            size::CALLOUT,
            REGULAR,
            theme::text_secondary(),
        ));
    });
}

// MARK: Overview

fn overview(ui: &mut Ui, trades: &[&TradeRecord], risk: f64, balance: f64, width: f32) {
    let summary = stats::summary(trades, risk);
    figures(ui, &summary, risk, balance, width);
    ui.add_space(SECTION);
    let side = 300.0f32.min(width * 0.32);
    let chart = width - side - 32.0;
    let height = 236.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(32.0, 0.0);
        ui.allocate_ui_with_layout(vec2(chart, height), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(chart);
            section_title(ui, "Curva di equity", "in R, trade dopo trade");
            ui.add_space(8.0);
            widgets::equity_chart(ui, vec2(chart, height - 28.0), &stats::equity_curve(trades));
        });
        ui.allocate_ui_with_layout(vec2(side, height), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(side);
            details(ui, trades, &summary, side);
        });
    });
}

/// The headline figures as numbers on the panel: name, value, what it compares to.
fn figures(ui: &mut Ui, summary: &Summary, risk: f64, balance: f64, width: f32) {
    let pf_color = match summary.profit_factor {
        Some(pf) if pf >= 1.0 => widgets::up(),
        Some(_) => widgets::down(),
        None => theme::text_primary(),
    };
    let items: [(&str, String, Color32, String); 6] = [
        (
            "Risultato netto",
            widgets::r_text(summary.net_r),
            widgets::result_color(summary.net_r),
            format!(
                "{} · {}",
                widgets::signed_percent(summary.net_percent),
                widgets::money_text(balance * summary.net_percent / 100.0, true),
            ),
        ),
        (
            "Winrate",
            widgets::percent_text(summary.win_rate),
            theme::text_primary(),
            format!("{} vinti · {} persi · {} BE", summary.wins, summary.losses, summary.break_evens),
        ),
        (
            "Profit factor",
            widgets::pf_text(summary.profit_factor),
            pf_color,
            "R vinti su R persi".to_owned(),
        ),
        (
            "Max drawdown",
            format!("{:.2}R", summary.max_drawdown),
            if summary.max_drawdown > 0.0 { widgets::down() } else { theme::text_primary() },
            format!(
                "≈ {:.1}% · {}",
                summary.max_drawdown * risk,
                widgets::money_text(-stats::money(summary.max_drawdown, balance, risk), true),
            ),
        ),
        (
            "Expectancy",
            summary.expectancy.map_or("—".to_owned(), widgets::r_text),
            widgets::result_color(summary.expectancy.unwrap_or(0.0)),
            "media per trade".to_owned(),
        ),
        (
            "Operazioni",
            summary.trades.to_string(),
            theme::text_primary(),
            format!("pips netti {}", widgets::pips_text(summary.net_pips)),
        ),
    ];
    // Six on one row where each has room for its note, else two rows of three.
    let per_row = if width >= FIGURE_MIN * items.len() as f32 { items.len() } else { 3 };
    let cell = width / per_row as f32;
    for row in items.chunks(per_row) {
        let (rect, response) = ui.allocate_exact_size(vec2(width, FIGURE_HEIGHT), Sense::hover());
        for (index, (title, value, color, note)) in row.iter().enumerate() {
            let left = rect.left() + cell * index as f32 + if index == 0 { 0.0 } else { 16.0 };
            if index > 0 {
                let x = rect.left() + cell * index as f32;
                ui.painter().line_segment(
                    [pos2(x, rect.top() + 4.0), pos2(x, rect.bottom() - 4.0)],
                    Stroke::new(1.0, theme::card_border(false)),
                );
            }
            let room = rect.left() + cell * (index + 1) as f32 - left - 8.0;
            widgets::paint_text(ui, pos2(left, rect.top()), Align2::LEFT_TOP, title, size::CAPTION + 1.0, REGULAR, theme::text_secondary());
            widgets::paint_text(ui, pos2(left, rect.top() + 17.0), Align2::LEFT_TOP, value, 22.0, MEDIUM, *color);
            widgets::paint_text_within(ui, pos2(left, rect.bottom()), Align2::LEFT_BOTTOM, note, size::CAPTION + 1.0, REGULAR, theme::text_secondary(), room);
        }
        response.on_hover_text(format!(
            "Conto simulato di {}, rischio {risk}% a trade",
            widgets::money_text(balance, false)
        ));
        ui.add_space(if per_row < items.len() { 14.0 } else { 0.0 });
    }
}

const MONTHS: [&str; 12] = [
    "Gennaio", "Febbraio", "Marzo", "Aprile", "Maggio", "Giugno", "Luglio", "Agosto",
    "Settembre", "Ottobre", "Novembre", "Dicembre",
];

/// Custom build: the performance calendar, one month at a time: every day a trade closed on,
/// green or red with its R, money and trades, and each week's total at the right.
fn calendar(
    ui: &mut Ui,
    month: &mut Option<jiff::civil::Date>,
    trades: &[&TradeRecord],
    risk: f64,
    balance: f64,
    width: f32,
) {
    let days = stats::by_day(trades);
    let Some(last) = days.last() else {
        return;
    };
    let first = month.unwrap_or_else(|| last.date.first_of_month());
    let in_month: Vec<&stats::Day> = days
        .iter()
        .filter(|day| day.date.first_of_month() == first)
        .collect();
    let total_r: f64 = in_month.iter().map(|day| day.r).sum();
    let count: usize = in_month.iter().map(|day| day.trades).sum();
    let green = in_month.iter().filter(|day| day.r > 0.0).count();
    let red = in_month.iter().filter(|day| day.r < 0.0).count();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if widgets::flat_button(ui, "◀", Some(30.0), true, None).clicked() {
            *month = first.checked_sub(jiff::ToSpan::months(1)).ok();
        }
        ui.label(kit::text(
            format!("{} {}", MONTHS[(first.month() - 1) as usize], first.year()),
            size::HEADLINE,
            SEMIBOLD,
            theme::text_primary(),
        ));
        if widgets::flat_button(ui, "▶", Some(30.0), true, None).clicked() {
            *month = first.checked_add(jiff::ToSpan::months(1)).ok();
        }
        if widgets::flat_button(ui, "Ultimo mese", None, month.is_some(), None).clicked() {
            *month = None;
        }
        ui.add_space(12.0);
        ui.label(kit::text(
            format!(
                "{} · {} · {} operazioni · {} giorni verdi, {} rossi",
                widgets::r_text(total_r),
                widgets::money_text(stats::money(total_r, balance, risk), true),
                count,
                green,
                red
            ),
            size::CALLOUT,
            MEDIUM,
            widgets::result_color(total_r),
        ));
    });
    ui.add_space(12.0);

    let columns = 8.0;
    let gap = 4.0;
    let cell_w = (width - gap * (columns - 1.0)) / columns;
    let cell_h = 62.0;
    let titles = ["Lun", "Mar", "Mer", "Gio", "Ven", "Sab", "Dom", "Settimana"];
    let (head, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    for (index, title) in titles.iter().enumerate() {
        let left = head.left() + index as f32 * (cell_w + gap);
        widgets::paint_text(ui, pos2(left + 6.0, head.center().y), Align2::LEFT_CENTER, title, size::CAPTION, REGULAR, theme::text_secondary());
    }
    ui.add_space(4.0);

    // Monday of the week the month starts in.
    let lead = first.weekday().to_monday_zero_offset() as i64;
    let mut day = first.checked_sub(jiff::ToSpan::days(lead)).unwrap_or(first);
    let next_month = first.checked_add(jiff::ToSpan::months(1)).unwrap_or(first);
    while day < next_month {
        let (row, _) = ui.allocate_exact_size(vec2(width, cell_h), Sense::hover());
        let mut week_r = 0.0;
        let mut week_trades = 0;
        for column in 0..7 {
            let rect = Rect::from_min_size(
                pos2(row.left() + column as f32 * (cell_w + gap), row.top()),
                vec2(cell_w, cell_h),
            );
            let shown = day.first_of_month() == first;
            let found = days.iter().find(|item| item.date == day).filter(|_| shown);
            if let Some(item) = found {
                week_r += item.r;
                week_trades += item.trades;
            }
            day_cell(ui, rect, day, shown, found, risk, balance);
            day = day.tomorrow().unwrap_or(day);
        }
        let rect = Rect::from_min_size(
            pos2(row.left() + 7.0 * (cell_w + gap), row.top()),
            vec2(cell_w, cell_h),
        );
        let painter = ui.painter();
        painter.rect_filled(rect, 6.0, kit::primary(0.05));
        if week_trades > 0 {
            widgets::paint_text(ui, pos2(rect.left() + 8.0, rect.center().y - 2.0), Align2::LEFT_BOTTOM, &widgets::r_text(week_r), size::CALLOUT, MEDIUM, widgets::result_color(week_r));
            widgets::paint_text(ui, pos2(rect.left() + 8.0, rect.center().y + 2.0), Align2::LEFT_TOP, &format!("{} · {} trade", widgets::money_text(stats::money(week_r, balance, risk), true), week_trades), size::CAPTION, REGULAR, theme::text_secondary());
        }
        ui.add_space(gap);
    }
}

fn day_cell(
    ui: &mut Ui,
    rect: Rect,
    date: jiff::civil::Date,
    shown: bool,
    found: Option<&stats::Day>,
    risk: f64,
    balance: f64,
) {
    let painter = ui.painter();
    let fill = match found {
        Some(item) if item.r > 0.005 => widgets::up().gamma_multiply(0.18),
        Some(item) if item.r < -0.005 => widgets::down().gamma_multiply(0.18),
        Some(_) => kit::primary(0.10),
        None if shown => kit::primary(0.035),
        None => Color32::TRANSPARENT,
    };
    painter.rect_filled(rect, 6.0, fill);
    if !shown {
        return;
    }
    widgets::paint_text(ui, rect.left_top() + vec2(7.0, 5.0), Align2::LEFT_TOP, &date.day().to_string(), size::CAPTION, REGULAR, theme::text_tertiary());
    let Some(item) = found else {
        return;
    };
    widgets::paint_text(ui, pos2(rect.left() + 7.0, rect.center().y + 3.0), Align2::LEFT_CENTER, &widgets::r_text(item.r), size::CALLOUT, MEDIUM, widgets::result_color(item.r));
    widgets::paint_text(
        ui,
        pos2(rect.left() + 7.0, rect.bottom() - 5.0),
        Align2::LEFT_BOTTOM,
        &format!(
            "{} · {} trade",
            widgets::money_text(stats::money(item.r, balance, risk), true),
            item.trades,
        ),
        size::CAPTION,
        REGULAR,
        theme::text_secondary(),
    );
}

/// The figures under the headline ones, as a list of names and values.
fn details(ui: &mut Ui, trades: &[&TradeRecord], summary: &Summary, width: f32) {
    section_title(ui, "Dettagli", "");
    ui.add_space(8.0);
    let count = |kind: &str| trades.iter().filter(|t| t.kind.label() == kind).count();
    let partials = trades.iter().filter(|t| !t.partials.is_empty()).count();
    let rows = [
        ("Media vincita", summary.avg_win.map_or("—".to_owned(), widgets::r_text), widgets::up()),
        ("Media perdita", summary.avg_loss.map_or("—".to_owned(), widgets::r_text), widgets::down()),
        (
            "R:R pianificato",
            summary.avg_planned_rr.map_or("—".to_owned(), |rr| format!("1 : {rr:.2}")),
            theme::text_primary(),
        ),
        (
            "MFE medio",
            summary.avg_mfe.map_or("—".to_owned(), |r| format!("{r:.2}R")),
            theme::text_primary(),
        ),
        (
            "Serie massime",
            format!("{} vinti · {} persi", summary.longest_win_streak, summary.longest_loss_streak),
            theme::text_primary(),
        ),
        (
            "Durata media",
            summary.avg_hold_ms.map_or("—".to_owned(), widgets::duration_text),
            theme::text_primary(),
        ),
        (
            "Uscite",
            format!(
                "TP {} · SL {} · BE {} · a mano {}",
                count("TP"),
                count("SL") + count("SL in profitto"),
                count("BE"),
                count("Chiuso")
            ),
            theme::text_primary(),
        ),
        ("Con parziali", partials.to_string(), theme::text_primary()),
    ];
    for (name, value, color) in rows {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
        widgets::paint_text(ui, pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, name, size::CALLOUT, REGULAR, theme::text_secondary());
        widgets::paint_text(ui, pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER, &value, size::CALLOUT, MEDIUM, color);
    }
}

fn section_title(ui: &mut Ui, title: &str, note: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        ui.label(kit::text(title, size::BODY, SEMIBOLD, theme::text_primary()));
        if !note.is_empty() {
            ui.label(kit::text(note, size::CAPTION, REGULAR, theme::text_tertiary()));
        }
    });
}

// MARK: Analysis

/// One line of a ranked list: a name, its trades, its win rate on a thin bar, its net R.
struct StatRow {
    label: String,
    dot: Option<Color32>,
    note: Option<&'static str>,
    summary: Summary,
    tip: String,
}

fn stat_rows(ui: &mut Ui, width: f32, title: &str, rows: &[StatRow]) {
    section_title(ui, title, "");
    ui.add_space(4.0);
    let name = width * 0.34;
    let count = width * 0.12;
    let bar = width * 0.30;
    let net = width - name - count - bar;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    let head = |x: f32, align: Align2, text: &str| {
        widgets::paint_text(ui, pos2(x, rect.center().y), align, text, size::CAPTION, REGULAR, theme::text_tertiary());
    };
    head(rect.left() + name + count - 4.0, Align2::RIGHT_CENTER, "Trade");
    head(rect.left() + name + count + 12.0, Align2::LEFT_CENTER, "Winrate");
    head(rect.right(), Align2::RIGHT_CENTER, "Netto");
    for row in rows {
        let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect.expand2(vec2(6.0, 0.0)), 6.0, kit::primary(0.05));
        }
        let y = rect.center().y;
        let mut x = rect.left();
        if let Some(dot) = row.dot {
            painter.circle_filled(pos2(x + 4.0, y), 3.5, dot);
            x += 16.0;
        }
        let s = &row.summary;
        // The name and its note keep clear of the count at their right; the note goes first.
        let count_width = kit::galley(ui, &s.trades.to_string(), size::CALLOUT, REGULAR, theme::text_secondary(), f32::INFINITY).size().x;
        let end = rect.left() + name + count - 4.0 - count_width - 8.0;
        let label = widgets::paint_text_within(ui, pos2(x, y), Align2::LEFT_CENTER, &row.label, size::CALLOUT, REGULAR, theme::text_primary(), end - x);
        if let Some(note) = row.note {
            let at = label.right() + 8.0;
            let needed = kit::galley(ui, note, size::CAPTION, MEDIUM, widgets::up(), f32::INFINITY).size().x;
            if at + needed <= end {
                widgets::paint_text(ui, pos2(at, y), Align2::LEFT_CENTER, note, size::CAPTION, MEDIUM, widgets::up());
            }
        }
        widgets::paint_text(
            ui,
            pos2(rect.left() + name + count - 4.0, y),
            Align2::RIGHT_CENTER,
            &s.trades.to_string(),
            size::CALLOUT,
            REGULAR,
            theme::text_secondary(),
        );
        let meter = Rect::from_min_size(pos2(rect.left() + name + count + 12.0, y - 2.0), vec2(bar - 56.0, 4.0));
        widgets::meter(ui, meter, s.win_rate.unwrap_or(0.0), row.dot.unwrap_or_else(theme::text_secondary));
        widgets::paint_text(
            ui,
            pos2(meter.right() + 8.0, y),
            Align2::LEFT_CENTER,
            &widgets::percent_text(s.win_rate),
            size::CALLOUT,
            REGULAR,
            theme::text_primary(),
        );
        widgets::paint_text(
            ui,
            pos2(rect.left() + name + count + bar + net, y),
            Align2::RIGHT_CENTER,
            &widgets::r_text(s.net_r),
            size::CALLOUT,
            MEDIUM,
            widgets::result_color(s.net_r),
        );
        if !row.tip.is_empty() {
            response.on_hover_text(&row.tip);
        }
    }
}

fn tip_of(name: &str, s: &Summary) -> String {
    format!(
        "{name}: {} trade · winrate {} · PF {} · expectancy {}",
        s.trades,
        widgets::percent_text(s.win_rate),
        widgets::pf_text(s.profit_factor),
        s.expectancy.map_or("—".to_owned(), widgets::r_text)
    )
}

fn analysis(ui: &mut Ui, trades: &[&TradeRecord], risk: f64, width: f32) {
    let gap = 40.0;
    let column = (width - gap * 2.0) / 3.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, 0.0);
        // Sessions and sides.
        ui.allocate_ui_with_layout(vec2(column, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(column);
            let groups = stats::by_session(trades, risk);
            let best = stats::best_session(&groups);
            let rows: Vec<StatRow> = groups
                .iter()
                .map(|group| StatRow {
                    label: group.key.label().to_owned(),
                    dot: Some(widgets::session_color(group.key)),
                    note: (Some(group.key) == best).then_some("migliore"),
                    tip: format!("{} · {}", tip_of(group.key.label(), &group.summary), group.key.hours()),
                    summary: group.summary.clone(),
                })
                .collect();
            stat_rows(ui, column, "Sessioni", &rows);
            ui.add_space(SECTION);
            let rows: Vec<StatRow> = stats::by_side(trades, risk)
                .into_iter()
                .map(|group| {
                    let name = match group.key {
                        Side::Long => "Long",
                        Side::Short => "Short",
                    };
                    StatRow {
                        label: name.to_owned(),
                        dot: None,
                        note: None,
                        tip: tip_of(name, &group.summary),
                        summary: group.summary,
                    }
                })
                .collect();
            stat_rows(ui, column, "Lato", &rows);
        });
        // Days and symbols.
        ui.allocate_ui_with_layout(vec2(column, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(column);
            let rows: Vec<StatRow> = stats::by_weekday(trades, risk)
                .into_iter()
                .filter(|group| group.key < 5 || group.summary.trades > 0)
                .map(|group| StatRow {
                    label: WEEKDAYS[group.key].to_owned(),
                    dot: None,
                    note: None,
                    tip: tip_of(WEEKDAYS[group.key], &group.summary),
                    summary: group.summary,
                })
                .collect();
            stat_rows(ui, column, "Giorni", &rows);
            ui.add_space(SECTION);
            let rows: Vec<StatRow> = stats::by_symbol(trades, risk)
                .into_iter()
                .take(6)
                .map(|group| StatRow {
                    tip: tip_of(&group.key, &group.summary),
                    label: group.key,
                    dot: None,
                    note: None,
                    summary: group.summary,
                })
                .collect();
            stat_rows(ui, column, "Simboli", &rows);
        });
        // Hours and the spread of results.
        ui.allocate_ui_with_layout(vec2(column, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(column);
            hours(ui, trades, risk, column);
            ui.add_space(SECTION);
            distribution(ui, trades, column);
        });
    });
}

fn hours(ui: &mut Ui, trades: &[&TradeRecord], risk: f64, width: f32) {
    section_title(ui, "Ore", "ora italiana, dall'entrata");
    ui.add_space(8.0);
    let cells: Vec<(f64, usize, String)> = stats::by_hour(trades, risk)
        .into_iter()
        .map(|group| {
            let s = group.summary;
            (
                s.net_r,
                s.trades,
                format!(
                    "{:02}:00 · {} trade · winrate {} · {}",
                    group.key,
                    s.trades,
                    widgets::percent_text(s.win_rate),
                    widgets::r_text(s.net_r)
                ),
            )
        })
        .collect();
    widgets::hour_heat(ui, vec2(width, 28.0), &cells);
    // Every third hour named under its cell.
    let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    let slot = width / 24.0;
    for hour in (0..24).step_by(3) {
        widgets::paint_text(
            ui,
            pos2(rect.left() + slot * (hour as f32 + 0.5), rect.bottom()),
            Align2::CENTER_BOTTOM,
            &format!("{hour:02}"),
            size::CAPTION,
            REGULAR,
            theme::text_tertiary(),
        );
    }
}

fn distribution(ui: &mut Ui, trades: &[&TradeRecord], width: f32) {
    section_title(ui, "Risultati", "trade per R, a passi di 0.5R");
    ui.add_space(8.0);
    let histogram = stats::r_histogram(trades);
    let last = histogram.len() - 1;
    let columns: Vec<Column> = histogram
        .iter()
        .enumerate()
        .map(|(index, (edge, count))| {
            let whole = edge.fract().abs() < 1e-9;
            let label = if index == last {
                format!("{edge:.0}+")
            } else if whole {
                format!("{edge:.0}")
            } else {
                String::new()
            };
            Column {
                label,
                value: *count as f64,
                top: if *count > 0 { count.to_string() } else { String::new() },
                tip: if index == last {
                    format!("{count} trade da {edge:+.1}R in su")
                } else {
                    format!("{count} trade tra {edge:+.1}R e {:+.1}R", edge + 0.5)
                },
                color: Some(if *edge < -1e-9 {
                    widgets::down()
                } else if *edge < 0.5 - 1e-9 {
                    theme::text_tertiary()
                } else {
                    widgets::up()
                }),
            }
        })
        .collect();
    widgets::columns(ui, vec2(width, 120.0), &columns);
}

// MARK: Trades

/// The columns of the trade list: title, the width its longest value needs, and the order they are
/// left out in when the panel is too narrow for all of them (0 is never left out). What a column
/// left out says is still in the row's tooltip or on the chart.
const TRADE_COLUMNS: [(&str, f32, u8); 14] = [
    ("Entrata", 112.0, 0),
    ("Simbolo", 122.0, 0),
    ("Lato", 54.0, 0),
    ("Sessione", 72.0, 5),
    ("Entry", 76.0, 3),
    ("Uscita", 76.0, 4),
    ("Esito", 92.0, 0),
    ("Parziali", 82.0, 2),
    ("Checklist", 70.0, 1),
    ("R", 68.0, 0),
    ("Pips", 68.0, 0),
    ("Durata", 76.0, 0),
    ("Foto", 44.0, 0),
    ("", 30.0, 0),
];

/// The columns that fit in `width`, by their index, sharing out the room left over.
fn trade_columns(width: f32) -> Vec<(usize, f32)> {
    let needed = |left_out: u8| -> f32 {
        TRADE_COLUMNS
            .iter()
            .filter(|(_, _, order)| *order == 0 || *order > left_out)
            .map(|(_, width, _)| width)
            .sum()
    };
    let left_out = (0..=5).find(|left_out| needed(*left_out) <= width).unwrap_or(5);
    let scale = width / needed(left_out);
    TRADE_COLUMNS
        .iter()
        .enumerate()
        .filter(|(_, (_, _, order))| *order == 0 || *order > left_out)
        .map(|(index, (_, width, _))| (index, width * scale))
        .collect()
}

/// The trades, newest first. Returns the trade whose remove button was pressed and the trade
/// whose row was clicked (to see it on the chart).
fn trade_list(ui: &mut Ui, trades: &[&TradeRecord], width: f32) -> (Option<u64>, Option<(String, i64)>) {
    let columns = trade_columns(width);
    let widths: Vec<f32> = columns.iter().map(|(_, width)| *width).collect();
    let titles: Vec<&str> = columns.iter().map(|(column, _)| TRADE_COLUMNS[*column].0).collect();
    widgets::table_header(ui, &widths, &titles);
    let mut removed = None;
    let mut go_to = None;
    for trade in trades.iter().rev() {
        let (side, side_color) = match trade.side {
            Side::Long => ("Long", widgets::up()),
            Side::Short => ("Short", widgets::down()),
        };
        let partials = if trade.partials.is_empty() {
            "—".to_owned()
        } else {
            trade
                .partials
                .iter()
                .map(|part| format!("{:.0}%", part.fraction * 100.0))
                .collect::<Vec<_>>()
                .join(" + ")
        };
        let checklist = trade
            .checklist
            .map_or("—".to_owned(), |mark| format!("{}/{}", mark.done, mark.of));
        let mut cells = [
                Cell::plain(session::local_text(trade.entry_ms)),
                Cell::plain(format!("{} {}", custom::shown(&trade.symbol), trade.timeframe)),
                Cell::colored(side, side_color),
                Cell::dim(trade.session.short()),
                Cell::dim(super::panel::trim(trade.entry)),
                Cell::dim(super::panel::trim(trade.exit)),
                Cell::plain(format!(
                    "{}{}",
                    trade.kind.label(),
                    if trade.break_even && trade.kind.label() != "BE" { " · BE" } else { "" }
                )),
                Cell::dim(partials),
                Cell::dim(checklist),
                Cell::colored(widgets::r_text(trade.r), widgets::result_color(trade.r)),
                Cell::colored(widgets::pips_text(trade.pips), widgets::result_color(trade.pips)),
                Cell::dim(widgets::duration_text(trade.exit_ms - trade.entry_ms)),
                Cell::plain(""),
                Cell::plain(""),
        ]
        .map(Some);
        let shown: Vec<Cell> = columns.iter().filter_map(|(column, _)| cells[*column].take()).collect();
        let row = widgets::table_row(ui, &widths, &shown, None, false);
        // A click on the row (not on its photo or remove button) shows the trade on the chart.
        let buttons = widths[widths.len() - 1] + widths[widths.len() - 2];
        let body = Rect::from_min_max(row.rect.min, pos2(row.rect.right() - buttons, row.rect.bottom()));
        if ui
            .interact(body, ui.scope_id().with(("go_to", trade.uid)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            go_to = Some((trade.symbol.clone(), trade.entry_ms));
        }
        // A remove button at the row's end, shown under the pointer.
        let last = widths[widths.len() - 1];
        let button = Rect::from_center_size(pos2(row.rect.right() - last / 2.0, row.rect.center().y), vec2(20.0, 20.0));
        let response = ui.interact(button, ui.scope_id().with(("remove", trade.uid)), Sense::click());
        if row.hovered() || response.hovered() {
            let color = if response.hovered() { widgets::down() } else { theme::text_tertiary() };
            crate::ui::icons::paint(ui.painter(), Rect::from_center_size(button.center(), vec2(12.0, 12.0)), Icon::Xmark, color);
        }
        if response.on_hover_text("Togli dal backtest").clicked() {
            removed = Some(trade.uid);
        }
        // The picture of the chart as the trade closed, opened in the image viewer.
        if let Some(name) = trade.screenshot.as_deref() {
            let column = widths[widths.len() - 2];
            let photo = Rect::from_center_size(
                pos2(row.rect.right() - last - column / 2.0, row.rect.center().y),
                vec2(20.0, 20.0),
            );
            let response = ui
                .interact(photo, ui.scope_id().with(("photo", trade.uid)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let color = if response.hovered() { theme::text_primary() } else { theme::text_secondary() };
            crate::ui::icons::paint(ui.painter(), Rect::from_center_size(photo.center(), vec2(13.0, 13.0)), Icon::Camera, color);
            if response.on_hover_text("Apri lo screenshot del trade").clicked() {
                crate::backtest::journal::Journal::open_screenshot(name);
            }
        }
        let parts = trade
            .partials
            .iter()
            .map(|part| format!("{:.0}% a {}", part.fraction * 100.0, widgets::r_text(part.r)))
            .collect::<Vec<_>>()
            .join(", ");
        row.on_hover_text(format!(
            "{} · Entry {} · Uscita {}\nStop {} · Target {} · R:R {:.2} · MFE {:.2}R · MAE {:.2}R · uscita {}{}",
            trade.session.label(),
            super::panel::trim(trade.entry),
            super::panel::trim(trade.exit),
            super::panel::trim(trade.stop),
            super::panel::trim(trade.target),
            trade.planned_rr,
            trade.mfe_r,
            trade.mae_r,
            session::local_text(trade.exit_ms),
            if parts.is_empty() { String::new() } else { format!(" · parziali {parts}") }
        ) + &if trade.checked.is_empty() {
            String::new()
        } else {
            format!("\nChecklist: {}", trade.checked.join(", "))
        } + &match &trade.news {
            Some(news) if !news.is_empty() => format!("\nNews ad alto impatto vicino all'entrata: {}", news.join(", ")),
            Some(_) => "\nNessuna news ad alto impatto vicino all'entrata".to_owned(),
            None => String::new(),
        } + "\nClic sulla riga: mostra il trade sul grafico");
    }
    (removed, go_to)
}

// MARK: Coach

fn coach(ui: &mut Ui, state: &mut BacktestState, trades: &[&TradeRecord], risk: f64, width: f32) {
    let side = 320.0f32.min(width * 0.34);
    let gap = 40.0;
    let main = width - side - gap;
    let advice = state.dashboard.coach.get(trades, risk).to_vec();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, 0.0);
        ui.allocate_ui_with_layout(vec2(main, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(main);
            section_title(ui, "Cosa dicono i tuoi trade", "con i filtri scelti");
            ui.add_space(8.0);
            if advice.is_empty() {
                ui.label(kit::text(
                    "Niente da segnalare per ora.",
                    size::CALLOUT,
                    REGULAR,
                    theme::text_secondary(),
                ));
            }
            ui.spacing_mut().item_spacing.y = 8.0;
            let column = if advice.len() == 1 { main } else { (main - 12.0) / 2.0 };
            for pair in advice.chunks(2) {
                let height = pair
                    .iter()
                    .map(|item| widgets::insight_height(ui, column, item))
                    .fold(0.0, f32::max);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for item in pair {
                        widgets::insight_at_least(ui, column, item, height);
                    }
                });
            }
        });
        ui.allocate_ui_with_layout(vec2(side, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(side);
            let rows: Vec<StatRow> = stats::by_checklist(trades, risk)
                .into_iter()
                .filter(|group| group.summary.trades > 0)
                .map(|group| StatRow {
                    label: group.key.label().to_owned(),
                    dot: None,
                    note: None,
                    tip: tip_of(group.key.label(), &group.summary),
                    summary: group.summary,
                })
                .collect();
            stat_rows(ui, side, &state.journal.strategy.name.clone(), &rows);
            ui.add_space(8.0);
            widgets::wrapped(
                ui,
                kit::text(
                    "A ogni TP, SL o break-even del replay spunti i punti della checklist \
                     rispettati.",
                    size::CAPTION,
                    REGULAR,
                    theme::text_tertiary(),
                ),
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::{TRADE_COLUMNS, trade_columns};

    #[test]
    fn a_narrow_list_leaves_columns_out_instead_of_squeezing_them() {
        assert_eq!(trade_columns(1200.0).len(), TRADE_COLUMNS.len());
        for width in [680.0, 760.0, 900.0, 1100.0] {
            let columns = trade_columns(width);
            let total: f32 = columns.iter().map(|(_, width)| width).sum();
            assert!((total - width).abs() < 0.5, "{width}: fills the row");
            for (index, given) in &columns {
                assert!(*given >= TRADE_COLUMNS[*index].1 - 0.01, "{width}: {index} is squeezed");
            }
        }
    }
}
