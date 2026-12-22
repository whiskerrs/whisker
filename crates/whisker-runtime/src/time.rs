//! Timers for async tasks.
//!
//! [`sleep`] is the one primitive: a future that completes after a duration.
//! The timer wakes its task's runtime instance from outside the frame loop, so
//! no frame runs while a task waits. Spawning tasks lives in [`crate::task`];
//! the clock animations advance on is [`crate::anim_hook`].

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

/// Waits until `duration` has passed since this call
///
/// Await it in a [`spawn_local`](crate::task::spawn_local) task to do
/// something later on the UI thread: revert a label, dismiss a toast, debounce
/// an input. The task is parked while it waits, so no thread blocks and no
/// frame runs. The future completes no earlier than `duration`, and later when
/// the UI thread is busy or the app is suspended.
///
/// # Example
///
/// ```ignore
/// whisker::task::spawn_local(async move {
///     copied.set(true);
///     whisker::time::sleep(Duration::from_millis(1600)).await;
///     copied.set(false);
/// });
/// ```
///
/// # Cancellation
///
/// Dropping the future cancels the timer. A `spawn_local` task is dropped when
/// its Owner is disposed, so a component that unmounts while it waits never
/// runs the code after the `.await`.
///
/// # Deadlines and intervals
///
/// `sleep` is the only timer. To wait until a point in time, sleep for
/// `deadline.saturating_duration_since(Instant::now())`; a drift-free interval
/// repeats that against deadlines counted from its start. On the Web
/// `std::time::Instant::now()` panics, so read the clock there through a crate
/// such as `web-time`.
pub fn sleep(duration: Duration) -> Sleep {
    Sleep(imp::Sleep::new(duration))
}

/// The future [`sleep`] returns
///
/// It is `Unpin`, so it can be stored and polled again, for example in a
/// `select` against other work, without pinning it first.
#[must_use = "futures do nothing unless awaited"]
pub struct Sleep(imp::Sleep);

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.0.poll(cx)
    }
}

impl std::fmt::Debug for Sleep {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Sleep").finish_non_exhaustive()
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use std::collections::BTreeMap;
    use std::sync::{Condvar, Mutex, MutexGuard};
    use std::task::{Context, Poll, Waker};
    use std::time::{Duration, Instant};

    type Key = (Instant, u64);

    struct Queue {
        wakers: BTreeMap<Key, Waker>,
        next_id: u64,
        thread_started: bool,
    }

    static QUEUE: Mutex<Queue> = Mutex::new(Queue {
        wakers: BTreeMap::new(),
        next_id: 0,
        thread_started: false,
    });
    static CHANGED: Condvar = Condvar::new();

