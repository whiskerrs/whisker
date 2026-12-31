//! Entry points called while Rust is running, as when a platform API runs an event loop before it
//! returns.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Poll, Waker};

use whisker_driver_sys::{MobileAppHost, MobileWindowOptions, ModuleResultCallback};
use whisker_runtime::ElementTag;
use whisker_runtime::app_host::{self, WindowOptions};
use whisker_runtime::event::BindType;
use whisker_runtime::module::{ModuleSubscription, PlatformModule};
use whisker_runtime::module_object::{self, Argument, Id, Object};
use whisker_runtime::reactive::{Owner, RwSignal, effect};
use whisker_runtime::task::spawn_local;
use whisker_runtime::view::{append_child, create_element, set_attribute, set_event_listener};

use super::*;
use crate::host_loop::tests::{run_event_loop, use_test_loop};

#[derive(Clone, Copy, Debug, PartialEq)]
enum During {
    Measure,
    Present,
    Method,
}

type Nested = Box<dyn FnOnce(*mut c_void)>;
type Finish = Box<dyn FnOnce()>;

thread_local! {
    static HANDLE: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    static NESTED: RefCell<Option<(During, Nested)>> = const { RefCell::new(None) };
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static DEMO: RefCell<Option<ModuleSubscription>> = const { RefCell::new(None) };
    static NODE: Cell<u64> = const { Cell::new(0) };
    static REFUSED: Cell<bool> = const { Cell::new(false) };
    /// The `module_data` of the next window.
    static HOST: Cell<usize> = const { Cell::new(0) };
    static STARTED: RefCell<Vec<Finish>> = const { RefCell::new(Vec::new()) };
}

fn log(line: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(line.into()));
}

fn take_log() -> Vec<String> {
    LOG.with_borrow_mut(std::mem::take)
}

fn reached(point: During) {
    let nested = NESTED.with_borrow_mut(|nested| nested.take_if(|(during, _)| *during == point));
    if let Some((_, nested)) = nested {
        nested(HANDLE.get());
        log("returned to Rust");
    }
}

fn during(point: During, nested: impl FnOnce(*mut c_void) + 'static) {
    NESTED.set(Some((point, Box::new(nested))));
}

extern "C" fn request_frame(_: *mut c_void) {
    log("request frame");
}

extern "C" fn bootstrap(_: *mut c_void, _: *const MobileBootstrap) -> bool {
    !REFUSED.get()
}

extern "C" fn measure(
    _: *mut c_void,
    requests: *const MobileMeasureRequest,
    count: usize,
    responses: *mut MobileMeasureResponse,
) -> bool {
    log("measure");
    // SAFETY: the driver passes `count` requests and as many responses.
    let (requests, responses) = unsafe {
        (
            std::slice::from_raw_parts(requests, count),
            std::slice::from_raw_parts_mut(responses, count),
        )
    };
    for (request, response) in requests.iter().zip(responses) {
        response.key = request.key;
        response.environment_epoch = request.environment_epoch;
        response.status = MEASURE_READY;
        response.width = 40.0;
        response.height = 10.0;
    }
    reached(During::Measure);
    true
}

extern "C" fn present(
    _: *mut c_void,
    frame: *const MobileFrame,
    response: *mut MobileApplyResponse,
) -> bool {
    log("present");
    // SAFETY: both pointers are valid during the callback.
    unsafe {
        (*response).status = APPLY_ACCEPTED;
        (*response).revision = (*frame).target_revision;
    }
    reached(During::Present);
    true
}

extern "C" fn resource(_: *mut c_void, _: *const MobileResourceCommand) -> bool {
    log("resource");
    true
}

extern "C" fn invoke(
    _: *mut c_void,
    _: *const u8,
    _: usize,
    _: *const u8,
    _: usize,
    _: *const WhiskerValueRaw,
    _: usize,
    is_async: bool,
    result: ModuleResultCallback,
    data: *mut c_void,
) -> bool {
    log("method");
    if is_async {
        let finish = Box::new(move || result(data, std::ptr::null()));
        STARTED.with_borrow_mut(|started| started.push(finish));
        return true;
    }
    reached(During::Method);
    result(data, std::ptr::null());
    true
}

extern "C" fn observe(
    _: *mut c_void,
    _: *const u8,
    _: usize,
    _: *const u8,
    _: usize,
    observing: bool,
) {
    log(format!("observe {observing}"));
}

