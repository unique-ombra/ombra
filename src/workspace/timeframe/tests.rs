use super::*;
use crate::model::portfolio::card::{CardKind, PortfolioCard};
use crate::model::{ReplayCommand, ReplayStart};
use crate::workspace::test_support::{candle, empty_workspace};
use degenview_market::error::ProviderError;
use degenview_market_core::{DataSource, InstrumentId};

const HOUR: i64 = 3_600_000;
const UNLINKED: ChartSyncSettings = ChartSyncSettings {
    timeframe: false,
    relinked: false,
    horizontal_position: true,
    horizontal_zoom: true,
    symbol: false,
};

/// Two charts on the one-hour timeframe, the first focused.
fn rig(ctx: &egui::Context) -> (ChartWorkspace, u64, u64) {
    let mut workspace = empty_workspace(1);
    let mut add = |symbol: &str| {
        workspace
            .add_chart_for(&InstrumentId::new(DataSource::DexScreener, symbol), ctx)
            .chart_id
    };
    let (first, second) = (add("one"), add("two"));
    workspace.reload_for_timeframe(Timeframe::HOUR_1, ctx);
    workspace.focus_chart(first);
    (workspace, first, second)
}

fn timeframes(workspace: &ChartWorkspace) -> Vec<Timeframe> {
    workspace
        .charts
        .iter()
        .map(|chart| chart.timeframe_in(workspace.shared_timeframe))
        .collect()
}

#[test]
fn a_linked_pick_moves_every_chart() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    assert_eq!(timeframes(&workspace), [Timeframe::DAY_1; 2]);
}

#[test]
fn a_new_timeframe_is_not_told_what_the_old_one_answered() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    for chart in &mut workspace.charts {
        chart.error = Some(ProviderError::refused(chart.source, "no such bars"));
    }
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    assert!(workspace.charts.iter().all(|chart| chart.error.is_none()));
}

#[test]
fn an_unlinked_pick_moves_the_focused_chart_alone() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    assert_eq!(
        timeframes(&workspace),
        [Timeframe::HOUR_1; 2],
        "unlinking moves nothing"
    );

    workspace.focus_chart(second);
    workspace.charts[0].candles = vec![candle(0, 1.0)];
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);

    assert_eq!(
        timeframes(&workspace),
        [Timeframe::HOUR_1, Timeframe::DAY_1]
    );
    assert_eq!(
        workspace.charts[0].candles.len(),
        1,
        "the other chart is not reloaded"
    );
    // The tab speaks of the focused chart.
    assert_eq!(workspace.timeframe(), Timeframe::DAY_1);
    assert!(workspace.title().ends_with(&Timeframe::DAY_1.label()));
    workspace.focus_chart(first);
    assert_eq!(workspace.timeframe(), Timeframe::HOUR_1);
}

#[test]
fn a_new_chart_starts_on_the_focused_charts_timeframe() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    workspace.add_chart_for(&InstrumentId::new(DataSource::DexScreener, "three"), &ctx);
    assert_eq!(timeframes(&workspace)[2], Timeframe::DAY_1);
}

#[test]
fn linking_again_puts_every_chart_on_the_focused_ones() {
    let ctx = egui::Context::default();
    let (mut workspace, _, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[1].candles = vec![candle(0, 1.0)];

    workspace.set_sync(ChartSyncSettings::default(), &ctx);

    assert_eq!(timeframes(&workspace), [Timeframe::DAY_1; 2]);
    assert!(
        workspace
            .charts
            .iter()
            .all(|chart| chart.own_timeframe.is_none())
    );
    assert_eq!(workspace.charts[1].candles.len(), 1, "it was there already");
}

#[test]
fn each_charts_timeframe_is_saved_and_restored() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.mark_clean();
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    assert!(
        workspace.is_dirty(),
        "a chart's timeframe is part of the layout"
    );

    let saved = workspace.persisted();
    let json = serde_json::to_string(&saved).expect("encode");
    let saved: crate::workspace::PersistedWorkspace = serde_json::from_str(&json).expect("decode");
    let reopened: Vec<_> = saved.charts.iter().map(|chart| chart.timeframe).collect();
    assert_eq!(reopened, [Some(Timeframe::DAY_1), None]);
    assert!(!saved.sync.timeframe);
}

