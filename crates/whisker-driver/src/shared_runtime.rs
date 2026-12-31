//! The one runtime of the process, which all windows share.

use std::cell::RefCell;
use std::future::poll_fn;
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::task::{Poll, Waker};

use whisker_runtime::{RuntimeContext, RuntimeDispatcher, RuntimeWakeHandle, runtime_dispatcher};

use crate::host_loop;

// Never dropped, because the cleanup of the runtime calls the Host, which may be gone when the
// thread ends.
thread_local!(static RUNTIME: RefCell<Option<ManuallyDrop<Rc<RuntimeContext>>>> =
    const { RefCell::new(None) });

/// That of [`RUNTIME`], for other threads.
static DISPATCHER: Mutex<Option<RuntimeDispatcher>> = Mutex::new(None);

fn set_dispatcher(dispatcher: Option<RuntimeDispatcher>) {
    *DISPATCHER.lock().unwrap_or_else(PoisonError::into_inner) = dispatcher;
}

/// Posts to the shared runtime from any thread. `None` before it exists.
pub fn shared_dispatcher() -> Option<RuntimeDispatcher> {
    let dispatcher = DISPATCHER.lock().unwrap_or_else(PoisonError::into_inner);
    dispatcher.clone()
}

/// The runtime of this process. Whoever needs it first creates it, on the UI thread and after an
/// event loop was connected.
pub fn shared_runtime() -> Rc<RuntimeContext> {
    if let Some(runtime) = RUNTIME.with_borrow(|runtime| runtime.as_deref().cloned()) {
        return runtime;
    }
    let runtime = start();
    set_dispatcher(runtime.enter(runtime_dispatcher));
    RUNTIME.set(Some(ManuallyDrop::new(runtime.clone())));
    runtime
}

/// Ends the runtime with everything in it. The next [`shared_runtime`] creates a new one.
pub fn end_shared_runtime() {
    if let Some(runtime) = RUNTIME.take() {
        set_dispatcher(None);
        runtime.shutdown();
    }
}

/// Like [`end_shared_runtime`], but after the current work when Rust is running. For the Host.
pub extern "C" fn end_after_current_work() {
    let runtime = RUNTIME.with_borrow(|runtime| runtime.as_deref().cloned());
    match runtime {
        Some(runtime) if runtime.is_entered() => runtime.after_leaving(end_shared_runtime),
        _ => end_shared_runtime(),
    }
}

fn start() -> Rc<RuntimeContext> {
    let waker = Arc::new(OnceLock::<Waker>::new());
    let event_loop = waker.clone();
    let runtime = Rc::new(RuntimeContext::shared(RuntimeWakeHandle::new(move || {
        if let Some(waker) = event_loop.get() {
            waker.wake_by_ref();
        }
    })));
    crate::ffi_app::connect(&runtime);
    let driven = Rc::downgrade(&runtime);
    let driver = host_loop::spawn(Box::pin(poll_fn(move |context| {
        let Some(runtime) = driven.upgrade().filter(|runtime| !runtime.is_shut_down()) else {
            return Poll::Ready(());
        };
        if runtime.is_entered() {
            let waker = context.waker().clone();
            runtime.after_leaving(move || waker.wake());
        } else {
            runtime.drive_without_window();
        }
        Poll::Pending
    })));
    let _ = waker.set(driver);
    runtime
}
