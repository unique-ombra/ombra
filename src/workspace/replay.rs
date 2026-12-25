//! Replay: the bar, its timeline, and starting, stepping and stopping it.

use super::ChartWorkspace;
use super::chart::Chart;
use crate::i18n::tr;
use crate::model::{
    ClockCommand, ReplayCommand, ReplayEngine, ReplayError, ReplayInterval, ReplayStart,
    ReplayStatus, ReplayView,
};
use crate::ui::ReplayGap;
use crate::ui::replay::bar::{self, ReplayBarAction, ReplayBarInput};
use crate::service::history_plan;
use crate::service::metatrader_bridge::{self, Job, JobState, Status, Year};
use crate::service::work_queue::{self, Pending};
use crate::ui::replay::date_sheet::{
    self, History, HistoryYear, ReplayDateSheetResult, ReplayDateSheetState, YearState,
};
use crate::ui::replay::history_sheet::{self, HistorySheetState};
use degenview_data_core::SeriesRef;
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::borrow::Cow;
use std::collections::HashSet;
use eframe::egui;
use std::time::{Duration, Instant};

/// The bars a replay steps through: whose they are and how they are cut.
#[derive(Clone, Copy, Debug)]
pub(super) struct ReplaySource {
    /// `None` once the chart ids no longer mean what they did (another layout was opened).
    chart_id: Option<u64>,
    timeframe: Timeframe,
    grid: Grid,
}

/// Custom build: the bars the replay last stood on, up to the moment it had reached on them
/// (see [`fine_from`]): what a coarser timeframe's bar that is not over yet is built from.
struct FineBars {
    symbol: String,
    timeframe: Timeframe,
    /// The moment they were taken at: the bars opening before it, as far back as they were loaded.
    upto_ms: i64,
    /// Where the chart's loaded history began when they were taken.
    loaded_from_ms: Option<i64>,
    bars: Vec<Kline>,
}

/// Custom build: where the replay stood when its bars last changed timeframe.
#[derive(Clone, Copy, Debug)]
struct Anchor {
    /// The open time of the bar it was put on.
    at: i64,
    /// The moment it had reached.
    moment: i64,
    /// The time it said it stood at.
    shown: i64,
}

/// How far back [`FineBars`] look for a week's bar that is still forming, and a day more.
const WEEK_SPAN_MS: i64 = 8 * 24 * 3_600_000;

/// Where the longest bar that can still be forming at `moment` opens: the year's, or a week's
/// begun in the year before. Any shorter span leaves a month's bar with nothing to be built from
/// once the month is older than it, and the monthly chart a month behind the others.
fn fine_from(moment: i64, grid: Grid) -> i64 {
    grid.bucket_start_ms(Timeframe::YEAR_1, moment - 1)
        .min(moment - WEEK_SPAN_MS)
}

/// `candles` with `forming` as their newest bar: in place of the bar that opens when it does,
/// or after the rest.
pub(super) fn with_forming(candles: &[Kline], forming: Option<Kline>) -> Cow<'_, [Kline]> {
    let Some(bar) = forming else {
        return Cow::Borrowed(candles);
    };
    let mut shown = candles.to_vec();
    match shown.last_mut() {
        Some(last) if last.open_time == bar.open_time => *last = bar,
        _ => shown.push(bar),
    }
    Cow::Owned(shown)
}

/// The newest open time a bar of `timeframe` can have and be over by `end_ms`.
fn newest_over_by(end_ms: i64, timeframe: Timeframe, grid: Grid) -> i64 {
    let start = grid.bucket_start_ms(timeframe, end_ms);
    if grid.session_end_ms(timeframe, start) <= end_ms {
        grid.next_bucket_start_ms(timeframe, start) - 1
    } else {
        start - 1
    }
}

/// Custom build: a date chosen before the oldest candle the chart holds: the replay starts once
/// the older ones are in.
struct PendingStart {
    chart_id: u64,
    ms: i64,
    symbol: String,
    timeframe: Timeframe,
}

/// Custom build: the first year the date sheet lists.
const FIRST_YEAR: i64 = crate::service::history_plan::FIRST_YEAR;
/// How long a download just asked for may go without a word from the bridge.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// Custom build: a download asked for that the bridge has not taken up yet.
struct Asked {
    code: String,
    year: i64,
    at: Instant,
    /// What it said of that year before.
    jobs: Vec<Job>,
}

/// Custom build: what the open date sheet knows of a series MetaTrader sends.
#[derive(Default)]
struct SheetHistory {
    asked: Vec<Asked>,
    /// The `restated` version of the series its start was read at, and the read going on.
    start_of: u64,
    reading: Option<Pending<Option<i64>>>,
}

fn jobs_of<'a>(status: &'a Status, code: &'a str, year: i64) -> impl Iterator<Item = &'a Job> {
    status
        .jobs
        .iter()
        .filter(move |job| job.code == code && year_of(job.from) == year)
}

fn year_of(ms: i64) -> i64 {
    degenview_market_core::calendar::civil_from_days(ms.div_euclid(86_400_000)).0
}

/// What the sheet shows of `code` as the bridge stands. `years` is `None` until they are counted.
fn history_of(
    status: &Status,
    code: &str,
    years: Option<&[Year]>,
    asked: &[Asked],
    now_ms: i64,
) -> History {
    let ready = status.is_alive() && status.connected;
    let state = |year: &Year| {
        if ready && let Some(share) = metatrader_bridge::progress(status, code, year.year) {
            return YearState::Running(share);
        }
        if asked.iter().any(|asked| asked.code == code && asked.year == year.year) {
            return YearState::Running(0.0);
        }
        if year.missing.is_empty() {
            return YearState::Held;
        }
        let ended = |state| jobs_of(status, code, year.year).any(|job| job.state == state);
        // One that failed can be asked for again.
        if ended(JobState::Failed) || ended(JobState::Waiting) || ended(JobState::Working) {
            YearState::Missing
        } else if metatrader_bridge::has_none(status, code, year.year) {
            YearState::Unavailable
        } else if ended(JobState::Done) {
            // Not counted again yet, or with weeks the market was shut.
            YearState::Done
        } else {
            YearState::Missing
        }
    };
    let years = match years {
        Some(years) => years
            .iter()
            .rev()
            .map(|year| HistoryYear {
                year: year.year,
                counted: true,
                missing: year.missing.clone(),
                state: state(year),
            })
            .collect(),
        None => (FIRST_YEAR..=year_of(now_ms))
            .rev()
            .map(|year| HistoryYear {
                year,
                counted: false,
                missing: Vec::new(),
                state: YearState::Held,
            })
            .collect(),
    };
    History { years, ready }
}

