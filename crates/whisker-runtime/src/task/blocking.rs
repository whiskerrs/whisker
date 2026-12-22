use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use super::join::{self, JoinError, JoinHandle};

/// Runs a blocking closure on a worker thread
///
/// Use it for work that would freeze the UI thread: synchronous IO (`ureq`,
/// `std::fs`, a synchronous database driver) or a long computation. The
/// closure starts right away, whether or not the returned [`JoinHandle`] is
/// awaited, and the handle gives its return value. It can be called from any
/// thread, inside a runtime or not.
///
/// Workers come from a process-wide pool that reuses idle threads and grows
/// while every worker is busy, up to a cap; past the cap closures wait in a
/// queue. A worker that stays idle exits.
///
/// Not available on `wasm32`, which has no threads. On the Web await the
/// browser's async APIs from [`spawn_local`](super::spawn_local).
///
/// # Example
///
/// ```ignore
/// let body = whisker::task::spawn_blocking(move || {
///     ureq::get(&url).call()?.into_string()
/// })
/// .await;
/// ```
///
/// # Panics
///
/// A panic in the closure does not reach the caller: the handle gives a
/// [`JoinError`] holding the payload. `spawn_blocking` itself panics when the
/// OS refuses to start the pool's first worker.
pub fn spawn_blocking<F, T>(f: F) -> JoinHandle<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    static POOL: Pool = Pool::new(64, Duration::from_secs(10));
    POOL.spawn(f)
}

type Job = Box<dyn FnOnce() + Send + 'static>;

struct Pool {
    state: Mutex<State>,
    job_ready: Condvar,
    max_workers: usize,
    keep_alive: Duration,
}

struct State {
    queue: VecDeque<Job>,
    workers: usize,
    /// Parked workers no job has claimed yet.
    idle: usize,
    /// Wake-ups sent to parked workers and not yet taken, which tells a real one from a spurious one.
    claims: usize,
    started: usize,
}

impl Pool {
    const fn new(max_workers: usize, keep_alive: Duration) -> Self {
        Self {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                workers: 0,
                idle: 0,
                claims: 0,
                started: 0,
            }),
            job_ready: Condvar::new(),
            max_workers,
            keep_alive,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn spawn<F, T>(&'static self, f: F) -> JoinHandle<T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let (handle, completion) = join::pair(None);
        self.submit(Box::new(move || {
            if completion.is_aborted() {
                return;
            }
            let outcome = catch_unwind(AssertUnwindSafe(f)).map_err(JoinError::panic);
            completion.finish(outcome);
        }));
        handle
    }

    fn submit(&'static self, job: Job) {
        let mut state = self.lock();
        state.queue.push_back(job);
        if state.idle > 0 {
            state.idle -= 1;
            state.claims += 1;
            self.job_ready.notify_one();
        } else if state.workers < self.max_workers {
            let name = format!("whisker-blocking-{}", state.started);
            match std::thread::Builder::new()
                .name(name)
                .spawn(move || self.work())
            {
                Ok(_) => {
                    state.workers += 1;
                    state.started += 1;
                }
                // With a worker alive the job only waits its turn.
                Err(error) => assert!(
                    state.workers > 0,
                    "whisker task: start a blocking worker: {error}"
                ),
            }
        }
    }

