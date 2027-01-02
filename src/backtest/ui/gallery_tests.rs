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
            one_r: None,
            path: Vec::new(),
            stop_moves: Vec::new(),
            first_checklist: None,
        });
    }
    journal.runs.push(Run {
        id: 1,
        symbol: "GOLD_PRO".into(),
        start_ms: day0,
        name: "Oro gennaio".into(),
        saved: true,
        account: None,
        end_ms: Some(day0 + 47 * 86_400_000),
    });
    journal
}

/// The window as the workspace lays it out: the statistics on a page of their own, or the balance
/// bar under the charts with the sheets over them.
fn window(ui: &mut egui::Ui, state: &mut BacktestState, dashboard: bool) {
    theme::sync(ui.ctx());
    ui.painter().rect_filled(ui.max_rect(), 0.0, theme::background());
    if dashboard {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::chrome()))
            .show(ui, |ui| super::dashboard::show(ui, state));
        return;
    }
    egui::Panel::bottom(egui::Id::unique("balance"))
        .exact_size(super::balance::HEIGHT)
        .frame(egui::Frame::new().fill(theme::chrome()))
        .show(ui, |ui| super::balance::show(ui, state));
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(theme::background()))
        .show(ui, |_| {});
    super::start::show(ui.ctx(), state);
    super::prop::show(ui.ctx(), state);
    super::close::show(ui.ctx(), state);
    super::checklist::editor(ui.ctx(), state);
    super::review::show(ui.ctx(), state);
    super::milestone::show(ui.ctx(), state);
}

#[test]
#[ignore = "writes pictures"]
fn gallery_of_the_backtest() {
    let _restore = theme::RestoreDefaultTheme;
    // (name, light, tab, checklist sheet, editor, review)
    let pictures = [
        // name, light, tab, checklist sheet, editor, review
        ("backtest-summary-dark", false, 0, false, false, false),
        ("backtest-summary-light", true, 0, false, false, false),
        ("backtest-summary-english-light", true, 0, false, false, false),
        ("backtest-unfolded-light", true, 0, false, false, false),
        ("backtest-trades-dark", false, 1, false, false, false),
        ("backtest-trades-light", true, 1, false, false, false),
        ("backtest-calendar-dark", false, 2, false, false, false),
        ("backtest-calendar-light", true, 2, false, false, false),
        ("backtest-narrow-unfolded-light", true, 0, false, false, false),
        ("backtest-narrow-trades-light", true, 1, false, false, false),
        ("backtest-close-dark", false, 0, true, false, false),
        ("backtest-close-light", true, 0, true, false, false),
        ("backtest-aside-light", true, 0, true, false, false),
        ("backtest-editor-dark", false, 0, false, true, false),
        ("backtest-review-light", true, 0, false, false, true),
    ];
    for (name, light, tab, sheet, editor, review) in pictures {
        let size = Vec2::new(if name.contains("narrow") { 960.0 } else { 1500.0 }, 980.0);
        let mut screen = Screen::new(size);
        screen.ctx.set_theme(if light {
            egui::ThemePreference::Light
        } else {
            egui::ThemePreference::Dark
        });
        let mut state = BacktestState::with_journal(sample_journal());
        state.dashboard.show_tab(tab, !name.contains("summary") && !name.contains("calendar"));
        if sheet {
            state.closing.push_back(3);
            state.journal.trades[2].screenshot = Some("3.png".into());
            if name.contains("aside") {
                state.put_close_aside();
            }
        }
        if name.contains("english") {
            state.speak(crate::backtest::language::Language::English);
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
            last = Some(screen.run(vec![], |ui| window(ui, &mut state, !editor && !review && !sheet)));
        }
        let output = last.unwrap();
        let button = Screen::rect_of(&output, "Save");
        screen.save(name, output);
        if sheet && !name.contains("aside") {
            let button = button.expect("the checklist sheet is drawn");
            assert!(button.left() >= 0.0 && button.right() <= size.x, "button at {button:?}");
        }
    }
}

