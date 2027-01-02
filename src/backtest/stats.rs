//! Custom build: the numbers of the backtest dashboard, worked from closed trades. Pure.

use super::language::Language;
use super::journal::{Outcome, TradeRecord};
use super::session::{Session, local_hour_and_weekday};
use crate::model::forecast::position::Side;

/// Custom build: a number with a real minus sign.
pub fn typeset(text: String) -> String {
    text.replace('-', "−")
}

/// The headline figures of a set of trades.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub trades: usize,
    pub wins: usize,
    pub losses: usize,
    pub break_evens: usize,
    /// Wins over wins and losses (break-evens left out); `None` with neither.
    pub win_rate: Option<f64>,
    /// Wins over every trade.
    pub win_rate_all: Option<f64>,
    /// Gross R won over gross R lost; infinite with no loss, `None` with no trade.
    pub profit_factor: Option<f64>,
    pub net_r: f64,
    /// Mean R per trade.
    pub expectancy: Option<f64>,
    pub avg_win: Option<f64>,
    pub avg_loss: Option<f64>,
    pub best: Option<f64>,
    pub worst: Option<f64>,
    /// The deepest fall of the R equity from a peak, as a positive number.
    pub max_drawdown: f64,
    pub longest_win_streak: usize,
    pub longest_loss_streak: usize,
    pub net_pips: f64,
    /// Compounded account growth at the set risk per trade, in %.
    pub net_percent: f64,
    pub avg_planned_rr: Option<f64>,
    pub avg_hold_ms: Option<i64>,
    pub avg_mfe: Option<f64>,
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.fold((0.0, 0usize), |(sum, count), value| (sum + value, count + 1));
    (count > 0).then(|| sum / count as f64)
}

/// `trades` in the order they closed.
pub fn summary(trades: &[&TradeRecord], risk_percent: f64) -> Summary {
    let mut out = Summary {
        trades: trades.len(),
        ..Summary::default()
    };
    if trades.is_empty() {
        return out;
    }
    let (mut gross_win, mut gross_loss) = (0.0, 0.0);
    let (mut peak, mut equity) = (0.0f64, 0.0f64);
    let (mut win_run, mut loss_run) = (0, 0);
    let mut account = 1.0;
    for trade in trades {
        match trade.outcome() {
            Outcome::Win => {
                out.wins += 1;
                win_run += 1;
                loss_run = 0;
            }
            Outcome::Loss => {
                out.losses += 1;
                loss_run += 1;
                win_run = 0;
            }
            Outcome::BreakEven => {
                out.break_evens += 1;
            }
        }
        out.longest_win_streak = out.longest_win_streak.max(win_run);
        out.longest_loss_streak = out.longest_loss_streak.max(loss_run);
        if trade.r > 0.0 {
            gross_win += trade.r;
        } else {
            gross_loss -= trade.r;
        }
        equity += trade.r;
        peak = peak.max(equity);
        out.max_drawdown = out.max_drawdown.max(peak - equity);
        out.net_pips += trade.pips;
        account *= 1.0 + trade.r * risk_percent / 100.0;
    }
    out.net_r = equity;
    out.net_percent = (account - 1.0) * 100.0;
    let decided = out.wins + out.losses;
    out.win_rate = (decided > 0).then(|| out.wins as f64 / decided as f64);
    out.win_rate_all = Some(out.wins as f64 / out.trades as f64);
    // Only break-evens: nothing won and nothing lost, so no factor (it is not 0, a losing one).
    out.profit_factor = if gross_loss > 0.0 {
        Some(gross_win / gross_loss)
    } else if gross_win > 0.0 {
        Some(f64::INFINITY)
    } else {
        None
    };
    out.expectancy = Some(equity / out.trades as f64);
    out.avg_win = mean(trades.iter().filter(|t| t.outcome() == Outcome::Win).map(|t| t.r));
    out.avg_loss = mean(trades.iter().filter(|t| t.outcome() == Outcome::Loss).map(|t| t.r));
    out.best = trades.iter().map(|t| t.r).reduce(f64::max);
    out.worst = trades.iter().map(|t| t.r).reduce(f64::min);
    out.avg_planned_rr = mean(trades.iter().map(|t| t.planned_rr));
    out.avg_hold_ms = mean(trades.iter().map(|t| (t.exit_ms - t.entry_ms) as f64)).map(|ms| ms as i64);
    out.avg_mfe = mean(trades.iter().map(|t| t.mfe_r));
    out
}

