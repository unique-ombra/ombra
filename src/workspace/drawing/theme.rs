//! What picking a chart template does to drawings: see [`crate::model::drawings::theme`].

use super::shared::UNSAVED;
use crate::model::ChartAppearance;
use crate::model::chart::template::{ApplyScope, TemplateEntry, TemplateId};
use crate::model::drawings::theme::Place;
use crate::store::chart::template::ChartTemplateStore;
use crate::workspace::ChartWorkspace;
use degenview_market_core::lock::lock;

impl ChartWorkspace {
    /// The chart template `id`, named `name`, was given to `charts`: new drawings start from its
    /// styles, and the drawings on those charts are repainted, one undo step per chart.
    pub(in crate::workspace) fn apply_drawing_theme(
        &mut self,
        charts: &[u64],
        id: TemplateId,
        name: &str,
    ) {
        // The drawings have to be as they are now before they are repainted.
        self.follow_shared_drawings();
        let applied = lock(&self.store).apply_drawing_theme(id, name);
        let theme = match applied {
            Ok(theme) => theme,
            Err(error) => {
                self.say(error.to_string(), true);
                return;
            }
        };
        let layout = self.layout.active_view_id().unwrap_or(UNSAVED);
        for &chart_id in charts {
            let Some(chart) = self
                .charts
                .iter()
                .find(|chart| chart.id == chart_id && chart.is_market())
            else {
                continue;
            };
            let market = chart.drawing_market();
            let place = Place {
                layout,
                chart: chart_id,
                market: &market,
            };
            let commands =
                lock(&self.store).repaint_drawings(&chart.drawings, place, name, theme.as_ref());
            match commands {
                // `Replace`, not `Style`: a repaint is not the user choosing a tool's default.
                Ok(commands) => self.apply_drawing_commands(chart_id, commands),
                Err(error) => self.say(error.to_string(), true),
            }
        }
    }

    /// One chart's `look` was given to every chart: repaints all their drawings with the theme of
    /// the template that look is, or else of the one picked last.
    pub(in crate::workspace) fn theme_drawings_for_look(
        &mut self,
        look: &ChartAppearance,
        scope: ApplyScope,
    ) {
        let entries = ChartTemplateStore::new(self.store.clone()).book().entries();
        let active = lock(&self.store).active_drawing_theme();
        let is_active =
            |entry: &&TemplateEntry| active.as_deref() == Some(entry.name.as_str());
        let worn = |entry: &&TemplateEntry| {
            !entry.built_in && scope.merge(look, &entry.appearance) == *look
        };
        let Some(entry) = entries
            .iter()
            .find(|entry| worn(entry) && is_active(entry))
            .or_else(|| entries.iter().find(worn))
            .or_else(|| entries.iter().find(is_active))
        else {
            return;
        };
        let charts: Vec<u64> = self.charts.iter().map(|chart| chart.id).collect();
        self.apply_drawing_theme(&charts, entry.id, &entry.name);
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{DrawingCommand, Tool};
    use crate::workspace::test_support::empty_workspace;
    use degenview_market_core::lock::lock;
    use degenview_market_core::{DataSource, InstrumentId};
    use eframe::egui;

    #[test]
    fn a_picked_template_repaints_the_charts_drawings_as_one_undo_step() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        let chart_id = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let drawing = crate::workspace::test_support::rectangle(1, 0);
        workspace.apply_drawing_commands(chart_id, vec![DrawingCommand::Add(drawing)]);
        let before = *workspace.charts[0].drawings[0].style().expect("style");
        let mut painted = Tool::Rectangle.default_style();
        painted.stroke.color = [1, 2, 3, 255];
        let themes = serde_json::json!({ "1000": { "Rectangle": painted } });
        lock(&workspace.store)
            .set_setting("drawing.themes", &themes)
            .expect("themes");

        workspace.apply_drawing_theme(&[chart_id], 1000, "Mare");
        let style = *workspace.charts[0].drawings[0].style().expect("style");
        assert_eq!(style.stroke.color, [1, 2, 3, 255]);

        workspace.undo(&ctx);
        assert_eq!(workspace.charts[0].drawings[0].style(), Some(&before));
    }
}
