//! `#[whisker::view]`: props, events, operations and references, with fake Host objects.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use whisker::prelude::*;
use whisker::test::{mount, set_host, settled};
use whisker::{EventCallback, Handlers, ViewContext};

#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Cover,
    Contain,
}

#[whisker::view]
pub struct Clip {
    /// Where playback ended.
    on_ended: EventCallback<f64>,
    on_load: EventCallback,
    on_navigate: EventCallback<String, bool>,
    pub position: RwSignal<f64>,
}

#[whisker::methods(Clip)]
pub trait ClipSpec {
    /// What to play.
    #[prop]
    fn set_src(&self, src: &str);
    fn play(&self);
    #[prop(default = false)]
    fn set_looping(&self, looping: bool);
    #[prop(default = Fit::Cover)]
    fn set_fit(&self, fit: Fit);
    #[prop(default = "en")]
    fn set_language(&self, language: &str);
    fn seek(&self, seconds: f64);
    fn scale(&self, by: f32, times: i32, name: &str, fit: Fit);
}

#[whisker::handlers]
impl Clip {
    fn progress(&self, at: f64) {
        self.position.set(at);
    }

    fn ended(&self, at: f64) {
        self.on_ended.run(at);
    }

    fn loaded(&self) {
        self.on_load.run(());
        let allowed = self.on_navigate.run("next".into());
        self.position
            .set(if allowed == Some(true) { 1.0 } else { -1.0 });
    }
}

struct FakeClip {
    handlers: Handlers<Clip>,
    calls: RefCell<Vec<String>>,
}

impl FakeClip {
    fn record(&self, call: impl Into<String>) {
        self.calls.borrow_mut().push(call.into());
    }

    fn take(&self) -> Vec<String> {
        self.calls.take()
    }
}

impl ClipSpec for FakeClip {
    fn new(context: ViewContext<Clip>) -> Self {
        Self {
            handlers: context.handlers,
            calls: RefCell::default(),
        }
    }

    fn set_src(&self, src: &str) {
        self.record(format!("src {src}"));
    }

    fn play(&self) {
        self.record("play");
    }

    fn set_looping(&self, looping: bool) {
        self.record(format!("looping {looping}"));
    }

    fn set_fit(&self, fit: Fit) {
        self.record(format!("fit {fit:?}"));
    }

    fn set_language(&self, language: &str) {
        self.record(format!("language {language}"));
    }

    fn seek(&self, seconds: f64) {
        self.record(format!("seek {seconds}"));
    }

    fn scale(&self, by: f32, times: i32, name: &str, fit: Fit) {
        self.record(format!("scale {by} {times} {name} {fit:?}"));
    }

    fn props_applied(&self) {
        self.record("applied");
    }
}

#[whisker::view]
pub struct Canvas {}

#[whisker::methods(Canvas)]
pub trait CanvasSpec {
    #[prop(default = vec![1])]
    fn set_pixels(&self, pixels: &[u8]);
    fn draw(&self, by: f64, pixels: &[u8], more: &[u8], name: &str);
}

#[derive(Default)]
struct FakeCanvas(RefCell<Vec<String>>);

impl CanvasSpec for FakeCanvas {
    fn new(_: ViewContext<Canvas>) -> Self {
        Self::default()
    }

    fn set_pixels(&self, pixels: &[u8]) {
        self.0.borrow_mut().push(format!("pixels {pixels:?}"));
    }

    fn draw(&self, by: f64, pixels: &[u8], more: &[u8], name: &str) {
        let call = format!("draw {by} {pixels:?} {more:?} {name}");
        self.0.borrow_mut().push(call);
    }
}

