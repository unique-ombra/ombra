//! Custom build: the backtest's own store, apart from the app's database: every closed trade, the
//! replay runs they were taken in (each kept or discarded when it ends), the backtest's settings
//! and the strategy checklist, in `Backtest/journal.json` in the app's data folder.

use degenview_market_core::market::custom;
use super::session::Session;
use super::strategy::{ChecklistMark, Strategy};
use super::trade::{AutoPartial, ExitKind};
use crate::model::forecast::position::Side;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Bumped by every save, so a workspace (a tab) holding an older copy reads the file again
/// before it uses or writes it: every tab has its own copy of the one journal.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// One closed trade.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct TradeRecord {
    /// Unique for every trade ever recorded.
    pub uid: u64,
    /// The replay run it was taken in.
    pub run_id: u64,
    pub symbol: String,
    pub timeframe: String,
    pub side: Side,
    pub entry_ms: i64,
    pub exit_ms: i64,
    pub entry: f64,
    pub stop: f64,
    pub target: f64,
    pub exit: f64,
    pub kind: ExitKind,
    /// The result in R (one R = the distance to the stop at entry).
    pub r: f64,
    pub pips: f64,
    pub planned_rr: f64,
    pub mfe_r: f64,
    pub mae_r: f64,
    pub session: Session,
    pub break_even: bool,
    /// Parts closed before the rest; `r` and `pips` already weigh them in.
    #[serde(default)]
    pub partials: Vec<PartialRecord>,
    /// How much of the checklist was ticked: in the sheet that opens when the trade closes (older
    /// trades: when the position was drawn).
    #[serde(default)]
    pub checklist: Option<ChecklistMark>,
    /// The points ticked in that sheet, by their titles.
    #[serde(default)]
    pub checked: Vec<String>,
    /// The picture of the chart as the trade closed: a file in `Backtest/screenshots`.
    #[serde(default)]
    pub screenshot: Option<String>,
    /// Custom build: the high-impact news of its market near the entry
    /// ([`crate::backtest::news::around`]); `None` when no calendar was there to look in.
    #[serde(default)]
    pub news: Option<Vec<String>>,
}

/// A part of a trade closed before the rest.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct PartialRecord {
    pub at_ms: i64,
    pub price: f64,
    /// The share of the whole position, 0..1.
    pub fraction: f64,
    /// That part's own result in R.
    pub r: f64,
}

