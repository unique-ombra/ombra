//! Custom build: the market of MetaTrader 5's broker for a TradingView symbol. Currencies, metals,
//! oil and indices are charted from there, and every TradingView broker writes them its own way:
//! `OANDA:XAUUSD`, `TVC:GOLD` and the terminal's `GOLD.pro` are one market. Crypto is not looked
//! for here: it comes from the exchanges.

use crate::model::tradingview::TvSymbol;
use crate::service::discovery::broker::result_of;
use crate::service::metatrader_bridge::BrokerSymbol;
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use degenview_market_core::market::custom::{Kind, kind, us_company};

/// The names of one market, ours and other brokers'.
const ALIASES: [&[&str]; 21] = [
    &["GOLD", "XAUUSD", "GOLDUSD"],
    &["SILVER", "XAGUSD", "SILVERUSD"],
    &["XPTUSD", "PLATINUM"],
    &["XPDUSD", "PALLADIUM"],
    &["COPPER", "XCUUSD", "COPPERUSD"],
    &["OILWTI", "USOIL", "WTICOUSD", "WTI", "XTIUSD", "USOILUSD", "USCRUDE", "CRUDEOIL", "CL"],
    &["OILBRNT", "UKOIL", "BCOUSD", "BRENT", "XBRUSD", "UKOILUSD", "OILBRENT"],
    &["NATGAS", "NATGASUSD", "XNGUSD", "NGAS", "NATURALGAS"],
    &[
        "US100", "NAS100", "NAS100USD", "NDQ100", "NDQ", "NDX", "USTEC", "USTECH100", "NQ100",
        "NASDAQ100", "US100USD", "UT100", "TECH100",
    ],
    &["US30", "US30USD", "DJI", "DJ30", "WS30", "DOW30", "USA30", "WALLSTREET30"],
    &["US500", "SPX500", "SPX500USD", "SPX", "SP500", "US500USD", "USA500"],
    &["US2000", "US2000USD", "RUT", "RUSSELL2000", "USSMALLCAP2000"],
    &["DE30", "DE40", "GER30", "GER40", "DAX", "DAX40", "DEU40", "DE30EUR", "DE40EUR", "GER40EUR"],
    &["GB100", "UK100", "UK100GBP", "UKX", "FTSE100", "UK100GBX"],
    &["FR40", "FRA40", "CAC40", "FR40EUR", "PX1", "F40"],
    &["EU50", "EUSTX50", "STOXX50", "SX5E", "ESTX50", "EU50EUR", "EUROSTOXX50"],
    &["JP225", "JPN225", "NI225", "JP225USD", "JP225YJPY", "NIKKEI225", "J225"],
    &["AU200", "AUS200", "XJO", "AU200AUD", "ASX200"],
    &["ES35", "ESP35", "SPAIN35", "IBEX35", "ES35EUR", "SPA35"],
    &["CH20", "SWI20", "SMI", "CH20CHF", "SMI20"],
    &["PL20", "WIG20", "POL20"],
];

/// Names that are also shares or funds on the exchanges below: `NYSE:GOLD` is a miner.
const WORDS: [&str; 12] = [
    "GOLD", "SILVER", "COPPER", "PLATINUM", "PALLADIUM", "WTI", "CL", "BRENT", "NDQ", "CRUDEOIL",
    "USCRUDE", "NGAS",
];

const SHARE_EXCHANGES: [&str; 27] = [
    "AMEX", "ASX", "AQUIS", "BME", "BSE", "CBOE", "DUS", "EURONEXT", "FWB", "GETTEX", "HKEX",
    "JSE", "KRX", "LSE", "LSIN", "MIL", "MOEX", "NEO", "NSE", "OTC", "SIX", "SWB", "TRADEGATE",
    "TSE", "TSX", "TSXV", "XETR",
];

/// The indices TradingView files under a stock exchange.
const EXCHANGE_INDICES: [&str; 4] = ["NDX", "DJI", "SPX", "RUT"];

/// A symbol of the broker's as it is compared: `US100` for `US100.pro` and for `US100.cash`.
fn base(symbol: &BrokerSymbol) -> String {
    let end = symbol
        .broker
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(symbol.broker.len());
    symbol.broker[..end].to_ascii_uppercase()
}

fn is_one_market(ours: &str, theirs: &str) -> bool {
    ours == theirs
        || ALIASES
            .iter()
            .any(|names| names.contains(&ours) && names.contains(&theirs))
}

/// The broker's symbols named or described as `query`, best first, for a pick by hand.
pub fn search(query: &str, symbols: &[BrokerSymbol]) -> Vec<SearchResult> {
    let query = query.trim().to_uppercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, bool, &BrokerSymbol)> = symbols
        .iter()
        .filter_map(|symbol| {
            let name = base(symbol);
            let tier = if is_one_market(&name, &query) {
                0
            } else if name.starts_with(&query) {
                1
            } else if name.contains(&query) || symbol.name.to_uppercase().contains(&query) {
                2
            } else {
                return None;
            };
            Some((tier, !symbol.broker.to_ascii_lowercase().ends_with(".pro"), symbol))
        })
        .collect();
    found.sort_by_key(|(tier, minor, _)| (*tier, *minor));
    (found.into_iter().take(40))
        .map(|(_, _, symbol)| result_of(symbol))
        .collect()
}

