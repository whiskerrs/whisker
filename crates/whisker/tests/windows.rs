//! Several windows that share one runtime.

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

use whisker::__module::RustViews;
use whisker::animation::{AnimConfig, AnimationController};
use whisker::prelude::*;
use whisker::runtime::reactive::remount_components_for;
use whisker::runtime::view::{Element, run_view_member};
use whisker::test::set_host;
use whisker::window::{self, Window, WindowOptions};
use whisker::{
    Handlers, ModuleContext, ModuleError, Owner, RuntimeInstance, RuntimeLifecycle, SurfaceRuntime,
    ViewContext, app, back, focus, runtime_local, viewport,
};
use whisker_engine::whisker_protocol::{
    MeasuredSize, MeasurementMetrics, MeasurementPayload, MeasurementRequest, MeasurementResponse,
    SurfaceId, WhiskerValue,
};
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_engine::{LayoutOptions, MeasurementProvider, RecordingRenderer};
use whisker_runtime::app_host::{AppHost, Application, reopen, set_app_host, start_app};
use whisker_runtime::{RuntimeContext, RuntimeWakeHandle};

/// The Host of one window. It keeps the texts that it was asked to measure.
struct Host {
    runtime: Option<Rc<RuntimeInstance>>,
    renderer: RecordingRenderer,
    texts: Texts,
    wakes: Arc<AtomicUsize>,
    width: f32,
    time: f64,
}

struct Texts(Vec<String>);

impl MeasurementProvider for Texts {
    type Error = Infallible;

    fn measure_batch(
        &mut self,
        _: SurfaceId,
        requests: &[MeasurementRequest],
        responses: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Infallible> {
        for request in requests {
            let MeasurementPayload::Text(text) = &request.payload else {
                panic!("only text is measured")
            };
            self.0.push(text.text.to_string());
            responses.push(MeasurementResponse::Ready {
                key: request.key,
                environment_epoch: request.environment_epoch,
                metrics: MeasurementMetrics::from_size(MeasuredSize::new(40.0, 16.0)),
            });
        }
        Ok(())
    }
}

impl Host {
    fn open(
        app: &Rc<RuntimeContext>,
        width: f32,
        view: impl FnOnce() -> Element + 'static,
    ) -> Self {
        let mut host = Self::create(app, width);
        host.runtime().mount(view).unwrap();
        host.frame();
        host
    }

    fn create(app: &Rc<RuntimeContext>, width: f32) -> Self {
        let id = SurfaceId::new(1).unwrap();
        let wakes = Arc::new(AtomicUsize::new(0));
        let count = wakes.clone();
        let environment = StyleEnvironment::new(width, 400.0, 1.0, 14.0);
        let runtime = RuntimeInstance::with_shared_context(
            app,
            SurfaceRuntime::new(id, environment),
            RuntimeWakeHandle::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
            }),
        );
        Self {
            runtime: Some(Rc::new(runtime)),
            renderer: RecordingRenderer::new(id),
            texts: Texts(Vec::new()),
            wakes,
            width,
            time: 0.0,
        }
    }

    fn runtime(&self) -> &RuntimeInstance {
        self.runtime.as_ref().unwrap()
    }

    /// Runs `f` as an event of this window.
    fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        let result = self.runtime().run(f);
        self.runtime().drive_background().unwrap();
        result
    }

    /// Shows one frame, and gives the texts that changed.
    fn frame(&mut self) -> Vec<String> {
        self.time += 16.0;
        self.wakes.store(0, Ordering::Relaxed);
        self.texts.0.clear();
        let environment = StyleEnvironment::new(self.width, 400.0, 1.0, 14.0);
        self.runtime
            .as_ref()
            .unwrap()
            .drive_frame(
                self.time,
                environment,
                1,
                1,
                &mut self.texts,
                &mut self.renderer,
                LayoutOptions::default(),
            )
            .unwrap();
        let mut texts = std::mem::take(&mut self.texts.0);
        texts.dedup();
        texts
    }

    fn was_woken(&self) -> bool {
        self.wakes.load(Ordering::Relaxed) > 0
    }

    fn frames(&self) -> usize {
        self.renderer.frames().len()
    }

    fn close(&mut self) {
        self.runtime.take().unwrap().unmount().unwrap();
    }
}

