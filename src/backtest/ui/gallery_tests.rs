//! Custom build: pictures of the backtest over 50 made-up trades: the panel, the dashboard under
//! the charts on each of its tabs, the checklist sheet of a trade that closed, the checklist's
//! editor and the dialog that keeps a finished backtest.
//! `DEGENVIEW_GALLERY_DIR=/tmp/g cargo test --lib backtest::ui::gallery -- --include-ignored`

use crate::backtest::BacktestState;
use crate::backtest::journal::{Journal, PartialRecord, Run, TradeRecord};
use crate::backtest::strategy::ChecklistMark;
use crate::backtest::session::session_at;
use crate::backtest::trade::ExitKind;
use crate::model::forecast::position::Side;
use crate::ui::render_tests::Screen;
use crate::ui::theme;
use eframe::egui::{self, Vec2};

/// 50 trades: Asia mostly stopped, London mostly won, New York mixed.
pub fn sample_journal() -> Journal {
    let day0 = 1_736_726_400_000i64; // Monday 13 January 2025, 00:00 UTC
    let mut journal = Journal::default();
    let mut seed = 7u64;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    for i in 0..50u64 {
        let day = (i / 2) as i64;
        let weekday_day = day + (day / 5) * 2; // skip weekends
        let (hour, win_chance) = match i % 5 {
            0 | 3 => (1, 0.15),  // Asia
            1 | 4 => (8, 0.65),  // London
            _ => (14, 0.5),      // New York
        };
        let entry_ms = day0 + weekday_day * 86_400_000 + hour * 3_600_000 + 30 * 60_000;
        let won = next() < win_chance;
        let be = !won && next() < 0.15;
        let partial = won && i % 3 == 1;
        let r = if partial { 1.5 } else if won { 2.0 } else if be { 0.0 } else { -1.0 };
        let mfe = if won { 2.0 } else { next() * 1.4 };
        journal.trades.push(TradeRecord {
            uid: i + 1,
            run_id: 1,
            symbol: if i % 4 == 0 { "EURUSD_PRO".into() } else { "GOLD_PRO".into() },
            timeframe: "15m".into(),
            side: if i % 3 == 0 { Side::Short } else { Side::Long },
            entry_ms,
            exit_ms: entry_ms + ((next() * 8.0) as i64 + 1) * 900_000,
            entry: 2650.0,
            stop: 2645.0,
            target: 2660.0,
            exit: 2650.0 + r * 5.0,
            kind: if won {
                ExitKind::Target
            } else if be {
                ExitKind::BreakEven
            } else {
                ExitKind::Stop
            },
            r,
            pips: r * 50.0,
            planned_rr: 2.0,
            mfe_r: mfe,
            mae_r: -0.4,
            session: session_at(entry_ms),
            break_even: be,
            partials: if partial {
                vec![PartialRecord {
                    at_ms: entry_ms + 900_000,
                    price: 2655.0,
                    fraction: 0.5,
                    r: 1.0,
                }]
            } else {
                Vec::new()
            },
            // The checklist done in full more often on the trades that won.
            checklist: Some(ChecklistMark {
                done: if won || next() < 0.3 { 5 } else { 3 },
                of: 5,
            }),
            checked: Vec::new(),
            screenshot: None,
            news: None,
        });
    }
    journal.runs.push(Run {
        id: 1,
        symbol: "GOLD_PRO".into(),
        start_ms: day0,
        name: "Oro gennaio".into(),
        saved: true,
    });
    journal
}

/// The window as the workspace lays it out: the balance bar under the charts, the dashboard
/// over it, the checklist over them.
fn window(ui: &mut egui::Ui, state: &mut BacktestState, dashboard: bool) {
    theme::sync(ui.ctx());
    ui.painter().rect_filled(ui.max_rect(), 0.0, theme::background());
    egui::Panel::bottom(egui::Id::unique("balance"))
        .exact_size(super::balance::HEIGHT)
        .frame(egui::Frame::new().fill(theme::chrome()))
        .show(ui, |ui| super::balance::show(ui, state));
    if dashboard {
        egui::Panel::bottom(egui::Id::unique("dashboard"))
            .exact_size(super::dashboard::DEFAULT_HEIGHT)
            .frame(egui::Frame::new().fill(theme::chrome()))
            .show(ui, |ui| super::dashboard::show(ui, state));
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(theme::background()))
        .show(ui, |_| {});
    super::close::show(ui.ctx(), state);
    super::checklist::editor(ui.ctx(), state);
    super::review::show(ui.ctx(), state);
}

