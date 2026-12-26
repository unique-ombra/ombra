//! Custom build: the screen a challenge's milestone brings up: a phase passed, the account funded, or
//! the challenge lost. A challenge is a climb: a ridge with a summit for each phase, and the person's own
//! balance curve is the path up to it. At the top the flag goes up and candles rain down.

use super::widgets;
use crate::backtest::prop::Phase;
use crate::backtest::{BacktestState, Choice, Milestone};
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::theme;
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

const WIDTH: f32 = 560.0;
const SCENE: f32 = 250.0;
/// Seconds to climb, for the flag to go up, and until the last candle is down.
const CLIMB: f32 = 1.5;
const FLAG: f32 = 0.5;
const RAIN: f32 = 3.2;
const GOLD: Color32 = Color32::from_rgb(255, 196, 61);

/// The summits, as shares of the scene, one for each of [`Phase::ALL`].
const SUMMITS: [(f32, f32); 3] = [(0.27, 0.55), (0.54, 0.42), (0.83, 0.25)];
/// The ridge under them.
const RIDGE: [(f32, f32); 9] = [
    (0.0, 0.86),
    (0.12, 0.72),
    SUMMITS[0],
    (0.38, 0.67),
    SUMMITS[1],
    (0.65, 0.54),
    SUMMITS[2],
    (0.93, 0.46),
    (1.0, 0.58),
];

pub fn show(ctx: &egui::Context, state: &mut BacktestState) {
    // The checklist of the trade that did it comes first, and what it came up over.
    if state.closing_now().is_some() || state.choosing.is_some() || state.review.is_some() {
        return;
    }
    let Some(milestone) = state.milestones.front().cloned() else {
        return;
    };
    let now = ctx.input(|input| input.time);
    let since = *state.milestone_since.get_or_insert(now);
    let time = (now - since) as f32;
    let (title, text, button) = words(&milestone);
    let entered = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let mut done = false;
    let mut again = false;
    let (_, escaped) = sheet::show_escapable(ctx, Id::unique("backtest_milestone"), WIDTH, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, SCENE), Sense::hover());
        scene(ui, rect, &milestone, time);
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(kit::text(&title, 28.0, SEMIBOLD, theme::text_primary()));
            ui.add_space(8.0);
        });
        sheet::inset(ui, |ui| {
            ui.vertical_centered(|ui| {
                widgets::wrapped(ui, kit::text(&text, size::BODY + 1.0, REGULAR, theme::text_secondary()));
            });
            ui.add_space(20.0);
            let failed = matches!(milestone, Milestone::Failed { .. });
            let width = ui.available_width();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if failed {
                    let half = (width - 10.0) / 2.0;
                    done = kit::large_prominent_button(ui, "Close", true, half).clicked();
                    again = kit::large_prominent_button(ui, "Start over", true, half).clicked();
                } else {
                    done = kit::large_prominent_button(ui, button, true, width).clicked();
                }
            });
            ui.add_space(20.0);
        });
    });
    let won = !matches!(milestone, Milestone::Failed { .. });
    if won && time > CLIMB {
        rain(ctx, time - CLIMB, matches!(milestone, Milestone::Funded { .. }));
    }
    if time < CLIMB + FLAG + RAIN {
        ctx.request_repaint();
    }
    if done || again || entered || escaped {
        state.milestones.pop_front();
        state.milestone_since = None;
        ctx.request_repaint();
    }
    if again && let Milestone::Failed { size, .. } = milestone {
        state.choose(Choice::NewChallenge(size));
    }
}

