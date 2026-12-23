//! Custom build: ForexFactory's importance for the news of MetaTrader's calendar
//! ([`super::calendar_news`]), whose own ratings make most releases look bigger than they are.
//!
//! ForexFactory publishes the week in progress as a file. It is fetched while the app runs and every
//! week is kept, beside the ones shipped in `assets/forexfactory`. In a week that is known, the news
//! are exactly the medium and high ones ForexFactory had, with MetaTrader's results. For any other
//! date a release takes the rating ForexFactory gave it in the known weeks nearest to it: the ratings
//! drift (jobless claims were high in 2024 and low at the end of 2026), so no fixed table is right.

use super::calendar_news::{HIGH, MODERATE, News};
use crate::service::net::agent::FollowingAgent;
use degenview_market_core::lock::lock;
use jiff::civil::Date;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

const URL: &str = "https://nfs.faireconomy.media/ff_calendar_thisweek.json";
/// How old the week's file may get, and how soon a failed fetch is tried again.
const REFRESH: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(10 * 60);
const MAX_BODY: u64 = 2 * 1024 * 1024;

const LOW: u8 = 1;
/// The currencies ForexFactory follows. News of the others keep MetaTrader's rating.
const COVERED: [&str; 9] = [
    "USD", "EUR", "GBP", "JPY", "CHF", "AUD", "CAD", "NZD", "CNY",
];
/// How far apart the two calendars may put one release.
const SAME_RELEASE_MS: i64 = 90 * 60_000;
/// How many of the nearest known ratings decide one for a week that is not known.
const NEAREST: usize = 3;

#[derive(Clone, Debug, PartialEq)]
struct Rated {
    t: i64,
    cur: String,
    title: String,
    rating: u8,
    forecast: Option<String>,
    previous: Option<String>,
}

#[derive(Deserialize)]
struct Shipped {
    weeks: Vec<String>,
    events: Vec<(i64, String, String, u8, String, String)>,
}

#[derive(Deserialize)]
struct Published {
    title: String,
    country: String,
    date: String,
    impact: String,
    #[serde(default)]
    forecast: String,
    #[serde(default)]
    previous: String,
}

/// A title of ForexFactory's a name of MetaTrader's stands for, on some days of the month.
struct Title {
    title: String,
    days: Option<(i8, i8)>,
}

static NAMES: LazyLock<HashMap<String, Vec<Title>>> = LazyLock::new(|| {
    let names: HashMap<String, Vec<String>> =
        serde_json::from_str(include_str!("../../assets/forexfactory/names.json"))
            .unwrap_or_default();
    names
        .into_iter()
        .map(|(name, titles)| (name, titles.iter().map(|title| Title::read(title)).collect()))
        .collect()
});

impl Title {
    fn read(text: &str) -> Self {
        let (title, days) = text.split_once('@').unwrap_or((text, ""));
        Self {
            title: title.to_lowercase(),
            days: days
                .split_once('-')
                .and_then(|(from, to)| Some((from.parse().ok()?, to.parse().ok()?))),
        }
    }

    fn on(&self, day: i8) -> bool {
        self.days.is_none_or(|(from, to)| {
            if from <= to {
                (from..=to).contains(&day)
            } else {
                day >= from || day <= to
            }
        })
    }
}

fn utc_day(t: i64) -> Option<Date> {
    let at = jiff::Timestamp::from_millisecond(t).ok()?;
    Some(jiff::tz::TimeZone::UTC.to_datetime(at).date())
}

/// The Sunday that starts ForexFactory's week of `t`, whose days are New York's.
fn week_of(t: i64) -> Option<Date> {
    let day = utc_day(t - 5 * 3_600_000)?;
    let since_sunday = i64::from(day.weekday().to_sunday_zero_offset());
    day.checked_sub(jiff::ToSpan::days(since_sunday)).ok()
}

fn some(text: String) -> Option<String> {
    Some(text).filter(|text| !text.trim().is_empty())
}

