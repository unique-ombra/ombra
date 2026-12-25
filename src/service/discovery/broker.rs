//! Custom build: the symbols MetaTrader 5's broker has beside the series already sent, for a
//! search: the picker lists them after the user's own series, and picking one asks the bridge for
//! it ([`metatrader_bridge::add`]). Its series is in the catalog a few seconds later; until then it
//! is [`awaited`], and what shows it waits rather than saying there is no such market.

use crate::service::custom;
use crate::service::metatrader_bridge::{self, BrokerSymbol};
use degenview_data_core::{SeriesRef, SymbolDefinition};
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::ports::series::SeriesLibrary as _;
use degenview_market::venue::search::{NAME_SEPARATOR, SearchResult};
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::custom::{Kind, kind, preferred, shown};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long a series that was asked for is waited for before what failed is said: the bridge
/// takes seconds, and MetaTrader may have to fetch the symbol's bars first.
const PATIENCE: Duration = Duration::from_secs(180);

static ASKED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);

/// How the bridge stands and what the broker has, as last read.
#[derive(Clone, Default)]
pub struct Broker {
    /// The bridge answers and MetaTrader is connected: a symbol can be added now.
    pub ready: bool,
    pub symbols: Arc<Vec<BrokerSymbol>>,
}

/// The broker as the bridge last described it. Cheap: called by a frame.
pub fn live() -> Broker {
    let status = metatrader_bridge::status();
    Broker {
        ready: status.is_alive() && status.connected,
        symbols: metatrader_bridge::symbols(),
    }
}

/// Asks the bridge for `symbol`, unless it sends it already.
pub fn ask_for(symbol: &BrokerSymbol) {
    if !symbol.sent
        && awaited(DataSource::Custom, &symbol.code).is_none()
        && metatrader_bridge::add(&symbol.broker).is_ok()
    {
        expect(&symbol.code);
    }
}

/// Notes that the series `code` was asked for just now.
pub fn expect(code: &str) {
    let mut asked = lock(&ASKED);
    asked.retain(|_, at| at.elapsed() < PATIENCE);
    asked.insert(code.to_ascii_uppercase(), Instant::now());
}

/// How long ago the series behind `symbol` was asked for, while it is still worth waiting for.
/// `None` for every other market.
pub fn awaited(source: DataSource, symbol: &str) -> Option<Duration> {
    if source != DataSource::Custom {
        return None;
    }
    let asked = lock(&ASKED);
    if asked.is_empty() {
        return None;
    }
    let code = SeriesRef::parse(symbol).ok()?.code;
    let waited = asked.get(code.as_str())?.elapsed();
    // The terminal said no: there is nothing to wait for.
    if (metatrader_bridge::status().refused.iter()).any(|refused| refused.as_str() == code.as_str()) {
        return None;
    }
    (waited < PATIENCE).then_some(waited)
}

/// Whether `error` only says that the series behind `symbol` has not arrived yet.
pub fn is_on_its_way(source: DataSource, symbol: &str, error: &ProviderError) -> bool {
    matches!(error.kind, ErrorKind::UnknownSymbol | ErrorKind::NoData)
        && awaited(source, symbol).is_some()
}

/// A symbol as it is searched: what it holds is put in capitals once, not at every search.
struct Entry {
    /// Letters and digits alone: `EURUSD.pro` is `EURUSDPRO`.
    name: String,
    /// The part before the broker's suffix, `EURUSD`.
    base: String,
    is_pro: bool,
    kind: Kind,
    description: String,
}

impl Entry {
    fn of(symbol: &BrokerSymbol) -> Self {
        let upper = symbol.broker.to_uppercase();
        let is_pro = upper.ends_with(".PRO");
        Self {
            base: bare(upper.strip_suffix(".PRO").unwrap_or(&upper)),
            name: bare(&upper),
            is_pro,
            kind: kind(&symbol.code),
            description: symbol.name.to_uppercase(),
        }
    }

    /// How well the symbol answers `needle` (as typed, in capitals) and `bare_needle`: the lower
    /// the better, `None` when it does not.
    fn tier(&self, needle: &str, bare_needle: &str) -> Option<u8> {
        if !bare_needle.is_empty() {
            if self.name == bare_needle || self.base == bare_needle {
                return Some(0);
            }
            if self.name.starts_with(bare_needle) {
                return Some(1);
            }
            if self.name.contains(bare_needle) {
                return Some(2);
            }
        }
        if self.description.starts_with(needle) {
            Some(3)
        } else {
            self.description.contains(needle).then_some(4)
        }
    }
}

