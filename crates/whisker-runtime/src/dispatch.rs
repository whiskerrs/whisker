//! Instance-aware background-to-UI dispatch.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::RuntimeWakeHandle;

enum Dispatch {
    Run(Box<dyn FnOnce() + Send + 'static>),
    /// Tasks run before anything posted after it.
    Tasks,
}

struct DispatchState {
    open: bool,
    queue: VecDeque<Dispatch>,
    /// A wake is on its way for what is in `queue`.
    woken: bool,
}

/// Cloneable handle that posts work into one runtime instance.
///
/// Capture this handle while application code is running, move it to a worker
/// or Tokio task, and call [`Self::post`]. The closure runs the next time the
/// Host enters that runtime on its UI thread.
#[derive(Clone)]
pub struct RuntimeDispatcher {
    state: Arc<Mutex<DispatchState>>,
    wake: RuntimeWakeHandle,
}

impl RuntimeDispatcher {
    pub(crate) fn new(wake: RuntimeWakeHandle) -> Self {
        Self {
            state: Arc::new(Mutex::new(DispatchState {
                open: true,
                queue: VecDeque::new(),
                woken: false,
            })),
            wake,
        }
    }

    /// Posts one closure and wakes the owning Host event loop, unless earlier work still waits there.
    ///
    /// Returns `false` and drops the closure if the runtime has already been
    /// unmounted. This makes handles retained by long-lived workers safe to
    /// call after Host teardown.
    pub fn post(&self, callback: impl FnOnce() + Send + 'static) -> bool {
        self.push(Dispatch::Run(Box::new(callback)))
    }

    /// Lets the tasks that are ready now run before what is posted after this.
    pub(crate) fn post_tasks(&self) {
        let is_waiting = matches!(self.lock().queue.back(), Some(Dispatch::Tasks));
        if !is_waiting {
            self.push(Dispatch::Tasks);
        }
    }

    fn lock(&self) -> MutexGuard<'_, DispatchState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn push(&self, dispatch: Dispatch) -> bool {
        let mut state = self.lock();
        if !state.open {
            return false;
        }
        state.queue.push_back(dispatch);
        // One wake for all of it: a sensor on another thread can post faster than the Host wakes.
        let woken = std::mem::replace(&mut state.woken, true);
        drop(state);
        if !woken {
            self.wake.wake();
        }
        true
    }

    fn pop(&self) -> Option<Dispatch> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .queue
            .pop_front()
    }

    /// The number of closures to run now. Anything posted from here on wakes the Host again.
    fn start_draining(&self) -> usize {
        let mut state = self.lock();
        state.woken = false;
        state.queue.len()
    }

    pub(crate) fn pending(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .queue
            .len()
    }

    pub(crate) fn close(&self) {
        let mut state = self.lock();
        state.open = false;
        state.queue.clear();
    }
}

thread_local! {
    static ACTIVE_DISPATCHER: RefCell<Option<RuntimeDispatcher>> = const { RefCell::new(None) };
}

/// Returns the dispatcher for the currently entered runtime instance.
pub fn runtime_dispatcher() -> Option<RuntimeDispatcher> {
    ACTIVE_DISPATCHER.with_borrow(Clone::clone)
}

pub(crate) fn swap_active(dispatcher: &mut Option<RuntimeDispatcher>) {
    ACTIVE_DISPATCHER.with_borrow_mut(|active| std::mem::swap(active, dispatcher));
}

const DISPATCH_CAP: usize = 4096;

/// Drains posted closures for the active instance.
///
/// Host integrations call this only after installing the instance's renderer.
#[doc(hidden)]
pub fn drain_runtime_dispatches() {
    start_dispatches();
}

/// As [`drain_runtime_dispatches`]. Returns the number of closures that wait for the tasks to
/// run, for [`continue_dispatches`].
pub(crate) fn start_dispatches() -> usize {
    // A callback that posts again waits for the next drain, or a self-posting loop would never yield to the Host.
    let pending = runtime_dispatcher().map_or(0, |dispatcher| dispatcher.start_draining());
    let waiting = continue_dispatches(pending.min(DISPATCH_CAP));
    if pending > DISPATCH_CAP {
        eprintln!(
            "whisker-runtime: UI dispatch exceeded {DISPATCH_CAP} callbacks; deferring the remainder"
        );
    }
    waiting
}

pub(crate) fn continue_dispatches(pending: usize) -> usize {
    let Some(dispatcher) = runtime_dispatcher() else {
        return 0;
    };
    // Runs after a panic too.
    struct Rest<'a>(&'a RuntimeDispatcher);
    impl Drop for Rest<'_> {
        fn drop(&mut self) {
            let mut state = self.0.lock();
            if !state.queue.is_empty() && !std::mem::replace(&mut state.woken, true) {
                drop(state);
                self.0.wake.wake();
            }
        }
    }
    let _rest = Rest(&dispatcher);
    for run in 1..=pending {
        match dispatcher.pop() {
            Some(Dispatch::Run(callback)) => crate::window::run_outside(callback),
            Some(Dispatch::Tasks) => return pending - run,
            None => break,
        }
    }
    0
}
