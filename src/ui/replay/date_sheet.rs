//! Modal "Start Replay" sheet: choose the date and time the chart rewinds to. The bar the replay
//! will start on heads it; under it a calendar whose month and year are picked from menus, the
//! time, and the opening of each session of that day. Pure view — it renders an egui window
//! over `ctx` and returns a `ReplayDateSheetResult` only when the user commits or cancels.

use crate::i18n::{datetime, tr};
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};

use crate::backtest::session::{Session, session_at};
use crate::backtest::ui::widgets::{flat_button, session_color};
use crate::clock::now_ms;
use crate::service::system::timezone::local_utc_offset_secs;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::theme;
use degenview_market_core::calendar::{civil_from_days, days_from_civil};

/// Owned by the workspace; `show` mutates it. `open` gates the modal, `draft_ms` is the
/// UTC instant (epoch milliseconds) the fields currently hold.
#[derive(Default)]
pub struct ReplayDateSheetState {
    open: bool,
    draft_ms: i64,
    display_year: i64,
    display_month: i64,
    /// Custom build: the oldest time the series holds, which can be years before the oldest
    /// candle loaded.
    earliest: Option<i64>,
}

impl ReplayDateSheetState {
    /// Whether the sheet is on screen. The workspace uses this to keep its global Esc /
    /// tool handling out of the way while the modal is up.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the sheet on the moment chosen last while the chart still covers it, else on the
    /// bar at the middle of the loaded chart (or now when the chart has no data yet).
    pub fn open(&mut self, timeline: &[i64], earliest: Option<i64>) {
        self.open = true;
        self.earliest = earliest;
        self.draft_ms = match reachable(timeline, earliest) {
            Some((lo, hi)) if self.draft_ms > 0 && (lo..=hi).contains(&self.draft_ms) => self.draft_ms,
            Some((lo, hi)) => {
                let middle = lo + (hi - lo) / 2;
                snap_to(timeline, middle).unwrap_or(middle)
            }
            None => now_ms(),
        };
        (self.display_year, self.display_month, ..) = local_fields(self.draft_ms);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReplayDateSheetResult {
    /// Commit: the requested start instant, UTC, in epoch milliseconds.
    Start(i64),
    Cancel,
}

/// Render the sheet when `state.is_open()`. `timeline` is the loaded chart's bar open
/// times, sorted ascending; with the series' start it bounds the picker, and it drives the snap
/// preview.
pub fn show(
    ctx: &egui::Context,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
) -> Option<ReplayDateSheetResult> {
    if !state.open {
        return None;
    }
    let range = reachable(timeline, state.earliest);
    let mut result = None;
    sheet::show(ctx, egui::Id::unique("start-replay"), WIDTH + 2.0 * MARGIN, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::same(MARGIN as i8))
            .show(ui, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().item_spacing.y = 0.0;
                header(ui, state.draft_ms, timeline);
                ui.add_space(16.0);
                kit::divider(ui);
                ui.add_space(14.0);
                if let Some((lo, hi)) = range {
                    calendar_header(ui, state, lo, hi);
                    ui.add_space(10.0);
                    calendar_grid(ui, state, timeline, lo, hi);
                    ui.add_space(12.0);
                    kit::divider(ui);
                    ui.add_space(12.0);
                    time_row(ui, state, timeline, lo, hi);
                } else {
                    ui.label(kit::text(
                        tr!("Load a chart with data first."),
                        size::BODY,
                        REGULAR,
                        theme::text_secondary(),
                    ));
                }
                ui.add_space(20.0);
                buttons(ui, &mut result, state, timeline, range);
            });
    });
    if result.is_none() && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        result = Some(ReplayDateSheetResult::Cancel);
    }
    state.open = result.is_none();
    result
}

// MARK: Pieces

/// The sheet's content, and the margin around it.
const WIDTH: f32 = 340.0;
const MARGIN: f32 = 20.0;
/// A day of the calendar.
const CELL: Vec2 = Vec2::new(WIDTH / 7.0, 34.0);

