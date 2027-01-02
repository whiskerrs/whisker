//! Async tasks, shaped after `tokio::task`.
//!
//! Whisker runs UI on a Host-owned UI thread. To let user code write plain
//! `async fn` without pulling in Tokio, each [`RuntimeContext`](crate::RuntimeContext)
//! owns a [`futures_executor::LocalPool`] that is activated and polled
//! cooperatively from the Host's frame callback.
//!
//! - [`spawn_local`] queues a future for execution on the next runtime drive.
//! - [`spawn_blocking`] runs a *synchronous* closure on a worker thread, for
//!   sync IO (`ureq`, filesystem, …) and long computations.
//! - Both return a [`JoinHandle`], which gives the task's output when awaited
//!   and a [`JoinError`] when the task was cancelled or panicked.
//! - [`run_until_stalled`] (crate-internal) drains pending tasks
//!   until they're all blocked on something. `RuntimeInstance` calls this
//!   between reactive flushes.
//!
//! Waiting is [`crate::time::sleep`].
//!
//! ## Threading model
//!
//! The local pool is single-threaded and active only while its runtime context
//! is entered, so spawned futures need not be `Send`. The `Waker` side is
//! `Send + Sync`: it captures the instance's any-thread Host wake handle and
//! never polls UI code on the waking thread.

#[cfg(not(target_arch = "wasm32"))]
mod blocking;
mod join;

#[cfg(not(target_arch = "wasm32"))]
pub use blocking::spawn_blocking;
pub use join::{JoinError, JoinHandle};

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures_executor::{LocalPool, LocalSpawner};
use futures_util::future::{AbortHandle, Abortable};
use futures_util::task::{ArcWake, LocalSpawnExt, waker_ref};

thread_local! {
    static TASKS: RefCell<TaskState> = RefCell::new(TaskState::new());
}

pub(crate) struct TaskState {
    // Kept behind its own RefCell so polling the pool does not mutably
    // borrow the whole TaskState. A running task may legitimately call
    // `spawn_local`; that only needs the independent spawner.
    pool: RefCell<LocalPool>,
    spawner: LocalSpawner,
}

impl TaskState {
    pub(crate) fn new() -> Self {
        let pool = LocalPool::new();
        let spawner = pool.spawner();
        Self {
            pool: RefCell::new(pool),
            spawner,
        }
    }
}

pub(crate) fn swap_state(state: &mut TaskState) {
    TASKS.with_borrow_mut(|active| std::mem::swap(active, state));
}

/// The "request a main-loop drive" hook invoked by a task's [`Waker`]
/// when it is woken from ANY thread.
///
/// # Why this exists
///
/// `LocalPool`'s built-in waker only re-queues the task into the pool's
/// ready-queue; it does not poke the native main loop. The pool is
/// re-polled only from the driver's `tick_frame` →
/// [`run_until_stalled`], so a task awaiting a future that completes on
/// a FOREIGN thread (a tokio runtime thread, a `std::thread` worker)
/// would be re-queued and never re-polled — hanging for as long as
/// vsync stays parked. Every spawned future is therefore polled through
/// a [`DriveWaker`] that forwards to the pool's inner waker AND calls
/// this hook.
///
/// In production the hook is [`request_main_loop_drive`]. Tests can
/// override it via [`set_drive_hook`] to observe wakes without a full
/// main-loop harness.
type DriveHook = fn();

static DRIVE_HOOK: std::sync::Mutex<DriveHook> = std::sync::Mutex::new(request_main_loop_drive);

/// Production drive hook: ask the host to run another drive of the
/// runtime (which calls [`run_until_stalled`]).
///
/// The Host callback is any-thread-safe and coalesces the request onto its UI
/// event loop. The re-queued task is picked up by the in-flight drain or the
/// next scheduled frame.
fn request_main_loop_drive() {
    crate::runtime_wake::wake_runtime();
}

/// Install a custom drive hook. Returns the previous hook so callers
/// (tests) can restore it.
#[doc(hidden)]
pub fn set_drive_hook(hook: DriveHook) -> DriveHook {
    let mut guard = DRIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::replace(&mut *guard, hook)
}

