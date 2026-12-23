//! Custom build: a prop firm's challenge played in the backtest: Goat Funded's 2-Step Standard.
//!
//! The rules are those of its help centre, read on 2026-12-23
//! (help.goatfundedtrader.com, "2-Step Standard" and "What is Goat Guard"):
//!
//! |                      | Phase 1 | Phase 2 | Funded              |
//! |----------------------|---------|---------|---------------------|
//! | Profit target        | 10%     | 5%      | none                |
//! | Daily loss           | 5%      | 5%      | 5%                  |
//! | Maximum loss, static | 10%     | 10%     | 10%                 |
//! | Profitable days      | 3       | 3       | none here           |
//! | Goat Guard           | no      | no      | 2% of floating loss |
//! | Most profit a day    | none    | none    | 4,000 $             |
//!
//! The daily loss is taken from the higher of balance and equity at 17:00 in New York, and is
//! reached by the equity, open trades included. A profitable day closes at least 0.5% up. Goat
//! Guard halves the person's share the first time and ends the account the second. Payouts, fees,
//! leverage and news are not played.
//!
//! Nothing of a challenge's standing is stored: [`standing`] works it out from the trades, so a
//! replay stepped back takes a loss, or a phase passed, back with it. Pure.

use super::session::trading_day;
use super::trade::Stretch;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FIRM: &str = "Goat Funded";
/// The accounts offered.
pub const SIZES: [f64; 4] = [5_000.0, 10_000.0, 25_000.0, 100_000.0];

pub const DAILY_LOSS: f64 = 0.05;
pub const MAX_LOSS: f64 = 0.10;
pub const PROFITABLE_DAYS: usize = 3;
/// What a day must close at to count, as a share of the account's size.
pub const PROFITABLE_DAY: f64 = 0.005;
/// The floating loss Goat Guard looks for, as a share of the account's size.
pub const GUARD: f64 = 0.02;
/// The most a funded account keeps of one day's profit.
pub const DAILY_PROFIT_CAP: f64 = 4_000.0;
const SHARE: f64 = 0.80;
const SHARE_AFTER_GUARD: f64 = 0.50;

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum Phase {
    #[default]
    One,
    Two,
    Funded,
}

impl Phase {
    pub const ALL: [Self; 3] = [Self::One, Self::Two, Self::Funded];

    pub fn label(self) -> &'static str {
        match self {
            Self::One => "Fase 1",
            Self::Two => "Fase 2",
            Self::Funded => "Funded",
        }
    }

    /// The profit that passes it, as a share of the account's size.
    pub fn target(self) -> Option<f64> {
        match self {
            Self::One => Some(0.10),
            Self::Two => Some(0.05),
            Self::Funded => None,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::One => Self::Two,
            Self::Two | Self::Funded => Self::Funded,
        }
    }
}

/// A challenge bought: only what its trades do not say.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Challenge {
    pub id: u64,
    pub size: f64,
    /// How many phases passed the person has been congratulated on.
    #[serde(default)]
    pub celebrated: usize,
    /// The person has been told it failed.
    #[serde(default)]
    pub told_failed: bool,
    /// Put away: no longer offered to go on with.
    #[serde(default)]
    pub closed: bool,
}

impl Challenge {
    pub fn name(&self) -> String {
        format!("Goat {:.0}K", self.size / 1_000.0)
    }
}

/// A trade as the challenge sees it.
#[derive(Clone, Copy, Debug)]
pub struct Play<'a> {
    /// The replay it was taken in: runs follow each other, each on its own calendar.
    pub run: u64,
    pub uid: u64,
    pub entry_ms: i64,
    /// `None` while it is open.
    pub exit_ms: Option<i64>,
    /// Its result in R, or where it stands.
    pub r: f64,
    /// What 1R is worth, in money.
    pub one_r: f64,
    pub path: &'a [Stretch],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rule {
    DailyLoss,
    MaxLoss,
    GoatGuard,
}

