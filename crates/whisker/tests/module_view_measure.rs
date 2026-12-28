//! `#[measure]`: Views whose content decides their size, with a fake Host object.

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::rc::Rc;

use whisker::css::TransitionPropertyKind;
use whisker::event::Size;
use whisker::prelude::*;
use whisker::runtime::view::observe_layout;
use whisker::test::{mount, set_host, settled};
use whisker::{MeasureSpace, ViewContext};
use whisker_engine::whisker_protocol::{
    ApplyResult, FramePacket, MeasuredSize, MeasurementMetrics, MeasurementPayload,
    MeasurementRequest, MeasurementResponse, RenderCapabilities, SurfaceId,
};
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_engine::{FrameSink, LayoutOptions, MeasurementProvider};
use whisker_runtime::runtime_wake::RuntimeWakeHandle;
use whisker_runtime::{RuntimeInstance, SurfaceRuntime};

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
pub struct FieldContent {
    pub text: String,
    pub multiline: bool,
}

#[whisker::view]
pub struct Field {}

#[whisker::methods(Field)]
pub trait FieldSpec {
    #[prop]
    fn set_text(&self, text: &str);
    #[prop(style)]
    fn set_color(&self, color: Color);
    #[measure]
    fn measure(
        content: FieldContent,
        #[prop(style)] font_size: f64,
        #[prop(style)] line_height: Option<f64>,
        space: MeasureSpace,
    ) -> Size;
}

/// The text, the font size, the largest width, and the scale.
type Asked = (String, f64, Option<f64>, f64);
type LaidOut = Rc<Cell<(f32, f32)>>;

thread_local! {
    static MEASURED: RefCell<Vec<Asked>> = RefCell::default();
}

fn measured() -> Vec<Asked> {
    MEASURED.take()
}

fn size(width: f64, height: f64) -> Size {
    let mut size = Size::default();
    size.width = width;
    size.height = height;
    size
}

struct FakeField(RefCell<Vec<String>>);

impl FieldSpec for FakeField {
    fn new(_: ViewContext<Field>) -> Self {
        Self(RefCell::default())
    }

    fn set_text(&self, text: &str) {
        self.0.borrow_mut().push(text.into());
    }

    fn set_color(&self, _: Color) {}

    /// Each letter is as wide as the font is large.
    fn measure(
        content: FieldContent,
        font_size: f64,
        line_height: Option<f64>,
        space: MeasureSpace,
    ) -> Size {
        let entry = (
            content.text.clone(),
            font_size,
            space.max_width,
            space.scale_factor,
        );
        MEASURED.with_borrow_mut(|measured| measured.push(entry));
        let natural = content.text.len() as f64 * font_size;
        let letters = space
            .max_width
            .map_or(f64::INFINITY, |width| width / font_size);
        let lines = match content.multiline {
            true => (content.text.len() as f64 / letters.floor().max(1.0))
                .ceil()
                .max(1.0),
            false => 1.0,
        };
        let width = if lines > 1.0 {
            space.max_width.unwrap().max(font_size)
        } else {
            natural
        };
        size(width, lines * line_height.unwrap_or(font_size))
    }
}

fn content(text: &str) -> FieldContent {
    FieldContent {
        text: text.into(),
        multiline: true,
    }
}

/// The size of `element` in the last frame.
fn sizes(element: Element) -> LaidOut {
    let size = Rc::new(Cell::new((-1.0, -1.0)));
    let seen = size.clone();
    observe_layout(
        element,
        Box::new(move |layout| {
            let size = layout.geometry.border_box;
            seen.set((size.width, size.height));
        }),
    );
    size
}

#[whisker::test]
async fn the_first_layout_has_the_size_of_the_content() {
    let fakes = set_host::<Field, FakeField>();
    let field = render! { Field(content: content("abc"), text: "abc") };
    let size = sizes(field);
    mount(render! { View(style: css!(align_items: AlignItems::FlexStart)) { {field} } });
    assert!(fakes.alive().is_empty());
    settled().await;
    assert_eq!(size.get(), (42.0, 14.0));
    assert!(
        measured()
            .iter()
            .all(|(text, font, _, scale)| { (text.as_str(), *font, *scale) == ("abc", 14.0, 1.0) })
    );
    assert_eq!(
        fakes.alive()[0].0.take(),
        ["abc"],
        "the object gets no content"
    );
}

