// Release builds on Windows are GUI-subsystem apps: no console window behind the UI.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    // Before anything else: a panic in a build with no console is otherwise invisible.
    degenview::install_panic_hook(|message| show_error("Ombra stopped unexpectedly", message));
    // Custom build: started from Downloads, it installs itself and this first copy ends here.
    if degenview::moved_home() {
        return;
    }
    // Custom build: open MetaTrader 5 (with the DegenView bridge) alongside, so prices flow.
    start_metatrader();
    if let Err(error) = degenview::run_gui_with(icloud()) {
        degenview::note_startup(&format!("failed: {error}"));
        show_error("Ombra failed to start", &error.to_string());
        std::process::exit(1);
    }
    #[cfg(target_os = "macos")]
    degenview::close_metatrader();
    // Custom build: MetaTrader 5 closes with DegenView, but start-mt5.sh decides that when it
    // sees this process end: it keeps MetaTrader open while alerts are waiting, so the alert
    // service still gets prices. Calling stop-mt5.sh here closed it even then.
}

/// The CloudKit bridge, in builds that include it. The C functions are declared here, in the
/// binary, rather than in the library: the background alert agent shares the library and must
/// not link CloudKit.
#[cfg(all(target_os = "macos", feature = "icloud"))]
fn icloud() -> Option<std::sync::Arc<dyn degenview::TransportFactory>> {
    use std::ffi::c_void;

    unsafe extern "C" {
        fn dv_sync_abi_version() -> u32;
        fn dv_sync_create(
            config: *const u8,
            len: usize,
            callback: unsafe extern "C" fn(*mut c_void, *const u8, usize),
            user: *mut c_void,
        ) -> *mut c_void;
        fn dv_sync_command(handle: *mut c_void, json: *const u8, len: usize);
        fn dv_sync_destroy(handle: *mut c_void);
    }

    let api = degenview::NativeApi {
        abi_version: dv_sync_abi_version,
        create: dv_sync_create,
        command: dv_sync_command,
        destroy: dv_sync_destroy,
    };
    Some(std::sync::Arc::new(degenview::CloudKitFactory::new(api)))
}

#[cfg(not(all(target_os = "macos", feature = "icloud")))]
fn icloud() -> Option<std::sync::Arc<dyn degenview::TransportFactory>> {
    None
}

/// A GUI-subsystem build has no console, so a startup failure or a panic would vanish; show it in a dialog.
#[cfg(windows)]
fn show_error(title: &str, message: &str) {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(hwnd: *mut (), text: *const u16, caption: *const u16, kind: u32) -> i32;
    }

    eprintln!("Error: {message}");
    let wide = |text: &str| {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<u16>>()
    };
    let text = wide(message);
    let caption = wide(title);
    // MB_OK | MB_ICONERROR
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), 0x10) };
}

#[cfg(not(windows))]
fn show_error(title: &str, message: &str) {
    eprintln!("{title}: {message}");
}

/// Custom build: runs `start-mt5.sh` in the custom-build folder, detached, if it is there. The
/// script itself does nothing when MetaTrader 5 is already running.
fn start_metatrader() {
    run_custom_script("start-mt5.sh");
}

/// Custom build: runs `name` from the custom-build folder, detached, if it is there.
fn run_custom_script(name: &str) {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let script = std::path::Path::new(&home)
        .join("Library/Application Support/DegenView-custom-build")
        .join(name);
    if script.is_file() {
        let _ = std::process::Command::new("/bin/sh")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}
