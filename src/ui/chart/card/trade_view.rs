//! Custom build: a trade of the backtest's journal drawn where it was taken: the bar and price of
//! the entry, the stop and the target as they stood then, the exit and what it brought. View state
//! as the bar marker is: never a drawing, never saved.

use super::*;
use crate::model::chart::kind::Rgba;
use crate::model::forecast::position::Side;
use crate::ui::kit::{self, MEDIUM, size};
use eframe::egui::{pos2, vec2};

/// What is drawn of a trade.
#[derive(Clone, Debug, PartialEq)]
pub struct TradeView {
    pub side: Side,
    pub entry_ms: i64,
    pub exit_ms: i64,
    pub entry: f64,
    pub stop: f64,
    pub target: f64,
    pub exit: f64,
    /// How it ended, `BE` say; empty when it was closed by hand.
    pub ended: &'static str,
    /// The result, `+2.00R`.
    pub result: String,
    pub won: Option<bool>,
    /// The time and price of the parts closed before the rest.
    pub partials: Vec<(i64, f64)>,
    /// The zones, as the person's positions have them.
    pub profit: Rgba,
    pub loss: Rgba,
}

/// The least the zones measure across: a trade over on the bar it began on has to be seen.
const LEAST_WIDTH: f32 = 28.0;
const LABEL_HEIGHT: f32 = 20.0;
const GREEN: Color32 = Color32::from_rgb(31, 122, 74);
const RED: Color32 = Color32::from_rgb(192, 57, 43);
const GREY: Color32 = Color32::from_rgb(88, 92, 98);

fn ink_of(won: Option<bool>) -> Color32 {
    match won {
        Some(true) => GREEN,
        Some(false) => RED,
        None => GREY,
    }
}

impl ChartCard {
    pub fn set_trade_view(&mut self, trade: Option<TradeView>) {
        self.trade_view = trade;
    }

    /// The trades taken around it, drawn fainter: `trades` holds no copy of the one in view.
    pub fn set_trades_beside(&mut self, trades: std::sync::Arc<[TradeView]>) {
        self.trades_beside = trades;
    }

    fn draw_trades_beside(&self, painter: &egui::Painter, proj: &Projection, plot: Rect) {
        let painter = painter.with_clip_rect(plot.intersect(painter.clip_rect()));
        let point = |time_ms, price| proj.exact_point(crate::model::Anchor { time_ms, price });
        for trade in self.trades_beside.iter() {
            let (entry, exit) = (point(trade.entry_ms, trade.entry), point(trade.exit_ms, trade.exit));
            if !(entry.x.is_finite() && exit.x.is_finite() && entry.y.is_finite() && exit.y.is_finite()) {
                continue;
            }
            let right = exit.x.max(entry.x + 6.0);
            if right < plot.left() || entry.x > plot.right() {
                continue;
            }
            for (price, [r, g, b, a]) in [(trade.target, trade.profit), (trade.stop, trade.loss)] {
                let zone = Rect::from_two_pos(entry, pos2(right, proj.scale.y(price)));
                painter.rect_filled(zone, 0.0, Color32::from_rgba_unmultiplied(r, g, b, a / 2));
            }
            let ink = ink_of(trade.won);
            painter.extend(egui::Shape::dashed_line(&[entry, exit], Stroke::new(1.0, ink), 4.0, 4.0));
            let galley = kit::galley_on(&painter, &trade.result, size::CAPTION, MEDIUM, Color32::WHITE, f32::INFINITY);
            let plate = Rect::from_min_size(exit + vec2(4.0, -8.0), galley.size() + vec2(8.0, 4.0));
            painter.rect_filled(plate, 4.0, ink);
            painter.galley(plate.min + vec2(4.0, 2.0), galley, Color32::WHITE);
        }
    }

    /// Brings the whole trade to the middle of the view, with bars around it, and the price scale
    /// back to fitting what is on screen.
    pub fn show_trade_span(&mut self, (from, to): (i64, i64), candles: &[Kline]) -> Scrolled {
        let index = |time| candles.partition_point(|bar| bar.open_time <= time).saturating_sub(1);
        let (first, last) = (index(from), index(to));
        self.set_visible_candles(((last - first + 1) * 3).clamp(80, 600));
        self.reset_price_scale();
        let middle = candles.get(first.midpoint(last)).map_or(from, |bar| bar.open_time);
        let outcome = self.scroll_to_time(if from < middle { middle } else { from }, candles);
        // The trade says itself where it is.
        self.bar_marker = None;
        outcome
    }