fn invoke_drive_hook() {
    let hook = *DRIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner());
    hook();
}

/// A `Waker` that bridges a foreign-thread wake to Whisker's main
/// loop.
///
/// Holds the pool's own inner `Waker` for the task, so waking still
/// re-queues it into `LocalPool`'s ready-queue and the stock
/// same-thread / self-wake behaviour is preserved; then calls the drive
/// hook so the main loop actually re-polls. Safe from any thread — the
/// inner waker is `Send + Sync` and the Host wake contract is any-thread-safe.
struct DriveWaker {
    inner: std::task::Waker,
    wake: Option<crate::runtime_wake::RuntimeWakeHandle>,
}

impl ArcWake for DriveWaker {
    fn wake_by_ref(arc_self: &Arc<Self>) {
        arc_self.inner.wake_by_ref();
        if let Some(wake) = &arc_self.wake {
            wake.wake();
        } else {
            invoke_drive_hook();
        }
    }
}

/// Wraps a spawned future so that it is always polled with a
/// [`DriveWaker`]-composed `Context`.
///
/// `LocalPool` polls this wrapper with ITS waker (`cx.waker()`); the
/// user future is polled with a `DriveWaker` built around that one, so
/// whatever waker the user future stashes — and later wakes, possibly
/// from a foreign thread — is the drive-bridging one rather than the
/// bare pool waker.
struct DriveBridged<F: 'static> {
    future: crate::lifetime::Scoped<TaskFuture<F>>,
}

struct TaskFuture<F> {
    future: Pin<Box<F>>,
    wake_on_cancel: Option<std::task::Waker>,
}

impl<F> Drop for TaskFuture<F> {
    fn drop(&mut self) {
        if let Some(waker) = self.wake_on_cancel.take() {
            waker.wake();
        }
    }
}

impl<F: Future<Output = ()> + 'static> Future for DriveBridged<F> {
    type Output = ();
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let drive_waker = Arc::new(DriveWaker {
            inner: cx.waker().clone(),
            wake: crate::runtime_wake::current_wake_handle(),
        });
        let waker = waker_ref(&drive_waker);
        let mut cx = Context::from_waker(&waker);
        self.future
            .with_mut(|task| {
                task.wake_on_cancel = Some(cx.waker().clone());
                let result = task.future.as_mut().poll(&mut cx);
                if result.is_ready() {
                    task.wake_on_cancel = None;
                }
                result
            })
            .unwrap_or(Poll::Ready(()))
    }
}

/// Spawns a future on the UI thread
///
/// The future is polled by the runtime the call was made in, so it may hold
/// `!Send` state such as signals and element handles. It starts on the next
/// drive, not inside this call, and runs whether or not the returned
/// [`JoinHandle`] is kept: dropping the handle detaches the task.
///
/// The task belongs to the current Owner. When that Owner is disposed, for
/// example because its component unmounts, the task is dropped at its current
/// `.await` and its handle gives a cancelled [`JoinError`].
///
/// # Example
///
/// ```ignore
/// let handle = whisker::task::spawn_local(async move {
///     let profile = fetch_profile(id).await;
///     name.set(profile.name.clone());
///     profile
/// });
/// // Later, from another task:
/// let profile = handle.await?;
/// ```
///
/// # Panics
///
/// Panics outside an entered Runtime, during shutdown, or when the current Owner is closing.
///
/// A panic inside the task goes to the nearest error boundary, which cancels
/// the task; without a boundary it unwinds into the Host.
pub fn spawn_local<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + 'static,
    F::Output: 'static,
{
    let (abort, registration) = AbortHandle::new_pair();
    let (handle, completion) = join::pair(Some(abort));
    let _ = spawn_cancelable(async move {
        if let Ok(output) = Abortable::new(future, registration).await {
            completion.finish(Ok(output));
        }
    });
    handle
}

