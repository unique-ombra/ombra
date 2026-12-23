//! Custom build: the strategy checklist's row (drawn in the sheet that opens when a trade closes,
//! [`super::close`]) and the sheet that edits the checklist.

use crate::backtest::BacktestState;
use crate::backtest::strategy::CheckItem;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use crate::ui::trade::panel_header;
use eframe::egui::{self, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

const BOX: f32 = 22.0;

/// One point: its box (numbered until ticked), its title and, for the point to look at now, its
/// detail. A click ticks it.
pub(super) fn row(ui: &mut Ui, width: f32, index: usize, item: &CheckItem, checked: bool, current: bool) -> egui::Response {
    let text_left = BOX + 12.0;
    let text_width = width - text_left;
    let title = kit::galley_rows(
        ui,
        &item.title,
        size::BODY,
        MEDIUM,
        if checked { theme::text_secondary() } else { theme::text_primary() },
        text_width,
        2,
    );
    let has_detail = !item.detail.trim().is_empty();
    let detail = (has_detail && current).then(|| {
        kit::galley_rows(ui, &item.detail, size::CAPTION + 0.5, REGULAR, theme::text_tertiary(), text_width, 3)
    });
    let text_height = title.size().y + detail.as_ref().map_or(0.0, |d| d.size().y + 2.0);
    let height = text_height.max(BOX) + if current { 16.0 } else { 10.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let response = ui
        .interact(rect, ui.scope_id().with(("checklist_row", index)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = if has_detail && !current {
        response.on_hover_text(&item.detail)
    } else {
        response
    };
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect.expand2(vec2(6.0, 0.0)), 8.0, kit::primary(0.05));
    }
    let top = rect.top() + if current { 8.0 } else { 5.0 };
    let mark = Rect::from_min_size(pos2(rect.left(), top), vec2(BOX, BOX));
    if checked {
        painter.rect_filled(mark, 6.0, theme::text_primary());
        icons::paint(painter, Rect::from_center_size(mark.center(), vec2(12.0, 12.0)), Icon::Check, theme::chrome());
    } else {
        painter.rect_stroke(mark, 6.0, Stroke::new(1.0, theme::card_border(response.hovered())), StrokeKind::Inside);
        let number = kit::galley(ui, &(index + 1).to_string(), size::CAPTION, MEDIUM, theme::text_secondary(), f32::INFINITY);
        painter.galley(mark.center() - number.size() / 2.0, number, theme::text_secondary());
    }
    let x = rect.left() + text_left;
    // The title sits level with the box when it is one line.
    let title_top = if title.size().y < BOX && detail.is_none() { mark.center().y - title.size().y / 2.0 } else { top + 1.0 };
    let title_height = title.size().y;
    painter.galley(pos2(x, title_top), title, theme::text_primary());
    if let Some(detail) = detail {
        painter.galley(pos2(x, title_top + title_height + 2.0), detail, theme::text_tertiary());
    }
    response
}

// MARK: The editor

/// The sheet that edits the strategy, while `state.editing_strategy`.
pub fn editor(ctx: &egui::Context, state: &mut BacktestState) {
    if !state.editing_strategy {
        return;
    }
    let mut changed = false;
    let mut done = false;
    let (_, outside) = kit::sheet::show_dismissable(ctx, Id::unique("strategy_editor"), 520.0, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(24, 22))
            .show(ui, |ui| {
                let width = 520.0 - 48.0;
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.label(kit::text("Strategia", size::TITLE2 + 3.0, SEMIBOLD, theme::text_primary()));
                ui.add_space(4.0);
                ui.label(kit::text(
                    "I punti da spuntare. Nel replay, a ogni TP, SL o break-even si apre la \
                     checklist: spunti i punti rispettati e salvi il trade nel journal.",
                    size::CALLOUT,
                    REGULAR,
                    theme::text_secondary(),
                ));
                ui.add_space(18.0);
                let strategy = &mut state.journal.strategy;
                changed |= kit::field(ui, "strategy_name", "Nome", None, "Prima del limit", &mut strategy.name, false)
                    .changed();
                ui.add_space(18.0);
                kit::field_title(ui, "Punti");
                let mut action = None;
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 420.0).max(200.0))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 8.0);
                        let count = strategy.items.len();
                        for index in 0..count {
                            let item = &mut strategy.items[index];
                            kit::input_frame(false)
                                .inner_margin(egui::Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(width - 26.0);
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing = vec2(10.0, 2.0);
                                        ui.label(kit::text(
                                            format!("{}", index + 1),
                                            size::CALLOUT,
                                            MEDIUM,
                                            theme::text_tertiary(),
                                        ));
                                        let fields = width - 26.0 - 20.0 - 90.0;
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                                            let title = kit::plain_field(
                                                ui,
                                                ui.scope_id().with(("strategy_item_title", index)),
                                                &mut item.title,
                                                "Punto",
                                                size::BODY,
                                                MEDIUM,
                                                fields,
                                            );
                                            if title.changed() {
                                                item.short.clear();
                                                changed = true;
                                            }
                                            changed |= kit::plain_field(
                                                ui,
                                                ui.scope_id().with(("strategy_item_detail", index)),
                                                &mut item.detail,
                                                "Dettaglio (facoltativo)",
                                                size::CALLOUT,
                                                REGULAR,
                                                fields,
                                            )
                                            .changed();
                                        });
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                            ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                                            if panel_header::glyph_response(ui, ui.scope_id().with(("strategy_remove", index)), Icon::Trash, false, "Togli questo punto").clicked() {
                                                action = Some(ItemAction::Remove(index));
                                            }
                                            // A missing arrow keeps its room, so the arrows of
                                            // every point stand in one column.
                                            let glyph = panel_header::CONTROL_HEIGHT + ui.spacing().item_spacing.x;
                                            if index + 1 < count {
                                                if panel_header::glyph_response(ui, ui.scope_id().with(("strategy_down", index)), Icon::ChevronDown, false, "Sposta giù").clicked() {
                                                    action = Some(ItemAction::Swap(index, index + 1));
                                                }
                                            } else {
                                                ui.add_space(glyph);
                                            }
                                            if index > 0 {
                                                if panel_header::glyph_response(ui, ui.scope_id().with(("strategy_up", index)), Icon::ChevronUp, false, "Sposta su").clicked() {
                                                    action = Some(ItemAction::Swap(index, index - 1));
                                                }
                                            } else {
                                                ui.add_space(glyph);
                                            }
                                        });
                                    });
                                });
                        }
                    });
                ui.add_space(8.0);
                if kit::push_button(ui, Some(Icon::Plus), "Aggiungi punto", strategy.items.len() < 12).clicked() {
                    action = Some(ItemAction::Add);
                }
                match action {
                    Some(ItemAction::Remove(index)) => {
                        strategy.items.remove(index);
                        state.ticks.remove(index);
                        changed = true;
                    }
                    Some(ItemAction::Swap(a, b)) => {
                        strategy.items.swap(a, b);
                        state.ticks.swap(a, b);
                        changed = true;
                    }
                    Some(ItemAction::Add) => {
                        strategy.items.push(CheckItem::default());
                        changed = true;
                    }
                    None => {}
                }
                ui.add_space(18.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::sheet_button(ui, "Fine", true, true).clicked() {
                        done = true;
                    }
                });
            });
    });
    let escaped = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if changed {
        state.ticks.fit(&state.journal.strategy);
        state.journal.save();
    }
    if done || outside || escaped {
        state.editing_strategy = false;
        // A point left without a title is dropped.
        let before = state.journal.strategy.items.len();
        let strategy = &mut state.journal.strategy;
        let mut index = 0;
        while index < strategy.items.len() {
            if strategy.items[index].title.trim().is_empty() {
                strategy.items.remove(index);
                state.ticks.remove(index);
            } else {
                index += 1;
            }
        }
        if strategy.name.trim().is_empty() {
            strategy.name = "Checklist".to_owned();
        }
        if before != state.journal.strategy.items.len() || changed {
            state.journal.save();
        }
    }
}

enum ItemAction {
    Remove(usize),
    Swap(usize, usize),
    Add,
}