fn app() -> Rc<RuntimeContext> {
    Rc::new(RuntimeContext::new(RuntimeWakeHandle::new(|| {})))
}

fn empty() -> Element {
    render! { View {} }
}

type Log = Rc<RefCell<Vec<String>>>;

fn log() -> (Log, impl Fn(&str) + Clone + 'static) {
    let log = Log::default();
    let push = log.clone();
    (log, move |entry: &str| push.borrow_mut().push(entry.into()))
}

whisker::runtime_local! {
    static SHARED: RwSignal<i32> = RwSignal::new(0);
}

whisker::window_local! {
    static OWN: RwSignal<i32> = RwSignal::new(0);
}

fn width() -> f32 {
    viewport().get_untracked().width
}

#[component]
fn shared_text(name: &'static str) -> Element {
    let shared = SHARED.with(|shared| *shared);
    render! { Text(value: computed(move || format!("{name} {}", shared.get()))) }
}

#[test]
fn a_shared_value_changes_every_window_that_shows_it() {
    let app = app();
    let mut a = Host::open(&app, 100.0, || render! { SharedText(name: "a") });
    let mut b = Host::open(&app, 200.0, || render! { SharedText(name: "b") });
    let mut c = Host::open(&app, 300.0, empty);
    let frames = [&a, &b, &c].map(Host::frames);
    a.run(|| SHARED.with(|shared| shared.set(1)));
    assert!(b.was_woken());
    assert!(!c.was_woken());
    assert_eq!(a.frame(), ["a 1"]);
    assert_eq!(b.frame(), ["b 1"]);
    assert!(c.frame().is_empty());
    let after = [&a, &b, &c].map(Host::frames);
    assert_eq!(after, [frames[0] + 1, frames[1] + 1, frames[2]]);
}

#[test]
fn code_stays_in_its_window_whichever_window_runs_it() {
    let app = app();
    let (seen, push) = log();
    let mut a = Host::open(&app, 100.0, empty);
    let mut b = Host::open(&app, 200.0, {
        let push = push.clone();
        move || {
            let shared = SHARED.with(|shared| *shared);
            let (in_task, in_mount, in_cleanup) = (push.clone(), push.clone(), push.clone());
            whisker::task::spawn_local(async move {
                in_task(&format!("task {}", width()));
            });
            on_mount(move || in_mount(&format!("mount {}", width())));
            effect(move || {
                shared.get();
                push(&format!("effect {}", width()));
            });
            on_cleanup(move || in_cleanup(&format!("cleanup {}", width())));
            empty()
        }
    });
    assert_eq!(seen.take(), ["effect 200", "mount 200", "task 200"]);
    a.run(|| SHARED.with(|shared| shared.set(1)));
    assert_eq!(seen.take(), ["effect 200"]);
    a.close();
    b.close();
    assert_eq!(seen.take(), ["cleanup 200"]);
}

#[test]
fn elements_of_two_windows_are_never_the_same() {
    let app = app();
    let elements: Rc<RefCell<Vec<Element>>> = Rc::default();
    let hosts: Vec<Host> = (0..3)
        .map(|_| {
            let elements = elements.clone();
            Host::open(&app, 100.0, move || {
                let root = empty();
                elements.borrow_mut().push(root);
                root
            })
        })
        .collect();
    let elements = elements.borrow();
    assert!(elements[0] != elements[1] && elements[1] != elements[2]);
    drop(hosts);
}

