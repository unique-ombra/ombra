//! Custom build: the simulated account in one low strip under the charts while a replay runs: small
//! titles with their figures under them, from the left: the balance and how far this replay has taken
//! it in %, on a prop challenge how far each rule is, then the open trade with the buttons that
//! manage it by hand. At the right the account's settings and the way to the statistics. Over the
//! balance is which account it is when it is not a plain one. Colour only for profit and loss.

use super::{prop, start, widgets};
use crate::backtest::journal::RunAccount;
use crate::backtest::trade::Status;
use crate::service::shared_balance::room::Open;
use crate::backtest::{Account, BacktestState, Request, Tracked};
use crate::model::forecast::position::Side;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use degenview_market_core::market::custom;
use eframe::egui::{self, Align2, Color32, Rect, Response, Stroke, Ui, pos2, vec2};

pub const HEIGHT: f32 = 60.0;

const EDGE: f32 = 14.0;
/// Between two figures.
const GAP: f32 = 22.0;
/// A figure's room grows by this much at a time, so the ones after it do not shift with each digit.
const STEP: f32 = 12.0;
const MENU_WIDTH: f32 = 300.0;

const SHARES: [f64; 3] = [0.25, 0.5, 0.75];

/// How much of a loss limit is used when its figure turns red.
const NEAR: f32 = 0.8;

struct Figure {
    title: String,
    /// A state said before the title: a friend there or not, a challenge lost.
    dot: Option<Color32>,
    value: String,
    color: Color32,
    /// The balance and what it made: what is looked at from afar.
    large: bool,
}

/// Narrower than this the bar has no room for large figures beside a trade's buttons.
const ROOMY: f32 = 860.0;
/// The size of a large value.
const LARGE: f32 = 24.0;

impl Figure {
    fn new(title: impl Into<String>, value: String, color: Color32) -> Self {
        Self { title: title.into(), dot: None, value, color, large: false }
    }
}

/// `figures`, the first ones first. The % is what the closed trades made of the start, so it always
/// agrees with the balance beside it; the open trade stands on its own after them.
fn figures(account: &Account, (title, dot): (String, Option<Color32>), gauges: Vec<prop::Gauge>) -> Vec<Figure> {
    let percent = account.closed_percent;
    let plain = theme::text_primary();
    let made = |value: f64| if value.abs() < 0.005 { plain } else { widgets::result_color(value) };
    let mut out = vec![
        Figure { dot, large: true, ..Figure::new(title, widgets::money_exact(account.balance, false), plain) },
        Figure { large: true, ..Figure::new("Result", widgets::percent_exact(percent), made(percent)) },
    ];
    out.extend(gauges.into_iter().map(|gauge| {
        let near = gauge.is_loss && gauge.share >= NEAR;
        Figure::new(gauge.title, gauge.value, if near { widgets::down() } else { plain })
    }));
    out
}

/// What is written over the balance: which account it is, unless it is a plain one.
fn balance_title(state: &BacktestState) -> (String, Option<Color32>) {
    let name = state.account_name();
    match (state.standing(), state.room_now()) {
        (Some(standing), _) if standing.failed.is_some() => (format!("{name}, challenge lost"), Some(widgets::down())),
        (Some(standing), _) => (format!("{name}, {}", standing.phase.label().to_lowercase()), None),
        (None, Some((_, _, present))) if present > 0 => ("Friend connected".to_owned(), Some(widgets::up())),
        (None, Some((_, false, _))) => ("Connecting".to_owned(), Some(kit::ORANGE)),
        (None, Some((room, _, _))) if room.friends.is_empty() => ("Waiting for your friend".to_owned(), Some(kit::ORANGE)),
        (None, Some(_)) => ("Friend not connected".to_owned(), Some(kit::ORANGE)),
        (None, None) => ("Balance".to_owned(), None),
    }
}

/// How many of the figures `widths` wide fit in `room`: the balance and the % always.
fn fitting(widths: &[f32], room: f32) -> usize {
    let mut used = -GAP;
    widths
        .iter()
        .take_while(|width| {
            used += *width + GAP;
            used <= room
        })
        .count()
        .max(2)
}

