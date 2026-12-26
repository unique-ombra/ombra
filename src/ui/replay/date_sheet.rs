//! Modal "Start Replay" sheet: choose the date and time the chart rewinds to. The bar the replay
//! will start on heads it; under it a calendar whose month and year are picked from menus, the
//! time, and the opening of each session of that day. Pure view — it renders an egui window
//! over `ctx` and returns a `ReplayDateSheetResult` only when the user commits or cancels.

use crate::i18n::{datetime, tr};
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};

use crate::backtest::session::{Session, session_at};
use crate::backtest::ui::widgets::{flat_button, session_color};
use crate::clock::now_ms;
use crate::service::metatrader_bridge::Link;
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
    /// Custom build: the moment it opened on was looked at once the years were counted.
    placed: bool,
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
        self.placed = false;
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

    /// Custom build: the series begins at `earliest` now: older bars came in under the open sheet.
    pub fn set_earliest(&mut self, earliest: Option<i64>) {
        self.earliest = earliest.or(self.earliest);
    }
}

/// Custom build: what is held of each year of a series MetaTrader 5 sends, and what can be
/// downloaded of it, shown beside the calendar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// Newest first.
    pub years: Vec<HistoryYear>,
    /// Whether MetaTrader 5 can be asked now. A download asked for while it cannot waits for it.
    pub link: Link,
}

impl History {
    /// Whether the bars around `ms` are longer than five minutes: nothing can be played there. A
    /// replay has every timeframe from M5 up or does not start. False while it is being counted.
    pub fn is_coarse(&self, ms: i64) -> bool {
        self.years.iter().any(|year| is_within(&year.missing, ms))
    }

    /// The first moment from `from` to `to` with 5-minute bars, when there is one.
    fn first_fine(&self, from: i64, to: i64) -> Option<i64> {
        self.years
            .iter()
            .flat_map(|year| &year.missing)
            .map(|(_, end)| *end)
            .chain([from])
            .filter(|at| (from..=to).contains(at) && !self.is_coarse(*at))
            .min()
    }

    /// The newest moment from `lo` to `hi` that starts a stretch of 5-minute bars.
    fn newest_start(&self, lo: i64, hi: i64) -> Option<i64> {
        self.years
            .iter()
            .flat_map(|year| &year.missing)
            .map(|(_, to)| *to)
            .chain([lo])
            .filter(|at| (lo..hi).contains(at) && !self.is_coarse(*at))
            .max()
    }
}

