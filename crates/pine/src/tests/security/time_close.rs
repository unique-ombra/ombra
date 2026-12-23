//! `time_close` read through `request.security` is where the requested candle closes, to the
//! millisecond: the chart's own `time_close` on the chart's timeframe, and the bucket's end on a
//! higher one. Candles the request folds from the chart's bars used to close 1 ms late, so a
//! script gating on `time_close >= request.security(..., time_close)` never fired.

use crate::compiler::NoLibraries;
use crate::compiler::program::SymbolInfo;
use crate::runtime::execution::ExecutionController;
use crate::syntax::token::Limits;
use degenview_market_core::{Kline, TimeUnit, Timeframe};
use std::collections::HashMap;

const HOUR: i64 = 3_600_000;
/// A UTC midnight, so 4-hour buckets start on every fourth bar.
const START: i64 = 1_699_920_000_000;

fn hourly(count: i64) -> Vec<Kline> {
    (0..count)
        .map(|i| Kline {
            open_time: START + i * HOUR,
            close_time: START + (i + 1) * HOUR - 1,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 1.0,
        })
        .collect()
}

fn differences(timeframe: &str) -> Vec<Option<f64>> {
    let source = format!(
        "//@version=6\nindicator(\"T\")\n\
         plot(request.security(syminfo.tickerid, \"{timeframe}\", time_close) - time_close)"
    );
    let mut chart = ExecutionController::new(
        &source,
        HashMap::new(),
        SymbolInfo::default(),
        None,
        Limits::default(),
        &NoLibraries,
        None,
        None,
    )
    .expect("compiles")
    .with_timeframe(Timeframe::new(1, TimeUnit::Hour).expect("a timeframe"));
    let bars = hourly(24);
    let update = chart.update(&bars, None, START + 24 * HOUR);
    assert!(update.error.is_none(), "{:?}", update.error);
    update.output.plots[0].values.clone()
}

#[test]
fn on_the_charts_timeframe_it_is_the_charts_own_time_close() {
    assert!(
        differences("60")
            .iter()
            .all(|difference| *difference == Some(0.0))
    );
}

#[test]
fn on_a_higher_timeframe_it_is_where_the_bucket_ends() {
    // Without lookahead a bucket's values come on its last hour, which closes where the bucket
    // does; the hours before it read the previous bucket, which closed where their bucket opened.
    // The first bucket is the request's warm-up.
    let differences = differences("240");
    for (i, difference) in differences.iter().enumerate().skip(4) {
        let hour_in_bucket = (i % 4) as i64;
        let expected = if hour_in_bucket == 3 {
            0
        } else {
            -(hour_in_bucket + 1) * HOUR
        };
        assert_eq!(*difference, Some(expected as f64), "bar {i}");
    }
}
