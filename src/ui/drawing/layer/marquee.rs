//! Custom build: Option and a drag with the cursor draws a rectangle, and letting go selects
//! every drawing inside it, so that one Delete takes them all away.

use super::*;

/// Whether `drawing` is inside `rect`: all of its anchors. A line that crosses the whole chart
/// has only one coordinate that places it, so that one alone is asked.
fn inside(drawing: &Drawing, rect: Rect, proj: &Projection) -> bool {
    let points: Vec<Pos2> = drawing
        .anchors()
        .into_iter()
        .map(|anchor| proj.point(anchor))
        .collect();
    !points.is_empty()
        && points.iter().all(|point| match drawing.tool() {
            Some(Tool::HorizontalLine) => rect.y_range().contains(point.y),
            Some(Tool::HorizontalRay) => {
                rect.y_range().contains(point.y) && point.x <= rect.right()
            }
            Some(Tool::VerticalLine) => rect.x_range().contains(point.x),
            _ => rect.contains(*point),
        })
}

/// The drawings a rectangle takes: those shown and not locked, which are the ones Delete can
/// take away.
pub(super) fn taken(rect: Rect, frame: &DrawingFrame, proj: &Projection) -> Vec<u64> {
    frame
        .drawings
        .iter()
        .filter(|drawing| frame.shows(drawing) && !drawing.locked() && inside(drawing, rect, proj))
        .map(Drawing::id)
        .collect()
}

pub(super) fn paint(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, 0.0, crate::ui::kit::primary(0.10));
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, crate::ui::kit::primary(0.60)),
        egui::StrokeKind::Inside,
    );
}
