//! Custom build: Ombra puts itself in its place. Started from where a browser or a zip leaves it
//! (Downloads, the desktop, a temporary folder), it copies itself to `%LOCALAPPDATA%\Ombra`, makes
//! its shortcuts, starts the copy and ends, before anything else has begun. Whatever goes wrong, it
//! goes on from where it is.
//!
//! The copy is started with the updater's own flag, so it waits for this process to end, and a
//! process started with that flag never moves: it cannot go round in circles.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};

const EXE: &str = "Ombra.exe";
/// Beside the installed program: its release number, as text.
const RELEASE_FILE: &str = "versione";
/// This build's release number, which only grows. A build without one is older than any other.
const RELEASE_NUMBER: Option<&str> = option_env!("DEGENVIEW_RELEASE_NUMBER");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Plan {
    /// Go on from here.
    Stay,
    /// This is the installed program: go on, once its release is written down. An update replaces
    /// the program and knows nothing of the file.
    AtHome,
    /// Start the installed program, after putting this one in its place if `copy`.
    Move { copy: bool },
}

/// `installed` is the release at home, zero when it does not say; none when nothing is there.
fn plan(
    exe: &str,
    home: &str,
    passing: &[String],
    is_relaunched: bool,
    installed: Option<u64>,
    release: u64,
) -> Plan {
    if is_in(exe, home) {
        Plan::AtHome
    } else if is_relaunched || !passing.iter().any(|folder| is_in(exe, folder)) {
        Plan::Stay
    } else {
        Plan::Move {
            copy: installed.is_none_or(|installed| release > installed),
        }
    }
}

/// Whether the file `path` lies in `folder` or below it, as Windows compares names.
fn is_in(path: &str, folder: &str) -> bool {
    let key = |path: &str| {
        path.strip_prefix(r"\\?\")
            .unwrap_or(path)
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let folder = key(folder);
    !folder.is_empty()
        && key(path)
            .strip_prefix(&folder)
            .is_some_and(|rest| rest.starts_with('\\'))
}

fn installed_release(home: &Path) -> Option<u64> {
    home.join(EXE).is_file().then(|| {
        std::fs::read_to_string(home.join(RELEASE_FILE))
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0)
    })
}

fn write_release(home: &Path, release: u64) {
    if installed_release(home) != Some(release) {
        let _ = std::fs::write(home.join(RELEASE_FILE), release.to_string());
    }
}

/// Whole, then renamed: the program at home is the old one or the new one, never half of it. Fails
/// when the old one is running.
fn copy_home(exe: &Path, home: &Path, release: u64) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(home)?;
    let target = home.join(EXE);
    let temporary = home.join("Ombra.exe.new");
    std::fs::read(exe)
        .and_then(|bytes| std::fs::write(&temporary, bytes))
        .and_then(|()| std::fs::rename(&temporary, &target))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })?;
    write_release(home, release);
    Ok(target)
}

/// Run first thing. True when the installed program was started in this one's place: end now.
#[cfg(windows)]
pub fn moved_home() -> bool {
    // A development build stays where it was built.
    !cfg!(debug_assertions) && windows::move_home().unwrap_or(false)
}

#[cfg(not(windows))]
pub fn moved_home() -> bool {
    false
}

#[cfg(windows)]
mod windows {
    use super::{Plan, RELEASE_NUMBER, copy_home, installed_release, plan, write_release};
    use crate::service::system::powershell;
    use crate::service::update::install::RELAUNCH_FLAG;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    pub(super) fn move_home() -> Option<bool> {
        let folder = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        // Links and short names resolved, where the folder exists.
        let text = |path: &Path| {
            path.canonicalize()
                .unwrap_or_else(|_| path.to_owned())
                .to_string_lossy()
                .into_owned()
        };
        let exe = std::env::current_exe().ok()?;
        let home = folder("LOCALAPPDATA")?.join("Ombra");
        let passing: Vec<String> = [
            known(DOWNLOADS),
            known(DESKTOP),
            folder("USERPROFILE").map(|user| user.join("Downloads")),
            folder("USERPROFILE").map(|user| user.join("Desktop")),
            folder("TEMP"),
            folder("TMP"),
        ]
        .into_iter()
        .flatten()
        .map(|path| text(&path))
        .collect();
        let release = RELEASE_NUMBER
            .and_then(|number| number.parse().ok())
            .unwrap_or(0);
        let is_relaunched = std::env::args_os().any(|argument| argument == RELAUNCH_FLAG);
        let installed = installed_release(&home);
        match plan(&text(&exe), &text(&home), &passing, is_relaunched, installed, release) {
            Plan::Stay => Some(false),
            Plan::AtHome => {
                write_release(&home, release);
                Some(false)
            }
            Plan::Move { copy } => {
                let target = if copy {
                    let target = copy_home(&exe, &home, release).ok()?;
                    make_shortcuts(&target);
                    target
                } else {
                    home.join(super::EXE)
                };
                let mut started = std::process::Command::new(&target)
                    .arg(RELAUNCH_FLAG)
                    .arg(std::process::id().to_string())
                    .current_dir(&home)
                    .spawn()
                    .ok()?;
                // It waits for this process to end, so one that has ended already did not start.
                std::thread::sleep(Duration::from_millis(500));
                Some(matches!(started.try_wait(), Ok(None)))
            }
        }
    }

