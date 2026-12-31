//! Handlers without `&self`, which a Host calls before any window exists.

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use futures_channel::oneshot;
use whisker::__module::{ClassHandler, Field, Object, Reader, cancel_request};
use whisker::runtime::{RuntimeContext, RuntimeDispatcher, RuntimeWakeHandle, runtime_dispatcher};
use whisker::{Done, ModuleError, RwSignal, on_cleanup, runtime_local, window_local};

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
struct Message {
    id: i32,
    text: Option<String>,
}

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
enum MessageError {
    Refused { reason: String },
    Failed,
}

impl From<ModuleError> for MessageError {
    fn from(_: ModuleError) -> Self {
        Self::Failed
    }
}

#[whisker::module]
struct Inbox {}

#[whisker::methods(Inbox)]
trait InboxSpec {
    fn new() -> Result<Self, ModuleError>;
}

thread_local! {
    static LOG: RefCell<Vec<String>> = RefCell::default();
    static GATE: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
}

fn log(line: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(line.into()));
}

fn logged() -> Vec<String> {
    LOG.take()
}

runtime_local! {
    static COUNT: RwSignal<i32> = RwSignal::new(0);
}

window_local! {
    static PER_WINDOW: i32 = 0;
}

#[whisker::handlers]
impl Inbox {
    fn on_opened(&self) {}

    fn on_message(message: Message) {
        COUNT.with(|count| count.set(count.get() + message.id));
        on_cleanup(move || log(format!("end {}", message.id)));
        log(format!("message {}", message.id));
    }

    fn count(add: i32) -> i32 {
        COUNT.with(|count| count.get()) + add
    }

    fn flush() -> Done {
        log("flush");
        Done
    }

    fn last(is_known: bool) -> Option<String> {
        is_known.then(|| "last".to_owned())
    }

    async fn save(message: Message) -> Result<i64, MessageError> {
        on_cleanup(|| log("saved or cancelled"));
        let gate = GATE.take();
        if let Some(gate) = gate {
            let _ = gate.await;
        }
        let Some(text) = message.text else {
            let reason = "empty".to_owned();
            return Err(MessageError::Refused { reason });
        };
        Ok(text.len() as i64)
    }

    async fn forget() {
        log("forget");
    }

    async fn fail() {
        log("before");
        if let Some(gate) = GATE.take() {
            let _ = gate.await;
        }
        panic!("failed later");
    }

    fn of_a_window() {
        PER_WINDOW.with(|value| assert_eq!(*value, 0));
    }
}

const ON_MESSAGE: u32 = 1;
const COUNT_OF: u32 = 2;
const FLUSH: u32 = 3;
const LAST: u32 = 4;
const SAVE: u32 = 5;
const FORGET: u32 = 6;
const FAIL: u32 = 7;
const OF_A_WINDOW: u32 = 8;

fn handler(number: u32) -> ClassHandler {
    ClassHandler::find("whisker:Inbox", Inbox::CHECK, number)
}

fn runtime() -> (RuntimeContext, RuntimeDispatcher) {
    let runtime = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
    let dispatcher = runtime.enter(|| runtime_dispatcher().unwrap());
    (runtime, dispatcher)
}

fn packed(value: impl Field) -> Vec<u8> {
    let mut bytes = Vec::new();
    value.write(&mut bytes);
    bytes
}

fn message(id: i32, text: Option<&str>) -> Vec<u8> {
    let text = text.map(str::to_owned);
    packed(Message { id, text })
}

fn request(
    dispatcher: &RuntimeDispatcher,
    call: i64,
    number: u32,
    arguments: Vec<u8>,
) -> Receiver<Option<Vec<u8>>> {
    let (sender, receiver) = channel();
    let reply = move |answer: Option<&[u8]>| sender.send(answer.map(<[u8]>::to_vec)).unwrap();
    handler(number).request(dispatcher, call, arguments, Box::new(reply));
    receiver
}

#[test]
fn notifications_run_in_order_and_each_has_its_own_owner() {
    let (runtime, dispatcher) = runtime();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for id in 1..=3 {
                handler(ON_MESSAGE).notify(&dispatcher, message(id, None));
            }
        });
    });
    assert!(logged().is_empty());
    runtime.drive_without_window();
    let ended = [
        "message 1",
        "end 1",
        "message 2",
        "end 2",
        "message 3",
        "end 3",
    ];
    assert_eq!(logged(), ended);
    let count = handler(COUNT_OF).ask(&runtime, &packed(10), |answer| {
        i32::read(&mut Reader::new(answer))
    });
    assert_eq!(count, Some(16));
}

