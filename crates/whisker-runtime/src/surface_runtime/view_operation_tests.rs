use super::*;
use crate::ElementProviderMetadata;
use crate::reactive::Owner;
use crate::view::{create_element_by_name, run_view_member, set_root, set_view_member};
use std::convert::Infallible;
use whisker_engine::RecordingRenderer;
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
