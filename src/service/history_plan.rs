//! Custom build: the 5-minute bars of many symbols at once, from a year on. What is wanted is
//! written down ("these pairs, from 2021") and a thread of its own asks the bridge
//! ([`super::metatrader_bridge`]) for what is still missing, a few years at a time, until nothing
//! is. It goes on with every window closed, and takes up again after a restart of the app or of
//! MetaTrader 5: what is held is counted, not remembered.

use crate::service::history_arrivals::{Arrived, Watch};
use crate::service::metatrader_bridge::{self, BrokerSymbol, Job, JobState, Status, Year};
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::lock::lock;
use degenview_market_core::market::custom;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// The first year that can be asked for: every count starts there, so that they are shared.
pub const FIRST_YEAR: i64 = 2015;
const FILE: &str = "storico-richiesto.json";
/// Where the history that comes by itself starts, and the file that says it was asked for: once on
/// a computer, so that who stops it is not asked to stop it again.
const AUTOMATIC_FROM: i64 = 2019;
const AUTOMATIC_FILE: &str = "storico-automatico.json";
/// The currencies whose pairs, each with each, come by themselves, in the order they are quoted.
const CURRENCIES: [&str; 8] = ["EUR", "GBP", "AUD", "NZD", "USD", "CAD", "CHF", "JPY"];
/// Years asked for and not finished at one time: few, so that stopping stops soon and a year asked
/// for by hand does not wait long.
const AT_ONCE: usize = 3;
/// How long the bridge has to take up what it was asked, before it is asked again.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How old a count of a series may be, and how many are made at one look.
const RECOUNT: Duration = Duration::from_secs(10);
const COUNTED_AT_ONCE: usize = 8;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Plan {
    /// The series, without `CUSTOM:`, in the order they are downloaded.
    pub codes: Vec<String>,
    pub from_year: i64,
    /// The years that ended with stretches still missing: the broker has no such bars, or the market
    /// was shut. Not asked for again.
    #[serde(default)]
    finished: Vec<(String, i64)>,
    /// Nobody asked for it: it leaves no outcome to be put away.
    #[serde(default)]
    automatic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PairState {
    /// How much of it is here, from 0 to 1.
    Running(f32),
    Done,
    /// MetaTrader 5 would not add the symbol.
    Refused,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub code: String,
    pub state: PairState,
}

/// How a plan stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub from_year: i64,
    pub pairs: Vec<Pair>,
    /// What MetaTrader has of it in its files. None until they were looked at.
    pub arrived: Option<Arrived>,
}

impl View {
    pub fn share(&self) -> f32 {
        let sum: f32 = self
            .pairs
            .iter()
            .map(|pair| match pair.state {
                PairState::Running(share) => share,
                PairState::Done | PairState::Refused => 1.0,
            })
            .sum();
        sum / self.pairs.len().max(1) as f32
    }

    pub fn is_over(&self) -> bool {
        !(self.pairs.iter()).any(|pair| matches!(pair.state, PairState::Running(_)))
    }
}

/// What to ask the bridge for now.
#[derive(Debug, PartialEq)]
enum Ask {
    Add { code: String, broker: String },
    Download { code: String, year: Year },
}

struct Running {
    plan: Plan,
    view: View,
}

static RUNNING: LazyLock<Mutex<Option<Running>>> = LazyLock::new(Mutex::default);
static HAS_THREAD: AtomicBool = AtomicBool::new(false);

/// Downloads every year of `codes` from `from_year` on, in place of what was being downloaded.
pub fn start(codes: Vec<String>, from_year: i64) {
    run(Plan {
        codes,
        from_year: from_year.max(FIRST_YEAR),
        ..Plan::default()
    });
}

/// Takes up what the last run of the app left unfinished, or what comes by itself.
pub fn resume() {
    let kept = file().and_then(|file| std::fs::read(file).ok());
    if let Some(plan) = kept.and_then(|bytes| serde_json::from_slice::<Plan>(&bytes).ok())
        && !plan.codes.is_empty()
    {
        run(plan);
    }
    // For the automatic one, which waits for MetaTrader.
    keep_looking();
}

