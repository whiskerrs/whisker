//! Instance-scoped state entered on a Host-owned UI thread.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::dispatch::RuntimeDispatcher;
use crate::reactive::runtime::ReactiveRuntime;
use crate::runtime_wake::{Drivers, RuntimeWakeHandle};
use crate::task::TaskState;
use crate::view::renderer::ViewRuntimeState;
use crate::{dispatch, reactive, runtime_wake, task, view, window};

struct ContextState {
    reactive: ReactiveRuntime,
    view: ViewRuntimeState,
    tasks: TaskState,
    pending_mounts: reactive::component::PendingMounts,
    wake: Option<RuntimeWakeHandle>,
    dispatcher: Option<RuntimeDispatcher>,
}

impl ContextState {
    fn new(wake: RuntimeWakeHandle) -> Self {
        let dispatcher = RuntimeDispatcher::new(wake.clone());
        Self {
            reactive: ReactiveRuntime::new(),
            view: ViewRuntimeState::new(),
            tasks: TaskState::new(),
            pending_mounts: Vec::new(),
            wake: Some(wake),
            dispatcher: Some(dispatcher),
        }
    }

    fn swap_active(&mut self) {
        reactive::swap_runtime(&mut self.reactive);
        view::renderer::swap_runtime_state(&mut self.view);
        reactive::component::swap_pending_mounts(&mut self.pending_mounts);
        task::swap_state(&mut self.tasks);
        runtime_wake::swap_active_wake(&mut self.wake);
        dispatch::swap_active(&mut self.dispatcher);
    }
}

/// Isolated single-threaded state for one Whisker runtime, which its windows share.
///
/// A context owns reactive nodes, view bookkeeping, local async tasks,
/// animation state, and typed subsystem-local state while the Host is not
/// executing it. [`Self::enter`] moves that state into the current UI thread
/// for one short event or frame and restores the previous context even if
/// application code panics.
pub struct RuntimeContext {
    inner: Rc<ContextInner>,
    drivers: Option<Drivers>,
}

struct ContextInner {
    state: RefCell<ContextState>,
    entered: Cell<bool>,
    closed: Cell<bool>,
    waiting: RefCell<Vec<Box<dyn FnOnce()>>>,
}

thread_local! {
    static ACTIVE_CONTEXT: RefCell<Option<Weak<ContextInner>>> = const { RefCell::new(None) };
}

/// A [`RuntimeContext`] that may have been dropped, for native callbacks that arrive outside it.
#[doc(hidden)]
#[derive(Clone)]
pub struct WeakRuntimeContext(Weak<ContextInner>);

impl WeakRuntimeContext {
    /// Runs `f` inside the context, or directly when it is already entered. Returns `None` once the
    /// context is gone or shut down.
    pub fn enter<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        let inner = self.0.upgrade()?;
        if inner.closed.get() {
            return None;
        }
        if inner.entered.get() {
            return Some(f());
        }
        Some(ContextInner::enter(&inner, f))
    }
}

/// The context currently entered on this thread.
#[doc(hidden)]
pub fn current_runtime_context() -> Option<WeakRuntimeContext> {
    ACTIVE_CONTEXT.with_borrow(|active| active.clone().map(WeakRuntimeContext))
}

/// Whether a context is entered on this thread.
pub(crate) fn is_active() -> bool {
    ACTIVE_CONTEXT.with_borrow(Option::is_some)
}

/// Runs `work` once the context entered on this thread has been left.
pub(crate) fn after_leaving(work: impl FnOnce() + 'static) {
    let active = ACTIVE_CONTEXT.with_borrow(|active| active.as_ref().and_then(Weak::upgrade));
    let active = active.expect("a context is entered");
    active.waiting.borrow_mut().push(Box::new(work));
}

impl ContextInner {
    fn enter<R>(this: &Rc<Self>, f: impl FnOnce() -> R) -> R {
        assert!(
            !this.closed.get(),
            "Whisker RuntimeContext cannot be entered after shutdown"
        );
        assert!(
            !this.entered.replace(true),
            "Whisker RuntimeContext cannot be entered re-entrantly"
        );
        this.state.borrow_mut().swap_active();
        let previous = ACTIVE_CONTEXT.with_borrow_mut(|active| active.replace(Rc::downgrade(this)));

        struct Restore<'a>(&'a ContextInner, Option<Weak<ContextInner>>);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                window::finish_changes();
                ACTIVE_CONTEXT.with_borrow_mut(|active| *active = self.1.take());
                self.0.state.borrow_mut().swap_active();
                self.0.entered.set(false);
            }
        }

        let restore = Restore(this, previous);
        let result = f();
        drop(restore);
        for work in this.waiting.take() {
            work();
        }
        result
    }
}

