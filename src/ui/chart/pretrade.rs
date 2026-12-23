//! The pre-trade board over a chart: the "Prima del limit" checklist and the anchored notes.
//!
//! The view only draws the [`Board`] it is given and says what was done to it; the workspace keeps
//! and saves it. Both float above the plot, are dragged by their top edge and keep their place as
//! a fraction of the chart, so they stay where they were put on every market and every size.

use crate::i18n::tr;
use crate::model::pretrade::{
    AnchoredNote, Board, BoardEdit, CHECKLIST_TITLE, ITEMS, MAX_NOTE_CHARS, Spot,
};
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Margin, Order, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};

/// The card's own colours: it is drawn as it is on paper, light on every chart theme.
const PAPER: Color32 = Color32::from_rgb(0xFA, 0xF9, 0xF6);
const INK: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x1F);
const MUTED: Color32 = Color32::from_rgb(0x6B, 0x6B, 0x6B);
const LINE: Color32 = Color32::from_rgb(0xE4, 0xE2, 0xDD);
const DONE: Color32 = Color32::from_rgb(0x2E, 0x9E, 0x5B);

const CHECKLIST_WIDTH: f32 = 190.0;
const NOTE_WIDTH: f32 = 200.0;
/// Room left for the price scale and the chart's header when the checklist sits in its corner.
const CORNER_INSET: Vec2 = vec2(72.0, 44.0);

/// Draws the board over `chart`, the plot of one chart card. `salt` tells the charts apart, as
/// each draws its own copy of the one board.
pub fn show(ctx: &egui::Context, chart: Rect, salt: u64, board: &Board) -> Vec<BoardEdit> {
    let mut edits = Vec::new();
    if chart.width() < 80.0 || chart.height() < 80.0 {
        return edits;
    }
    if !board.checklist.hidden {
        checklist(ctx, chart, salt, board, &mut edits);
    }
    for note in &board.notes {
        anchored_note(ctx, chart, salt, note, &mut edits);
    }
    edits
}

/// Where a spot is on `chart`.
fn at(chart: Rect, spot: Spot) -> Pos2 {
    chart.min + vec2(spot.x * chart.width(), spot.y * chart.height())
}

/// The spot of `pos` on `chart`.
fn spot_of(chart: Rect, pos: Pos2) -> Spot {
    let offset = pos - chart.min;
    Spot {
        x: offset.x / chart.width(),
        y: offset.y / chart.height(),
    }
    .clamped()
}

/// The spot a card at `from` is dragged to, kept wholly on the chart.
fn dragged(chart: Rect, from: Pos2, size: Vec2, delta: Vec2) -> Spot {
    let max = (chart.max - size).max(chart.min);
    spot_of(chart, (from + delta).clamp(chart.min, max))
}

fn checklist(
    ctx: &egui::Context,
    chart: Rect,
    salt: u64,
    board: &Board,
    edits: &mut Vec<BoardEdit>,
) {
    let list = &board.checklist;
    let corner = pos2(
        chart.right() - CORNER_INSET.x - CHECKLIST_WIDTH,
        chart.top() + CORNER_INSET.y,
    );
    let origin = list.at.map_or(corner, |spot| at(chart, spot));
    let area = egui::Area::new(Id::unique(("pretrade-checklist", salt)))
        .order(Order::Middle)
        .fixed_pos(origin)
        .constrain_to(chart)
        .show(ctx, |ui| {
            card(ui, PAPER, LINE, Margin::symmetric(9, 7), true, |ui| {
                ui.set_width(CHECKLIST_WIDTH);
                // The heading is the handle the card is dragged by.
                let head = ui
                    .horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(CHECKLIST_TITLE)
                                .font(FontId::proportional(11.5))
                                .strong()
                                .color(INK),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{}/{}", list.done(), ITEMS.len()))
                                    .font(FontId::monospace(10.0))
                                    .color(INK),
                            );
                        });
                    })
                    .response;
                let head = ui.interact(head.rect, ui.scope_id().with("head"), Sense::drag());
                ui.add_space(5.0);
                progress(ui, list.done());
                ui.add_space(5.0);
                for (index, item) in ITEMS.iter().enumerate() {
                    if row(ui, index, item.title, list.checked[index]).clicked() {
                        edits.push(BoardEdit::Toggle(index));
                    }
                }
                ui.add_space(2.0);
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(line, 0.0, LINE);
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    let footer = match list.next() {
                        Some(item) => format!("Prossimo: {}", item.short),
                        None => "Pronto per il limit".to_owned(),
                    };
                    ui.label(egui::RichText::new(footer).size(10.0).color(MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icons::button(ui, Icon::Xmark, 18.0, MUTED, tr!("Hide checklist"))
                            .clicked()
                        {
                            edits.push(BoardEdit::SetChecklistHidden(true));
                        }
                        if icons::button(ui, Icon::Undo, 18.0, MUTED, tr!("Uncheck all"))
                            .clicked()
                        {
                            edits.push(BoardEdit::ResetChecklist);
                        }
                    });
                });
                head
            })
        });
    let head = area.inner;
    if head.hovered() || head.dragged() {
        ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
    if head.dragged() {
        let delta = head.drag_delta();
        if delta != Vec2::ZERO {
            let size = area.response.rect.size();
            edits.push(BoardEdit::MoveChecklist(dragged(chart, origin, size, delta)));
        }
    }
}

