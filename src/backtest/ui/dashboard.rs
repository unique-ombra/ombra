//! Custom build: the backtest's page: it takes the place of the charts while it is open. A header
//! with three tabs, the backtest and the filters, then one tab at a time: the summary (the result,
//! the equity line, the one thing the trades say loudest, where and when they are won), the trades
//! and the calendar.
//!
//! The result comes first and alone in size; colour only for what is won and lost. What few people
//! look at every time (hours, symbols, sides, the spread) waits folded at the foot of the summary.

use degenview_market_core::market::custom;
use super::widgets::{self, Bar, Column};
use crate::backtest::insights;
use crate::backtest::language::{Language, say};
use crate::backtest::manage::{self, Certainty};
use crate::backtest::journal::{Journal, Room, TradeRecord};
use crate::backtest::session::{self, Session, WEEKDAYS};
use crate::backtest::stats::{self, Summary};
use crate::backtest::trade::ExitKind;
use crate::backtest::BacktestState;
use crate::model::forecast::position::Side;
use crate::service::shared_balance::room::Share;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use std::collections::HashSet;
use eframe::egui::{self, Align2, Color32, Id, Rect, Sense, Stroke, Ui, pos2, vec2};

const HEADER: f32 = 54.0;
/// The side margin of the header, and the least one of the page.
const MARGIN: f32 = 28.0;
/// The page is no wider than this: a line of figures stays one glance.
const PAGE: f32 = 1240.0;
/// Between blocks.
const SECTION: f32 = 36.0;
/// One row of a list.
const ROW: f32 = 28.0;
const TRADE_ROW: f32 = 38.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Summary,
    Trades,
    Calendar,
}

impl Tab {
    const ALL: [(Self, &'static str); 3] = [
        (Self::Summary, "Summary"),
        (Self::Trades, "Trades"),
        (Self::Calendar, "Calendar"),
    ];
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
    confirm_reset: bool,
    /// What the last export or reset said.
    notice: Option<String>,
    coach: insights::Cached,
    /// How to manage the trades: break-even, partials, exits.
    manager: manage::Coach,
    /// The findings after the first are unfolded.
    more_advice: bool,
    /// The analyses at the foot of the summary are unfolded.
    more_analysis: bool,
    /// The trade whose details are unfolded.
    trade: Option<u64>,
    /// The month the calendar shows (its first day); `None` for the last trade's.
    month: Option<jiff::civil::Date>,
    /// Whose trades are shown: `None` for mine, else a friend's in a room.
    pub friend: Option<(String, u64)>,
    /// A trade to be drawn on a chart, for the workspace to take one there.
    pub go_to: Option<Box<TradeRecord>>,
    /// Trades to be looked at again one after the other, in the order they were taken, from the one
    /// at this place.
    pub go_through: Option<(Vec<TradeRecord>, usize)>,
}

impl DashboardState {
    /// Opens the page on tab `index` with everything unfolded, for the pictures.
    #[cfg(test)]
    pub fn show_tab(&mut self, index: usize, unfolded: bool) {
        self.open = true;
        self.tab = Tab::ALL[index.min(2)].0;
        self.more_advice = unfolded;
        self.more_analysis = unfolded;
        self.trade = unfolded.then_some(50);
    }

    fn filters_on(&self) -> usize {
        usize::from(self.side != 0) + usize::from(self.symbol.is_some()) + usize::from(self.session.is_some())
    }
}

/// The page, on all the room the charts leave it.
pub fn show(ui: &mut Ui, state: &mut BacktestState) {
    state.journal.refresh();
    // A room gone from the journal takes its friends with it.
    if state.dashboard.friend.is_some() && friend_shown(state).is_none() {
        state.dashboard.friend = None;
    }
    let owned: Vec<TradeRecord> = selected(state).into_iter().cloned().collect();
    let trades: Vec<&TradeRecord> = owned.iter().collect();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    header(ui, state, &trades);
    let mine = state.journal.settings.risk_percent;
    let (risk, balance) = match (friend_shown(state), state.dashboard.run) {
        (Some((room, share)), _) => (share.risk.unwrap_or(mine), room.start()),
        (None, Some(run)) => (mine, state.journal.start_of(run)),
        (None, None) => (mine, state.journal.settings.balance),
    };
    let tested = tested(state);
    egui::ScrollArea::vertical()
        .id_salt("backtest_dashboard_body")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let room = ui.available_width();
            let width = (room - MARGIN * 2.0).min(PAGE);
            let side = (room - width) / 2.0;
            ui.add_space(36.0);
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    whose(ui, state, tested, width);
                    look_again(ui, state, &trades);
                    if trades.is_empty() {
                        empty(ui, state);
                        return;
                    }
                    match state.dashboard.tab {
                        Tab::Summary => summary_page(ui, state, &trades, tested, risk, balance, width),
                        Tab::Trades => trade_list(ui, state, &trades, width),
                        Tab::Calendar => {
                            calendar(ui, &mut state.dashboard.month, &trades, risk, balance, width);
                        }
                    }
                });
            });
            ui.add_space(36.0);
        });
    confirm_reset(ui.ctx(), state);
    // Esc goes back to the chart, once nothing in front of the page wants it.
    if !state.dashboard.confirm_reset
        && !egui::Popup::is_any_open(ui.ctx())
        && state.closing.is_empty()
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        state.dashboard.open = false;
    }
}

/// The friend whose trades are shown, and the room they share with me.
fn friend_shown(state: &BacktestState) -> Option<(&Room, &Share)> {
    let (code, from) = state.dashboard.friend.as_ref()?;
    let room = state.journal.room(code)?;
    Some((room, room.friends.iter().find(|friend| friend.from == *from)?))
}

/// Everyone a statistic can be read of, with what to call them: the room being played first, then
/// the others, newest first.
fn friends(state: &BacktestState) -> Vec<(String, (String, u64))> {
    let now = state.room_now().map(|(room, _, _)| room.code.as_str());
    let mut rooms: Vec<&Room> = state.journal.rooms.iter().rev().filter(|room| !room.friends.is_empty()).collect();
    rooms.sort_by_key(|room| Some(room.code.as_str()) != now);
    let several = rooms.len() > 1;
    let mut out = Vec::new();
    for room in rooms {
        for (index, friend) in room.friends.iter().enumerate() {
            let mut name = "Friend".to_owned();
            if room.friends.len() > 1 {
                name = format!("{name} {}", index + 1);
            }
            if several {
                name = format!("{name} · room {}", room.code.split('-').next().unwrap_or_default());
            }
            out.push((name, (room.code.clone(), friend.from)));
        }
    }
    out
}

