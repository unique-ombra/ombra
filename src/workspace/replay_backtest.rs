//! Custom build: what joins the backtest ([`crate::backtest`]) to the workspace: it hands it the
//! position drawings and bars of the charts each frame while a replay runs, draws the balance bar and the
//! dashboard under the charts, the checklist sheet of a trade that closed (pausing the replay and
//! saving a picture of the chart) and the "keep this backtest?" dialog, and carries out its jumps
//! to a session on the replay clock.

use super::ChartWorkspace;
use crate::backtest::session::{self, Session};
use crate::backtest::trade::{Levels, pip_size};
use crate::backtest::journal::Journal;
use crate::backtest::ui::controls::{self, ControlsAction, ControlsInput};
use crate::backtest::ui::{balance, checklist, close, dashboard, milestone, prop, review, start};
use crate::backtest::{Observed, Request};
use crate::model::{ClockCommand, Geometry};
use crate::service::notify::Notify;
use crate::ui;
use eframe::egui;

impl ChartWorkspace {
    /// Follows the replay and plays the positions drawn during it.
    pub(super) fn tick_backtest(&mut self, ctx: &egui::Context) {
        let view = self.replay_view();
        let run = if self.replay.is_active() {
            view.symbol.as_deref().zip(view.start_ms)
        } else {
            None
        };
        self.backtest.follow(run);
        let said = self.backtest.meet(|| {
            let ctx = ctx.clone();
            Notify::new(move || ctx.request_repaint())
        });
        if let Some(said) = said {
            self.say(said, false);
        }
        if self.backtest.choosing.is_some() {
            self.replay.engine_mut().apply(ClockCommand::Pause);
        }
        if run.is_none() {
            self.mark_trades();
            return;
        }
        // The moment the replay has reached: kept across a change of timeframe, so neither a
        // trip to coarser bars nor the reload of new ones sets the trades back.
        let Some(moment) = self
            .replay
            .end_ms()
            .or_else(|| self.replay.cut_ms().map(|ms| ms + 1))
        else {
            return;
        };
        let reloading = self.replay.is_rebasing();
        let mut observed = Vec::new();
        let mut present = Vec::new();
        for chart in &self.charts {
            if !chart.is_market() {
                continue;
            }
            let Some(cut) = self.replay.cut_for(chart, self.shared_timeframe) else {
                continue;
            };
            let timeframe = chart.timeframe_in(self.shared_timeframe);
            // A refresh of the bars held leaves them right: only a first load for a new
            // market or timeframe holds the trades back.
            let settled = !reloading && !chart.awaits_first_answer();
            if settled {
                present.push((chart.id, chart.symbol.clone()));
            }
            // Bars the chart hides although they began before the moment: a coarser
            // timeframe's bar that is not over yet.
            let next = chart.candles.partition_point(|bar| bar.open_time <= cut);
            let lagging = chart
                .candles
                .get(next)
                .is_some_and(|bar| bar.open_time < moment);
            // A coarser bar still forming at the moment: the chart's own bar holds what came
            // after it, so the trades wait for the bars the replay stands on.
            let forming = chart.grid().session_end_ms(timeframe, cut) > moment;
            let frozen = !settled
                || lagging
                || forming
                || chart.replay_gap(timeframe, Some(cut)).is_some();
            let format = chart.chart.price_format();
            for drawing in chart.drawings.iter() {
                let Some(Geometry::Position {
                    side,
                    entry,
                    target,
                    stop,
                }) = drawing.geometry()
                else {
                    continue;
                };
                observed.push(Observed {
                    chart_id: chart.id,
                    drawing_id: drawing.id(),
                    symbol: chart.symbol.clone(),
                    timeframe: timeframe.label(),
                    bar_ms: timeframe.nominal_ms(),
                    side: *side,
                    levels: Levels {
                        entry: entry.price,
                        stop: stop.price,
                        target: target.price,
                    },
                    cut_ms: cut,
                    pip: pip_size(format.tick_size(entry.price)),
                    frozen,
                });
            }
        }
        let charts = &self.charts;
        let backtest = &mut self.backtest;
        backtest.observe(observed, moment, &present, |id| {
            charts
                .iter()
                .find(|chart| chart.id == id)
                .map(|chart| chart.candles.as_slice())
        });
        // Before the pictures of the trades that closed, which show it.
        self.mark_trades();
        if self.backtest.take_pause() {
            self.replay.engine_mut().apply(ClockCommand::Pause);
        }
        let closed = self.backtest.take_just_closed();
        if closed.is_empty() {
            return;
        }
        // A trade closed: the replay stops for its checklist, and its chart is saved as it is now.
        self.replay.engine_mut().apply(ClockCommand::Pause);
        for (chart_id, uid) in closed {
            let Some(dir) = Journal::screenshot_dir() else {
                continue;
            };
            let name = format!("{uid}.png");
            if self.save_chart_png(ctx, chart_id, dir.join(&name)).is_ok() {
                self.backtest.set_screenshot(uid, &name);
            }
        }
    }

    /// Writes how each trade stands on its position, on every chart that shows it.
    fn mark_trades(&mut self) {
        for chart in &mut self.charts {
            let marks = self.backtest.marks_on(chart.id, &chart.symbol);
            chart.chart.set_trade_marks(marks);
        }
    }