impl Rule {
    pub fn label(self) -> &'static str {
        match self {
            Self::DailyLoss => "Perdita giornaliera",
            Self::MaxLoss => "Perdita massima",
            Self::GoatGuard => "Goat Guard",
        }
    }
}

/// The rule broken, when, and the equity it left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Failure {
    pub rule: Rule,
    pub at_ms: i64,
    pub equity: f64,
    /// Where the rule drew the line.
    pub floor: f64,
}

/// What a phase came to.
#[derive(Clone, Debug, PartialEq)]
pub struct Passed {
    pub phase: Phase,
    pub balance: f64,
    pub trades: usize,
    pub wins: usize,
    /// The days traded.
    pub days: usize,
    /// The balance after each trade, from the start.
    pub curve: Vec<f64>,
}

/// Where a challenge stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub size: f64,
    pub phase: Phase,
    /// From the closed trades of this phase.
    pub balance: f64,
    /// With the open ones, at their last close.
    pub equity: f64,
    pub trades: usize,
    pub wins: usize,
    pub losses: usize,
    pub days_traded: usize,
    pub profitable_days: usize,
    /// The equity that ends it today, and at any time.
    pub daily_floor: f64,
    pub max_floor: f64,
    /// Today's loss limit in money, whole.
    pub daily_limit: f64,
    /// How often Goat Guard has stepped in.
    pub guard: usize,
    /// Profit over the most a funded day may keep, taken off.
    pub over_cap: f64,
    pub passed: Vec<Passed>,
    pub failed: Option<Failure>,
    pub curve: Vec<f64>,
}

impl Standing {
    fn new(size: f64) -> Self {
        let mut standing = Self {
            size,
            phase: Phase::One,
            balance: size,
            equity: size,
            trades: 0,
            wins: 0,
            losses: 0,
            days_traded: 0,
            profitable_days: 0,
            daily_floor: 0.0,
            max_floor: size * (1.0 - MAX_LOSS),
            daily_limit: 0.0,
            guard: 0,
            over_cap: 0.0,
            passed: Vec::new(),
            failed: None,
            curve: vec![size],
        };
        standing.start_day(size);
        standing
    }

    fn start_day(&mut self, from: f64) {
        self.daily_limit = from * DAILY_LOSS;
        self.daily_floor = from - self.daily_limit;
    }

    /// The profit this phase asks for, in money.
    pub fn target(&self) -> Option<f64> {
        self.phase.target().map(|share| share * self.size)
    }

    pub fn profit(&self) -> f64 {
        self.balance - self.size
    }

    pub fn win_rate(&self) -> Option<f64> {
        let decided = self.wins + self.losses;
        (decided > 0).then(|| self.wins as f64 / decided as f64)
    }

    /// The loss that has been made of today's limit, and of the whole one: from where each is
    /// counted down to the equity.
    pub fn daily_used(&self) -> f64 {
        (self.daily_floor + self.daily_limit - self.equity).max(0.0)
    }

    pub fn max_used(&self) -> f64 {
        (self.size - self.equity).max(0.0)
    }

    /// The person's share of a funded account's profit.
    pub fn share(&self) -> f64 {
        if self.guard > 0 { SHARE_AFTER_GUARD } else { SHARE }
    }

    /// The profit asked for is there; what is missing is days, or a trade still open.
    pub fn target_reached(&self) -> bool {
        self.target().is_some_and(|target| self.profit() >= target - EPSILON)
    }
}

/// Money is compared to a thousandth of a cent.
const EPSILON: f64 = 1e-5;

/// Something a trade did, in the order it is played: at one moment the trades already open go on
/// and close before others open, and one that opens and closes on a bar does both in turn.
#[derive(Clone, Copy)]
enum Event {
    Open,
    Stretch(f64, f64),
    Close,
}

