//! Custom build: while a replay runs the drawings made before it are out of sight, so they do not
//! give away what comes next. Nothing is deleted or changed: which ones they are is only kept here,
//! and is forgotten when the replay ends (or the app does), so they are all back.

use crate::model::Drawing;
use crate::workspace::ChartWorkspace;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Default)]
pub(in crate::workspace) struct Veil {
    /// The backtest run it is for; a new start is a new run, and hides what the last one left.
    run: Option<u64>,
    /// The charts looked at since, each with the market it showed.
    seen: HashSet<(u64, String)>,
    hidden: Arc<HashSet<u64>>,
    /// Drawn since, on any chart: a chart that shows one later does not take it for an old one.
    drawn: HashSet<u64>,
    /// The positions a trade of the backtest is drawn in place of ([`Self::stand_in`]).
    stood_in: HashSet<u64>,
}

impl Veil {
    pub(in crate::workspace) fn hides(&self, drawing: &Drawing) -> bool {
        self.hidden.contains(&drawing.id()) || self.stood_in.contains(&drawing.id())
    }

    pub(in crate::workspace) fn hidden(&self) -> Arc<HashSet<u64>> {
        if self.stood_in.is_empty() {
            return Arc::clone(&self.hidden);
        }
        Arc::new(self.hidden.union(&self.stood_in).copied().collect())
    }

    pub(in crate::workspace) fn stand_in(&mut self, positions: HashSet<u64>) {
        self.stood_in = positions;
    }
}

impl ChartWorkspace {
    /// Follows the replay, once a frame before the charts are drawn: what a chart holds when it is
    /// first looked at was there before.
    pub(in crate::workspace) fn follow_replay_veil(&mut self) {
        let run = self.backtest.run_id();
        if self.veil.run != run {
            let stood_in = std::mem::take(&mut self.veil.stood_in);
            self.veil = Veil { run, stood_in, ..Veil::default() };
            // A selected drawing that goes out of sight must not take the Delete key.
            self.tools.clear_selection();
        }
        if run.is_none() {
            return;
        }
        for chart in &self.charts {
            let first = self.veil.seen.insert((chart.id, format!("{:?}:{}", chart.source, chart.symbol)));
            for id in chart.drawings.iter().map(Drawing::id) {
                if self.veil.hidden.contains(&id) || self.veil.drawn.contains(&id) {
                    continue;
                }
                if first {
                    Arc::make_mut(&mut self.veil.hidden).insert(id);
                } else {
                    self.veil.drawn.insert(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{DrawingCommand, ReplayCommand, ReplayStart};
    use crate::workspace::ChartWorkspace;
    use crate::workspace::test_support::{
        candle, chart_with_drawings, drawing_ids, empty_workspace, rectangle,
    };
    use eframe::egui;

    fn start(workspace: &mut ChartWorkspace, at: i64) {
        workspace
            .replay_command(ReplayCommand::Start { chart_id: None, at: ReplayStart::At(at) })
            .expect("a replay");
        frame(workspace);
    }

    fn frame(workspace: &mut ChartWorkspace) {
        workspace.tick_backtest(&egui::Context::default());
        workspace.follow_replay_veil();
    }

    fn shown(workspace: &ChartWorkspace, chart: u64) -> Vec<u64> {
        let chart = workspace.charts.iter().find(|c| c.id == chart).unwrap();
        chart.drawings.iter().filter(|d| !workspace.veil.hides(d)).map(|d| d.id()).collect()
    }

    #[test]
    fn a_replay_hides_what_was_drawn_before_it_and_its_end_shows_all_again() {
        let mut workspace = empty_workspace(1);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        workspace.charts[0].candles = (0..10).map(|n| candle(n * 100, 100.0)).collect();
        frame(&mut workspace);
        assert_eq!(shown(&workspace, chart), [1, 2]);

        workspace.select_drawings(chart, vec![1]);
        start(&mut workspace, 300);
        assert!(shown(&workspace, chart).is_empty());
        assert!(workspace.tools.selection().is_none(), "nothing for Delete to take");
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(9, 0))]);
        frame(&mut workspace);
        assert_eq!(shown(&workspace, chart), [9], "drawn in the replay");

        // Removing them all takes the ones in sight only.
        workspace.tools.ask_to_remove_all(chart);
        workspace.remove_all_drawings(chart);
        assert_eq!(drawing_ids(&workspace, chart), [1, 2]);
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(10, 0))]);

        workspace.replay_command(ReplayCommand::Stop).expect("stopped");
        frame(&mut workspace);
        assert_eq!(shown(&workspace, chart), [1, 2, 10]);
        // Another replay starts clean: what the last one left was drawn before this one.
        start(&mut workspace, 500);
        assert!(shown(&workspace, chart).is_empty());
    }
}