#[test]
fn rows_saved_before_unlinking_existed_open_linked() {
    let sync: ChartSyncSettings =
        serde_json::from_str(r#"{"horizontal_position":false,"horizontal_zoom":false}"#)
            .expect("decode");
    assert!(sync.timeframe);
}

#[test]
fn an_agent_setting_the_timeframe_moves_every_chart() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    // The unfocused chart is still on the hour, so this is not a no-op.
    assert!(workspace.set_timeframe_for_mcp(Timeframe::DAY_1, &ctx));
    assert_eq!(timeframes(&workspace), [Timeframe::DAY_1; 2]);
    assert!(!workspace.set_timeframe_for_mcp(Timeframe::DAY_1, &ctx));
}

#[test]
fn a_replay_never_shows_a_coarser_chart_a_bar_that_is_not_over() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[0].candles = (0..72).map(|n| candle(n * HOUR, 1.0)).collect();
    workspace.charts[1].candles = (0..3).map(|n| candle(n * 24 * HOUR, 1.0)).collect();
    let shown = |workspace: &ChartWorkspace, id| {
        let data = workspace.chart_data(id).expect("a market chart");
        data.candles.last().map(|bar| bar.open_time / HOUR)
    };
    let start = |workspace: &mut ChartWorkspace, chart_id, hour| {
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(chart_id),
                at: ReplayStart::At(hour * HOUR),
            })
            .expect("starts");
    };

    // Stepping through hours: day two is not over at 01:00 of it.
    start(&mut workspace, first, 25);
    assert_eq!(shown(&workspace, first), Some(25));
    assert_eq!(shown(&workspace, second), Some(0));
    // Its last hour closes it.
    start(&mut workspace, first, 47);
    assert_eq!(shown(&workspace, second), Some(24));

    // Stepping through days: the hours inside the day are all over by its end.
    start(&mut workspace, second, 24);
    assert_eq!(shown(&workspace, second), Some(24));
    assert_eq!(shown(&workspace, first), Some(47));
}

/// A day's last 22-minute bar is cut short at midnight: the minutes after it are the future.
#[test]
fn a_replay_ends_a_short_bar_where_its_market_does() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    let (minute, midnight) = (60_000, 24 * HOUR);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::parse("22m").unwrap(), &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::MINUTE_1, &ctx);
    let last_open = midnight - 10 * minute;
    workspace.charts[0].candles = vec![candle(last_open, 1.0)];
    workspace.charts[1].candles = (-20..20)
        .map(|n| candle(midnight + n * minute, 1.0))
        .collect();

    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(first),
            at: ReplayStart::At(last_open),
        })
        .expect("starts");

    let data = workspace.chart_data(second).expect("a market chart");
    assert_eq!(
        data.candles.last().map(|bar| bar.open_time),
        Some(midnight - minute)
    );
}

#[test]
fn a_replay_stays_with_the_chart_it_started_on() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.charts[0].candles = (0..48).map(|n| candle(n * HOUR, 1.0)).collect();
    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(first),
            at: ReplayStart::At(25 * HOUR),
        })
        .expect("starts");

    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[1].candles = (0..3).map(|n| candle(n * 24 * HOUR, 1.0)).collect();
    workspace.tick_replay();

    let view = workspace.replay_view();
    assert_eq!(view.symbol.as_deref(), Some("one"));
    assert_eq!(view.bars_total, 48, "still the first chart's hours");
    assert!(!view.preparing, "nothing it steps through changed");
    assert_eq!(workspace.replay_timeframe(), Timeframe::HOUR_1);
}

#[test]
fn a_card_in_focus_leaves_unlinked_charts_their_timeframes() {
    let ctx = egui::Context::default();
    let (mut workspace, ..) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    let card = workspace
        .add_card(PortfolioCard::new(CardKind::Allocation, None))
        .chart_id;
    workspace.focus_chart(card);

    assert!(!workspace.can_pick_timeframe());
    workspace.pick_timeframe(Timeframe::WEEK_1, &ctx);

    assert_eq!(
        timeframes(&workspace)[..2],
        [Timeframe::DAY_1, Timeframe::HOUR_1]
    );
    // Linked, the pick is the whole tab's, card or not.
    workspace.set_sync(ChartSyncSettings::default(), &ctx);
    assert!(workspace.can_pick_timeframe());
}

