//! The colours of a chart template small enough to show beside its name: its canvas, a rising and
//! a falling candle, and the zones of the positions it brings. Pure: no egui types.

use crate::model::ChartAppearance;
use crate::model::chart::canvas::BackgroundMode;
use crate::model::chart::kind::Rgba;

/// One candle's colours; a part the template switches off is `None`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CandleColors {
    pub body: Option<Rgba>,
    pub border: Option<Rgba>,
    pub wick: Option<Rgba>,
}

/// The profit and stop zones of a position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ZoneColors {
    pub profit: Rgba,
    pub stop: Rgba,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TemplateSwatch {
    /// `None` follows the app's theme.
    pub background: Option<Rgba>,
    pub up: CandleColors,
    pub down: CandleColors,
    /// `None` when the template leaves positions as they are.
    pub zones: Option<ZoneColors>,
}

impl TemplateSwatch {
    pub fn new(look: &ChartAppearance, zones: Option<ZoneColors>) -> Self {
        let candles = &look.style.candles;
        let candle = |fallback: [u8; 3], body: Option<Rgba>, border: Option<Rgba>, wick: Option<Rgba>| {
            let [r, g, b] = fallback;
            let color = body.unwrap_or([r, g, b, 255]);
            CandleColors {
                body: candles.body.then_some(color),
                border: candles.border.then_some(border.unwrap_or(color)),
                wick: candles.wick.then_some(wick.unwrap_or(color)),
            }
        };
        let background = &look.canvas.background;
        Self {
            background: match background.mode {
                BackgroundMode::Solid => background.solid,
                BackgroundMode::Gradient => background.top,
            },
            up: candle(
                look.bullish,
                candles.up_body,
                candles.up_border,
                candles.up_wick,
            ),
            down: candle(
                look.bearish,
                candles.down_body,
                candles.down_border,
                candles.down_wick,
            ),
            zones,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swatch_takes_the_candles_own_colours_and_falls_back_to_the_palette() {
        let mut look = ChartAppearance {
            bullish: [1, 2, 3],
            bearish: [4, 5, 6],
            ..ChartAppearance::default()
        };
        look.style.candles.up_body = None;
        look.style.candles.up_border = None;
        look.style.candles.down_body = Some([7, 8, 9, 255]);
        look.style.candles.down_wick = Some([10, 11, 12, 255]);
        let swatch = TemplateSwatch::new(&look, None);
        assert_eq!(swatch.up.body, Some([1, 2, 3, 255]));
        assert_eq!(swatch.up.border, Some([1, 2, 3, 255]));
        assert_eq!(swatch.down.body, Some([7, 8, 9, 255]));
        assert_eq!(swatch.down.wick, Some([10, 11, 12, 255]));
        look.style.candles.wick = false;
        assert_eq!(TemplateSwatch::new(&look, None).down.wick, None);
    }
}
