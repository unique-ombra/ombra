//! Custom build: the range letters α β γ α₁ β₁, and level lines that stop where the price comes
//! back to them. Nothing is deleted or rewritten: both are worked out from the bars the chart
//! draws, so rewinding a replay brings everything back.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::{Kline, Timeframe};

use super::landing_time;
use crate::model::drawings::template::DrawingTemplate;
use crate::model::{Anchor, Drawing, Geometry};

pub(crate) const LETTERS: [&str; 5] = ["α", "β", "γ", "α₁", "β₁"];
const RANGES: &str = include_str!("../../../../assets/house/ranges.json");

/// How the ray of `letter` looks and what it says.
pub(super) fn template(letter: &str) -> Option<DrawingTemplate> {
    serde_json::from_str::<Vec<DrawingTemplate>>(RANGES)
        .ok()?
        .into_iter()
        .find(|template| template.text == letter)
}

/// The open time of the first bar that comes back to `anchor`'s price, after the price has left
/// it. `None` while it has not, or when the bars do not go back as far as the anchor.
pub(super) fn touch_time(bars: &[Kline], anchor: Anchor) -> Option<i64> {
    let time = landing_time(bars, anchor);
    let after = bars.partition_point(|bar| bar.open_time <= time);
    if after == 0 {
        return None;
    }
    let price = anchor.price;
    let mut below = None;
    for bar in &bars[after..] {
        match below {
            None if bar.high < price => below = Some(true),
            None if bar.low > price => below = Some(false),
            Some(true) if bar.high >= price => return Some(bar.open_time),
            Some(false) if bar.low <= price => return Some(bar.open_time),
            _ => {}
        }
    }
    None
}

/// What a level line follows besides its points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Level {
    /// The timeframe it was drawn on, if it says.
    pub drawn_on: Option<Timeframe>,
    /// Whether it goes on to the newest candle until the price comes back: a key level.
    pub goes_on: bool,
}

impl Level {
    pub(super) fn of(drawing: &Drawing) -> Self {
        let drawn_on = drawing.filing().and_then(|filing| filing.drawn_on);
        let is_key = matches!(drawing, Drawing::Shape { text, .. }
            if text.trim().eq_ignore_ascii_case(KEY_LEVEL));
        Self {
            drawn_on,
            goes_on: is_key && drawn_on.is_some(),
        }
    }
}

const KEY_LEVEL: &str = "klv";

/// Touches found on charts that hold the line's first candle, by the line's time, price and
/// timeframe: a shorter chart whose bars start later cannot see them.
type Known = HashMap<(i64, u64, Timeframe), Option<i64>>;
/// More lines than this are not remembered at once.
const KNOWN_LINES: usize = 4_096;
thread_local! {
    static KNOWN: RefCell<Known> = RefCell::default();
}

/// [`touch_time`] judged on the candles of `drawn_on`, the timeframe the line was drawn on: the
/// price has left the level when a whole candle of it has, and is back when a later one is. The
/// answer is the first of `bars` that touches inside that candle.
pub(super) fn level_touch(
    bars: &[Kline],
    calendar: Option<Calendar>,
    anchor: Anchor,
    drawn_on: Timeframe,
) -> Option<i64> {
    let (first, last) = (bars.first()?.open_time, bars.last()?.open_time);
    let grid = calendar.map_or_else(Default::default, |calendar| calendar.grid);
    let key = (anchor.time_ms, anchor.price.to_bits(), drawn_on);
    let whole = first <= anchor.time_ms;
    if !whole
        && let Some(Some(time)) = KNOWN.with_borrow(|known| known.get(&key).copied())
        && time <= last
    {
        return Some(time);
    }
    // Every bar is a candle of its own on the line's timeframe.
    let same = calendar.is_some_and(|calendar| calendar.timeframe == drawn_on);
    // What is left of the line's own candle, or of one cut by the start of the bars, says nothing.
    let from = grid.next_bucket_start_ms(drawn_on, anchor.time_ms.max(first));
    let mut rest = &bars[bars.partition_point(|bar| bar.open_time < from)..];
    let price = anchor.price;
    let mut below = None;
    let mut found = None;
    while let Some(bar) = rest.first() {
        let count = if same {
            1
        } else {
            let end = grid.next_bucket_start_ms(drawn_on, bar.open_time);
            // The bars of one candle are few: walking beats searching the whole series.
            rest.iter().take_while(|bar| bar.open_time < end).count().max(1)
        };
        let (candle, after) = rest.split_at(count);
        rest = after;
        match below {
            None if candle.iter().all(|bar| bar.high < price) => below = Some(true),
            None if candle.iter().all(|bar| bar.low > price) => below = Some(false),
            None => {}
            Some(below) => {
                found = candle
                    .iter()
                    .find(|bar| if below { bar.high >= price } else { bar.low <= price })
                    .map(|bar| bar.open_time);
                if found.is_some() {
                    break;
                }
            }
        }
    }
    if whole {
        KNOWN.with_borrow_mut(|known| {
            if known.len() >= KNOWN_LINES {
                known.clear();
            }
            known.insert(key, found);
        });
    }
    found
}

fn letter_of(drawing: &Drawing) -> Option<(&str, Anchor, i64)> {
    let Drawing::Shape {
        geometry: Geometry::HorizontalRay { at },
        text,
        filing,
        ..
    } = drawing
    else {
        return None;
    };
    LETTERS
        .contains(&text.as_str())
        .then(|| (text.as_str(), *at, filing.drawn_at.unwrap_or(0)))
}

