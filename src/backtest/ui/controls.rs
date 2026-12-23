//! Custom build: the replay's controls in a floating box over the charts, like the favorites
//! toolbar: a grip to move it by, back to the start, one bar back, play or pause, one bar
//! forward, the speed and the jumps to the next Asia, London or New York opening. The replay bar at the top keeps the date, the resolution, the timeline and
//! the way out.
//!
//! The box sits at the bottom left of the charts until it is moved. Dragging the grip keeps its place
//! in egui's memory until the pointer is let go, and only then reports `Moved` for the caller to
//! save; a right-click on the grip offers to put it back.

use super::widgets;
use crate::backtest::session::Session;
use crate::model::drawings::favorites::BarPrefs;
use crate::ui::replay::bar::{self, ReplayBarAction, ReplayBarInput};
use crate::ui::workspace::favorites_bar::{drag_in_progress, keep_drag, pair, region};
use crate::ui::{kit, theme};
use eframe::egui::{self, Context, CursorIcon, Id, Order, PointerButton, Pos2, Rect, Sense, Vec2, pos2, vec2};

const GRIP: f32 = 16.0;
const MARGIN_X: f32 = 8.0;
const MARGIN_Y: f32 = 5.0;
/// Space kept between the box and the bottom of the charts while it has not been moved: above
/// the time axis, the news flags and the notices that rise from the bottom of the window.
const BOTTOM_GAP: f32 = 76.0;
/// Space kept between the box and the left of the charts while it has not been moved: the
/// drawing toolbar of a selected drawing and the notices sit at the middle.
const LEFT_GAP: f32 = 16.0;
/// The size the box has before it has been drawn once (afterwards its drawn size is used).
const FIRST_SIZE: Vec2 = vec2(560.0, 40.0);

pub struct ControlsInput<'a> {
    /// Names the box's area, so each tab has its own.
    pub id: Id,
    pub bar: ReplayBarInput<'a>,
    pub prefs: BarPrefs,
    /// The charts' area, where a box that was never moved sits.
    pub area: Rect,
    /// The part of the window the box may be moved over.
    pub window: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ControlsAction {
    Replay(ReplayBarAction),
    /// Jump to the bar before `Session` next opens.
    Skip(Session),
    /// The box was let go here: the prefs to save.
    Moved(BarPrefs),
    /// Put the box back where an unmoved one sits.
    Reset,
}

/// Where the box's top-left corner is for a box of `size`: its saved place, or at the bottom
/// left of the charts.
pub fn resolve(prefs: &BarPrefs, area: Rect, window: Rect, size: Vec2) -> Pos2 {
    if prefs.in_window() {
        let at = prefs.resolve(region(area), region(window), pair(size));
        return pos2(at[0], at[1]);
    }
    let x = area.left() + LEFT_GAP;
    let y = area.bottom() - size.y - BOTTOM_GAP;
    pos2(
        x.max(area.left()),
        y.max(area.top()),
    )
}

/// `position`, brought inside the window.
fn clamped(position: Pos2, input: &ControlsInput, size: Vec2) -> Pos2 {
    let moved = BarPrefs::default().moved_to(pair(position.to_vec2()), region(input.window), pair(size));
    resolve(&moved, input.area, input.window, size)
}

/// The box's size as last drawn.
fn drawn_size(ctx: &Context, id: Id) -> Vec2 {
    ctx.memory(|memory| memory.area_rect(id))
        .map_or(FIRST_SIZE, |rect| rect.size())
}

pub fn show(ctx: &Context, input: &ControlsInput) -> Vec<ControlsAction> {
    let mut actions = Vec::new();
    let size = drawn_size(ctx, input.id);
    let drag_id = input.id.with("drag");
    let mut live = drag_in_progress(ctx, drag_id);
    if let Some(at) = live.as_mut() {
        *at = clamped(*at + ctx.input(|input| input.pointer.delta()), input, size);
        keep_drag(ctx, drag_id, *at);
    }
    let position = live.unwrap_or_else(|| resolve(&input.prefs, input.area, input.window, size));

    egui::Area::new(input.id)
        // Above the charts, below every popup, menu and dialog.
        .order(Order::Middle)
        .fixed_pos(position)
        .interactable(true)
        .show(ctx, |ui| {
            kit::menu_frame()
                .inner_margin(egui::Margin::symmetric(MARGIN_X as i8, MARGIN_Y as i8))
                .shadow(egui::Shadow::NONE)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        grip(ui, input, live.is_some(), drag_id, position, size, &mut actions);
                        body(ui, input, &mut actions);
                    });
                });
        });
    actions
}