/// The pairs whose history comes by itself: those sent already but the coins, then the broker's
/// other currency pairs. Empty until the broker's symbols are known.
fn automatic_codes(status: &Status, symbols: &[BrokerSymbol]) -> Vec<String> {
    if symbols.is_empty() || status.series.is_empty() {
        return Vec::new();
    }
    let mut codes: Vec<String> = (status.series.iter())
        .map(|series| series.code.clone())
        .filter(|code| custom::kind(code) != custom::Kind::Coin)
        .collect();
    for (at, base) in CURRENCIES.iter().enumerate() {
        for quote in &CURRENCIES[at + 1..] {
            let pair = format!("{base}{quote}");
            // Some brokers add letters of their own: `EURUSD.pro`, `EURUSDm`.
            let is_it = |code: &str| {
                code.strip_prefix(pair.as_str()).is_some_and(|rest| rest.len() <= 4)
            };
            if codes.iter().any(|code| is_it(code)) {
                continue;
            }
            // Of OANDA TMS' two, the one with the suffix has the bars.
            let found = symbols
                .iter()
                .filter(|symbol| is_it(&symbol.code))
                .min_by_key(|symbol| (!symbol.code.ends_with("_PRO"), symbol.code.len()));
            codes.extend(found.map(|symbol| symbol.code.clone()));
        }
    }
    codes
}

/// Starts the history that comes by itself, once, as soon as MetaTrader can be asked for it.
fn start_automatic() {
    static IS_DONE: AtomicBool = AtomicBool::new(false);
    if IS_DONE.load(Ordering::Relaxed) || lock(&RUNNING).is_some() {
        return;
    }
    let Some(mark) = file().map(|file| file.with_file_name(AUTOMATIC_FILE)) else {
        return;
    };
    if mark.exists() {
        IS_DONE.store(true, Ordering::Relaxed);
        return;
    }
    let status = metatrader_bridge::status();
    if status.link() != metatrader_bridge::Link::Ready {
        return;
    }
    let codes = automatic_codes(&status, &metatrader_bridge::symbols());
    // Not written down: it would start again at every launch.
    if codes.is_empty() || std::fs::write(&mark, AUTOMATIC_FROM.to_string()).is_err() {
        return;
    }
    IS_DONE.store(true, Ordering::Relaxed);
    run(Plan {
        codes,
        from_year: AUTOMATIC_FROM,
        automatic: true,
        ..Plan::default()
    });
}

/// A year of one series asked for by hand: asked again until the bridge has ended it, since a
/// terminal that closes or stops answering forgets what it was asked.
struct Single {
    code: String,
    year: Year,
    asked: Option<Instant>,
    /// What the bridge said of it when it was asked: an outcome of some time before.
    before: Vec<Job>,
}

static SINGLES: LazyLock<Mutex<Vec<Single>>> = LazyLock::new(Mutex::default);

/// Downloads what is missing of `year` of `code`: now, or as soon as MetaTrader answers.
pub fn ask_year(code: &str, year: &Year) {
    if year.missing.is_empty() || is_year_wanted(code, year.year) {
        return;
    }
    lock(&SINGLES).push(Single {
        code: code.to_owned(),
        year: year.clone(),
        asked: None,
        before: Vec::new(),
    });
    if !cfg!(test) {
        ask_singles();
    }
    keep_looking();
}

/// Whether a year asked for by hand has not ended yet.
pub fn is_year_wanted(code: &str, year: i64) -> bool {
    lock(&SINGLES)
        .iter()
        .any(|single| single.code == code && single.year.year == year)
}

fn ask_singles() {
    let mut singles = lock(&SINGLES);
    if singles.is_empty() {
        return;
    }
    let status = metatrader_bridge::status();
    step_singles(&mut singles, &status, &|code, year| {
        metatrader_bridge::download(code, year).is_ok()
    });
}

