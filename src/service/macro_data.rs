//! Custom build: the interest rates and inflation behind a market, for the line under the chart's
//! header ([`crate::ui::chart::card`]).
//!
//! Two kinds of source, all free and without a key. MetaTrader's calendar ([`calendar_news`]) says
//! each decision and release within a minute, and what was known at any past date, which a replay
//! needs. The official files fill what it lacks (it misses some Australian decisions): the BIS's
//! policy rates, inflation from the OECD, Eurostat and the Swiss National Bank, and the US
//! Treasury's real yield. They are fetched every few hours on a worker and kept on disk.
//!
//! A figure that no source has, or that is older than the last decision, is `None`: the line says
//! it is not available and never guesses.

use super::calendar_news::{self, News};
use super::net::agent::FollowingAgent;
use degenview_market_core::lock::lock;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;
/// How often the official files are fetched, and how soon after a source that failed.
const REFRESH_MS: i64 = 6 * 60 * MINUTE;
const RETRY: Duration = Duration::from_secs(15 * 60);
/// The BIS's table unpacked is about 6 MB.
const MAX_BODY: u64 = 32 * 1024 * 1024;
/// How long the calendar may take to say a figure that is just out; until then the one before
/// stands.
const LATE: i64 = 60 * MINUTE;

/// How long after a decision its rate is surely in force: the ECB's applies from the next
/// Wednesday, and the BIS's table still has the old one until then.
const IN_FORCE: i64 = 7 * DAY;

const BIS: &str = "https://data.bis.org/static/bulk/WS_CBPOL_csv_col.zip";
const OECD: &str = "https://sdmx.oecd.org/public/rest/data/OECD.SDD.TPS,DSD_PRICES@DF_PRICES_ALL,1.0/USA+GBR+AUS.M.N.CPI.PA._T.N.GY?format=csv&startPeriod=";
const EUROSTAT: &str = "https://ec.europa.eu/eurostat/api/dissemination/statistics/1.0/data/prc_hicp_minr?geo=EA&coicop18=TOTAL&unit=RCH_A&lastTimePeriod=1";
const SNB: &str = "https://data.snb.ch/api/cube/plkopr/data/csv/en?fromDate=";

/// What a country is called on the line and in the sources.
struct Country {
    currency: &'static str,
    /// MetaTrader's country of the currency's own figures.
    cc: &'static str,
    /// The BIS's code.
    bis: &'static str,
    bank: &'static str,
    adjective: &'static str,
}

const COUNTRIES: [Country; 6] = [
    country("USD", "US", "US", "Fed", "USA"),
    country("EUR", "EU", "XM", "BCE", "euro"),
    country("GBP", "GB", "GB", "BoE", "UK"),
    country("JPY", "JP", "JP", "BoJ", "Giappone"),
    country("CHF", "CH", "CH", "BNS", "Svizzera"),
    country("AUD", "AU", "AU", "RBA", "Australia"),
];

const fn country(
    currency: &'static str,
    cc: &'static str,
    bis: &'static str,
    bank: &'static str,
    adjective: &'static str,
) -> Country {
    Country {
        currency,
        cc,
        bis,
        bank,
        adjective,
    }
}

fn country_of(currency: &str) -> Option<&'static Country> {
    COUNTRIES.iter().find(|country| country.currency == currency)
}

/// The sides of a market the line is shown for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Market {
    Pair(&'static str, &'static str),
    /// Gold and the dollar index: the dollar's own figures.
    Dollar,
}

/// The market of `symbol`, whatever its broker adds to the name. `None` for one the line has
/// nothing to say about.
pub fn market(symbol: &str) -> Option<Market> {
    let code = symbol.rsplit(':').next()?.trim().to_ascii_uppercase();
    let code = code.split(['_', '.']).next()?;
    match code {
        "XAUUSD" | "GOLD" | "DXY" | "USDX" | "DX" => Some(Market::Dollar),
        _ if code.len() == 6 && code.is_ascii() => Some(Market::Pair(
            country_of(&code[..3])?.currency,
            country_of(&code[3..])?.currency,
        )),
        _ => None,
    }
}

