use super::*;
use crate::element::ElementTag;
use crate::reactive::Owner;
use crate::view::{create_element, try_invoke_element_command};

fn with_scroll_view(f: impl FnOnce(&SurfaceRuntime, Element)) {
    let context = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
    context.enter(|| {
        let owner = Owner::new(None);
        let surface = SurfaceRuntime::new(
            SurfaceId::new(97).unwrap(),
            StyleEnvironment::new(320.0, 480.0, 1.0, 14.0),
        );
        owner.with(|| {
            with_installed_renderer(surface.renderer(), || {
                f(&surface, create_element(ElementTag::ScrollView));
            });
        });
        owner.dispose();
    });
}

#[test]
fn a_property_needs_a_declared_name_and_type() {
    with_scroll_view(|surface, element| {
        let mut state = surface.state.borrow_mut();
        assert!(matches!(
            state.set_property_value(element, "no-such-prop", WhiskerValue::Bool(true)),
            Err(RuntimeBindingError::UnsupportedAttribute { .. })
        ));
        assert!(matches!(
            state.set_property_value(element, "enable-scroll", WhiskerValue::Int(1)),
            Err(RuntimeBindingError::InvalidElementValue { .. })
        ));
        assert!(
            state
                .set_property_value(element, "enable-scroll", WhiskerValue::Bool(true))
                .is_ok()
        );
    });
}

#[test]
fn a_command_needs_a_declared_name() {
    with_scroll_view(|_, element| {
        assert!(matches!(
            try_invoke_element_command(element, "noSuchCommand", WhiskerValue::Null),
            Some(Err(_))
        ));
    });
}
