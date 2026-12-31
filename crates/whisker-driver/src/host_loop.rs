//! Runs the `async` bodies of Hosts written in Rust on the UI thread's event loop.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::mem::ManuallyDrop;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::task::{Context, Poll, Wake, Waker};

#[cfg(target_os = "android")]
mod android;
#[cfg(target_vendor = "apple")]
mod apple;

pub type Body = Pin<Box<dyn Future<Output = ()>>>;

/// Makes the event loop call [`run_next`] soon, at least once after each call. Works from any thread.
pub type Notify = Box<dyn Fn() + Send + Sync>;

static CONNECT: OnceLock<fn() -> Notify> = OnceLock::new();

/// Starts bodies on an event loop. `connect` runs once, on the UI thread.
pub fn use_event_loop(connect: fn() -> Notify) {
    let _ = CONNECT.set(connect);
    whisker_runtime::module_object::set_host_spawner(|body| drop(spawn(body)));
}

/// Queues a body on the calling thread, which is the UI thread. Returns what lets it go on.
pub fn spawn(body: Body) -> Waker {
    HOST_LOOP.with(|host_loop| host_loop.spawn(body))
}

/// Starts bodies on the UI thread's looper or run loop.
#[cfg(any(target_os = "android", target_vendor = "apple"))]
pub fn use_platform_loop() {
    #[cfg(target_os = "android")]
    use_event_loop(android::connect);
    #[cfg(target_vendor = "apple")]
    use_event_loop(apple::connect);
}

/// Lets one body that can go on do so. The event loop calls it on the UI thread.
pub extern "C" fn run_next() {
    HOST_LOOP.with(|host_loop| host_loop.run_next());
}

// Never dropped, because on Windows a body's objects cannot be released while the process ends.
thread_local!(static HOST_LOOP: ManuallyDrop<HostLoop> =
    ManuallyDrop::new(HostLoop::new(CONNECT.get().expect("an event loop")())));

struct HostLoop {
    ready: Arc<Ready>,
    bodies: RefCell<Bodies>,
}

#[derive(Default)]
struct Bodies {
    last: u64,
    running: HashMap<u64, Running>,
}

struct Running {
    /// `None` while the body itself is on the stack.
    body: Option<Body>,
    wake: Arc<WakeBody>,
    woken_on_stack: bool,
}

struct Ready {
    bodies: Mutex<VecDeque<u64>>,
    notify: Notify,
}

impl Ready {
    fn push(&self, body: u64) {
        self.lock().push_back(body);
        (self.notify)();
    }

    fn pop(&self) -> Option<u64> {
        let mut bodies = self.lock();
        let body = bodies.pop_front()?;
        let more = !bodies.is_empty();
        drop(bodies);
        // Before the body runs, because it can run an event loop that the others need.
        if more {
            (self.notify)();
        }
        Some(body)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<u64>> {
        self.bodies.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Holds a number instead of the body, which must not be dropped on another thread.
struct WakeBody {
    body: u64,
    queued: AtomicBool,
    ready: Arc<Ready>,
}

impl Wake for WakeBody {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if !self.queued.swap(true, Ordering::AcqRel) {
            self.ready.push(self.body);
        }
    }
}

impl HostLoop {
    fn new(notify: Notify) -> Self {
        Self {
            ready: Arc::new(Ready {
                bodies: Mutex::default(),
                notify,
            }),
            bodies: RefCell::default(),
        }
    }

    fn spawn(&self, body: Body) -> Waker {
        let mut bodies = self.bodies.borrow_mut();
        bodies.last += 1;
        let number = bodies.last;
        let wake = Arc::new(WakeBody {
            body: number,
            queued: AtomicBool::new(true),
            ready: self.ready.clone(),
        });
        let running = Running {
            body: Some(body),
            wake: wake.clone(),
            woken_on_stack: false,
        };
        bodies.running.insert(number, running);
        drop(bodies);
        self.ready.push(number);
        Waker::from(wake)
    }

    fn run_next(&self) {
        let Some(number) = self.ready.pop() else {
            return;
        };
        let (mut body, wake) = {
            let mut bodies = self.bodies.borrow_mut();
            let Some(running) = bodies.running.get_mut(&number) else {
                return;
            };
            let Some(body) = running.body.take() else {
                running.woken_on_stack = true;
                return;
            };
            (body, running.wake.clone())
        };
        wake.queued.store(false, Ordering::Release);
        let progress = body
            .as_mut()
            .poll(&mut Context::from_waker(&Waker::from(wake)));
        let mut bodies = self.bodies.borrow_mut();
        if progress == Poll::Ready(()) {
            bodies.running.remove(&number);
            drop(bodies);
            drop(body);
            return;
        }
        if let Some(running) = bodies.running.get_mut(&number) {
            running.body = Some(body);
            if std::mem::take(&mut running.woken_on_stack) {
                self.ready.push(number);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
