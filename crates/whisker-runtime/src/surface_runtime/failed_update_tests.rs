use super::*;
use crate::reactive::Owner;
use crate::view::{append_child, create_element, set_attribute, set_root, set_specified_style};
use std::convert::Infallible;
use whisker_engine::RecordingRenderer;
use whisker_engine::whisker_style::{
    BackgroundImageValue, ColorValue, ComponentValue, GradientStopValue, GradientValue,
    LengthPercentageValue, LengthUnit, LengthValue, MotionTime, PositionValue, RadialGradientValue,
    SizeValue, StyleValue, TransformFunctionValue, TransformValue, TransitionPropertyValue,
    TransitionValue,
};
use whisker_protocol::{
    MeasuredSize, MeasurementMetrics, MeasurementPayload, MeasurementRequest, MeasurementResponse,
    Operation,
};

struct TextWidth;
impl MeasurementProvider for TextWidth {
    type Error = Infallible;
    fn measure_batch(
        &mut self,
        _: SurfaceId,
        requests: &[MeasurementRequest],
        responses: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Self::Error> {
        responses.extend(requests.iter().map(|request| {
            let MeasurementPayload::Text(text) = &request.payload else {
                panic!("only text is measured");
            };
            MeasurementResponse::Ready {
                key: request.key,
                environment_epoch: request.environment_epoch,
                metrics: MeasurementMetrics::from_size(MeasuredSize::new(
                    text.text.len() as f32 * 8.0,
                    16.0,
                )),
            }
        }));
        Ok(())
    }
}

fn with_surface(f: impl FnOnce(&SurfaceRuntime)) {
    let context = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
    context.enter(|| {
        let owner = Owner::new(None);
        let surface = SurfaceRuntime::new(
            SurfaceId::new(99).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        owner.with(|| with_installed_renderer(surface.renderer(), || f(&surface)));
        owner.dispose();
    });
}

fn px(value: f32) -> LengthPercentageValue {
    LengthPercentageValue::Length(LengthValue::Dimension {
        value: StyleNumber::new(value),
        unit: LengthUnit::Px,
    })
}

fn sized(width: f32) -> SpecifiedStyle {
    SpecifiedStyle::new()
        .push(
            StyleProperty::Width,
            StyleValue::Size(SizeValue::LengthPercentage(px(width))),
        )
        .push(
            StyleProperty::Height,
            StyleValue::Size(SizeValue::LengthPercentage(px(40.0))),
        )
}

fn image(url: &str) -> StyleValue {
    StyleValue::BackgroundImages(vec![BackgroundImageValue::Url(url.into())])
}

fn text_color(name: &str) -> SpecifiedStyle {
    SpecifiedStyle::new().push(
        StyleProperty::Color,
        StyleValue::Color(ColorValue::Named(name.into())),
    )
}

fn invalid_styles() -> Vec<(&'static str, SpecifiedStyle)> {
    let far = || TransformFunctionValue::Translate(px(f32::MAX), px(0.0));
    vec![
        (
            "unsupported layout",
            sized(40.0).push(
                StyleProperty::Position,
                StyleValue::Position(PositionValue::Fixed),
            ),
        ),
        (
            "empty image URL",
            sized(40.0).push(StyleProperty::BackgroundImage, image(" ")),
        ),
        (
            "gradient with one stop",
            sized(40.0).push(
                StyleProperty::BackgroundImage,
                StyleValue::BackgroundImages(vec![BackgroundImageValue::Gradient(
                    GradientValue::Radial {
                        shape: RadialGradientValue::Circle,
                        stops: vec![GradientStopValue {
                            color: ComponentValue::Value(ColorValue::Named("red".into())),
                            position: None,
                        }],
                    },
                )]),
            ),
        ),
        (
            "transform overflow",
            sized(40.0).push(
                StyleProperty::Transform,
                StyleValue::Transform(TransformValue(vec![far(), far()])),
            ),
        ),
    ]
}

fn draw(surface: &SurfaceRuntime, sink: &mut RecordingRenderer) -> Vec<Operation> {
    let frames = sink.frames().len();
    surface
        .drive_layout(
            LayoutSize::new(320.0, 480.0),
            1,
            &mut TextWidth,
            LayoutOptions::default(),
        )
        .unwrap();
    surface.present(1, sink).unwrap();
    sink.frames()[frames..]
        .iter()
        .flat_map(|frame| frame.packet.operations.clone())
        .collect()
}

/// Runs a valid update, preceded by a failing one that touches the same
/// elements when `invalid` is given, and returns everything the Host receives.
fn run(invalid: Option<&SpecifiedStyle>) -> (Vec<Operation>, Vec<ResourceCommand>) {
    let mut result = None;
    with_surface(|surface| {
        let root = create_element(ElementTag::View);
        let label = create_element(ElementTag::Text);
        let raw = create_element(ElementTag::RawText);
        let picture = create_element(ElementTag::View);
        let last = create_element(ElementTag::View);
        set_attribute(raw, "text", "short");
        append_child(label, raw);
        set_specified_style(picture, &sized(40.0));
        set_specified_style(last, &sized(40.0));
        for child in [label, picture, last] {
            append_child(root, child);
        }
        set_root(root);
        let mut sink = RecordingRenderer::new(surface.surface());
        draw(surface, &mut sink);

        let update = |text: &str, width: f32, url: &str, style: &SpecifiedStyle| {
            surface.begin_mutation_batch();
            set_attribute(raw, "text", text);
            set_specified_style(label, &text_color("red"));
            set_specified_style(
                picture,
                &sized(width).push(StyleProperty::BackgroundImage, image(url)),
            );
            set_specified_style(last, style);
            surface.finish_mutation_batch()
        };
        if let Some(invalid) = invalid {
            let nodes = |state: &BindingState| {
                [root, label, picture, last].map(|element| {
                    let entry = state.element(element).unwrap();
                    (
                        state.surface.node(entry.node.unwrap()).unwrap().clone(),
                        entry.specified.clone(),
                        entry.resolved.clone(),
                    )
                })
            };
            let before = nodes(&surface.state.borrow());
            assert!(update("a much longer label", 90.0, "a.png", invalid).is_err());
            assert_eq!(nodes(&surface.state.borrow()), before);
            assert_eq!(surface.take_resource_commands(), []);
            assert_eq!(draw(surface, &mut sink), []);
        }
        update("label", 60.0, "b.png", &sized(50.0)).unwrap();
        let operations = draw(surface, &mut sink);
        assert!(!operations.is_empty());
        result = Some((operations, surface.take_resource_commands()));
    });
    result.unwrap()
}

#[test]
fn a_failed_batch_changes_nothing_the_host_can_see() {
    let expected = run(None);
    for (name, invalid) in invalid_styles() {
        assert_eq!(run(Some(&invalid)), expected, "{name}");
    }
}

#[test]
fn an_animation_that_cannot_be_drawn_keeps_other_updates() {
    with_surface(|surface| {
        let root = create_element(ElementTag::View);
        let bar = create_element(ElementTag::View);
        let other = create_element(ElementTag::View);
        let animated = |width| {
            SpecifiedStyle::new()
                .push(
                    StyleProperty::Width,
                    StyleValue::Size(SizeValue::LengthPercentage(width)),
                )
                .push(
                    StyleProperty::Transition,
                    StyleValue::Transitions(vec![TransitionValue {
                        property: TransitionPropertyValue::Named("width".into()),
                        duration: MotionTime::milliseconds(100.0),
                        delay: MotionTime::milliseconds(0.0),
                        easing: MotionEasing::Linear,
                    }]),
                )
        };
        set_specified_style(bar, &animated(px(40.0)));
        set_specified_style(other, &sized(40.0));
        append_child(root, bar);
        append_child(root, other);
        set_root(root);
        let mut sink = RecordingRenderer::new(surface.surface());
        draw(surface, &mut sink);

        set_specified_style(
            bar,
            &animated(LengthPercentageValue::Percentage(StyleNumber::new(0.5))),
        );
        surface.step_motion(0.0).unwrap();
        assert!(surface.step_motion(50.0).is_err());

        surface.begin_mutation_batch();
        set_specified_style(other, &sized(90.0));
        assert!(surface.finish_mutation_batch().is_err());
        assert!(surface.step_motion(60.0).is_err());
        let state = surface.state.borrow();
        assert_eq!(state.error, None);
        let entry = state.element(other).unwrap();
        let resolved = entry.resolved.as_ref().unwrap().computed();
        assert_eq!(entry.specified, sized(90.0));
        assert_eq!(
            state.surface.layout_tree().style(entry.node.unwrap()),
            Some(resolved.layout())
        );
    });
}