pub fn show(ui: &mut Ui, state: &mut BacktestState) -> Vec<Request> {
    let mut requests = Vec::new();
    let rect = ui.max_rect();
    ui.painter().hline(
        rect.x_range(),
        rect.top() + 0.5,
        Stroke::new(1.0, theme::separator()),
    );
    let inside = rect.shrink2(vec2(EDGE, 0.0));
    let actions = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(inside)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::ink_button(ui, "Statistics", true)
                    .on_hover_text("All the backtest's numbers, full page")
                    .clicked()
                {
                    state.dashboard.open = true;
                }
                account_menu(ui, state);
                ui.min_rect().left()
            },
        )
        .inner;
    let open = open_figure(state);
    // The open trade is what is being decided: it keeps its room, and the rules give way.
    let trade_room = open.as_ref().map_or(0.0, |figure| figure_width(ui, figure) + MANAGE + GAP * 2.0);
    let gauges = state.standing().map(prop::gauges).unwrap_or_default();
    let mut figures = figures(&state.account(), balance_title(state), gauges);
    if rect.width() < ROOMY {
        figures.iter_mut().for_each(|figure| figure.large = false);
    }
    let friends = state.friends_open();
    let at = figures.len();
    figures.extend(friends.as_ref().map(|open| friend_figure(open.as_deref())));
    let (mut right, places) = paint_figures(ui, rect, actions - trade_room, &figures);
    if let (Some(Some(open)), Some(place)) = (&friends, places.get(at))
        && !open.is_empty()
    {
        let place = ui.interact(*place, ui.scope_id().with("friend-trades"), egui::Sense::hover());
        place.on_hover_text(open.iter().map(|trade| friend_line(trade)).collect::<Vec<_>>().join("\n"));
    }
    if let Some(figure) = open {
        ui.painter().vline(right + GAP / 2.0, rect.center().y - 13.0..=rect.center().y + 13.0, Stroke::new(1.0, theme::border()));
        right += GAP;
        paint_figure(ui, rect, right, &figure);
        let left = right + figure_width(ui, &figure) + 14.0;
        let mut buttons = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(pos2(left, rect.top()), pos2(actions, rect.bottom())))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        buttons.spacing_mut().item_spacing.x = 8.0;
        manage(&mut buttons, state, &mut requests);
    }
    requests
}

/// The two buttons of an open trade and the room between them.
const MANAGE: f32 = 160.0;

fn side_of(trade: &Open) -> &'static str {
    if trade.long { "long" } else { "short" }
}

/// What a friend there now is doing: `open` is `None` when their app does not say.
fn friend_figure(open: Option<&[&Open]>) -> Figure {
    let plain = theme::text_secondary();
    match open {
        None => Figure::new("Friend's position", "Needs to update Ombra".to_owned(), plain),
        Some([]) => Figure::new("Friend's position", "None".to_owned(), plain),
        Some([only]) => Figure::new(
            format!(
                "Friend {} {}, risking {}",
                side_of(only),
                custom::shown(&only.symbol),
                widgets::money_text(only.risk, false)
            ),
            format!("{} · {}", widgets::r_text(only.r), widgets::money_text(only.worth, true)),
            worth_color(only.worth),
        ),
        Some(several) => {
            let worth: f64 = several.iter().map(|trade| trade.worth).sum();
            let risk: f64 = several.iter().map(|trade| trade.risk).sum();
            Figure::new(
                format!("Friend, {} trades, risking {}", several.len(), widgets::money_text(risk, false)),
                widgets::money_text(worth, true),
                worth_color(worth),
            )
        }
    }
}

fn friend_line(trade: &Open) -> String {
    format!(
        "{} {} from {}, risk {}: {} · {}",
        if trade.long { "Long" } else { "Short" },
        custom::shown(&trade.symbol),
        widgets::trim(trade.entry),
        widgets::money_text(trade.risk, false),
        widgets::r_text(trade.r),
        widgets::money_text(trade.worth, true)
    )
}

fn worth_color(worth: f64) -> Color32 {
    if worth.abs() < 0.005 { theme::text_primary() } else { widgets::result_color(worth) }
}

