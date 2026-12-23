//! Custom build: the questions to Windows that only its own PowerShell answers simply.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `script`, without a window. What it works on goes in `values`, which it reads as `$env:NAME`:
/// a path is never part of the script itself. Windows' own program by its full path, so nothing
/// that lies beside this app is run in its place.
fn command(script: &str, values: &[(&str, &str)]) -> Command {
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut command = Command::new(windows.join("System32\\WindowsPowerShell\\v1.0\\powershell.exe"));
    command
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; {script}; exit 0"
        ))
        .envs(values.iter().copied())
        // Another PowerShell's modules, when the app was started from one, do not load in this one.
        .env_remove("PSModulePath")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// What `script` prints. None when it could not run.
pub fn ask(script: &str, values: &[(&str, &str)]) -> Option<String> {
    let output = command(script, values).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Starts `script` and does not wait for it: it goes on when this app ends.
pub fn leave(script: &str, values: &[(&str, &str)]) {
    let _ = command(script, values).stdout(Stdio::null()).spawn();
}