/// The tab's replay: one clock for every chart, when it last stepped, whether it waits for bars
/// reloaded at a new timeframe, and the date sheet that picks its start.
pub(super) struct ReplayState {
    engine: ReplayEngine,
    last_step: Instant,
    /// The timeframe changed under a replay: its bars are being reloaded, and the replay moves
    /// onto them once they are in.
    rebase: bool,
    /// The chart whose bars the replay steps through.
    source: Option<ReplaySource>,
    /// Custom build: the moment the replay had reached when its bars last changed timeframe,
    /// with the bar it was put on then. A coarser timeframe shows only
    /// the bars over by that moment, so without it a trip to H4 or D1 and back would drop the
    /// replay to where the coarse bar began (often back to where the replay started). Any move
    /// of the replay lets it go.
    anchor: Option<Anchor>,
    /// Custom build: see [`FineBars`].
    fine: Option<FineBars>,
    date_sheet: ReplayDateSheetState,
    /// Custom build: see [`PendingStart`].
    pending: Option<PendingStart>,
    sheet_history: SheetHistory,
    /// Custom build: the sheet that downloads the history of many pairs.
    history_sheet: HistorySheetState,
    /// Custom build: older bars came in under the replay: those it steps through may have changed.
    rewritten: bool,
    /// Custom build: where the floating controls sit, read from the store once.
    pub(super) controls: Option<crate::model::drawings::favorites::BarPrefs>,
}

impl Default for ReplayState {
    fn default() -> Self {
        Self {
            engine: ReplayEngine::default(),
            last_step: Instant::now(),
            rebase: false,
            source: None,
            anchor: None,
            fine: None,
            date_sheet: ReplayDateSheetState::default(),
            pending: None,
            sheet_history: SheetHistory::default(),
            history_sheet: HistorySheetState::default(),
            rewritten: false,
            controls: None,
        }
    }
}

impl ReplayState {
    /// The date `chart_id` is loading older candles for, before its replay starts.
    pub(super) fn waiting_for(&self, chart_id: u64) -> Option<i64> {
        self.pending
            .as_ref()
            .filter(|pending| pending.chart_id == chart_id)
            .map(|pending| pending.ms)
    }

    /// The past of the series on `chart_id` was read again, other than it was.
    pub(super) fn note_rewritten(&mut self, chart_id: u64) {
        self.rewritten |= self.is_active() && self.steps_through(chart_id);
    }

    pub(super) fn status(&self) -> ReplayStatus {
        self.engine.status
    }

    /// A replay is running (playing, paused or finished): the charts show history up to its
    /// position.
    pub(super) fn is_active(&self) -> bool {
        self.engine.is_active()
    }

    /// The replay bar is up, running or not.
    pub(super) fn is_bar_visible(&self) -> bool {
        self.engine.is_bar_visible()
    }

    /// The user is picking the replay's start on a chart.
    pub(super) fn is_selecting_start(&self) -> bool {
        self.engine.status == ReplayStatus::SelectingStart
    }

    /// A replay runs or its start is being picked: what the charts show is history, so nothing
    /// may act on the live market from them.
    pub(super) fn is_engaged(&self) -> bool {
        self.is_active() || self.is_selecting_start()
    }

    /// The time the charts are cut at: the replay's position while it runs, else none.
    pub(super) fn cut_ms(&self) -> Option<i64> {
        if self.engine.is_active() {
            self.engine.current_ms()
        } else {
            None
        }
    }

    /// Starts the replay at the bar at or before `ms` of `timeline`.
    pub(super) fn start(
        &mut self,
        ms: i64,
        symbol: &str,
        timeline: Vec<i64>,
        source: Option<ReplaySource>,
    ) {
        self.source = source;
        self.anchor = None;
        self.fine = None;
        self.rewritten = false;
        self.engine.start(ms, symbol, timeline);
    }

    /// The moment the replay has reached: when the bar it is on is over, on the market whose
    /// bars it steps through. After a change of timeframe that has not moved it since, the
    /// moment it had reached before (see [`Self::anchor`]).
    pub(super) fn end_ms(&self) -> Option<i64> {
        let ms = self.cut_ms()?;
        if let Some(anchor) = self.anchor
            && anchor.at == ms
        {
            return Some(anchor.moment);
        }
        self.source
            .map(|source| source.grid.session_end_ms(source.timeframe, ms))
    }

    /// Custom build: the time the replay says it stands at: when the bar it is on opened, but on
    /// a coarser bar it was carried to, the time it said before. A month's bar opens weeks before
    /// the moment it is shown at.
    pub(super) fn shown_ms(&self) -> Option<i64> {
        let ms = self.cut_ms()?;
        Some(match self.anchor {
            Some(anchor) if anchor.at == ms => anchor.shown,
            _ => ms,
        })
    }

    /// Anchors the replay, just put on the bar of `source` that opens at `at`, to the `moment` it
    /// had reached and the time it `showed` before. A bar over right at the moment shows its own.
    fn anchor_at(&mut self, at: i64, moment: i64, showed: Option<i64>) {
        let over_then = self
            .source
            .is_some_and(|source| source.grid.session_end_ms(source.timeframe, at) == moment);
        let shown = if over_then { at } else { showed.map_or(at, |showed| showed.max(at)) };
        self.anchor = Some(Anchor { at, moment, shown });
    }

    /// Lets the anchor go once the replay has moved off the bar it was put on.
    pub(super) fn note_move(&mut self) {
        if self.anchor.map(|anchor| anchor.at) != self.engine.current_ms() {
            self.anchor = None;
        }
    }

    /// The newest open time `chart` may show. On the chart the replay steps through that is
    /// [`Self::cut_ms`]; on every other, the bars that are over by [`Self::end_ms`], by the
    /// boundaries the chart's market cuts them on: providers stamp the same day differently, so
    /// even a chart on the same timeframe is not cut by open time.
    pub(super) fn cut_for(&self, chart: &Chart, shared: Timeframe) -> Option<i64> {
        let ms = self.cut_ms()?;
        let grid = chart.grid();
        let cut_as = (chart.timeframe_in(shared), grid);
        match (self.source, self.end_ms()) {
            // The chart stepped through, on the bars it is stepped by.
            (Some(source), _)
                if source.chart_id == Some(chart.id)
                    && (source.timeframe, source.grid) == cut_as =>
            {
                Some(ms)
            }
            (Some(_), Some(end)) => Some(self.bar_at_moment(chart, cut_as.0, end)),
            _ => Some(ms),
        }
    }

    /// The open time of the bar of `timeframe` that `chart` shows last at `moment`: the one still
    /// forming then, when the bars the replay stood on can build it ([`Self::forming_bar_at`]),
    /// else the newest that is over.
    fn bar_at_moment(&self, chart: &Chart, timeframe: Timeframe, moment: i64) -> i64 {
        self.forming_bar_at(chart, timeframe, moment)
            .map_or_else(|| newest_over_by(moment, timeframe, chart.grid()), |bar| bar.open_time)
    }

