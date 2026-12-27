//! Custom build: the stretch of time a chart shows, kept through a change of timeframe: the same
//! dates on other bars, instead of the newest ones.

use super::*;
use crate::model::chart::viewport::VerticalViewport;
use degenview_market_core::Timeframe;

/// Fewer bars than this say nothing: a day looked at on a weekly chart shows the months around it.
const FEWEST: f64 = 40.0;
/// More would be thinner than a line: years looked at on a five-minute chart show their middle.
const MOST: f64 = 1_000.0;

/// What a chart showed: from the open of its first bar to the end of its last, and its prices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldPlace {
    from: i64,
    to: i64,
    vertical: VerticalViewport,
}

impl HeldPlace {
    fn middle(&self) -> i64 {
        self.from + (self.to - self.from) / 2
    }

    /// The moment the candles of `timeframe` have to go back to for the place to be shown.
    pub fn reach(&self, timeframe: Timeframe) -> i64 {
        self.from.max(self.middle().saturating_sub(timeframe.nominal_ms().saturating_mul(MOST as i64)))
    }
}

/// Where a view stands: how many bars it shows and the first of them. The same as long as nobody
/// moves it, whatever bars arrive after it or are loaded before it.
pub type ViewMark = (usize, i64);

impl ChartCard {
    /// The place in view on `candles`; `None` with the newest bar in it, which a chart goes on
    /// following.
    pub fn place_in_view(&self, candles: &[Kline], timeframe: Timeframe) -> Option<HeldPlace> {
        let horizontal = &self.viewport.horizontal;
        // Bars made of price moves have no dates to keep.
        if self.appearance.style.chart_type.is_synthetic()
            || horizontal.right_offset <= 0.0
            || horizontal.shows_newest(self.reserved_slots()) {
            return None;
        }
        let (from, last) = self.visible_open_range(candles)?;
        let after = candles.partition_point(|bar| bar.open_time <= last);
        let to = candles.get(after).map_or(last + timeframe.nominal_ms(), |bar| bar.open_time);
        Some(HeldPlace { from, to, vertical: self.viewport.vertical })
    }

    pub fn view_mark(&self, candles: &[Kline]) -> Option<ViewMark> {
        let widths = self.bar_widths(candles);
        let axis = self.bar_axis(candles.len(), widths.as_deref());
        let visible = self.viewport.horizontal.visible;
        let units = axis.right_edge(self.viewport.horizontal.right_offset) - (visible + axis.reserved) as f64;
        let index = (axis.slot_at(units).round().max(0.0) as usize).min(candles.len().checked_sub(1)?);
        Some((visible, candles[index].open_time))
    }

    /// Whether nobody has moved the view since it was reset.
    pub fn is_at_rest(&self) -> bool {
        self.viewport.horizontal == Default::default()
    }

    /// Shows `place` on `candles`: its dates from edge to edge, as far as their bars can be read.
    pub fn go_to_place(&mut self, place: HeldPlace, candles: &[Kline]) -> Scrolled {
        let Some(first) = candles.first() else {
            return Scrolled::NoBars;
        };
        let widths = self.bar_widths(candles);
        let axis = self.bar_axis(candles.len(), widths.as_deref());
        let horizontal = &mut self.viewport.horizontal;
        if place.to <= first.open_time {
            horizontal.right_offset = horizontal.offset_limits(axis).1;
            return Scrolled::BeforeHistory;
        }
        let left = candles.partition_point(|bar| bar.open_time <= place.from).saturating_sub(1);
        let right = candles.partition_point(|bar| bar.open_time < place.to);
        let (left, right) = (axis.units_at(left as f64), axis.units_at(right as f64));
        let across = right - left;
        let shown = across.clamp(FEWEST, MOST);
        horizontal.set_visible((shown.round() as usize).saturating_sub(axis.reserved), axis);
        let edge = if shown == across {
            right
        } else {
            // By the date: where some candles are missing, half the bars are not half the time.
            let middle = candles.partition_point(|bar| bar.open_time <= place.middle()).max(1);
            axis.units_at(middle as f64 - 0.5) + shown / 2.0
        };
        horizontal.right_offset = axis.offset_at(edge);
        horizontal.clamp(axis);
        // The prices placed by hand fit those dates, not others.
        if shown == across {
            self.viewport.vertical = place.vertical;
        }
        Scrolled::Done
    }
}