/// The letters whose range is over. Once β is reached every letter drawn before that goes;
/// once β₁ is reached, α₁ and β₁. What is drawn afterwards stays.
pub(in crate::ui) fn taken(drawings: &[Drawing], bars: &[Kline]) -> HashSet<u64> {
    let mut gone = HashSet::new();
    for target in drawings {
        let Some((letter, at, drawn)) = letter_of(target) else {
            continue;
        };
        let scope: &[&str] = match letter {
            "β" => &LETTERS,
            "β₁" => &LETTERS[3..],
            _ => continue,
        };
        let Some(end) = touch_time(bars, at).filter(|end| drawn < *end) else {
            continue;
        };
        gone.extend(drawings.iter().filter_map(|other| {
            let (letter, _, drawn) = letter_of(other)?;
            (scope.contains(&letter) && drawn < end).then(|| other.id())
        }));
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;

    fn bar(minute: i64, low: f64, high: f64) -> Kline {
        Kline {
            open_time: minute * 60_000,
            close_time: minute * 60_000 + 59_999,
            open: low,
            high,
            low,
            close: high,
            volume: 0.0,
        }
    }

    fn ray(id: u64, letter: &str, minute: i64, price: f64, drawn: i64) -> Drawing {
        let at = Anchor {
            time_ms: minute * 60_000,
            price,
        };
        let style = template(letter).expect("a letter").style;
        let mut ray = Drawing::build(Tool::HorizontalRay, id, &[at], style).expect("a ray");
        ray.set_text(letter);
        ray.filing_mut().expect("filed").drawn_at = Some(drawn * 60_000);
        ray
    }

    #[test]
    fn every_letter_has_its_look() {
        for letter in LETTERS {
            assert_eq!(template(letter).expect(letter).tool, Tool::HorizontalRay);
        }
    }

    #[test]
    fn a_level_is_touched_once_the_price_has_left_it_and_comes_back() {
        let bars = [
            bar(0, 9.0, 10.0),
            bar(1, 9.5, 10.0),
            bar(2, 8.0, 9.0),
            bar(3, 9.0, 9.9),
            bar(4, 9.5, 11.0),
        ];
        let at = Anchor {
            time_ms: 0,
            price: 10.0,
        };
        assert_eq!(touch_time(&bars, at), Some(4 * 60_000));
        assert_eq!(touch_time(&bars[..4], at), None);
    }

    /// Four 15-minute candles an hour, from the lows and highs given.
    fn quarters(ranges: &[(f64, f64)]) -> Vec<Kline> {
        (0i64..)
            .zip(ranges)
            .map(|(index, (low, high))| bar(index * 15, *low, *high))
            .collect()
    }

    const HOUR: i64 = 3_600_000;

    fn hourly(bars: &[Kline], price: f64) -> Option<i64> {
        let hour = Timeframe::parse("1h").expect("an hour");
        level_touch(bars, None, Anchor { time_ms: 0, price }, hour)
    }

    #[test]
    fn a_touch_inside_the_candles_of_the_lines_own_timeframe_does_not_count() {
        let mut ranges = vec![(9.0, 10.0); 4];
        // Leaves 10 and comes back within one hour, which as an hourly candle never left it.
        ranges.extend([(8.0, 9.0), (8.0, 9.0), (9.0, 11.0), (8.0, 9.0)]);
        let bars = quarters(&ranges);
        let at = Anchor { time_ms: 0, price: 10.0 };
        assert!(touch_time(&bars, at).is_some());
        assert_eq!(hourly(&bars, 10.0), None);
        // A whole hour away, then back in the third quarter of the next.
        ranges.extend([(7.0, 8.0); 4]);
        ranges.extend([(7.0, 8.0), (8.0, 9.0), (9.0, 10.5), (9.0, 11.0)]);
        let bars = quarters(&ranges);
        assert_eq!(hourly(&bars, 10.0), Some(3 * HOUR + 30 * 60_000));
    }

    #[test]
    fn a_shorter_chart_without_the_lines_start_remembers_the_touch() {
        let mut ranges = vec![(9.0, 10.0); 4];
        ranges.extend([(7.0, 8.0); 4]);
        ranges.extend([(9.0, 10.25); 4]);
        ranges.extend([(7.0, 8.0); 12]);
        let bars = quarters(&ranges);
        assert_eq!(hourly(&bars[13..], 10.2), None, "not seen yet");
        assert_eq!(hourly(&bars, 10.2), Some(2 * HOUR));
        assert_eq!(hourly(&bars[13..], 10.2), Some(2 * HOUR));
    }

    #[test]
    fn a_taken_beta_ends_the_letters_drawn_before_it() {
        let bars = [
            bar(0, 15.0, 20.0),
            bar(1, 10.0, 14.0),
            bar(2, 12.0, 16.0),
            bar(3, 9.0, 13.0),
            bar(4, 9.0, 12.0),
        ];
        let drawings = [
            ray(1, "α", 0, 20.0, 2),
            ray(2, "β", 1, 10.0, 2),
            ray(3, "α", 2, 16.0, 4),
        ];
        assert_eq!(taken(&drawings, &bars), HashSet::from([1, 2]));
        assert!(taken(&drawings, &bars[..3]).is_empty());
    }
}