#[derive(Clone, Copy)]
struct Slow(Id);

impl module_object::Module for Slow {
    fn from_id(id: Id) -> Self {
        Self(id)
    }

    fn id(self) -> Id {
        self.0
    }

    fn move_fields(
        self,
        _: whisker_runtime::reactive::Owner,
    ) -> Option<whisker_runtime::reactive::Owner> {
        None
    }
}

impl module_object::Handled for Slow {
    const CHECK: u64 = 0;
    type Calls = ();

    fn calls(_: &module_object::Handlers<Self>) -> &() {
        &()
    }

    fn receive(
        self,
        handler: u32,
        reader: &mut module_object::Reader<'_>,
        answer: &mut Vec<u8>,
    ) -> bool {
        use module_object::Field;
        log(format!("handler {handler} {}", i32::read(reader)));
        if handler == 1 {
            // Removes an element from the tree that the running frame came from.
            SECTION.with(|section| section.get().unwrap().dispose());
            CHANGED.with(|changed| changed.get().unwrap().set(true));
            "yes".to_owned().write(answer);
        }
        true
    }
}

impl Object for Slow {
    const NAME: &'static str = "demo:Slow";
    const CHECK: u64 = 7;
    const HANDLERS: Option<module_object::HandlerTable<Self>> =
        module_object::Probe::<Self>::HANDLERS;

    fn linked() -> Option<Rc<dyn std::any::Any>> {
        None
    }
}

const LOAD: u32 = 3;

thread_local!(static SLOW: std::cell::Cell<i64> = const { std::cell::Cell::new(0) });

thread_local! {
    static SECTION: Cell<Option<Owner>> = const { Cell::new(None) };
    static CHANGED: Cell<Option<RwSignal<bool>>> = const { Cell::new(None) };
}

/// Calls the handler with an answer of the `Slow` object that was created last.
fn ask(line: i32) -> Option<Vec<u8>> {
    let arguments = line.to_le_bytes();
    let mut length = 0;
    // SAFETY: the arguments outlive the call, and the answer is valid until the next one.
    unsafe {
        let answer = crate::ffi_object::ask_module(
            SLOW.get(),
            1,
            arguments.as_ptr(),
            arguments.len(),
            &mut length,
        );
        (!answer.is_null()).then(|| std::slice::from_raw_parts(answer, length).to_vec())
    }
}

/// Calls the notification handler of the `Slow` object that was created last.
fn notify(line: i32) {
    let arguments = line.to_le_bytes();
    // SAFETY: the arguments outlive the call.
    unsafe { crate::ffi_object::notify_module(SLOW.get(), 0, arguments.as_ptr(), arguments.len()) }
}

extern "C" fn resolve(_: *const u8, _: usize, class: *mut MobileModuleClass) -> bool {
    // SAFETY: the runtime passes a class to fill in.
    let class = unsafe { &mut *class };
    class.check = Slow::CHECK;
    class.call = Some(glue);
    true
}

extern "C" fn glue(
    _: *mut c_void,
    method: u32,
    arguments: *const MobileModuleArgument,
    _: usize,
    _: *mut MobileModuleAnswer,
) {
    if method != LOAD {
        return;
    }
    // SAFETY: `load` passes the object and the number of the call.
    let call = unsafe { (*arguments.add(1)).integer };
    let finish = Box::new(move || {
        // SAFETY: an answer without data.
        unsafe {
            crate::ffi_object::finish_module_call(
                call,
                false,
                1,
                MODULE_ANSWER_NONE,
                std::ptr::null(),
                0,
            )
        }
    });
    STARTED.with_borrow_mut(|started| started.push(finish));
}

async fn load() {
    let Slow(id) = module_object::create::<Slow, module_object::ModuleError>(|_| Ok(None)).unwrap();
    SLOW.set(id.number());
    let arguments = &mut [Argument::Object(id), Argument::Call(0)];
    let answer = module_object::wait::<(), bool, module_object::ModuleError>(
        id,
        LOAD,
        arguments,
        |()| unreachable!(),
    )
    .await;
    log(format!("object answered {answer:?}"));
}

