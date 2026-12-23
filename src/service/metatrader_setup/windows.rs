//! What the steps ask of Windows.

use super::{
    Computer, INSTALLER_HOST, OPENED_HERE, Prices, Reason, STOPPED, Stop, Terminal,
    is_from_metaquotes, key, note, terminals_in,
};
use crate::service::metatrader_bridge;
use crate::service::system::powershell;
use crate::service::update::download;
use degenview_market_core::lock::lock;
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

const MAX_INSTALLER: u64 = 64 << 20;
const SW_SHOWNORMAL: i32 = 1;
const SW_SHOWMINNOACTIVE: i32 = 7;

pub(super) fn terminals() -> Vec<Terminal> {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from).unwrap_or_default();
    terminals_in(
        &env("APPDATA").join("MetaQuotes/Terminal"),
        &env("ProgramFiles"),
    )
}

pub(super) struct Desktop {
    start: Instant,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Computer for Desktop {
    fn terminals(&self) -> Vec<Terminal> {
        terminals()
    }

    fn is_running(&self, program: &Path) -> bool {
        // `?` is a terminal whose path Windows does not tell: it may be this one.
        let wanted = key(program);
        powershell::ask(
            "Get-Process terminal64 -ErrorAction SilentlyContinue | \
             ForEach-Object { if ($_.Path) { $_.Path } else { '?' } }",
            &[],
        )
        .unwrap_or_default()
        .lines()
        .map(|line| key(Path::new(line.trim())))
        .any(|path| path == "?" || path == wanted)
    }

    fn is_ours(&self, program: &Path) -> bool {
        lock(&OPENED_HERE)
            .as_deref()
            .is_some_and(|opened| key(opened) == key(program))
    }

    fn note_ours(&self, program: &Path) {
        super::note_opened(program);
    }

    fn download(&self, url: &str, percent: &dyn Fn(u8)) -> Result<PathBuf, Stop> {
        let failed = |why: String| {
            note(&format!("installer not downloaded: {why}"));
            Stop::from(Reason::Download)
        };
        let bytes = download::get_from(INSTALLER_HOST, url, MAX_INSTALLER, &|done, total| {
            if let Some(total) = total.filter(|total| *total > 0) {
                percent((done.saturating_mul(100) / total).min(100) as u8);
            }
        })
        .map_err(|error| failed(error.to_string()))?;
        let folder = crate::paths::cache_dir()
            .ok_or_else(|| failed("no cache folder".to_owned()))?
            .join("metatrader");
        let file = folder.join("mt5setup.exe");
        std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&file, bytes))
            .map_err(|error| failed(error.to_string()))?;
        Ok(file)
    }

    fn install(&self, installer: &Path) -> Result<(), Stop> {
        const FILE_SHARE_READ: u32 = 1;
        let outcome = {
            // Held until it has run: nobody puts another file in its place after the check.
            let _held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(installer)
                .map_err(|_| Reason::NotGenuine)?;
            let said = powershell::ask(
                "$signature = Get-AuthenticodeSignature -LiteralPath $env:OMBRA_FILE; \
                 \"$($signature.Status)\"; if ($signature.SignerCertificate) \
                 { $signature.SignerCertificate.GetNameInfo('SimpleName', $false) }",
                &[("OMBRA_FILE", &installer.to_string_lossy())],
            )
            .unwrap_or_default();
            if is_from_metaquotes(&said) {
                self.run_as_administrator(installer, "/auto")
            } else {
                note(&format!("installer refused: {}", said.trim().replace(['\r', '\n'], " ")));
                Err(Reason::NotGenuine.into())
            }
        };
        let _ = std::fs::remove_file(installer);
        outcome
    }

    fn open(&self, terminal: &Terminal, parameters: &str) {
        // Minimised, without taking the keyboard: it stays in the taskbar.
        let mut request =
            Request::new("open", &terminal.program, parameters, SW_SHOWMINNOACTIVE);
        // SAFETY: the texts the structure points to live as long as `request`.
        let _ = unsafe { ShellExecuteExW(&mut request.info) };
    }

    fn close(&self, program: &Path) {
        // Without `/f`: it saves and closes, as from its own button. By process, since another
        // broker's terminal has the same name.
        let _ = powershell::ask(
            "Get-Process terminal64 -ErrorAction SilentlyContinue | \
             Where-Object { $_.Path -eq $env:OMBRA_PROGRAM } | ForEach-Object \
             { & \"$env:SystemRoot\\System32\\taskkill.exe\" /pid $_.Id | Out-Null }",
            &[("OMBRA_PROGRAM", &program.to_string_lossy().replace('/', "\\"))],
        );
    }

    fn prices(&self, since: SystemTime) -> Prices {
        let status = metatrader_bridge::status();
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

    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    fn pause(&self, moment: Duration) -> Result<(), Stop> {
        const STEP: Duration = Duration::from_millis(200);
        let start = Instant::now();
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
}

impl Desktop {
    /// Windows asks the person, who may say no.
    fn run_as_administrator(&self, program: &Path, parameters: &str) -> Result<(), Stop> {
        const ERROR_CANCELLED: i32 = 1223;
        const WAIT_TIMEOUT: u32 = 0x102;
        let mut request = Request::new("runas", program, parameters, SW_SHOWNORMAL);
        // SAFETY: the texts the structure points to live as long as `request`.
        if unsafe { ShellExecuteExW(&mut request.info) } == 0 {
            let error = std::io::Error::last_os_error();
            note(&format!("installer not started: {error}"));
            return Err(if error.raw_os_error() == Some(ERROR_CANCELLED) {
                Reason::PermissionRefused.into()
            } else {
                Reason::NotInstalled.into()
            });
        }
        let process = request.info.process;
        if process.is_null() {
            return Ok(());
        }
        // SAFETY: the handle is this request's own, and is closed once.
        let outcome = loop {
            if unsafe { WaitForSingleObject(process, 0) } != WAIT_TIMEOUT {
                break Ok(());
            }
            if let Err(stop) = self.pause(Duration::from_millis(500)) {
                break Err(stop);
            }
        };
        unsafe { CloseHandle(process) };
        outcome
    }
}

/// `SHELLEXECUTEINFOW`.
#[repr(C)]
struct Info {
    size: u32,
    mask: u32,
    window: *mut (),
    verb: *const u16,
    file: *const u16,
    parameters: *const u16,
    folder: *const u16,
    show: i32,
    instance: *mut (),
    id_list: *mut (),
    class: *const u16,
    class_key: *mut (),
    hot_key: u32,
    icon: *mut (),
    process: *mut c_void,
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteExW(info: *mut Info) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

/// What to start, with the texts `info` points to.
struct Request {
    info: Info,
    _texts: [Vec<u16>; 4],
}

impl Request {
    fn new(verb: &str, program: &Path, parameters: &str, show: i32) -> Self {
        /// Give the process back, start it before returning (this is no window's thread) and
        /// show no message of its own.
        const MASK: u32 = 0x40 | 0x100 | 0x400;
        let wide = |text: &OsStr| text.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let texts = [
            wide(OsStr::new(verb)),
            wide(program.as_os_str()),
            wide(OsStr::new(parameters)),
            wide(program.parent().unwrap_or(program).as_os_str()),
        ];
        let null = std::ptr::null_mut;
        Self {
            info: Info {
                size: size_of::<Info>() as u32,
                mask: MASK,
                window: null(),
                verb: texts[0].as_ptr(),
                file: texts[1].as_ptr(),
                parameters: texts[2].as_ptr(),
                folder: texts[3].as_ptr(),
                show,
                instance: null(),
                id_list: null(),
                class: std::ptr::null(),
                class_key: null(),
                hot_key: 0,
                icon: null(),
                process: std::ptr::null_mut(),
            },
            _texts: texts,
        }
    }
}