/// ForexFactory's file of a week. What concerns every currency (OPEC, Jackson Hole) is the dollar's.
fn parse_published(bytes: &[u8]) -> Option<Vec<Rated>> {
    let events: Vec<Published> = serde_json::from_slice(bytes).ok()?;
    Some(
        events
            .into_iter()
            .filter_map(|event| {
                let rating = match event.impact.as_str() {
                    "High" => HIGH,
                    "Medium" => MODERATE,
                    "Low" => LOW,
                    // A holiday is no release.
                    _ => return None,
                };
                Some(Rated {
                    t: event.date.parse::<jiff::Timestamp>().ok()?.as_millisecond(),
                    cur: event.country.to_uppercase(),
                    title: event.title,
                    rating,
                    forecast: some(event.forecast),
                    previous: some(event.previous),
                })
            })
            .collect(),
    )
}

/// Everything known of ForexFactory's ratings.
struct Ratings {
    weeks: HashSet<Date>,
    /// By currency, in time order.
    events: HashMap<String, Vec<Rated>>,
    /// `(time, rating)` by currency and title in lower case.
    seen: HashMap<(String, String), Vec<(i64, u8)>>,
}

impl Ratings {
    fn new(weeks: HashSet<Date>, all: Vec<Rated>) -> Self {
        let mut events: HashMap<String, Vec<Rated>> = HashMap::new();
        let mut seen: HashMap<(String, String), Vec<(i64, u8)>> = HashMap::new();
        for event in all {
            seen.entry((event.cur.clone(), event.title.to_lowercase()))
                .or_default()
                .push((event.t, event.rating));
            events.entry(event.cur.clone()).or_default().push(event);
        }
        for list in events.values_mut() {
            list.sort_by_key(|event| event.t);
        }
        Self {
            weeks,
            events,
            seen,
        }
    }

    /// The shipped weeks and the ones kept since; a kept week stands for a shipped one of the same
    /// date, being read later in the week.
    fn load() -> Self {
        let shipped: Shipped =
            serde_json::from_str(include_str!("../../assets/forexfactory/weeks.json")).unwrap_or(
                Shipped {
                    weeks: Vec::new(),
                    events: Vec::new(),
                },
            );
        let mut kept_weeks = HashSet::new();
        let mut events = Vec::new();
        for (week, kept) in kept() {
            kept_weeks.insert(week);
            events.extend(kept);
        }
        events.extend(
            shipped
                .events
                .into_iter()
                .filter(|(t, ..)| week_of(*t).is_none_or(|week| !kept_weeks.contains(&week)))
                .map(|(t, cur, title, rating, forecast, previous)| Rated {
                    t,
                    cur,
                    title,
                    rating,
                    forecast: some(forecast),
                    previous: some(previous),
                }),
        );
        for event in &mut events {
            if event.cur == "ALL" {
                event.cur = "USD".to_owned();
            }
        }
        kept_weeks.extend(shipped.weeks.iter().filter_map(|week| week.parse::<Date>().ok()));
        Self::new(kept_weeks, events)
    }

    /// What the known weeks nearest to `item` say of its release; low for one ForexFactory does not
    /// follow.
    fn likely(&self, item: &News, titles: &[Title]) -> u8 {
        let day = utc_day(item.t).map_or(1, Date::day);
        let mut near: Vec<(i64, u8)> = titles
            .iter()
            .filter(|title| title.on(day))
            .filter_map(|title| self.seen.get(&(item.cur.clone(), title.title.clone())))
            .flatten()
            .map(|(t, rating)| ((t - item.t).abs(), *rating))
            .collect();
        near.sort_unstable();
        near.truncate(NEAREST);
        let count = |rating: u8| near.iter().filter(|(_, other)| *other == rating).count();
        let most = near.iter().map(|(_, rating)| count(*rating)).max();
        near.iter()
            .find(|(_, rating)| Some(count(*rating)) == most)
            .map_or(LOW, |(_, rating)| *rating)
    }

