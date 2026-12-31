//! Custom build: how many bytes of a history download are here, and how long the rest will take.
//! The bridge's percentages count only the 5-minute bars it has sent, which come last: before them
//! MetaTrader 5 gets the bars of every pair from the broker, and that can take a long while. What it
//! gets lands in one file for each pair and year (`Bases/<server>/history/<symbol>/<year>.hcc`,
//! the newest year first), so the files say how far it is.

use crate::service::history_plan::{FIRST_YEAR, PairState, View};
use crate::service::metatrader_bridge::{BrokerSymbol, Status};
use degenview_market_core::calendar::civil_from_days;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A year of one pair in MetaTrader's files: 22 MB for nearly every pair, whatever the year.
const YEAR_BYTES: u64 = 22_200_000;
/// Seconds a year of one pair takes to come from the broker, and to be sent here as 5-minute bars.
/// Only their proportion matters: how fast it really goes is measured.
const FETCH_SECONDS: f64 = 5.0;
const SEND_SECONDS: f64 = 40.0;
/// The speed is that of the last minutes: between two pairs nothing seems to move for a few.
const WINDOW: Duration = Duration::from_secs(20 * 60);
const SAMPLE_EVERY: Duration = Duration::from_secs(10);
/// No time is given before this much was watched.
const WATCHED: Duration = Duration::from_secs(3 * 60);
/// How long nothing may arrive before it is said.
const STILL: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrived {
    /// In MetaTrader's files now, what was there before included.
    pub bytes: u64,
    /// What they will hold about, once all is here.
    pub expected: u64,
    pub of_pair: HashMap<String, u64>,
    /// About how long the rest takes. None until it can be told.
    pub left: Option<Duration>,
    /// Nothing has moved for this long, though MetaTrader answers.
    pub still: Option<Duration>,
}

/// The work left at some moments, in seconds of a computer of usual speed.
#[derive(Default)]
pub struct Watch {
    samples: VecDeque<(Instant, f64)>,
    moved: Option<(Instant, u64, f32)>,
}

impl Watch {
    /// What is here of `view`'s pairs. `files` is the terminal's `MQL5/Files`.
    pub fn look(
        &mut self,
        view: &View,
        status: &Status,
        symbols: &[BrokerSymbol],
        files: Option<&Path>,
        this_year: i64,
        is_ready: bool,
    ) -> Option<Arrived> {
        let folders = histories(files?);
        let mut arrived = Arrived::default();
        let mut work = 0.0;
        for pair in &view.pairs {
            if pair.state == PairState::Refused {
                continue;
            }
            let sent = status.series.iter().find(|series| series.code == pair.code);
            let broker = sent.map(|series| series.broker.as_str()).or_else(|| {
                (symbols.iter())
                    .find(|symbol| symbol.code == pair.code)
                    .map(|symbol| symbol.broker.as_str())
            });
            // The broker may start later than what is asked for.
            let first = sent
                .and_then(|series| series.m5_from)
                .map_or(FIRST_YEAR, |from| civil_from_days(from.div_euclid(86_400_000)).0)
                .clamp(FIRST_YEAR, this_year);
            let held = broker.map_or_else(Vec::new, |broker| years_of(&folders, broker, first));
            let bytes: u64 = held.iter().map(|(_, size)| size).sum();
            let share = match pair.state {
                PairState::Running(share) => f64::from(share),
                PairState::Done | PairState::Refused => 1.0,
            };
            let missing = if share >= 1.0 {
                0
            } else {
                let oldest = held.iter().map(|(year, _)| *year).min().unwrap_or(this_year + 1);
                (oldest - first).max(0) as u64
            };
            arrived.bytes += bytes;
            arrived.expected += bytes + missing * YEAR_BYTES;
            arrived.of_pair.insert(pair.code.clone(), bytes);
            let years = (this_year - view.from_year + 1).max(1) as f64;
            work += missing as f64 * FETCH_SECONDS + (1.0 - share) * years * SEND_SECONDS;
        }
        if is_ready {
            self.note(Instant::now(), work, arrived.bytes, view.share());
            (arrived.left, arrived.still) = self.outlook(Instant::now());
        } else {
            // The time it stood still says nothing of its speed.
            *self = Self::default();
        }
        Some(arrived)
    }

    fn note(&mut self, now: Instant, work: f64, bytes: u64, share: f32) {
        if self.moved.is_none_or(|(_, was, sent)| (was, sent) != (bytes, share)) {
            self.moved = Some((now, bytes, share));
        }
        // More to do than before: pairs came in, or another download began.
        if self.samples.back().is_some_and(|(_, before)| work > before + SEND_SECONDS) {
            self.samples.clear();
        }
        if (self.samples.back()).is_none_or(|(at, _)| now.duration_since(*at) >= SAMPLE_EVERY) {
            self.samples.push_back((now, work));
        }
        while self.samples.len() > 2 && now.duration_since(self.samples[0].0) > WINDOW {
            self.samples.pop_front();
        }
    }

