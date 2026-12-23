//! Custom build: how a backtest trade plays out on the replayed bars, the way the position alerts
//! (ENTRY, then SL or TP) judge it live, plus break-even.
//!
//! A trade is a long or short position drawn during a replay. Only bars the replay reveals after
//! the drawing appeared are read: what was already on screen when it was drawn cannot fill it.
//! The levels are the drawing's as they stood when each bar was revealed, so a stop moved by hand
//! counts from then on, as an alert moved with its position does. Part of a trade can be closed
//! before the rest (a partial), by hand or at a set R; its result is then the share-weighted sum.
//! Pure: no egui, no workspace.

use crate::model::forecast::position::Side;
use degenview_market_core::Kline;

/// The prices of a position at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub entry: f64,
    pub stop: f64,
    pub target: f64,
}

impl Levels {
    pub fn same_as(&self, other: &Levels) -> bool {
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(1.0);
        close(self.entry, other.entry)
            && close(self.stop, other.stop)
            && close(self.target, other.target)
    }

    /// Reward over risk as drawn: 2.0 for a target twice as far as the stop.
    pub fn planned_rr(&self) -> Option<f64> {
        let risk = (self.entry - self.stop).abs();
        (risk > 0.0).then(|| (self.target - self.entry).abs() / risk)
    }
}

/// How the trade left the market.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum ExitKind {
    Target,
    Stop,
    /// The stop, moved to the entry (by hand or automatically), was reached.
    BreakEven,
    /// The stop, moved past the entry into profit, was reached.
    ProfitStop,
    /// Closed by hand at the price of the moment.
    Manual,
}

impl ExitKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Target => "TP",
            Self::Stop => "SL",
            Self::BreakEven => "BE",
            Self::ProfitStop => "SL in profitto",
            Self::Manual => "Chiuso",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// The entry has not traded since the drawing appeared.
    Waiting,
    /// In the market.
    Open,
    Closed { kind: ExitKind, at_ms: i64, price: f64 },
    /// The stop is at (or beyond) the entry on the wrong side: there is no risk to measure.
    Invalid,
}

/// Part of a trade closed before the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartialFill {
    pub at_ms: i64,
    pub price: f64,
    /// The share of the whole position, 0..1.
    pub fraction: f64,
    /// Taken by the automatic rule, not by hand.
    pub automatic: bool,
}

/// What the trade did up to the replay's position.
#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    pub status: Status,
    pub fill_ms: Option<i64>,
    /// When the bar it filled on was over: the entry is known to that bar and no closer.
    pub fill_end_ms: i64,
    pub fill_price: f64,
    /// The stop when the entry filled: one R is the distance to it.
    pub initial_stop: f64,
    pub target: f64,
    /// The stop has been moved to the entry (automatically or by hand).
    pub at_break_even: bool,
    /// The furthest the price went for and against the trade while it was open, in R.
    pub mfe_r: f64,
    pub mae_r: f64,
    /// The newest close read: what an open trade is worth now.
    pub last_close: f64,
    /// The parts closed before the rest, oldest first.
    pub partials: Vec<PartialFill>,
    /// One R in price: entry to stop as drawn when it filled. A gap that fills it elsewhere does
    /// not change it, since the size was chosen on the levels drawn.
    risk: f64,
    /// The stop is held at the entry from the next bar on.
    be_armed: bool,
}

impl Evaluation {
    /// A trade drawn at `levels` that no bar has been played on yet.
    pub fn waiting(levels: Levels) -> Self {
        Self {
            status: Status::Waiting,
            fill_ms: None,
            fill_end_ms: 0,
            fill_price: levels.entry,
            initial_stop: levels.stop,
            target: levels.target,
            at_break_even: false,
            mfe_r: 0.0,
            mae_r: 0.0,
            last_close: levels.entry,
            partials: Vec::new(),
            risk: (levels.entry - levels.stop).abs(),
            be_armed: false,
        }
    }

    pub fn risk(&self) -> f64 {
        self.risk
    }

    /// Open, and worth more than its entry at the last close: the stop can go to the entry
    /// without the price being past it already.
    pub fn can_break_even(&self, side: Side) -> bool {
        self.status == Status::Open
            && !self.at_break_even
            && (self.last_close - self.fill_price) * side.sign() > 0.0
    }