    fn apply(&self, mut news: Vec<News>) -> Vec<News> {
        let mut told: HashSet<(&str, usize)> = HashSet::new();
        for item in &mut news {
            if !COVERED.contains(&item.cur.as_str()) {
                continue;
            }
            let key = format!("{}|{}|{}", item.cur, item.cc, item.name.trim());
            let titles = NAMES.get(&key).map_or(&[][..], Vec::as_slice);
            if !week_of(item.t).is_some_and(|week| self.weeks.contains(&week)) {
                item.imp = self.likely(item, titles);
                continue;
            }
            // A known week: the release as ForexFactory had it, or one it did not follow.
            let found = self.events.get_key_value(&item.cur).and_then(|(cur, list)| {
                let from = list.partition_point(|event| event.t < item.t - SAME_RELEASE_MS);
                list[from..]
                    .iter()
                    .enumerate()
                    .take_while(|(_, event)| event.t <= item.t + SAME_RELEASE_MS)
                    .filter(|(at, event)| {
                        let title = event.title.to_lowercase();
                        !told.contains(&(cur.as_str(), from + at))
                            && titles.iter().any(|known| known.title == title)
                    })
                    .min_by_key(|(_, event)| (event.t - item.t).abs())
                    .map(|(at, event)| (cur.as_str(), from + at, event.rating))
            });
            item.imp = match found {
                Some((cur, at, rating)) => {
                    told.insert((cur, at));
                    rating
                }
                None => LOW,
            };
        }
        // What MetaTrader lacks: speeches, and releases it does not list.
        for (cur, list) in &self.events {
            for (at, event) in list.iter().enumerate() {
                if event.rating >= MODERATE
                    && COVERED.contains(&cur.as_str())
                    && !told.contains(&(cur.as_str(), at))
                {
                    news.push(event.as_news());
                }
            }
        }
        news.sort_by_key(|item| item.t);
        news
    }
}

impl Rated {
    fn as_news(&self) -> News {
        let mut hasher = std::hash::DefaultHasher::new();
        (self.t, &self.cur, &self.title).hash(&mut hasher);
        News {
            // Clear of MetaTrader's own small numbers.
            id: hasher.finish() | 1 << 63,
            t: self.t,
            cur: self.cur.clone(),
            cc: String::new(),
            name: self.title.clone(),
            imp: self.rating,
            mode: 0,
            impact: 0,
            a: None,
            f: self.forecast.clone(),
            p: self.previous.clone(),
        }
    }
}

/// `news` with ForexFactory's importance. Reads the kept weeks: for a worker.
pub fn rated(news: Vec<News>) -> Vec<News> {
    if news.is_empty() {
        return news;
    }
    Ratings::load().apply(news)
}

// MARK: The weeks kept

fn folder() -> Option<PathBuf> {
    // A test reads the shipped weeks alone, never the person's.
    if cfg!(test) {
        return None;
    }
    Some(crate::paths::data_dir()?.join("ForexFactory"))
}

fn kept() -> Vec<(Date, Vec<Rated>)> {
    let Some(files) = folder().and_then(|folder| std::fs::read_dir(folder).ok()) else {
        return Vec::new();
    };
    files
        .filter_map(Result::ok)
        .filter_map(|file| {
            let path = file.path();
            let week = path.file_name()?.to_str()?.strip_suffix(".json")?;
            let week = week.parse().ok()?;
            Some((week, parse_published(&std::fs::read(&path).ok()?)?))
        })
        .collect()
}

/// When the kept weeks last changed, for a reader to tell whether to read them again.
pub fn modified() -> Option<SystemTime> {
    std::fs::metadata(folder()?).ok()?.modified().ok()
}

static AGENT: LazyLock<FollowingAgent> = LazyLock::new(|| {
    FollowingAgent::new(|config| config.timeout_global(Some(Duration::from_secs(20))))
});

/// Fetches the week in progress when the one kept is older than an hour. Cheap to call: it does
/// nothing between tries, and the fetch runs on a worker.
pub fn refresh() {
    static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
    let Some(folder) = folder() else {
        return;
    };
    {
        let mut next = lock(&NEXT);
        if next.is_some_and(|at| Instant::now() < at) {
            return;
        }
        *next = Some(Instant::now() + RETRY);
    }
    std::thread::spawn(move || {
        let current = week_of(crate::clock::now_ms()).map(|week| folder.join(format!("{week}.json")));
        let fresh = current
            .and_then(|path| std::fs::metadata(path).ok()?.modified().ok()?.elapsed().ok())
            .is_some_and(|age| age < REFRESH);
        if !fresh {
            // A failure is tried again at the next turn; the shipped ratings stand meanwhile.
            let _ = fetch(&folder);
        }
    });
}

