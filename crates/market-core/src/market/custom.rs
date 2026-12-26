//! What the user's own markets are, as far as the rest of the app asks of a market.
//!
//! Every other source's facts are written in this crate. A user's are their own: the host publishes
//! them here when it loads or changes them, and the methods of [`crate::DataSource`] read them as
//! they read the tables of indices and futures. A code not published reads as a plain series: UTC
//! days, no volume, no currency, never stale.

use crate::DataSource;
use crate::market::bucket::Grid;
use crate::market::emblem::{self, Mark};
use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

/// The facts of one series.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomMarket {
    /// What its owner calls it (`GOLD Spot (XAUUSD)`), where that says more than its code.
    pub name: Option<String>,
    /// Where its bars are cut.
    pub grid: Grid,
    /// Decimal places to write; by the size of the value when absent.
    pub decimals: Option<u8>,
    /// The currency its values are money in; `None` where they are bare numbers.
    pub currency: Option<String>,
    /// What a script's `syminfo.type` reads.
    pub syminfo_kind: &'static str,
    /// Whether its bars carry traded amounts.
    pub has_volume: bool,
    /// How old its newest value may be and still read as current; `None`: it does not age.
    pub stale_after_secs: Option<u64>,
    /// Whether a value stands until the next one (figures, ticks, trades), rather than being of
    /// its own bar only.
    pub holds_value: bool,
    /// Whether its values are prices a strategy may simulate orders on.
    pub simulates_orders: bool,
    /// Whether a value can have been published after the time it describes.
    pub point_in_time: bool,
    /// The smallest step between two of its values, where it says one.
    pub min_tick: Option<f64>,
}

impl Default for CustomMarket {
    fn default() -> Self {
        Self {
            name: None,
            grid: Grid::Utc,
            decimals: None,
            currency: None,
            syminfo_kind: "custom",
            has_volume: false,
            stale_after_secs: None,
            holds_value: false,
            simulates_orders: false,
            point_in_time: false,
            min_tick: None,
        }
    }
}

static MARKETS: RwLock<BTreeMap<String, Arc<CustomMarket>>> = RwLock::new(BTreeMap::new());

/// The code of `symbol`, which may name one field of a series (`CPI.YOY`), as it is filed.
fn code_of(symbol: &str) -> String {
    let symbol = symbol.trim();
    symbol
        .split_once('.')
        .map_or(symbol, |(code, _)| code)
        .to_ascii_uppercase()
}

/// The broker's mark on the symbols of its main account, no part of the market's name.
const BROKER_SUFFIX: &str = "_PRO";

/// Custom build: what the series `symbol` names is written as. MetaTrader 5 (OANDA TMS) has
/// `EURUSD.pro`, filed here as `EURUSD_PRO`: it reads `EURUSD`. Only the writing changes: the code
/// stays what candles, drawings and alerts are filed under. Text after the code (` — EUR/USD`, or
/// the field of `CPI.YOY`) is kept.
pub fn shown(symbol: &str) -> String {
    let end = symbol
        .find(|c: char| c == '.' || c.is_whitespace())
        .unwrap_or(symbol.len());
    let (code, rest) = symbol.split_at(end);
    format!("{}{rest}", without_suffix(code).unwrap_or(code))
}

fn without_suffix(code: &str) -> Option<&str> {
    let cut = code.len().checked_sub(BROKER_SUFFIX.len())?;
    (cut > 0 && code.get(cut..)?.eq_ignore_ascii_case(BROKER_SUFFIX)).then(|| &code[..cut])
}

/// The code of the series that takes the place of `code` where both are there: they read the same,
/// and the broker keeps the one with its suffix up to date.
pub fn preferred(code: &str) -> Option<String> {
    without_suffix(code)
        .is_none()
        .then(|| format!("{}{BROKER_SUFFIX}", code.to_ascii_uppercase()))
}

/// Custom build: what kind of market a series is, read off the broker's way of naming it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Pair,
    /// A metal, oil, gas or a crop.
    Commodity,
    Index,
    Coin,
    Stock,
    Fund,
    /// Named like none of the broker's: the user's own.
    Other,
}

