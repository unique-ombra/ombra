//! Custom build: what the app asks of MetaTrader 5, through the bridge
//! (`DegenViewFileBridge.mq5`, version 2): to send another of the broker's symbols, and to download
//! the 5-minute bars of years past. Prices still come the other way, through the push API.
//!
//! A command is a small text file in `MQL5\Files\ombra_comandi`; the bridge answers in two files
//! beside it: `ombra_simboli.json`, every symbol the broker has, and `ombra_storico.json`, written
//! at least every ten seconds, how far back the bars go and how the downloads are doing.
//! Everything read here is read on a worker and kept: a frame only takes what was read last.

use crate::clock::now_ms;
use crate::service::metatrader;
use crate::service::work_queue::{self, Pending};
use degenview_data_core::SymbolCode;
use degenview_market::ports::series::SeriesLibrary as _;
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use degenview_market_core::lock::lock;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

const COMMANDS: &str = "ombra_comandi";
const SYMBOLS: &str = "ombra_simboli.json";
const STATUS: &str = "ombra_storico.json";
/// How old the status may be before the bridge counts as gone: it writes every ten seconds.
const ALIVE_MS: i64 = 45_000;
const RECHECK: Duration = Duration::from_secs(1);
/// How long a series' years are kept before they are counted again.
const RECOUNT: Duration = Duration::from_secs(5);

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;

/// A symbol the broker offers.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct BrokerSymbol {
    /// The broker's own name: what [`add`] takes.
    pub broker: String,
    /// The code its series has here, without `CUSTOM:`.
    pub code: String,
    pub name: String,
    /// The broker's folder, `PRO\\FX\\EURUSD.pro`.
    pub path: String,
    /// The bridge sends it already.
    pub sent: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Waiting,
    Working,
    Done,
    /// The broker has no 5-minute bars there.
    None,
    Failed,
}

/// A download that was asked for.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Job {
    pub code: String,
    /// UTC milliseconds, as asked.
    pub from: i64,
    pub to: i64,
    pub state: JobState,
    pub percent: u8,
}

