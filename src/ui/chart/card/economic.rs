//! Custom build: the economic calendar on the chart, as TradingView shows it. Each news item of
//! the chart's currencies is a small flag along the bottom of the price plot, at the bar it falls
//! in: the ones already out at their bar, the ones still to come in the space past the newest bar.
//! Pointing at one shows what it is, when, and its actual, forecast and previous values.
//!
//! The news come from MetaTrader 5 ([`calendar_news`]). In a replay the news still to come are
//! shown too, as a calendar would have them then: when and what, without the actual value.

use super::ChartCard;
use super::frame::FrameData;
use super::view::View;
use crate::service::image::icon;
use crate::ui::kit::{self, popover};
use crate::ui::theme;
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::market::emblem::{Emblem, Mark};
use eframe::egui::{self, Color32, Id, Rect, RichText, Sense, Shape, Stroke, Vec2, pos2};
use crate::service::calendar_news::{self, News};
use crate::model::chart::viewport::zoom::Slots;
use degenview_market_core::Kline;
use std::sync::Arc;

/// A marker's diameter.
const SIZE: f32 = 16.0;
/// Between the markers and the bottom of the plot (or the corporate markers under them).
const GAP: f32 = 3.0;
const DASH: f32 = 4.0;
/// The most news one popover holds; past about four it scrolls.
const MAX_SHOWN: usize = 40;
/// The popover's list stops growing at about four news and scrolls past them.
const LIST_HEIGHT: f32 = 300.0;

const HIGH: Color32 = Color32::from_rgb(0xF2, 0x36, 0x45);
const MODERATE: Color32 = Color32::from_rgb(0xFF, 0x98, 0x00);
const BETTER: Color32 = Color32::from_rgb(0x08, 0x99, 0x81);
const WORSE: Color32 = Color32::from_rgb(0xF2, 0x36, 0x45);

fn known(code: &str) -> Option<&'static str> {
    calendar_news::known(code)
}

pub(super) fn currencies(symbol: &str) -> Vec<&'static str> {
    calendar_news::currencies(symbol)
}

/// What [`ChartCard::economic_markers`] placed last, and for what.
pub(super) struct Memo {
    key: MemoKey,
    markers: Vec<Placed>,
}

struct MemoKey {
    list: Arc<Vec<News>>,
    wanted: Vec<&'static str>,
    calendar: Calendar,
    /// How many bars, the first's open, the newest's open and close.
    bars: (usize, i64, i64, i64),
    plot: Rect,
    below: f32,
    slots: (f64, f64, f64),
    widths: Option<usize>,
    now_ms: i64,
}

impl PartialEq for MemoKey {
    fn eq(&self, other: &Self) -> bool {
        // The same list, not an equal one: comparing years of news would cost what is saved.
        Arc::ptr_eq(&self.list, &other.list)
            && self.wanted == other.wanted
            && self.calendar == other.calendar
            && self.bars == other.bars
            && self.plot == other.plot
            && self.below == other.below
            && self.slots == other.slots
            && self.widths == other.widths
            && self.now_ms == other.now_ms
    }
}

/// One marker as drawn this frame: every news item that landed in its place.
#[derive(Clone, Debug)]
pub(super) struct Placed {
    pub rect: Rect,
    /// The calendar's whole list, shared: a marker names its news by their place in it, as a
    /// zoomed-out chart can hold thousands of them and copying each one every frame stalls the
    /// drag.
    list: Arc<Vec<News>>,
    items: Vec<usize>,
    currency: &'static str,
    high: bool,
    /// The chart's present: the clock, or in a replay the end of the last bar shown. A news
    /// item after it has no actual value yet.
    now_ms: i64,
}

impl Placed {
    fn news(&self) -> impl Iterator<Item = &News> + '_ {
        self.items.iter().map(|&index| &self.list[index])
    }
}

