//! Handlers of `#[whisker::handlers]` that the Host waits for.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use whisker::__module::ask_packed;
use whisker::prelude::*;
use whisker::test::{mount, set_host, settled};
use whisker::{
    Done, EventCallback, Handlers, ModuleContext, ModuleError, NativeSurface, Owner, SurfaceHandle,
    ViewContext,
};
use whisker_runtime::{RuntimeContext, RuntimeWakeHandle};

#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Cover,
    Contain,
}

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
pub struct Size {
    width: f64,
    fit: Option<Fit>,
}

#[whisker::view]
pub struct Canvas {
    on_frame: EventCallback<f64, bool>,
    on_measure: EventCallback<Size, Size>,
    pub steps: RwSignal<Vec<String>>,
}

#[whisker::methods(Canvas)]
pub trait CanvasSpec {
    #[prop(default = false)]
    fn set_asks_early(&self, asks: bool);
    fn redraw(&self);
}

#[whisker::handlers]
impl Canvas {
    fn frame(&self, time: f64) -> bool {
        self.step(format!("frame {time}"));
        if time == 1.0 {
            self.redraw_twice();
        }
        assert!(time >= 0.0, "a frame before the first");
        self.on_frame.run(time).unwrap_or(true)
    }

    fn resized(&self, size: Size) -> Size {
        let answer = self.on_measure.run(size.clone());
        answer.unwrap_or(size)
    }

    fn name(&self, prefix: String) -> String {
        format!("{prefix}é")
    }

    fn count(&self) -> i64 {
        self.steps.get().len() as i64
    }

    fn destroyed(&self) -> Done {
        self.step("destroyed".into());
        Done
    }

    fn told(&self) {
        self.step("told".into());
    }
}

impl Canvas {
    fn step(&self, step: String) {
        self.steps.update(|steps| steps.push(step));
    }

    fn redraw_twice(&self) {
        self.redraw();
        self.redraw();
    }
}

struct FakeCanvas {
    context: ViewContext<Canvas>,
    handlers: Handlers<Canvas>,
    early: Cell<Option<Option<bool>>>,
    redraws: Cell<u32>,
}

impl CanvasSpec for FakeCanvas {
    fn new(context: ViewContext<Canvas>) -> Self {
        Self {
            handlers: context.handlers.clone(),
            context,
            early: Cell::default(),
            redraws: Cell::default(),
        }
    }

    fn set_asks_early(&self, asks: bool) {
        if asks {
            self.early.set(Some(self.handlers.frame(0.5)));
        }
    }

    fn redraw(&self) {
        self.redraws.set(self.redraws.get() + 1);
        self.handlers.told();
        self.handlers.frame(2.0);
    }
}

#[whisker::test]
async fn the_answer_is_there_when_the_call_returns() {
    let fakes = set_host::<Canvas, FakeCanvas>();
    let canvas = ElementRef::<Canvas>::new();
    let allowed = RwSignal::new(true);
    mount(render! {
        View {
            Canvas(
                element_ref: canvas,
                on_frame: move |time| time < 10.0 && allowed.get(),
                on_measure: |size: Size| Size { width: size.width * 2.0, fit: Some(Fit::Contain) },
            )
            Canvas()
        }
    });
    settled().await;
    let [first, second] = &fakes.alive()[..] else {
        panic!("two canvases");
    };
    assert_eq!(first.handlers.frame(3.0), Some(true));
    allowed.set(false);
    assert_eq!(first.handlers.frame(4.0), Some(false));
    assert_eq!(second.handlers.frame(20.0), Some(true), "nobody listens");
    let size = Size {
        width: 2.0,
        fit: None,
    };
    let doubled = Size {
        width: 4.0,
        fit: Some(Fit::Contain),
    };
    assert_eq!(first.handlers.resized(size.clone()), Some(doubled));
    assert_eq!(second.handlers.resized(size.clone()), Some(size));
    assert_eq!(first.handlers.name("a".into()).as_deref(), Some("aé"));
    assert_eq!(first.handlers.count(), Some(2));
    first.handlers.destroyed();
    assert_eq!(first.handlers.count(), Some(3));
}

#[whisker::test]
async fn it_runs_while_rust_waits_for_the_host_and_before_notifications() {
    let fakes = set_host::<Canvas, FakeCanvas>();
    let canvas = ElementRef::<Canvas>::new();
    mount(render! { Canvas(element_ref: canvas, asks_early: true, on_frame: |_| false) });
    settled().await;
    let fake = &fakes.alive()[0];
    assert_eq!(fake.early.get(), Some(Some(false)), "asked inside a frame");

    let steps = canvas.steps;
    steps.set(Vec::new());
    canvas.redraw();
    settled().await;
    assert_eq!(steps.get(), ["frame 2", "told"]);
}

