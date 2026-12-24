//! The signals that ask a program to stop.
#![cfg_attr(any(unix, windows), allow(unsafe_code))]

use std::sync::atomic::{AtomicU32, Ordering};

/// The signal that came, as its place in [`NAMES`] and one more, or 0.
static CAUGHT: AtomicU32 = AtomicU32::new(0);
/// How many more signals are only noted.
static PATIENCE: AtomicU32 = AtomicU32::new(0);

#[cfg(not(windows))]
const NAMES: [&str; 4] = ["SIGHUP", "SIGINT", "SIGQUIT", "SIGTERM"];
/// What a console tells its programs.
#[cfg(windows)]
const NAMES: [&str; 5] = [
    "CTRL_C_EVENT",
    "CTRL_BREAK_EVENT",
    "CTRL_CLOSE_EVENT",
    "CTRL_LOGOFF_EVENT",
    "CTRL_SHUTDOWN_EVENT",
];

/// From now on `patience` signals to interrupt, quit, end or hang up are only
/// noted, so that the program can stop in good order. Then one ends it at once:
/// on Unix one that has come before, and on Windows any.
///
/// A signal that the program was started to ignore, as `nohup` does, stays
/// ignored. Systems other than Unix and Windows end the program as before.
pub(crate) fn note(patience: u32) {
    PATIENCE.store(patience, Ordering::SeqCst);
    #[cfg(any(unix, windows))]
    system::note();
}

/// The name of the signal that has come.
pub(crate) fn caught() -> Option<&'static str> {
    let place = CAUGHT.load(Ordering::SeqCst).checked_sub(1)?;
    NAMES.get(place as usize).copied()
}

/// End the program as the signal that has come does when nobody notes it, so
/// that whoever started it can tell.
pub(crate) fn end() -> ! {
    #[cfg(any(unix, windows))]
    system::end();
    #[cfg(not(any(unix, windows)))]
    std::process::exit(2)
}

#[cfg(unix)]
mod system {
    use super::{CAUGHT, NAMES, PATIENCE};
    use std::ffi::c_int;
    use std::sync::atomic::Ordering;

    // The numbers that every Unix gives these signals, in the order of their
    // names, and the values that it gives the two actions that are not functions.
    const SIGNALS: [c_int; NAMES.len()] = [1, 2, 3, 15];
    const DEFAULT: usize = 0;
    const IGNORE: usize = 1;

    unsafe extern "C" {
        /// `signal` of the C library, with its pointers to functions as numbers.
        fn signal(number: c_int, action: usize) -> usize;
        fn raise(number: c_int) -> c_int;
    }

    extern "C" fn handler(number: c_int) {
        for (place, known) in (1..).zip(SIGNALS) {
            if number == known {
                CAUGHT.store(place, Ordering::SeqCst);
            }
        }
        let left = PATIENCE.load(Ordering::SeqCst).saturating_sub(1);
        PATIENCE.store(left, Ordering::SeqCst);
        if left == 0 {
            // SAFETY: `signal` may be called from a handler, and the number is
            // that of the signal being handled.
            unsafe { signal(number, DEFAULT) };
        }
    }

    pub(super) fn note() {
        for number in SIGNALS {
            // SAFETY: The numbers are those of signals, IGNORE is an action, and
            // `handler` has the type that an action must have. All that it does
            // is allowed in a handler: loads and stores of lock-free atomics,
            // and `signal`.
            unsafe {
                if signal(number, IGNORE) != IGNORE {
                    signal(number, handler as *const () as usize);
                }
            }
        }
    }

    pub(super) fn end() -> ! {
        let place = CAUGHT.load(Ordering::SeqCst) as usize;
        if let Some(number) = SIGNALS.get(place.wrapping_sub(1)) {
            // SAFETY: The number is that of a signal, and DEFAULT is an action.
            unsafe {
                signal(*number, DEFAULT);
                raise(*number);
            }
        }
        // The signal is blocked, or none has come.
        std::process::exit(2)
    }
}

#[cfg(windows)]
mod system {
    use super::{CAUGHT, PATIENCE};
    use std::sync::atomic::Ordering;
    use std::thread;
    use std::time::Duration;

    type Handler = unsafe extern "system" fn(event: u32) -> i32;

    /// The first event after which the program ends whatever its handler says.
    const CTRL_CLOSE_EVENT: u32 = 2;
    /// How a program ends that has no handler.
    const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<Handler>, add: i32) -> i32;
    }

    /// Windows calls this in a thread of its own.
    unsafe extern "system" fn handler(event: u32) -> i32 {
        let patience = PATIENCE.load(Ordering::SeqCst);
        if patience == 0 {
            // The handler that Windows has for every program ends it.
            return 0;
        }
        PATIENCE.store(patience - 1, Ordering::SeqCst);
        CAUGHT.store(event.saturating_add(1), Ordering::SeqCst);
        if event >= CTRL_CLOSE_EVENT {
            // The program ends when this returns, or a few seconds later. It
            // needs that time to stop in good order.
            loop {
                thread::sleep(Duration::from_secs(1));
            }
        }
        1
    }

    pub(super) fn note() {
        // SAFETY: `handler` has the type that a handler must have, and never
        // goes away. When it cannot be added, an event ends the program.
        unsafe { SetConsoleCtrlHandler(Some(handler), 1) };
    }

    pub(super) fn end() -> ! {
        std::process::exit(STATUS_CONTROL_C_EXIT.cast_signed())
    }
}