fn fetch(folder: &std::path::Path) -> Option<()> {
    let mut response = AGENT.get_following(URL, &[]).ok()?;
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .ok()?;
    let events = parse_published(&body).filter(|events| !events.is_empty())?;
    // The week the file is of, by the middle of it: over a weekend it may still be the last one.
    let week = week_of(events[events.len() / 2].t)?;
    std::fs::create_dir_all(folder).ok()?;
    let part = folder.join("week.part");
    std::fs::write(&part, &body).ok()?;
    std::fs::rename(part, folder.join(format!("{week}.json"))).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        text.parse::<jiff::Timestamp>().unwrap().as_millisecond()
    }

    fn item(when: &str, cur: &str, cc: &str, name: &str) -> News {
        News {
            id: 1,
            t: at(when),
            cur: cur.into(),
            cc: cc.into(),
            name: name.into(),
            imp: 3,
            mode: 0,
            impact: 0,
            a: Some("1".into()),
            f: None,
            p: None,
        }
    }

    fn rating(news: &[News], name: &str) -> Option<u8> {
        news.iter().find(|item| item.name == name).map(|item| item.imp)
    }

    #[test]
    fn a_known_week_reads_as_forexfactory_had_it() {
        let claims = "Richieste Iniziali di Sussidi di Disoccupazione";
        let news = rated(vec![
            item("2026-12-23T13:30:00Z", "CAD", "CA", "PIL m/m"),
            item("2026-12-23T13:30:00Z", "USD", "US", "Vendite PIL trim./trim."),
            item("2026-12-24T13:30:00Z", "USD", "US", claims),
            item("2026-12-24T13:30:00Z", "SEK", "SE", "Altro"),
        ]);
        assert_eq!(rating(&news, "PIL m/m"), Some(3));
        assert_eq!(rating(&news, claims), Some(1));
        assert_eq!(rating(&news, "Vendite PIL trim./trim."), Some(1), "not one it follows");
        assert_eq!(rating(&news, "Altro"), Some(3), "a currency it does not follow");
        // Listed by ForexFactory and not by MetaTrader; the one both have is there once.
        assert_eq!(rating(&news, "BOJ Gov Ueda Speaks"), Some(3));
        let gdp = news.iter().filter(|item| item.cur == "CAD" && item.t == at("2026-12-23T13:30:00Z"));
        assert_eq!(gdp.count(), 1);
        assert!(news.is_sorted_by_key(|item| item.t));
    }

    #[test]
    fn another_date_takes_the_rating_of_its_time() {
        let claims = "Richieste Iniziali di Sussidi di Disoccupazione";
        let news = |when: &str| rated(vec![item(when, "USD", "US", claims)]);
        assert_eq!(rating(&news("2024-05-16T12:30:00Z"), claims), Some(3));
        assert_eq!(rating(&news("2027-01-14T13:30:00Z"), claims), Some(1));
    }

    #[test]
    fn a_flash_and_a_final_release_of_one_name_are_told_by_the_day() {
        let name = "IPC a/a";
        let news = |when: &str| rated(vec![item(when, "EUR", "EU", name)]);
        assert_eq!(rating(&news("2027-02-02T10:00:00Z"), name), Some(2));
        assert_eq!(rating(&news("2027-02-24T10:00:00Z"), name), Some(1));
    }

    #[test]
    fn the_published_file_is_read_without_its_holidays() {
        let file = br#"[{"title":"GDP m/m","country":"CAD","date":"2026-12-23T08:30:00-05:00","impact":"High","forecast":"0.2%","previous":""},{"title":"Bank Holiday","country":"USD","date":"2026-12-25T08:00:00-05:00","impact":"Holiday","forecast":"","previous":""}]"#;
        let events = parse_published(file).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!((events[0].t, events[0].rating), (at("2026-12-23T13:30:00Z"), 3));
        assert_eq!((events[0].forecast.as_deref(), events[0].previous.as_deref()), (Some("0.2%"), None));
        assert_eq!(week_of(events[0].t), Some("2026-12-20".parse().unwrap()));
    }
}