/// The history played in what is shown, whatever the side or the session picked.
fn tested(state: &BacktestState) -> Option<stats::Tested> {
    let filter = &state.dashboard;
    if let Some((room, share)) = friend_shown(state) {
        // An app that does not say how far it got: from the first trade to the last.
        let spans = share.tested.clone().unwrap_or_else(|| {
            let trades = room.book(share.from).unwrap_or_default();
            let start = trades.iter().map(|trade| trade.entry_ms).min();
            start.zip(trades.iter().map(|trade| trade.exit_ms).max()).into_iter().collect()
        });
        return stats::tested(spans);
    }
    let with_trades: HashSet<u64> = state
        .journal
        .trades
        .iter()
        .filter(|trade| filter.symbol.as_ref().is_none_or(|symbol| *symbol == trade.symbol))
        .map(|trade| trade.run_id)
        .collect();
    stats::tested(state.journal.played(|run| match filter.run {
        Some(only) => run.id == only,
        None => with_trades.contains(&run.id),
    }))
}

fn day_text(ms: i64) -> String {
    session::local_date(ms).map_or_else(String::new, |date| {
        format!("{} {} {}", date.day(), &MONTHS[(date.month() - 1) as usize][..3], date.year())
    })
}

fn weeks_text(weeks: f64) -> String {
    if weeks < 1.0 {
        let days = (weeks * 7.0).ceil().max(1.0);
        return if days == 1.0 { "1 day".to_owned() } else { format!("{days:.0} days") };
    }
    format!("{weeks:.1} weeks")
}

/// Over every tab: mine or a friend's, once there is a friend, and the history that was played.
fn whose(ui: &mut Ui, state: &mut BacktestState, tested: Option<stats::Tested>, width: f32) {
    let friends = friends(state);
    if friends.is_empty() && tested.is_none() {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    let mut left = rect.left();
    if !friends.is_empty() {
        let mut row = ui.new_child(
            egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        row.spacing_mut().item_spacing.x = 10.0;
        let shown = state.dashboard.friend.as_ref().and_then(|friend| friends.iter().position(|(_, id)| id == friend));
        let mut pick = None;
        if friends.len() <= 3 {
            let mut labels = vec!["My trades"];
            labels.extend(friends.iter().map(|(name, _)| name.as_str()));
            pick = widgets::segmented(&mut row, &labels, shown.map_or(0, |index| index + 1), 0.0);
        } else {
            let mut labels = vec!["My trades".to_owned()];
            labels.extend(friends.iter().map(|(name, _)| name.clone()));
            pick = kit::menu_picker(&mut row, 220.0, &labels, shown.map_or(0, |index| index + 1), true).or(pick);
        }
        if let Some(index) = pick {
            let filter = &mut state.dashboard;
            filter.friend = index.checked_sub(1).map(|index| friends[index].1.clone());
            // Theirs may be on other pairs and other days.
            (filter.side, filter.symbol, filter.session) = (0, None, None);
            (filter.trade, filter.month, filter.notice) = (None, None, None);
        }
        left = row.min_rect().right() + 20.0;
    }
    if let Some(tested) = tested {
        let mut text = format!(
            "Backtested {} – {} · {}",
            day_text(tested.start_ms),
            day_text(tested.end_ms),
            weeks_text(tested.weeks)
        );
        if tested.parts > 1 {
            text.push_str(&format!(" in {} periods", tested.parts));
        }
        widgets::paint_text_within(ui, pos2(left, rect.center().y), Align2::LEFT_CENTER, &text, size::BODY, REGULAR, theme::text_secondary(), rect.right() - left);
    }
    ui.add_space(24.0);
}

/// The way to see the trades shown on the chart again, one by one.
fn look_again(ui: &mut Ui, state: &mut BacktestState, trades: &[&TradeRecord]) {
    if trades.is_empty() {
        return;
    }
    let lang = state.language();
    let label = if trades.len() == 1 {
        lang.say("Riguarda il trade sul grafico", "Review the trade on the chart").to_owned()
    } else {
        say!(lang, "Riguarda i {} trade sul grafico", "Review the {} trades on the chart", trades.len())
    };
    if widgets::line_button(ui, Some(Icon::Eye), &label, true)
        .on_hover_text(lang.say(
            "Uno alla volta, con la checklist da correggere. Valgono il backtest e i filtri scelti in alto",
            "One at a time, with the checklist to correct. The backtest and filters chosen above apply",
        ))
        .clicked()
    {
        go_through(state, None);
    }
    ui.add_space(24.0);
}

/// Asks for the trades shown to be looked at again, from `first` or the oldest.
fn go_through(state: &mut BacktestState, first: Option<u64>) {
    let mut trades: Vec<TradeRecord> = selected(state).into_iter().cloned().collect();
    trades.sort_by_key(|trade| (trade.entry_ms, trade.uid));
    let at = first.and_then(|uid| trades.iter().position(|trade| trade.uid == uid)).unwrap_or(0);
    state.dashboard.go_through = Some((trades, at));
}

/// The trades shown: mine, or the friend's as far as their app has told them.
fn source(state: &BacktestState) -> &[TradeRecord] {
    match friend_shown(state) {
        Some((room, share)) => room.book(share.from).unwrap_or_default(),
        None => &state.journal.trades,
    }
}

fn selected(state: &BacktestState) -> Vec<&TradeRecord> {
    let filter = &state.dashboard;
    // A backtest is picked among mine only.
    let run = filter.run.filter(|_| filter.friend.is_none());
    let mut trades: Vec<&TradeRecord> = source(state)
        .iter()
        .filter(|trade| run.is_none_or(|run| trade.run_id == run))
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
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme::separator()));
    let inside = rect.shrink2(vec2(MARGIN, 0.0));
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inside)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right.spacing_mut().item_spacing = vec2(8.0, 0.0);
    if widgets::ink_button(&mut right, "Back to the chart", true).on_hover_text("Esc").clicked() {
        state.dashboard.open = false;
    }
    if !source(state).is_empty() {
        more_menu(&mut right, state, trades);
        filter_button(&mut right, state);
        if state.dashboard.friend.is_none() {
            run_picker(&mut right, state);
        }
    }
    let mut left = inside.left();
    // A narrow window drops the title: the tabs say what the page is.
    let taken = right.min_rect().left();
    if taken - left > 420.0 {
        let title = widgets::paint_text(ui, pos2(left, rect.center().y), Align2::LEFT_CENTER, "Backtest", size::HEADLINE + 2.0, REGULAR, theme::text_primary());
        left = title.right() + 40.0;
    }
    for (tab, label) in Tab::ALL {
        let lit = state.dashboard.tab == tab;
        let color = if lit { theme::text_primary() } else { theme::text_secondary() };
        let galley = kit::galley(ui, label, size::BODY, REGULAR, color, f32::INFINITY);
        let cell = Rect::from_min_size(pos2(left, rect.top()), vec2(galley.size().x, HEADER));
        let response = ui.interact(cell.expand2(vec2(10.0, 0.0)), ui.scope_id().with(("backtest_tab", label)), Sense::click());
        let response = crate::ui::accessibility::label(response, label);
        let color = if response.hovered() { theme::text_primary() } else { color };
        ui.painter().galley_with_override_text_color(pos2(left, rect.center().y - galley.size().y / 2.0), galley, color);
        if lit {
            let line = Rect::from_min_max(pos2(cell.left(), rect.bottom() - 2.0), cell.right_bottom());
            ui.painter().rect_filled(line, 0.0, theme::text_primary());
        }
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            state.dashboard.tab = tab;
        }
        left = cell.right() + 28.0;
    }
}

