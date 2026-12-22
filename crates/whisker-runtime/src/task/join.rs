use std::any::Any;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use futures_util::future::AbortHandle;

/// A handle to a spawned task
///
/// [`spawn_local`](super::spawn_local) and
/// [`spawn_blocking`](super::spawn_blocking) return one. Awaiting it gives the
/// task's output, or a [`JoinError`] when the task was cancelled or panicked.
/// Dropping it detaches the task, which keeps running; nothing has to hold or
/// await the handle.
///
/// The handle is `Send` when `T` is, so it can be awaited or aborted from
/// another thread.
///
/// # Example
///
/// ```ignore
/// let handle = whisker::task::spawn_blocking(|| std::fs::read("notes.txt"));
/// match handle.await {
///     Ok(bytes) => show(bytes),
///     Err(error) => report(error),
/// }
/// ```
///
/// # Panics
///
/// Polling a handle again after it has given its result panics.
pub struct JoinHandle<T> {
    shared: Arc<Shared<T>>,
    local: Option<AbortHandle>,
}

impl<T> JoinHandle<T> {
    /// Cancels the task
    ///
    /// A [`spawn_local`](super::spawn_local) task is dropped the next time the
    /// runtime drives it, without running any further, and its handle then
    /// gives a cancelled [`JoinError`]. A task that has already finished keeps
    /// its result.
    ///
    /// A [`spawn_blocking`](super::spawn_blocking) closure is cancelled only
    /// while it waits for a worker: once it runs, nothing can interrupt it.
    pub fn abort(&self) {
        self.shared.aborted.store(true, Ordering::Release);
        if let Some(local) = &self.local {
            local.abort();
        }
    }

    /// Whether the task has finished, cancelled and panicked tasks included
    pub fn is_finished(&self) -> bool {
        self.shared.lock().finished
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T, JoinError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut slot = self.shared.lock();
        if let Some(outcome) = slot.outcome.take() {
            return Poll::Ready(outcome);
        }
        assert!(!slot.finished, "JoinHandle polled after completion");
        match &mut slot.waker {
            Some(waker) => waker.clone_from(cx.waker()),
            None => slot.waker = Some(cx.waker().clone()),
        }
        Poll::Pending
    }
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        let waker = self.shared.lock().waker.take();
        drop(waker);
    }
}

impl<T> fmt::Debug for JoinHandle<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("JoinHandle")
            .field("finished", &self.is_finished())
            .finish_non_exhaustive()
    }
}

/// Why a task gave no output
///
/// A task ends this way when it was cancelled or when it panicked.
/// Cancellation covers [`JoinHandle::abort`], the disposal of the Owner a
/// [`spawn_local`](super::spawn_local) task belongs to, and a panic in such a
/// task that an error boundary caught. A panic in a
/// [`spawn_blocking`](super::spawn_blocking) closure arrives here with its
/// payload.
pub struct JoinError(Reason);

enum Reason {
    Cancelled,
    // The `Mutex` makes the payload `Sync`, so the error converts into `Box<dyn Error + Send + Sync>`.
    Panic(Mutex<Box<dyn Any + Send + 'static>>),
}

impl JoinError {
    pub(super) fn cancelled() -> Self {
        Self(Reason::Cancelled)
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(super) fn panic(payload: Box<dyn Any + Send + 'static>) -> Self {
        Self(Reason::Panic(Mutex::new(payload)))
    }

    /// Whether the task was cancelled
    pub fn is_cancelled(&self) -> bool {
        matches!(self.0, Reason::Cancelled)
    }

    /// Whether the task panicked
    pub fn is_panic(&self) -> bool {
        matches!(self.0, Reason::Panic(_))
    }

    /// Takes the payload the task panicked with, for example to pass to
    /// [`std::panic::resume_unwind`]
    ///
    /// # Panics
    ///
    /// Panics when the task was cancelled. Check [`is_panic`](Self::is_panic)
    /// first.
    pub fn into_panic(self) -> Box<dyn Any + Send + 'static> {
        match self.0 {
            Reason::Panic(payload) => payload
                .into_inner()
                .unwrap_or_else(|error| error.into_inner()),
            Reason::Cancelled => panic!("`JoinError::into_panic` on a cancelled task"),
        }
    }
}

impl fmt::Display for JoinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let payload = match &self.0 {
            Reason::Cancelled => return formatter.write_str("task was cancelled"),
            Reason::Panic(payload) => payload.lock().unwrap_or_else(|error| error.into_inner()),
        };
        let message = payload
            .downcast_ref::<&'static str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str));
        match message {
            Some(message) => write!(formatter, "task panicked: {message}"),
            None => formatter.write_str("task panicked"),
        }
    }
}

impl fmt::Debug for JoinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Reason::Cancelled => formatter.write_str("JoinError::Cancelled"),
            Reason::Panic(_) => formatter.write_str("JoinError::Panic(..)"),
        }
    }
}

impl std::error::Error for JoinError {}

struct Shared<T> {
    slot: Mutex<Slot<T>>,
    aborted: AtomicBool,
}

struct Slot<T> {
    outcome: Option<Result<T, JoinError>>,
    finished: bool,
    waker: Option<Waker>,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, Slot<T>> {
        self.slot.lock().unwrap_or_else(|error| error.into_inner())
    }
}

/// The task's half of a [`JoinHandle`]: dropping it unfinished resolves the
/// handle as cancelled, so a handle never stays pending.
pub(super) struct Completion<T>(Arc<Shared<T>>);

impl<T> Completion<T> {
    pub(super) fn finish(self, outcome: Result<T, JoinError>) {
        self.settle(outcome);
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(super) fn is_aborted(&self) -> bool {
        self.0.aborted.load(Ordering::Acquire)
    }

    fn settle(&self, outcome: Result<T, JoinError>) {
        let waker = {
            let mut slot = self.0.lock();
            if slot.finished {
                return;
            }
            slot.finished = true;
            slot.outcome = Some(outcome);
            slot.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Drop for Completion<T> {
    fn drop(&mut self) {
        self.settle(Err(JoinError::cancelled()));
    }
}

pub(super) fn pair<T>(local: Option<AbortHandle>) -> (JoinHandle<T>, Completion<T>) {
    let shared = Arc::new(Shared {
        slot: Mutex::new(Slot {
            outcome: None,
            finished: false,
            waker: None,
        }),
        aborted: AtomicBool::new(false),
    });
    let handle = JoinHandle {
        shared: shared.clone(),
        local,
    };
    (handle, Completion(shared))
}