pub(crate) fn spawn_cancelable<F>(future: F) -> crate::lifetime::Cancellation
where
    F: Future<Output = ()> + 'static,
{
    crate::reactive::error::invariant!(
        crate::runtime_dispatcher().is_some(),
        "spawn_local requires an entered Runtime"
    );
    let future = crate::lifetime::Scoped::new(TaskFuture {
        future: Box::pin(future),
        wake_on_cancel: None,
    });
    let cancellation = future.cancellation();
    TASKS.with(|tasks| {
        tasks
            .borrow()
            .spawner
            .spawn_local(DriveBridged { future })
            .expect("whisker tasks: local pool is shut down");
    });
    crate::runtime_wake::wake_runtime();
    cancellation
}

/// Drain pending tasks until they're all pending on external events.
///
/// The driver's tick callback wires this in alongside the reactive
/// flush. Calling it from user code is OK but pointless — the
/// runtime already drives it every tick.
pub fn run_until_stalled() {
    TASKS.with(|tasks| {
        tasks.borrow().pool.borrow_mut().run_until_stalled();
    });
}

/// (Test only) reset the executor — drops all queued tasks. Use
/// between unit tests that exercise the pool so leftover work
/// doesn't bleed across.
#[doc(hidden)]
pub fn __reset_for_tests() {
    clear();
}