/// Crops, which have no emblem to be known by.
const CROPS: [&str; 6] = ["COCOA", "COFFEE", "COTTON", "SOYBEAN", "SUGAR", "WHEAT"];

pub fn kind(symbol: &str) -> Kind {
    let code = code_of(symbol);
    if code.ends_with("_CFD_ETF") {
        return Kind::Fund;
    }
    if code.contains("_CFD_") {
        return Kind::Stock;
    }
    if coin(&code).is_some() {
        return Kind::Coin;
    }
    if let Some(emblem) = emblem::of(DataSource::Custom, &code) {
        return match emblem.front {
            Mark::Currency(_) | Mark::Country(_) => Kind::Pair,
            Mark::Metal(_) | Mark::Energy => Kind::Commodity,
            Mark::Index(_) => Kind::Index,
        };
    }
    if CROPS.contains(&without_suffix(&code).unwrap_or(&code)) {
        return Kind::Commodity;
    }
    if find(&code).is_some_and(|market| market.syminfo_kind == "index") {
        return Kind::Index;
    }
    Kind::Other
}

/// Custom build: whether a series keeps the hours of the currency market, shut from Friday evening
/// to Sunday evening: the broker's pairs, metals, energy and indices do, its coins do not. The
/// shorter breaks of a day, which differ by market, are not told here.
pub fn rests_at_weekends(symbol: &str) -> bool {
    matches!(kind(symbol), Kind::Pair | Kind::Commodity | Kind::Index)
}

/// The coin a series of the broker's is of, by the ticker it goes by elsewhere: `BTC` for `BTCUSD`.
pub fn coin(symbol: &str) -> Option<String> {
    let code = code_of(symbol);
    let base = without_suffix(&code).unwrap_or(&code).strip_suffix("USD")?;
    if !(2..=6).contains(&base.len())
        || !base.bytes().all(|byte| byte.is_ascii_alphanumeric())
        || emblem::of(DataSource::Custom, &code).is_some()
    {
        return None;
    }
    Some(match base {
        "ARBI" => "ARB".to_owned(),
        "RNDR" => "RENDER".to_owned(),
        "MATIC" => "POL".to_owned(),
        _ => base.to_owned(),
    })
}

/// The ticker of the US share or fund a series of the broker's is on: `AAPL` for `AAPL_CFD_US`.
pub fn us_company(symbol: &str) -> Option<String> {
    let code = code_of(symbol);
    ["_CFD_US", "_CFD_ETF"]
        .iter()
        .find_map(|suffix| code.strip_suffix(suffix))
        .filter(|ticker| !ticker.is_empty())
        .map(str::to_owned)
}

/// Replaces what is known of every series: those left out are forgotten.
pub fn publish(markets: impl IntoIterator<Item = (String, CustomMarket)>) {
    let markets = markets
        .into_iter()
        .map(|(code, market)| (code_of(&code), Arc::new(market)))
        .collect();
    *MARKETS.write().unwrap_or_else(PoisonError::into_inner) = markets;
}

/// Adds or changes what is known of one series.
pub fn set(code: &str, market: CustomMarket) {
    MARKETS
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(code_of(code), Arc::new(market));
}