/// The backtest shown: every one, or one run.
fn run_picker(ui: &mut Ui, state: &mut BacktestState) {
    let runs = state.journal.runs_with_trades();
    let mut labels = vec!["All backtests".to_owned()];
    labels.extend(runs.iter().map(|run| {
        if run.saved { run.label() } else { format!("{} (running)", run.label()) }
    }));
    let current = state
        .dashboard
        .run
        .and_then(|id| runs.iter().position(|run| run.id == id))
        .map_or(0, |index| index + 1);
    let ids: Vec<u64> = runs.iter().map(|run| run.id).collect();
    let button = widgets::line_button(ui, Some(Icon::ChevronDown), &shortened(&labels[current]), true);
    // The em space stands in for the check at the end of the current row when measuring.
    let rows: Vec<(&str, Option<&str>)> = labels.iter().map(|label| (label.as_str(), Some("\u{2003}"))).collect();
    kit::fitted_menu_rows(ui, &button, egui::RectAlign::BOTTOM_END, &rows, |ui| {
        egui::ScrollArea::vertical().max_height(kit::MENU_MAX_HEIGHT).show(ui, |ui| {
            for (index, label) in labels.iter().enumerate() {
                let row = kit::MenuRow {
                    current: index == current,
                    reserve_icon: false,
                    ..kit::MenuRow::new(label)
                };
                if kit::menu_row(ui, row).clicked() {
                    state.dashboard.run = index.checked_sub(1).map(|index| ids[index]);
                    ui.close();
                }
            }
        });
    });
}

/// A backtest's name as its button has room for it.
fn shortened(name: &str) -> String {
    const MOST: usize = 28;
    if name.chars().count() <= MOST {
        return name.to_owned();
    }
    name.chars().take(MOST - 1).chain(['…']).collect()
}

/// Side, session and symbol behind one button, which says how many are on.
fn filter_button(ui: &mut Ui, state: &mut BacktestState) {
    let on = state.dashboard.filters_on();
    let label = if on == 0 { "Filters".to_owned() } else { format!("Filters ({on})") };
    let button = widgets::line_button(ui, Some(Icon::Sliders), &label, true);
    let mut symbols: Vec<String> = Vec::new();
    for trade in source(state) {
        if !symbols.contains(&trade.symbol) {
            symbols.push(trade.symbol.clone());
        }
    }
    let filter = &mut state.dashboard;
    const WIDTH: f32 = 300.0;
    kit::menu_popup(&button).width(WIDTH).show(|ui| {
        ui.set_width(WIDTH - 20.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let width = ui.available_width();
        widgets::caption(ui, "Side");
        if let Some(index) = widgets::segmented(ui, &["All", "Long", "Short"], filter.side, width) {
            filter.side = index;
        }
        widgets::caption(ui, "Session");
        let mut labels = vec!["All sessions".to_owned()];
        labels.extend(Session::ALL.iter().map(|session| session.label().to_owned()));
        let current = filter
            .session
            .and_then(|session| Session::ALL.iter().position(|s| *s == session))
            .map_or(0, |index| index + 1);
        if let Some(index) = kit::menu_picker(ui, width, &labels, current, true) {
            filter.session = index.checked_sub(1).map(|index| Session::ALL[index]);
        }
        if symbols.len() > 1 || filter.symbol.is_some() {
            widgets::caption(ui, "Pair");
            let mut labels = vec!["All pairs".to_owned()];
            labels.extend(symbols.iter().map(|symbol| custom::shown(symbol)));
            let current = filter
                .symbol
                .as_ref()
                .and_then(|symbol| symbols.iter().position(|s| s == symbol))
                .map_or(0, |index| index + 1);
            if let Some(index) = kit::menu_picker(ui, width, &labels, current, true) {
                filter.symbol = index.checked_sub(1).map(|index| symbols[index].clone());
            }
        }
        if widgets::flat_button(ui, "Clear filters", Some(width), on > 0, None).clicked() {
            filter.side = 0;
            filter.session = None;
            filter.symbol = None;
            ui.close();
        }
    });
}

fn more_menu(ui: &mut Ui, state: &mut BacktestState, trades: &[&TradeRecord]) {
    // A friend's trades are theirs to change.
    let mine = state.dashboard.friend.is_none();
    let button = widgets::line_button(ui, None, "…", true)
        .on_hover_text(if mine { "Export, checklist, reset" } else { "Export" });
    let rows = ["Export CSV to Downloads", "Edit the checklist", "Reset history…"];
    kit::fitted_menu(ui, &button, egui::RectAlign::BOTTOM_END, if mine { &rows[..] } else { &rows[..1] }, |ui| {
        if kit::menu_item(ui, Icon::Download, rows[0], !trades.is_empty(), false) {
            state.dashboard.notice = Some(export(trades));
            ui.close();
        }
        if !mine {
            return;
        }
        if kit::menu_item(ui, Icon::List, rows[1], true, false) {
            state.editing_strategy = true;
            ui.close();
        }
        kit::menu_separator(ui);
        if kit::menu_item(ui, Icon::Trash, rows[2], true, true) {
            state.dashboard.confirm_reset = true;
            ui.close();
        }
    });
}

fn export(trades: &[&TradeRecord]) -> String {
    let Some(home) = std::env::var_os("HOME") else {
        return "Downloads folder not found".to_owned();
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let path = std::path::PathBuf::from(home)
        .join("Downloads")
        .join(format!("backtest-{stamp}.csv"));
    match std::fs::write(&path, Journal::csv(trades)) {
        Ok(()) => format!("Saved to Downloads: {}", path.file_name().unwrap_or_default().to_string_lossy()),
        Err(error) => format!("Not saved: {error}"),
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
            title: "Reset the backtest history?",
            message: "All trades and saved backtests will be deleted. The checklist and the settings stay.",
            destructive: "Reset",
        },
    );
    match answer {
        Some(kit::ConfirmOutcome::Confirmed) => {
            state.reset_history();
            state.dashboard.run = None;
            state.dashboard.confirm_reset = false;
            state.dashboard.notice = Some("History reset".to_owned());
        }
        Some(kit::ConfirmOutcome::Cancelled) => state.dashboard.confirm_reset = false,
        None => {}
    }
}

fn empty(ui: &mut Ui, state: &BacktestState) {
    let filtered = !source(state).is_empty();
    // A friend who closed trades this computer has not got: said, not shown as none.
    let missing = friend_shown(state).filter(|(room, share)| share.trades > 0 && room.book(share.from).is_none_or(<[_]>::is_empty));
    let (title, note) = match (filtered, state.dashboard.friend.is_some()) {
        (true, _) => ("No trades with these filters", "Change the backtest or the filters above."),
        (false, true) if missing.is_some() => (
            "Your friend's trades are not here yet",
            "They arrive while you are both in the room, once your friend has the latest Ombra.",
        ),
        (false, true) => ("Your friend has closed no trades yet", "Every trade they close in this room ends up here."),
        (false, false) => (
            "No closed trades yet",
            "Start the replay and draw a Long or Short position: every trade that hits TP, SL or break-even ends up here.",
        ),
    };
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(kit::text(
            title,
            size::BODY,
            MEDIUM,
            theme::text_primary(),
        ));
        ui.add_space(6.0);
        ui.label(kit::text(
            note,
            size::CALLOUT,
            REGULAR,
            theme::text_secondary(),
        ));
    });
}

