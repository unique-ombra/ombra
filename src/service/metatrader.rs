//! Custom build: where MetaTrader 5 keeps the files of its programs (`MQL5\Files`), which is where
//! the bridge (`DegenViewFileBridge.mq5`) writes prices and the economic calendar.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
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
    let Some(home) = env("HOME") else {
        return Vec::new();
    };
    let programs = PathBuf::from(home).join(
        "Library/Application Support/net.metaquotes.wine.metatrader5/drive_c/Program Files",
    );
    let found = terminals(&programs);
    if found.is_empty() {
        vec![programs.join("MetaTrader 5/MQL5/Files")]
    } else {
        found
    }
}

/// The `MQL5/Files` of each folder of `root` that has one.
fn terminals(root: &Path) -> Vec<PathBuf> {
    data_folders(root)
        .into_iter()
        .map(|data| data.join("MQL5").join("Files"))
        .filter(|files| files.is_dir())
        .collect()
}

/// The folders of `root` that hold a terminal's data: those with an `MQL5` folder.
fn data_folders(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|data| data.join("MQL5").is_dir())
        .collect()
}

/// The one of `dirs` where `name` was written last: with several terminals, the one in use.
pub fn latest(dirs: Vec<PathBuf>, name: &str) -> Option<PathBuf> {
    let written = |dir: &PathBuf| -> Option<SystemTime> {
        std::fs::metadata(dir.join(name)).ok()?.modified().ok()
    };
    dirs.into_iter().max_by_key(written)
}

/// Why no prices come from MetaTrader 5, when the person has to do something about it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Trouble {
    /// There is no terminal, or it was never opened.
    Missing = 1,
    /// It runs without the bridge, which can only be put in when it starts: once it is closed, this
    /// app opens it again with it.
    WithoutBridge = 2,
    /// It was opened with the bridge and still nothing comes.
    Silent = 3,
}

static TROUBLE: AtomicU8 = AtomicU8::new(0);

/// What stands in the way of the prices now.
pub fn trouble() -> Option<Trouble> {
    [Trouble::Missing, Trouble::WithoutBridge, Trouble::Silent]
        .into_iter()
        .find(|trouble| *trouble as u8 == TROUBLE.load(Ordering::Relaxed))
}

/// The person asked for something only an open terminal can give.
static WANTED: AtomicBool = AtomicBool::new(false);

/// Has the terminal opened, even one that was closed on purpose, unless the bridge answers. One that
/// is open without answering is opened again once it is closed. On the Mac the program that starts
/// MetaTrader keeps it open by itself.
pub fn open_again() {
    WANTED.store(true, Ordering::Relaxed);
}