    /// Custom build: the bar of `timeframe` on `chart` that holds the replay's moment and is not
    /// over by then, as far as it had traded: built from the finer bars the replay stood on, as
    /// TradingView's replay shows a coarser chart. `None` when the bar is over at the moment, or
    /// those bars are of another market, as coarse, or do not reach back to where it opens.
    pub(super) fn forming_bar(&self, chart: &Chart, timeframe: Timeframe) -> Option<Kline> {
        if !self.is_active() {
            return None;
        }
        self.forming_bar_at(chart, timeframe, self.end_ms()?)
    }

    fn forming_bar_at(&self, chart: &Chart, timeframe: Timeframe, moment: i64) -> Option<Kline> {
        let fine = self.fine.as_ref()?;
        if fine.symbol != chart.symbol
            || fine.upto_ms < moment
            || fine.timeframe.nominal_ms() >= timeframe.nominal_ms()
        {
            return None;
        }
        // The chart's own bar that holds the moment's last instant.
        let index = chart
            .candles
            .partition_point(|bar| bar.open_time < moment)
            .checked_sub(1)?;
        let own = &chart.candles[index];
        if chart.grid().session_end_ms(timeframe, own.open_time) <= moment {
            return None;
        }
        if fine.bars.first().is_none_or(|bar| bar.open_time > own.open_time) {
            return None;
        }
        let from = fine.bars.partition_point(|bar| bar.open_time < own.open_time);
        let to = fine.bars.partition_point(|bar| bar.open_time < moment);
        let parts = fine.bars.get(from..to).filter(|parts| !parts.is_empty())?;
        Some(Kline {
            open_time: own.open_time,
            close_time: own.close_time,
            open: parts[0].open,
            high: parts.iter().map(|bar| bar.high).fold(f64::MIN, f64::max),
            low: parts.iter().map(|bar| bar.low).fold(f64::MAX, f64::min),
            close: parts[parts.len() - 1].close,
            volume: parts.iter().map(|bar| bar.volume).sum(),
        })
    }

    /// Whether `chart_id` is the chart the replay steps through.
    pub(super) fn steps_through(&self, chart_id: u64) -> bool {
        self.source.and_then(|source| source.chart_id) == Some(chart_id)
    }

    /// Forgets which chart the replay came from: it is gone, or the tab's chart ids were given
    /// out afresh.
    pub(super) fn forget_source_chart(&mut self) {
        if let Some(source) = &mut self.source {
            source.chart_id = None;
        }
    }

    /// Ends picking a start on a chart: back to the replay that was paused, or to the bar.
    pub(super) fn cancel_selection(&mut self) {
        self.engine.cancel_selection();
    }

    /// The timeframe changed under the replay and the new bars are not in yet.
    pub(super) fn is_rebasing(&self) -> bool {
        self.rebase
    }

    /// The date sheet that picks the start is up.
    pub(super) fn is_choosing_date(&self) -> bool {
        self.date_sheet.is_open() || self.history_sheet.is_open()
    }

    /// A timeframe changed, on `reloaded` alone or (`None`) on every chart. A replay that has a
    /// session and steps through one of them waits for the new bars and then moves onto them
    /// (`tick_replay`); another chart's change leaves it alone.
    pub(super) fn rebase_on_new_bars(&mut self, reloaded: Option<u64>) {
        let steps_through = match (reloaded, self.source.and_then(|source| source.chart_id)) {
            (Some(reloaded), Some(source)) => reloaded == source,
            _ => true,
        };
        self.rebase |= steps_through && self.engine.session.is_some();
    }

    /// Custom build: what the floating controls show.
    pub(super) fn engine(&self) -> &ReplayEngine {
        &self.engine
    }

    /// Also the backtest's way to jump to a session (custom build).
    pub(super) fn engine_mut(&mut self) -> &mut ReplayEngine {
        &mut self.engine
    }
}

/// Custom build: the oldest time the user's series `code` holds.
fn series_start(code: &str) -> Option<i64> {
    let code = degenview_data_core::SymbolCode::parse(code).ok()?;
    let store = crate::service::custom::library().observations().ok()?;
    Some(store.coverage(&code).ok()??.first_event_ms)
}

impl ChartWorkspace {
    /// The timeframe of the bars the replay steps through; the tab's while none runs.
    pub fn replay_timeframe(&self) -> Timeframe {
        match self.replay.source {
            Some(source) if self.replay.engine.session.is_some() => source.timeframe,
            _ => self.timeframe(),
        }
    }

    fn replay_source(&self, chart_id: Option<u64>) -> Option<ReplaySource> {
        let chart = self
            .charts
            .iter()
            .find(|chart| Some(chart.id) == chart_id)?;
        Some(ReplaySource {
            chart_id: Some(chart.id),
            timeframe: chart.timeframe_in(self.shared_timeframe),
            grid: chart.grid(),
        })
    }

    /// Tells a chart's card where the replay stands: the newest bar it may show, and the moment
    /// compared markets are cut at.
    pub(super) fn apply_replay_cut(&mut self, index: usize) {
        let chart = &mut self.charts[index];
        let cut = self.replay.cut_for(chart, self.shared_timeframe);
        chart.chart.set_series_cutoff(cut);
        chart.chart.set_replay_end(self.replay.end_ms());
        let gap = chart.replay_gap(chart.timeframe_in(self.shared_timeframe), cut);
        chart.chart.set_replay_gap(gap);
    }

    pub(super) fn start_replay_on(
        &mut self,
        chart_id: Option<u64>,
        ms: i64,
        symbol: &str,
        timeline: Vec<i64>,
    ) {
        let source = self.replay_source(chart_id);
        self.replay.start(ms, symbol, timeline, source);
    }

    pub fn replay_view(&self) -> ReplayView {
        self.replay.engine.view(self.replay.rebase)
    }

    /// Runs a command of the replay clock for an agent, through the engine the replay bar drives.
    pub fn replay_command(&mut self, command: ReplayCommand) -> Result<ReplayView, ReplayError> {
        let view = self.run_replay_command(command);
        self.replay.note_move();
        // The tab may not be on screen, and a snapshot of it reads what its cards were told.
        for index in 0..self.charts.len() {
            self.apply_replay_cut(index);
        }
        view
    }

