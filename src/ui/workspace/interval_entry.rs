//! Custom build: the timeframe typed over the charts, as on TradingView. A digit pressed while
//! nothing else takes the keyboard opens a small sheet that holds it; the rest is typed there and
//! Return charts it. The sheet keeps the text itself rather than in a text field, so the keys that
//! arrive before it is first drawn are not lost.

use crate::i18n::tr;
use crate::model::labels;
use crate::ui::kit::hints::{Hint, hint_row};
use crate::ui::kit::timeframe_picker::cannot_chart;
use crate::ui::kit::{MEDIUM, REGULAR, SEMIBOLD, galley, sheet, size};
use crate::ui::theme;
use degenview_market_core::{Listing, Timeframe, TimeframeParseError};
use eframe::egui::{self, Align2, Event, Key, Sense, pos2, vec2};

const WIDTH: f32 = 280.0;
const INSET: f32 = 20.0;
const HEIGHT: f32 = 150.0;
const TYPED_SIZE: f32 = 34.0;
/// More than any timeframe takes.
const MAX_TYPED: usize = 6;

/// The open sheet.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct IntervalEntry {
    typed: String,
}

/// How a frame's keys left the sheet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Entered {
    /// Still being typed.
    Open,
    Cancelled,
    Chart(Timeframe),
}

/// The timeframe `typed` says: `15` is minutes, `4h`, `1D`, `1W`, and `1M` a month (`1m` a
/// minute), as in the timeframe picker's field.
fn read_typed(typed: &str) -> Result<Timeframe, TimeframeParseError> {
    // TODO(human): let a unit alone (`D`, `W`, `M`, `h`) stand for one of it, as on TradingView.
    Timeframe::parse(typed)
}

