//! Custom build: gives every chart that is there already the app's own look ([`app_look`]), once.
//! Without this only new charts have it. The look the first chart had is saved as a template, so
//! that whoever misses it can take it back. New long and short positions get the app's colours too,
//! which are the same for both, and the long is saved as a template.

use super::default_look;
use crate::clock::now_ms;
use crate::model::ChartAppearance;
use crate::model::chart::template::{ApplyScope, ChartAppearanceTemplate, app_look, new_user_id};
use crate::model::drawings::template::DrawingTemplate;
use crate::model::{DrawingStyle, Tool};
use crate::store::Store;
use serde_json::Value;
use std::collections::HashMap;

/// Set once it was done: a look chosen later stays.
const DONE: &str = "chart.lookForEveryone";
const BEFORE: &str = "Prima dell'aggiornamento";
const LONG: &str = "PERSONAL LONG";
const DRAWING_DEFAULTS: &str = "drawing.defaults";

impl Store {
    pub fn give_every_chart_the_app_look(&self) -> rusqlite::Result<()> {
        if self.setting_strict::<u32>(DONE)?.is_some() {
            return Ok(());
        }
        self.in_transaction(|| -> rusqlite::Result<()> {
            let mut before = None;
            for table in ["tab", "saved_view"] {
                let rows: Vec<(String, String)> = self
                    .connection
                    .prepare(&format!(
                        "SELECT CAST(id AS TEXT), payload FROM {table} ORDER BY position"
                    ))?
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                for (id, payload) in rows {
                    let Ok(mut value) = serde_json::from_str::<Value>(&payload) else {
                        continue;
                    };
                    if repaint(&mut value, &mut before) {
                        self.connection.execute(
                            &format!("UPDATE {table} SET payload = ?1 WHERE CAST(id AS TEXT) = ?2"),
                            (value.to_string(), id),
                        )?;
                    }
                }
            }
            // One this version cannot read is no reason to leave the charts as they were.
            if let Some(appearance) = before
                && let Ok(mut saved) = self.chart_templates_strict()
                && !saved.iter().any(|template| template.name == BEFORE)
            {
                let now = now_ms();
                saved.push(ChartAppearanceTemplate {
                    id: new_user_id(),
                    name: BEFORE.to_owned(),
                    description: None,
                    appearance,
                    created_at: now,
                    updated_at: now,
                });
                self.replace_chart_templates(&saved)?;
            }
            if self.default_chart_template().look != Some(app_look()) {
                self.remove_setting(default_look::KEY)?;
            }
            self.give_positions_the_app_colours()?;
            self.set_setting(DONE, &1)
        })
    }

    fn give_positions_the_app_colours(&self) -> rusqlite::Result<()> {
        // What this version cannot read is left alone.
        if let Ok(Some(mut defaults)) =
            self.setting_strict::<HashMap<Tool, DrawingStyle>>(DRAWING_DEFAULTS)
        {
            for tool in [Tool::LongPosition, Tool::ShortPosition] {
                if let Some(style) = defaults.get_mut(&tool) {
                    let app = tool.default_style();
                    // The account and the risk stay the person's.
                    style.stroke = app.stroke;
                    style.position.profit = app.position.profit;
                    style.position.stop = app.position.stop;
                    style.position.success = app.position.success;
                    style.position.failure = app.position.failure;
                    style.position.label = app.position.label;
                }
            }
            self.set_setting(DRAWING_DEFAULTS, &defaults)?;
        }
        if let Ok(mut saved) = self.drawing_templates_strict()
            && !saved.iter().any(|template| template.name == LONG)
        {
            let now = now_ms();
            saved.push(DrawingTemplate {
                id: new_user_id(),
                name: LONG.to_owned(),
                tool: Tool::LongPosition,
                style: Tool::LongPosition.default_style(),
                text: String::new(),
                created_at: now,
                updated_at: now,
            });
            self.replace_drawing_templates(&saved)?;
        }
        Ok(())
    }
}

/// Whether any chart of `value`, a tab or a layout, looked otherwise. The first such look is noted.
fn repaint(value: &mut Value, before: &mut Option<ChartAppearance>) -> bool {
    let Some(charts) = value.get_mut("charts").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for chart in charts.iter_mut().filter_map(Value::as_object_mut) {
        let held: ChartAppearance = chart
            .get("appearance")
            .and_then(|held| serde_json::from_value(held.clone()).ok())
            .unwrap_or_default();
        let look = ApplyScope::AppearanceAndCanvas.merge(&held, &app_look());
        if look == held {
            continue;
        }
        if let Ok(look) = serde_json::to_value(look) {
            chart.insert("appearance".to_owned(), look);
            before.get_or_insert(held);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chart_gets_the_look_once_and_the_old_one_is_kept() {
        let store = Store::open_in_memory().expect("open");
        let dark = ChartAppearance {
            axis_decimals: Some(3),
            ..ChartAppearance::default()
        };
        let tab = serde_json::json!({
            "charts": [{ "id": 1, "appearance": dark, "symbol": "X" }, { "id": 2 }]
        });
        let write = |tab: &Value| {
            store.connection.execute("DELETE FROM tab", []).unwrap();
            store
                .connection
                .execute("INSERT INTO tab (id, position, payload) VALUES ('1', 0, ?1)", [tab.to_string()])
                .unwrap();
        };
        let read = || -> Value {
            let text: String = store
                .connection
                .query_row("SELECT payload FROM tab", [], |row| row.get(0))
                .unwrap();
            serde_json::from_str(&text).unwrap()
        };
        write(&tab);
        store.give_every_chart_the_app_look().unwrap();
        let after = read();
        let look: ChartAppearance =
            serde_json::from_value(after["charts"][0]["appearance"].clone()).unwrap();
        assert_eq!(look, ChartAppearance { axis_decimals: Some(3), ..app_look() });
        assert_eq!(after["charts"][0]["symbol"], "X");
        let second: ChartAppearance =
            serde_json::from_value(after["charts"][1]["appearance"].clone()).unwrap();
        assert_eq!(second, app_look());
        let saved = store.chart_templates_strict().unwrap();
        assert_eq!((saved.len(), saved[0].appearance), (1, dark));

        // A look chosen afterwards stays.
        write(&tab);
        store.give_every_chart_the_app_look().unwrap();
        assert_eq!(read(), tab);
    }

    #[test]
    fn a_long_gets_the_colours_of_a_short_and_keeps_its_risk() {
        let store = Store::open_in_memory().expect("open");
        let mut long = Tool::LongPosition.default_style();
        long.position.profit = [1, 2, 3, 4];
        long.position.account = 777.0;
        store
            .set_setting(DRAWING_DEFAULTS, &HashMap::from([(Tool::LongPosition, long)]))
            .unwrap();
        store.give_every_chart_the_app_look().unwrap();
        let after: HashMap<Tool, DrawingStyle> =
            store.setting(DRAWING_DEFAULTS).expect("defaults");
        let position = after[&Tool::LongPosition].position;
        let short = Tool::ShortPosition.default_style().position;
        assert_eq!((position.profit, position.stop), (short.profit, short.stop));
        assert_eq!(position.account, 777.0);
        let saved = store.drawing_templates_strict().unwrap();
        assert_eq!((saved.len(), saved[0].name.as_str()), (1, LONG));
    }

    /// `OMBRA_LOOK=file cargo test`: writes the look, to compare it with a template's.
    #[test]
    fn the_look_can_be_written_out() {
        if let Some(file) = std::env::var_os("OMBRA_LOOK") {
            std::fs::write(file, serde_json::to_vec(&app_look()).unwrap()).unwrap();
        }
    }
}