fn application() -> Element {
    crate::ffi_object::set_module_resolver(resolve);
    let root = create_element(ElementTag::View);
    for name in ["first", "second", "wheel"] {
        set_event_listener(root, name, BindType::Bind, Box::new(move |_| log(name)));
    }
    set_event_listener(
        root,
        "call",
        BindType::Bind,
        Box::new(|_| {
            PlatformModule::named("demo").invoke("block", Vec::new());
            log("handler done");
        }),
    );
    set_event_listener(
        root,
        "load",
        BindType::Bind,
        Box::new(|_| {
            spawn_local(load());
            spawn_local(async {
                PlatformModule::named("demo")
                    .invoke_async("load", Vec::new())
                    .await;
                log("module answered");
            });
        }),
    );
    let text = create_element(ElementTag::Text);
    let raw = create_element(ElementTag::RawText);
    set_attribute(raw, "text", "hello");
    append_child(text, raw);
    append_child(root, text);
    let section = Owner::new(Owner::current());
    let element = section.with(|| {
        let element = create_element(ElementTag::View);
        whisker_runtime::reactive::on_cleanup(|| log("section cleanup"));
        element
    });
    append_child(root, element);
    SECTION.set(Some(section));
    let changed = RwSignal::new(false);
    CHANGED.set(Some(changed));
    effect(move || {
        if changed.get() {
            log("effect");
        }
    });
    let subscription = PlatformModule::named("demo").on_event("event", |_| log("module event"));
    DEMO.set(Some(subscription));
    whisker_runtime::reactive::on_cleanup(|| log("cleanup"));
    root
}

fn mount() -> *mut c_void {
    let handle = open();
    assert!(!handle.is_null());
    // SAFETY: the handle is live.
    let mobile = unsafe { borrow(handle) }.unwrap();
    NODE.set(mobile.runtime.surface().root().unwrap().get());
    HANDLE.set(handle);
    handle
}

fn open() -> *mut c_void {
    use_test_loop();
    let capabilities = MobileHostCapabilities {
        abi_major: MOBILE_ABI_MAJOR,
        abi_minor: MOBILE_ABI_MINOR,
        protocol_major: FRAME_PROTOCOL_MAJOR,
        protocol_minor: FRAME_PROTOCOL_MINOR,
        native: CAPABILITY_CURSOR
            | CAPABILITY_RESOURCE_LIFECYCLE
            | CAPABILITY_VISUAL_EFFECTS
            | CAPABILITY_BACKGROUND_LAYERS
            | CAPABILITY_ELLIPTICAL_BORDER_RADIUS,
        emulated: 0,
    };
    let data = std::ptr::null_mut();
    // SAFETY: the callbacks above ignore their data and live as long as the process.
    unsafe {
        create(
            100.0,
            100.0,
            1.0,
            &capabilities,
            request_frame,
            data,
            bootstrap,
            data,
            measure,
            data,
            present,
            data,
            resource,
            data,
            invoke,
            observe,
            HOST.get() as *mut c_void,
            Application::Window(application),
            || 0,
        )
    }
}

fn draw(handle: *mut c_void) -> bool {
    // SAFETY: the tests pass the live handle.
    unsafe { tick(handle, 1.0, 100.0, 100.0, 1.0) }
}

fn send(handle: *mut c_void, name: &str) {
    // SAFETY: the tests pass the live handle, and `name` outlives the call.
    unsafe {
        dispatch_event(
            handle,
            1.0,
            NODE.get(),
            name.as_ptr(),
            name.len(),
            std::ptr::null(),
        );
    }
}

fn send_module_event(handle: *mut c_void) {
    let (module, event) = ("demo", "event");
    // SAFETY: the tests pass the live handle, and both names outlive the call.
    unsafe {
        dispatch_module_event(
            handle,
            module.as_ptr(),
            module.len(),
            event.as_ptr(),
            event.len(),
            std::ptr::null(),
        );
    }
}

/// Runs `nested` at `point` of a frame, or of an event that calls a module.
fn run(point: During, nested: impl FnOnce(*mut c_void) + 'static) -> Vec<String> {
    let handle = mount();
    take_log();
    during(point, nested);
    if point == During::Method {
        send(handle, "call");
    } else {
        draw(handle);
    }
    assert!(
        NESTED.with_borrow(Option::is_none),
        "{point:?} was not reached"
    );
    take_log()
}

fn finish(handle: *mut c_void) {
    // SAFETY: the tests pass the live handle and stop using it.
    unsafe { destroy(handle) };
    DEMO.set(None);
    take_log();
}

const POINTS: [During; 3] = [During::Measure, During::Present, During::Method];

fn after_return(log: &[String]) -> &[String] {
    let returned = log
        .iter()
        .position(|line| line == "returned to Rust")
        .unwrap();
    &log[returned + 1..]
}