    /// The share of the position still open (or closed at the final exit).
    pub fn remaining(&self) -> f64 {
        (1.0 - self.partials.iter().map(|fill| fill.fraction).sum::<f64>()).max(0.0)
    }

    /// The result in R of the whole position: the partials at their prices and the rest at the
    /// exit when closed, at the last close while open.
    pub fn r(&self, side: Side) -> Option<f64> {
        self.weighted(side, self.risk())
    }

    /// The part of [`Self::r`] the partials have already brought in.
    pub fn taken_r(&self, side: Side) -> f64 {
        if self.risk <= 0.0 {
            return 0.0;
        }
        self.partials
            .iter()
            .map(|fill| fill.fraction * (fill.price - self.fill_price) * side.sign() / self.risk)
            .sum()
    }

    /// The result in price units per unit of position, partials weighted: pips once divided by
    /// the pip size.
    pub fn move_in_price(&self, side: Side) -> Option<f64> {
        self.weighted(side, 1.0)
    }

    fn weighted(&self, side: Side, unit: f64) -> Option<f64> {
        if self.risk() <= 0.0 || unit <= 0.0 {
            return None;
        }
        let exit = match self.status {
            Status::Closed { price, .. } => price,
            Status::Open => self.last_close,
            _ => return None,
        };
        let sign = side.sign();
        let of = |price: f64| (price - self.fill_price) * sign / unit;
        let taken: f64 = self.partials.iter().map(|fill| fill.fraction * of(fill.price)).sum();
        Some(taken + self.remaining() * of(exit))
    }
}

/// The rules the backtest plays every trade by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rules {
    /// Move the stop to the entry once the price has gone this many R in favour.
    pub break_even_r: Option<f64>,
    /// Close part of the trade once the price has gone this many R in favour.
    pub partial: Option<AutoPartial>,
}

impl Rules {
    #[cfg(test)]
    pub fn break_even(break_even_r: Option<f64>) -> Self {
        Self {
            break_even_r,
            partial: None,
        }
    }
}

/// Close `fraction` of the trade with a limit `at_r` R from the entry.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct AutoPartial {
    pub at_r: f64,
    pub fraction: f64,
}

/// What the person did to the trade by hand up to the replay's moment, with when: a bar opening
/// after that time is the first it counts for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ManualActions {
    /// Stop moved to the entry for bars revealed after this time.
    pub break_even_after: Option<i64>,
    /// Closed at this price, before any bar after this time.
    pub close: Option<(i64, f64)>,
    /// Parts closed by hand: `(time, price, share of the whole position)`, before any bar after
    /// that time.
    pub partials: Vec<(i64, f64, f64)>,
}

/// Where a trade stood when the bars it is played on changed (another timeframe): it goes on from
/// there on the new ones. Played again from the start on them it could lose its entry, which
/// a coarser bar does not show, or be stopped by a move of before.
#[derive(Clone, Debug)]
pub struct Checkpoint {
    /// The replay's moment: only what came after it is still to be played.
    pub moment_ms: i64,
    pub state: Evaluation,
    /// The last bars played before it, oldest first: they tell what of a new bar that began
    /// earlier had happened already.
    pub seen: Vec<Kline>,
}

/// What `bar`, which began before `from_ms`, did after it: the part `seen` does not show. A high
/// or low beyond those seen came later; one that is not beyond them is not known to have come
/// again. `None` when `seen` does not reach back to where the bar opens.
fn rest_of_bar(bar: &Kline, seen: &[Kline], from_ms: i64) -> Option<Kline> {
    if seen.first()?.open_time > bar.open_time {
        return None;
    }
    let start = seen.partition_point(|part| part.open_time < bar.open_time);
    let parts = &seen[start..];
    let last = parts.last()?.close;
    let high = parts.iter().map(|part| part.high).fold(f64::MIN, f64::max);
    let low = parts.iter().map(|part| part.low).fold(f64::MAX, f64::min);
    let (top, bottom) = (last.max(bar.close), last.min(bar.close));
    Some(Kline {
        open_time: from_ms,
        open: last,
        high: if bar.high > high { bar.high } else { top },
        low: if bar.low < low { bar.low } else { bottom },
        ..*bar
    })
}

