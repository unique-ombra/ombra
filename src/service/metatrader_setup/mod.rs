//! Custom build: connects MetaTrader 5 from nothing. The person types the account's number, password
//! and server; this installs the terminal if there is none, logs it in, puts the bridge in it and
//! waits for the first prices. A thread walks the steps and says where it is ([`state`]).
//!
//! The password is in memory and, for as long as the terminal takes to read it, in a file of the
//! terminal's own folder ([`LoginFile`]). It is never logged and never kept by this app.
//!
//! While this is at work, or its sheet is open ([`is_holding`]), `service::metatrader` leaves the
//! terminal alone.
#![cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]

#[cfg(test)]
mod tests;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use mac as desktop;
#[cfg(windows)]
use windows as desktop;

use crate::model::custom::Secret;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

/// The server of the account this build was made for.
pub const USUAL_SERVER: &str = "OANDATMS-MT5";

// MARK: The account

/// What the terminal logs in with.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Account {
    pub number: String,
    pub password: Secret,
    pub server: String,
}

/// Which of the three cannot be right as typed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Wrong {
    Number,
    Password,
    Server,
}

impl Account {
    pub fn is_filled(&self) -> bool {
        !self.number.trim().is_empty()
            && !self.password.0.is_empty()
            && !self.server.trim().is_empty()
    }

    /// The values go in a file of one value a line: none may hold a line break of its own.
    pub fn wrong(&self) -> Option<Wrong> {
        let number = self.number.trim();
        if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
            Some(Wrong::Number)
        } else if self.password.0.is_empty() || self.password.0.contains(char::is_control) {
            Some(Wrong::Password)
        } else if self.server.trim().is_empty() || self.server.contains(char::is_control) {
            Some(Wrong::Server)
        } else {
            None
        }
    }

    /// Takes what a message with the account's values says, one value a line ("Login: 123"), in
    /// English or Italian. False, and nothing taken, when it holds fewer than two of them.
    pub fn take_pasted(&mut self, text: &str) -> bool {
        let (mut number, mut password, mut server) = (None, None, None);
        let bare = |text: &str| text.trim_matches(['*', '•', '-', ' ', '\t']).to_lowercase();
        let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
        while let Some(line) = lines.next() {
            let Some((label, value)) = line.split_once([':', '=']) else {
                continue;
            };
            let label = bare(label);
            let has = |words: &[&str]| words.iter().any(|word| label.contains(word));
            let mut is_number = false;
            let field = if has(&["invest"]) {
                // The password that only looks, beside the one asked for.
                continue;
            } else if has(&["pass", "pwd"]) {
                &mut password
            } else if has(&["server"]) {
                &mut server
            } else if has(&["login", "account", "number", "numero", "conto"]) {
                is_number = true;
                &mut number
            } else {
                continue;
            };
            // A bold label leaves its stars before the value; a value may be on the next line.
            let value = value.trim_start_matches("**").trim();
            let value = if value.is_empty() {
                lines.next().unwrap_or_default()
            } else {
                value
            };
            // "Account type: Demo" is no number.
            let fits = !is_number || value.bytes().all(|byte| byte.is_ascii_digit());
            if field.is_none() && !value.is_empty() && fits {
                *field = Some(value.to_owned());
            }
        }
        let found = [&number, &password, &server];
        if found.into_iter().flatten().count() < 2 {
            return false;
        }
        self.number = number.unwrap_or_else(|| std::mem::take(&mut self.number));
        self.server = server.unwrap_or_else(|| std::mem::take(&mut self.server));
        if let Some(password) = password {
            self.password = Secret(password);
        }
        true
    }
}

// MARK: Where it is

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum State {
    #[default]
    Idle,
    /// The installer, in percent.
    Downloading(u8),
    /// Windows asks for permission, and then the terminal is installed.
    Installing,
    WaitingForTerminal,
    /// A terminal the person opened is running: only they close it.
    WaitingForClose,
    LoggingIn,
    WaitingForPrices,
    Done,
    Failed(Reason),
}