#[test]
fn each_window_has_its_own_value_which_goes_after_its_components() {
    let app = app();
    let (seen, push) = log();
    let mut hosts = [100.0, 200.0].map(|width| {
        let push = push.clone();
        Host::open(&app, width, move || {
            let own = OWN.with(|own| *own);
            own.set(width as i32);
            on_cleanup(move || push(&format!("component {}", own.get_untracked())));
            empty()
        })
    });
    let own = |host: &Host| host.run(|| OWN.with(|own| own.get_untracked()));
    assert_eq!(hosts.each_ref().map(own), [100, 200]);
    hosts[0].close();
    assert_eq!(seen.take(), ["component 100"]);
    assert_eq!(own(&hosts[1]), 200);
}

#[test]
fn closing_a_window_leaves_the_others_and_the_runtime() {
    let app = app();
    let (seen, push) = log();
    let mut a = Host::open(&app, 100.0, move || {
        SHARED.with(|shared| shared.set(7));
        let detached = Owner::detached_root();
        detached.with(|| on_cleanup(move || push("detached")));
        empty()
    });
    let mut b = Host::open(&app, 200.0, || render! { SharedText(name: "b") });
    a.close();
    assert_eq!(seen.take(), ["detached"]);
    b.run(|| SHARED.with(|shared| shared.set(shared.get_untracked() + 1)));
    assert_eq!(b.frame(), ["b 8"]);
    b.close();
    let again = Host::open(&app, 300.0, || render! { SharedText(name: "again") });
    assert_eq!(
        again.run(|| SHARED.with(|shared| shared.get_untracked())),
        8
    );
}

static ANSWERED: AtomicUsize = AtomicUsize::new(0);
static WAITING: Mutex<Option<Waker>> = Mutex::new(None);

whisker::runtime_local! {
    static TASK: () = {
        let shared = SHARED.with(|shared| *shared);
        whisker::task::spawn_local(async move {
            std::future::poll_fn(|cx| {
                *WAITING.lock().unwrap() = Some(cx.waker().clone());
                match ANSWERED.load(Ordering::Relaxed) {
                    0 => Poll::Pending,
                    _ => Poll::Ready(()),
                }
            })
            .await;
            shared.set(5);
        });
    };
}

#[test]
fn a_task_of_the_runtime_goes_on_when_windows_pause_and_close() {
    let app = app();
    let mut a = Host::open(&app, 100.0, empty);
    let b = Host::open(&app, 200.0, empty);
    a.run(|| TASK.with(|_| ()));
    a.runtime().pause().unwrap();
    a.close();
    ANSWERED.store(1, Ordering::Relaxed);
    WAITING.lock().unwrap().take().unwrap().wake();
    b.run(|| ());
    assert_eq!(b.run(|| SHARED.with(|shared| shared.get_untracked())), 5);
}

#[test]
fn a_posted_closure_belongs_to_no_window() {
    let app = app();
    let a = Host::open(&app, 100.0, empty);
    let dispatcher = a.run(|| whisker_runtime::runtime_dispatcher().unwrap());
    let seen = Arc::new(AtomicUsize::new(0));
    let outside = seen.clone();
    dispatcher.post(move || {
        let panicked = std::panic::catch_unwind(|| OWN.with(|_| ())).unwrap_err();
        let message = panicked.downcast_ref::<String>().unwrap();
        assert!(message.contains("`OWN` has one value for each window"));
        SHARED.with(|_| ());
        outside.store(1, Ordering::Relaxed);
    });
    a.run(|| ());
    assert_eq!(seen.load(Ordering::Relaxed), 1);
}

#[test]
fn an_animation_runs_on_the_frames_of_its_window() {
    let app = app();
    let controller: Rc<RefCell<Option<AnimationController>>> = Rc::default();
    let keep = controller.clone();
    let mut a = Host::open(&app, 100.0, empty);
    let mut b = Host::open(&app, 200.0, move || {
        *keep.borrow_mut() = Some(AnimationController::new(AnimConfig::linear(64)));
        empty()
    });
    let controller = controller.take().unwrap();
    a.run({
        let controller = controller.clone();
        move || controller.forward()
    });
    assert!(b.was_woken());
    let value = |host: &Host| host.run(|| controller.value().get_untracked());
    for _ in 0..4 {
        a.frame();
    }
    assert_eq!(value(&a), 0.0);
    b.frame();
    b.frame();
    assert!(value(&b) > 0.0);
}