/// The R equity after each trade, starting from 0, and the drawdown under each point.
pub fn equity_curve(trades: &[&TradeRecord]) -> Vec<(f64, f64)> {
    let mut points = vec![(0.0, 0.0)];
    let (mut equity, mut peak) = (0.0f64, 0.0f64);
    for trade in trades {
        equity += trade.r;
        peak = peak.max(equity);
        points.push((equity, peak - equity));
    }
    points
}

/// Custom build: one day of the performance calendar: the trades that closed on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Day {
    pub date: jiff::civil::Date,
    pub r: f64,
    pub trades: usize,
    pub wins: usize,
    pub losses: usize,
}

/// The trades by the local day they closed on, oldest day first.
pub fn by_day(trades: &[&TradeRecord]) -> Vec<Day> {
    let mut days: Vec<Day> = Vec::new();
    for trade in trades {
        let Some(date) = super::session::local_date(trade.exit_ms) else {
            continue;
        };
        let at = match days.binary_search_by(|day| day.date.cmp(&date)) {
            Ok(at) => at,
            Err(at) => {
                days.insert(at, Day { date, r: 0.0, trades: 0, wins: 0, losses: 0 });
                at
            }
        };
        let day = &mut days[at];
        day.r += trade.r;
        day.trades += 1;
        match trade.outcome() {
            Outcome::Win => day.wins += 1,
            Outcome::Loss => day.losses += 1,
            Outcome::BreakEven => {}
        }
    }
    days
}

/// The history a set of backtests was played over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tested {
    pub start_ms: i64,
    pub end_ms: i64,
    /// Calendar weeks played, a stretch played twice counted once.
    pub weeks: f64,
    /// How many stretches apart from each other it is made of.
    pub parts: usize,
}

const WEEK_MS: f64 = 7.0 * 86_400_000.0;

impl Tested {
    /// `value` per week; what was played in less than one is not blown up to a whole one.
    pub fn per_week(&self, value: f64) -> f64 {
        value / self.weeks.max(1.0)
    }
}

