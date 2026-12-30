//! The closed trades each person in a room took on its balance, so that the others can read the same
//! statistics of them as of their own. They go in pages, each kept by the relays under a topic of
//! its own: a trade that closes sends its page alone, and a friend who comes later finds them all.
//! Pure.

use crate::backtest::journal::TradeRecord;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// The trades on a page: with every text at its longest it stays well under what a relay takes.
const PER_PAGE: usize = 25;
/// The most pages of one person; of more trades the newest are told.
const MOST_PAGES: usize = 160;
const LONGEST_NAME: usize = 40;
const LONGEST_LINE: usize = 100;
const MOST_LINES: usize = 20;
/// No price or result is larger.
const LARGEST: f64 = 1e12;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Page {
    pub from: u64,
    /// Grows with every change.
    pub seq: u64,
    pub page: u16,
    /// How many pages there are.
    pub of: u16,
    pub book: Vec<TradeRecord>,
}

fn shorten(text: &mut String, most: usize) {
    if let Some((end, _)) = text.char_indices().nth(most) {
        text.truncate(end);
    }
}

/// `trade` with what only its owner's computer has left out, and nothing over its limit.
fn told(trade: &TradeRecord) -> TradeRecord {
    let mut trade = trade.clone();
    trade.screenshot = None;
    trade.path = Vec::new();
    trade.first_checklist = None;
    shorten(&mut trade.symbol, LONGEST_NAME);
    shorten(&mut trade.timeframe, LONGEST_NAME);
    trade.partials.truncate(MOST_LINES);
    trade.stop_moves.truncate(MOST_LINES);
    trade.checked.truncate(MOST_LINES);
    trade.checked.iter_mut().for_each(|line| shorten(line, LONGEST_LINE));
    if let Some(news) = &mut trade.news {
        news.truncate(MOST_LINES);
        news.iter_mut().for_each(|line| shorten(line, LONGEST_LINE));
    }
    // Sent as nothing, a figure that is no number would lose the whole page.
    for value in figures(&mut trade) {
        if !value.is_finite() {
            *value = 0.0;
        }
    }
    trade
}

fn figures(trade: &mut TradeRecord) -> impl Iterator<Item = &mut f64> {
    [
        &mut trade.entry,
        &mut trade.stop,
        &mut trade.target,
        &mut trade.exit,
        &mut trade.r,
        &mut trade.pips,
        &mut trade.planned_rr,
        &mut trade.mfe_r,
        &mut trade.mae_r,
    ]
    .into_iter()
    .chain(trade.one_r.as_mut())
    .chain(trade.partials.iter_mut().flat_map(|part| [&mut part.price, &mut part.fraction, &mut part.r]))
    .chain(trade.stop_moves.iter_mut().flat_map(|moved| [&mut moved.stop_r, &mut moved.price_r]))
}

/// The pages of `trades`, at least one: no trades are told too. In the order the trades were taken,
/// so a new one touches the last page only.
pub fn pages(from: u64, seq: u64, trades: &[&TradeRecord]) -> Vec<Page> {
    let mut trades = trades.to_vec();
    trades.sort_by_key(|trade| trade.uid);
    let newest = &trades[trades.len().saturating_sub(PER_PAGE * MOST_PAGES)..];
    let of = newest.len().div_ceil(PER_PAGE).max(1);
    (0..of)
        .map(|page| Page {
            from,
            seq,
            page: page as u16,
            of: of as u16,
            book: newest.iter().skip(page * PER_PAGE).take(PER_PAGE).map(|trade| told(trade)).collect(),
        })
        .collect()
}

impl Page {
    /// The page `plain` says, as far as it is to be believed.
    pub fn read(plain: &[u8]) -> Option<Self> {
        let mut page: Self = serde_json::from_slice(plain).ok()?;
        if page.page >= page.of || usize::from(page.of) > MOST_PAGES || page.book.len() > PER_PAGE {
            return None;
        }
        page.book = page.book.iter().map(told).collect();
        page.book
            .iter_mut()
            .all(|trade| trade.exit_ms >= trade.entry_ms && figures(trade).all(|value| value.abs() <= LARGEST))
            .then_some(page)
    }

    /// Whether `other` says the same, whenever it was said.
    pub fn says_as(&self, other: &Self) -> bool {
        (self.page, self.of) == (other.page, other.of) && self.book == other.book
    }
}

/// The pages heard of one person.
#[derive(Default)]
pub struct Pages(BTreeMap<u16, Page>);

impl Pages {
    /// Takes `page` in unless a newer one is there; whether anything changed.
    pub fn hear(&mut self, page: Page) -> bool {
        if self.0.get(&page.page).is_some_and(|known| known.seq >= page.seq) {
            return false;
        }
        self.0.insert(page.page, page);
        true
    }