/// Lets go of the years that ended and asks for those the bridge knows nothing of.
fn step_singles(singles: &mut Vec<Single>, status: &Status, ask: &dyn Fn(&str, &Year) -> bool) {
    if status.link() != metatrader_bridge::Link::Ready {
        // Whatever it was asked may be lost: again once it answers.
        singles.iter_mut().for_each(|single| single.asked = None);
        return;
    }
    singles.retain_mut(|single| {
        let jobs: Vec<Job> = status
            .jobs
            .iter()
            .filter(|job| job.code == single.code && single.year.missing.contains(&(job.from, job.to)))
            .cloned()
            .collect();
        if jobs.iter().any(Job::is_running) {
            single.asked.get_or_insert_with(Instant::now);
            single.before.clear();
            return true;
        }
        let is_late = single.asked.is_some_and(|at| at.elapsed() >= ANSWER_WITHIN);
        if single.asked.is_some() && !jobs.is_empty() && (is_late || jobs != single.before) {
            return false;
        }
        if (single.asked.is_none() || is_late)
            && status.sends(&single.code)
            && ask(&single.code, &single.year)
        {
            single.asked = Some(Instant::now());
            single.before = jobs;
        }
        true
    });
}

/// Asks for nothing more. The years being sent now still arrive.
pub fn stop() {
    *lock(&RUNNING) = None;
    forget();
}

/// How the download stands; what it came to once it is over, until [`stop`].
pub fn view() -> Option<View> {
    lock(&RUNNING).as_ref().map(|running| running.view.clone())
}

fn file() -> Option<PathBuf> {
    (!cfg!(test)).then(|| crate::paths::data_dir().map(|folder| folder.join(FILE)))?
}

fn forget() {
    if let Some(file) = file() {
        let _ = std::fs::remove_file(file);
    }
}

fn keep(file: &Path, plan: &Plan) {
    let temporary = file.with_extension("tmp");
    let _ = serde_json::to_vec(plan)
        .map_err(std::io::Error::other)
        .and_then(|bytes| std::fs::write(&temporary, bytes))
        .and_then(|()| std::fs::rename(&temporary, file));
}

fn run(plan: Plan) {
    if let Some(file) = file() {
        keep(&file, &plan);
    }
    let view = View {
        from_year: plan.from_year,
        pairs: plan
            .codes
            .iter()
            .map(|code| Pair {
                code: code.clone(),
                state: PairState::Running(0.0),
            })
            .collect(),
        arrived: None,
    };
    *lock(&RUNNING) = Some(Running { plan, view });
    keep_looking();
}

/// Starts the thread that does the asking, once.
fn keep_looking() {
    if cfg!(test) || HAS_THREAD.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = std::thread::Builder::new()
        .name("history-plan".to_owned())
        .spawn(|| {
            let (mut asked, mut counted) = (Asked::new(), Counted::new());
            let mut watch = Watch::default();
            // It stays: a thread that sleeps costs nothing, and one that ends can miss a start.
            loop {
                start_automatic();
                look(&mut asked, &mut counted, &mut watch);
                ask_singles();
                std::thread::sleep(LOOK_EVERY);
            }
        });
    if started.is_err() {
        HAS_THREAD.store(false, Ordering::Release);
    }
}

/// When each symbol (year 0) and each year was last asked for.
type Asked = HashMap<(String, i64), Instant>;

/// The years of each series, and when they were counted.
type Counted = HashMap<String, (Instant, Arc<Vec<Year>>)>;

