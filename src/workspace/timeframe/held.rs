//! Custom build: a chart scrolled back to some past stays there when its timeframe changes. The
//! dates in view are noted before the old candles go, and shown again as soon as the new ones
//! reach them; until then the chart says it is loading rather than flash the present. One that
//! shows the newest bar goes on showing it.

use super::super::ChartWorkspace;
use super::super::chart::{Chart, displayed_candles};
use crate::ui::{HeldPlace, Scrolled, ViewMark};
use degenview_market_core::{DataSource, Timeframe};
use std::time::{Duration, Instant};

/// Candles that have not come by then are not waited for.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Debug)]
pub(in crate::workspace) struct Held {
    symbol: String,
    source: DataSource,
    /// What was looked at when the first timeframe was left: going back and forth between
    /// timeframes comes back to it exactly.
    place: HeldPlace,
    state: State,
}

#[derive(Clone, Copy, Debug)]
enum State {
    /// Its candles are on their way.
    Waiting(Instant),
    /// Shown, and the view as it was put.
    Shown(Option<ViewMark>),
}

impl Chart {
    fn holds_here(&self) -> Option<&Held> {
        self.held.as_ref().filter(|held| held.symbol == self.symbol && held.source == self.source)
    }

    /// The place to keep through a change of timeframe, before the candles go.
    pub(super) fn place_to_hold(&self, timeframe: Timeframe, cut: Option<i64>) -> Option<Held> {
        if !self.is_market() {
            return None;
        }
        let candles = displayed_candles(&self.candles, cut);
        let kept = self.holds_here().filter(|held| match held.state {
            State::Waiting(_) => true,
            State::Shown(mark) => mark == self.chart.view_mark(candles),
        });
        let place = match kept {
            Some(held) => held.place,
            None => self.chart.place_in_view(candles, timeframe)?,
        };
        Some(Held {
            symbol: self.symbol.clone(),
            source: self.source,
            place,
            state: State::Waiting(Instant::now()),
        })
    }

    /// Whether the chart waits for the candles of the place it is to show.
    pub(in crate::workspace) fn awaits_place(&self) -> bool {
        self.holds_here().is_some_and(|held| matches!(held.state, State::Waiting(_)))
    }

    /// The moment the candles of `timeframe` are needed back to, for the place held.
    pub(in crate::workspace) fn held_reach(&self, timeframe: Timeframe) -> Option<i64> {
        self.holds_here().map(|held| held.place.reach(timeframe))
    }
}