fn grip(
    ui: &mut egui::Ui,
    input: &ControlsInput,
    dragging: bool,
    drag_id: Id,
    position: Pos2,
    size: Vec2,
    actions: &mut Vec<ControlsAction>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(GRIP, 28.0), Sense::hover());
    let grip = ui
        .interact(rect, input.id.with("grip"), Sense::click_and_drag())
        .on_hover_cursor(if dragging {
            CursorIcon::Grabbing
        } else {
            CursorIcon::Grab
        })
        .on_hover_text("Trascina per spostare i controlli del replay");
    if grip.drag_started_by(PointerButton::Primary) {
        let (pressed_at, now) = ui
            .ctx()
            .input(|input| (input.pointer.press_origin(), input.pointer.interact_pos()));
        let travelled = pressed_at.zip(now).map_or(Vec2::ZERO, |(from, to)| to - from);
        keep_drag(ui.ctx(), drag_id, clamped(position + travelled, input, size));
    }
    if grip.drag_stopped_by(PointerButton::Primary) {
        ui.ctx().data_mut(|data| data.remove::<crate::ui::workspace::favorites_bar::Drag>(drag_id));
        actions.push(ControlsAction::Moved(input.prefs.moved_to(
            pair(position.to_vec2()),
            region(input.window),
            pair(size),
        )));
    }
    grip.context_menu(|ui| {
        if ui.button("Rimetti i controlli in basso").clicked() {
            actions.push(ControlsAction::Reset);
            ui.close();
        }
    });
    let color = if grip.hovered() || dragging {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    for column in [-2.5, 2.5] {
        for line in [-5.0, 0.0, 5.0] {
            ui.painter()
                .circle_filled(rect.center() + vec2(column, line), 1.3, color);
        }
    }
}

fn body(ui: &mut egui::Ui, input: &ControlsInput, actions: &mut Vec<ControlsAction>) {
    let mut replay = Vec::new();
    bar::transport(ui, &input.bar, &mut replay);
    bar::speed_picker(ui, &input.bar, &mut replay);
    actions.extend(replay.into_iter().map(ControlsAction::Replay));
    divider(ui);
    let enabled = !input.bar.is_preparing && input.bar.engine.session.is_some();
    for session in Session::SKIPPABLE {
        let response = widgets::flat_button(
            ui,
            session.label(),
            None,
            enabled,
            Some(widgets::session_color(session)),
        )
        .on_hover_text(format!(
            "Salta all'apertura di {} ({}): il replay si ferma sulla candela prima",
            session.label(),
            session.hours()
        ));
        if response.clicked() {
            actions.push(ControlsAction::Skip(session));
        }
    }
}

fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, 20.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0, theme::separator()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::drawings::favorites::BarPlacement;

    fn area() -> Rect {
        Rect::from_min_size(pos2(60.0, 120.0), vec2(1000.0, 600.0))
    }

    fn window() -> Rect {
        Rect::from_min_size(pos2(0.0, 40.0), vec2(1400.0, 760.0))
    }

    #[test]
    fn an_unmoved_box_sits_at_the_bottom_left_of_the_charts() {
        let size = vec2(500.0, 40.0);
        let at = resolve(&BarPrefs::default(), area(), window(), size);
        assert_eq!(at, pos2(60.0 + LEFT_GAP, 720.0 - 40.0 - BOTTOM_GAP));
    }

    #[test]
    fn a_moved_box_comes_back_where_it_was_left_and_stays_in_the_window() {
        let size = vec2(500.0, 40.0);
        let left_at = pos2(100.0, 200.0);
        let moved = BarPrefs::default().moved_to(pair(left_at.to_vec2()), region(window()), pair(size));
        assert_eq!(resolve(&moved, area(), window(), size), left_at);
        // Saved far outside, it is brought back in.
        let outside = BarPrefs {
            placement: Some(BarPlacement { x: 7.0, y: -3.0 }),
            window: true,
            hidden: false,
        };
        let at = resolve(&outside, area(), window(), size);
        assert!(window().contains_rect(Rect::from_min_size(at, size)));
    }

    #[test]
    #[ignore = "writes pictures"]
    fn gallery_of_the_controls() {
        use crate::model::ReplayEngine;
        use crate::ui::render_tests::Screen;
        let _restore = theme::RestoreDefaultTheme;
        let mut engine = ReplayEngine::default();
        engine.start(1_100, "GBPUSD_PRO", (0..5).map(|i| 1_000 + i * 100).collect());
        let intervals = [crate::model::ReplayInterval::Automatic];
        for (name, light) in [("replay-controls-dark", false), ("replay-controls-light", true)] {
            let mut screen = Screen::new(vec2(800.0, 200.0));
            screen.ctx.set_theme(if light {
                egui::ThemePreference::Light
            } else {
                egui::ThemePreference::Dark
            });
            let input = ControlsInput {
                id: Id::new("controls"),
                bar: ReplayBarInput {
                    engine: &engine,
                    clock_ms: engine.current_ms(),
                    is_preparing: false,
                    notice: None,
                    resolved_interval: None,
                    available_intervals: &intervals,
                },
                prefs: BarPrefs::default(),
                area: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 200.0)),
                window: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 200.0)),
            };
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(vec![], |ui| {
                    theme::sync(ui.ctx());
                    ui.painter().rect_filled(ui.max_rect(), 0.0, theme::background());
                    show(ui.ctx(), &input);
                }));
            }
            screen.save(name, last.unwrap());
        }
    }
}
