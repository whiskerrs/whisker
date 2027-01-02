use std::ptr::NonNull;

use whisker::__module::{ViewClass, ask_named, attach_view};
use whisker::runtime::value::WhiskerValue;
use whisker::test::{Fakes, mount, set_host, settled};
use whisker::{Handlers, ViewContext};

use super::*;

type Log = Rc<RefCell<Vec<String>>>;
type OnFrame = Rc<RefCell<Option<Box<dyn FnOnce()>>>>;

#[derive(Default)]
struct Renderer {
    log: Log,
    /// What happens during the next frame.
    on_frame: OnFrame,
    drawn: Option<RwSignal<u32>>,
}

impl SurfaceDelegate for Renderer {
    fn created(&mut self, _: NativeSurface, size: SurfaceSize) {
        self.drawn.get_or_insert_with(|| RwSignal::new(0));
        self.log
            .borrow_mut()
            .push(format!("created {}", size.width));
    }

    fn resized(&mut self, size: SurfaceSize) {
        self.log
            .borrow_mut()
            .push(format!("resized {}", size.width));
    }

    fn frame(&mut self, frame: FrameInfo) {
        let drawn = self.drawn.unwrap();
        drawn.set(drawn.get_untracked() + 1);
        let action = self.on_frame.borrow_mut().take();
        if let Some(action) = action {
            action();
        }
        let frame = format!("frame {}", frame.timestamp.as_secs());
        self.log.borrow_mut().push(frame);
    }

    fn destroyed(&mut self) {
        self.log.borrow_mut().push("destroyed".into());
    }
}

struct FakeTarget {
    handlers: Handlers<TargetView>,
    requests: Cell<u32>,
    texture_view: Cell<bool>,
}

impl TargetViewSpec for FakeTarget {
    fn new(context: ViewContext<TargetView>) -> Self {
        Self {
            handlers: context.handlers,
            requests: Cell::default(),
            texture_view: Cell::default(),
        }
    }

    fn set_texture_view(&self, texture_view: bool) {
        self.texture_view.set(texture_view);
    }

    fn request_frame(&self) {
        self.requests.set(self.requests.get() + 1);
    }
}

/// The second value tells whether someone still has the first.
fn native_surface() -> (NativeSurface, Weak<()>) {
    let alive = Rc::new(());
    let weak = Rc::downgrade(&alive);
    let handle = SurfaceHandle::CoreAnimationLayer(NonNull::dangling());
    (NativeSurface::__new(handle, Some(alive)), weak)
}

impl FakeTarget {
    fn create(&self) -> Weak<()> {
        let (target, alive) = native_surface();
        self.handlers.created(target, 4, 3, 1.0);
        alive
    }
}

struct Stage {
    fakes: Fakes<FakeTarget>,
    surface: Surface,
    log: Log,
    on_frame: OnFrame,
}

fn stage() -> Stage {
    let renderer = Renderer::default();
    let (log, on_frame) = (renderer.log.clone(), renderer.on_frame.clone());
    Stage {
        fakes: set_host::<TargetView, FakeTarget>(),
        surface: Surface::new(renderer),
        log,
        on_frame,
    }
}

impl Stage {
    fn took(&self) -> Vec<String> {
        self.log.take()
    }
}

#[whisker::test]
async fn frames_stop_after_one_unless_requested_or_continuous() {
    let stage = stage();
    let surface = stage.surface.clone();
    mount(render! { SurfaceView(surface: surface, style: css!()) });
    settled().await;
    let target = stage.fakes.alive().remove(0);
    target.create();
    assert_eq!(target.handlers.frame(1.0), Some(false));
    stage.surface.request_frame();
    settled().await;
    assert_eq!(target.requests.get(), 1);
    assert_eq!(target.handlers.frame(2.0), Some(false));
    stage.surface.set_continuous(true);
    stage.surface.request_frame();
    settled().await;
    assert_eq!(target.requests.get(), 2, "one wakes the Host");
    assert_eq!(target.handlers.frame(3.0), Some(true));
    stage.surface.request_frame();
    settled().await;
    assert_eq!(target.requests.get(), 2, "the Host is awake");
    stage.surface.set_continuous(false);
    assert_eq!(target.handlers.frame(4.0), Some(false));
    target.handlers.resized(8, 6, 2.0);
    let log = ["created 4", "frame 1", "frame 2", "frame 3", "frame 4"];
    let log: Vec<_> = log.into_iter().chain(["resized 8"]).collect();
    assert_eq!(stage.took(), log);
}

#[whisker::test]
async fn continuous_rendering_can_start_before_there_is_a_view() {
    let stage = stage();
    stage.surface.set_continuous(true);
    let surface = stage.surface.clone();
    mount(render! {
        SurfaceView(surface: surface, style: css!(), android_view: AndroidView::TextureView)
    });
    settled().await;
    let target = stage.fakes.alive().remove(0);
    assert!(target.texture_view.get());
    assert_eq!(target.handlers.frame(0.0), Some(false), "no target yet");
    target.create();
    assert_eq!(target.handlers.frame(1.0), Some(true));
    assert_eq!(target.requests.get(), 0);
}

#[whisker::test]
async fn a_target_ends_once_whichever_side_ends_it() {
    let stage = stage();
    let is_shown = RwSignal::new(true);
    let surface = stage.surface.clone();
    mount(render! {
        View { Show(when: move || is_shown.get()) { SurfaceView(surface: surface.clone(), style: css!()) } }
    });
    settled().await;
    let target = stage.fakes.alive().remove(0);
    let first = target.create();
    assert!(first.upgrade().is_some());
    target.handlers.destroyed();
    assert!(first.upgrade().is_none(), "released with the target");
    target.handlers.destroyed();
    assert_eq!(target.handlers.frame(1.0), Some(false));
    let second = target.create();
    assert_eq!(stage.took(), ["created 4", "destroyed", "created 4"]);

    is_shown.set(false);
    settled().await;
    assert_eq!(stage.took(), ["destroyed"]);
    assert!(second.upgrade().is_none());
    target.handlers.destroyed();
    assert_eq!(target.handlers.frame(2.0), None);
    assert_eq!(stage.took(), [""; 0]);
}