impl IntervalEntry {
    /// Opens on the digits typed this frame, taking them from the input; `None` where the first
    /// thing typed is no digit.
    pub fn opened_by(ctx: &egui::Context) -> Option<Self> {
        let starts = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                Event::Text(text) => Some(text.starts_with(|c: char| c.is_ascii_digit())),
                _ => None,
            })
        });
        if starts != Some(true) {
            return None;
        }
        let mut entry = Self::default();
        entry.take_text(ctx);
        Some(entry)
    }

    /// Adds what was typed this frame.
    fn take_text(&mut self, ctx: &egui::Context) {
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let Event::Text(text) = event else {
                    return true;
                };
                for character in text.chars().filter(char::is_ascii_alphanumeric) {
                    if self.typed.len() < MAX_TYPED {
                        self.typed.push(character);
                    }
                }
                false
            });
        });
    }

    /// Acts on the frame's keys and spends them. `sources` are the markets the pick would reach:
    /// Return does nothing for a timeframe one of them cannot draw.
    pub fn take_keys(&mut self, ctx: &egui::Context, sources: &[Listing]) -> Entered {
        self.take_text(ctx);
        let (mut erased, mut enter, mut escape) = (0, false, false);
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let Event::Key { key, pressed, .. } = event else {
                    return true;
                };
                if *pressed {
                    match key {
                        Key::Backspace => erased += 1,
                        Key::Enter => enter = true,
                        Key::Escape => escape = true,
                        _ => {}
                    }
                }
                // A release is left for whatever saw the press.
                !*pressed
            });
        });
        for _ in 0..erased {
            self.typed.pop();
        }
        if escape || (erased > 0 && self.typed.is_empty()) {
            return Entered::Cancelled;
        }
        match read_typed(&self.typed) {
            Ok(timeframe) if enter && cannot_chart(sources, timeframe).is_none() => {
                Entered::Chart(timeframe)
            }
            _ => Entered::Open,
        }
    }

    /// Draws the sheet; `true` once a click beside it puts it away.
    pub fn show(&self, ctx: &egui::Context, sources: &[Listing]) -> bool {
        let id = egui::Id::unique("interval-entry");
        sheet::show_dismissable(ctx, id, WIDTH, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, HEIGHT), Sense::hover());
            let width = WIDTH - 2.0 * INSET;
            let centered = |ui: &egui::Ui, y: f32, text: &str, text_size, weight, color| {
                let text = galley(ui, text, text_size, weight, color, width);
                let at = Align2::CENTER_TOP
                    .anchor_size(pos2(rect.center().x, rect.top() + y), text.size());
                ui.painter().galley(at.min, text, color);
            };
            centered(
                ui,
                16.0,
                tr!("Change the timeframe"),
                size::BODY,
                SEMIBOLD,
                theme::text_primary(),
            );
            centered(ui, 40.0, &self.typed, TYPED_SIZE, MEDIUM, theme::text_primary());
            let said = match read_typed(&self.typed) {
                Ok(timeframe) => cannot_chart(sources, timeframe)
                    .unwrap_or_else(|| labels::timeframe_description(timeframe)),
                Err(error) => error.to_string(),
            };
            centered(
                ui,
                88.0,
                &said,
                size::SUBHEADLINE,
                REGULAR,
                theme::text_secondary(),
            );
            let row = egui::Rect::from_min_max(
                pos2(rect.left() + INSET, rect.bottom() - 34.0),
                pos2(rect.right() - INSET, rect.bottom() - 10.0),
            );
            hint_row(
                ui,
                row,
                vec![Hint::new(&["\u{21b5}"], tr!("chart it"))],
                size::SUBHEADLINE,
                &[],
            );
        })
        .1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource;
    use eframe::egui::{Modifiers, RawInput};

    fn key(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn text(typed: &str) -> Event {
        Event::Text(typed.to_owned())
    }

    /// Runs `act` on a frame with `events`.
    fn frame<R>(events: Vec<Event>, mut act: impl FnMut(&egui::Context) -> R) -> R {
        let input = RawInput {
            events,
            ..RawInput::default()
        };
        let mut result = None;
        let mut output = egui::Context::default().run_ui(input, |ui| {
            result.get_or_insert_with(|| act(ui.ctx()));
        });
        output.textures_delta.clear();
        result.unwrap()
    }

    #[test]
    fn a_digit_opens_it_and_a_letter_does_not() {
        assert_eq!(frame(vec![text("m")], IntervalEntry::opened_by), None);
        assert_eq!(frame(vec![], IntervalEntry::opened_by), None);
        let entry = frame(vec![text("1"), text("5")], IntervalEntry::opened_by).unwrap();
        assert_eq!(entry.typed, "15", "fast typing loses nothing");
    }

    #[test]
    fn return_charts_what_was_typed() {
        for (typed, timeframe) in [
            ("5", Timeframe::MINUTE_5),
            ("60", Timeframe::HOUR_1),
            ("4h", Timeframe::HOUR_4),
            ("1d", Timeframe::DAY_1),
            ("1M", Timeframe::MONTH_1),
            ("1m", Timeframe::MINUTE_1),
        ] {
            let mut entry = IntervalEntry::default();
            let entered = frame(vec![text(typed), key(Key::Enter)], |ctx| {
                entry.take_keys(ctx, &[])
            });
            assert_eq!(entered, Entered::Chart(timeframe), "{typed}");
        }
    }

    #[test]
    fn what_cannot_be_charted_stays_open() {
        let own: Listing = DataSource::Custom.into();
        for (typed, sources) in [("0", vec![]), ("4x", vec![]), ("1s", vec![Listing::from(DataSource::CoinGecko), own])] {
            let mut entry = IntervalEntry::default();
            let entered = frame(vec![text(typed), key(Key::Enter)], |ctx| {
                entry.take_keys(ctx, &sources)
            });
            assert_eq!(entered, Entered::Open, "{typed}");
        }
    }

    #[test]
    fn escape_and_erasing_everything_put_it_away() {
        for events in [vec![key(Key::Escape)], vec![key(Key::Backspace)]] {
            let mut entry = IntervalEntry {
                typed: "4".to_owned(),
            };
            let entered = frame(events, |ctx| entry.take_keys(ctx, &[]));
            assert_eq!(entered, Entered::Cancelled);
        }
    }
}
