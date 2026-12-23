//! The colour picker every swatch in the app opens, laid out as TradingView's: a grid of fixed
//! colours (greys, vivid hues, then light to dark shades), the colours picked last with a `+`
//! that unfolds the saturation/brightness square, hue slider and hex field, and the opacity.
//! Drawn with the painter in the app's own style; egui's stock picker is not used.
//!
//! [`show`] edits a straight-alpha `Color32` in place. The geometry (where the square and the
//! sliders are, what a pointer position means) and the text handling (hex) are pure functions
//! below, tested without a window.

use crate::i18n::tr;
use crate::ui::accessibility;
use crate::ui::kit;
use crate::ui::theme;
use eframe::egui::color_picker::Alpha;
use eframe::egui::emath::GuiRounding;
use eframe::egui::{
    self, Color32, CursorIcon, Id, Key, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use serde::{Deserialize, Serialize};

/// The width of the square and the sliders.
pub const WIDTH: f32 = 208.0;
const SQUARE_HEIGHT: f32 = 150.0;
const SQUARE_RADIUS: f32 = 6.0;
const SLIDER_HEIGHT: f32 = 14.0;
const THUMB_RADIUS: f32 = 8.0;
const GAP: f32 = 12.0;
const FIELD_HEIGHT: f32 = 24.0;
/// What a field adds around its text: a point of border and eight of padding each side.
const FIELD_CHROME: f32 = 18.0;
const PREVIEW: f32 = 24.0;
const COLUMNS: usize = 10;
const SWATCH_GAP: f32 = 4.0;
/// How many recently picked colours are kept: one row, less the `+` that follows them.
pub const RECENT_LIMIT: usize = 9;
/// The extra space that sets the greys and vivid hues apart from their shades.
const GROUP_GAP: f32 = 6.0;

/// What one arrow-key press moves a value by, and with Shift.
const NUDGE: f32 = 0.01;
const NUDGE_FAR: f32 = 0.1;

// MARK: Pure helpers

/// The grid, row by row: greys, vivid hues, then six shades of each hue from light to dark.
#[rustfmt::skip]
pub const PALETTE: [[u8; 3]; 80] = [
    [0xFF, 0xFF, 0xFF], [0xDB, 0xDB, 0xDB], [0xB8, 0xB8, 0xB8], [0x9C, 0x9C, 0x9C], [0x80, 0x80, 0x80], [0x63, 0x63, 0x63], [0x4A, 0x4A, 0x4A], [0x2E, 0x2E, 0x2E], [0x0F, 0x0F, 0x0F], [0x00, 0x00, 0x00],
    [0xF2, 0x36, 0x45], [0xFF, 0x98, 0x00], [0xFF, 0xEB, 0x3B], [0x4C, 0xAF, 0x50], [0x08, 0x99, 0x81], [0x00, 0xBC, 0xD4], [0x29, 0x62, 0xFF], [0x67, 0x3A, 0xB7], [0x9C, 0x27, 0xB0], [0xE9, 0x1E, 0x63],
    [0xFC, 0xCB, 0xCD], [0xFF, 0xE0, 0xB2], [0xFF, 0xF9, 0xC4], [0xC8, 0xE6, 0xC9], [0xAC, 0xE5, 0xDC], [0xB2, 0xEB, 0xF2], [0xBB, 0xD9, 0xFB], [0xD1, 0xC4, 0xE9], [0xE1, 0xBE, 0xE7], [0xF8, 0xBB, 0xD0],
    [0xFA, 0xA1, 0xA4], [0xFF, 0xCC, 0x80], [0xFF, 0xF5, 0x9D], [0xA5, 0xD6, 0xA7], [0x70, 0xCC, 0xBD], [0x80, 0xDE, 0xEA], [0x90, 0xBF, 0xF9], [0xB3, 0x9D, 0xDB], [0xCE, 0x93, 0xD8], [0xF4, 0x8F, 0xB1],
    [0xF7, 0x7C, 0x80], [0xFF, 0xB7, 0x4D], [0xFF, 0xF1, 0x76], [0x81, 0xC7, 0x84], [0x42, 0xBD, 0xA8], [0x4D, 0xD0, 0xE1], [0x5B, 0x9C, 0xF6], [0x95, 0x75, 0xCD], [0xBA, 0x68, 0xC8], [0xF0, 0x62, 0x92],
    [0xF7, 0x52, 0x5F], [0xFF, 0xA7, 0x26], [0xFF, 0xEE, 0x58], [0x66, 0xBB, 0x6A], [0x22, 0xAB, 0x94], [0x26, 0xC6, 0xDA], [0x31, 0x79, 0xF5], [0x7E, 0x57, 0xC2], [0xAB, 0x47, 0xBC], [0xEC, 0x40, 0x7A],
    [0xB2, 0x28, 0x33], [0xF5, 0x7C, 0x00], [0xFB, 0xC0, 0x2D], [0x38, 0x8E, 0x3C], [0x05, 0x66, 0x56], [0x00, 0x97, 0xA7], [0x18, 0x48, 0xCC], [0x51, 0x2D, 0xA8], [0x7B, 0x1F, 0xA2], [0xC2, 0x18, 0x5B],
    [0x80, 0x19, 0x22], [0xE6, 0x51, 0x00], [0xF5, 0x7F, 0x17], [0x1B, 0x5E, 0x20], [0x00, 0x33, 0x2A], [0x00, 0x60, 0x64], [0x0C, 0x32, 0x99], [0x31, 0x1B, 0x92], [0x4A, 0x14, 0x8C], [0x88, 0x0E, 0x4F],
];

/// `text` as a colour: `#` optional, 3, 6 or 8 hex digits, any case. Eight digits carry alpha and
/// are refused when `alpha` is off; three and six are opaque.
pub fn parse_hex(text: &str, alpha: bool) -> Option<Color32> {
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let pair = |range: std::ops::Range<usize>| u8::from_str_radix(digits.get(range)?, 16).ok();
    match digits.len() {
        3 => {
            let each = |index: usize| {
                u8::from_str_radix(&digits[index..=index], 16)
                    .ok()
                    .map(|value| value * 17)
            };
            Some(Color32::from_rgb(each(0)?, each(1)?, each(2)?))
        }
        6 => Some(Color32::from_rgb(pair(0..2)?, pair(2..4)?, pair(4..6)?)),
        8 if alpha => Some(Color32::from_rgba_unmultiplied(
            pair(0..2)?,
            pair(2..4)?,
            pair(4..6)?,
            pair(6..8)?,
        )),
        _ => None,
    }
}

/// `color` as `#RRGGBB`, or `#RRGGBBAA` when `alpha` is on and the colour is not opaque.
pub fn format_hex(color: Color32, alpha: bool) -> String {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    if alpha && a != 255 {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

/// A position in `0..=1` along `rect`, clamped; never NaN, even for a rect of no width.
pub fn slider_value(rect: Rect, x: f32) -> f32 {
    let width = rect.width();
    if !(width.is_finite() && width > 0.0 && x.is_finite()) {
        return 0.0;
    }
    ((x - rect.left()) / width).clamp(0.0, 1.0)
}

/// Saturation (left to right) and brightness (bottom to top) under a pointer in `rect`.
pub fn square_to_sv(rect: Rect, position: Pos2) -> (f32, f32) {
    let height = rect.height();
    let v = if height.is_finite() && height > 0.0 && position.y.is_finite() {
        ((rect.bottom() - position.y) / height).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (slider_value(rect, position.x), v)
}

/// Where saturation `s` and brightness `v` sit in `rect`: the inverse of [`square_to_sv`].
pub fn sv_to_square(rect: Rect, s: f32, v: f32) -> Pos2 {
    pos2(
        rect.left() + rect.width() * s.clamp(0.0, 1.0),
        rect.bottom() - rect.height() * v.clamp(0.0, 1.0),
    )
}

/// `value` moved by one arrow press (`far` with Shift), kept in `0..=1`.
pub fn nudged(value: f32, direction: f32, far: bool) -> f32 {
    (value + direction * if far { NUDGE_FAR } else { NUDGE }).clamp(0.0, 1.0)
}

/// A colour as the picker edits it: hue, saturation and brightness in the *display* (gamma)
/// space, so the square's gradients look like what they pick (halfway across is halfway on
/// screen), and opacity. Hue is kept when the colour is grey or black.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
    pub a: f32,
}

impl Hsv {
    pub fn new(h: f32, s: f32, v: f32, a: f32) -> Self {
        Self { h, s, v, a }
    }

    /// Plain HSV of the sRGB bytes, as every design tool does it. A grey keeps no hue of its own:
    /// the caller supplies the one to keep.
    pub fn from_srgba_unmultiplied([r, g, b, a]: [u8; 4]) -> Self {
        let (r, g, b) = (
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
        );
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let hue = if delta <= f32::EPSILON {
            0.0
        } else if max == r {
            ((g - b) / delta).rem_euclid(6.0) / 6.0
        } else if max == g {
            ((b - r) / delta + 2.0) / 6.0
        } else {
            ((r - g) / delta + 4.0) / 6.0
        };
        let saturation = if max <= f32::EPSILON {
            0.0
        } else {
            delta / max
        };
        Self::new(hue, saturation, max, f32::from(a) / 255.0)
    }

    pub fn to_srgba_unmultiplied(self) -> [u8; 4] {
        let h = self.h.clamp(0.0, 1.0) * 6.0;
        let (s, v) = (self.s.clamp(0.0, 1.0), self.v.clamp(0.0, 1.0));
        let chroma = v * s;
        let x = chroma * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (chroma, x, 0.0),
            1 => (x, chroma, 0.0),
            2 => (0.0, chroma, x),
            3 => (0.0, x, chroma),
            4 => (x, 0.0, chroma),
            _ => (chroma, 0.0, x),
        };
        let m = v - chroma;
        let byte = |value: f32| ((value + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        [
            byte(r),
            byte(g),
            byte(b),
            (self.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    }
}

impl From<Hsv> for Color32 {
    fn from(hsv: Hsv) -> Self {
        let [r, g, b, a] = hsv.to_srgba_unmultiplied();
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }
}

/// The colours picked last, newest first, kept across restarts with egui's persisted memory.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Recents(pub Vec<[u8; 4]>);

impl Recents {
    /// Puts `color` first; a colour already there moves up instead of repeating.
    pub fn push(&mut self, color: [u8; 4]) {
        self.0.retain(|known| *known != color);
        self.0.insert(0, color);
        self.0.truncate(RECENT_LIMIT);
    }
}

fn recents_id() -> Id {
    Id::unique("degenview-recent-colors")
}

fn remember(ctx: &egui::Context, color: Color32) {
    ctx.data_mut(|data| {
        data.get_persisted_mut_or_default::<Recents>(recents_id())
            .push(color.to_srgba_unmultiplied());
    });
}

// MARK: Layout

/// Where everything of one picker sits, from its top-left corner. The square, hue slider and
/// fields have no height while the custom section is folded away.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub swatches: Rect,
    pub recents: Rect,
    pub square: Rect,
    pub hue: Rect,
    pub fields: Rect,
    pub opacity: Option<Rect>,
    pub percent: Option<Rect>,
    pub total: Vec2,
}

impl Layout {
    pub fn new(origin: Pos2, alpha: bool, custom: bool) -> Self {
        let width = WIDTH;
        let cell = Self::cell();
        let rows = (PALETTE.len() / COLUMNS) as f32;
        let height = rows * cell + (rows - 1.0) * SWATCH_GAP + GROUP_GAP;
        let swatches = Rect::from_min_size(origin, vec2(width, height));
        let recents =
            Rect::from_min_size(pos2(origin.x, swatches.bottom() + GAP), vec2(width, cell));
        // Whole points from here on: the gradients below are meshes, which show a half-pixel edge.
        let mut bottom = origin.y + (recents.bottom() - origin.y).ceil();
        let mut section = |height: f32| {
            let height = if custom { height } else { 0.0 };
            let top = bottom + if custom { GAP } else { 0.0 };
            bottom = top + height;
            Rect::from_min_size(pos2(origin.x, top), vec2(width, height))
        };
        let square = section(SQUARE_HEIGHT);
        let hue = section(SLIDER_HEIGHT);
        let fields = section(PREVIEW.max(FIELD_HEIGHT));
        // A caption line, then the slider and its percentage.
        let row = alpha.then(|| {
            let top = bottom + GAP + 14.0;
            bottom = top + FIELD_HEIGHT;
            pos2(origin.x, top)
        });
        let field = 38.0 + FIELD_CHROME;
        let opacity = row.map(|at| {
            Rect::from_min_size(
                at + vec2(0.0, (FIELD_HEIGHT - SLIDER_HEIGHT) / 2.0),
                vec2(width - field - 8.0, SLIDER_HEIGHT),
            )
        });
        let percent = row.map(|at| {
            Rect::from_min_size(at + vec2(width - field, 0.0), vec2(field, FIELD_HEIGHT))
        });
        Self {
            swatches,
            recents,
            square,
            hue,
            fields,
            opacity,
            percent,
            total: vec2(width, bottom - origin.y),
        }
    }

    /// The side of a swatch.
    pub fn cell() -> f32 {
        (WIDTH - (COLUMNS as f32 - 1.0) * SWATCH_GAP) / COLUMNS as f32
    }

    /// The rect of swatch `index` in a row or grid that starts at `area`'s top-left.
    pub fn swatch(area: Rect, index: usize) -> Rect {
        let cell = Self::cell();
        let (column, row) = (index % COLUMNS, index / COLUMNS);
        Rect::from_min_size(
            pos2(
                area.left() + column as f32 * (cell + SWATCH_GAP),
                area.top()
                    + row as f32 * (cell + SWATCH_GAP)
                    + if row >= 2 { GROUP_GAP } else { 0.0 },
            ),
            Vec2::splat(cell),
        )
    }
}

// MARK: Painting

/// Paints the four corners of `rect` that a `radius` rounding takes away in `background`, so a
/// square mesh reads as a rounded one (egui cannot clip to a rounded rectangle).
fn round_corners(painter: &Painter, rect: Rect, radius: f32, background: Color32) {
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    if radius <= 0.0 {
        return;
    }
    let corners = [
        (rect.left_top(), pos2(radius, radius), 180.0),
        (rect.right_top(), pos2(-radius, radius), 270.0),
        (rect.right_bottom(), pos2(-radius, -radius), 0.0),
        (rect.left_bottom(), pos2(radius, -radius), 90.0),
    ];
    for (corner, centre_offset, start) in corners {
        let centre = corner + centre_offset.to_vec2();
        let mut mesh = Mesh::default();
        mesh.colored_vertex(corner, background);
        let steps = 8;
        for step in 0..=steps {
            let angle = (start + 90.0 * step as f32 / steps as f32).to_radians();
            mesh.colored_vertex(centre + vec2(angle.cos(), angle.sin()) * radius, background);
        }
        for index in 0..steps as u32 {
            mesh.add_triangle(0, 1 + index, 2 + index);
        }
        painter.add(Shape::mesh(mesh));
    }
}

/// The two-tone grid behind a translucent colour.
fn checkerboard(painter: &Painter, rect: Rect) {
    checkerboard_cells(painter, rect, (rect.height() / 2.0).clamp(3.0, 6.0));
}

/// [`checkerboard`] with cells of a given side, from the rect's top-left corner.
fn checkerboard_cells(painter: &Painter, rect: Rect, cell: f32) {
    let (light, dark) = (
        theme::pick(Color32::from_gray(96), Color32::WHITE),
        theme::pick(Color32::from_gray(58), Color32::from_gray(214)),
    );
    painter.rect_filled(rect, 0.0, light);
    let mut mesh = Mesh::default();
    let (columns, rows) = (
        (rect.width() / cell).ceil() as i32,
        (rect.height() / cell).ceil() as i32,
    );
    for row in 0..rows {
        for column in 0..columns {
            if (row + column) % 2 == 1 {
                let cell_rect = Rect::from_min_size(
                    rect.min + vec2(column as f32 * cell, row as f32 * cell),
                    Vec2::splat(cell),
                )
                .intersect(rect);
                if cell_rect.is_positive() {
                    mesh.add_colored_rect(cell_rect, dark);
                }
            }
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// A colour over its checkerboard, in a rounded rectangle with a hairline.
pub fn paint_swatch(painter: &Painter, rect: Rect, color: Color32, radius: f32) {
    paint_swatch_on(painter, rect, color, radius, kit::menu_fill());
}

/// [`paint_swatch`] on a surface of another colour: the corners a translucent swatch cuts away
/// are filled with `background`, which must be what is behind it.
pub fn paint_swatch_on(
    painter: &Painter,
    rect: Rect,
    color: Color32,
    radius: f32,
    background: Color32,
) {
    // On whole pixels: the fill, the checkerboard and the hairline otherwise round their edges
    // differently, and a swatch at a half-point position shows a strip outside its outline.
    let rect = rect.round_to_pixels(painter.ctx().pixels_per_point());
    if color.a() < 255 {
        checkerboard(painter, rect);
        painter.rect_filled(rect, 0.0, color);
        round_corners(painter, rect, radius, background);
    } else {
        painter.rect_filled(rect, radius, color);
    }
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, theme::ink(36)),
        StrokeKind::Inside,
    );
}

fn paint_square(painter: &Painter, rect: Rect, hue: f32) {
    let pure = Color32::from(Hsv::new(hue, 1.0, 1.0, 1.0));
    let mut across = Mesh::default();
    across.colored_vertex(rect.left_top(), Color32::WHITE);
    across.colored_vertex(rect.right_top(), pure);
    across.colored_vertex(rect.right_bottom(), pure);
    across.colored_vertex(rect.left_bottom(), Color32::WHITE);
    across.add_triangle(0, 1, 2);
    across.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(across));
    let mut down = Mesh::default();
    down.colored_vertex(rect.left_top(), Color32::TRANSPARENT);
    down.colored_vertex(rect.right_top(), Color32::TRANSPARENT);
    down.colored_vertex(rect.right_bottom(), Color32::BLACK);
    down.colored_vertex(rect.left_bottom(), Color32::BLACK);
    down.add_triangle(0, 1, 2);
    down.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(down));
}

fn paint_track(painter: &Painter, rect: Rect, stops: &[Color32], checkers: bool) {
    if checkers {
        checkerboard(painter, rect);
    }
    let mut mesh = Mesh::default();
    let last = stops.len().saturating_sub(1).max(1);
    for (index, color) in stops.iter().enumerate() {
        let x = rect.left() + rect.width() * index as f32 / last as f32;
        mesh.colored_vertex(pos2(x, rect.top()), *color);
        mesh.colored_vertex(pos2(x, rect.bottom()), *color);
        if index > 0 {
            let at = (index as u32 - 1) * 2;
            mesh.add_triangle(at, at + 1, at + 2);
            mesh.add_triangle(at + 1, at + 2, at + 3);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// The round handle on a slider or the square: a white ring with a soft shadow.
fn paint_thumb(painter: &Painter, centre: Pos2, fill: Color32, focused: bool) {
    let ring = focused.then(|| theme::with_alpha(kit::ACCENT, 0.8));
    paint_thumb_sized(painter, centre, THUMB_RADIUS, fill, ring);
}

/// [`paint_thumb`] with its own radius, and a focus ring of a given colour (`None` for no ring).
fn paint_thumb_sized(
    painter: &Painter,
    centre: Pos2,
    radius: f32,
    fill: Color32,
    focus_ring: Option<Color32>,
) {
    painter.circle_filled(
        centre + vec2(0.0, 1.0),
        radius + 2.0,
        Color32::from_black_alpha(80),
    );
    painter.circle(centre, radius, fill, Stroke::new(2.5, Color32::WHITE));
    // A hairline outside the white ring, so a light colour on a light ground still has an edge.
    painter.circle_stroke(
        centre,
        radius + 1.5,
        Stroke::new(1.0, Color32::from_black_alpha(70)),
    );
    if let Some(color) = focus_ring {
        painter.circle_stroke(centre, radius + 3.5, Stroke::new(2.0, color));
    }
}

// MARK: Controls

/// One slider over `rect` (a taller hit area than its track). Returns whether the value changed
/// and whether a drag or key press just finished.
#[allow(clippy::too_many_arguments)]
fn slider(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    value: &mut f32,
    stops: &[Color32],
    checkers: bool,
    thumb: Color32,
    name: &str,
    scale: f64,
) -> (bool, bool) {
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let response = accessibility::label_as(response, egui::Role::Slider, name);
    let current = f64::from(*value) * scale;
    response.widget_info(|| egui::WidgetInfo::slider(true, current, name));
    let before = *value;
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if let Some(position) = response.interact_pointer_pos() {
        *value = slider_value(rect, position.x);
    }
    let mut finished = response.drag_stopped() || response.clicked();
    if response.has_focus() {
        let (step, far) = ui.input(|input| {
            let direction =
                f32::from(input.key_pressed(Key::ArrowRight) || input.key_pressed(Key::ArrowUp))
                    - f32::from(
                        input.key_pressed(Key::ArrowLeft) || input.key_pressed(Key::ArrowDown),
                    );
            (direction, input.modifiers.shift)
        });
        if step != 0.0 {
            *value = nudged(*value, step, far);
            finished = true;
        }
    }
    let track = rect
        .shrink2(vec2(
            0.0,
            (rect.height() - SLIDER_HEIGHT.min(rect.height())) / 2.0,
        ))
        .round_to_pixels(ui.ctx().pixels_per_point());
    let painter = ui.painter();
    paint_track(painter, track, stops, checkers);
    round_corners(painter, track, track.height() / 2.0, kit::menu_fill());
    painter.rect_stroke(
        track,
        track.height() / 2.0,
        Stroke::new(1.0, theme::ink(30)),
        StrokeKind::Inside,
    );
    let inset = THUMB_RADIUS.min(track.width() / 2.0);
    let x = track.left() + inset + (track.width() - 2.0 * inset) * *value;
    // The thumb rides inside the track's ends, so its centre never leaves the capsule.
    paint_thumb(
        painter,
        pos2(x, track.center().y),
        thumb,
        response.has_focus(),
    );
    (*value != before, finished)
}

/// A text field that keeps what is typed until Return or leaving it, then hands the changed text
/// back. Esc drops it.
fn text_field(ui: &mut Ui, id: Id, shown: &str, width: f32, name: &str) -> Option<String> {
    let text_id = id.with("text");
    let mut text = ui
        .data(|data| data.get_temp::<String>(text_id))
        .unwrap_or_else(|| shown.to_owned());
    let focused = ui.memory(|memory| memory.has_focus(id));
    let frame = kit::field_frame(focused)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(8, 0));
    let response = frame
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(width, FIELD_HEIGHT - 2.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| kit::plain_field(ui, id, &mut text, "", 12.0, kit::REGULAR, width),
            )
            .inner
        })
        .inner;
    accessibility::label_as(response.clone(), egui::Role::TextInput, name);
    let cancelled = kit::focus::left_by_escape(&response);
    // Only text the user changed is handed back: the shown one is rounded, and leaving the field
    // must not round the colour to it.
    let committed =
        (response.lost_focus() && !cancelled && text != shown && !text.trim().is_empty())
            .then(|| text.clone());
    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(text_id, text));
    } else {
        ui.data_mut(|data| data.remove::<String>(text_id));
    }
    committed
}

/// A swatch button. Returns whether it was clicked.
fn swatch_button(ui: &mut Ui, id: Id, rect: Rect, color: Color32, name: &str) -> bool {
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let response = accessibility::label(response, name);
    paint_swatch(ui.painter(), rect, color, 5.0);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.5),
            6.0,
            Stroke::new(
                2.0,
                theme::with_alpha(kit::ACCENT, if response.has_focus() { 0.9 } else { 0.55 }),
            ),
            StrokeKind::Outside,
        );
    }
    response.clicked()
}

