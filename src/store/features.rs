//! Custom build: which of the app's parts are shown (`model::features`), kept in one setting.

use super::Store;
use crate::model::features::{self, Feature};
use crate::model::mcp::McpSettings;

impl Store {
    /// Publishes the saved choice. The first time there is none: only what the person already uses
    /// stays in sight. Returns whether this was that first time.
    pub fn load_features(&self) -> bool {
        if let Some(keys) = self.setting::<Vec<String>>(features::SETTING) {
            features::load(&keys);
            return false;
        }
        let holds = |table: &str| !self.documents::<serde_json::Value>(table).is_empty();
        let used: Vec<String> = [
            (Feature::Portfolio, holds("portfolio")),
            (Feature::Paper, holds("paper_account")),
            (Feature::Webhooks, holds("webhook_endpoint")),
            (
                Feature::Brokers,
                self.setting::<Vec<serde_json::Value>>("trading.enabled")
                    .is_some_and(|enabled| !enabled.is_empty()),
            ),
            (
                Feature::Mcp,
                self.mcp_settings()
                    .is_ok_and(|settings: McpSettings| settings.enabled),
            ),
        ]
        .into_iter()
        .filter(|(_, used)| *used)
        .map(|(feature, _)| feature.key().to_owned())
        .collect();
        features::load(&used);
        // A choice that cannot be saved is worked out again at the next start.
        let _ = self.set_setting(features::SETTING, &used);
        true
    }

    /// Shows or hides `feature` and keeps the choice.
    pub fn set_feature(&self, feature: Feature, shown: bool) -> rusqlite::Result<()> {
        features::set(feature, shown);
        self.set_setting(features::SETTING, &features::keys())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_start_keeps_what_is_in_use_and_the_next_ones_the_choice() {
        let _simple = features::Simple::new();
        let store = Store::open_in_memory().expect("store");
        store
            .set_setting("trading.enabled", &["alpaca"])
            .expect("write");
        assert!(store.load_features());
        assert_eq!(features::keys(), ["brokers"]);
        store.set_feature(Feature::Paper, true).expect("write");
        store.set_feature(Feature::Brokers, false).expect("write");
        features::load(&[]);
        assert!(!store.load_features(), "only once");
        assert_eq!(features::keys(), ["paper"]);
    }
}
