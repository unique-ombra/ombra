//! Custom build: the sheet that downloads the history of many pairs at once: which pairs, ticked one
//! by one or taken from a watchlist, and from which year. While a download goes on it shows how each
//! pair stands. A pure view: it returns what was asked, and `service::history_plan` does it.

use crate::i18n::tr;
use crate::service::history_arrivals::Arrived;
use crate::service::history_plan::{FIRST_YEAR, PairState, View};
use crate::service::metatrader_bridge::Link;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::theme;
use eframe::egui::{self, Color32, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use std::collections::BTreeSet;

const WIDTH: f32 = 400.0;
const MARGIN: f32 = 20.0;
const ROW: f32 = 30.0;
/// Nine rows and a half: a list that goes on shows that it does.
const LIST: f32 = 285.0;
/// The year proposed.
const USUAL_YEAR: i64 = 2019;
/// What a year of one pair takes: seconds to download, and megabytes on the disk.
const YEAR_SECONDS: f64 = 40.0;
const YEAR_MB: f64 = 12.0;

/// A pair that can be downloaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub code: String,
    pub name: String,
}

/// A watchlist, as far as MetaTrader 5 has its markets.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub name: String,
    pub codes: Vec<String>,
    /// Markets of the list that come from somewhere else.
    pub others: usize,
}

/// What the sheet shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub pairs: Vec<Offered>,
    pub lists: Vec<List>,
    /// Whether MetaTrader 5 is open and connected. A download asked for while it is not waits for it.
    pub link: Link,
    pub this_year: i64,
    /// The download going on, or what the last one came to.
    pub plan: Option<View>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Start { codes: Vec<String>, from_year: i64 },
    /// Ask for nothing more; or, of a download that is over, put its outcome away.
    Stop,
    Close,
}

#[derive(Default)]
pub struct HistorySheetState {
    open: bool,
    /// The list the ticks were taken from: 0 is none, chosen by hand.
    source: usize,
    ticked: BTreeSet<String>,
    from_year: i64,
}

impl HistorySheetState {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens it with `code`, the chart's own pair, ticked when nothing was chosen before.
    pub fn open(&mut self, code: Option<&str>) {
        self.open = true;
        if self.from_year == 0 {
            self.from_year = USUAL_YEAR;
        }
        if self.ticked.is_empty() {
            self.ticked.extend(code.map(str::to_owned));
        }
    }
}

pub fn show(ctx: &egui::Context, state: &mut HistorySheetState, shown: &Shown) -> Option<Action> {
    if !state.open {
        return None;
    }
    let id = egui::Id::unique("download-history");
    let (mut action, escaped) = sheet::show_escapable(ctx, id, WIDTH + 2.0 * MARGIN, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::same(MARGIN as i8))
            .show(ui, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().item_spacing.y = 0.0;
                match &shown.plan {
                    Some(plan) => under_way(ui, plan, shown),
                    None => choose(ui, state, shown),
                }
            })
            .inner
    });
    if escaped {
        action = Some(Action::Close);
    }
    if action == Some(Action::Close) {
        state.open = false;
    }
    if shown.plan.as_ref().is_some_and(|plan| !plan.is_over()) {
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    } else {
        // MetaTrader may be opened, or its symbols listed, while it is looked at.
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
    }
    action
}