impl Job {
    pub fn is_running(&self) -> bool {
        matches!(self.state, JobState::Waiting | JobState::Working)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Status {
    /// When the bridge wrote it, UTC milliseconds.
    pub at: i64,
    /// MetaTrader is logged in and connected to the broker.
    pub connected: bool,
    pub series: Vec<SentSeries>,
    /// Codes of symbols the terminal would not add.
    #[serde(default)]
    pub refused: Vec<String>,
    pub jobs: Vec<Job>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SentSeries {
    pub code: String,
    /// The broker's own name.
    #[serde(default)]
    pub broker: String,
    /// Where the broker's history starts, UTC milliseconds. Its first years may hold daily bars
    /// only: a download there ends as [`JobState::None`].
    pub m5_from: Option<i64>,
}

impl Status {
    pub fn is_alive(&self) -> bool {
        (now_ms() - self.at).abs() <= ALIVE_MS
    }

    pub fn link(&self) -> Link {
        match (self.is_alive(), self.connected) {
            (true, true) => Link::Ready,
            (true, false) => Link::Offline,
            (false, _) => Link::Silent,
        }
    }

    pub fn sends(&self, code: &str) -> bool {
        self.series.iter().any(|series| series.code == code)
    }
}

/// Whether MetaTrader can be asked for bars now and, if not, why.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Link {
    Ready,
    /// The bridge answers, but the terminal is not connected to the broker.
    Offline,
    /// The bridge says nothing: the terminal is closed, stuck or without it.
    #[default]
    Silent,
}

struct Kept<T> {
    modified: Option<SystemTime>,
    value: Arc<T>,
}

impl<T: Default> Default for Kept<T> {
    fn default() -> Self {
        Self {
            modified: None,
            value: Arc::default(),
        }
    }
}

/// What one look at the files found; None where nothing changed.
type Read = (
    Option<(SystemTime, Status)>,
    Option<(SystemTime, Vec<BrokerSymbol>)>,
);

#[derive(Default)]
struct Cache {
    checked: Option<Instant>,
    reading: Option<Pending<Read>>,
    status: Kept<Status>,
    symbols: Kept<Vec<BrokerSymbol>>,
    years: HashMap<String, (Instant, Arc<Vec<Year>>)>,
    counting: Option<(String, Pending<Vec<Year>>)>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

pub(super) fn folder() -> Option<PathBuf> {
    metatrader::latest(metatrader::files_dirs(), STATUS).filter(|dir| dir.join(STATUS).is_file())
}

/// Looks at the files again when it is time to. Cheap: called by a frame.
fn refresh(cache: &mut Cache) {
    if let Some(pending) = &mut cache.reading
        && let Some((status, symbols)) = pending.poll_or(|| (None, None))
    {
        cache.reading = None;
        if let Some((modified, status)) = status {
            cache.status = Kept {
                modified: Some(modified),
                value: Arc::new(status),
            };
        }
        if let Some((modified, symbols)) = symbols {
            cache.symbols = Kept {
                modified: Some(modified),
                value: Arc::new(symbols),
            };
        }
    }
    if cfg!(test)
        || cache.reading.is_some()
        || cache.checked.is_some_and(|at| at.elapsed() < RECHECK)
    {
        return;
    }
    cache.checked = Some(Instant::now());
    let (status, symbols) = (cache.status.modified, cache.symbols.modified);
    cache.reading = Some(work_queue::ASSETS.start(None, move || {
        let Some(folder) = folder() else {
            return (None, None);
        };
        (
            changed(&folder.join(STATUS), status, |bytes| {
                serde_json::from_slice(bytes).ok()
            }),
            changed(&folder.join(SYMBOLS), symbols, parse_symbols),
        )
    }));
}

fn changed<T>(
    path: &Path,
    known: Option<SystemTime>,
    parse: impl Fn(&[u8]) -> Option<T>,
) -> Option<(SystemTime, T)> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    if known == Some(modified) {
        return None;
    }
    Some((modified, parse(&std::fs::read(path).ok()?)?))
}

fn parse_symbols(bytes: &[u8]) -> Option<Vec<BrokerSymbol>> {
    #[derive(Deserialize)]
    struct File {
        symbols: Vec<BrokerSymbol>,
    }
    serde_json::from_slice::<File>(bytes)
        .ok()
        .map(|file| file.symbols)
}

/// How the bridge stands. The default when there is none: not alive, nothing sent.
pub fn status() -> Arc<Status> {
    let mut cache = lock(&CACHE);
    refresh(&mut cache);
    Arc::clone(&cache.status.value)
}

/// Every symbol of the broker, as the bridge last listed them.
pub fn symbols() -> Arc<Vec<BrokerSymbol>> {
    let mut cache = lock(&CACHE);
    refresh(&mut cache);
    Arc::clone(&cache.symbols.value)
}

/// As [`symbols`], for one who has a single chance to look: read here and now while nothing has been
/// read yet. Not for a frame.
pub fn symbols_now() -> Arc<Vec<BrokerSymbol>> {
    let held = symbols();
    if !held.is_empty() {
        return held;
    }
    let read = folder()
        .and_then(|folder| std::fs::read(folder.join(SYMBOLS)).ok())
        .and_then(|bytes| parse_symbols(&bytes));
    Arc::new(read.unwrap_or_default())
}

/// Asks the bridge to send `broker` from now on, with its history. The series appears in the
/// catalog by itself a few seconds later.
pub fn add(broker: &str) -> Result<(), String> {
    if broker.contains(['|', '\r', '\n']) {
        return Err(broker.to_owned());
    }
    command(&[format!("ADD|{broker}")])
}

/// Asks for the 5-minute bars of every stretch of `year` that has only longer ones. False when
/// nothing is missing.
pub fn download(code: &str, year: &Year) -> Result<bool, String> {
    let lines: Vec<String> = year
        .missing
        .iter()
        .map(|(from, to)| format!("HISTORY|{code}|{}|{}", from / 1_000, to / 1_000))
        .collect();
    if lines.is_empty() {
        return Ok(false);
    }
    command(&lines)?;
    // Counted again soon, and the answer looked for at once.
    let mut cache = lock(&CACHE);
    cache.checked = None;
    Ok(true)
}

fn command(lines: &[String]) -> Result<(), String> {
    let folder = folder().ok_or("MetaTrader 5")?;
    write_command(&folder.join(COMMANDS), lines).map_err(|error| error.to_string())
}

/// Whole, then renamed: the bridge never reads half a command.
fn write_command(folder: &Path, lines: &[String]) -> std::io::Result<()> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(folder)?;
    let name = format!("{}-{:06}", now_ms(), COUNT.fetch_add(1, Ordering::Relaxed));
    let temporary = folder.join(format!("{name}.tmp"));
    std::fs::write(&temporary, lines.join("\r\n") + "\r\n")?;
    std::fs::rename(temporary, folder.join(format!("{name}.txt")))
}

/// The finest bars held of a stretch of history.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Detail {
    Nothing,
    /// Hours, or a few bars.
    Hours,
    Quarters,
    /// Five minutes or less.
    Minutes,
}

