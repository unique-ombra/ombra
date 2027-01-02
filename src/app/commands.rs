use super::AppAction;
use super::DegenViewApp;
use super::now_ms;
use super::tabs::TabContent;
use crate::host::settings::SettingsHost;
use crate::host::tab::window::TabRequest;
use crate::host::tradingview::Start;

use crate::model::alert::{AlertRuntimeCommand, AlertRuntimeCommandPayload};
use crate::model::pine::command::NewScript;
use crate::model::tab::windows::WindowClose;

use crate::native_bridge::{self, NativeCommand};
use crate::pine_studio::ExitReason;
use crate::pine_studio::editor::EditAction;

use crate::workspace::AddOutcome;
use eframe::egui;

/// The windows that are not tab windows and that ⌘W closes when they are in front.
fn tool_windows() -> [egui::ViewportId; 4] {
    [
        super::window::settings_viewport_id(),
        super::alert::window::alerts_viewport_id(),
        super::alert::window::script_editor_viewport_id(),
        super::financials::viewport_id(),
    ]
}

/// The first of `windows` that has the keyboard, if any.
fn tool_window_in_front(
    windows: &[egui::ViewportId],
    focused: impl Fn(egui::ViewportId) -> bool,
) -> Option<egui::ViewportId> {
    windows.iter().copied().find(|viewport| focused(*viewport))
}