    fn run_replay_command(&mut self, command: ReplayCommand) -> Result<ReplayView, ReplayError> {
        if let ReplayCommand::Start { chart_id, at } = command {
            let mut previous_focus = None;
            if let Some(chart_id) = chart_id {
                if !self
                    .charts
                    .iter()
                    .any(|chart| chart.id == chart_id && chart.is_market())
                {
                    return Err(ReplayError::NoSuchChart);
                }
                previous_focus = Some(self.focused);
                self.focus_chart(chart_id);
            }
            let (symbol, timeline) = self.focused_chart_data();
            let Some(first) = timeline.first().copied() else {
                // A refused start leaves the user's chart where it was.
                if let Some(previous) = previous_focus {
                    self.focused = previous;
                }
                return Err(ReplayError::NoCandles);
            };
            let requested = match at {
                ReplayStart::First => first,
                ReplayStart::At(time) => time,
            };
            self.start_replay_on(self.resolved_focused_id(), requested, &symbol, timeline);
            self.replay.rebase = false;
            self.replay.last_step = Instant::now();
            return Ok(self.replay_view());
        }
        let clock = match command {
            ReplayCommand::Start { .. } => unreachable!("handled above"),
            ReplayCommand::Play => ClockCommand::Play,
            ReplayCommand::Pause => ClockCommand::Pause,
            ReplayCommand::StepForward(steps) => ClockCommand::StepForward(steps),
            ReplayCommand::StepBack(steps) => ClockCommand::StepBack(steps),
            ReplayCommand::Restart => ClockCommand::Restart,
            ReplayCommand::Seek(time) => ClockCommand::Seek(time),
            ReplayCommand::SetSpeed(speed) => ClockCommand::SetSpeed(speed),
            ReplayCommand::Stop => ClockCommand::Stop,
        };
        if !self.replay.engine.apply(clock) {
            return Err(ReplayError::NotRunning);
        }
        if clock == ClockCommand::Play {
            self.replay.last_step = Instant::now();
        }
        Ok(self.replay_view())
    }

    /// Timeline the replay bar builds from the focused chart's candle opens.
    pub(super) fn replay_timeline(&self) -> Vec<i64> {
        self.resolved_focused_id()
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
            .map(|chart| chart.candles.iter().map(|kline| kline.open_time).collect())
            .unwrap_or_default()
    }

    pub(super) fn toggle_replay(&mut self) {
        if self.replay.engine.is_bar_visible() {
            self.replay.engine.stop();
        } else {
            self.replay.engine.open();
        }
    }

    /// After a timeframe change: once the chart the replay steps through has its new bars, back
    /// to the moment the replay had reached, the replay moves onto them: to the last that was
    /// over by then (candles cut at the old timeframe's cursor would otherwise hide a chart
    /// whose bars begin later, and the old open time can be a moment already past or still to
    /// come on bars of another length). A source chart that is gone is replaced by the focused
    /// one.
    fn finish_replay_rebase(&mut self) {
        let source = self.replay.source;
        let chart = source
            .and_then(|source| source.chart_id)
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
            .or_else(|| self.focused_market_chart())
            .or_else(|| self.charts.iter().find(|chart| chart.is_market()));
        let Some(chart) = chart else {
            self.replay.rebase = false;
            return;
        };
        // Its new bars are not in yet (a refresh of bars already in does not hold it up).
        if chart.awaits_first_answer() {
            return;
        }
        let chart_id = chart.id;
        let timeframe = chart.timeframe_in(self.shared_timeframe);
        // When the bar the replay is on is over, as it was cut; or the moment it had reached
        // before an earlier change of timeframe it has not moved from since.
        let over = if source.is_some() {
            self.replay.end_ms()
        } else {
            None
        };
        let showed = self.replay.shown_ms();
        let target = over.map(|over| self.replay.bar_at_moment(chart, timeframe, over));
        // A reload brings the newest candles only: wait for the older ones to reach the moment,
        // or the replay would be carried forward to where they begin.
        if chart.replay_gap(timeframe, target) == Some(ReplayGap::Loading) {
            return;
        }
        let symbol = chart.symbol.clone();
        let timeline: Vec<i64> = chart.candles.iter().map(|kline| kline.open_time).collect();
        // Custom build: the same market on bars whose history begins after the moment (all
        // that could be paged in). Carrying the replay forward to where they begin would jump
        // months or years ahead and play every trade over them: it stays on the bars it had,
        // at the same moment, and the chart says it has nothing to show there.
        let same_chart = source.and_then(|source| source.chart_id) == Some(chart_id);
        let same_market = self
            .replay
            .engine
            .session
            .as_ref()
            .is_some_and(|session| session.symbol == symbol);
        if same_chart
            && same_market
            && let (Some(target), Some(first)) = (target, timeline.first().copied())
            && first > target
        {
            self.replay.rebase = false;
            if let (Some(over), Some(at)) = (over, self.replay.engine.current_ms()) {
                self.replay.anchor_at(at, over, showed);
            }
            self.say(
                format!(
                    "Lo storico {} non arriva a questa data: il replay resta dov'era. Torna a un \
                     timeframe più grande per continuare.",
                    timeframe.label()
                ),
                false,
            );
            return;
        }
        self.replay.rebase = false;
        self.replay.source = self.replay_source(Some(chart_id));
        if timeline.is_empty() {
            self.replay.engine.stop();
            self.say(
                tr!(
                    "Replay stopped: no {timeframe} history to replay.",
                    timeframe = timeframe.label()
                ),
                true,
            );
            return;
        }
        let covered = match target {
            Some(target) => self.replay.engine.rebase_at(timeline, target),
            None => self.replay.engine.rebase(timeline),
        };
        // The moment stays where it was, so the way back to finer bars finds the same bar.
        self.replay.anchor = None;
        if let (true, Some(over), Some(at)) = (covered, over, self.replay.engine.current_ms()) {
            self.replay.anchor_at(at, over, showed);
        }
        if let Some(session) = &mut self.replay.engine.session {
            session.symbol = symbol;
        }
        if !covered {
            self.say(
                tr!(
                    "{timeframe} history starts after the replay position, so the replay moved to its first bar.",
                    timeframe = timeframe.label()
                ),
                false,
            );
        }
        self.replay.last_step = Instant::now();
    }

    pub(super) fn tick_replay(&mut self) {
        self.replay.note_move();
        self.take_rewritten_bars();
        if self.replay.is_bar_visible() {
            // Custom build: read by the time the date sheet opens, which would else grow under
            // the hand.
            let _ = metatrader_bridge::status();
        }
        if self.replay.rebase {
            if self.replay.engine.session.is_none() {
                self.replay.rebase = false;
            } else {
                self.finish_replay_rebase();
            }
        }
        self.capture_fine_bars();
        if self.replay.rebase || self.replay.engine.status != ReplayStatus::Playing {
            return;
        }
        let delay = self
            .replay
            .engine
            .session
            .as_ref()
            .map_or(1_000, |session| session.speed.delay_ms());
        if self.replay.last_step.elapsed() >= Duration::from_millis(delay) {
            self.replay.last_step = Instant::now();
            self.replay.engine.step_forward();
        }
    }