    fn work(&self) {
        let mut state = self.lock();
        'busy: loop {
            while let Some(job) = state.queue.pop_front() {
                drop(state);
                job();
                state = self.lock();
            }
            state.idle += 1;
            loop {
                let (guard, wait) = self
                    .job_ready
                    .wait_timeout(state, self.keep_alive)
                    .unwrap_or_else(|error| error.into_inner());
                state = guard;
                if state.claims > 0 {
                    state.claims -= 1;
                    continue 'busy;
                }
                if wait.timed_out() {
                    state.idle -= 1;
                    state.workers -= 1;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread::ThreadId;

    const PATIENCE: Duration = Duration::from_secs(10);

    fn pool(max_workers: usize, keep_alive: Duration) -> &'static Pool {
        Box::leak(Box::new(Pool::new(max_workers, keep_alive)))
    }

    fn join<T>(handle: JoinHandle<T>) -> Result<T, JoinError> {
        futures_executor::block_on(handle)
    }

    fn wait_until(mut condition: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + PATIENCE;
        while !condition() {
            assert!(std::time::Instant::now() < deadline, "condition never held");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A job that reports it has started and then blocks until released.
    fn gate(pool: &'static Pool) -> (JoinHandle<ThreadId>, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (started, has_started) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let handle = pool.spawn(move || {
            started.send(()).unwrap();
            let _ = released.recv();
            std::thread::current().id()
        });
        (handle, has_started, release)
    }

    #[test]
    fn gives_the_closure_return_value_from_a_named_worker() {
        let pool = pool(4, PATIENCE);
        let name = join(pool.spawn(|| std::thread::current().name().map(str::to_owned)));
        assert_eq!(name.unwrap().as_deref(), Some("whisker-blocking-0"));
    }

    #[test]
    fn sequential_jobs_reuse_one_worker() {
        let pool = pool(4, PATIENCE);
        let first = join(pool.spawn(|| std::thread::current().id())).unwrap();
        wait_until(|| pool.lock().idle == 1);
        let second = join(pool.spawn(|| std::thread::current().id())).unwrap();
        assert_eq!(first, second);
        assert_eq!(pool.lock().workers, 1);
    }

    #[test]
    fn grows_while_every_worker_is_busy() {
        let pool = pool(4, PATIENCE);
        let (first, first_started, release_first) = gate(pool);
        let (second, second_started, release_second) = gate(pool);
        first_started.recv_timeout(PATIENCE).unwrap();
        second_started.recv_timeout(PATIENCE).unwrap();
        assert_eq!(pool.lock().workers, 2);
        release_first.send(()).unwrap();
        release_second.send(()).unwrap();
        assert_ne!(join(first).unwrap(), join(second).unwrap());
    }

    #[test]
    fn queues_jobs_past_the_cap() {
        let pool = pool(1, PATIENCE);
        let (first, first_started, release_first) = gate(pool);
        first_started.recv_timeout(PATIENCE).unwrap();
        let queued = pool.spawn(|| std::thread::current().id());
        assert_eq!(pool.lock().workers, 1);
        assert!(!queued.is_finished());
        release_first.send(()).unwrap();
        assert_eq!(join(first).unwrap(), join(queued).unwrap());
    }

    #[test]
    fn a_panic_reaches_the_handle_and_the_worker_survives() {
        let pool = pool(1, PATIENCE);
        let error = join(pool.spawn(|| -> u32 { panic!("boom") })).unwrap_err();
        assert!(error.is_panic());
        assert!(!error.is_cancelled());
        assert_eq!(error.to_string(), "task panicked: boom");
        assert_eq!(error.into_panic().downcast_ref::<&str>(), Some(&"boom"));
        assert_eq!(join(pool.spawn(|| 7)).unwrap(), 7);
        assert_eq!(pool.lock().started, 1);
    }

    #[test]
    fn abort_cancels_a_job_that_has_not_started() {
        let pool = pool(1, PATIENCE);
        let (first, first_started, release_first) = gate(pool);
        first_started.recv_timeout(PATIENCE).unwrap();
        let (ran, did_run) = mpsc::channel();
        let queued = pool.spawn(move || ran.send(()).unwrap());
        queued.abort();
        release_first.send(()).unwrap();
        join(first).unwrap();
        let error = join(queued).unwrap_err();
        assert!(error.is_cancelled());
        assert_eq!(error.to_string(), "task was cancelled");
        assert!(did_run.try_recv().is_err());
    }

    #[test]
    fn abort_leaves_a_running_job_to_finish() {
        let pool = pool(1, PATIENCE);
        let (running, started, release) = gate(pool);
        started.recv_timeout(PATIENCE).unwrap();
        running.abort();
        release.send(()).unwrap();
        assert!(join(running).is_ok());
    }

    #[test]
    fn a_dropped_handle_leaves_the_job_running() {
        let pool = pool(1, PATIENCE);
        let (ran, did_run) = mpsc::channel();
        drop(pool.spawn(move || ran.send(()).unwrap()));
        did_run.recv_timeout(PATIENCE).unwrap();
    }

    #[test]
    fn a_handle_dropped_while_awaited_is_not_woken_when_the_job_finishes() {
        struct Wakes(std::sync::atomic::AtomicUsize);
        impl std::task::Wake for Wakes {
            fn wake(self: std::sync::Arc<Self>) {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let pool = pool(1, PATIENCE);
        let (mut running, started, release) = gate(pool);
        started.recv_timeout(PATIENCE).unwrap();
        let wakes = std::sync::Arc::new(Wakes(std::sync::atomic::AtomicUsize::new(0)));
        let waker = std::task::Waker::from(wakes.clone());
        let mut cx = std::task::Context::from_waker(&waker);
        assert!(std::pin::Pin::new(&mut running).poll(&mut cx).is_pending());
        drop(running);
        release.send(()).unwrap();
        wait_until(|| pool.lock().idle == 1);
        assert_eq!(wakes.0.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn an_idle_worker_exits_and_a_later_job_still_runs() {
        let pool = pool(4, Duration::from_millis(20));
        join(pool.spawn(|| ())).unwrap();
        wait_until(|| pool.lock().workers == 0);
        assert_eq!(pool.lock().idle, 0);
        assert_eq!(join(pool.spawn(|| 3)).unwrap(), 3);
        assert_eq!(pool.lock().started, 2);
    }

    #[test]
    fn a_burst_runs_every_job_within_the_cap() {
        let pool = pool(3, Duration::from_millis(5));
        for round in 0..20 {
            let handles: Vec<_> = (0..16).map(|job| pool.spawn(move || job)).collect();
            for (job, handle) in handles.into_iter().enumerate() {
                assert_eq!(join(handle).unwrap(), job, "round {round}");
            }
            assert!(pool.lock().workers <= 3);
            std::thread::sleep(Duration::from_millis(round % 8));
        }
    }
}
