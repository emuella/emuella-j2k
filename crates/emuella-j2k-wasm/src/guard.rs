//! What happens when a call does not come back.
//!
//! A Rust panic, a failed allocation and an exhausted stack all end in a
//! WebAssembly trap, which leaves the call's frames without running their
//! destructors. The module's memory is then in an unknown state, so no later
//! call may use it. `run` lets JavaScript catch the trap, turns it into an
//! `InternalError`, and refuses every later call.

use std::cell::{Cell, RefCell};
use std::sync::Once;

use js_sys::Array;
use wasm_bindgen::prelude::*;

use crate::errors::{internal, stopped_by};

thread_local! {
    /// Whether codec work is running. It stays set after a trap.
    static RUNNING: Cell<bool> = const { Cell::new(false) };
    /// The message of the last panic.
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Reflect, js_name = apply, catch)]
    fn apply(work: &mut dyn FnMut(), this: &JsValue, arguments: &Array)
    -> Result<JsValue, JsValue>;
}

/// Keep the message of a panic, which the trap that follows does not carry.
fn keep_panic_messages() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|panic| {
            let message = panic.to_string();
            PANIC.with(|slot| {
                if let Ok(mut slot) = slot.try_borrow_mut() {
                    *slot = Some(message);
                }
            });
        }));
    });
}

/// Refuse to continue in a module that an earlier call left in an unknown
/// state.
pub(crate) fn check() -> Result<(), JsValue> {
    if RUNNING.get() {
        return Err(internal(
            "an earlier call stopped inside the module: load a new instance",
        ));
    }
    Ok(())
}

/// Run `work`, which must not call code of the caller's.
pub(crate) fn run<T>(work: impl FnOnce() -> Result<T, JsValue>) -> Result<T, JsValue> {
    check()?;
    keep_panic_messages();
    let mut work = Some(work);
    let mut result = None;
    RUNNING.set(true);
    let ran = apply(
        &mut || result = work.take().map(|work| work()),
        &JsValue::UNDEFINED,
        &Array::new(),
    );
    match (ran, result) {
        (Ok(_), Some(result)) => {
            RUNNING.set(false);
            result
        }
        (Ok(_), None) => Err(internal("the codec work did not run")),
        (Err(cause), _) => {
            let panic = PANIC.with(|slot| slot.try_borrow_mut().ok()?.take());
            let reason = panic.as_deref().unwrap_or("out of memory or stack");
            Err(stopped_by(
                &format!("the module stopped, load a new instance: {reason}"),
                &cause,
            ))
        }
    }
}
