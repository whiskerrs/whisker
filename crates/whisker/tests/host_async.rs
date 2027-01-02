//! `async` methods of a Rust Host when the platform runs their bodies.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::{Pin, pin};
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use whisker::task::{JoinError, JoinHandle, spawn_local};
use whisker::test::{Fakes, set_host};
use whisker::{Handlers, ModuleContext, ModuleError, Owner};
use whisker_runtime::reactive::flush;
use whisker_runtime::task::run_until_stalled;
use whisker_runtime::{RuntimeContext, RuntimeWakeHandle};

#[path = "module_contract/notes.rs"]
mod notes;
use notes::{Format, Note, Notes, NotesSpec, Order};

type Body = Pin<Box<dyn Future<Output = ()>>>;

thread_local!(static BODIES: RefCell<Vec<Body>> = const { RefCell::new(Vec::new()) });

/// One turn of a platform event loop.
fn turn() -> usize {
    let mut waiting = BODIES.take();
    waiting.retain_mut(|body| {
        body.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    });
    BODIES.with_borrow_mut(|bodies| bodies.append(&mut waiting));
    BODIES.with_borrow(Vec::len)
}

struct FakeNotes(Rc<()>, Handlers<Notes>);

impl NotesSpec for FakeNotes {
    fn new(context: ModuleContext<Notes>, _: &str, _: bool) -> Result<Self, ModuleError> {
        Ok(Self(Rc::new(()), context.handlers))
    }

    async fn load(&self, name: &str, _: Order, _: Format) -> Result<Note, ModuleError> {
        let _used = self.0.clone();
        match name {
            "broken" => panic!("from the body"),
            "slow" => std::future::pending().await,
            _ => Ok(Note {
                title: name.into(),
                body: None,
                pinned: false,
            }),
        }
    }

    fn rename(&self, _: &str) {}

    fn attach(&self, _: &str, _: &[u8]) -> Result<i64, ModuleError> {
        unimplemented!()
    }

    fn tag(&self, _: Vec<String>, _: Vec<Note>, _: BTreeMap<String, Option<f32>>) {}

    fn width(&self) -> Result<Option<f64>, ModuleError> {
        unreachable!()
    }

    fn last(&self) -> Result<Option<Note>, ModuleError> {
        unreachable!()
    }

    fn read(&self, _: &str) -> Result<Option<String>, ModuleError> {
        Ok(None)
    }

    fn first(&self) -> Result<Note, ModuleError> {
        Err(ModuleError::Unavailable)
    }

    fn sort(&self, _: Order) {}

    fn order(&self) -> Result<Order, ModuleError> {
        Ok(Order::Newest)
    }

    fn scale(&self, _: f32, _: i32) -> Result<f64, ModuleError> {
        Ok(0.0)
    }

    fn seek(&self, to: i64) -> Result<i64, ModuleError> {
        Ok(to)
    }
}

/// A runtime whose tasks and event loop the test drives.
struct App {
    runtime: RuntimeContext,
    notes: Notes,
    fakes: Fakes<FakeNotes>,
}

impl App {
    fn new() -> Self {
        whisker::__module::set_host_spawner(|body| {
            BODIES.with_borrow_mut(|bodies| bodies.push(body));
        });
        let runtime = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
        let (notes, fakes) = runtime.enter(|| {
            let fakes = set_host::<Notes, FakeNotes>();
            (Notes::new("inbox", false).unwrap(), fakes)
        });
        Self {
            runtime,
            notes,
            fakes,
        }
    }

    fn run<T>(&self, work: impl FnOnce() -> T) -> T {
        self.runtime.enter(|| {
            let result = work();
            run_until_stalled();
            flush();
            result
        })
    }

    fn load(&self, name: &'static str) -> JoinHandle<Result<Note, ModuleError>> {
        let notes = self.notes;
        self.run(|| spawn_local(async move { notes.load(name, Order::Title, Format::Plain).await }))
    }
}

fn answer<T>(task: JoinHandle<T>) -> Result<T, JoinError> {
    match pin!(task).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("the task has not finished"),
    }
}

#[test]
fn a_body_starts_on_the_event_loop_and_answers_the_task() {
    let app = App::new();
    let task = app.load("a");
    assert!(!task.is_finished());
    assert_eq!(turn(), 0);
    app.run(|| {});
    assert_eq!(answer(task).unwrap().unwrap().title, "a");
}

#[test]
fn a_body_waits_while_a_synchronous_method_runs_the_event_loop() {
    let app = App::new();
    let task = app.load("a");
    app.run(|| assert_eq!(turn(), 1, "the body has not run"));
    assert_eq!(turn(), 0);
    app.run(|| {});
    assert!(answer(task).unwrap().is_ok());
}

#[test]
fn an_aborted_task_drops_the_body_at_the_next_turn() {
    let app = App::new();
    let task = app.load("slow");
    assert_eq!(turn(), 1);
    let fake = app.fakes.alive().remove(0);
    assert_eq!(Rc::strong_count(&fake.0), 2);
    task.abort();
    app.run(|| {});
    assert!(answer(task).unwrap_err().is_cancelled());
    assert_eq!(turn(), 0);
    assert_eq!(Rc::strong_count(&fake.0), 1);
}

#[test]
fn the_host_ends_an_object_while_a_body_runs() {
    let app = App::new();
    let task = app.load("slow");
    assert_eq!(turn(), 1);
    let fake = app.fakes.alive().remove(0);
    fake.1.end();
    app.run(whisker_runtime::drain_runtime_dispatches);
    assert_eq!(turn(), 0);
    app.run(|| {});
    assert_eq!(answer(task).unwrap(), Err(ModuleError::Detached));
    assert_eq!(Rc::strong_count(&fake), 1, "the runtime has let go of it");
}

#[test]
fn a_body_that_outlives_the_runtime_is_dropped_without_an_answer() {
    let app = App::new();
    let _task = app.load("slow");
    assert_eq!(turn(), 1);
    app.runtime.shutdown();
    assert_eq!(turn(), 0);
}

#[test]
fn a_panic_in_a_body_reaches_the_error_boundary_of_the_caller() {
    let app = App::new();
    let caught = Rc::new(RefCell::new(Vec::new()));
    let sink = caught.clone();
    let owner = app.run(|| {
        let owner = Owner::new(None);
        owner.with(|| {
            whisker::error::set_error_boundary(move |error| sink.borrow_mut().push(error.message));
        });
        owner
    });
    let notes = app.notes;
    app.run(|| {
        owner.with(|| {
            spawn_local(async move { notes.load("broken", Order::Title, Format::Plain).await })
        })
    });
    assert_eq!(turn(), 0);
    app.run(|| {});
    app.run(|| {});
    assert_eq!(*caught.borrow(), ["from the body"]);
}