impl RuntimeContext {
    /// Creates an isolated context connected to one any-thread Host wake-up.
    pub fn new(wake: RuntimeWakeHandle) -> Self {
        Self::create(wake, None)
    }

    /// Creates a context for windows that come and go. The Host of a window on screen drives it.
    /// While there is none, `event_loop` has to call [`Self::drive_without_window`].
    #[doc(hidden)]
    pub fn shared(event_loop: RuntimeWakeHandle) -> Self {
        let drivers = Drivers::new(event_loop);
        Self::create(RuntimeWakeHandle::new(drivers.clone()), Some(drivers))
    }

    fn create(wake: RuntimeWakeHandle, drivers: Option<Drivers>) -> Self {
        Self {
            drivers,
            inner: Rc::new(ContextInner {
                state: RefCell::new(ContextState::new(wake)),
                entered: Cell::new(false),
                closed: Cell::new(false),
                waiting: RefCell::default(),
            }),
        }
    }

    /// Runs one non-reentrant unit of UI work in this context.
    pub fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        ContextInner::enter(&self.inner, f)
    }

    /// As [`Self::enter`], or directly when the context is already entered.
    pub(crate) fn enter_or_stay<R>(&self, f: impl FnOnce() -> R) -> R {
        if self.is_entered() {
            f()
        } else {
            self.enter(f)
        }
    }

    pub(crate) fn drivers(&self) -> Option<&Drivers> {
        self.drivers.as_ref()
    }

    /// Runs posted closures, tasks, and effects. Animations wait for the frame of a window.
    #[doc(hidden)]
    pub fn drive_without_window(&self) {
        self.enter(|| {
            window::run_outside(|| {
                crate::runtime_instance::run_tasks(dispatch::start_dispatches());
                reactive::flush_mounts();
            });
        });
    }

    /// How many windows are open.
    #[doc(hidden)]
    pub fn windows(&self) -> usize {
        self.enter_or_stay(|| reactive::with_runtime(|rt| rt.windows.len()))
    }

    /// Returns whether this context is already executing on the current UI lane.
    pub fn is_entered(&self) -> bool {
        self.inner.entered.get()
    }

    #[doc(hidden)]
    pub fn is_shut_down(&self) -> bool {
        self.inner.closed.get()
    }

    /// Runs `work` once the context that is entered now has been left.
    #[doc(hidden)]
    pub fn after_leaving(&self, work: impl FnOnce() + 'static) {
        debug_assert!(self.is_entered());
        self.inner.waiting.borrow_mut().push(Box::new(work));
    }

    /// Drops all instance-owned work and closes externally retained dispatchers.
    ///
    /// The Host calls this after disposing the application owner during
    /// permanent unmount. The context cannot be entered again afterwards.
    pub fn shutdown(&self) {
        assert!(
            !self.inner.entered.get(),
            "Whisker RuntimeContext cannot shut down while entered"
        );
        if self.inner.closed.get() {
            return;
        }
        self.enter(|| {
            crate::reactive::with_runtime(|rt| rt.shutting_down = true);
            if let Some(dispatcher) = crate::runtime_dispatcher() {
                dispatcher.close();
            }
            window::shut_down();
        });
        self.inner.closed.set(true);
        let mut state = self.inner.state.borrow_mut();
        state.view = ViewRuntimeState::new();
        state.reactive = ReactiveRuntime::new();
        state.pending_mounts = Vec::new();
    }
}

impl Drop for RuntimeContext {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::reactive::{RwSignal, effect};
    use crate::task::{run_until_stalled, spawn_local};

    fn context() -> RuntimeContext {
        RuntimeContext::new(RuntimeWakeHandle::new(|| {}))
    }

    #[test]
    fn reactive_arenas_are_isolated_on_one_thread() {
        let first = context();
        let second = context();

        let first_signal = first.enter(|| RwSignal::new(10));
        let second_signal = second.enter(|| RwSignal::new(20));

        assert_eq!(first.enter(|| first_signal.get()), 10);
        assert_eq!(second.enter(|| second_signal.get()), 20);

        first.enter(|| first_signal.set(11));
        assert_eq!(first.enter(|| first_signal.get()), 11);
        assert_eq!(second.enter(|| second_signal.get()), 20);
    }