fn bare(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The broker's symbols that are no series here yet, searched. Everything is kept until the
/// symbols, the series there are or the search change.
#[derive(Default)]
pub struct Unsent {
    ready: bool,
    symbols: Arc<Vec<BrokerSymbol>>,
    entries: Vec<Entry>,
    by_code: HashMap<String, usize>,
    /// The series there were when the hits were found.
    series: Option<Arc<[SymbolDefinition]>>,
    known: HashSet<String>,
    query: Option<(String, &'static [Kind], usize)>,
    hits: Vec<SearchResult>,
}

impl Unsent {
    /// Takes in what the broker has and which series there are. True when the series changed since
    /// the last time: one that was awaited may be there now.
    pub fn refresh(&mut self, broker: Broker) -> bool {
        self.ready = broker.ready;
        if !Arc::ptr_eq(&self.symbols, &broker.symbols) {
            self.symbols = broker.symbols;
            self.entries = self.symbols.iter().map(Entry::of).collect();
            self.by_code.clear();
            for (at, symbol) in self.symbols.iter().enumerate() {
                self.by_code.entry(symbol.code.clone()).or_insert(at);
            }
            self.query = None;
        }
        let series = custom::library().definitions();
        if self
            .series
            .as_ref()
            .is_some_and(|held| Arc::ptr_eq(held, &series))
        {
            return false;
        }
        self.known = series
            .iter()
            .map(|definition| definition.code.to_string())
            .collect();
        self.query = None;
        self.series.replace(series).is_some()
    }

    /// Searches for `query` among the names, codes and descriptions, best first and at most
    /// `limit`; an empty one finds the first of all.
    /// Only symbols of `kinds` are found, or of any where there are none.
    pub fn search(&mut self, query: &str, kinds: &'static [Kind], limit: usize) {
        let query = query.trim();
        if self
            .query
            .as_ref()
            .is_some_and(|(held, of, most)| held == query && *of == kinds && *most == limit)
        {
            return;
        }
        self.query = Some((query.to_owned(), kinds, limit));
        let needle = query.to_uppercase();
        let bare_needle = bare(&needle);
        let mut found: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(at, entry)| {
                let tier = entry.tier(&needle, &bare_needle)?;
                let code = &self.symbols[at].code;
                let superseded = preferred(code).is_some_and(|code| self.by_code.contains_key(&code));
                (!superseded
                    && !self.known.contains(code)
                    && self.by_code.get(code) == Some(&at)
                    && (kinds.is_empty() || kinds.contains(&entry.kind)))
                .then_some((
                    tier,
                    !entry.is_pro,
                    at,
                ))
            })
            .collect();
        found.sort_unstable();
        self.hits = found
            .into_iter()
            .take(limit)
            .map(|(_, _, at)| result_of(&self.symbols[at]))
            .collect();
    }

    /// Forgets the search: nothing is offered.
    pub fn clear(&mut self) {
        self.query = None;
        self.hits.clear();
    }

    /// What was found and can be added now: nothing while MetaTrader is closed or not connected.
    pub fn hits(&self) -> &[SearchResult] {
        if self.ready { &self.hits } else { &[] }
    }

    /// Whether something was found that cannot be added, for MetaTrader is closed or not
    /// connected.
    pub fn out_of_reach(&self) -> bool {
        !self.ready && !self.hits.is_empty()
    }

    /// Whether the broker has anything to add now.
    pub fn is_offered(&self) -> bool {
        self.ready && !self.symbols.is_empty()
    }

    /// The broker's name of the symbol `result` stands for, when nothing is sent of it and it was
    /// not asked for: picking it has to ask for it first. Its series may be here all the same, left
    /// from a time when it was sent: its prices stand still.
    pub fn to_add(&self, result: &SearchResult) -> Option<&str> {
        if result.source != DataSource::Custom {
            return None;
        }
        let at = *self.by_code.get(&result.full_symbol)?;
        if self.symbols[at].sent {
            return None;
        }
        awaited(result.source, &result.full_symbol)
            .is_none()
            .then(|| self.symbols[at].broker.as_str())
    }

    /// Whether `result` is a series of the user's own that is not in the catalog.
    pub fn is_missing(&self, result: &SearchResult) -> bool {
        result.source == DataSource::Custom
            && !self.known.contains(&result.full_symbol)
            && self.by_code.contains_key(&result.full_symbol)
    }
}

/// The hit of a symbol, written as the series it becomes will be.
/// `symbol` as a search lists it.
pub fn result_of(symbol: &BrokerSymbol) -> SearchResult {
    let name = symbol.name.trim();
    let label = if name.is_empty() || name.eq_ignore_ascii_case(&symbol.code) {
        shown(&symbol.code)
    } else {
        format!("{}{NAME_SEPARATOR}{name}", shown(&symbol.code))
    };
    SearchResult::new(DataSource::Custom, label, symbol.code.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(broker: &str, name: &str) -> BrokerSymbol {
        BrokerSymbol {
            broker: broker.to_owned(),
            code: broker.replace('.', "_").to_uppercase(),
            name: name.to_owned(),
            path: String::new(),
            sent: false,
        }
    }

    fn broker(ready: bool) -> Broker {
        Broker {
            ready,
            symbols: Arc::new(vec![
                symbol("EURJPY", "Euro vs Yen"),
                symbol("NOEURJ", "A name that holds it"),
                symbol("EURJPY.pro", "Euro vs Yen"),
                symbol("EURJPYX.pro", ""),
                symbol("AAPL.us", "Apple Inc, not EURJPY"),
            ]),
        }
    }

    fn found(unsent: &Unsent) -> Vec<&str> {
        unsent
            .hits()
            .iter()
            .map(|hit| hit.full_symbol.as_str())
            .collect()
    }

    #[test]
    fn a_symbol_is_found_by_name_code_and_description_the_pro_one_first() {
        let mut unsent = Unsent::default();
        unsent.refresh(broker(true));
        for query in ["eurjpy", " EURJPY ", "eur/jpy"] {
            unsent.search(query, &[], 10);
            assert_eq!(
                found(&unsent)[..2],
                ["EURJPY_PRO", "EURJPYX_PRO"],
                "{query}: the one without the suffix would read the same"
            );
        }
        for query in ["EURJPY.pro", "eurjpy_pro"] {
            unsent.search(query, &[], 10);
            assert_eq!(found(&unsent), ["EURJPY_PRO"], "{query}");
        }
        unsent.search("apple", &[], 10);
        assert_eq!(found(&unsent), ["AAPL_US"]);
        assert_eq!(unsent.hits()[0].symbol, "AAPL_US — Apple Inc, not EURJPY");
        unsent.search("eurj", &[], 2);
        assert_eq!(found(&unsent), ["EURJPY_PRO", "EURJPYX_PRO"]);
        unsent.search("", &[], 3);
        assert_eq!(found(&unsent).len(), 3);
        unsent.search("eurjpy", &[Kind::Pair], 10);
        assert_eq!(found(&unsent), ["EURJPY_PRO"]);
        assert_eq!(unsent.hits()[0].symbol, "EURJPY — Euro vs Yen");
        unsent.search("nothing like it", &[], 10);
        assert!(found(&unsent).is_empty());
    }

    #[test]
    fn nothing_is_offered_while_the_terminal_is_away() {
        let mut unsent = Unsent::default();
        unsent.refresh(broker(false));
        unsent.search("eurjpy", &[], 10);
        assert!(unsent.hits().is_empty() && !unsent.is_offered());
        assert!(unsent.out_of_reach());
        unsent.search("nothing like it", &[], 10);
        assert!(!unsent.out_of_reach());
    }

    #[test]
    fn a_symbol_asked_for_is_waited_for_and_not_asked_for_twice() {
        let source = DataSource::Custom;
        let gone = |kind| ProviderError::new(source, kind);
        let mut unsent = Unsent::default();
        unsent.refresh(Broker {
            ready: true,
            symbols: Arc::new(vec![symbol("BROKERWAIT.pro", "")]),
        });
        unsent.search("brokerwait", &[], 10);
        let hit = unsent.hits()[0].clone();
        assert_eq!(unsent.to_add(&hit), Some("BROKERWAIT.pro"));
        assert!(!is_on_its_way(source, "BROKERWAIT_PRO", &gone(ErrorKind::UnknownSymbol)));

        expect("BROKERWAIT_PRO");
        assert_eq!(unsent.to_add(&hit), None);
        assert!(unsent.is_missing(&hit), "it is listed until its series is there");
        assert!(is_on_its_way(source, "BROKERWAIT_PRO", &gone(ErrorKind::UnknownSymbol)));
        assert!(is_on_its_way(source, "BROKERWAIT_PRO", &gone(ErrorKind::NoData)));
        assert!(!is_on_its_way(source, "BROKERWAIT_PRO", &gone(ErrorKind::RateLimited)));
        assert!(awaited(DataSource::Binance, "BROKERWAIT_PRO").is_none());
        assert!(awaited(source, "BROKERWAIT_OTHER").is_none());
    }
}