/// The bar a news item out by the newest bar's end came out in. `None` before the first bar.
fn bar_out(t: i64, candles: &[Kline]) -> Option<usize> {
    let at = candles.partition_point(|candle| candle.close_time < t);
    (at > 0 || t >= candles.first()?.open_time).then_some(at)
}

/// The times the bars across `plot` hold, a bar wider on each side: no news outside them can
/// land in view. `None` when no bar is in view.
fn window(candles: &[Kline], calendar: Calendar, slots: &Slots, plot: Rect) -> Option<(i64, i64)> {
    let last = candles.len().checked_sub(1)? as i64;
    let lo = slots.at(plot.left()).floor() as i64 - 1;
    let hi = slots.at(plot.right()).ceil() as i64 + 1;
    if hi < 0 {
        return None;
    }
    let open = candles[last as usize].open_time;
    let from = if lo <= 0 {
        i64::MIN
    } else if lo <= last + 1 {
        candles[(lo - 1) as usize].close_time
    } else {
        calendar.after(open, (lo - last) as f64)
    };
    let to = if hi <= last {
        candles[hi as usize].close_time.saturating_add(1)
    } else {
        calendar.after(open, (hi - last + 1) as f64)
    };
    Some((from, to))
}

/// The places in `news` of the items a chart of `wanted` currencies shows (moderate and high, as
/// the user chose), oldest first.
fn shown_items(news: &[News], wanted: &[&str]) -> Vec<usize> {
    news.iter()
        .enumerate()
        .filter(|(_, item)| item.imp >= 2 && wanted.contains(&item.cur.as_str()))
        .map(|(index, _)| index)
        .collect()
}