#[test]
fn what_an_agent_reads_of_a_chart_names_that_charts_timeframe() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::WEEK_1, &ctx);

    assert_eq!(
        workspace.chart_data(first).unwrap().timeframe,
        Timeframe::HOUR_1
    );
    let summaries = workspace.chart_summaries();
    assert_eq!(summaries[0].timeframe, Timeframe::HOUR_1);
    assert_eq!(summaries[1].timeframe, Timeframe::WEEK_1);
}

/// A stock's day closes hours before a crypto day does, though both are daily bars: replaying
/// the stock shows no crypto day that was still forming.
#[test]
fn a_replay_cuts_another_market_grid_on_the_same_timeframe() {
    let ctx = egui::Context::default();
    let (mut workspace, stock, crypto) = rig(&ctx);
    workspace.reload_for_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[0].source = DataSource::Yahoo;
    // A Wednesday, 2026-01-07, and the day before it.
    let day = 24 * HOUR;
    let wednesday = 20_460 * day;
    for chart in &mut workspace.charts {
        chart.candles = vec![candle(wednesday - day, 1.0), candle(wednesday, 2.0)];
    }
    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(stock),
            at: ReplayStart::At(wednesday),
        })
        .expect("starts");

    let shown = |id| {
        let data = workspace.chart_data(id).expect("a market chart");
        data.candles.last().map(|bar| bar.open_time)
    };
    assert_eq!(shown(stock), Some(wednesday));
    assert_eq!(shown(crypto), Some(wednesday - day));
}

#[test]
fn the_picker_warns_only_of_charts_a_pick_would_change() {
    let ctx = egui::Context::default();
    let (mut workspace, first, _) = rig(&ctx);
    let reached = |workspace: &ChartWorkspace| {
        workspace
            .charts_a_pick_reaches()
            .map(|chart| chart.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(reached(&workspace).len(), 2);
    workspace.set_sync(UNLINKED, &ctx);
    assert_eq!(reached(&workspace), [first]);
}

/// Puts candles on chart `index` as if the reload after a timeframe change had answered.
fn answer(
    workspace: &mut ChartWorkspace,
    index: usize,
    candles: Vec<degenview_market_core::Kline>,
) {
    let chart = &mut workspace.charts[index];
    chart.inbox = None;
    chart.loading = false;
    chart.candles = candles;
}

fn series(step: i64, from: i64, to: i64) -> Vec<degenview_market_core::Kline> {
    (from..to).map(|n| candle(n * step, 1.0)).collect()
}

fn start_at(workspace: &mut ChartWorkspace, chart_id: u64, at: i64) {
    workspace
        .replay_command(ReplayCommand::Start {
            chart_id: Some(chart_id),
            at: ReplayStart::At(at),
        })
        .expect("starts");
}

/// 13:00 on an hourly chart is not the daily bar that opens at that day's midnight: that one
/// closes hours later. And a day that is over is the day's last hour, not its first.
#[test]
fn changing_the_replayed_charts_timeframe_keeps_the_moment() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    let day = 24 * HOUR;
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    answer(&mut workspace, 1, series(HOUR, 0, 96));
    start_at(&mut workspace, first, 2 * day + 13 * HOUR);

    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    answer(&mut workspace, 0, series(day, 0, 4));
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(day));
    let other = workspace.chart_data(second).unwrap();
    assert!(other.candles.last().unwrap().open_time <= 2 * day + 13 * HOUR);

    // Custom build: back on the hourly bars, the same hour as before the trip to the daily ones,
    // not the end of the last day that was over (which set the replay back by up to a day).
    workspace.pick_timeframe(Timeframe::HOUR_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(2 * day + 13 * HOUR));

    // A step on the daily bars moves the moment: back on the hours, that day's last one.
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    answer(&mut workspace, 0, series(day, 0, 4));
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(day));
    workspace
        .replay_command(ReplayCommand::StepForward(1))
        .unwrap();
    workspace.tick_replay();
    workspace.pick_timeframe(Timeframe::HOUR_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(2 * day + 23 * HOUR));
}