#[test]
fn frames_that_arrive_while_rust_runs_become_one_later_frame() {
    for point in POINTS {
        let log = run(point, |handle| {
            for _ in 0..3 {
                assert!(draw(handle), "a held frame has nothing to draw");
                // SAFETY: the handle is live.
                unsafe { drive_background(handle) };
            }
        });
        let nested = log.len() - after_return(&log).len();
        assert!(
            !log[..nested].contains(&"request frame".to_owned()),
            "{point:?}: {log:?}"
        );
        assert_eq!(
            after_return(&log)
                .iter()
                .filter(|line| *line == "request frame")
                .count(),
            1,
            "{point:?}: {log:?}"
        );
        finish(HANDLE.get());
    }
}

#[test]
fn events_wait_for_the_running_handler_and_keep_their_order() {
    for point in POINTS {
        let log = run(point, |handle| {
            send(handle, "first");
            send_module_event(handle);
            send(handle, "second");
        });
        let mut delivered = after_return(&log).to_vec();
        delivered.retain(|line| !["request frame", "present", "measure"].contains(&line.as_str()));
        let expected: &[&str] = match point {
            During::Method => &["handler done", "first", "module event", "second"],
            _ => &["first", "module event", "second"],
        };
        assert_eq!(delivered, expected, "{point:?}");
        finish(HANDLE.get());
    }
}

#[test]
fn pointers_and_wheels_can_arrive_during_every_callback() {
    for point in POINTS {
        let log = run(point, |handle| {
            let nodes = [NODE.get()];
            let offsets = [0.0, 12.0];
            // SAFETY: the handle is live and the arrays hold one node and its offset.
            unsafe {
                dispatch_pointer(
                    handle,
                    1.0,
                    POINTER_DOWN,
                    1,
                    POINTER_TOUCH,
                    5.0,
                    5.0,
                    1,
                    0,
                    nodes.as_ptr(),
                    offsets.as_ptr(),
                    1,
                );
                let caught = dispatch_wheel(
                    handle,
                    1.0,
                    5.0,
                    5.0,
                    0.0,
                    10.0,
                    false,
                    0,
                    nodes.as_ptr(),
                    offsets.as_ptr(),
                    1,
                );
                assert!(
                    !caught,
                    "the Host scrolls by a wheel that Rust cannot answer"
                );
            }
        });
        assert!(!log.contains(&"wheel".to_owned()), "{point:?}: {log:?}");
        finish(HANDLE.get());
    }
}

#[test]
fn a_pause_and_a_resume_wait_and_take_effect_in_order() {
    for point in POINTS {
        run(point, |handle| {
            // SAFETY: the handle is live.
            unsafe {
                assert!(pause(handle));
                assert!(resume(handle));
                assert!(pause(handle));
                assert_eq!(
                    borrow(handle).unwrap().runtime.lifecycle(),
                    RuntimeLifecycle::Running
                );
            }
        });
        // SAFETY: the handle is live.
        let mobile = unsafe { borrow(HANDLE.get()) }.unwrap();
        assert_eq!(
            mobile.runtime.lifecycle(),
            RuntimeLifecycle::Paused,
            "{point:?}"
        );
        // SAFETY: the handle is live.
        assert!(unsafe { resume(HANDLE.get()) });
        drop(mobile);
        draw(HANDLE.get());
        finish(HANDLE.get());
    }
}

#[test]
fn a_destroyed_host_is_not_called_again_and_the_application_ends_afterwards() {
    for point in POINTS {
        let log = run(point, |handle| {
            send(handle, "first");
            // SAFETY: nothing uses the handle afterwards.
            unsafe { destroy(handle) };
            log("destroyed");
        });
        let destroyed = log.iter().position(|line| line == "destroyed").unwrap();
        assert!(
            log[..destroyed].contains(&"observe false".to_owned()),
            "{point:?}: {log:?}"
        );
        assert!(
            !log[..destroyed].contains(&"cleanup".to_owned()),
            "{point:?}: {log:?}"
        );
        let host_calls = ["request frame", "measure", "present", "resource", "method"];
        assert!(
            !log[destroyed..]
                .iter()
                .any(|line| { host_calls.contains(&line.as_str()) || line.starts_with("observe") }),
            "{point:?}: {log:?}"
        );
        assert_eq!(
            log.last().map(String::as_str),
            Some("cleanup"),
            "{point:?}: {log:?}"
        );
        DEMO.set(None);
        assert!(take_log().is_empty());
    }
}