impl State {
    pub fn is_busy(self) -> bool {
        !matches!(self, Self::Idle | Self::Done | Self::Failed(_))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    Download,
    /// The installer is not signed by MetaQuotes.
    NotGenuine,
    PermissionRefused,
    NotInstalled,
    StillOpen,
    /// The bridge or the login could not be written in the terminal's folder.
    NotWritten,
    WrongAccount,
    /// The terminal could not reach the server.
    NoConnection,
    /// The terminal said nothing of the login: it does not know the server.
    NoAnswer,
    NoPrices,
    /// It is connected and sends nothing yet: the broker has none of the usual symbols.
    NoSymbols,
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
/// The sheet is open: the person may be about to log in.
static HELD: AtomicBool = AtomicBool::new(false);
static STOPPED: AtomicBool = AtomicBool::new(false);
/// The program of the terminal this app opened, which it may ask to close.
static OPENED_HERE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn state() -> State {
    *lock(&STATE)
}

/// Whether the terminal is this module's for now: nothing else may open it.
pub fn is_holding() -> bool {
    HELD.load(Ordering::Relaxed) || state().is_busy()
}

/// Says that the sheet opened or closed. A closed sheet forgets how the last try ended.
pub fn hold(held: bool) {
    HELD.store(held, Ordering::Relaxed);
    let mut state = lock(&STATE);
    if !held && !state.is_busy() {
        *state = State::Idle;
    }
}

/// Says that this app opened the terminal of `program`: it may ask it to close.
pub fn note_opened(program: &Path) {
    *lock(&OPENED_HERE) = Some(program.to_owned());
}

/// The terminal this app opened, if it did, which from now on is nobody's.
pub fn take_opened() -> Option<PathBuf> {
    lock(&OPENED_HERE).take()
}

/// Whether this app opened the terminal of `program`.
pub fn has_opened(program: &Path) -> bool {
    lock(&OPENED_HERE)
        .as_deref()
        .is_some_and(|opened| key(opened) == key(program))
}

/// When the account set up here was last logged in to in the terminal with this data.
pub fn set_up_at(data: &Path) -> Option<SystemTime> {
    std::fs::metadata(data.join(ACCOUNT_FILE)).ok()?.modified().ok()
}

/// Whether no terminal here ever had an account or prices: there is nothing to open yet.
#[cfg(any(windows, target_os = "macos"))]
pub fn is_untouched() -> bool {
    !desktop::terminals().iter().any(Terminal::is_in_use)
}

/// Gives up at the next step. An installer already started goes on by itself.
pub fn stop() {
    STOPPED.store(true, Ordering::Relaxed);
}

/// Before anything opens the terminal: removes a login file a run cut short left behind and, unless
/// the person put it off, keeps the terminal for the sheet when there is something to set up.
pub fn begin(is_put_off: bool) {
    #[cfg(any(windows, target_os = "macos"))]
    {
        for terminal in desktop::terminals() {
            if let Some(data) = &terminal.data {
                remove(&data.join(LOGIN_FILE));
            }
        }
        if !is_put_off && needs_setup() {
            hold(true);
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = is_put_off;
}

/// Whether MetaTrader 5 was never connected here: the bridge has not written once and no terminal
/// has an account.
pub fn needs_setup() -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    return !desktop::terminals().iter().any(Terminal::was_connected);
    #[cfg(not(any(windows, target_os = "macos")))]
    false
}

/// Starts connecting `account`, on a thread of its own. Does nothing while one is at work.
#[cfg(any(windows, target_os = "macos"))]
pub fn start(account: Account) {
    {
        let mut state = lock(&STATE);
        if state.is_busy() {
            return;
        }
        *state = State::WaitingForTerminal;
    }
    STOPPED.store(false, Ordering::Relaxed);
    let started = std::thread::Builder::new()
        .name("connect-metatrader".to_owned())
        .spawn(move || {
            // A panic too leaves a state the person can go on from.
            let _end = EndBusy;
            let outcome = connect(&desktop::Desktop::default(), &account, &say);
            say(match outcome {
                Ok(()) => State::Done,
                Err(Stop::Asked) => State::Idle,
                Err(Stop::Failed(reason)) => State::Failed(reason),
            });
        });
    if started.is_err() {
        say(State::Failed(Reason::NotInstalled));
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn start(_: Account) {}

struct EndBusy;

impl Drop for EndBusy {
    fn drop(&mut self) {
        if state().is_busy() {
            say(State::Failed(Reason::NotInstalled));
        }
    }
}

fn say(now: State) {
    let before = std::mem::replace(&mut *lock(&STATE), now);
    // One line a step, not one a percent.
    if std::mem::discriminant(&before) != std::mem::discriminant(&now) {
        note(&format!("{now:?}"));
    }
}

fn note(text: &str) {
    // The log is the installed app's.
    if !cfg!(test) {
        crate::crash_report::note(&format!("MetaTrader setup: {text}"));
    }
}

// MARK: Terminals

/// The bridge itself: the same file `service::metatrader` keeps in place.
const BRIDGE: &[u8] = include_bytes!("../../../assets/metatrader/DegenViewFileBridge.ex5");
const BRIDGE_FILE: &str = "MQL5/Experts/DegenViewFileBridge.ex5";
/// What the bridge writes once it runs.
const ANSWERS: [&str; 2] = [
    "MQL5/Files/ombra_storico.json",
    "MQL5/Files/degenview_calendar.json",
];
/// Where a terminal keeps the accounts it has logged in to.
const ACCOUNTS: &str = "config/accounts.dat";
const LOGIN_FILE: &str = "config/ombra-login.ini";
/// The number and the server of the account logged in to here, never its password.
const ACCOUNT_FILE: &str = "config/ombra-conto.ini";

#[derive(Clone, Debug, PartialEq)]
struct Terminal {
    program: PathBuf,
    /// None until its first start.
    data: Option<PathBuf>,
    /// It keeps its data beside the program, which it does only when started `/portable`.
    is_portable: bool,
}

impl Terminal {
    /// Whether it was ever logged in for sure. On the Mac a login that failed leaves accounts too.
    #[cfg(any(windows, target_os = "macos"))]
    fn was_connected(&self) -> bool {
        if cfg!(windows) {
            return self.is_in_use();
        }
        self.data.as_deref().is_some_and(|data| {
            data.join(ACCOUNT_FILE).is_file()
                || ANSWERS.iter().any(|file| data.join(file).is_file())
        })
    }

    fn is_in_use(&self) -> bool {
        self.data.as_deref().is_some_and(is_used)
    }
}

fn is_used(data: &Path) -> bool {
    ANSWERS.iter().any(|file| data.join(file).is_file())
        || std::fs::metadata(data.join(ACCOUNTS)).is_ok_and(|file| file.len() > 0)
}

/// Every terminal: those with a data folder under `installed`, and those of `programs` that were
/// never started or keep their data beside the program.
fn terminals_in(installed: &Path, programs: &Path) -> Vec<Terminal> {
    let folders = |root: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect()
    };
    let mut terminals: Vec<Terminal> = folders(installed)
        .into_iter()
        .filter(|data| data.join("MQL5").is_dir())
        .filter_map(|data| {
            let bytes = std::fs::read(data.join("origin.txt")).ok()?;
            Some(Terminal {
                program: Path::new(text_of(&bytes).trim()).join("terminal64.exe"),
                data: Some(data),
                is_portable: false,
            })
        })
        .collect();
    for folder in folders(programs) {
        let program = folder.join("terminal64.exe");
        let is_known = terminals
            .iter()
            .any(|known| key(&known.program) == key(&program));
        if !is_known {
            let is_portable = is_used(&folder);
            terminals.push(Terminal {
                program,
                data: is_portable.then_some(folder),
                is_portable,
            });
        }
    }
    terminals.retain(|terminal| terminal.program.is_file());
    terminals
}

/// How Windows compares paths.
fn key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// A text of MetaTrader's: UTF-16 with a byte order mark, or plain.
fn text_of(bytes: &[u8]) -> String {
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide_text(rest),
        bytes => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn wide_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

pub(super) fn is_oanda_tms(server: &str) -> bool {
    server.trim().to_uppercase().starts_with("OANDATMS")
}

/// The terminal to log in with: of several, the one logged in to last. A terminal knows the servers
/// of the broker whose installer it came from: for OANDA TMS' only one of theirs will do, or one that
/// was opened here for it.
fn chosen<'a>(
    terminals: &'a [Terminal],
    server: &str,
    is_ours: &dyn Fn(&Path) -> bool,
) -> Option<&'a Terminal> {
    let is_theirs = |terminal: &Terminal| {
        let folder = terminal.program.parent().and_then(Path::file_name);
        let name = folder.unwrap_or_default().to_string_lossy().to_lowercase();
        !is_oanda_tms(server) || name.contains("oanda") || name.contains("tms")
    };
    terminals
        .iter()
        .filter(|terminal| is_theirs(terminal) || is_ours(&terminal.program))
        .max_by_key(|terminal| {
            let accounts = terminal.data.as_ref().and_then(|data| {
                std::fs::metadata(data.join(ACCOUNTS))
                    .ok()?
                    .modified()
                    .ok()
            });
            (is_theirs(terminal), terminal.data.is_some(), accounts)
        })
}

/// The host the installers come from, and nothing else.
const INSTALLER_HOST: &str = "download.mql5.com";

fn installer_url(server: &str) -> &'static str {
    if is_oanda_tms(server) {
        "https://download.mql5.com/cdn/web/oanda.tms.brokers/mt5/oandatms5setup.exe"
    } else {
        "https://download.mql5.com/cdn/web/metaquotes.software.corp/mt5/mt5setup.exe"
    }
}

/// Whether Windows found the installer's signature valid and MetaQuotes made it. `said` is the
/// signature's status and, on the next line, the name in its certificate.
fn is_from_metaquotes(said: &str) -> bool {
    let mut lines = said.lines().map(str::trim);
    lines.next() == Some("Valid")
        && lines
            .next()
            .and_then(|name| name.split([' ', ',']).next())
            .is_some_and(|maker| maker.eq_ignore_ascii_case("MetaQuotes"))
}

// MARK: The login

/// OANDA TMS' EURUSD. Their plain one is retired: it is not in Market Watch and has no bars, and a
/// program on its chart can wait for it without end.
pub(super) const OANDA_TMS_SYMBOL: &str = "EURUSD.pro";

/// What the terminal reads at its start: the account, the bridge on a chart of its own unless a saved
/// chart has it, and room for years of bars.
fn login_text(account: &Account, opens_bridge: bool) -> String {
    let bridge = if opens_bridge {
        let symbol = if is_oanda_tms(&account.server) {
            OANDA_TMS_SYMBOL
        } else {
            "EURUSD"
        };
        format!("[StartUp]\nExpert=DegenViewFileBridge\nSymbol={symbol}\nPeriod=M1\n\n")
    } else {
        String::new()
    };
    format!(
        "[Common]\nLogin={}\nPassword={}\nServer={}\nKeepPrivate=1\n\n{bridge}[Charts]\nMaxBars=1000000\n",
        account.number.trim(),
        account.password.0,
        account.server.trim()
    )
}

/// The file with the password: gone when this goes, however the login ended.
struct LoginFile(PathBuf);

impl LoginFile {
    fn write(data: &Path, text: &str) -> std::io::Result<Self> {
        let file = Self(data.join(LOGIN_FILE));
        if let Some(folder) = file.0.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let bytes = if text.is_ascii() {
            text.as_bytes().to_vec()
        } else {
            let mut bytes = vec![0xff, 0xfe];
            bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            bytes
        };
        std::fs::write(&file.0, bytes)?;
        Ok(file)
    }
}

impl Drop for LoginFile {
    fn drop(&mut self) {
        remove(&self.0);
    }
}

/// Removes a login file or, while something holds it, empties it.
fn remove(file: &Path) {
    if file.is_file() && std::fs::remove_file(file).is_err() {
        let _ = std::fs::write(file, "");
    }
}

/// Whether the terminal opens a chart with the bridge by itself, in any profile it may open: started
/// from the login file as well, two of them would send the same prices.
fn has_saved_bridge(data: &Path) -> bool {
    let entries = |folder: PathBuf| {
        std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
    };
    let profile = std::fs::read(data.join("config/common.ini"))
        .ok()
        .and_then(|bytes| {
            text_of(&bytes)
                .lines()
                .find_map(|line| line.trim().strip_prefix("ProfileLast=").map(key_of_name))
        });
    ["MQL5/Profiles/Charts", "Profiles/Charts"]
        .into_iter()
        .flat_map(|charts| entries(data.join(charts)))
        .filter(|folder| {
            let name = folder.file_name().map(|name| key_of_name(&name.to_string_lossy()));
            profile.is_none() || name == profile
        })
        .flat_map(entries)
        .filter_map(|chart| std::fs::read(chart).ok())
        .any(|chart| {
            // Not the chart of the bridge's helper, which sends nothing.
            let chart = text_of(&chart).to_lowercase();
            chart.contains("degenviewfilebridge.ex5") && !chart.contains("inphelper=true")
        })
}

fn key_of_name(name: &str) -> String {
    name.trim().to_lowercase()
}

fn put_bridge(data: &Path) -> std::io::Result<()> {
    let file = data.join(BRIDGE_FILE);
    if std::fs::read(&file).is_ok_and(|held| held == BRIDGE) {
        return Ok(());
    }
    if let Some(experts) = file.parent() {
        std::fs::create_dir_all(experts)?;
    }
    std::fs::write(&file, BRIDGE)
}

fn parameters(terminal: &Terminal, login: &Path) -> String {
    let portable = if terminal.is_portable { "/portable " } else { "" };
    let login = login.to_string_lossy().replace('/', "\\");
    format!("{portable}/config:\"{login}\"")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Login {
    In,
    /// The server knows no such number and password.
    Refused,
    /// It did not get as far, and goes on trying.
    Failed,
}

/// How the login of account `number` went, from the lines the terminal added to its log.
fn login_said(log: &str, number: &str) -> Option<Login> {
    let account = format!("'{number}'");
    log.lines()
        .filter(|line| line.contains(&account))
        .filter_map(|line| {
            let line = line.to_lowercase();
            if line.contains("authorized on ") {
                Some(Login::In)
            } else if line.contains("no connection to ") {
                Some(Login::Failed)
            } else if line.contains("authorization on ") && line.contains(" failed") {
                let is_final = line.contains("invalid") || line.contains("disabled");
                Some(if is_final { Login::Refused } else { Login::Failed })
            } else {
                None
            }
        })
        .last()
}

/// The end of the terminal's newest log, for the app's own: without account numbers and addresses.
fn last_said(data: &Path) -> String {
    let newest = std::fs::read_dir(data.join("logs"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|file| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            name.ends_with(".log") && name.starts_with(|first: char| first.is_ascii_digit())
        })
        .max();
    let log = newest
        .and_then(|file| std::fs::read(file).ok())
        .map(|bytes| text_of(&bytes))
        .unwrap_or_default();
    let lines: Vec<String> = log
        .lines()
        .filter(|line| !line.contains("performed from"))
        .map(|line| {
            let words = line.split('\'').enumerate().map(|(index, part)| {
                let is_account = index % 2 == 1 && part.bytes().all(|byte| byte.is_ascii_digit());
                if is_account { "#" } else { part }
            });
            words.collect::<Vec<_>>().join("'")
        })
        .collect();
    lines[lines.len().saturating_sub(15)..].join("\n")
}

/// The lines that make a terminal log in to its account again, with the password it keeps. Logged in
/// from a file, as here, it does not remember by itself which account to open: started again without
/// these it stays unconnected. The account is the last one its logs say it got in to.
pub(super) fn account_lines(data: &Path) -> Option<String> {
    let mut logs: Vec<PathBuf> = std::fs::read_dir(data.join("logs"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|file| file.extension().is_some_and(|extension| extension == "log"))
        .collect();
    // Named by the day: the newest first.
    logs.sort_unstable_by(|a, b| b.cmp(a));
    let last_login = |file: &PathBuf| -> Option<(String, String)> {
        let log = text_of(&std::fs::read(file).ok()?);
        log.lines().rev().find_map(|line| {
            let (before, after) = line.split_once("': authorized on ")?;
            let number = before.rsplit('\'').next()?;
            let server = after.split(" through ").next()?.trim();
            Some((number.to_owned(), server.to_owned()))
        })
    };
    let found = logs.iter().take(60).find_map(last_login);
    let Some((number, server)) = found else {
        return std::fs::read_to_string(data.join(ACCOUNT_FILE)).ok();
    };
    let is_whole = !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
        && !server.is_empty()
        && !server.contains(char::is_control);
    is_whole.then(|| known_account(&number, &server))
}

fn known_account(number: &str, server: &str) -> String {
    format!("[Common]\nLogin={number}\nServer={server}\nKeepPrivate=1\n\n")
}

/// The terminal's daily logs, from where they were when this was made.
struct Logs {
    folder: PathBuf,
    read: HashMap<PathBuf, u64>,
}

impl Logs {
    fn from_now(data: &Path) -> Self {
        let mut logs = Self {
            folder: data.join("logs"),
            read: HashMap::new(),
        };
        logs.read = logs
            .files()
            .filter_map(|file| Some((file.clone(), std::fs::metadata(file).ok()?.len())))
            .collect();
        logs
    }

    fn files(&self) -> impl Iterator<Item = PathBuf> + use<> {
        std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|file| file.extension().is_some_and(|extension| extension == "log"))
    }

    /// What was added since.
    fn added(&self) -> String {
        let read_from = |file: PathBuf| -> Option<String> {
            // Two bytes a character, the mark at the start included.
            let start = self.read.get(&file).copied().unwrap_or(0) & !1;
            let mut log = std::fs::File::open(&file).ok()?;
            if log.metadata().ok()?.len() <= start {
                return None;
            }
            log.seek(SeekFrom::Start(start)).ok()?;
            let mut bytes = Vec::new();
            log.take(4 << 20).read_to_end(&mut bytes).ok()?;
            Some(wide_text(&bytes))
        };
        // Named by the day: the newest last.
        let mut files: Vec<PathBuf> = self.files().collect();
        files.sort();
        files.into_iter().filter_map(read_from).collect()
    }
}

// MARK: The steps

/// What the steps ask of the computer, which a test plays.
trait Computer {
    fn terminals(&self) -> Vec<Terminal>;
    fn is_running(&self, program: &Path) -> bool;
    /// Whether this app opened the terminal, or installed it.
    fn is_ours(&self, program: &Path) -> bool;
    fn note_ours(&self, program: &Path);
    /// The installer at `url`, on disk.
    fn download(&self, url: &str, percent: &dyn Fn(u8)) -> Result<PathBuf, Stop>;
    /// Checks who made the installer, runs it with the person's permission and waits for its end.
    fn install(&self, installer: &Path) -> Result<(), Stop>;
    fn open(&self, terminal: &Terminal, parameters: &str);
    /// Asks the terminal to close, as its own button does.
    fn close(&self, program: &Path);
    fn prices(&self, since: SystemTime) -> Prices;
    /// Whether the terminal opened at `since` says, by other means than its log, that it is in.
    fn is_connected(&self, _data: &Path, _since: SystemTime) -> bool {
        false
    }
    /// Whether what the terminal logs is not on disk before it closes.
    fn keeps_log_to_itself(&self) -> bool {
        false
    }
    /// How long each try to log in may take, which is how long the login file may exist.
    fn login_waits(&self) -> &[Duration] {
        const WAITS: [Duration; 1] = [Duration::from_secs(90)];
        &WAITS
    }
    /// Since these steps began.
    fn elapsed(&self) -> Duration;
    /// Waits a moment. Fails when the person has had enough.
    fn pause(&self, moment: Duration) -> Result<(), Stop>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Prices {
    None,
    /// The bridge answers and MetaTrader is connected, but no symbol is sent.
    Connected,
    Flowing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stop {
    Asked,
    Failed(Reason),
}

impl From<Reason> for Stop {
    fn from(reason: Reason) -> Self {
        Self::Failed(reason)
    }
}

const SECOND: Duration = Duration::from_secs(1);
/// The installer may hand its work to another process and end before it.
const INSTALLED_WITHIN: Duration = Duration::from_secs(300);
const STARTED_WITHIN: Duration = Duration::from_secs(120);
const CLOSED_WITHIN: Duration = Duration::from_secs(600);
const PRICES_WITHIN: Duration =
    Duration::from_secs(if cfg!(target_os = "macos") { 420 } else { 240 });
/// What a program just installed or just started is given to finish writing its files.
const SETTLE: Duration = Duration::from_secs(5);

/// What the bridge says of a terminal opened at `since`.
#[cfg(any(windows, target_os = "macos"))]
fn prices_since(since: SystemTime) -> Prices {
    let status = crate::service::metatrader_bridge::status();
    let since = since
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64);
    // What the last run of the terminal wrote says nothing of this one.
    if !status.is_alive() || status.at < since || !status.connected {
        Prices::None
    } else if status.series.is_empty() {
        Prices::Connected
    } else {
        Prices::Flowing
    }
}

/// Waits a moment, unless the person has had enough.
#[cfg(any(windows, target_os = "macos"))]
fn pause_for(moment: Duration) -> Result<(), Stop> {
    const STEP: Duration = Duration::from_millis(200);
    let start = std::time::Instant::now();
    loop {
        if STOPPED.load(Ordering::Relaxed) {
            return Err(Stop::Asked);
        }
        let left = moment.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(STEP));
    }
}

/// Looks until `found` answers, for `within` at most.
fn wait<T>(
    computer: &dyn Computer,
    within: Duration,
    moment: Duration,
    mut found: impl FnMut() -> Option<T>,
) -> Result<Option<T>, Stop> {
    let start = computer.elapsed();
    loop {
        if let Some(found) = found() {
            return Ok(Some(found));
        }
        if computer.elapsed().saturating_sub(start) >= within {
            return Ok(None);
        }
        computer.pause(moment)?;
    }
}

fn connect(computer: &dyn Computer, account: &Account, say: &dyn Fn(State)) -> Result<(), Stop> {
    // Not one that was only opened here: it may not know the server, and would never say so.
    let found = chosen(&computer.terminals(), &account.server, &|_| false).cloned();
    let terminal = match found {
        Some(terminal) => terminal,
        None => install(computer, &account.server, say)?,
    };
    let (terminal, data) = first_start(computer, terminal, say)?;
    close(computer, &terminal.program, say)?;

    say(State::LoggingIn);
    put_bridge(&data).map_err(|_| Reason::NotWritten)?;
    let text = login_text(account, !has_saved_bridge(&data));
    let number = account.number.trim();
    let mut opened = SystemTime::now();
    let mut has_failed = false;
    let mut outcome = None;
    for within in computer.login_waits() {
        let logs = Logs::from_now(&data);
        let mut look = || {
            let said = login_said(&logs.added(), number);
            has_failed |= said == Some(Login::Failed);
            said.filter(|said| *said != Login::Failed)
        };
        let start = |opened: &mut SystemTime| -> Result<LoginFile, Stop> {
            let login = LoginFile::write(&data, &text).map_err(|_| Reason::NotWritten)?;
            *opened = SystemTime::now();
            computer.note_ours(&terminal.program);
            computer.open(&terminal, &parameters(&terminal, &login.0));
            Ok(login)
        };
        let login = start(&mut opened)?;
        outcome = wait(computer, *within, SECOND, || {
            look().or_else(|| computer.is_connected(&data, opened).then_some(Login::In))
        })?;
        drop(login);
        if outcome.is_some() || !computer.keeps_log_to_itself() {
            break;
        }
        // What it said of the login is on disk only once it has closed.
        close(computer, &terminal.program, &|_| {})?;
        computer.pause(SECOND)?;
        outcome = look();
        if outcome == Some(Login::In) {
            let login = start(&mut opened)?;
            wait(computer, *within, SECOND, || {
                computer.is_connected(&data, opened).then_some(())
            })?;
            drop(login);
        }
        if outcome.is_some() {
            break;
        }
    }
    match outcome {
        Some(Login::In) => {}
        Some(_) => return Err(Reason::WrongAccount.into()),
        None => {
            note(&format!("not logged in, the terminal said:\n{}", last_said(&data)));
            let reason = if has_failed {
                Reason::NoConnection
            } else {
                Reason::NoAnswer
            };
            return Err(reason.into());
        }
    }
    // Only for when the logs are gone: without it the next start may need the account typed again.
    let known = known_account(account.number.trim(), account.server.trim());
    let _ = std::fs::write(data.join(ACCOUNT_FILE), known);

    say(State::WaitingForPrices);
    let mut last = Prices::None;
    let flowing = wait(computer, PRICES_WITHIN, SECOND, || {
        last = computer.prices(opened);
        (last == Prices::Flowing).then_some(())
    })?;
    match (flowing, last) {
        (Some(()), _) => Ok(()),
        (None, Prices::Connected) => Err(Reason::NoSymbols.into()),
        (None, _) => Err(Reason::NoPrices.into()),
    }
}

/// Downloads and installs the terminal that knows `server`.
fn install(
    computer: &dyn Computer,
    server: &str,
    say: &dyn Fn(State),
) -> Result<Terminal, Stop> {
    let before = computer.terminals();
    say(State::Downloading(0));
    let installer = computer.download(installer_url(server), &|percent| {
        say(State::Downloading(percent));
    })?;
    say(State::Installing);
    computer.install(&installer)?;
    say(State::WaitingForTerminal);
    let installed = wait(computer, INSTALLED_WITHIN, SECOND, || {
        let now = computer.terminals();
        let is_new = |terminal: &&Terminal| {
            !before
                .iter()
                .any(|known| key(&known.program) == key(&terminal.program))
        };
        // First the one that knows the server: on the Mac the usual one comes with it.
        chosen(&now, server, &|program| computer.is_ours(program))
            .or_else(|| now.iter().find(is_new))
            .cloned()
    })?
    .ok_or(Reason::NotInstalled)?;
    // The installer may open it when it ends.
    computer.note_ours(&installed.program);
    computer.pause(SETTLE)?;
    Ok(installed)
}

/// A terminal makes its data folder when it first starts: so it is started once for that.
fn first_start(
    computer: &dyn Computer,
    mut terminal: Terminal,
    say: &dyn Fn(State),
) -> Result<(Terminal, PathBuf), Stop> {
    if let Some(data) = terminal.data.clone() {
        return Ok((terminal, data));
    }
    say(State::WaitingForTerminal);
    let look = || {
        computer
            .terminals()
            .into_iter()
            .find(|found| key(&found.program) == key(&terminal.program))
            .and_then(|found| found.data)
    };
    let mut data = look();
    if data.is_none() {
        if !computer.is_running(&terminal.program) {
            computer.note_ours(&terminal.program);
            computer.open(&terminal, "");
        }
        data = wait(computer, STARTED_WITHIN, SECOND, look)?;
        computer.pause(SETTLE)?;
    }
    let data = data.ok_or(Reason::NotInstalled)?;
    terminal.data = Some(data.clone());
    Ok((terminal, data))
}

/// A running terminal reads no login file. One this app opened is asked to close; for any other, or
/// one that does not listen, the person is.
fn close(computer: &dyn Computer, program: &Path, say: &dyn Fn(State)) -> Result<(), Stop> {
    const ASKED: usize = 6;
    if !computer.is_running(program) {
        return Ok(());
    }
    if computer.is_ours(program) {
        say(State::WaitingForTerminal);
        // A window of its own that waits for an answer takes the first request for itself.
        for _ in 0..ASKED {
            computer.close(program);
            computer.pause(SETTLE)?;
            if !computer.is_running(program) {
                return Ok(());
            }
        }
    }
    say(State::WaitingForClose);
    let closed = wait(computer, CLOSED_WITHIN, 3 * SECOND, || {
        (!computer.is_running(program)).then_some(())
    })?;
    closed.ok_or(Reason::StillOpen.into())
}
