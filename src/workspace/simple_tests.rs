//! Custom build: the simple bars and menus through the drawn workspace, with real clicks.
//! `DEGENVIEW_GALLERY_DIR=<dir>` also saves a picture of each step.

use super::*;
use crate::host::paper::PaperHost;
use crate::model::Tool;
use crate::model::features::{self, Feature};
use crate::store::{SharedStore, Store};
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme;
use crate::workspace::test_support::empty_workspace;
use degenview_market_core::Kline;
use eframe::egui::epaint::Shape;
use eframe::egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, vec2};

const HOUR: i64 = 3_600_000;

struct Window {
    screen: Screen,
    workspace: ChartWorkspace,
    paper: Arc<Mutex<PaperHost>>,
    last: FullOutput,
    _simple: features::Simple,
    _theme: theme::RestoreDefaultTheme,
}

impl Window {
    fn new() -> Self {
        let simple = features::Simple::new();
        let restore = theme::RestoreDefaultTheme;
        let screen = Screen::new(vec2(1440.0, 860.0));
        screen.ctx.set_theme(eframe::egui::ThemePreference::Light);
        let mut workspace = empty_workspace(31);
        let pair = InstrumentId::new(DataSource::Custom, "EURUSD_PRO");
        workspace.add_chart_for(&pair, &screen.ctx);
        workspace.charts[0].inbox = None;
        workspace.charts[0].candles = (0..300)
            .map(|index| {
                let close = 1.07 + (f64::from(index) * 0.31).sin() * 0.004;
                Kline {
                    open_time: i64::from(index) * HOUR,
                    close_time: (i64::from(index) + 1) * HOUR - 1,
                    open: close - 0.0006,
                    high: close + 0.0012,
                    low: close - 0.0016,
                    close,
                    volume: 10.0,
                }
            })
            .collect();
        workspace.charts[0].loading = false;
        workspace.watchlist_pane.set_visible(true);
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
        let mut window = Self {
            screen,
            workspace,
            paper: Arc::new(Mutex::new(PaperHost::load(store))),
            last: FullOutput::default(),
            _simple: simple,
            _theme: restore,
        };
        window.settle();
        window
    }

    fn frame(&mut self, events: Vec<Event>) {
        let (workspace, paper) = (&mut self.workspace, &self.paper);
        self.last = self.screen.run(events, |ui| {
            theme::sync(ui.ctx());
            workspace.ui(ui, paper);
        });
    }

    fn settle(&mut self) {
        for _ in 0..5 {
            self.frame(Vec::new());
        }
    }

    fn press(&mut self, at: Pos2, button: PointerButton) {
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(Vec::new());
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.settle();
    }

    fn click(&mut self, at: Pos2) {
        self.press(at, PointerButton::Primary);
    }

    fn at(&self, words: &str) -> Pos2 {
        fn find(shape: &Shape, words: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.job.text == words => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, words)),
                _ => None,
            }
        }
        self.last
            .shapes
            .iter()
            .find_map(|clipped| find(&clipped.shape, words))
            .unwrap_or_else(|| panic!("{words} is not on screen: {:?}", Screen::words(&self.last)))
    }

    fn shows(&self, words: &str) -> bool {
        Screen::words(&self.last).iter().any(|text| text == words)
    }

    fn picture(&mut self, name: &str) {
        if gallery_dir().is_some() {
            let output = std::mem::take(&mut self.last);
            self.screen.save(name, output);
            self.frame(Vec::new());
        }
    }

    /// The toolbar's last button and the strip's first tile, the cursor.
    const MORE: Pos2 = Pos2::new(1417.0, 22.0);
    const TOOLS: Pos2 = Pos2::new(22.0, 72.0);
}