/// [`play`] from the first of `changes`: the whole trade on one set of bars.
#[cfg(test)]
pub fn evaluate(
    side: Side,
    changes: &[(i64, Levels)],
    bars: &[Kline],
    cut_ms: i64,
    rules: &Rules,
    manual: &ManualActions,
) -> Evaluation {
    let (since, levels) = changes[0];
    let from = Checkpoint {
        moment_ms: since + 1,
        state: Evaluation::waiting(levels),
        seen: Vec::new(),
    };
    play(&from, side, changes, bars, cut_ms, rules, manual)
}

/// Plays the trade on from `from` over `bars` (the chart's, oldest first). `changes` are the levels
/// by the time they took effect: `(t, levels)` holds for bars opening after `t`; the first is when
/// the drawing appeared. Bars opening after `cut_ms` are the replay's future and are not read. The `rules`'
/// break-even moves the stop to the entry once the price has gone that many R in favour (from the
/// next bar); their partial closes a share with a limit at its R, after the stop and before the
/// target on a bar that reaches them all.
///
/// A bar does not say in what order it made its high and low, so the cautious reading is taken,
/// as the position drawing does: a bar that reaches both stop and target is the stop, and the
/// target on the bar that filled the entry counts only when the bar shows it traded after it.
/// A bar that opens beyond the entry, which the bar before had not reached, fills it at the open,
/// as a limit or stop order would.
pub fn play(
    from: &Checkpoint,
    side: Side,
    changes: &[(i64, Levels)],
    bars: &[Kline],
    cut_ms: i64,
    rules: &Rules,
    manual: &ManualActions,
) -> Evaluation {
    let break_even_r = rules.break_even_r;
    let mut evaluation = from.state.clone();
    let Some(&(_, first)) = changes.first() else {
        return evaluation;
    };
    if !matches!(evaluation.status, Status::Waiting | Status::Open) {
        return evaluation;
    }
    let levels_at = |open_time: i64| {
        changes
            .iter()
            .rev()
            .find(|(after, _)| *after < open_time)
            .map_or(first, |(_, levels)| *levels)
    };
    let sign = side.sign();
    let start = bars.partition_point(|bar| bar.open_time < from.moment_ms);
    let end = bars.partition_point(|bar| bar.open_time <= cut_ms);
    let previous = start.min(end).checked_sub(1).map(|index| &bars[index]);
    // The bar the trade was carried into: the part of it still to be played.
    let rest = previous
        .filter(|bar| bar.close_time >= from.moment_ms)
        .and_then(|bar| rest_of_bar(bar, &from.seen, from.moment_ms));
    let mut before = rest.as_ref().map(|bar| bar.open).or(previous.map(|bar| bar.close));
    // Those taken before the checkpoint are in its state already.
    let taken = evaluation.partials.iter().filter(|fill| !fill.automatic).count();
    let mut manual_partials = manual.partials.iter().skip(taken).peekable();
    for bar in rest.iter().chain(bars.get(start..end).unwrap_or(&[])) {
        let before = before.replace(bar.close);
        if evaluation.status == Status::Open {
            take_manual_partials(&mut evaluation, &mut manual_partials, bar.open_time);
        }
        if let Some((closed_at, price)) = manual.close
            && closed_at < bar.open_time
            && evaluation.status == Status::Open
        {
            evaluation.status = Status::Closed {
                kind: ExitKind::Manual,
                at_ms: closed_at.saturating_add(1),
                price,
            };
            return evaluation;
        }
        let levels = levels_at(bar.open_time);
        evaluation.target = levels.target;
        // Filled inside this bar: what it did before that is not the trade's.
        let mut filled_here = false;
        if evaluation.status == Status::Waiting {
            let gapped = before.is_some_and(|close| (close - levels.entry) * (bar.open - levels.entry) < 0.0);
            if !gapped && !(bar.low <= levels.entry && levels.entry <= bar.high) {
                continue;
            }
            filled_here = !gapped;
            // The stop must lie against the trade.
            if (levels.entry - levels.stop) * sign <= 0.0 {
                evaluation.status = Status::Invalid;
                return evaluation;
            }
            evaluation.status = Status::Open;
            evaluation.fill_ms = Some(bar.open_time);
            evaluation.fill_end_ms = bar.close_time.saturating_add(1);
            evaluation.fill_price = if gapped { bar.open } else { levels.entry };
            evaluation.initial_stop = levels.stop;
            evaluation.risk = (levels.entry - levels.stop).abs();
        }
        let risk = evaluation.risk;
        if manual
            .break_even_after
            .is_some_and(|after| after < bar.open_time)
        {
            evaluation.be_armed = true;
        }
        let be_armed = evaluation.be_armed;
        let fill = evaluation.fill_price;
        let stop = if be_armed {
            // Never loosen a stop the person already moved past the entry.
            match side {
                Side::Long => levels.stop.max(fill),
                Side::Short => levels.stop.min(fill),
            }
        } else {
            levels.stop
        };
        // A stop dragged onto the entry by hand is break-even too: close enough (a twentieth
        // of the risk) counts, since a drag rarely lands on the exact price.
        let at_entry = risk > 0.0 && (stop - fill).abs() <= risk * BREAK_EVEN_SNAP;
        let stop = if at_entry { fill } else { stop };
        evaluation.at_break_even = be_armed || at_entry;
        let (worst, best) = match side {
            Side::Long => (bar.low, bar.high),
            Side::Short => (bar.high, bar.low),
        };
        let stopped = (worst - stop) * sign <= 0.0;
        let targeted = (best - levels.target) * sign >= 0.0;
        if stopped {
            // A gap through the stop fills at the open, as a stop order would.
            let price = if !filled_here && (bar.open - stop) * sign < 0.0 {
                bar.open
            } else {
                stop
            };
            let kind = if at_entry {
                ExitKind::BreakEven
            } else if (price - fill) * sign > 0.0 {
                ExitKind::ProfitStop
            } else {
                ExitKind::Stop
            };
            note_excursion(&mut evaluation, sign, risk, price, price);
            evaluation.status = Status::Closed {
                kind,
                at_ms: bar.open_time,
                price,
            };
            return evaluation;
        }
        // The automatic partial's limit, passed before the target on the way up.
        if let Some(rule) = rules.partial
            && risk > 0.0
            && !evaluation.partials.iter().any(|fill| fill.automatic)
        {
            let level = fill + rule.at_r * risk * sign;
            let reached = (best - level) * sign >= 0.0;
            if reached && (!filled_here || traded_after_entry(bar, fill, level)) {
                let price = if !filled_here && (bar.open - level) * sign > 0.0 {
                    bar.open
                } else {
                    level
                };
                let fraction = rule.fraction.min(evaluation.remaining());
                if fraction > 1e-9 {
                    evaluation.partials.push(PartialFill {
                        at_ms: bar.open_time,
                        price,
                        fraction,
                        automatic: true,
                    });
                }
            }
        }
        if targeted && (!filled_here || traded_after_entry(bar, fill, levels.target)) {
            // A target the price already stands beyond (moved there by hand, or a gap) fills
            // at the open, as a limit order would.
            let price = if !filled_here && (bar.open - levels.target) * sign > 0.0 {
                bar.open
            } else {
                levels.target
            };
            note_excursion(&mut evaluation, sign, risk, price, worst);
            evaluation.status = Status::Closed {
                kind: ExitKind::Target,
                at_ms: bar.open_time,
                price,
            };
            return evaluation;
        }
        note_excursion(&mut evaluation, sign, risk, best, worst);
        evaluation.last_close = bar.close;
        // Break-even arms on this bar's excursion and holds from the next bar.
        if let Some(trigger) = break_even_r
            && !be_armed
            && risk > 0.0
            && (best - fill) * sign >= trigger * risk
        {
            evaluation.be_armed = true;
        }
    }
    if evaluation.status == Status::Open {
        take_manual_partials(&mut evaluation, &mut manual_partials, i64::MAX);
        // The stop is at the entry from the next bar on: said now, the moment it was asked for
        // by hand or the automatic rule armed on the last bar, not only once that bar is played.
        if evaluation.be_armed || manual.break_even_after.is_some() {
            evaluation.at_break_even = true;
        }
    }
    if let Some((closed_at, price)) = manual.close
        && evaluation.status == Status::Open
    {
        evaluation.status = Status::Closed {
            kind: ExitKind::Manual,
            at_ms: closed_at.saturating_add(1),
            price,
        };
    }
    evaluation
}

