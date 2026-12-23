//! Custom build: where MetaTrader 5 keeps the files of its programs (`MQL5\Files`), which is where
//! the bridge (`DegenViewFileBridge.mq5`) writes prices and the economic calendar.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The `MQL5/Files` folder of every MetaTrader 5 of this computer. On macOS there is one, in the
/// Wine of the official app. On Windows each installed terminal has its own data folder.
pub fn files_dirs() -> Vec<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(windows) {
        let mut dirs = Vec::new();
        if let Some(roaming) = env("APPDATA") {
            dirs.extend(terminals(&Path::new(&roaming).join("MetaQuotes/Terminal")));
        }
        // Terminals started with /portable keep their data beside the program.
        if let Some(programs) = env("ProgramFiles") {
            dirs.extend(terminals(Path::new(&programs)));
        }
        return dirs;
    }
    env("HOME")
        .map(|home| {
            PathBuf::from(home).join(
                "Library/Application Support/net.metaquotes.wine.metatrader5/drive_c/\
                 Program Files/MetaTrader 5/MQL5/Files",
            )
        })
        .into_iter()
        .collect()
}

/// The `MQL5/Files` of each folder of `root` that has one.
fn terminals(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path().join("MQL5").join("Files"))
        .filter(|files| files.is_dir())
        .collect()
}

/// The one of `dirs` where `name` was written last: with several terminals, the one in use.
pub fn latest(dirs: Vec<PathBuf>, name: &str) -> Option<PathBuf> {
    let written = |dir: &PathBuf| -> Option<SystemTime> {
        std::fs::metadata(dir.join(name)).ok()?.modified().ok()
    };
    dirs.into_iter().max_by_key(written)
}

/// The program folder a terminal's data folder belongs to: `origin.txt` beside `MQL5`, UTF-16.
#[cfg(any(windows, test))]
fn program_of(data: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(data.join("origin.txt")).ok()?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = String::from_utf16(&units).ok()?;
    let folder = text.trim_start_matches('\u{feff}').trim();
    (!folder.is_empty()).then(|| PathBuf::from(folder))
}

/// The bridge's program, which marks the terminal this app takes its prices from.
#[cfg(any(windows, test))]
const BRIDGE: &str = "Experts/DegenViewFileBridge.ex5";

/// The program of the terminal to open: the one with the bridge, the most recently used of several.
/// True when it keeps its data beside the program, which it does only when started `/portable`.
#[cfg(any(windows, test))]
fn terminal_to_open(dirs: Vec<PathBuf>) -> Option<(PathBuf, bool)> {
    let with_bridge = dirs
        .into_iter()
        .filter(|files| {
            files
                .parent()
                .is_some_and(|mql| mql.join(BRIDGE).is_file())
        })
        .collect();
    let files = latest(with_bridge, "degenview_calendar.json")?;
    let data = files.parent()?.parent()?;
    let installed = program_of(data).map(|folder| (folder.join("terminal64.exe"), false));
    let beside = (data.join("terminal64.exe"), true);
    installed
        .into_iter()
        .chain([beside])
        .find(|(program, _)| program.is_file())
}

/// Whether `program` is among `running`, one path a line; `?` is a terminal whose path Windows
/// would not tell, which may be it.
#[cfg(any(windows, test))]
fn is_running(program: &Path, running: &str) -> bool {
    let wanted = program.to_string_lossy().replace('/', "\\").to_lowercase();
    running
        .lines()
        .map(|line| line.trim().to_lowercase())
        .any(|path| path == "?" || path == wanted)
}

/// Opens MetaTrader 5 with the app, minimised and without taking the keyboard: it stays in the
/// taskbar, from where it can be opened. Nothing happens when it already runs (starting it again
/// would bring its window to the front) or when the bridge is not installed.
#[cfg(windows)]
pub fn open_quietly() {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let _ = std::thread::Builder::new()
        .name("open-metatrader".to_owned())
        .spawn(|| {
            let Some((program, portable)) = terminal_to_open(files_dirs()) else {
                return;
            };
            // The paths, not only the name: a terminal of another broker may be open.
            let running = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
                     Get-Process terminal64 -ErrorAction SilentlyContinue | \
                     ForEach-Object { if ($_.Path) { $_.Path } else { '?' } }; exit 0",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output();
            let Ok(found) = running else {
                return;
            };
            if found.status.success()
                && !is_running(&program, &String::from_utf8_lossy(&found.stdout))
            {
                minimised(&program, portable);
            }
        });
}

/// `ShellExecuteW` with `SW_SHOWMINNOACTIVE`: what a shortcut set to "Minimized" does.
#[cfg(windows)]
fn minimised(program: &Path, portable: bool) {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            window: *mut (),
            verb: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    const SW_SHOWMINNOACTIVE: i32 = 7;

    let wide = |text: &std::ffi::OsStr| text.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let file = wide(program.as_os_str());
    let folder = wide(program.parent().unwrap_or(program).as_os_str());
    let parameters = wide(std::ffi::OsStr::new(if portable { "/portable" } else { "" }));
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            file.as_ptr(),
            parameters.as_ptr(),
            folder.as_ptr(),
            SW_SHOWMINNOACTIVE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_terminals_and_the_one_in_use() {
        let root = std::env::temp_dir().join(format!("dv-mt5-{}", std::process::id()));
        for name in ["A1", "B2"] {
            std::fs::create_dir_all(root.join(name).join("MQL5/Files")).unwrap();
        }
        std::fs::create_dir_all(root.join("Common/Files")).unwrap();
        let dirs = terminals(&root);
        assert_eq!(dirs.len(), 2);
        let used = root.join("B2/MQL5/Files");
        std::fs::write(used.join("x.json"), "{}").unwrap();
        assert_eq!(latest(dirs, "x.json"), Some(used));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opens_the_terminal_that_has_the_bridge() {
        let root = std::env::temp_dir().join(format!("dv-mt5-open-{}", std::process::id()));
        let program = root.join("Broker MT5");
        std::fs::create_dir_all(&program).unwrap();
        std::fs::write(program.join("terminal64.exe"), "").unwrap();
        for name in ["A1", "B2"] {
            let data = root.join("Terminal").join(name);
            std::fs::create_dir_all(data.join("MQL5/Files")).unwrap();
            std::fs::create_dir_all(data.join("MQL5/Experts")).unwrap();
            let mut origin = vec![0xff, 0xfe];
            let text = program.to_str().unwrap();
            origin.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            std::fs::write(data.join("origin.txt"), origin).unwrap();
        }
        let dirs = || terminals(&root.join("Terminal"));
        assert_eq!(terminal_to_open(dirs()), None);
        std::fs::write(root.join("Terminal/B2/MQL5").join(BRIDGE), "").unwrap();
        let exe = program.join("terminal64.exe");
        assert_eq!(terminal_to_open(dirs()), Some((exe.clone(), false)));
        std::fs::remove_file(&exe).unwrap();
        let beside = root.join("Terminal/B2/terminal64.exe");
        std::fs::write(&beside, "").unwrap();
        assert_eq!(terminal_to_open(dirs()), Some((beside, true)));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn another_brokers_terminal_is_not_this_one() {
        let ours = Path::new("C:\\Program Files\\Broker MT5\\terminal64.exe");
        assert!(!is_running(ours, ""));
        assert!(!is_running(ours, "C:\\Program Files\\Other\\terminal64.exe\r\n"));
        assert!(is_running(ours, "c:\\program files\\broker mt5\\Terminal64.exe\r\n"));
        assert!(is_running(ours, "?\r\n"));
    }
}