/// Starts two `async` calls and returns what finishes them.
fn start_loading(handle: *mut c_void) -> Vec<Finish> {
    send(handle, "load");
    draw(handle);
    let started = STARTED.take();
    assert_eq!(started.len(), 2);
    take_log();
    started
}

#[test]
fn async_calls_can_finish_while_rust_runs() {
    for point in POINTS {
        let handle = mount();
        let started = start_loading(handle);
        let nested = move |_| {
            notify(5);
            started.into_iter().for_each(|finish| finish());
        };
        during(point, nested);
        if point == During::Method {
            send(handle, "call");
        } else {
            // A new size measures and presents again.
            // SAFETY: the handle is live.
            unsafe { tick(handle, 17.0, 60.0, 100.0, 1.0) };
        }
        draw(handle);
        let log = take_log();
        let handled = |lines: &[String]| lines.iter().filter(|line| *line == "handler 0 5").count();
        assert_eq!(handled(&log), 1, "{point:?}: {log:?}");
        assert_eq!(handled(after_return(&log)), 1, "{point:?}: {log:?}");
        let answers = ["object answered Ok(true)", "module answered"];
        let answered = |lines: &[String]| {
            answers.map(|answer| lines.iter().filter(|line| *line == answer).count())
        };
        assert_eq!(answered(&log), [1, 1], "{point:?}: {log:?}");
        assert_eq!(answered(after_return(&log)), [1, 1], "{point:?}: {log:?}");
        assert!(
            log.contains(&"request frame".to_owned()),
            "{point:?}: {log:?}"
        );
        finish(handle);
    }
}

#[test]
fn a_completion_keeps_its_place_among_notifications() {
    let handle = mount();
    let started = start_loading(handle);
    notify(1);
    started.into_iter().for_each(|finish| finish());
    notify(2);
    draw(handle);
    draw(handle);
    let mut log = take_log();
    log.retain(|line| line.starts_with("handler 0") || line.starts_with("object"));
    assert_eq!(
        log,
        ["handler 0 1", "object answered Ok(true)", "handler 0 2"]
    );
    finish(handle);
    notify(3);
}

#[test]
fn async_calls_can_finish_after_the_end() {
    for point in POINTS {
        let handle = mount();
        let started = start_loading(handle);
        during(point, move |handle| {
            // SAFETY: nothing uses the handle afterwards.
            unsafe { destroy(handle) };
            log("destroyed");
            started.into_iter().for_each(|finish| finish());
        });
        if point == During::Method {
            send(handle, "call");
        } else {
            // SAFETY: the handle is live until the nested call.
            unsafe { tick(handle, 17.0, 60.0, 100.0, 1.0) };
        }
        let mut log = take_log();
        log.retain(|line| line != "section cleanup");
        let expected: &[&str] = match point {
            During::Method => &["destroyed", "returned to Rust", "handler done", "cleanup"],
            _ => &["destroyed", "returned to Rust", "cleanup"],
        };
        let destroyed = log.iter().position(|line| line == "destroyed").unwrap();
        assert_eq!(log[destroyed..], *expected, "{point:?}");
        DEMO.set(None);
        take_log();
    }
}

#[test]
fn a_blocked_frame_names_the_method_once_per_call() {
    let handle = mount();
    let messages = Rc::new(RefCell::new(Vec::new()));
    for _ in 0..2 {
        let messages = Rc::clone(&messages);
        during(During::Method, move |handle| {
            // SAFETY: the handle is live.
            let mobile = unsafe { borrow(handle) }.unwrap();
            for _ in 0..3 {
                let held = mobile
                    .runtime
                    .hold_frame(|message| messages.borrow_mut().push(message.to_owned()));
                assert!(held);
            }
        });
        send(handle, "call");
    }
    let messages = messages.borrow();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(messages[0].contains("`demo.block`"), "{messages:?}");
    finish(handle);
}