/// What is held of one year.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Year {
    pub year: i64,
    /// The coarsest of its months: what the whole year can be played on.
    pub detail: Detail,
    /// The stretches without 5-minute bars, UTC milliseconds, whole months joined. Never reaches
    /// into the days held as 1-minute bars, whose first bar of five a longer one would replace.
    pub missing: Vec<(i64, i64)>,
}

/// The years of `code` from `from_year` to this one, oldest first. None until they are counted; kept
/// afterwards and counted again every few seconds.
pub fn years(code: &str, from_year: i64) -> Option<Arc<Vec<Year>>> {
    let mut cache = lock(&CACHE);
    if let Some((counted, pending)) = &mut cache.counting
        && let Some(found) = pending.poll_or(Vec::new)
    {
        let counted = std::mem::take(counted);
        cache.counting = None;
        cache.years.insert(counted, (Instant::now(), Arc::new(found)));
    }
    let known = cache.years.get(code).cloned();
    let fresh = known.as_ref().is_some_and(|(at, _)| at.elapsed() < RECOUNT);
    if !fresh && cache.counting.is_none() && !cfg!(test) {
        let owned = code.to_owned();
        let job = work_queue::ASSETS.start(None, move || {
            count(&owned, from_year, now_ms()).unwrap_or_default()
        });
        cache.counting = Some((code.to_owned(), job));
    }
    known.map(|(_, years)| years)
}

/// [`years`], counted now, for a thread that may wait: it takes a tenth of a second. What it finds
/// is kept for the frames too.
pub fn count_years(code: &str, from_year: i64) -> Option<Arc<Vec<Year>>> {
    let found = Arc::new(count(code, from_year, now_ms())?);
    lock(&CACHE)
        .years
        .insert(code.to_owned(), (Instant::now(), Arc::clone(&found)));
    Some(found)
}

fn count(code: &str, from_year: i64, now: i64) -> Option<Vec<Year>> {
    let code = SymbolCode::parse(code).ok()?;
    let store = crate::service::custom::library().observations().ok()?;
    let density = |edges: &[i64], step| store.density(&code, edges, step).ok();
    let mut months = stretches(&month_edges(from_year, now), density)?;
    // Minutes start on some day of a month: what comes before it is a stretch of its own.
    if let Some(at) = months.iter().position(|month| month.off_fives > 0) {
        let days: Vec<i64> = (months[at].from..months[at].to)
            .step_by(DAY_MS as usize)
            .chain([months[at].to])
            .collect();
        let fives = density(&days, 5 * MINUTE_MS)?;
        if let Some(day) = fives.iter().position(|(_, off)| *off > 0)
            && day > 0
        {
            let parts = stretches(&[days[0], days[day], months[at].to], density)?;
            months.splice(at..=at, parts);
        }
    }
    Some(years_of(&months))
}

/// What is held between each two of `edges`.
fn stretches(
    edges: &[i64],
    density: impl Fn(&[i64], i64) -> Option<Vec<(u64, u64)>>,
) -> Option<Vec<Stretch>> {
    let hours = density(edges, 60 * MINUTE_MS)?;
    let quarters = density(edges, 15 * MINUTE_MS)?;
    let fives = density(edges, 5 * MINUTE_MS)?;
    Some(
        edges
            .windows(2)
            .enumerate()
            .map(|(at, edge)| Stretch {
                from: edge[0],
                to: edge[1],
                bars: hours[at].0,
                off_hours: hours[at].1,
                off_quarters: quarters[at].1,
                off_fives: fives[at].1,
            })
            .collect(),
    )
}

