//! Custom build: the backtest's painted pieces: figure cards, small controls and charts. Flat, in
//! the app's theme; colour only for data (green and red for results, one per session).

use crate::backtest::session::Session;
use crate::backtest::stats::italian;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind,
    Ui, Vec2, pos2, vec2,
};

pub const RADIUS: f32 = 8.0;

pub fn up() -> Color32 {
    theme::up()
}

pub fn down() -> Color32 {
    theme::down()
}

pub fn result_color(value: f64) -> Color32 {
    if value > 1e-9 {
        up()
    } else if value < -1e-9 {
        down()
    } else {
        theme::text_secondary()
    }
}

pub fn session_color(session: Session) -> Color32 {
    match session {
        Session::Asia => Color32::from_rgb(176, 132, 255),
        Session::London => Color32::from_rgb(46, 196, 160),
        Session::NewYork => Color32::from_rgb(255, 159, 10),
        Session::Off => Color32::from_gray(140),
    }
}

// MARK: Numbers

pub fn r_text(r: f64) -> String {
    if r.abs() < 0.005 {
        "0,00R".to_owned()
    } else {
        italian(format!("{r:+.2}R"))
    }
}

/// Custom build: an amount of the simulated account, signed, with thousands: `+1.234 $`.
/// Under a thousand the cents show too, where there are any: a small account moves by them.
pub fn money_text(value: f64, signed: bool) -> String {
    let cents = (value.abs() * 100.0).round() as i64;
    if cents < 100_000 && cents % 100 != 0 {
        let sign = if value < 0.0 {
            "−"
        } else if signed {
            "+"
        } else {
            ""
        };
        return format!("{sign}{},{:02} $", cents / 100, cents % 100);
    }
    let rounded = value.round();
    let digits = format!("{}", rounded.abs() as i64);
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(digit);
    }
    let sign = if rounded < 0.0 {
        "−"
    } else if signed && rounded > 0.0 {
        "+"
    } else {
        ""
    };
    format!("{sign}{grouped} $")
}

/// [`money_text`] to the cent whatever its size: `+1.234,50 $`.
pub fn money_exact(value: f64, signed: bool) -> String {
    let cents = (value.abs() * 100.0).round() as i64;
    let whole = money_text((cents / 100) as f64, false);
    let sign = match cents {
        0 => "",
        _ if value < 0.0 => "−",
        _ if signed => "+",
        _ => "",
    };
    format!("{sign}{},{:02} $", whole.trim_end_matches(" $"), cents % 100)
}

/// A signed % with a comma, beside [`money_exact`].
pub fn percent_exact(value: f64) -> String {
    signed_percent(value)
}

/// A price to the places a quote of its size is written in: gold and indices to 2, JPY pairs to
/// 3, other forex to 5.
pub fn trim(price: f64) -> String {
    let magnitude = price.abs();
    let places = if magnitude >= 500.0 {
        2
    } else if magnitude >= 20.0 {
        3
    } else {
        5
    };
    format!("{price:.places$}")
}

pub fn percent_text(fraction: Option<f64>) -> String {
    fraction.map_or("—".to_owned(), |f| format!("{:.0}%", f * 100.0))
}

pub fn signed_percent(value: f64) -> String {
    if value.abs() < 0.005 {
        "0,00%".to_owned()
    } else {
        italian(format!("{value:+.2}%"))
    }
}

pub fn pf_text(pf: Option<f64>) -> String {
    match pf {
        None => "—".to_owned(),
        Some(pf) if pf.is_infinite() => "∞".to_owned(),
        Some(pf) => italian(format!("{pf:.2}")),
    }
}

pub fn pips_text(pips: f64) -> String {
    if pips.abs() < 0.05 {
        "0".to_owned()
    } else {
        italian(format!("{pips:+.1}"))
    }
}

pub fn duration_text(ms: i64) -> String {
    let minutes = ms / 60_000;
    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 60 * 48 {
        format!("{}h {:02}m", minutes / 60, minutes % 60)
    } else {
        format!("{}g {}h", minutes / 1440, (minutes % 1440) / 60)
    }
}

