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
            name: "Prima del limit".to_owned(),
            items: vec![
                CheckItem::new(
                    "Bias direzionale chiaro",
                    "Daily e H4 allineati, rottura di corpo e non di spike",
                    "Bias",
                ),
                CheckItem::new(
                    "Zona protetta definita e intatta",
                    "Il livello che non deve rompersi, a favore del bias",
                    "Zona protetta",
                ),
                CheckItem::new(
                    "Liquidità interna già presa",
                    "Inducement visibile e già completato",
                    "Liquidità",
                ),
                CheckItem::new(
                    "Key level M15 dentro H4",
                    "Collegamento fra key level, H4 non mitigato, limit su M15",
                    "Key level",
                ),
                CheckItem::new(
                    "Kill zone attiva",
                    "8-9 · 14:00 · 16:00, nessuna news in arrivo",
                    "Kill zone",
                ),
            ],
            on_chart: true,
            expanded: true,
            reset_after_trade: true,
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
}
