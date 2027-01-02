//! Custom build: the templates and the indicators Ombra comes with (`assets/house`): candles, lines
//! and long and short positions with the colours that go with them, how a new drawing of each tool
//! starts, and the Pine scripts of the library. Everyone gets them once, beside what they have:
//! nothing of theirs is replaced, and what they delete afterwards stays deleted.

use crate::model::chart::template::ChartAppearanceTemplate;
use crate::model::drawings::template::{DrawingTemplate, SMALL_WORDS};
use crate::model::{DrawingStyle, Tool};
use crate::store::scripts::{ScriptStore, ScriptStoreError, declared_type, with_trailing_newline};
use crate::store::{SettingEntries, Store};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

const TEMPLATES: &str = include_str!("../../../../assets/house/templates.json");
/// The range letters α β γ α₁ β₁ on the horizontal ray, given on their own: they came later.
const RANGES: &str = include_str!("../../../../assets/house/ranges.json");
const RANGES_GIVEN: &str = "house.ranges";
const SMALL_WORDS_GIVEN: &str = "house.small_words.2";
/// Set once each was done.
const TEMPLATES_GIVEN: &str = "house.templates";
const INDICATORS_GIVEN: &str = "house.indicators";
const SESSIONS_GIVEN: &str = "house.indicators.sessions";
const THEMES: &str = "drawing.themes";
const DRAWING_DEFAULTS: &str = "drawing.defaults";

macro_rules! indicator {
    ($name:literal, $file:literal) => {
        ($name, include_str!(concat!("../../../../assets/house/indicators/", $file, ".pine")))
    };
}

/// Each script's name in the library, and its source.
const INDICATORS: [(&str, &str); 5] = [
    indicator!("ArteFibo 5.4V · Disegno", "artefibo"),
    indicator!("Daily Weekly BIAS", "daily-weekly-bias"),
    indicator!("SMFX 0 drawdown", "zero-drawdown"),
    indicator!("Zone strategia", "zone-strategia"),
    indicator!("Zone strategia backtest", "zone-strategia-backtest"),
];
/// The sessions' indicator, given on its own: it came later.
const SESSIONS: [(&str, &str); 1] = [indicator!("LH session", "lh-session")];