/// The broker's symbol for `tv`, if it has the market.
pub fn market<'a>(tv: &TvSymbol, symbols: &'a [BrokerSymbol]) -> Option<&'a BrokerSymbol> {
    if tv.is_expression() || tv.is_derivative() {
        return None;
    }
    // Other ways to write a name are not a pair's: `NAS100_USD`, `US-30`.
    let ticker: String = (tv.ticker().chars())
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let us_share = tv.source() == Some(DataSource::Alpaca);
    if us_share && !EXCHANGE_INDICES.contains(&ticker.as_str()) {
        return symbols
            .iter()
            .find(|symbol| us_company(&symbol.code).as_deref() == Some(tv.ticker()));
    }
    // An exchange the app has itself keeps its own markets.
    if !us_share && tv.source().is_some_and(|source| !source.is_forex()) {
        return None;
    }
    if WORDS.contains(&ticker.as_str()) && SHARE_EXCHANGES.contains(&tv.exchange()) {
        return None;
    }
    symbols
        .iter()
        .filter(|symbol| is_one_market(&base(symbol), &ticker))
        .filter(|symbol| !matches!(kind(&symbol.code), Kind::Coin | Kind::Stock | Kind::Fund))
        // Of several, the broker's main account's, which is also the one sent.
        .min_by_key(|symbol| {
            (
                !symbol.broker.to_ascii_lowercase().ends_with(".pro"),
                !symbol.sent,
                symbol.broker.len(),
            )
        })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn listed(broker: &str) -> BrokerSymbol {
        BrokerSymbol {
            broker: broker.to_owned(),
            code: broker.replace(['.', '-'], "_").to_uppercase(),
            name: String::new(),
            path: String::new(),
            sent: true,
        }
    }

    fn found(tv: &str) -> Option<String> {
        let symbols = [
            "EURUSD", "EURUSD.pro", "CADJPY.pro", "GOLD", "GOLD.pro", "SILVER.pro", "US100.pro",
            "US30.pro", "US500.pro", "DE30.pro", "OILWTI.pro", "COPPER-US.pro", "XPTUSD.pro",
            "BTCUSD", "NVDA_CFD.US", "GOLD_CFD.US", "SPY_CFD.ETF",
        ]
        .map(listed);
        market(&TvSymbol::read(tv).unwrap(), &symbols).map(|symbol| symbol.broker.clone())
    }

    #[test]
    fn every_brokers_name_finds_the_terminals_market() {
        for (tv, broker) in [
            ("FX:EURUSD", "EURUSD.pro"),
            ("OANDA:EURUSD", "EURUSD.pro"),
            ("FX_IDC:CADJPY", "CADJPY.pro"),
            ("TVC:GOLD", "GOLD.pro"),
            ("VANTAGE:XAUUSD", "GOLD.pro"),
            ("FX:XAGUSD", "SILVER.pro"),
            ("OANDA:XPTUSD", "XPTUSD.pro"),
            ("OANDA:XCUUSD", "COPPER-US.pro"),
            ("OANDA:NAS100USD", "US100.pro"),
            ("EIGHTCAP:NDQ100", "US100.pro"),
            ("NASDAQ:NDX", "US100.pro"),
            ("FX:US30", "US30.pro"),
            ("CAPITALCOM:SPX500", "US500.pro"),
            ("FOREXCOM:GER40", "DE30.pro"),
            ("XETR:DAX", "DE30.pro"),
            ("FX:USOIL", "OILWTI.pro"),
            ("NASDAQ:NVDA", "NVDA_CFD.US"),
            ("AMEX:SPY", "SPY_CFD.ETF"),
            // The miner, not the metal.
            ("NYSE:GOLD", "GOLD_CFD.US"),
        ] {
            assert_eq!(found(tv).as_deref(), Some(broker), "{tv}");
        }
    }

    #[test]
    fn crypto_futures_and_what_the_broker_lacks_are_not_its_markets() {
        for tv in [
            "BITSTAMP:BTCUSD",
            "CRYPTO:BTCUSD",
            "KRAKEN:EURUSD",
            "CME_MINI:NQ1!",
            "ASX:GOLD",
            "FX_IDC:EURRUB",
            "TVC:DXY",
            "FX:EURUSD/FX:GBPUSD",
        ] {
            assert_eq!(found(tv), None, "{tv}");
        }
        assert!(market(&TvSymbol::read("FX:EURUSD").unwrap(), &[]).is_none());
    }

    #[test]
    fn a_pick_by_hand_finds_any_name_of_a_market() {
        let symbols = ["GOLD_CFD.US", "EURUSD.pro", "GOLD.pro"].map(listed);
        let found = |query: &str| -> Vec<String> {
            (search(query, &symbols).into_iter())
                .map(|result| result.full_symbol)
                .collect()
        };
        assert_eq!(found("xauusd"), ["GOLD_PRO", "GOLD_CFD_US"]);
        assert_eq!(found("eur"), ["EURUSD_PRO"]);
        assert!(found(" ").is_empty());
    }
}