    #[test]
    fn local_task_pools_are_isolated_on_one_thread() {
        let first = context();
        let second = context();
        let first_runs = Rc::new(Cell::new(0));
        let second_runs = Rc::new(Cell::new(0));

        first.enter(|| {
            let runs = Rc::clone(&first_runs);
            spawn_local(async move { runs.set(runs.get() + 1) });
        });
        second.enter(|| {
            let runs = Rc::clone(&second_runs);
            spawn_local(async move { runs.set(runs.get() + 1) });
        });

        first.enter(run_until_stalled);
        assert_eq!(first_runs.get(), 1);
        assert_eq!(second_runs.get(), 0);
        second.enter(run_until_stalled);
        assert_eq!(second_runs.get(), 1);
    }

    #[test]
    fn scheduled_effect_wakes_only_its_context() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let wakes = Arc::new(AtomicUsize::new(0));
        let wake_count = Arc::clone(&wakes);
        let context = RuntimeContext::new(RuntimeWakeHandle::new(move || {
            wake_count.fetch_add(1, Ordering::SeqCst);
        }));

        let signal = context.enter(|| {
            let signal = RwSignal::new(0);
            effect(move || {
                let _ = signal.get();
            });
            signal
        });
        let before = wakes.load(Ordering::SeqCst);
        context.enter(|| signal.set(1));

        assert_eq!(wakes.load(Ordering::SeqCst), before + 1);
    }

    #[test]
    fn dispatcher_marshals_worker_closure_into_owning_context() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let wakes = Arc::new(AtomicUsize::new(0));
        let wake_count = Arc::clone(&wakes);
        let context = RuntimeContext::new(RuntimeWakeHandle::new(move || {
            wake_count.fetch_add(1, Ordering::SeqCst);
        }));
        let (signal, dispatcher) = context.enter(|| {
            (
                RwSignal::new(0),
                crate::runtime_dispatcher().expect("active dispatcher"),
            )
        });

        std::thread::spawn(move || dispatcher.post(move || signal.set(7)))
            .join()
            .unwrap();
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        assert_eq!(
            context.enter(|| {
                crate::dispatch::drain_runtime_dispatches();
                signal.get()
            }),
            7
        );
    }

    #[test]
    fn writing_a_signal_off_its_thread_panics() {
        let signal = context().enter(|| RwSignal::new(0));
        let write = |f: fn(RwSignal<i32>)| std::thread::spawn(move || f(signal)).join();

        assert!(write(|signal| signal.set(1)).is_err());
        assert!(write(|signal| signal.update(|value| *value = 1)).is_err());
        assert!(write(|signal| signal.update_untracked(|value| *value = 1)).is_err());
        assert!(write(|signal| assert!(!signal.try_set(1))).is_ok());
    }

    #[test]
    fn writing_a_disposed_signal_in_its_context_does_nothing() {
        let context = context();
        let signal = context.enter(|| {
            let owner = crate::reactive::Owner::new(None);
            let signal = owner.with(|| RwSignal::new(0));
            owner.dispose();
            signal
        });

        context.enter(|| {
            signal.set(1);
            assert!(signal.is_disposed());
        });
    }

    #[test]
    fn a_self_posting_dispatch_runs_once_per_drain() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        fn post_again(dispatcher: crate::RuntimeDispatcher, runs: Arc<AtomicUsize>) {
            let next = dispatcher.clone();
            dispatcher.post(move || {
                runs.fetch_add(1, Ordering::SeqCst);
                post_again(next, runs);
            });
        }

        let context = context();
        let runs = Arc::new(AtomicUsize::new(0));
        let dispatcher = context.enter(|| crate::runtime_dispatcher().unwrap());
        post_again(dispatcher, Arc::clone(&runs));

        context.enter(crate::dispatch::drain_runtime_dispatches);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        context.enter(crate::dispatch::drain_runtime_dispatches);
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn shutdown_rejects_work_from_retained_dispatchers() {
        let context = context();
        let dispatcher = context.enter(|| crate::runtime_dispatcher().unwrap());

        context.shutdown();

        assert!(!dispatcher.post(|| panic!("closed callback must be dropped")));
    }

    #[test]
    fn typed_subsystem_state_is_isolated_and_restored_after_panic() {
        #[derive(Default)]
        struct Counter(usize);

        let first = context();
        let second = context();
        first.enter(|| crate::runtime_local::state::<Counter>().borrow_mut().0 = 1);
        second.enter(|| crate::runtime_local::state::<Counter>().borrow_mut().0 = 2);

        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            first.enter(|| panic!("restore runtime-local state"));
        }));
        assert!(panic.is_err());
        assert_eq!(
            first.enter(|| crate::runtime_local::state::<Counter>().borrow().0),
            1
        );
        assert_eq!(
            second.enter(|| crate::runtime_local::state::<Counter>().borrow().0),
            2
        );
    }
}
