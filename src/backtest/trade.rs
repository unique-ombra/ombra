//! Custom build: how a backtest trade plays out on the replayed bars, the way the position alerts
//! (ENTRY, then SL or TP) judge it live. Everything else is by hand: break-even is the stop dragged
//! onto the entry.
//!
//! A trade is a long or short position drawn during a replay. Only bars the replay reveals after
//! the drawing appeared are read: what was already on screen when it was drawn cannot fill it.
//! The levels are the drawing's as they stood when each bar was revealed, so a stop moved by hand
//! counts from then on, as an alert moved with its position does. Part of a trade can be closed
//! before the rest (a partial), by hand; its result is then the share-weighted sum.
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
}

/// How the trade left the market.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum ExitKind {
    Target,
    Stop,
    /// The stop, dragged to the entry, was reached.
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
            Self::ProfitStop => "SL in profit",
            Self::Manual => "Closed",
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
}

/// An hour of an open trade: when its first bar opened, the lowest the whole position stood at in it
/// and where it stood when it ended, in R. A prop account is judged on its equity, open trades
/// included, and days later ([`super::prop`]).
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Stretch(pub i64, pub f32, pub f32);

/// The stop moved by hand while the trade was open: when, where it went and where the price stood,
/// in R. It tells how early the person goes to break-even ([`super::manage`]).
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct StopMove {
    pub at_ms: i64,
    pub stop_r: f64,
    pub price_r: f64,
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
    /// The stop has been dragged to the entry.
    pub at_break_even: bool,
    /// The furthest the price went for and against the trade while it was open, in R.
    pub mfe_r: f64,
    pub mae_r: f64,
    /// The newest close read: what an open trade is worth now.
    pub last_close: f64,
    /// The parts closed before the rest, oldest first.
    pub partials: Vec<PartialFill>,
    /// Hour by hour while it was open.
    pub path: Vec<Stretch>,
    /// The stop's moves by hand, oldest first.
    pub stop_moves: Vec<StopMove>,
    /// Where the stop stood on the last bar played, in price.
    stop_now: f64,
    /// One R in price: entry to stop as drawn when it filled. A gap that fills it elsewhere does
    /// not change it, since the size was chosen on the levels drawn.
    risk: f64,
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
            path: Vec::new(),
            stop_moves: Vec::new(),
            stop_now: levels.stop,
            risk: (levels.entry - levels.stop).abs(),
        }
    }

    pub fn risk(&self) -> f64 {
        self.risk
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

/// What the person did to the trade by hand up to the replay's moment, with when: a bar opening
/// after that time is the first it counts for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ManualActions {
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
    manual: &ManualActions,
) -> Evaluation {
    let (since, levels) = changes[0];
    let from = Checkpoint {
        moment_ms: since + 1,
        state: Evaluation::waiting(levels),
        seen: Vec::new(),
    };
    play(&from, side, changes, bars, cut_ms, manual)
}