#[whisker::test]
async fn bytes_arrive_as_a_slice() {
    let fakes = set_host::<Canvas, FakeCanvas>();
    let (canvas, pixels) = (ElementRef::<Canvas>::new(), signal(vec![0_u8, 255]));
    mount(render! {
        View {
            Canvas(element_ref: canvas, pixels: pixels)
            Canvas()
            Canvas(pixels: vec![9_u8])
        }
    });
    settled().await;
    let calls = |index: usize| fakes.alive()[index].0.take();
    assert_eq!(calls(0), ["pixels [0, 255]"]);
    assert_eq!(
        (calls(1), calls(2)),
        (vec!["pixels [1]".into()], vec!["pixels [9]".into()])
    );
    pixels.set(Vec::new());
    canvas.draw(0.5, &[7, 8], &[], "é");
    settled().await;
    assert_eq!(calls(0), ["pixels []", "draw 0.5 [7, 8] [] é"]);
}

#[whisker::test]
async fn every_prop_arrives_before_props_applied() {
    let fakes = set_host::<Clip, FakeClip>();
    mount(render! { Clip(fit: Fit::Contain, src: "a.mp4", style: css!(width: px(10))) });
    assert!(fakes.alive().is_empty(), "a frame creates the Host object");
    settled().await;
    assert_eq!(
        fakes.alive()[0].take(),
        [
            "src a.mp4",
            "looping false",
            "fit Contain",
            "language en",
            "applied"
        ]
    );
}

#[whisker::test]
async fn operations_run_after_the_props_that_changed_before_them() {
    let fakes = set_host::<Clip, FakeClip>();
    let (src, looping) = (signal(String::from("a")), signal(false));
    let clip = ElementRef::<Clip>::new();
    clip.play();
    mount(render! { Clip(element_ref: clip, src: src, looping: looping) });
    clip.seek(1.0);
    settled().await;
    let fake = &fakes.alive()[0];
    let calls = fake.take();
    assert_eq!(calls[calls.len() - 2..], ["applied", "seek 1"]);

    src.set("b".into());
    clip.play();
    looping.set(true);
    clip.scale(0.5, -3, "é", Fit::Contain);
    settled().await;
    assert_eq!(
        fake.take(),
        [
            "src b",
            "looping true",
            "applied",
            "play",
            "scale 0.5 -3 é Contain"
        ]
    );

    clip.play();
    settled().await;
    assert_eq!(fake.take(), ["play"]);
    src.set("b".into());
    settled().await;
    assert!(fake.take().is_empty(), "the value did not change");
}

#[whisker::test]
async fn events_reach_the_app_and_the_signals() {
    let fakes = set_host::<Clip, FakeClip>();
    let clip = ElementRef::<Clip>::new();
    let ended = signal(0.0);
    let loads = signal(0);
    mount(render! {
        Clip(
            on_ended: move |at| ended.set(at),
            on_load: move |_| loads.update(|count| *count += 1),
            on_navigate: move |url| url.len() == 4,
            element_ref: clip,
            src: "a",
        )
    });
    settled().await;
    let handlers = fakes.alive()[0].handlers.clone();
    handlers.progress(2.0);
    handlers.ended(3.0);
    settled().await;
    assert_eq!((clip.position.get(), ended.get()), (2.0, 3.0));
    handlers.loaded();
    settled().await;
    assert_eq!((clip.position.get(), loads.get()), (1.0, 1));
}

#[whisker::test]
async fn an_event_nobody_listens_to_answers_nothing() {
    let fakes = set_host::<Clip, FakeClip>();
    let clip = ElementRef::<Clip>::new();
    mount(render! { Clip(src: "a", element_ref: clip) });
    settled().await;
    fakes.alive()[0].handlers.loaded();
    settled().await;
    assert_eq!(clip.position.get(), -1.0);
}

