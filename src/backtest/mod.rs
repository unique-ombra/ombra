//! Custom build: the backtest, a system of its own beside the replay.
//!
//! While a replay runs, every long or short position drawn on its charts is a trade: it fills,
//! and hits its stop or target by itself as the bars are revealed, the way the
//! position alerts (ENTRY, then SL or TP) do live ([`trade`]). Closed trades go to the backtest's
//! own journal ([`journal`], a file apart from the app's database), and the dashboard
//! ([`ui::dashboard`]) works its statistics from them ([`stats`]), by session among others
//! ([`session`]). The app's own replay, drawings and alerts are only read, never changed. When a
//! replay ends, its trades are kept or discarded at the person's choice ([`Review`]). Every time a
//! trade closes (TP, SL, break-even) the replay pauses, a picture of its chart is saved and a sheet
//! asks for the strategy checklist ([`strategy`], [`ui::close`]); "Salva nel journal" files it.
//!
//! Every replay is played on an account, chosen as it starts ([`ui::start`]): a broker's with any
//! balance, a prop firm's challenge ([`prop`]) or a balance shared with a friend
//! ([`crate::service::shared_balance`]). The last two go on from one replay to the next.

pub mod insights;
pub mod journal;
pub mod language;
pub mod manage;
pub mod news;
pub mod prop;
pub mod session;
pub mod stats;
pub mod strategy;
pub mod trade;
pub mod ui;

use crate::model::drawings::synced::FIRST_ID;
use crate::model::forecast::position::{Side, TradeMark};
use crate::service::calendar_news;
use crate::service::notify::Notify;
use crate::service::shared_balance::Link;
use degenview_market_core::market::custom;
use crate::service::shared_balance::book;
use crate::service::shared_balance::room::{Code, MOST_OPEN, MOST_TESTED, Open, Share};
use degenview_market_core::Kline;
use journal::{FirstChecklist, Journal, PartialRecord, Room, Run, RunAccount, TradeRecord};
use prop::{Challenge, Failure, Passed, Phase, Play, Standing};
use std::collections::{HashSet, VecDeque};
use strategy::{ChecklistMark, Ticks};
use trade::{Checkpoint, Evaluation, Levels, ManualActions, Status};

/// A position drawing as the workspace sees it this frame.
#[derive(Clone, Debug)]
pub struct Observed {
    pub chart_id: u64,
    pub drawing_id: u64,
    pub symbol: String,
    pub timeframe: String,
    /// The length of the chart's bars: a drawing shown on several charts is played on the finest.
    pub bar_ms: i64,
    pub side: Side,
    pub levels: Levels,
    /// The newest bar open time the replay shows on this chart.
    pub cut_ms: i64,
    pub pip: f64,
    /// The chart does not show every bar up to the replay's moment: it is loading, or on a
    /// coarser timeframe whose bar holding the moment is not over. Its bars would set the trade
    /// back, so it is not played on them.
    pub frozen: bool,
}

/// A trade of the replay running now.
#[derive(Clone, Debug)]
pub struct Tracked {
    pub uid: u64,
    pub chart_id: u64,
    pub drawing_id: u64,
    pub symbol: String,
    pub timeframe: String,
    pub side: Side,
    /// The levels by the replay time they took effect (see [`trade::evaluate`]).
    pub changes: Vec<(i64, Levels)>,
    pub manual: ManualActions,
    pub pip: f64,
    pub cut_ms: i64,
    /// The replay's moment when it was last played (see [`BacktestState::observe`]).
    pub moment_ms: i64,
    /// Its chart does not show the bars up to the moment (see [`Observed::frozen`]): played
    /// again, and its buttons back, once it does.
    pub frozen: bool,
    pub evaluation: Evaluation,
    /// What 1R is worth in money, set as it fills: the risk chosen then on the balance of then.
    pub one_r: Option<f64>,
    /// Where it stood when it was drawn and each time its bars changed, oldest first: it is
    /// played on from the last.
    checkpoints: Vec<Checkpoint>,
    /// The bars it was last played on: their length and the moment they were played up to.
    played: Option<(i64, i64)>,
    /// The last of those bars, for the next checkpoint.
    recent: Vec<Kline>,
    /// The checklist ticked in the sheet when it closed; `None` until saved.
    pub checklist: Option<ChecklistMark>,
    /// The points ticked then, by title.
    pub checked: Vec<String>,
    /// What was ticked first, once it was ticked again.
    pub first_checklist: Option<FirstChecklist>,
    /// The picture of its chart as it closed.
    pub screenshot: Option<String>,
    /// Its close has raised the sheet (and the picture), so a re-render does not raise it again.
    pub asked: bool,
}

/// How much of the bars played is kept for the next checkpoint: a week's bar and a holiday.
const RECENT_MS: i64 = 9 * 86_400_000;

impl Tracked {
    fn new(seen: &Observed, moment_ms: i64) -> Self {
        Self {
            uid: new_uid(),
            chart_id: seen.chart_id,
            drawing_id: seen.drawing_id,
            symbol: seen.symbol.clone(),
            timeframe: seen.timeframe.clone(),
            side: seen.side,
            // Levels drawn now hold for the bars the replay has not shown yet, on any timeframe.
            changes: vec![(moment_ms - 1, seen.levels)],
            manual: ManualActions::default(),
            pip: seen.pip,
            cut_ms: seen.cut_ms,
            moment_ms,
            frozen: seen.frozen,
            evaluation: Evaluation::waiting(seen.levels),
            one_r: None,
            checkpoints: Vec::new(),
            played: None,
            recent: Vec::new(),
            checklist: None,
            checked: Vec::new(),
            first_checklist: None,
            screenshot: None,
            asked: false,
        }
    }

    /// Plays it up to its moment on `bars`, each `bar_ms` long.
    fn play(&mut self, bars: &[Kline], bar_ms: i64) {
        let moment = self.moment_ms;
        // A step back undoes the checkpoints after it, and what was played past it.
        let stepped_back = self.played.is_some_and(|(_, upto)| upto > moment);
        self.checkpoints.retain(|from| from.moment_ms <= moment);
        if let Some((length, upto)) = self.played
            && length != bar_ms
            && !stepped_back
            && self.checkpoints.last().is_some_and(|from| from.moment_ms < upto)
        {
            self.checkpoints.push(Checkpoint {
                moment_ms: upto,
                state: self.evaluation.clone(),
                seen: std::mem::take(&mut self.recent),
            });
        }
        let end = bars.partition_point(|bar| bar.open_time <= self.cut_ms);
        let moved = self.played != Some((bar_ms, moment));
        if self.recent.is_empty() || moved {
            let start = bars.partition_point(|bar| bar.open_time < moment - RECENT_MS).min(end);
            self.recent = bars[start..end].to_vec();
        }
        if self.checkpoints.is_empty() {
            self.checkpoints.push(Checkpoint {
                moment_ms: moment,
                state: Evaluation::waiting(self.levels()),
                seen: self.recent.clone(),
            });
        }
        self.played = Some((bar_ms, moment));
        let Some(from) = self.checkpoints.last() else {
            return;
        };
        let evaluation =
            trade::play(from, self.side, &self.changes, bars, self.cut_ms, &self.manual);
        // Without a step back a trade never goes back (closed to open, open to waiting): bars
        // that are missing for a moment, while their history is read again, do not undo it.
        if stepped_back || progress(&evaluation.status) >= progress(&self.evaluation.status) {
            self.evaluation = evaluation;
        }
    }

    /// The trade of the drawing `seen` shows: that chart's own, or one shared between charts.
    fn is_of(&self, seen: &Observed) -> bool {
        self.drawing_id == seen.drawing_id
            && (self.chart_id == seen.chart_id
                || (seen.drawing_id >= FIRST_ID && self.symbol == seen.symbol))
    }

    pub fn levels(&self) -> Levels {
        self.changes.last().map(|(_, levels)| *levels).unwrap_or(Levels {
            entry: 0.0,
            stop: 0.0,
            target: 0.0,
        })
    }

    /// It as a challenge sees it; `None` before it fills.
    fn as_play(&self, run: u64) -> Option<Play<'_>> {
        Some(Play {
            run,
            uid: self.uid,
            entry_ms: self.evaluation.fill_ms?,
            exit_ms: None,
            r: self.evaluation.r(self.side)?,
            one_r: self.one_r?,
            path: &self.evaluation.path,
        })
    }

    fn record(&self, run_id: u64, calendar: &[calendar_news::News]) -> Option<TradeRecord> {
        let Status::Closed { kind, at_ms, price } = self.evaluation.status else {
            return None;
        };
        let evaluation = &self.evaluation;
        let fill_ms = evaluation.fill_ms?;
        let r = evaluation.r(self.side)?;
        let moved = evaluation.move_in_price(self.side)?;
        let risk = evaluation.risk();
        let partials = evaluation
            .partials
            .iter()
            .map(|fill| PartialRecord {
                at_ms: fill.at_ms,
                price: fill.price,
                fraction: fill.fraction,
                r: (fill.price - evaluation.fill_price) * self.side.sign() / risk.max(f64::MIN_POSITIVE),
            })
            .collect();
        Some(TradeRecord {
            uid: self.uid,
            run_id,
            symbol: self.symbol.clone(),
            timeframe: self.timeframe.clone(),
            side: self.side,
            entry_ms: fill_ms,
            exit_ms: at_ms,
            entry: evaluation.fill_price,
            stop: evaluation.initial_stop,
            target: evaluation.target,
            exit: price,
            kind,
            r,
            pips: moved / self.pip.max(f64::MIN_POSITIVE),
            planned_rr: if risk > 0.0 {
                (evaluation.target - evaluation.fill_price).abs() / risk
            } else {
                0.0
            },
            mfe_r: evaluation.mfe_r,
            mae_r: evaluation.mae_r,
            session: session::session_at(fill_ms),
            break_even: evaluation.at_break_even,
            partials,
            checklist: self.checklist,
            checked: self.checked.clone(),
            first_checklist: self.first_checklist.clone(),
            screenshot: self.screenshot.clone(),
            news: news::around(
                calendar,
                &self.symbol,
                fill_ms,
                evaluation.fill_end_ms,
            ),
            one_r: self.one_r,
            path: Vec::new(),
            stop_moves: evaluation.stop_moves.clone(),
        })
    }
}

/// How far a trade has got: waiting (or invalid), open, closed.
fn progress(status: &Status) -> u8 {
    match status {
        Status::Waiting | Status::Invalid => 0,
        Status::Open => 1,
        Status::Closed { .. } => 2,
    }
}

