//! Drawing themes: the styles that go with a chart template, and repainting drawings with them.
//!
//! A theme changes how a drawing looks and never what it says or measures: anchors, words,
//! visibility, locking, extensions, level lists and a position's account and risk stay the
//! drawing's own. The look a drawing had before its first repaint is kept, so a template named
//! "OLD ..." can give it back.

use super::style::{DrawingStyle, MiddleLine, TextStyle};
use super::synced::FIRST_ID;
use super::template::{POSITION_OUTLINE, is_position};
use super::tool::Tool;
use super::{Anchor, Drawing, DrawingCommand};
use crate::model::fib::style::{FibLevel, FibStyle};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A theme's styles by tool name ("TrendLine"). "TrendLine|dlv" and "TrendLine|$" are for the
/// drawings whose words are "dlv", or start with "$".
pub type ThemeStyles = HashMap<String, DrawingStyle>;

/// What one drawing looked like before its first repaint.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Original {
    pub layout: u64,
    pub anchors: Vec<Anchor>,
    pub style: DrawingStyle,
}

/// The kept looks, by drawing.
pub type Originals = HashMap<String, Vec<Original>>;

/// Where the drawings being repainted are.
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    pub layout: u64,
    pub chart: u64,
    pub market: &'a str,
}

/// Whether the chart template `name` gives drawings their original look back.
pub fn restores_originals(name: &str) -> bool {
    name.trim_start()
        .get(..3)
        .is_some_and(|start| start.eq_ignore_ascii_case("old"))
}

/// Whether the drawing template `name` belongs to the theme `theme`.
pub fn belongs_to(name: &str, theme: &str) -> bool {
    name == theme
        || name
            .strip_suffix(theme)
            .is_some_and(|rest| rest.ends_with("· "))
}

/// The styles new drawings take from `theme`: those of the keys that are a tool's name alone.
pub fn new_drawing_styles(
    theme: &ThemeStyles,
) -> impl Iterator<Item = (Tool, DrawingStyle)> + '_ {
    theme.iter().filter_map(|(key, style)| {
        let name = serde_json::Value::String(key.clone());
        let tool: Tool = serde_json::from_value(name).ok()?;
        Some((tool, style.sanitized()))
    })
}

/// The commands that repaint `drawings` with `theme`. With `restore`, a drawing whose look was
/// kept in `originals` gets that back instead. The look a drawing is about to lose is added to
/// `originals` the first time, and never written over; a look that is one of the `worn` themes'
/// is not an original (the drawing was made or repainted under it), so "OLD ..." repaints it.
pub fn repaint(
    drawings: &[Drawing],
    place: Place<'_>,
    theme: Option<&ThemeStyles>,
    restore: bool,
    worn: &[&ThemeStyles],
    originals: &mut Originals,
) -> Vec<DrawingCommand> {
    drawings
        .iter()
        .filter_map(|drawing| {
            let tool = drawing.tool()?;
            let current = *drawing.style()?;
            let name = tool_name(tool)?;
            // A shared drawing's id is its own everywhere; a chart's own are numbered by chart.
            let id = drawing.stored_id();
            let shared = id >= FIRST_ID;
            let key = if shared {
                id.to_string()
            } else {
                format!("{}:{}:{name}:{id}", place.chart, place.market)
            };
            let anchors = drawing.anchors();
            let kept = originals
                .get(&key)
                .and_then(|kept| {
                    kept.iter().find(|original| {
                        shared || original.layout == place.layout || original.anchors == anchors
                    })
                })
                .map(|original| original.style);
            let style = match kept {
                Some(original) if restore => restored(tool, current, original),
                _ => repainted(tool, current, style_in(theme?, &name, drawing.text())?),
            };
            let mut next = drawing.clone();
            next.set_style(style);
            if next == *drawing {
                return None;
            }
            let themed = worn.iter().any(|worn| {
                style_in(worn, &name, drawing.text())
                    .is_some_and(|theirs| repainted(tool, current, theirs) == current)
            });
            if kept.is_none() && !themed {
                originals.entry(key).or_default().push(Original {
                    layout: place.layout,
                    anchors,
                    style: current,
                });
            }
            Some(DrawingCommand::Replace {
                id: drawing.id(),
                drawing: next,
            })
        })
        .collect()
}