/// Whether `ms` lies in one of `stretches`.
pub fn is_within(stretches: &[(i64, i64)], ms: i64) -> bool {
    stretches.iter().any(|(from, to)| (*from..*to).contains(&ms))
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryYear {
    pub year: i64,
    /// False until what is held of it has been counted.
    pub counted: bool,
    /// The stretches without 5-minute bars, UTC milliseconds.
    pub missing: Vec<(i64, i64)>,
    pub state: YearState,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum YearState {
    /// All its 5-minute bars, or not counted yet: nothing to offer.
    Held,
    /// Some of its 5-minute bars can be asked for.
    Missing,
    /// Downloading, from 0 to 1.
    Running(f32),
    Done,
    /// The broker has none.
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReplayDateSheetResult {
    /// Commit: the requested start instant, UTC, in epoch milliseconds.
    Start(i64),
    /// Custom build: ask MetaTrader 5 for the 5-minute bars of this year. The sheet stays open.
    Download(i64),
    Cancel,
}

/// Render the sheet when `state.is_open()`. `timeline` is the loaded chart's bar open
/// times, sorted ascending; with the series' start it bounds the picker, and it drives the snap
/// preview. With `history` a list of the years stands beside the calendar.
pub fn show(
    ctx: &egui::Context,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
    history: Option<&History>,
) -> Option<ReplayDateSheetResult> {
    if !state.open {
        return None;
    }
    let range = reachable(timeline, state.earliest);
    let mut result = None;
    let history = history.filter(|_| range.is_some());
    if let (Some(history), Some((lo, hi)), false) = (history, range, state.placed)
        && history.years.iter().all(|year| year.counted)
    {
        // It does not open where no replay can start.
        state.placed = true;
        if history.is_coarse(state.draft_ms)
            && let Some(start) = history.newest_start(lo, hi)
        {
            state.draft_ms = start + (hi - start) / 2;
            (state.display_year, state.display_month, ..) = local_fields(state.draft_ms);
        }
    }
    let width = WIDTH + history.map_or(0.0, |_| HISTORY_GAP + HISTORY_WIDTH);
    sheet::show(ctx, egui::Id::unique("start-replay"), width + 2.0 * MARGIN, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::same(MARGIN as i8))
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                header(ui, state.draft_ms, timeline, history);
                ui.add_space(16.0);
                kit::divider(ui);
                ui.add_space(14.0);
                if let Some((lo, hi)) = range {
                    let day = |ui: &mut egui::Ui, state: &mut ReplayDateSheetState| {
                        let before = (state.display_year, state.display_month);
                        calendar_header(ui, state, lo, hi);
                        if before != (state.display_year, state.display_month) {
                            follow_month(state, (lo, hi), history);
                        }
                        ui.add_space(10.0);
                        calendar_grid(ui, state, timeline, (lo, hi), history);
                        ui.add_space(12.0);
                        kit::divider(ui);
                        ui.add_space(12.0);
                        time_row(ui, state, timeline, lo, hi);
                    };
                    match history {
                        None => day(ui, state),
                        Some(history) => {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = HISTORY_GAP;
                                let left = ui.vertical(|ui| {
                                    ui.set_width(WIDTH);
                                    day(ui, state);
                                });
                                // As tall as the calendar, however many years there are.
                                let size = Vec2::new(HISTORY_WIDTH, left.response.rect.height());
                                ui.allocate_ui_with_layout(
                                    size,
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.set_min_size(size);
                                        if let Some(year) =
                                            history_list(ui, state, history, (lo, hi), size.y)
                                        {
                                            result = Some(ReplayDateSheetResult::Download(year));
                                        }
                                    },
                                );
                            });
                        }
                    }
                } else {
                    ui.label(kit::text(
                        tr!("Load a chart with data first."),
                        size::BODY,
                        REGULAR,
                        theme::text_secondary(),
                    ));
                }
                ui.add_space(20.0);
                buttons(ui, &mut result, state, timeline, range, history);
            });
    });
    if history.is_some_and(|history| {
        (history.years.iter())
            .any(|year| !year.counted || matches!(year.state, YearState::Running(_)))
    }) {
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    } else if history.is_some() {
        // What a download brought is counted, and drawn, without waiting for the pointer to move.
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
    }
    if result.is_none() && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        result = Some(ReplayDateSheetResult::Cancel);
    }
    state.open = matches!(result, None | Some(ReplayDateSheetResult::Download(_)));
    result
}

// MARK: Pieces

/// The sheet's content, and the margin around it.
const WIDTH: f32 = 340.0;
const MARGIN: f32 = 20.0;
/// Custom build: the list of years beside the calendar, and one row of it.
const HISTORY_WIDTH: f32 = 184.0;
const HISTORY_GAP: f32 = 20.0;
const YEAR_ROW: f32 = 30.0;
/// A day of the calendar.
const CELL: Vec2 = Vec2::new(WIDTH / 7.0, 34.0);