/// [`shown_items`] of the calendar's list, kept while the list and the currencies stay the same.
/// The list holds every currency's news for years: looking through all of it on each frame (twice:
/// painted, then pointed at) made a weekly or monthly chart, whose view spans years, stutter when
/// dragged.
fn shown_items_cached(list: &Arc<Vec<News>>, wanted: &[&'static str]) -> Arc<Vec<usize>> {
    // One entry per set of currencies on screen (several charts of different pairs).
    type Kept = Vec<(Arc<Vec<News>>, Vec<&'static str>, Arc<Vec<usize>>)>;
    static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new(Vec::new());
    let mut kept = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // A list the calendar has since replaced is let go.
    kept.retain(|(of_list, _, _)| Arc::ptr_eq(of_list, list));
    if let Some((_, _, items)) = kept.iter().find(|(_, of, _)| of.as_slice() == wanted) {
        return Arc::clone(items);
    }
    let items = Arc::new(shown_items(list, wanted));
    if kept.len() >= 16 {
        kept.remove(0);
    }
    kept.push((Arc::clone(list), wanted.to_vec(), Arc::clone(&items)));
    items
}

/// Where the news items `shown` (places in `news`, oldest first) stand across `plot`: the `x` of
/// each one in view with its place in `news`, left to right. A news item still to come stands at
/// the bar it will come out in, counted on the market's calendar from the newest bar.
///
/// Only the news of the bars in view are looked at, and the ones to come are counted on the
/// calendar once per bar rather than once each, so a chart zoomed out over years (a week or a
/// month a bar, thousands of news in view) costs about what one showing a day does.
fn place(
    news: &[News],
    shown: &[usize],
    candles: &[Kline],
    calendar: Calendar,
    slots: &Slots,
    plot: Rect,
) -> Vec<(f32, usize)> {
    let (Some(last), Some((from, to))) = (candles.last(), window(candles, calendar, slots, plot))
    else {
        return Vec::new();
    };
    let t = |at: usize| news[shown[at]].t;
    let in_view = |x: f32| (plot.left()..=plot.right()).contains(&x);
    let start = shown.partition_point(|&index| news[index].t < from);
    let end = start + shown[start..].partition_point(|&index| news[index].t < to);
    let out_end = start + shown[start..end].partition_point(|&index| news[index].t <= last.close_time);
    let mut placed: Vec<(f32, usize)> = Vec::new();
    for &index in &shown[start..out_end] {
        let Some(bar) = bar_out(news[index].t, candles) else {
            continue;
        };
        let x = slots.centre(bar as f64);
        if in_view(x) {
            placed.push((x, index));
        }
    }
    // The ones to come, a bar at a time: the bars past the newest one it falls in, at least the
    // next one. The count only grows with time, so each bar's news are found by halving.
    let steps = |t: i64| calendar.steps(last.open_time, t).floor().max(1.0) as usize;
    let mut at = out_end;
    while at < end {
        let bar = steps(t(at));
        let next = at + shown[at..end].partition_point(|&index| steps(news[index].t) <= bar);
        let x = slots.centre((candles.len() - 1 + bar) as f64);
        if in_view(x) {
            placed.extend(shown[at..next].iter().map(|&index| (x, index)));
        }
        at = next;
    }
    placed.sort_by(|a, b| a.0.total_cmp(&b.0).then(news[a.1].t.cmp(&news[b.1].t)));
    placed
}

impl ChartCard {
    /// The news markers in view, standing `below` points above the bottom of `plot` (over the
    /// corporate markers, if any).
    pub(super) fn economic_markers(
        &self,
        data: &FrameData,
        view: &View,
        plot: Rect,
        below: f32,
    ) -> Vec<Placed> {
        // A price-based chart's bars have no time slots.
        if data
            .constructed
            .is_some_and(|built| !built.series.chart_type.is_time_based())
        {
            return Vec::new();
        }
        let Some(timeframe) = self.timeframe else {
            return Vec::new();
        };
        let candles = data.candles;
        let Some(last) = candles.last() else {
            return Vec::new();
        };
        let calendar = Calendar {
            grid: self.grid(data.symbol, data.source),
            timeframe,
        };
        // In a replay the calendar of then: the news out by the last bar, and the ones still to
        // come in the space past it, as they were announced.
        let now_ms = if self.series_cutoff.is_some() {
            last.close_time.saturating_add(1)
        } else {
            crate::clock::now_ms()
        };
        let wanted = currencies(data.symbol);
        let list = calendar_news::all();
        let slots = view.slots(plot);
        let key = MemoKey {
            list: Arc::clone(&list),
            wanted: wanted.clone(),
            calendar,
            bars: (candles.len(), candles[0].open_time, last.open_time, last.close_time),
            plot,
            below,
            slots: (slots.first, slots.left, slots.width),
            widths: slots.widths.as_ref().map(|widths| Arc::as_ptr(widths) as usize),
            now_ms,
        };
        let mut memo = self
            .economic_memo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(memo) = memo.as_ref()
            && memo.key == key
        {
            return memo.markers.clone();
        }
        let shown = shown_items_cached(&list, &wanted);
        let placed = place(&list, &shown, candles, calendar, &slots, plot);
        let y = plot.bottom() - below - GAP - SIZE / 2.0;
        let mut markers: Vec<Placed> = Vec::new();
        let mut opened_at = f32::NEG_INFINITY;
        for (x, index) in placed {
            let item = &list[index];
            match markers.last_mut() {
                // News closer than a marker's width share one, at the first one's place.
                Some(marker) if x - opened_at < SIZE + 1.0 => {
                    if item.imp >= 3 && !marker.high {
                        marker.currency = known(&item.cur).unwrap_or(marker.currency);
                    }
                    marker.high |= item.imp >= 3;
                    marker.items.push(index);
                }
                _ => {
                    opened_at = x;
                    markers.push(Placed {
                        rect: Rect::from_center_size(pos2(x, y), Vec2::splat(SIZE)),
                        list: Arc::clone(&list),
                        items: vec![index],
                        currency: known(&item.cur).unwrap_or("USD"),
                        high: item.imp >= 3,
                        now_ms,
                    });
                }
            }
        }
        *memo = Some(Memo { key, markers: markers.clone() });
        markers
    }
}

/// How much of the plot's bottom the news markers take.
pub(super) fn strip_height(markers: &[Placed]) -> f32 {
    if markers.is_empty() {
        0.0
    } else {
        SIZE + 2.0 * GAP
    }
}

/// The markers: a round flag of the currency, ringed red for high importance and orange for
/// moderate.
pub(super) fn paint(painter: &egui::Painter, markers: &[Placed], background: Color32) {
    let ctx = painter.ctx().clone();
    let flag = |mark: Mark, size: Vec2| {
        let image = egui::Image::new(icon::flag_url(mark)?)
            .fit_to_exact_size(size)
            .show_loading_spinner(false);
        match image.load_for_size(&ctx, size) {
            Ok(egui::load::TexturePoll::Ready { texture }) => Some(texture.id),
            _ => None,
        }
    };
    for marker in markers {
        let centre = marker.rect.center();
        let radius = SIZE / 2.0;
        painter.circle_filled(centre, radius, background);
        let inner = Rect::from_center_size(centre, Vec2::splat(SIZE - 3.0));
        kit::emblem::paint(
            painter,
            inner,
            Emblem {
                front: Mark::Currency(marker.currency),
                back: None,
            },
            background,
            1.0,
            &flag,
        );
        let ring = if marker.high { HIGH } else { MODERATE };
        painter.circle_stroke(centre, radius - 0.6, Stroke::new(1.3, ring));
    }
}

/// Pointing at a marker shows its news and a dashed line up its bar; a click keeps the popover
/// open, so a long list (more than about four news) can be scrolled, until Esc or a click
/// elsewhere. Returns where the markers are, so a press there is not taken for a drag of the
/// chart.
pub(super) fn pointer(
    ui: &mut egui::Ui,
    chart_id: u64,
    plot: Rect,
    markers: &[Placed],
    enabled: bool,
) -> Vec<Rect> {
    let hits: Vec<Rect> = markers.iter().map(|marker| marker.rect).collect();
    if !enabled {
        return hits;
    }
    let pin_key = Id::unique(("chart-news-pin", chart_id));
    let mut pinned: Option<i64> = ui.ctx().data(|data| data.get_temp(pin_key));
    let key_of = |marker: &Placed| marker.news().next().map_or(0, |news| news.t);
    let mut hovered = None;
    for marker in markers {
        let response = ui.interact(
            marker.rect,
            Id::unique(("chart-news", chart_id, key_of(marker))),
            Sense::click(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            hovered = Some(marker);
        }
        if response.clicked() {
            pinned = (pinned != Some(key_of(marker))).then(|| key_of(marker));
        }
    }
    let open = pinned.and_then(|key| markers.iter().find(|marker| key_of(marker) == key));
    if open.is_none() {
        pinned = None;
    }
    let Some(shown) = open.or(hovered) else {
        ui.ctx().data_mut(|data| data.remove::<i64>(pin_key));
        return hits;
    };
    let ring = if shown.high { HIGH } else { MODERATE };
    ui.painter_at(plot).extend(Shape::dashed_line(
        &[
            pos2(shown.rect.center().x, plot.top()),
            pos2(shown.rect.center().x, shown.rect.top()),
        ],
        Stroke::new(1.0, ring),
        DASH,
        DASH,
    ));
    let now = shown.now_ms;
    let id = Id::unique(("chart-news-popover", chart_id));
    let count = shown.items.len();
    let interactive = open.is_some();
    let body = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if count > 4 {
            let hint = if interactive {
                format!("{count} notizie · scorri per vederle tutte")
            } else {
                format!("{count} notizie · clicca la bandierina per scorrerle")
            };
            ui.label(RichText::new(hint).size(10.5).color(theme::text_secondary()));
            ui.add_space(4.0);
        }
        egui::ScrollArea::vertical()
            .id_salt(("chart-news-list", chart_id))
            .max_height(LIST_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (i, news) in shown.news().take(MAX_SHOWN).enumerate() {
                    if i > 0 {
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);
                    }
                    news_body(ui, news, now);
                }
            });
    };
    if interactive {
        if popover::show_placed(
            ui.ctx(),
            id,
            shown.rect.expand(2.0),
            popover::Placement::Centered,
            300.0,
            12,
            true,
            body,
        ) {
            pinned = None;
        }
    } else {
        popover::preview(ui.ctx(), id, shown.rect.expand(2.0), 300.0, 12, body);
    }
    ui.ctx().data_mut(|data| match pinned {
        Some(key) => {
            data.insert_temp(pin_key, key);
        }
        None => {
            data.remove::<i64>(pin_key);
        }
    });
    hits
}

