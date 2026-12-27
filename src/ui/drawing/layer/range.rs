//! Custom build: the range letters α β γ α₁ β₁, and level lines that stop where the price comes
//! back to them. Nothing is deleted or rewritten: both are worked out from the bars the chart
//! draws, so rewinding a replay brings everything back.

use std::collections::HashSet;

use degenview_market_core::Kline;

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
