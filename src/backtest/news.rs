//! Custom build: the economic calendar seen from the backtest. The panel lists the news around
//! the replay's moment (just out, and still to come that day), and every trade notes the
//! high-impact news of its market close to its entry, so the coach can tell how the trades taken
//! into news went.

use crate::service::calendar_news::{self, News};

const MINUTE: i64 = 60_000;
/// How close to the entry a high-impact news makes the trade one taken into news, on both sides.
/// Only what stood near the entry counts, never what came out while the trade ran: the longer a trade
/// lasts the more news it meets, and winners last longer than stops, so counting those made the news
/// look good by the trades' own results.
pub const NEAR_ENTRY_MS: i64 = 30 * MINUTE;
/// How far back the panel shows news that came out.
const JUST_OUT_MS: i64 = 60 * MINUTE;
/// How far ahead the panel looks.
const AHEAD_MS: i64 = 24 * 60 * MINUTE;
/// The most news the panel lists.
const LISTED: usize = 6;
/// A high-impact news this close ahead is a warning.
pub const SOON_MS: i64 = 30 * MINUTE;

/// The high-impact news of `symbol` within [`NEAR_ENTRY_MS`] of the entry, as
/// `USD · Nonfarm Payrolls`. The entry is known to its bar, from `entry_ms` to `bar_end_ms`,
/// so the time is counted from the bar's two ends. `None` while there is no calendar to look
/// in (MetaTrader has not written one), so a trade is never said to have had no news for want of the
/// file.
pub fn around(news: &[News], symbol: &str, entry_ms: i64, bar_end_ms: i64) -> Option<Vec<String>> {
    if news.is_empty() {
        return None;
    }
    Some(
        calendar_news::of_symbol_between(
            news,
            symbol,
            entry_ms - NEAR_ENTRY_MS,
            bar_end_ms.max(entry_ms) + NEAR_ENTRY_MS + 1,
        )
        .filter(|item| item.is_high())
        .map(|item| format!("{} · {}", item.cur, item.name))
        .collect(),
    )
}

/// What the panel lists at `moment_ms`: the news of `symbol` out in the last hour and the ones
/// of the next day, oldest first.
pub fn around_moment(news: &[News], symbol: &str, moment_ms: i64) -> Vec<News> {
    let mut listed: Vec<News> = calendar_news::of_symbol_between(
        news,
        symbol,
        moment_ms - JUST_OUT_MS,
        moment_ms + AHEAD_MS,
    )
    .cloned()
    .collect();
    // The ones still to come matter most: past the limit, the oldest that are out go first.
    while listed.len() > LISTED {
        if listed.first().is_some_and(|item| item.t <= moment_ms) {
            listed.remove(0);
        } else {
            listed.truncate(LISTED);
        }
    }
    listed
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
    fn a_trade_notes_the_high_impact_news_of_its_market_near_its_entry() {
        let entry = 100 * MINUTE;
        let news = vec![
            item(1, entry - 40 * MINUTE, "USD", 3), // too early
            item(2, entry - 10 * MINUTE, "USD", 3),
            item(3, entry + 5 * MINUTE, "GBP", 2), // moderate
            item(4, entry + 20 * MINUTE, "JPY", 3), // another market
            item(5, entry + 45 * MINUTE, "GBP", 3), // 30 minutes after the entry's bar
            item(6, entry + 46 * MINUTE, "GBP", 3), // after it, however long the trade ran
        ];
        let noted = around(&news, "CUSTOM:GBPUSD_PRO", entry, entry + 15 * MINUTE);
        assert_eq!(noted, Some(vec!["USD · news 2".to_owned(), "GBP · news 5".to_owned()]));
        assert_eq!(around(&[], "GBPUSD", entry, entry), None);
    }

    #[test]
    fn the_panel_keeps_the_news_to_come_first() {
        let moment = 1_000 * MINUTE;
        let mut news: Vec<News> = (0..4)
            .map(|i| item(i, moment - (50 - i as i64 * 10) * MINUTE, "USD", 2))
            .collect();
        news.extend((10..15).map(|i| item(i, moment + i as i64 * MINUTE, "USD", 3)));
        news.push(item(99, moment + AHEAD_MS + MINUTE, "USD", 3));
        let listed = around_moment(&news, "XAUUSD", moment);
        let ids: Vec<u64> = listed.iter().map(|news| news.id).collect();
        assert_eq!(ids, vec![3, 10, 11, 12, 13, 14]);
    }
}