// MARK: Text

pub fn caption(ui: &mut Ui, value: &str) {
    wrapped(ui, kit::text(value, size::CAPTION + 1.0, REGULAR, theme::text_secondary()));
}

/// A label that wraps at the width it is given (a sheet's first, sizing pass would otherwise
/// stretch it, and the sheet with it, to one long line).
pub fn wrapped(ui: &mut Ui, text: egui::RichText) -> Response {
    ui.add(egui::Label::new(text).wrap())
}

pub fn paint_text(
    ui: &Ui,
    at: Pos2,
    align: Align2,
    value: &str,
    text_size: f32,
    weight: f32,
    color: Color32,
) -> Rect {
    let galley = kit::galley(ui, value, text_size, weight, color, f32::INFINITY);
    let rect = align.anchor_size(at, galley.size());
    ui.painter().galley(rect.min, galley, color);
    rect
}

/// [`paint_text`] cut with an ellipsis where it is wider than `room`.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_within(
    ui: &Ui,
    at: Pos2,
    align: Align2,
    value: &str,
    text_size: f32,
    weight: f32,
    color: Color32,
    room: f32,
) -> Rect {
    let galley = kit::galley(ui, value, text_size, weight, color, room.max(1.0));
    let rect = align.anchor_size(at, galley.size());
    ui.painter().galley(rect.min, galley, color);
    rect
}

// MARK: Controls