/// Plays `plays` on an account of `size`. `now` is the replay being played and the moment it has
/// reached: a day begins there even with no trade taken in it yet.
pub fn standing(size: f64, plays: &[Play], now: Option<(u64, i64)>) -> Standing {
    let mut out = Standing::new(size);
    let mut runs: BTreeMap<u64, Vec<&Play>> = BTreeMap::new();
    for play in plays {
        runs.entry(play.run).or_default().push(play);
    }
    // The days of the phase and what each closed at.
    let mut days: BTreeMap<(u64, jiff::civil::Date), f64> = BTreeMap::new();
    let mut guarded: Vec<u64> = Vec::new();
    // The replay and the day the last trade left it on.
    let mut last = None;
    for (run, plays) in runs {
        let mut events: Vec<(i64, u8, &Play, Event)> = Vec::new();
        for play in plays {
            let rank = |at: i64, order: u8| if at == play.entry_ms { order + 3 } else { order };
            events.push((play.entry_ms, rank(play.entry_ms, 0), play, Event::Open));
            for Stretch(at, low, last) in play.path {
                let event = Event::Stretch(f64::from(*low), f64::from(*last));
                events.push((*at, rank(*at, 1), play, event));
            }
            if let Some(at) = play.exit_ms {
                events.push((at, rank(at, 2), play, Event::Close));
            }
        }
        events.sort_by_key(|(at, rank, play, _)| (*at, *rank, play.uid));
        // The trades open now and what each is worth.
        let mut open: BTreeMap<u64, f64> = BTreeMap::new();
        let mut today = None;
        out.equity = out.balance;
        out.start_day(out.balance);
        for (at, _, play, event) in events {
            let Some(day) = trading_day(at) else {
                continue;
            };
            if today.is_some_and(|today| today != day) {
                out.start_day(out.balance.max(out.balance + open.values().sum::<f64>()));
            }
            today = Some(day);
            last = Some((run, day));
            match event {
                Event::Open => {
                    open.insert(play.uid, 0.0);
                }
                Event::Stretch(low, last) => {
                    let others: f64 =
                        open.iter().filter(|(uid, _)| **uid != play.uid).map(|(_, worth)| worth).sum();
                    let floating = others + low * play.one_r;
                    if out.phase == Phase::Funded && floating <= -size * GUARD + EPSILON {
                        let holding: Vec<u64> = open.keys().copied().collect();
                        // Once for the same trades.
                        if guarded != holding {
                            guarded = holding;
                            out.guard += 1;
                            if out.guard > 1 {
                                out.fail(Rule::GoatGuard, at, out.balance + floating, out.balance - size * GUARD);
                            }
                        }
                    }
                    out.judge(at, out.balance + floating);
                    open.insert(play.uid, last * play.one_r);
                }
                Event::Close => {
                    open.remove(&play.uid);
                    let gained = play.r * play.one_r;
                    let of_day = days.entry((run, day)).or_default();
                    let mut kept = gained;
                    if out.phase == Phase::Funded {
                        kept = (*of_day + gained).min(DAILY_PROFIT_CAP) - of_day.min(DAILY_PROFIT_CAP);
                        out.over_cap += gained - kept;
                    }
                    *of_day += gained;
                    out.balance += kept;
                    out.trades += 1;
                    // As the statistics tell a win from a loss from a break-even.
                    if play.r > 0.02 {
                        out.wins += 1;
                    } else if play.r < -0.02 {
                        out.losses += 1;
                    }
                    out.curve.push(out.balance);
                    out.days_traded = days.len();
                    out.profitable_days =
                        days.values().filter(|made| **made >= size * PROFITABLE_DAY - EPSILON).count();
                    out.judge(at, out.balance + open.values().sum::<f64>());
                    if out.failed.is_none()
                        && open.is_empty()
                        && out.target_reached()
                        && out.profitable_days >= PROFITABLE_DAYS
                    {
                        out.pass();
                        days.clear();
                    }
                }
            }
            if let Some(failure) = out.failed {
                out.equity = failure.equity;
                return out;
            }
            out.equity = out.balance + open.values().sum::<f64>();
        }
    }
    if let Some((run, at)) = now
        && let Some(day) = trading_day(at)
        && last.is_none_or(|last| last != (run, day))
    {
        out.start_day(out.balance.max(out.equity));
    }
    out
}