fn title(ui: &mut Ui, title: &str, detail: &str) {
    ui.label(kit::text(title, size::TITLE2, SEMIBOLD, theme::text_primary()));
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(kit::text(
            detail,
            size::CALLOUT,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    ui.add_space(14.0);
}

fn choose(ui: &mut Ui, state: &mut HistorySheetState, shown: &Shown) -> Option<Action> {
    title(
        ui,
        tr!("Download history"),
        tr!("5-minute bars from MetaTrader 5, for every timeframe from M5 up in the replay."),
    );
    let codes = || shown.pairs.iter().map(|pair| pair.code.clone());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let mut labels = vec![tr!("Choose pairs").to_owned()];
        labels.extend(shown.lists.iter().map(|list| list.name.clone()));
        let source = state.source.min(labels.len() - 1);
        if let Some(picked) = kit::menu_picker(ui, 210.0, &labels, source, true) {
            state.source = picked;
            if let Some(list) = picked.checked_sub(1).and_then(|at| shown.lists.get(at)) {
                state.ticked = list.codes.iter().cloned().collect();
            }
        }
        let all = !shown.pairs.is_empty() && codes().all(|code| state.ticked.contains(&code));
        let label = if all { tr!("Select none") } else { tr!("Select all") };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if kit::sheet_button(ui, label, false, !shown.pairs.is_empty()).clicked() {
                state.source = 0;
                state.ticked = if all { BTreeSet::new() } else { codes().collect() };
            }
        });
    });
    ui.add_space(10.0);
    // The ticked ones first as they were when the list was chosen would jump about: the order stays.
    let mut toggled = None;
    list(ui, shown.pairs.len(), |ui, at| {
        let pair = &shown.pairs[at];
        let ticked = state.ticked.contains(&pair.code);
        if row(ui, &pair.code, &pair.name, Mark::Box(ticked), None).clicked() {
            toggled = Some((pair.code.clone(), !ticked));
        }
    });
    if let Some((code, ticked)) = toggled {
        state.source = 0;
        if ticked {
            state.ticked.insert(code);
        } else {
            state.ticked.remove(&code);
        }
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(kit::text(
            tr!("From the year"),
            size::BODY,
            REGULAR,
            theme::text_primary(),
        ));
        let years: Vec<i64> = (FIRST_YEAR..=shown.this_year.max(FIRST_YEAR)).rev().collect();
        let labels: Vec<String> = years.iter().map(i64::to_string).collect();
        let at = years.iter().position(|year| *year == state.from_year).unwrap_or(0);
        if let Some(picked) = kit::menu_picker_fitted(ui, 76.0, &labels, at, true) {
            state.from_year = years[picked];
        }
    });
    ui.add_space(8.0);
    // Only what can be asked for: a tick may stand for a pair that is no longer offered.
    let chosen: Vec<String> = codes().filter(|code| state.ticked.contains(code)).collect();
    ui.add(
        egui::Label::new(kit::text(
            summary(state, shown, chosen.len()),
            size::CALLOUT,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    ui.add_space(16.0);
    let mut action = None;
    footer(ui, |ui| {
        let can = !chosen.is_empty();
        if kit::sheet_button(ui, tr!("Download"), true, can).clicked() {
            action = Some(Action::Start {
                codes: chosen.clone(),
                from_year: state.from_year,
            });
        }
        if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
            action = Some(Action::Close);
        }
    });
    action
}

/// What the download will come to at most: what is here already is not downloaded again.
fn summary(state: &HistorySheetState, shown: &Shown, pairs: usize) -> String {
    let others = state
        .source
        .checked_sub(1)
        .and_then(|at| shown.lists.get(at))
        .map_or(0, |list| list.others);
    if pairs == 0 && others == 0 {
        return tr!("Choose at least one pair.").to_owned();
    }
    let years = (shown.this_year - state.from_year + 1).max(1) as f64 * pairs as f64;
    let time = duration(years * YEAR_SECONDS / 60.0);
    let mut text = tr!(
        "Pairs: {pairs}. At most {time} and {size} GB; what is here already is skipped.",
        pairs = pairs,
        time = time,
        size = format!("{:.1}", (years * YEAR_MB / 1_000.0).max(0.1))
    );
    if others > 0 {
        text.push(' ');
        text.push_str(&tr!(
            "Not from MetaTrader 5, left out: {others}.",
            others = others
        ));
    }
    if let Some(waiting) = waiting(shown.link) {
        text.push(' ');
        text.push_str(waiting);
    }
    text
}

/// What keeps a download from going on now, and what to do about it.
pub(super) fn waiting(link: Link) -> Option<&'static str> {
    match link {
        Link::Ready => None,
        Link::Offline => Some(tr!(
            "MetaTrader 5 is open but not connected: check that it is logged in. The download starts by itself."
        )),
        Link::Silent if cfg!(windows) => Some(tr!(
            "MetaTrader 5 does not answer. Ombra opens it when you press Download; if it is open already, close it."
        )),
        Link::Silent => Some(tr!(
            "MetaTrader 5 does not answer. If it is open, close it: it opens again and the download starts by itself."
        )),
    }
}