// MARK: Summary

fn summary_page(
    ui: &mut Ui,
    state: &mut BacktestState,
    trades: &[&TradeRecord],
    tested: Option<stats::Tested>,
    risk: f64,
    balance: f64,
    width: f32,
) {
    if let Some(notice) = &state.dashboard.notice {
        ui.label(kit::text(notice, size::CALLOUT, REGULAR, theme::text_secondary()));
        ui.add_space(16.0);
    }
    let summary = stats::summary(trades, risk);
    figures(ui, &summary, tested, risk, balance, width);
    ui.add_space(SECTION);
    widgets::equity_chart(ui, vec2(width, 280.0), &stats::equity_curve(trades));
    ui.add_space(SECTION);
    rule(ui, width);
    ui.add_space(26.0);

    management(ui, state, trades, width);
    ui.add_space(26.0);
    rule(ui, width);
    ui.add_space(26.0);

    let lang = state.language();
    let caption = if state.dashboard.friend.is_some() {
        lang.say("Il consiglio più importante per il tuo amico", "The most important advice for your friend")
    } else {
        lang.say("Il consiglio più importante", "The most important advice")
    };
    let advice = state.dashboard.coach.get(trades, risk, lang).to_vec();
    let checklist = stats::by_checklist(trades, risk);
    let narrow = width < 980.0;
    let gap = 52.0;
    let columns = if narrow {
        let half = (width - gap) / 2.0;
        [width, half, half]
    } else {
        let part = (width - gap * 2.0) / 3.25;
        [part * 1.25, part, part]
    };
    let mut advise = |ui: &mut Ui, width: f32| {
        first_advice(ui, lang, caption, &advice, &checklist, &mut state.dashboard.more_advice, width);
    };
    if narrow {
        advise(ui, width);
        ui.add_space(SECTION);
    }
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, 0.0);
        let column = |ui: &mut Ui, width: f32, body: &mut dyn FnMut(&mut Ui)| {
            ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                body(ui);
            });
        };
        if !narrow {
            column(ui, columns[0], &mut |ui| advise(ui, columns[0]));
        }
        column(ui, columns[1], &mut |ui| {
            heading(ui, "Sessions");
            let rows: Vec<Bar> = stats::by_session(trades, risk)
                .into_iter()
                .filter(|group| group.summary.trades > 0)
                .map(|group| Bar {
                    label: group.key.label().to_owned(),
                    net: group.summary.net_r,
                    tip: tip_of(group.key.label(), &group.summary),
                })
                .collect();
            widgets::diverging(ui, columns[1], &rows);
        });
        column(ui, columns[2], &mut |ui| {
            heading(ui, "Days");
            let rows: Vec<Bar> = stats::by_weekday(trades, risk)
                .into_iter()
                .filter(|group| group.key < 5 || group.summary.trades > 0)
                .map(|group| Bar {
                    label: DAYS[group.key].to_owned(),
                    net: group.summary.net_r,
                    tip: tip_of(DAYS[group.key], &group.summary),
                })
                .collect();
            widgets::diverging(ui, columns[2], &rows);
        });
    });

    ui.add_space(26.0);
    rule(ui, width);
    ui.add_space(8.0);
    if fold(ui, state.dashboard.more_analysis, "More analysis", "Hours, pairs, long and short, distribution, duration, exits") {
        state.dashboard.more_analysis = !state.dashboard.more_analysis;
    }
    if state.dashboard.more_analysis {
        ui.add_space(20.0);
        more_analysis(ui, trades, &summary, risk, width);
    }
}

const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

fn rule(ui: &mut Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, theme::separator()));
}

fn heading(ui: &mut Ui, title: &str) {
    ui.label(kit::text(title, size::HEADLINE + 2.0, REGULAR, theme::text_primary()));
    ui.add_space(10.0);
}