/// What the line says.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub market: Market,
    /// The policy rate and the yearly inflation of each side, in percent.
    pub rates: [Option<f64>; 2],
    pub inflation: [Option<f64>; 2],
    /// The US ten-year yield after inflation.
    pub real_yield: Option<f64>,
    /// The next release that matters for the market, and when.
    pub next: Option<(String, i64)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Figure {
    Rate,
    Inflation,
    Unemployment,
}

/// Which figure of its currency a calendar item is, in MetaTrader's Italian or English.
fn figure(item: &News) -> Option<Figure> {
    let country = country_of(&item.cur)?;
    if item.cc != country.cc {
        return None;
    }
    let name = item.name.trim().to_lowercase();
    let decision = (name.contains("decisione") && name.contains("tass"))
        || (name.contains("decision") && name.contains("rate"));
    if decision {
        // The ECB decides three rates at once; the deposit one is its policy rate.
        return (item.cur != "EUR" || name.contains("deposit")).then_some(Figure::Rate);
    }
    let inflation = match country.currency {
        "JPY" => ["cpi core a/a", "core cpi y/y"].contains(&name.as_str()),
        // MetaTrader has the monthly change alone.
        "CHF" => ["ipc m/m", "cpi m/m"].contains(&name.as_str()),
        _ => ["ipc a/a", "cpi y/y"].contains(&name.as_str()),
    };
    if inflation {
        return Some(Figure::Inflation);
    }
    ["tasso di disoccupazione", "unemployment rate"]
        .contains(&name.as_str())
        .then_some(Figure::Unemployment)
}

fn percent(text: &str) -> Option<f64> {
    text.trim().trim_end_matches('%').trim().parse().ok()
}

/// What the calendar knows of a figure at `now_ms`: its value, or that the latest release has none.
struct Known {
    value: Option<f64>,
    /// When the release that decides it was.
    at: Option<i64>,
}

fn from_calendar(news: &[News], currency: &str, wanted: Figure, now_ms: i64) -> Known {
    let end = news.partition_point(|item| item.t <= now_ms);
    let mut at = None;
    // Inflation comes monthly and decisions every six weeks; what is much older says nothing.
    let oldest = now_ms - 150 * DAY;
    for item in news[..end].iter().rev().take_while(|item| item.t >= oldest) {
        if item.cur != currency || figure(item) != Some(wanted) {
            continue;
        }
        if let Some(value) = item.a.as_deref().and_then(percent) {
            return Known {
                value: Some(value),
                at: Some(item.t),
            };
        }
        if now_ms - item.t > LATE {
            at = Some(item.t);
            break;
        }
    }
    Known { value: None, at }
}

/// One official figure and the day (or the first of the month) it is of.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct Dated {
    #[serde(with = "written_day")]
    day: Date,
    value: f64,
}

impl Dated {
    fn no_older_than(self, days: i64, now_ms: i64) -> Option<f64> {
        (now_ms - start_ms(self.day)? <= days * DAY).then_some(self.value)
    }
}

fn start_ms(day: Date) -> Option<i64> {
    let midnight = day.to_datetime(jiff::civil::Time::midnight());
    let at = jiff::tz::TimeZone::UTC.to_timestamp(midnight).ok()?;
    Some(at.as_millisecond())
}

/// A day on disk, as `2026-12-25`.
mod written_day {
    use super::Date;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(day: &Date, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(day)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Date, D::Error> {
        String::deserialize(from)?.parse().map_err(D::Error::custom)
    }
}

/// The official figures, as kept on disk.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Official {
    /// By currency.
    rates: HashMap<String, Dated>,
    inflation: HashMap<String, Dated>,
    real_yield: Option<Dated>,
    /// When each source last answered.
    fetched: HashMap<String, i64>,
}

