//! What the steps ask of the Mac. The official app is installed first: it is a Wine with the usual
//! terminal in it. The terminal of a broker whose servers that one does not know is installed in
//! there, with the installer Windows uses.

use super::{Computer, INSTALLER_HOST, Prices, Reason, Stop, Terminal, key, note};
use crate::service::metatrader_mac as mac;
use crate::service::update::code_signature;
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
/// How long the official app is given at least: a disk made before looks quiet from the start.
const AT_WORK: Duration = Duration::from_secs(60);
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
        // One that was never connected has nothing to lose; but all of them close together.
        let is_new = || {
            let used: Vec<String> = terminals()
                .iter()
                .filter(|terminal| terminal.was_connected())
                .map(|terminal| key(&terminal.program))
                .collect();
            mac::running().unwrap_or_default().lines().all(|path| {
                let path = path.to_lowercase();
                path != "?" && !used.contains(&path)
            })
        };
        super::has_opened(program) || is_new()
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

    /// The bridge writes only once the terminal is connected to the broker.
    fn is_connected(&self, data: &Path, since: SystemTime) -> bool {
        #[derive(serde::Deserialize)]
        struct Status {
            connected: bool,
        }
        // This terminal's own file, and written by this start of it.
        let file = data.join(super::ANSWERS[0]);
        let is_new = std::fs::metadata(&file)
            .and_then(|file| file.modified())
            .is_ok_and(|at| at > since);
        is_new
            && std::fs::read(file)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Status>(&bytes).ok())
                .is_some_and(|status| status.connected)
    }

    fn keeps_log_to_itself(&self) -> bool {
        true
    }

    /// The first start does work of its own, which an older Mac takes a while for.
    fn login_waits(&self) -> &[Duration] {
        const WAITS: [Duration; 2] = [Duration::from_secs(100), Duration::from_secs(180)];
        &WAITS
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
        // The package's own installer, if it came to that, ends by opening the app and waiting for it
        // to close, which it does not do by itself.
        let there = Cell::new(None::<Instant>);
        let done = self.wait_for(child, &|| {
            if mac::is_installed() {
                let since = there.get().unwrap_or_else(Instant::now);
                there.set(Some(since));
                if since.elapsed() > Duration::from_secs(90) {
                    mac::end_app();
                }
            }
        })?;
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

    /// Waits until nothing under `folder` has changed for `still`. False when that takes too long.
    fn settles(&self, folder: &Path, still: Duration, within: Duration) -> Result<bool, Stop> {
        let mut last = (size_of_all(folder), Instant::now());
        let settled = super::wait(self, within, 2 * super::SECOND, || {
            let now = size_of_all(folder);
            if now != last.0 {
                last = (now, Instant::now());
            }
            (last.1.elapsed() >= still).then_some(())
        })?;
        Ok(settled.is_some())
    }

    /// Opens the official app once, which puts its Windows disk and the usual terminal in place.
    fn unpack(&self, is_new: bool) -> Result<(), Stop> {
        let outcome = self.unpack_now(is_new);
        if outcome.is_err() {
            mac::end_app();
            mac::end_all();
        }
        outcome
    }

    fn unpack_now(&self, is_new: bool) -> Result<(), Stop> {
        let program = mac::usual_terminal();
        let is_used = program.parent().is_some_and(super::is_used);
        if program.is_file() && !is_new && (is_used || mac::is_ready()) {
            return Ok(());
        }
        // One left open would not do what it is told now.
        mac::end_app();
        mac::end_all();
        self.note_ours(&program);
        // As its own package does after installing it: this only puts the files in place.
        let started = Instant::now();
        let mut child = system("/usr/bin/open")
            .args(["-W", "-a", mac::APP, "--args", "--install"])
            .spawn()
            .map_err(|_| Reason::NotInstalled)?;
        // It stays open once done: that is when the files are there and nothing more is written.
        let done = super::wait(self, UNPACKED_WITHIN, super::SECOND, || {
            let has_ended = !matches!(child.try_wait(), Ok(None));
            let is_there = program.is_file() && started.elapsed() > AT_WORK;
            (has_ended || is_there && mac::is_quiet_for(QUIET)).then_some(())
        });
        let settled = match &done {
            Ok(Some(())) => self.settles(&mac::programs(), QUIET, UNPACKED_WITHIN),
            _ => Ok(false),
        };
        let _ = child.kill();
        let _ = child.wait();
        mac::end_app();
        done?;
        if !settled? || !program.is_file() {
            note("the official app did not put its files in place");
            return Err(Reason::NotInstalled.into());
        }
        // Just made, a terminal has nothing to save, and its first window waits for an answer.
        mac::end_all();
        self.pause(super::SETTLE)?;
        mac::note_ready();
        Ok(())
    }

    /// Installs the broker's terminal in the official app's Wine: the usual one does not know the
    /// server, and does not even say so.
    fn install_brokers(&self, installer: &Path) -> Result<(), Stop> {
        let theirs = || {
            terminals()
                .into_iter()
                .find(|found| super::chosen(std::slice::from_ref(found), super::USUAL_SERVER, &|_| false).is_some())
        };
        if theirs().is_some() {
            return Ok(());
        }
        let outcome = self.run_brokers(installer, &theirs);
        // Its last page stays open, and it may have started the terminal: the login does that.
        mac::end_all();
        self.pause(super::SECOND)?;
        match &outcome {
            Ok(()) => {
                note("the broker's terminal is installed");
                let _ = std::fs::remove_file(installer);
            }
            // Half of it would be taken for a whole one the next time.
            Err(_) => {
                if let Some(folder) = theirs().as_ref().and_then(|found| found.program.parent()) {
                    let _ = std::fs::remove_dir_all(folder);
                }
            }
        }
        outcome
    }

    fn run_brokers(
        &self,
        installer: &Path,
        theirs: &dyn Fn() -> Option<Terminal>,
    ) -> Result<(), Stop> {
        let file = format!("Z:{}", installer.to_string_lossy().replace('/', "\\"));
        let mut child = mac::wine()
            .args([&file, "/auto"])
            .spawn()
            .map_err(|_| Reason::NotInstalled)?;
        let mut ended: Option<Instant> = None;
        let found = super::wait(self, BROKERS_WITHIN, super::SECOND, || {
            if let Some(found) = theirs() {
                return Some(Some(found));
            }
            if ended.is_none() && !matches!(child.try_wait(), Ok(None)) {
                ended = Some(Instant::now());
            }
            // It may hand its work to another process and end before it.
            ended
                .is_some_and(|ended| ended.elapsed() > Duration::from_secs(60))
                .then_some(None)
        });
        let settled = match &found {
            Ok(Some(Some(found))) => {
                let folder = found.program.parent().unwrap_or(&found.program);
                self.settles(folder, QUIET, BROKERS_WITHIN)
            }
            _ => Ok(false),
        };
        let _ = child.kill();
        let _ = child.wait();
        found?;
        if !settled? {
            note(&format!(
                "the broker's terminal was not installed (its installer ended: {})",
                ended.is_some()
            ));
            return Err(Reason::NotInstalled.into());
        }
        Ok(())
    }
}

