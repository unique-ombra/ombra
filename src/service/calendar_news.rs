//! Custom build: the economic calendar MetaTrader 5 writes for DegenView. The bridge
//! (`DegenViewFileBridge.mq5`) puts the MetaQuotes calendar of moderate and high importance in
//! `MQL5\Files`: `degenview_calendar.json` every minute (45 days back, 21 ahead, with the actual
//! values as they come out) and `degenview_calendar_history.json` once a day (the years before,
//! for replays and backtests of old dates). Both are read again on a worker whenever one changes;
//! a frame only ever takes the list read last. Their importance is ForexFactory's
//! ([`super::forex_factory`]), not MetaTrader's.

use crate::service::forex_factory;
use crate::service::metatrader;
use crate::service::work_queue::{self, Pending};
use degenview_market_core::lock::lock;
use serde::Deserialize;
use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// How often the files' dates are looked at.
const RECHECK: Duration = Duration::from_secs(5);

/// Importance as the bridge writes it.
pub const MODERATE: u8 = 2;
pub const HIGH: u8 = 3;

/// One news item as the bridge writes it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct News {
    /// MetaTrader's id of this release: the same in both files.
    #[serde(default)]
    pub id: u64,
    /// When it is out, UTC milliseconds.
    pub t: i64,
    /// The currency it moves.
    pub cur: String,
    /// The country it is of (`US`, `DE`), as MetaTrader writes it.
    #[serde(default)]
    pub cc: String,
    pub name: String,
    /// 2 moderate, 3 high.
    pub imp: u8,
    /// MetaTrader's time mode: 0 a set time, 1 all day, 2 no time given, 3 tentative.
    #[serde(default)]
    pub mode: i32,
    /// 1 better than expected for the currency, 2 worse, 0 not known.
    #[serde(default)]
    pub impact: i32,
    pub a: Option<String>,
    pub f: Option<String>,
    pub p: Option<String>,
}

impl News {
    pub fn is_high(&self) -> bool {
        self.imp >= HIGH
    }
}

#[derive(Deserialize)]
struct File {
    events: Vec<News>,
}

struct Cache {
    checked: Option<Instant>,
    /// The dates the list was read at: the live file's, the history's, ForexFactory's weeks'.
    modified: [Option<SystemTime>; 3],
    news: Arc<Vec<News>>,
    reading: Option<(Pending<Vec<News>>, [Option<SystemTime>; 3])>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| {
    Mutex::new(Cache {
        checked: None,
        modified: [None; 3],
        news: Arc::new(Vec::new()),
        reading: None,
    })
});

fn paths() -> Option<[PathBuf; 2]> {
    let dir = metatrader::latest(metatrader::files_dirs(), "degenview_calendar.json")?;
    Some([
        dir.join("degenview_calendar.json"),
        dir.join("degenview_calendar_history.json"),
    ])
}

/// Every news item, oldest first. Cheap: the files are looked at every few seconds and read on a
/// worker when they changed.
pub fn all() -> Arc<Vec<News>> {
    let mut cache = lock(&CACHE);
    if let Some((pending, modified)) = &mut cache.reading
        && let Some(news) = pending.poll_or(Vec::new)
    {
        let modified = *modified;
        cache.reading = None;
        if !news.is_empty() {
            cache.news = Arc::new(news);
        }
        cache.modified = modified;
    }
    if cache.reading.is_some() || cache.checked.is_some_and(|at| at.elapsed() < RECHECK) {
        return Arc::clone(&cache.news);
    }
    cache.checked = Some(Instant::now());
    forex_factory::refresh();
    let Some(paths) = paths() else {
        return Arc::clone(&cache.news);
    };
    let [live, history] = paths
        .clone()
        .map(|path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok());
    let modified = [live, history, forex_factory::modified()];
    if modified != cache.modified && (live.is_some() || history.is_some()) {
        let job = work_queue::ASSETS.start(None, move || read_all(&paths));
        cache.reading = Some((job, modified));
    }
    Arc::clone(&cache.news)
}

fn read_all(paths: &[PathBuf; 2]) -> Vec<News> {
    let lists = paths
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .filter_map(|bytes| parse(&bytes));
    let mut news = forex_factory::rated(merge(lists));
    for item in &mut news {
        item.name = in_english(&item.name);
    }
    news
}

/// Custom build: the releases' names in Italian, as MetaTrader set to it writes them, and in English.
static NAMES: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!("../../assets/news-names.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(italian, english)| (italian.trim(), english))
        .collect()
});

/// A release's `name` in English, whatever language MetaTrader wrote it in. One not known keeps its
/// own words.
pub fn in_english(name: &str) -> String {
    let name = name.trim();
    NAMES.get(name).map_or_else(|| name.to_owned(), |english| (*english).to_owned())
}

/// One list of the files' news, oldest first; a release in both (the history file overlaps the
/// live one by a few days) is kept once, as the live file has it.
fn merge(lists: impl IntoIterator<Item = Vec<News>>) -> Vec<News> {
    let mut news: Vec<News> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for list in lists {
        for item in list {
            if item.id == 0 || seen.insert(item.id) {
                news.push(item);
            }
        }
    }
    news.sort_by_key(|item| item.t);
    news
}

/// A file's news, whether it was written as UTF-8 (with or without a byte order mark) or as
/// UTF-16.
pub fn parse(bytes: &[u8]) -> Option<Vec<News>> {
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        String::from_utf8_lossy(bytes).into_owned()
    };
    serde_json::from_str::<File>(&text).ok().map(|file| file.events)
}

