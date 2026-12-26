//! Paints a chart template's colours beside its name: a few candles on its canvas, then the
//! target and stop zones of its positions, so a look is recognised before it is applied.

use crate::model::chart::template::swatch::{CandleColors, TemplateSwatch};
use crate::ui::chart::canvas::rgba;
use crate::ui::{kit, theme};
use eframe::egui::{Painter, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};

/// The size a menu row and the manager give a swatch.
pub const SIZE: Vec2 = vec2(96.0, 26.0);

/// Rising or not, then the wick's and the body's top and bottom, from 0 (top) to 1.
const CANDLES: [(bool, f32, f32, f32, f32); 6] = [
    (false, 0.22, 0.86, 0.34, 0.74),
    (true, 0.40, 0.98, 0.52, 0.86),
    (true, 0.12, 0.72, 0.22, 0.60),
    (false, 0.06, 0.62, 0.18, 0.48),
    (true, 0.10, 0.70, 0.20, 0.58),
    (true, 0.00, 0.46, 0.08, 0.34),
];
const STEP: f32 = 10.0;
const BODY: f32 = 7.0;

pub fn paint(painter: &Painter, rect: Rect, swatch: &TemplateSwatch) {
    let ground = swatch.background.map_or_else(theme::surface, rgba);
    painter.rect_filled(rect, 4.0, ground);
    let inner = rect.shrink2(vec2(5.0, 3.0));
    let y = |at: f32| (inner.top() + at * inner.height()).round();
    // A template with no positions of its own has its candles in the middle.
    let run = STEP * CANDLES.len() as f32;
    let left = if swatch.zones.is_some() {
        inner.left()
    } else {
        rect.center().x - run / 2.0
    };
    for (index, &(rising, high, low, top, bottom)) in CANDLES.iter().enumerate() {
        let look = if rising { &swatch.up } else { &swatch.down };
        let x = (left + STEP * (index as f32 + 0.5)).round();
        candle(painter, x, [y(high), y(low), y(top), y(bottom)], look);
    }
    if let Some(zones) = swatch.zones {
        let (from, to) = (left + run + 3.0, inner.right());
        let split = y(0.64);
        for (color, top, bottom) in [
            (zones.profit, y(0.0), split),
            (zones.stop, split, y(1.0)),
        ] {
            let zone = Rect::from_min_max(pos2(from, top), pos2(to, bottom));
            painter.rect_filled(zone, 0.0, rgba(color));
        }
        painter.hline(from..=to, split, Stroke::new(1.0, theme::text_secondary()));
    }
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, kit::hairline()),
        StrokeKind::Inside,
    );
}

fn candle(painter: &Painter, x: f32, [high, low, top, bottom]: [f32; 4], look: &CandleColors) {
    if let Some(wick) = look.wick {
        let stroke = Stroke::new(1.0, rgba(wick));
        painter.vline(x, high..=top, stroke);
        painter.vline(x, bottom..=low, stroke);
    }
    let body = Rect::from_min_max(pos2(x - BODY / 2.0, top), pos2(x + BODY / 2.0, bottom));
    if let Some(color) = look.body {
        painter.rect_filled(body, 0.0, rgba(color));
    }
    if let Some(border) = look.border {
        painter.rect_stroke(
            body,
            0.0,
            Stroke::new(1.0, rgba(border)),
            StrokeKind::Inside,
        );
    }
}
