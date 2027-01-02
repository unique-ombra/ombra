mod app;
mod backtest;
mod build_info;
mod clock;
mod crash_report;
mod format;
mod graphics;
mod host;
mod http_server;
mod i18n;
mod ingest;
#[cfg(test)]
mod layout_tests;
mod mcp;
mod model;
mod native_bridge;
mod paths;
mod pine_studio;
mod platform;
mod service;
mod store;
mod sync;
mod trading;
mod ui;
mod workspace;

use app::DegenViewApp;
use eframe::egui;

pub use crash_report::{install_panic_hook, note as note_startup};
pub use service::system::install_self::moved_home;
pub use sync::transport::native::{CloudKitFactory, NativeApi};
pub use sync::transport::{EventSink, TransportFactory};

/// Custom build: closes the MetaTrader 5 this app opened.
#[cfg(target_os = "macos")]
pub fn close_metatrader() {
    service::metatrader::close_with_app();
}

pub fn run_gui() -> Result<(), Box<dyn std::error::Error>> {
    run_gui_with(None)
}

/// Runs the app. `sync` connects iCloud Sync to CloudKit; builds without it pass `None` and the
/// feature stays out of Settings.
pub fn run_gui_with(
    sync: Option<std::sync::Arc<dyn TransportFactory>>,
) -> Result<(), Box<dyn std::error::Error>> {
    crash_report::begin_startup_log();
    // Custom build: what the last Quit turned off.
    #[cfg(target_os = "macos")]
    service::system::background::start();
    // Started by an update on Windows or Linux: let the process it replaces exit before the database
    // opens, and do not open it at all if that process never does (two instances on one store).
    service::update::install::wait_for_predecessor()?;
    crash_report::note("opening the database");
    let store = store::open_default()?;
    crash_report::note("database open");
    // Before a chart is read.
    if let Err(error) =
        degenview_market_core::lock::lock(&store).give_every_chart_the_app_look()
    {
        crash_report::note(&format!("the look was not given: {error}"));
    }
    // Custom build: the templates and the indicators the app comes with, once.
    {
        let store = degenview_market_core::lock::lock(&store);
        if let Err(error) = store.give_house_templates() {
            crash_report::note(&format!("the templates were not given: {error}"));
        }
        if let Err(error) = store.give_house_ranges() {
            crash_report::note(&format!("the range letters were not given: {error}"));
        }
        if let Err(error) = store.give_small_words() {
            crash_report::note(&format!("the line words were not changed: {error}"));
        }
        if let Some(mut library) = store::scripts::ScriptStore::default_location()
            && let Err(error) = store.give_house_indicators(&mut library)
        {
            crash_report::note(&format!("the indicators were not given: {error}"));
        }
    }
    // Before the first request: every agent and live feed follows the saved network settings.
    service::net::init(&degenview_market_core::lock::lock(&store));
    // Before the first window draws: every label is looked up in this language.
    host::language::init(&degenview_market_core::lock::lock(&store));
    // Held until the app ends: the alert service reads data sources only while no app is open.
    // Without it the two may read one file twice, which changes nothing.
    let _open = paths::data_dir().and_then(|data| service::custom::away::AppOpen::say(&data).ok());
    // Before the first chart draws: it asks what each of the user's own series is.
    {
        let store = degenview_market_core::lock::lock(&store);
        let series = store.data_series();
        service::custom::set_definitions(series.clone());
        service::custom::supervisor().apply(&store.data_sources(), &series);
    }
    // Custom build: the history that was being downloaded when the app was closed.
    service::history_plan::resume();
    // Custom build: a Mac with programs of its own for MetaTrader and its prices keeps those.
    #[cfg(any(windows, target_os = "macos"))]
    if !service::metatrader::has_own_programs() {
        if let Err(error) = host::custom::relay::start(&store) {
            crash_report::note(&format!("MetaTrader relay not started: {error}"));
        }
        // First: while there is an account to ask for, nothing else opens MetaTrader.
        service::metatrader_setup::begin(host::connect_prices::is_put_off(&store));
        service::metatrader::look_after();
    }
    // Register the system time-zone offset provider and load the saved chart time zone.
    model::timezone::set_system_offset_provider(service::system::timezone::local_utc_offset_secs);
    model::timezone::set_active_timezone(
        degenview_market_core::lock::lock(&store).chart_timezone(),
    );
    // Before the first chart draws: how every chart writes dates and times.
    model::chart::moment_format::set_active(
        degenview_market_core::lock::lock(&store).moment_format(),
    );
    // Before the first watchlist price is shown: what a crypto or forex market's change is measured from.
    model::watchlist::daily_change::set_active(
        degenview_market_core::lock::lock(&store).daily_change(),
    );
    // A database copied from another Mac becomes this Mac's own before anything reads its ids.
    host::sync::adopt_this_mac(&store);
    // A finished update leaves the previous app in a hidden folder until the new one has started.
    service::work_queue::submit(service::update::install::cleanup_stale);
    service::work_queue::submit(service::update::install::sync_installed_version);
    // On macOS the Dock shows the bundle's DegenView.icns, so macOS can restyle it like every other
    // app (light, dark, clear, tinted). An icon set at runtime would replace it with a fixed picture;
    // an empty icon tells eframe to set none (`AppTitleIconSetter::new`).
    #[cfg(target_os = "macos")]
    let icon = egui::IconData::default();
    #[cfg(not(target_os = "macos"))]
    let icon = ui::window::chrome::app_icon();
    let graphics_prefs = host::settings::graphics::load(&degenview_market_core::lock::lock(&store));
    graphics::start(graphics_prefs, |graphics| {
        // The window is built afresh for each try: `run_native` takes its options and the app's
        // constructor by value, and a try that fails before the renderer exists never calls it.
        // Before the renderer starts: a driver that crashes while it is probed leaves no other trace.
        crash_report::note(graphics.note());
        let options = eframe::NativeOptions {
            wgpu_options: graphics.configure(eframe::NativeOptions::default().wgpu_options),
            viewport: egui::ViewportBuilder::default()
                .with_title("Ombra")
                .with_app_id(ui::window::chrome::APP_ID)
                // The surface is shared by every window, and eframe reads whether it may be
                // transparent from this first one (`ui::window::corners`).
                .with_transparent(ui::window::chrome::rounded_corners())
                .with_icon(icon.clone())
                .with_inner_size([1.0, 1.0])
                .with_position([-10_000.0, -10_000.0])
                // The root is only the coordinator and never shows: `degenview-eframe` leaves a
                // window the app built hidden hidden (Wayland cannot hide one, so there it never
                // presents it either).
                .with_visible(false),
            ..Default::default()
        };

        crash_report::note("creating the window and graphics");
        let renderer_ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ready = renderer_ready.clone();
        let needs_gpu = graphics.needs_gpu();
        let no_gpu = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let refused = no_gpu.clone();
        let (store, sync) = (store.clone(), sync.clone());
        let result = eframe::run_native(
            "DegenView",
            options,
            Box::new(move |creation| {
                // Which adapter and backend was chosen is the first thing to ask about a start that
                // shows nothing (a driver that hangs or crashes ends the log here).
                crash_report::note(&match &creation.wgpu_render_state {
                    Some(state) => format!("graphics ready: {:?}", state.adapter.get_info()),
                    None => "graphics ready".to_owned(),
                });
                let software = creation
                    .wgpu_render_state
                    .as_ref()
                    .is_some_and(|state| graphics::is_software(&state.adapter.get_info()));
                if needs_gpu && software {
                    refused.store(true, std::sync::atomic::Ordering::Relaxed);
                    return Err("only a software renderer on these backends".into());
                }
                ready.store(true, std::sync::atomic::Ordering::Relaxed);
                // Data of the user's own arrives on threads: an idle window draws it at once.
                let window = creation.egui_ctx.clone();
                service::custom::changes::set_waker(move || window.request_repaint());
                Ok(Box::new(DegenViewApp::new(creation, store, sync)))
            }),
        );
        match result {
            Ok(()) => graphics::Outcome::Started(()),
            Err(error) if no_gpu.load(std::sync::atomic::Ordering::Relaxed) => {
                crash_report::note("software renderer only; looking for a GPU");
                graphics::Outcome::SoftwareOnly(error.into())
            }
            Err(error) if renderer_ready.load(std::sync::atomic::Ordering::Relaxed) => {
                graphics::Outcome::Failed(error.into())
            }
            Err(error) => {
                crash_report::note(&format!("no renderer on these backends: {error}"));
                graphics::Outcome::NoRenderer(error.into())
            }
        }
    })
}

pub fn run_alert_agent() -> Result<(), Box<dyn std::error::Error>> {
    host::alert::runtime::run_alert_agent()
}