#[whisker::test]
async fn it_is_measured_again_only_when_an_argument_changes() {
    let _fakes = set_host::<Field, FakeField>();
    let text = RwSignal::new("ab".to_owned());
    let (shown, font) = (RwSignal::new("a".to_owned()), RwSignal::new(10));
    let red = RwSignal::new(0);
    let field = render! {
        Field(
            content: computed(move || content(&text.get())),
            text: shown,
            style: computed(move || css!(
                color: Color::rgb(red.get(), 0, 0),
                transition_property: TransitionPropertyKind::name("color"),
                transition_duration: 20.ms(),
            )),
        )
    };
    let size = sizes(field);
    mount(render! {
        View(style: computed(move || css!(
            align_items: AlignItems::FlexStart,
            font_size: font.get().px(),
        ))) { {field} }
    });
    settled().await;
    assert_eq!(size.get(), (20.0, 10.0));
    measured();

    shown.set("b".into());
    red.set(200);
    for _ in 0..10 {
        whisker::time::sleep(std::time::Duration::from_millis(5)).await;
        settled().await;
    }
    assert_eq!(measured(), []);

    text.set("abcd".into());
    settled().await;
    assert_eq!(size.get(), (40.0, 10.0));
    assert!(!measured().is_empty());

    font.set(20);
    settled().await;
    assert_eq!(size.get(), (80.0, 20.0));
    assert!(measured().iter().all(|(_, font, ..)| *font == 20.0));
}

#[whisker::test]
async fn a_view_that_comes_later_is_measured_too() {
    fn build(seen: RwSignal<Option<LaidOut>>) -> Element {
        let field = render! { Field(content: content("ab"), text: "") };
        seen.set(Some(sizes(field)));
        field
    }
    let _fakes = set_host::<Field, FakeField>();
    let shown = RwSignal::new(false);
    let seen = RwSignal::new(None);
    mount(render! {
        View(style: css!(align_items: AlignItems::FlexStart)) {
            Show(when: move || shown.get()) {
                {build(seen)}
            }
        }
    });
    settled().await;
    shown.set(true);
    settled().await;
    assert_eq!(seen.get_untracked().unwrap().get(), (28.0, 14.0));
}

#[whisker::test]
async fn the_layout_decides_before_the_content_does() {
    let _fakes = set_host::<Field, FakeField>();
    let narrow = render! { Field(content: content("abcdef"), text: "") };
    let fixed = render! {
        Field(content: content("abcdef"), text: "", style: css!(width: 50.px(), height: 5.px()))
    };
    let single = render! {
        Field(content: FieldContent { text: "abcdef".into(), multiline: false }, text: "")
    };
    let [narrow_size, fixed_size, single_size] = [narrow, fixed, single].map(sizes);
    mount(render! {
        View(style: css!(
            width: 42.px(),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexStart,
        )) { {narrow} {fixed} {single} }
    });
    settled().await;
    assert_eq!(narrow_size.get(), (42.0, 28.0));
    assert_eq!(fixed_size.get(), (50.0, 5.0));
    assert_eq!(single_size.get(), (42.0, 14.0));
}

#[whisker::view]
pub struct Badge {}

#[whisker::methods(Badge)]
pub trait BadgeSpec {
    #[measure]
    fn intrinsic(space: MeasureSpace) -> Size;
}

struct FakeBadge;

impl BadgeSpec for FakeBadge {
    fn new(_: ViewContext<Badge>) -> Self {
        Self
    }

    fn intrinsic(_: MeasureSpace) -> Size {
        size(7.0, 8.0)
    }
}

#[whisker::view]
pub struct Tag {}

#[whisker::methods(Tag)]
pub trait TagSpec {
    #[measure]
    fn measure(space: MeasureSpace) -> Size;
}

struct FakeTag;