/// A flat button: a faint plate, brighter on hover. `selected` lights it like a chosen segment.
pub fn flat_button(
    ui: &mut Ui,
    label: &str,
    width: Option<f32>,
    enabled: bool,
    dot: Option<Color32>,
) -> Response {
    let color = if enabled {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    let galley = kit::galley(ui, label, size::CALLOUT, MEDIUM, color, f32::INFINITY);
    let dot_room = if dot.is_some() { 14.0 } else { 0.0 };
    let natural = galley.size().x + dot_room + 20.0;
    let size = vec2(width.unwrap_or(natural), 26.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let fill = match (enabled, response.is_pointer_button_down_on(), response.hovered()) {
        (false, _, _) => 0.04,
        (true, true, _) => 0.2,
        (true, false, true) => 0.13,
        _ => 0.08,
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, kit::primary(fill));
    let content = galley.size().x + dot_room;
    let mut x = rect.center().x - content / 2.0;
    if let Some(dot) = dot {
        painter.circle_filled(pos2(x + 4.0, rect.center().y), 3.5, dot);
        x += dot_room;
    }
    painter.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// The one button a screen is for: a plate of ink with the ground's colour for its words.
pub fn ink_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    plate_button(ui, None, label, enabled, true)
}

/// A button beside it: a hairline round its words, an icon before them if it has one.
pub fn line_button(ui: &mut Ui, icon: Option<Icon>, label: &str, enabled: bool) -> Response {
    plate_button(ui, icon, label, enabled, false)
}

pub const BUTTON_HEIGHT: f32 = 30.0;

fn plate_button(ui: &mut Ui, icon: Option<Icon>, label: &str, enabled: bool, ink: bool) -> Response {
    const ICON: f32 = 14.0;
    let color = match (ink, enabled) {
        (true, true) => theme::chrome(),
        (false, true) => theme::text_primary(),
        (_, false) => theme::text_tertiary(),
    };
    let galley = kit::galley(ui, label, size::BODY, REGULAR, color, f32::INFINITY);
    let icon_room = if icon.is_some() { ICON + 7.0 } else { 0.0 };
    let wide = vec2(galley.size().x + icon_room + 26.0, BUTTON_HEIGHT);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(wide, sense);
    let response = crate::ui::accessibility::label(response, label);
    let (hovered, pressed) = (response.hovered(), response.is_pointer_button_down_on());
    let painter = ui.painter();
    if ink {
        let fade = match (enabled, pressed, hovered) {
            (false, ..) => 0.12,
            (_, true, _) => 0.7,
            (_, _, true) => 0.85,
            _ => 1.0,
        };
        painter.rect_filled(rect, RADIUS, theme::text_primary().gamma_multiply(fade));
    } else {
        painter.rect_filled(rect, RADIUS, theme::surface());
        if enabled && (hovered || pressed) {
            painter.rect_filled(rect, RADIUS, kit::primary(if pressed { 0.12 } else { 0.05 }));
        }
        painter.rect_stroke(rect, RADIUS, Stroke::new(1.0, theme::border()), StrokeKind::Inside);
    }
    let mut x = rect.left() + 13.0;
    if let Some(icon) = icon {
        let at = Rect::from_center_size(pos2(x + ICON / 2.0, rect.center().y), vec2(ICON, ICON));
        icons::paint(painter, at, icon, theme::text_secondary());
        x += icon_room;
    }
    painter.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
    if response.has_focus() {
        kit::focus::paint_ring(ui.painter(), rect, RADIUS);
    }
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// One line of [`diverging`]: its name, its net R and what a hover says.
pub struct Bar {
    pub label: String,
    pub net: f64,
    pub tip: String,
}

/// Net results either side of one line: green to the right, red to the left, each as long as its
/// share of the widest.
pub fn diverging(ui: &mut Ui, width: f32, rows: &[Bar]) {
    let widest = rows.iter().map(|row| row.net.abs()).fold(0.5, f64::max);
    let (name, value) = ((width * 0.34).min(116.0), 68.0);
    let half = (width - name - value) / 2.0 - 4.0;
    for row in rows {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 31.0), Sense::hover());
        let y = rect.center().y;
        paint_text_within(ui, pos2(rect.left(), y), Align2::LEFT_CENTER, &row.label, size::BODY, REGULAR, theme::text_primary(), name - 8.0);
        let middle = rect.left() + name + half;
        ui.painter().vline(middle, rect.shrink2(vec2(0.0, 6.0)).y_range(), Stroke::new(1.0, theme::border()));
        let long = half * (row.net.abs() / widest) as f32;
        if long >= 1.0 {
            let ends = if row.net < 0.0 { middle - long..=middle } else { middle..=middle + long };
            let bar = Rect::from_x_y_ranges(ends, y - 4.0..=y + 4.0);
            ui.painter().rect_filled(bar, 2.0, result_color(row.net).gamma_multiply(0.75));
        }
        paint_text(ui, pos2(rect.right(), y), Align2::RIGHT_CENTER, &r_text(row.net), size::BODY, REGULAR, result_color(row.net));
        if !row.tip.is_empty() {
            response.on_hover_text(&row.tip);
        }
    }
}

/// A row of choices in one well; returns the one clicked.
pub fn segmented(ui: &mut Ui, options: &[&str], selected: usize, min_width: f32) -> Option<usize> {
    let height = 26.0;
    // Each segment is as wide as its label (measured bold, as it is drawn when chosen) plus a
    // margin; room past that, up to `min_width`, is shared out evenly.
    let natural: Vec<f32> = options
        .iter()
        .map(|option| kit::galley(ui, option, size::CALLOUT, SEMIBOLD, theme::text_primary(), f32::INFINITY).size().x + 24.0)
        .collect();
    let fitted = natural.iter().sum::<f32>() + 6.0;
    let width = fitted.max(min_width);
    let extra = (width - fitted) / options.len().max(1) as f32;
    // The well's own id names its segments, so two rows of choices with the same labels never
    // share one.
    let (rect, well) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter().clone();
    kit::outline::paint_track(&painter, rect, RADIUS, kit::outline::Wash::Rest);
    let mut left = rect.left() + 3.0;
    let mut clicked = None;
    for (index, option) in options.iter().enumerate() {
        let segment = natural[index] + extra;
        let cell = Rect::from_min_size(pos2(left, rect.top() + 3.0), vec2(segment, height - 6.0));
        left += segment;
        let response = ui.interact(cell, well.id.with(("segment", index)), Sense::click());
        let chosen = index == selected;
        if chosen {
            kit::outline::paint_plate(&painter, cell, RADIUS - 3.0, false);
        } else if response.hovered() {
            painter.rect_filled(cell, RADIUS - 3.0, kit::primary(0.07));
        }
        let color = if chosen {
            theme::text_primary()
        } else {
            theme::text_secondary()
        };
        paint_text(
            ui,
            cell.center(),
            Align2::CENTER_CENTER,
            option,
            size::CALLOUT,
            if chosen { SEMIBOLD } else { REGULAR },
            color,
        );
        if response.clicked() {
            clicked = Some(index);
        }
    }
    clicked
}

// MARK: Charts

/// The R equity, trade by trade: one line of ink over a faint ground reaching to zero, and where it
/// stands now. The figures beside it say what is won and lost; the line only shows the way.
pub fn equity_chart(ui: &mut Ui, size: Vec2, points: &[(f64, f64)]) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().clone();
    let plot = Rect::from_min_max(
        pos2(rect.left() + 58.0, rect.top() + 10.0),
        pos2(rect.right() - 8.0, rect.bottom() - 10.0),
    );
    if points.len() < 2 {
        return;
    }
    let equities = points.iter().map(|(equity, _)| *equity);
    let low = equities.clone().fold(0.0f64, f64::min);
    let high = equities.fold(0.0f64, f64::max);
    let span = (high - low).max(0.5);
    let x_of = |index: usize| {
        plot.left() + plot.width() * index as f32 / (points.len() - 1) as f32
    };
    let y_of = |value: f64| plot.bottom() - ((value - low) / span) as f32 * plot.height();
    let zero = y_of(0.0);
    painter.hline(plot.x_range(), zero, Stroke::new(1.0, theme::ink(44)));
    // Zero and the two ends, an end too close to zero left to it.
    let apart = |value: f64| value == 0.0 || (y_of(value) - zero).abs() >= 16.0;
    for value in [low, 0.0, high].into_iter().filter(|value| apart(*value)) {
        let label = if value == 0.0 { "0".to_owned() } else { r_text(value) };
        paint_text(ui, pos2(rect.left(), y_of(value)), Align2::LEFT_CENTER, &label, size::SUBHEADLINE, REGULAR, theme::text_secondary());
    }
    let line_points: Vec<Pos2> = points
        .iter()
        .enumerate()
        .map(|(index, (equity, _))| pos2(x_of(index), y_of(*equity)))
        .collect();
    let ground = theme::ink(12);
    for pair in line_points.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        // A segment that crosses zero is two triangles, each on its own side.
        if (a.y - zero) * (b.y - zero) < 0.0 {
            let cross = pos2(a.x + (b.x - a.x) * (zero - a.y) / (b.y - a.y), zero);
            for corner in [[a, cross, pos2(a.x, zero)], [cross, b, pos2(b.x, zero)]] {
                painter.add(Shape::convex_polygon(corner.to_vec(), ground, Stroke::NONE));
            }
        } else {
            let corners = vec![a, b, pos2(b.x, zero), pos2(a.x, zero)];
            painter.add(Shape::convex_polygon(corners, ground, Stroke::NONE));
        }
    }
    let end = line_points[line_points.len() - 1];
    painter.add(Shape::line(line_points.clone(), Stroke::new(1.8, theme::text_primary())));
    painter.circle_filled(end, 4.0, theme::text_primary());
    if let Some(pointer) = response.hover_pos()
        && plot.expand2(vec2(0.0, 20.0)).contains(pointer)
    {
        let fraction = ((pointer.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        let index = (fraction * (points.len() - 1) as f32).round() as usize;
        let at = line_points[index];
        painter.line_segment(
            [pos2(at.x, plot.top()), pos2(at.x, plot.bottom())],
            Stroke::new(1.0, theme::ink(40)),
        );
        painter.circle_filled(at, 4.0, theme::text_primary());
        let (equity, drawdown) = points[index];
        let text = if index == 0 {
            "Inizio".to_owned()
        } else {
            format!(
                "Trade {index}: {}, {} dal punto più alto",
                r_text(equity),
                r_text(-drawdown)
            )
        };
        let galley = kit::galley(ui, &text, size::CALLOUT, MEDIUM, theme::text_primary(), f32::INFINITY);
        let mut tip = Rect::from_min_size(
            pos2(at.x + 10.0, plot.top()),
            galley.size() + vec2(16.0, 10.0),
        );
        if tip.right() > rect.right() {
            tip = tip.translate(vec2(-tip.width() - 20.0, 0.0));
        }
        painter.rect_filled(tip, 6.0, theme::chrome());
        painter.rect_stroke(tip, 6.0, Stroke::new(1.0, theme::card_border(true)), StrokeKind::Inside);
        painter.galley(tip.min + vec2(8.0, 5.0), galley, theme::text_primary());
    }
}

/// A bar for each value about a zero line: green up, red down, its label under it.
pub struct Column {
    pub label: String,
    pub value: f64,
    pub top: String,
    pub tip: String,
    pub color: Option<Color32>,
}

pub fn columns(ui: &mut Ui, size: Vec2, columns: &[Column]) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().clone();
    if columns.is_empty() {
        return;
    }
    // Room over the plot for the values of rising columns and under it for those of falling
    // ones, so a value never lands on the labels along the bottom.
    let labelled = |rising: bool| {
        columns
            .iter()
            .any(|c| !c.top.is_empty() && if rising { c.value >= 0.0 } else { c.value < -1e-9 })
    };
    let over = if labelled(true) { 16.0 } else { 4.0 };
    let under = if labelled(false) { 16.0 } else { 0.0 };
    let labels = if columns.iter().any(|c| !c.label.is_empty()) { 18.0 } else { 0.0 };
    let plot = Rect::from_min_max(
        pos2(rect.left(), rect.top() + over),
        pos2(rect.right(), rect.bottom() - labels - under),
    );
    let biggest = columns
        .iter()
        .map(|column| column.value.abs())
        .fold(0.0f64, f64::max)
        .max(1e-9);
    let mixed = columns.iter().any(|c| c.value < -1e-9) && columns.iter().any(|c| c.value > 1e-9);
    let negative_only = !mixed && columns.iter().any(|c| c.value < -1e-9);
    let zero = if mixed {
        plot.center().y
    } else if negative_only {
        plot.top()
    } else {
        plot.bottom()
    };
    let reach = if mixed { plot.height() / 2.0 } else { plot.height() };
    let slot = plot.width() / columns.len() as f32;
    let width = (slot * 0.56).min(34.0);
    painter.line_segment(
        [pos2(plot.left(), zero), pos2(plot.right(), zero)],
        Stroke::new(1.0, theme::ink(30)),
    );
    for (index, column) in columns.iter().enumerate() {
        let center = plot.left() + slot * (index as f32 + 0.5);
        let height = (column.value.abs() / biggest) as f32 * reach;
        let color = column.color.unwrap_or_else(|| result_color(column.value));
        let bar = if column.value >= 0.0 {
            Rect::from_min_max(pos2(center - width / 2.0, zero - height), pos2(center + width / 2.0, zero))
        } else {
            Rect::from_min_max(pos2(center - width / 2.0, zero), pos2(center + width / 2.0, zero + height))
        };
        let hover_zone = Rect::from_center_size(pos2(center, rect.center().y), vec2(slot, rect.height()));
        let response = ui.interact(hover_zone, ui.scope_id().with(("column", index, &column.label)), Sense::hover());
        let alpha = if response.hovered() { 1.0 } else { 0.78 };
        painter.rect_filled(bar, CornerRadius::same(3), color.gamma_multiply(alpha));
        if !column.top.is_empty() {
            let (at, align) = if column.value >= 0.0 {
                (pos2(center, bar.top() - 3.0), Align2::CENTER_BOTTOM)
            } else {
                (pos2(center, bar.bottom() + 3.0), Align2::CENTER_TOP)
            };
            paint_text(ui, at, align, &column.top, size::CAPTION, MEDIUM, theme::text_secondary());
        }
        paint_text(
            ui,
            pos2(center, rect.bottom()),
            Align2::CENTER_BOTTOM,
            &column.label,
            size::CAPTION,
            REGULAR,
            theme::text_tertiary(),
        );
        if !column.tip.is_empty() {
            response.on_hover_text(&column.tip);
        }
    }
}