/// What the open trades are worth now, in R when there is only one.
fn open_figure(state: &BacktestState) -> Option<Figure> {
    let open: Vec<&Tracked> = state
        .tracked
        .iter()
        .filter(|trade| trade.evaluation.status == Status::Open)
        .collect();
    let worth = state.account().open.unwrap_or(0.0);
    let money = widgets::money_text(worth, true);
    let color = worth_color(worth);
    match open[..] {
        [] => None,
        [only] => {
            let title = match only.side {
                Side::Long => "Open long",
                Side::Short => "Open short",
            };
            let r = only.evaluation.r(only.side).unwrap_or(0.0) - only.evaluation.taken_r(only.side);
            Some(Figure::new(title, format!("{} · {money}", widgets::r_text(r)), color))
        }
        _ => Some(Figure::new(format!("{} open trades", open.len()), money, color)),
    }
}

const DOT: f32 = 10.0;

impl Figure {
    /// How its value is written.
    fn look(&self) -> (f32, f32) {
        if self.large { (LARGE, SEMIBOLD) } else { (size::HEADLINE, REGULAR) }
    }
}

fn figure_width(ui: &Ui, figure: &Figure) -> f32 {
    let wide = |text: &str, (size, weight): (f32, f32)| {
        kit::galley(ui, text, size, weight, theme::text_primary(), f32::INFINITY).size().x
    };
    let title = wide(&figure.title, (size::SUBHEADLINE, REGULAR)) + if figure.dot.is_some() { DOT } else { 0.0 };
    title.max((wide(&figure.value, figure.look()) / STEP).ceil() * STEP)
}

fn paint_figure(ui: &Ui, rect: Rect, x: f32, figure: &Figure) {
    let (upper, lower) = (rect.top() + 15.0, rect.top() + 38.0);
    let mut title = x;
    if let Some(dot) = figure.dot {
        ui.painter().circle_filled(pos2(x + 3.0, upper), 3.0, dot);
        title += DOT;
    }
    let (size, weight) = figure.look();
    widgets::paint_text(ui, pos2(title, upper), Align2::LEFT_CENTER, &figure.title, size::SUBHEADLINE, REGULAR, theme::text_secondary());
    widgets::paint_text(ui, pos2(x, lower), Align2::LEFT_CENTER, &figure.value, size, weight, figure.color);
}

/// The figures from the left edge, as many as end before `until`; where the last one ends, and the
/// place of each.
fn paint_figures(ui: &Ui, rect: Rect, until: f32, figures: &[Figure]) -> (f32, Vec<Rect>) {
    let left = rect.left() + EDGE;
    let widths: Vec<f32> = figures.iter().map(|figure| figure_width(ui, figure)).collect();
    let mut x = left;
    let mut places = Vec::new();
    for (figure, width) in figures.iter().zip(&widths).take(fitting(&widths, until - GAP - left)) {
        paint_figure(ui, rect, x, figure);
        places.push(Rect::from_x_y_ranges(x..=x + width, rect.y_range()));
        x += width + GAP;
    }
    (x - GAP, places)
}