fn news_body(ui: &mut egui::Ui, news: &News, now: i64) {
    let colour = if news.imp >= 3 { HIGH } else { MODERATE };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(&news.cur).size(11.0).strong().color(theme::text_primary()));
        let dots = if news.imp >= 3 { "●●●" } else { "●●○" };
        ui.label(RichText::new(dots).size(9.0).color(colour));
        ui.label(
            RichText::new(when(news, now))
                .size(11.0)
                .color(theme::text_secondary()),
        );
    });
    ui.label(
        RichText::new(&news.name)
            .size(12.5)
            .strong()
            .color(theme::text_primary()),
    );
    let value = |ui: &mut egui::Ui, label: &str, text: &Option<String>, colour: Color32| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new(label).size(10.5).color(theme::text_secondary()));
            ui.label(
                RichText::new(text.as_deref().unwrap_or("—"))
                    .size(12.0)
                    .strong()
                    .color(colour),
            );
        });
    };
    // Still to come at the chart's present (a replay's): no result yet.
    let out = news.t <= now;
    let shown_actual = if out { news.a.clone() } else { None };
    let actual = match news.impact {
        1 if out => BETTER,
        2 if out => WORSE,
        _ => theme::text_primary(),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        value(ui, "Attuale", &shown_actual, actual);
        value(ui, "Previsto", &news.f, theme::text_primary());
        value(ui, "Precedente", &news.p, theme::text_primary());
    });
}