fn tool_name(tool: Tool) -> Option<String> {
    match serde_json::to_value(tool) {
        Ok(serde_json::Value::String(name)) => Some(name),
        _ => None,
    }
}

/// The theme's style for a drawing of `tool` that says `text`.
fn style_in<'a>(theme: &'a ThemeStyles, tool: &str, text: &str) -> Option<&'a DrawingStyle> {
    let text = text.trim();
    let variant = if text.eq_ignore_ascii_case("dlv") {
        Some("dlv")
    } else {
        text.starts_with('$').then_some("$")
    };
    variant
        .and_then(|variant| theme.get(&format!("{tool}|{variant}")))
        .or_else(|| theme.get(tool))
}

/// `current` with the looks of `from`, and everything else as it was.
fn repainted(tool: Tool, current: DrawingStyle, from: &DrawingStyle) -> DrawingStyle {
    let mut style = current;
    style.stroke = if is_position(tool) {
        POSITION_OUTLINE
    } else {
        from.stroke
    };
    style.fill = from.fill;
    style.border = from.border;
    style.middle_line = from.middle_line;
    style.head_start = from.head_start;
    style.head_end = from.head_end;
    style.middle_point = from.middle_point;
    style.text = TextStyle {
        orientation: current.text.orientation,
        ..from.text
    };
    style.emoji_fill = from.emoji_fill;
    style.use_one_color = from.use_one_color;
    for (level, theirs) in style.pitchfork_levels.iter_mut().zip(from.pitchfork_levels) {
        level.line.color = theirs.line.color;
    }
    for (level, theirs) in style.channel_levels.iter_mut().zip(from.channel_levels) {
        level.line.color = theirs.line.color;
    }
    paint(&mut style.regression.base, from.regression.base);
    paint(&mut style.regression.upper, from.regression.upper);
    paint(&mut style.regression.lower, from.regression.lower);

    style.position.profit = from.position.profit;
    style.position.stop = from.position.stop;
    style.position.success = from.position.success;
    style.position.failure = from.position.failure;
    style.position.label = from.position.label;

    style.ghost.up = from.ghost.up;
    style.ghost.down = from.ghost.down;
    style.ghost.up_border = from.ghost.up_border;
    style.ghost.down_border = from.ghost.down_border;
    style.ghost.wick = from.ghost.wick;

    for (band, theirs) in style.vwap.bands.iter_mut().zip(from.vwap.bands) {
        band.color = theirs.color;
    }
    style.profile.up = from.profile.up;
    style.profile.down = from.profile.down;
    style.profile.poc_color = from.profile.poc_color;
    style.profile.poc_dash = from.profile.poc_dash;
    style.profile.value_area_color = from.profile.value_area_color;
    style.profile.value_area_dash = from.profile.value_area_dash;
    style.measure.label = from.measure.label;

    if let Some(theirs) = &from.fib
        && let Some(mut fib) = current.fib.or_else(|| FibStyle::for_tool(tool))
    {
        let before = fib;
        color_levels(fib.levels.as_mut_slice(), theirs.levels.as_slice());
        color_levels(fib.second.as_mut_slice(), theirs.second.as_slice());
        color_levels(fib.third.as_mut_slice(), theirs.third.as_slice());
        paint(&mut fib.grid, theirs.grid);
        if fib != before {
            style.fib = Some(fib);
        }
    }
    style
}

/// `current` with the looks `original` had.
fn restored(tool: Tool, current: DrawingStyle, original: DrawingStyle) -> DrawingStyle {
    let fib = original.fib.or_else(|| FibStyle::for_tool(tool));
    let mut style = repainted(tool, current, &DrawingStyle { fib, ..original });
    // A drawing that carried no levels of its own carries none again.
    if original.fib.is_none() && style.fib == fib {
        style.fib = None;
    }
    style
}