#[test]
#[ignore = "writes pictures"]
fn gallery_of_the_backtest() {
    let _restore = theme::RestoreDefaultTheme;
    // (name, light, tab, checklist sheet, editor, review)
    let pictures = [
        ("backtest-close-dark", false, 0, true, false, false),
        ("backtest-close-light", true, 0, true, false, false),
        ("backtest-overview-dark", false, 0, false, false, false),
        ("backtest-overview-light", true, 0, false, false, false),
        ("backtest-analysis-dark", false, 1, false, false, false),
        ("backtest-analysis-light", true, 1, false, false, false),
        ("backtest-trades-dark", false, 2, false, false, false),
        ("backtest-calendar-dark", false, 3, false, false, false),
        ("backtest-calendar-light", true, 3, false, false, false),
        ("backtest-coach-dark", false, 4, false, false, false),
        ("backtest-coach-light", true, 4, false, false, false),
        // As wide as the charts are beside the watchlist.
        ("backtest-narrow-overview-light", true, 0, false, false, false),
        ("backtest-narrow-analysis-light", true, 1, false, false, false),
        ("backtest-narrow-trades-light", true, 2, false, false, false),
        ("backtest-editor-dark", false, 0, false, true, false),
        ("backtest-review-light", true, 0, false, false, true),
    ];
    for (name, light, tab, sheet, editor, review) in pictures {
        let size = Vec2::new(if name.contains("narrow") { 1237.0 } else { 1500.0 }, 980.0);
        let mut screen = Screen::new(size);
        screen.ctx.set_theme(if light {
            egui::ThemePreference::Light
        } else {
            egui::ThemePreference::Dark
        });
        let mut state = BacktestState::with_journal(sample_journal());
        state.dashboard.show_tab(tab);
        if sheet {
            state.closing.push_back(3);
            state.journal.trades[2].screenshot = Some("3.png".into());
        }
        state.ticks.toggle(0);
        state.ticks.toggle(1);
        state.editing_strategy = editor;
        if review {
            state.review = Some(crate::backtest::Review {
                run_id: 1,
                name: "Oro gennaio".into(),
            });
        }
        let mut last = None;
        for _ in 0..4 {
            last = Some(screen.run(vec![], |ui| window(ui, &mut state, !editor && !review)));
        }
        let output = last.unwrap();
        let button = Screen::rect_of(&output, "Salva nel journal");
        screen.save(name, output);
        if sheet {
            let button = button.expect("the checklist sheet is drawn");
            assert!(button.left() >= 0.0 && button.right() <= size.x, "button at {button:?}");
        }
    }
}

/// The bar with an open trade after two that closed, wide and narrow, winning and losing.
#[test]
#[ignore = "writes pictures"]
fn gallery_of_the_balance_bar() {
    use crate::backtest::Observed;
    use crate::backtest::trade::Levels;
    use degenview_market_core::Kline;
    let _restore = theme::RestoreDefaultTheme;
    let bar = |i: i64, [open, high, low, close]: [f64; 4]| Kline {
        open_time: i * 60,
        close_time: i * 60 + 59,
        open,
        high,
        low,
        close,
        volume: 0.0,
    };
    for (name, light, width, last) in [
        ("balance-win-light", true, 1300.0, 104.0),
        ("balance-loss-dark", false, 1300.0, 97.0),
        ("balance-narrow-light", true, 700.0, 104.0),
    ] {
        let bars = [bar(0, [103.0, 103.0, 99.5, 101.0]), bar(1, [101.0, 104.5, 96.5, last])];
        let mut journal = sample_journal();
        journal.settings.balance = 50_000.0;
        let mut state = BacktestState::with_journal(journal);
        state.follow(Some(("GOLD_PRO", 0)));
        let run = state.run_id().unwrap();
        for index in 0..3 {
            let mut trade = state.journal.trades[index].clone();
            trade.uid += 1_000_000;
            trade.run_id = run;
            trade.r = if last > 100.0 { [2.0, -1.0, 2.31][index] } else { [-1.0, -1.0, 0.4][index] };
            state.journal.trades.push(trade);
        }
        let seen = |cut_ms: i64| Observed {
            chart_id: 1,
            drawing_id: 9,
            symbol: "GOLD_PRO".into(),
            timeframe: "1m".into(),
            bar_ms: 60_000,
            side: Side::Long,
            levels: Levels { entry: 100.0, stop: 95.0, target: 110.0 },
            cut_ms,
            pip: 0.1,
            frozen: false,
        };
        let present = [(1, "GOLD_PRO".to_owned())];
        state.observe(Vec::new(), 0, &present, |_| Some(&bars[..]));
        state.observe(vec![seen(-60)], 0, &present, |_| Some(&bars[..]));
        state.observe(vec![seen(60)], 120, &present, |_| Some(&bars[..]));
        assert!(state.account().open.is_some());
        let mut screen = Screen::new(Vec2::new(width, 240.0));
        screen.ctx.set_theme(if light { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
        let mut last = None;
        for _ in 0..3 {
            last = Some(screen.run(vec![], |ui| window(ui, &mut state, false)));
        }
        screen.save(name, last.unwrap());
    }
}

#[test]
fn a_finding_wraps_inside_a_narrow_column() {
    use crate::backtest::insights::{Insight, Tone};
    let mut screen = Screen::new(Vec2::new(400.0, 400.0));
    let finding = Insight {
        tone: Tone::Warning,
        title: "Stai sbagliando in Asia".into(),
        detail: "parola ".repeat(60),
        weight: 1.0,
    };
    let mut output = None;
    for _ in 0..2 {
        output = Some(screen.run(vec![], |ui| {
            super::widgets::insight(ui, 300.0, &finding);
        }));
    }
    let output = output.unwrap();
    let rect = Screen::rect_of(&output, &"parola ".repeat(60)).expect("drawn");
    assert!(rect.width() <= 300.0, "{rect:?}");
}

/// The dashboard's tabs and filters fit a narrow window: its header row stays inside it.
#[test]
fn the_dashboard_header_fits_a_narrow_window() {
    let size = Vec2::new(1100.0, 760.0);
    let mut screen = Screen::new(size);
    let mut state = BacktestState::with_journal(sample_journal());
    state.dashboard.open = true;
    let mut output = None;
    for _ in 0..3 {
        output = Some(screen.run(vec![], |ui| window(ui, &mut state, true)));
    }
    let output = output.unwrap();
    let tab = Screen::rect_of(&output, "Panoramica").expect("the tabs are drawn");
    assert!(tab.right() <= size.x, "tabs run out of the window: {tab:?}");
    let span = Screen::rect_of(&output, "50 operazioni · dal 13/01/25 01:30 al 14/02/25 11:00");
    if let Some(span) = span {
        assert!(span.right() <= size.x, "{span:?}");
    }
}