#[test]
fn back_and_focus_are_for_each_window() {
    let app = app();
    let (seen, push) = log();
    let hosts = ["a", "b"].map(|name| {
        let push = push.clone();
        Host::open(&app, 100.0, move || {
            let guard = back::on_back(move || push(name));
            on_cleanup(move || drop(guard));
            empty()
        })
    });
    hosts[0].run(|| assert!(back::dispatch()));
    assert_eq!(seen.take(), ["a"]);
    hosts[1].run(|| assert!(back::dispatch()));
    assert_eq!(seen.take(), ["b"]);
    assert!(
        hosts
            .iter()
            .all(|host| host.run(|| focus::focused().is_none()))
    );
}

#[test]
fn an_error_is_shown_in_the_window_it_happened_in() {
    let app = app();
    let mut a = Host::open(&app, 100.0, empty);
    let mut b = Host::open(&app, 200.0, || {
        let shared = SHARED.with(|shared| *shared);
        render! {
            View {
            ErrorBoundary(fallback: |_, _| render! { Text(value: format!("failed {}", width())) }) {
                Text(value: computed(move || {
                    assert!(shared.get() == 0, "too much");
                    "fine".to_string()
                }))
            }
            }
        }
    });
    a.run(|| SHARED.with(|shared| shared.set(1)));
    a.frame();
    assert_eq!(b.frame(), ["failed 200"]);
}

#[component]
fn patched() -> Element {
    render! { Text(value: format!("patched {}", width())) }
}

#[test]
fn hot_reload_rebuilds_a_component_in_every_window() {
    let app = app();
    let mut hosts =
        [100.0, 200.0].map(|width| Host::open(&app, width, || render! { View { Patched() } }));
    let stats = hosts[0].run(|| remount_components_for(&[Patched::__function_id()]));
    assert_eq!(stats.remounted, 2);
    assert!(hosts[1].was_woken());
    assert_eq!(hosts[0].frame(), ["patched 100"]);
    assert_eq!(hosts[1].frame(), ["patched 200"]);
}

#[test]
fn a_reference_works_from_another_window() {
    let app = app();
    let reference: Rc<Cell<Option<ElementRef>>> = Rc::default();
    let keep = reference.clone();
    let mut a = Host::open(&app, 100.0, move || {
        let element = ElementRef::new();
        keep.set(Some(element));
        render! { Text(element_ref: element, value: "a") }
    });
    let b = Host::open(&app, 200.0, empty);
    let element = reference.get().unwrap();
    a.frame();
    b.run(|| run_view_member(element.element().unwrap(), 0, WhiskerValue::Null));
    assert!(a.was_woken());
    a.close();
    assert!(!b.run(move || element.is_bound()));
}

#[test]
fn a_task_stays_in_its_window_when_another_window_runs_it() {
    let app = app();
    let (seen, push) = log();
    let answered = Arc::new(AtomicUsize::new(0));
    let waker = Arc::new(Mutex::new(None::<Waker>));
    let a = Host::open(&app, 100.0, empty);
    let _b = Host::open(&app, 200.0, {
        let (answered, waker) = (answered.clone(), waker.clone());
        move || {
            whisker::task::spawn_local(async move {
                std::future::poll_fn(|cx| {
                    *waker.lock().unwrap() = Some(cx.waker().clone());
                    match answered.load(Ordering::Relaxed) {
                        0 => Poll::Pending,
                        _ => Poll::Ready(()),
                    }
                })
                .await;
                push(&format!("task {}", width()));
            });
            empty()
        }
    });
    a.run(|| ());
    assert!(seen.borrow().is_empty());
    answered.store(1, Ordering::Relaxed);
    waker.lock().unwrap().take().unwrap().wake();
    a.run(|| ());
    assert_eq!(seen.take(), ["task 200"]);
}