impl DegenViewApp {
    pub(super) fn process_commands(&mut self, ctx: &egui::Context) {
        native_bridge::follow_language();
        native_bridge::set_edit_menu(
            self.with_focused_pine_studio(|pine| pine.edit_menu())
                .unwrap_or_default(),
        );
        native_bridge::set_new_script_enabled(
            self.with_focused_pine_studio(|pine| pine.can_create_script())
                .unwrap_or(false),
        );
        for command in native_bridge::take_commands() {
            match command {
                NativeCommand::NewScript => {
                    self.with_focused_pine_studio(|pine| pine.new_script());
                    ctx.request_repaint();
                }
                NativeCommand::EditCut
                | NativeCommand::EditCopy
                | NativeCommand::EditPaste
                | NativeCommand::GoToDefinition
                | NativeCommand::RenameSymbol => {
                    let action = match command {
                        NativeCommand::EditCut => EditAction::Cut,
                        NativeCommand::EditCopy => EditAction::Copy,
                        NativeCommand::EditPaste => EditAction::Paste,
                        NativeCommand::GoToDefinition => EditAction::GoToDefinition,
                        _ => EditAction::Rename,
                    };
                    self.with_focused_pine_studio(|pine| pine.edit_command(action));
                    ctx.request_repaint();
                }
                NativeCommand::NewTab => {
                    let window = self.tabs.windows().focused_window();
                    self.add_tab(window);
                }
                NativeCommand::CloseTab => {
                    // ⌘W closes what is in front: Settings, Alerts or another tool window when
                    // it is the key window, else the tab of the tab window last worked in.
                    let in_front = tool_window_in_front(&tool_windows(), |viewport| {
                        ctx.input_for(viewport, |input| input.viewport().focused == Some(true))
                    });
                    if let Some(viewport) = in_front {
                        ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Close);
                        ctx.request_repaint_of(viewport);
                    } else if let Some(tab) = self.tabs.windows().focused_tab() {
                        self.tabs.request_close(ctx, tab);
                    }
                }
                NativeCommand::MoveTabToNewWindow => self.tabs.windows().detach_active(),
                NativeCommand::MergeAllWindows => self.tabs.windows().merge_all(),
                NativeCommand::SelectNextTab => {
                    self.tabs.windows().cycle(true);
                }
                NativeCommand::SelectPreviousTab => {
                    self.tabs.windows().cycle(false);
                }
                NativeCommand::OpenSettings => self.open_settings(ctx),
                NativeCommand::OpenPineStudio => self.open_pine(ctx),
                NativeCommand::OpenPortfolio => self.open_portfolio(ctx),
                NativeCommand::ImportTradingView => self.import_tradingview(Start::Welcome, ctx),
                NativeCommand::OpenSetupAssistant => self.open_setup_assistant(ctx),
                NativeCommand::Quit => self.request_quit(ctx),
                NativeCommand::SaveCurrentLayout => {
                    let focused = self.tabs.focused_tab();
                    // File ▸ Save (⌘S) belongs to the focused tab: a chart saves its layout,
                    // the Pine Studio saves the script open in its editor.
                    for tab in self.tabs.slots() {
                        let Ok(mut content) = tab.content.lock() else {
                            continue;
                        };
                        match &mut *content {
                            TabContent::Chart(workspace) if workspace.id() == focused => {
                                workspace.save_layout(ctx);
                                break;
                            }
                            TabContent::Pine(pine) if pine.id() == focused => {
                                pine.request_save();
                                ctx.request_repaint();
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        let actions = self
            .actions
            .lock()
            .map(|mut actions| std::mem::take(&mut *actions))
            .unwrap_or_default();
        for action in actions {
            match action {
                AppAction::Quit => self.request_quit(ctx),
                AppAction::Restart => {
                    self.reopen_on_exit = true;
                    self.request_quit(ctx);
                }
                AppAction::QuitDecided { proceed } => {
                    if proceed {
                        // The next script window with edits asks in turn; none left, and it quits.
                        self.request_quit(ctx);
                    } else {
                        self.call_off_quit();
                    }
                }
                AppAction::OpenPortfolio => self.open_portfolio(ctx),
                AppAction::OpenPine => self.open_pine(ctx),
                AppAction::ScriptsImported => self.sync.note_scripts_changed(),
                AppAction::ChooseTradingViewImport => self.import_tradingview(Start::Choose, ctx),
                AppAction::ConnectMetaTrader => self.open_connect(ctx),
                AppAction::OpenSetupAssistant => self.open_setup_assistant(ctx),
                AppAction::OpenPineSource(target) => self.open_pine_source(ctx, &target),
                AppAction::OpenAlpacaSettings => {
                    self.open_settings_page(ctx, SettingsHost::open_alpaca);
                }
                AppAction::OpenSecSettings => {
                    self.open_settings_page(ctx, SettingsHost::open_sec_edgar);
                }
                AppAction::OpenOandaSettings => {
                    self.open_settings_page(ctx, SettingsHost::open_oanda);
                }
                AppAction::OpenTiingoSettings => {
                    self.open_settings_page(ctx, SettingsHost::open_tiingo);
                }
                AppAction::OpenBrokerSettings => {
                    self.open_settings_page(ctx, SettingsHost::open_brokers);
                }
                AppAction::OpenAiSettings => {
                    self.open_settings_page(ctx, SettingsHost::open_ai);
                }
                AppAction::ApplyGraphics(prefs) => {
                    self.graphics_prefs = prefs;
                    ctx.request_repaint();
                }
                AppAction::OpenSettings => self.open_settings(ctx),
                AppAction::OpenSnapshotSettings => {
                    self.open_settings_page(ctx, SettingsHost::open_snapshots);
                }
                AppAction::OpenEditorThemeSettings => {
                    self.open_settings_page(ctx, SettingsHost::open_editor_themes);
                }
                AppAction::OpenAlerts => self.alerts.open_window(ctx),
                AppAction::OpenFinancials(instrument, place) => {
                    self.financials.open(ctx, instrument, place);
                }
                AppAction::SavePriceAlert { alert, baseline } => {
                    if let Ok(store) = self.store.lock() {
                        self.alerts
                            .registration()
                            .commit(&store, alert, baseline, now_ms());
                    }
                }
                AppAction::SetAlertState { id, state } => {
                    if let Ok(store) = self.store.lock() {
                        let _ = store.enqueue_alert_command(&AlertRuntimeCommand::new(
                            AlertRuntimeCommandPayload::SetState {
                                id,
                                state,
                                baseline: None,
                            },
                            now_ms(),
                        ));
                    }
                }
                AppAction::MoveAlert { alert, baseline } => {
                    if let Ok(store) = self.store.lock() {
                        let _ = store.enqueue_alert_command(&AlertRuntimeCommand::new(
                            AlertRuntimeCommandPayload::Save { alert, baseline },
                            now_ms(),
                        ));
                    }
                }
                AppAction::DeleteAlert(id) => {
                    if let Ok(store) = self.store.lock() {
                        let _ = store.enqueue_alert_command(&AlertRuntimeCommand::new(
                            AlertRuntimeCommandPayload::Delete(id),
                            now_ms(),
                        ));
                    }
                }
                AppAction::OpenWebhookSettings => {
                    if let Ok(mut host) = self.settings_host.lock() {
                        host.open_webhooks();
                    }
                }
                AppAction::OpenWatchlistInNewTab(item) => self.add_watchlist_tab(item, ctx),
                AppAction::AddPineScript {
                    script_id,
                    name,
                    source,
                } => {
                    let mut waiting = None;
                    for tab in self.tabs.slots() {
                        if let Ok(mut content) = tab.content.lock()
                            && let TabContent::Chart(workspace) = &mut *content
                        {
                            let script = NewScript::new(script_id.clone(), &name, &source);
                            let outcome = workspace.add_script_on_focused(script);
                            waiting =
                                matches!(outcome, AddOutcome::AwaitingInputs(_)).then(|| tab.id());
                            break;
                        }
                    }
                    // A script that asks for clicks has to be seen to be answered.
                    if let Some(tab) = waiting {
                        self.tabs.show(ctx, tab);
                    }
                }
                AppAction::OpenPineAlertChart {
                    symbol_key,
                    timeframe,
                } => self.open_alert_chart(&symbol_key, &timeframe, ctx),
                AppAction::SavePineAlert(subscription) => {
                    let result = degenview_market_core::lock::lock(&self.store)
                        .insert_pine_alert(&subscription);
                    if let Err(error) = result {
                        self.alerts.show_save_error(ctx, error);
                    } else {
                        self.alerts.registration().enable_monitoring(
                            &degenview_market_core::lock::lock(&self.store),
                            now_ms(),
                        );
                    }
                }
            }
        }
        for request in self.tabs.windows().take_requests() {
            match request {
                TabRequest::New(window) => {
                    self.add_tab(Some(window));
                }
                TabRequest::Close(tab) => self.tabs.request_close(ctx, tab),
                TabRequest::OpenSettings => self.open_settings(ctx),
                // Custom build: on the Mac the last window's close button only puts the app away,
                // tabs and alerts as they are. A click on its Dock icon brings it back.
                TabRequest::CloseWindow(_)
                    if cfg!(target_os = "macos")
                        && self.tabs.windows().snapshot().len() == 1 =>
                {
                    native_bridge::hide_app();
                }
                TabRequest::CloseWindow(window) => match self.tabs.windows().close_window(window) {
                    WindowClose::Quit => self.request_quit(ctx),
                    WindowClose::CloseTabs => {
                        for tab in self.tabs.windows().tabs_of(window) {
                            self.tabs.request_close(ctx, tab);
                        }
                    }
                },
            }
        }
        self.tabs.drop_closed(ctx);
    }

    pub(super) fn request_quit(&mut self, ctx: &egui::Context) {
        let asking =
            self.tabs
                .slots()
                .iter()
                .find_map(|tab| match &mut *tab.content.lock().ok()? {
                    TabContent::Pine(pine) => pine.begin_exit(ExitReason::Quit).then(|| pine.id()),
                    _ => None,
                });
        match asking {
            Some(id) => self.tabs.show(ctx, id),
            None => ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close),
        }
    }

    /// Cancel or a failed save: the quit stays off and no window keeps asking.
    fn call_off_quit(&mut self) {
        // A restart was waiting on this quit; the app keeps running, so it must not start again
        // when it exits some other time.
        self.updates.disarm_relaunch();
        self.reopen_on_exit = false;
        for tab in self.tabs.slots() {
            if let Ok(mut content) = tab.content.lock()
                && let TabContent::Pine(pine) = &mut *content
            {
                pine.cancel_exit();
            }
        }
    }
}

#[cfg(test)]
mod close_tests {
    use super::*;

    /// ⌘W with Settings in front closes Settings, not the chart tab behind it; with no tool
    /// window in front it is the tab's.
    #[test]
    fn command_w_closes_the_tool_window_in_front_before_any_tab() {
        let windows = tool_windows();
        let settings = super::super::window::settings_viewport_id();
        assert_eq!(
            tool_window_in_front(&windows, |viewport| viewport == settings),
            Some(settings)
        );
        assert_eq!(tool_window_in_front(&windows, |_| false), None);
        // A tab window having the keyboard is not a tool window.
        let tab = crate::host::tab::window::TabWindowHost::viewport_id(Default::default());
        assert_eq!(tool_window_in_front(&windows, |viewport| viewport == tab), None);
    }
}