/// What is being chosen, then the bar the replay will start on: its day, time and session.
fn header(ui: &mut egui::Ui, draft_ms: i64, timeline: &[i64]) {
    ui.label(kit::text(
        tr!("Start Replay"),
        size::CALLOUT,
        REGULAR,
        theme::text_secondary(),
    ));
    let bar = snap_to(timeline, draft_ms).unwrap_or(draft_ms);
    let (year, month, day, hour, minute, _) = local_fields(bar);
    ui.add_space(4.0);
    ui.label(kit::text(
        datetime::weekday_month_day((year, month, day), true),
        size::TITLE2 + 1.0,
        SEMIBOLD,
        theme::text_primary(),
    ));
    ui.add_space(4.0);
    let session = session_at(bar);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (dot, _) = ui.allocate_exact_size(Vec2::new(8.0, 16.0), Sense::hover());
        ui.painter()
            .circle_filled(dot.center(), 3.5, session_color(session));
        ui.label(kit::text(
            format!("{hour:02}:{minute:02} · {}", session.label()),
            size::BODY,
            MEDIUM,
            theme::text_secondary(),
        ));
    });
}

/// The month and the year in menus, so a year far back is two clicks away, and the arrows to the
/// months beside.
fn calendar_header(ui: &mut egui::Ui, state: &mut ReplayDateSheetState, lo: i64, hi: i64) {
    let (lower, upper) = (local_fields(lo), local_fields(hi));
    let first = month_index(lower.0, lower.1);
    let last = month_index(upper.0, upper.1);
    let shown = month_index(state.display_year, state.display_month);
    let mut next = shown;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let months: Vec<String> = (1..=12).map(datetime::month_short).collect();
        if let Some(month) =
            kit::menu_picker_fitted(ui, 64.0, &months, state.display_month as usize - 1, true)
        {
            next = month_index(state.display_year, month as i64 + 1);
        }
        let years: Vec<String> = (lower.0..=upper.0).map(|year| year.to_string()).collect();
        let current = (state.display_year - lower.0).clamp(0, upper.0 - lower.0) as usize;
        if let Some(year) = kit::menu_picker_fitted(ui, 68.0, &years, current, true) {
            next = month_index(lower.0 + year as i64, state.display_month);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (icon, name, step, enabled) in [
                (Icon::ChevronRight, "next", 1, shown < last),
                (Icon::ChevronLeft, "previous", -1, shown > first),
            ] {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                let id = ui.scope_id().with(("replay-month", name));
                if kit::hover_button(ui, rect, id, icon, "", true, enabled).clicked() {
                    next = shown + step;
                }
            }
        });
    });
    shift_month(state, next.clamp(first, last) - shown);
}

/// The days of the month. Those the market was shut on are faint: picked, they start on the bar
/// before.
fn calendar_grid(
    ui: &mut egui::Ui,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
    lo: i64,
    hi: i64,
) {
    let (year, month) = (state.display_year, state.display_month);
    let first_day = days_from_civil(year, month, 1);
    let offset = (first_day + 3).rem_euclid(7) as usize; // Monday-first; 1970-01-01 was Thursday.
    let month_days = days_in_month(year, month) as usize;
    let selected = local_fields(state.draft_ms);
    // On daily bars and longer most days hold no opening, which says nothing of the market.
    let (loaded_from, loaded_to) = range_of(timeline).unwrap_or((lo, hi));
    let intraday = (loaded_to - loaded_from) / (timeline.len().max(2) as i64 - 1) < 20 * 3_600_000;
    egui::Grid::new("replay-calendar-grid")
        .spacing([0.0, 2.0])
        .min_col_width(CELL.x)
        .show(ui, |ui| {
            for day in 0..7 {
                ui.add_sized(
                    [CELL.x, 22.0],
                    egui::Label::new(kit::text(
                        datetime::weekday_initial(day),
                        size::SUBHEADLINE,
                        REGULAR,
                        theme::text_tertiary(),
                    )),
                );
            }
            ui.end_row();
            // Always six weeks, so the sheet keeps its height from month to month.
            for slot in 0..42 {
                if slot >= offset && slot - offset < month_days {
                    let day = (slot - offset + 1) as i64;
                    let start = from_local(year, month, day, 0, 0);
                    let end = from_local(year, month, day, 23, 59);
                    let enabled = end >= lo && start <= hi;
                    // Of a day not loaded yet only Saturday is known to be shut.
                    let open = if start < loaded_from {
                        slot % 7 != 5
                    } else {
                        !intraday || !bars_between(timeline, start, end).is_empty()
                    };
                    let active = (selected.0, selected.1, selected.2) == (year, month, day);
                    if day_button(ui, day, enabled, open, active).clicked() {
                        state.draft_ms =
                            from_local(year, month, day, selected.3, selected.4).clamp(lo, hi);
                    }
                } else {
                    ui.allocate_space(CELL);
                }
                if slot % 7 == 6 {
                    ui.end_row();
                }
            }
        });
}