/// Whether something else than this app opens MetaTrader 5 and takes its prices here.
pub fn has_own_programs() -> bool {
    #[cfg(target_os = "macos")]
    return crate::service::metatrader_mac::has_own_programs();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Puts the bridge in every MetaTrader 5 of this computer, opens the one in use with it, minimised
/// and without taking the keyboard, and goes on looking whether it answers ([`trouble`]). On the Mac
/// it is kept open as long as this app is.
#[cfg(any(windows, target_os = "macos"))]
pub fn look_after() {
    let _ = std::thread::Builder::new()
        .name("open-metatrader".to_owned())
        .spawn(|| {
            let mut keeper = start::Keeper::default();
            #[cfg(target_os = "macos")]
            let mut kept: Option<std::time::Instant> = None;
            #[cfg(target_os = "macos")]
            let mut renewed: Option<std::time::Instant> = None;
            loop {
                // While the account is being set up, the terminal is the setup's.
                if crate::service::metatrader_setup::is_holding() {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    continue;
                }
                #[cfg(target_os = "macos")]
                {
                    // Put off before there was any account: there is nothing to open.
                    if crate::service::metatrader_setup::is_untouched() {
                        std::thread::sleep(std::time::Duration::from_secs(5));
                        continue;
                    }
                    // One opened here that stays silent is closed, and opened again below.
                    let is_stuck = matches!(
                        trouble(),
                        Some(Trouble::WithoutBridge | Trouble::Silent)
                    );
                    if is_stuck
                        && renewed.is_none_or(|at| at.elapsed().as_secs() >= 600)
                        && desktop::is_ours()
                    {
                        renewed = Some(std::time::Instant::now());
                        crate::service::metatrader_mac::close(false);
                    }
                }
                // At most one try every 30 seconds.
                #[cfg(target_os = "macos")]
                if kept.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(30)) {
                    kept = Some(std::time::Instant::now());
                    open_again();
                }
                let Some(wait) = keeper.look(
                    &desktop::terminals(),
                    &desktop::running,
                    &desktop::open_minimised,
                ) else {
                    break;
                };
                // Not a wait of its own length: someone may ask for the terminal meanwhile.
                let since = std::time::Instant::now();
                let was_wanted = WANTED.load(Ordering::Relaxed);
                while since.elapsed() < wait && (was_wanted || !WANTED.load(Ordering::Relaxed)) {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            }
        });
}

/// Closes the terminal this app opened, when the app ends. Only on the Mac: on Windows it stays in
/// the taskbar.
#[cfg(target_os = "macos")]
pub fn close_with_app() {
    use crate::service::{metatrader_mac, metatrader_setup};

    // Taken: asked for twice, once is enough.
    if metatrader_setup::take_opened().is_some() && !metatrader_mac::has_own_programs() {
        metatrader_mac::close(false);
    }
}

/// Starting MetaTrader 5 with the bridge. Compiled for the tests everywhere.
#[cfg(any(windows, target_os = "macos", test))]
mod start {
    use super::{TROUBLE, Trouble, WANTED, data_folders};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant, SystemTime};

    /// The bridge itself, compiled from the `.mq5` beside it.
    pub(super) const BRIDGE: &[u8] =
        include_bytes!("../../assets/metatrader/DegenViewFileBridge.ex5");
    pub(super) const BRIDGE_FILE: &str = "MQL5/Experts/DegenViewFileBridge.ex5";
    /// What the bridge writes: the first every ten seconds, the second every minute (the only one
    /// of the bridge's first version).
    const STATUS: &str = "MQL5/Files/ombra_storico.json";
    const CALENDAR: &str = "MQL5/Files/degenview_calendar.json";
    /// How old the status may be before the bridge counts as gone.
    const ALIVE: Duration = Duration::from_secs(45);
    /// How long a terminal found open may take to show that it has the bridge, and how long one
    /// opened here may take to load, connect and start it.
    const FOUND_OPEN: Duration = Duration::from_secs(60);
    const OPENED: Duration = Duration::from_secs(if cfg!(all(target_os = "macos", not(test))) { 240 } else { 120 });

    #[derive(Clone, Debug, PartialEq)]
    pub(super) struct Terminal {
        pub(super) data: PathBuf,
        pub(super) program: PathBuf,
        /// It keeps its data beside the program, which it does only when started `/portable`.
        pub(super) portable: bool,
    }

    /// The terminals that can be opened: those with a data folder under `installed`, and those
    /// among `programs` that keep their data beside the program. The program folder of an installed
    /// terminal has an `MQL5` folder too, which is not where that terminal looks.
    pub(super) fn found(installed: &Path, programs: &Path) -> Vec<Terminal> {
        let beside = |data: PathBuf| Terminal {
            program: data.join("terminal64.exe"),
            data,
            portable: true,
        };
        let mut terminals: Vec<Terminal> = data_folders(installed)
            .into_iter()
            .map(|data| match program_of(&data) {
                Some(program) if program.is_file() => Terminal {
                    data,
                    program,
                    portable: false,
                },
                _ => beside(data),
            })
            .collect();
        for terminal in data_folders(programs).into_iter().map(beside) {
            let is_known = terminals
                .iter()
                .any(|known| key(&known.program) == key(&terminal.program));
            if !is_known || answered(&terminal.data).is_some() {
                terminals.push(terminal);
            }
        }
        terminals.retain(|terminal| terminal.program.is_file());
        terminals
    }

    /// The program a data folder belongs to: its `origin.txt` names the program's folder.
    fn program_of(data: &Path) -> Option<PathBuf> {
        let text = text_of(&data.join("origin.txt"))?;
        let folder = text.trim();
        (!folder.is_empty()).then(|| Path::new(folder).join("terminal64.exe"))
    }

    /// A text file of MetaTrader's: UTF-16 with a byte order mark, or plain.
    fn text_of(path: &Path) -> Option<String> {
        let bytes = std::fs::read(path).ok()?;
        Some(match bytes.as_slice() {
            [0xff, 0xfe, rest @ ..] => {
                let units: Vec<u16> = rest
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            }
            bytes => String::from_utf8_lossy(bytes).into_owned(),
        })
    }

    fn modified(path: &Path) -> Option<SystemTime> {
        std::fs::metadata(path).ok()?.modified().ok()
    }

    /// When the bridge last wrote in this terminal.
    fn answered(data: &Path) -> Option<SystemTime> {
        modified(&data.join(STATUS)).max(modified(&data.join(CALENDAR)))
    }

    /// The terminal to open: the one whose bridge wrote last or, before any has, the one last
    /// logged in to. None is taken without the bridge in place: there is no use in opening it.
    fn preferred(terminals: &[Terminal]) -> Option<&Terminal> {
        terminals
            .iter()
            .filter(|terminal| terminal.data.join(BRIDGE_FILE).is_file())
            .max_by_key(|terminal| {
                let logged_in = modified(&terminal.data.join("config/accounts.dat"));
                (
                    // Where the account was set up, whatever another one once wrote.
                    crate::service::metatrader_setup::set_up_at(&terminal.data),
                    answered(&terminal.data),
                    logged_in,
                    modified(&terminal.data.join("origin.txt")),
                )
            })
    }

    /// Writes the bridge into a terminal that has none or another version. Under another name
    /// first: a terminal never finds half of it. One it holds open stays for the next time.
    pub(super) fn install(data: &Path) -> std::io::Result<()> {
        let file = data.join(BRIDGE_FILE);
        if std::fs::read(&file).is_ok_and(|held| held == BRIDGE) {
            return Ok(());
        }
        if let Some(experts) = file.parent() {
            std::fs::create_dir_all(experts)?;
        }
        let temporary = file.with_extension("ex5.tmp");
        std::fs::write(&temporary, BRIDGE)
            .and_then(|()| std::fs::rename(&temporary, &file))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&temporary);
            })
    }

    /// A symbol the broker certainly has: that of a chart saved in the terminal. Not every broker
    /// calls it `EURUSD`, and without a chart the bridge does not start.
    fn charted_symbol(data: &Path) -> Option<String> {
        saved_charts(data).find_map(|chart| {
            let symbol = chart
                .lines()
                .find_map(|line| line.trim().strip_prefix("symbol="))?
                .trim();
            (!symbol.is_empty()).then(|| symbol.to_owned())
        })
    }

    /// Whether the terminal is OANDA TMS', by the server it logs in to or by its folder.
    fn is_oanda_tms(terminal: &Terminal) -> bool {
        let program = key(&terminal.program);
        program.contains("oanda tms")
            || text_of(&terminal.data.join("config/common.ini")).is_some_and(|text| {
                text.lines()
                    .filter_map(|line| line.trim().strip_prefix("Server="))
                    .any(crate::service::metatrader_setup::is_oanda_tms)
            })
    }

    /// The symbol of the chart the bridge is started on.
    fn start_symbol(terminal: &Terminal) -> String {
        if is_oanda_tms(terminal) {
            return crate::service::metatrader_setup::OANDA_TMS_SYMBOL.to_owned();
        }
        charted_symbol(&terminal.data).unwrap_or_else(|| "EURUSD".to_owned())
    }

    /// Whether the terminal opens a chart with the bridge by itself: someone dragged it there once.
    /// Started from the file below as well, two of them would send the same prices. Read from the
    /// saved charts of the profile in use, which the terminal writes when it closes.
    fn is_on_a_saved_chart(data: &Path) -> bool {
        saved_charts(data).any(|chart| {
            let chart = chart.to_lowercase();
            // Not the chart of its helper, which sends nothing.
            chart.contains("degenviewfilebridge.ex5") && !chart.contains("inphelper=true")
        })
    }

    /// The text of every chart saved in the profile in use.
    fn saved_charts(data: &Path) -> impl Iterator<Item = String> {
        let profile = text_of(&data.join("config/common.ini")).and_then(|text| {
            text.lines()
                .find_map(|line| line.trim().strip_prefix("ProfileLast="))
                .map(str::to_owned)
        });
        let entries = |folder: &Path| {
            std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
        };
        let texts: Vec<String> = ["MQL5/Profiles/Charts", "Profiles/Charts"]
            .iter()
            .flat_map(|charts| entries(&data.join(charts)))
            .filter(|folder| {
                profile.as_deref().is_none_or(|profile| {
                    folder
                        .file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case(profile))
                })
            })
            .flat_map(|folder| entries(&folder))
            .filter(|chart| {
                chart
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("chr"))
            })
            .filter_map(|chart| text_of(&chart))
            .collect();
        texts.into_iter()
    }

    /// The command line that opens a terminal with room for years of bars and, unless it does so by
    /// itself, the bridge on a chart of its own.
    fn parameters(terminal: &Terminal) -> String {
        let bridge = if is_on_a_saved_chart(&terminal.data) {
            ""
        } else {
            &format!(
                "[StartUp]\nExpert=DegenViewFileBridge\nSymbol={}\nPeriod=M1\n\n",
                start_symbol(terminal)
            )
        };
        let account = crate::service::metatrader_setup::account_lines(&terminal.data).unwrap_or_default();
        let folder = terminal.data.join("config");
        let file = folder.join("ombra-start.ini");
        let written = std::fs::create_dir_all(&folder).and_then(|()| {
            std::fs::write(&file, format!("{account}{bridge}[Charts]\nMaxBars=1000000\n"))
        });
        let portable = terminal.portable.then(|| "/portable".to_owned());
        let config = written
            .is_ok()
            .then(|| config_parameter(&file.to_string_lossy()));
        portable
            .into_iter()
            .chain(config)
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn config_parameter(file: &str) -> String {
        let file = file.replace('/', "\\");
        if file.contains(' ') {
            format!("/config:\"{file}\"")
        } else {
            format!("/config:{file}")
        }
    }

    fn key(program: &Path) -> String {
        program.to_string_lossy().replace('/', "\\").to_lowercase()
    }

    /// Whether `program` is among `running`, one path a line; `?` is a terminal whose path Windows
    /// would not tell, which may be it.
    pub(super) fn is_running(program: &Path, running: &str) -> bool {
        let wanted = key(program);
        running
            .lines()
            .map(|line| line.trim().to_lowercase())
            .any(|path| path == "?" || path == wanted)
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(super) enum Seen {
        Missing,
        Closed,
        /// Open, and the bridge says nothing.
        Quiet,
        Answering,
    }

    #[derive(Debug, PartialEq)]
    pub(super) struct Next {
        pub(super) open: bool,
        pub(super) trouble: Option<Trouble>,
        pub(super) wait: Duration,
    }

    /// Opens the terminal, once at the start and once more after it was closed because the bridge
    /// was not in it. One that answered and is then closed was closed on purpose, and stays so.
    #[derive(Default)]
    pub(super) struct Keeper {
        opened: u8,
        opened_at: Option<SystemTime>,
        /// Since when the bridge is waited for.
        since: Option<Instant>,
        /// The terminal was seen open without the bridge, since it was last opened here.
        was_quiet: bool,
        /// The bridge has answered once.
        settled: bool,
        said_unwritten: bool,
        /// The person asked for the terminal, which has not answered since.
        pub(super) wanted: bool,
        /// How often in a row Windows did not say what runs.
        unknown: u8,
    }

    impl Keeper {
        /// One look, and how long until the next one. None when Windows does not say what runs:
        /// nothing can be decided then.
        pub(super) fn look(
            &mut self,
            terminals: &[Terminal],
            running: &dyn Fn() -> Option<String>,
            open: &dyn Fn(&Terminal, &str),
        ) -> Option<Duration> {
            let answers = |keeper: &Self| {
                preferred(terminals).is_some_and(|terminal| keeper.is_answered(&terminal.data))
            };
            self.wanted |= !cfg!(test) && WANTED.swap(false, Ordering::Relaxed);
            // Asking Windows what runs costs a process: not while all is well. What a terminal closed
            // a moment ago wrote still looks fresh: one that is wanted is asked for.
            if self.settled && !self.wanted && answers(self) {
                // A silence before this one, such as a night asleep, is over.
                self.since = None;
                self.was_quiet = false;
                self.unknown = 0;
                say(None);
                return Some(Duration::from_secs(15));
            }
            for terminal in terminals {
                if let Err(error) = install(&terminal.data)
                    && !self.said_unwritten
                {
                    self.said_unwritten = true;
                    note(&format!("bridge not written: {error}"));
                }
            }
            let terminal = preferred(terminals);
            let seen = match terminal {
                None => Seen::Missing,
                Some(terminal) => match running() {
                    // Closed a moment ago, it has left what it wrote: what runs is asked first.
                    Some(running) if !is_running(&terminal.program, &running) => Seen::Closed,
                    _ if answers(self) => Seen::Answering,
                    Some(_) => Seen::Quiet,
                    // Not known this once: asked again. Given up when Windows never says.
                    None => {
                        self.unknown += 1;
                        if self.unknown < 10 {
                            return Some(Duration::from_secs(30));
                        }
                        say(None);
                        return None;
                    }
                },
            };
            self.unknown = 0;
            let next = self.next(seen, Instant::now());
            if next.open
                && let Some(terminal) = terminal
            {
                self.opened_at = Some(SystemTime::now());
                open(terminal, &parameters(terminal));
            }
            say(next.trouble);
            Some(next.wait)
        }

        /// Whether the bridge writes now. What it wrote before it was opened here is the last run's.
        fn is_answered(&self, data: &Path) -> bool {
            modified(&data.join(STATUS)).is_some_and(|at| {
                self.opened_at.is_none_or(|opened| at > opened)
                    && at.elapsed().unwrap_or_default() < ALIVE
            })
        }

        pub(super) fn next(&mut self, seen: Seen, now: Instant) -> Next {
            let mut next = Next {
                open: false,
                trouble: None,
                wait: Duration::from_secs(10),
            };
            match seen {
                Seen::Missing => next.trouble = Some(Trouble::Missing),
                Seen::Answering => {
                    *self = Self {
                        opened_at: self.opened_at,
                        settled: true,
                        said_unwritten: self.said_unwritten,
                        ..Self::default()
                    };
                }
                Seen::Closed => {
                    if std::mem::take(&mut self.wanted) {
                        // As at the start: what was tried before counts no more.
                        self.opened = 0;
                        self.settled = false;
                    }
                    let is_first = self.opened == 0 && !self.settled;
                    if is_first || (self.was_quiet && self.opened < 2) {
                        self.opened += 1;
                        self.since = Some(now);
                        self.was_quiet = false;
                        next.open = true;
                    } else {
                        self.since = None;
                        next.wait = Duration::from_secs(30);
                    }
                }
                Seen::Quiet => {
                    self.was_quiet = true;
                    let patience = if self.opened == 0 { FOUND_OPEN } else { OPENED };
                    let since = *self.since.get_or_insert(now);
                    if now.duration_since(since) >= patience {
                        next.trouble = Some(if self.opened < 2 {
                            Trouble::WithoutBridge
                        } else {
                            Trouble::Silent
                        });
                    }
                }
            }
            next
        }
    }

    fn say(trouble: Option<Trouble>) {
        let code = trouble.map_or(0, |trouble| trouble as u8);
        if TROUBLE.swap(code, Ordering::Relaxed) != code {
            note(&format!("{trouble:?}"));
        }
    }

    fn note(text: &str) {
        // The log is the installed app's.
        if !cfg!(test) {
            crate::crash_report::note(&format!("MetaTrader: {text}"));
        }
    }
}

/// What the start asks of Windows.
#[cfg(windows)]
mod desktop {
    use super::start::Terminal;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    /// Every terminal of this computer.
    pub(super) fn terminals() -> Vec<Terminal> {
        let env = |name: &str| {
            std::env::var_os(name)
                .map(std::path::PathBuf::from)
                .unwrap_or_default()
        };
        super::start::found(
            &env("APPDATA").join("MetaQuotes/Terminal"),
            &env("ProgramFiles"),
        )
    }

    /// The paths of the terminals that run, one a line. The paths, not only the name: a terminal of
    /// another broker may be open.
    pub(super) fn running() -> Option<String> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let found = Command::new("powershell")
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
            .output()
            .ok()?;
        found
            .status
            .success()
            .then(|| String::from_utf8_lossy(&found.stdout).into_owned())
    }

    /// `ShellExecuteW` with `SW_SHOWMINNOACTIVE`: what a shortcut set to "Minimized" does. It stays
    /// in the taskbar, from where it can be opened.
    pub(super) fn open_minimised(terminal: &Terminal, parameters: &str) {
        crate::service::metatrader_setup::note_opened(&terminal.program);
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

        let wide = |text: &OsStr| text.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let program = &terminal.program;
        let file = wide(program.as_os_str());
        let folder = wide(program.parent().unwrap_or(program).as_os_str());
        let parameters = wide(OsStr::new(parameters));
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
}

/// What the start asks of the Mac.
#[cfg(target_os = "macos")]
mod desktop {
    use super::start::{self, Terminal};
    use crate::service::metatrader_mac as mac;
    use std::path::Path;

    pub(super) use mac::running;

    /// Whether every terminal that runs was opened here: they close together.
    pub(super) fn is_ours() -> bool {
        let running = running().unwrap_or_default();
        !running.is_empty()
            && running.lines().all(|path| {
                crate::service::metatrader_setup::has_opened(Path::new(path))
            })
    }

    /// None before the official app is there: nothing could open them.
    pub(super) fn terminals() -> Vec<Terminal> {
        if mac::is_installed() {
            // In Wine all of them keep their data beside the program.
            start::found(Path::new(""), &mac::programs())
        } else {
            Vec::new()
        }
    }

    pub(super) fn open_minimised(terminal: &Terminal, parameters: &str) {
        if mac::may_open_again() {
            mac::open(&terminal.program, parameters);
            mac::hide_soon();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::start::{
        BRIDGE, BRIDGE_FILE, Keeper, Next, Seen, Terminal, config_parameter, found, install,
        is_running,
    };
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::time::{Duration, Instant};

    fn utf16(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    }

    /// A folder with one program and the data folders `names`, all of that program.
    fn computer(name: &str, names: &[&str]) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("dv-mt5-{name}-{}", std::process::id()));
        let program = root.join("Programs/Broker MT5/terminal64.exe");
        std::fs::create_dir_all(program.with_file_name("MQL5")).unwrap();
        std::fs::write(&program, "").unwrap();
        for name in names {
            let data = root.join("Terminal").join(name);
            std::fs::create_dir_all(data.join("MQL5/Files")).unwrap();
            let folder = program.parent().unwrap().to_str().unwrap();
            std::fs::write(data.join("origin.txt"), utf16(folder)).unwrap();
        }
        (root, program)
    }

    fn found_in(root: &Path) -> Vec<Terminal> {
        found(&root.join("Terminal"), &root.join("Programs"))
    }

    #[test]
    fn finds_the_terminals_and_the_one_in_use() {
        let (root, program) = computer("find", &["A1", "B2"]);
        std::fs::create_dir_all(root.join("Terminal/Common/Files")).unwrap();
        let dirs = terminals(&root.join("Terminal"));
        assert_eq!(dirs.len(), 2);
        let used = root.join("Terminal/B2/MQL5/Files");
        std::fs::write(used.join("x.json"), "{}").unwrap();
        assert_eq!(latest(dirs, "x.json"), Some(used));

        // The program's own folder is no portable terminal while a data folder names it.
        let known = found_in(&root);
        assert_eq!(known.len(), 2);
        assert!(known.iter().all(|terminal| !terminal.portable));
        std::fs::remove_dir_all(root.join("Terminal")).unwrap();
        let portable = Terminal {
            data: program.parent().unwrap().to_owned(),
            program,
            portable: true,
        };
        assert_eq!(found_in(&root), [portable]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_bridge_is_written_once_and_again_when_it_is_another_version() {
        let (root, _) = computer("install", &["A1"]);
        let data = root.join("Terminal/A1");
        let file = data.join(BRIDGE_FILE);
        install(&data).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), BRIDGE);
        let written = std::fs::metadata(&file).unwrap().modified().unwrap();
        install(&data).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), written);
        std::fs::write(&file, "old").unwrap();
        install(&data).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), BRIDGE);
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The whole of a first run and of the runs after it, with the computer played by files.
    #[test]
    fn opens_the_terminal_with_the_bridge_unless_a_saved_chart_has_it() {
        let (root, program) = computer("open", &["A1", "B2"]);
        let data = root.join("Terminal/B2");
        std::fs::create_dir_all(data.join("config")).unwrap();
        std::fs::write(data.join("config/accounts.dat"), "").unwrap();
        let runs = Cell::new(false);
        let opened = RefCell::new(Vec::new());
        let running = || {
            Some(if runs.get() {
                program.to_string_lossy().replace('/', "\\")
            } else {
                String::new()
            })
        };
        let open = |terminal: &Terminal, parameters: &str| {
            opened
                .borrow_mut()
                .push((terminal.data.clone(), parameters.to_owned()));
        };
        let ini = || std::fs::read_to_string(data.join("config/ombra-start.ini")).unwrap();

        // The one that was logged in to, with a chart for the bridge.
        let mut keeper = Keeper::default();
        keeper.look(&found_in(&root), &running, &open).unwrap();
        let (chosen, parameters) = opened.borrow_mut().pop().expect("opened");
        assert_eq!(chosen, data);
        assert!(parameters.starts_with("/config:"), "{parameters}");
        assert!(parameters.contains("ombra-start.ini"), "{parameters}");
        assert_eq!(
            ini(),
            "[StartUp]\nExpert=DegenViewFileBridge\nSymbol=EURUSD\nPeriod=M1\n\n[Charts]\nMaxBars=1000000\n"
        );
        runs.set(true);
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(data.join("MQL5/Files/ombra_storico.json"), "{}").unwrap();
        keeper.look(&found_in(&root), &running, &open).unwrap();
        assert_eq!(trouble(), None);
        // While it answers, Windows is not asked.
        let asked = || -> Option<String> { panic!("asked what runs") };
        keeper.look(&found_in(&root), &asked, &open).unwrap();

        // A chart that was saved with the bridge, in the profile in use.
        let charts = data.join("MQL5/Profiles/Charts");
        for profile in ["Default", "Mine"] {
            std::fs::create_dir_all(charts.join(profile)).unwrap();
        }
        let chart = "<expert>\r\nname=DegenViewFileBridge\r\n\
                     path=Experts\\DegenViewFileBridge.ex5\r\n</expert>";
        std::fs::write(charts.join("Mine/chart01.chr"), utf16(chart)).unwrap();
        runs.set(false);
        for (profile, has_start_up) in [("Default", true), ("Mine", false)] {
            let common = format!("[Charts]\r\nProfileLast={profile}\r\n");
            std::fs::write(data.join("config/common.ini"), utf16(&common)).unwrap();
            Keeper::default()
                .look(&found_in(&root), &running, &open)
                .unwrap();
            assert_eq!(ini().contains("[StartUp]"), has_start_up, "{profile}");
            assert!(ini().ends_with("[Charts]\nMaxBars=1000000\n"));
        }
        assert_eq!(opened.borrow().len(), 2);

        // OANDA TMS' plain EURUSD is retired, even where a chart of it was saved.
        std::fs::write(charts.join("Default/chart01.chr"), utf16("symbol=EURUSD\r\n")).unwrap();
        let common = "[Common]\r\nServer=OANDATMS-MT5\r\n[Charts]\r\nProfileLast=Default\r\n";
        std::fs::write(data.join("config/common.ini"), utf16(common)).unwrap();
        Keeper::default()
            .look(&found_in(&root), &running, &open)
            .unwrap();
        assert!(ini().contains("Symbol=EURUSD.pro\n"));
        assert!(!ini().contains("Login="));

        // The account it was last in, so that it goes back there by itself.
        let log = "A\t0\t10:00:00.000\tNetwork\t'111': authorized on Old-Demo through Access Point 1\r\n\
                   B\t0\t11:00:00.000\tNetwork\t'222': authorized on OANDATMS-MT5 through Access Point 2\r\n\
                   C\t0\t11:00:01.000\tNetwork\t'222': previous successful authorization performed\r\n";
        std::fs::create_dir_all(data.join("logs")).unwrap();
        std::fs::write(data.join("logs/20261224.log"), utf16(log)).unwrap();
        std::fs::write(data.join("logs/20261225.log"), utf16("nothing\r\n")).unwrap();
        Keeper::default()
            .look(&found_in(&root), &running, &open)
            .unwrap();
        let written = ini();
        let common = "[Common]\nLogin=222\nServer=OANDATMS-MT5\nKeepPrivate=1\n\n[StartUp]\n";
        assert!(written.starts_with(common), "{written}");
        assert!(!written.contains("Password"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_path_with_spaces_stays_one_parameter() {
        assert_eq!(
            config_parameter("C:\\Users\\A B\\config\\x.ini"),
            "/config:\"C:\\Users\\A B\\config\\x.ini\""
        );
        assert_eq!(config_parameter("C:/data/x.ini"), "/config:C:\\data\\x.ini");
    }

    #[test]
    fn a_terminal_without_the_bridge_is_opened_again_once_it_is_closed() {
        let start = Instant::now();
        let mut keeper = Keeper::default();
        let mut at = |seconds: u64, seen: Seen| {
            let Next { open, trouble, .. } = keeper.next(seen, start + Duration::from_secs(seconds));
            (open, trouble)
        };
        assert_eq!(at(0, Seen::Missing), (false, Some(Trouble::Missing)));
        // Installed meanwhile and opened by its installer.
        assert_eq!(at(10, Seen::Quiet), (false, None));
        assert_eq!(at(70, Seen::Quiet), (false, Some(Trouble::WithoutBridge)));
        assert_eq!(at(80, Seen::Closed), (true, None));
        // Not up yet: not opened twice.
        assert_eq!(at(90, Seen::Closed), (false, None));
        assert_eq!(at(120, Seen::Quiet), (false, None));
        assert_eq!(at(130, Seen::Answering), (false, None));
        // Closed on purpose: it stays closed.
        assert_eq!(at(200, Seen::Closed), (false, None));
        // Opened by hand, without the bridge.
        assert_eq!(at(300, Seen::Quiet), (false, None));
        assert_eq!(at(360, Seen::Quiet), (false, Some(Trouble::WithoutBridge)));
        assert_eq!(at(370, Seen::Closed), (true, None));
        assert_eq!(at(380, Seen::Quiet), (false, None));
        assert_eq!(at(500, Seen::Quiet), (false, Some(Trouble::WithoutBridge)));
        assert_eq!(at(510, Seen::Closed), (true, None));
        assert_eq!(at(640, Seen::Quiet), (false, Some(Trouble::Silent)));
        // Opened twice for nothing: enough.
        assert_eq!(at(650, Seen::Closed), (false, None));
    }

    #[test]
    fn a_terminal_closed_on_purpose_is_opened_again_when_it_is_wanted() {
        let start = Instant::now();
        let mut keeper = Keeper::default();
        let at = |keeper: &mut Keeper, seconds: u64, seen: Seen| {
            keeper.next(seen, start + Duration::from_secs(seconds)).open
        };
        assert!(!at(&mut keeper, 0, Seen::Answering));
        assert!(!at(&mut keeper, 10, Seen::Closed));
        keeper.wanted = true;
        assert!(at(&mut keeper, 20, Seen::Closed));
        // Once, not at every look while it starts.
        assert!(!at(&mut keeper, 30, Seen::Closed));
        assert!(!at(&mut keeper, 40, Seen::Answering));
        // Stuck: opened again only once it is closed.
        keeper.wanted = true;
        assert!(!at(&mut keeper, 50, Seen::Quiet));
        assert!(at(&mut keeper, 60, Seen::Closed));
        // It answers already: nothing is left to do when it is closed later.
        keeper.wanted = true;
        assert!(!at(&mut keeper, 70, Seen::Answering));
        assert!(!at(&mut keeper, 80, Seen::Closed));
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