fn words(milestone: &Milestone) -> (String, String, &'static str) {
    match milestone {
        Milestone::Passed { name, size, passed } => {
            let made = widgets::money_text(passed.balance - size, true);
            let text = format!(
                "{name}: {made} in {} {} and {} trades, {} won.",
                passed.days,
                if passed.days == 1 { "day" } else { "days" },
                passed.trades,
                passed.wins,
            );
            if passed.phase == Phase::One {
                (
                    "First summit reached".to_owned(),
                    format!("{text} The balance starts again from {} and the target drops to 5%.", widgets::money_text(*size, false)),
                    "On to phase 2",
                )
            } else {
                ("Second summit reached".to_owned(), text, "Go to the funded account")
            }
        }
        Milestone::Funded { name, size } => (
            "You are funded".to_owned(),
            format!(
                "{name} is yours: {} to manage and 80% of the profits. No more targets, but the loss limits stay \
                     and now there is the Goat Guard.",
                widgets::money_text(*size, false)
            ),
            "Get serious",
        ),
        Milestone::Failed { name, phase, failure, .. } => (
            "Challenge lost".to_owned(),
            format!(
                "{name}, {}. {}: equity reached {} and the limit was {}. The mountain is still there.",
                phase.label().to_lowercase(),
                failure.rule.label(),
                widgets::money_text(failure.equity, false),
                widgets::money_text(failure.floor, false),
            ),
            "",
        ),
    }
}

/// Fast then slow.
fn eased(share: f32) -> f32 {
    1.0 - (1.0 - share.clamp(0.0, 1.0)).powi(3)
}

fn scene(ui: &Ui, rect: Rect, milestone: &Milestone, time: f32) {
    let painter = ui.painter().with_clip_rect(rect);
    let at = |(x, y): (f32, f32)| pos2(rect.left() + rect.width() * x, rect.top() + rect.height() * y);
    painter.rect_filled(rect, egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }, theme::background());
    // A farther range, then the ridge: a quad under each stretch, since neither is convex.
    let ground = |points: &[Pos2], color: Color32| {
        for pair in points.windows(2) {
            painter.add(Shape::convex_polygon(
                vec![pair[0], pair[1], pos2(pair[1].x, rect.bottom()), pos2(pair[0].x, rect.bottom())],
                color,
                Stroke::NONE,
            ));
        }
    };
    let far = [(0.0, 0.62), (0.15, 0.44), (0.3, 0.6), (0.44, 0.34), (0.6, 0.52), (0.7, 0.4), (0.86, 0.5), (1.0, 0.3)].map(at);
    ground(&far, theme::ink(10));
    let ridge = RIDGE.map(at);
    ground(&ridge, theme::ink(26));

    let (goal, curve, failed): (usize, Vec<f64>, bool) = match milestone {
        Milestone::Passed { passed, .. } => (usize::from(passed.phase == Phase::Two), passed.curve.clone(), false),
        Milestone::Funded { .. } => (2, vec![0.0, 0.3, 0.24, 0.55, 0.46, 0.8, 0.74, 1.0], false),
        Milestone::Failed { phase, .. } => (
            Phase::ALL.iter().position(|found| found == phase).unwrap_or(0),
            vec![0.0, 0.34, 0.22, 0.5, 0.36, 0.42, -0.35, -1.0],
            true,
        ),
    };
    // Up to the last summit reached along the ridge, then the balance's own way to the next.
    let stops: [Pos2; 4] = [at((0.03, 0.83)), at(SUMMITS[0]), at(SUMMITS[1]), at(SUMMITS[2])];
    for pair in stops[..=goal].windows(2) {
        painter.line_segment([pair[0], pair[1]], Stroke::new(2.0, theme::ink(90)));
    }
    let (from, to) = (stops[goal], stops[goal + 1]);
    let (first, last) = (curve[0], curve.last().copied().unwrap_or(1.0));
    let span = if failed { 1.0 } else { (last - first).max(1e-9) };
    // Where a lost one ends.
    let floor = from.y + (rect.bottom() - from.y) * 0.4;
    let path: Vec<Pos2> = curve
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let along = index as f32 / (curve.len() - 1).max(1) as f32;
            let high = ((value - first) / span) as f32;
            let toward = if failed && high < 0.0 { from.y - floor } else { to.y - from.y };
            pos2(from.x + (to.x - from.x) * along, from.y + toward * high)
        })
        .collect();
    let color = if failed { widgets::down() } else { widgets::up() };
    let head = climb(&painter, &path, eased(time / CLIMB), Stroke::new(3.0, color));
    if failed {
        painter.extend(Shape::dashed_line(
            &[pos2(rect.left(), floor), pos2(rect.right(), floor)],
            Stroke::new(1.0, theme::ink(80)),
            5.0,
            5.0,
        ));
        widgets::paint_text(ui, pos2(rect.right() - 14.0, floor + 6.0), Align2::RIGHT_TOP, "limit", size::CAPTION + 1.0, REGULAR, theme::text_secondary());
    }
    painter.circle_filled(head, 5.0, color);

    let up = eased((time - CLIMB) / FLAG);
    for (index, summit) in SUMMITS.into_iter().enumerate() {
        let reached = index < goal || (index == goal && !failed);
        let raised = if index == goal { up } else { 1.0 };
        let tint = if !reached {
            theme::ink(70)
        } else if index == 2 {
            GOLD
        } else {
            widgets::up()
        };
        let foot = at(summit);
        let top = foot - vec2(0.0, 40.0);
        painter.line_segment([foot, top], Stroke::new(2.0, theme::ink(if reached { 200 } else { 70 })));
        // It waves a little once it is up.
        let wave = (time * 5.0).sin() * 1.5 * raised;
        let cloth = top.lerp(foot, (1.0 - raised) * 0.55);
        if reached {
            painter.add(Shape::convex_polygon(
                vec![cloth, cloth + vec2(26.0, 7.0 + wave), cloth + vec2(0.0, 15.0)],
                tint,
                Stroke::NONE,
            ));
        }
        widgets::paint_text(
            ui,
            // Beside the path, which comes up from the left.
            pos2(foot.x + 7.0, foot.y + 16.0),
            Align2::LEFT_TOP,
            Phase::ALL[index].label(),
            size::CALLOUT,
            if reached { SEMIBOLD } else { MEDIUM },
            if reached { theme::text_primary() } else { theme::text_tertiary() },
        );
    }
}