    fn queue() -> MutexGuard<'static, Queue> {
        QUEUE.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) struct Sleep {
        /// `None` when no `Instant` can hold the deadline: it never comes due.
        deadline: Option<Instant>,
        key: Option<Key>,
    }

    impl Sleep {
        pub(super) fn new(duration: Duration) -> Self {
            Self {
                deadline: Instant::now().checked_add(duration),
                key: None,
            }
        }

        pub(super) fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
            let Some(deadline) = self.deadline else {
                return Poll::Pending;
            };
            if Instant::now() >= deadline {
                self.cancel();
                return Poll::Ready(());
            }
            let mut queue = queue();
            match self.key {
                Some(key) => match queue.wakers.get_mut(&key) {
                    Some(waker) => waker.clone_from(cx.waker()),
                    // The timer thread took the entry, so the deadline has passed.
                    None => {
                        self.key = None;
                        return Poll::Ready(());
                    }
                },
                None => {
                    let key = (deadline, queue.next_id);
                    queue.next_id += 1;
                    queue.wakers.insert(key, cx.waker().clone());
                    self.key = Some(key);
                    if !queue.thread_started {
                        std::thread::Builder::new()
                            .name("whisker-timer".into())
                            .spawn(run)
                            .expect("whisker time: spawn the timer thread");
                        queue.thread_started = true;
                    }
                    if queue.wakers.first_key_value().map(|(first, _)| *first) == Some(key) {
                        CHANGED.notify_one();
                    }
                }
            }
            Poll::Pending
        }

        fn cancel(&mut self) {
            if let Some(key) = self.key.take() {
                let waker = queue().wakers.remove(&key);
                drop(waker);
            }
        }
    }

    impl Drop for Sleep {
        fn drop(&mut self) {
            self.cancel();
        }
    }

    fn run() {
        let mut queue = queue();
        loop {
            let now = Instant::now();
            let mut due = Vec::new();
            while let Some(entry) = queue.wakers.first_entry()
                && entry.key().0 <= now
            {
                due.push(entry.remove());
            }
            if !due.is_empty() {
                // A waker may drop a `Sleep`, which locks the queue.
                drop(queue);
                due.into_iter().for_each(Waker::wake);
                queue = self::queue();
                continue;
            }
            let next = queue.wakers.first_key_value().map(|(key, _)| key.0);
            queue = match next {
                Some(deadline) => {
                    CHANGED
                        .wait_timeout(queue, deadline - now)
                        .unwrap_or_else(|error| error.into_inner())
                        .0
                }
                None => CHANGED
                    .wait(queue)
                    .unwrap_or_else(|error| error.into_inner()),
            };
        }
    }

    #[cfg(test)]
    pub(super) fn pending() -> usize {
        queue().wakers.len()
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};
    use std::task::{Context, Poll, Waker};
    use std::time::Duration;

    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_name = setTimeout)]
        fn set_timeout(handler: &Closure<dyn FnMut()>, milliseconds: i32) -> JsValue;
        #[wasm_bindgen(js_name = clearTimeout)]
        fn clear_timeout(handle: &JsValue);
    }

    struct State {
        /// What is left to wait after the armed timeout: `setTimeout` holds at
        /// most `i32::MAX` milliseconds.
        remaining: Duration,
        fired: bool,
        waker: Option<Waker>,
        handle: Option<JsValue>,
        callback: Option<Closure<dyn FnMut()>>,
    }

    pub(super) struct Sleep(Rc<RefCell<State>>);

    impl Sleep {
        pub(super) fn new(duration: Duration) -> Self {
            let state = Rc::new(RefCell::new(State {
                remaining: duration,
                fired: duration.is_zero(),
                waker: None,
                handle: None,
                callback: None,
            }));
            if !duration.is_zero() {
                let weak = Rc::downgrade(&state);
                let callback = Closure::new(move || on_timeout(&weak));
                let mut inner = state.borrow_mut();
                inner.callback = Some(callback);
                arm(&mut inner);
            }
            Self(state)
        }

        pub(super) fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
            let mut state = self.0.borrow_mut();
            if state.fired {
                return Poll::Ready(());
            }
            match &mut state.waker {
                Some(waker) => waker.clone_from(cx.waker()),
                None => state.waker = Some(cx.waker().clone()),
            }
            Poll::Pending
        }
    }

    impl Drop for Sleep {
        fn drop(&mut self) {
            if let Some(handle) = self.0.borrow_mut().handle.take() {
                clear_timeout(&handle);
            }
        }
    }

    fn arm(state: &mut State) {
        let milliseconds = state
            .remaining
            .as_nanos()
            .div_ceil(1_000_000)
            .min(i32::MAX as u128) as i32;
        state.remaining = state
            .remaining
            .saturating_sub(Duration::from_millis(milliseconds as u64));
        let callback = state.callback.as_ref().expect("armed with its callback");
        state.handle = Some(set_timeout(callback, milliseconds));
    }

    fn on_timeout(state: &Weak<RefCell<State>>) {
        let Some(state) = state.upgrade() else {
            return;
        };
        let waker = {
            let mut state = state.borrow_mut();
            if !state.remaining.is_zero() {
                arm(&mut state);
                return;
            }
            state.fired = true;
            state.handle = None;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, mpsc};
    use std::time::Instant;

    use futures_util::task::{ArcWake, waker};

    /// The timer queue is process-wide, so tests that count its entries run one at a time.
    fn lock() -> MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    struct Wakes {
        count: AtomicUsize,
        woken: mpsc::Sender<()>,
    }

    impl ArcWake for Wakes {
        fn wake_by_ref(arc_self: &Arc<Self>) {
            arc_self.count.fetch_add(1, Ordering::SeqCst);
            let _ = arc_self.woken.send(());
        }
    }

    fn wakes() -> (Arc<Wakes>, mpsc::Receiver<()>) {
        let (woken, receiver) = mpsc::channel();
        let count = AtomicUsize::new(0);
        (Arc::new(Wakes { count, woken }), receiver)
    }

    fn poll_once(sleep: &mut Sleep, wakes: &Arc<Wakes>) -> Poll<()> {
        let waker = waker(wakes.clone());
        Pin::new(sleep).poll(&mut Context::from_waker(&waker))
    }

    const LONG: Duration = Duration::from_secs(3600);
    const PATIENCE: Duration = Duration::from_secs(10);

    #[test]
    fn completes_no_earlier_than_the_duration() {
        let _guard = lock();
        let duration = Duration::from_millis(30);
        let start = Instant::now();
        futures_executor::block_on(sleep(duration));
        assert!(start.elapsed() >= duration);
        assert_eq!(imp::pending(), 0);
    }

    #[test]
    fn a_zero_duration_is_ready_without_a_timer() {
        let _guard = lock();
        let (wakes, _woken) = wakes();
        let mut sleep = sleep(Duration::ZERO);
        assert_eq!(poll_once(&mut sleep, &wakes), Poll::Ready(()));
        assert_eq!(imp::pending(), 0);
    }

    #[test]
    fn dropping_a_pending_sleep_takes_its_timer_back() {
        let _guard = lock();
        let (wakes, _woken) = wakes();
        let mut sleep = sleep(LONG);
        assert_eq!(poll_once(&mut sleep, &wakes), Poll::Pending);
        assert_eq!(poll_once(&mut sleep, &wakes), Poll::Pending);
        assert_eq!(imp::pending(), 1);
        drop(sleep);
        assert_eq!(imp::pending(), 0);
    }

    #[test]
    fn a_duration_no_instant_can_hold_stays_pending_without_a_timer() {
        let _guard = lock();
        let (wakes, _woken) = wakes();
        let mut sleep = sleep(Duration::MAX);
        assert_eq!(poll_once(&mut sleep, &wakes), Poll::Pending);
        assert_eq!(imp::pending(), 0);
    }

    #[test]
    fn wakes_the_waker_of_the_latest_poll() {
        let _guard = lock();
        let (first, _first_woken) = wakes();
        let (latest, latest_woken) = wakes();
        let mut sleep = sleep(Duration::from_millis(30));
        assert_eq!(poll_once(&mut sleep, &first), Poll::Pending);
        assert_eq!(poll_once(&mut sleep, &latest), Poll::Pending);
        latest_woken.recv_timeout(PATIENCE).expect("timer wake");
        assert_eq!(first.count.load(Ordering::SeqCst), 0);
        assert_eq!(poll_once(&mut sleep, &latest), Poll::Ready(()));
        assert_eq!(imp::pending(), 0);
    }

    #[test]
    fn an_earlier_sleep_fires_while_a_later_one_waits() {
        let _guard = lock();
        let (later, _later_woken) = wakes();
        let (earlier, earlier_woken) = wakes();
        let mut long = sleep(LONG);
        assert_eq!(poll_once(&mut long, &later), Poll::Pending);
        let mut short = sleep(Duration::from_millis(30));
        assert_eq!(poll_once(&mut short, &earlier), Poll::Pending);
        earlier_woken.recv_timeout(PATIENCE).expect("timer wake");
        assert_eq!(poll_once(&mut short, &earlier), Poll::Ready(()));
        assert_eq!(later.count.load(Ordering::SeqCst), 0);
        assert_eq!(imp::pending(), 1);
    }

    #[test]
    fn a_spawned_task_resumes_through_its_runtime_wake() {
        let _guard = lock();
        let (requested, drive) = mpsc::channel();
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(move || {
            let _ = requested.send(());
        }));
        let done = Rc::new(Cell::new(false));
        runtime.enter(|| {
            let done = done.clone();
            crate::task::spawn_local(async move {
                sleep(Duration::from_millis(30)).await;
                done.set(true);
            });
            crate::task::run_until_stalled();
        });
        assert!(!done.get());
        let deadline = Instant::now() + PATIENCE;
        while !done.get() {
            let left = deadline.saturating_duration_since(Instant::now());
            drive.recv_timeout(left).expect("runtime wake");
            runtime.enter(crate::task::run_until_stalled);
        }
        assert_eq!(imp::pending(), 0);
    }

    #[test]
    fn disposing_the_owner_takes_a_waiting_task_timer_back() {
        let _guard = lock();
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
        runtime.enter(|| {
            let owner = crate::reactive::Owner::new(None);
            owner.with(|| crate::task::spawn_local(sleep(LONG)));
            crate::task::run_until_stalled();
            assert_eq!(imp::pending(), 1);
            owner.dispose();
            crate::task::run_until_stalled();
            assert_eq!(imp::pending(), 0);
        });
    }
}