/// Takes the partials closed by hand before `before` (a bar's open time), at their prices. One
/// that would close more than is left takes what is left.
fn take_manual_partials<'a>(
    evaluation: &mut Evaluation,
    pending: &mut std::iter::Peekable<impl Iterator<Item = &'a (i64, f64, f64)>>,
    before: i64,
) {
    while let Some(&&(at_ms, price, fraction)) = pending.peek() {
        if at_ms >= before {
            break;
        }
        pending.next();
        if evaluation.fill_ms.is_some_and(|filled| at_ms < filled) {
            continue;
        }
        let fraction = fraction.min(evaluation.remaining());
        if fraction > 1e-9 {
            evaluation.partials.push(PartialFill {
                at_ms,
                price,
                fraction,
                automatic: false,
            });
        }
    }
}

fn note_excursion(evaluation: &mut Evaluation, sign: f64, risk: f64, best: f64, worst: f64) {
    if risk <= 0.0 {
        return;
    }
    let fill = evaluation.fill_price;
    evaluation.mfe_r = evaluation.mfe_r.max((best - fill) * sign / risk);
    evaluation.mae_r = evaluation.mae_r.min((worst - fill) * sign / risk);
}

/// How near the entry, as a share of the risk, a stop moved by hand counts as break-even.
const BREAK_EVEN_SNAP: f64 = 0.05;