/// A reload brings the newest candles only. The replay waits for the older ones rather than
/// jumping forward to where they begin and showing every chart what had not happened.
#[test]
fn a_rebase_waits_for_the_history_to_reach_the_replay() {
    let ctx = egui::Context::default();
    let (mut workspace, first, _) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 100));
    start_at(&mut workspace, first, 10 * HOUR);

    let quarter = HOUR / 4;
    workspace.pick_timeframe(Timeframe::MINUTE_15, &ctx);
    // A source with older pages, whose newest candles begin long after the replay.
    workspace.charts[0].source = DataSource::Binance;
    answer(&mut workspace, 0, series(quarter, 2_000, 2_400));
    workspace.tick_replay();
    assert!(workspace.replay_view().preparing, "still waiting");
    assert_eq!(workspace.replay_view().current_ms, Some(10 * HOUR));

    workspace.charts[0].candles = series(quarter, 0, 2_400);
    workspace.tick_replay();
    assert!(!workspace.replay_view().preparing);
    assert_eq!(
        workspace.replay_view().current_ms,
        Some(10 * HOUR + 3 * quarter)
    );
}

/// Custom build: finer bars whose whole history begins after the replay's moment do not carry
/// the replay months ahead to where they begin: it stays at its moment, and back on the bars it
/// came from it is where it was.
#[test]
fn bars_that_begin_after_the_replay_do_not_carry_it_forward() {
    let ctx = egui::Context::default();
    let (mut workspace, first, _) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 100));
    start_at(&mut workspace, first, 10 * HOUR);
    workspace
        .replay_command(ReplayCommand::StepForward(2))
        .unwrap();
    workspace.tick_replay();

    let quarter = HOUR / 4;
    workspace.pick_timeframe(Timeframe::MINUTE_15, &ctx);
    // A source with no older pages: this is all the history there is.
    workspace.charts[0].source = DataSource::Biquote;
    answer(&mut workspace, 0, series(quarter, 2_000, 2_400));
    workspace.tick_replay();
    assert!(!workspace.replay_view().preparing);
    assert_eq!(workspace.replay_view().current_ms, Some(12 * HOUR), "not moved");

    workspace.pick_timeframe(Timeframe::HOUR_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 100));
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(12 * HOUR));
}

/// Custom build: on a coarser timeframe the replay shows the bar still forming at its moment,
/// built from the bars it stood on, so H4 and H1 show the same time; nothing after the moment.
#[test]
fn a_coarser_timeframe_shows_its_forming_bar_up_to_the_moment() {
    let ctx = egui::Context::default();
    let (mut workspace, first, _) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    // Hourly bars closing at 100 + the hour.
    let hourly: Vec<_> = (0..48).map(|n| candle(n * HOUR, 100.0 + n as f64)).collect();
    answer(&mut workspace, 0, hourly.clone());
    start_at(&mut workspace, first, 10 * HOUR);
    workspace
        .replay_command(ReplayCommand::StepForward(3))
        .unwrap();
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(13 * HOUR));

    workspace.pick_timeframe(Timeframe::HOUR_4, &ctx);
    // The four-hour bars, whole: the 12:00 one runs to 16:00, after the moment (14:00).
    let four: Vec<_> = (0..12)
        .map(|n| degenview_market_core::Kline {
            open_time: n * 4 * HOUR,
            close_time: (n + 1) * 4 * HOUR - 1,
            open: 100.0 + (n * 4) as f64,
            high: 103.0 + (n * 4) as f64,
            low: 100.0 + (n * 4) as f64,
            close: 103.0 + (n * 4) as f64,
            volume: 4.0,
        })
        .collect();
    answer(&mut workspace, 0, four);
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(12 * HOUR), "the forming bar");
    let chart = &workspace.charts[0];
    let forming = workspace
        .replay
        .forming_bar(chart, Timeframe::HOUR_4)
        .expect("forming");
    assert_eq!(forming.open_time, 12 * HOUR);
    assert_eq!((forming.open, forming.close), (112.0, 113.0), "12:00 and 13:00 only");
    assert_eq!(forming.high, 113.0, "not the bar's whole high, 115");

    workspace.pick_timeframe(Timeframe::HOUR_1, &ctx);
    answer(&mut workspace, 0, hourly);
    workspace.tick_replay();
    assert_eq!(workspace.replay_view().current_ms, Some(13 * HOUR));
}

