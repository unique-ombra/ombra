use super::*;
use crate::backtest::journal::PartialRecord;
use crate::backtest::session::Session;
use crate::model::{Anchor, ReplayCommand, ReplayStart};
use crate::workspace::test_support::{candle, chart_with_drawings, empty_workspace};
use degenview_market_core::Kline;

const HOUR: i64 = 3_600_000;

fn trade(symbol: &str) -> TradeRecord {
    TradeRecord {
        uid: 1,
        run_id: 1,
        symbol: symbol.to_owned(),
        timeframe: "1h".to_owned(),
        side: Side::Long,
        entry_ms: 100 * HOUR,
        exit_ms: 110 * HOUR,
        entry: 100.0,
        stop: 95.0,
        target: 110.0,
        exit: 110.0,
        kind: ExitKind::Target,
        r: 2.0,
        pips: 10.0,
        planned_rr: 2.0,
        mfe_r: 2.0,
        mae_r: 0.0,
        session: Session::London,
        break_even: false,
        partials: vec![PartialRecord { at_ms: 105 * HOUR, price: 105.0, fraction: 0.5, r: 0.5 }],
        checklist: None,
        checked: vec![],
        screenshot: None,
        news: None,
        one_r: None,
        path: vec![],
    }
}

fn hours(from: i64, to: i64) -> Vec<Kline> {
    (from..to).map(|n| candle(n * HOUR, 100.0 + (n % 7) as f64)).collect()
}

fn ready(workspace: &mut ChartWorkspace, candles: Vec<Kline>) {
    let chart = &mut workspace.charts[0];
    chart.candles = candles;
    chart.loading = false;
    chart.note_arrival(Timeframe::HOUR_1, 0);
}

#[test]
fn a_trade_of_long_ago_is_drawn_once_its_candles_are_in() {
    let ctx = egui::Context::default();
    let mut workspace = empty_workspace(1);
    let id = chart_with_drawings(&mut workspace, "SHOWN_TRADE", &[]);
    workspace.shared_timeframe = Timeframe::HOUR_1;
    workspace.charts[0].source = DataSource::Custom;
    let at = |time_ms, price| Anchor { time_ms, price };
    assert_eq!(id, 1);
    let mut position = |id, entry| {
        let geometry = Geometry::Position {
            side: Side::Long,
            entry: at(100 * HOUR, entry),
            target: at(110 * HOUR, 110.0),
            stop: at(110 * HOUR, 95.0),
        };
        let style = Tool::LongPosition.default_style();
        let drawing = Drawing::from_geometry(id, geometry, style).unwrap();
        workspace.apply_drawing_commands(1, vec![crate::model::DrawingCommand::Add(drawing)]);
    };
    position(7, 100.0);
    position(8, 101.0);
    ready(&mut workspace, hours(5_000, 5_400));

    workspace.show_trade(trade("SHOWN_TRADE"), &ctx);
    workspace.tick_shown_trade();
    let shown = workspace.shown_trade.as_ref().expect("asked for");
    assert_eq!((shown.placed, shown.reach(id)), (None, Some(100 * HOUR)), "older ones are on the way");

    ready(&mut workspace, hours(0, 5_400));
    workspace.tick_shown_trade();
    assert_eq!(workspace.shown_trade.as_ref().unwrap().placed, Some(Timeframe::HOUR_1));
    let chart = &workspace.charts[0].chart;
    // The middle of the trade is in the middle of the view.
    let middle = 5_400.0 - chart.scrolled_back() - chart.visible_candles() as f64 / 2.0;
    assert!((middle - 105.0).abs() < 2.0, "centred on {middle}");
    assert!(chart.prices_are_autoscaled());
    // Its own position gives way to it, the other stays.
    let hidden = workspace.veil.hidden();
    assert!(hidden.contains(&7) && !hidden.contains(&8));

    // Put away, everything is as it was; another market puts it away too.
    workspace.shown_trade = None;
    workspace.tick_shown_trade();
    assert!(workspace.veil.hidden().is_empty());
    workspace.show_trade(trade("SHOWN_TRADE"), &ctx);
    workspace.charts[0].symbol = "OTHER".to_owned();
    workspace.tick_shown_trade();
    assert!(workspace.shown_trade.is_none());
}

#[test]
fn another_timeframe_is_changed_and_a_replay_before_the_trade_keeps_it_secret() {
    let ctx = egui::Context::default();
    let mut workspace = empty_workspace(1);
    chart_with_drawings(&mut workspace, "SHOWN_TRADE", &[]);
    workspace.shared_timeframe = Timeframe::DAY_1;
    workspace.show_trade(trade("SHOWN_TRADE"), &ctx);
    assert_eq!(workspace.shared_timeframe, Timeframe::HOUR_1);
    workspace.shown_trade = None;

    ready(&mut workspace, hours(0, 400));
    let start = |at| ReplayCommand::Start { chart_id: None, at: ReplayStart::At(at) };
    workspace.replay_command(start(50 * HOUR)).unwrap();
    workspace.show_trade(trade("SHOWN_TRADE"), &ctx);
    assert!(workspace.shown_trade.is_none(), "it would give the future away");
    workspace.show_trade(trade("ELSEWHERE"), &ctx);
    assert_eq!(workspace.charts[0].symbol, "SHOWN_TRADE", "the replay keeps its market");
    workspace.replay_command(start(200 * HOUR)).unwrap();
    workspace.show_trade(trade("SHOWN_TRADE"), &ctx);
    workspace.tick_shown_trade();
    assert!(workspace.shown_trade.as_ref().unwrap().placed.is_some());
}