/// `spans` (start and end) oldest first, the ones that touch made one.
pub fn joined(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (start, end) in spans {
        match out.last_mut() {
            Some((_, last)) if start <= *last => *last = (*last).max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// What `spans` come to; `None` with none.
pub fn tested(spans: Vec<(i64, i64)>) -> Option<Tested> {
    let spans = joined(spans);
    Some(Tested {
        start_ms: spans.first()?.0,
        end_ms: spans.last()?.1,
        weeks: spans.iter().map(|(start, end)| (end - start) as f64).sum::<f64>() / WEEK_MS,
        parts: spans.len(),
    })
}

/// What `r` is worth on an account of `balance` risking `risk_percent` per trade (1R = that
/// share of the starting balance).
pub fn money(r: f64, balance: f64, risk_percent: f64) -> f64 {
    r * balance * risk_percent / 100.0
}

/// A group's figures, for the session, weekday, side and symbol tables.
#[derive(Clone, Debug, PartialEq)]
pub struct Group<K> {
    pub key: K,
    pub summary: Summary,
}

fn grouped<K: PartialEq + Clone>(
    trades: &[&TradeRecord],
    keys: &[K],
    key_of: impl Fn(&TradeRecord) -> K,
    risk_percent: f64,
) -> Vec<Group<K>> {
    keys.iter()
        .map(|key| {
            let members: Vec<&TradeRecord> = trades
                .iter()
                .copied()
                .filter(|trade| key_of(trade) == *key)
                .collect();
            Group {
                key: key.clone(),
                summary: summary(&members, risk_percent),
            }
        })
        .collect()
}

pub fn by_session(trades: &[&TradeRecord], risk_percent: f64) -> Vec<Group<Session>> {
    grouped(trades, &Session::ALL, |trade| trade.session, risk_percent)
}

pub fn by_side(trades: &[&TradeRecord], risk_percent: f64) -> Vec<Group<Side>> {
    grouped(trades, &[Side::Long, Side::Short], |trade| trade.side, risk_percent)
}

/// Monday first, on this Mac's clock, by the time of the entry.
pub fn by_weekday(trades: &[&TradeRecord], risk_percent: f64) -> Vec<Group<usize>> {
    let days: Vec<usize> = (0..7).collect();
    grouped(trades, &days, |trade| local_hour_and_weekday(trade.entry_ms).1, risk_percent)
}

/// 0–23 on this Mac's clock, by the time of the entry.
pub fn by_hour(trades: &[&TradeRecord], risk_percent: f64) -> Vec<Group<usize>> {
    let hours: Vec<usize> = (0..24).collect();
    grouped(trades, &hours, |trade| local_hour_and_weekday(trade.entry_ms).0, risk_percent)
}

/// Every symbol traded, most trades first.
pub fn by_symbol(trades: &[&TradeRecord], risk_percent: f64) -> Vec<Group<String>> {
    let mut symbols: Vec<String> = Vec::new();
    for trade in trades {
        if !symbols.contains(&trade.symbol) {
            symbols.push(trade.symbol.clone());
        }
    }
    let mut groups = grouped(trades, &symbols, |trade| trade.symbol.clone(), risk_percent);
    groups.sort_by(|a, b| b.summary.trades.cmp(&a.summary.trades));
    groups
}

/// How much of the checklist was ticked for a trade (in the sheet at its close).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Checklist {
    Complete,
    Partial,
    /// Drawn before the checklist existed, or with no point in it.
    None,
}

impl Checklist {
    pub fn of(trade: &TradeRecord) -> Self {
        match trade.checklist {
            Some(mark) if mark.complete() => Self::Complete,
            Some(mark) if mark.of > 0 => Self::Partial,
            _ => Self::None,
        }
    }

    pub fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Complete => lang.say("Checklist completa", "Full checklist"),
            Self::Partial => lang.say("Checklist parziale", "Partial checklist"),
            Self::None => lang.say("Senza checklist", "No checklist"),
        }
    }
}

pub fn by_checklist(trades: &[&TradeRecord], risk_percent: f64) -> Vec<Group<Checklist>> {
    grouped(
        trades,
        &[Checklist::Complete, Checklist::Partial, Checklist::None],
        Checklist::of,
        risk_percent,
    )
}