#[test]
fn an_answer_is_only_given_while_rust_is_idle() {
    let (runtime, _) = runtime();
    let last = |is_known: bool| {
        handler(LAST).ask(&runtime, &packed(is_known), |answer| {
            Option::<String>::read(&mut Reader::new(answer))
        })
    };
    assert_eq!(last(true), Some(Some("last".into())));
    assert_eq!(last(false), Some(None));
    assert_eq!(handler(FLUSH).ask(&runtime, &[], <[u8]>::len), Some(0));
    assert_eq!(logged(), ["flush"]);
    assert_eq!(runtime.enter(|| last(true)), None);
}

#[test]
fn an_async_handler_answers_the_host() {
    let (runtime, dispatcher) = runtime();
    let saved = request(&dispatcher, 1, SAVE, message(1, Some("four")));
    let refused = request(&dispatcher, 2, SAVE, message(2, None));
    let forgotten = request(&dispatcher, 3, FORGET, Vec::new());
    for _ in 0..3 {
        runtime.drive_without_window();
    }
    let answer = saved.try_recv().unwrap().unwrap();
    let mut reader = Reader::new(&answer);
    assert!(bool::read(&mut reader));
    assert_eq!(i64::read(&mut reader), 4);
    let answer = refused.try_recv().unwrap().unwrap();
    let mut reader = Reader::new(&answer);
    assert!(!bool::read(&mut reader));
    let reason = "empty".to_owned();
    let error = MessageError::read(&mut reader);
    assert_eq!(error, MessageError::Refused { reason });
    assert_eq!(forgotten.try_recv().unwrap(), Some(Vec::new()));
    let cleanups = logged();
    assert_eq!(cleanups.iter().filter(|line| *line == "forget").count(), 1);
    assert_eq!(cleanups.len(), 3);
}

#[test]
fn the_host_can_stop_waiting() {
    let (runtime, dispatcher) = runtime();
    let (open, gate) = oneshot::channel();
    GATE.set(Some(gate));
    let reply = request(&dispatcher, 7, SAVE, message(1, Some("late")));
    runtime.drive_without_window();
    assert!(logged().is_empty());
    cancel_request(&dispatcher, 7);
    runtime.drive_without_window();
    assert_eq!(logged(), ["saved or cancelled"]);
    assert_eq!(reply.try_recv().unwrap(), None);
    assert!(open.is_canceled());
    cancel_request(&dispatcher, 7);
    runtime.drive_without_window();
}

#[test]
fn the_end_of_the_runtime_answers_who_still_waits() {
    let (runtime, dispatcher) = runtime();
    let (_open, gate) = oneshot::channel();
    GATE.set(Some(gate));
    let running = request(&dispatcher, 1, SAVE, message(1, Some("late")));
    runtime.drive_without_window();
    let queued = request(&dispatcher, 2, SAVE, message(1, Some("late")));
    runtime.shutdown();
    let rejected = request(&dispatcher, 3, SAVE, message(1, Some("late")));
    for reply in [running, queued, rejected] {
        assert_eq!(reply.recv_timeout(Duration::from_secs(1)).unwrap(), None);
    }
}

#[test]
fn the_host_can_call_rust_from_the_reply() {
    let (runtime, dispatcher) = runtime();
    let runtime = std::rc::Rc::new(runtime);
    thread_local!(static RUNTIME: RefCell<Option<std::rc::Rc<RuntimeContext>>> =
        const { RefCell::new(None) });
    RUNTIME.set(Some(runtime.clone()));
    let reply = |_: Option<&[u8]>| {
        let runtime = RUNTIME.take().unwrap();
        let answer = handler(FLUSH).ask(&runtime, &[], <[u8]>::len);
        log(format!("{answer:?}"));
    };
    handler(FORGET).request(&dispatcher, 1, Vec::new(), Box::new(reply));
    for _ in 0..3 {
        runtime.drive_without_window();
    }
    assert_eq!(logged(), ["forget", "flush", "Some(0)"]);
}

#[test]
#[should_panic(expected = "belongs to none")]
fn it_has_no_window() {
    let (runtime, _) = runtime();
    handler(OF_A_WINDOW).ask(&runtime, &[], |_| ());
}

#[test]
fn a_panic_reaches_the_host_loop() {
    let (runtime, dispatcher) = runtime();
    let (open, gate) = oneshot::channel();
    GATE.set(Some(gate));
    let reply = request(&dispatcher, 1, FAIL, Vec::new());
    runtime.drive_without_window();
    open.send(()).unwrap();
    let drive = || {
        for _ in 0..5 {
            runtime.drive_without_window();
        }
    };
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(drive)).unwrap_err();
    assert_eq!(panic.downcast_ref(), Some(&"failed later"));
    assert_eq!(logged(), ["before"]);
    drop(runtime);
    assert_eq!(reply.try_recv().unwrap(), None);
}

#[test]
#[should_panic(expected = "whisker:Inbox does not match its Rust contract")]
fn another_contract_is_refused() {
    ClassHandler::find("whisker:Inbox", Inbox::CHECK + 1, ON_MESSAGE);
}