/// How many files there are under `folder`, and how large they are together.
fn size_of_all(folder: &Path) -> (u64, u64) {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(data) if data.is_dir() => size_of_all(&entry.path()),
            Ok(data) => (1, data.len()),
            Err(_) => (0, 0),
        })
        .fold((0, 0), |all, one| (all.0 + one.0, all.1 + one.1))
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

    /// The real steps on this Mac with an account that does not exist, on a disk of its own: `HOME`
    /// and `OMBRA_TEST_MT5` say where, and `OMBRA_TEST_SETUP` is the broker's installer.
    #[test]
    #[ignore = "starts MetaTrader"]
    fn an_unknown_account_is_refused_by_the_broker() {
        struct Trial(Desktop);
        impl Computer for Trial {
            fn terminals(&self) -> Vec<Terminal> {
                self.0.terminals()
            }
            fn is_running(&self, program: &Path) -> bool {
                self.0.is_running(program)
            }
            fn is_ours(&self, program: &Path) -> bool {
                self.0.is_ours(program)
            }
            fn note_ours(&self, program: &Path) {
                self.0.note_ours(program);
            }
            fn download(&self, _: &str, _: &dyn Fn(u8)) -> Result<PathBuf, Stop> {
                Ok(PathBuf::from(
                    std::env::var_os("OMBRA_TEST_SETUP").expect("the installer"),
                ))
            }
            fn install(&self, installer: &Path) -> Result<(), Stop> {
                self.0.install_brokers(installer)
            }
            fn open(&self, terminal: &Terminal, parameters: &str) {
                eprintln!("{:?} open {terminal:?}", self.elapsed());
                self.0.open(terminal, parameters);
            }
            fn close(&self, program: &Path) {
                eprintln!("{:?} close", self.elapsed());
                self.0.close(program);
            }
            fn prices(&self, since: SystemTime) -> Prices {
                self.0.prices(since)
            }
            fn is_connected(&self, data: &Path, since: SystemTime) -> bool {
                self.0.is_connected(data, since)
            }
            fn keeps_log_to_itself(&self) -> bool {
                true
            }
            fn login_waits(&self) -> &[Duration] {
                self.0.login_waits()
            }
            fn elapsed(&self) -> Duration {
                self.0.elapsed()
            }
            fn pause(&self, moment: Duration) -> Result<(), Stop> {
                self.0.pause(moment)
            }
        }
        let account = super::super::Account {
            number: "10000001".to_owned(),
            password: crate::model::custom::Secret("Prova-finta-1".to_owned()),
            server: super::super::USUAL_SERVER.to_owned(),
        };
        let trial = Trial(Desktop::default());
        let outcome = super::super::connect(&trial, &account, &|state| {
            eprintln!("{:?} {state:?}", trial.elapsed());
        });
        eprintln!("{:?} {outcome:?}", trial.elapsed());
        eprintln!("running after: {:?}", mac::running());
        mac::end_all();
        assert_eq!(outcome, Err(Reason::WrongAccount.into()));
    }
}
