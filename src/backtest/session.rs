//! Custom build: the trading sessions a backtest trade is filed under, and where the next one
//! opens. Hours are New York's (daylight saving included), the clock forex desks run on:
//!
//! | Session  | New York      | Italy (winter) |
//! |----------|---------------|----------------|
//! | Asia     | 19:00 – 03:00 | 01:00 – 09:00  |
//! | London   | 03:00 – 08:00 | 09:00 – 14:00  |
//! | New York | 08:00 – 17:00 | 14:00 – 23:00  |
//! | Off      | 17:00 – 19:00 | 23:00 – 01:00  |

use jiff::Timestamp;
use jiff::civil::Weekday;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, PartialOrd, Ord)]
pub enum Session {
    Asia,
    London,
    NewYork,
    Off,
}

impl Session {
    pub const ALL: [Self; 4] = [Self::Asia, Self::London, Self::NewYork, Self::Off];
    /// The sessions the replay can jump to.
    pub const SKIPPABLE: [Self; 3] = [Self::Asia, Self::London, Self::NewYork];

    pub fn label(self) -> &'static str {
        match self {
            Self::Asia => "Asia",
            Self::London => "London",
            Self::NewYork => "New York",
            Self::Off => "Fuori sessione",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Asia => "Asia",
            Self::London => "London",
            Self::NewYork => "NY",
            Self::Off => "Fuori",
        }
    }

    /// Its hours on the New York clock, for tooltips.
    pub fn hours(self) -> &'static str {
        match self {
            Self::Asia => "19:00–03:00 New York",
            Self::London => "03:00–08:00 New York",
            Self::NewYork => "08:00–17:00 New York",
            Self::Off => "17:00–19:00 New York",
        }
    }

    fn of_hour(hour: i8) -> Self {
        match hour {
            3..=7 => Self::London,
            8..=16 => Self::NewYork,
            17 | 18 => Self::Off,
            _ => Self::Asia,
        }
    }
}

fn new_york() -> &'static TimeZone {
    static ZONE: OnceLock<TimeZone> = OnceLock::new();
    ZONE.get_or_init(|| TimeZone::get("America/New_York").unwrap_or(TimeZone::UTC))
}

/// `ms` as this Mac's wall clock shows it (the app's own offset lookup: jiff here has no system
/// zone database, and the bundled one would not know which zone the Mac is in).
fn local_datetime(ms: i64) -> Option<jiff::civil::DateTime> {
    let offset = crate::service::system::timezone::local_utc_offset_secs(ms);
    let at = Timestamp::from_millisecond(ms + offset * 1_000).ok()?;
    Some(TimeZone::UTC.to_datetime(at))
}

/// Custom build: the local calendar day of `ms`, for the performance calendar.
pub fn local_date(ms: i64) -> Option<jiff::civil::Date> {
    local_datetime(ms).map(|local| local.date())
}

/// The session the moment `ms` (epoch milliseconds) falls in.
pub fn session_at(ms: i64) -> Session {
    let Ok(at) = Timestamp::from_millisecond(ms) else {
        return Session::Off;
    };
    Session::of_hour(new_york().to_datetime(at).hour())
}

/// The hour (0–23) and weekday (0 = Monday) of `ms` on this Mac's clock.
pub fn local_hour_and_weekday(ms: i64) -> (usize, usize) {
    let Some(local) = local_datetime(ms) else {
        return (0, 0);
    };
    let weekday = match local.weekday() {
        Weekday::Monday => 0,
        Weekday::Tuesday => 1,
        Weekday::Wednesday => 2,
        Weekday::Thursday => 3,
        Weekday::Friday => 4,
        Weekday::Saturday => 5,
        Weekday::Sunday => 6,
    };
    (local.hour() as usize, weekday)
}

/// `ms` on this Mac's clock as `09:15`, with the weekday in front (`Gio 09:15`) when it is not on
/// the day of `today_ms`.
pub fn local_clock(ms: i64, today_ms: i64) -> String {
    let (Some(local), Some(today)) = (local_datetime(ms), local_datetime(today_ms)) else {
        return String::new();
    };
    let time = format!("{:02}:{:02}", local.hour(), local.minute());
    if local.date() == today.date() {
        time
    } else {
        let (_, weekday) = local_hour_and_weekday(ms);
        format!("{} {time}", WEEKDAYS[weekday])
    }
}