fn rate(news: &[News], official: Option<&Official>, currency: &str, now_ms: i64) -> Option<f64> {
    let known = from_calendar(news, currency, Figure::Rate, now_ms);
    if let Some(value) = known.value {
        // MetaTrader writes the Bank of Japan's quarters with one decimal: 1.3% is 1.25%.
        return Some(if currency == "JPY" && value >= 0.2 {
            (value * 4.0).round() / 4.0
        } else {
            value
        });
    }
    let kept = official?.rates.get(currency)?;
    // The rate the last decision left. Without knowing when that was, a file days old cannot say.
    (start_ms(kept.day)? >= known.at? + IN_FORCE).then_some(kept.value)
}

fn inflation(
    news: &[News],
    official: Option<&Official>,
    currency: &str,
    now_ms: i64,
) -> Option<f64> {
    // Switzerland's is monthly there, Australia's the quarter's.
    let yearly = !matches!(currency, "CHF" | "AUD");
    let known = yearly.then(|| from_calendar(news, currency, Figure::Inflation, now_ms).value);
    known.flatten().or_else(|| {
        let kept = official?.inflation.get(currency)?;
        kept.no_older_than(100, now_ms)
    })
}

fn next(news: &[News], market: Market, now_ms: i64) -> Option<(String, i64)> {
    let wanted = |currency: &str| match market {
        Market::Pair(one, two) => currency == one || currency == two,
        Market::Dollar => currency == "USD",
    };
    let start = news.partition_point(|item| item.t <= now_ms);
    news[start..]
        .iter()
        .filter(|item| wanted(&item.cur))
        .find_map(|item| {
            let country = country_of(&item.cur)?;
            let name = match figure(item)? {
                Figure::Rate => format!("tasso {}", country.bank),
                Figure::Inflation => format!("inflazione {}", country.adjective),
                Figure::Unemployment => format!("disoccupazione {}", country.adjective),
            };
            Some((name, item.t))
        })
}

/// The figures of `market` at `now_ms`. `official` is `None` for a past date, whose figures only
/// the calendar has: today's would tell a replay its future.
fn summarize(
    news: &[News],
    official: Option<&Official>,
    market: Market,
    now_ms: i64,
) -> Option<Summary> {
    let sides = match market {
        Market::Pair(one, two) => [Some(one), Some(two)],
        Market::Dollar => [Some("USD"), None],
    };
    let rates = sides.map(|side| rate(news, official, side?, now_ms));
    let inflation = sides.map(|side| inflation(news, official, side?, now_ms));
    // Before anything has been read there is no line, rather than one that says nothing.
    if rates.iter().chain(&inflation).all(Option::is_none) {
        return None;
    }
    Some(Summary {
        market,
        rates,
        inflation,
        real_yield: official
            .and_then(|official| official.real_yield)
            .and_then(|kept| kept.no_older_than(10, now_ms)),
        next: next(news, market, now_ms),
    })
}

struct State {
    official: Arc<Official>,
    read: bool,
    next_try: Option<Instant>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State {
        official: Arc::new(Official::default()),
        read: false,
        next_try: None,
    })
});

struct Kept {
    news: Arc<Vec<News>>,
    official: Arc<Official>,
    market: Market,
    minute: i64,
    replay: bool,
    summary: Option<Arc<Summary>>,
}

/// The line of `symbol` at `now_ms`, the chart's present; `replay` when that is a past one. Cheap
/// on every frame: worked out again once a minute or when a source brings something.
pub fn of_symbol(symbol: &str, now_ms: i64, replay: bool) -> Option<Arc<Summary>> {
    static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
    let market = market(symbol)?;
    let news = calendar_news::all();
    let official = official();
    let minute = now_ms.div_euclid(MINUTE);
    let mut kept = lock(&KEPT);
    kept.retain(|entry| Arc::ptr_eq(&entry.news, &news) && Arc::ptr_eq(&entry.official, &official));
    if let Some(entry) = kept.iter().find(|entry| {
        entry.market == market && entry.minute == minute && entry.replay == replay
    }) {
        return entry.summary.clone();
    }
    let summary = summarize(&news, (!replay).then_some(&*official), market, now_ms).map(Arc::new);
    if kept.len() >= 16 {
        kept.remove(0);
    }
    kept.push(Kept {
        news,
        official,
        market,
        minute,
        replay,
        summary: summary.clone(),
    });
    summary
}

// MARK: The official files