#[test]
fn a_component_that_another_window_removes_is_cleaned_up_in_its_own() {
    let app = app();
    let (seen, push) = log();
    let a = Host::open(&app, 100.0, empty);
    let mut b = Host::open(&app, 200.0, move || {
        let shared = SHARED.with(|shared| *shared);
        let push: Rc<dyn Fn(&str)> = Rc::new(push);
        render! {
            View {
                Show(when: move || shared.get() == 0) {
                    Leaving(push: push.clone())
                }
            }
        }
    });
    let frames = b.frames();
    a.run(|| SHARED.with(|shared| shared.set(1)));
    assert_eq!(seen.take(), ["cleanup 200"]);
    assert!(b.was_woken());
    b.frame();
    assert_eq!(b.frames(), frames + 1);
}

#[component]
fn leaving(push: Rc<dyn Fn(&str)>) -> Element {
    let push = push.clone();
    on_cleanup(move || push(&format!("cleanup {}", width())));
    render! { Text(value: "here") }
}

#[whisker::module]
struct Bell {
    width: RwSignal<f32>,
}

#[whisker::methods(Bell)]
trait BellSpec {
    fn new() -> Result<Self, ModuleError>;
}

#[whisker::handlers]
impl Bell {
    fn on_ring(&self) {
        self.width.set(width());
    }
}

struct FakeBell(Handlers<Bell>);

impl BellSpec for FakeBell {
    fn new(context: ModuleContext<Bell>) -> Result<Self, ModuleError> {
        Ok(Self(context.handlers))
    }
}

#[test]
fn a_handler_runs_in_the_window_that_made_the_object() {
    let app = app();
    let bells = app.enter(set_host::<Bell, FakeBell>);
    let heard: Rc<Cell<Option<RwSignal<f32>>>> = Rc::default();
    let keep = heard.clone();
    let a = Host::open(&app, 100.0, empty);
    let _b = Host::open(&app, 200.0, move || {
        keep.set(Some(Bell::new().unwrap().width));
        empty()
    });
    a.run(|| bells.alive()[0].0.on_ring());
    assert_eq!(a.run(|| heard.get().unwrap().get_untracked()), 200.0);
}

#[whisker::view]
struct Meter {}

#[whisker::methods(Meter)]
trait MeterSpec {}

struct FakeMeter(ViewContext<Meter>);

impl MeterSpec for FakeMeter {
    fn new(context: ViewContext<Meter>) -> Self {
        Self(context)
    }
}

#[test]
fn a_view_asks_its_own_window_for_a_frame() {
    thread_local!(static ASKED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) });
    whisker::__module::set_view_frames(|_| {
        ASKED.with_borrow_mut(|asked| asked.push(whisker::runtime::window_host().addr()));
    });
    let app = app();
    let meters = app.enter(set_host::<Meter, FakeMeter>);
    let meter = || render! { Meter() };
    let (a, b) = (
        Host::open(&app, 100.0, meter),
        Host::open(&app, 200.0, meter),
    );
    let mut views = [RustViews::default(), RustViews::default()];
    for (number, window) in [&a, &b].into_iter().enumerate() {
        let host = std::ptr::without_provenance_mut(number + 1);
        window.runtime().set_host(host);
        let shown = &window.renderer.frames()[0].packet.operations;
        views[number].apply(shown, true, |_, _| {});
    }
    let meters = meters.alive();
    meters[1].0.request_frame(|_| {});
    a.run(|| meters[1].0.request_frame(|_| {}));
    meters[0].0.request_frame(|_| {});
    assert_eq!(ASKED.take(), [2, 2, 1]);
}

