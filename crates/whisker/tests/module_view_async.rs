//! `async` operations, and `Vec` and `BTreeMap` arguments, of a `#[whisker::view]`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::rc::Rc;

use futures_channel::oneshot;
use whisker::__module::{
    Answer, Argument, NativeClass, Object, Thrown, finish, set_native_resolver,
};
use whisker::prelude::*;
use whisker::runtime::value::WhiskerValue;
use whisker::task::{JoinHandle, spawn_local};
use whisker::test::{mount, set_host, settled};
use whisker::{ModuleError, RuntimeInstance, SurfaceRuntime, ViewContext};
use whisker_engine::whisker_protocol::{
    ApplyResult, FrameMode, FramePacket, MeasurementRequest, MeasurementResponse, Operation,
    RenderCapabilities, SurfaceId,
};
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_engine::{FrameSink, LayoutOptions, MeasurementProvider};
use whisker_runtime::RuntimeWakeHandle;

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Plain,
    Bold,
}

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    at: i32,
    size: Option<f32>,
    name: String,
    kind: Kind,
}

#[whisker::view]
pub struct Page {}

#[whisker::methods(Page)]
pub trait PageSpec {
    #[prop(default = vec!["*".into()])]
    fn set_origins(&self, origins: Vec<String>);
    #[prop(default = BTreeMap::new())]
    fn set_headers(&self, headers: BTreeMap<String, String>);
    fn mark(&self, marks: Vec<Mark>, by: Vec<Option<f64>>, kinds: BTreeMap<String, Kind>);
    fn show(&self, name: &str);
    async fn evaluate(&self, script: &str, kinds: Vec<Kind>) -> Result<String, ModuleError>;
    async fn count(&self) -> Result<i32, ModuleError>;
}

#[derive(Default)]
struct FakePage {
    calls: RefCell<Vec<String>>,
    answers: RefCell<Vec<oneshot::Sender<i32>>>,
}

impl PageSpec for FakePage {
    fn new(_: ViewContext<Page>) -> Self {
        Self::default()
    }

    fn set_origins(&self, origins: Vec<String>) {
        self.calls.borrow_mut().push(format!("origins {origins:?}"));
    }

    fn set_headers(&self, headers: BTreeMap<String, String>) {
        self.calls.borrow_mut().push(format!("headers {headers:?}"));
    }

    fn mark(&self, marks: Vec<Mark>, by: Vec<Option<f64>>, kinds: BTreeMap<String, Kind>) {
        self.calls
            .borrow_mut()
            .push(format!("{marks:?} {by:?} {kinds:?}"));
    }

    fn show(&self, name: &str) {
        self.calls.borrow_mut().push(format!("show {name}"));
    }

    async fn evaluate(&self, script: &str, kinds: Vec<Kind>) -> Result<String, ModuleError> {
        self.calls.borrow_mut().push(format!("evaluate {script}"));
        match script {
            "throw" => Err(ModuleError::Host {
                message: "thrown".into(),
            }),
            _ => Ok(format!("{script} {kinds:?}")),
        }
    }

    async fn count(&self) -> Result<i32, ModuleError> {
        let (sender, receiver) = oneshot::channel();
        self.answers.borrow_mut().push(sender);
        receiver.await.map_err(|_| ModuleError::Unavailable)
    }
}

fn count(page: ElementRef<Page>) -> JoinHandle<Result<i32, ModuleError>> {
    spawn_local(async move { page.count().await })
}

