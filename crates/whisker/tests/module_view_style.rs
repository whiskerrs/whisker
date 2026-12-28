//! `#[prop(style)]`: the styles a View applies itself, with a fake Host object.

use std::cell::RefCell;

use whisker::ViewContext;
use whisker::css::{Direction, FontStyle, FontWeight, TextAlign, TransitionPropertyKind};
use whisker::prelude::*;
use whisker::test::{mount, set_host, settled};

#[whisker::view]
pub struct Label {}

#[whisker::methods(Label)]
pub trait LabelSpec {
    #[prop]
    fn set_text(&self, text: &str);
    #[prop(style)]
    fn set_color(&self, color: Color);
    #[prop(style)]
    fn set_font_family(&self, family: Option<&str>);
    #[prop(style)]
    fn set_font_size(&self, size: f64);
    #[prop(style)]
    fn set_font_weight(&self, weight: i32);
    #[prop(style)]
    fn set_font_style(&self, style: FontStyle);
    #[prop(style)]
    fn set_line_height(&self, height: Option<f64>);
    #[prop(style)]
    fn set_letter_spacing(&self, spacing: f64);
    #[prop(style)]
    fn set_text_align(&self, align: TextAlign);
    #[prop(style)]
    fn set_direction(&self, direction: Direction);
}

#[derive(Default)]
struct FakeLabel(RefCell<Vec<String>>);

impl FakeLabel {
    fn record(&self, name: &str, value: impl std::fmt::Debug) {
        self.0.borrow_mut().push(format!("{name} {value:?}"));
    }

    fn take(&self) -> Vec<String> {
        self.0.take()
    }
}

impl LabelSpec for FakeLabel {
    fn new(_: ViewContext<Label>) -> Self {
        Self::default()
    }

    fn set_text(&self, text: &str) {
        self.record("text", text);
    }

    fn set_color(&self, color: Color) {
        self.record("color", color);
    }

    fn set_font_family(&self, family: Option<&str>) {
        self.record("family", family);
    }

    fn set_font_size(&self, size: f64) {
        self.record("size", size);
    }

    fn set_font_weight(&self, weight: i32) {
        self.record("weight", weight);
    }

    fn set_font_style(&self, style: FontStyle) {
        self.record("style", style);
    }

    fn set_line_height(&self, height: Option<f64>) {
        self.record("line", height);
    }

    fn set_letter_spacing(&self, spacing: f64) {
        self.record("spacing", spacing);
    }

    fn set_text_align(&self, align: TextAlign) {
        self.record("align", align);
    }

    fn set_direction(&self, direction: Direction) {
        self.record("direction", direction);
    }

    fn props_applied(&self) {
        self.record("applied", ());
    }
}

fn sorted(mut calls: Vec<String>) -> Vec<String> {
    let applied = calls.pop();
    assert_eq!(applied.as_deref(), Some("applied ()"));
    calls.sort();
    calls
}

#[whisker::test]
async fn every_style_arrives_before_the_first_props_applied() {
    let fakes = set_host::<Label, FakeLabel>();
    mount(render! { Label(text: "a") });
    settled().await;
    assert_eq!(
        sorted(fakes.alive()[0].take()),
        [
            "align Start",
            "color Rgba(0, 0, 0, 1.0)",
            "direction Ltr",
            "family None",
            "line None",
            "size 14.0",
            "spacing 0.0",
            "style Normal",
            "text \"a\"",
            "weight 400",
        ]
    );
}

#[whisker::test]
async fn a_style_has_its_computed_value() {
    let fakes = set_host::<Label, FakeLabel>();
    mount(render! {
        View(style: css!(
            color: Color::hsla(120.0, 100.0, 50.0, 0.5),
            font_family: "Inter",
            font_size: 10.px(),
            font_style: FontStyle::Italic,
            direction: Direction::Rtl,
        )) {
            Label(text: "a", style: css!(
                font_size: 2.em(),
                font_weight: FontWeight::Bold,
                line_height: 1.5,
                letter_spacing: 1.px(),
                text_align: TextAlign::Center,
            ))
        }
    });
    settled().await;
    assert_eq!(
        sorted(fakes.alive()[0].take()),
        [
            "align Center",
            "color Rgba(0, 255, 0, 0.5019608)",
            "direction Rtl",
            "family Some(\"Inter\")",
            "line Some(30.0)",
            "size 20.0",
            "spacing 1.0",
            "style Italic",
            "text \"a\"",
            "weight 700",
        ]
    );
}

#[whisker::test]
async fn only_what_changed_arrives_again() {
    let fakes = set_host::<Label, FakeLabel>();
    let size = RwSignal::new(10);
    let text = RwSignal::new("a".to_owned());
    let opacity = RwSignal::new(1.0);
    mount(render! {
        View(style: computed(move || css!(font_size: size.get().px()))) {
            Label(
                text: text,
                style: computed(move || css!(line_height: 20.px(), opacity: opacity.get())),
            )
        }
    });
    settled().await;
    let fake = &fakes.alive()[0];
    fake.take();

    size.set(12);
    settled().await;
    assert_eq!(fake.take(), ["size 12.0", "applied ()"]);

    text.set("b".into());
    settled().await;
    assert_eq!(fake.take(), ["text \"b\"", "applied ()"]);

    opacity.set(0.5);
    settled().await;
    assert_eq!(fake.take(), [""; 0]);
}

#[whisker::test]
async fn a_new_object_gets_every_style() {
    let fakes = set_host::<Label, FakeLabel>();
    let shown = RwSignal::new(true);
    mount(render! {
        View(style: css!(font_size: 11.px())) {
            Show(when: move || shown.get()) { Label(text: "a") }
        }
    });
    settled().await;
    shown.set(false);
    settled().await;
    shown.set(true);
    settled().await;
    let calls = sorted(fakes.alive()[0].take());
    assert_eq!(calls.len(), 10, "{calls:?}");
    assert!(calls.contains(&"size 11.0".to_owned()));
}

#[whisker::test]
async fn a_view_that_comes_later_gets_the_initial_styles() {
    let fakes = set_host::<Label, FakeLabel>();
    let shown = RwSignal::new(false);
    mount(render! {
        View { Show(when: move || shown.get()) { Label(text: "a") } }
    });
    settled().await;
    shown.set(true);
    settled().await;
    assert_eq!(sorted(fakes.alive()[0].take()).len(), 10);
}

#[whisker::test]
async fn a_transition_sends_the_colors_in_between() {
    let fakes = set_host::<Label, FakeLabel>();
    let red = RwSignal::new(false);
    let color = move || Color::rgb(if red.get() { 255 } else { 0 }, 0, 0);
    mount(render! {
        View(style: computed(move || css!(
            color: color(),
            transition_property: TransitionPropertyKind::name("color"),
            transition_duration: 100.ms(),
        ))) {
            Label(text: "a")
        }
    });
    settled().await;
    let fake = &fakes.alive()[0];
    fake.take();
    red.set(true);
    let mut colors = Vec::new();
    for _ in 0..100 {
        whisker::time::sleep(std::time::Duration::from_millis(5)).await;
        settled().await;
        colors.extend(fake.take().into_iter().filter(|call| call != "applied ()"));
        if colors
            .last()
            .is_some_and(|color| color == "color Rgba(255, 0, 0, 1.0)")
        {
            break;
        }
    }
    assert!(colors.len() > 2, "{colors:?}");
    assert_eq!(colors.last().unwrap(), "color Rgba(255, 0, 0, 1.0)");
}
