//! Custom build: a prop firm's rules on screen: the table of a challenge's phases, and the sheet that
//! says how far each rule is from being met or broken in the one being played.

use super::widgets;
use crate::backtest::BacktestState;
use crate::backtest::prop::{DAILY_LOSS, FIRM, GUARD, MAX_LOSS, PROFITABLE_DAYS, Phase, Standing};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::theme;
use eframe::egui::{self, Align2, Color32, Id, Rect, Sense, Ui, pos2, vec2};

const ROW: f32 = 26.0;
const WIDTH: f32 = 520.0;

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

/// The rules phase by phase; `now` is lit.
pub fn rules_table(ui: &mut Ui, now: Option<Phase>) {
    let days = |phase: Phase| if phase == Phase::Funded { "—".to_owned() } else { PROFITABLE_DAYS.to_string() };
    let rows: [(&str, [String; 3]); 6] = [
        ("Profit target", Phase::ALL.map(|phase| phase.target().map_or("—".to_owned(), percent))),
        ("Daily loss", Phase::ALL.map(|_| percent(DAILY_LOSS))),
        ("Max loss, static", Phase::ALL.map(|_| percent(MAX_LOSS))),
        ("Profitable days (at least 0.5%)", Phase::ALL.map(days)),
        ("Goat Guard, open loss", ["—".to_owned(), "—".to_owned(), percent(GUARD)]),
        ("Max profit per day", ["—".to_owned(), "—".to_owned(), "$4,000".to_owned()]),
    ];
    let width = ui.available_width();
    let column = 92.0;
    let line = |ui: &mut Ui, title: &str, cells: [&str; 3], head: bool| {
        let (rect, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
        widgets::paint_text(ui, rect.left_center(), Align2::LEFT_CENTER, title, size::CALLOUT, REGULAR, theme::text_secondary());
        for (index, cell) in cells.iter().enumerate() {
            let right = rect.right() - column * (2 - index) as f32;
            let lit = now.is_none_or(|now| now == Phase::ALL[index]);
            widgets::paint_text(
                ui,
                pos2(right, rect.center().y),
                Align2::RIGHT_CENTER,
                cell,
                size::CALLOUT,
                if head { SEMIBOLD } else { MEDIUM },
                if lit { theme::text_primary() } else { theme::text_tertiary() },
            );
        }
        ui.painter().hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1.0, theme::separator()));
    };
    line(ui, "Rules", Phase::ALL.map(Phase::label), true);
    for (title, cells) in &rows {
        line(ui, title, [&cells[0], &cells[1], &cells[2]], false);
    }
}

/// How far a rule is: its words, the share of it used and the colour that says how close it is.
pub struct Gauge {
    pub title: &'static str,
    pub value: String,
    pub share: f32,
    /// A loss that ends the challenge once it is whole.
    pub is_loss: bool,
    pub color: Color32,
}

fn worry(share: f64) -> Color32 {
    if share >= 0.8 {
        widgets::down()
    } else if share >= 0.5 {
        kit::ORANGE
    } else {
        theme::text_secondary()
    }
}

/// The challenge's gauges, the most telling first.
pub fn gauges(standing: &Standing) -> Vec<Gauge> {
    let mut out = Vec::new();
    if let Some(target) = standing.target() {
        let share = (standing.profit() / target).clamp(0.0, 1.0);
        out.push(Gauge {
            title: "Target",
            value: format!("{} / {}", number(standing.profit()), number(target)),
            share: share as f32,
            is_loss: false,
            color: widgets::up(),
        });
    }
    let daily = standing.daily_used() / standing.daily_limit.max(f64::MIN_POSITIVE);
    out.push(Gauge {
        title: "Today's loss",
        value: format!("{} / {}", number(standing.daily_used()), number(standing.daily_limit)),
        share: daily.clamp(0.0, 1.0) as f32,
            is_loss: true,
        color: worry(daily),
    });
    let whole = standing.size * MAX_LOSS;
    let most = standing.max_used() / whole;
    out.push(Gauge {
        title: "Max loss",
        value: format!("{} / {}", number(standing.max_used()), number(whole)),
        share: most.clamp(0.0, 1.0) as f32,
            is_loss: true,
        color: worry(most),
    });
    if standing.target().is_some() {
        let days = standing.profitable_days.min(PROFITABLE_DAYS);
        out.push(Gauge {
            title: "Profitable days",
            value: format!("{} / {PROFITABLE_DAYS}", standing.profitable_days),
            share: days as f32 / PROFITABLE_DAYS as f32,
            is_loss: false,
            color: widgets::up(),
        });
    } else {
        out.push(Gauge {
            title: "Goat Guard",
            value: format!("{} / 2", standing.guard),
            share: standing.guard as f32 / 2.0,
            is_loss: true,
            color: worry(standing.guard as f64 / 2.0),
        });
    }
    out
}