fn file() -> Option<PathBuf> {
    // A test never reads the person's figures nor the network.
    if cfg!(test) {
        return None;
    }
    Some(crate::paths::data_dir()?.join("Macro").join("official.json"))
}

/// The figures kept, asking for new ones on a worker when they are due.
fn official() -> Arc<Official> {
    let mut state = lock(&STATE);
    let Some(file) = file() else {
        return Arc::clone(&state.official);
    };
    if state.next_try.is_none_or(|at| Instant::now() >= at) {
        state.next_try = Some(Instant::now() + RETRY);
        let read = std::mem::replace(&mut state.read, true);
        let known = Arc::clone(&state.official);
        std::thread::spawn(move || {
            let mut official = if read {
                (*known).clone()
            } else {
                std::fs::read(&file)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or_default()
            };
            lock(&STATE).official = Arc::new(official.clone());
            if official.refresh(crate::clock::now_ms()) {
                save(&file, &official);
                lock(&STATE).official = Arc::new(official);
            }
        });
    }
    Arc::clone(&state.official)
}

fn save(file: &std::path::Path, official: &Official) -> Option<()> {
    std::fs::create_dir_all(file.parent()?).ok()?;
    let part = file.with_extension("part");
    std::fs::write(&part, serde_json::to_vec(official).ok()?).ok()?;
    std::fs::rename(part, file).ok()
}

static AGENT: LazyLock<FollowingAgent> = LazyLock::new(|| {
    FollowingAgent::new(|config| config.timeout_global(Some(Duration::from_secs(40))))
});

fn get(url: &str) -> Option<Vec<u8>> {
    AGENT
        .get_following(url, &[])
        .ok()?
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .ok()
}

fn get_text(url: &str) -> Option<String> {
    Some(String::from_utf8_lossy(&get(url)?).into_owned())
}

impl Official {
    /// Asks the sources that are due. One that fails keeps what it said before and is asked again
    /// at the next turn. Whether anything new was read.
    fn refresh(&mut self, now_ms: i64) -> bool {
        let Ok(now) = jiff::Timestamp::from_millisecond(now_ms) else {
            return false;
        };
        let today = jiff::tz::TimeZone::UTC.to_datetime(now).date();
        let since = today
            .checked_sub(jiff::ToSpan::months(5))
            .map_or_else(|_| "2026-01".to_owned(), |day| day.strftime("%Y-%m").to_string());
        let mut any = false;
        let mut source = |name: &str, this: &mut Self, read: &dyn Fn(&mut Self) -> Option<()>| {
            let due = this
                .fetched
                .get(name)
                .is_none_or(|at| !(0..REFRESH_MS).contains(&(now_ms - at)));
            if due && read(this).is_some() {
                this.fetched.insert(name.to_owned(), now_ms);
                any = true;
            }
        };
        source("bis", self, &|this| {
            let rates = parse_bis(&unzip_first(&get(BIS)?)?)?;
            this.rates.extend(rates);
            Some(())
        });
        source("oecd", self, &|this| {
            let list = parse_oecd(&get_text(&format!("{OECD}{since}"))?)?;
            this.inflation.extend(list);
            Some(())
        });
        source("eurostat", self, &|this| {
            let value = parse_eurostat(&get(EUROSTAT)?)?;
            this.inflation.insert("EUR".to_owned(), value);
            Some(())
        });
        source("snb", self, &|this| {
            let value = parse_snb(&get_text(&format!("{SNB}{since}"))?)?;
            this.inflation.insert("CHF".to_owned(), value);
            Some(())
        });
        source("treasury", self, &|this| {
            // A new year's file is empty until its first working day.
            let year = today.year();
            let value = [year, year - 1]
                .into_iter()
                .find_map(|year| parse_treasury(&get_text(&treasury(year))?))?;
            this.real_yield = Some(value);
            Some(())
        });
        any
    }
}

fn treasury(year: i16) -> String {
    format!(
        "https://home.treasury.gov/resource-center/data-chart-center/interest-rates/daily-treasury-rates.csv/{year}/all?type=daily_treasury_real_yield_curve&field_tdr_date_value={year}&page&_format=csv"
    )
}

