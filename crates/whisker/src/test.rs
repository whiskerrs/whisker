//! Tests of modules and of code that uses them, without a device.
//!
//! [`#[whisker::test]`](macro@crate::test) runs an `async fn` inside its own
//! runtime, and [`set_host`] replaces the Host side of a module there.
//!
//! ```ignore
//! struct FakeNotes { reads: RefCell<Vec<String>> }
//!
//! impl NotesSpec for FakeNotes {
//!     fn new(_: ModuleContext<Notes>, _folder: &str) -> Result<Self, ModuleError> {
//!         Ok(Self { reads: RefCell::default() })
//!     }
//!     fn read(&self, name: &str) -> Result<Option<String>, ModuleError> {
//!         self.reads.borrow_mut().push(name.into());
//!         Ok(None)
//!     }
//! }
//!
//! #[whisker::test]
//! async fn reads_by_name() {
//!     let fakes = whisker::test::set_host::<Notes, FakeNotes>();
//!     Notes::new("inbox").unwrap().read("first").unwrap();
//!     assert_eq!(*fakes.alive()[0].reads.borrow(), ["first"]);
//! }
//! ```

use std::cell::{Cell, RefCell};
use std::future::{Future, poll_fn};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Poll, Waker};

use whisker_engine::whisker_protocol::SurfaceId;
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_runtime::{ElementTag, RuntimeInstance, RuntimeWakeHandle, SurfaceRuntime, view};

pub use whisker_runtime::module_object::{Fakes, set_host};

thread_local! {
    static WAITING: RefCell<Vec<(Rc<Cell<bool>>, Waker)>> = const { RefCell::new(Vec::new()) };
}

/// Waits until effects and tasks that can make progress have finished.
///
/// It does not wait for a [`sleep`](crate::time::sleep) or another thread.
/// Await a [`JoinHandle`](crate::task::JoinHandle) for that.
pub async fn settled() {
    let done = Rc::new(Cell::new(false));
    let mut registered = false;
    poll_fn(|context| {
        if done.get() {
            return Poll::Ready(());
        }
        if !registered {
            registered = true;
            WAITING.with_borrow_mut(|waiting| {
                waiting.push((done.clone(), context.waker().clone()));
            });
        }
        Poll::Pending
    })
    .await
}

#[derive(Default)]
struct Wake {
    requested: Mutex<bool>,
    changed: Condvar,
}

#[doc(hidden)]
pub fn __run<T: 'static>(body: impl Future<Output = T> + 'static) -> T {
    let wake = Arc::new(Wake::default());
    let request = wake.clone();
    let mut runtime = RuntimeInstance::new(
        SurfaceRuntime::new(
            SurfaceId::new(1).expect("a nonzero id"),
            StyleEnvironment::new(390.0, 844.0, 1.0, 14.0),
        ),
        RuntimeWakeHandle::new(move || {
            *request.requested.lock().unwrap() = true;
            request.changed.notify_one();
        }),
    );
    let output = Rc::new(RefCell::new(None));
    let finished = output.clone();
    runtime
        .mount(|| {
            crate::task::spawn_local(async move {
                let value = body.await;
                *finished.borrow_mut() = Some(value);
            });
            view::create_element(ElementTag::View)
        })
        .expect("a new runtime mounts");
    loop {
        *wake.requested.lock().unwrap() = false;
        runtime.drive_background().expect("a mounted runtime runs");
        if let Some(value) = output.borrow_mut().take() {
            runtime.unmount().expect("a mounted runtime unmounts");
            return value;
        }
        let mut requested = wake.requested.lock().unwrap();
        if *requested {
            continue;
        }
        let waiting = WAITING.take();
        if waiting.is_empty() {
            while !*requested {
                requested = wake.changed.wait(requested).unwrap();
            }
            continue;
        }
        drop(requested);
        for (done, waker) in waiting {
            done.set(true);
            waker.wake();
        }
    }
}