#[whisker::test]
async fn an_effect_sees_the_change_later_and_is_not_subscribed_by_the_call() {
    let fakes = set_host::<Canvas, FakeCanvas>();
    let canvas = ElementRef::<Canvas>::new();
    mount(render! { Canvas(element_ref: canvas) });
    settled().await;
    let fake = fakes.alive().remove(0);
    let steps = canvas.steps;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let asked = Rc::new(Cell::new(0));
    let (sink, count) = (seen.clone(), asked.clone());
    effect(move || sink.borrow_mut().push(steps.get().len()));
    effect(move || {
        count.set(count.get() + 1);
        fake.handlers.count();
    });
    settled().await;
    fakes.alive()[0].handlers.frame(1.0);
    assert_eq!(*seen.borrow(), [0]);
    assert_eq!(fakes.alive()[0].redraws.get(), 0);
    settled().await;
    assert_eq!(fakes.alive()[0].redraws.get(), 2);
    assert_eq!(seen.borrow()[..2], [0, 1]);
    assert_eq!(asked.get(), 1);
}

#[whisker::test]
async fn after_the_view_has_gone_there_is_no_answer() {
    let fakes = set_host::<Canvas, FakeCanvas>();
    let shown = RwSignal::new(true);
    mount(render! { View { Show(when: move || shown.get()) { Canvas() } } });
    settled().await;
    let fake = fakes.alive().remove(0);
    shown.set(false);
    settled().await;
    assert_eq!(fake.handlers.frame(1.0), None);
    fake.handlers.destroyed();
}

#[whisker::test]
async fn a_panic_reaches_the_boundary_and_gives_no_answer() {
    let fakes = set_host::<Gate, FakeGate>();
    let caught = Rc::new(RefCell::new(Vec::new()));
    let sink = caught.clone();
    let _gate = Owner::new(None).with(|| {
        whisker::error::set_error_boundary(move |error| sink.borrow_mut().push(error.message));
        Owner::new(None).with(|| Gate::new(false).unwrap())
    });
    let fake = fakes.alive().remove(0);
    assert_eq!(fake.handlers.may_pass(-1), None);
    assert_eq!(fake.handlers.may_pass(1), Some(true));
    settled().await;
    assert_eq!(caught.borrow().len(), 1);
    assert!(caught.borrow()[0].contains("a negative person"));
}

#[whisker::module]
struct Gate {
    log: RwSignal<Vec<i32>>,
}

#[whisker::methods(Gate)]
trait GateSpec {
    fn new(asks: bool) -> Result<Self, ModuleError>;
    fn open(&self);
    fn end_and_ask(&self) -> Result<bool, ModuleError>;
}

#[whisker::handlers]
impl Gate {
    fn may_pass(&self, person: i32) -> bool {
        assert!(person >= 0, "a negative person");
        self.log.update(|log| log.push(person));
        if person == 0 {
            self.close();
        }
        person != 13
    }

    fn arrived(&self) {
        self.open();
    }

    fn paint(&self, width: i32, surface: NativeSurface, height: i32) -> Done {
        assert!(matches!(
            surface.handle(),
            SurfaceHandle::CoreAnimationLayer(_)
        ));
        self.log.set(vec![width, height]);
        Done
    }
}

/// Returns what tells whether someone still has it.
fn surface() -> (NativeSurface, std::rc::Weak<()>) {
    let owner = Rc::new(());
    let alive = Rc::downgrade(&owner);
    let handle = SurfaceHandle::CoreAnimationLayer(std::ptr::NonNull::dangling());
    (NativeSurface::__new(handle, Some(owner)), alive)
}

struct FakeGate {
    handlers: Handlers<Gate>,
}

impl GateSpec for FakeGate {
    fn new(context: ModuleContext<Gate>, asks: bool) -> Result<Self, ModuleError> {
        if asks {
            context.handlers.may_pass(1);
        }
        context.handlers.arrived();
        Ok(Self {
            handlers: context.handlers,
        })
    }

    fn open(&self) {
        assert_eq!(self.handlers.may_pass(7), Some(true));
    }

    fn end_and_ask(&self) -> Result<bool, ModuleError> {
        self.handlers.end();
        Ok(self.handlers.may_pass(1).is_some())
    }
}

#[whisker::test]
async fn an_object_answers_from_the_moment_its_constructor_has_finished() {
    let fakes = set_host::<Gate, FakeGate>();
    let gate = Gate::new(false).unwrap();
    assert_eq!(gate.log.get(), [7], "asked while `new` applied `arrived`");
    let fake = fakes.alive().remove(0);
    assert_eq!(fake.handlers.may_pass(13), Some(false));
    assert_eq!(fake.handlers.may_pass(0), Some(true), "it closed itself");
    assert_eq!(fake.handlers.may_pass(1), None);
    assert_eq!(gate.log.get(), [7, 13, 0]);
}