    /// The account's balance under the charts, while the replay bar is up.
    pub(super) fn show_backtest_balance(&mut self, ui: &mut egui::Ui) {
        if !self.replay.is_bar_visible() {
            return;
        }
        let backtest = &mut self.backtest;
        let requests = egui::Panel::bottom(egui::Id::unique(("backtest_balance", self.id)))
            .exact_size(balance::HEIGHT)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(ui::theme::chrome())
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ui, |ui| balance::show(ui, backtest))
            .inner;
        // What a button asked for is played on the next frame's bars: that frame comes at
        // once, not with the next mouse move or the quarter-second tick.
        if !requests.is_empty() {
            ui.ctx().request_repaint();
        }
        for request in requests {
            match request {
                Request::Close(uid) => self.backtest.close(uid),
                Request::Partial(uid, share) => self.backtest.partial(uid, share),
            }
        }
    }

    /// The dashboard, rising from under the charts while it is open.
    pub(super) fn show_backtest_dashboard(&mut self, ui: &mut egui::Ui) {
        let mut open = self.backtest.dashboard.open;
        let tallest = (ui.available_height() * 0.8).max(dashboard::MIN_HEIGHT + 1.0);
        let backtest = &mut self.backtest;
        egui::Panel::bottom(egui::Id::unique(("backtest_dashboard", self.id)))
            .resizable(true)
            .drag_to_open(false)
            .default_size(dashboard::DEFAULT_HEIGHT)
            .min_size(dashboard::MIN_HEIGHT)
            .max_size(tallest)
            .frame(
                egui::Frame::new()
                    .fill(ui::theme::chrome())
                    .inner_margin(egui::Margin::ZERO),
            )
            .show_collapsible(ui, &mut open, |ui| dashboard::show(ui, backtest));
        // Closed by its own button, or dragged shut.
        self.backtest.dashboard.open &= open;
        if let Some((symbol, entry_ms)) = self.backtest.dashboard.go_to.take() {
            self.go_to_trade(&symbol, entry_ms);
        }
    }

    /// What floats over the window: the choice of the account, a challenge's rules and milestones,
    /// the checklist of a trade that closed, the checklist's editor
    /// and the dialog of a backtest that ended.
    pub(super) fn show_backtest_overlays(&mut self, ctx: &egui::Context) {
        start::show(ctx, &mut self.backtest);
        prop::show(ctx, &mut self.backtest);
        close::show(ctx, &mut self.backtest);
        checklist::editor(ctx, &mut self.backtest);
        review::show(ctx, &mut self.backtest);
        milestone::show(ctx, &mut self.backtest);
    }

    /// Custom build: the replay's floating controls over the charts while a replay runs. They
    /// sit in `area` (the charts) until moved, and may be moved anywhere in `window`.
    pub(super) fn show_replay_controls(
        &mut self,
        ctx: &egui::Context,
        area: egui::Rect,
        window: egui::Rect,
    ) {
        if !self.replay.is_active() {
            return;
        }
        let prefs = *self
            .replay
            .controls
            .get_or_insert_with(|| degenview_market_core::lock::lock(&self.store).replay_controls_bar());
        let available = [
            crate::model::ReplayInterval::Automatic,
            crate::model::ReplayInterval::ChartBar,
        ];
        let input = ControlsInput {
            id: egui::Id::unique(("replay-controls", self.id)),
            bar: ui::replay::bar::ReplayBarInput {
                engine: self.replay.engine(),
                clock_ms: self.replay.shown_ms(),
                is_preparing: self.replay.is_rebasing(),
                notice: None,
                resolved_interval: None,
                available_intervals: &available,
            },
            prefs,
            area,
            window,
        };
        let actions = controls::show(ctx, &input);
        if !actions.is_empty() {
            ctx.request_repaint();
        }
        for action in actions {
            match action {
                ControlsAction::Replay(action) => self.apply_replay_actions(vec![action]),
                ControlsAction::Skip(session) => self.skip_to_session(session),
                ControlsAction::Moved(moved) => self.save_replay_controls(moved),
                ControlsAction::Reset => self.save_replay_controls(Default::default()),
            }
        }
    }

    fn save_replay_controls(&mut self, prefs: crate::model::drawings::favorites::BarPrefs) {
        self.replay.controls = Some(prefs);
        // A preference: when the store cannot take it, the box is simply not remembered.
        let _ = degenview_market_core::lock::lock(&self.store).set_replay_controls_bar(prefs);
    }

    /// Custom build: a trade clicked in the dashboard: the focused chart, or else the first one
    /// showing its symbol, scrolls to its entry. A replay is not moved: on a replay chart only the
    /// bars already played can be scrolled to.
    fn go_to_trade(&mut self, symbol: &str, entry_ms: i64) {
        let focused = self.resolved_focused_id();
        let chart = self
            .charts
            .iter()
            .filter(|chart| chart.symbol == symbol)
            .min_by_key(|chart| Some(chart.id) != focused)
            .map(|chart| chart.id);
        match chart {
            Some(chart_id) => self.scroll_chart_to(chart_id, entry_ms),
            None => self.say(format!("Apri un grafico di {} per vedere questo trade.", degenview_market_core::market::custom::shown(symbol)), false),
        }
    }

    /// Moves the replay to the bar before `target` next opens.
    fn skip_to_session(&mut self, target: Session) {
        // The bars of a new timeframe are not in yet: the old ones would be jumped through.
        if self.replay.is_rebasing() {
            return;
        }
        let engine = self.replay.engine_mut();
        let found = engine.session.as_ref().and_then(|replay| {
            session::bar_before_next_open(&engine.timeline, replay.bar_index, target)
                .map(|index| engine.timeline[index])
        });
        match found {
            Some(ms) => {
                engine.apply(ClockCommand::Seek(ms));
                self.replay.note_move();
                for index in 0..self.charts.len() {
                    self.apply_replay_cut(index);
                }
            }
            None => self.say(
                format!(
                    "Nessuna apertura di {} più avanti nelle candele caricate.",
                    target.label()
                ),
                false,
            ),
        }
    }
}