/// The currencies whose flags carry their own `&'static str`.
pub const KNOWN: [&str; 20] = [
    "USD", "EUR", "GBP", "JPY", "CHF", "AUD", "CAD", "NZD", "CNY", "BRL", "INR", "MXN", "SEK",
    "NOK", "ZAR", "KRW", "SGD", "HKD", "TRY", "PLN",
];

pub fn known(code: &str) -> Option<&'static str> {
    KNOWN.iter().copied().find(|known| *known == code)
}

/// The currencies whose news move `symbol`: both sides of a pair, the dollar for metals, oil,
/// US indices and crypto, the euro for European indices, and so on.
pub fn currencies(symbol: &str) -> Vec<&'static str> {
    let code = symbol
        .rsplit(':')
        .next()
        .unwrap_or(symbol)
        .trim()
        .to_ascii_uppercase();
    let code = code.split(['_', '.']).next().unwrap_or(&code).to_owned();
    if code.len() == 6 && code.is_ascii() {
        let (one, two) = (&code[..3], &code[3..]);
        let metal = |side: &str| matches!(side, "XAU" | "XAG" | "XPT" | "XPD");
        match (known(one), known(two)) {
            (Some(a), Some(b)) => return vec![a, b],
            (None, Some(b)) if metal(one) => return vec![b],
            _ => {}
        }
    }
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| code.starts_with(prefix));
    if starts(&["DE", "GER", "EU", "FR", "ES", "IT", "STOXX", "DAX"]) {
        vec!["EUR"]
    } else if starts(&["UK", "GB", "FTSE"]) {
        vec!["GBP"]
    } else if starts(&["JP", "NIKKEI"]) {
        vec!["JPY"]
    } else if starts(&["AU"]) && !code.starts_with("AUD") {
        vec!["AUD"]
    } else {
        vec!["USD"]
    }
}

/// The news of `symbol`'s currencies (moderate and high) out from `from_ms` to before `to_ms`,
/// oldest first. `news` is [`all`]'s list, sorted by time.
pub fn of_symbol_between<'a>(
    news: &'a [News],
    symbol: &str,
    from_ms: i64,
    to_ms: i64,
) -> impl Iterator<Item = &'a News> + 'a {
    let wanted = currencies(symbol);
    let start = news.partition_point(|item| item.t < from_ms);
    news[start..]
        .iter()
        .take_while(move |item| item.t < to_ms)
        .filter(move |item| item.imp >= MODERATE && wanted.contains(&item.cur.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, t: i64, cur: &str, imp: u8) -> News {
        News {
            id,
            t,
            cur: cur.to_owned(),
            cc: String::new(),
            name: format!("news {id}"),
            imp,
            mode: 0,
            impact: 0,
            a: None,
            f: None,
            p: None,
        }
    }

    #[test]
    fn a_pairs_news_are_both_of_its_currencies() {
        assert_eq!(currencies("CUSTOM:EURUSD_PRO"), vec!["EUR", "USD"]);
        assert_eq!(currencies("USDJPY"), vec!["USD", "JPY"]);
        assert_eq!(currencies("GOLD_PRO"), vec!["USD"]);
        assert_eq!(currencies("XAUUSD"), vec!["USD"]);
        assert_eq!(currencies("DE30_PRO"), vec!["EUR"]);
        assert_eq!(currencies("US100_PRO"), vec!["USD"]);
        assert_eq!(currencies("UK100"), vec!["GBP"]);
    }

    #[test]
    fn the_bridges_file_is_read_in_either_encoding() {
        let json = r#"{"generated":1,"events":[{"id":1,"t":1797600000000,"cur":"USD","cc":"US","name":"CPI m/m","imp":3,"mode":0,"impact":1,"a":"0.3%","f":"0.2%","p":null}]}"#;
        let utf8 = parse(json.as_bytes()).expect("utf-8");
        assert_eq!(utf8[0].name, "CPI m/m");
        assert_eq!(utf8[0].p, None);
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(json.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(parse(&utf16).expect("utf-16")[0].a.as_deref(), Some("0.3%"));
    }

    /// The history file overlaps the live one: a release in both is kept once, as the live file
    /// (read first) has it, and the whole list is in time order.
    #[test]
    fn names_written_in_italian_are_said_in_english() {
        assert_eq!(in_english("Libri Paga Non Agricoli"), "Nonfarm Payrolls");
        assert_eq!(in_english("Discorso di Bostic, Membro del FOMC "), "FOMC Member Bostic Speech");
        assert_eq!(in_english("CPI m/m"), "CPI m/m");
        assert_eq!(NAMES.len(), include_str!("../../assets/news-names.tsv").lines().count());
    }

    #[test]
    fn the_two_files_make_one_list_in_time_order() {
        let mut live = item(2, 200, "USD", 3);
        live.a = Some("0.3%".to_owned());
        let history = vec![item(1, 100, "EUR", 2), item(2, 200, "USD", 3)];
        let merged = merge([vec![live.clone(), item(3, 300, "GBP", 3)], history]);
        let ids: Vec<u64> = merged.iter().map(|news| news.id).collect();
        assert_eq!(ids, vec![1, 2, 3]);
        assert_eq!(merged[1], live);
    }

    #[test]
    fn a_symbols_news_are_its_currencies_in_the_span() {
        let news = vec![
            item(1, 100, "USD", 3),
            item(2, 150, "JPY", 3),
            item(3, 200, "GBP", 2),
            item(4, 250, "GBP", 1),
            item(5, 300, "USD", 2),
        ];
        let ids: Vec<u64> = of_symbol_between(&news, "CUSTOM:GBPUSD_PRO", 100, 300)
            .map(|news| news.id)
            .collect();
        assert_eq!(ids, vec![1, 3]);
    }
}