#[whisker::test]
async fn what_the_delegate_created_stays_when_the_surface_is_shown_again() {
    let stage = stage();
    let is_shown = RwSignal::new(true);
    let surface = stage.surface.clone();
    mount(render! {
        View { Show(when: move || is_shown.get()) { SurfaceView(surface: surface.clone(), style: css!()) } }
    });
    for frame in [1.0, 2.0] {
        settled().await;
        let target = stage.fakes.alive().remove(0);
        target.create();
        target.handlers.frame(frame);
        is_shown.set(false);
        settled().await;
        is_shown.set(true);
    }
    let once = ["created 4", "frame 1", "destroyed"];
    let again = ["created 4", "frame 2", "destroyed"];
    assert_eq!(stage.took(), [once, again].concat());
}

#[whisker::test]
async fn a_target_that_ends_during_a_frame_is_released_after_it() {
    let stage = stage();
    let surface = stage.surface.clone();
    mount(render! { SurfaceView(surface: surface, style: css!()) });
    settled().await;
    let target = stage.fakes.alive().remove(0);
    let alive = target.create();
    stage.surface.set_continuous(true);
    let (during, seen) = (target.clone(), alive.clone());
    *stage.on_frame.borrow_mut() = Some(Box::new(move || {
        during.handlers.resized(5, 5, 1.0);
        during.handlers.destroyed();
        assert_eq!(during.handlers.frame(9.0), Some(false));
        assert!(seen.upgrade().is_some());
    }));
    assert_eq!(target.handlers.frame(1.0), Some(false));
    assert!(alive.upgrade().is_none());
    let log = ["created 4", "frame 1", "resized 5", "destroyed"];
    assert_eq!(stage.took(), log);
    target.create();
    assert_eq!(target.handlers.frame(2.0), Some(true));
}

#[whisker::test]
async fn the_last_of_two_views_shows_the_surface() {
    let stage = stage();
    let has_second = RwSignal::new(true);
    let surfaces = [stage.surface.clone(), stage.surface.clone()];
    let [first, second] = surfaces;
    mount(render! {
        View {
            SurfaceView(surface: first, style: css!())
            Show(when: move || has_second.get()) { SurfaceView(surface: second.clone(), style: css!()) }
        }
    });
    settled().await;
    let targets = stage.fakes.alive();
    let released = targets[0].create();
    let kept = targets[1].create();
    assert!(released.upgrade().is_none());
    assert_eq!(targets[0].handlers.frame(1.0), Some(false));
    targets[0].handlers.resized(9, 9, 1.0);
    targets[0].handlers.destroyed();
    assert!(kept.upgrade().is_some());
    targets[1].handlers.frame(2.0);
    stage.surface.request_frame();
    settled().await;
    let requests = [0, 1].map(|index: usize| targets[index].requests.get());
    assert_eq!(requests, [0, 1]);
    has_second.set(false);
    settled().await;
    let log = [
        "created 4",
        "destroyed",
        "created 4",
        "frame 2",
        "destroyed",
    ];
    assert_eq!(stage.took(), log);
}

#[whisker::test]
async fn cpp_asks_by_the_names_of_the_handlers() {
    let stage = stage();
    let surface = stage.surface.clone();
    mount(render! { SurfaceView(surface: surface, style: css!()) });
    settled().await;
    stage.fakes.alive()[0].create();
    let view = stage.surface.inner.shown.borrow().as_ref().unwrap().view;
    let id = attach_view(view, ViewClass::cpp()).0.number();
    let (target, alive) = native_surface();
    let ask = |name: &str, arguments: WhiskerValue, surface: Option<&NativeSurface>| {
        ask_named(id, name, &arguments, surface)
    };
    let size = || {
        let [width, height] = [5, 6].map(WhiskerValue::Int);
        WhiskerValue::Array(vec![width, height, WhiskerValue::Float(2.0)])
    };
    let done = Some(WhiskerValue::Null);
    assert_eq!(ask("created", size(), None), None);
    assert_eq!(ask("created", size(), Some(&target)), done);
    drop(target);
    assert_eq!(ask("resized", size(), None), done);
    let frame = ask("frame", WhiskerValue::Float(1.5), None);
    assert_eq!(frame, Some(WhiskerValue::Bool(false)));
    assert!(alive.upgrade().is_some());
    assert_eq!(ask("destroyed", WhiskerValue::Null, None), done);
    assert!(alive.upgrade().is_none());
    let log = [
        "created 4",
        "destroyed",
        "created 5",
        "resized 5",
        "frame 1",
    ];
    let log: Vec<_> = log.into_iter().chain(["destroyed"]).collect();
    assert_eq!(stage.took(), log);
}

#[test]
fn cpp_learns_which_object_to_ask() {
    let schema = whisker::__view::cpp_element::<TargetView>().schema;
    assert_eq!(schema.properties.last().unwrap().name, "whisker-object");
    assert!(schema.events.is_empty(), "every handler has an answer");
}

#[test]
fn a_surface_can_end_after_its_runtime() {
    use whisker::runtime::{RuntimeContext, RuntimeWakeHandle};

    let context = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
    let surface = context.enter(|| Surface::new(Renderer::default()));
    surface.request_frame();
    context.shutdown();
    surface.request_frame();
    drop(surface);
}