/// What is known of the series `symbol` names.
pub fn find(symbol: &str) -> Option<Arc<CustomMarket>> {
    MARKETS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&code_of(symbol))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Timeframe;

    #[test]
    fn the_brokers_suffix_is_not_written() {
        for (symbol, written) in [
            ("EURUSD_PRO", "EURUSD"),
            ("gold_pro", "gold"),
            ("GOLD_PRO — GOLD Spot (XAUUSD)", "GOLD — GOLD Spot (XAUUSD)"),
            ("DEPTH_PRO.BID", "DEPTH.BID"),
            ("COPPER_US_PRO", "COPPER_US"),
            ("BTCUSD", "BTCUSD"),
            ("_PRO", "_PRO"),
            ("MY_PRODUCTION", "MY_PRODUCTION"),
            ("caffè", "caffè"),
        ] {
            assert_eq!(shown(symbol), written);
        }
        let custom = DataSource::Custom;
        assert_eq!(custom.display_symbol("eurusd_pro"), "EURUSD");
        assert!(!custom.same_id("EURUSD_PRO", "EURUSD"), "still two series");
        assert_eq!(preferred("eurusd").as_deref(), Some("EURUSD_PRO"));
        assert_eq!(preferred("EURUSD_PRO"), None);
    }

    #[test]
    fn a_series_is_of_the_kind_its_name_says() {
        for (code, expected) in [
            ("EURUSD_PRO", Kind::Pair),
            ("USDRON", Kind::Pair),
            ("GBPGBX", Kind::Pair),
            ("GBXUSD", Kind::Pair),
            ("GOLD_PRO", Kind::Commodity),
            ("XPTUSD_PRO", Kind::Commodity),
            ("OILWTI_PRO", Kind::Commodity),
            ("COPPER_US_PRO", Kind::Commodity),
            ("WHEAT_PRO", Kind::Commodity),
            ("US2000_PRO", Kind::Index),
            ("PL20_PRO", Kind::Index),
            ("BTCUSD", Kind::Coin),
            ("ARBIUSD", Kind::Coin),
            ("AAPL_CFD_US", Kind::Stock),
            ("AZN_CFD_UK", Kind::Stock),
            ("SPY_CFD_ETF", Kind::Fund),
            ("CPI", Kind::Other),
        ] {
            assert_eq!(kind(code), expected, "{code}");
        }
        assert_eq!(coin("BTCUSD").as_deref(), Some("BTC"));
        assert_eq!(coin("ARBIUSD").as_deref(), Some("ARB"));
        assert_eq!(coin("EURUSD"), None);
        assert_eq!(us_company("SPY_CFD_ETF").as_deref(), Some("SPY"));
        assert_eq!(us_company("AZN_CFD_UK"), None);
    }

    #[test]
    fn a_series_answers_as_a_market_with_what_was_published_of_it() {
        let custom = DataSource::Custom;
        // Codes of this test's own: the table is shared by every test of the process.
        set(
            "core_priced",
            CustomMarket {
                decimals: Some(3),
                currency: Some("EUR".to_owned()),
                syminfo_kind: "index",
                has_volume: true,
                grid: Grid::UsEquities,
                ..CustomMarket::default()
            },
        );
        for symbol in ["CORE_PRICED", "core_priced.bid"] {
            assert_eq!(custom.quoted_decimals(symbol), Some(3), "{symbol}");
            assert_eq!(custom.price_currency(symbol), "EUR");
            assert_eq!(custom.written_currency(symbol).as_deref(), Some("EUR"));
            assert_eq!(custom.syminfo_kind(symbol), "index");
            assert!(custom.is_index(symbol));
            assert!(custom.provides_volume(symbol, Timeframe::HOUR_1));
            assert_eq!(custom.market_grid(symbol), Grid::UsEquities);
            // It keeps the stock session without being a stock.
            assert!(!custom.is_stock(symbol));
            assert!(!custom.has_extended_hours(symbol));
            assert!(!custom.bars_are_settled(
                symbol,
                crate::market::session::SessionMode::Regular,
                0
            ));
        }
    }

    #[test]
    fn a_series_nobody_described_is_a_bare_number() {
        let custom = DataSource::Custom;
        let symbol = "CORE_UNKNOWN";
        assert_eq!(find(symbol), None);
        assert_eq!(custom.market_grid(symbol), Grid::Utc);
        assert_eq!(custom.written_currency(symbol), None);
        assert_eq!(custom.price_currency(symbol), "");
        assert_eq!(custom.syminfo_kind(symbol), "custom");
        assert!(!custom.provides_volume(symbol, Timeframe::HOUR_1));
        assert!(!custom.has_tradable_price());
        assert!(custom.takes_indicators());
    }
}