fn number(value: f64) -> String {
    widgets::money_text(value, false).trim_start_matches('$').to_owned()
}

pub fn paint_meter(ui: &Ui, rect: Rect, share: f32, color: Color32) {
    ui.painter().rect_filled(rect, 2.0, kit::primary(0.12));
    if share > 0.0 {
        let width = (rect.width() * share).max(4.0);
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(width, rect.height())), 2.0, color);
    }
}

/// The rules of the challenge being played and how it stands on each.
pub fn show(ctx: &egui::Context, state: &mut BacktestState) {
    if !state.showing_rules {
        return;
    }
    let Some(standing) = state.standing().cloned() else {
        state.showing_rules = false;
        return;
    };
    let title = format!("{} · {}", state.account_name(), standing.phase.label());
    let mut done = false;
    let (_, escaped) = sheet::show_escapable(ctx, Id::unique("backtest_prop_rules"), WIDTH, |ui| {
        sheet::inset(ui, |ui| {
            ui.add_space(20.0);
            sheet::header(ui, Icon::CheckmarkSeal, &title, &format!("Prop firm rules · {FIRM}, 2-phase Standard challenge"), theme::text_secondary());
            ui.add_space(16.0);
            let width = ui.available_width();
            for gauge in gauges(&standing) {
                let (rect, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                widgets::paint_text(ui, rect.left_top(), Align2::LEFT_TOP, gauge.title, size::BODY, REGULAR, theme::text_primary());
                widgets::paint_text(ui, rect.right_top(), Align2::RIGHT_TOP, &gauge.value, size::BODY, MEDIUM, theme::text_primary());
                paint_meter(ui, Rect::from_min_size(pos2(rect.left(), rect.top() + 22.0), vec2(width, 4.0)), gauge.share, gauge.color);
            }
            ui.add_space(8.0);
            rules_table(ui, Some(standing.phase));
            ui.add_space(12.0);
            let mut notes = vec![
                "The daily loss counts from 17:00 New York, from the higher of balance and equity. Open trades count too.".to_owned(),
            ];
            if standing.phase == Phase::Funded {
                notes.push(format!(
                    "Your split is {}. The first time the open loss reaches 2% it drops to 50%, the second time the \
                     account is closed.",
                    percent(standing.share()),
                ));
                notes.push(format!("Your profit split now: {}.", widgets::money_text(standing.profit().max(0.0) * standing.share(), false)));
                if standing.over_cap > 0.5 {
                    notes.push(format!("{} above $4,000 a day was taken off.", widgets::money_text(standing.over_cap, false)));
                }
            } else if standing.target_reached() {
                notes.push("Target reached: to pass you also need the profitable days and no open trade.".to_owned());
            }
            for note in notes {
                widgets::wrapped(ui, kit::text(note, size::CALLOUT, REGULAR, theme::text_secondary()));
                ui.add_space(6.0);
            }
            ui.add_space(8.0);
        });
        sheet::footer(ui, |ui| {
            done = kit::sheet_button(ui, "Done", true, true).clicked();
        });
    });
    if done || escaped {
        state.showing_rules = false;
    }
}