/// Draws the first `share` of `path` by length; where it ends.
fn climb(painter: &egui::Painter, path: &[Pos2], share: f32, stroke: Stroke) -> Pos2 {
    let whole: f32 = path.windows(2).map(|pair| pair[0].distance(pair[1])).sum();
    let mut left = whole * share;
    let mut head = path[0];
    for pair in path.windows(2) {
        let length = pair[0].distance(pair[1]);
        if left <= 0.0 {
            break;
        }
        head = pair[0].lerp(pair[1], (left / length.max(1e-3)).min(1.0));
        painter.line_segment([pair[0], head], stroke);
        left -= length;
    }
    head
}

/// Candles falling over the window, `time` after the first: green and red, gold for a funded account.
fn rain(ctx: &egui::Context, time: f32, golden: bool) {
    if time > FLAG + RAIN {
        return;
    }
    let screen = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("backtest_milestone_rain")));
    // The same numbers for the same candle, frame after frame.
    let roll = |index: u32, salt: u32| {
        let mixed = (index.wrapping_mul(374_761_393) ^ salt.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177);
        ((mixed ^ (mixed >> 15)) % 1_000) as f32 / 1_000.0
    };
    for index in 0..if golden { 140 } else { 80 } {
        let own = time - roll(index, 1) * 1.1;
        if own < 0.0 {
            continue;
        }
        let y = screen.top() - 30.0 + own * (screen.height() * (0.42 + roll(index, 2) * 0.3)) + own * own * 40.0;
        let x = screen.left() + screen.width() * roll(index, 3) + (own * 3.0 + index as f32).sin() * 14.0;
        let turn = (own * 2.4 + index as f32).sin() * 0.7;
        let fade = ((FLAG + RAIN - time) / 0.8).clamp(0.0, 1.0);
        let color = match index % 3 {
            0 if golden => GOLD,
            1 => widgets::down(),
            _ if golden && index % 2 == 0 => GOLD,
            _ => widgets::up(),
        }
        .gamma_multiply(fade);
        let half = 6.0 + roll(index, 4) * 7.0;
        let along = vec2(turn.sin(), -turn.cos());
        let side = vec2(along.y, -along.x) * 3.5;
        let middle = pos2(x, y);
        painter.line_segment([middle - along * (half + 5.0), middle + along * (half + 5.0)], Stroke::new(1.5, color));
        painter.add(Shape::convex_polygon(
            vec![middle - along * half - side, middle + along * half - side, middle + along * half + side, middle - along * half + side],
            color,
            Stroke::NONE,
        ));
    }
}