/// Custom build: the month's bar is there however far into the month the replay stands, not only
/// in its first week: the monthly chart ends at the same price as the daily one.
#[test]
fn the_forming_month_reaches_the_moment_late_in_the_month() {
    let ctx = egui::Context::default();
    let day = 24 * HOUR;
    let (mut workspace, first, _) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    // January to March 1970, a day closing at 100 + its number.
    let daily: Vec<_> = (0..90).map(|n| candle(n * day, 100.0 + n as f64)).collect();
    answer(&mut workspace, 0, daily);
    // 25 February.
    start_at(&mut workspace, first, 55 * day);
    workspace.tick_replay();

    workspace.pick_timeframe(Timeframe::MONTH_1, &ctx);
    let monthly = [0, 31, 59]
        .map(|open| candle(open * day, 500.0))
        .to_vec();
    answer(&mut workspace, 0, monthly);
    workspace.tick_replay();

    let forming = workspace
        .replay
        .forming_bar(&workspace.charts[0], Timeframe::MONTH_1)
        .expect("February is forming");
    assert_eq!(forming.open_time, 31 * day);
    assert_eq!((forming.open, forming.close), (131.0, 155.0));
    assert_eq!(workspace.replay_view().current_ms, Some(31 * day));
}

/// On the month's bar the replay still says the day it stands at, not the month's first; a step
/// on the monthly bars, or bars it steps through again, say their own.
#[test]
fn a_coarser_bar_shows_the_time_the_replay_was_at() {
    let ctx = egui::Context::default();
    let day = 24 * HOUR;
    let (mut workspace, first, _) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    let monthly = || [0, 31, 59].map(|open| candle(open * day, 1.0)).to_vec();
    answer(&mut workspace, 0, series(day, 0, 90));
    start_at(&mut workspace, first, 55 * day);
    workspace.tick_replay();
    assert_eq!(workspace.replay.shown_ms(), Some(55 * day));

    workspace.pick_timeframe(Timeframe::MONTH_1, &ctx);
    answer(&mut workspace, 0, monthly());
    workspace.tick_replay();
    assert_eq!(workspace.replay.shown_ms(), Some(55 * day));

    // Finer bars than it started on: the last hour of that day; and the day again.
    workspace.pick_timeframe(Timeframe::HOUR_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 90 * 24));
    workspace.tick_replay();
    assert_eq!(workspace.replay.shown_ms(), Some(55 * day + 23 * HOUR));
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    answer(&mut workspace, 0, series(day, 0, 90));
    workspace.tick_replay();
    assert_eq!(workspace.replay.shown_ms(), Some(55 * day));

    workspace.pick_timeframe(Timeframe::MONTH_1, &ctx);
    answer(&mut workspace, 0, monthly());
    workspace.tick_replay();
    workspace
        .replay_command(ReplayCommand::StepBack(1))
        .unwrap();
    assert_eq!(workspace.replay.shown_ms(), Some(0));
}

#[test]
fn removing_the_replayed_chart_moves_the_replay_to_another() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    answer(&mut workspace, 1, series(24 * HOUR, 0, 4));
    start_at(&mut workspace, first, 50 * HOUR);

    workspace.remove_chart(first);
    workspace.tick_replay();

    assert_eq!(workspace.replay_timeframe(), Timeframe::DAY_1);
    assert_eq!(workspace.replay_view().symbol.as_deref(), Some("two"));
    assert_eq!(workspace.replay_view().current_ms, Some(24 * HOUR));
}

