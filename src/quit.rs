//! Notice when the terminal is closed, so the client can still leave its own search.
use std::sync::atomic::{AtomicBool, Ordering};

static CLOSED: AtomicBool = AtomicBool::new(false);

pub fn requested() -> bool {
    CLOSED.load(Ordering::Relaxed)
}

#[cfg(unix)]
pub fn watch() {
    use signal_hook::{consts::*, low_level};
    for signal in [SIGHUP, SIGTERM] {
        // SAFETY: the handler only touches an atomic and calls raise, both
        // async-signal-safe. Crossterm turns SIGWINCH into an event, which
        // wakes the main loop at once instead of at its next timeout.
        let _ = unsafe {
            low_level::register(signal, || {
                CLOSED.store(true, Ordering::Relaxed);
                let _ = low_level::raise(SIGWINCH);
            })
        };
    }
}

#[cfg(windows)]
pub fn watch() {
    use windows_sys::Win32::System::Console::{
        CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT, SetConsoleCtrlHandler,
    };
    use windows_sys::core::BOOL;
    unsafe extern "system" fn handler(event: u32) -> BOOL {
        if !matches!(
            event,
            CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT
        ) {
            return 0;
        }
        CLOSED.store(true, Ordering::Relaxed);
        // Windows ends the process when this returns, or after about five
        // seconds. The main thread normally exits first. It wakes at least
        // once a second while searching.
        std::thread::sleep(std::time::Duration::from_millis(4500));
        1
    }
    // SAFETY: the handler is a static function and only touches an atomic.
    unsafe {
        SetConsoleCtrlHandler(Some(handler), 1);
    }
}
