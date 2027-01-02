use super::*;
use crate::backtest::journal::PartialRecord;
use crate::backtest::trade::StopMove;
use crate::service::shared_balance::book::tests::trade as sample;

/// A long from 100 with the stop at 99 and the target at 104, over candles through `closes`.
fn case(uid: u64, kind: ExitKind, r: f64, exit_ms: i64, closes: &[f64]) -> (TradeRecord, Walk) {
    let mut trade = sample(uid, r);
    trade.entry_ms = 0;
    trade.exit_ms = exit_ms;
    trade.target = 104.0;
    trade.planned_rr = 4.0;
    trade.exit = 100.0 + r;
    trade.kind = kind;
    let mut open = 100.0;
    let candles: Vec<(i64, [f64; 4])> = closes
        .iter()
        .enumerate()
        .map(|(index, close)| {
            let from = std::mem::replace(&mut open, *close);
            (index as i64 * 10, [from, from.max(*close), from.min(*close), *close])
        })
        .collect();
    let peak = candles.iter().filter(|one| one.0 <= exit_ms).map(|one| one.1[1] - 100.0).fold(0.0, f64::max);
    trade.mfe_r = peak;
    let walk = Walk::read(&trade, |from, _| if from == 0 { candles.clone() } else { Vec::new() }).unwrap();
    assert!(agrees(&trade, &walk));
    (trade, walk)
}

/// Goes +0.6R, back under the entry, then to target.
const SHAKEN: [f64; 5] = [100.2, 100.6, 99.8, 102.0, 104.0];

fn advice(cases: &[(TradeRecord, Walk)]) -> Report {
    let refs: Vec<(&TradeRecord, &Walk)> = cases.iter().map(|(trade, walk)| (trade, walk)).collect();
    advise(&refs, 0, Language::Italian)
}

#[test]
fn break_even_too_early_is_told_where_to_go() {
    let mut cases = Vec::new();
    for uid in 0..30 {
        let mut one = case(uid, ExitKind::BreakEven, 0.0, 20, &SHAKEN);
        one.0.stop_moves = vec![StopMove { at_ms: 20, stop_r: 0.0, price_r: 0.5 }];
        cases.push(one);
    }
    // These reach +1.2R and come all the way back: a later break-even still saves them.
    for uid in 30..50 {
        cases.push(case(uid, ExitKind::Stop, -1.0, 30, &[100.5, 101.2, 100.1, 99.0]));
    }
    let report = advice(&cases);
    let first = &report.advice[0];
    assert_eq!((first.order.as_str(), first.certainty), ("Metti break-even a +1R", Certainty::Firm));
    assert!(first.why.contains("Sei uscito a break-even 30 volte. Trade andati poi a target: 30, con 4.0R persi in media su ognuno"), "{}", first.why);
    assert!(first.why.contains("Di solito lo metti a circa +0.5R"), "{}", first.why);
    assert!(first.why.contains("con 20 volte a break-even invece di 30"), "{}", first.why);

    // The same advice in English, with none of the Italian left.
    let refs: Vec<(&TradeRecord, &Walk)> = cases.iter().map(|(trade, walk)| (trade, walk)).collect();
    let english = advise(&refs, 0, Language::English);
    let said = &english.advice[0];
    assert_eq!((said.order.as_str(), said.certainty), ("Move to break-even at +1R", Certainty::Firm));
    assert!(said.why.starts_with("You went out at break-even 30 times. Trades that then reached the target: 30, with 4.0R lost"), "{}", said.why);
    assert!(said.why.contains("going out at break-even 20 times instead of 30"), "{}", said.why);
    assert_eq!(english.advice.iter().map(|one| one.topic).collect::<Vec<_>>(), ["Break-even", "Partials", "Exit"]);
}

#[test]
fn a_few_trades_never_make_a_rule() {
    let cases: Vec<_> = (0..4).map(|uid| case(uid, ExitKind::BreakEven, 0.0, 20, &SHAKEN)).collect();
    for one in advice(&cases).advice {
        assert_eq!((one.order.as_str(), one.certainty), ("Troppo presto per dirlo", Certainty::Early));
    }
}

#[test]
fn one_lucky_trade_is_not_a_trend() {
    let mut cases = vec![case(0, ExitKind::BreakEven, 0.0, 20, &SHAKEN)];
    // Break-even saved each of these from the stop.
    for uid in 1..3 {
        cases.push(case(uid, ExitKind::BreakEven, 0.0, 20, &[100.2, 100.6, 99.8, 99.0]));
    }
    for uid in 3..40 {
        cases.push(case(uid, ExitKind::Stop, -1.0, 0, &[99.0]));
    }
    assert_eq!(advice(&cases).advice[0].certainty, Certainty::Early);
}

#[test]
fn a_break_even_that_saves_is_kept() {
    let cases: Vec<_> =
        (0..30).map(|uid| case(uid, ExitKind::BreakEven, 0.0, 20, &[100.2, 100.4, 99.8, 99.0])).collect();
    let first = &advice(&cases).advice[0];
    assert_eq!(first.order, "Tieni il break-even come lo usi");
    assert!(first.why.contains("in tutto il break-even ti ha salvato 30.0R"), "{}", first.why);
}

#[test]
fn partials_that_cost_are_told_so() {
    let cases: Vec<_> = (0..40)
        .map(|uid| {
            let mut one = case(uid, ExitKind::Target, 4.0, 40, &[100.5, 101.0, 102.0, 104.0]);
            one.0.partials = vec![PartialRecord { at_ms: 15, price: 101.0, fraction: 0.5, r: 1.0 }];
            // Not every trade alike, or there is no spread to judge by.
            one.0.r = 2.5 + f64::from(uid as u32 % 2) * 0.1;
            one
        })
        .collect();
    let second = &advice(&cases).advice[1];
    assert_eq!((second.order.as_str(), second.certainty), ("Non prendere parziali", Certainty::Firm));
}

#[test]
fn closing_by_hand_is_weighed_against_letting_it_run() {
    let cases: Vec<_> = (0..20)
        .map(|uid| case(uid, ExitKind::Manual, 1.0, 20, &[100.5, 101.0, 102.0, 104.0]))
        .collect();
    let third = &advice(&cases).advice[2];
    assert_eq!(third.order, "Prova a non chiudere a mano");
    assert!(third.why.contains("chiuso a mano 20 volte: ti è costato 60.0R"), "{}", third.why);
}

/// The real journal on a copy of the real candles:
/// `OMBRA_JOURNAL=… OMBRA_CANDLES=… cargo test --lib manage::tests::the_real -- --ignored --nocapture`
#[test]
#[ignore = "reads a real journal"]
fn the_real_journal() {
    let file = std::env::var_os("OMBRA_JOURNAL").expect("a journal");
    let journal: crate::backtest::journal::Journal = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let trades: Vec<&TradeRecord> = journal.trades.iter().collect();
    let mut coach = Coach::default();
    let report = loop {
        if let Some(report) = coach.get(&trades, None, Language::Italian, || {}) {
            break report.clone();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    println!("{report:#?}");
}