impl Standing {
    fn fail(&mut self, rule: Rule, at_ms: i64, equity: f64, floor: f64) {
        self.failed.get_or_insert(Failure { rule, at_ms, equity, floor });
    }

    /// Whether `equity` is under one of the floors: the higher is the first it met.
    fn judge(&mut self, at_ms: i64, equity: f64) {
        let (rule, floor) = if self.daily_floor > self.max_floor {
            (Rule::DailyLoss, self.daily_floor)
        } else {
            (Rule::MaxLoss, self.max_floor)
        };
        if equity <= floor + EPSILON {
            self.fail(rule, at_ms, equity, floor);
        }
    }

    /// On to the next phase, on a new account of the same size.
    fn pass(&mut self) {
        let mut next = Self::new(self.size);
        next.phase = self.phase.next();
        next.passed = std::mem::take(&mut self.passed);
        next.passed.push(Passed {
            phase: self.phase,
            balance: self.balance,
            trades: self.trades,
            wins: self.wins,
            days: self.days_traded,
            curve: std::mem::take(&mut self.curve),
        });
        *self = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;
    /// Monday 13 January 2025, 12:00 in New York.
    const NOON: i64 = 1_736_787_600_000;

    /// A trade of `r` on day `day`, 1R being `one_r`.
    fn trade(uid: u64, day: i64, r: f64, one_r: f64) -> Play<'static> {
        Play {
            run: 1,
            uid,
            entry_ms: NOON + day * DAY + uid as i64 * 60_000,
            exit_ms: Some(NOON + day * DAY + uid as i64 * 60_000 + 30_000),
            r,
            one_r,
            path: &[],
        }
    }

    #[test]
    fn both_phases_are_passed_and_the_account_is_funded() {
        let plays = [
            trade(1, 0, 4.0, 1_000.0),
            trade(2, 1, 4.0, 1_000.0),
            trade(3, 2, 2.0, 1_000.0),
            trade(4, 3, 2.0, 1_000.0),
            trade(5, 4, 2.0, 1_000.0),
            trade(6, 7, 1.0, 1_000.0),
        ];
        let first = standing(100_000.0, &plays[..3], None);
        assert_eq!((first.phase, first.balance, first.trades), (Phase::Two, 100_000.0, 0));
        assert_eq!(first.passed[0].balance, 110_000.0);
        assert_eq!(first.passed[0].curve, [100_000.0, 104_000.0, 108_000.0, 110_000.0]);
        let funded = standing(100_000.0, &plays, None);
        assert_eq!((funded.phase, funded.passed.len(), funded.target()), (Phase::Funded, 2, None));
        // Stepped back, the pass is undone.
        assert_eq!(standing(100_000.0, &plays[..2], None).phase, Phase::One);
    }

    #[test]
    fn the_target_waits_for_three_profitable_days_and_for_open_trades() {
        let mut plays = vec![trade(1, 0, 6.0, 1_000.0), trade(2, 1, 5.0, 1_000.0)];
        let waiting = standing(100_000.0, &plays, None);
        assert_eq!((waiting.phase, waiting.target_reached(), waiting.profitable_days), (Phase::One, true, 2));
        // A day under 0.5% does not count.
        plays.push(trade(3, 2, 0.4, 1_000.0));
        assert_eq!(standing(100_000.0, &plays, None).profitable_days, 2);
        plays.push(Play { exit_ms: None, r: 0.0, ..trade(4, 3, 0.0, 1_000.0) });
        plays.push(trade(5, 3, 1.0, 1_000.0));
        assert_eq!(standing(100_000.0, &plays, None).phase, Phase::One, "one is still open");
        plays[3] = trade(4, 3, 0.0, 1_000.0);
        assert_eq!(standing(100_000.0, &plays, None).phase, Phase::Two);
    }