fn look(asked: &mut Asked, counted: &mut Counted, watch: &mut Watch) {
    // One that is over stays on show, and has nothing left to count or ask for.
    let under_way = lock(&RUNNING)
        .as_ref()
        .filter(|running| !running.view.is_over())
        .map(|running| running.plan.clone());
    let Some(mut plan) = under_way else {
        asked.clear();
        counted.clear();
        *watch = Watch::default();
        return;
    };
    let before = plan.clone();
    let status = metatrader_bridge::status();
    let symbols = metatrader_bridge::symbols();
    // Counted again only while something is missing of them, a few at a look.
    let is_stale = |code: &String| {
        counted.get(code).is_none_or(|(at, years)| {
            at.elapsed() > RECOUNT
                && (years.iter())
                    .any(|year| year.year >= plan.from_year && !year.missing.is_empty())
        })
    };
    let mut stale: Vec<String> = (plan.codes.iter())
        .filter(|code| status.sends(code) && is_stale(code))
        .cloned()
        .collect();
    stale.sort_by_key(|code| counted.get(code).map(|(at, _)| *at));
    for code in stale.into_iter().take(COUNTED_AT_ONCE) {
        if let Some(years) = metatrader_bridge::count_years(&code, FIRST_YEAR) {
            counted.insert(code, (Instant::now(), years));
        }
    }
    let years = |code: &str| counted.get(code).map(|(_, years)| years.as_slice());
    asked.retain(|_, at| at.elapsed() < ANSWER_WITHIN);
    let (asks, mut view) = step(&mut plan, &status, &symbols, &years, &|what| {
        asked.contains_key(what)
    });
    view.arrived = watch.look(
        &view,
        &status,
        &symbols,
        metatrader_bridge::folder().as_deref(),
        civil_from_days(crate::clock::now_ms().div_euclid(86_400_000)).0,
        status.link() == metatrader_bridge::Link::Ready,
    );
    {
        let mut running = lock(&RUNNING);
        // Stopped, or another one started, while this was worked out.
        let Some(running) = running.as_mut().filter(|running| running.plan == before) else {
            return;
        };
        running.plan = plan.clone();
        running.view = view.clone();
    }
    if view.is_over() && plan.automatic {
        *lock(&RUNNING) = None;
    }
    if view.is_over() {
        forget();
        return;
    }
    if plan != before
        && let Some(file) = file()
    {
        keep(&file, &plan);
    }
    for ask in asks {
        let (key, sent) = match ask {
            Ask::Add { code, broker } => ((code, 0), metatrader_bridge::add(&broker).is_ok()),
            Ask::Download { code, year } => {
                let sent = metatrader_bridge::download(&code, &year).is_ok();
                ((code, year.year), sent)
            }
        };
        if sent {
            asked.insert(key, Instant::now());
        }
    }
}

