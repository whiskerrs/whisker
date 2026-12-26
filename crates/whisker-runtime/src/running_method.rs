//! Names the module method that keeps a frame waiting, in debug builds.

use std::cell::RefCell;

struct Running {
    name: String,
    reported: bool,
}

thread_local!(static RUNNING: RefCell<Vec<Running>> = const { RefCell::new(Vec::new()) });

/// Calls a synchronous module method.
#[inline]
pub(crate) fn calling<R>(name: impl FnOnce() -> String, method: impl FnOnce() -> R) -> R {
    struct Return;
    impl Drop for Return {
        fn drop(&mut self) {
            RUNNING.with_borrow_mut(Vec::pop);
        }
    }

    if !cfg!(debug_assertions) {
        return method();
    }
    let running = Running {
        name: name(),
        reported: false,
    };
    RUNNING.with_borrow_mut(|methods| methods.push(running));
    let _return = Return;
    method()
}

/// The message for a frame that has to wait, once per call of a method.
pub(crate) fn held_frame_message() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    RUNNING.with_borrow_mut(|methods| {
        let method = methods.last_mut()?;
        if std::mem::replace(&mut method.reported, true) {
            return None;
        }
        Some(format!(
            "Whisker cannot draw until the module method `{}` returns, because it runs an event \
             loop. A method that waits, for example for a dialog, should be an `async fn`.",
            method.name
        ))
    })
}
