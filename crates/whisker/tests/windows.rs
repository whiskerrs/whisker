//! Several windows that share one runtime.

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

use whisker::animation::{AnimConfig, AnimationController};
use whisker::prelude::*;
use whisker::runtime::reactive::remount_components_for;
use whisker::runtime::view::{Element, run_view_member};
use whisker::test::set_host;
use whisker::{
    Handlers, ModuleContext, ModuleError, Owner, RuntimeInstance, SurfaceRuntime, back, focus,
    viewport,
};
use whisker_engine::whisker_protocol::{
    MeasuredSize, MeasurementMetrics, MeasurementPayload, MeasurementRequest, MeasurementResponse,
    SurfaceId, WhiskerValue,
};
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_engine::{LayoutOptions, MeasurementProvider, RecordingRenderer};
use whisker_runtime::{RuntimeContext, RuntimeWakeHandle};

/// The Host of one window. It keeps the texts that it was asked to measure.
struct Host {
    runtime: Option<RuntimeInstance>,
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
        runtime.mount(view).unwrap();
        let mut host = Self {
            runtime: Some(runtime),
            renderer: RecordingRenderer::new(id),
            texts: Texts(Vec::new()),
            wakes,
            width,
            time: 0.0,
        };
        host.frame();
        host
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
fn leaving_the_app_starts_from_the_current_window() {
    let app = app();
    let (seen, push) = log();
    let mut hosts = [("a", 1), ("b", 2)].map(|(name, host)| {
        let push = push.clone();
        let owner = Rc::new(Cell::new(None));
        let root = owner.clone();
        let opened = Host::open(&app, 100.0, move || {
            root.set(Owner::current());
            empty()
        });
        opened
            .runtime()
            .set_host(std::ptr::without_provenance_mut(host));
        let leave = || back::set_exit_impl(move || push(name));
        opened.run(|| owner.take().unwrap().with(leave));
        opened
    });
    hosts[0].run(back::exit_app);
    app.enter(back::exit_app);
    hosts[1].close();
    app.enter(back::exit_app);
    assert_eq!(seen.take(), ["a", "b", "a"]);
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

#[test]
fn leaving_the_app_works_without_a_window() {
    let app = app();
    let left = Rc::new(Cell::new(0));
    let count = left.clone();
    let _a = Host::open(&app, 100.0, move || {
        back::set_exit_impl(move || count.set(count.get() + 1));
        empty()
    });
    app.enter(back::exit_app);
    assert_eq!(left.get(), 1);
}