/// The five segments under the heading: one filled for every checked line.
fn progress(ui: &mut Ui, done: usize) {
    let gap = 4.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
    let count = ITEMS.len() as f32;
    let width = (rect.width() - gap * (count - 1.0)) / count;
    for index in 0..ITEMS.len() {
        let left = rect.left() + index as f32 * (width + gap);
        let segment = Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()));
        let fill = if index < done { DONE } else { LINE };
        ui.painter().rect_filled(segment, 1.5, fill);
    }
}

/// One line: its number in a box (a check once done) and its title. The whole line is the
/// checkbox.
fn row(ui: &mut Ui, index: usize, title: &str, checked: bool) -> egui::Response {
    let height = 22.0;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let response = crate::ui::accessibility::label(response, title);
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, 4.0, Color32::from_black_alpha(8));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let boxed = Rect::from_center_size(pos2(rect.left() + 8.0, rect.center().y), Vec2::splat(14.0));
    if checked {
        painter.rect_filled(boxed, 3.0, DONE);
        icons::paint(painter, boxed.shrink(3.0), Icon::Check, Color32::WHITE);
    } else {
        painter.rect_stroke(boxed, 3.0, Stroke::new(1.0, LINE), StrokeKind::Inside);
        painter.text(
            boxed.center(),
            Align2::CENTER_CENTER,
            (index + 1).to_string(),
            FontId::proportional(9.0),
            MUTED,
        );
    }
    let color = if checked { MUTED } else { INK };
    painter.text(
        pos2(boxed.right() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(11.0),
        color,
    );
    response
}

fn anchored_note(
    ctx: &egui::Context,
    chart: Rect,
    salt: u64,
    note: &AnchoredNote,
    edits: &mut Vec<BoardEdit>,
) {
    let origin = at(chart, note.at);
    let id = Id::unique(("pretrade-note", salt, note.id));
    let text_id = Id::unique(("pretrade-note-text", salt, note.id));
    // Like TradingView's anchored text: plain text on the chart's own background. The frame, the
    // handle and the delete button show only while the pointer is on it or it is being written.
    let pointer = ctx.pointer_hover_pos();
    let active = ctx.memory(|memory| {
        memory.has_focus(text_id)
            || memory
                .area_rect(id)
                .is_some_and(|rect| pointer.is_some_and(|at| rect.contains(at)))
    });
    let border = if active { LINE } else { Color32::TRANSPARENT };
    let area = egui::Area::new(id)
        .order(Order::Middle)
        .fixed_pos(origin)
        .constrain_to(chart)
        .show(ctx, |ui| {
            card(ui, theme::chart_surface(), border, Margin::symmetric(6, 4), false, |ui| {
                ui.set_max_width(NOTE_WIDTH);
                // A strip along the top to drag it by, and the button that removes it.
                let head = ui
                    .horizontal(|ui| {
                        ui.set_height(14.0);
                        ui.add_space((ui.available_width() - 14.0).max(0.0));
                        if active
                            && icons::button(ui, Icon::Xmark, 14.0, MUTED, tr!("Delete note"))
                                .clicked()
                        {
                            edits.push(BoardEdit::RemoveNote(note.id));
                        }
                    })
                    .response;
                let grip = Rect::from_min_max(
                    head.rect.min,
                    pos2(head.rect.right() - 16.0, head.rect.bottom()),
                );
                let head = ui.interact(grip, ui.scope_id().with("head"), Sense::drag());
                let mut text = note.text.clone();
                let edit = egui::TextEdit::multiline(&mut text)
                    .id(text_id)
                    .frame(egui::Frame::NONE)
                    .desired_rows(1)
                    .desired_width(NOTE_WIDTH)
                    .text_color(theme::text_primary())
                    .font(FontId::proportional(13.0))
                    .char_limit(MAX_NOTE_CHARS)
                    .hint_text(tr!("Write a note…"));
                if ui.add(edit).changed() {
                    edits.push(BoardEdit::SetNoteText(note.id, text));
                }
                head
            })
        });
    let head = area.inner;
    if head.hovered() || head.dragged() {
        ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
    if head.dragged() {
        let delta = head.drag_delta();
        if delta != Vec2::ZERO {
            let size = area.response.rect.size();
            edits.push(BoardEdit::MoveNote(note.id, dragged(chart, origin, size, delta)));
        }
    }
}

/// A rounded card with a hairline border; `shadow` lifts it off the chart.
fn card<R>(
    ui: &mut Ui,
    fill: Color32,
    border: Color32,
    margin: Margin,
    shadow: bool,
    contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let mut frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(margin);
    if shadow {
        frame = frame.shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: Color32::from_black_alpha(30),
        });
    }
    frame
        .show(ui, |ui| {
            ui.style_mut().visuals.override_text_color = Some(INK);
            contents(ui)
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_dragged_past_the_edge_stops_at_it() {
        let chart = Rect::from_min_size(pos2(100.0, 50.0), vec2(1000.0, 500.0));
        let size = vec2(300.0, 200.0);
        let spot = dragged(chart, pos2(800.0, 60.0), size, vec2(400.0, -100.0));
        assert_eq!(at(chart, spot), pos2(800.0, 50.0));
    }

    #[test]
    fn a_spot_is_a_share_of_the_chart() {
        let chart = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 400.0));
        assert_eq!(spot_of(chart, pos2(400.0, 100.0)), Spot { x: 0.5, y: 0.25 });
    }
}