#[whisker::test]
async fn a_view_that_leaves_and_returns_starts_over() {
    let fakes = set_host::<Clip, FakeClip>();
    let clip = ElementRef::<Clip>::new();
    let untyped: ElementRef = clip.into();
    let (shown, ended) = (signal(true), signal(0));
    mount(render! {
        Show(when: move || shown.get()) {
            Clip(element_ref: clip, src: "a", on_ended: move |_| ended.update(|count| *count += 1))
        }
    });
    settled().await;
    assert!(clip.bound().get() && untyped.is_bound());
    let first = fakes.alive()[0].handlers.clone();
    first.progress(5.0);
    settled().await;

    first.progress(6.0);
    first.ended(6.0);
    shown.set(false);
    settled().await;
    assert!(!clip.bound().get() && !untyped.is_bound());
    assert!(fakes.alive().is_empty());
    assert_eq!(
        (clip.position.get(), ended.get()),
        (5.0, 0),
        "calls that have not arrived are dropped, and the last value stays"
    );
    first.progress(7.0);
    clip.play();

    shown.set(true);
    settled().await;
    assert_eq!(clip.position.get(), 0.0);
    assert!(
        !fakes.alive()[0].take().contains(&"play".into()),
        "an operation without an element does nothing"
    );
    first.progress(8.0);
    first.ended(8.0);
    settled().await;
    assert_eq!((clip.position.get(), ended.get()), (0.0, 0));
}

#[whisker::test]
async fn a_reference_can_move_within_one_update() {
    let fakes = set_host::<Clip, FakeClip>();
    let clip = ElementRef::<Clip>::new();
    let is_first = signal(true);
    let heard = Rc::new(Cell::new(""));
    let (one, two) = (heard.clone(), heard.clone());
    mount(render! {
        Show(
            when: move || is_first.get(),
            fallback: move || {
                let two = two.clone();
                render! { Clip(element_ref: clip, src: "two", on_ended: move |_| two.set("two")) }
            },
        ) {
            Clip(element_ref: clip, src: "one", on_ended: {
                let one = one.clone();
                move |_| one.set("one")
            })
        }
    });
    settled().await;
    is_first.set(false);
    settled().await;
    assert_eq!(fakes.alive().len(), 1);
    assert!(clip.bound().get());
    clip.play();
    fakes.alive()[0].handlers.ended(1.0);
    settled().await;
    let calls = fakes.alive()[0].take();
    assert_eq!((&*calls[0], &*calls[5]), ("src two", "play"));
    assert_eq!(heard.get(), "two");
}

#[whisker::test]
async fn one_reference_on_two_elements_is_an_error() {
    set_host::<Clip, FakeClip>();
    let clip = ElementRef::<Clip>::new();
    let message = signal(String::new());
    mount(render! {
        ErrorBoundary(fallback: move |error: whisker::ErrorInfo, _| {
            message.set(error.message);
            render! { View() }
        }) {
            Clip(element_ref: clip, src: "a")
            Clip(element_ref: clip, src: "b")
        }
    });
    settled().await;
    assert!(
        message
            .get()
            .contains("points at 2 `whisker:Clip` elements"),
        "{}",
        message.get()
    );
}

#[whisker::test]
async fn an_untyped_reference_can_point_at_a_view() {
    let fakes = set_host::<Clip, FakeClip>();
    let any: ElementRef = ElementRef::new();
    mount(render! { Clip(element_ref: any, src: "a") });
    settled().await;
    assert!(any.is_bound());
    assert_eq!(fakes.alive().len(), 1);
}

#[whisker::test]
async fn without_an_implementation_a_view_is_an_empty_box() {
    let clip = ElementRef::<Clip>::new();
    mount(render! {
        Clip(element_ref: clip, src: "a", on_ended: |_| {})
    });
    clip.play();
    settled().await;
    assert!(clip.bound().get());
}

#[whisker::view]
struct Plain {}

#[whisker::methods(Plain)]
trait PlainSpec {}

struct FakePlain;

impl PlainSpec for FakePlain {
    fn new(_: ViewContext<Plain>) -> Self {
        Self
    }
}

#[whisker::test]
async fn a_view_can_declare_nothing() {
    let fakes = set_host::<Plain, FakePlain>();
    mount(Plain::builder().build());
    settled().await;
    assert_eq!(fakes.alive().len(), 1);
}

trait NoSetter {
    fn set_src(&self) {}
}

impl NoSetter for Clip {}

#[whisker::test]
async fn a_prop_is_not_a_method_of_the_view() {
    // An inherent `set_src` would win over the trait and need an argument.
    ElementRef::<Clip>::new().set_src();
}
