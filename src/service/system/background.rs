//! Custom build (Mac): what runs beside the app. Quit turns all of it off, the next start turns it
//! back on. Closing the window only hides the app, so none of this is touched then.

use std::process::{Command, Stdio};

/// The launch agents this Mac may have been given: alerts while the app is closed, and the program
/// that hands MetaTrader's prices to the app.
const AGENTS: [&str; 2] = ["com.degenview.alertagent.custom", "com.degenview.mt5relay"];

/// Only the installed app looks after them: a test or a copy run from a build folder does not.
fn is_installed_app() -> bool {
    std::env::current_exe().is_ok_and(|path| path.starts_with("/Applications"))
}

fn launchctl(args: &[&str]) {
    let _ = Command::new("/bin/launchctl")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Each agent that is set up here, with its domain, its service name and its file.
fn agents() -> Vec<(String, String, std::path::PathBuf)> {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        return Vec::new();
    };
    // SAFETY: no arguments, and it cannot fail.
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    AGENTS
        .iter()
        .filter_map(|label| {
            let file = home.join(format!("Library/LaunchAgents/{label}.plist"));
            file.is_file()
                .then(|| (domain.clone(), format!("{domain}/{label}"), file))
        })
        .collect()
}

/// Starts again what the last Quit turned off. Harmless for what already runs.
pub fn start() {
    if !is_installed_app() {
        return;
    }
    for (domain, service, file) in agents() {
        launchctl(&["enable", &service]);
        launchctl(&["bootstrap", &domain, &file.to_string_lossy()]);
    }
}

/// Turns everything off. Disabled as well, so a restart of the Mac does not bring it back while
/// the app is meant to be off. The login item registers again at the next start that has alerts.
pub fn stop() {
    if !is_installed_app() {
        return;
    }
    crate::service::alert::background_service::BackgroundAlertService::unregister();
    for (_, service, _) in agents() {
        launchctl(&["disable", &service]);
        launchctl(&["bootout", &service]);
    }
}
