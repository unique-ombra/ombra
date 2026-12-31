//! What the steps ask of the Mac. The official app is installed first: it is a Wine with the usual
//! terminal in it. The terminal of a broker whose servers that one does not know is installed in
//! there, with the installer Windows uses.

use super::{Computer, INSTALLER_HOST, OPENED_HERE, Prices, Reason, Stop, Terminal, key, note};
use crate::service::metatrader_mac as mac;
use crate::service::update::code_signature;
use degenview_market_core::lock::lock;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

const PACKAGE: &str =
    "https://download.mql5.com/cdn/web/metaquotes.ltd/mt5/MetaTrader5.pkg.zip";
/// Who signs the package: MetaQuotes Software Corp.
const TEAM: &str = "4LK8F7J843";
const LOOK: Duration = Duration::from_millis(300);
/// The official app unpacks its disk when it first opens, and the Mac may add Rosetta before.
const UNPACKED_WITHIN: Duration = Duration::from_secs(900);
/// How long nothing is written before the disk counts as ready.
const QUIET: Duration = Duration::from_secs(20);
const BROKERS_WITHIN: Duration = Duration::from_secs(420);

/// For when this person may not write in Applications. Run by macOS as administrator, once the person typed the Mac's password in its own window. What
/// is checked is a copy only the administrator can touch, and that copy is what is installed. The
/// package's own installer comes second: it opens a web page too.
const INSTALL: &str = r#"d=$(/usr/bin/mktemp -d /private/tmp/ombra-mt5.XXXXXX) || exit 1
/bin/cp "$PACKAGE" "$d/m.pkg" &&
s=$(/usr/sbin/pkgutil --check-signature "$d/m.pkg") &&
printf '%s' "$s" | /usr/bin/grep -qF '(TEAM)' &&
/usr/sbin/pkgutil --expand-full "$d/m.pkg" "$d/e" >/dev/null &&
n="$d/e/MetaTrader5.pkg/Payload/MetaTrader 5.app" &&
/usr/bin/codesign --verify --deep --strict "$n" &&
{ { /bin/rm -rf "$APP" && /bin/mv "$n" "$APP"; } ||
/usr/sbin/installer -pkg "$d/m.pkg" -target / >/dev/null; }
r=$?
/bin/rm -rf "$d"
exit $r"#;

pub(super) fn terminals() -> Vec<Terminal> {
    if mac::is_installed() {
        terminals_of(&mac::programs())
    } else {
        Vec::new()
    }
}

fn terminals_of(programs: &Path) -> Vec<Terminal> {
    std::fs::read_dir(programs)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|folder| folder.join("terminal64.exe").is_file())
        .map(|folder| Terminal {
            program: folder.join("terminal64.exe"),
            data: (folder.join("MQL5").is_dir() || folder.join("config").is_dir())
                .then_some(folder),
            is_portable: true,
        })
        .collect()
}

pub(super) struct Desktop {
    start: Instant,
    /// How often in a row a terminal was asked to close.
    asked: Cell<u8>,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            asked: Cell::new(0),
        }
    }
}

impl Computer for Desktop {
    fn terminals(&self) -> Vec<Terminal> {
        terminals()
    }

    fn is_running(&self, program: &Path) -> bool {
        let wanted = key(program);
        mac::running()
            .unwrap_or_default()
            .lines()
            .any(|path| path == "?" || path.to_lowercase() == wanted)
    }

    fn is_ours(&self, program: &Path) -> bool {
        // One nobody has logged in to has nothing to lose.
        let is_unused = program
            .parent()
            .is_some_and(|folder| !super::is_used(folder));
        is_unused && program.is_file() || lock(&OPENED_HERE)
            .as_deref()
            .is_some_and(|opened| key(opened) == key(program))
    }

    fn note_ours(&self, program: &Path) {
        super::note_opened(program);
    }

    /// The official app's package, unless the app is there, and the broker's own installer, if it
    /// has one: `url` is the Windows one, and the usual terminal comes with the app.
    fn download(&self, url: &str, percent: &dyn Fn(u8)) -> Result<PathBuf, Stop> {
        let folder = folder()?;
        if !mac::is_installed() {
            self.fetch(PACKAGE, &folder.join("MetaTrader5.pkg.zip"), percent)?;
        }
        if !url.contains("oanda") {
            return Ok(folder);
        }
        let installer = folder.join("broker-setup.exe");
        self.fetch(url, &installer, &|_| {})?;
        Ok(installer)
    }

    fn install(&self, installer: &Path) -> Result<(), Stop> {
        let is_new = !mac::is_installed();
        if is_new {
            // The old app's programs would hold the disk the new one brings up to date.
            if mac::is_present() {
                mac::end_all();
            }
            self.install_app(&folder()?)?;
        }
        self.unpack(is_new)?;
        if installer.extension().is_some_and(|extension| extension == "exe") {
            self.install_brokers(installer)?;
        }
        Ok(())
    }