    /// Custom build: a year downloaded under a replay puts finer bars where it steps through longer
    /// ones: once they are in up to where it stands, it moves onto them, at the same moment.
    fn take_rewritten_bars(&mut self) {
        if !self.replay.rewritten || self.replay.rebase {
            return;
        }
        let source = self.replay.source;
        let chart = source
            .and_then(|source| source.chart_id)
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id));
        let (Some(at), Some(source), Some(chart)) = (self.replay.cut_ms(), source, chart) else {
            self.replay.rewritten = false;
            return;
        };
        if chart.timeframe_in(self.shared_timeframe) != source.timeframe {
            self.replay.rewritten = false;
            return;
        }
        if chart.replay_gap(source.timeframe, Some(at)) == Some(ReplayGap::Loading) {
            return;
        }
        self.replay.rewritten = false;
        let timeline = &self.replay.engine.timeline;
        let stepped = &timeline[timeline.partition_point(|time| *time <= at)..];
        let held = &chart.candles[chart.candles.partition_point(|bar| bar.open_time <= at)..];
        // Bars that opened since are at the end, past what the replay has.
        if stepped.iter().zip(held).any(|(time, bar)| *time != bar.open_time) {
            self.replay.fine = None;
            self.replay.rebase = true;
        }
    }

    /// Custom build: keeps the bars the replay stands on, up to its moment ([`FineBars`]), each
    /// time the moment moves on them: a change to a coarser timeframe builds its forming bar from
    /// them. Not on coarser bars it was carried to (the anchor), nor while new bars load.
    fn capture_fine_bars(&mut self) {
        if self.replay.rebase || self.replay.anchor.is_some() || !self.replay.is_active() {
            return;
        }
        let (Some(moment), Some(source)) = (self.replay.end_ms(), self.replay.source) else {
            return;
        };
        let Some(chart) = self
            .charts
            .iter()
            .find(|chart| Some(chart.id) == source.chart_id)
        else {
            return;
        };
        // Older pages arriving under a replay that stands still reach further back.
        let loaded_from_ms = chart.candles.first().map(|bar| bar.open_time);
        if self
            .replay
            .fine
            .as_ref()
            .is_some_and(|fine| {
                fine.upto_ms == moment
                    && fine.timeframe == source.timeframe
                    && fine.loaded_from_ms == loaded_from_ms
            })
        {
            return;
        }
        if chart.awaits_first_answer() || chart.timeframe_in(self.shared_timeframe) != source.timeframe {
            return;
        }
        // With the bar before: it shows that nothing is missing where a period's first bar opens
        // after the period does (the new year's holiday).
        let start = fine_from(moment, source.grid);
        let from = chart
            .candles
            .partition_point(|bar| bar.open_time < start)
            .saturating_sub(1);
        let to = chart.candles.partition_point(|bar| bar.open_time < moment);
        let Some(bars) = chart.candles.get(from..to).filter(|bars| !bars.is_empty()) else {
            return;
        };
        self.replay.fine = Some(FineBars {
            symbol: chart.symbol.clone(),
            timeframe: source.timeframe,
            upto_ms: moment,
            loaded_from_ms,
            bars: bars.to_vec(),
        });
    }

    pub(super) fn focused_chart_data(&self) -> (String, Vec<i64>) {
        self.resolved_focused_id()
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
            .map(|chart| {
                (
                    chart.symbol.clone(),
                    chart.candles.iter().map(|kline| kline.open_time).collect(),
                )
            })
            .unwrap_or_default()
    }

    fn start_replay_first(&mut self) {
        let (symbol, timeline) = self.focused_chart_data();
        let missing = self.missing_history();
        let first = (timeline.iter().copied()).find(|bar| !date_sheet::is_within(&missing, *bar));
        if let Some(first) = first {
            self.start_replay_on(self.resolved_focused_id(), first, &symbol, timeline);
        }
    }

    fn start_replay_random(&mut self) {
        let (symbol, timeline) = self.focused_chart_data();
        if timeline.is_empty() {
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as usize)
            .unwrap_or(0);
        // Leave the final fifth available to play through, as the Swift replay picker does.
        let eligible = ((timeline.len() as f64) * 0.8).ceil().max(1.0) as usize;
        let missing = self.missing_history();
        let bars: Vec<i64> = timeline[..eligible]
            .iter()
            .copied()
            .filter(|bar| !date_sheet::is_within(&missing, *bar))
            .collect();
        if bars.is_empty() {
            self.say_download_first();
            return;
        }
        let picked = bars[nanos % bars.len()];
        self.start_replay_on(self.resolved_focused_id(), picked, &symbol, timeline);
    }

    /// The date sheet over the window, while it is open; a chosen date starts the replay there.
    pub(super) fn show_replay_date_sheet(&mut self, ctx: &egui::Context) {
        if !self.replay.date_sheet.is_open() {
            return;
        }
        let timeline = self.replay_timeline();
        let code = self.focused_own_series();
        let history = code.as_deref().and_then(|code| self.sheet_history(code));
        match date_sheet::show(ctx, &mut self.replay.date_sheet, &timeline, history.as_ref()) {
            Some(ReplayDateSheetResult::Start(ms)) => self.start_replay_at_date(ms),
            Some(ReplayDateSheetResult::Download(year)) => {
                if let Some(code) = code {
                    self.download_year(&code, year);
                }
            }
            Some(ReplayDateSheetResult::Cancel) | None => {}
        }
    }

    /// Custom build: the sheet that downloads the history of many pairs, while it is open.
    pub(super) fn show_history_sheet(&mut self, ctx: &egui::Context) {
        if !self.replay.history_sheet.is_open() {
            return;
        }
        let shown = self.offered_history();
        match history_sheet::show(ctx, &mut self.replay.history_sheet, &shown) {
            Some(history_sheet::Action::Start { codes, from_year }) => {
                history_plan::start(codes, from_year);
                // Always: one closed a moment ago still looks open.
                crate::service::metatrader::open_again();
            }
            Some(history_sheet::Action::Stop) => history_plan::stop(),
            Some(history_sheet::Action::Close) | None => {}
        }
    }

    /// Every pair MetaTrader sends or a watchlist holds, and the watchlists with any of them.
    fn offered_history(&self) -> history_sheet::Shown {
        let status = metatrader_bridge::status();
        let symbols = metatrader_bridge::symbols();
        let known: HashSet<&str> = symbols.iter().map(|symbol| symbol.code.as_str()).collect();
        let mut codes: Vec<String> = status.series.iter().map(|series| series.code.clone()).collect();
        let mut lists = Vec::new();
        for list in lock(&self.watchlist).lists() {
            let mut own = Vec::new();
            let mut others = 0;
            for item in list.instruments() {
                let code = SeriesRef::parse(&item.instrument.symbol)
                    .ok()
                    .filter(|_| item.instrument.source == DataSource::Custom)
                    .map(|series| series.code.to_string())
                    .filter(|code| status.sends(code) || known.contains(code.as_str()));
                match code {
                    Some(code) => own.push(code),
                    None => others += 1,
                }
            }
            if !own.is_empty() {
                codes.extend(own.iter().cloned());
                lists.push(history_sheet::List {
                    name: list.name.clone(),
                    codes: own,
                    others,
                });
            }
        }
        let mut seen = HashSet::new();
        codes.retain(|code| seen.insert(code.clone()));
        history_sheet::Shown {
            pairs: codes
                .into_iter()
                .map(|code| history_sheet::Offered {
                    name: degenview_market_core::market::custom::shown(&code),
                    code,
                })
                .collect(),
            lists,
            link: status.link(),
            this_year: year_of(crate::clock::now_ms()),
            plan: history_plan::view(),
        }
    }

    /// Custom build: the stretches of the focused chart's series that have no 5-minute bars, when
    /// MetaTrader sends it: a replay has every timeframe from M5 up or does not start. Empty until
    /// they are counted, and for every other market.
    fn missing_history(&self) -> Vec<(i64, i64)> {
        self.focused_own_series()
            .filter(|code| metatrader_bridge::status().sends(code))
            .and_then(|code| metatrader_bridge::years(&code, FIRST_YEAR))
            .map(|years| years.iter().flat_map(|year| year.missing.clone()).collect())
            .unwrap_or_default()
    }

    /// Custom build: whether a replay may start at `ms` on the focused chart; says why when not.
    pub(super) fn can_replay_from(&mut self, ms: i64) -> bool {
        let can = !date_sheet::is_within(&self.missing_history(), ms);
        if !can {
            self.say_download_first();
        }
        can
    }

    fn say_download_first(&mut self) {
        self.say(
            tr!("There are no 5-minute bars here yet. Download the year in Date & Time first."),
            false,
        );
    }

    /// Custom build: the code of the user's own series on the focused chart.
    fn focused_own_series(&self) -> Option<String> {
        let id = self.resolved_focused_id()?;
        let chart = self.charts.iter().find(|chart| chart.id == id)?;
        if chart.source != DataSource::Custom {
            return None;
        }
        let series = degenview_data_core::SeriesRef::parse(&chart.symbol).ok()?;
        Some(series.code.to_string())
    }

    /// Custom build: the years of `code` for the date sheet, when MetaTrader sends the series; and
    /// brings the sheet's start of it up to date with what was downloaded.
    fn sheet_history(&mut self, code: &str) -> Option<History> {
        let sheet = &mut self.replay.sheet_history;
        if let Some(reading) = &mut sheet.reading
            && let Some(start) = reading.poll_or(|| None)
        {
            sheet.reading = None;
            self.replay.date_sheet.set_earliest(start);
        }
        let version = crate::service::custom::changes::version(code).restated;
        if sheet.reading.is_none() && sheet.start_of != version {
            sheet.start_of = version;
            let code = code.to_owned();
            // A long read of the store would hold the frame up.
            sheet.reading = Some(work_queue::ASSETS.start(None, move || series_start(&code)));
        }
        let status = metatrader_bridge::status();
        if !status.sends(code) {
            return None;
        }
        sheet.asked.retain(|asked| {
            asked.at.elapsed() < ANSWER_WITHIN
                && jobs_of(&status, &asked.code, asked.year).eq(&asked.jobs)
        });
        let years = metatrader_bridge::years(code, FIRST_YEAR);
        Some(history_of(
            &status,
            code,
            years.as_deref().map(Vec::as_slice),
            &sheet.asked,
            crate::clock::now_ms(),
        ))
    }

    /// Custom build: asks MetaTrader for the 5-minute bars of `year` that are missing.
    fn download_year(&mut self, code: &str, year: i64) {
        let years = metatrader_bridge::years(code, FIRST_YEAR);
        let Some(wanted) = years.iter().flat_map(|years| years.iter()).find(|of| of.year == year)
        else {
            return;
        };
        match metatrader_bridge::download(code, wanted) {
            Ok(true) => {
                let status = metatrader_bridge::status();
                self.replay.sheet_history.asked.push(Asked {
                    code: code.to_owned(),
                    year,
                    at: Instant::now(),
                    jobs: jobs_of(&status, code, year).cloned().collect(),
                });
            }
            Ok(false) => {}
            Err(error) => self.say(
                tr!(
                    "MetaTrader 5 could not be asked for the data: {error}",
                    error = error
                ),
                true,
            ),
        }
    }

    /// Custom build: starts at `ms`, first loading the older candles of the user's own series
    /// when it lies before those the chart holds.
    fn start_replay_at_date(&mut self, ms: i64) {
        let shared = self.shared_timeframe;
        let older_needed = self
            .resolved_focused_id()
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
            .filter(|chart| {
                chart.source == DataSource::Custom
                    && (chart.candles.first().is_some_and(|oldest| ms < oldest.open_time)
                        // Just downloaded: the finer bars are on their way in.
                        || chart.is_behind_rewrite())
            })
            .map(|chart| PendingStart {
                chart_id: chart.id,
                ms,
                symbol: chart.symbol.clone(),
                timeframe: chart.timeframe_in(shared),
            });
        if older_needed.is_some() {
            self.replay.pending = older_needed;
            self.say("Carico lo storico fino alla data scelta\u{2026}", false);
            return;
        }
        let (symbol, timeline) = self.focused_chart_data();
        self.start_replay_on(self.resolved_focused_id(), ms, &symbol, timeline);
    }

    /// Custom build: starts the replay that waited for older candles, once they are in.
    pub(super) fn start_pending_replay(&mut self) {
        let Some(pending) = &self.replay.pending else {
            return;
        };
        let chart = self.charts.iter().find(|chart| {
            chart.id == pending.chart_id
                && chart.symbol == pending.symbol
                && chart.timeframe_in(self.shared_timeframe) == pending.timeframe
        });
        // Another market or timeframe, the replay closed or started some other way: given up.
        let (Some(chart), true, false) = (
            chart,
            self.replay.engine.is_bar_visible(),
            self.replay.engine.is_active(),
        ) else {
            self.replay.pending = None;
            return;
        };
        if chart.is_behind_rewrite() {
            return;
        }
        if !chart.older.is_exhausted()
            && chart.replay_wants_older(pending.timeframe, Some(pending.ms))
        {
            return;
        }
        let (chart_id, ms, symbol) = (chart.id, pending.ms, pending.symbol.clone());
        let timeline: Vec<i64> = chart.candles.iter().map(|kline| kline.open_time).collect();
        let short = timeline.first().is_none_or(|first| *first > ms);
        self.replay.pending = None;
        self.start_replay_on(Some(chart_id), ms, &symbol, timeline);
        if short {
            self.say(
                "Lo storico non arriva fino a quella data: il replay parte dalla prima candela.",
                false,
            );
        }
    }

    /// Custom build: the oldest time the focused chart's series holds, when it is the user's own.
    fn focused_series_start(&self) -> Option<i64> {
        series_start(&self.focused_own_series()?)
    }

    pub(super) fn show_replay_bar(&mut self, ui: &mut egui::Ui) {
        // Counted while the bar is up, so that it is known when a start is picked.
        self.missing_history();
        let available = [ReplayInterval::Automatic, ReplayInterval::ChartBar];
        let input = ReplayBarInput {
            engine: &self.replay.engine,
            clock_ms: self.replay.shown_ms(),
            is_preparing: self.replay.rebase,
            notice: None,
            resolved_interval: None,
            available_intervals: &available,
        };
        let actions = bar::show(ui, &input);
        self.apply_replay_actions(actions);
    }

    pub(super) fn apply_replay_actions(&mut self, actions: Vec<ReplayBarAction>) {
        let moved = !actions.is_empty();
        for action in actions {
            match action {
                ReplayBarAction::SelectOnChart => self.replay.engine.begin_selecting(),
                ReplayBarAction::CancelSelection => self.replay.engine.cancel_selection(),
                ReplayBarAction::ReturnToLive => self.replay.engine.stop(),
                ReplayBarAction::ChangeStart => self.replay.engine.begin_selecting(),
                ReplayBarAction::Restart => self.replay.engine.restart(),
                ReplayBarAction::StepBack => {
                    self.replay.engine.step_backward();
                }
                ReplayBarAction::StepForward => {
                    self.replay.engine.step_forward();
                }
                ReplayBarAction::TogglePlayback => {
                    if self.replay.engine.status == ReplayStatus::Playing {
                        self.replay.engine.pause();
                    } else {
                        self.replay.engine.play();
                    }
                }
                ReplayBarAction::Seek(fraction) => self.replay.engine.seek(fraction),
                ReplayBarAction::SetSpeed(speed) => self.replay.engine.set_speed(speed),
                ReplayBarAction::SetInterval(interval) => self.replay.engine.set_interval(interval),
                ReplayBarAction::FirstBar => self.start_replay_first(),
                ReplayBarAction::RandomBar => self.start_replay_random(),
                ReplayBarAction::ChooseDate => {
                    let timeline = self.replay_timeline();
                    // Noted before the read, so that what arrives during it is read again.
                    self.replay.sheet_history.reading = None;
                    self.replay.sheet_history.start_of = self
                        .focused_own_series()
                        .map_or(0, |code| crate::service::custom::changes::version(&code).restated);
                    let start = self.focused_series_start();
                    self.replay.date_sheet.open(&timeline, start);
                }
                ReplayBarAction::DownloadHistory => {
                    let code = self.focused_own_series();
                    self.replay.history_sheet.open(code.as_deref());
                }
                ReplayBarAction::DismissNotice => {}
            }
        }
        if moved {
            self.replay.note_move();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ReplaySpeed;
    use crate::workspace::test_support::{candle, empty_workspace};
    use degenview_market_core::InstrumentId;

    fn rig() -> (ChartWorkspace, u64) {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(9);
        let chart_id = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap()
            .candles = (0..10)
            .map(|n| candle(1_000 + n * 100, 100.0 + n as f64))
            .collect();
        (workspace, chart_id)
    }

    #[test]
    fn an_agent_starts_steps_seeks_and_stops_the_replay() {
        let (mut workspace, chart_id) = rig();
        assert_eq!(workspace.replay_view().status, ReplayStatus::Inactive);
        assert_eq!(
            workspace.replay_command(ReplayCommand::Play),
            Err(ReplayError::NotRunning)
        );

        let view = workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(chart_id),
                at: ReplayStart::At(1_250),
            })
            .unwrap();
        assert_eq!(view.status, ReplayStatus::Paused);
        assert_eq!(view.bar_index, Some(2), "the bar at or before the time");
        assert_eq!(view.current_ms, Some(1_200));
        assert_eq!(view.bars_total, 10);
        assert_eq!(view.symbol.as_deref(), Some("BTCUSDT"));

        let view = workspace
            .replay_command(ReplayCommand::StepForward(3))
            .unwrap();
        assert_eq!(view.bar_index, Some(5));
        let view = workspace
            .replay_command(ReplayCommand::StepBack(2))
            .unwrap();
        assert_eq!(view.bar_index, Some(3));
        // Stepping stops at the end rather than running past it.
        let view = workspace
            .replay_command(ReplayCommand::StepForward(500))
            .unwrap();
        assert_eq!(view.bar_index, Some(9));
        assert_eq!(view.status, ReplayStatus::Completed);

        let view = workspace
            .replay_command(ReplayCommand::Seek(1_410))
            .unwrap();
        assert_eq!(view.bar_index, Some(4));
        assert_eq!(view.status, ReplayStatus::Paused);
        let view = workspace.replay_command(ReplayCommand::Restart).unwrap();
        assert_eq!(
            view.bar_index,
            Some(2),
            "back to the chosen start, not the first bar"
        );

        let view = workspace
            .replay_command(ReplayCommand::SetSpeed(ReplaySpeed::Ten))
            .unwrap();
        assert_eq!(view.speed, Some(ReplaySpeed::Ten));
        let view = workspace.replay_command(ReplayCommand::Play).unwrap();
        assert_eq!(view.status, ReplayStatus::Playing);
        let view = workspace.replay_command(ReplayCommand::Pause).unwrap();
        assert_eq!(view.status, ReplayStatus::Paused);

        let view = workspace.replay_command(ReplayCommand::Stop).unwrap();
        assert_eq!(view.status, ReplayStatus::Inactive);
        assert_eq!(view.current_ms, None);
    }

    #[test]
    fn a_replay_needs_a_real_chart_with_candles_and_cuts_what_the_tools_read() {
        let (mut workspace, chart_id) = rig();
        assert_eq!(
            workspace.replay_command(ReplayCommand::Start {
                chart_id: Some(999),
                at: ReplayStart::First
            }),
            Err(ReplayError::NoSuchChart)
        );
        workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap()
            .candles
            .clear();
        assert_eq!(
            workspace.replay_command(ReplayCommand::Start {
                chart_id: None,
                at: ReplayStart::First
            }),
            Err(ReplayError::NoCandles)
        );
        assert_eq!(workspace.replay_view().status, ReplayStatus::Inactive);

        let (mut workspace, chart_id) = rig();
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: None,
                at: ReplayStart::At(1_300),
            })
            .unwrap();
        // The candle tools read what the replay shows: nothing after its position.
        let data = workspace.chart_data(chart_id).unwrap();
        assert_eq!(data.replay_ms, Some(1_300));
        assert_eq!(data.candles.last().map(|bar| bar.open_time), Some(1_300));
    }

    #[test]
    fn a_refused_start_leaves_the_focused_chart_alone() {
        let ctx = egui::Context::default();
        let (mut workspace, first) = rig();
        let second = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx)
            .chart_id;
        workspace.focus_chart(first);
        assert_eq!(workspace.focused, Some(first));
        // The second chart has no candles yet (it is still loading).
        assert_eq!(
            workspace.replay_command(ReplayCommand::Start {
                chart_id: Some(second),
                at: ReplayStart::First
            }),
            Err(ReplayError::NoCandles)
        );
        assert_eq!(workspace.focused, Some(first), "focus is not moved");
        assert_eq!(workspace.replay_view().status, ReplayStatus::Inactive);
        // A start that works does move it.
        workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == second)
            .unwrap()
            .candles = (0..5).map(|n| candle(1_000 + n * 100, 10.0)).collect();
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(second),
                at: ReplayStart::First,
            })
            .unwrap();
        assert_eq!(workspace.focused, Some(second));
    }

    /// A date before the candles held: the replay waits for the older ones, then starts there.
    #[test]
    fn a_date_before_the_loaded_candles_starts_once_they_are_in() {
        let (mut workspace, id) = rig();
        let chart = &mut workspace.charts[0];
        chart.source = DataSource::Custom;
        chart.symbol = "GBPUSD_PRO".to_owned();
        chart.candles = vec![candle(5_000_000, 1.0), candle(6_000_000, 1.0)];
        workspace.replay.engine.open();

        workspace.start_replay_at_date(2_000_000);
        assert_eq!(workspace.replay.waiting_for(id), Some(2_000_000));
        workspace.start_pending_replay();
        assert!(!workspace.replay.is_active(), "nothing older is in yet");

        let chart = &mut workspace.charts[0];
        chart.candles.splice(0..0, [candle(1_000_000, 1.0), candle(2_000_000, 1.0)]);
        chart.older.arrived(0);
        workspace.start_pending_replay();
        assert!(workspace.replay.is_active());
        assert_eq!(workspace.replay.cut_ms(), Some(2_000_000));
        assert_eq!(workspace.replay.waiting_for(id), None);
    }

    fn job(code: &str, year: i64, state: JobState, percent: u8) -> Job {
        let from = degenview_market_core::calendar::days_from_civil(year, 1, 1) * 86_400_000;
        Job {
            code: code.to_owned(),
            from,
            to: from + 30 * 86_400_000,
            state,
            percent,
        }
    }

    #[test]
    fn a_year_offers_its_download_until_the_bridge_has_answered() {
        let years: Vec<Year> = (2019..=2025)
            .map(|year| Year {
                year,
                detail: metatrader_bridge::Detail::Hours,
                missing: if year == 2025 { vec![] } else { vec![(1, 2)] },
            })
            .collect();
        let mut status = Status {
            at: crate::clock::now_ms(),
            connected: true,
            series: vec![],
            refused: vec![],
            jobs: vec![
                job("GOLD_PRO", 2024, JobState::Working, 40),
                job("GOLD_PRO", 2023, JobState::Done, 100),
                job("GOLD_PRO", 2022, JobState::None, 0),
                job("GOLD_PRO", 2021, JobState::Failed, 0),
                job("EURUSD_PRO", 2020, JobState::Working, 40),
            ],
        };
        let asked = [Asked {
            code: "GOLD_PRO".to_owned(),
            year: 2019,
            at: Instant::now(),
            jobs: vec![],
        }];
        let states = |status: &Status| -> Vec<(i64, YearState)> {
            history_of(status, "GOLD_PRO", Some(&years), &asked, status.at)
                .years
                .iter()
                .map(|year| (year.year, year.state))
                .collect()
        };
        assert_eq!(
            states(&status),
            [
                (2025, YearState::Held),
                (2024, YearState::Running(0.4)),
                (2023, YearState::Done),
                (2022, YearState::Unavailable),
                (2021, YearState::Missing),
                (2020, YearState::Missing),
                (2019, YearState::Running(0.0)),
            ]
        );
        // MetaTrader was closed half way: nothing runs any more, and nothing can be asked.
        status.at -= 120_000;
        assert_eq!(states(&status)[1], (2024, YearState::Missing));
        assert!(!history_of(&status, "GOLD_PRO", Some(&years), &[], status.at).ready);

        // Not counted yet: the years are there, with nothing said of them.
        let now = 1_796_054_400_000; // 2026
        let counting = history_of(&status, "GOLD_PRO", None, &[], now);
        assert_eq!((counting.years[0].year, counting.years.len()), (2026, 12));
        assert!(counting.years.iter().all(|year| !year.counted));
    }

    /// 5-minute bars downloaded where a chart held hourly ones: a date there starts on the new
    /// ones, and a replay already going there moves onto them where it stands.
    #[test]
    fn a_replay_uses_the_bars_just_downloaded() {
        const STEP: i64 = 300_000;
        let (mut workspace, id) = rig();
        workspace.shared_timeframe = Timeframe::MINUTE_5;
        let chart = &mut workspace.charts[0];
        chart.source = DataSource::Custom;
        chart.symbol = "REPLAY_FINER".to_owned();
        let hours: Vec<Kline> = (0..400).map(|n| candle(n * 12 * STEP, 1.0)).collect();
        chart.candles = hours.clone();
        workspace.replay.engine.open();
        let at = 300 * 12 * STEP;
        workspace.start_replay_at_date(at);
        assert!(workspace.replay.is_active(), "nothing was rewritten: it starts at once");
        assert_eq!(workspace.replay.engine.timeline.len(), 400);

        // The download rewrites the past.
        let code = degenview_data_core::SymbolCode::parse("REPLAY_FINER").unwrap();
        crate::service::custom::changes::note_for_test(&code, true);
        workspace.replay.engine.stop();
        workspace.replay.engine.open();
        workspace.start_replay_at_date(at);
        workspace.start_pending_replay();
        assert!(!workspace.replay.is_active(), "it waits for the new bars");
        assert_eq!(workspace.replay.waiting_for(id), Some(at));

        // Started on the old ones all the same, it moves onto the new when they come.
        workspace.replay.pending = None;
        workspace.start_replay_on(
            Some(id),
            at,
            "REPLAY_FINER",
            hours.iter().map(|bar| bar.open_time).collect(),
        );
        workspace.charts[0].candles = (0..4_800).map(|n| candle(n * STEP, 1.0)).collect();
        workspace.charts[0].loading = false;
        workspace.charts[0].note_arrival(Timeframe::MINUTE_5, 0);
        workspace.replay.note_rewritten(id);
        workspace.tick_replay();
        assert!(!workspace.replay.is_rebasing());
        assert_eq!(workspace.replay.cut_ms(), Some(at));
        workspace.replay.engine.step_forward();
        assert_eq!(workspace.replay.cut_ms(), Some(at + STEP));
    }
}