impl TradeRecord {
    /// Won, lost or flat by its result in R, however it closed: a break-even exit after a
    /// partial taken in profit (+0.5R) is a win, as the account sees it.
    pub fn outcome(&self) -> Outcome {
        if self.r > 0.02 {
            Outcome::Win
        } else if self.r < -0.02 {
            Outcome::Loss
        } else {
            Outcome::BreakEven
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Win,
    Loss,
    BreakEven,
}

/// The simulated account's balance when none was chosen.
pub const DEFAULT_BALANCE: f64 = 10_000.0;

/// The backtest's settings.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    /// Move the stop to the entry once the trade is this many R in profit.
    pub break_even_r: Option<f64>,
    /// Account percentage risked per trade, for the results in %.
    pub risk_percent: f64,
    /// Close part of every trade once it is this many R in profit.
    pub auto_partial: Option<AutoPartial>,
    /// Custom build: the simulated account's starting balance, for the results in money.
    pub balance: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            break_even_r: None,
            risk_percent: 1.0,
            auto_partial: None,
            balance: DEFAULT_BALANCE,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Journal {
    pub trades: Vec<TradeRecord>,
    pub settings: Settings,
    /// Each replay run by id: its symbol and where it started, for the run picker.
    pub runs: Vec<Run>,
    /// The checklist shown on the charts.
    pub strategy: Strategy,
    /// The save this copy was read at or wrote.
    #[serde(skip)]
    generation: u64,
    /// What went wrong reading the file, to be said to the person.
    #[serde(skip)]
    pub notice: Option<String>,
    /// The file could not be read nor put aside: nothing is written over it.
    #[serde(skip)]
    locked: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Run {
    pub id: u64,
    pub symbol: String,
    pub start_ms: i64,
    /// The name it was saved under; empty for the one made of its symbol and start.
    #[serde(default)]
    pub name: String,
    /// Kept when it ended. A run still going, or ended while the app closed, is not yet.
    #[serde(default = "kept")]
    pub saved: bool,
}

fn kept() -> bool {
    true
}

impl Run {
    /// Its name, or its symbol and the day it starts on.
    pub fn label(&self) -> String {
        if self.name.trim().is_empty() {
            let start = super::session::local_text(self.start_ms);
            let day = start.split(' ').next().unwrap_or_default();
            format!("{} · {day}", custom::shown(&self.symbol))
        } else {
            self.name.trim().to_owned()
        }
    }
}

impl Journal {
    /// The folder of the trades' pictures; none under test.
    pub fn screenshot_dir() -> Option<PathBuf> {
        Self::path().and_then(|path| path.parent().map(|dir| dir.join("screenshots")))
    }

    /// Where the picture called `name` is.
    pub fn screenshot_path(name: &str) -> Option<PathBuf> {
        Self::screenshot_dir().map(|dir| dir.join(name))
    }

    /// Opens a trade's picture in the system's image viewer.
    pub fn open_screenshot(name: &str) {
        let Some(path) = Self::screenshot_path(name).filter(|path| path.exists()) else {
            return;
        };
        let mut command = if cfg!(target_os = "macos") {
            std::process::Command::new("open")
        } else if cfg!(windows) {
            let mut command = std::process::Command::new("explorer");
            command.arg("/open,");
            command
        } else {
            std::process::Command::new("xdg-open")
        };
        let _ = command.arg(path).spawn();
    }

    /// Deletes the pictures of `trades`.
    fn delete_screenshots<'a>(trades: impl Iterator<Item = &'a TradeRecord>) {
        for name in trades.filter_map(|trade| trade.screenshot.as_deref()) {
            if let Some(path) = Self::screenshot_path(name) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// The journal's file; none under test, so a test never reads or writes the real one.
    fn path() -> Option<PathBuf> {
        if cfg!(test) {
            return None;
        }
        crate::paths::data_dir().map(|dir| dir.join("Backtest").join("journal.json"))
    }

    pub fn load() -> Self {
        let generation = GENERATION.load(Ordering::Relaxed);
        let mut journal = Self::path().map(|path| Self::read_from(&path)).unwrap_or_default();
        journal.generation = generation;
        journal
    }

    /// The copy of the journal before its last save, beside it.
    fn previous_of(path: &Path) -> PathBuf {
        path.with_file_name("journal.precedente.json")
    }

    /// The journal at `path`. One that is there but cannot be read is never taken for an empty
    /// one, which the next save would write over it: it is put aside, and the copy of before the
    /// last save is used.
    fn read_from(path: &Path) -> Self {
        let read = |path: &Path| -> std::io::Result<Self> {
            Ok(serde_json::from_slice(&std::fs::read(path)?)?)
        };
        let error = match read(path) {
            Ok(journal) => return journal,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => error,
        };
        eprintln!("backtest journal: {error}");
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let aside = format!("journal.danneggiato-{stamp}.json");
        if std::fs::rename(path, path.with_file_name(&aside)).is_err() {
            return Self {
                notice: Some("Storico non leggibile: le nuove operazioni non vengono salvate".to_owned()),
                locked: true,
                ..Self::default()
            };
        }
        let (mut journal, found) = match read(&Self::previous_of(path)) {
            Ok(journal) => (journal, "recuperata la copia precedente"),
            Err(_) => (Self::default(), "nessuna copia da recuperare"),
        };
        journal.notice = Some(format!("Storico danneggiato, {found} (originale in {aside})"));
        // Back in its place, so that every window reads the same one.
        journal.write_to(path);
        journal
    }

    /// Writes the journal at `path` through a temporary file, so a crash never leaves half of it,
    /// and keeps the one it replaces.
    fn write_to(&self, path: &Path) {
        if self.locked {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let Ok(bytes) = serde_json::to_vec_pretty(self) else {
            return;
        };
        let temporary = path.with_extension("json.tmp");
        if std::fs::write(&temporary, bytes).is_ok() {
            if path.exists() {
                let _ = std::fs::copy(path, Self::previous_of(path));
            }
            let _ = std::fs::rename(&temporary, path);
        }
    }

    /// Reads the file again when another tab saved since this copy was read.
    pub fn refresh(&mut self) {
        if Self::path().is_some() && self.generation != GENERATION.load(Ordering::Relaxed) {
            let notice = self.notice.take();
            *self = Self::load();
            self.notice = self.notice.take().or(notice);
        }
    }

    /// Writes the journal whole.
    pub fn save(&mut self) {
        let Some(path) = Self::path() else {
            return;
        };
        self.generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
        self.write_to(&path);
    }

    /// Puts `record` in, replacing the one with its uid. `true` when anything changed.
    pub fn upsert(&mut self, record: TradeRecord) -> bool {
        match self.trades.iter_mut().find(|trade| trade.uid == record.uid) {
            Some(existing) if *existing == record => false,
            Some(existing) => {
                *existing = record;
                true
            }
            None => {
                self.trades.push(record);
                true
            }
        }
    }

    /// Takes a trade out for good (from the dashboard), its picture too.
    pub fn delete(&mut self, uid: u64) -> bool {
        Self::delete_screenshots(self.trades.iter().filter(|trade| trade.uid == uid));
        self.remove(uid)
    }

    pub fn remove(&mut self, uid: u64) -> bool {
        let before = self.trades.len();
        self.trades.retain(|trade| trade.uid != uid);
        before != self.trades.len()
    }

    pub fn run(&self, id: u64) -> Option<&Run> {
        self.runs.iter().find(|run| run.id == id)
    }

    pub fn trades_of(&self, run_id: u64) -> impl Iterator<Item = &TradeRecord> {
        self.trades.iter().filter(move |trade| trade.run_id == run_id)
    }

    /// Keeps run `id` under `name`.
    pub fn keep_run(&mut self, id: u64, name: &str) {
        if let Some(run) = self.runs.iter_mut().find(|run| run.id == id) {
            run.saved = true;
            run.name = name.trim().to_owned();
        }
    }

    /// Forgets run `id` and every trade taken in it, their pictures too.
    pub fn discard_run(&mut self, id: u64) {
        Self::delete_screenshots(self.trades.iter().filter(|trade| trade.run_id == id));
        self.trades.retain(|trade| trade.run_id != id);
        self.runs.retain(|run| run.id != id);
    }

    /// Runs that hold trades, newest first: the dashboard's picker.
    pub fn runs_with_trades(&self) -> Vec<&Run> {
        let mut runs: Vec<&Run> = self
            .runs
            .iter()
            .filter(|run| self.trades.iter().any(|trade| trade.run_id == run.id))
            .collect();
        runs.sort_by_key(|run| std::cmp::Reverse(run.id));
        runs
    }

    /// Writes every trade as CSV, for a spreadsheet.
    pub fn csv(trades: &[&TradeRecord]) -> String {
        let mut out = String::from(
            "symbol,timeframe,side,session,entry_time,exit_time,entry,stop,target,exit,exit_kind,r,pips,planned_rr,mfe_r,mae_r,break_even,partials,checklist,checked,screenshot,news\n",
        );
        for trade in trades {
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{},{:.2},{:.1},{:.2},{:.2},{:.2},{},{},{},{},{},{}\n",
                trade.symbol,
                trade.timeframe,
                if trade.side == Side::Long { "long" } else { "short" },
                trade.session.label(),
                super::session::local_text(trade.entry_ms),
                super::session::local_text(trade.exit_ms),
                trade.entry,
                trade.stop,
                trade.target,
                trade.exit,
                trade.kind.label(),
                trade.r,
                trade.pips,
                trade.planned_rr,
                trade.mfe_r,
                trade.mae_r,
                trade.break_even,
                trade
                    .partials
                    .iter()
                    .map(|part| format!("{:.0}% {:+.2}R", part.fraction * 100.0, part.r))
                    .collect::<Vec<_>>()
                    .join(" / "),
                trade
                    .checklist
                    .map(|mark| format!("{}/{}", mark.done, mark.of))
                    .unwrap_or_default(),
                trade.checked.join(" / ").replace(',', ";"),
                trade.screenshot.as_deref().unwrap_or_default(),
                trade.news.as_deref().unwrap_or_default().join(" / ").replace(',', ";"),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Journal {
        let mut journal = Journal::default();
        journal.runs.push(Run {
            id: 1,
            symbol: "GOLD_PRO".into(),
            start_ms: 0,
            name: name.into(),
            saved: true,
        });
        journal
    }

    /// A damaged file is put aside and the copy of before the last save comes back: the history
    /// is never replaced by an empty one.
    #[test]
    fn a_damaged_journal_is_kept_and_the_copy_before_it_comes_back() {
        let dir = std::env::temp_dir().join(format!("degenview-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("journal.json");
        assert!(Journal::read_from(&path).notice.is_none(), "no file yet is no fault");

        named("prima").write_to(&path);
        named("dopo").write_to(&path);
        assert_eq!(Journal::read_from(&path).runs[0].name, "dopo");

        std::fs::write(&path, b"{ \"trades\": [").unwrap();
        let back = Journal::read_from(&path);
        assert_eq!(back.runs[0].name, "prima");
        assert!(back.notice.is_some());
        let aside = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .find(|entry| entry.file_name().to_string_lossy().starts_with("journal.danneggiato"))
            .expect("put aside");
        assert_eq!(std::fs::read(aside.path()).unwrap(), b"{ \"trades\": [");
        assert_eq!(Journal::read_from(&path).runs[0].name, "prima", "and back in its place");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
