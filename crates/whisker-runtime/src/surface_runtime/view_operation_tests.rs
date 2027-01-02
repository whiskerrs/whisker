use super::*;
use crate::ElementProviderMetadata;
use crate::reactive::Owner;
use crate::view::{
    append_child, bind_view_styles, create_element, create_element_by_name, run_view_member,
    set_root, set_specified_style, set_view_member,
};
use std::convert::Infallible;
use whisker_engine::RecordingRenderer;
use whisker_engine::whisker_style::{ColorValue, StyleValue};
use whisker_protocol::{
    ChildPolicy, ElementCommandSchema, ElementMeasurement, ElementPropertySchema, ElementSchema,
    ElementValueKind, MeasurementRequest, MeasurementResponse, Operation,
};

struct NoMeasurements;
impl MeasurementProvider for NoMeasurements {
    type Error = Infallible;
    fn measure_batch(
        &mut self,
        _: SurfaceId,
        _: &[MeasurementRequest],
        _: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[test]
fn an_operation_that_the_element_declares_is_an_ordinary_command_after_the_props() {
    let (src, play) = (PropertyId::new(3).unwrap(), CommandId::new(4).unwrap());
    let registry = ElementRegistry::standard_builder()
        .register_provider(ElementProviderMetadata::named(ElementSchema {
            name: "whisker.test:Cpp".into(),
            child_policy: ChildPolicy::None,
            measurement: ElementMeasurement::None,
            text_style: false,
            properties: vec![ElementPropertySchema {
                property: src,
                name: "src".into(),
                value: ElementValueKind::String,
            }],
            events: Vec::new(),
            commands: vec![ElementCommandSchema {
                command: play,
                name: "play".into(),
                arguments: ElementValueKind::Null,
            }],
        }))
        .build()
        .unwrap();
    let context = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
    context.enter(|| {
        let owner = Owner::new(None);
        let surface = SurfaceRuntime::with_element_registry(
            SurfaceId::new(98).unwrap(),
            StyleEnvironment::new(100.0, 100.0, 1.0, 14.0),
            registry,
        );
        with_installed_renderer(surface.renderer(), || {
            let root = owner.with(|| create_element_by_name("whisker.test:Cpp"));
            run_view_member(root, 4, WhiskerValue::Null);
            run_view_member(root, 5, WhiskerValue::Null);
            set_view_member(root, 3, WhiskerValue::String("a".into()));
            set_root(root);
        });
        surface.send_view_operations().unwrap();
        let mut renderer = RecordingRenderer::new(surface.surface());
        surface
            .render_frame(
                LayoutSize::new(100.0, 100.0),
                1,
                1,
                &mut NoMeasurements,
                &mut renderer,
                LayoutOptions::default(),
            )
            .unwrap();
        let sent: Vec<_> = renderer.frames()[0]
            .packet
            .operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::SetProperty { property, .. } => Some(property.get()),
                Operation::InvokeCommand { command, .. } => Some(command.get()),
                _ => None,
            })
            .collect();
        assert_eq!(
            sent,
            [src.get(), play.get(), CommandId::view_member(5).get()]
        );
        with_installed_renderer(surface.renderer(), || owner.dispose());
    });
}

const RED: i64 = 0xffff_0000;
const BLACK: i64 = 0xff00_0000;

fn red() -> SpecifiedStyle {
    SpecifiedStyle::new().push(
        StyleProperty::Color,
        StyleValue::Color(ColorValue::Named("red".into())),
    )
}

/// Mounts a View that applies `color` itself below a root in one batch, and returns the colors
/// that the first frame carries.
fn colors_of_first_frame(style: impl FnOnce(Element, Element)) -> Vec<WhiskerValue> {
    let color = PropertyId::view_member(3);
    let registry = ElementRegistry::standard_builder()
        .register_provider(ElementProviderMetadata::named(ElementSchema {
            name: "whisker.test:Styled".into(),
            child_policy: ChildPolicy::None,
            measurement: ElementMeasurement::None,
            text_style: false,
            properties: Vec::new(),
            events: Vec::new(),
            commands: Vec::new(),
        }))
        .build()
        .unwrap();
    let context = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
    context.enter(|| {
        let owner = Owner::new(None);
        let surface = SurfaceRuntime::with_element_registry(
            SurfaceId::new(98).unwrap(),
            StyleEnvironment::new(100.0, 100.0, 1.0, 14.0),
            registry,
        );
        with_installed_renderer(surface.renderer(), || {
            owner.with(|| {
                let root = create_element(ElementTag::View);
                set_root(root);
                surface.begin_mutation_batch();
                let view = create_element_by_name("whisker.test:Styled");
                bind_view_styles(view, &[(ViewStyle::Color, 3)]);
                append_child(root, view);
                style(root, view);
                surface.finish_mutation_batch().unwrap();
            });
        });
        let mut renderer = RecordingRenderer::new(surface.surface());
        surface
            .render_frame(
                LayoutSize::new(100.0, 100.0),
                1,
                1,
                &mut NoMeasurements,
                &mut renderer,
                LayoutOptions::default(),
            )
            .unwrap();
        with_installed_renderer(surface.renderer(), || owner.dispose());
        renderer.frames()[0]
            .packet
            .operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::SetProperty {
                    property, value, ..
                } if *property == color => Some(value.clone()),
                _ => None,
            })
            .collect()
    })
}

#[test]
fn a_view_that_applies_styles_receives_them_when_they_never_change() {
    assert_eq!(colors_of_first_frame(|_, _| {}), [WhiskerValue::Int(BLACK)]);
}

#[test]
fn a_view_that_applies_styles_can_be_styled_in_the_batch_that_creates_it() {
    assert_eq!(
        colors_of_first_frame(|_, view| {
            set_specified_style(view, &red());
        }),
        [WhiskerValue::Int(RED)]
    );
}

#[test]
fn an_ancestor_can_change_inherited_styles_in_the_batch_that_creates_a_view() {
    assert_eq!(
        colors_of_first_frame(|root, _| {
            set_specified_style(root, &red());
        }),
        [WhiskerValue::Int(RED)]
    );
}
