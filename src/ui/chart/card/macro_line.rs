//! Custom build: one row under the values line with the interest rates behind the market, their
//! difference, inflation and the next release that matters ([`macro_data`]). It has the values
//! line's height, text size and patch, and like it drops its last items where there is no room.

use super::frame::FrameData;
use super::values_line::{self, LINE_HEIGHT};
use super::*;
use crate::service::macro_data::{self, Market, Summary};
use std::sync::Arc;

const TEXT_SIZE: f32 = 13.0;
const LEFT: f32 = 8.0;
const ITEM_GAP: f32 = 16.0;
const PATCH_PAD: f32 = 4.0;
const MONTHS: [&str; 12] = [
    "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
];

/// A piece of an item, and whether it is a figure (in the chart's text colour) or its label.
type Piece = (String, bool);

fn number(value: f64, decimals: usize) -> String {
    format!("{value:.decimals$}").replace('.', ",")
}

fn percent(value: Option<f64>, decimals: usize) -> Piece {
    let text = value.map_or_else(
        || "n.d.".to_owned(),
        |value| format!("{}%", number(value, decimals)),
    );
    (text, value.is_some())
}

fn label(text: &str) -> Piece {
    (text.to_owned(), false)
}

/// `8 gen`, or `oggi 14:30` on the day itself.
fn day(at_ms: i64, now_ms: i64, zone: &jiff::tz::TimeZone) -> Option<String> {
    let local = |ms| Some(zone.to_datetime(jiff::Timestamp::from_millisecond(ms).ok()?));
    let (at, now) = (local(at_ms)?, local(now_ms)?);
    Some(if at.date() == now.date() {
        format!("oggi {:02}:{:02}", at.hour(), at.minute())
    } else {
        format!("{} {}", at.day(), MONTHS[at.month() as usize - 1])
    })
}

fn items(summary: &Summary, now_ms: i64, zone: &jiff::tz::TimeZone) -> Vec<Vec<Piece>> {
    let [rate, other_rate] = summary.rates;
    let [inflation, other_inflation] = summary.inflation;
    let mut items = match summary.market {
        Market::Pair(one, two) => {
            let difference = rate.zip(other_rate).map(|(rate, other)| {
                let difference = rate - other;
                let sign = match difference {
                    d if d > 0.004 => "+",
                    d if d < -0.004 => "−",
                    _ => "",
                };
                format!("{sign}{}", number(difference.abs(), 2))
            });
            let known = difference.is_some();
            vec![
                vec![label(&format!("Tassi {one} ")), percent(rate, 2)],
                vec![label(&format!("{two} ")), percent(other_rate, 2)],
                vec![
                    label("Differenza "),
                    (difference.unwrap_or_else(|| "n.d.".to_owned()), known),
                ],
                vec![
                    label("Inflazione "),
                    percent(inflation, 1),
                    label(" e "),
                    percent(other_inflation, 1),
                ],
            ]
        }
        Market::Dollar => {
            let mut items = vec![
                vec![label("Tasso Fed "), percent(rate, 2)],
                vec![label("Inflazione USA "), percent(inflation, 1)],
            ];
            if summary.real_yield.is_some() {
                items.push(vec![
                    label("Rendimento reale 10 anni "),
                    percent(summary.real_yield, 2),
                ]);
            }
            items
        }
    };
    if let Some((name, at)) = &summary.next
        && let Some(day) = day(*at, now_ms, zone)
    {
        items.push(vec![label(&format!("Prossimo: {name} ")), (day, true)]);
    }
    items
}

impl ChartCard {
    /// What the row says on this chart, and the present it says it at: the clock, or in a replay
    /// the end of the last bar shown.
    pub(super) fn macro_summary(&self, data: &FrameData) -> Option<(Arc<Summary>, i64)> {
        let last = data.candles.last()?;
        let replay = self.series_cutoff.is_some();
        let now_ms = if replay {
            last.close_time.saturating_add(1)
        } else {
            crate::clock::now_ms()
        };
        Some((macro_data::of_symbol(data.symbol, now_ms, replay)?, now_ms))
    }
}

/// Paints the row at the top of `area`. Returns where it ends, or `area`'s top without room.
pub(super) fn paint(
    painter: &egui::Painter,
    area: Rect,
    style: &CanvasStyle,
    summary: &Summary,
    now_ms: i64,
) -> f32 {
    if area.height() < LINE_HEIGHT {
        return area.top();
    }
    let font = FontId::proportional(TEXT_SIZE);
    let quiet = theme::readable(
        theme::text_secondary(),
        style.fill.foot(),
        style.text_color,
    );
    let galleys: Vec<_> = items(summary, now_ms, &jiff::tz::TimeZone::system())
        .into_iter()
        .map(|pieces| {
            let mut job = egui::text::LayoutJob::default();
            for (text, figure) in pieces {
                let color = if figure { style.text_color } else { quiet };
                job.append(&text, 0.0, egui::TextFormat::simple(font.clone(), color));
            }
            painter.layout_job(job)
        })
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|galley| galley.size().x).collect();
    let count = values_line::fitting(&widths, ITEM_GAP, area.width() - 2.0 * LEFT);
    if count == 0 {
        return area.top();
    }
    let width = widths[..count].iter().sum::<f32>() + ITEM_GAP * (count - 1) as f32;
    let row = Rect::from_min_size(
        Pos2::new(area.left() + LEFT, area.top()),
        Vec2::new(width, LINE_HEIGHT),
    );
    painter.rect_filled(
        row.expand2(Vec2::new(PATCH_PAD, 0.0)),
        4.0,
        style.fill.foot().gamma_multiply(0.5),
    );
    let mut x = row.left();
    for (galley, width) in galleys.into_iter().zip(widths).take(count) {
        let y = row.center().y - galley.size().y / 2.0;
        painter.galley(Pos2::new(x, y), galley, style.text_color);
        x += width + ITEM_GAP;
    }
    row.bottom()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(summary: &Summary) -> Vec<String> {
        let now = "2026-12-25T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
        items(summary, now.as_millisecond(), &jiff::tz::TimeZone::UTC)
            .into_iter()
            .map(|pieces| pieces.into_iter().map(|(text, _)| text).collect())
            .collect()
    }

    #[test]
    fn the_row_says_the_rates_their_difference_and_what_is_missing() {
        let release = "2026-12-25T14:30:00Z".parse::<jiff::Timestamp>().unwrap();
        let pair = Summary {
            market: Market::Pair("EUR", "USD"),
            rates: [Some(2.75), Some(4.25)],
            inflation: [Some(3.7), None],
            real_yield: Some(2.87),
            next: Some(("tasso BCE".to_owned(), release.as_millisecond())),
        };
        assert_eq!(
            written(&pair),
            [
                "Tassi EUR 2,75%",
                "USD 4,25%",
                "Differenza −1,50",
                "Inflazione 3,7% e n.d.",
                "Prossimo: tasso BCE oggi 14:30",
            ]
        );
        let gold = Summary {
            market: Market::Dollar,
            rates: [Some(4.25), None],
            next: Some((
                "disoccupazione USA".to_owned(),
                release.as_millisecond() + 14 * 86_400_000,
            )),
            ..pair
        };
        assert_eq!(
            written(&gold),
            [
                "Tasso Fed 4,25%",
                "Inflazione USA 3,7%",
                "Rendimento reale 10 anni 2,87%",
                "Prossimo: disoccupazione USA 8 gen",
            ]
        );
    }
}