#[test]
fn a_handler_with_an_answer_runs_at_once_during_every_callback() {
    for point in POINTS {
        let handle = mount();
        start_loading(handle);
        during(point, |_| {
            assert_eq!(ask(5).as_deref(), Some(&b"\x03\0\0\0yes"[..]));
        });
        if point == During::Method {
            send(handle, "call");
        } else {
            // SAFETY: the handle is live.
            unsafe { tick(handle, 17.0, 60.0, 100.0, 1.0) };
        }
        let requested = LOG.with_borrow(|log| log.contains(&"request frame".to_owned()));
        assert!(requested, "{point:?}");
        draw(handle);
        let log = take_log();
        let at = |line: &str| log.iter().position(|logged| logged == line);
        let returned = at("returned to Rust");
        assert!(at("handler 1 5") < returned, "{point:?}: {log:?}");
        assert!(at("section cleanup").is_some(), "{point:?}: {log:?}");
        assert!(at("effect") > returned, "{point:?}: {log:?}");
        finish(handle);
        assert_eq!(ask(6), None);
    }
}

#[test]
fn a_window_can_open_and_close_while_another_one_runs() {
    for point in POINTS {
        let second = Rc::new(Cell::new(std::ptr::null_mut()));
        let opened = second.clone();
        let log = run(point, move |_| {
            opened.set(open());
            assert!(!opened.get().is_null());
            assert!(draw(opened.get()), "the window has nothing to draw yet");
            let closed = open();
            // SAFETY: nothing uses the handle afterwards.
            unsafe { destroy(closed) };
        });
        assert!(
            after_return(&log).contains(&"request frame".to_owned()),
            "{point:?}: {log:?}"
        );
        // SAFETY: the handle is live.
        let state = unsafe { borrow(second.get()) }.unwrap();
        assert_eq!(state.runtime.lifecycle(), RuntimeLifecycle::Running);
        drop(state);
        draw(second.get());
        assert!(take_log().contains(&"present".to_owned()), "{point:?}");
        assert_eq!(windows(), 2);
        // SAFETY: nothing uses the handle afterwards.
        unsafe { destroy(second.get()) };
        finish(HANDLE.get());
        assert_eq!(windows(), 0);
    }
}

#[test]
fn a_window_that_cannot_start_while_another_one_runs_stays_empty() {
    let failed = Rc::new(Cell::new(std::ptr::null_mut()));
    let opened = failed.clone();
    run(During::Method, move |_| {
        REFUSED.set(true);
        opened.set(open());
    });
    REFUSED.set(false);
    draw(failed.get());
    assert!(!take_log().contains(&"present".to_owned()));
    // SAFETY: nothing uses the handle afterwards.
    unsafe { destroy(failed.get()) };
    assert_eq!(windows(), 1);
    finish(HANDLE.get());
}

#[test]
fn code_knows_the_host_of_its_window() {
    fn host(handle: *mut c_void) -> usize {
        // SAFETY: the handle is live.
        let mobile = unsafe { borrow(handle) }.unwrap();
        mobile
            .runtime
            .run(|| whisker_runtime::window_host() as usize)
    }

    HOST.set(1);
    let first = mount();
    HOST.set(2);
    let second = open();
    assert_eq!((host(first), host(second)), (1, 2));
    assert!(
        shared_runtime()
            .enter(whisker_runtime::window_host)
            .is_null()
    );
    // SAFETY: the handle is live.
    let mobile = unsafe { borrow(second) }.unwrap();
    mobile.runtime.run(|| {
        assert_eq!(whisker_runtime::window_host() as usize, 2);
        // SAFETY: nothing uses the handle afterwards.
        unsafe { destroy(second) };
        assert!(whisker_runtime::window_host().is_null());
    });
    finish(first);
}

fn windows() -> usize {
    shared_runtime().windows()
}

/// Posts a closure and wakes a task from another thread, and runs what the event loop was asked to.
fn work_arrives() -> Vec<String> {
    let (ready, waiting) = std::sync::mpsc::channel::<Waker>();
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    let post = shared_runtime().enter(|| {
        spawn_local(async move {
            std::future::poll_fn(|context| {
                if finished.load(Ordering::SeqCst) {
                    return Poll::Ready(());
                }
                ready.send(context.waker().clone()).unwrap();
                Poll::Pending
            })
            .await;
            log("task done");
        });
        whisker_runtime::runtime_dispatcher().unwrap()
    });
    run_event_loop();
    std::thread::spawn(move || {
        let waker = waiting.recv().unwrap();
        done.store(true, Ordering::SeqCst);
        waker.wake();
        post.post(|| log("posted"));
    })
    .join()
    .unwrap();
    run_event_loop();
    take_log()
}