/// Plays the trade on from `from` over `bars` (the chart's, oldest first). `changes` are the levels
/// by the time they took effect: `(t, levels)` holds for bars opening after `t`; the first is when
/// the drawing appeared. Bars opening after `cut_ms` are the replay's future and are not read.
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
    manual: &ManualActions,
) -> Evaluation {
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
    let taken = evaluation.partials.len();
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
            evaluation.stop_now = levels.stop;
            evaluation.risk = (levels.entry - levels.stop).abs();
        }
        let risk = evaluation.risk;
        let fill = evaluation.fill_price;
        if risk > 0.0 && (levels.stop - evaluation.stop_now).abs() > risk * 0.01 {
            let of = |price: f64| (price - fill) * sign / risk;
            evaluation.stop_moves.push(StopMove {
                at_ms: bar.open_time,
                stop_r: of(levels.stop),
                price_r: of(before.unwrap_or(bar.open)),
            });
            evaluation.stop_now = levels.stop;
        }
        let at_entry = is_at_entry(levels.stop, fill, risk);
        let stop = if at_entry { fill } else { levels.stop };
        evaluation.at_break_even = at_entry;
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
            // Dragged to the entry with the price already past it, it closes at a loss: a stop.
            let kind = if at_entry && is_at_entry(price, fill, risk) {
                ExitKind::BreakEven
            } else if (price - fill) * sign > 0.0 {
                ExitKind::ProfitStop
            } else {
                ExitKind::Stop
            };
            note_excursion(&mut evaluation, sign, risk, price, price);
            note_stretch(&mut evaluation, sign, bar.open_time, price, price);
            evaluation.status = Status::Closed {
                kind,
                at_ms: bar.open_time,
                price,
            };
            return evaluation;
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
            note_stretch(&mut evaluation, sign, bar.open_time, worst, price);
            evaluation.status = Status::Closed {
                kind: ExitKind::Target,
                at_ms: bar.open_time,
                price,
            };
            return evaluation;
        }
        note_excursion(&mut evaluation, sign, risk, best, worst);
        note_stretch(&mut evaluation, sign, bar.open_time, worst, bar.close);
        evaluation.last_close = bar.close;
    }
    if evaluation.status == Status::Open {
        take_manual_partials(&mut evaluation, &mut manual_partials, i64::MAX);
        // Where the stop stands now, dragged there since the last bar: said at once, not only
        // when the next bar is played.
        evaluation.at_break_even =
            is_at_entry(levels_at(i64::MAX).stop, evaluation.fill_price, evaluation.risk);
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

/// Adds a bar opening at `at_ms` to the hour it is in: the price went as low as `worst` and ended
/// at `last`.
fn note_stretch(evaluation: &mut Evaluation, sign: f64, at_ms: i64, worst: f64, last: f64) {
    const HOUR_MS: i64 = 3_600_000;
    if evaluation.risk <= 0.0 {
        return;
    }
    let of = |price: f64| (price - evaluation.fill_price) * sign / evaluation.risk;
    let taken: f64 = evaluation.partials.iter().map(|fill| fill.fraction * of(fill.price)).sum();
    let left = evaluation.remaining();
    let (low, last) = ((taken + left * of(worst)) as f32, (taken + left * of(last)) as f32);
    match evaluation.path.last_mut() {
        Some(hour) if hour.0.div_euclid(HOUR_MS) == at_ms.div_euclid(HOUR_MS) => {
            hour.1 = hour.1.min(low);
            hour.2 = last;
        }
        _ => evaluation.path.push(Stretch(at_ms, low, last)),
    }
}

/// How near the entry, as a share of the risk, a stop moved by hand counts as break-even.
const BREAK_EVEN_SNAP: f64 = 0.05;

/// Whether a stop dragged to `stop` is on the entry. A drag rarely lands on the exact price, and
/// the drawing holds the stop a tick short of the entry.
fn is_at_entry(stop: f64, fill: f64, risk: f64) -> bool {
    risk > 0.0 && (stop - fill).abs() <= risk * BREAK_EVEN_SNAP
}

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

    fn run(bars: &[Kline], manual: ManualActions) -> Evaluation {
        evaluate(Side::Long, &[(0, LONG)], bars, i64::MAX, &manual)
    }

    #[test]
    fn bars_shown_when_the_trade_was_drawn_do_not_count() {
        // Bar 0 was on screen: it touched entry and target, yet the trade starts after it.
        let bars = [bar(0, 99.0, 111.0, 99.0, 105.0), bar(1, 105.0, 106.0, 104.0, 105.0)];
        let evaluation = run(&bars, ManualActions::default());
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
        let evaluation = run(&bars, ManualActions::default());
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
        let evaluation = run(&bars, ManualActions::default());
        assert_eq!(evaluation.r(Side::Long), Some(-1.0));
    }

    /// A stop dragged to the entry with the price at +1R is kept with where the price stood; one that
    /// never moved leaves nothing.
    #[test]
    fn a_stop_moved_by_hand_is_noted_with_where_the_price_was() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 105.5, 101.0, 105.0),
            bar(3, 105.0, 107.0, 104.0, 106.0),
        ];
        let play = |changes: &[(i64, Levels)]| {
            evaluate(Side::Long, changes, &bars, i64::MAX, &ManualActions::default()).stop_moves
        };
        assert_eq!(play(&[(0, LONG)]), []);
        let moved = Levels { stop: 100.0, ..LONG };
        assert_eq!(play(&[(0, LONG), (179, moved)]), [StopMove { at_ms: 180, stop_r: 0.0, price_r: 1.0 }]);
        // Moved before the entry filled, it is the trade's own stop.
        let nearer = Levels { stop: 97.0, ..LONG };
        assert_eq!(play(&[(0, LONG), (30, nearer)]), []);
    }

    /// The stop dragged to the entry after the last bar shown says "BE" at once, before the next
    /// bar is played; dragged back, it no longer does.
    #[test]
    fn a_stop_dragged_to_the_entry_shows_break_even_at_once() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 105.5, 101.0, 105.0),
        ];
        let stopped_at = |stop: f64| {
            let moved = Levels { stop, ..LONG };
            evaluate(Side::Long, &[(0, LONG), (179, moved)], &bars, 120, &ManualActions::default())
        };
        assert_eq!(stopped_at(99.99).status, Status::Open);
        assert!(stopped_at(99.99).at_break_even);
        assert!(!stopped_at(97.0).at_break_even);
        // Nothing moves the stop by itself, however far the trade has gone.
        assert!(!run(&bars, ManualActions::default()).at_break_even);
    }

    /// Dragged to the entry while losing, the stop is past the price already: the trade closes at
    /// the next open, a loss and not a break-even.
    #[test]
    fn a_stop_dragged_to_the_entry_while_losing_is_a_loss() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 97.0, 98.0),
            bar(2, 98.0, 99.0, 97.5, 98.5),
        ];
        let moved = Levels { stop: 100.0, ..LONG };
        let evaluation =
            evaluate(Side::Long, &[(0, LONG), (119, moved)], &bars, i64::MAX, &ManualActions::default());
        assert!(matches!(evaluation.status, Status::Closed { kind: ExitKind::Stop, price: 98.0, .. }));
        assert_eq!(evaluation.r(Side::Long), Some(-0.4));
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
        let at = |cut| evaluate(Side::Long, &[(0, LONG)], &bars, cut, &ManualActions::default());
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
            evaluate(Side::Short, &[(0, short)], &bars, i64::MAX, &manual);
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
        let evaluation = evaluate(Side::Long, &[(0, bad)], &bars, i64::MAX, &ManualActions::default());
        assert_eq!(evaluation.status, Status::Invalid);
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
        let evaluation = evaluate(Side::Long, &[(0, LONG)], &bars, i64::MAX, &manual);
        assert_eq!(evaluation.remaining(), 0.75);
        assert!((evaluation.r(Side::Long).unwrap() - (0.25 * 0.5 - 0.75)).abs() < 1e-9);

        // While still open at bar 2, the part taken shows at once.
        let open = evaluate(Side::Long, &[(0, LONG)], &bars, 120, &manual);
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
        let evaluation = run(&limit, ManualActions::default());
        assert_eq!((evaluation.fill_ms, evaluation.fill_price), (Some(60), 99.0));
        assert_eq!(evaluation.r(Side::Long), Some(-0.8));

        let stop_order = [
            bar(0, 97.0, 98.0, 96.0, 97.0),
            bar(1, 102.0, 103.0, 101.0, 102.0),
            bar(2, 102.0, 102.0, 94.0, 95.0),
        ];
        let evaluation = run(&stop_order, ManualActions::default());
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
