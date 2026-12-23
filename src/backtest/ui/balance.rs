//! Custom build: the simulated account in one strip under the charts while the replay bar is up, as
//! FX Replay shows it: the balance, how far this replay has taken it in %, what the open trade is
//! worth and the count of trades, at the middle; which account it is at the left; the buttons that
//! manage the open trade by hand, the dashboard and the account's settings at the right. On a prop
//! challenge how far each rule is comes before the counts. Everything else is the chart's.

use super::{prop, start, widgets};
use crate::backtest::journal::RunAccount;
use crate::backtest::trade::Status;
use crate::backtest::{Account, BacktestState, Request, Tracked};
use crate::model::forecast::position::Side;
use crate::ui::kit::{self, BOLD, MEDIUM, SEMIBOLD, size};
use crate::ui::theme;
use degenview_market_core::market::custom;
use eframe::egui::{self, Align2, Color32, Rect, Response, Stroke, Ui, pos2, vec2};

pub const HEIGHT: f32 = 62.0;

/// The room of each figure: fixed, so none moves as the digits of another change.
const BALANCE_WIDTH: f32 = 156.0;
const PERCENT_WIDTH: f32 = 132.0;
const OPEN_WIDTH: f32 = 116.0;
const COUNT_WIDTH: f32 = 82.0;
const EDGE: f32 = 14.0;
const GAUGE_WIDTH: f32 = 142.0;
const MENU_WIDTH: f32 = 300.0;

const SHARES: [f64; 3] = [0.25, 0.5, 0.75];

/// The % written large in the bar: how far the closed trades have taken the account from where it
/// started, so it always agrees with the balance beside it. The open trade has its own figure.
fn shown_percent(account: &Account) -> f64 {
    account.closed_percent
}

struct Figure {
    title: &'static str,
    value: String,
    size: f32,
    weight: f32,
    color: Color32,
    width: f32,
    /// How much of a rule is used, under the figure, and its colour.
    meter: Option<(f32, Color32)>,
}

fn figures(account: &Account, gauges: Vec<prop::Gauge>) -> Vec<Figure> {
    let percent = shown_percent(account);
    let mut out = vec![
        Figure {
            title: "Saldo",
            value: widgets::money_text(account.balance, false),
            size: 23.0,
            weight: SEMIBOLD,
            color: theme::text_primary(),
            width: BALANCE_WIDTH,
            meter: None,
        },
        Figure {
            title: "Risultato",
            value: widgets::signed_percent(percent),
            size: 23.0,
            weight: BOLD,
            color: widgets::result_color(percent),
            width: PERCENT_WIDTH,
            meter: None,
        },
        Figure {
            title: "In corso",
            value: account.open.map_or("—".to_owned(), |open| widgets::money_text(open, true)),
            size: 17.0,
            weight: SEMIBOLD,
            color: account.open.map_or(theme::text_tertiary(), widgets::result_color),
            width: OPEN_WIDTH,
            meter: None,
        },
        Figure {
            title: "Trade",
            value: account.trades.to_string(),
            size: 17.0,
            weight: SEMIBOLD,
            color: theme::text_primary(),
            width: COUNT_WIDTH,
            meter: None,
        },
        Figure {
            title: "Winrate",
            value: widgets::percent_text(account.win_rate),
            size: 17.0,
            weight: SEMIBOLD,
            color: theme::text_primary(),
            width: COUNT_WIDTH,
            meter: None,
        },
    ];
    // After the balance and its %.
    let rules = gauges.into_iter().map(|gauge| Figure {
        title: gauge.title,
        value: gauge.value,
        size: 14.0,
        weight: SEMIBOLD,
        color: theme::text_primary(),
        width: GAUGE_WIDTH,
        meter: Some((gauge.share, gauge.color)),
    });
    out.splice(2..2, rules);
    out
}