whisker::runtime_local! {
    static CONTROLLER: AnimationController = AnimationController::new(AnimConfig::linear(64));
}

#[test]
fn an_animation_without_a_window_runs_on_the_frames_of_any() {
    let app = app();
    let mut a = Host::open(&app, 100.0, empty);
    let b = Host::open(&app, 200.0, empty);
    a.frame();
    a.run(|| CONTROLLER.with(AnimationController::forward));
    assert!(a.was_woken() && b.was_woken());
    a.frame();
    a.frame();
    let value = a.run(|| CONTROLLER.with(|controller| controller.value().get_untracked()));
    assert!(value > 0.0);
}

#[test]
fn back_and_focus_cannot_be_used_outside_a_window() {
    let app = app();
    let _a = Host::open(&app, 100.0, empty);
    for ask in [|| drop(back::on_back(|| {})), || drop(focus::focused())] {
        let panicked = app
            .enter(|| std::panic::catch_unwind(ask))
            .expect_err("it belongs to no window");
        let message = panicked.downcast_ref::<String>().unwrap();
        assert!(message.contains("has one value for each window"));
    }
}

/// The platform of an app that opens its windows itself.
struct Platform {
    app: Rc<RuntimeContext>,
    windows: RefCell<Vec<Host>>,
    asked: RefCell<Vec<String>>,
    refuses: Cell<bool>,
    forgets: Cell<bool>,
}

impl AppHost for Platform {
    fn open_window(&self, options: &WindowOptions) -> Result<(), ModuleError> {
        if self.refuses.get() {
            return Err(ModuleError::Host {
                message: "no display".into(),
            });
        }
        if self.forgets.get() {
            return Ok(());
        }
        let window = Host::create(&self.app, options.__size().map_or(100.0, |size| size.0));
        let mut windows = self.windows.borrow_mut();
        let number = windows.len() + 1;
        let runtime = window.runtime();
        runtime.set_host(std::ptr::without_provenance_mut(number));
        let content = runtime.content(Application::Startup(|| {})).unwrap();
        windows.push(window);
        self.ask(&format!("open {} {number}", options.__title()));
        drop(content);
        Ok(())
    }

    fn focus_window(&self, window: *mut c_void) {
        self.ask(&format!("focus {}", window.addr()));
    }

    fn close_window(&self, window: *mut c_void) {
        self.ask(&format!("close {}", window.addr()));
        self.windows.borrow_mut()[window.addr() - 1].close();
    }

    fn exit(&self, window: *mut c_void) {
        self.ask(&format!("exit {}", window.addr()));
    }
}

impl Platform {
    fn new() -> Rc<Self> {
        let app = Rc::new(RuntimeContext::shared(RuntimeWakeHandle::new(|| {})));
        let platform = Rc::new(Self {
            app: app.clone(),
            windows: RefCell::default(),
            asked: RefCell::default(),
            refuses: Cell::new(false),
            forgets: Cell::new(false),
        });
        set_app_host(&app, platform.clone());
        platform
    }

    fn ask(&self, what: &str) {
        self.asked.borrow_mut().push(what.into());
    }

    /// Mounts the windows that were opened, as Hosts do after the current work, and gives the
    /// texts of each.
    fn show(&self) -> Vec<Vec<String>> {
        let mut shown = Vec::new();
        for window in self.windows.borrow_mut().iter_mut() {
            let Some(runtime) = &window.runtime else {
                continue;
            };
            if runtime.lifecycle() == RuntimeLifecycle::Created {
                let content = runtime.content(Application::Startup(|| {})).unwrap();
                runtime.mount(move || content()).unwrap();
                shown.push(window.frame());
            }
        }
        shown
    }

    fn run<R>(&self, window: usize, f: impl FnOnce() -> R) -> R {
        let runtime = self.windows.borrow()[window - 1].runtime.clone().unwrap();
        runtime.run(f)
    }
}