#[test]
fn work_goes_on_without_a_window_on_screen() {
    let both = ["task done", "posted"].map(str::to_owned);
    let ran = |log: &[String]| both.iter().all(|line| log.contains(line));

    let handle = mount();
    // SAFETY: the handle is live.
    unsafe {
        assert!(pause(handle));
        assert!(ran(&work_arrives()), "paused");
        assert!(resume(handle));
        draw(handle);
    }
    finish(handle);
    assert!(ran(&work_arrives()), "closed");

    let handle = mount();
    run_event_loop();
    take_log();
    shared_runtime().enter(|| spawn_local(async { log("task done") }));
    assert_eq!(run_event_loop(), 0, "the frames of the window drive it");
    assert_eq!(take_log(), ["request frame"]);
    draw(handle);
    assert!(take_log().contains(&"task done".to_owned()));
    finish(handle);
}

#[test]
fn what_a_window_was_asked_to_do_is_done_when_it_closes_first() {
    let handle = mount();
    draw(handle);
    run_event_loop();
    shared_runtime().enter(|| spawn_local(async { log("task done") }));
    // SAFETY: nothing uses the handle afterwards.
    unsafe { destroy(handle) };
    run_event_loop();
    assert!(take_log().contains(&"task done".to_owned()));
    DEMO.set(None);
}

#[test]
fn the_values_of_the_runtime_outlive_every_window() {
    whisker_runtime::runtime_local! {
        static COUNT: Cell<i32> = Cell::new(0);
    }
    for expected in 1..=3 {
        let handle = mount();
        let count = shared_runtime().enter(|| {
            COUNT.with(|count| {
                count.set(count.get() + 1);
                count.get()
            })
        });
        assert_eq!(count, expected);
        finish(handle);
    }
}

thread_local! {
    static OPENED: RefCell<Vec<(String, f32, f32, usize)>> = const { RefCell::new(Vec::new()) };
}

extern "C" fn open_window(options: *const MobileWindowOptions) -> bool {
    if REFUSED.get() {
        return false;
    }
    // SAFETY: the options are valid during the call, and the title is UTF-8.
    let (title, options) = unsafe {
        let options = &*options;
        let title = std::slice::from_raw_parts(options.title.ptr.cast(), options.title.len);
        (String::from_utf8(title.to_vec()).unwrap(), options)
    };
    let handle = open();
    HANDLE.set(handle);
    let opened = (title, options.width, options.height, handle as usize);
    OPENED.with_borrow_mut(|windows| windows.push(opened));
    true
}

extern "C" fn close_window(window: *mut c_void) {
    log(format!("close {}", window as usize));
}

fn startup() {
    log("startup");
    app_host::on_reopen(Rc::new(|| log("reopen")));
}

#[test]
fn rust_opens_windows_through_the_host() {
    let host = MobileAppHost {
        open_window: Some(open_window),
        focus_window: None,
        close_window: Some(close_window),
        exit: None,
    };
    // SAFETY: the functions live as long as the process.
    unsafe { crate::ffi_app::set_app_host(&host) };
    use_test_loop();
    assert!(crate::ffi_app::start(Application::Window(application)));
    assert!(!crate::ffi_app::reopen());
    assert!(!crate::ffi_app::start(Application::Startup(startup)));
    assert_eq!(windows(), 0);
    assert!(crate::ffi_app::reopen());
    assert_eq!(take_log(), ["startup", "reopen"]);

    HOST.set(5);
    let content = || {
        log("content");
        application()
    };
    let options = WindowOptions::new("Größe").size(300.0, 200.0);
    let window = shared_runtime()
        .enter(|| app_host::open_window(&options, Rc::new(content)))
        .unwrap();
    let opened = OPENED.take();
    assert_eq!(opened, [("Größe".to_owned(), 300.0, 200.0, opened[0].3)]);
    draw(HANDLE.get());
    assert_eq!(
        take_log().iter().filter(|line| *line == "content").count(),
        1
    );
    shared_runtime().enter(|| {
        app_host::focus_window(window);
        app_host::close_window(window);
        app_host::exit_app();
    });
    assert_eq!(take_log(), ["close 5"]);
    finish(HANDLE.get());

    REFUSED.set(true);
    let refused = shared_runtime().enter(|| app_host::open_window(&options, Rc::new(application)));
    REFUSED.set(false);
    assert!(matches!(
        refused,
        Err(whisker_runtime::ModuleError::Host { .. })
    ));
    assert_eq!(windows(), 0);
}