fn under_way(ui: &mut Ui, plan: &View, shown: &Shown) -> Option<Action> {
    let over = plan.is_over();
    let detail = if over {
        tr!("The pairs can be replayed from {year}.", year = plan.from_year)
    } else {
        waiting(shown.link)
            .unwrap_or(if percent(plan.share()) == 0 {
                tr!(
                    "MetaTrader 5 gets the bars of every pair first: the percentages stay at 0 for a while. You can close this window."
                )
            } else {
                tr!("You can close this window: it goes on by itself.")
            })
            .to_owned()
    };
    let heading = if over {
        tr!("History downloaded").to_owned()
    } else {
        tr!(
            "Downloading from {year}: {percent}%",
            year = plan.from_year,
            percent = percent(plan.share())
        )
    };
    title(ui, &heading, &detail);
    bar(ui, plan.share());
    if let Some(arrived) = plan.arrived.as_ref().filter(|_| !over) {
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(kit::text(
                arrivals(arrived, shown.link),
                size::CALLOUT,
                REGULAR,
                theme::text_primary(),
            ))
            .wrap(),
        );
    }
    ui.add_space(12.0);
    list(ui, plan.pairs.len(), |ui, at| {
        let pair = &plan.pairs[at];
        let name = (shown.pairs.iter())
            .find(|offered| offered.code == pair.code)
            .map_or(pair.code.as_str(), |offered| offered.name.as_str());
        let (mark, text) = match pair.state {
            PairState::Running(share) => (Mark::None, running(plan, &pair.code, share)),
            PairState::Done => (Mark::Tick, String::new()),
            PairState::Refused => (Mark::None, tr!("Unavailable").to_owned()),
        };
        row(ui, &pair.code, name, mark, Some(&text));
    });
    ui.add_space(16.0);
    let mut action = None;
    footer(ui, |ui| {
        if over {
            if kit::sheet_button(ui, tr!("Done"), true, true).clicked() {
                action = Some(Action::Stop);
            }
            return;
        }
        if kit::sheet_button(ui, tr!("Close"), true, true).clicked() {
            action = Some(Action::Close);
        }
        if kit::sheet_button(ui, tr!("Stop"), false, true).clicked() {
            action = Some(Action::Stop);
        }
    });
    action
}

/// How a pair stands: what MetaTrader has of it, and how much of that is here.
fn running(plan: &View, code: &str, share: f32) -> String {
    let megabytes = (plan.arrived.as_ref())
        .and_then(|arrived| arrived.of_pair.get(code))
        .map_or(0, |bytes| bytes / 1_000_000);
    let percent = percent(share);
    if megabytes == 0 {
        format!("{percent}%")
    } else {
        tr!(
            "{megabytes} MB · {percent}%",
            megabytes = megabytes,
            percent = percent
        )
    }
}

/// The gigabytes that came and the time the rest takes.
fn arrivals(arrived: &Arrived, link: Link) -> String {
    let gigabytes = |bytes: u64| bytes as f64 / 1e9;
    let mut text = tr!(
        "{here} of about {all} GB downloaded.",
        here = format!("{:.2}", gigabytes(arrived.bytes)),
        all = format!("{:.1}", gigabytes(arrived.expected).max(0.1))
    );
    if link != Link::Ready {
        return text;
    }
    text.push(' ');
    if let Some(still) = arrived.still {
        text.push_str(&tr!(
            "Nothing new for {minutes} min: close Ombra and open it again, it goes on from here.",
            minutes = still.as_secs() / 60
        ));
    } else if let Some(left) = arrived.left {
        text.push_str(&tr!("About {time} left.", time = duration(left.as_secs_f64() / 60.0)));
    } else {
        text.push_str(tr!("Working out the time left…"));
    }
    text
}