/// The first file of a zip. The BIS's holds one, deflated, whose stream says itself where it ends.
fn unzip_first(zip: &[u8]) -> Option<String> {
    let word = |at: usize| Some(usize::from(u16::from_le_bytes([*zip.get(at)?, *zip.get(at + 1)?])));
    if !zip.starts_with(b"PK\x03\x04") || word(8)? != 8 {
        return None;
    }
    let data = zip.get(30 + word(26)? + word(28)?..)?;
    let mut text = Vec::new();
    flate2::read::DeflateDecoder::new(data)
        .take(MAX_BODY)
        .read_to_end(&mut text)
        .ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// The fields of a CSV line, whose quoted ones may hold commas.
fn fields(line: &str) -> Vec<&str> {
    let mut quoted = false;
    line.trim_end_matches('\r')
        .split(|c| {
            quoted ^= c == '"';
            c == ',' && !quoted
        })
        .map(|field| field.trim_matches('"'))
        .collect()
}

/// The BIS's daily policy rates: a line per country, a column per day.
fn parse_bis(text: &str) -> Option<HashMap<String, Dated>> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let header = fields(lines.next()?);
    let column = |name: &str| header.iter().position(|field| *field == name);
    let (freq, area) = (column("FREQ")?, column("REF_AREA")?);
    let rates: HashMap<String, Dated> = lines
        .map(fields)
        .filter(|row| row.get(freq) == Some(&"D"))
        .filter_map(|row| {
            let code = *row.get(area)?;
            let country = COUNTRIES.iter().find(|country| country.bis == code)?;
            let (day, value) = header.iter().zip(&row).rev().find_map(|(day, value)| {
                let value: f64 = value.parse().ok().filter(|value: &f64| value.is_finite())?;
                Some((day.parse::<Date>().ok()?, value))
            })?;
            // The BIS gives the middle of the Fed's range, which is a quarter wide; its top is
            // the rate everyone quotes.
            let value = if code == "US" { value + 0.125 } else { value };
            Some((country.currency.to_owned(), Dated { day, value }))
        })
        .collect();
    (!rates.is_empty()).then_some(rates)
}

fn month(text: &str) -> Option<Date> {
    format!("{text}-01").parse().ok()
}

fn parse_oecd(text: &str) -> Option<HashMap<String, Dated>> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let header = fields(lines.next()?);
    let column = |name: &str| header.iter().position(|field| *field == name);
    let (area, period, value) = (
        column("REF_AREA")?,
        column("TIME_PERIOD")?,
        column("OBS_VALUE")?,
    );
    let mut latest: HashMap<String, Dated> = HashMap::new();
    for row in lines.map(fields) {
        let currency = match row.get(area) {
            Some(&"USA") => "USD",
            Some(&"GBR") => "GBP",
            Some(&"AUS") => "AUD",
            _ => continue,
        };
        let (Some(day), Some(value)) = (
            row.get(period).and_then(|text| month(text)),
            row.get(value).and_then(|text| text.parse().ok()),
        ) else {
            continue;
        };
        if latest.get(currency).is_none_or(|kept| kept.day < day) {
            latest.insert(currency.to_owned(), Dated { day, value });
        }
    }
    (!latest.is_empty()).then_some(latest)
}

fn parse_eurostat(bytes: &[u8]) -> Option<Dated> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let months = json.pointer("/dimension/time/category/index")?.as_object()?;
    let (text, at) = months.iter().max_by_key(|(month, _)| month.as_str())?;
    let value = json.get("value")?.get(at.as_u64()?.to_string())?.as_f64()?;
    Some(Dated {
        day: month(text)?,
        value,
    })
}

/// Of the Swiss National Bank's price table, `VVP`: the change on the same month a year before.
fn parse_snb(text: &str) -> Option<Dated> {
    text.lines()
        .filter_map(|line| {
            let mut row = line.trim().split(';').map(|field| field.trim_matches('"'));
            let day = month(row.next()?)?;
            (row.next()? == "VVP").then_some(())?;
            Some(Dated {
                day,
                value: row.next()?.parse().ok()?,
            })
        })
        .max_by_key(|dated| dated.day)
}