/// The first of every month from January of `from_year`, and `now` at the end.
fn month_edges(from_year: i64, now: i64) -> Vec<i64> {
    let (this_year, this_month, _) = civil_from_days(now.div_euclid(DAY_MS));
    let mut edges: Vec<i64> = (from_year..=this_year)
        .flat_map(|year| (1..=12).map(move |month| (year, month)))
        .take_while(|month| *month <= (this_year, this_month))
        .map(|(year, month)| days_from_civil(year, month, 1) * DAY_MS)
        .collect();
    if edges.last().is_some_and(|last| *last < now) {
        edges.push(now);
    }
    edges
}

/// A month, or a part of one.
struct Stretch {
    from: i64,
    to: i64,
    bars: u64,
    /// Bars that do not open on the hour.
    off_hours: u64,
    /// Bars that do not open on a quarter of an hour: 5-minute or 1-minute ones.
    off_quarters: u64,
    /// Bars that do not open on a multiple of five minutes: 1-minute ones.
    off_fives: u64,
}

impl Stretch {
    /// Judged by how the bars fall, not by how many there are: a share is traded for a few hours a
    /// day and a pair all day long. Of 5-minute bars two in three open off the quarters, of quarters
    /// three in four off the hour.
    fn detail(&self) -> Detail {
        if self.bars == 0 {
            Detail::Nothing
        } else if self.off_quarters * 2 >= self.bars {
            Detail::Minutes
        } else if self.off_hours * 2 >= self.bars {
            Detail::Quarters
        } else {
            Detail::Hours
        }
    }
}

fn years_of(months: &[Stretch]) -> Vec<Year> {
    let mut years: Vec<Year> = Vec::new();
    for month in months {
        let (year, ..) = civil_from_days(month.from.div_euclid(DAY_MS));
        let detail = month.detail();
        if years.last().is_none_or(|last| last.year != year) {
            years.push(Year {
                year,
                detail,
                missing: Vec::new(),
            });
        }
        let Some(last) = years.last_mut() else {
            continue;
        };
        last.detail = last.detail.min(detail);
        if detail == Detail::Minutes {
            continue;
        }
        match last.missing.last_mut() {
            Some((_, to)) if *to == month.from => *to = month.to,
            _ => last.missing.push((month.from, month.to)),
        }
    }
    years
}

/// The running download of `year` of `code`, as a share from 0 to 1 of what was asked.
pub fn progress(status: &Status, code: &str, year: i64) -> Option<f32> {
    let of_year = |job: &&Job| {
        job.code == code && civil_from_days(job.from.div_euclid(DAY_MS)).0 == year
    };
    let jobs: Vec<&Job> = status.jobs.iter().filter(of_year).collect();
    if !jobs.iter().any(|job| job.is_running()) {
        return None;
    }
    let span = |job: &Job| (job.to - job.from) as f64;
    let whole: f64 = jobs.iter().map(|job| span(job)).sum();
    let done: f64 = jobs
        .iter()
        .map(|job| span(job) * if job.is_running() { f64::from(job.percent) / 100.0 } else { 1.0 })
        .sum();
    Some((done / whole.max(1.0)) as f32)
}

