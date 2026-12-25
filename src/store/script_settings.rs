//! How the script settings popover behaves, kept as one `setting` each for the whole app and on this
//! computer only: how dense reads well depends on the screen, and whether edits reach the chart as
//! they are made is a habit.

use super::Store;

pub const KEY: &str = "scriptSettings.compact";
pub const AUTO_APPLY_KEY: &str = "scriptSettings.autoApply";

impl Store {
    /// Whether inputs are listed in compact rows; on until turned off.
    pub fn script_inputs_compact(&self) -> bool {
        self.setting(KEY).unwrap_or(true)
    }

    pub fn set_script_inputs_compact(&self, compact: bool) -> rusqlite::Result<()> {
        self.set_setting(KEY, &compact)
    }

    /// Whether the popover sends each edit to the chart as it is made, with no Apply; on until
    /// turned off.
    pub fn script_inputs_auto_apply(&self) -> bool {
        self.setting(AUTO_APPLY_KEY).unwrap_or(true)
    }

    pub fn set_script_inputs_auto_apply(&self, auto_apply: bool) -> rusqlite::Result<()> {
        self.set_setting(AUTO_APPLY_KEY, &auto_apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_on_until_made_and_then_read_back() {
        let store = Store::open_in_memory().expect("store");
        assert!(store.script_inputs_compact());
        store.set_script_inputs_compact(false).expect("save");
        assert!(!store.script_inputs_compact());
        store.set_script_inputs_compact(true).expect("save");
        assert!(store.script_inputs_compact());
    }

    #[test]
    fn auto_apply_is_on_until_turned_off_and_apart_from_compact() {
        let store = Store::open_in_memory().expect("store");
        assert!(store.script_inputs_auto_apply());
        store.set_script_inputs_auto_apply(false).expect("save");
        assert!(!store.script_inputs_auto_apply());
        assert!(store.script_inputs_compact());
    }
}
