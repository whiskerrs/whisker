use super::*;
use crate::reactive::Owner;
use crate::view::{append_child, create_element, set_root, set_specified_style};
use std::convert::Infallible;
use whisker_engine::RecordingRenderer;
use whisker_engine::whisker_style::{
    BackgroundImageValue, BorderRadiusValue, ColorValue, ComponentValue, GradientStopValue,
    GradientValue, LengthPercentageValue, LengthUnit, LengthValue, PositionValue,
    RadialGradientValue, SizeValue, StyleValue, TransformFunctionValue, TransformValue,
};
use whisker_protocol::{MeasurementRequest, MeasurementResponse};

struct NoMeasurements;
impl MeasurementProvider for NoMeasurements {
    type Error = Infallible;
    fn measure_batch(
        &mut self,
        _: SurfaceId,
        requests: &[MeasurementRequest],
        _: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Self::Error> {
        assert!(requests.is_empty());
        Ok(())
    }
}

fn layout(surface: &SurfaceRuntime) {
    surface
        .drive_layout(
            LayoutSize::new(320.0, 480.0),
            1,
            &mut NoMeasurements,
            LayoutOptions::default(),
        )
        .unwrap();
}

fn with_surface(f: impl FnOnce(&SurfaceRuntime)) {
    let context = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
    context.enter(|| {
        let owner = Owner::new(None);
        let surface = SurfaceRuntime::new(
            SurfaceId::new(97).unwrap(),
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

fn number(value: f32) -> StyleValue {
    StyleValue::Number(StyleNumber::new(value))
}

fn color(name: &str) -> StyleValue {
    StyleValue::Color(ColorValue::Named(name.into()))
}

fn radial_gradient() -> StyleValue {
    let stop = |name: &str| GradientStopValue {
        color: ComponentValue::Value(ColorValue::Named(name.into())),
        position: None,
    };
    StyleValue::BackgroundImages(vec![BackgroundImageValue::Gradient(
        GradientValue::Radial {
            shape: RadialGradientValue::Circle,
            stops: vec![stop("red"), stop("blue")],
        },
    )])
}

fn corner(radius: f32) -> StyleValue {
    StyleValue::BorderRadius(BorderRadiusValue {
        horizontal: px(radius),
        vertical: px(radius),
    })
}

/// Mounts a root with two laid-out leaves and returns `[root, first, second]`.
fn mount(surface: &SurfaceRuntime, leaf: &SpecifiedStyle) -> [Element; 3] {
    let root = create_element(ElementTag::View);
    let first = create_element(ElementTag::View);
    let second = create_element(ElementTag::View);
    set_specified_style(first, leaf);
    set_specified_style(second, &sized(40.0));
    append_child(root, first);
    append_child(root, second);
    set_root(root);
    layout(surface);
    surface.reset_surface_snapshot_count();
    [root, first, second]
}

fn scene_node(surface: &SurfaceRuntime, element: Element) -> whisker_engine::SceneNode {
    let state = surface.state.borrow();
    let node = state.element(element).unwrap().node.unwrap();
    state.surface.node(node).unwrap().clone()
}

fn translated(x: f32) -> StyleValue {
    StyleValue::Transform(TransformValue(vec![TransformFunctionValue::Translate(
        px(x),
        px(0.0),
    )]))
}

#[test]
fn leaf_paint_updates_skip_the_surface_snapshot() {
    with_surface(|surface| {
        let [_, leaf, _] = mount(surface, &sized(40.0));
        set_specified_style(leaf, &sized(40.0).push(StyleProperty::Opacity, number(0.5)));
        assert_eq!(scene_node(surface, leaf).opacity(), Some(0.5));
        set_specified_style(
            leaf,
            &sized(40.0)
                .push(StyleProperty::Opacity, number(0.5))
                .push(StyleProperty::BackgroundColor, color("red")),
        );
        set_specified_style(
            leaf,
            &sized(40.0)
                .push(StyleProperty::Opacity, number(0.5))
                .push(StyleProperty::BackgroundColor, color("red"))
                .push(StyleProperty::Transform, translated(12.0)),
        );
        assert!(scene_node(surface, leaf).transform().is_some());
        assert_eq!(surface.surface_snapshot_count(), 0);
        assert!(!surface.state.borrow().surface.needs_layout());
    });
}

#[test]
fn a_failing_update_leaves_earlier_leaf_updates_unapplied() {
    with_surface(|surface| {
        let [_, first, second] = mount(surface, &sized(40.0));
        let before = scene_node(surface, first);
        surface.begin_mutation_batch();
        set_specified_style(
            first,
            &sized(40.0).push(StyleProperty::Opacity, number(0.5)),
        );
        set_specified_style(
            second,
            &sized(40.0).push(
                StyleProperty::Position,
                StyleValue::Position(PositionValue::Fixed),
            ),
        );
        assert!(surface.finish_mutation_batch().is_err());
        assert_eq!(scene_node(surface, first), before);
        let state = surface.state.borrow();
        let resolved = state.element(first).unwrap().resolved.as_ref().unwrap();
        assert_eq!(resolved.computed().paint().opacity.get(), 1.0);
    });
}

#[test]
fn background_changes_take_the_snapshot_path() {
    with_surface(|surface| {
        let [_, leaf, _] = mount(surface, &sized(40.0));
        let gradient = sized(40.0).push(StyleProperty::BackgroundImage, radial_gradient());
        set_specified_style(leaf, &gradient);
        assert_eq!(surface.surface_snapshot_count(), 1);
        assert_eq!(scene_node(surface, leaf).background_layers().len(), 1);

        // Radial layers are canonicalized against the box paint.
        set_specified_style(
            leaf,
            &gradient
                .clone()
                .push(StyleProperty::BorderTopLeftRadius, corner(8.0)),
        );
        assert_eq!(surface.surface_snapshot_count(), 2);
    });
}

#[test]
fn leaf_updates_render_like_the_snapshot_path() {
    let updated = || {
        sized(40.0)
            .push(StyleProperty::Opacity, number(0.25))
            .push(StyleProperty::BackgroundColor, color("teal"))
            .push(StyleProperty::BorderTopLeftRadius, corner(6.0))
            .push(StyleProperty::Transform, translated(8.0))
    };
    let run = |fast: bool| {
        let mut result = None;
        with_surface(|surface| {
            let [root, leaf, other] = mount(surface, &sized(40.0));
            let mut sink = RecordingRenderer::new(surface.surface());
            surface.present(1, &mut sink).unwrap();
            if fast {
                set_specified_style(leaf, &updated());
                assert_eq!(surface.surface_snapshot_count(), 0);
                set_specified_style(other, &sized(60.0));
            } else {
                // A layout change on a sibling forces the batch through the snapshot path.
                surface.begin_mutation_batch();
                set_specified_style(leaf, &updated());
                set_specified_style(other, &sized(60.0));
                surface.finish_mutation_batch().unwrap();
            }
            assert_eq!(surface.surface_snapshot_count(), 1);
            layout(surface);
            surface.present(1, &mut sink).unwrap();
            let operations = sink.frames().last().unwrap().packet.operations.clone();
            let nodes = [root, leaf, other].map(|element| scene_node(surface, element));
            result = Some((nodes, operations));
        });
        result.unwrap()
    };
    assert_eq!(run(true), run(false));
}