#[derive(Deserialize)]
struct House {
    charts: Vec<ChartAppearanceTemplate>,
    drawings: Vec<DrawingTemplate>,
    /// The drawing styles that come with each chart template, by its id.
    themes: Map<String, Value>,
    defaults: HashMap<Tool, DrawingStyle>,
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Store {
    pub fn give_house_templates(&self) -> rusqlite::Result<()> {
        if self.setting_strict::<u32>(TEMPLATES_GIVEN)?.is_some() {
            return Ok(());
        }
        let house: House = serde_json::from_str(TEMPLATES)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        self.in_transaction(|| -> rusqlite::Result<()> {
            // A list this version cannot read is left alone, and asked about again next time.
            let mut charts = self.chart_templates_strict()?;
            for template in house.charts {
                if !charts.iter().any(|own| own.id == template.id || same_name(&own.name, &template.name)) {
                    charts.push(template);
                }
            }
            self.replace_chart_templates(&charts)?;

            let mut drawings = self.drawing_templates_strict()?;
            for template in house.drawings {
                let own = drawings.iter_mut().find(|own| {
                    own.id == template.id || (own.tool == template.tool && same_name(&own.name, &template.name))
                });
                match own {
                    Some(_) => {}
                    None => drawings.push(template),
                }
            }
            self.replace_drawing_templates(&drawings)?;

            let mut themes = house.themes;
            match self.setting_entries(THEMES)? {
                SettingEntries::Entries(own) => {
                    themes.extend(own.into_iter().map(|(id, theme)| (id.to_string(), theme)));
                    self.set_setting(THEMES, &themes)?;
                }
                SettingEntries::Missing => self.set_setting(THEMES, &themes)?,
                SettingEntries::Unreadable => {}
            }

            if let Ok(own) = self.setting_strict::<HashMap<Tool, DrawingStyle>>(DRAWING_DEFAULTS) {
                let mut defaults = house.defaults;
                defaults.extend(own.unwrap_or_default());
                self.set_setting(DRAWING_DEFAULTS, &defaults)?;
            }
            self.set_setting(TEMPLATES_GIVEN, &1)
        })
    }

    pub fn give_house_ranges(&self) -> rusqlite::Result<()> {
        if self.setting_strict::<u32>(RANGES_GIVEN)?.is_some() {
            return Ok(());
        }
        let ranges: Vec<DrawingTemplate> = serde_json::from_str(RANGES)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        self.in_transaction(|| -> rusqlite::Result<()> {
            let mut drawings = self.drawing_templates_strict()?;
            for template in ranges {
                if !drawings.iter().any(|own| {
                    own.id == template.id || (own.tool == template.tool && same_name(&own.name, &template.name))
                }) {
                    drawings.push(template);
                }
            }
            self.replace_drawing_templates(&drawings)?;
            self.set_setting(RANGES_GIVEN, &1)
        })
    }

    /// The line templates that write their word in capitals write it small again, once.
    pub fn give_small_words(&self) -> rusqlite::Result<()> {
        if self.setting_strict::<u32>(SMALL_WORDS_GIVEN)?.is_some() {
            return Ok(());
        }
        self.in_transaction(|| -> rusqlite::Result<()> {
            let mut drawings = self.drawing_templates_strict()?;
            for template in &mut drawings {
                if let Some((_, word)) = SMALL_WORDS.iter().find(|(written, _)| *written == template.text) {
                    template.text = (*word).to_owned();
                }
                // The range letters start smaller.
                if template.tool == Tool::HorizontalRay {
                    let ranges: Vec<DrawingTemplate> = serde_json::from_str(RANGES)
                        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
                    if let Some(range) = ranges.iter().find(|range| range.id == template.id) {
                        template.style = range.style;
                    }
                }
            }
            self.replace_drawing_templates(&drawings)?;
            self.set_setting(SMALL_WORDS_GIVEN, &1)
        })
    }

    pub fn give_house_indicators(&self, library: &mut ScriptStore) -> Result<(), ScriptStoreError> {
        self.give_scripts(library, &INDICATORS, INDICATORS_GIVEN)?;
        self.give_scripts(library, &SESSIONS, SESSIONS_GIVEN)
    }

    /// Puts `scripts` in the library, on no chart, unless `given` says it was done.
    fn give_scripts(
        &self,
        library: &mut ScriptStore,
        scripts: &[(&str, &str)],
        given: &str,
    ) -> Result<(), ScriptStoreError> {
        if self.setting::<u32>(given).is_some() {
            return Ok(());
        }
        let own = library.all_scripts()?;
        // The library lists the newest first: the last one in leads.
        for (name, source) in scripts.iter().rev() {
            let source = with_trailing_newline(source);
            if own.iter().any(|script| same_name(&script.name, name) || script.source == source) {
                continue;
            }
            match library.create(name, declared_type(&source), Some(&source), false) {
                Ok(_) | Err(ScriptStoreError::NameConflict) => {}
                Err(error) => return Err(error),
            }
        }
        self.set_setting(given, &1).map_err(|error| ScriptStoreError::Io(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::drawings::template::TemplateBook;

    #[test]
    fn someone_new_gets_every_template_once() {
        let store = Store::open_in_memory().unwrap();
        store.give_house_templates().unwrap();
        let charts = store.chart_templates_strict().unwrap();
        let drawings = store.drawing_templates_strict().unwrap();
        assert_eq!((charts.len(), drawings.len()), (10, 25));
        for name in ["PERSONAL TEMPLATE", "Samurai", "Corvo", "Mentolo"] {
            let chart = charts.iter().find(|chart| chart.name == name).expect(name);
            assert!(store.theme_zones().contains_key(&chart.id), "{name} has its positions");
        }
        let book = TemplateBook::new(drawings);
        for (name, word) in [("Consegna", "dlv"), ("Liq", "ilq"), ("elq", "elq"), ("1112", "klv")] {
            assert_eq!(book.named(Tool::TrendLine, name).expect(name).text, word);
        }
        let defaults: HashMap<Tool, DrawingStyle> = store.setting(DRAWING_DEFAULTS).unwrap();
        assert_eq!(defaults[&Tool::TrendLine].stroke.color, [0, 0, 0, 255]);

        // One deleted is not brought back.
        store.replace_chart_templates(&charts[..2]).unwrap();
        store.give_house_templates().unwrap();
        assert_eq!(store.chart_templates_strict().unwrap().len(), 2);
    }

    #[test]
    fn what_someone_has_already_stays_theirs() {
        let store = Store::open_in_memory().unwrap();
        let house: House = serde_json::from_str(TEMPLATES).unwrap();
        let mut samurai = house.charts.iter().find(|chart| chart.name == "Samurai").unwrap().clone();
        (samurai.id, samurai.name) = (5, "samurai".to_owned());
        samurai.appearance.bullish = [1, 2, 3];
        store.replace_chart_templates(std::slice::from_ref(&samurai)).unwrap();
        let mut line = house.drawings.iter().find(|template| template.name == "Liq").unwrap().clone();
        line.text = "LIQ".to_owned();
        line.style.stroke.color = [9, 9, 9, 255];
        store.replace_drawing_templates(&[line]).unwrap();
        let mut own = Tool::TrendLine.default_style();
        own.stroke.color = [7, 7, 7, 255];
        store.set_setting(DRAWING_DEFAULTS, &HashMap::from([(Tool::TrendLine, own)])).unwrap();

        store.give_house_templates().unwrap();
        let charts = store.chart_templates_strict().unwrap();
        assert_eq!((charts.len(), charts[0].id, charts[0].appearance.bullish), (10, 5, [1, 2, 3]));
        let drawings = store.drawing_templates_strict().unwrap();
        assert_eq!((drawings.len(), drawings[0].text.as_str()), (25, "LIQ"));
        assert_eq!(drawings[0].style.stroke.color, [9, 9, 9, 255]);
        let defaults: HashMap<Tool, DrawingStyle> = store.setting(DRAWING_DEFAULTS).unwrap();
        assert_eq!(defaults[&Tool::TrendLine].stroke.color, [7, 7, 7, 255]);
    }

    #[test]
    fn the_range_letters_are_added_once_beside_what_is_there() {
        let store = Store::open_in_memory().unwrap();
        store.give_house_templates().unwrap();
        store.give_house_ranges().unwrap();
        let drawings = store.drawing_templates_strict().unwrap();
        assert_eq!(drawings.len(), 30);
        let book = TemplateBook::new(drawings);
        for name in ["α", "β", "γ", "α₁", "β₁"] {
            assert_eq!(book.named(Tool::HorizontalRay, name).expect(name).text, name);
        }
        store.replace_drawing_templates(&[]).unwrap();
        store.give_house_ranges().unwrap();
        assert!(store.drawing_templates_strict().unwrap().is_empty());
    }

    #[test]
    fn the_indicators_join_the_library_once_and_compile() {
        use degenview_pine::compiler::{self, NoLibraries};
        use degenview_pine::syntax::token::{DiagnosticSeverity, Limits};
        let root = std::env::temp_dir().join(format!("ombra-house-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut library = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
        let store = Store::open_in_memory().unwrap();
        // One there under another name is not added twice.
        let kind = declared_type(INDICATORS[1].1);
        library.create("My bias", kind, Some(INDICATORS[1].1), false).unwrap();
        store.give_house_indicators(&mut library).unwrap();
        let all = library.all_scripts().unwrap();
        assert_eq!(all.len(), 6);
        assert!(all.iter().any(|script| script.name == "LH session"));
        library.delete(&all[0].id).unwrap();
        store.give_house_indicators(&mut library).unwrap();
        assert_eq!(library.all_scripts().unwrap().len(), 5, "one deleted stays deleted");
        // Who had the first five before the sessions came gets those alone.
        let before = Store::open_in_memory().unwrap();
        before.set_setting(INDICATORS_GIVEN, &1).unwrap();
        let mut theirs = ScriptStore::new(root.join("Theirs"), root.join("TheirsMetadata"));
        before.give_house_indicators(&mut theirs).unwrap();
        let names: Vec<String> = theirs.all_scripts().unwrap().into_iter().map(|script| script.name).collect();
        assert_eq!(names, ["LH session"]);
        for (name, source) in INDICATORS.into_iter().chain(SESSIONS) {
            let program = compiler::compile(source, Limits::default(), &NoLibraries);
            let errors: Vec<_> = program.diagnostics.iter().filter(|d| d.severity == DiagnosticSeverity::Error).collect();
            assert!(errors.is_empty(), "{name}: {errors:?}");
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