/// Yahoo stamps a day at UTC midnight and Alpaca at New York's: the same day, and neither may
/// be a day behind because the other's open time is earlier.
#[test]
fn a_replay_cuts_the_same_day_of_two_providers_alike() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.reload_for_timeframe(Timeframe::DAY_1, &ctx);
    workspace.charts[0].source = DataSource::Yahoo;
    workspace.charts[1].source = DataSource::Alpaca;
    let day = 24 * HOUR;
    // Wednesday 2026-01-07.
    let wednesday = 20_460 * day;
    answer(
        &mut workspace,
        0,
        vec![candle(wednesday - day, 1.0), candle(wednesday, 2.0)],
    );
    answer(
        &mut workspace,
        1,
        vec![
            candle(wednesday - day + 5 * HOUR, 1.0),
            candle(wednesday + 5 * HOUR, 2.0),
        ],
    );
    start_at(&mut workspace, first, wednesday);
    let data = workspace.chart_data(second).unwrap();
    assert_eq!(
        data.candles.last().map(|bar| bar.open_time),
        Some(wednesday + 5 * HOUR)
    );
}

/// Switching the replayed chart's market while it waits or runs never shows what had not
/// happened: the replay re-enters on the new bars at the moment it had reached.
#[test]
fn a_market_change_on_the_replayed_chart_keeps_the_moment() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    let day = 24 * HOUR;
    answer(&mut workspace, 0, series(HOUR, 0, 96));
    answer(&mut workspace, 1, series(HOUR, 0, 96));
    start_at(&mut workspace, first, day + 10 * HOUR);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    let item = crate::model::watchlist::WatchlistInstrument::new(
        InstrumentId::new(DataSource::DexScreener, "three"),
        "three",
        "three",
    );
    workspace.switch_chart(first, &item, &ctx);
    // Still waiting for the new bars: the other chart sees nothing past the moment.
    let seen = |workspace: &ChartWorkspace| {
        let data = workspace.chart_data(second).unwrap();
        data.candles.last().unwrap().open_time
    };
    assert!(seen(&workspace) <= day + 10 * HOUR);

    answer(&mut workspace, 0, series(day, 0, 4));
    workspace.tick_replay();
    assert_eq!(
        workspace.replay_view().current_ms,
        Some(0),
        "day two is not over"
    );
    assert_eq!(workspace.replay_view().symbol.as_deref(), Some("three"));
    assert!(seen(&workspace) <= day + 10 * HOUR);
}

/// A script alert watches a chart's market on that chart's timeframe, whichever is selected.
#[test]
fn legacy_alert_migration_reads_each_charts_own_timeframe() {
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
    for focus in [first, second] {
        workspace.focus_chart(focus);
        let feeds: Vec<String> = workspace
            .legacy_alert_charts()
            .into_iter()
            .map(|feed| feed.timeframe)
            .collect();
        let expected = [Timeframe::HOUR_1.interval(), Timeframe::DAY_1.interval()];
        assert_eq!(feeds, expected);
    }
}

/// Everything an agent can ask about names the timeframe of what it is about.
#[test]
fn the_mcp_answers_follow_each_charts_timeframe() {
    use crate::host::mcp::chart::{
        chart_candles, session_statistics, set_timeframe, workspace_info,
    };
    let ctx = egui::Context::default();
    let (mut workspace, first, second) = rig(&ctx);
    workspace.set_sync(UNLINKED, &ctx);
    workspace.focus_chart(second);
    workspace.pick_timeframe(Timeframe::WEEK_1, &ctx);
    answer(&mut workspace, 0, series(HOUR, 0, 48));

    // The focused chart is the weekly one; the hourly one's answers say hourly.
    assert_eq!(workspace_info(&workspace, true).timeframe, "1W");
    let candles = chart_candles(&workspace, first, 10, None).expect("candles");
    assert_eq!(candles.timeframe, "1h");
    let query = crate::mcp::session_stats::Query {
        outcome: crate::model::session_stats::Outcome::DayUp,
        filter: Default::default(),
    };
    let statistics = session_statistics(&workspace, first, &query);
    // Hourly bars are fine enough for a day's statistics; the weekly label would refuse them.
    assert_eq!(statistics.expect("statistics").timeframe, "1h");

    let moved = set_timeframe(&mut workspace, Timeframe::DAY_1, &ctx);
    assert_eq!(
        (moved.timeframe.as_str(), moved.status.as_str()),
        ("1D", "changed")
    );
    assert_eq!(timeframes(&workspace), [Timeframe::DAY_1; 2]);
    assert!(
        !workspace.sync.timeframe,
        "the person's switch stays as it was"
    );
}