    fn open(&self, terminal: &Terminal, parameters: &str) {
        self.asked.set(0);
        mac::open(&terminal.program, parameters);
    }

    /// Only one this app opened is asked. One with a message on its window does not listen: it is
    /// ended then.
    fn close(&self, _: &Path) {
        let asked = self.asked.get();
        self.asked.set(asked.saturating_add(1));
        match asked {
            0 | 1 => mac::close(false),
            2 | 3 => mac::close(true),
            _ => mac::end_all(),
        }
    }

    fn prices(&self, since: SystemTime) -> Prices {
        let prices = super::prices_since(since);
        if prices == Prices::Flowing {
            // Until then its window stays: it may say something the person has to know.
            mac::hide_soon();
        }
        prices
    }

    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    fn pause(&self, moment: Duration) -> Result<(), Stop> {
        super::pause_for(moment)
    }
}

fn folder() -> Result<PathBuf, Stop> {
    let folder = crate::paths::cache_dir()
        .ok_or(Reason::Download)?
        .join("metatrader");
    std::fs::create_dir_all(&folder).map_err(|_| Reason::Download)?;
    Ok(folder)
}

/// A program of the system, silent.
fn system(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

impl Desktop {
    /// Waits for `child`, whether it went well. It is ended when the person gives up.
    fn wait_for(&self, mut child: Child, meanwhile: &dyn Fn()) -> Result<bool, Stop> {
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status.success()),
                Ok(None) => {}
                Err(_) => return Ok(false),
            }
            meanwhile();
            if let Err(stop) = self.pause(LOOK) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(stop);
            }
        }
    }

    /// Downloads `url` into `file`, which is too large to hold in memory. One downloaded before and
    /// not used, since the person said no, is kept.
    fn fetch(&self, url: &str, file: &Path, percent: &dyn Fn(u8)) -> Result<(), Stop> {
        debug_assert!(url.starts_with(&format!("https://{INSTALLER_HOST}/")));
        // Only over https, and nowhere else than asked.
        let curl = || {
            let mut curl = system("/usr/bin/curl");
            curl.args(["-qsSf", "--proto", "=https", "--max-redirs", "0"])
                .args(["--connect-timeout", "30", "--speed-limit", "1000"])
                .args(["--speed-time", "60"]);
            curl
        };
        let size = |file: &Path| std::fs::metadata(file).map_or(0, |file| file.len());
        let total = curl()
            .args(["-I", url])
            .stdout(Stdio::piped())
            .output()
            .ok()
            .and_then(|said| content_length(&String::from_utf8_lossy(&said.stdout)))
            .filter(|total| *total > 0);
        if total.is_some_and(|total| size(file) == total) {
            return Ok(());
        }
        let part = file.with_extension("part");
        let _ = std::fs::remove_file(&part);
        let child = curl()
            .args(["--retry", "3", "-o"])
            .arg(&part)
            .arg(url)
            .spawn()
            .map_err(|_| Reason::Download)?;
        let done = self.wait_for(child, &|| {
            if let Some(total) = total {
                percent((size(&part).saturating_mul(100) / total).min(100) as u8);
            }
        })?;
        let is_whole = done && total.is_none_or(|total| size(&part) == total);
        if !is_whole || std::fs::rename(&part, file).is_err() {
            note("installer not downloaded");
            return Err(Reason::Download.into());
        }
        Ok(())
    }

    /// Installs the official app from its package.
    fn install_app(&self, folder: &Path) -> Result<(), Stop> {
        let zip = folder.join("MetaTrader5.pkg.zip");
        let unpacked = folder.join("package");
        let _ = std::fs::remove_dir_all(&unpacked);
        let child = system("/usr/bin/ditto")
            .args(["-x", "-k"])
            .args([&zip, &unpacked])
            .spawn()
            .map_err(|_| Reason::NotInstalled)?;
        let is_unpacked = self.wait_for(child, &|| {})?;
        let package = std::fs::read_dir(&unpacked)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .find(|file| file.extension().is_some_and(|extension| extension == "pkg"));
        let outcome = match package.filter(|_| is_unpacked) {
            Some(package) if is_genuine(&package) => {
                if !mac::is_present() && self.put_app(&package, &unpacked)? {
                    Ok(())
                } else {
                    self.install_package(&package)
                }
            }
            _ => {
                note("the package is not MetaQuotes'");
                // Downloaded again the next time.
                let _ = std::fs::remove_file(&zip);
                Err(Reason::NotGenuine.into())
            }
        };
        let _ = std::fs::remove_dir_all(&unpacked);
        if outcome.is_ok() {
            let _ = std::fs::remove_file(&zip);
        }
        outcome
    }

    /// Takes the app out of `package` and puts it in Applications, which needs no password. False
    /// when it cannot be done.
    fn put_app(&self, package: &Path, folder: &Path) -> Result<bool, Stop> {
        let opened = folder.join("opened");
        let started = system("/usr/sbin/pkgutil")
            .arg("--expand-full")
            .args([package, &opened])
            .spawn();
        let Ok(child) = started else {
            return Ok(false);
        };
        let app = opened.join("MetaTrader5.pkg/Payload/MetaTrader 5.app");
        if !self.wait_for(child, &|| {})? || !code_signature::is_signed_by(&app, TEAM) {
            note("the app could not be taken out of its package");
            return Ok(false);
        }
        let done = std::fs::rename(&app, mac::APP);
        if let Err(error) = &done {
            note(&format!("the app was not put in Applications: {error}"));
        }
        if done.is_ok() && !mac::is_installed() {
            note("the app in Applications has no Wine this app knows");
        }
        Ok(mac::is_installed())
    }

    fn install_package(&self, package: &Path) -> Result<(), Stop> {
        let said = folder()?.join("installer.txt");
        let errors = std::fs::File::create(&said).map_err(|_| Reason::NotInstalled)?;
        // The path goes in as an argument, and quoted: it is never part of the script's text.
        let child = system("/usr/bin/osascript")
            .args(["-e", "on run argv"])
            .args([
                "-e",
                "do shell script \"PACKAGE=\" & quoted form of (item 1 of argv) & \"\nAPP=\" & \
                 quoted form of (item 4 of argv) & \"\n\" & \
                 (item 2 of argv) with prompt (item 3 of argv) with administrator privileges",
            ])
            .args(["-e", "end run"])
            .arg(package)
            .arg(INSTALL.replace("TEAM", TEAM))
            .arg("Ombra: MetaTrader 5")
            .arg(mac::APP)
            .stderr(errors)
            .spawn()
            .map_err(|_| Reason::NotInstalled)?;
        let done = self.wait_for(child, &|| {})?;
        let errors = std::fs::read_to_string(&said).unwrap_or_default();
        let _ = std::fs::remove_file(&said);
        // Its last step only opens a web page: that one may fail.
        if mac::is_installed() {
            return Ok(());
        }
        note(&format!("package not installed (ended well: {done}): {}", errors.trim()));
        Err(if errors.contains("-128") {
            Reason::PermissionRefused.into()
        } else {
            Reason::NotInstalled.into()
        })
    }

    /// Opens the official app once, which puts its Windows disk and the usual terminal in place, and
    /// closes the terminal it opens.
    fn unpack(&self, is_new: bool) -> Result<(), Stop> {
        let program = mac::usual_terminal();
        if program.is_file() && !is_new {
            return Ok(());
        }
        self.note_ours(&program);
        // As its own package does after installing it: this only puts the files in place.
        let child = system("/usr/bin/open")
            .args(["-W", "-a", mac::APP, "--args", "--install"])
            .spawn();
        if let Ok(mut child) = child {
            // It may stay open once done: the disk is ready when nothing more is written.
            let done = super::wait(self, UNPACKED_WITHIN, super::SECOND, || {
                let has_ended = !matches!(child.try_wait(), Ok(None));
                (has_ended || program.is_file() && mac::is_quiet_for(QUIET)).then_some(())
            });
            let _ = child.kill();
            let _ = child.wait();
            mac::end_app();
            done?;
        }
        if program.is_file() {
            if self.is_running(&program) {
                mac::end_all();
                self.pause(super::SETTLE)?;
            }
            return Ok(());
        }
        let _ = system("/usr/bin/open").args(["-a", mac::APP]).status();
        super::wait(self, UNPACKED_WITHIN, super::SECOND, || {
            (program.is_file() && self.is_running(&program)).then_some(())
        })?
        .ok_or(Reason::NotInstalled)?;
        self.pause(2 * super::SETTLE)?;
        // Just made, it has nothing to save, and its first window would wait for an answer.
        mac::end_all();
        super::wait(self, Duration::from_secs(60), super::SECOND, || {
            (!self.is_running(&program)).then_some(())
        })?;
        Ok(())
    }

    /// Installs the broker's terminal in the official app's Wine. Without it the usual one is tried:
    /// it may know the server.
    fn install_brokers(&self, installer: &Path) -> Result<(), Stop> {
        let known = terminals().len();
        let file = format!("Z:{}", installer.to_string_lossy().replace('/', "\\"));
        let child = mac::wine().args([&file, "/auto"]).spawn();
        let mut child = child.map_err(|_| Reason::NotInstalled)?;
        let mut ended: Option<Instant> = None;
        let found = super::wait(self, BROKERS_WITHIN, super::SECOND, || {
            if terminals().len() > known {
                return Some(true);
            }
            if ended.is_none() && !matches!(child.try_wait(), Ok(None)) {
                ended = Some(Instant::now());
            }
            // It may hand its work to another process and end before it.
            ended
                .is_some_and(|ended| ended.elapsed() > Duration::from_secs(45))
                .then_some(false)
        });
        if found.is_err() {
            let _ = child.kill();
        }
        if found? != Some(true) {
            let _ = child.kill();
            note(&format!(
                "the broker's terminal was not installed (ended: {}): the usual one is tried",
                ended.is_some()
            ));
            self.note_ours(&mac::usual_terminal());
            return Ok(());
        }
        // The program is there before the rest of its files, and the installer stays on its last page.
        super::wait(self, Duration::from_secs(120), super::SECOND, || {
            (!matches!(child.try_wait(), Ok(None)) || mac::is_quiet_for(QUIET)).then_some(())
        })?;
        // The terminal it may have opened goes too: the login starts it again.
        mac::end_all();
        let _ = child.kill();
        let _ = child.wait();
        self.pause(super::SECOND)?;
        note("the broker's terminal is installed");
        let _ = std::fs::remove_file(installer);
        Ok(())
    }
}