fn parse_treasury(text: &str) -> Option<Dated> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let ten = fields(lines.next()?)
        .iter()
        .position(|field| field.eq_ignore_ascii_case("10 yr"))?;
    lines
        .filter_map(|line| {
            let row = fields(line);
            let mut parts = row.first()?.split('/').map(|part| part.parse::<i16>().ok());
            let (month, day, year) = (parts.next()??, parts.next()??, parts.next()??);
            Some(Dated {
                day: Date::new(year, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()?,
                value: row.get(ten)?.parse().ok()?,
            })
        })
        .max_by_key(|dated| dated.day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        text.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    fn item(when: &str, cur: &str, cc: &str, name: &str, actual: Option<&str>) -> News {
        News {
            id: 0,
            t: at(when),
            cur: cur.to_owned(),
            cc: cc.to_owned(),
            name: name.to_owned(),
            imp: 3,
            mode: 0,
            impact: 0,
            a: actual.map(str::to_owned),
            f: None,
            p: None,
        }
    }

    fn day(text: &str, value: f64) -> Dated {
        Dated {
            day: text.parse().unwrap(),
            value,
        }
    }

    const FED: &str = "Decisione del Tasso di Interesse della Fed";
    const BOJ: &str = "Decisione di Tasso di Interesse BoJ";
    const RBA: &str = "Decisione sui tassi di interesse della RBA";

    #[test]
    fn the_line_is_for_the_pairs_of_the_six_currencies_gold_and_the_dollar_index() {
        assert_eq!(market("CUSTOM:EURUSD_PRO"), Some(Market::Pair("EUR", "USD")));
        assert_eq!(market("USDJPY.pro"), Some(Market::Pair("USD", "JPY")));
        for symbol in ["GOLD_PRO", "XAUUSD", "DXY", "USDX"] {
            assert_eq!(market(symbol), Some(Market::Dollar), "{symbol}");
        }
        for symbol in ["BTCUSDT", "US100_PRO", "USDCAD", "AAPL"] {
            assert_eq!(market(symbol), None, "{symbol}");
        }
    }

    #[test]
    fn a_pair_reads_both_sides_and_the_next_release() {
        let news = vec![
            item("2026-12-09T19:00:00Z", "USD", "US", FED, Some("4.25%")),
            item("2026-12-10T13:30:00Z", "USD", "US", "IPC a/a", Some("3.7%")),
            item("2026-12-17T23:30:00Z", "JPY", "JP", "CPI Core a/a", Some("2.6%")),
            item("2026-12-18T02:53:00Z", "JPY", "JP", BOJ, Some("1.3%")),
            item("2027-01-05T13:00:00Z", "EUR", "DE", "IPC a/a", None),
            item("2027-01-08T13:30:00Z", "USD", "US", "Unemployment Rate", None),
        ];
        let pair = Market::Pair("USD", "JPY");
        let summary = summarize(&news, None, pair, at("2026-12-25T12:00:00Z")).unwrap();
        assert_eq!(summary.rates, [Some(4.25), Some(1.25)]);
        assert_eq!(summary.inflation, [Some(3.7), Some(2.6)]);
        let next = ("disoccupazione USA".to_owned(), at("2027-01-08T13:30:00Z"));
        assert_eq!(summary.next, Some(next));
    }

    /// A replay stands at a past date: what came out after it is not there.
    #[test]
    fn a_past_date_reads_only_what_was_out_then() {
        let news = vec![
            item("2026-10-28T18:00:00Z", "USD", "US", FED, Some("4.00%")),
            item("2026-12-09T19:00:00Z", "USD", "US", FED, Some("4.25%")),
        ];
        let summary = summarize(&news, None, Market::Dollar, at("2026-12-01T00:00:00Z")).unwrap();
        assert_eq!(summary.rates[0], Some(4.0));
        assert_eq!(summary.real_yield, None);
    }

    /// MetaTrader left the last Australian decisions without a value: the BIS's rate stands in
    /// when it is of a day after the decision, and is no answer when it is of one before.
    #[test]
    fn a_decision_without_a_value_takes_the_official_rate_only_if_later() {
        let news = vec![
            item("2026-09-29T04:30:00Z", "AUD", "AU", RBA, Some("4.60%")),
            item("2026-12-08T03:30:00Z", "AUD", "AU", RBA, None),
        ];
        let now = at("2026-12-25T12:00:00Z");
        let with = |dated| Official {
            rates: HashMap::from([("AUD".to_owned(), dated)]),
            ..Official::default()
        };
        let read = |official: &Official| rate(&news, Some(official), "AUD", now);
        assert_eq!(read(&with(day("2026-12-17", 4.85))), Some(4.85));
        assert_eq!(read(&with(day("2026-12-07", 4.85))), None);
        // The new rate may not be in force the days after, so the table may still have the old.
        assert_eq!(read(&with(day("2026-12-11", 4.6))), None);
        assert_eq!(rate(&news, None, "AUD", now), None);
        // Minutes after a decision the one before still stands.
        let just_out = at("2026-12-08T03:35:00Z");
        assert_eq!(rate(&news, None, "AUD", just_out), Some(4.6));
    }

    #[test]
    fn an_old_official_figure_is_not_shown() {
        let official = Official {
            inflation: HashMap::from([("AUD".to_owned(), day("2026-10-01", 4.92))]),
            ..Official::default()
        };
        let read = |now| inflation(&[], Some(&official), "AUD", at(now));
        assert_eq!(read("2026-12-25T00:00:00Z"), Some(4.92));
        assert_eq!(read("2027-03-01T00:00:00Z"), None);
    }

    #[test]
    fn the_official_files_are_read() {
        let bis = "\u{feff}FREQ,REF_AREA,TITLE,2026-12,2026-12-20,2026-12-21\r\n\
                   M,AU,\"a, b\",9,,\r\nD,AU,\"a, b\",,4.85,NaN\r\nD,US,x,,4.125,4.125\r\n";
        let rates = parse_bis(bis).unwrap();
        assert_eq!(rates["AUD"], day("2026-12-20", 4.85));
        assert_eq!(rates["USD"], day("2026-12-21", 4.25));

        let oecd = "DATAFLOW,REF_AREA,TIME_PERIOD,OBS_VALUE\nx,AUS,2026-10,4.92\nx,AUS,2026-09,4.34\n";
        assert_eq!(parse_oecd(oecd).unwrap()["AUD"], day("2026-10-01", 4.92));

        let eurostat = br#"{"value":{"0":4.0,"1":3.7},"dimension":{"time":{"category":{"index":{"2026-10":0,"2026-11":1}}}}}"#;
        assert_eq!(parse_eurostat(eurostat), Some(day("2026-11-01", 3.7)));

        let snb = "\"CubeId\";\"plkopr\"\n\n\"Date\";\"D0\";\"Value\"\n\"2026-10\";\"VVP\";\"1.45\"\n\
                   \"2026-11\";\"LD2010100\";\"101.4\"\n\"2026-11\";\"VVP\";\"1.39\"\n";
        assert_eq!(parse_snb(snb), Some(day("2026-11-01", 1.39)));

        let treasury = "Date,\"5 YR\",\"10 YR\"\n12/24/2026,2.70,2.87\n12/23/2026,2.69,2.86\n";
        assert_eq!(parse_treasury(treasury), Some(day("2026-12-24", 2.87)));
        assert_eq!(parse_treasury("Date,\"10 YR\"\n"), None);
    }

    /// Asks the real sources. Run by hand:
    /// `cargo test --lib -p degenview the_real_sources -- --include-ignored --nocapture`
    #[test]
    #[ignore = "uses the network"]
    fn the_real_sources_answer() {
        let mut official = Official::default();
        assert!(official.refresh(crate::clock::now_ms()));
        println!("{official:#?}");
        assert_eq!(official.fetched.len(), 5, "{:?}", official.fetched);
        assert_eq!(official.rates.len(), COUNTRIES.len());
        assert_eq!(official.inflation.len(), 5);
    }
}