fn duration(minutes: f64) -> String {
    let minutes = minutes.ceil().max(1.0);
    if minutes > 90.0 {
        tr!("{hours} h", hours = format!("{:.1}", minutes / 60.0))
    } else {
        tr!("{minutes} min", minutes = minutes)
    }
}

/// Whole percent, and 100 only when it is all there.
fn percent(share: f32) -> u32 {
    (share.clamp(0.0, 1.0) * 100.0).floor() as u32
}

fn bar(ui: &mut Ui, share: f32) {
    let (track, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
    let mut done = track;
    done.set_width(track.width() * share.clamp(0.0, 1.0));
    ui.painter().rect_filled(track, 2.0, kit::primary(0.10));
    ui.painter().rect_filled(done, 2.0, theme::text_secondary());
}

/// A list of `count` rows, as tall whatever it holds.
fn list(ui: &mut Ui, count: usize, mut draw: impl FnMut(&mut Ui, usize)) {
    let width = ui.available_width();
    egui::Frame::new()
        .stroke(Stroke::new(1.0, kit::primary(0.12)))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(width - 10.0);
            kit::scroll::keep_bars_visible(ui);
            egui::ScrollArea::vertical()
                .id_salt("download-history-pairs")
                .max_height(LIST)
                .min_scrolled_height(LIST)
                .auto_shrink([false, false])
                .show_rows(ui, ROW, count, |ui, rows| {
                    for at in rows {
                        draw(ui, at);
                    }
                });
        });
}

enum Mark {
    None,
    Box(bool),
    Tick,
}

fn row(ui: &mut Ui, code: &str, name: &str, mark: Mark, state: Option<&str>) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let id = ui.scope_id().with(("download-history", code));
    let pressable = matches!(mark, Mark::Box(_));
    let sense = if pressable { Sense::click() } else { Sense::hover() };
    let response = crate::ui::accessibility::label(ui.interact(rect, id, sense), name);
    if pressable && response.hovered() {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(0.0, 1.0)), 6.0, kit::primary(0.05));
    }
    let mut left = rect.left() + 10.0;
    if let Mark::Box(ticked) = mark {
        let area = Rect::from_center_size(pos2(left + 8.0, rect.center().y), Vec2::splat(15.0));
        checkbox(ui.painter(), area, ticked);
        left += 28.0;
    }
    let ink = theme::text_primary();
    let room = rect.right() - left - 130.0;
    let name = kit::galley(ui, name, size::BODY, MEDIUM, ink, room);
    ui.painter()
        .galley(pos2(left, rect.center().y - name.size().y / 2.0), name, ink);
    let right = rect.right() - 12.0;
    if matches!(mark, Mark::Tick) {
        let area = Rect::from_center_size(pos2(right - 6.0, rect.center().y), Vec2::splat(12.0));
        crate::ui::icons::paint(
            ui.painter(),
            area,
            crate::ui::icons::Icon::Check,
            theme::text_secondary(),
        );
    }
    if let Some(state) = state.filter(|state| !state.is_empty()) {
        let ink = theme::text_secondary();
        let state = kit::galley(ui, state, size::SUBHEADLINE, MEDIUM, ink, f32::INFINITY);
        let at = pos2(right - state.size().x, rect.center().y - state.size().y / 2.0);
        ui.painter().galley(at, state, ink);
    }
    response
}