/// One day: the chosen one on a solid plate, as the ink of the theme.
fn day_button(ui: &mut egui::Ui, day: i64, enabled: bool, open: bool, active: bool) -> egui::Response {
    let ink = if active {
        theme::surface()
    } else if open {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    let fill = if active { theme::text_primary() } else { Color32::TRANSPARENT };
    ui.allocate_ui_with_layout(CELL, egui::Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
        ui.set_min_size(CELL);
        ui.add_enabled(
            enabled,
            egui::Button::new(RichText::new(day.to_string()).size(size::BODY).color(ink))
                .fill(fill)
                .stroke(Stroke::NONE)
                .corner_radius(8.0),
        )
    })
    .inner
}

/// The hour or the minute. Esc out of one being typed leaves the number, not the sheet. Returns
/// whether it changed.
fn clock_number(ui: &mut egui::Ui, value: &mut i64, last: i64) -> bool {
    let response = ui.add(
        egui::DragValue::new(value)
            .range(0..=last)
            .custom_formatter(|v, _| format!("{:02}", v as i64)),
    );
    crate::ui::kit::focus::left_by_escape(&response);
    response.changed()
}

/// The time, and the sessions: one takes it to that session's first bar of the day.
fn time_row(ui: &mut egui::Ui, state: &mut ReplayDateSheetState, timeline: &[i64], lo: i64, hi: i64) {
    let (year, month, day, mut hour, mut minute, _) = local_fields(state.draft_ms);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let changed_hour = clock_number(ui, &mut hour, 23);
        ui.label(kit::text(":", size::BODY, MEDIUM, theme::text_secondary()));
        let changed_minute = clock_number(ui, &mut minute, 59);
        if changed_hour || changed_minute {
            state.draft_ms = from_local(year, month, day, hour, minute).clamp(lo, hi);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for session in Session::SKIPPABLE.into_iter().rev() {
                let opening = session_opening(timeline, (year, month, day), session);
                let dot = Some(session_color(session));
                if flat_button(ui, session.label(), None, opening.is_some(), dot)
                    .on_hover_text(session.hours())
                    .clicked()
                    && let Some(opening) = opening
                {
                    state.draft_ms = opening;
                }
            }
        });
    });
}

fn month_index(year: i64, month: i64) -> i64 {
    year * 12 + month - 1
}

fn shift_month(state: &mut ReplayDateSheetState, delta: i64) {
    let index = month_index(state.display_year, state.display_month) + delta;
    state.display_year = index.div_euclid(12);
    state.display_month = index.rem_euclid(12) + 1;
}