/// The panel that goes through a backtest's trades: ticked again, it says what changed.
#[test]
fn the_panel_ticks_the_checklist_of_a_past_trade_again() {
    use crate::ui::render_tests::Clicker;
    let mut state = BacktestState::with_journal(sample_journal());
    let points: Vec<String> = state.journal.strategy.items.iter().map(|item| item.title.clone()).collect();
    state.journal.trades[1].checked = points.clone();
    state.journal.trades[1].checklist = Some(ChecklistMark { done: 5, of: 5 });
    let trade = state.journal.trades[1].clone();
    let mut asked = None;
    let mut clicks = Clicker::new(Vec2::new(360.0, 520.0));
    macro_rules! draw { () => { &mut |ui: &mut egui::Ui| {
        theme::sync(ui.ctx());
        ui.painter().rect_filled(ui.max_rect(), 0.0, theme::background());
        egui::Area::new(egui::Id::unique("p")).fixed_pos(egui::pos2(8.0, 8.0)).show(ui.ctx(), |ui| {
            crate::ui::kit::menu_frame().inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
                asked = super::revise::panel(ui, &mut state, &trade, (1, 23), false).or(asked);
            });
        });
    } }; }
    for _ in 0..3 {
        clicks.frame(vec![], draw!());
    }
    clicks.click_text(&points[0], draw!());
    clicks.frame(vec![], draw!());
    assert!(clicks.words().iter().any(|word| word.starts_with("Nel backtest 5 di 5, ora 4 di 5.")), "{:?}", clicks.words());
    clicks.click_text("Prossimo", draw!());
    clicks.frame(vec![], draw!());
    assert_eq!(asked, Some(super::revise::Act::Step(2)));
    assert_eq!(state.journal.trades[1].checklist, Some(ChecklistMark { done: 4, of: 5 }));
}