#[test]
fn an_app_opens_windows_with_their_own_content() {
    let platform = Platform::new();
    let (first, second) = platform.app.enter(|| {
        let options = WindowOptions::new("a").size(300.0, 200.0);
        let first = window::open(options, || render! { SharedText(name: "a") }).unwrap();
        let second = window::open(WindowOptions::new("b"), || {
            render! { Text(value: format!("b {}", width())) }
        });
        (first, second.unwrap())
    });
    assert_eq!(platform.show(), [["a 0"], ["b 100"]]);
    assert_ne!(first, second);
    assert_eq!(platform.asked.take(), ["open a 1", "open b 2"]);
    assert_eq!(platform.run(1, window::current), first);
    assert_eq!(platform.run(2, window::current), second);
}

#[test]
fn the_platform_is_asked_after_the_current_work_and_only_about_open_windows() {
    let platform = Platform::new();
    let window = platform
        .app
        .enter(|| window::open(WindowOptions::new("a"), empty).unwrap());
    platform.show();
    platform.asked.take();
    platform.run(1, || {
        window.focus();
        app::exit();
        window::current().close();
        window.focus();
        platform.ask("done");
    });
    assert_eq!(
        platform.asked.take(),
        ["done", "focus 1", "exit 1", "close 1"]
    );
    platform.app.enter(|| {
        window.focus();
        window.close();
        app::exit();
    });
    assert_eq!(platform.asked.take(), ["exit 0"]);
}

#[test]
fn a_window_that_cannot_open_gives_an_error_and_leaves_nothing() {
    let open = || window::open(WindowOptions::new("a"), empty);
    let unavailable = app().enter(open);
    assert_eq!(unavailable, Err(ModuleError::Unavailable));

    let platform = Platform::new();
    platform.refuses.set(true);
    let message = |error| match error {
        Err(ModuleError::Host { message }) => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(message(platform.app.enter(open)), "no display");
    platform.refuses.set(false);
    platform.forgets.set(true);
    let forgotten = message(platform.app.enter(open));
    assert_eq!(forgotten, "the platform did not create the window");
    let embedded = Host::create(&platform.app, 100.0);
    let content = embedded.runtime().content(Application::Startup(|| {}));
    assert!(content.is_none(), "it was meant for another window");
}

#[test]
fn an_app_without_a_window_runs_and_hears_that_it_was_started_again() {
    runtime_local! {
        static MAIN: Cell<Option<Window>> = const { Cell::new(None) };
        static TICKS: Cell<u32> = const { Cell::new(0) };
    }
    fn show_main() {
        if let Some(window) = MAIN.with(Cell::get) {
            return window.focus();
        }
        window::open(WindowOptions::new("main"), || {
            MAIN.with(|main| main.set(Some(window::current())));
            on_cleanup(|| MAIN.with(|main| main.set(None)));
            empty()
        })
        .unwrap();
    }

    let platform = Platform::new();
    start_app(&platform.app, || {
        assert!(std::panic::catch_unwind(window::current).is_err());
        app::on_reopen(|| panic!("it was replaced"));
        app::on_reopen(show_main);
        whisker::task::spawn_local(async { TICKS.with(|ticks| ticks.set(1)) });
    });
    platform.app.drive_without_window();
    assert_eq!(platform.app.enter(|| TICKS.with(Cell::get)), 1);
    assert!(platform.asked.borrow().is_empty());

    assert!(reopen(&platform.app));
    platform.show();
    assert!(reopen(&platform.app));
    platform.run(1, || window::current().close());
    assert!(reopen(&platform.app));
    platform.show();
    platform.windows.borrow()[1]
        .runtime()
        .remount_root(empty)
        .unwrap();
    assert_eq!(
        platform.asked.take(),
        ["open main 1", "focus 1", "close 1", "open main 2"]
    );
}

#[test]
fn without_a_handler_starting_again_is_left_to_the_platform() {
    assert!(!reopen(&app()));
}