/// A moment at random at the left, Cancel and Start at the right.
fn buttons(
    ui: &mut egui::Ui,
    result: &mut Option<ReplayDateSheetResult>,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
    range: Option<(i64, i64)>,
) {
    // A row of its own height: a bare right-to-left layout takes all the height it is offered.
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(width, 28.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // "Random" leaves the last fifth free, like the bar's Random Bar.
            if kit::sheet_button(ui, tr!("Random"), false, range.is_some()).clicked()
                && let Some((lo, hi)) = range
            {
                let moment = lo + ((hi - lo) as f64 * 0.8 * random_unit()) as i64;
                state.draft_ms = snap_to(timeline, moment).unwrap_or(moment);
                (state.display_year, state.display_month, ..) = local_fields(state.draft_ms);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::sheet_button(ui, tr!("Start Replay"), true, range.is_some()).clicked() {
                    *result = Some(ReplayDateSheetResult::Start(state.draft_ms));
                }
                if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                    *result = Some(ReplayDateSheetResult::Cancel);
                }
            });
        },
    );
}

// MARK: Helpers

/// The bars that open from `start` to `end`.
fn bars_between(timeline: &[i64], start: i64, end: i64) -> &[i64] {
    let from = timeline.partition_point(|time| *time < start);
    let to = timeline.partition_point(|time| *time <= end);
    &timeline[from..to.max(from)]
}

/// The first bar of `session` on that local day; on a day before the loaded candles, the first
/// quarter hour of it.
fn session_opening(timeline: &[i64], (year, month, day): (i64, i64, i64), session: Session) -> Option<i64> {
    let start = from_local(year, month, day, 0, 0);
    let end = from_local(year, month, day, 23, 59);
    if timeline.first().is_some_and(|first| start < *first) {
        // 1970-01-01 was a Thursday.
        if (days_from_civil(year, month, day) + 3).rem_euclid(7) == 5 {
            return None;
        }
        return (start..=end)
            .step_by(15 * 60_000)
            .find(|moment| session_at(*moment) == session);
    }
    bars_between(timeline, start, end)
        .iter()
        .copied()
        .find(|bar| session_at(*bar) == session)
}

/// Split a UTC epoch-millisecond instant into calendar fields.
fn split_utc(epoch_ms: i64) -> (i64, i64, i64, i64, i64, i64) {
    let seconds = epoch_ms.div_euclid(1_000);
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    let rest = seconds.rem_euclid(86_400);
    (year, month, day, rest / 3_600, rest % 3_600 / 60, rest % 60)
}

fn local_fields(epoch_ms: i64) -> (i64, i64, i64, i64, i64, i64) {
    split_utc(epoch_ms + local_utc_offset_secs(epoch_ms) * 1_000)
}

fn from_local(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
    let local_ms = from_utc(year, month, day, hour, minute);
    let first = local_ms - local_utc_offset_secs(local_ms) * 1_000;
    local_ms - local_utc_offset_secs(first) * 1_000
}

/// Build a UTC epoch-millisecond instant from calendar fields (seconds forced to zero).
fn from_utc(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
    (days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60) * 1_000
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    days_from_civil(next_year, next_month, 1) - days_from_civil(year, month, 1)
}

/// The `[min, max]` span the chart covers, if it has any bars.
fn range_of(timeline: &[i64]) -> Option<(i64, i64)> {
    Some((*timeline.iter().min()?, *timeline.iter().max()?))
}

/// The span a replay can start in: the loaded bars, and back to where the series begins.
fn reachable(timeline: &[i64], earliest: Option<i64>) -> Option<(i64, i64)> {
    let (lo, hi) = range_of(timeline)?;
    Some((earliest.map_or(lo, |earliest| earliest.min(lo)), hi))
}

/// The bar a given instant falls on: the latest bar whose open time is at or before it.
fn snap_to(timeline: &[i64], ms: i64) -> Option<i64> {
    let index = timeline
        .partition_point(|time| *time <= ms)
        .checked_sub(1)?;
    timeline.get(index).copied()
}