/// How many trades ended in each half-R bucket from -2R to +5R and beyond; the label is the
/// bucket's lower edge.
pub fn r_histogram(trades: &[&TradeRecord]) -> Vec<(f64, usize)> {
    let edges: Vec<f64> = (-4..=10).map(|step| step as f64 * 0.5).collect();
    let mut counts = vec![0usize; edges.len()];
    for trade in trades {
        let index = edges
            .iter()
            .rposition(|edge| trade.r >= *edge - 1e-9)
            .unwrap_or(0);
        counts[index] += 1;
    }
    edges.into_iter().zip(counts).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backtest::trade::ExitKind;

    fn trade(r: f64, session: Session) -> TradeRecord {
        TradeRecord {
            uid: 0,
            run_id: 0,
            symbol: "EURUSD".into(),
            timeframe: "5m".into(),
            side: Side::Long,
            entry_ms: 0,
            exit_ms: 60_000,
            entry: 1.0,
            stop: 0.99,
            target: 1.02,
            exit: 1.0,
            kind: ExitKind::Target,
            r,
            pips: r * 10.0,
            planned_rr: 2.0,
            mfe_r: r.max(0.0),
            mae_r: 0.0,
            session,
            break_even: false,
            partials: Vec::new(),
            checklist: None,
            checked: Vec::new(),
            screenshot: None,
            news: None,
            one_r: None,
            path: Vec::new(),
            stop_moves: Vec::new(),
            first_checklist: None,
        }
    }

    #[test]
    fn the_headline_figures() {
        let trades = [
            trade(2.0, Session::London),
            trade(-1.0, Session::London),
            trade(-1.0, Session::NewYork),
            trade(0.0, Session::NewYork),
            trade(3.0, Session::Asia),
        ];
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        let s = summary(&refs, 1.0);
        assert_eq!((s.trades, s.wins, s.losses, s.break_evens), (5, 2, 2, 1));
        assert_eq!(s.win_rate, Some(0.5));
        assert_eq!(s.win_rate_all, Some(0.4));
        assert_eq!(s.profit_factor, Some(2.5));
        assert_eq!(s.net_r, 3.0);
        assert_eq!(s.max_drawdown, 2.0);
        assert_eq!(s.longest_loss_streak, 2);
        assert_eq!(s.net_pips, 30.0);
        // 1.02 * 0.99 * 0.99 * 1.0 * 1.03 - 1
        assert!((s.net_percent - 2.9693).abs() < 0.001);
        let sessions = by_session(&refs, 1.0);
        assert_eq!(sessions[2].summary.win_rate, Some(0.0));
    }

    /// Half taken at +1R, the rest stopped at the entry: +0.5R, a win, though it closed at
    /// break-even. A plain break-even stays flat.
    #[test]
    fn a_break_even_exit_after_a_partial_in_profit_is_a_win() {
        let mut partial = trade(0.5, Session::London);
        partial.kind = ExitKind::BreakEven;
        let mut flat = trade(0.0, Session::London);
        flat.kind = ExitKind::BreakEven;
        let trades = [partial, flat];
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        let s = summary(&refs, 1.0);
        assert_eq!((s.wins, s.losses, s.break_evens), (1, 0, 1));
    }

    #[test]
    fn no_loss_is_an_infinite_profit_factor_and_no_trade_none() {
        let trades = [trade(1.5, Session::London)];
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        assert_eq!(summary(&refs, 1.0).profit_factor, Some(f64::INFINITY));
        assert_eq!(summary(&[], 1.0).profit_factor, None);
        // Break-evens alone have no factor, not a losing 0.
        let even = [trade(0.0, Session::London), trade(0.0, Session::Asia)];
        let refs: Vec<&TradeRecord> = even.iter().collect();
        assert_eq!(summary(&refs, 1.0).profit_factor, None);
    }

    #[test]
    fn history_played_twice_counts_once_and_a_day_is_not_a_week() {
        const DAY: i64 = 86_400_000;
        let two = tested(vec![(70 * DAY, 77 * DAY), (0, 14 * DAY), (7 * DAY, 21 * DAY)]).unwrap();
        assert_eq!((two.start_ms, two.end_ms, two.weeks, two.parts), (0, 77 * DAY, 4.0, 2));
        assert_eq!(two.per_week(10.0), 2.5);
        assert_eq!(tested(vec![(0, DAY)]).unwrap().per_week(3.0), 3.0);
        assert_eq!(tested(vec![]), None);
    }

    #[test]
    fn histogram_buckets() {
        let trades = [trade(-1.0, Session::Asia), trade(2.2, Session::Asia), trade(9.0, Session::Asia)];
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        let histogram = r_histogram(&refs);
        let count_at = |edge: f64| histogram.iter().find(|(e, _)| *e == edge).unwrap().1;
        assert_eq!(count_at(-1.0), 1);
        assert_eq!(count_at(2.0), 1);
        assert_eq!(count_at(5.0), 1);
    }

    #[test]
    fn the_calendar_adds_up_the_trades_of_each_day_they_closed_on() {
        const DAY: i64 = 86_400_000;
        // Noon UTC on 2025-01-13, so any local offset keeps it on that day.
        let noon = 1_736_769_600_000;
        let closed = |r: f64, at: i64| TradeRecord { exit_ms: at, ..trade(r, Session::London) };
        let trades = [
            closed(2.0, noon),
            closed(-1.0, noon + 3_600_000),
            closed(-1.0, noon + 3 * DAY),
            closed(0.0, noon + 3 * DAY),
        ];
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        let days = by_day(&refs);
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].date, jiff::civil::date(2025, 1, 13));
        assert_eq!((days[0].r, days[0].trades, days[0].wins, days[0].losses), (1.0, 2, 1, 1));
        assert_eq!(days[1].date, jiff::civil::date(2025, 1, 16));
        assert_eq!((days[1].r, days[1].trades, days[1].wins, days[1].losses), (-1.0, 2, 0, 1));
        // 1R on 10.000 at 1% is 100.
        assert_eq!(money(1.5, 10_000.0, 1.0), 150.0);
    }
}