/// The summary over a real journal and a copy of the real candles (`OMBRA_JOURNAL`, `OMBRA_CANDLES`).
#[test]
#[ignore = "reads a real journal"]
fn gallery_of_a_real_journal() {
    let _restore = theme::RestoreDefaultTheme;
    let file = std::env::var_os("OMBRA_JOURNAL").expect("a journal");
    let bytes = std::fs::read(file).unwrap();
    for (name, light, width) in [
        ("real-summary-dark", false, 1500.0),
        ("real-summary-light", true, 1500.0),
        ("real-summary-narrow", true, 960.0),
    ] {
        let mut screen = Screen::new(Vec2::new(420.0, 520.0));
        screen.ctx.set_theme(if light { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
        let journal: Journal = serde_json::from_slice(&bytes).unwrap();
        let mut state = BacktestState::with_journal(journal);
        let trade = state.journal.trades[1].clone();
        let title = state.journal.strategy.items[0].title.clone();
        state.tick_again(trade.uid, &title);
        let mut last = None;
        for _ in 0..3 {
            last = Some(screen.run(vec![], |ui| {
                theme::sync(ui.ctx());
                ui.painter().rect_filled(ui.max_rect(), 0.0, theme::background());
                egui::Area::new(egui::Id::unique("p")).fixed_pos(egui::pos2(20.0, 20.0)).show(ui.ctx(), |ui| {
                    crate::ui::kit::menu_frame().inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
                        super::revise::panel(ui, &mut state, &trade, (1, 23), false);
                    });
                });
            }));
        }
        screen.save(&name.replace("summary", "panel"), last.unwrap());
        let mut screen = Screen::new(Vec2::new(width, 1250.0));
        screen.ctx.set_theme(if light { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
        let journal: Journal = serde_json::from_slice(&bytes).unwrap();
        let mut state = BacktestState::with_journal(journal);
        state.dashboard.show_tab(0, false);
        let mut last = None;
        for _ in 0..6 {
            last = Some(screen.run(vec![], |ui| window(ui, &mut state, true)));
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        screen.save(name, last.unwrap());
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
        state.choosing = None;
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

/// The page by mouse, in a narrow window: its header fits, a tab turns, a trade unfolds, asks for its
/// chart, and Esc goes back.
#[test]
fn the_statistics_page_is_read_by_clicking() {
    use crate::ui::render_tests::Clicker;
    let mut clicks = Clicker::new(Vec2::new(960.0, 1700.0));
    let mut state = BacktestState::with_journal(sample_journal());
    state.dashboard.open = true;
    macro_rules! draw { () => { &mut |ui: &mut egui::Ui| window(ui, &mut state, true) }; }
    for _ in 0..3 {
        clicks.frame(vec![], draw!());
    }
    let back = clicks.rects_of("Back to the chart")[0];
    assert!(back.right() <= 960.0, "{back:?}");
    let tabs = clicks.rects_of("Calendar")[0];
    let filters = clicks.rects_of("All backtests")[0];
    assert!(tabs.right() < filters.left(), "the tabs run under the filters");
    assert!(clicks.words().iter().any(|word| word == "Result of 50 trades"));

    // The coach changes language where it speaks.
    assert!(clicks.words().iter().any(|word| word == "Come gestire i tuoi trade"));
    clicks.click_text("English", draw!());
    clicks.frame(vec![], draw!());
    assert!(clicks.words().iter().any(|word| word == "How to manage your trades"));
    assert!(clicks.words().iter().any(|word| word == "The most important advice"));
    assert!(!clicks.words().iter().any(|word| word.contains("trade sul grafico") || word == "Altri consigli"), "{:?}", clicks.words());

    clicks.click_text("More analysis", draw!());
    clicks.frame(vec![], draw!());
    assert!(clicks.words().iter().any(|word| word == "Average duration"));
    clicks.click_text("Trades", draw!());
    clicks.frame(vec![], draw!());
    let first = clicks.rects_of("EURUSD")[0].center();
    clicks.click_at(first, draw!());
    clicks.frame(vec![], draw!());
    clicks.click_text("Show on chart", draw!());
    let (list, at) = state.dashboard.go_through.take().expect("the way to its chart");
    assert_eq!(list.len(), 50);
    assert!(list.is_sorted_by_key(|trade| trade.entry_ms));
    let trade = &list[at];
    assert_eq!(trade.symbol, "EURUSD_PRO");

    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    clicks.frame(vec![escape], draw!());
    assert!(!state.dashboard.open);
}

/// A journal with a room where a friend took thirty of the trades, and I none.
fn with_friend() -> BacktestState {
    use crate::backtest::journal::{Book, Room};
    use crate::service::shared_balance::room::{Code, Share};
    let mut journal = sample_journal();
    let trades: Vec<TradeRecord> = journal.trades[5..35].iter().cloned().map(|trade| TradeRecord { one_r: Some(500.0), ..trade }).collect();
    let (start, week) = (trades[0].entry_ms, 7 * 86_400_000);
    journal.rooms.push(Room {
        code: Code::new(50_000.0).text(),
        me: 1,
        seq: 1,
        friends: vec![Share {
            from: 5,
            seq: 1,
            net: 1_000.0,
            trades: 30,
            open: Some(vec![]),
            tested: Some(vec![(start, start + 4 * week), (start + 10 * week, start + 12 * week)]),
            risk: Some(1.0),
        }],
        books: vec![Book { from: 5, trades }],
    });
    BacktestState::with_journal(journal)
}

#[test]
#[ignore = "writes pictures"]
fn gallery_of_a_friends_statistics() {
    let _restore = theme::RestoreDefaultTheme;
    for (name, tab, width, friend) in [
        ("friend-mine-light", 0, 1500.0, false),
        ("friend-summary-light", 0, 1500.0, true),
        ("friend-narrow-light", 0, 960.0, true),
        ("friend-trades-light", 1, 1500.0, true),
        ("friend-calendar-light", 2, 1500.0, true),
    ] {
        let mut screen = Screen::new(Vec2::new(width, 980.0));
        screen.ctx.set_theme(egui::ThemePreference::Light);
        let mut state = with_friend();
        state.dashboard.show_tab(tab, false);
        if friend {
            state.dashboard.friend = Some((state.journal.rooms[0].code.clone(), 5));
        }
        let mut last = None;
        for _ in 0..4 {
            last = Some(screen.run(vec![], |ui| window(ui, &mut state, true)));
        }
        screen.save(name, last.unwrap());
    }
}

/// A click turns the page to the friend's trades, which can be read and not changed, and another back.
#[test]
fn a_friends_statistics_are_read_and_not_changed() {
    use crate::ui::render_tests::Clicker;
    let mut clicks = Clicker::new(Vec2::new(960.0, 1700.0));
    let mut state = with_friend();
    state.dashboard.open = true;
    macro_rules! draw { () => { &mut |ui: &mut egui::Ui| window(ui, &mut state, true) }; }
    macro_rules! says { ($word:expr) => { clicks.words().iter().any(|word| word.contains($word)) }; }
    for _ in 0..3 {
        clicks.frame(vec![], draw!());
    }
    assert!(says!("Result of 50 trades") && says!("6.7 weeks") && says!("Trades per week"));
    clicks.click_text("Friend", draw!());
    clicks.frame(vec![], draw!());
    assert!(says!("Result of 30 trades") && says!("6.0 weeks in 2 periods"));
    assert!(clicks.words().iter().any(|word| word == "5.0"), "30 trades in 6 weeks");
    assert!(!says!("All backtests"));
    clicks.click_text("Trades", draw!());
    clicks.frame(vec![], draw!());
    let first = clicks.rects_of("GOLD")[0].center();
    clicks.click_at(first, draw!());
    clicks.frame(vec![], draw!());
    assert!(says!("Show on chart") && !says!("Remove from backtest"));
    clicks.click_text("My trades", draw!());
    clicks.frame(vec![], draw!());
    assert!(says!("All backtests") && state.dashboard.friend.is_none());

    // One whose app is older has told no trades.
    state.journal.rooms[0].books.clear();
    clicks.click_text("Friend", draw!());
    clicks.frame(vec![], draw!());
    assert!(says!("are not here yet"));
}

/// The account's sheet, a challenge's rules and bar, and the screens of its milestones.
#[test]
#[ignore = "writes pictures"]
fn gallery_of_the_accounts() {
    use crate::backtest::prop::{Failure, Passed, Phase, Rule};
    use crate::backtest::{Choice, Milestone};
    use crate::service::shared_balance::room::Code;
    let _restore = theme::RestoreDefaultTheme;
    let day = 86_400_000i64;
    // A challenge on its way: 6.1% made in two days, 0.9% lost today.
    let challenge = || {
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("EURUSD_PRO", 1_736_787_600_000)));
        state.choose(Choice::NewChallenge(100_000.0));
        let run = state.run_id().unwrap();
        for (index, r) in [3.0, 3.1, -0.9].into_iter().enumerate() {
            let mut trade = sample_journal().trades[index].clone();
            trade.uid += 1_000_000;
            trade.run_id = run;
            trade.r = r;
            trade.one_r = Some(1_000.0);
            trade.entry_ms = 1_736_787_600_000 + index as i64 * day;
            trade.exit_ms = trade.entry_ms + 60_000;
            state.journal.trades.push(trade);
        }
        state.observe(Vec::new(), 1_736_787_600_000 + 3 * day, &[], |_| None);
        state
    };
    let passed = |phase: Phase| Milestone::Passed {
        name: "Goat 100K".into(),
        size: 100_000.0,
        passed: Passed {
            phase,
            balance: 110_240.0,
            trades: 14,
            wins: 9,
            days: 9,
            curve: vec![100_000.0, 101_000.0, 100_200.0, 103_000.0, 102_000.0, 105_100.0, 104_000.0, 107_500.0, 106_600.0, 110_240.0],
        },
    };
    let failed = Milestone::Failed {
        name: "Goat 100K".into(),
        size: 100_000.0,
        phase: Phase::Two,
        failure: Failure { rule: Rule::DailyLoss, at_ms: 0, equity: 94_860.0, floor: 95_000.0 },
    };
    let funded = Milestone::Funded { name: "Goat 100K".into(), size: 100_000.0 };
    for (name, light, seconds) in [
        ("start-alone-dark", false, 0.0),
        ("start-alone-light", true, 0.0),
        ("start-going-dark", false, 0.0),
        ("start-friend-dark", false, 0.0),
        ("start-friend-light", true, 0.0),
        ("prop-rules-dark", false, 0.0),
        ("prop-bar-dark", false, 0.0),
        ("prop-bar-light", true, 0.0),
        ("room-bar-dark", false, 0.0),
        ("room-bar-in-light", true, 0.0),
        ("room-bar-in-dark", false, 0.0),
        ("room-bar-out-light", true, 0.0),
        ("milestone-climb-dark", false, 0.8),
        ("milestone-one-dark", false, 3.1),
        ("milestone-two-light", true, 3.1),
        ("milestone-funded-dark", false, 3.1),
        ("milestone-failed-dark", false, 3.1),
    ] {
        // DEGENVIEW_GALLERY_ONLY=start draws those alone, so several can be drawn at once.
        if std::env::var("DEGENVIEW_GALLERY_ONLY").is_ok_and(|only| !name.starts_with(&only)) {
            continue;
        }
        let mut state = challenge();
        match name {
            _ if name.starts_with("start-alone") || name.starts_with("start-friend") => {
                state = BacktestState::with_journal(Journal::default());
                state.follow(Some(("EURUSD_PRO", 1_736_787_600_000)));
                let start = state.choosing.as_mut().unwrap();
                if name.contains("friend") { start.show_friend() } else { start.light_challenge() }
            }
            "start-going-dark" => state.choosing = Some(super::start::StartState::of(&state)),
            "prop-rules-dark" => state.showing_rules = true,
            "room-bar-dark" => state.choose(Choice::Room(Code::new(10_000.0))),
            _ if name.starts_with("room-bar") => {
                use crate::service::notify::Notify;
                use crate::service::shared_balance::room::{Open, Share};
                state.choose(Choice::Room(Code::new(50_000.0)));
                state.meet(|| Notify::new(|| {}));
                let long = name.ends_with("light");
                let trade = Open {
                    symbol: "GOLD_PRO".into(),
                    long,
                    entry: 3_636.24,
                    risk: 500.0,
                    r: if long { 0.85 } else { -0.4 },
                    worth: if long { 425.0 } else { -200.0 },
                };
                let open = if name.contains("-in-") { vec![trade] } else { vec![] };
                state.link.as_ref().unwrap().hear(&Share { from: 5, seq: 1, open: Some(open), ..Share::default() });
                state.meet(|| Notify::new(|| {}));
            }
            "milestone-climb-dark" | "milestone-one-dark" => state.milestones.push_back(passed(Phase::One)),
            "milestone-two-light" => state.milestones.push_back(passed(Phase::Two)),
            "milestone-funded-dark" => state.milestones.push_back(funded.clone()),
            "milestone-failed-dark" => state.milestones.push_back(failed.clone()),
            _ => {}
        }
        state.review = None;
        let bar = name.contains("bar");
        let mut screen = Screen::new(Vec2::new(1440.0, if bar { 160.0 } else { 860.0 }));
        screen.ctx.set_theme(if light { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
        let mut last = None;
        state.milestone_since = Some(-seconds);
        for _ in 0..4 {
            last = Some(screen.run(vec![], |ui| window(ui, &mut state, false)));
        }
        screen.save(name, last.unwrap());
    }
}

/// The account's sheet by mouse and keyboard: a balance typed, a challenge, a friend's code, and the
/// screen of a challenge lost.
#[test]
fn an_account_is_chosen_by_clicking_and_typing() {
    use crate::backtest::Milestone;
    use crate::backtest::journal::RunAccount;
    use crate::backtest::prop::{Failure, Phase, Rule};
    use crate::service::shared_balance::room::Code;
    use crate::ui::render_tests::Clicker;
    let mut clicks = Clicker::new(Vec2::new(1440.0, 900.0));
    let mut state = BacktestState::with_journal(Journal::default());
    let typed = |text: &str| vec![egui::Event::Text(text.to_owned())];
    let settle = |clicks: &mut Clicker, state: &mut BacktestState| {
        for _ in 0..3 {
            clicks.frame(vec![], &mut |ui| window(ui, state, false));
        }
    };

    state.follow(Some(("EURUSD_PRO", 60)));
    settle(&mut clicks, &mut state);
    clicks.click_text("Other balance", &mut |ui| window(ui, &mut state, false));
    clicks.frame(typed("100"), &mut |ui| window(ui, &mut state, false));
    settle(&mut clicks, &mut state);
    clicks.click_text("Start", &mut |ui| window(ui, &mut state, false));
    assert_eq!(state.run_account(), Some(&RunAccount::Broker { start: 100.0 }));
    assert!(state.choosing.is_none());

    state.follow(Some(("EURUSD_PRO", 120)));
    settle(&mut clicks, &mut state);
    clicks.click_text("Goat Funded", &mut |ui| window(ui, &mut state, false));
    settle(&mut clicks, &mut state);
    clicks.click_text("Rules", &mut |ui| window(ui, &mut state, false));
    settle(&mut clicks, &mut state);
    let tile = clicks.rects_of("$25,000")[0].center();
    clicks.click_at(tile, &mut |ui| window(ui, &mut state, false));
    settle(&mut clicks, &mut state);
    assert!(clicks.words().iter().any(|word| word == "Profit target"), "its rules show");
    clicks.click_text("Start", &mut |ui| window(ui, &mut state, false));
    assert_eq!(state.account_name(), "Goat 25K");

    state.follow(Some(("EURUSD_PRO", 180)));
    settle(&mut clicks, &mut state);
    clicks.click_text("With a friend", &mut |ui| window(ui, &mut state, false));
    settle(&mut clicks, &mut state);
    clicks.click_text("K7P4-9QXM-2LTC-10000", &mut |ui| window(ui, &mut state, false));
    let code = Code::new(5_000.0).text();
    clicks.frame(typed(&code), &mut |ui| window(ui, &mut state, false));
    settle(&mut clicks, &mut state);
    clicks.click_text("Start", &mut |ui| window(ui, &mut state, false));
    assert_eq!(state.run_account(), Some(&RunAccount::Shared { room: code }));
    assert_eq!(state.account().balance, 5_000.0);

    state.milestones.push_back(Milestone::Failed {
        name: "Goat 10K".into(),
        size: 10_000.0,
        phase: Phase::One,
        failure: Failure { rule: Rule::MaxLoss, at_ms: 0, equity: 9_000.0, floor: 9_000.0 },
    });
    settle(&mut clicks, &mut state);
    clicks.click_text("Start over", &mut |ui| window(ui, &mut state, false));
    assert_eq!((state.account_name().as_str(), state.account().balance), ("Goat 10K", 10_000.0));
    assert!(state.milestones.is_empty());
}