#[whisker::test]
async fn an_object_the_host_has_ended_does_not_answer() {
    set_host::<Gate, FakeGate>();
    let gate = Gate::new(false).unwrap();
    assert_eq!(gate.end_and_ask(), Ok(false));
}

#[whisker::test]
#[should_panic(expected = "after the constructor")]
async fn a_constructor_cannot_ask() {
    set_host::<Gate, FakeGate>();
    let _ = Gate::new(true);
}

#[whisker::test]
async fn another_thread_cannot_ask() {
    let fakes = set_host::<Gate, FakeGate>();
    let _gate = Gate::new(false).unwrap();
    let handlers = fakes.alive()[0].handlers.clone();
    let asked = std::thread::spawn(move || handlers.may_pass(1)).join();
    let message = *asked.unwrap_err().downcast::<String>().unwrap();
    assert!(
        message.contains("only called on the UI thread"),
        "{message}"
    );
}

#[test]
fn each_object_answers_in_its_own_runtime() {
    let runtimes = [(); 2].map(|_| RuntimeContext::new(RuntimeWakeHandle::new(|| {})));
    let [first, second] = runtimes.each_ref().map(|runtime| {
        runtime.enter(|| {
            let fakes = set_host::<Gate, FakeGate>();
            let gate = Gate::new(false).unwrap();
            (gate, fakes.alive().remove(0).handlers.clone())
        })
    });
    assert_eq!(first.1.may_pass(1), Some(true), "outside every runtime");
    runtimes[0].enter(|| assert_eq!(second.1.may_pass(2), Some(true)));
    assert_eq!(runtimes[0].enter(|| first.0.log.get()), [7, 1]);
    assert_eq!(runtimes[1].enter(|| second.0.log.get()), [7, 2]);
    runtimes[0].shutdown();
    assert_eq!(first.1.may_pass(3), None);
    assert_eq!(second.1.may_pass(13), Some(false));
}

#[whisker::test]
async fn generated_glue_gets_packed_bytes() {
    let fakes = set_host::<Gate, FakeGate>();
    let gate = Gate::new(false).unwrap();
    let ask = |handler, person: i32| {
        let id = whisker::__module::Module::id(gate).number();
        ask_packed(id, handler, &person.to_le_bytes(), None, <[u8]>::to_vec)
    };
    assert_eq!(ask(0, 1), Some(vec![1]));
    assert_eq!(ask(0, 13), Some(vec![0]));
    fakes.alive()[0].handlers.end();
    assert_eq!(ask(0, 1), None);
}

#[whisker::test]
async fn a_surface_goes_beside_the_packed_bytes() {
    let fakes = set_host::<Gate, FakeGate>();
    let gate = Gate::new(false).unwrap();
    let (target, alive) = surface();
    fakes.alive()[0].handlers.paint(4, target.clone(), 3);
    assert_eq!(gate.log.get(), [4, 3]);
    let bytes: Vec<u8> = [5_i32, 6].into_iter().flat_map(i32::to_le_bytes).collect();
    let id = whisker::__module::Module::id(gate).number();
    ask_packed(id, 2, &bytes, Some(&target), |_| ()).unwrap();
    assert_eq!(gate.log.get(), [5, 6]);
    drop(target);
    assert!(alive.upgrade().is_none());
}

type ViewFrame = Box<dyn FnOnce(f64)>;
thread_local!(static FRAMES: RefCell<Vec<ViewFrame>> = RefCell::default());

#[whisker::test]
async fn a_view_that_has_left_gets_no_frame() {
    whisker::__module::set_view_frames(|frame| FRAMES.with_borrow_mut(|all| all.push(frame)));
    let run = || {
        for frame in FRAMES.take() {
            frame(1500.0);
        }
    };
    let fakes = set_host::<Canvas, FakeCanvas>();
    let shown = RwSignal::new(true);
    mount(render! { Show(when: move || shown.get()) { Canvas() } });
    settled().await;
    let fake = &fakes.alive()[0];
    let seen = Rc::new(RefCell::new(Vec::new()));
    let ask = || {
        let seen = seen.clone();
        let see = move |time| seen.borrow_mut().push(time);
        fake.context.request_frame(see);
    };
    ask();
    run();
    run();
    assert_eq!(seen.take(), [1.5], "in seconds, and once");
    ask();
    shown.set(false);
    settled().await;
    run();
    assert!(seen.take().is_empty());
}
