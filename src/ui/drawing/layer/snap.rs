//! The magnet: pulls an anchor to the open, high, low or close of the nearest bar.
//!
//! It reads the projection's bars, which are the chart's constructed series (Renko bricks, Heikin
//! Ashi candles…) already cut at the replay cursor, so it follows the active chart type and can
//! never reach a bar the replay has not shown yet.

use super::Projection;
use crate::model::{Anchor, Drawing, Geometry, MagnetMode};
use eframe::egui::Pos2;

/// How near (px) the pointer must be to a price of a bar for the weak magnet to take it.
pub(super) const WEAK_RADIUS: f32 = 20.0;

/// The anchor `pointer` snaps to under `mode` on the bar at `column`, or `None` when it stays
/// where it is (magnet off, no bars, over the blank space beyond the data, or, for the weak
/// magnet, too far from the pointer).
pub(super) fn snap(
    pointer: Pos2,
    column: f32,
    proj: &Projection,
    mode: MagnetMode,
) -> Option<Anchor> {
    if mode == MagnetMode::Off || proj.times.len() == 0 || !column.is_finite() {
        return None;
    }
    let index = proj.times.index_of(proj.time(column)).round();
    if index < 0.0 || index >= proj.times.len() as f64 {
        return None;
    }
    let bar = proj.times.bar(index as usize)?;
    let x = proj.x(bar.open_time);
    let (price, y) = [bar.open, bar.high, bar.low, bar.close]
        .into_iter()
        .filter(|price| price.is_finite())
        .map(|price| (price, proj.scale.y(price)))
        .filter(|(_, y)| y.is_finite())
        .min_by(|a, b| (a.1 - pointer.y).abs().total_cmp(&(b.1 - pointer.y).abs()))?;
    if mode == MagnetMode::Weak && Pos2::new(x, y).distance(pointer) > WEAK_RADIUS {
        return None;
    }
    Some(Anchor {
        time_ms: bar.open_time,
        price,
    })
}

/// Custom build: how near (px) a position's entry must come to a drawn line to take its price.
pub(super) const LINE_RADIUS: f32 = 10.0;

/// Custom build: a level line an indicator draws on the price chart (PDH, PDL, a session's
/// high…), from one of the chart's bar numbers to a later one, or the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScriptLevel {
    pub from: i64,
    pub to: i64,
    pub price: f64,
    pub extend_left: bool,
    pub extend_right: bool,
}

/// Custom build: the price of the drawn line, or of the indicator's level, nearest to height `y`, within [`LINE_RADIUS`], for a
/// position whose entry stands at `x` and whose right edge is at `right`. A level line gives its
/// own price exactly, a sloped one the price it has at the entry's bar.
pub(super) fn line_price<'a>(
    lines: impl Iterator<Item = &'a Drawing>,
    levels: &[ScriptLevel],
    x: f32,
    right: f32,
    y: f32,
    proj: &Projection,
) -> Option<f64> {
    lines
        .filter_map(|drawing| match drawing.geometry()? {
            Geometry::HorizontalLine { at } => Some((at.price, proj.scale.y(at.price))),
            Geometry::HorizontalRay { at } => {
                (right >= proj.point(*at).x).then(|| (at.price, proj.scale.y(at.price)))
            }
            Geometry::TrendLine { a, b }
            | Geometry::Ray { a, b }
            | Geometry::InfoLine { a, b }
            | Geometry::ExtendedLine { a, b }
            | Geometry::TrendAngle { a, b } => {
                let points = proj.points(drawing.geometry()?, super::range::Level::of(drawing));
                let (pa, pb) = (points[0], points[1]);
                let t = (x - pa.x) / (pb.x - pa.x);
                let style = drawing.style()?;
                let reaches = t.is_finite()
                    && (t >= 0.0 || style.extend_left)
                    && (t <= 1.0 || style.extend_right);
                if !reaches {
                    return None;
                }
                // A level one keeps its price to the last digit.
                if a.price == b.price {
                    return Some((a.price, proj.scale.y(a.price)));
                }
                let at = pa.y + (pb.y - pa.y) * t;
                Some((proj.scale.price(at), at))
            }
            _ => None,
        })
        .chain(levels.iter().filter_map(|level| {
            // The position, from its entry to its right edge, has to lie along the line.
            let alongside = (level.extend_right || x <= proj.x_at_index(level.to as f64))
                && (level.extend_left || right >= proj.x_at_index(level.from as f64));
            alongside.then(|| (level.price, proj.scale.y(level.price)))
        }))
        .filter(|(price, at)| price.is_finite() && (at - y).abs() <= LINE_RADIUS)
        .min_by(|a, b| (a.1 - y).abs().total_cmp(&(b.1 - y).abs()))
        .map(|(price, _)| price)
}