impl TagSpec for FakeTag {
    fn new(_: ViewContext<Tag>) -> Self {
        Self
    }

    fn measure(space: MeasureSpace) -> Size {
        size(5.0 * space.scale_factor, 6.0)
    }
}

#[whisker::test]
async fn views_of_two_types_do_not_share_a_size() {
    let _hosts = (set_host::<Badge, FakeBadge>(), set_host::<Tag, FakeTag>());
    let elements = [render! { Badge() }, render! { Tag() }];
    let sizes = elements.map(sizes);
    let [badge, tag] = elements;
    mount(render! {
        View(style: css!(align_items: AlignItems::FlexStart)) { {badge} {tag} }
    });
    settled().await;
    assert_eq!(sizes.map(|size| size.get()), [(7.0, 8.0), (5.0, 6.0)]);
}

/// Measures only text.
#[whisker::view]
pub struct Plain {}

#[whisker::methods(Plain)]
pub trait PlainSpec {}

struct FakePlain;

impl PlainSpec for FakePlain {
    fn new(_: ViewContext<Plain>) -> Self {
        Self
    }
}

#[derive(Default)]
struct TextHost(usize);

impl MeasurementProvider for TextHost {
    type Error = Infallible;

    fn measure_batch(
        &mut self,
        _: SurfaceId,
        requests: &[MeasurementRequest],
        responses: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Infallible> {
        assert!(!requests.is_empty());
        let is_text = |it: &MeasurementRequest| matches!(it.payload, MeasurementPayload::Text(_));
        assert!(requests.iter().all(is_text));
        self.0 += 1;
        responses.extend(requests.iter().map(|request| MeasurementResponse::Ready {
            key: request.key,
            environment_epoch: request.environment_epoch,
            metrics: MeasurementMetrics::from_size(MeasuredSize::new(30.0, 9.0)),
        }));
        Ok(())
    }
}

struct NoScreen;

impl FrameSink for NoScreen {
    type Error = Infallible;

    fn capabilities(&self) -> RenderCapabilities {
        RenderCapabilities::all_frame_native()
    }

    fn present(&mut self, packet: &FramePacket) -> Result<ApplyResult, Infallible> {
        Ok(ApplyResult::Accepted {
            revision: packet.header.target_revision,
        })
    }
}

#[test]
fn a_batch_with_text_goes_to_the_host_without_the_views_and_the_scale_measures_again() {
    let environment = |scale| StyleEnvironment::new(200.0, 100.0, scale, 14.0);
    let mut runtime = RuntimeInstance::new(
        SurfaceRuntime::new(SurfaceId::new(1).unwrap(), environment(1.0)),
        RuntimeWakeHandle::new(|| {}),
    );
    let seen = Rc::new(RefCell::new(Vec::new()));
    let observed = seen.clone();
    runtime
        .mount(move || {
            std::mem::forget(set_host::<Tag, FakeTag>());
            std::mem::forget(set_host::<Plain, FakePlain>());
            let (first, second) = (render! { Tag() }, render! { Tag() });
            let text = render! { Text { "a" } };
            let plain = render! { Plain() };
            observed
                .borrow_mut()
                .extend([first, text, second].map(sizes));
            render! {
                View(style: css!(align_items: AlignItems::FlexStart)) { {first} {text} {second} {plain} }
            }
        })
        .unwrap();
    let mut host = TextHost::default();
    let mut frame = |scale: f32, epoch| {
        runtime
            .drive_frame(
                epoch as f64,
                environment(scale),
                epoch,
                1,
                &mut host,
                &mut NoScreen,
                LayoutOptions::default(),
            )
            .unwrap();
        seen.borrow()
            .iter()
            .map(|size| size.get())
            .collect::<Vec<_>>()
    };
    assert_eq!(frame(1.0, 1), [(5.0, 6.0), (30.0, 9.0), (5.0, 6.0)]);
    assert_eq!(frame(2.0, 2), [(10.0, 6.0), (30.0, 9.0), (10.0, 6.0)]);
    runtime.unmount().unwrap();
    assert!(host.0 > 0);
}