fn content_length(headers: &str) -> Option<u64> {
    headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse().ok())?
    })
}

/// Whether macOS finds the package's signature valid and MetaQuotes made it.
fn is_genuine(package: &Path) -> bool {
    system("/usr/sbin/pkgutil")
        .arg("--check-signature")
        .arg(package)
        .stdout(Stdio::piped())
        .output()
        .is_ok_and(|said| {
            said.status.success() && is_metaquotes(&String::from_utf8_lossy(&said.stdout))
        })
}

fn is_metaquotes(said: &str) -> bool {
    said.lines().any(|line| {
        line.contains("Developer ID Installer: MetaQuotes") && line.trim().ends_with(&format!("({TEAM})"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_keeps_its_data_beside_it() {
        let root = std::env::temp_dir().join(format!("ombra-mac-{}", std::process::id()));
        for folder in ["MetaTrader 5/MQL5", "OANDA TMS MT5 Terminal", "WebView2"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        for folder in ["MetaTrader 5", "OANDA TMS MT5 Terminal"] {
            std::fs::write(root.join(folder).join("terminal64.exe"), "").unwrap();
        }
        let mut found = terminals_of(&root);
        found.sort_by(|a, b| a.program.cmp(&b.program));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].data, Some(root.join("MetaTrader 5")));
        assert_eq!(found[1].data, None);
        // For OANDA TMS' server theirs is the one.
        let chosen = super::super::chosen(&found, "OANDATMS-MT5", &|_| false).unwrap();
        assert!(chosen.program.ends_with("OANDA TMS MT5 Terminal/terminal64.exe"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_a_package_metaquotes_signed_is_genuine() {
        let line = "    1. Developer ID Installer: MetaQuotes Software Corp. (4LK8F7J843)";
        assert!(is_metaquotes(&format!("Package \"a.pkg\":\n{line}\n")));
        assert!(!is_metaquotes("    1. Developer ID Installer: Someone (AAAAAAAAAA)"));
        assert_eq!(content_length("HTTP/2 200\r\nContent-Length: 42\r\n"), Some(42));
    }

    /// The real steps on this Mac, on a disk of their own: `HOME` and `OMBRA_TEST_MT5` say where, and
    /// `OMBRA_TEST_SETUP` which installer. Nothing is logged in to.
    #[test]
    #[ignore = "starts MetaTrader"]
    fn a_brokers_terminal_installs_and_starts() {
        let setup = PathBuf::from(std::env::var_os("OMBRA_TEST_SETUP").expect("the installer"));
        let desktop = Desktop::default();
        let step = |what: &str| eprintln!("{:?} {what}", desktop.elapsed());
        if terminals().len() < 2 {
            desktop.install_brokers(&setup).unwrap();
        }
        for terminal in terminals() {
            step(&format!("{terminal:?}"));
        }
        let all = terminals();
        let terminal = super::super::chosen(&all, "OANDATMS-MT5", &|_| false).expect("OANDA's");
        step(&format!("running: {:?}", mac::running()));
        super::super::close(&desktop, &terminal.program, &|_| {}).unwrap();
        step("closed");
        desktop.open(terminal, "/portable");
        for _ in 0..4 {
            desktop.pause(Duration::from_secs(5)).unwrap();
            step(&format!("running: {:?}", mac::running()));
        }
        super::super::close(&desktop, &terminal.program, &|_| {}).unwrap();
        step(&format!("closed again: {:?}", mac::running()));
        mac::end_all();
    }
}
