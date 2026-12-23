//! Custom build: anchors taken on a longer candle land on the shorter candle that printed them.

use super::super::landing_time;
use crate::model::Anchor;
use degenview_market_core::Kline;

const DAY: i64 = 86_400_000;
/// 2024-03-01 00:00 UTC, a Friday.
const MARCH: i64 = 19_783 * DAY;

/// Daily candles through March 2024: high 100 + day, low 50 - day, except the 20th's high of 200
/// and the 9th's low of 10.
fn march_days() -> Vec<Kline> {
    (0..31)
        .map(|day| {
            let high = if day == 19 { 200.0 } else { 100.0 + day as f64 };
            let low = if day == 8 { 10.0 } else { 50.0 - day as f64 };
            Kline {
                open_time: MARCH + day * DAY,
                close_time: MARCH + (day + 1) * DAY - 1,
                open: 75.0,
                high,
                low,
                close: 76.0,
                volume: 1.0,
            }
        })
        .collect()
}

fn at(time_ms: i64, price: f64) -> Anchor {
    Anchor { time_ms, price }
}

#[test]
fn a_monthly_high_or_low_lands_on_the_day_that_printed_it() {
    let days = march_days();
    assert_eq!(landing_time(&days, at(MARCH, 200.0)), MARCH + 19 * DAY);
    assert_eq!(landing_time(&days, at(MARCH, 10.0)), MARCH + 8 * DAY);
}

#[test]
fn an_anchor_that_is_no_extreme_of_its_period_stays() {
    let days = march_days();
    // The month's close, and a price a later day only touches without being the month's extreme.
    assert_eq!(landing_time(&days, at(MARCH, 76.0)), MARCH);
    assert_eq!(landing_time(&days, at(MARCH, 110.0)), MARCH);
    // Already on its own candle's high.
    assert_eq!(landing_time(&days, at(MARCH, 100.0)), MARCH);
}

#[test]
fn a_point_from_a_shorter_timeframe_stands_on_the_candle_that_holds_it() {
    let days = march_days();
    // 14:00 on the 5th, a wick high marked on an hourly chart: on the daily chart it stands on
    // the 5th, not 58% of the way to the 6th.
    let afternoon = MARCH + 4 * DAY + 14 * 3_600_000;
    assert_eq!(landing_time(&days, at(afternoon, 200.0)), MARCH + 4 * DAY);
    // The last instant of a candle is still that candle.
    assert_eq!(landing_time(&days, at(MARCH + DAY - 1, 1.0)), MARCH);
    // Inside the newest candle too.
    assert_eq!(landing_time(&days, at(MARCH + 30 * DAY + 1, 1.0)), MARCH + 30 * DAY);
}

#[test]
fn a_time_in_a_gap_between_candles_keeps_its_place() {
    // Two candles with a weekend between them: a Saturday point belongs to neither.
    let candle = |open_time: i64| Kline {
        open_time,
        close_time: open_time + DAY - 1,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        volume: 1.0,
    };
    let friday = MARCH;
    let bars = [candle(friday), candle(friday + 3 * DAY)];
    let saturday = friday + DAY + 12 * 3_600_000;
    assert_eq!(landing_time(&bars, at(saturday, 1.0)), saturday);
    // A point series whose bars close when they open holds nothing.
    let points = [Kline { close_time: friday, ..candle(friday) }];
    assert_eq!(landing_time(&points, at(friday + 5, 1.0)), friday + 5);
}

#[test]
fn a_weekly_high_lands_inside_its_week() {
    let days = march_days();
    // Monday 4 March: that week's high is Sunday the 10th's 109.
    let monday = MARCH + 3 * DAY;
    assert_eq!(landing_time(&days, at(monday, 109.0)), MARCH + 9 * DAY);
}

#[test]
fn a_feed_whose_day_opens_at_22_utc_reads_its_months_in_its_own_day() {
    // The same March, every bar two hours earlier, as a MetaTrader server on UTC+2 stamps them.
    let days: Vec<Kline> = march_days()
        .into_iter()
        .map(|bar| Kline {
            open_time: bar.open_time - 2 * 3_600_000,
            close_time: bar.close_time - 2 * 3_600_000,
            ..bar
        })
        .collect();
    let month = MARCH - 2 * 3_600_000;
    assert_eq!(landing_time(&days, at(month, 200.0)), month + 19 * DAY);
    assert_eq!(landing_time(&days, at(month, 76.0)), month);
}