/// The figures that fit in `room`, the first ones first: the balance and the % always.
fn fitting(figures: &[Figure], room: f32) -> usize {
    let mut used = 0.0;
    figures
        .iter()
        .take_while(|figure| {
            used += figure.width;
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
    let actions = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(EDGE, 0.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                account_menu(ui, state);
                dashboard_button(ui, state);
                manage(ui, state, &mut requests);
                ui.min_rect().left()
            },
        )
        .inner;
    let left = paint_account(ui, rect, state);
    let gauges = state.standing().map(prop::gauges).unwrap_or_default();
    paint_figures(ui, rect, left, actions, &state.account(), gauges);
    requests
}

/// Which account it is and how it is going, at the left; where it ends.
fn paint_account(ui: &Ui, rect: Rect, state: &BacktestState) -> f32 {
    let left = rect.left() + EDGE;
    // A narrow bar keeps its room for the balance.
    if rect.width() < 900.0 {
        return left;
    }
    let (note, dot) = match (state.standing(), state.room_now()) {
        (Some(standing), _) if standing.failed.is_some() => ("Sfida persa".to_owned(), Some(widgets::down())),
        (Some(standing), _) => (standing.phase.label().to_owned(), None),
        (None, Some((_, _, present))) if present > 0 => ("Amico collegato".to_owned(), Some(widgets::up())),
        (None, Some((room, true, _))) if room.friends.is_empty() => ("In attesa dell'amico".to_owned(), Some(kit::ORANGE)),
        (None, Some((_, true, _))) => ("Amico non collegato".to_owned(), Some(kit::ORANGE)),
        (None, Some((_, false, _))) => ("Connessione in corso".to_owned(), Some(kit::ORANGE)),
        (None, None) => (format!("da {}", widgets::money_text(state.account().start, false)), None),
    };
    let name = widgets::paint_text(ui, pos2(left, rect.top() + 13.0), Align2::LEFT_TOP, &state.account_name(), size::BODY, SEMIBOLD, theme::text_primary());
    let mut x = left;
    if let Some(dot) = dot {
        ui.painter().circle_filled(pos2(x + 3.5, rect.top() + 41.0), 3.5, dot);
        x += 13.0;
    }
    let note = widgets::paint_text(ui, pos2(x, rect.top() + 41.0), Align2::LEFT_CENTER, &note, size::SUBHEADLINE, MEDIUM, theme::text_secondary());
    name.right().max(note.right()) + EDGE
}

/// The figures at the middle of the bar, or as far left of it as the buttons need.
fn paint_figures(ui: &Ui, rect: Rect, left: f32, actions: f32, account: &Account, gauges: Vec<prop::Gauge>) {
    let all = figures(account, gauges);
    let shown = &all[..fitting(&all, actions - EDGE - left)];
    let width: f32 = shown.iter().map(|figure| figure.width).sum();
    let mut x = (rect.center().x - width / 2.0).min(actions - EDGE - width).max(left);
    for (index, figure) in shown.iter().enumerate() {
        let middle = x + figure.width / 2.0;
        if index > 0 {
            ui.painter().vline(
                x,
                (rect.top() + 16.0)..=(rect.bottom() - 14.0),
                Stroke::new(1.0, theme::separator()),
            );
        }
        widgets::paint_text(
            ui,
            pos2(middle, rect.top() + 9.0),
            Align2::CENTER_TOP,
            figure.title,
            size::SUBHEADLINE,
            MEDIUM,
            theme::text_secondary(),
        );
        widgets::paint_text(
            ui,
            pos2(middle, rect.top() + if figure.meter.is_some() { 36.0 } else { 40.0 }),
            Align2::CENTER_CENTER,
            &figure.value,
            figure.size,
            figure.weight,
            figure.color,
        );
        if let Some((share, color)) = figure.meter {
            let meter = Rect::from_center_size(pos2(middle, rect.top() + 50.0), vec2(figure.width - 32.0, 3.0));
            prop::paint_meter(ui, meter, share, color);
        }
        x += figure.width;
    }
}

fn dashboard_button(ui: &mut Ui, state: &mut BacktestState) {
    let open = state.dashboard.open;
    if widgets::flat_button(ui, if open { "Chiudi statistiche" } else { "Statistiche" }, None, true, None)
        .on_hover_text("Tutte le statistiche del backtest, sotto il grafico")
        .clicked()
    {
        state.dashboard.open = !open;
    }
}

/// The account's risk and rules, another account, and the checklist.
fn account_menu(ui: &mut Ui, state: &mut BacktestState) {
    let button = widgets::flat_button(ui, "Conto", None, true, None)
        .on_hover_text("Cambia conto, rischio per trade e checklist");
    kit::menu_popup(&button).width(MENU_WIDTH).show(|ui| {
        ui.set_width(MENU_WIDTH - 16.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let width = ui.available_width();
        if state.run_id().is_some() && widgets::flat_button(ui, "Cambia conto", Some(width), true, None).clicked() {
            state.choosing = Some(start::StartState::of(state));
            ui.close();
        }
        if state.standing().is_some() && widgets::flat_button(ui, "Regole prop firm", Some(width), true, None).clicked() {
            state.showing_rules = true;
            ui.close();
        }
        if let Some(RunAccount::Shared { room }) = state.run_account()
            && widgets::flat_button(ui, "Copia codice stanza", Some(width), true, None).on_hover_text(room).clicked()
        {
            ui.ctx().copy_text(room.clone());
            ui.close();
        }
        widgets::caption(ui, "Rischio per trade");
        if let Some(value) = choice(ui, &start::RISK, state.journal.settings.risk_percent, width) {
            state.journal.settings.risk_percent = value;
            state.save_settings();
        }
        if widgets::flat_button(ui, "Modifica checklist", Some(width), true, None).clicked() {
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
            "Torna al timeframe del replay per gestire il trade"
        })
    };
    let close = hint(
        widgets::flat_button(ui, "Chiudi", None, enabled, None),
        "Chiude il trade al prezzo dell'ultima candela",
    );
    let partial = hint(
        widgets::flat_button(ui, "Parziale", None, enabled, None),
        "Chiude una parte del trade al prezzo dell'ultima candela",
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
                        let label = if several { format!("{part} di {}", name(trade)) } else { part };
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
        "{side} {} da {}",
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
        let all = figures(&account, Vec::new());
        assert_eq!(fitting(&all, 2_000.0), 5);
        assert_eq!(fitting(&all, BALANCE_WIDTH + PERCENT_WIDTH + OPEN_WIDTH), 3);
        assert_eq!(fitting(&all, 50.0), 2);
        assert_eq!((all[0].value.as_str(), all[2].value.as_str()), ("51.000 $", "-120 $"));
    }
}