/// A line's colour, width and dash; whether it is drawn stays as it was.
fn paint(line: &mut MiddleLine, from: MiddleLine) {
    line.color = from.color;
    line.width = from.width;
    line.dash = from.dash;
}

/// Colours each level as the theme colours the level of the same ratio.
fn color_levels(levels: &mut [FibLevel], from: &[FibLevel]) {
    for level in levels {
        if let Some(theirs) = from
            .iter()
            .find(|theirs| theirs.ratio == level.ratio && theirs.alt == level.alt)
        {
            level.color = theirs.color;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::drawings::apply_commands;

    #[test]
    fn a_theme_recolours_a_positions_zones_and_keeps_its_outline() {
        let tool = Tool::LongPosition;
        let mut from = tool.default_style();
        from.stroke.color = [0, 0, 0, 255];
        from.stroke.width = 2.0;
        from.position.profit = [1, 2, 3, 40];
        let style = repainted(tool, tool.default_style(), &from);
        assert_eq!(style.stroke, POSITION_OUTLINE);
        assert_eq!(style.position.profit, [1, 2, 3, 40]);
        let line = repainted(Tool::TrendLine, Tool::TrendLine.default_style(), &from);
        assert_eq!(line.stroke, from.stroke, "a line takes the theme's");
    }

    #[test]
    fn a_theme_repaints_the_look_only_and_the_original_comes_back() {
        let anchors = [(0, 100.0), (60_000, 110.0)]
            .map(|(time_ms, price)| Anchor { time_ms, price });
        let tool = Tool::TrendLine;
        let mut line = Drawing::build(tool, 1, &anchors, tool.default_style()).expect("line");
        line.set_text("DLV");
        let mut mine = *line.style().expect("style");
        mine.extend_right = true;
        mine.position.account = 5_000.0;
        line.set_style(mine);

        let mut plain = tool.default_style();
        plain.stroke.color = [1, 2, 3, 255];
        let mut delivery = plain;
        delivery.stroke.color = [4, 5, 6, 255];
        let first = ThemeStyles::from([
            ("TrendLine".to_owned(), plain),
            ("TrendLine|dlv".to_owned(), delivery),
        ]);
        let second = ThemeStyles::from([("TrendLine".to_owned(), plain)]);
        let place = Place {
            layout: 7,
            chart: 1,
            market: "BTC",
        };
        let mut originals = Originals::new();
        let mut drawings = vec![line.clone()];

        let commands = repaint(&drawings, place, Some(&first), false, &[], &mut originals);
        assert!(apply_commands(&mut drawings, commands));
        let style = *drawings[0].style().expect("style");
        assert_eq!(style.stroke.color, [4, 5, 6, 255]);
        assert!(style.extend_right);
        assert_eq!(style.position.account, 5_000.0);
        assert_eq!(drawings[0].text(), "DLV");

        let commands = repaint(&drawings, place, Some(&second), false, &[&first], &mut originals);
        assert!(apply_commands(&mut drawings, commands));
        assert_eq!(drawings[0].style().unwrap().stroke.color, [1, 2, 3, 255]);

        // The second theme did not write over what was kept.
        let commands = repaint(&drawings, place, None, true, &[], &mut originals);
        assert!(apply_commands(&mut drawings, commands));
        assert_eq!(drawings[0].style(), line.style());

        // A drawing born under a theme has no look of its own to go back to: OLD repaints it.
        let mut born = line.clone();
        born.set_style(delivery);
        born.set_text("");
        born.set_style(plain);
        let mut drawings = vec![born];
        let mut originals = Originals::new();
        let mut old = plain;
        old.stroke.color = [9, 9, 9, 255];
        let old = ThemeStyles::from([("TrendLine".to_owned(), old)]);
        let commands = repaint(&drawings, place, Some(&old), true, &[&second], &mut originals);
        assert!(apply_commands(&mut drawings, commands));
        assert_eq!(drawings[0].style().unwrap().stroke.color, [9, 9, 9, 255]);
        assert!(originals.is_empty());
    }
}