/// As the symbol search draws its own.
fn checkbox(painter: &egui::Painter, rect: Rect, ticked: bool) {
    if !ticked {
        let ink = theme::with_alpha(theme::text_secondary(), 0.7);
        painter.rect_stroke(rect, 3.0, Stroke::new(1.2, ink), StrokeKind::Inside);
        return;
    }
    painter.rect_filled(rect, 3.0, theme::text_primary());
    let at = |x: f32, y: f32| rect.min + vec2(rect.width() * x, rect.height() * y);
    let ink: Color32 = theme::surface();
    let stroke = Stroke::new(1.6, ink);
    painter.line_segment([at(0.24, 0.52), at(0.43, 0.72)], stroke);
    painter.line_segment([at(0.43, 0.72), at(0.78, 0.30)], stroke);
}

/// The buttons, the first added at the right end.
fn footer(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, 28.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            add(ui);
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};
    use crate::service::history_plan::Pair;
    use crate::ui::render_tests::{Screen, gallery_dir};
    use crate::ui::theme::{AppTheme, RestoreDefaultTheme};

    fn shown() -> Shown {
        let names = [
            "GOLD", "SILVER", "EURUSD", "GBPUSD", "AUDUSD", "USDJPY", "USDCHF", "EURGBP", "DE30",
            "US30", "US100", "OILWTI", "EURCHF",
        ];
        Shown {
            pairs: names
                .iter()
                .map(|name| Offered {
                    code: format!("{name}_PRO"),
                    name: (*name).to_owned(),
                })
                .collect(),
            lists: vec![List {
                name: "Watchlist TradingView".to_owned(),
                codes: vec!["GOLD_PRO".to_owned(), "EURUSD_PRO".to_owned()],
                others: 1,
            }],
            link: Link::Ready,
            this_year: 2026,
            plan: None,
        }
    }

    fn plan(over: bool) -> View {
        let state = |state| if over { PairState::Done } else { state };
        View {
            from_year: 2021,
            pairs: [
                ("GOLD_PRO", PairState::Done),
                ("EURUSD_PRO", PairState::Running(0.43)),
                ("US100_PRO", PairState::Running(0.0)),
            ]
            .map(|(code, now)| Pair {
                code: code.to_owned(),
                state: state(now),
            })
            .to_vec(),
            arrived: None,
        }
    }

    /// Every pair at 0%, while MetaTrader gets their bars.
    fn arriving(left: Option<u64>) -> View {
        let mut view = plan(false);
        view.pairs.iter_mut().for_each(|pair| pair.state = PairState::Running(0.0));
        view.arrived = Some(Arrived {
            bytes: 1_340_000_000,
            expected: 8_700_000_000,
            of_pair: [("GOLD_PRO".to_owned(), 266_000_000), ("EURUSD_PRO".to_owned(), 88_000_000)]
                .into(),
            left: left.map(std::time::Duration::from_secs),
            still: None,
        });
        view
    }

    fn still() -> View {
        let mut view = arriving(None);
        if let Some(arrived) = &mut view.arrived {
            arrived.still = Some(std::time::Duration::from_secs(17 * 60));
        }
        view
    }

    #[test]
    fn a_download_says_its_gigabytes_and_its_time() {
        with_locale(Locale::ENGLISH, || {
            let says = |view: View| arrivals(&view.arrived.expect("files"), Link::Ready);
            assert_eq!(
                says(arriving(Some(9_000))),
                "1.34 of about 8.7 GB downloaded. About 2.5 h left."
            );
            assert!(says(arriving(None)).ends_with("Working out the time left…"));
            assert!(says(still()).contains("Nothing new for 17 min"));
            assert_eq!(running(&arriving(None), "GOLD_PRO", 0.0), "266 MB · 0%");
            assert_eq!(running(&arriving(None), "US100_PRO", 0.0), "0%");
        });
    }

    fn texts(output: &egui::FullOutput) -> Vec<(String, egui::Pos2)> {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    text.visual_bounding_rect().center(),
                )),
                _ => None,
            })
            .collect()
    }

    fn click(screen: &mut Screen, state: &mut HistorySheetState, shown: &Shown, what: &str) -> Option<Action> {
        let mut last = None;
        for _ in 0..4 {
            last = Some(screen.run(Vec::new(), |ui| {
                show(ui.ctx(), state, shown);
            }));
        }
        let at = texts(&last.expect("a frame"))
            .into_iter()
            .find(|(text, _)| text == what)
            .unwrap_or_else(|| panic!("{what} is not shown"))
            .1;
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
                answer = answer.take().or(show(ui.ctx(), state, shown));
            });
        }
        answer
    }

    #[test]
    fn pairs_are_ticked_and_asked_for_from_a_year() {
        let _theme = RestoreDefaultTheme;
        let mut screen = Screen::new(egui::vec2(720.0, 700.0));
        let mut state = HistorySheetState::default();
        state.open(Some("GOLD_PRO"));
        let shown = shown();
        assert_eq!(click(&mut screen, &mut state, &shown, "SILVER"), None);
        assert_eq!(
            click(&mut screen, &mut state, &shown, "Download"),
            Some(Action::Start {
                codes: vec!["GOLD_PRO".to_owned(), "SILVER_PRO".to_owned()],
                from_year: 2019,
            })
        );
        assert_eq!(click(&mut screen, &mut state, &shown, "Select all"), None);
        assert_eq!(state.ticked.len(), 13);
        // Nobody to ask now: it is written down, and waits.
        let away = Shown {
            link: Link::Silent,
            ..shown
        };
        assert!(matches!(
            click(&mut screen, &mut state, &away, "Download"),
            Some(Action::Start { .. })
        ));
        assert_eq!(click(&mut screen, &mut state, &away, "Cancel"), Some(Action::Close));
        assert!(!state.is_open());
    }

    #[test]
    fn a_download_can_be_left_to_itself_or_stopped() {
        let _theme = RestoreDefaultTheme;
        let mut screen = Screen::new(egui::vec2(720.0, 700.0));
        let mut state = HistorySheetState::default();
        state.open(None);
        let mut shown = shown();
        shown.plan = Some(plan(false));
        assert_eq!(click(&mut screen, &mut state, &shown, "Stop"), Some(Action::Stop));
        assert_eq!(click(&mut screen, &mut state, &shown, "Close"), Some(Action::Close));
    }

    #[test]
    fn it_fits_whatever_the_language() {
        let _theme = RestoreDefaultTheme;
        for (name, locale) in [("en", Locale::ENGLISH), ("pseudo", Locale::PSEUDO)] {
            with_locale(locale, || {
                for (what, plan, link) in [
                    ("choose", None, Link::Ready),
                    ("silent", None, Link::Silent),
                    ("offline", None, Link::Offline),
                    ("running", Some(plan(false)), Link::Ready),
                    ("preparing", Some(arriving(None)), Link::Ready),
                    ("timed", Some(arriving(Some(9_000))), Link::Ready),
                    ("still", Some(still()), Link::Ready),
                    ("waiting", Some(arriving(None)), Link::Silent),
                    ("over", Some(plan(true)), Link::Ready),
                ] {
                    for (theme_name, app_theme) in
                        [("dark", AppTheme::Dark), ("light", AppTheme::Light)]
                    {
                        let mut screen = Screen::new(egui::vec2(720.0, 700.0));
                        theme::apply(&screen.ctx, app_theme);
                        let mut state = HistorySheetState::default();
                        state.open(Some("GOLD_PRO"));
                        state.source = 1;
                        state.ticked.insert("EURUSD_PRO".to_owned());
                        let shown = Shown {
                            plan: plan.clone(),
                            link,
                            ..shown()
                        };
                        let mut last = None;
                        for _ in 0..4 {
                            last = Some(screen.run(Vec::new(), |ui| {
                                show(ui.ctx(), &mut state, &shown);
                            }));
                        }
                        let last = last.expect("a frame");
                        assert_eq!(Screen::truncated_text(&last), Vec::<String>::new(), "{name}");
                        if gallery_dir().is_some() {
                            screen.save(&format!("history-{what}-{name}-{theme_name}"), last);
                        }
                    }
                }
            });
        }
    }
}