#[test]
fn the_bar_keeps_the_essentials_and_the_rest_is_in_its_menu() {
    let mut window = Window::new();
    window.picture("semplice-1-schermata");
    for word in ["Indicatori", "Replay", "Alert"] {
        assert!(window.shows(word), "{word}");
    }
    window.click(Window::MORE);
    window.picture("semplice-2-menu");
    for word in ["Annulla", "Tipo di grafico", "Elenco alert", "Pine Studio", "Impostazioni…"] {
        assert!(window.shows(word), "{word}");
    }
    assert!(!window.shows("Portfolio"), "off until asked for");
    // A type picked in the submenu reaches the chart.
    let types = window.at("Tipo di grafico");
    window.click(types);
    window.picture("semplice-3-tipo");
    let line = window.at("Area");
    window.click(line);
    let chart = &window.workspace.charts[0];
    assert_eq!(
        chart.chart.effective_chart_type(chart.source),
        crate::model::ChartType::Area
    );
    assert!(!egui::Popup::is_any_open(&window.screen.ctx), "a pick ends the menu");
    features::set(Feature::Portfolio, true);
    window.click(Window::MORE);
    assert!(window.shows("Portfolio"));
}

/// The drawing strip is whole beside the simple bar; only what is switched off has no tile.
#[test]
fn the_drawing_strip_keeps_its_tools() {
    let mut window = Window::new();
    // The Lines tile: a click arms what it shows.
    window.click(Window::TOOLS + vec2(0.0, 40.0));
    window.picture("semplice-4-strumenti");
    assert_eq!(window.workspace.tools.active_tool(), Tool::TrendLine);
}

#[test]
fn a_right_click_offers_six_rows_and_trading_only_when_it_is_on() {
    let mut window = Window::new();
    window.press(Pos2::new(520.0, 420.0), PointerButton::Secondary);
    window.picture("semplice-6-destro");
    for word in ["Incolla", "Template", "Reimposta vista", "Rimuovi disegni", "Impostazioni…"] {
        assert!(window.shows(word), "{word}");
    }
    assert!(Screen::words(&window.last).iter().any(|word| word.starts_with("Alert su EURUSD")));
    assert!(!window.shows("Aggiungi un ordine di prova…"));
}

/// A replay as it is played: its controls are all in the floating box, the statistics take the
/// charts' place, and the way back leaves the replay where it was.
#[test]
fn a_replay_has_no_bar_above_and_its_statistics_are_a_page() {
    use crate::model::{ReplayCommand, ReplayStart, ReplayStatus};
    let mut window = Window::new();
    // While the start is chosen the bar is up.
    window.workspace.toggle_replay();
    window.settle();
    assert!(window.shows(crate::i18n::tr!("Random")));
    let started = window.workspace.replay_command(ReplayCommand::Start {
        chart_id: None,
        at: ReplayStart::At(200 * HOUR),
    });
    assert!(started.is_ok(), "{started:?}");
    window.settle();
    window.picture("backtest-1-conto");
    let broker = window.at("Inizia");
    window.click(broker);
    window.picture("backtest-2-replay");
    assert!(!window.shows(crate::i18n::tr!("Random")), "the bar is gone");
    for word in ["Asia", "Londra", "New York", "Esci", "Statistiche", "Conto"] {
        assert!(window.shows(word), "{word}");
    }
    let before = window.workspace.replay_view().current_ms;
    // The time opens the timeline and the way to another start.
    let time = Screen::words(&window.last)
        .into_iter()
        .find(|word| word.contains("gen 1970,"))
        .expect("the time it has reached");
    let time = window.at(&time);
    window.click(time);
    window.picture("backtest-3-tempo");
    assert!(window.shows("Scegli un altro inizio"));
    window.frame(vec![escape()]);
    window.settle();

    let statistics = window.at("Statistiche");
    window.click(statistics);
    assert!(window.shows("Torna al grafico"));
    assert!(!window.shows("Indicatori"), "the page stands in the bars' place too");
    let back = window.at("Torna al grafico");
    window.click(back);
    assert!(window.shows("Indicatori") && window.shows("Esci"));
    let view = window.workspace.replay_view();
    assert_eq!((view.current_ms, view.status), (before, ReplayStatus::Paused));

    let leave = window.at("Esci");
    window.click(leave);
    assert_eq!(window.workspace.replay_view().status, ReplayStatus::Inactive);
}

fn escape() -> Event {
    Event::Key {
        key: eframe::egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}