/// One look at a plan: what to ask for now, and how it stands. Notes in `plan` the years that ended.
fn step<'a>(
    plan: &mut Plan,
    status: &Status,
    symbols: &[BrokerSymbol],
    years: &dyn Fn(&str) -> Option<&'a [Year]>,
    is_asked: &dyn Fn(&(String, i64)) -> bool,
) -> (Vec<Ask>, View) {
    let ready = status.is_alive() && status.connected;
    let mut asks = Vec::new();
    let mut wanted = Vec::new();
    let mut under_way = 0;
    let mut pairs = Vec::new();
    for code in &plan.codes {
        let is_sent = status.sends(code);
        if !is_sent && status.refused.contains(code) {
            pairs.push(Pair {
                code: code.clone(),
                state: PairState::Refused,
            });
            continue;
        }
        if ready && !is_sent && !is_asked(&(code.clone(), 0)) {
            // Its broker's name: without one it cannot be asked for, and waits.
            if let Some(symbol) = symbols.iter().find(|symbol| symbol.code == *code) {
                asks.push(Ask::Add {
                    code: code.clone(),
                    broker: symbol.broker.clone(),
                });
            }
        }
        let Some(years) = years(code).filter(|_| is_sent) else {
            pairs.push(Pair {
                code: code.clone(),
                state: PairState::Running(0.0),
            });
            continue;
        };
        let (mut here, mut count) = (0.0, 0);
        // The newest first: what is most likely to be played.
        for year in years.iter().rev().filter(|year| year.year >= plan.from_year) {
            count += 1;
            let key = (code.clone(), year.year);
            if year.missing.is_empty() || plan.finished.contains(&key) {
                here += 1.0;
                continue;
            }
            if let Some(share) = metatrader_bridge::progress(status, code, year.year) {
                under_way += 1;
                here += share.min(0.99);
                continue;
            }
            let mut jobs = status
                .jobs
                .iter()
                .filter(|job| {
                    job.code == *code && civil_from_days(job.from.div_euclid(86_400_000)).0 == year.year
                })
                .peekable();
            let has_ended = jobs.peek().is_some()
                && jobs.all(|job| matches!(job.state, JobState::Done | JobState::None));
            if has_ended {
                plan.finished.push(key);
                here += 1.0;
            } else if is_asked(&key) {
                under_way += 1;
            } else {
                wanted.push((code.clone(), year.clone()));
            }
        }
        let is_done = count > 0 && here >= count as f32;
        pairs.push(Pair {
            code: code.clone(),
            state: if is_done {
                PairState::Done
            } else {
                PairState::Running(here / count.max(1) as f32)
            },
        });
    }
    if ready {
        asks.extend(
            wanted
                .into_iter()
                .take(AT_ONCE.saturating_sub(under_way))
                .map(|(code, year)| Ask::Download { code, year }),
        );
    }
    let view = View {
        from_year: plan.from_year,
        pairs,
        arrived: None,
    };
    (asks, view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::metatrader_bridge::{Detail, SentSeries};
    use degenview_market_core::calendar::days_from_civil;

    fn start_of(year: i64) -> i64 {
        days_from_civil(year, 1, 1) * 86_400_000
    }

    fn year(year: i64, held: bool) -> Year {
        Year {
            year,
            detail: if held { Detail::Minutes } else { Detail::Hours },
            missing: if held { vec![] } else { vec![(start_of(year), start_of(year + 1))] },
        }
    }

    fn job(code: &str, year: i64, state: JobState, percent: u8) -> Job {
        Job {
            code: code.to_owned(),
            from: start_of(year),
            to: start_of(year + 1),
            state,
            percent,
        }
    }

    fn status(series: &[&str], jobs: Vec<Job>) -> Status {
        Status {
            at: crate::clock::now_ms(),
            connected: true,
            series: series
                .iter()
                .map(|code| SentSeries {
                    code: (*code).to_owned(),
                    broker: String::new(),
                    m5_from: None,
                })
                .collect(),
            refused: vec!["GONE".to_owned()],
            jobs,
        }
    }

    fn asked_years(asks: &[Ask]) -> Vec<(String, i64)> {
        asks.iter()
            .map(|ask| match ask {
                Ask::Add { code, .. } => (code.clone(), 0),
                Ask::Download { code, year } => (code.clone(), year.year),
            })
            .collect()
    }

    #[test]
    fn it_asks_for_what_is_missing_a_few_years_at_a_time_and_ends() {
        let mut plan = Plan {
            codes: ["GOLD", "EURJPY", "GONE"].map(str::to_owned).to_vec(),
            from_year: 2021,
            ..Plan::default()
        };
        let gold = [
            year(2020, false),
            year(2021, false),
            year(2022, false),
            year(2023, false),
            year(2024, false),
            year(2025, true),
        ];
        let symbols = [BrokerSymbol {
            broker: "EURJPY.pro".to_owned(),
            code: "EURJPY".to_owned(),
            name: String::new(),
            path: String::new(),
            sent: false,
        }];
        let years = |code: &str| (code == "GOLD").then_some(gold.as_slice());
        let now = status(&["GOLD"], vec![]);
        let (asks, view) = step(&mut plan, &now, &symbols, &years, &|_| false);
        // The pair that is not sent is added; of the other the newest years, never one before 2021.
        assert_eq!(
            asked_years(&asks),
            [("EURJPY", 0), ("GOLD", 2024), ("GOLD", 2023), ("GOLD", 2022)]
                .map(|(code, year)| (code.to_owned(), year))
        );
        assert_eq!(view.pairs[0].state, PairState::Running(0.2));
        assert_eq!(view.pairs[2].state, PairState::Refused);

        // Asked for: nothing more until something ends.
        let waits = |what: &(String, i64)| what.1 != 2021;
        assert_eq!(step(&mut plan, &now, &symbols, &years, &waits).0, []);

        // One is half here, one ended although stretches are missing: that one is not asked again.
        let now = status(
            &["GOLD"],
            vec![
                job("GOLD", 2024, JobState::None, 100),
                job("GOLD", 2023, JobState::Working, 50),
            ],
        );
        let (asks, view) = step(&mut plan, &now, &symbols, &years, &|what| what.1 == 0);
        assert_eq!(
            asked_years(&asks),
            [("GOLD".to_owned(), 2022), ("GOLD".to_owned(), 2021)]
        );
        assert_eq!(plan.finished, [("GOLD".to_owned(), 2024)]);
        assert_eq!(view.pairs[0].state, PairState::Running(0.5));
        assert!(!view.is_over());

        // MetaTrader was closed: nobody is asked, and what ended is remembered.
        let mut away = status(&["GOLD"], vec![]);
        away.at = 0;
        assert_eq!(step(&mut plan, &away, &symbols, &years, &|_| false).0, []);

        let all: Vec<Year> = (2020..=2025).map(|of| year(of, of > 2020 && of != 2024)).collect();
        let years = |_: &str| Some(all.as_slice());
        let now = status(&["GOLD", "EURJPY"], vec![job("EURJPY", 2024, JobState::Done, 100)]);
        let (asks, view) = step(&mut plan, &now, &symbols, &years, &|_| false);
        assert_eq!(asks, []);
        assert!(view.is_over() && view.share() == 1.0, "{view:?}");
    }

    #[test]
    fn a_year_asked_by_hand_is_asked_again_when_metatrader_comes_back() {
        use std::cell::Cell;
        let times = Cell::new(0);
        let ask = |_: &str, _: &Year| {
            times.set(times.get() + 1);
            true
        };
        let mut singles = vec![Single {
            code: "GOLD".to_owned(),
            year: year(2023, false),
            asked: None,
            before: vec![],
        }];
        let mut away = status(&["GOLD"], vec![]);
        away.at = 0;
        step_singles(&mut singles, &away, &ask);
        assert_eq!((times.get(), singles.len()), (0, 1), "it waits for MetaTrader");
        step_singles(&mut singles, &status(&["GOLD"], vec![]), &ask);
        step_singles(&mut singles, &status(&["GOLD"], vec![]), &ask);
        assert_eq!((times.get(), singles.len()), (1, 1), "asked once");
        // Half way the terminal closes, and comes back knowing nothing of it.
        let half = status(&["GOLD"], vec![job("GOLD", 2023, JobState::Working, 50)]);
        step_singles(&mut singles, &half, &ask);
        step_singles(&mut singles, &away, &ask);
        step_singles(&mut singles, &status(&["GOLD"], vec![]), &ask);
        assert_eq!((times.get(), singles.len()), (2, 1));
        let done = status(&["GOLD"], vec![job("GOLD", 2023, JobState::Done, 100)]);
        step_singles(&mut singles, &done, &ask);
        assert_eq!((times.get(), singles.len()), (2, 0));

        // One that takes longer than an answer may is not asked for again once it has ended.
        let mut slow = vec![Single {
            code: "GOLD".to_owned(),
            year: year(2023, false),
            asked: Instant::now().checked_sub(ANSWER_WITHIN * 2),
            before: vec![],
        }];
        step_singles(&mut slow, &half, &ask);
        assert_eq!((times.get(), slow.len()), (2, 1));
        step_singles(&mut slow, &done, &ask);
        assert_eq!((times.get(), slow.len()), (2, 0));
        // An outcome from before is not taken for the answer.
        let mut again = vec![Single {
            code: "GOLD".to_owned(),
            year: year(2023, false),
            asked: None,
            before: vec![],
        }];
        step_singles(&mut again, &done, &ask);
        step_singles(&mut again, &done, &ask);
        assert_eq!((times.get(), again.len()), (3, 1));
    }

    #[test]
    fn every_currency_pair_of_the_broker_comes_by_itself() {
        let symbol = |code: &str| BrokerSymbol {
            broker: code.to_owned(),
            code: code.to_owned(),
            name: String::new(),
            path: String::new(),
            sent: false,
        };
        let symbols =
            ["EURUSD", "EURUSD_PRO", "GBPNZD", "GBPNZD_PRO", "AUDCADM", "USDPLN_PRO", "AAPL_CFD_US"]
                .map(symbol);
        let now = status(&["GOLD_PRO", "BCHUSD", "EURUSD_PRO"], vec![]);
        assert_eq!(
            automatic_codes(&now, &symbols),
            ["GOLD_PRO", "EURUSD_PRO", "GBPNZD_PRO", "AUDCADM"]
        );
        assert!(automatic_codes(&now, &[]).is_empty());
    }

    #[test]
    fn what_is_wanted_survives_a_restart() {
        let plan = Plan {
            codes: vec!["GOLD".to_owned()],
            from_year: 2021,
            finished: vec![("GOLD".to_owned(), 2022)],
            ..Plan::default()
        };
        let file = std::env::temp_dir().join(format!("dv-piano-{}.json", std::process::id()));
        keep(&file, &plan);
        let read: Plan = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(read, plan);
        std::fs::remove_file(file).unwrap();
    }
}