/// A line that folds what is under it; whether it was clicked.
fn fold(ui: &mut Ui, open: bool, title: &str, note: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let response = crate::ui::accessibility::label(response, title);
    let color = if response.hovered() { theme::text_primary() } else { theme::text_secondary() };
    let y = rect.center().y;
    let chevron = Rect::from_center_size(pos2(rect.left() + 6.0, y), vec2(11.0, 11.0));
    icons::paint(ui.painter(), chevron, if open { Icon::ChevronDown } else { Icon::ChevronRight }, color);
    let drawn = widgets::paint_text(ui, pos2(rect.left() + 20.0, y), Align2::LEFT_CENTER, title, size::BODY, REGULAR, color);
    widgets::paint_text(ui, pos2(drawn.right() + 12.0, y), Align2::LEFT_CENTER, note, size::CALLOUT, REGULAR, theme::text_secondary());
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The result, large, and the five figures that explain it.
fn figures(ui: &mut Ui, summary: &Summary, tested: Option<stats::Tested>, risk: f64, balance: f64, width: f32) {
    let known = |value: Option<f64>| value.map_or("—".to_owned(), widgets::r_text);
    let size_of = |value: Option<f64>| {
        value.map_or("—".to_owned(), |r| stats::typeset(format!("{:.2}R", r.abs())))
    };
    let items: [(&str, String, String); 5] = [
        (
            "Win rate",
            widgets::percent_text(summary.win_rate),
            format!("{} won, {} lost, {} even", summary.wins, summary.losses, summary.break_evens),
        ),
        ("Profit factor", widgets::pf_text(summary.profit_factor), "won divided by lost".to_owned()),
        ("Max loss", widgets::r_text(-summary.max_drawdown), "from the highest point".to_owned()),
        (
            "Average per trade",
            known(summary.expectancy),
            format!("win {}, lose {}", size_of(summary.avg_win), size_of(summary.avg_loss)),
        ),
        (
            "Trades per week",
            tested.map_or("—".to_owned(), |tested| format!("{:.1}", tested.per_week(summary.trades as f64))),
            tested.map_or_else(String::new, |tested| format!("{} a week", widgets::r_text(tested.per_week(summary.net_r)))),
        ),
    ];
    let small = |ui: &Ui, x: f32, y: f32, align: Align2, text: &str| {
        widgets::paint_text(ui, pos2(x, y), align, text, size::CALLOUT, REGULAR, theme::text_secondary());
    };
    let result = |ui: &mut Ui, width: f32| {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 92.0), Sense::hover());
        let trades = if summary.trades == 1 { "1 trade".to_owned() } else { format!("{} trades", summary.trades) };
        small(ui, rect.left(), rect.top(), Align2::LEFT_TOP, &format!("Result of {trades}"));
        widgets::paint_text(ui, pos2(rect.left() - 2.0, rect.top() + 43.0), Align2::LEFT_CENTER, &widgets::r_text(summary.net_r), 44.0, REGULAR, widgets::result_color(summary.net_r));
        let note = format!(
            "{} · {} at {}% risk",
            widgets::signed_percent(summary.net_percent),
            widgets::money_text(balance * summary.net_percent / 100.0, true),
            stats::typeset(risk.to_string()),
        );
        small(ui, rect.left(), rect.bottom(), Align2::LEFT_BOTTOM, &note);
        response.on_hover_text(format!("Simulated account of {}", widgets::money_text(balance, false)));
    };
    let others = |ui: &mut Ui, width: f32| {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 92.0), Sense::hover());
        let cell = width / items.len() as f32;
        for (index, (title, value, note)) in items.iter().enumerate() {
            let x = rect.left() + cell * index as f32;
            small(ui, x, rect.bottom() - 62.0, Align2::LEFT_TOP, title);
            widgets::paint_text(ui, pos2(x, rect.bottom() - 30.0), Align2::LEFT_CENTER, value, 20.0, REGULAR, theme::text_primary());
            widgets::paint_text_within(ui, pos2(x, rect.bottom()), Align2::LEFT_BOTTOM, note, size::CALLOUT, REGULAR, theme::text_secondary(), cell - 14.0);
        }
    };
    if width < 980.0 {
        result(ui, width);
        ui.add_space(8.0);
        others(ui, width);
    } else {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            result(ui, width * 0.26);
            others(ui, width * 0.74);
        });
    }
}

/// What to do with a trade once it is on: an instruction each for break-even, partials and exits, with
/// the figures behind it and how far to trust it.
fn management(ui: &mut Ui, state: &mut BacktestState, trades: &[&TradeRecord], width: f32) {
    let mut lang = state.language();
    ui.horizontal(|ui| {
        ui.label(kit::text(
            lang.say("Come gestire i tuoi trade", "How to manage your trades"),
            size::HEADLINE + 2.0,
            REGULAR,
            theme::text_primary(),
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let at = Language::ALL.iter().position(|one| *one == lang).unwrap_or(0);
            if let Some(picked) = widgets::segmented(ui, &Language::ALL.map(Language::name), at, 0.0) {
                lang = Language::ALL[picked];
                state.speak(lang);
                ui.ctx().request_repaint();
            }
        });
    });
    ui.add_space(10.0);
    let playing = state.run_id().zip(state.moment_ms);
    let ctx = ui.ctx().clone();
    let quiet = |ui: &mut Ui, text: &str| {
        widgets::wrapped(ui, kit::text(text, size::BODY, REGULAR, theme::text_secondary()));
    };
    let Some(report) = state.dashboard.manager.get(trades, playing, lang, move || ctx.request_repaint()) else {
        quiet(ui, lang.say("Sto rigiocando i tuoi trade sulle candele…", "Replaying your trades on the candles…"));
        return;
    };
    let Some(verdict) = &report.verdict else {
        quiet(ui, lang.say(
            "Per ora non posso rigiocare nessuno di questi trade: le loro candele non sono su questo computer, oppure il replay non le ha ancora superate.",
            "None of these trades can be replayed for now: their candles are not on this computer, or the replay has not got past them yet.",
        ));
        return;
    };
    quiet(ui, verdict);
    ui.add_space(20.0);
    let gap = 52.0;
    let narrow = width < 980.0;
    let column = if narrow { width } else { (width - gap * 2.0) / 3.0 };
    let one = |ui: &mut Ui, advice: &manage::Advice| {
        ui.label(kit::text(advice.topic, size::CALLOUT, REGULAR, theme::text_secondary()));
        ui.add_space(4.0);
        let color = if advice.certainty == Certainty::Early { theme::text_secondary() } else { theme::text_primary() };
        widgets::wrapped(ui, kit::text(&advice.order, 19.0, REGULAR, color));
        ui.add_space(6.0);
        widgets::wrapped(ui, kit::text(&advice.why, size::BODY, REGULAR, theme::text_secondary()));
        ui.add_space(6.0);
        widgets::wrapped(ui, kit::text(&advice.trust, size::CALLOUT, REGULAR, theme::text_tertiary()));
    };
    if narrow {
        for (index, advice) in report.advice.iter().enumerate() {
            if index > 0 {
                ui.add_space(20.0);
            }
            one(ui, advice);
        }
    } else {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = vec2(gap, 0.0);
            for advice in &report.advice {
                ui.allocate_ui_with_layout(vec2(column, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(column);
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    one(ui, advice);
                });
            }
        });
    }
    if report.left_out > 0 {
        ui.add_space(14.0);
        let text = say!(
            lang,
            "{} trade fuori dal conto: mancano le candele, oppure il replay non le ha ancora superate.",
            "Trades left out: {}. Their candles are missing, or the replay has not got past them yet.",
            report.left_out
        );
        ui.label(kit::text(text, size::CALLOUT, REGULAR, theme::text_tertiary()));
    }
}