/// When the news is out, in the viewer's time: "ven 18 dic · 14:30 · tra 2 h 5 min".
fn when(news: &News, now: i64) -> String {
    let offset = crate::service::system::timezone::local_utc_offset_secs(news.t) * 1_000;
    let local = news.t + offset;
    let days = local.div_euclid(86_400_000);
    let minutes = local.rem_euclid(86_400_000) / 60_000;
    let (year, month, day) = civil(days);
    let _ = year;
    const WEEKDAYS: [&str; 7] = ["gio", "ven", "sab", "dom", "lun", "mar", "mer"];
    const MONTHS: [&str; 12] = [
        "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
    ];
    let weekday = WEEKDAYS[days.rem_euclid(7) as usize];
    let date = format!("{weekday} {day} {}", MONTHS[(month - 1) as usize]);
    let time = match news.mode {
        1 => "tutto il giorno".to_owned(),
        2 | 3 => format!("{:02}:{:02} (indicativo)", minutes / 60, minutes % 60),
        _ => format!("{:02}:{:02}", minutes / 60, minutes % 60),
    };
    let left = news.t - now;
    let relative = if left > 0 {
        let minutes = (left + 59_999) / 60_000;
        if minutes < 60 {
            format!(" · tra {minutes} min")
        } else if minutes < 48 * 60 {
            format!(" · tra {} h {} min", minutes / 60, minutes % 60)
        } else {
            format!(" · tra {} giorni", minutes / (24 * 60))
        }
    } else {
        String::new()
    };
    format!("{date} · {time}{relative}")
}