    /// Every trade, once all the pages are here.
    pub fn trades(&self) -> Option<Vec<TradeRecord>> {
        let of = self.0.values().max_by_key(|page| page.seq)?.of;
        let pages: Vec<&Page> = (0..of).map(|index| self.0.get(&index)).collect::<Option<_>>()?;
        // A trade taken out moves the ones after it a place back: until every page has come again one
        // may be on two.
        let mut seen = HashSet::new();
        Some(pages.iter().flat_map(|page| &page.book).filter(|trade| seen.insert(trade.uid)).cloned().collect())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::backtest::session::Session;
    use crate::backtest::trade::ExitKind;
    use crate::model::forecast::position::Side;

    pub fn trade(uid: u64, r: f64) -> TradeRecord {
        TradeRecord {
            uid,
            run_id: 1,
            symbol: "GOLD_PRO".into(),
            timeframe: "15m".into(),
            side: Side::Long,
            entry_ms: 1_000,
            exit_ms: 2_000,
            entry: 100.0,
            stop: 99.0,
            target: 102.0,
            exit: 102.0,
            kind: ExitKind::Target,
            r,
            pips: 20.0,
            planned_rr: 2.0,
            mfe_r: 2.0,
            mae_r: 0.0,
            session: Session::London,
            break_even: false,
            partials: Vec::new(),
            checklist: None,
            checked: Vec::new(),
            screenshot: Some("1.png".into()),
            news: None,
            one_r: Some(500.0),
            path: Vec::new(),
            stop_moves: Vec::new(),
            first_checklist: None,
        }
    }

    fn of(trades: &[TradeRecord], seq: u64) -> Vec<Page> {
        pages(7, seq, &trades.iter().collect::<Vec<_>>())
    }

    fn sent(page: &Page) -> Page {
        Page::read(&serde_json::to_vec(page).unwrap()).expect("believed")
    }

    #[test]
    fn a_book_is_whole_once_every_page_is_in_and_follows_each_change() {
        let mut trades: Vec<TradeRecord> = (1..=60).map(|uid| trade(uid, 1.0)).collect();
        let first = of(&trades, 1);
        assert_eq!(first.len(), 3);
        let mut heard = Pages::default();
        heard.hear(sent(&first[2]));
        heard.hear(sent(&first[0]));
        assert_eq!(heard.trades(), None);
        heard.hear(sent(&first[1]));
        let got = heard.trades().unwrap();
        assert_eq!((got.len(), got[0].uid, got[59].uid), (60, 1, 60));
        assert!(got.iter().all(|trade| trade.screenshot.is_none()), "a picture stays at home");

        // One more trade changes the last page only.
        trades.push(trade(61, -1.0));
        let second = of(&trades, 2);
        let changed: Vec<&Page> = second.iter().zip(&first).filter(|(new, old)| !new.says_as(old)).map(|(new, _)| new).collect();
        assert_eq!(changed.len(), 1);
        assert!(heard.hear(sent(changed[0])));
        assert!(!heard.hear(sent(&first[2])), "an old page never undoes a newer");
        assert_eq!(heard.trades().unwrap().len(), 61);

        // All but ten taken out: the pages past the first no longer count.
        for page in of(&trades[..10], 3) {
            heard.hear(sent(&page));
        }
        assert_eq!(heard.trades().unwrap().len(), 10);
        for page in of(&[], 4) {
            heard.hear(sent(&page));
        }
        assert_eq!(heard.trades(), Some(vec![]));
    }

    #[test]
    fn the_longest_page_is_taken_and_nonsense_is_not() {
        let mut long = trade(1, 1.0);
        long.checked = vec!["è".repeat(5_000); 90];
        long.news = Some(vec!["x".repeat(5_000); 90]);
        long.planned_rr = f64::INFINITY;
        let trades: Vec<TradeRecord> = (1..=25).map(|uid| TradeRecord { uid, ..long.clone() }).collect();
        let page = &of(&trades, 1)[0];
        assert!(serde_json::to_vec(page).unwrap().len() < 200_000);
        assert_eq!(sent(page).book[0].planned_rr, 0.0);

        let refused = |page: Page| Page::read(&serde_json::to_vec(&page).unwrap()).is_none();
        let good = of(&[trade(1, 1.0)], 1).remove(0);
        assert!(refused(Page { page: 1, ..good.clone() }));
        assert!(refused(Page { of: 9_999, ..good.clone() }));
        assert!(refused(Page { book: vec![trade(1, 1e300)], ..good.clone() }));
        assert!(refused(Page { book: vec![trade(1, 1.0); 26], ..good }));
    }
}