/// What the trades say loudest, in large words, with the checklist beside it; the other findings
/// unfold under it.
fn first_advice(
    ui: &mut Ui,
    lang: Language,
    caption: &str,
    advice: &[insights::Insight],
    checklist: &[stats::Group<stats::Checklist>],
    more: &mut bool,
    width: f32,
) {
    ui.label(kit::text(caption, size::CALLOUT, REGULAR, theme::text_secondary()));
    ui.add_space(6.0);
    let Some(first) = advice.first() else {
        ui.label(kit::text(lang.say("Niente da segnalare per ora.", "Nothing to report for now."), size::BODY, REGULAR, theme::text_primary()));
        return;
    };
    widgets::wrapped(ui, kit::text(&first.title, 19.0, REGULAR, theme::text_primary()));
    ui.add_space(6.0);
    widgets::wrapped(ui, kit::text(&first.detail, size::BODY, REGULAR, theme::text_secondary()));
    let marked: Vec<_> = checklist
        .iter()
        .filter(|group| group.summary.trades > 0 && group.key != stats::Checklist::None)
        .collect();
    if marked.len() > 1 {
        ui.add_space(16.0);
        for group in marked {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
            ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, theme::separator()));
            let y = rect.center().y;
            let text = |x: f32, align: Align2, value: &str, color: Color32| {
                widgets::paint_text(ui, pos2(x, y), align, value, size::BODY, REGULAR, color);
            };
            text(rect.left(), Align2::LEFT_CENTER, group.key.label(lang), theme::text_primary());
            text(rect.left() + width * 0.46, Align2::LEFT_CENTER, &say!(lang, "{} trade", "{} trades", group.summary.trades), theme::text_secondary());
            text(rect.left() + width * 0.65, Align2::LEFT_CENTER, &widgets::percent_text(group.summary.win_rate), theme::text_secondary());
            text(rect.right(), Align2::RIGHT_CENTER, &widgets::r_text(group.summary.net_r), widgets::result_color(group.summary.net_r));
        }
    }
    if advice.len() > 1 {
        ui.add_space(8.0);
        if fold(ui, *more, lang.say("Altri consigli", "More advice"), &(advice.len() - 1).to_string()) {
            *more = !*more;
        }
        if *more {
            for item in &advice[1..] {
                ui.add_space(12.0);
                widgets::wrapped(ui, kit::text(&item.title, size::BODY, REGULAR, theme::text_primary()));
                ui.add_space(2.0);
                widgets::wrapped(ui, kit::text(&item.detail, size::CALLOUT, REGULAR, theme::text_secondary()));
            }
        }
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

// MARK: More analyses

/// One line of a ranked list: a name, its trades, its win rate on a thin bar, its net R.
struct StatRow {
    label: String,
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
    head(rect.left() + name + count - 4.0, Align2::RIGHT_CENTER, "Trades");
    head(rect.left() + name + count + 12.0, Align2::LEFT_CENTER, "Win rate");
    head(rect.right(), Align2::RIGHT_CENTER, "Net");
    for row in rows {
        let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect.expand2(vec2(6.0, 0.0)), 6.0, kit::primary(0.05));
        }
        let y = rect.center().y;
        let x = rect.left();
        let s = &row.summary;
        // The name keeps clear of the count at its right.
        let count_width = kit::galley(ui, &s.trades.to_string(), size::CALLOUT, REGULAR, theme::text_secondary(), f32::INFINITY).size().x;
        let end = rect.left() + name + count - 4.0 - count_width - 8.0;
        widgets::paint_text_within(ui, pos2(x, y), Align2::LEFT_CENTER, &row.label, size::CALLOUT, REGULAR, theme::text_primary(), end - x);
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
        widgets::meter(ui, meter, s.win_rate.unwrap_or(0.0), theme::text_secondary());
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
        "{name}: {} trades · win rate {} · PF {} · expectancy {}",
        s.trades,
        widgets::percent_text(s.win_rate),
        widgets::pf_text(s.profit_factor),
        s.expectancy.map_or("—".to_owned(), widgets::r_text)
    )
}

fn more_analysis(ui: &mut Ui, trades: &[&TradeRecord], summary: &Summary, risk: f64, width: f32) {
    let gap = 52.0;
    let column = (width - gap * 2.0) / 3.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, 0.0);
        let along = egui::Layout::top_down(egui::Align::Min);
        ui.allocate_ui_with_layout(vec2(column, 0.0), along, |ui| {
            ui.set_width(column);
            let rows: Vec<StatRow> = stats::by_symbol(trades, risk)
                .into_iter()
                .take(8)
                .map(|group| {
                    let name = custom::shown(&group.key);
                    StatRow { tip: tip_of(&name, &group.summary), label: name, summary: group.summary }
                })
                .collect();
            stat_rows(ui, column, "Pair", &rows);
            ui.add_space(24.0);
            let rows: Vec<StatRow> = stats::by_side(trades, risk)
                .into_iter()
                .map(|group| {
                    let name = side_name(group.key);
                    StatRow { label: name.to_owned(), tip: tip_of(name, &group.summary), summary: group.summary }
                })
                .collect();
            stat_rows(ui, column, "Side", &rows);
        });
        ui.allocate_ui_with_layout(vec2(column, 0.0), along, |ui| {
            ui.set_width(column);
            hours(ui, trades, risk, column);
            ui.add_space(24.0);
            distribution(ui, trades, column);
        });
        ui.allocate_ui_with_layout(vec2(column, 0.0), along, |ui| {
            ui.set_width(column);
            details(ui, trades, summary, column);
        });
    });
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Long => "Long",
        Side::Short => "Short",
    }
}