/// Whether the last download of `year` of `code` ended with nothing: the broker has no such bars.
pub fn has_none(status: &Status, code: &str, year: i64) -> bool {
    let mut jobs = status
        .jobs
        .iter()
        .filter(|job| {
            job.code == code && civil_from_days(job.from.div_euclid(DAY_MS)).0 == year
        })
        .peekable();
    jobs.peek().is_some() && jobs.all(|job| matches!(job.state, JobState::None | JobState::Failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    const YEAR_2024: i64 = 1_704_067_200_000;

    fn month(index: i64, bars: u64, off: [u64; 3]) -> Stretch {
        let from = days_from_civil(2024, index, 1) * DAY_MS;
        Stretch {
            from,
            to: if index == 12 {
                days_from_civil(2025, 1, 1) * DAY_MS
            } else {
                days_from_civil(2024, index + 1, 1) * DAY_MS
            },
            bars,
            off_hours: off[0],
            off_quarters: off[1],
            off_fives: off[2],
        }
    }

    #[test]
    fn a_year_is_as_good_as_its_worst_month_and_asks_only_for_what_is_missing() {
        // As a pair has them: hours, quarters, five minutes, quarters and one minute.
        let months = [
            month(1, 520, [0, 0, 0]),
            month(2, 2_070, [1_550, 0, 0]),
            month(3, 6_200, [5_680, 4_130, 0]),
            month(4, 2_000, [1_500, 0, 0]),
            month(5, 30_000, [29_500, 28_000, 24_000]),
        ];
        assert_eq!(
            months.iter().map(Stretch::detail).collect::<Vec<_>>(),
            [
                Detail::Hours,
                Detail::Quarters,
                Detail::Minutes,
                Detail::Quarters,
                Detail::Minutes
            ]
        );
        // A share traded six hours and a half a day: 78 bars of five minutes, 26 quarters.
        assert_eq!(month(6, 1_638, [1_500, 1_092, 0]).detail(), Detail::Minutes);
        assert_eq!(month(6, 546, [400, 0, 0]).detail(), Detail::Quarters);
        assert_eq!(month(6, 0, [0, 0, 0]).detail(), Detail::Nothing);
        let years = years_of(&months);
        assert_eq!(years.len(), 1);
        assert_eq!((years[0].year, years[0].detail), (2024, Detail::Hours));
        assert_eq!(
            years[0].missing,
            [
                (YEAR_2024, months[2].from),
                (months[3].from, months[4].from)
            ]
        );
    }

    #[test]
    fn months_run_from_january_to_now() {
        let now = days_from_civil(2025, 2, 10) * DAY_MS;
        let edges = month_edges(2024, now);
        assert_eq!(edges.len(), 15);
        assert_eq!((edges[0], *edges.last().unwrap()), (YEAR_2024, now));
        assert_eq!(edges[13], days_from_civil(2025, 2, 1) * DAY_MS);
    }

    #[test]
    fn the_bridges_files_are_read_and_a_command_is_written_whole() {
        let status: Status = serde_json::from_str(
            r#"{"version":2,"at":1,"connected":true,"max_bars":1000000,"series":[{"code":"GOLD_PRO","broker":"GOLD.pro","synced":true,"m5_from":null}],"jobs":[{"code":"GOLD_PRO","from":1704067200000,"to":1711929600000,"state":"done","percent":100,"bars":5},{"code":"GOLD_PRO","from":1711929600000,"to":1719792000000,"state":"working","percent":50,"bars":5}]}"#,
        )
        .unwrap();
        assert!(!status.is_alive() && status.sends("GOLD_PRO"));
        assert_eq!(status.link(), Link::Silent);
        let now = Status { at: now_ms(), ..status.clone() };
        assert_eq!(now.link(), Link::Ready);
        let offline = Status { connected: false, ..now };
        assert_eq!(offline.link(), Link::Offline);
        let half = progress(&status, "GOLD_PRO", 2024).unwrap();
        assert!((half - 0.75).abs() < 0.01, "{half}");
        assert_eq!(progress(&status, "GOLD_PRO", 2023), None);
        assert!(!has_none(&status, "GOLD_PRO", 2024));
        let symbols = parse_symbols(
            br#"{"symbols":[{"broker":"EURJPY.pro","code":"EURJPY_PRO","name":"Euro","path":"PRO\\FX\\EURJPY.pro","sent":false}]}"#,
        )
        .unwrap();
        assert_eq!(symbols[0].broker, "EURJPY.pro");

        let folder = std::env::temp_dir().join(format!("dv-comandi-{}", std::process::id()));
        write_command(&folder, &["ADD|EURJPY.pro".to_owned()]).unwrap();
        let files: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path().extension().unwrap(), "txt");
        assert_eq!(std::fs::read_to_string(files[0].path()).unwrap(), "ADD|EURJPY.pro\r\n");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