/// What the balance bar asks of a trade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Close(u64),
    /// Close this share of the whole position now.
    Partial(u64, f64),
}

/// The simulated account in the replay running now ([`BacktestState::account`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Account {
    /// The balance it started with.
    pub start: f64,
    /// The balance now, from the closed trades.
    pub balance: f64,
    /// How far the closed trades have taken it from its start, in %.
    pub closed_percent: f64,
    /// What the open trades are worth now, in money, partials included; `None` with none open.
    pub open: Option<f64>,
    pub trades: usize,
    pub win_rate: Option<f64>,
}

/// The account picked for a replay.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Broker(f64),
    /// A new challenge of this size.
    NewChallenge(f64),
    Challenge(u64),
    /// A room, new or a friend's.
    Room(Code),
}

/// Something a challenge has come to, told once ([`ui::milestone`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Milestone {
    Passed { name: String, size: f64, passed: Passed },
    Funded { name: String, size: f64 },
    Failed { name: String, size: f64, phase: Phase, failure: Failure },
}

/// A replay that ended with trades: keep them under a name, or throw them away.
#[derive(Clone, Debug, PartialEq)]
pub struct Review {
    pub run_id: u64,
    pub name: String,
}

/// Says that a friend has just entered `trade`.
fn entered_text(trade: &Open) -> String {
    format!(
        "Your friend went {} on {}, risking {}",
        if trade.long { "long" } else { "short" },
        custom::shown(&trade.symbol),
        ui::widgets::money_text(trade.risk, false)
    )
}

