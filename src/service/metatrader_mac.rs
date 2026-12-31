//! Custom build: MetaTrader 5 on the Mac. The official app is a Wine with the Windows terminal in it:
//! this finds the terminals in there, starts them, hides their window and closes them.
//!
//! In Wine a terminal always keeps its data beside its program.

use std::path::{Path, PathBuf};
use degenview_market_core::lock::lock;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const APP: &str = "/Applications/MetaTrader 5.app";
const PREFIX: &str = "Library/Application Support/net.metaquotes.wine.metatrader5";
const TERMINAL: &str = "terminal64.exe";

/// The official app's own Wine.
fn wine_folder() -> PathBuf {
    // A test may run another copy of the app.
    #[cfg(test)]
    if let Some(app) = std::env::var_os("OMBRA_TEST_MT5") {
        return PathBuf::from(app).join("Contents/SharedSupport/wine");
    }
    Path::new(APP).join("Contents/SharedSupport/wine")
}

/// Whether the official app is there, and new enough. The one before Wine 10 calls its program
/// `wine64`: today's terminals take that Wine for a debugger and refuse to start in it.
pub fn is_installed() -> bool {
    is_current(&wine_folder())
}

fn is_current(wine: &Path) -> bool {
    wine.join("bin/wine").is_file()
}

/// Whether some version of the official app is there.
pub fn is_present() -> bool {
    Path::new(APP).exists()
}

/// Ends at once everything that runs in the official app's Wine, whichever its version.
pub fn end_all() {
    let mut command = in_prefix(&wine_folder().join("bin/wineserver"));
    let _ = command.arg("-k").status();
}

/// The folder the official app keeps its Windows disk in.
fn prefix() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
    Some(PathBuf::from(home).join(PREFIX))
}

/// `C:\Program Files`.
pub fn programs() -> PathBuf {
    prefix()
        .unwrap_or_default()
        .join("drive_c/Program Files")
}

/// The terminal that comes with the official app.
pub fn usual_terminal() -> PathBuf {
    programs().join("MetaTrader 5").join(TERMINAL)
}

/// Whether this Mac opens MetaTrader and takes its prices with programs of its own, from before the
/// app did it: then the app does neither.
pub fn has_own_programs() -> bool {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return false;
    };
    [
        "Library/Application Support/DegenView-custom-build/start-mt5.sh",
        "Library/LaunchAgents/com.degenview.mt5relay.plist",
    ]
    .iter()
    .any(|file| home.join(file).is_file())
}

/// Ends the official app itself, which only starts the terminal.
pub fn end_app() {
    let _ = Command::new("/usr/bin/pkill")
        .args(["-f", "^/Applications/MetaTrader 5.app/Contents/MacOS/MetaTrader 5"])
        .status();
}

/// Whether Wine has made its disk and written nothing in its registry for `moment`.
pub fn is_quiet_for(moment: Duration) -> bool {
    let Some(prefix) = prefix() else {
        return false;
    };
    ["system.reg", "user.reg"].iter().all(|file| {
        std::fs::metadata(prefix.join(file))
            .and_then(|file| file.modified())
            .is_ok_and(|at| at.elapsed().unwrap_or_default() >= moment)
    })
}

/// A program run in the official app's Wine, on its disk.
pub fn wine() -> Command {
    in_prefix(&wine_folder().join("bin/wine"))
}