/// Whether the bar that traded `entry` shows that `level`, which it also reached, traded after it
/// (the same reading as the position drawing's).
fn traded_after_entry(bar: &Kline, entry: f64, level: f64) -> bool {
    (bar.open - entry) * (level - entry) <= 0.0 || (bar.close - level) * (level - entry) >= 0.0
}

/// How many price steps make a pip: forex at 5 or 3 decimals and gold at 2 have 10 a pip (EURUSD
/// 0.0001, USDJPY 0.01, gold 0.10); an index at 1 decimal has 10 a point; else one step is a pip.
pub fn pip_size(tick: f64) -> f64 {
    if !(tick.is_finite() && tick > 0.0) {
        return 1.0;
    }
    let places = (-tick.log10()).round();
    let per_pip = if (1.0..=5.0).contains(&places) && places != 4.0 {
        10.0
    } else {
        1.0
    };
    tick * per_pip
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(i: i64, open: f64, high: f64, low: f64, close: f64) -> Kline {
        Kline {
            open_time: i * 60,
            close_time: i * 60 + 59,
            open,
            high,
            low,
            close,
            volume: 0.0,
        }
    }

    const LONG: Levels = Levels {
        entry: 100.0,
        stop: 95.0,
        target: 110.0,
    };

    fn run(bars: &[Kline], be: Option<f64>, manual: ManualActions) -> Evaluation {
        evaluate(Side::Long, &[(0, LONG)], bars, i64::MAX, &Rules::break_even(be), &manual)
    }

    #[test]
    fn bars_shown_when_the_trade_was_drawn_do_not_count() {
        // Bar 0 was on screen: it touched entry and target, yet the trade starts after it.
        let bars = [bar(0, 99.0, 111.0, 99.0, 105.0), bar(1, 105.0, 106.0, 104.0, 105.0)];
        let evaluation = run(&bars, None, ManualActions::default());
        assert_eq!(evaluation.status, Status::Waiting);
    }

    #[test]
    fn entry_then_target_is_a_win_of_two_r() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 107.0, 100.5, 106.0),
            bar(3, 106.0, 111.0, 105.0, 110.5),
        ];
        let evaluation = run(&bars, None, ManualActions::default());
        assert!(matches!(
            evaluation.status,
            Status::Closed {
                kind: ExitKind::Target,
                at_ms: 180,
                ..
            }
        ));
        assert_eq!(evaluation.fill_ms, Some(60));
        assert_eq!(evaluation.r(Side::Long), Some(2.0));
        assert!(evaluation.mae_r < 0.0);
    }

    #[test]
    fn a_bar_reaching_both_levels_is_the_stop() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.0, 101.0),
            bar(2, 101.0, 112.0, 94.0, 100.0),
        ];
        let evaluation = run(&bars, None, ManualActions::default());
        assert_eq!(evaluation.r(Side::Long), Some(-1.0));
    }

    #[test]
    fn break_even_arms_at_one_r_and_ends_flat() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 105.5, 101.0, 105.0), // +1.1R: break-even arms
            bar(3, 105.0, 105.0, 99.0, 99.5),   // back through the entry
        ];
        let evaluation = run(&bars, Some(1.0), ManualActions::default());
        assert!(matches!(
            evaluation.status,
            Status::Closed {
                kind: ExitKind::BreakEven,
                ..
            }
        ));
        assert_eq!(evaluation.r(Side::Long), Some(0.0));
        // Without it the same bars are still open.
        let evaluation = run(&bars, None, ManualActions::default());
        assert_eq!(evaluation.status, Status::Open);
    }

    /// The Break-even button, or the automatic rule armed on the last bar shown, says "BE" at
    /// once: the stop is at the entry from the next bar, which has not been played yet.
    #[test]
    fn break_even_shows_as_soon_as_it_is_set() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 105.5, 101.0, 105.0),
        ];
        let by_hand = ManualActions {
            break_even_after: Some(120),
            ..ManualActions::default()
        };
        let evaluation =
            evaluate(Side::Long, &[(0, LONG)], &bars, 120, &Rules::default(), &by_hand);
        assert_eq!(evaluation.status, Status::Open);
        assert!(evaluation.at_break_even);
        // Armed by +1.1R on the last bar shown.
        let evaluation = run(&bars, Some(1.0), ManualActions::default());
        assert_eq!(evaluation.status, Status::Open);
        assert!(evaluation.at_break_even);
        let evaluation = run(&bars, None, ManualActions::default());
        assert!(!evaluation.at_break_even);
    }

    #[test]
    fn a_stop_moved_later_counts_only_from_then() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 101.0, 97.0, 98.0), // under 98 before the move: not stopped
            bar(3, 98.0, 99.0, 97.5, 98.5),   // after the move to 98: stopped
        ];
        let moved = Levels { stop: 98.0, ..LONG };
        let evaluation = evaluate(
            Side::Long,
            &[(0, LONG), (120, moved)],
            &bars,
            i64::MAX,
            &Rules::default(),
            &ManualActions::default(),
        );
        assert!(matches!(
            evaluation.status,
            Status::Closed {
                kind: ExitKind::Stop,
                at_ms: 180,
                price: 98.0
            }
        ));
        // R is measured on the stop the trade was filled with.
        assert!((evaluation.r(Side::Long).unwrap() + 0.4).abs() < 1e-9);
    }

    /// Inside the trade the stop is dragged onto the entry (a little off, as a drag lands) and
    /// the price comes back: break-even, 0R. The target moved later counts from then on too.
    #[test]
    fn a_stop_dragged_to_the_entry_is_break_even_and_a_moved_target_is_taken() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 104.0, 100.5, 103.5),
            bar(3, 103.5, 103.5, 99.0, 99.5),
        ];
        let to_entry = Levels { stop: 100.1, ..LONG };
        let evaluation = evaluate(
            Side::Long,
            &[(0, LONG), (120, to_entry)],
            &bars,
            i64::MAX,
            &Rules::default(),
            &ManualActions::default(),
        );
        assert!(matches!(
            evaluation.status,
            Status::Closed {
                kind: ExitKind::BreakEven,
                price: 100.0,
                ..
            }
        ));
        assert_eq!(evaluation.r(Side::Long), Some(0.0));
        assert!(evaluation.at_break_even);

        // Target brought down to 103 after bar 2 closed at 103.5: taken at the open of bar 3.
        let nearer = Levels { target: 103.0, ..LONG };
        let evaluation = evaluate(
            Side::Long,
            &[(0, LONG), (120, nearer)],
            &bars,
            i64::MAX,
            &Rules::default(),
            &ManualActions::default(),
        );
        assert!(matches!(
            evaluation.status,
            Status::Closed {
                kind: ExitKind::Target,
                price: 103.5,
                at_ms: 180
            }
        ));

        // Stop trailed into profit at 102: hit on bar 3, a winning stop.
        let trailed = Levels { stop: 102.0, ..LONG };
        let evaluation = evaluate(
            Side::Long,
            &[(0, LONG), (120, trailed)],
            &bars,
            i64::MAX,
            &Rules::default(),
            &ManualActions::default(),
        );
        assert!(matches!(
            evaluation.status,
            Status::Closed {
                kind: ExitKind::ProfitStop,
                price: 102.0,
                ..
            }
        ));
        assert!((evaluation.r(Side::Long).unwrap() - 0.4).abs() < 1e-9);
    }

    #[test]
    fn the_replay_cut_hides_the_future_and_a_step_back_reopens_the_trade() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 111.0, 100.5, 110.0),
        ];
        let at = |cut| evaluate(Side::Long, &[(0, LONG)], &bars, cut, &Rules::default(), &ManualActions::default());
        assert_eq!(at(0).status, Status::Waiting);
        assert_eq!(at(60).status, Status::Open);
        assert!(matches!(at(120).status, Status::Closed { .. }));
    }

    #[test]
    fn short_trades_and_manual_close() {
        let short = Levels {
            entry: 100.0,
            stop: 104.0,
            target: 92.0,
        };
        let bars = [
            bar(0, 98.0, 98.0, 97.0, 97.0),
            bar(1, 97.0, 100.5, 97.0, 99.0),
            bar(2, 99.0, 99.0, 96.0, 96.0),
            bar(3, 96.0, 97.0, 93.0, 94.0),
        ];
        let manual = ManualActions {
            close: Some((120, 96.0)),
            ..ManualActions::default()
        };
        let evaluation =
            evaluate(Side::Short, &[(0, short)], &bars, i64::MAX, &Rules::default(), &manual);
        assert!(matches!(
            evaluation.status,
            Status::Closed {
                kind: ExitKind::Manual,
                ..
            }
        ));
        assert_eq!(evaluation.r(Side::Short), Some(1.0));
    }

    #[test]
    fn a_stop_on_the_wrong_side_is_invalid() {
        let bad = Levels {
            entry: 100.0,
            stop: 101.0,
            target: 110.0,
        };
        let bars = [bar(0, 99.0, 99.0, 99.0, 99.0), bar(1, 99.0, 100.5, 99.0, 100.0)];
        let evaluation = evaluate(Side::Long, &[(0, bad)], &bars, i64::MAX, &Rules::default(), &ManualActions::default());
        assert_eq!(evaluation.status, Status::Invalid);
    }

    /// Half closed at 1R on the way up, the rest at the 2R target: 0.5 × 1 + 0.5 × 2 = 1.5R.
    /// With the stop instead, the half already taken makes it flat: 0.5 × 1 − 0.5 × 1 = 0.
    #[test]
    fn an_automatic_partial_is_taken_on_the_way_and_weighs_the_result() {
        let rules = Rules {
            break_even_r: None,
            partial: Some(AutoPartial {
                at_r: 1.0,
                fraction: 0.5,
            }),
        };
        let to_target = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 106.0, 100.5, 104.0), // 105 is 1R: half closed there
            bar(3, 104.0, 111.0, 103.0, 110.5),
        ];
        let evaluation = evaluate(Side::Long, &[(0, LONG)], &to_target, i64::MAX, &rules, &ManualActions::default());
        assert_eq!(
            evaluation.partials,
            vec![PartialFill {
                at_ms: 120,
                price: 105.0,
                fraction: 0.5,
                automatic: true
            }]
        );
        assert_eq!(evaluation.r(Side::Long), Some(1.5));
        assert_eq!(evaluation.move_in_price(Side::Long), Some(7.5));

        let to_stop = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 106.0, 100.5, 104.0),
            bar(3, 104.0, 104.0, 94.0, 95.0),
        ];
        let evaluation = evaluate(Side::Long, &[(0, LONG)], &to_stop, i64::MAX, &rules, &ManualActions::default());
        assert!(matches!(evaluation.status, Status::Closed { kind: ExitKind::Stop, .. }));
        assert_eq!(evaluation.r(Side::Long), Some(0.0));

        // A bar that reaches the partial's level and the stop is the stop: nothing taken.
        let both = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 106.0, 94.0, 96.0),
        ];
        let evaluation = evaluate(Side::Long, &[(0, LONG)], &both, i64::MAX, &rules, &ManualActions::default());
        assert!(evaluation.partials.is_empty());
        assert_eq!(evaluation.r(Side::Long), Some(-1.0));
    }

    /// A quarter closed by hand at 102.5 (0.5R) while open, then the stop: 0.25 × 0.5 − 0.75.
    /// A step back before the partial undoes it, as it undoes a close.
    #[test]
    fn a_partial_by_hand_counts_from_its_moment() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 103.0, 100.5, 102.5),
            bar(3, 102.5, 102.5, 94.0, 95.0),
        ];
        let manual = ManualActions {
            partials: vec![(120, 102.5, 0.25)],
            ..ManualActions::default()
        };
        let evaluation = evaluate(Side::Long, &[(0, LONG)], &bars, i64::MAX, &Rules::default(), &manual);
        assert_eq!(evaluation.remaining(), 0.75);
        assert!((evaluation.r(Side::Long).unwrap() - (0.25 * 0.5 - 0.75)).abs() < 1e-9);

        // While still open at bar 2, the part taken shows at once.
        let open = evaluate(Side::Long, &[(0, LONG)], &bars, 120, &Rules::default(), &manual);
        assert_eq!(open.status, Status::Open);
        assert_eq!(open.partials.len(), 1);
    }

    /// The market opens past the entry (a weekend): the order fills at the open, with one R still
    /// the distance drawn. A better fill loses less at the stop, a worse one more.
    #[test]
    fn a_gap_through_the_entry_fills_at_the_open() {
        let limit = [
            bar(0, 104.0, 104.0, 102.0, 102.0),
            bar(1, 99.0, 99.5, 97.0, 98.0),
            bar(2, 98.0, 98.0, 94.0, 95.0),
        ];
        let evaluation = run(&limit, None, ManualActions::default());
        assert_eq!((evaluation.fill_ms, evaluation.fill_price), (Some(60), 99.0));
        assert_eq!(evaluation.r(Side::Long), Some(-0.8));

        let stop_order = [
            bar(0, 97.0, 98.0, 96.0, 97.0),
            bar(1, 102.0, 103.0, 101.0, 102.0),
            bar(2, 102.0, 102.0, 94.0, 95.0),
        ];
        let evaluation = run(&stop_order, None, ManualActions::default());
        assert_eq!(evaluation.fill_price, 102.0);
        assert_eq!(evaluation.r(Side::Long), Some(-1.4));
    }

    /// A coarser bar holds what the finer ones had shown already: only a high or low beyond
    /// theirs, and the close, came after.
    #[test]
    fn the_rest_of_a_bar_leaves_out_what_was_seen() {
        let seen = [bar(0, 100.0, 106.0, 99.0, 103.0), bar(1, 103.0, 104.0, 102.0, 103.0)];
        let hour = Kline {
            close_time: 239,
            ..bar(0, 100.0, 106.0, 94.0, 101.0)
        };
        let rest = rest_of_bar(&hour, &seen, 120).unwrap();
        assert_eq!((rest.open_time, rest.open, rest.high, rest.low, rest.close), (120, 103.0, 103.0, 94.0, 101.0));
        assert!(rest_of_bar(&hour, &seen[1..], 120).is_none(), "not seen from its open");
    }

    #[test]
    fn pips() {
        assert!((pip_size(0.00001) - 0.0001).abs() < 1e-12);
        assert!((pip_size(0.001) - 0.01).abs() < 1e-12);
        assert!((pip_size(0.01) - 0.1).abs() < 1e-12);
        assert!((pip_size(0.1) - 1.0).abs() < 1e-12);
        assert!((pip_size(1.0) - 1.0).abs() < 1e-12);
    }
}