    /// The prices the scale has to reach for the trade, when any of it lies from `from` to `to`.
    pub(super) fn trade_extent(&self, from: i64, to: i64) -> Option<(f64, f64)> {
        let trade = self.trade_view.as_ref()?;
        let prices = [trade.entry, trade.stop, trade.target, trade.exit];
        (trade.entry_ms <= to && trade.exit_ms >= from).then(|| {
            let low = prices.into_iter().fold(f64::MAX, f64::min);
            (low, prices.into_iter().fold(f64::MIN, f64::max))
        })
    }

    pub(super) fn draw_trade_view(&self, painter: &egui::Painter, proj: &Projection, plot: Rect) {
        self.draw_trades_beside(painter, proj, plot);
        let Some(trade) = &self.trade_view else {
            return;
        };
        let painter = painter.with_clip_rect(plot.intersect(painter.clip_rect()));
        let point = |time_ms, price| proj.exact_point(crate::model::Anchor { time_ms, price });
        let entry = point(trade.entry_ms, trade.entry);
        let exit = point(trade.exit_ms, trade.exit);
        if !(entry.x.is_finite() && exit.x.is_finite() && entry.y.is_finite() && exit.y.is_finite()) {
            return;
        }
        let right = exit.x.max(entry.x + LEAST_WIDTH);
        if right < plot.left() || entry.x > plot.right() {
            return;
        }
        let (stop, target) = (proj.scale.y(trade.stop), proj.scale.y(trade.target));
        let line = Stroke::new(1.0, Color32::from_gray(156));
        for (y, [r, g, b, a]) in [(target, trade.profit), (stop, trade.loss)] {
            let zone = Rect::from_two_pos(entry, pos2(right, y));
            painter.rect_filled(zone, 0.0, Color32::from_rgba_unmultiplied(r, g, b, a));
        }
        for y in [entry.y, stop, target] {
            painter.line_segment([pos2(entry.x, y), pos2(right, y)], line);
        }
        let ink = ink_of(trade.won);
        // From where it was entered to where it was left.
        painter.extend(egui::Shape::dashed_line(&[entry, exit], Stroke::new(1.5, ink), 5.0, 4.0));
        let ground = Stroke::new(1.5, Color32::WHITE);
        for (at_ms, price) in &trade.partials {
            painter.circle(point(*at_ms, *price), 4.0, GREY, ground);
        }
        // An arrow whose tip is the entry.
        let tail = entry.x - 13.0;
        painter.add(egui::Shape::convex_polygon(
            vec![entry, pos2(tail, entry.y - 7.0), pos2(tail, entry.y + 7.0)],
            Color32::from_rgb(20, 24, 30),
            ground,
        ));
        painter.circle(exit, 5.0, ink, ground);

        // As the statistics write them.
        let price = crate::backtest::ui::widgets::trim;
        let side = match trade.side {
            Side::Long => "LONG",
            Side::Short => "SHORT",
        };
        let mut labels = vec![
            (target, format!("TP {}", price(trade.target)), GREEN),
            (entry.y, format!("ENTRY {side} {}", price(trade.entry)), Color32::from_rgb(20, 24, 30)),
            (stop, format!("SL {}", price(trade.stop)), RED),
        ];
        // The exit is on its own level, unless it was one of those.
        let left_at = format!("EXIT {}", trade.result);
        match labels.iter_mut().find(|(y, ..)| (*y - exit.y).abs() < 2.0) {
            Some((_, text, _)) => *text = format!("{text} · {left_at}"),
            None => labels.push((exit.y, format!("{} {}", format!("{left_at} · {}", trade.ended).trim_end_matches([' ', '·']), price(trade.exit)), ink)),
        }
        labels.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Each at its level, or as near as the ones above leave room.
        let mut free = plot.top();
        for (y, text, fill) in labels {
            let galley = kit::galley_on(&painter, &text, size::CALLOUT, MEDIUM, Color32::WHITE, f32::INFINITY);
            let wide = galley.size().x + 14.0;
            let x = if right + 8.0 + wide <= plot.right() { right + 8.0 } else { plot.right() - wide - 4.0 };
            let top = (y - LABEL_HEIGHT / 2.0).max(free);
            let plate = Rect::from_min_size(pos2(x, top), vec2(wide, LABEL_HEIGHT));
            painter.rect_filled(plate, 5.0, fill);
            painter.galley(plate.center() - galley.size() / 2.0, galley, Color32::WHITE);
            free = plate.bottom() + 2.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::drawings::template::style_for;
    use crate::ui::render_tests::Screen;
    use crate::ui::theme::{AppTheme, RestoreDefaultTheme};

    const HOUR: i64 = 3_600_000;

    fn bars() -> Vec<Kline> {
        (0..400)
            .map(|n| {
                let at = |n: i64| 1.13 + (n as f64 * 0.09).sin() * 0.006 + (n as f64 * 0.7).sin() * 0.001;
                let (open, close) = (at(n), at(n + 1));
                Kline {
                    open_time: n * HOUR,
                    close_time: (n + 1) * HOUR - 1,
                    open,
                    high: open.max(close) + 0.0006,
                    low: open.min(close) - 0.0006,
                    close,
                    volume: 1.0,
                }
            })
            .collect()
    }

    /// The trade's words reach the screen, each on a plate of its own, with a stop far below the
    /// bars still in view. With `DEGENVIEW_GALLERY_DIR` the pictures are written out.
    #[test]
    fn a_trade_says_its_entry_stop_target_and_exit() {
        let _theme = RestoreDefaultTheme;
        let bars = bars();
        let colors = style_for(crate::model::Tool::LongPosition, &Default::default()).position;
        let long = TradeView {
            side: Side::Long,
            entry_ms: 192 * HOUR,
            exit_ms: 224 * HOUR,
            entry: 1.1249,
            stop: 1.1205,
            target: 1.1352,
            exit: 1.1352,
            ended: "TP",
            result: "+2.34R".to_owned(),
            won: Some(true),
            partials: vec![(212 * HOUR, 1.1301)],
            profit: colors.profit,
            loss: colors.stop,
        };
        let quick = TradeView {
            exit_ms: long.entry_ms,
            exit: long.stop,
            ended: "SL",
            result: "-1.00R".to_owned(),
            won: Some(false),
            partials: vec![],
            ..long.clone()
        };
        let by_hand = TradeView {
            exit: 1.1290,
            ended: "",
            result: "+0.93R".to_owned(),
            ..long.clone()
        };
        for (name, trade, words) in [
            ("win", long, ["TP 1.1352", "ENTRY LONG 1.1249", "SL 1.1205", "EXIT +2.34R"]),
            ("same-bar", quick, ["TP 1.1352", "ENTRY LONG 1.1249", "SL 1.1205", "EXIT -1.00R"]),
            ("by-hand", by_hand, ["TP 1.1352", "ENTRY LONG 1.1249", "SL 1.1205", "EXIT +0.93R"]),
        ] {
            for (look, theme) in [("light", AppTheme::Light), ("dark", AppTheme::Dark)] {
                let mut card = ChartCard::default();
                card.set_trade_view(Some(trade.clone()));
                // Another trade of the backtest a day before, fainter and with its result alone.
                let before = TradeView {
                    entry_ms: 160 * HOUR,
                    exit_ms: 172 * HOUR,
                    result: "+0.11R".to_owned(),
                    won: None,
                    ..trade.clone()
                };
                card.set_trades_beside(std::sync::Arc::new([before]));
                assert_eq!(card.show_trade_span((trade.entry_ms, trade.exit_ms), &bars), Scrolled::Done);
                let mut screen = Screen::new(vec2(1000.0, 560.0));
                crate::ui::theme::apply(&screen.ctx, theme);
                let mut last = None;
                for _ in 0..4 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        egui::Frame::new().fill(crate::ui::theme::background()).show(ui, |ui| {
                            let mut drawing = DrawingFrame::new(&[], crate::model::Tool::Cursor, None, 1)
                                .with_view(Timeframe::HOUR_1, false);
                            let mut replay = crate::ui::replay::overlay::ReplayChartFrame {
                                selecting: false,
                                active: false,
                                picked_ms: None,
                                picked_range: None,
                            };
                            card.body(
                                ui,
                                "GBPUSD_PRO",
                                &bars,
                                None,
                                None,
                                PriceScaleMode::Regular,
                                DataSource::Custom,
                                &IndicatorConfig::default(),
                                None,
                                1,
                                &mut drawing,
                                &mut replay,
                            );
                        });
                    }));
                }
                let last = last.expect("a frame");
                let plates: Vec<Rect> = last
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) if words.iter().any(|word| text.galley.text().contains(word)) => {
                            Some(text.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .collect();
                let shown = Screen::words(&last).join("|");
                assert!(shown.contains("+0.11R") && !shown.contains("EXIT +0.11R"), "{shown}");
                for word in words {
                    assert!(shown.contains(word), "{name}: {word} is not in {shown}");
                }
                for (at, plate) in plates.iter().enumerate() {
                    assert!(plate.top() >= 0.0 && plate.bottom() <= 560.0, "{name}: {plate:?}");
                    assert!(plates[..at].iter().all(|other| !other.intersects(*plate)), "{name}: {plates:?}");
                }
                if crate::ui::render_tests::gallery_dir().is_some() {
                    screen.save(&format!("trade-{name}-{look}"), last);
                }
            }
        }
    }
}
