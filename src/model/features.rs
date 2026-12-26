//! Custom build: the parts of the app that stay out of sight until they are wanted. Off, a feature
//! has no button, menu row or Settings page; nothing it holds is deleted, and Settings ▸ Avanzate
//! puts it back. Pure: the store keeps the list of keys, [`load`] publishes it.
//!
//! In the app the choice is process-wide. Under `cfg(test)` every test thread has its own and
//! starts with everything on, so a test sees the whole app unless it asks for the simple one.

/// The setting that holds the keys of the features that are on.
pub const SETTING: &str = "features.on";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Feature {
    /// Every button of the toolbar, and every row of the chart's menu.
    FullBars,
    Portfolio,
    Paper,
    Checklist,
    Brokers,
    OtherSources,
    Webhooks,
    Assistant,
    Mcp,
}

impl Feature {
    pub const ALL: [Self; 9] = [
        Self::FullBars,
        Self::Portfolio,
        Self::Paper,
        Self::Checklist,
        Self::Brokers,
        Self::OtherSources,
        Self::Webhooks,
        Self::Assistant,
        Self::Mcp,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::FullBars => "fullBars",
            Self::Portfolio => "portfolio",
            Self::Paper => "paper",
            Self::Checklist => "checklist",
            Self::Brokers => "brokers",
            Self::OtherSources => "otherSources",
            Self::Webhooks => "webhooks",
            Self::Assistant => "assistant",
            Self::Mcp => "mcp",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::FullBars => "Barre e menu completi",
            Self::Portfolio => "Portfolio",
            Self::Paper => "Paper Trading",
            Self::Checklist => "Checklist",
            Self::Brokers => "Broker",
            Self::OtherSources => "Altre fonti di dati",
            Self::Webhooks => "Webhooks",
            Self::Assistant => "Assistente IA",
            Self::Mcp => "Server MCP",
        }
    }

    pub const fn hint(self) -> &'static str {
        match self {
            Self::FullBars => "Tutti i pulsanti in alto e tutte le voci del tasto destro",
            Self::Portfolio => "Transazioni e statistiche",
            Self::Paper => "Ordini di prova sul grafico",
            Self::Checklist => "Il riquadro sul grafico. Quella del backtest resta sempre",
            Self::Brokers => "Ordini dal vivo",
            Self::OtherSources => "Alpaca, Oanda, Tiingo, CoinMarketCap, SEC EDGAR",
            Self::Webhooks => "Alert inviati ad altri servizi",
            Self::Assistant => "Chiavi e modelli per Pine Studio",
            Self::Mcp => "Accesso da altri programmi",
        }
    }

    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

const EVERY: u16 = (1 << Feature::ALL.len()) - 1;

#[cfg(not(test))]
mod state {
    use std::sync::atomic::{AtomicU16, Ordering};

    static ON: AtomicU16 = AtomicU16::new(0);

    pub fn get() -> u16 {
        ON.load(Ordering::Relaxed)
    }
    pub fn set(bits: u16) {
        ON.store(bits, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod state {
    use std::cell::Cell;

    thread_local! {
        static ON: Cell<u16> = const { Cell::new(super::EVERY) };
    }

    pub fn get() -> u16 {
        ON.with(Cell::get)
    }
    pub fn set(bits: u16) {
        ON.with(|cell| cell.set(bits));
    }
}

/// Whether `feature` shows.
pub fn on(feature: Feature) -> bool {
    state::get() & feature.bit() != 0
}

/// Shows or hides `feature` from now on; [`keys`] is then what to save.
pub fn set(feature: Feature, shown: bool) {
    let bits = state::get();
    state::set(if shown { bits | feature.bit() } else { bits & !feature.bit() });
}

/// The keys of the features that show.
pub fn keys() -> Vec<String> {
    Feature::ALL
        .into_iter()
        .filter(|feature| on(*feature))
        .map(|feature| feature.key().to_owned())
        .collect()
}

/// Publishes a saved list. A key of a newer build is ignored.
pub fn load(keys: &[String]) {
    let bits = Feature::ALL
        .into_iter()
        .filter(|feature| keys.iter().any(|key| key == feature.key()))
        .fold(0, |bits, feature| bits | feature.bit());
    state::set(bits & EVERY);
}

/// Hides everything for a test, and shows it all again when dropped: libtest may run several
/// tests on one thread.
#[cfg(test)]
pub(crate) struct Simple;

#[cfg(test)]
impl Simple {
    pub(crate) fn new() -> Self {
        state::set(0);
        Self
    }
}

#[cfg(test)]
impl Drop for Simple {
    fn drop(&mut self) {
        state::set(EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_comes_back_and_unknown_keys_are_ignored() {
        let _simple = Simple::new();
        assert!(keys().is_empty());
        set(Feature::Paper, true);
        set(Feature::Mcp, true);
        set(Feature::Mcp, false);
        assert_eq!(keys(), ["paper"]);
        load(&["portfolio".to_owned(), "from-the-future".to_owned()]);
        assert!(on(Feature::Portfolio) && !on(Feature::Paper));
        assert_eq!(keys(), ["portfolio"]);
    }

    #[test]
    fn every_feature_has_its_own_key_and_switch() {
        let _simple = Simple::new();
        for (index, feature) in Feature::ALL.into_iter().enumerate() {
            set(feature, true);
            assert_eq!(keys().len(), index + 1, "{feature:?} shares a switch");
        }
    }
}