fn new_uid() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_micros() as u64);
    // Never the same twice, even within one microsecond.
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(last + 1);
        match LAST.compare_exchange(last, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

/// The workspace's backtest: the replay run it follows, its trades and the journal.
pub struct BacktestState {
    pub journal: Journal,
    /// The run followed: its id, symbol and start.
    run: Option<(u64, String, i64)>,
    /// The run is new: the positions already drawn when it began are not its trades.
    fresh: bool,
    ignored: HashSet<(u64, u64)>,
    pub tracked: Vec<Tracked>,
    pub dashboard: ui::dashboard::DashboardState,
    /// The checklist's ticks in this window.
    pub ticks: Ticks,
    /// The strategy editor is open.
    pub editing_strategy: bool,
    /// A run that ended, waiting for "keep or discard".
    pub review: Option<Review>,
    /// Trades that closed and wait for their checklist, oldest first.
    pub closing: VecDeque<u64>,
    /// The trade whose checklist was put aside to look at the chart again: a strip over the charts
    /// keeps it waiting, ticks and all.
    aside: Option<u64>,
    /// Trades that closed this frame: (chart, trade), for their picture.
    just_closed: Vec<(u64, u64)>,
    /// The account of the replay that just started is being chosen.
    pub choosing: Option<ui::start::StartState>,
    /// The challenge's rules are shown.
    pub showing_rules: bool,
    /// The challenge being played, as its trades leave it.
    standing: Option<Standing>,
    /// The moment the replay has reached.
    moment_ms: Option<i64>,
    pub milestones: VecDeque<Milestone>,
    /// When the first of [`Self::milestones`] came up, on the frame clock.
    pub milestone_since: Option<f64>,
    /// The room of the shared balance being played.
    link: Option<Link>,
    /// What of my trades the room was last told ([`fingerprint`]).
    told_book: Option<u64>,
    /// The count of the friends' books last filed ([`Link::books_heard`]).
    filed_books: u64,
    /// The replay is to stop: something happened to the account.
    pause: bool,
}

impl Default for BacktestState {
    fn default() -> Self {
        let mut state = Self::with_journal(Journal::load());
        // A run left open when the app last closed is asked about once, in the first window.
        use std::sync::atomic::{AtomicBool, Ordering};
        static ASKED: AtomicBool = AtomicBool::new(false);
        if !ASKED.swap(true, Ordering::Relaxed) {
            state.review_left_over_runs();
        }
        state
    }
}

impl BacktestState {
    /// A state over `journal`, without reading the file (tests and pictures).
    pub fn with_journal(journal: Journal) -> Self {
        let mut ticks = Ticks::default();
        ticks.fit(&journal.strategy);
        Self {
            journal,
            run: None,
            fresh: false,
            ignored: HashSet::new(),
            tracked: Vec::new(),
            dashboard: ui::dashboard::DashboardState::default(),
            ticks,
            editing_strategy: false,
            review: None,
            closing: VecDeque::new(),
            aside: None,
            just_closed: Vec::new(),
            choosing: None,
            showing_rules: false,
            standing: None,
            moment_ms: None,
            milestones: VecDeque::new(),
            milestone_since: None,
            link: None,
            told_book: None,
            filed_books: 0,
            pause: false,
        }
    }

    /// Runs not kept from an earlier session: the newest with trades is asked about, the empty
    /// ones are dropped.
    fn review_left_over_runs(&mut self) {
        let open: Vec<u64> = self.journal.runs.iter().filter(|run| !run.saved).map(|run| run.id).collect();
        let mut changed = false;
        for id in &open {
            if self.journal.trades_of(*id).next().is_none() {
                self.journal.discard_run(*id);
                changed = true;
            } else if self.goes_on(*id) {
                self.keep_part(*id);
                changed = true;
            }
        }
        if let Some(run) = self.journal.runs.iter().filter(|run| !run.saved).max_by_key(|run| run.id) {
            self.review = Some(Review {
                run_id: run.id,
                name: run.label(),
            });
        }
        if changed {
            self.journal.save();
        }
    }

    /// The run `id` ended: asked about when it holds trades, else forgotten.
    fn ended(&mut self, id: u64) {
        self.note_reached(id);
        if self.journal.trades_of(id).next().is_some() && self.goes_on(id) {
            self.keep_part(id);
            self.journal.save();
        } else if self.journal.trades_of(id).next().is_some() {
            self.journal.save();
            let name = self.journal.run(id).map(Run::label).unwrap_or_default();
            self.review = Some(Review { run_id: id, name });
        } else {
            self.journal.discard_run(id);
            self.journal.save();
        }
    }

    /// Notes how far the replay of run `id` has got.
    fn note_reached(&mut self, id: u64) {
        if let Some(moment) = self.moment_ms
            && let Some(run) = self.journal.runs.iter_mut().find(|run| run.id == id)
        {
            run.end_ms = Some(moment.max(run.start_ms));
        }
    }

    /// Whether the account of run `id` lives on after it: a challenge or a shared balance. Its trades
    /// are part of the balance, so they are kept without asking.
    fn goes_on(&self, id: u64) -> bool {
        matches!(
            self.journal.run(id).and_then(|run| run.account.as_ref()),
            Some(RunAccount::Prop { .. } | RunAccount::Shared { .. })
        )
    }

    fn keep_part(&mut self, id: u64) {
        let Some(run) = self.journal.run(id) else {
            return;
        };
        let name = format!("{} · {}", self.account_name_of(run.account.as_ref()), run.label());
        self.journal.keep_run(id, &name);
    }

    /// Keeps or discards the run under review.
    pub fn settle_review(&mut self, keep: bool) {
        let Some(review) = self.review.take() else {
            return;
        };
        self.journal.refresh();
        if keep {
            self.journal.keep_run(review.run_id, &review.name);
        } else {
            self.journal.discard_run(review.run_id);
            if self.dashboard.run == Some(review.run_id) {
                self.dashboard.run = None;
            }
        }
        self.journal.save();
    }

    pub fn run_id(&self) -> Option<u64> {
        self.run.as_ref().map(|(id, _, _)| *id)
    }

    /// Follows the replay: `None` while none runs (its open trades are let go; closed ones stay
    /// in the journal), else its symbol and start. A new start is a new run.
    pub fn follow(&mut self, replay: Option<(&str, i64)>) {
        self.journal.refresh();
        let Some((symbol, start_ms)) = replay else {
            if let Some((id, _, _)) = self.run.take() {
                self.tracked.clear();
                self.ignored.clear();
                self.choosing = None;
                self.showing_rules = false;
                self.ended(id);
                self.stand();
            }
            return;
        };
        let same = self
            .run
            .as_ref()
            .is_some_and(|(_, s, start)| s == symbol && *start == start_ms);
        if same {
            return;
        }
        let mut account = self.offered_account();
        let mut asked = true;
        if let Some((previous, _, start)) = self.run.take() {
            // Another market from the same start goes on with the account it had.
            if start == start_ms
                && let Some(same) = self.journal.run(previous).and_then(|run| run.account.clone())
            {
                account = same;
                asked = false;
            }
            self.ended(previous);
        }
        self.begin_run(symbol, start_ms, account);
        if asked {
            self.choosing = Some(ui::start::StartState::of(self));
        }
    }

    fn begin_run(&mut self, symbol: &str, start_ms: i64, account: RunAccount) {
        let id = new_uid();
        self.run = Some((id, symbol.to_owned(), start_ms));
        self.fresh = true;
        self.ignored.clear();
        self.tracked.clear();
        self.journal.runs.push(Run {
            id,
            symbol: symbol.to_owned(),
            start_ms,
            name: String::new(),
            saved: false,
            account: Some(account),
            end_ms: None,
        });
        self.moment_ms = Some(start_ms);
        // Written at once: another window's save reloads every journal from the file, and a run
        // only in memory would be lost then.
        self.journal.save();
        self.stand();
    }

    /// The account to start on when none is chosen: the last one, while it can be gone on with.
    fn offered_account(&self) -> RunAccount {
        let last = self.journal.account.clone().filter(|account| match account {
            RunAccount::Broker { start } => *start > 0.0,
            RunAccount::Prop { challenge } => self
                .journal
                .challenge(*challenge)
                .is_some_and(|found| !found.closed && self.standing_of(found).failed.is_none()),
            RunAccount::Shared { room } => self.journal.room(room).is_some(),
        });
        last.unwrap_or(RunAccount::Broker { start: self.journal.settings.balance })
    }

    /// Plays the replay running now on the account of `choice`: from its next trade when it has
    /// none yet, else as a new backtest, the trades before staying with the account they were on.
    pub fn choose(&mut self, choice: Choice) {
        self.choosing = None;
        self.journal.refresh();
        let account = match choice {
            Choice::Broker(start) => {
                self.journal.settings.balance = start;
                RunAccount::Broker { start }
            }
            Choice::NewChallenge(size) => {
                let id = new_uid();
                self.journal.challenges.push(Challenge {
                    id,
                    size,
                    celebrated: 0,
                    told_failed: false,
                    closed: false,
                });
                RunAccount::Prop { challenge: id }
            }
            Choice::Challenge(id) => RunAccount::Prop { challenge: id },
            Choice::Room(code) => {
                let code = code.text();
                if self.journal.room(&code).is_none() {
                    self.journal.rooms.push(Room {
                        code: code.clone(),
                        me: new_uid() ^ random(),
                        seq: 0,
                        friends: Vec::new(),
                        books: Vec::new(),
                    });
                }
                RunAccount::Shared { room: code }
            }
        };
        self.journal.account = Some(account.clone());
        let Some((id, symbol, start_ms)) = self.run.clone() else {
            self.journal.save();
            return;
        };
        if self.journal.run(id).is_some_and(|run| run.account.as_ref() == Some(&account)) {
            self.journal.save();
        } else if self.journal.trades_of(id).next().is_none() && self.tracked.is_empty() {
            if let Some(run) = self.journal.runs.iter_mut().find(|run| run.id == id) {
                run.account = Some(account);
            }
            self.journal.save();
        } else {
            self.closing.clear();
            self.run = None;
            self.ended(id);
            self.begin_run(&symbol, start_ms, account);
        }
        self.stand();
    }

    /// The account of the replay running now.
    pub fn run_account(&self) -> Option<&RunAccount> {
        self.journal.run(self.run_id()?)?.account.as_ref()
    }

    pub fn account_name(&self) -> String {
        self.account_name_of(self.run_account())
    }

    fn account_name_of(&self, account: Option<&RunAccount>) -> String {
        match account {
            Some(RunAccount::Prop { challenge }) => {
                self.journal.challenge(*challenge).map_or_else(String::new, Challenge::name)
            }
            Some(RunAccount::Shared { .. }) => "With a friend".to_owned(),
            Some(RunAccount::Broker { .. }) | None => "Broker account".to_owned(),
        }
    }

    /// Where `challenge` stands from the trades filed.
    pub fn standing_of(&self, challenge: &Challenge) -> Standing {
        let account = RunAccount::Prop { challenge: challenge.id };
        let plays: Vec<Play> = self.journal.trades_on(&account).filter_map(filed_play).collect();
        prop::standing(challenge.size, &plays, None)
    }

    /// The challenge being played, the trades open now included.
    pub fn standing(&self) -> Option<&Standing> {
        self.standing.as_ref()
    }

    /// Works out again where the challenge being played stands, and what it has come to.
    fn stand(&mut self) {
        let challenge = match self.run_account() {
            Some(RunAccount::Prop { challenge }) => self.journal.challenge(*challenge).cloned(),
            _ => None,
        };
        let (Some(run), Some(challenge)) = (self.run_id(), challenge) else {
            self.standing = None;
            return;
        };
        let account = RunAccount::Prop { challenge: challenge.id };
        let mut plays: Vec<Play> = self.journal.trades_on(&account).filter_map(filed_play).collect();
        plays.extend(
            self.tracked
                .iter()
                .filter(|trade| trade.evaluation.status == Status::Open)
                .filter_map(|trade| trade.as_play(run)),
        );
        let now = self.moment_ms.map(|moment| (run, moment));
        let standing = prop::standing(challenge.size, &plays, now);
        self.tell(&challenge, &standing);
        self.standing = Some(standing);
    }

    /// Raises the screens of the phases passed, or of the failure, not told yet. One taken back by
    /// a step back is told again when it comes again.
    fn tell(&mut self, challenge: &Challenge, standing: &Standing) {
        let mut told = challenge.clone();
        let (name, size) = (challenge.name(), challenge.size);
        for passed in standing.passed.iter().skip(told.celebrated) {
            self.milestones.push_back(Milestone::Passed { name: name.clone(), size, passed: passed.clone() });
            if passed.phase == Phase::Two {
                self.milestones.push_back(Milestone::Funded { name: name.clone(), size });
            }
            self.pause = true;
        }
        if standing.passed.len() < told.celebrated {
            self.milestones.clear();
        }
        told.celebrated = standing.passed.len();
        match standing.failed {
            Some(failure) if !told.told_failed => {
                told.told_failed = true;
                self.milestones.push_back(Milestone::Failed { name, size, phase: standing.phase, failure });
                self.pause = true;
            }
            None if told.told_failed => {
                told.told_failed = false;
                self.milestones.retain(|milestone| !matches!(milestone, Milestone::Failed { .. }));
            }
            _ => {}
        }
        if told != *challenge
            && let Some(kept) = self.journal.challenges.iter_mut().find(|kept| kept.id == told.id)
        {
            *kept = told;
            self.journal.save();
        }
    }

    /// The replay is to stop now.
    pub fn take_pause(&mut self) -> bool {
        std::mem::take(&mut self.pause)
    }

    /// Puts challenge `id` away: it is no longer offered. Its trades stay.
    pub fn put_away(&mut self, id: u64) {
        self.journal.refresh();
        if let Some(challenge) = self.journal.challenges.iter_mut().find(|found| found.id == id) {
            challenge.closed = true;
            self.journal.save();
        }
    }

    /// Keeps up with the friend of a shared balance: enters and leaves its room with the replay,
    /// tells it what my trades made and takes in theirs. What to say to the person, when a friend's
    /// trade changed the balance.
    pub fn meet(&mut self, notify: impl FnOnce() -> Notify) -> Option<String> {
        let code = match self.run_account() {
            Some(RunAccount::Shared { room }) => room.clone(),
            _ => {
                self.link = None;
                return None;
            }
        };
        let mine = self.my_net(&code);
        let open = self.my_open();
        let account = RunAccount::Shared { room: code.clone() };
        let mut tested = stats::joined(self.journal.played(|run| run.account.as_ref() == Some(&account)));
        tested.drain(..tested.len().saturating_sub(MOST_TESTED));
        let risk = self.journal.settings.risk_percent;
        let print = fingerprint(self.journal.trades_on(&account));
        let index = self.journal.rooms.iter().position(|room| room.code == code)?;
        let room = &mut self.journal.rooms[index];
        let entered = self.link.as_ref().is_none_or(|link| link.code.text() != code);
        if entered {
            self.link = Some(Link::open(&Code::parse(&code)?, room.me, notify()));
            self.told_book = None;
            self.filed_books = 0;
        }
        let link = self.link.as_ref()?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        let mut share = Share {
            from: room.me,
            seq: room.seq,
            net: mine.0,
            trades: mine.1,
            open: Some(open),
            tested: Some(tested),
            risk: Some(risk),
        };
        if entered || link.is_news(&share) {
            // Later than the last one, even with the clock set back.
            room.seq = now.max(room.seq + 1);
            share.seq = room.seq;
            link.say(share);
        }
        let me = room.me;
        if self.told_book != Some(print) {
            self.told_book = Some(print);
            // Newer than the last told, even with the clock set back.
            room.seq = now.max(room.seq + 1);
            let seq = room.seq;
            let trades: Vec<&TradeRecord> = self.journal.trades_on(&account).collect();
            link.tell_book(book::pages(me, seq, &trades));
        }
        let room = &mut self.journal.rooms[index];
        let heard = link.books_heard();
        let mut filed = false;
        if self.filed_books != heard {
            self.filed_books = heard;
            for (from, trades) in link.books() {
                filed |= room.file_book(from, trades);
            }
        }
        let (before, known) = (room.friends_net(), !room.friends.is_empty());
        let mut changed = false;
        let present = link.present();
        let mut entries = Vec::new();
        for share in link.shares() {
            // What the relay kept of one who is away is not news.
            if present.contains(&share.from) {
                let before = room.friends.iter().find(|friend| friend.from == share.from);
                let was_in = before.and_then(|friend| friend.open.as_deref()).unwrap_or_default();
                entries.extend(
                    share
                        .open
                        .iter()
                        .flatten()
                        .filter(|trade| !was_in.iter().any(|old| old.is_same(trade)))
                        .map(entered_text),
                );
            }
            match room.friends.iter_mut().find(|friend| friend.from == share.from) {
                Some(friend) if share.seq > friend.seq => {
                    changed |= (friend.net, friend.trades) != (share.net, share.trades);
                    *friend = share;
                }
                Some(_) => {}
                None => {
                    room.friends.push(share);
                    changed = true;
                }
            }
        }
        let mut said = Vec::new();
        let made = room.friends_net() - before;
        if changed || filed {
            self.journal.save();
        }
        if changed {
            said.push(if known {
                format!("Your friend: {}", ui::widgets::money_text(made, true))
            } else {
                "Your friend is in the room: the balance is now shared".to_owned()
            });
        }
        said.extend(entries);
        (!said.is_empty()).then(|| said.join(" · "))
    }

    /// The trades I am in now, as the room is told of them.
    fn my_open(&self) -> Vec<Open> {
        let round = |value: f64| (value * 100.0).round() / 100.0;
        self.tracked
            .iter()
            .filter(|trade| trade.evaluation.status == Status::Open)
            .filter_map(|trade| {
                let one_r = trade.one_r?;
                let r = trade.evaluation.r(trade.side)? - trade.evaluation.taken_r(trade.side);
                Some(Open {
                    symbol: trade.symbol.clone(),
                    long: trade.side == Side::Long,
                    entry: trade.evaluation.fill_price,
                    risk: round(one_r),
                    r: round(r),
                    worth: round(r * one_r),
                })
            })
            .take(MOST_OPEN)
            .collect()
    }

    /// The trades the friends in the room now are in; `None` when nobody is there, `Some(None)` when
    /// the app of who is does not say.
    pub fn friends_open(&self) -> Option<Option<Vec<&Open>>> {
        let (room, ..) = self.room_now()?;
        let present = self.link.as_ref()?.present();
        let here: Vec<&Share> = room.friends.iter().filter(|friend| present.contains(&friend.from)).collect();
        if here.is_empty() {
            return None;
        }
        let known = here.iter().any(|friend| friend.open.is_some());
        Some(known.then(|| here.iter().filter_map(|friend| friend.open.as_ref()).flatten().collect()))
    }

    /// What my trades made of the shared balance of `code`, and how many they are.
    fn my_net(&self, code: &str) -> (f64, u32) {
        let account = RunAccount::Shared { room: code.to_owned() };
        self.journal
            .trades_on(&account)
            .fold((0.0, 0), |(net, count), trade| (net + trade.r * trade.one_r.unwrap_or(0.0), count + 1))
    }

    /// The room being played in: its code, whether it is reached and the friends there now.
    pub fn room_now(&self) -> Option<(&Room, bool, usize)> {
        let Some(RunAccount::Shared { room }) = self.run_account() else {
            return None;
        };
        let (up, present) = self.link.as_ref().map_or((false, 0), |link| (link.is_up(), link.present().len()));
        Some((self.journal.room(room)?, up, present))
    }

    /// Plays every position of the run over its chart's bars and files what closed.
    /// `moment_ms` is the moment the replay has reached (when the bar it stands on is over): it
    /// only goes back when the replay is stepped back, never with a change of timeframe, so what
    /// was done after it is undone then and only then. `present` are the charts that show their
    /// market's drawings now, with that market: a trade whose drawing is missing from one of them
    /// was deleted. A chart still loading, or switched to another market, deletes nothing.
    pub fn observe<'a>(
        &mut self,
        mut observed: Vec<Observed>,
        moment_ms: i64,
        present: &[(u64, String)],
        bars_of: impl Fn(u64) -> Option<&'a [Kline]>,
    ) {
        let Some(run_id) = self.run_id() else {
            return;
        };
        self.moment_ms = Some(moment_ms);
        self.note_reached(run_id);
        if std::mem::take(&mut self.fresh) {
            self.ignored = observed
                .iter()
                .map(|seen| (seen.chart_id, seen.drawing_id))
                .collect();
        }
        observed.retain(|seen| {
            // A shared drawing let go on one chart is let go on all of them.
            !self.ignored.iter().any(|(chart, drawing)| {
                *drawing == seen.drawing_id && (*chart == seen.chart_id || *drawing >= FIRST_ID)
            })
        });
        // One position shown on several charts (a shared drawing) is one trade, on the finest
        // bars that show the moment.
        observed.sort_by_key(|seen| (seen.frozen, seen.bar_ms));
        let mut kept: Vec<Observed> = Vec::new();
        for seen in observed {
            let twin = kept.iter().any(|other| {
                other.drawing_id == seen.drawing_id
                    && other.symbol == seen.symbol
                    && (seen.drawing_id >= FIRST_ID
                        || (other.side == seen.side && other.levels.same_as(&seen.levels)))
            });
            if !twin {
                kept.push(seen);
            }
        }
        let mut changed = false;
        // Trades whose drawing is gone from a chart that shows its market: the position was
        // deleted. One that had not closed is let go with it; a closed one is a trade that was
        // taken and stays in the statistics (only the dashboard takes it out), and its drawing,
        // brought back by an undo, is not played again.
        let gone: Vec<u64> = self
            .tracked
            .iter()
            .filter(|trade| {
                present
                    .iter()
                    .any(|(chart, symbol)| *chart == trade.chart_id && *symbol == trade.symbol)
                    && !kept.iter().any(|seen| trade.is_of(seen))
            })
            .map(|trade| trade.uid)
            .collect();
        for trade in self.tracked.iter().filter(|trade| gone.contains(&trade.uid)) {
            if matches!(trade.evaluation.status, Status::Closed { .. }) {
                self.ignored.insert((trade.chart_id, trade.drawing_id));
            } else {
                changed |= self.journal.remove(trade.uid);
                self.closing.retain(|closing| *closing != trade.uid);
            }
        }
        self.tracked.retain(|trade| !gone.contains(&trade.uid));
        let calendar = calendar_news::all();
        let stamp = moment_ms - 1;
        let mut played: Vec<u64> = Vec::new();
        for seen in kept {
            let index = match self.tracked.iter().position(|trade| trade.is_of(&seen)) {
                Some(index) => index,
                None => {
                    // A new position: its checklist is asked for when it closes.
                    self.tracked.push(Tracked::new(&seen, moment_ms));
                    self.tracked.len() - 1
                }
            };
            let trade = &mut self.tracked[index];
            // A step back undoes what happened after it, the person's own moves included.
            if trade.changes.first().is_some_and(|(at, _)| *at >= moment_ms) {
                trade.changes = vec![(stamp, seen.levels)];
            } else {
                trade.changes.retain(|(at, _)| *at < moment_ms);
            }
            trade.manual.close = trade.manual.close.filter(|(at, _)| *at < moment_ms);
            trade.manual.partials.retain(|(at, _, _)| *at < moment_ms);
            if !trade.levels().same_as(&seen.levels) {
                match trade.changes.last_mut() {
                    Some((at, levels)) if *at == stamp => *levels = seen.levels,
                    _ => trade.changes.push((stamp, seen.levels)),
                }
            }
            // Shared between charts, it is played on the finest that shows the moment.
            trade.chart_id = seen.chart_id;
            trade.side = seen.side;
            trade.pip = seen.pip;
            trade.moment_ms = moment_ms;
            trade.frozen = seen.frozen;
            if seen.frozen {
                // Played again once its chart shows the moment.
                continue;
            }
            trade.symbol = seen.symbol;
            trade.timeframe = seen.timeframe;
            trade.cut_ms = seen.cut_ms;
            let bars = bars_of(seen.chart_id).unwrap_or(&[]);
            trade.play(bars, seen.bar_ms);
            played.push(trade.uid);
        }
        // In the order they closed: what each is worth is told by the balance the ones before left.
        let ended = |trade: &Tracked| match trade.evaluation.status {
            Status::Closed { at_ms, .. } => at_ms,
            _ => i64::MAX,
        };
        let mut order: Vec<(i64, i64, usize)> = self
            .tracked
            .iter()
            .enumerate()
            .filter(|(_, trade)| played.contains(&trade.uid))
            .map(|(index, trade)| (ended(trade), trade.evaluation.fill_ms.unwrap_or(i64::MAX), index))
            .collect();
        order.sort_unstable();
        let is_prop = matches!(self.run_account(), Some(RunAccount::Prop { .. }));
        for (_, _, index) in order {
            if self.tracked[index].evaluation.fill_ms.is_none() {
                self.tracked[index].one_r = None;
            } else if self.tracked[index].one_r.is_none() {
                if is_prop {
                    self.stand();
                }
                let risk = self.journal.settings.risk_percent / 100.0;
                self.tracked[index].one_r = Some(self.account().balance.max(0.0) * risk);
            }
            let trade = &mut self.tracked[index];
            let closed = matches!(trade.evaluation.status, Status::Closed { .. });
            if closed && !trade.asked {
                // Just closed: a picture, and the sheet that asks for the checklist.
                trade.asked = true;
                self.just_closed.push((trade.chart_id, trade.uid));
                if !self.closing.contains(&trade.uid) {
                    self.closing.push_back(trade.uid);
                }
            } else if !closed && trade.asked && trade.checklist.is_none() {
                // A step back opened it again before its checklist was saved: asked again later.
                trade.asked = false;
                self.closing.retain(|uid| *uid != trade.uid);
            }
            changed |= match trade.record(run_id, &calendar) {
                Some(mut record) => {
                    if is_prop {
                        record.path.clone_from(&trade.evaluation.path);
                    }
                    self.journal.upsert(record)
                }
                None => self.journal.remove(trade.uid),
            };
        }
        if changed {
            self.journal.save();
        }
        self.stand();
    }

    /// The language the coach speaks.
    pub fn language(&self) -> language::Language {
        self.journal.settings.coach_language.unwrap_or_default()
    }

    pub fn speak(&mut self, language: language::Language) {
        self.journal.refresh();
        self.journal.settings.coach_language = Some(language);
        self.journal.save();
    }

    /// Clears every trade and saved backtest (from the dashboard), their pictures too. The
    /// positions of the replay running now are let go, so they do not come back.
    pub fn reset_history(&mut self) {
        self.journal.refresh();
        let uids: Vec<u64> = self.journal.trades.iter().map(|trade| trade.uid).collect();
        for uid in uids {
            self.journal.delete(uid);
        }
        self.journal.runs.retain(|run| !run.saved);
        for trade in &self.tracked {
            self.ignored.insert((trade.chart_id, trade.drawing_id));
        }
        self.tracked.clear();
        self.closing.clear();
        // Challenges without their trades would be new ones: only the one being played stays.
        let playing = self.run_account().cloned();
        self.journal
            .challenges
            .retain(|challenge| playing == Some(RunAccount::Prop { challenge: challenge.id }));
        self.journal.save();
        self.stand();
    }

    /// Takes a trade out of the backtest for good (from the dashboard): its record and picture,
    /// and, if it belongs to the replay running now, its position, which is no longer played.
    pub fn delete_trade(&mut self, uid: u64) {
        self.journal.refresh();
        let removed = self.journal.delete(uid);
        if let Some(trade) = self.tracked.iter().find(|trade| trade.uid == uid) {
            self.ignored.insert((trade.chart_id, trade.drawing_id));
        }
        self.tracked.retain(|trade| trade.uid != uid);
        self.closing.retain(|closing| *closing != uid);
        if removed {
            self.journal.save();
        }
        self.stand();
    }

    /// How the trades stand, for the positions drawn on chart `chart_id` showing `symbol`.
    pub fn marks_on(&self, chart_id: u64, symbol: &str) -> Vec<TradeMark> {
        // On the balance the bar shows, so the trade's money and the bar's agree.
        let balance = self.account().balance;
        let risk = self.journal.settings.risk_percent;
        self.tracked
            .iter()
            .filter(|trade| {
                trade.symbol == symbol && (trade.chart_id == chart_id || trade.drawing_id >= FIRST_ID)
            })
            .filter_map(|trade| ui::mark::mark(trade, balance, risk))
            .collect()
    }

    /// The trades that closed since the last call, as (chart, trade): their picture is due.
    pub fn take_just_closed(&mut self) -> Vec<(u64, u64)> {
        std::mem::take(&mut self.just_closed)
    }

    /// Notes the picture `name` of trade `uid`.
    pub fn set_screenshot(&mut self, uid: u64, name: &str) {
        if let Some(trade) = self.tracked.iter_mut().find(|trade| trade.uid == uid) {
            trade.screenshot = Some(name.to_owned());
        }
        if let Some(record) = self.journal.trades.iter_mut().find(|trade| trade.uid == uid) {
            record.screenshot = Some(name.to_owned());
            self.journal.save();
        }
    }

    /// The trade whose checklist is asked for now; ones no longer in the journal (stepped back
    /// over, discarded) are let go.
    pub fn closing_now(&mut self) -> Option<TradeRecord> {
        while let Some(uid) = self.closing.front().copied() {
            if let Some(record) = self.journal.trades.iter().find(|trade| trade.uid == uid) {
                return Some(record.clone());
            }
            self.closing.pop_front();
        }
        None
    }

    /// Puts the checklist asked for now out of the way, to study the chart before ticking it.
    pub fn put_close_aside(&mut self) {
        self.aside = self.closing.front().copied();
    }

    /// Asks for the checklist that was put aside again.
    pub fn resume_close(&mut self) {
        self.aside = None;
    }

    /// Whether the checklist asked for now waits aside. A trade stepped back over is asked about
    /// afresh when it closes again, and a replay that ended asks for all of them at once.
    pub fn close_is_aside(&mut self) -> bool {
        if self.aside != self.closing.front().copied() || self.review.is_some() {
            self.aside = None;
        }
        self.aside.is_some()
    }

    /// Files the checklist ticked for the trade asked about now, and makes the ticks ready for
    /// the next one.
    pub fn save_close(&mut self) {
        let Some(uid) = self.closing.pop_front() else {
            return;
        };
        self.journal.refresh();
        self.ticks.fit(&self.journal.strategy);
        let mark = self.ticks.mark();
        let checked: Vec<String> = self
            .journal
            .strategy
            .items
            .iter()
            .enumerate()
            .filter(|(index, _)| self.ticks.is_checked(*index))
            .map(|(_, item)| item.title.clone())
            .collect();
        self.ticks.reset();
        if let Some(trade) = self.tracked.iter_mut().find(|trade| trade.uid == uid) {
            trade.checklist = Some(mark);
            trade.checked = checked.clone();
        }
        if let Some(record) = self.journal.trades.iter_mut().find(|trade| trade.uid == uid) {
            record.checklist = Some(mark);
            record.checked = checked;
            self.journal.save();
        }
    }

    /// Ticks or unticks the point called `title` on a trade filed before, now that it is seen again.
    /// What the replay's own checklist said is kept beside it.
    pub fn tick_again(&mut self, uid: u64, title: &str) {
        self.journal.refresh();
        let points: Vec<String> = self.journal.strategy.items.iter().map(|item| item.title.clone()).collect();
        let Some(record) = self.journal.trades.iter_mut().find(|trade| trade.uid == uid) else {
            return;
        };
        if record.first_checklist.is_none()
            && let Some(mark) = record.checklist
        {
            record.first_checklist = Some(FirstChecklist { mark, checked: record.checked.clone() });
        }
        match record.checked.iter().position(|one| one == title) {
            Some(index) => {
                record.checked.remove(index);
            }
            None => record.checked.push(title.to_owned()),
        }
        let count = |number: usize| number.min(u8::MAX as usize) as u8;
        record.checklist = Some(ChecklistMark {
            done: count(points.iter().filter(|point| record.checked.contains(point)).count()),
            of: count(points.len()),
        });
        // Back to what it was: there is nothing to compare.
        if let Some(first) = &record.first_checklist
            && Some(first.mark) == record.checklist
            && first.checked.len() == record.checked.len()
            && first.checked.iter().all(|one| record.checked.contains(one))
        {
            record.first_checklist = None;
        }
        // The replay running now files its trades again as it goes on.
        if let Some(trade) = self.tracked.iter_mut().find(|trade| trade.uid == uid) {
            trade.checklist = record.checklist;
            trade.checked.clone_from(&record.checked);
            trade.first_checklist.clone_from(&record.first_checklist);
        }
        self.journal.save();
    }

    /// The simulated account in the replay running now: what the closed trades made of the starting
    /// balance, and what the open ones are worth at the last close.
    pub fn account(&self) -> Account {
        let risk = self.journal.settings.risk_percent;
        let mut closed: Vec<&TradeRecord> = match self.run_account() {
            // A shared balance holds every replay played on it.
            Some(account @ RunAccount::Shared { .. }) => self.journal.trades_on(account).collect(),
            _ => self.run_id().map(|id| self.journal.trades_of(id).collect()).unwrap_or_default(),
        };
        closed.sort_by_key(|trade| (trade.exit_ms, trade.uid));
        let summary = stats::summary(&closed, risk);
        let start = self.run_id().map_or(self.journal.settings.balance, |id| self.journal.start_of(id));
        let friends = self.room_now().map_or(0.0, |(room, _, _)| room.friends_net());
        let mine = closed.iter().fold(start, |balance, trade| {
            balance + trade.r * trade.one_r.unwrap_or(balance * risk / 100.0)
        });
        let mut account = Account {
            start,
            balance: mine + friends,
            closed_percent: 0.0,
            open: None,
            trades: summary.trades,
            win_rate: summary.win_rate,
        };
        if let Some(standing) = &self.standing {
            account.balance = standing.balance;
            account.trades = standing.trades;
            account.win_rate = standing.win_rate();
        }
        account.closed_percent = (account.balance / start - 1.0) * 100.0;
        let open: Vec<f64> = self
            .tracked
            .iter()
            .filter(|trade| trade.evaluation.status == Status::Open)
            .filter_map(|trade| {
                let one_r = trade.one_r.unwrap_or(account.balance * risk / 100.0);
                Some(trade.evaluation.r(trade.side)? * one_r)
            })
            .collect();
        account.open = (!open.is_empty()).then(|| open.iter().sum());
        account
    }

    /// Closes a trade at the last close the replay shows.
    pub fn close(&mut self, uid: u64) {
        if let Some(trade) = self.tracked.iter_mut().find(|trade| trade.uid == uid)
            && trade.evaluation.status == Status::Open
            && !trade.frozen
        {
            trade.manual.close = Some((trade.moment_ms - 1, trade.evaluation.last_close));
        }
    }

    /// Closes `fraction` of the whole position at the last close the replay shows.
    pub fn partial(&mut self, uid: u64, fraction: f64) {
        if let Some(trade) = self.tracked.iter_mut().find(|trade| trade.uid == uid)
            && trade.evaluation.status == Status::Open
            && !trade.frozen
            && trade.evaluation.remaining() > fraction + 1e-9
        {
            trade
                .manual
                .partials
                .push((trade.moment_ms - 1, trade.evaluation.last_close, fraction));
        }
    }

    pub fn save_settings(&mut self) {
        self.journal.save();
    }
}