    /// How long the rest takes, and how long nothing has moved.
    fn outlook(&self, now: Instant) -> (Option<Duration>, Option<Duration>) {
        let still = self
            .moved
            .map(|(at, ..)| now.duration_since(at))
            .filter(|still| *still >= STILL);
        let left = self.samples.front().zip(self.samples.back()).and_then(|(first, last)| {
            let watched = last.0.duration_since(first.0);
            let done = first.1 - last.1;
            (watched >= WATCHED && done > 0.0 && still.is_none())
                .then(|| Duration::try_from_secs_f64(last.1 * watched.as_secs_f64() / done).ok())?
        });
        (left, still)
    }
}

/// The `history` folder of every server this terminal has bars of.
fn histories(files: &Path) -> Vec<PathBuf> {
    let Some(data) = files.parent().and_then(Path::parent) else {
        return Vec::new();
    };
    // Wine's and Windows' folders have no case, some disks of a Mac do.
    let bases = ["Bases", "bases"].map(|name| data.join(name));
    let bases = bases.iter().find(|folder| folder.is_dir());
    bases
        .and_then(|folder| std::fs::read_dir(folder).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|server| server.path().join("history"))
        .filter(|history| history.is_dir())
        .collect()
}

/// The years of `broker` from `first` on and their sizes, from the server that has the most of them.
fn years_of(histories: &[PathBuf], broker: &str, first: i64) -> Vec<(i64, u64)> {
    let of = |history: &PathBuf| -> Vec<(i64, u64)> {
        std::fs::read_dir(history.join(broker))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let year = name.to_str()?.strip_suffix(".hcc")?.parse().ok()?;
                Some((year, entry.metadata().ok()?.len()))
            })
            .filter(|(year, _)| *year >= first)
            .collect()
    };
    histories
        .iter()
        .map(of)
        .max_by_key(|years| years.iter().map(|(_, size)| size).sum::<u64>())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::history_plan::Pair;
    use crate::service::metatrader_bridge::SentSeries;

    fn view(share: f32) -> View {
        View {
            from_year: 2019,
            pairs: vec![Pair {
                code: "GOLD_PRO".to_owned(),
                state: PairState::Running(share),
            }],
            ..View::default()
        }
    }

    #[test]
    fn the_files_of_the_terminal_say_how_much_is_here() {
        let data = std::env::temp_dir().join(format!("dv-arrivi-{}", std::process::id()));
        let files = data.join("MQL5/Files");
        let gold = data.join("Bases/Broker/history/GOLD.pro");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::create_dir_all(gold.join("cache")).unwrap();
        // One of before the first year asked for does not count.
        for (year, size) in [(2014, 900), (2025, 2_000), (2026, 1_000)] {
            std::fs::write(gold.join(format!("{year}.hcc")), vec![0; size]).unwrap();
        }
        let status = Status {
            series: vec![SentSeries {
                code: "GOLD_PRO".to_owned(),
                broker: "GOLD.pro".to_owned(),
                m5_from: None,
            }],
            ..Status::default()
        };
        // From 2015 to 2024 ten years are missing.
        let look = |view: &View| {
            Watch::default().look(view, &status, &[], Some(&files), 2026, true).unwrap()
        };
        let arrived = look(&view(0.0));
        assert_eq!(arrived.bytes, 3_000);
        assert_eq!(arrived.expected, 3_000 + 10 * YEAR_BYTES);
        assert_eq!(arrived.of_pair["GOLD_PRO"], 3_000);
        assert_eq!((arrived.left, arrived.still), (None, None));
        assert_eq!(look(&view(1.0)).expected, 3_000);
        assert_eq!(Watch::default().look(&view(0.0), &status, &[], None, 2026, true), None);
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn the_time_left_is_measured_and_a_standstill_is_said() {
        let start = Instant::now();
        let after = |minutes: u64| start + Duration::from_secs(minutes * 60);
        let mut watch = Watch::default();
        watch.note(start, 1_000.0, 0, 0.0);
        assert_eq!(watch.outlook(start), (None, None));
        watch.note(after(5), 900.0, 10, 0.0);
        // A tenth in five minutes: nine more tenths.
        assert_eq!(watch.outlook(after(5)).0, Some(Duration::from_secs(45 * 60)));
        for minute in 6..=20 {
            watch.note(after(minute), 900.0, 10, 0.0);
        }
        assert_eq!(
            watch.outlook(after(20)),
            (None, Some(Duration::from_secs(15 * 60)))
        );
        watch.note(after(21), 890.0, 11, 0.0);
        assert_eq!(watch.outlook(after(21)).1, None);
        // More was asked for: the speed is measured anew.
        watch.note(after(22), 5_000.0, 11, 0.0);
        assert_eq!(watch.outlook(after(22)).0, None);
    }
}