fn in_prefix(program: &Path) -> Command {
    let mut command = Command::new(program);
    if let Some(prefix) = prefix() {
        command.env("WINEPREFIX", prefix);
    }
    command
        .env("WINEDEBUG", "-all")
        // As the official app does: nothing asks to install Mono.
        .env("WINEDLLOVERRIDES", "mscoree=")
        // The fonts and the encryption it comes with.
        .env(
            "DYLD_FALLBACK_LIBRARY_PATH",
            format!(
                "{}:/usr/local/lib:/usr/lib",
                wine_folder().join("lib/external").display()
            ),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// The terminals that run, one path a line, as `key` of the setup writes them. `?` is one whose path
/// is not told. None when the Mac does not say what runs.
pub fn running() -> Option<String> {
    let said = Command::new("/bin/ps")
        .args(["-axwwo", "command="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|said| said.status.success());
    let Some(said) = said else {
        return has_window().then(|| "?\n".to_owned());
    };
    Some({
        let found = running_in(&String::from_utf8_lossy(&said.stdout), &programs());
        // Not every Wine names its programs there: its window tells that one is open.
        if found.is_empty() && has_window() {
            "?\n".to_owned()
        } else {
            found
        }
    })
}

fn running_in(processes: &str, programs: &Path) -> String {
    const ROOT: &str = "c:\\program files\\";
    let programs = programs.to_string_lossy().replace('/', "\\");
    processes
        .lines()
        .filter_map(|line| {
            let line = line.to_lowercase();
            let end = line.find(TERMINAL)? + TERMINAL.len();
            let path = line[..end].rfind(ROOT).map(|at| &line[at + ROOT.len()..end]);
            Some(match path {
                Some(path) => format!("{programs}\\{path}\n"),
                None => "?\n".to_owned(),
            })
        })
        .collect()
}

/// What of `parameters`, written for Windows, goes to a terminal here. The start file is in the
/// terminal's own `config` folder, and is named from there: no path of the Mac's, no spaces.
fn arguments(parameters: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    if parameters.contains("/portable") {
        arguments.push("/portable".to_owned());
    }
    if let Some((_, file)) = parameters.split_once("/config:") {
        let file = file.trim().trim_matches('"');
        let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
        arguments.push(format!("/config:config\\{name}"));
    }
    arguments
}

/// Starts the terminal of `program`.
pub fn open(program: &Path, parameters: &str) {
    use std::os::unix::process::CommandExt;

    crate::service::metatrader_setup::note_opened(program);
    let Some(folder) = program.parent() else {
        return;
    };
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let started = wine()
        .arg(format!("C:\\Program Files\\{name}\\{TERMINAL}"))
        .args(arguments(parameters))
        .current_dir(folder)
        .process_group(0)
        .spawn();
    match started {
        Ok(child) => reap(child),
        Err(error) => crate::crash_report::note(&format!("MetaTrader not started: {error}")),
    }
}

/// Whether the terminal may be opened once more by itself: three times in ten minutes at most, so
/// that one that cannot start does not show its error again and again.
pub fn may_open_again() -> bool {
    static OPENED: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
    may_open(&mut lock(&OPENED), Instant::now())
}

fn may_open(opened: &mut Vec<Instant>, now: Instant) -> bool {
    opened.retain(|at| now.duration_since(*at) < Duration::from_secs(600));
    let may = opened.len() < 3;
    if may {
        opened.push(now);
    }
    may
}

/// Waits for `child` on a thread of its own, so that nothing is left of it when it ends.
fn reap(mut child: Child) {
    let _ = std::thread::Builder::new()
        .name("metatrader-process".to_owned())
        .spawn(move || child.wait());
}

/// Asks every terminal to close, as its own button does; with `by_force` it does not get to answer.
pub fn close(by_force: bool) {
    let mut command = wine();
    command.args(["taskkill", "/im", TERMINAL]);
    if by_force {
        command.arg("/f");
    }
    if let Ok(child) = command.spawn() {
        reap(child);
    }
}

/// Hides the terminal's window as soon as it shows, as Cmd+H does. Its Dock icon stays, and a click
/// there shows it: once it has stayed hidden for a while this lets go.
pub fn hide_soon() {
    let _ = std::thread::Builder::new()
        .name("hide-metatrader".to_owned())
        .spawn(|| {
            let start = Instant::now();
            let mut hidden_since: Option<Instant> = None;
            while start.elapsed() < Duration::from_secs(60) {
                match hide() {
                    Some(true) => {
                        let since = *hidden_since.get_or_insert_with(Instant::now);
                        if since.elapsed() > Duration::from_secs(12) {
                            break;
                        }
                    }
                    Some(false) => hidden_since = None,
                    None => {}
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
}

/// The program with a Dock icon that runs in the official app's Wine.
fn shown() -> Option<objc2::rc::Retained<objc2_app_kit::NSRunningApplication>> {
    use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};

    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .find(|app| {
            app.activationPolicy() == NSApplicationActivationPolicy::Regular
                && app
                    .executableURL()
                    .and_then(|url| url.path())
                    .is_some_and(|path| path.to_string().contains("/MetaTrader 5.app/"))
        })
}

fn has_window() -> bool {
    objc2::rc::autoreleasepool(|_| shown().is_some())
}

/// Whether the terminal was hidden already; it is asked to hide when not. None when it is not open.
fn hide() -> Option<bool> {
    objc2::rc::autoreleasepool(|_| {
        let app = shown()?;
        let was_hidden = app.isHidden();
        if !was_hidden {
            app.hide();
        }
        Some(was_hidden)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_terminals_that_run() {
        let processes = "/sbin/launchd\n\
            C:\\Program Files\\MetaTrader 5\\terminal64.exe /portable /config:config\\a.ini\n\
            /Applications/x/wine C:\\Program Files\\OANDA TMS MT5 Terminal\\terminal64.exe\n\
            terminal64.exe\n\
            C:\\windows\\system32\\services.exe\n";
        let found = running_in(processes, Path::new("/Users/a/drive_c/Program Files"));
        assert_eq!(
            found.lines().collect::<Vec<_>>(),
            [
                "\\Users\\a\\drive_c\\Program Files\\metatrader 5\\terminal64.exe",
                "\\Users\\a\\drive_c\\Program Files\\oanda tms mt5 terminal\\terminal64.exe",
                "?",
            ]
        );
    }

    #[test]
    fn an_app_too_old_for_todays_terminals_is_not_taken() {
        let root = std::env::temp_dir().join(format!("ombra-wine-{}", std::process::id()));
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin/wine64"), "").unwrap();
        assert!(!is_current(&root));
        std::fs::write(root.join("bin/wine"), "").unwrap();
        assert!(is_current(&root));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_terminal_that_keeps_ending_is_left_alone_for_a_while() {
        let now = Instant::now();
        let mut opened = Vec::new();
        assert!((0..3).all(|_| may_open(&mut opened, now)));
        assert!(!may_open(&mut opened, now));
        assert!(may_open(&mut opened, now + Duration::from_secs(601)));
    }

    #[test]
    fn the_start_file_is_named_from_the_terminals_folder() {
        let file = "\\Users\\a b\\Library\\Application Support\\x\\config\\ombra-login.ini";
        assert_eq!(
            arguments(&format!("/portable /config:\"{file}\"")),
            ["/portable", "/config:config\\ombra-login.ini"]
        );
        assert!(arguments("").is_empty());
    }
}