    #[test]
    fn five_percent_in_a_day_or_ten_in_all_end_it() {
        let day: Vec<Play> = (1..=5).map(|uid| trade(uid, 0, -1.0, 1_000.0)).collect();
        assert!(standing(100_000.0, &day[..4], None).failed.is_none());
        let failed = standing(100_000.0, &day, None).failed.unwrap();
        assert_eq!((failed.rule, failed.floor), (Rule::DailyLoss, 95_000.0));
        // The same loss over the days is not the day's, until the whole one is reached.
        let slow: Vec<Play> = (0..10).map(|day| trade(day as u64 + 1, day, -1.0, 1_000.0)).collect();
        assert!(standing(100_000.0, &slow[..9], None).failed.is_none());
        assert_eq!(standing(100_000.0, &slow, None).failed.unwrap().rule, Rule::MaxLoss);
    }

    #[test]
    fn a_new_day_begins_at_five_in_new_york() {
        let at = |uid: u64, hour: i64| Play {
            entry_ms: NOON + hour * HOUR,
            exit_ms: Some(NOON + hour * HOUR + 60_000),
            ..trade(uid, 0, -3.0, 1_000.0)
        };
        assert!(standing(100_000.0, &[at(1, 0), at(2, 4)], None).failed.is_some(), "16:00");
        let next = standing(100_000.0, &[at(1, 0), at(2, 5)], None);
        assert!(next.failed.is_none(), "17:00");
        assert_eq!(next.daily_floor, 97_000.0 * 0.95);
        // It begins with no trade in it too, and with another replay.
        let lost = [at(1, 0)];
        let used = |now| standing(100_000.0, &lost, now).daily_used();
        assert_eq!(used(Some((1, NOON + HOUR))), 3_000.0);
        assert_eq!(used(Some((1, NOON + 5 * HOUR))), 0.0);
        assert_eq!(used(Some((2, NOON + HOUR))), 0.0);
    }

    /// The equity counts, and a day begins from the higher of it and the balance.
    #[test]
    fn an_open_trade_counts_for_the_daily_loss() {
        let path = [
            Stretch(NOON, -0.1, 7.0),
            Stretch(NOON + 6 * HOUR, 1.6, 1.8),
        ];
        let play = Play { exit_ms: None, r: 1.8, path: &path, ..trade(1, 0, 0.0, 1_000.0) };
        let play = Play { entry_ms: NOON, ..play };
        let failed = standing(100_000.0, &[play], None).failed.unwrap();
        // 5% of 107,000 under it.
        assert!((failed.floor - 101_650.0).abs() < 1e-6);
        assert_eq!(failed.rule, Rule::DailyLoss);
    }

    #[test]
    fn goat_guard_halves_the_share_then_ends_a_funded_account() {
        let mut plays: Vec<Play> = (0..6).map(|day| trade(day as u64 + 1, day, 4.0, 1_000.0)).collect();
        plays.truncate(6);
        assert_eq!(standing(100_000.0, &plays, None).phase, Phase::Funded);
        let low = |day: i64| [Stretch(NOON + day * DAY, -1.0, -1.0)];
        let (first, second) = (low(7), low(8));
        let losing = |uid: u64, day: i64| Play { entry_ms: NOON + day * DAY, exit_ms: Some(NOON + day * DAY + HOUR), ..trade(uid, day, -1.0, 2_000.0) };
        plays.push(Play { path: &first, ..losing(7, 7) });
        let once = standing(100_000.0, &plays, None);
        assert_eq!((once.guard, once.share(), once.failed), (1, 0.5, None));
        plays.push(Play { path: &second, ..losing(8, 8) });
        assert_eq!(standing(100_000.0, &plays, None).failed.unwrap().rule, Rule::GoatGuard);
    }

    #[test]
    fn a_funded_day_keeps_four_thousand_at_most() {
        let mut plays: Vec<Play> = (0..6).map(|day| trade(day as u64 + 1, day, 4.0, 1_000.0)).collect();
        plays.push(trade(7, 7, 3.0, 1_000.0));
        plays.push(trade(8, 7, 3.0, 1_000.0));
        plays.push(trade(9, 7, -1.0, 1_000.0));
        let funded = standing(100_000.0, &plays, None);
        assert_eq!((funded.balance, funded.over_cap), (104_000.0, 1_000.0));
    }
}