/// Differs when any of `trades` does in what a friend is told of it. Cheap: it is asked every frame.
fn fingerprint<'a>(trades: impl Iterator<Item = &'a TradeRecord>) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    for trade in trades {
        (trade.uid, trade.entry_ms, trade.exit_ms, trade.r.to_bits(), &trade.checked).hash(&mut hasher);
        (trade.stop.to_bits(), trade.target.to_bits(), trade.partials.len(), trade.stop_moves.len()).hash(&mut hasher);
        trade.checklist.map(|mark| (mark.done, mark.of)).hash(&mut hasher);
    }
    hasher.finish()
}

/// A filed trade as a challenge sees it.
fn filed_play(trade: &TradeRecord) -> Option<Play<'_>> {
    Some(Play {
        run: trade.run_id,
        uid: trade.uid,
        entry_ms: trade.entry_ms,
        exit_ms: Some(trade.exit_ms),
        r: trade.r,
        one_r: trade.one_r?,
        path: &trade.path,
    })
}

fn random() -> u64 {
    let mut bytes = [0; 8];
    // Without random numbers the time alone tells two people apart.
    let _ = getrandom::fill(&mut bytes);
    u64::from_be_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backtest::session::Session;
    use crate::backtest::trade::ExitKind;
    use crate::model::forecast::position::Side;

    fn trade_in(run_id: u64) -> TradeRecord {
        TradeRecord {
            uid: new_uid(),
            run_id,
            symbol: "GOLD_PRO".into(),
            timeframe: "15m".into(),
            side: Side::Long,
            entry_ms: 1_000,
            exit_ms: 2_000,
            entry: 100.0,
            stop: 99.0,
            target: 102.0,
            exit: 102.0,
            kind: ExitKind::Target,
            r: 2.0,
            pips: 20.0,
            planned_rr: 2.0,
            mfe_r: 2.0,
            mae_r: 0.0,
            session: Session::London,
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

    /// One frame of the replay standing on the bar opening at `cut` (one-minute bars, so its
    /// moment is a bar later), on chart 1 showing GOLD_PRO.
    fn play(state: &mut BacktestState, cut: i64, observed: Vec<Observed>, bars: &[Kline]) {
        state.observe(observed, cut + 60, &[(1, "GOLD_PRO".to_owned())], |_| Some(bars));
    }

    fn seen(cut_ms: i64) -> Observed {
        Observed {
            chart_id: 1,
            drawing_id: 9,
            symbol: "GOLD_PRO".into(),
            timeframe: "1m".into(),
            bar_ms: 60_000,
            side: Side::Long,
            levels: Levels {
                entry: 100.0,
                stop: 95.0,
                target: 110.0,
            },
            cut_ms,
            pip: 0.1,
            frozen: false,
        }
    }

    /// A trade that closes raises the checklist sheet once and asks for its picture; "Salva nel
    /// journal" files the ticked points, which a step back and forth keeps.
    #[test]
    fn a_closed_trade_asks_for_its_checklist_once() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 107.0, 100.5, 106.0),
            bar(3, 106.0, 111.0, 105.0, 110.5),
        ];
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 120, vec![seen(120)], &bars);
        assert!(state.closing_now().is_none(), "still open");
        play(&mut state, 180, vec![seen(180)], &bars);
        let closed = state.take_just_closed();
        assert_eq!(closed.len(), 1);
        let uid = closed[0].1;
        assert_eq!(state.closing_now().map(|trade| trade.uid), Some(uid));
        state.set_screenshot(uid, "x.png");
        play(&mut state, 180, vec![seen(180)], &bars);
        assert!(state.take_just_closed().is_empty(), "asked once");

        state.ticks.toggle(0);
        state.ticks.toggle(3);
        state.save_close();
        assert!(state.closing_now().is_none());
        assert_eq!(state.ticks.done(), 0, "ready for the next trade");
        let record = state.journal.trades.iter().find(|trade| trade.uid == uid).unwrap();
        assert_eq!(record.checklist, Some(ChecklistMark { done: 2, of: 5 }));
        assert_eq!(record.checked, vec!["Clear directional bias".to_owned(), "M15 key level inside H4".to_owned()]);
        assert_eq!(record.screenshot.as_deref(), Some("x.png"));

        // Back over the close and forward again: no new sheet, the checklist stays.
        play(&mut state, 120, vec![seen(120)], &bars);
        play(&mut state, 180, vec![seen(180)], &bars);
        assert!(state.take_just_closed().is_empty());
        let record = state.journal.trades.iter().find(|trade| trade.uid == uid).unwrap();
        assert_eq!(record.checklist, Some(ChecklistMark { done: 2, of: 5 }));
    }

    /// Ticked again afterwards, a trade keeps what the replay said until it says the same again.
    #[test]
    fn a_checklist_ticked_again_keeps_the_first_one_beside() {
        let mut journal = Journal::default();
        let mut trade = trade_in(1);
        let point = journal.strategy.items[0].title.clone();
        let filed = Some(ChecklistMark { done: 1, of: 5 });
        (trade.checklist, trade.checked) = (filed, vec![point.clone()]);
        let uid = trade.uid;
        journal.trades.push(trade);
        let mut state = BacktestState::with_journal(journal);
        state.tick_again(uid, &point);
        let record = &state.journal.trades[0];
        assert_eq!((record.checklist, record.checked.len()), (Some(ChecklistMark { done: 0, of: 5 }), 0));
        assert_eq!(record.first_checklist, Some(FirstChecklist { mark: filed.unwrap(), checked: vec![point.clone()] }));
        state.tick_again(uid, &point);
        let record = &state.journal.trades[0];
        assert_eq!((record.checklist, &record.first_checklist), (filed, &None));
    }

    /// The checklist can be put aside to look at the chart: it waits with its ticks, files nothing,
    /// and comes back when asked, when the close is played again or when the replay ends.
    #[test]
    fn a_checklist_put_aside_waits_with_its_ticks() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 107.0, 100.5, 106.0),
            bar(3, 106.0, 111.0, 105.0, 110.5),
        ];
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 180, vec![seen(180)], &bars);
        assert!(!state.close_is_aside());
        state.ticks.toggle(1);
        state.put_close_aside();
        play(&mut state, 180, vec![seen(180)], &bars);
        assert!(state.close_is_aside());
        let uid = state.closing_now().expect("still waiting").uid;
        let record = |state: &BacktestState| {
            state.journal.trades.iter().find(|trade| trade.uid == uid).unwrap().checklist
        };
        assert_eq!(record(&state), None, "nothing is filed by looking away");
        state.resume_close();
        assert!(!state.close_is_aside());
        assert_eq!(state.ticks.done(), 1, "the ticks are where they were");
        state.put_close_aside();
        play(&mut state, 120, vec![seen(120)], &bars);
        assert!(!state.close_is_aside(), "the close was undone");
        play(&mut state, 180, vec![seen(180)], &bars);
        assert!(!state.close_is_aside(), "and is asked about afresh");
        state.ticks.toggle(1);
        state.save_close();
        assert_eq!(record(&state).map(|mark| mark.of), Some(5));
    }

    /// A close stepped back over before its checklist was saved is asked about again.
    #[test]
    fn a_close_undone_before_saving_is_asked_again() {
        let bars = [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 107.0, 100.5, 106.0),
            bar(3, 106.0, 111.0, 105.0, 110.5),
        ];
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 180, vec![seen(180)], &bars);
        assert_eq!(state.take_just_closed().len(), 1);
        play(&mut state, 120, vec![seen(120)], &bars);
        assert!(state.closing_now().is_none(), "the sheet goes with the close");
        play(&mut state, 180, vec![seen(180)], &bars);
        assert_eq!(state.take_just_closed().len(), 1);
        assert!(state.closing_now().is_some());
    }

    /// A replay that ends with trades asks whether to keep them; one without is forgotten.
    #[test]
    fn a_finished_backtest_is_kept_under_a_name_or_discarded() {
        let mut state = BacktestState::with_journal(Journal::default());

        state.follow(Some(("GOLD_PRO", 10)));
        let empty = state.run_id().unwrap();
        state.follow(None);
        assert!(state.review.is_none());
        assert!(state.journal.run(empty).is_none(), "a run without trades is dropped");

        state.follow(Some(("GOLD_PRO", 20)));
        let kept = state.run_id().unwrap();
        state.journal.trades.push(trade_in(kept));
        assert!(!state.journal.run(kept).unwrap().saved);
        state.follow(None);
        let review = state.review.as_mut().expect("asked about");
        assert_eq!(review.run_id, kept);
        review.name = "Oro dicembre".into();
        state.settle_review(true);
        let run = state.journal.run(kept).unwrap();
        assert!(run.saved);
        assert_eq!(run.label(), "Oro dicembre");
        assert_eq!(state.journal.trades_of(kept).count(), 1);

        // A new start replaces the run: the old one is asked about, and discarding drops its trades.
        state.follow(Some(("GOLD_PRO", 30)));
        let dropped = state.run_id().unwrap();
        state.journal.trades.push(trade_in(dropped));
        state.follow(Some(("GOLD_PRO", 40)));
        assert_eq!(state.review.as_ref().map(|review| review.run_id), Some(dropped));
        state.settle_review(false);
        assert!(state.journal.run(dropped).is_none());
        assert_eq!(state.journal.trades_of(dropped).count(), 0);
        assert_eq!(state.journal.trades_of(kept).count(), 1, "the kept backtest stays");
    }

    fn four_bars() -> [Kline; 4] {
        [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 107.0, 100.5, 106.0),
            bar(3, 106.0, 111.0, 105.0, 110.5),
        ]
    }

    /// A trip to a coarser timeframe shows the chart cut at an earlier open time, but the
    /// replay's moment stays: the trade is not set back (closed to open) and nothing is asked again when the replay comes back.
    #[test]
    fn a_coarser_timeframe_does_not_set_the_trades_back() {
        let bars = four_bars();
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 60, vec![seen(60)], &bars);
        let uid = state.tracked[0].uid;
        play(&mut state, 180, vec![seen(180)], &bars);
        assert_eq!(state.take_just_closed().len(), 1);
        let closed = state.tracked[0].evaluation.clone();
        assert!(matches!(closed.status, Status::Closed { .. }));

        // Coarser bars: the chart is cut at the open of bar 0 while the moment is still 240.
        let mut coarse = seen(0);
        coarse.frozen = true;
        state.observe(vec![coarse], 240, &[(1, "GOLD_PRO".to_owned())], |_| Some(&bars[..]));
        assert_eq!(state.tracked[0].evaluation, closed, "kept as it was");
        assert!(state.journal.trades.iter().any(|trade| trade.uid == uid));

        // Back on the replay's bars: the same trade, closed once.
        play(&mut state, 180, vec![seen(180)], &bars);
        assert!(state.take_just_closed().is_empty());
        assert_eq!(state.tracked[0].evaluation, closed);
    }

    /// While a chart loads its new bars, or shows another market, its positions are missing:
    /// that deletes no trade.
    #[test]
    fn a_chart_that_reloads_deletes_no_trade() {
        let bars = four_bars();
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 180, vec![seen(180)], &bars);
        assert_eq!(state.journal.trades.len(), 1);
        // Loading: not among the charts that show their drawings.
        state.observe(Vec::new(), 240, &[], |_| Some(&bars[..]));
        // Another market on the chart.
        state.observe(Vec::new(), 240, &[(1, "EURUSD_PRO".to_owned())], |_| Some(&bars[..]));
        assert_eq!(state.journal.trades.len(), 1);
        assert_eq!(state.tracked.len(), 1);
        // The drawing deleted on the chart that shows GOLD_PRO: the closed trade stays in the
        // statistics, and the drawing brought back by an undo is not played again.
        play(&mut state, 180, Vec::new(), &bars);
        assert_eq!(state.journal.trades.len(), 1);
        assert!(state.tracked.is_empty());
        play(&mut state, 180, vec![seen(180)], &bars);
        assert!(state.tracked.is_empty());
        assert_eq!(state.journal.trades.len(), 1);
        assert!(state.take_just_closed().len() <= 1);
    }

    /// A position deleted before it closed was never a trade.
    #[test]
    fn a_position_deleted_before_it_closed_is_let_go() {
        let bars = four_bars();
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 60, vec![seen(60)], &bars);
        assert_eq!(state.tracked.len(), 1);
        play(&mut state, 60, Vec::new(), &bars);
        assert!(state.tracked.is_empty());
        assert!(state.journal.trades.is_empty());
    }

    /// A trade taken out from the dashboard during the replay stays out.
    #[test]
    fn a_trade_deleted_from_the_dashboard_does_not_come_back() {
        let bars = four_bars();
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 180, vec![seen(180)], &bars);
        let uid = state.journal.trades[0].uid;
        state.delete_trade(uid);
        play(&mut state, 180, vec![seen(180)], &bars);
        assert!(state.journal.trades.is_empty());
        assert!(state.tracked.is_empty());
        assert!(state.closing_now().is_none());
    }

    const MIN: i64 = 60_000;
    /// 2025-01-14 12:00 UTC.
    const NOON: i64 = 1_736_856_000_000;

    /// A bar of `len` minutes, `at` minutes after noon.
    fn timed(at: i64, len: i64, [open, high, low, close]: [f64; 4]) -> Kline {
        Kline {
            open_time: NOON + at * MIN,
            close_time: NOON + (at + len) * MIN - 1,
            open,
            high,
            low,
            close,
            volume: 0.0,
        }
    }

    /// The position on `chart`, whose newest bar of `len` minutes opens `cut` minutes after noon.
    fn shown(chart: u64, drawing_id: u64, len: i64, cut: i64, frozen: bool) -> Observed {
        Observed {
            chart_id: chart,
            drawing_id,
            timeframe: format!("{len}m"),
            bar_ms: len * MIN,
            cut_ms: NOON + cut * MIN,
            frozen,
            ..seen(0)
        }
    }

    /// [`shown`] with its stop dragged to the entry, a tick short of it as the drawing holds it.
    fn at_entry(mut observed: Observed) -> Observed {
        observed.levels.stop = observed.levels.entry - 0.01;
        observed
    }

    fn at(state: &mut BacktestState, moment: i64, observed: Vec<Observed>, bars: &[Kline]) {
        let present = [(1, "GOLD_PRO".to_owned()), (2, "GOLD_PRO".to_owned())];
        state.observe(observed, NOON + moment * MIN, &present, |_| Some(bars));
    }

    fn running() -> BacktestState {
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", NOON)));
        at(&mut state, 0, Vec::new(), &[]);
        state
    }

    /// Filled on 5-minute bars, then watched on hourly ones that never come back to the entry: it
    /// is still the same trade, closed at its target or stop. The way back undoes the close.
    #[test]
    fn an_open_trade_goes_on_on_a_coarser_timeframe() {
        let fine = [
            timed(25, 5, [103., 103., 102., 102.]),
            timed(30, 5, [102., 102., 99.5, 101.]),
            timed(55, 5, [101., 104., 101., 104.]),
        ];
        for (last, kind, r) in [
            ([105., 111., 104.5, 110.5], ExitKind::Target, 2.0),
            ([94., 94.5, 92., 93.], ExitKind::Stop, -1.2),
        ] {
            let hours = [
                timed(0, 60, [103., 105., 99., 104.]),
                timed(60, 60, [104., 106., 103., 105.]),
                timed(120, 60, last),
            ];
            let mut state = running();
            at(&mut state, 30, vec![shown(1, 9, 5, 25, false)], &fine);
            at(&mut state, 60, vec![shown(1, 9, 5, 55, false)], &fine);
            assert_eq!(state.tracked[0].evaluation.status, Status::Open);
            let filled = state.tracked[0].evaluation.fill_ms;
            at(&mut state, 120, vec![shown(1, 9, 60, 60, false)], &hours);
            at(&mut state, 180, vec![shown(1, 9, 60, 120, false)], &hours);
            let record = state.journal.trades.first().expect("filed");
            assert_eq!((record.kind, record.r, Some(record.entry_ms)), (kind, r, filled));

            at(&mut state, 120, vec![shown(1, 9, 60, 60, false)], &hours);
            assert_eq!(state.tracked[0].evaluation.status, Status::Open);
            assert!(state.journal.trades.is_empty());
        }
    }

    /// Taken to hourly bars at 12:30: the stop hit at 12:45 is in the noon bar, which began
    /// before. What that bar had shown by 12:30 does not count again.
    #[test]
    fn the_rest_of_the_bar_a_trade_is_carried_into_is_played() {
        let fine = [
            timed(0, 5, [103., 104., 102., 102.]),
            timed(5, 5, [102., 102., 99.5, 101.]),
            timed(25, 5, [101., 102., 101., 102.]),
        ];
        for (low, stopped) in [(94., true), (99.5, false)] {
            let hours = [
                timed(0, 60, [103., 104., low, 101.]),
                timed(60, 60, [101., 103., 100.5, 102.]),
            ];
            let mut state = running();
            at(&mut state, 5, vec![shown(1, 9, 5, 0, false)], &fine);
            at(&mut state, 30, vec![shown(1, 9, 5, 25, false)], &fine);
            at(&mut state, 30, vec![shown(1, 9, 60, 0, true)], &hours);
            at(&mut state, 120, vec![shown(1, 9, 60, 60, false)], &hours);
            assert_eq!(!state.journal.trades.is_empty(), stopped);
        }
    }

    /// The stop dragged to the entry at 14:00 on hourly bars: the dip of 13:10 that finer bars show was
    /// before it.
    #[test]
    fn a_break_even_by_hand_counts_from_its_moment_on_finer_bars() {
        let hours = [
            timed(0, 60, [103., 104., 99.5, 101.]),
            timed(60, 60, [101., 107., 99., 106.]),
        ];
        let fine = [
            timed(0, 5, [103., 104., 99.5, 101.]),
            timed(70, 5, [101., 101., 99., 100.]),
            timed(115, 5, [105., 107., 105., 106.]),
            timed(120, 5, [106., 106., 99., 99.]),
        ];
        let mut state = running();
        at(&mut state, 0, vec![shown(1, 9, 60, -60, false)], &hours);
        at(&mut state, 120, vec![shown(1, 9, 60, 60, false)], &hours);
        at(&mut state, 120, vec![at_entry(shown(1, 9, 60, 60, false))], &hours);
        assert!(state.tracked[0].evaluation.at_break_even, "said at once");
        at(&mut state, 120, vec![at_entry(shown(1, 9, 5, 115, false))], &fine);
        assert_eq!(state.tracked[0].evaluation.status, Status::Open);
        assert!(state.tracked[0].evaluation.at_break_even);
        at(&mut state, 125, vec![at_entry(shown(1, 9, 5, 120, false))], &fine);
        assert_eq!(state.journal.trades[0].kind, ExitKind::BreakEven);
    }

    /// A position shared between two charts stays one trade when the finer chart goes to a
    /// timeframe that cannot play it: the other one does. Deleted, it is gone from both.
    #[test]
    fn a_shared_position_is_one_trade_on_whichever_chart_plays_it() {
        let shared = FIRST_ID + 1;
        let bars = [
            timed(0, 5, [103., 103., 99.5, 101.]),
            timed(5, 5, [101., 102., 100.5, 101.]),
            timed(10, 5, [101., 111., 101., 110.]),
        ];
        let mut state = running();
        at(&mut state, 0, vec![shown(1, shared, 5, -5, false), shown(2, shared, 15, -15, false)], &bars);
        at(&mut state, 10, vec![shown(1, shared, 5, 5, false), shown(2, shared, 15, 5, false)], &bars);
        let uid = state.tracked[0].uid;
        at(&mut state, 10, vec![shown(1, shared, 240, -240, true), shown(2, shared, 15, 5, false)], &bars);
        assert_eq!(state.tracked.len(), 1);
        assert_eq!((state.tracked[0].uid, state.tracked[0].evaluation.status), (uid, Status::Open));
        assert_eq!(state.marks_on(1, "GOLD_PRO"), state.marks_on(2, "GOLD_PRO"));
        at(&mut state, 15, vec![shown(1, shared, 240, -240, true), shown(2, shared, 15, 10, false)], &bars);
        assert_eq!(state.journal.trades.len(), 1);
        state.delete_trade(uid);
        at(&mut state, 15, vec![shown(1, shared, 5, 10, false), shown(2, shared, 15, 10, false)], &bars);
        assert!(state.tracked.is_empty() && state.journal.trades.is_empty());
    }

    /// The position says what its trade is worth now, partials and break-even included.
    #[test]
    fn a_position_says_how_its_trade_stands() {
        use crate::model::forecast::position::Standing;
        let bars = [
            timed(0, 5, [103., 103., 99.5, 101.]),
            timed(5, 5, [101., 105., 101., 105.]),
            timed(10, 5, [105., 111., 105., 110.]),
        ];
        let mut state = running();
        let mark = |state: &BacktestState| state.marks_on(1, "GOLD_PRO")[0].clone();
        at(&mut state, 0, vec![shown(1, 9, 5, -5, false)], &bars);
        assert_eq!(mark(&state).text, "Waiting");
        assert_eq!(mark(&state).standing, Standing::Waiting);
        at(&mut state, 10, vec![shown(1, 9, 5, 5, false)], &bars);
        assert_eq!(mark(&state).text, "+1.00R  +$100");
        assert_eq!(mark(&state).standing, Standing::Gain);
        let uid = state.tracked[0].uid;
        state.partial(uid, 0.5);
        at(&mut state, 10, vec![at_entry(shown(1, 9, 5, 5, false))], &bars);
        assert_eq!(mark(&state).text, "+0.50R  +$50\nBE · closed 50% +$50");
        at(&mut state, 15, vec![at_entry(shown(1, 9, 5, 10, false))], &bars);
        assert_eq!(mark(&state).standing, Standing::Closed);
        assert!(state.marks_on(2, "GOLD_PRO").is_empty(), "another chart's drawing 9 is not it");
    }

    /// The bar's figures: the open trade apart from the balance, which moves when it closes.
    #[test]
    fn the_account_moves_when_a_trade_closes() {
        let bars = [
            timed(0, 5, [103., 103., 99.5, 101.]),
            timed(5, 5, [101., 105., 101., 105.]),
            timed(10, 5, [105., 111., 105., 110.]),
        ];
        let mut state = running();
        at(&mut state, 0, vec![shown(1, 9, 5, -5, false)], &bars);
        let account = state.account();
        assert_eq!((account.balance, account.closed_percent, account.open), (10_000.0, 0.0, None));
        at(&mut state, 10, vec![shown(1, 9, 5, 5, false)], &bars);
        let account = state.account();
        assert_eq!((account.balance, account.open, account.trades), (10_000.0, Some(100.0), 0));
        at(&mut state, 15, vec![shown(1, 9, 5, 10, false)], &bars);
        let account = state.account();
        assert!((account.balance - 10_200.0).abs() < 1e-6 && (account.closed_percent - 2.0).abs() < 1e-9);
        assert_eq!((account.open, account.trades, account.win_rate), (None, 1, Some(1.0)));
        // Another replay starts from the starting balance again.
        state.follow(Some(("GOLD_PRO", NOON + MIN)));
        assert_eq!(state.account().balance, 10_000.0);
    }

    /// The news near the bar a trade was entered on are the trade's; one that comes out later, while
    /// it is still open, is not.
    #[test]
    fn a_trades_news_are_the_ones_near_its_entry() {
        let hours = [timed(0, 60, [103., 103., 99.5, 101.]), timed(60, 60, [101., 102., 94., 95.])];
        let mut state = running();
        at(&mut state, 0, vec![shown(1, 9, 60, -60, false)], &hours);
        at(&mut state, 120, vec![shown(1, 9, 60, 60, false)], &hours);
        let news = |id: u64, at: i64| calendar_news::News {
            id,
            t: NOON + at * MIN,
            cur: "USD".into(),
            cc: String::new(),
            name: format!("news {id}"),
            imp: 3,
            mode: 0,
            impact: 0,
            a: None,
            f: None,
            p: None,
        };
        let mut trade = state.tracked[0].clone();
        trade.symbol = "GBPUSD".into();
        let record = trade.record(1, &[news(1, 80), news(2, 100)]).unwrap();
        assert_eq!(record.news, Some(vec!["USD · news 1".to_owned()]));
    }

    /// Bars on which [`seen`]'s position fills on the second and takes its 2R target on the fourth.
    fn winning() -> [Kline; 4] {
        [
            bar(0, 104.0, 104.0, 103.0, 103.0),
            bar(1, 103.0, 103.0, 99.5, 101.0),
            bar(2, 101.0, 107.0, 100.5, 106.0),
            bar(3, 106.0, 111.0, 105.0, 110.5),
        ]
    }

    /// A replay asks for its account as it starts, and plays on it from the first trade.
    #[test]
    fn a_replay_asks_for_its_account_and_starts_from_it() {
        let bars = winning();
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        assert!(state.choosing.is_some());
        state.choose(Choice::Broker(500.0));
        assert!(state.choosing.is_none());
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 60, vec![seen(60)], &bars);
        // The risk of the entry holds, whatever is chosen after.
        state.journal.settings.risk_percent = 2.0;
        play(&mut state, 180, vec![seen(180)], &bars);
        assert_eq!((state.account().start, state.account().balance), (500.0, 510.0));
        let first = state.run_id();

        // Another market from the same moment keeps the account; another start asks, that one lit.
        state.follow(Some(("EURUSD_PRO", 0)));
        assert!(state.choosing.is_none() && state.account().start == 500.0);
        state.follow(Some(("EURUSD_PRO", 60)));
        assert!(state.choosing.is_some() && state.account().start == 500.0);
        assert_ne!(state.run_id(), first);
    }

    /// Another account chosen with trades taken leaves them on the one they were on.
    #[test]
    fn changing_account_midway_starts_a_new_backtest() {
        let bars = winning();
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        state.choose(Choice::Broker(1_000.0));
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 180, vec![seen(180)], &bars);
        let first = state.run_id().unwrap();
        state.choose(Choice::Broker(25_000.0));
        play(&mut state, 180, vec![seen(180)], &bars);
        assert_eq!((state.account().balance, state.account().trades), (25_000.0, 0));
        assert_eq!(state.journal.trades_of(first).count(), 1);
        assert_eq!(state.journal.start_of(first), 1_000.0);
        assert!(state.review.is_some());
    }

    /// A challenge goes on over the replays: the phase passed is told once, and again when a step
    /// back took it away.
    #[test]
    fn a_challenge_goes_on_from_replay_to_replay_and_tells_each_phase_once() {
        const DAY: i64 = 86_400_000;
        let bars = winning();
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        state.choose(Choice::NewChallenge(10_000.0));
        let run = state.run_id().unwrap();
        // 4% on each of two days.
        for day in 1..=2 {
            state.journal.trades.push(TradeRecord {
                entry_ms: -day * DAY,
                exit_ms: -day * DAY + 60_000,
                one_r: Some(200.0),
                ..trade_in(run)
            });
        }
        state.follow(None);
        assert!(state.review.is_none(), "kept without asking");
        assert!(state.journal.run(run).unwrap().saved);

        state.follow(Some(("GOLD_PRO", 60)));
        assert_eq!(state.account_name(), "Goat 10K");
        assert_eq!(state.account().balance, 10_800.0);
        state.journal.settings.risk_percent = 2.0;
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 120, vec![seen(120)], &bars);
        assert!(state.milestones.is_empty() && !state.take_pause());
        for _ in 0..2 {
            play(&mut state, 180, vec![seen(180)], &bars);
            play(&mut state, 180, vec![seen(180)], &bars);
            assert_eq!(state.milestones.len(), 1);
            assert!(state.take_pause());
            assert_eq!(state.standing().unwrap().phase, Phase::Two);
            assert_eq!((state.account().balance, state.account().trades), (10_000.0, 0));
            play(&mut state, 120, vec![seen(120)], &bars);
            assert!(state.milestones.is_empty());
            assert_eq!(state.standing().unwrap().phase, Phase::One);
        }
    }

    /// The friend's trades move the balance, and mine are told.
    #[test]
    fn a_shared_balance_holds_the_trades_of_both() {
        let bars = winning();
        let wake = || Notify::new(|| {});
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        state.choose(Choice::Room(Code::new(10_000.0)));
        assert_eq!(state.meet(wake), None);
        let said = |state: &BacktestState| {
            let share = state.link.as_ref().unwrap().said().unwrap();
            (share.net, share.trades, share.open.unwrap().len())
        };
        assert_eq!(said(&state), (0.0, 0, 0));
        let friend = |seq: u64, net: f64| Share { from: 5, seq, net, trades: 1, ..Share::default() };
        state.link.as_ref().unwrap().hear(&friend(1, 0.0));
        assert!(state.meet(wake).unwrap().contains("in the room"));
        state.link.as_ref().unwrap().hear(&friend(2, 1_000.0));
        assert_eq!(state.meet(wake).unwrap(), "Your friend: +$1,000");
        assert_eq!(state.meet(wake), None);
        assert_eq!(state.account().balance, 11_000.0);
        assert_eq!(state.friends_open(), Some(None), "an app that does not say");

        // Their entry is told once, then only followed; the balance waits for the close.
        let trade = |worth: f64| Open {
            symbol: "EURUSD_PRO".to_owned(),
            long: false,
            entry: 1.1,
            risk: 110.0,
            r: worth / 110.0,
            worth,
        };
        let in_one = |seq: u64, worth: f64| Share { open: Some(vec![trade(worth)]), ..friend(seq, 1_000.0) };
        state.link.as_ref().unwrap().hear(&in_one(3, 0.0));
        assert_eq!(state.meet(wake).unwrap(), "Your friend went short on EURUSD, risking $110");
        state.link.as_ref().unwrap().hear(&in_one(4, 55.0));
        assert_eq!(state.meet(wake), None);
        assert_eq!(state.friends_open(), Some(Some(vec![&trade(55.0)])));
        assert_eq!(state.account().balance, 11_000.0);
        state.link.as_ref().unwrap().hear(&Share { open: Some(vec![]), ..friend(5, 1_000.0) });
        assert_eq!(state.meet(wake), None);
        assert_eq!(state.friends_open(), Some(Some(vec![])));

        // 1% of the balance of both, twice.
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 180, vec![seen(180)], &bars);
        assert_eq!(state.account().balance, 11_220.0);
        state.meet(wake);
        assert_eq!(said(&state), (220.0, 1, 0));

        // The balance is there at the next replay, and the room is left with this one.
        state.follow(None);
        state.meet(wake);
        assert!(state.link.is_none() && state.review.is_none());
        state.follow(Some(("EURUSD_PRO", 60)));
        assert_eq!((state.account().start, state.account().balance), (10_000.0, 11_220.0));
    }

    /// Each reads the other's trades, whole, and what a friend sent stays when they are gone. The
    /// statistics know the history played, not only where the trades are.
    #[test]
    fn friends_read_each_others_trades() {
        let bars = winning();
        let wake = || Notify::new(|| {});
        let code = Code::new(10_000.0);
        let mut state = BacktestState::with_journal(Journal::default());
        state.follow(Some(("GOLD_PRO", 0)));
        state.choose(Choice::Room(code.clone()));
        state.meet(wake);
        play(&mut state, 0, Vec::new(), &bars);
        play(&mut state, 0, vec![seen(0)], &bars);
        play(&mut state, 180, vec![seen(180)], &bars);
        state.meet(wake);
        let link = state.link.as_ref().unwrap();
        let told = link.told_book();
        assert_eq!((told.len(), told[0].book.len(), told[0].book[0].symbol.as_str()), (1, 1, "GOLD_PRO"));
        assert_eq!(state.journal.runs[0].end_ms, Some(240));

        let theirs = book::tests::trade(77, -1.0);
        link.hear(&Share { from: 5, seq: 1, net: -500.0, trades: 1, ..Share::default() });
        state.meet(wake);
        assert_eq!(state.journal.rooms[0].book(5), None, "not told yet");
        state.link.as_ref().unwrap().hear(&book::pages(5, 2, &[&theirs])[0]);
        state.meet(wake);
        let got = state.journal.rooms[0].book(5).unwrap();
        assert_eq!((got.len(), got[0].uid, got[0].r), (1, 77, -1.0));
        assert_eq!(state.journal.trades.len(), 1, "never among mine");
        state.follow(None);
        state.meet(wake);
        assert!(state.link.is_none());
        assert_eq!(state.journal.rooms[0].book(5).unwrap().len(), 1);
    }

    /// Two backtests in one room, over the real relays: each sees the other's trade while it is open,
    /// the way it moves, and the balance once it closes.
    #[test]
    #[ignore = "uses the public relays"]
    fn a_friend_sees_my_trade_open_move_and_close() {
        let bars = winning();
        let wake = || Notify::new(|| {});
        let enter = |code: Code| {
            let mut state = BacktestState::with_journal(Journal::default());
            state.follow(Some(("GOLD_PRO", 0)));
            state.choose(Choice::Room(code));
            state.meet(wake);
            state.link.as_ref().unwrap().go_live();
            state
        };
        let code = Code::new(10_000.0);
        let (mut mac, mut windows) = (enter(code.clone()), enter(code));
        let mut said = Vec::new();
        let mut until = |what: &str, mac: &mut BacktestState, windows: &mut BacktestState, done: &dyn Fn(&BacktestState) -> bool| {
            let started = std::time::Instant::now();
            while !done(mac) {
                assert!(started.elapsed().as_secs() < 40, "{what}: {:?}", mac.friends_open());
                said.extend(mac.meet(wake));
                windows.meet(wake);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            println!("{what}: {:?}", started.elapsed());
        };
        until("out of the market", &mut mac, &mut windows, &|mac| mac.friends_open() == Some(Some(vec![])));
        play(&mut windows, 0, Vec::new(), &bars);
        play(&mut windows, 0, vec![seen(0)], &bars);
        play(&mut windows, 60, vec![seen(60)], &bars);
        assert_eq!(windows.my_open().len(), 1, "it filled");
        until("in a long", &mut mac, &mut windows, &|mac| {
            matches!(mac.friends_open(), Some(Some(open)) if open.len() == 1 && open[0].long && open[0].risk == 100.0)
        });
        println!("{:?}", mac.friends_open());
        play(&mut windows, 180, vec![seen(180)], &bars);
        until("closed", &mut mac, &mut windows, &|mac| {
            mac.friends_open() == Some(Some(vec![])) && mac.account().balance > 10_000.0
        });
        println!("{said:?} {}", mac.account().balance);
        let started = std::time::Instant::now();
        while mac.journal.rooms[0].books.first().is_none_or(|book| book.trades.is_empty()) {
            assert!(started.elapsed().as_secs() < 40, "their trades did not come");
            mac.meet(wake);
            windows.meet(wake);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!("their statistics: {:?}", started.elapsed());
        assert_eq!(mac.journal.rooms[0].books[0].trades[0].uid, windows.journal.trades[0].uid);
        assert_eq!(windows.journal.rooms[0].books[0].trades.len(), 0, "I took none, and that is told too");
        assert!(said.iter().any(|line| line.contains("Your friend went long on GOLD, risking $100")));
    }
}