impl ChartWorkspace {
    /// Once a frame: takes each chart to the place it holds as soon as its candles are in.
    pub(in crate::workspace) fn tick_held_places(&mut self) {
        let shared = self.shared_timeframe;
        let rebasing = self.replay.is_rebasing();
        let mut too_old = false;
        for chart in &mut self.charts {
            let Some(held) = chart.holds_here().cloned() else {
                chart.held = None;
                continue;
            };
            let timeframe = chart.timeframe_in(shared);
            let cut = self.replay.cut_for(chart, shared);
            let candles = displayed_candles(&chart.candles, cut);
            let since = match held.state {
                State::Shown(mark) => {
                    // Taken back to the newest bars by hand: nothing is held any more.
                    if chart.chart.view_mark(candles) != mark
                        && chart.chart.place_in_view(candles, timeframe).is_none()
                    {
                        chart.held = None;
                    }
                    continue;
                }
                State::Waiting(since) => since,
            };
            if !chart.chart.is_at_rest() {
                chart.held = None;
                continue;
            }
            if chart.awaits_first_answer() || rebasing || candles.is_empty() {
                if since.elapsed() >= PATIENCE && !chart.awaits_first_answer() {
                    chart.held = None;
                }
                continue;
            }
            let reach = held.place.reach(timeframe);
            let here = candles.first().is_some_and(|first| first.open_time <= reach);
            let coming = !chart.older.is_exhausted() && chart.replay_wants_older(timeframe, Some(reach));
            if !here && coming && since.elapsed() < PATIENCE {
                continue;
            }
            too_old |= chart.chart.go_to_place(held.place, candles) == Scrolled::BeforeHistory;
            let state = State::Shown(chart.chart.view_mark(candles));
            chart.held = Some(Held { state, ..held });
        }
        if too_old {
            self.say("The candles of this timeframe do not go back to this period.", false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ReplayCommand, ReplayStart};
    use crate::workspace::test_support::{candle, chart_with_drawings, empty_workspace};
    use degenview_market_core::Kline;
    use eframe::egui;

    const DAY: i64 = 86_400_000;
    /// 2022-01-03, a Monday.
    const START: i64 = 1_641_168_000_000;
    const DAYS: i64 = 1_400;

    fn bars(step: i64, from_day: i64) -> Vec<Kline> {
        (from_day * DAY / step..DAYS * DAY / step)
            .map(|n| candle(START + n * step, 100.0 + (n % 9) as f64))
            .collect()
    }

    /// The candles of `timeframe` come in, from day `from_day` on, and a frame passes.
    fn arrive(workspace: &mut ChartWorkspace, timeframe: Timeframe, from_day: i64) {
        let chart = &mut workspace.charts[0];
        chart.candles = bars(timeframe.nominal_ms(), from_day);
        chart.loading = false;
        chart.note_arrival(timeframe, 0);
        workspace.tick_shown_trade();
        workspace.tick_held_places();
    }

    fn pick(workspace: &mut ChartWorkspace, timeframe: Timeframe) {
        workspace.pick_timeframe(timeframe, &egui::Context::default());
    }

    /// The days in view, first and last.
    fn days(workspace: &ChartWorkspace) -> (i64, i64) {
        let chart = &workspace.charts[0];
        let (from, to) = chart.chart.visible_open_range(&chart.candles).unwrap();
        ((from - START) / DAY, (to - START) / DAY)
    }

    /// A daily chart with a hundred days or so of 2022 in view.
    fn looking_back() -> ChartWorkspace {
        let mut workspace = empty_workspace(1);
        chart_with_drawings(&mut workspace, "HELD_PLACE", &[]);
        workspace.charts[0].source = DataSource::Custom;
        workspace.shared_timeframe = Timeframe::DAY_1;
        arrive(&mut workspace, Timeframe::DAY_1, 0);
        let chart = &mut workspace.charts[0];
        chart.chart.set_visible_candles(100);
        let candles = chart.candles.clone();
        chart.chart.scroll_to_time(START + 200 * DAY, &candles);
        workspace
    }

    #[test]
    fn the_same_dates_stay_in_view_on_every_timeframe_and_nothing_drifts() {
        let mut workspace = looking_back();
        let before = days(&workspace);
        assert!(before.0 > 140 && before.1 < 270, "{before:?}");
        pick(&mut workspace, Timeframe::HOUR_4);
        assert!(workspace.charts[0].awaits_place());
        arrive(&mut workspace, Timeframe::HOUR_4, 0);
        assert!(!workspace.charts[0].awaits_place());
        assert_eq!(days(&workspace), before);

        // A hundred days are fifteen weeks: the months around them come into view with them.
        pick(&mut workspace, Timeframe::WEEK_1);
        arrive(&mut workspace, Timeframe::WEEK_1, 0);
        let weeks = days(&workspace);
        assert!(weeks.0 <= before.0 && weeks.1 + 7 >= before.1, "{weeks:?}");
        assert!(((weeks.0 + weeks.1 - before.0 - before.1) / 2).abs() <= 10, "in the middle: {weeks:?}");
        // On minutes they are too many: their middle.
        pick(&mut workspace, Timeframe::MINUTE_5);
        arrive(&mut workspace, Timeframe::MINUTE_5, 0);
        let minutes = days(&workspace);
        assert!(minutes.0 > before.0 && minutes.1 < before.1 && minutes.1 - minutes.0 >= 3, "{minutes:?}");

        pick(&mut workspace, Timeframe::DAY_1);
        arrive(&mut workspace, Timeframe::DAY_1, 0);
        assert_eq!(days(&workspace), before, "back to what was looked at first");
    }

    #[test]
    fn moved_by_hand_the_new_place_is_the_one_kept() {
        let mut workspace = looking_back();
        pick(&mut workspace, Timeframe::WEEK_1);
        arrive(&mut workspace, Timeframe::WEEK_1, 0);
        let candles = workspace.charts[0].candles.clone();
        workspace.charts[0].chart.scroll_to_time(START + 700 * DAY, &candles);
        workspace.tick_held_places();
        pick(&mut workspace, Timeframe::DAY_1);
        arrive(&mut workspace, Timeframe::DAY_1, 0);
        let (from, to) = days(&workspace);
        assert!(from < 700 && to > 700 && from > 400, "{from} {to}");
    }

    #[test]
    fn the_newest_bars_are_followed_as_before() {
        let mut workspace = looking_back();
        workspace.charts[0].chart.scroll_to_latest_for_user();
        pick(&mut workspace, Timeframe::WEEK_1);
        assert!(!workspace.charts[0].awaits_place());
        arrive(&mut workspace, Timeframe::WEEK_1, 0);
        assert_eq!(workspace.charts[0].chart.scrolled_back(), 0.0);

        // Taken back to the present after a jump, the past is let go.
        let mut workspace = looking_back();
        pick(&mut workspace, Timeframe::WEEK_1);
        arrive(&mut workspace, Timeframe::WEEK_1, 0);
        workspace.charts[0].chart.scroll_to_latest_for_user();
        workspace.tick_held_places();
        assert_eq!(workspace.charts[0].held_reach(Timeframe::WEEK_1), None);
    }

    #[test]
    fn older_candles_are_waited_for_and_another_market_is_not_taken_there() {
        let mut workspace = looking_back();
        let before = days(&workspace);
        pick(&mut workspace, Timeframe::HOUR_4);
        arrive(&mut workspace, Timeframe::HOUR_4, 1_300);
        assert!(workspace.charts[0].awaits_place(), "only the newest are here");
        let reach = workspace.charts[0].held_reach(Timeframe::HOUR_4).unwrap();
        assert_eq!((reach - START) / DAY, before.0, "and the older ones are asked for");
        // A second change before they came still knows the place.
        pick(&mut workspace, Timeframe::HOUR_1);
        arrive(&mut workspace, Timeframe::HOUR_1, 0);
        let hours = days(&workspace);
        assert!(hours.0 >= before.0 && hours.1 <= before.1);

        pick(&mut workspace, Timeframe::DAY_1);
        workspace.charts[0].symbol = "OTHER".to_owned();
        arrive(&mut workspace, Timeframe::DAY_1, 0);
        assert_eq!(workspace.charts[0].chart.scrolled_back(), 0.0);
    }

    #[test]
    fn a_replay_keeps_the_past_in_view_without_showing_what_is_to_come() {
        let mut workspace = looking_back();
        let start = ReplayCommand::Start { chart_id: None, at: ReplayStart::At(START + 600 * DAY) };
        workspace.replay_command(start).unwrap();
        let chart = &mut workspace.charts[0];
        let shown = displayed_candles(&chart.candles, Some(START + 600 * DAY)).to_vec();
        chart.chart.set_visible_candles(100);
        chart.chart.scroll_to_time(START + 200 * DAY, &shown);
        let held = chart.place_to_hold(Timeframe::DAY_1, Some(START + 600 * DAY)).expect("the past");
        let reach = (held.place.reach(Timeframe::HOUR_4) - START) / DAY;
        assert!((130..200).contains(&reach), "{reach}");
        chart.chart.scroll_to_latest_for_user();
        assert!(chart.place_to_hold(Timeframe::DAY_1, Some(START + 600 * DAY)).is_none(), "its newest bar");
    }

    /// The real history of this computer (a copy of it: HOME is another folder), from 2022 through
    /// every timeframe.
    #[test]
    #[ignore = "reads the candles of this computer"]
    fn live_the_real_history_stays_in_view() {
        let ctx = egui::Context::default();
        let shared = crate::store::open_default().unwrap();
        {
            let store = degenview_market_core::lock::lock(&shared);
            crate::service::custom::set_definitions(store.data_series());
        }
        let mut workspace = empty_workspace(1);
        chart_with_drawings(&mut workspace, "GBPUSD_PRO", &[]);
        workspace.charts[0].source = DataSource::Custom;
        workspace.shared_timeframe = Timeframe::DAY_1;
        let context = ctx.clone();
        workspace.charts[0].reload(Timeframe::DAY_1, &context);
        let settle = |workspace: &mut ChartWorkspace, enough: &dyn Fn(&ChartWorkspace) -> bool| {
            let started = Instant::now();
            loop {
                workspace.update_market_data(&ctx);
                workspace.tick_held_places();
                if enough(workspace) {
                    return started.elapsed();
                }
                assert!(started.elapsed() < Duration::from_secs(25), "{} candles", workspace.charts[0].candles.len());
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let at = 1_655_000_000_000; // June 2022
        settle(&mut workspace, &|w| w.charts[0].candles.first().is_some_and(|first| first.open_time < at - 200 * DAY));
        let candles = workspace.charts[0].candles.clone();
        workspace.charts[0].chart.set_visible_candles(100);
        workspace.charts[0].chart.scroll_to_time(at, &candles);
        let mut first = None;
        for timeframe in ["1D", "1W", "4h", "1h", "15m", "5m", "1W", "1D"] {
            let timeframe = Timeframe::parse(timeframe).unwrap();
            let took = if first.is_none() {
                Duration::ZERO
            } else {
                pick(&mut workspace, timeframe);
                settle(&mut workspace, &|w| !w.charts[0].candles.is_empty() && !w.charts[0].awaits_place())
            };
            let chart = &workspace.charts[0];
            let range = chart.chart.visible_open_range(&chart.candles).unwrap();
            let day = |ms| crate::backtest::session::local_text(ms);
            println!("{} in {took:?}: {} - {} ({} candles held)", timeframe.label(), day(range.0), day(range.1), chart.candles.len());
            let looked = *first.get_or_insert(range);
            let middle = looked.0 + (looked.1 - looked.0) / 2;
            assert!(range.0 < middle && range.1 > middle, "the middle of what was looked at is in view");
            if timeframe == Timeframe::DAY_1 {
                assert_eq!(first, Some(range));
            }
            // Frames go by: nothing moves it.
            for _ in 0..20 {
                workspace.update_market_data(&ctx);
                workspace.tick_held_places();
                std::thread::sleep(Duration::from_millis(5));
            }
            let chart = &workspace.charts[0];
            assert_eq!(chart.chart.visible_open_range(&chart.candles), Some(range));
        }
    }
}
