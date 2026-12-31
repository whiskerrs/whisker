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
//!
//! [`mount`] puts elements on a screen without a Host, where a View gets its fake:
//!
//! ```ignore
//! let fakes = whisker::test::set_host::<Video, FakeVideo>();
//! whisker::test::mount(render! { Video(src: "a.mp4") });
//! whisker::test::settled().await;
//! assert_eq!(*fakes.alive()[0].src.borrow(), "a.mp4");
//! ```

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::future::{Future, poll_fn};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use whisker_engine::whisker_protocol::{
    ApplyResult, FrameMode, FramePacket, MeasuredSize, MeasurementMetrics, MeasurementRequest,
    MeasurementResponse, RenderCapabilities, SurfaceId,
};
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_engine::{FrameSink, LayoutOptions, MeasurementProvider};
use whisker_runtime::module_object::RustViews;
use whisker_runtime::view::{self, Element};
use whisker_runtime::{ElementTag, RuntimeInstance, RuntimeWakeHandle, SurfaceRuntime};

pub use whisker_runtime::module_object::{Fakes, set_host};

thread_local! {
    static WAITING: RefCell<Vec<(Rc<Cell<bool>>, Waker)>> = const { RefCell::new(Vec::new()) };
    static SCREEN: Cell<Option<Screen>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
struct Screen {
    root: Element,
    is_used: bool,
}

/// Puts an element on the screen of the test, below those already there.
///
/// Views receive their props and operations with the next frame, which [`settled`] waits for.
/// Text has no size, because no Host measures it.
pub fn mount(element: Element) {
    let screen = SCREEN
        .get()
        .expect("mount requires the body of `#[whisker::test]`");
    view::append_child(screen.root, element);
    SCREEN.set(Some(Screen {
        is_used: true,
        ..screen
    }));
    whisker_runtime::runtime_wake::wake_runtime();
}

/// Waits until effects, tasks and the next frame, as far as they can make progress, have finished.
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

const ENVIRONMENT: StyleEnvironment = StyleEnvironment::new(390.0, 844.0, 1.0, 14.0);

fn window(wake: RuntimeWakeHandle) -> RuntimeInstance {
    let id = SurfaceId::new(1).expect("a nonzero id");
    RuntimeInstance::new(SurfaceRuntime::new(id, ENVIRONMENT), wake)
}

/// Runs `f` in a new window, without frames.
#[doc(hidden)]
pub fn __in_window<R>(f: impl FnOnce() -> R) -> R {
    window(RuntimeWakeHandle::new(|| {})).run(f)
}

#[doc(hidden)]
pub fn __run<T: 'static>(body: impl Future<Output = T> + 'static) -> T {
    let wake = Arc::new(Wake::default());
    let request = wake.clone();
    let mut runtime = window(RuntimeWakeHandle::new(move || {
        *request.requested.lock().unwrap() = true;
        request.changed.notify_one();
    }));
    let output = Rc::new(RefCell::new(None));
    let finished = output.clone();
    runtime
        .mount(|| {
            crate::task::spawn_local(async move {
                let value = body.await;
                *finished.borrow_mut() = Some(value);
            });
            let root = view::create_element(ElementTag::View);
            SCREEN.set(Some(Screen {
                root,
                is_used: false,
            }));
            root
        })
        .expect("a new runtime mounts");
    let start = Instant::now();
    let mut views = Views::default();
    loop {
        *wake.requested.lock().unwrap() = false;
        let mut is_moving = false;
        if SCREEN.get().is_some_and(|screen| screen.is_used) {
            let drive = runtime.drive_frame(
                start.elapsed().as_secs_f64() * 1000.0,
                ENVIRONMENT,
                1,
                1,
                &mut NoSizes,
                &mut views,
                LayoutOptions::default(),
            );
            is_moving = drive.expect("a frame without a Host").needs_frame;
        } else {
            runtime.drive_background().expect("a mounted runtime runs");
        }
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
            if is_moving {
                let frame = Duration::from_millis(16);
                drop(wake.changed.wait_timeout(requested, frame).unwrap());
                continue;
            }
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

struct NoSizes;

impl MeasurementProvider for NoSizes {
    type Error = Infallible;

    fn measure_batch(
        &mut self,
        _: SurfaceId,
        requests: &[MeasurementRequest],
        responses: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Infallible> {
        responses.extend(requests.iter().map(|request| MeasurementResponse::Ready {
            key: request.key,
            environment_epoch: request.environment_epoch,
            metrics: MeasurementMetrics::from_size(MeasuredSize::new(0.0, 0.0)),
        }));
        Ok(())
    }
}

/// Gives the frames to the fake Views and draws nothing.
#[derive(Default)]
struct Views(RustViews);

impl FrameSink for Views {
    type Error = Infallible;

    fn capabilities(&self) -> RenderCapabilities {
        RenderCapabilities::all_frame_native()
    }

    fn present(&mut self, packet: &FramePacket) -> Result<ApplyResult, Infallible> {
        self.0.apply(
            &packet.operations,
            packet.header.mode == FrameMode::Snapshot,
            |_, _| {},
        );
        Ok(ApplyResult::Accepted {
            revision: packet.header.target_revision,
        })
    }
}