fn random_unit() -> f64 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    (RandomState::new().build_hasher().finish() as f64) / (u64::MAX as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_out_of_a_number_is_not_the_sheets_too() {
        let mut value = 12;
        assert!(!crate::ui::kit::focus::testing::tab_then_escape(|ui| {
            clock_number(ui, &mut value, 23);
        }));
    }

    #[test]
    fn utc_fields_round_trip() {
        let ms = 1_700_000_000_000; // 2023-11-14 22:13:20 UTC
        assert_eq!(split_utc(ms), (2023, 11, 14, 22, 13, 20));
        // Seconds are dropped on the way back in.
        assert_eq!(from_utc(2023, 11, 14, 22, 13), 1_699_999_980_000);
    }

    #[test]
    fn month_lengths_follow_the_leap_year() {
        assert_eq!(days_in_month(2023, 2), 28);
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2024, 12), 31);
        assert_eq!(days_in_month(2024, 11), 30);
    }

    #[test]
    fn snap_lands_on_the_bar_at_or_before() {
        let timeline = vec![1_000, 1_100, 1_200, 1_300, 1_400];
        assert_eq!(snap_to(&timeline, 1_150), Some(1_100));
        assert_eq!(snap_to(&timeline, 1_200), Some(1_200));
        assert_eq!(snap_to(&timeline, 999), None);
        assert_eq!(snap_to(&timeline, 1_500), Some(1_400));
    }

    #[test]
    fn range_and_open_seed() {
        assert_eq!(range_of(&[]), None);
        assert_eq!(range_of(&[3_000, 1_000, 2_000]), Some((1_000, 3_000)));
        let mut state = ReplayDateSheetState::default();
        assert!(!state.is_open());
        state.open(&[1_000, 2_000, 3_000], None);
        assert!(state.is_open());
        assert_eq!(state.draft_ms, 2_000);
        // The moment chosen last comes back, unless the chart no longer reaches it.
        state.draft_ms = 2_500;
        state.open(&[1_000, 3_000], None);
        assert_eq!(state.draft_ms, 2_500);
        state.open(&[4_000, 6_000], None);
        assert_eq!(state.draft_ms, 4_000);
    }

    /// A session starts on its first bar of the day; a day without bars has none.
    #[test]
    fn a_session_opens_on_its_first_bar_of_the_day() {
        let noon = 1_736_856_000_000; // 2025-01-14 12:00 UTC, 07:00 in New York.
        let hour = 3_600_000;
        let timeline: Vec<i64> = (-2..=4).map(|i| noon + i * hour).collect();
        let (year, month, day, ..) = local_fields(noon);
        assert_eq!(
            session_opening(&timeline, (year, month, day), Session::NewYork),
            Some(noon + hour)
        );
        assert_eq!(session_opening(&timeline, (year, month - 1, day), Session::London), None);
    }

    #[test]
    fn calendar_month_navigation_crosses_year_boundaries() {
        let mut state = ReplayDateSheetState {
            display_year: 2026,
            display_month: 1,
            ..Default::default()
        };
        shift_month(&mut state, -1);
        assert_eq!((state.display_year, state.display_month), (2025, 12));
        shift_month(&mut state, 2);
        assert_eq!((state.display_year, state.display_month), (2026, 2));
    }

    /// The sheet is as tall as its content, not the window (a centred row inside a modal fills
    /// the height it is given).
    #[test]
    fn the_sheet_is_no_taller_than_its_content() {
        use crate::ui::render_tests::Screen;
        let timeline: Vec<i64> = (0..400)
            .map(|i| 1_700_000_000_000 + i * 3_600_000)
            .collect();
        let mut state = ReplayDateSheetState::default();
        state.open(&timeline, None);
        let mut screen = Screen::new(Vec2::new(900.0, 1_400.0));
        let mut last = None;
        for _ in 0..3 {
            last = Some(screen.run(vec![], |ui| {
                show(ui.ctx(), &mut state, &timeline);
            }));
        }
        let rect = screen
            .ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("start-replay")))
            .expect("the sheet is on screen");
        assert!(
            rect.height() < 700.0,
            "sheet is {} tall on a 1400pt screen",
            rect.height()
        );
        screen.save("replay-date-sheet", last.unwrap());
    }

    /// The sheet as it opens on a market shut at weekends, in both themes, to be looked at.
    #[test]
    #[ignore = "writes pictures to DEGENVIEW_GALLERY_DIR, to be looked at"]
    fn gallery_of_the_date_sheet() {
        use crate::ui::render_tests::Screen;
        use crate::ui::theme::{AppTheme, RestoreDefaultTheme};
        let _theme = RestoreDefaultTheme;
        let timeline: Vec<i64> = (0..9_000)
            .map(|i| 1_700_000_000_000 + i * 3_600_000)
            .filter(|ms: &i64| (ms.div_euclid(86_400_000) + 3).rem_euclid(7) < 5)
            .collect();
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(egui::vec2(460.0, 560.0));
            theme::apply(&screen.ctx, app_theme);
            let mut state = ReplayDateSheetState::default();
            state.open(&timeline, None);
            let mut last = None;
            for _ in 0..4 {
                last = Some(screen.run(Vec::new(), |ui| {
                    show(ui.ctx(), &mut state, &timeline);
                }));
            }
            screen.save(&format!("replay-date-{name}"), last.expect("a frame"));
        }
    }

    /// The sheet in the pseudo-locale, in both themes: its words come through `tr!`, so none shows
    /// without brackets, and the longer text fits the sheet: no label is cut. With
    /// `DEGENVIEW_GALLERY_DIR` set the pictures are written out to look at.
    #[test]
    fn the_sheet_draws_in_the_pseudo_locale() {
        use crate::i18n::{Locale, with_locale};
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{AppTheme, RestoreDefaultTheme};
        let _theme = RestoreDefaultTheme;
        let timeline: Vec<i64> = (0..400)
            .map(|bar| 1_700_000_000_000 + bar * 3_600_000)
            .collect();
        with_locale(Locale::PSEUDO, || {
            for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
                let mut screen = Screen::new(egui::vec2(520.0, 700.0));
                theme::apply(&screen.ctx, app_theme);
                let mut state = ReplayDateSheetState::default();
                state.open(&timeline, None);
                let mut last = None;
                for _ in 0..4 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        show(ui.ctx(), &mut state, &timeline);
                    }));
                }
                let last = last.expect("a frame");
                let shown = Screen::words(&last);
                for word in [
                    tr!("Start Replay"),
                    tr!("Random"),
                    tr!("Cancel"),
                ] {
                    assert!(word.starts_with('['), "{word} is not in the pseudo-locale");
                    assert!(
                        shown.iter().any(|text| text == word),
                        "{name}: {word} is not drawn: {shown:?}"
                    );
                }
                assert_eq!(
                    Screen::truncated_text(&last),
                    Vec::<String>::new(),
                    "{name}: a label was cut"
                );
                assert!(state.is_open(), "{name}: nothing was clicked");
                if gallery_dir().is_some() {
                    screen.save(&format!("replay-date-sheet-pseudo-{name}"), last);
                }
            }
        });
    }

    #[test]
    fn the_series_start_opens_the_calendar_before_the_loaded_candles() {
        assert_eq!(reachable(&[5_000, 6_000], Some(1_000)), Some((1_000, 6_000)));
        assert_eq!(reachable(&[5_000, 6_000], Some(9_000)), Some((5_000, 6_000)));
        assert_eq!(reachable(&[5_000, 6_000], None), Some((5_000, 6_000)));
        assert_eq!(reachable(&[], Some(1_000)), None);
        // A day before the loaded candles still offers its sessions, a Saturday none.
        let loaded = [from_utc(2026, 1, 5, 0, 0)];
        assert!(session_opening(&loaded, (2022, 3, 2), Session::London).is_some());
        assert!(session_opening(&loaded, (2022, 3, 5), Session::London).is_none());
    }
}