/// Year, month and day of a count of days since 1970-01-01.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_counted_from_1970() {
        assert_eq!(civil(0), (1970, 1, 1));
        // 18 December 2026.
        assert_eq!(civil(20_805), (2026, 12, 18));
    }

    fn news(t: i64, cur: &str, imp: u8) -> News {
        News {
            id: t as u64,
            t,
            cur: cur.to_owned(),
            cc: String::new(),
            name: String::new(),
            imp,
            mode: 0,
            impact: 0,
            a: None,
            f: None,
            p: None,
        }
    }

    /// The bar a news item stands at, counted on the calendar one news at a time.
    fn bar_by_steps(item: &News, candles: &[Kline], calendar: Calendar) -> Option<usize> {
        let last = candles.last()?;
        if item.t <= last.close_time {
            let at = candles.partition_point(|candle| candle.close_time < item.t);
            (at > 0 || item.t >= candles[0].open_time).then_some(at)
        } else {
            let steps = calendar.steps(last.open_time, item.t).floor().max(1.0);
            Some(candles.len() - 1 + steps as usize)
        }
    }

    /// Every news item tried, each counted on the calendar: the result `place` must give.
    fn place_all(
        news: &[News],
        wanted: &[&str],
        candles: &[Kline],
        calendar: Calendar,
        slots: &Slots,
        plot: Rect,
    ) -> Vec<(f32, usize)> {
        let mut placed: Vec<(f32, usize)> = news
            .iter()
            .enumerate()
            .filter(|(_, item)| item.imp >= 2 && wanted.contains(&item.cur.as_str()))
            .filter_map(|(index, item)| {
                let x = slots.centre(bar_by_steps(item, candles, calendar)? as f64);
                (plot.left()..=plot.right()).contains(&x).then_some((x, index))
            })
            .collect();
        placed.sort_by(|a, b| a.0.total_cmp(&b.0).then(news[a.1].t.cmp(&news[b.1].t)));
        placed
    }

    #[test]
    fn only_the_news_of_the_bars_in_view_are_placed_and_none_of_them_is_missed() {
        use degenview_market_core::Timeframe;
        use degenview_market_core::market::bucket::Grid;
        const HOUR: i64 = 3_600_000;
        let calendar = Calendar { grid: Grid::Utc, timeframe: Timeframe::HOUR_1 };
        let start = 1_700_000_000_000 / HOUR * HOUR;
        let candles: Vec<Kline> = (0..200)
            .map(|n| Kline {
                open_time: start + n * HOUR,
                close_time: start + (n + 1) * HOUR - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 0.0,
            })
            .collect();
        // A news every 20 minutes from long before the first bar to long after the last, of
        // the pair's currencies and another one, moderate, high and low.
        let list: Vec<News> = (-600_i64..1200)
            .map(|n| {
                let cur = ["USD", "GBP", "JPY"][n.rem_euclid(3) as usize];
                news(start + n * HOUR / 3, cur, [1, 2, 3][n.rem_euclid(5) as usize % 3])
            })
            .collect();
        let wanted = ["GBP", "USD"];
        let shown = shown_items(&list, &wanted);
        let plot = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 400.0));
        // Before the first bar, in the middle, over the newest bar into the space past it, far
        // past it, and the whole series zoomed out.
        // The space past the newest bar counted on a forex calendar too, whose weekends hold no
        // bars.
        let forex = Calendar { grid: Grid::Forex, timeframe: Timeframe::HOUR_1 };
        for calendar in [calendar, forex] {
            for (first, width) in
                [(-40.0, 10.0), (60.0, 12.0), (170.0, 8.0), (260.0, 10.0), (-5.0, 2.0), (150.0, 0.5)]
            {
                let slots = Slots { first, left: 0.0, width, widths: None };
                let placed = place(&list, &shown, &candles, calendar, &slots, plot);
                assert!(!placed.is_empty(), "news in view from bar {first}");
                assert_eq!(placed, place_all(&list, &wanted, &candles, calendar, &slots, plot));
            }
        }
        // A view wholly before the first bar holds none.
        let slots = Slots { first: -2000.0, left: 0.0, width: 1.0, widths: None };
        assert!(place(&list, &shown, &candles, calendar, &slots, plot).is_empty());
    }
}