    /// On the desktop and in the Start menu.
    fn make_shortcuts(target: &Path) {
        powershell::leave(
            "$shell = New-Object -ComObject WScript.Shell; \
             foreach ($place in 'Desktop', 'Programs') { \
             $link = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath($place)) 'Ombra.lnk')); \
             $link.TargetPath = $env:OMBRA_EXE; \
             $link.WorkingDirectory = Split-Path $env:OMBRA_EXE; \
             $link.Save() }",
            &[("OMBRA_EXE", &target.to_string_lossy())],
        );
    }

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);

    const DOWNLOADS: Guid = Guid(
        0x374D_E290,
        0x123F,
        0x4565,
        [0x91, 0x64, 0x39, 0xC4, 0x92, 0x5E, 0x46, 0x7B],
    );
    const DESKTOP: Guid = Guid(
        0xB4BF_CC3A,
        0xDB2C,
        0x424C,
        [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41],
    );

    /// Where Windows keeps a folder the person may have moved, to OneDrive or another disk.
    fn known(folder: Guid) -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;

        #[link(name = "shell32")]
        unsafe extern "system" {
            fn SHGetKnownFolderPath(
                folder: *const Guid,
                flags: u32,
                token: *mut (),
                path: *mut *mut u16,
            ) -> i32;
        }
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn CoTaskMemFree(memory: *mut ());
        }

        let mut path = std::ptr::null_mut::<u16>();
        // SAFETY: Windows gives back a text that ends in zero, or null, and it is freed once.
        unsafe {
            let result = SHGetKnownFolderPath(&folder, 0, std::ptr::null_mut(), &mut path);
            let found = (result >= 0 && !path.is_null()).then(|| {
                let length = (0..).take_while(|index| *path.add(*index) != 0).count();
                let units = std::slice::from_raw_parts(path, length);
                PathBuf::from(std::ffi::OsString::from_wide(units))
            });
            CoTaskMemFree(path.cast());
            found
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = r"C:\Users\me\AppData\Local\Ombra";

    fn plan_of(exe: &str, is_relaunched: bool, installed: Option<u64>, release: u64) -> Plan {
        let passing = [
            r"\\?\D:\Scaricati".to_owned(),
            r"C:\Users\me\Desktop".to_owned(),
            r"C:\Users\me\AppData\Local\Temp\".to_owned(),
        ];
        plan(exe, HOME, &passing, is_relaunched, installed, release)
    }

    #[test]
    fn it_moves_only_from_where_a_download_lies() {
        let copy = Plan::Move { copy: true };
        for exe in [
            r"D:\scaricati\Ombra.exe",
            r"\\?\D:\Scaricati\Ombra-Windows\Ombra.exe",
            r"C:\Users\me\Desktop\Ombra (1).exe",
            r"C:\Users\me\AppData\Local\Temp\Temp1_Ombra.zip\Ombra.exe",
        ] {
            assert_eq!(plan_of(exe, false, None, 5), copy, "{exe}");
            // An update started it: it stays, wherever it is.
            assert_eq!(plan_of(exe, true, None, 5), Plan::Stay, "{exe}");
        }
        for exe in [
            r"C:\Users\me\Documents\Ombra\Ombra.exe",
            r"D:\Scaricati vecchi\Ombra.exe",
            r"C:\Program Files\Ombra\Ombra.exe",
        ] {
            assert_eq!(plan_of(exe, false, None, 5), Plan::Stay, "{exe}");
        }
    }

    #[test]
    fn the_installed_one_never_moves_and_is_replaced_only_by_a_newer_one() {
        let home = r"\\?\C:\Users\me\AppData\Local\ombra\Ombra.exe";
        assert_eq!(plan_of(home, false, Some(5), 5), Plan::AtHome);
        assert_eq!(plan_of(home, true, Some(5), 6), Plan::AtHome);
        let exe = r"D:\Scaricati\Ombra.exe";
        assert_eq!(plan_of(exe, false, Some(4), 5), Plan::Move { copy: true });
        for installed in [5, 6] {
            let keep = Plan::Move { copy: false };
            assert_eq!(plan_of(exe, false, Some(installed), 5), keep);
        }
    }

    #[test]
    fn the_copy_says_which_release_it_is() {
        let root = std::env::temp_dir().join(format!("dv-install-{}", std::process::id()));
        let home = root.join("Ombra");
        std::fs::create_dir_all(&root).unwrap();
        let exe = root.join("scaricato.exe");
        std::fs::write(&exe, "one").unwrap();
        assert_eq!(installed_release(&home), None);
        let target = copy_home(&exe, &home, 7).unwrap();
        assert_eq!(installed_release(&home), Some(7));
        std::fs::write(&exe, "two").unwrap();
        copy_home(&exe, &home, 8).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "two");
        assert_eq!(installed_release(&home), Some(8));
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 2);
        std::fs::remove_file(home.join(RELEASE_FILE)).unwrap();
        assert_eq!(installed_release(&home), Some(0));
        std::fs::remove_dir_all(root).unwrap();
    }
}