/// What is being chosen, then the bar the replay will start on: its day, time and session.
fn header(ui: &mut egui::Ui, draft_ms: i64, timeline: &[i64], history: Option<&History>) {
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
    if history.is_some_and(|history| history.is_coarse(draft_ms)) {
        ui.label(kit::text(
            tr!("Download {year} to start here", year = local_fields(draft_ms).0),
            size::BODY,
            MEDIUM,
            theme::text_secondary(),
        ));
        return;
    }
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

/// Custom build: the years, newest first, with what is held of each and a button to download what
/// is missing. A year pressed is shown in the calendar. Returns the year to download.
fn history_list(
    ui: &mut egui::Ui,
    state: &mut ReplayDateSheetState,
    history: &History,
    (lo, hi): (i64, i64),
    height: f32,
) -> Option<i64> {
    let top = ui.cursor().top();
    ui.label(kit::text(
        tr!("Available data"),
        size::SUBHEADLINE,
        REGULAR,
        theme::text_tertiary(),
    ));
    ui.add_space(6.0);
    let wants = |year: &HistoryYear| matches!(year.state, YearState::Missing | YearState::Running(_));
    if let Some(waiting) = super::history_sheet::waiting(history.link)
        && history.years.iter().any(wants)
    {
        ui.add(
            egui::Label::new(kit::text(
                waiting,
                size::SUBHEADLINE,
                REGULAR,
                theme::text_secondary(),
            ))
            .wrap(),
        );
        ui.add_space(6.0);
    }
    let mut asked = None;
    let (first, last) = (local_fields(lo).0, local_fields(hi).0);
    kit::scroll::keep_bars_visible(ui);
    egui::ScrollArea::vertical()
        .id_salt("replay-history")
        .max_height((height - (ui.cursor().top() - top)).max(YEAR_ROW))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for year in &history.years {
                let reached = (first..=last).contains(&year.year);
                let (open, download) =
                    year_row(ui, year, reached, state.display_year == year.year);
                if open {
                    let to = month_index(year.year, state.display_month).clamp(
                        month_index(first, local_fields(lo).1),
                        month_index(last, local_fields(hi).1),
                    );
                    let shown = month_index(state.display_year, state.display_month);
                    shift_month(state, to - shown);
                    if to != shown {
                        follow_month(state, (lo, hi), Some(history));
                    }
                }
                if download {
                    asked = Some(year.year);
                }
            }
        });
    asked
}

/// One year: whether it was pressed, and whether its download was.
fn year_row(
    ui: &mut egui::Ui,
    year: &HistoryYear,
    reached: bool,
    shown: bool,
) -> (bool, bool) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, YEAR_ROW), Sense::hover());
    let id = ui.scope_id().with(("replay-year", year.year));
    let sense = if reached { Sense::click() } else { Sense::hover() };
    let row = ui.interact(rect, id, sense);
    let row = crate::ui::accessibility::label(row, year.year.to_string());
    if shown || (reached && row.hovered()) {
        let strength = if shown { 0.09 } else { 0.05 };
        ui.painter()
            .rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), 6.0, kit::primary(strength));
    }
    let playable = matches!(year.state, YearState::Held | YearState::Done);
    let ink = if reached && playable { theme::text_primary() } else { theme::text_secondary() };
    let name = kit::galley(ui, &year.year.to_string(), size::BODY, MEDIUM, ink, width);
    let slot = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 15.0, rect.center().y),
        Vec2::splat(26.0),
    );
    // Five minutes and up, or nothing: there is no other kind of year.
    let detail = match year.state {
        YearState::Unavailable => tr!("Unavailable"),
        YearState::Held | YearState::Done if year.counted => "M5",
        _ => "",
    };
    // The word takes the place of the icon, so a long translation fits.
    let icon = year.state != YearState::Unavailable;
    // One column of them, whatever the digits of the year.
    let left = rect.left() + 50.0;
    let right = if icon { slot.left() } else { rect.right() - 6.0 };
    let detail = kit::galley(
        ui,
        detail,
        size::SUBHEADLINE,
        REGULAR,
        theme::text_tertiary(),
        right - left,
    );
    let middle = rect.center().y;
    for (galley, x) in [(name, rect.left() + 8.0), (detail, left)] {
        let at = egui::pos2(x, middle - galley.size().y / 2.0);
        ui.painter().galley(at, galley, ink);
    }
    let mut download = false;
    let id = id.with("download");
    match year.state {
        YearState::Held => {}
        YearState::Missing => {
            let hint = tr!(
                "Download the 5-minute bars of {year} from MetaTrader 5",
                year = year.year
            );
            download = kit::hover_button(ui, slot, id, Icon::Download, &hint, true, true).clicked();
        }
        YearState::Running(share) => {
            let share = share.clamp(0.0, 1.0);
            let label = kit::galley(
                ui,
                &format!("{}%", (share * 100.0) as u32),
                size::SUBHEADLINE,
                MEDIUM,
                theme::text_secondary(),
                f32::INFINITY,
            );
            let at = egui::pos2(rect.right() - 6.0 - label.size().x, middle - label.size().y / 2.0);
            ui.painter().galley(at, label, theme::text_secondary());
            let track = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 8.0, rect.bottom() - 4.0),
                egui::pos2(rect.right() - 6.0, rect.bottom() - 2.0),
            );
            let mut done = track;
            done.set_width(track.width() * share);
            ui.painter().rect_filled(track, 1.0, kit::primary(0.10));
            ui.painter().rect_filled(done, 1.0, theme::text_secondary());
            ui.interact(slot, id, Sense::hover())
                .on_hover_text(tr!("Downloading from MetaTrader 5…"));
        }
        YearState::Done => {
            kit::hover_button(ui, slot, id, Icon::Check, tr!("Downloaded"), true, false);
        }
        YearState::Unavailable => {
            let hint = tr!("Your broker has no 5-minute bars of {year}.", year = year.year);
            row.clone().on_hover_text(hint);
        }
    }
    (reached && row.clicked() && !download, download)
}