/// The `+` after the recent colours; `open` draws it pressed. Returns whether it was clicked.
fn plus_button(ui: &mut Ui, id: Id, rect: Rect, open: bool) -> bool {
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let response = accessibility::label(response, tr!("Custom"));
    let painter = ui.painter();
    if open || response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 5.0, theme::ink(30));
    }
    let arm = rect.width() * 0.3;
    let stroke = Stroke::new(1.5, theme::text_primary());
    let centre = rect.center();
    painter.line_segment([centre - vec2(arm, 0.0), centre + vec2(arm, 0.0)], stroke);
    painter.line_segment([centre - vec2(0.0, arm), centre + vec2(0.0, arm)], stroke);
    response.clicked()
}

/// The hue as the colour a slider shows at `position` (`0..=1`).
fn hue_stops() -> Vec<Color32> {
    (0..=6)
        .map(|step| Color32::from(Hsv::new(step as f32 / 6.0, 1.0, 1.0, 1.0)))
        .collect()
}

/// Edits `color` in place; returns whether it changed. `alpha` says whether opacity is offered:
/// without it the colour stays opaque.
pub fn show(ui: &mut Ui, color: &mut Color32, alpha: Alpha) -> bool {
    let with_alpha = alpha != Alpha::Opaque;
    let id = ui.scope_id().with("degenview-color-picker");
    // On whole pixels: the gradients are meshes, which are not anti-aliased as the rounded
    // outlines over them are, so a half-pixel origin shows their edge past the outline.
    let origin = ui.cursor().min.round_to_pixels(ui.ctx().pixels_per_point());
    let custom_id = id.with("custom");
    let custom = ui.data(|data| data.get_temp::<bool>(custom_id).unwrap_or(false));
    let layout = Layout::new(origin, with_alpha, custom);
    ui.allocate_space(layout.total);

    // The hue, saturation and brightness live apart from the colour while the picker is open: a
    // grey or black has no hue of its own, and converting back and forth would lose it.
    let state_id = id.with("hsv");
    let current = color.to_srgba_unmultiplied();
    let mut hsv = ui
        .data(|data| data.get_temp::<Hsv>(state_id))
        .filter(|known| known.to_srgba_unmultiplied() == current)
        .unwrap_or_else(|| Hsv::from_srgba_unmultiplied(current));
    let mut edited = false;
    let mut finished = false;


    if custom {
        // Saturation and brightness.
        let square_response = ui.interact(layout.square, id.with("square"), Sense::click_and_drag());
        let square_response = accessibility::label_as(
            square_response,
            egui::Role::Slider,
            tr!("Saturation and brightness"),
        );
        square_response.widget_info(|| {
            egui::WidgetInfo::slider(
                true,
                f64::from(hsv.s * 100.0),
                tr!("Saturation and brightness"),
            )
        });
        if square_response.hovered() || square_response.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        if let Some(position) = square_response.interact_pointer_pos() {
            let (s, v) = square_to_sv(layout.square, position);
            edited |= (s, v) != (hsv.s, hsv.v);
            (hsv.s, hsv.v) = (s, v);
        }
        finished |= square_response.drag_stopped() || square_response.clicked();
        if square_response.has_focus() {
            let (dx, dy, far) = ui.input(|input| {
                (
                    f32::from(input.key_pressed(Key::ArrowRight))
                        - f32::from(input.key_pressed(Key::ArrowLeft)),
                    f32::from(input.key_pressed(Key::ArrowUp))
                        - f32::from(input.key_pressed(Key::ArrowDown)),
                    input.modifiers.shift,
                )
            });
            if dx != 0.0 || dy != 0.0 {
                hsv.s = nudged(hsv.s, dx, far);
                hsv.v = nudged(hsv.v, dy, far);
                edited = true;
                finished = true;
            }
        }
        {
            let painter = ui.painter();
            paint_square(painter, layout.square, hsv.h);
            round_corners(painter, layout.square, SQUARE_RADIUS, kit::menu_fill());
            painter.rect_stroke(
                layout.square,
                SQUARE_RADIUS,
                Stroke::new(1.0, theme::ink(30)),
                StrokeKind::Inside,
            );
            let picked = Color32::from(Hsv::new(hsv.h, hsv.s, hsv.v, 1.0));
            paint_thumb(
                painter,
                sv_to_square(layout.square, hsv.s, hsv.v),
                picked,
                square_response.has_focus(),
            );
        }

        // Hue.
        let hue_thumb = Color32::from(Hsv::new(hsv.h, 1.0, 1.0, 1.0));
        let (changed, done) = slider(
            ui,
            id.with("hue"),
            layout.hue,
            &mut hsv.h,
            &hue_stops(),
            false,
            hue_thumb,
            tr!("Hue"),
            360.0,
        );
        edited |= changed;
        finished |= done;

    }

    // Opacity.
    if let Some(rect) = layout.opacity {
        ui.painter().text(
            pos2(rect.left(), rect.top() - 19.0),
            egui::Align2::LEFT_TOP,
            tr!("Opacity"),
            egui::FontId::proportional(11.0),
            theme::text_tertiary(),
        );
        let opaque = Color32::from(Hsv::new(hsv.h, hsv.s, hsv.v, 1.0));
        let (changed, done) = slider(
            ui,
            id.with("opacity"),
            rect,
            &mut hsv.a,
            &[opaque.gamma_multiply(0.0), opaque],
            true,
            opaque,
            tr!("Opacity"),
            100.0,
        );
        edited |= changed;
        finished |= done;
    } else {
        hsv.a = 1.0;
    }

    let [r, g, b, a] = hsv.to_srgba_unmultiplied();
    let mut next = Color32::from_rgba_unmultiplied(r, g, b, a);

    if custom {
        // The preview and the hex field.
        let fields = layout.fields;
        let preview = Rect::from_min_size(fields.min, Vec2::splat(PREVIEW));
        paint_swatch(ui.painter(), preview, next, 6.0);
        let cursor = fields.left() + PREVIEW + 8.0;
        // The text plus 18 points of border and padding fills the row after the preview.
        let hex_width = WIDTH - PREVIEW - 8.0 - FIELD_CHROME;
        let hex_rect = Rect::from_min_size(
            pos2(cursor, fields.top()),
            vec2(hex_width + FIELD_CHROME, FIELD_HEIGHT),
        );
        let typed = ui
            .scope_builder(egui::UiBuilder::new().max_rect(hex_rect), |ui| {
                text_field(
                    ui,
                    id.with("hex"),
                    &format_hex(next, with_alpha),
                    hex_width,
                    tr!("Hex color"),
                )
            })
            .inner;
        if let Some(text) = typed
            && let Some(parsed) = parse_hex(&text, with_alpha)
            && parsed != next
        {
            let [r, g, b, a] = parsed.to_srgba_unmultiplied();
            hsv = Hsv::from_srgba_unmultiplied([r, g, b, if with_alpha { a } else { 255 }]);
            next = parsed;
            edited = true;
            finished = true;
        }
    }
    if let Some(rect) = layout.percent {
        let percent = (hsv.a * 100.0).round() as i64;
        let typed = ui
            .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                text_field(
                    ui,
                    id.with("percent"),
                    &format!("{percent}%"),
                    38.0,
                    tr!("Opacity percent"),
                )
            })
            .inner;
        if let Some(text) = typed
            && let Ok(value) = text.trim().trim_end_matches('%').trim().parse::<f32>()
            && value.is_finite()
        {
            hsv.a = (value / 100.0).clamp(0.0, 1.0);
            let [r, g, b, a] = hsv.to_srgba_unmultiplied();
            next = Color32::from_rgba_unmultiplied(r, g, b, a);
            edited = true;
            finished = true;
        }
    }

    // The grid.
    let mut swatch_pick = None;
    for (index, rgb) in PALETTE.iter().enumerate() {
        let rect = Layout::swatch(layout.swatches, index);
        let swatch = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        let name = tr!("Color {hex}", hex = format_hex(swatch, false));
        if swatch_button(ui, id.with(("palette", index)), rect, swatch, &name) {
            swatch_pick = Some(Color32::from_rgba_unmultiplied(
                rgb[0],
                rgb[1],
                rgb[2],
                if with_alpha {
                    (hsv.a * 255.0).round() as u8
                } else {
                    255
                },
            ));
        }
        // The colour in use is ringed.
        if hsv.to_srgba_unmultiplied()[..3] == rgb[..] {
            ui.painter().rect_stroke(
                rect.expand(1.5),
                6.0,
                Stroke::new(1.5, theme::text_primary()),
                StrokeKind::Outside,
            );
        }
    }

    // The colours picked last, then `+` for any other.
    let recents = ui
        .data_mut(|data| data.get_persisted::<Recents>(recents_id()))
        .unwrap_or_default();
    let shown = recents.0.len().min(RECENT_LIMIT);
    for (index, [r, g, b, a]) in recents.0.iter().take(RECENT_LIMIT).enumerate() {
        let rect = Layout::swatch(layout.recents, index);
        let recent = Color32::from_rgba_unmultiplied(*r, *g, *b, if with_alpha { *a } else { 255 });
        let name = tr!("Recent color {hex}", hex = format_hex(recent, with_alpha));
        if swatch_button(ui, id.with(("recent", index)), rect, recent, &name) {
            swatch_pick = Some(recent);
        }
    }
    let plus = Layout::swatch(layout.recents, shown);
    if plus_button(ui, id.with("plus"), plus, custom) {
        ui.data_mut(|data| data.insert_temp(custom_id, !custom));
        ui.ctx().request_repaint();
    }
    if shown == 0 {
        ui.painter().text(
            pos2(plus.right() + 8.0, plus.center().y),
            egui::Align2::LEFT_CENTER,
            tr!("Colors you pick appear here"),
            egui::FontId::proportional(11.0),
            theme::text_tertiary(),
        );
    }
    if let Some(picked) = swatch_pick {
        let [r, g, b, a] = picked.to_srgba_unmultiplied();
        hsv = Hsv::from_srgba_unmultiplied([r, g, b, a]);
        next = picked;
        edited = true;
        finished = true;
    }

    ui.data_mut(|data| data.insert_temp(state_id, hsv));
    if finished {
        remember(ui.ctx(), next);
    }
    let changed = edited && next != *color;
    if edited {
        *color = next;
    }
    changed
}

pub mod inline;

#[cfg(test)]
mod tests;