fn hours(ui: &mut Ui, trades: &[&TradeRecord], risk: f64, width: f32) {
    section_title(ui, "Hours", "your local time, by entry");
    ui.add_space(8.0);
    let cells: Vec<(f64, usize, String)> = stats::by_hour(trades, risk)
        .into_iter()
        .map(|group| {
            let s = group.summary;
            (
                s.net_r,
                s.trades,
                format!(
                    "{:02}:00 · {} trades · win rate {} · {}",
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
    section_title(ui, "Results", "trades by R, in steps of 0.5R");
    ui.add_space(8.0);
    let histogram = stats::r_histogram(trades);
    let last = histogram.len() - 1;
    let columns: Vec<Column> = histogram
        .iter()
        .enumerate()
        .map(|(index, (edge, count))| {
            let whole = edge.fract().abs() < 1e-9;
            let label = if index == last {
                stats::typeset(format!("{edge:.0}+"))
            } else if whole {
                stats::typeset(format!("{edge:.0}"))
            } else {
                String::new()
            };
            Column {
                label,
                value: *count as f64,
                top: if *count > 0 { count.to_string() } else { String::new() },
                tip: if index == last {
                    stats::typeset(format!("{count} trades from {edge:+.1}R up"))
                } else {
                    stats::typeset(format!("{count} trades between {edge:+.1}R and {:+.1}R", edge + 0.5))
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

/// The figures under the headline ones, as a list of names and values.
fn details(ui: &mut Ui, trades: &[&TradeRecord], summary: &Summary, width: f32) {
    section_title(ui, "Details", "");
    ui.add_space(8.0);
    let count = |kind: &str| trades.iter().filter(|t| t.kind.label() == kind).count();
    let partials = trades.iter().filter(|t| !t.partials.is_empty()).count();
    let rows = [
        ("Average win", summary.avg_win.map_or("—".to_owned(), widgets::r_text), widgets::up()),
        ("Average loss", summary.avg_loss.map_or("—".to_owned(), widgets::r_text), widgets::down()),
        (
            "Planned R:R",
            summary.avg_planned_rr.map_or("—".to_owned(), |rr| stats::typeset(format!("1 : {rr:.2}"))),
            theme::text_primary(),
        ),
        (
            "Average MFE",
            summary.avg_mfe.map_or("—".to_owned(), |r| stats::typeset(format!("{r:.2}R"))),
            theme::text_primary(),
        ),
        (
            "Longest streaks",
            format!("{} won · {} lost", summary.longest_win_streak, summary.longest_loss_streak),
            theme::text_primary(),
        ),
        (
            "Average duration",
            summary.avg_hold_ms.map_or("—".to_owned(), widgets::duration_text),
            theme::text_primary(),
        ),
        (
            "Exits",
            format!(
                "TP {} · SL {} · BE {} · by hand {}",
                count("TP"),
                count("SL") + count("SL in profit"),
                count("BE"),
                count("Closed")
            ),
            theme::text_primary(),
        ),
        ("With partials", partials.to_string(), theme::text_primary()),
    ];
    for (name, value, color) in rows {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
        widgets::paint_text(ui, pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, name, size::CALLOUT, REGULAR, theme::text_secondary());
        widgets::paint_text(ui, pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER, &value, size::CALLOUT, MEDIUM, color);
    }
}

// MARK: Trades

/// The columns of the list and where each starts, as a share of the width; the result ends it.
const COLUMNS: [(&str, f32); 6] = [
    ("Entry", 0.0),
    ("Pair", 0.18),
    ("Side", 0.35),
    ("Session", 0.47),
    ("Exit", 0.64),
    ("Checklist", 0.80),
];

fn exit_name(kind: ExitKind) -> &'static str {
    match kind {
        ExitKind::Target => "Target",
        ExitKind::Stop => "Stop",
        ExitKind::BreakEven => "Break-even",
        ExitKind::ProfitStop => "Stop in profit",
        ExitKind::Manual => "By hand",
    }
}

/// The trades, newest first. A click on one unfolds its prices, its picture and the way to it on
/// the chart.
fn trade_list(ui: &mut Ui, state: &mut BacktestState, trades: &[&TradeRecord], width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    let head = |x: f32, align: Align2, text: &str| {
        widgets::paint_text(ui, pos2(x, rect.center().y), align, text, size::CALLOUT, REGULAR, theme::text_secondary());
    };
    for (title, share) in COLUMNS {
        head(rect.left() + width * share, Align2::LEFT_CENTER, title);
    }
    head(rect.right(), Align2::RIGHT_CENTER, "Result");
    let mut removed = None;
    for trade in trades.iter().rev() {
        let open = state.dashboard.trade == Some(trade.uid);
        let (rect, response) = ui.allocate_exact_size(vec2(width, TRADE_ROW), Sense::click());
        ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, theme::separator()));
        if response.hovered() || open {
            ui.painter().rect_filled(rect.expand2(vec2(10.0, 0.0)), 6.0, kit::primary(0.04));
        }
        let y = rect.center().y;
        let checklist = trade.checklist.map_or("—".to_owned(), |mark| format!("{}/{}", mark.done, mark.of));
        let name = custom::shown(&trade.symbol);
        let cells = [
            (session::local_text(trade.entry_ms), true),
            (name.clone(), true),
            (side_name(trade.side).to_owned(), true),
            (trade.session.label().to_owned(), false),
            (exit_name(trade.kind).to_owned(), true),
            (checklist, false),
        ];
        for ((text, strong), (title, share)) in cells.iter().zip(COLUMNS) {
            let color = if *strong { theme::text_primary() } else { theme::text_secondary() };
            let drawn = widgets::paint_text(ui, pos2(rect.left() + width * share, y), Align2::LEFT_CENTER, text, size::BODY, REGULAR, color);
            if title == "Pair" {
                widgets::paint_text(ui, pos2(drawn.right() + 6.0, y), Align2::LEFT_CENTER, &trade.timeframe, size::BODY, REGULAR, theme::text_secondary());
            }
        }
        widgets::paint_text(ui, pos2(rect.right(), y), Align2::RIGHT_CENTER, &widgets::r_text(trade.r), size::BODY, REGULAR, widgets::result_color(trade.r));
        let said = format!("{name} {}, {}", session::local_text(trade.entry_ms), widgets::r_text(trade.r));
        if crate::ui::accessibility::label(response, &said)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            state.dashboard.trade = (!open).then_some(trade.uid);
        }
        if open && trade_details(ui, state, trade, width) {
            removed = Some(trade.uid);
        }
    }
    if let Some(uid) = removed {
        state.delete_trade(uid);
    }
}

/// The rest of what is known of a trade, under its row; whether it is to be removed.
fn trade_details(ui: &mut Ui, state: &mut BacktestState, trade: &TradeRecord, width: f32) -> bool {
    let parts: Vec<String> = trade
        .partials
        .iter()
        .map(|part| format!("{:.0}% at {}", part.fraction * 100.0, widgets::r_text(part.r)))
        .collect();
    let mut facts = vec![
        ("Entry", widgets::trim(trade.entry)),
        ("Stop", widgets::trim(trade.stop)),
        ("Target", widgets::trim(trade.target)),
        ("Exit", widgets::trim(trade.exit)),
        ("Duration", widgets::duration_text(trade.exit_ms - trade.entry_ms)),
        ("Pips", widgets::pips_text(trade.pips)),
        ("Planned R:R", stats::typeset(format!("1 : {:.2}", trade.planned_rr))),
        ("Best point", widgets::r_text(trade.mfe_r)),
        ("Worst point", widgets::r_text(trade.mae_r)),
    ];
    if !parts.is_empty() {
        facts.push(("Partials", parts.join(", ")));
    }
    ui.add_space(12.0);
    let per_row = 5;
    let cell = width / per_row as f32;
    for row in facts.chunks(per_row) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 42.0), Sense::hover());
        for (index, (name, value)) in row.iter().enumerate() {
            let x = rect.left() + cell * index as f32;
            widgets::paint_text(ui, pos2(x, rect.top()), Align2::LEFT_TOP, name, size::CALLOUT, REGULAR, theme::text_secondary());
            widgets::paint_text_within(ui, pos2(x, rect.top() + 17.0), Align2::LEFT_TOP, value, size::BODY, REGULAR, theme::text_primary(), cell - 10.0);
        }
    }
    let mut said = Vec::new();
    if !trade.checked.is_empty() {
        said.push(format!("Checklist: {}.", trade.checked.join(", ")));
    }
    if let Some(news) = &trade.news {
        said.push(if news.is_empty() {
            "No high-impact news near the entry.".to_owned()
        } else {
            format!("News near the entry: {}.", news.join(", "))
        });
    }
    for line in said {
        widgets::wrapped(ui, kit::text(line, size::CALLOUT, REGULAR, theme::text_secondary()));
        ui.add_space(4.0);
    }
    ui.add_space(8.0);
    let mut remove = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if widgets::line_button(ui, Some(Icon::ChartLine), "Show on chart", true).clicked() {
            go_through(state, Some(trade.uid));
        }
        if let Some(name) = trade.screenshot.as_deref()
            && widgets::line_button(ui, Some(Icon::Camera), "Open picture", true).clicked()
        {
            Journal::open_screenshot(name);
        }
        remove = state.dashboard.friend.is_none()
            && widgets::line_button(ui, Some(Icon::Trash), "Remove from backtest", true).clicked();
    });
    ui.add_space(16.0);
    remove
}