#[whisker::test]
async fn collections_arrive_with_all_their_items() {
    let fakes = set_host::<Page, FakePage>();
    let page = ElementRef::<Page>::new();
    let origins = signal(vec![String::from("é"), String::new()]);
    let headers = signal(BTreeMap::new());
    mount(render! {
        View {
            Page(element_ref: page, origins: origins, headers: headers)
            Page()
        }
    });
    settled().await;
    let [first, second] = &fakes.alive()[..] else {
        panic!("two pages");
    };
    assert_eq!(first.calls.take(), [r#"origins ["é", ""]"#, "headers {}"]);
    assert_eq!(second.calls.take(), [r#"origins ["*"]"#, "headers {}"]);

    origins.set(Vec::new());
    headers.set(BTreeMap::from([
        ("é".into(), "1".into()),
        ("b".into(), String::new()),
    ]));
    let mark = Mark {
        at: -1,
        size: Some(0.5),
        name: "名".into(),
        kind: Kind::Bold,
    };
    let kinds = BTreeMap::from([("a".into(), Kind::Bold)]);
    page.mark(
        vec![mark.clone(), Mark { size: None, ..mark }],
        vec![None],
        kinds,
    );
    settled().await;
    assert_eq!(
        first.calls.take(),
        [
            "origins []",
            r#"headers {"b": "", "é": "1"}"#,
            r#"[Mark { at: -1, size: Some(0.5), name: "名", kind: Bold }, Mark { at: -1, size: None, name: "名", kind: Bold }] [None] {"a": Bold}"#
        ]
    );
}

#[whisker::test]
async fn an_async_operation_runs_in_order_and_answers() {
    let fakes = set_host::<Page, FakePage>();
    let page = ElementRef::<Page>::new();
    assert_eq!(page.count().await, Err(ModuleError::Detached));
    mount(render! { Page(element_ref: page) });
    let task = spawn_local(async move { page.evaluate("1", vec![Kind::Bold]).await });
    page.show("after");
    assert_eq!(task.await.unwrap(), Ok("1 [Bold]".into()));
    assert_eq!(
        page.evaluate("throw", Vec::new()).await,
        Err(ModuleError::Host {
            message: "thrown".into()
        })
    );
    let mut calls = fakes.alive()[0].calls.take();
    calls[2..4].sort();
    assert_eq!(
        calls,
        [
            r#"origins ["*"]"#,
            "headers {}",
            "evaluate 1",
            "show after",
            "evaluate throw"
        ]
    );
}

#[whisker::test]
async fn leaving_the_screen_ends_async_operations() {
    let fakes = set_host::<Page, FakePage>();
    let page = ElementRef::<Page>::new();
    let shown = signal(true);
    mount(render! {
        Show(when: move || shown.get()) { Page(element_ref: page) }
    });
    settled().await;
    let running = count(page);
    settled().await;
    let answer = fakes.alive()[0].answers.borrow_mut().remove(0);

    // Its frame no longer has the element.
    let waiting = spawn_local(async move {
        let call = page.count();
        shown.set(false);
        call.await
    });
    assert_eq!(waiting.await.unwrap(), Err(ModuleError::Detached));
    assert_eq!(running.await.unwrap(), Err(ModuleError::Detached));
    assert!(answer.is_canceled());
    assert!(fakes.alive().is_empty());
}

#[whisker::test]
async fn a_dropped_operation_is_cancelled_or_never_starts() {
    let fakes = set_host::<Page, FakePage>();
    let page = ElementRef::<Page>::new();
    mount(render! { Page(element_ref: page) });
    settled().await;
    let task = count(page);
    settled().await;
    let answer = fakes.alive()[0].answers.borrow_mut().remove(0);
    task.abort();
    settled().await;
    assert!(answer.is_canceled());

    let polled = {
        let call = page.count();
        let mut call = std::pin::pin!(call);
        std::future::poll_fn(|context| {
            std::task::Poll::Ready(call.as_mut().poll(context).is_pending())
        })
        .await
    };
    assert!(polled);
    settled().await;
    assert!(fakes.alive()[0].answers.borrow().is_empty());
}

#[whisker::view]
pub struct Missing {}

#[whisker::methods(Missing)]
pub trait MissingSpec {
    async fn count(&self) -> Result<i32, ModuleError>;
}

#[whisker::test]
async fn an_async_operation_without_an_implementation_is_unavailable() {
    let missing = ElementRef::<Missing>::new();
    mount(render! { Missing(element_ref: missing) });
    settled().await;
    assert_eq!(missing.count().await, Err(ModuleError::Unavailable));
}

struct PageClass;

impl NativeClass for PageClass {
    fn check(&self) -> u64 {
        <Page as Object>::CHECK
    }

    fn view(&self) -> u32 {
        1
    }

    fn call(&self, _: u32, _: &[Argument<'_>]) -> Result<Answer, Thrown> {
        panic!("a View receives everything with a frame")
    }
}

/// Records the operations of Views. Refuses frames while told to.
#[derive(Default)]
struct Recorder {
    refuses: bool,
    operations: Vec<(u32, WhiskerValue)>,
}

impl FrameSink for Recorder {
    type Error = Infallible;

    fn capabilities(&self) -> RenderCapabilities {
        RenderCapabilities::all_frame_native()
    }

    fn present(&mut self, packet: &FramePacket) -> Result<ApplyResult, Infallible> {
        if self.refuses && packet.header.mode != FrameMode::Snapshot {
            return Ok(ApplyResult::NeedSnapshot {
                receiver_revision: packet.header.base_revision,
            });
        }
        for operation in &packet.operations {
            if let Operation::InvokeCommand {
                command, arguments, ..
            } = operation
            {
                let member = command.as_view_member().unwrap();
                self.operations.push((member, arguments.clone()));
            }
        }
        Ok(ApplyResult::Accepted {
            revision: packet.header.target_revision,
        })
    }
}

impl MeasurementProvider for Recorder {
    type Error = Infallible;

    fn measure_batch(
        &mut self,
        _: SurfaceId,
        _: &[MeasurementRequest],
        _: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Infallible> {
        unreachable!("a Page has no text")
    }
}

#[test]
fn a_frame_carries_the_calls_of_a_native_view_and_their_ends() {
    set_native_resolver(|name| (name == "whisker:Page").then_some(&PageClass as _));
    let environment = StyleEnvironment::new(200.0, 100.0, 1.0, 14.0);
    let surface = SurfaceRuntime::new(SurfaceId::new(1).unwrap(), environment);
    let mut runtime = RuntimeInstance::new(surface, RuntimeWakeHandle::new(|| {}));
    type Tasks = Vec<JoinHandle<Result<i32, ModuleError>>>;
    let tasks = Rc::new(RefCell::new(Tasks::new()));
    let (sender, mut work) = futures_channel::mpsc::unbounded::<Box<dyn FnOnce()>>();
    let run = |work| sender.unbounded_send(work).unwrap();
    let shown = Rc::new(Cell::new(None));
    let start: Rc<dyn Fn()> = {
        let (tasks, show) = (tasks.clone(), shown.clone());
        let page = Rc::new(Cell::new(None));
        let set_page = page.clone();
        runtime
            .mount(move || {
                let page = ElementRef::<Page>::new();
                let is_shown = signal(true);
                set_page.set(Some(page));
                show.set(Some(is_shown));
                spawn_local(async move {
                    while let Ok(work) = work.recv().await {
                        work();
                    }
                });
                render! {
                    View {
                        Show(when: move || is_shown.get()) { Page(element_ref: page) }
                    }
                }
            })
            .unwrap();
        Rc::new(move || tasks.borrow_mut().push(count(page.get().unwrap())))
    };
    let time = Cell::new(0.0);
    let drive = |runtime: &mut RuntimeInstance, recorder: &mut Recorder| {
        time.set(time.get() + 1.0);
        let options = LayoutOptions::default();
        let mut measure = Recorder::default();
        runtime
            .drive_frame(
                time.get(),
                environment,
                1,
                1,
                &mut measure,
                recorder,
                options,
            )
            .unwrap();
        std::mem::take(&mut recorder.operations)
    };
    let mut recorder = Recorder::default();
    assert_eq!(drive(&mut runtime, &mut recorder), []);

    run(Box::new({
        let start = start.clone();
        move || {
            start();
            start();
        }
    }));
    runtime.drive_background().unwrap();
    let started = drive(&mut runtime, &mut recorder);
    let [
        (count, WhiskerValue::Int(first)),
        (_, WhiskerValue::Int(second)),
    ] = started[..]
    else {
        panic!("{started:?}");
    };
    finish(
        first,
        Ok(Answer {
            integer: 7,
            ..Answer::default()
        }),
    );
    let running = tasks.clone();
    run(Box::new(move || running.borrow()[1].abort()));
    runtime.drive_background().unwrap();
    assert!(tasks.borrow().iter().all(JoinHandle::is_finished));
    assert_eq!(
        drive(&mut runtime, &mut recorder),
        [(2, WhiskerValue::Int(second))],
        "only the call that still ran is cancelled"
    );
    finish(second, Ok(Answer::default()));

    // The frame a Host refuses must not start the operation a second time.
    run(Box::new(move || start()));
    runtime.drive_background().unwrap();
    recorder.refuses = true;
    assert_eq!(drive(&mut runtime, &mut recorder), []);
    let started = drive(&mut runtime, &mut recorder);
    assert!(
        matches!(started[..], [(member, WhiskerValue::Int(_))] if member == count),
        "{started:?}"
    );
    recorder.refuses = false;

    run(Box::new(move || shown.get().unwrap().set(false)));
    assert_eq!(drive(&mut runtime, &mut recorder), []);
    runtime.drive_background().unwrap();
    assert!(tasks.borrow()[2].is_finished());
    assert_eq!(drive(&mut runtime, &mut recorder), []);
}