/// The days of the month. Those the market was shut on are faint: picked, they start on the bar
/// before.
fn calendar_grid(
    ui: &mut egui::Ui,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
    (lo, hi): (i64, i64),
    history: Option<&History>,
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
                    let coarse = history.is_some_and(|history| {
                        history.is_coarse(from_local(year, month, day, 12, 0))
                    });
                    let enabled = end >= lo && start <= hi && !coarse;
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

/// Custom build: takes the chosen moment to the month now shown, at the same day and time: the
/// replay starts in the month on screen, never in the one it was left on. Where only a part of the
/// month has 5-minute bars, to where they begin.
fn follow_month(state: &mut ReplayDateSheetState, (lo, hi): (i64, i64), history: Option<&History>) {
    let (year, month) = (state.display_year, state.display_month);
    let (_, _, day, hour, minute, _) = local_fields(state.draft_ms);
    let last = days_in_month(year, month);
    let moment = from_local(year, month, day.min(last), hour, minute).clamp(lo, hi);
    let from = from_local(year, month, 1, 0, 0).max(lo);
    let to = from_local(year, month, last, 23, 59).min(hi);
    state.draft_ms = history
        .filter(|history| history.is_coarse(moment))
        .and_then(|history| history.first_fine(from, to))
        .unwrap_or(moment);
}

/// A moment at random at the left, Cancel and Start at the right.
fn buttons(
    ui: &mut egui::Ui,
    result: &mut Option<ReplayDateSheetResult>,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
    range: Option<(i64, i64)>,
    history: Option<&History>,
) {
    let is_coarse = |ms| history.is_some_and(|history| history.is_coarse(ms));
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
                let moment = (0..1_000)
                    .map(|_| lo + ((hi - lo) as f64 * 0.8 * random_unit()) as i64)
                    .find(|moment| !is_coarse(*moment))
                    .or_else(|| history.and_then(|history| history.newest_start(lo, hi)));
                if let Some(moment) = moment {
                    state.draft_ms = snap_to(timeline, moment)
                        .filter(|bar| !is_coarse(*bar))
                        .unwrap_or(moment);
                    (state.display_year, state.display_month, ..) = local_fields(state.draft_ms);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::sheet_button(ui, tr!("Start Replay"), true, range.is_some() && !is_coarse(state.draft_ms)).clicked() {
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
                show(ui.ctx(), &mut state, &timeline, None);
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
                    show(ui.ctx(), &mut state, &timeline, None);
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
                        show(ui.ctx(), &mut state, &timeline, None);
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

    /// Another month or year on screen is where the replay starts: the day chosen before stayed
    /// behind, and every start went there.
    #[test]
    fn the_chosen_day_follows_the_month_shown() {
        let range = (from_utc(2015, 1, 2, 7, 0), from_utc(2026, 12, 24, 21, 0));
        let mut state = ReplayDateSheetState {
            draft_ms: from_local(2026, 11, 30, 11, 52),
            display_year: 2023,
            display_month: 2,
            ..Default::default()
        };
        follow_month(&mut state, range, None);
        assert_eq!(state.draft_ms, from_local(2023, 2, 28, 11, 52));

        // A year with nothing to play keeps its day, so that the sheet offers its download.
        let mut held = History {
            years: vec![HistoryYear {
                year: 2026,
                counted: true,
                missing: vec![(from_utc(2015, 1, 1, 0, 0), from_utc(2026, 9, 27, 0, 0))],
                state: YearState::Missing,
            }],
            link: Link::Ready,
        };
        state.display_year = 2022;
        follow_month(&mut state, range, Some(&held));
        assert_eq!(state.draft_ms, from_local(2022, 2, 28, 11, 52));
        assert!(held.is_coarse(state.draft_ms));
        // Half a month: where its bars begin.
        state.draft_ms = from_local(2022, 2, 10, 9, 0);
        (state.display_year, state.display_month) = (2026, 9);
        follow_month(&mut state, range, Some(&held));
        assert_eq!(state.draft_ms, from_utc(2026, 9, 27, 0, 0));
        // Downloaded: the day itself.
        held.years[0].missing.clear();
        state.draft_ms = from_local(2022, 2, 10, 9, 0);
        follow_month(&mut state, range, Some(&held));
        assert_eq!(state.draft_ms, from_local(2026, 9, 10, 9, 0));
    }

    fn history(ready: bool) -> History {
        let states = [
            YearState::Held,
            YearState::Missing,
            YearState::Running(0.43),
            YearState::Done,
            YearState::Unavailable,
            YearState::Missing,
        ];
        History {
            years: (0..12)
                .map(|back| {
                    let year = 2023 - back as i64;
                    let state = states[back % states.len()];
                    HistoryYear {
                        year,
                        counted: true,
                        missing: match state {
                            YearState::Held | YearState::Done => Vec::new(),
                            _ => vec![(from_utc(year, 1, 1, 0, 0), from_utc(year + 1, 1, 1, 0, 0))],
                        },
                        state,
                    }
                })
                .collect(),
            link: if ready { Link::Ready } else { Link::Silent },
        }
    }

    /// The years stand beside the calendar without making the sheet taller, whatever they say and
    /// however long the words are, and their buttons do what they say.
    #[test]
    fn the_years_fit_beside_the_calendar_and_ask_for_what_is_missing() {
        use crate::i18n::{Locale, with_locale};
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{AppTheme, RestoreDefaultTheme};
        let _theme = RestoreDefaultTheme;
        let timeline: Vec<i64> = (0..400)
            .map(|bar| 1_700_000_000_000 + bar * 3_600_000)
            .collect();
        let height = |screen: &Screen| {
            screen
                .ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("start-replay")))
                .expect("the sheet is on screen")
                .height()
        };
        for (name, locale) in [("en", Locale::ENGLISH), ("pseudo", Locale::PSEUDO)] {
            with_locale(locale, || {
                let mut plain = None;
                for history in [None, Some(history(true)), Some(history(false))] {
                    for (theme_name, app_theme) in
                        [("dark", AppTheme::Dark), ("light", AppTheme::Light)]
                    {
                        let mut screen = Screen::new(egui::vec2(720.0, 700.0));
                        theme::apply(&screen.ctx, app_theme);
                        let mut state = ReplayDateSheetState::default();
                        state.open(&timeline, Some(1_600_000_000_000));
                        let mut last = None;
                        for _ in 0..4 {
                            last = Some(screen.run(Vec::new(), |ui| {
                                show(ui.ctx(), &mut state, &timeline, history.as_ref());
                            }));
                        }
                        let last = last.expect("a frame");
                        assert_eq!(Screen::truncated_text(&last), Vec::<String>::new(), "{name}");
                        let tall = height(&screen);
                        assert!(
                            (tall - *plain.get_or_insert(tall)).abs() < 1.0,
                            "{name}: the list makes the sheet {tall} tall, not {plain:?}"
                        );
                        if gallery_dir().is_some() {
                            let ready = history.as_ref().map(|history| history.link == Link::Ready);
                            screen.save(
                                &format!("replay-years-{name}-{theme_name}-{ready:?}"),
                                last,
                            );
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn a_year_moves_the_calendar_and_its_icon_asks_for_the_download() {
        use crate::ui::render_tests::Screen;
        let timeline: Vec<i64> = (0..400)
            .map(|bar| 1_700_000_000_000 + bar * 3_600_000)
            .collect();
        let click = |ready: bool, what: &str, right: bool| {
            let mut screen = Screen::new(egui::vec2(720.0, 700.0));
            let mut state = ReplayDateSheetState::default();
            state.open(&timeline, Some(1_600_000_000_000));
            let history = history(ready);
            let mut at = None;
            let mut last = None;
            for _ in 0..4 {
                last = Some(screen.run(Vec::new(), |ui| {
                    show(ui.ctx(), &mut state, &timeline, Some(&history));
                }));
            }
            for shape in &last.expect("a frame").shapes {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.text() == what
                {
                    at = Some(text.visual_bounding_rect().center());
                }
            }
            let mut at = at.expect("the year is listed");
            if right {
                // The icon ends the row.
                at.x += HISTORY_WIDTH - 60.0;
            }
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let mut answer = None;
            for events in [
                vec![egui::Event::PointerMoved(at)],
                vec![button(true)],
                vec![button(false)],
            ] {
                let _ = screen.run(events, |ui| {
                    answer = answer.or(show(ui.ctx(), &mut state, &timeline, Some(&history)));
                });
            }
            assert!(state.is_open(), "neither closes the sheet");
            (answer, state.display_year)
        };
        assert_eq!(click(true, "2021", false), (None, 2021));
        assert_eq!(
            click(true, "2022", true),
            (Some(ReplayDateSheetResult::Download(2022)), 2023)
        );
        // MetaTrader is shut: the year is asked for all the same, and waits for it.
        assert_eq!(
            click(false, "2022", true).0,
            Some(ReplayDateSheetResult::Download(2022))
        );
        // Before the series begins there is nothing to show: it stays where it opened.
        assert_eq!(click(true, "2017", false), (None, 2023));
    }

    #[test]
    fn a_start_read_again_reaches_the_bars_downloaded_meanwhile() {
        let mut state = ReplayDateSheetState::default();
        state.open(&[5_000, 6_000], Some(4_000));
        state.set_earliest(Some(1_000));
        assert_eq!(reachable(&[5_000, 6_000], state.earliest), Some((1_000, 6_000)));
        // A read that failed takes nothing back.
        state.set_earliest(None);
        assert_eq!(state.earliest, Some(1_000));
    }

    /// Five minutes and up or nothing: a year with longer bars only cannot be started in, whatever
    /// is pressed, and the sheet does not open there.
    #[test]
    fn a_year_without_five_minute_bars_starts_no_replay() {
        use crate::ui::render_tests::Screen;
        // Bars from 2020 on, the chart's own from November 2023.
        let timeline: Vec<i64> = (0..400)
            .map(|bar| 1_700_000_000_000 + bar * 3_600_000)
            .collect();
        let earliest = from_utc(2020, 1, 1, 0, 0);
        let history = history(true);
        assert!(history.is_coarse(from_utc(2022, 6, 1, 0, 0)));
        assert!(!history.is_coarse(from_utc(2020, 6, 1, 0, 0)));
        let texts = |state: &mut ReplayDateSheetState| {
            let mut screen = Screen::new(egui::vec2(720.0, 700.0));
            let mut last = None;
            for _ in 0..4 {
                last = Some(screen.run(Vec::new(), |ui| {
                    show(ui.ctx(), state, &timeline, Some(&history));
                }));
            }
            last.expect("a frame")
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let mut state = ReplayDateSheetState::default();
        state.open(&timeline, Some(earliest));
        state.draft_ms = from_utc(2022, 6, 1, 12, 0);
        let shown = texts(&mut state);
        assert_eq!(local_fields(state.draft_ms).0, 2023, "moved to where it can start");
        assert!(shown.iter().any(|text| text == "M5"));
        for longer in ["M15", "H1"] {
            assert!(!shown.iter().any(|text| text == longer), "{longer}");
        }
        // Taken there by hand, it says what to do instead.
        state.draft_ms = from_utc(2022, 6, 1, 12, 0);
        assert!(texts(&mut state).iter().any(|text| text == "Download 2022 to start here"));
    }
}