// MARK: Calendar

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August",
    "September", "October", "November", "December",
];

/// The performance calendar, one month at a time: every day a trade closed on, green or red with
/// its R. The weekend has its columns only in a month that has a trade on it.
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
    let in_month: Vec<&stats::Day> = days.iter().filter(|day| day.date.first_of_month() == first).collect();
    let total: f64 = in_month.iter().map(|day| day.r).sum();
    let count: usize = in_month.iter().map(|day| day.trades).sum();

    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    let mut row = ui.new_child(
        egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 10.0;
    let mut turn = |ui: &mut Ui, icon: Icon, tip: &str, months: i64| {
        let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
        if response.hovered() {
            ui.painter().rect_filled(rect, 6.0, kit::primary(0.07));
        }
        icons::paint(ui.painter(), Rect::from_center_size(rect.center(), vec2(12.0, 12.0)), icon, theme::text_secondary());
        if crate::ui::accessibility::label(response, tip).on_hover_text(tip).clicked() {
            *month = first.checked_add(jiff::ToSpan::months(months)).ok();
        }
    };
    turn(&mut row, Icon::ChevronLeft, "Previous month", -1);
    row.label(kit::text(
        format!("{} {}", MONTHS[(first.month() - 1) as usize], first.year()),
        size::HEADLINE + 2.0,
        REGULAR,
        theme::text_primary(),
    ));
    turn(&mut row, Icon::ChevronRight, "Next month", 1);
    if month.is_some() && widgets::flat_button(&mut row, "Last month", None, true, None).clicked() {
        *month = None;
    }
    if count > 0 {
        let right = widgets::paint_text(ui, pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER, &widgets::r_text(total), size::HEADLINE + 2.0, REGULAR, widgets::result_color(total));
        let note = format!("{} in {count} trades", widgets::money_text(stats::money(total, balance, risk), true));
        widgets::paint_text(ui, pos2(right.left() - 12.0, rect.center().y), Align2::RIGHT_CENTER, &note, size::BODY, REGULAR, theme::text_secondary());
    }
    ui.add_space(14.0);

    let offset = |date: jiff::civil::Date| date.weekday().to_monday_zero_offset() as usize;
    let columns = if in_month.iter().any(|day| offset(day.date) > 4) { 7 } else { 5 };
    let gap = 6.0;
    let cell = vec2((width - gap * (columns as f32 - 1.0)) / columns as f32, 72.0);
    let (head, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    for (index, title) in WEEKDAYS.iter().enumerate().take(columns) {
        let left = head.left() + index as f32 * (cell.x + gap);
        widgets::paint_text(ui, pos2(left, head.top()), Align2::LEFT_TOP, title, size::CALLOUT, REGULAR, theme::text_secondary());
    }
    // Monday of the week the month starts in.
    let mut monday = first.checked_sub(jiff::ToSpan::days(offset(first) as i64)).unwrap_or(first);
    let next_month = first.checked_add(jiff::ToSpan::months(1)).unwrap_or(first);
    while monday < next_month {
        let week: Vec<jiff::civil::Date> = (0..columns as i64)
            .filter_map(|day| monday.checked_add(jiff::ToSpan::days(day)).ok())
            .collect();
        // A week whose days shown are all of another month (it starts on a weekend) is left out.
        if week.iter().any(|day| day.first_of_month() == first) {
            let (row, _) = ui.allocate_exact_size(vec2(width, cell.y), Sense::hover());
            for (column, date) in week.into_iter().enumerate() {
                if date.first_of_month() == first {
                    let at = pos2(row.left() + column as f32 * (cell.x + gap), row.top());
                    let found = days.iter().find(|day| day.date == date);
                    day_cell(ui, Rect::from_min_size(at, cell), date, found, risk, balance);
                }
            }
            ui.add_space(gap);
        }
        let Ok(next) = monday.checked_add(jiff::ToSpan::days(7)) else {
            break;
        };
        monday = next;
    }
}

fn day_cell(ui: &Ui, rect: Rect, date: jiff::civil::Date, found: Option<&stats::Day>, risk: f64, balance: f64) {
    let fill = match found {
        Some(day) if day.r > 0.005 => widgets::up().gamma_multiply(0.14),
        Some(day) if day.r < -0.005 => widgets::down().gamma_multiply(0.14),
        Some(_) => kit::primary(0.08),
        None => kit::primary(0.03),
    };
    ui.painter().rect_filled(rect, 7.0, fill);
    let inside = rect.shrink2(vec2(10.0, 8.0));
    widgets::paint_text(ui, inside.left_top(), Align2::LEFT_TOP, &date.day().to_string(), size::CALLOUT, REGULAR, theme::text_secondary());
    let Some(day) = found else {
        return;
    };
    widgets::paint_text(ui, inside.left_bottom(), Align2::LEFT_BOTTOM, &widgets::r_text(day.r), size::HEADLINE, REGULAR, widgets::result_color(day.r));
    let note = format!("{} · {}", day.trades, widgets::money_text(stats::money(day.r, balance, risk), true));
    let room = inside.width() - 62.0;
    if room > 60.0 {
        widgets::paint_text_within(ui, inside.right_bottom(), Align2::RIGHT_BOTTOM, &note, size::CALLOUT, REGULAR, theme::text_secondary(), room);
    }
}
