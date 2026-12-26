//! Custom build: the strategy checklist, the points to tick before placing a limit. It is shown on
//! the charts at all times ([`super::ui::checklist`]); in a replay, every position drawn notes how
//! much of it was ticked, so the dashboard can set trades taken with the checklist complete
//! against the others.

use serde::{Deserialize, Serialize};

/// The checklist as the person wrote it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Strategy {
    pub name: String,
    pub items: Vec<CheckItem>,
    /// Shown on the charts.
    pub on_chart: bool,
    /// Every point listed, not only the counts.
    pub expanded: bool,
    /// In a replay, untick everything once a position is drawn, ready for the next trade.
    pub reset_after_trade: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct CheckItem {
    pub title: String,
    pub detail: String,
    /// A word or two for "Prossimo: …"; empty for the title's first word. Cleared when the title
    /// is edited.
    pub short: String,
}

impl CheckItem {
    fn new(title: &str, detail: &str, short: &str) -> Self {
        Self {
            title: title.to_owned(),
            detail: detail.to_owned(),
            short: short.to_owned(),
        }
    }

    /// What "Prossimo: …" calls it.
    pub fn short(&self) -> String {
        if !self.short.trim().is_empty() {
            return self.short.trim().to_owned();
        }
        self.title.split_whitespace().next().unwrap_or_default().to_owned()
    }
}

impl Default for Strategy {
    fn default() -> Self {
        Self {
            name: "Before the limit".to_owned(),
            items: vec![
                CheckItem::new(
                    "Clear directional bias",
                    "Daily and H4 aligned, broken by a body and not a wick",
                    "Bias",
                ),
                CheckItem::new(
                    "Protected zone defined and intact",
                    "The level that must not break, in favour of the bias",
                    "Protected zone",
                ),
                CheckItem::new(
                    "Internal liquidity already taken",
                    "Inducement visible and already completed",
                    "Liquidity",
                ),
                CheckItem::new(
                    "M15 key level inside H4",
                    "Key levels linked, H4 unmitigated, limit on M15",
                    "Key level",
                ),
                CheckItem::new(
                    "Kill zone active",
                    "8-9 · 14:00 · 16:00, no news coming",
                    "Kill zone",
                ),
            ],
            on_chart: true,
            expanded: true,
            reset_after_trade: true,
        }
    }
}

/// The words of the checklist the app came with, in Italian and in English.
const WORDS: [(&str, &str); 13] = [
    ("Prima del limit", "Before the limit"),
    ("Bias direzionale chiaro", "Clear directional bias"),
    ("Daily e H4 allineati, rottura di corpo e non di spike", "Daily and H4 aligned, broken by a body and not a wick"),
    ("Zona protetta definita e intatta", "Protected zone defined and intact"),
    ("Il livello che non deve rompersi, a favore del bias", "The level that must not break, in favour of the bias"),
    ("Zona protetta", "Protected zone"),
    ("Liquidità interna già presa", "Internal liquidity already taken"),
    ("Inducement visibile e già completato", "Inducement visible and already completed"),
    ("Liquidità", "Liquidity"),
    ("Key level M15 dentro H4", "M15 key level inside H4"),
    ("Collegamento fra key level, H4 non mitigato, limit su M15", "Key levels linked, H4 unmitigated, limit on M15"),
    ("Kill zone attiva", "Kill zone active"),
    ("8-9 · 14:00 · 16:00, nessuna news in arrivo", "8-9 · 14:00 · 16:00, no news coming"),
];

/// The English of `text`, one of the app's own words in Italian.
pub fn in_english(text: &str) -> Option<&'static str> {
    WORDS.iter().find(|(italian, _)| *italian == text).map(|(_, english)| *english)
}

impl Strategy {
    /// Puts the app's own words in English and leaves those the person wrote.
    pub fn translate(&mut self) {
        let points = self.items.iter_mut().flat_map(|item| [&mut item.title, &mut item.detail, &mut item.short]);
        for text in std::iter::once(&mut self.name).chain(points) {
            if let Some(english) = in_english(text) {
                *text = english.to_owned();
            }
        }
    }
}

/// How much of the checklist was ticked when a trade was drawn.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChecklistMark {
    pub done: u8,
    pub of: u8,
}

impl ChecklistMark {
    pub fn complete(self) -> bool {
        self.of > 0 && self.done >= self.of
    }
}

/// The ticks of the checklist on screen now, one per point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ticks {
    checked: Vec<bool>,
}

impl Ticks {
    /// Keeps one tick per point of `strategy`: points added start unticked.
    pub fn fit(&mut self, strategy: &Strategy) {
        self.checked.resize(strategy.items.len(), false);
    }

    pub fn is_checked(&self, index: usize) -> bool {
        self.checked.get(index).copied().unwrap_or(false)
    }

    pub fn toggle(&mut self, index: usize) {
        if let Some(tick) = self.checked.get_mut(index) {
            *tick = !*tick;
        }
    }

    pub fn reset(&mut self) {
        self.checked.iter_mut().for_each(|tick| *tick = false);
    }

    /// A point removed takes its tick with it.
    pub fn remove(&mut self, index: usize) {
        if index < self.checked.len() {
            self.checked.remove(index);
        }
    }

    pub fn swap(&mut self, a: usize, b: usize) {
        if a < self.checked.len() && b < self.checked.len() {
            self.checked.swap(a, b);
        }
    }

    pub fn done(&self) -> usize {
        self.checked.iter().filter(|tick| **tick).count()
    }

    /// The first point not ticked yet.
    pub fn next(&self) -> Option<usize> {
        self.checked.iter().position(|tick| !*tick)
    }

    pub fn mark(&self) -> ChecklistMark {
        ChecklistMark {
            done: self.done().min(u8::MAX as usize) as u8,
            of: self.checked.len().min(u8::MAX as usize) as u8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_follow_the_points_and_name_the_next() {
        let strategy = Strategy::default();
        let mut ticks = Ticks::default();
        ticks.fit(&strategy);
        assert_eq!(ticks.mark(), ChecklistMark { done: 0, of: 5 });
        assert_eq!(ticks.next(), Some(0));
        ticks.toggle(0);
        ticks.toggle(2);
        assert_eq!(ticks.next(), Some(1));
        assert_eq!(ticks.mark(), ChecklistMark { done: 2, of: 5 });
        ticks.remove(2);
        assert_eq!(ticks.done(), 1);
        ticks.reset();
        assert_eq!(ticks.done(), 0);
        assert!(!ChecklistMark { done: 0, of: 0 }.complete());
        assert!(ChecklistMark { done: 5, of: 5 }.complete());
    }

    #[test]
    fn short_names() {
        assert_eq!(Strategy::default().items[3].short(), "Key level");
        assert_eq!(CheckItem::new("Volume in calo", "", "").short(), "Volume");
        assert_eq!(CheckItem::default().short(), "");
    }

    #[test]
    fn the_checklist_kept_in_italian_turns_english_but_for_the_persons_words() {
        let mut kept = Strategy::default();
        for (italian, english) in WORDS {
            for item in &mut kept.items {
                for text in [&mut item.title, &mut item.detail, &mut item.short] {
                    if text == english {
                        *text = italian.to_owned();
                    }
                }
            }
        }
        kept.name = "Prima del limit".to_owned();
        kept.items[0].detail = "il mio modo".to_owned();
        kept.translate();
        let mut expected = Strategy::default();
        expected.items[0].detail = "il mio modo".to_owned();
        assert_eq!(kept, expected);
    }
}