/// `ms` on this Mac's clock, as `14/01/25 09:15`.
pub fn local_text(ms: i64) -> String {
    let Some(local) = local_datetime(ms) else {
        return String::new();
    };
    format!(
        "{:02}/{:02}/{:02} {:02}:{:02}",
        local.day(),
        local.month(),
        local.year() % 100,
        local.hour(),
        local.minute()
    )
}

pub const WEEKDAYS: [&str; 7] = ["Lun", "Mar", "Mer", "Gio", "Ven", "Sab", "Dom"];

/// The index of the bar the replay should stand on to watch `session` open: the last bar before
/// the first bar after `from` that opens in it, having come from another session. Inside the
/// session, or already on the bar before it opens (where the last jump left the replay), that is
/// the next opening: the next day's. `None` when the loaded bars hold no such opening.
/// `timeline` is the bars' open times, oldest first.
pub fn bar_before_next_open(timeline: &[i64], from: usize, session: Session) -> Option<usize> {
    let mut previous = session_at(*timeline.get(from)?);
    for (index, &time) in timeline.iter().enumerate().skip(from + 1) {
        let now = session_at(time);
        // `index - 1 > from`: a jump always moves the replay forward.
        if now == session && previous != session && index - 1 > from {
            return Some(index - 1);
        }
        previous = now;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2025-01-14 (winter, New York = UTC-5) at `hour`:`minute` UTC.
    fn utc(hour: i64, minute: i64) -> i64 {
        1_736_812_800_000 + (hour * 60 + minute) * 60_000
    }

    #[test]
    fn sessions_follow_the_new_york_clock() {
        assert_eq!(session_at(utc(9, 0)), Session::London); // 04:00 NY
        assert_eq!(session_at(utc(14, 30)), Session::NewYork); // 09:30 NY
        assert_eq!(session_at(utc(23, 0)), Session::Off); // 18:00 NY
        assert_eq!(session_at(utc(2, 0)), Session::Asia); // 21:00 NY
        assert_eq!(session_at(utc(7, 59)), Session::Asia); // 02:59 NY
        assert_eq!(session_at(utc(8, 0)), Session::London); // 03:00 NY
    }

    #[test]
    fn summer_time_moves_the_sessions_with_new_york() {
        // 2025-07-15 07:00 UTC = 03:00 New York (UTC-4).
        let july = 1_752_537_600_000 + 7 * 3_600_000;
        assert_eq!(session_at(july), Session::London);
        assert_eq!(session_at(july - 60_000), Session::Asia);
    }

    #[test]
    fn the_skip_stops_on_the_bar_before_the_open() {
        // 15-minute bars from 00:00 UTC.
        let timeline: Vec<i64> = (0..96).map(|i| utc(0, 0) + i * 15 * 60_000).collect();
        // London opens at 08:00 UTC: bar 32. The skip stands on bar 31.
        assert_eq!(bar_before_next_open(&timeline, 0, Session::London), Some(31));
        // New York opens at 13:00 UTC: bar 52.
        assert_eq!(bar_before_next_open(&timeline, 0, Session::NewYork), Some(51));
        // Already inside London: the next London opening is not in these bars.
        assert_eq!(bar_before_next_open(&timeline, 40, Session::London), None);
        // Asia opens at 00:00 UTC the next day (19:00 NY): bar 96 is not loaded.
        assert_eq!(bar_before_next_open(&timeline, 10, Session::Asia), None);
    }

    /// Asia pressed inside Asia, or again on the bar where the last jump stopped, is the next
    /// day's Asia, never a jump that stays put.
    #[test]
    fn asia_inside_asia_is_the_next_days() {
        // Two days of 15-minute bars from 00:00 UTC on 2025-01-14: Asia opens at 00:00 UTC
        // (19:00 New York) on the 15th, bar 96, and on the 16th, bar 192 (not loaded).
        let timeline: Vec<i64> = (0..200).map(|i| utc(0, 0) + i * 15 * 60_000).collect();
        // Inside the 14th's Asia (02:00 UTC): the 15th's.
        assert_eq!(bar_before_next_open(&timeline, 8, Session::Asia), Some(95));
        // Standing where that jump left the replay: the 16th's.
        assert_eq!(bar_before_next_open(&timeline, 95, Session::Asia), Some(191));
        // And London from the bar before London opens: the next day's London.
        assert_eq!(bar_before_next_open(&timeline, 31, Session::London), Some(127));
    }
}