/// One cell per hour, green or red by the hour's net R, deeper for more. The hours are named by
/// the columns drawn under it.
pub fn hour_heat(ui: &mut Ui, size: Vec2, cells: &[(f64, usize, String)]) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().clone();
    let biggest = cells.iter().map(|(r, _, _)| r.abs()).fold(0.0f64, f64::max).max(1e-9);
    // The slots of `columns`, so each cell stands over its hour's column and label.
    let slot = rect.width() / cells.len().max(1) as f32;
    let gap = 3.0;
    let widest = cells.iter().map(|(_, count, _)| *count).max().unwrap_or(0).to_string();
    let widest = kit::galley(ui, &widest, size::CAPTION, SEMIBOLD, theme::text_primary(), f32::INFINITY).size().x;
    let counts_fit = |room: f32| widest + 2.0 <= room;
    for (hour, (net, count, tip)) in cells.iter().enumerate() {
        let cell = Rect::from_min_size(
            pos2(rect.left() + hour as f32 * slot + gap / 2.0, rect.top()),
            vec2(slot - gap, rect.height()),
        );
        let response = ui.interact(cell, ui.scope_id().with(("hour", hour)), Sense::hover());
        let fill = if *count == 0 {
            theme::ink(8)
        } else {
            let strength = 0.25 + 0.75 * (net.abs() / biggest) as f32;
            let base = if net.abs() < 1e-9 { theme::text_tertiary() } else { result_color(*net) };
            base.gamma_multiply(strength * 0.85)
        };
        painter.rect_filled(cell, 4.0, fill);
        if response.hovered() {
            painter.rect_stroke(cell, 4.0, Stroke::new(1.0, theme::text_secondary()), StrokeKind::Inside);
        }
        // The count is written where every one of them fits its cell; the tooltip has it always.
        if *count > 0 && counts_fit(slot - gap) {
            paint_text(
                ui,
                cell.center(),
                Align2::CENTER_CENTER,
                &count.to_string(),
                size::CAPTION,
                SEMIBOLD,
                theme::text_primary(),
            );
        }
        response.on_hover_text(tip);
    }
}

/// A thin horizontal meter for a rate, 0…1.
pub fn meter(ui: &Ui, rect: Rect, fraction: f64, color: Color32) {
    let painter = ui.painter();
    painter.rect_filled(rect, rect.height() / 2.0, theme::ink(12));
    let w = rect.width() * fraction.clamp(0.0, 1.0) as f32;
    if w > 0.5 {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(w, rect.height())),
            rect.height() / 2.0,
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn money_reads_with_thousands_and_a_sign() {
        assert_eq!(super::money_text(1234.4, true), "+1.234 $");
        assert_eq!(super::money_text(-250.0, true), "−250 $");
        assert_eq!(super::money_text(10_000.0, false), "10.000 $");
        assert_eq!(super::money_text(0.2, true), "+0,20 $");
        assert_eq!(super::money_text(-0.001, true), "0 $");
        assert_eq!(super::money_text(-7.456, true), "−7,46 $");
        assert_eq!(super::money_text(999.999, false), "1.000 $");
        assert_eq!(super::money_exact(50_420.0, false), "50.420,00 $");
        assert_eq!(super::money_exact(-1_234.567, true), "−1.234,57 $");
        assert_eq!(super::money_exact(-0.001, true), "0,00 $");
    }
}