/// The account's risk and rules, another account, and the checklist.
fn account_menu(ui: &mut Ui, state: &mut BacktestState) {
    let button = widgets::line_button(ui, None, "Account", true)
        .on_hover_text("Change account, risk per trade and checklist");
    kit::menu_popup(&button).width(MENU_WIDTH).show(|ui| {
        ui.set_width(MENU_WIDTH - 16.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let width = ui.available_width();
        if state.run_id().is_some() && widgets::flat_button(ui, "Change account", Some(width), true, None).clicked() {
            state.choosing = Some(start::StartState::of(state));
            ui.close();
        }
        if state.standing().is_some() && widgets::flat_button(ui, "Prop firm rules", Some(width), true, None).clicked() {
            state.showing_rules = true;
            ui.close();
        }
        if let Some(RunAccount::Shared { room }) = state.run_account()
            && widgets::flat_button(ui, "Copy room code", Some(width), true, None).on_hover_text(room).clicked()
        {
            ui.ctx().copy_text(room.clone());
            ui.close();
        }
        widgets::caption(ui, "Risk per trade");
        if let Some(value) = choice(ui, &start::RISK, state.journal.settings.risk_percent, width) {
            state.journal.settings.risk_percent = value;
            state.save_settings();
        }
        if widgets::flat_button(ui, "Edit checklist", Some(width), true, None).clicked() {
            state.editing_strategy = true;
            ui.close();
        }
    });
}

fn choice(ui: &mut Ui, options: &[(&str, f64)], current: f64, width: f32) -> Option<f64> {
    let labels: Vec<&str> = options.iter().map(|(label, _)| *label).collect();
    // One set elsewhere to a value not listed lights none.
    let selected = options
        .iter()
        .position(|(_, value)| (value - current).abs() < 1e-9)
        .unwrap_or(usize::MAX);
    widgets::segmented(ui, &labels, selected, width).map(|index| options[index].1)
}

/// The open trades' buttons, only while there is one: with several, each button asks which.
fn manage(ui: &mut Ui, state: &BacktestState, requests: &mut Vec<Request>) {
    let open: Vec<&Tracked> = state
        .tracked
        .iter()
        .filter(|trade| trade.evaluation.status == Status::Open)
        .collect();
    if open.is_empty() {
        return;
    }
    // On coarser bars than the replay's moment a trade is shown as it stood, not managed.
    let playable: Vec<&Tracked> = open.iter().copied().filter(|trade| !trade.frozen).collect();
    let enabled = !playable.is_empty();
    let hint = |button: Response, text: &str| {
        button.on_hover_text(if enabled {
            text
        } else {
            "Go back to the replay's timeframe to manage the trade"
        })
    };
    let partial = hint(
        widgets::line_button(ui, None, "Partial", enabled),
        "Closes part of the trade at the last candle's price",
    );
    let close = hint(
        widgets::line_button(ui, None, "Close", enabled),
        "Closes the trade at the last candle's price",
    );
    if let [only] = playable[..] {
        if close.clicked() {
            requests.push(Request::Close(only.uid));
        }
    } else if enabled {
        let rows = playable.iter().map(|trade| (name(trade), Request::Close(trade.uid))).collect();
        choose(ui, &close, rows, requests);
    }
    if enabled {
        let several = playable.len() > 1;
        let rows = playable
            .iter()
            .flat_map(|trade| {
                SHARES
                    .into_iter()
                    .filter(|share| trade.evaluation.remaining() > share + 1e-9)
                    .map(move |share| {
                        let part = format!("{:.0}%", share * 100.0);
                        let label = if several { format!("{part} of {}", name(trade)) } else { part };
                        (label, Request::Partial(trade.uid, share))
                    })
            })
            .collect();
        choose(ui, &partial, rows, requests);
    }
}

fn name(trade: &Tracked) -> String {
    let side = match trade.side {
        Side::Long => "Long",
        Side::Short => "Short",
    };
    format!(
        "{side} {} from {}",
        custom::shown(&trade.symbol),
        widgets::trim(trade.evaluation.fill_price)
    )
}

/// A menu under `button` with one row for each of `rows`.
fn choose(ui: &Ui, button: &Response, rows: Vec<(String, Request)>, requests: &mut Vec<Request>) {
    let labels: Vec<&str> = rows.iter().map(|(label, _)| label.as_str()).collect();
    let width = kit::menu_width_for(ui, &labels, 0.0);
    kit::menu_popup(button).width(width).show(|ui| {
        kit::menu_scope(ui, width - kit::MENU_FRAME_MARGIN);
        for (label, request) in &rows {
            let row = kit::MenuRow {
                reserve_icon: false,
                ..kit::MenuRow::new(label)
            };
            if kit::menu_row(ui, row).clicked() {
                requests.push(*request);
                ui.close();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_bar_keeps_the_balance_and_the_percentage() {
        let account = Account {
            start: 50_000.0,
            balance: 51_000.0,
            closed_percent: 2.0,
            open: Some(-120.0),
            trades: 4,
            win_rate: Some(0.5),
        };
        let all = figures(&account, ("Balance".to_owned(), None), Vec::new());
        let said: Vec<&str> = all.iter().map(|figure| figure.value.as_str()).collect();
        assert_eq!(said, ["$51,000.00", "+2.00%"]);
        let widths = [80.0, 50.0, 60.0, 40.0, 30.0];
        assert_eq!(fitting(&widths, 2_000.0), 5);
        assert_eq!(fitting(&widths, 190.0 + 2.0 * GAP), 3);
        assert_eq!(fitting(&widths, 50.0), 2);
    }
}