pub(crate) fn clear() {
    let removed = TASKS.with_borrow_mut(|tasks| std::mem::replace(tasks, TaskState::new()));
    drop(removed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::MutexGuard;

    fn lock<'a>() -> MutexGuard<'a, ()> {
        crate::runtime_wake::host_test_lock()
    }

    fn reset_all() {
        __reset_for_tests();
        crate::runtime_wake::__reset_for_tests();
    }

    #[test]
    fn spawn_local_does_not_block_poll_at_call_time() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            let _g = lock();
            reset_all();
            let flag = Rc::new(Cell::new(false));
            let f = flag.clone();
            spawn_local(async move {
                f.set(true);
            });
            assert!(!flag.get(), "spawn should not poll synchronously");
            run_until_stalled();
            assert!(flag.get(), "tick should drive the task to completion");
        });
    }

    #[test]
    fn run_until_stalled_drains_multiple_independent_tasks() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            let _g = lock();
            reset_all();
            let counter = Rc::new(Cell::new(0));
            for _ in 0..5 {
                let c = counter.clone();
                spawn_local(async move {
                    c.set(c.get() + 1);
                });
            }
            run_until_stalled();
            assert_eq!(counter.get(), 5);
        });
    }

    #[test]
    fn running_task_can_spawn_another_local_task() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            let _g = lock();
            reset_all();
            let phase = Rc::new(Cell::new(0));
            let outer_phase = phase.clone();
            spawn_local(async move {
                outer_phase.set(1);
                let inner_phase = outer_phase.clone();
                spawn_local(async move {
                    inner_phase.set(2);
                });
            });

            run_until_stalled();

            assert_eq!(phase.get(), 2);
        });
    }

    /// Future that returns Pending on its first poll (re-waking
    /// itself), Ready on the second.
    struct Yielder {
        phase: Rc<Cell<i32>>,
        polled_once: bool,
    }
    impl Future for Yielder {
        type Output = ();
        fn poll(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<()> {
            if !self.polled_once {
                self.polled_once = true;
                self.phase.set(1);
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            } else {
                self.phase.set(2);
                std::task::Poll::Ready(())
            }
        }
    }

    #[test]
    fn run_until_stalled_resumes_self_woken_tasks_within_one_call() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            let _g = lock();
            reset_all();
            let phase = Rc::new(Cell::new(0));
            let phase_for_task = phase.clone();
            spawn_local(async move {
                Yielder {
                    phase: phase_for_task,
                    polled_once: false,
                }
                .await;
            });
            run_until_stalled();
            assert_eq!(phase.get(), 2);
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn spawn_blocking_resumes_the_awaiting_task_through_its_runtime_wake() {
        let _g = lock();
        let (requested, drive) = std::sync::mpsc::channel();
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(move || {
            let _ = requested.send(());
        }));
        let got = Rc::new(Cell::new(None));
        runtime.enter(|| {
            let got = got.clone();
            spawn_local(async move {
                got.set(spawn_blocking(|| 42_i32).await.ok());
            });
            run_until_stalled();
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while got.get().is_none() {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            drive.recv_timeout(left).expect("runtime wake");
            runtime.enter(run_until_stalled);
        }
        assert_eq!(got.get(), Some(42));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn spawn_blocking_runs_without_a_runtime() {
        let handle = spawn_blocking(|| std::thread::current().name().map(str::to_owned));
        let name = futures_executor::block_on(handle).unwrap().unwrap();
        assert!(name.starts_with("whisker-blocking-"), "{name}");
    }

    fn in_runtime(test: impl FnOnce()) {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            let _g = lock();
            reset_all();
            test();
        });
    }

    /// Awaits `handle` in its own task and returns where the result lands.
    fn joined<T: 'static>(handle: JoinHandle<T>) -> Rc<RefCell<Option<Result<T, JoinError>>>> {
        let slot = Rc::new(RefCell::new(None));
        let landed = slot.clone();
        spawn_local(async move {
            *landed.borrow_mut() = Some(handle.await);
        });
        slot
    }

    struct SetOnDrop(Rc<Cell<bool>>);
    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    #[test]
    fn a_join_handle_gives_the_task_output() {
        in_runtime(|| {
            let handle = spawn_local(async { Rc::new(7) });
            assert!(!handle.is_finished());
            run_until_stalled();
            assert!(handle.is_finished());
            let result = joined(handle);
            run_until_stalled();
            assert_eq!(result.borrow_mut().take().unwrap().ok(), Some(Rc::new(7)));
        });
    }

    #[test]
    fn a_task_waiting_on_a_join_handle_resumes_when_the_task_finishes() {
        in_runtime(|| {
            let (release, released) = futures_channel::oneshot::channel::<u32>();
            let handle = spawn_local(async move { released.await.unwrap() + 1 });
            let result = joined(handle);
            run_until_stalled();
            assert!(result.borrow().is_none());
            release.send(41).unwrap();
            run_until_stalled();
            assert_eq!(result.borrow_mut().take().unwrap().ok(), Some(42));
        });
    }

    #[test]
    fn dropping_a_join_handle_leaves_the_task_running() {
        in_runtime(|| {
            let ran = Rc::new(Cell::new(false));
            let task_ran = ran.clone();
            drop(spawn_local(async move { task_ran.set(true) }));
            run_until_stalled();
            assert!(ran.get());
        });
    }

    #[test]
    fn abort_drops_a_waiting_task_and_resolves_its_handle_as_cancelled() {
        in_runtime(|| {
            let dropped = Rc::new(Cell::new(false));
            let resumed = Rc::new(Cell::new(false));
            let guard = SetOnDrop(dropped.clone());
            let task_resumed = resumed.clone();
            let handle = spawn_local(async move {
                let _guard = guard;
                std::future::pending::<()>().await;
                task_resumed.set(true);
            });
            run_until_stalled();
            handle.abort();
            assert!(!handle.is_finished());
            run_until_stalled();
            assert!(dropped.get());
            assert!(!resumed.get());
            assert!(handle.is_finished());
            let result = joined(handle);
            run_until_stalled();
            let error = result.borrow_mut().take().unwrap().unwrap_err();
            assert!(error.is_cancelled());
            assert!(!error.is_panic());
        });
    }

    #[test]
    fn abort_before_the_first_poll_never_runs_the_task() {
        in_runtime(|| {
            let ran = Rc::new(Cell::new(false));
            let task_ran = ran.clone();
            let handle = spawn_local(async move { task_ran.set(true) });
            handle.abort();
            let result = joined(handle);
            run_until_stalled();
            assert!(!ran.get());
            assert!(
                result
                    .borrow_mut()
                    .take()
                    .unwrap()
                    .unwrap_err()
                    .is_cancelled()
            );
        });
    }

    #[test]
    fn abort_from_another_thread_wakes_the_runtime() {
        let _g = lock();
        let (requested, drive) = std::sync::mpsc::channel();
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(move || {
            let _ = requested.send(());
        }));
        let handle = runtime.enter(|| {
            let handle = spawn_local(std::future::pending::<u8>());
            run_until_stalled();
            handle
        });
        while drive.try_recv().is_ok() {}
        let handle = std::thread::spawn(move || {
            handle.abort();
            handle
        })
        .join()
        .unwrap();
        drive
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("runtime wake");
        runtime.enter(run_until_stalled);
        assert!(
            futures_executor::block_on(handle)
                .unwrap_err()
                .is_cancelled()
        );
    }

    #[test]
    fn a_handle_dropped_while_awaited_is_not_woken_when_the_task_finishes() {
        struct Wakes(std::sync::atomic::AtomicUsize);
        impl std::task::Wake for Wakes {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        in_runtime(|| {
            let (release, released) = futures_channel::oneshot::channel::<()>();
            let finished = Rc::new(Cell::new(false));
            let task_finished = finished.clone();
            let mut handle = spawn_local(async move {
                let _ = released.await;
                task_finished.set(true);
            });
            run_until_stalled();
            let wakes = Arc::new(Wakes(std::sync::atomic::AtomicUsize::new(0)));
            let waker = std::task::Waker::from(wakes.clone());
            assert!(
                Pin::new(&mut handle)
                    .poll(&mut Context::from_waker(&waker))
                    .is_pending()
            );
            drop(handle);
            release.send(()).unwrap();
            run_until_stalled();
            assert!(finished.get());
            assert_eq!(wakes.0.load(std::sync::atomic::Ordering::SeqCst), 0);
        });
    }

    #[test]
    fn abort_after_the_task_finished_keeps_its_output() {
        in_runtime(|| {
            let handle = spawn_local(async { 5 });
            run_until_stalled();
            handle.abort();
            let result = joined(handle);
            run_until_stalled();
            assert_eq!(result.borrow_mut().take().unwrap().ok(), Some(5));
        });
    }

    #[test]
    fn disposing_the_owner_resolves_a_waiting_task_handle_as_cancelled() {
        in_runtime(|| {
            let owner = crate::reactive::Owner::new(None);
            let handle = owner.with(|| spawn_local(std::future::pending::<()>()));
            let result = joined(handle);
            run_until_stalled();
            assert!(result.borrow().is_none());
            owner.dispose();
            run_until_stalled();
            assert!(
                result
                    .borrow_mut()
                    .take()
                    .unwrap()
                    .unwrap_err()
                    .is_cancelled()
            );
        });
    }

    #[test]
    fn a_panic_an_error_boundary_caught_resolves_the_handle_as_cancelled() {
        in_runtime(|| {
            let owner = crate::reactive::Owner::new(None);
            let handle = owner.with(|| {
                crate::reactive::error::set_error_boundary(|_| {});
                spawn_local(async { panic!("boom") })
            });
            let result = joined::<()>(handle);
            run_until_stalled();
            run_until_stalled();
            assert!(
                result
                    .borrow_mut()
                    .take()
                    .unwrap()
                    .unwrap_err()
                    .is_cancelled()
            );
        });
    }

    #[test]
    fn clearing_the_runtime_tasks_resolves_a_handle_as_cancelled() {
        in_runtime(|| {
            let handle = spawn_local(std::future::pending::<()>());
            run_until_stalled();
            __reset_for_tests();
            assert!(
                futures_executor::block_on(handle)
                    .unwrap_err()
                    .is_cancelled()
            );
        });
    }

    #[test]
    #[should_panic(expected = "JoinHandle polled after completion")]
    fn polling_a_join_handle_after_its_result_panics() {
        let _g = lock();
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        let mut handle = runtime.enter(|| {
            let handle = spawn_local(async {});
            run_until_stalled();
            handle
        });
        let waker = futures_util::task::noop_waker();
        let mut cx = Context::from_waker(&waker);
        assert!(Pin::new(&mut handle).poll(&mut cx).is_ready());
        let _ = Pin::new(&mut handle).poll(&mut cx);
    }

    #[test]
    fn a_join_handle_is_send_when_its_output_is() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<JoinHandle<u32>>();
        assert_send_sync::<JoinError>();
        fn assert_unpin<T: Unpin>() {}
        assert_unpin::<JoinHandle<std::marker::PhantomPinned>>();
    }

    /// A future that parks on its first poll, stashing its `Waker` in a
    /// shared slot, and resolves once an external (foreign-thread)
    /// signal has been set. Models awaiting an I/O completion that is
    /// resolved off the main thread (e.g. a tokio runtime thread).
    struct ForeignSignal {
        done: Arc<std::sync::atomic::AtomicBool>,
        waker_slot: Arc<std::sync::Mutex<Option<std::task::Waker>>>,
    }
    impl Future for ForeignSignal {
        type Output = ();
        fn poll(
            self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<()> {
            if self.done.load(std::sync::atomic::Ordering::SeqCst) {
                std::task::Poll::Ready(())
            } else {
                // Stash the (drive-bridging) waker so a foreign thread
                // can wake us later.
                *self.waker_slot.lock().unwrap() = Some(cx.waker().clone());
                std::task::Poll::Pending
            }
        }
    }

    #[test]
    fn foreign_thread_wake_invokes_drive_hook_and_resumes_task() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
            let _g = lock();
            reset_all();

            // The test hook counts pokes; the re-poll the real DRIVE
            // callback would do is done explicitly below.
            static DRIVE_POKES: AtomicUsize = AtomicUsize::new(0);
            DRIVE_POKES.store(0, Ordering::SeqCst);
            fn test_hook() {
                DRIVE_POKES.fetch_add(1, Ordering::SeqCst);
            }
            let prev = set_drive_hook(test_hook);

            let done = Arc::new(AtomicBool::new(false));
            let waker_slot: Arc<std::sync::Mutex<Option<std::task::Waker>>> =
                Arc::new(std::sync::Mutex::new(None));
            let completed = Rc::new(Cell::new(false));

            let done_for_task = done.clone();
            let slot_for_task = waker_slot.clone();
            let completed_for_task = completed.clone();
            spawn_local(async move {
                ForeignSignal {
                    done: done_for_task,
                    waker_slot: slot_for_task,
                }
                .await;
                completed_for_task.set(true);
            });

            run_until_stalled();
            assert!(!completed.get(), "task should be parked awaiting signal");
            assert!(
                waker_slot.lock().unwrap().is_some(),
                "task must have stashed its waker on the first poll"
            );

            // Complete the future from a SEPARATE std::thread — the
            // foreign-thread wake this test exists for.
            let done_for_thread = done.clone();
            let slot_for_thread = waker_slot.clone();
            let handle = std::thread::spawn(move || {
                done_for_thread.store(true, Ordering::SeqCst);
                let waker = slot_for_thread.lock().unwrap().take().unwrap();
                waker.wake();
            });
            handle.join().unwrap();

            assert!(
                DRIVE_POKES.load(Ordering::SeqCst) >= 1,
                "foreign-thread wake must invoke the drive hook so the main \
             loop re-polls the pool (issue #7)"
            );

            // Stand in for the DRIVE callback the hook would have triggered.
            run_until_stalled();
            assert!(
                completed.get(),
                "task must resume and complete after the foreign-thread wake \
             drove a re-poll"
            );

            set_drive_hook(prev);
        });
    }

    #[test]
    fn reset_clears_pending_tasks() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            let _g = lock();
            reset_all();
            let counter = Rc::new(Cell::new(0));
            let c = counter.clone();
            spawn_local(async move {
                c.set(c.get() + 1);
            });
            __reset_for_tests();
            run_until_stalled();
            assert_eq!(counter.get(), 0, "reset should drop pending tasks");
        });
    }

    #[test]
    fn spawn_local_after_reset_uses_fresh_spawner() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            // `__reset_for_tests` must rebuild SPAWNER from the fresh POOL,
            // or later `spawn_local` calls enqueue onto the dead one.
            let _g = lock();
            reset_all();
            __reset_for_tests();
            let flag = Rc::new(Cell::new(false));
            let f = flag.clone();
            spawn_local(async move {
                f.set(true);
            });
            run_until_stalled();
            assert!(
                flag.get(),
                "spawner must be re-bound to the new pool after reset"
            );
        });
    }
}
