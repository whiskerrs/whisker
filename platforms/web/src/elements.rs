use std::fmt;
use std::rc::Rc;

use whisker_protocol::{CommandId, ElementRegistration, PropertyId};

use crate::view_definition::{WebMeasurementHandler, WebViewDefinition};
use crate::{WebError, WhiskerValue};

/// DOM implementation of one built-in element, joined to its Rust schema by name.
#[derive(Clone)]
pub(crate) struct WebElementFactory {
    pub(crate) name: String,
    definition: Rc<dyn WebDeclaredFactory>,
    text_content: bool,
    scroll_content: bool,
    measurer: Option<WebMeasurementHandler>,
}

/// A factory whose names became the numbers of one registration.
pub(crate) struct WebBoundElement {
    pub(crate) create: WebNativeConstructor,
    pub(crate) text_content: bool,
    pub(crate) scroll_content: bool,
    pub(crate) measurer: Option<WebMeasurementHandler>,
}

impl WebElementFactory {
    pub(crate) fn declared<T>(
        name: String,
        definition: WebViewDefinition<T>,
        text_content: bool,
        scroll_content: bool,
    ) -> Self
    where
        T: 'static,
    {
        let measurer = definition.measurement.clone();
        Self {
            name,
            definition: Rc::new(definition),
            text_content,
            scroll_content,
            measurer,
        }
    }

    pub(crate) fn bind(
        &self,
        registration: &ElementRegistration,
    ) -> Result<WebBoundElement, WebError> {
        let create = self.definition.bind(registration).map_err(|reason| {
            WebError(format!(
                "DOM factory {} contract mismatch: {reason}",
                registration.name
            ))
        })?;
        Ok(WebBoundElement {
            create,
            text_content: self.text_content,
            scroll_content: self.scroll_content,
            measurer: self.measurer.clone(),
        })
    }
}

impl fmt::Debug for WebElementFactory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WebElementFactory")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

pub(crate) type WebNativeConstructor = Rc<
    dyn Fn(
        &web_sys::Document,
        WebEventEmitter,
    ) -> Result<Box<dyn WebNativeElement>, wasm_bindgen::JsValue>,
>;

pub(crate) trait WebDeclaredFactory {
    fn bind(&self, registration: &ElementRegistration) -> Result<WebNativeConstructor, String>;
}

impl<T> WebDeclaredFactory for WebViewDefinition<T>
where
    T: 'static,
{
    fn bind(&self, registration: &ElementRegistration) -> Result<WebNativeConstructor, String> {
        WebViewDefinition::bind(self, registration)
    }
}

/// Event emitted by one built-in DOM element.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WebNativeEvent {
    pub(crate) event: String,
    pub(crate) detail: WhiskerValue,
}

/// Cloneable event channel handed to each DOM-native element instance.
#[derive(Clone)]
pub(crate) struct WebEventEmitter(pub(crate) Rc<dyn Fn(WebNativeEvent, bool)>);

impl WebEventEmitter {
    /// Emits an event after the browser callback returns, at the next runtime
    /// frame boundary.
    pub(crate) fn emit(&self, event: WebNativeEvent) {
        (self.0)(event, false);
    }

    /// Emits a latency-sensitive Host event before the browser's next paint.
    pub(crate) fn emit_urgent(&self, event: WebNativeEvent) {
        (self.0)(event, true);
    }
}

impl fmt::Debug for WebEventEmitter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("WebEventEmitter(..)")
    }
}

/// One built-in element on the page. Dropping it releases its browser listeners.
pub(crate) trait WebNativeElement: fmt::Debug + 'static {
    fn element(&self) -> web_sys::Element;

    /// Applies one schema-validated property.
    fn set_property(
        &mut self,
        property: PropertyId,
        value: &WhiskerValue,
    ) -> Result<(), wasm_bindgen::JsValue>;

    /// Restores one schema-validated property to its default.
    fn clear_property(&mut self, property: PropertyId) -> Result<(), wasm_bindgen::JsValue>;

    /// Executes one schema-validated command.
    fn invoke_command(
        &mut self,
        command: CommandId,
        arguments: &WhiskerValue,
    ) -> Result<(), wasm_bindgen::JsValue>;
}

fn div(
    document: &web_sys::Document,
    _events: WebEventEmitter,
) -> Result<web_sys::Element, wasm_bindgen::JsValue> {
    document.create_element("div")
}

fn set_scroll_orientation(
    element: &web_sys::Element,
    value: &WhiskerValue,
) -> Result<(), wasm_bindgen::JsValue> {
    let WhiskerValue::String(value) = value else {
        return Err(wasm_bindgen::JsValue::from_str(
            "scroll-orientation must be a string",
        ));
    };
    let horizontal = value == "horizontal";
    let enabled = element
        .get_attribute("data-whisker-scroll-enabled")
        .as_deref()
        != Some("false");
    crate::set_style(
        element,
        "overflow-x",
        if horizontal && enabled {
            "auto"
        } else {
            "hidden"
        },
    )
    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
    crate::set_style(
        element,
        "overflow-y",
        if !horizontal && enabled {
            "auto"
        } else {
            "hidden"
        },
    )
    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
    element.set_attribute(
        "data-whisker-scroll-orientation",
        if horizontal { "horizontal" } else { "vertical" },
    )?;
    if element.has_attribute("data-whisker-snap-align") {
        crate::set_style(
            element,
            "scroll-snap-type",
            if horizontal {
                "x mandatory"
            } else {
                "y mandatory"
            },
        )
        .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
    }
    Ok(())
}

fn set_scroll_enabled(
    element: &web_sys::Element,
    value: &WhiskerValue,
) -> Result<(), wasm_bindgen::JsValue> {
    let WhiskerValue::Bool(enabled) = value else {
        return Err(wasm_bindgen::JsValue::from_str(
            "enable-scroll must be a boolean",
        ));
    };
    element.set_attribute(
        "data-whisker-scroll-enabled",
        if *enabled { "true" } else { "false" },
    )?;
    let orientation = element
        .get_attribute("data-whisker-scroll-orientation")
        .unwrap_or_else(|| "vertical".to_owned());
    set_scroll_orientation(element, &WhiskerValue::String(orientation))
}

fn set_scroll_indicator_visible(
    element: &web_sys::Element,
    value: &WhiskerValue,
) -> Result<(), wasm_bindgen::JsValue> {
    let WhiskerValue::Bool(visible) = value else {
        return Err(wasm_bindgen::JsValue::from_str(
            "show-scroll-indicator must be a boolean",
        ));
    };
    crate::set_style(
        element,
        "scrollbar-width",
        if *visible { "auto" } else { "none" },
    )
    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
}

fn set_item_snap(
    element: &web_sys::Element,
    value: &WhiskerValue,
) -> Result<(), wasm_bindgen::JsValue> {
    let WhiskerValue::Map(value) = value else {
        return Err(wasm_bindgen::JsValue::from_str("item-snap must be a map"));
    };
    let factor = match value.get("factor") {
        Some(WhiskerValue::Float(value)) => *value,
        Some(WhiskerValue::Int(value)) => *value as f64,
        _ => 0.0,
    };
    let offset = match value.get("offset") {
        Some(WhiskerValue::Float(value)) => *value,
        Some(WhiskerValue::Int(value)) => *value as f64,
        _ => 0.0,
    };
    let alignment = if factor < 0.25 {
        "start"
    } else if factor < 0.75 {
        "center"
    } else {
        "end"
    };
    let axis = if element
        .get_attribute("data-whisker-scroll-orientation")
        .as_deref()
        == Some("horizontal")
    {
        "x"
    } else {
        "y"
    };
    crate::set_style(element, "scroll-snap-type", &format!("{axis} mandatory"))
        .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
    element.set_attribute("data-whisker-snap-factor", &factor.to_string())?;
    element.set_attribute("data-whisker-snap-offset", &offset.to_string())?;
    crate::set_style(
        element,
        if axis == "x" {
            "scroll-padding-left"
        } else {
            "scroll-padding-top"
        },
        &format!("{}px", (-offset).max(0.0)),
    )
    .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
    element.set_attribute("data-whisker-snap-align", alignment)?;
    let snap_stop = element
        .get_attribute("data-whisker-snap-stop")
        .unwrap_or_else(|| "normal".to_owned());
    let children = element.children();
    for index in 0..children.length() {
        if let Some(child) = children.item(index) {
            crate::set_style(&child, "scroll-snap-align", alignment)
                .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
            crate::set_style(&child, "scroll-snap-stop", &snap_stop)
                .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        }
    }
    Ok(())
}

fn set_scroll_snap_stop(
    element: &web_sys::Element,
    value: &WhiskerValue,
) -> Result<(), wasm_bindgen::JsValue> {
    let WhiskerValue::String(value) = value else {
        return Err(wasm_bindgen::JsValue::from_str(
            "scroll-snap-stop must be a string",
        ));
    };
    let value = if value == "always" {
        "always"
    } else {
        "normal"
    };
    element.set_attribute("data-whisker-snap-stop", value)?;
    let children = element.children();
    for index in 0..children.length() {
        if let Some(child) = children.item(index) {
            crate::set_style(&child, "scroll-snap-stop", value)
                .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
        }
    }
    Ok(())
}

fn scroll(
    element: &web_sys::Element,
    value: &WhiskerValue,
    relative: bool,
) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast;

    let WhiskerValue::Map(value) = value else {
        return Err(wasm_bindgen::JsValue::from_str(
            "scroll command arguments must be a map",
        ));
    };
    let offset = match value.get("offset") {
        Some(WhiskerValue::Float(value)) => *value,
        Some(WhiskerValue::Int(value)) => *value as f64,
        _ => 0.0,
    };
    let smooth = matches!(value.get("smooth"), Some(WhiskerValue::Bool(true)));
    let Some(element) = element.dyn_ref::<web_sys::HtmlElement>() else {
        return Err(wasm_bindgen::JsValue::from_str(
            "ScrollView command target must be an HtmlElement",
        ));
    };
    let horizontal = element
        .get_attribute("data-whisker-scroll-orientation")
        .as_deref()
        == Some("horizontal");
    let current = if horizontal {
        element.scroll_left()
    } else {
        element.scroll_top()
    };
    let target = if relative {
        f64::from(current) + offset
    } else {
        offset
    };
    let options = web_sys::ScrollToOptions::new();
    options.set_behavior(if smooth {
        web_sys::ScrollBehavior::Smooth
    } else {
        web_sys::ScrollBehavior::Instant
    });
    if horizontal {
        options.set_left(target);
    } else {
        options.set_top(target);
    }
    element.scroll_to_with_scroll_to_options(&options);
    Ok(())
}

/// Every element that the engine itself declares.
pub(crate) fn built_in_elements() -> Vec<WebElementFactory> {
    vec![
        WebViewDefinition::new("whisker.ui/View", div, Clone::clone).into_web_factory(),
        WebViewDefinition::new(
            whisker::runtime::MODULE_VIEW_ELEMENT_NAME,
            div,
            Clone::clone,
        )
        .measurement(crate::module_object::measure)
        .into_web_factory(),
        WebViewDefinition::new(
            whisker::runtime::MODULE_CONTAINER_ELEMENT_NAME,
            div,
            Clone::clone,
        )
        .into_web_factory(),
        crate::text_element::definition().into_web_factory(),
        WebViewDefinition::new("whisker.ui/ScrollView", div, Clone::clone)
            .scroll_container()
            .prop(
                "scroll-orientation",
                |element, value| set_scroll_orientation(element, value),
                |element| set_scroll_orientation(element, &WhiskerValue::String("vertical".into())),
            )
            .prop(
                "item-snap",
                |element, value| set_item_snap(element, value),
                |element| {
                    crate::set_style(element, "scroll-snap-type", "none")
                        .map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))?;
                    element.remove_attribute("data-whisker-snap-align")?;
                    element.remove_attribute("data-whisker-snap-factor")?;
                    element.remove_attribute("data-whisker-snap-offset")?;
                    Ok(())
                },
            )
            .prop(
                "scroll-snap-stop",
                |element, value| set_scroll_snap_stop(element, value),
                |element| set_scroll_snap_stop(element, &WhiskerValue::String("normal".into())),
            )
            .prop(
                "enable-scroll",
                |element, value| set_scroll_enabled(element, value),
                |element| set_scroll_enabled(element, &WhiskerValue::Bool(true)),
            )
            .prop(
                "show-scroll-indicator",
                |element, value| set_scroll_indicator_visible(element, value),
                |element| set_scroll_indicator_visible(element, &WhiskerValue::Bool(true)),
            )
            // Browsers have no native pull-to-refresh for an element.
            .prop("enable-refresh", |_, _| Ok(()), |_| Ok(()))
            .prop("refreshing", |_, _| Ok(()), |_| Ok(()))
            .command("scrollTo", |element, value| scroll(element, value, false))
            .command("scrollBy", |element, value| scroll(element, value, true))
            .event("scroll")
            .event("refresh")
            .into_web_factory(),
    ]
}

#[cfg(test)]
mod element_registry_tests {
    use super::*;
    use crate::scene::element_registry::DomElementRegistry;
    use whisker::ElementRegistry;
    use whisker_protocol::{
        AvailableSpace, CustomMeasurePayload, ElementMeasurement, ElementPropertySchema,
        ElementTypeId, ElementValueKind, MeasureConstraints, MeasuredSize, MeasurementKey,
        MeasurementPayload, MeasurementRequest, ModuleMeasureRequest, NodeId,
    };

    #[test]
    fn missing_or_unmatched_dom_factories_fail_bootstrap() {
        let registrations = ElementRegistry::standard().registrations().to_vec();
        let missing = DomElementRegistry::bind(&registrations, &[]).err().unwrap();
        assert!(missing.0.contains("missing DOM factory"));

        let mut factories = built_in_elements();
        factories.push(
            WebViewDefinition::new("whisker.test/Unknown", div, Clone::clone).into_web_factory(),
        );
        let unknown = DomElementRegistry::bind(&registrations, &factories)
            .err()
            .unwrap();
        assert!(unknown.0.contains("has no Rust element schema"));
    }

    #[test]
    fn declared_host_members_must_match_the_rust_schema_at_bootstrap() {
        let registration = ElementRegistration {
            element_type: ElementTypeId::new(20).unwrap(),
            name: "whisker.test/Toggle".into(),
            child_policy: whisker_protocol::ChildPolicy::None,
            measurement: ElementMeasurement::None,
            text_style: false,
            properties: vec![ElementPropertySchema {
                property: PropertyId::new(1).unwrap(),
                name: "checked".into(),
                value: ElementValueKind::Bool,
            }],
            events: Vec::new(),
            commands: Vec::new(),
        };
        let definition = WebViewDefinition::new(
            "whisker.test/Toggle",
            |_, _| Ok(()),
            |_| unreachable!("the factory is not instantiated during bootstrap"),
        )
        .prop("misspelled", |_, _| Ok(()), |_| Ok(()));
        let factory = definition.into_web_factory();

        let error = DomElementRegistry::bind(&[registration], &[factory])
            .err()
            .unwrap();
        assert!(error.0.contains("contract mismatch"));
        assert!(error.0.contains("misspelled"));
        assert!(error.0.contains("checked"));
    }

    #[test]
    fn declared_measurement_is_part_of_the_web_contract() {
        let registration = ElementRegistration {
            element_type: ElementTypeId::new(21).unwrap(),
            name: "whisker.test/NativeInput".into(),
            child_policy: whisker_protocol::ChildPolicy::None,
            measurement: ElementMeasurement::Custom,
            text_style: false,
            properties: Vec::new(),
            events: Vec::new(),
            commands: Vec::new(),
        };
        let definition = WebViewDefinition::new(
            "whisker.test/NativeInput",
            |_, _| Ok(()),
            |_| unreachable!("binding does not instantiate the DOM object"),
        )
        .measurement(|_| Some(MeasuredSize::new(90.0, 28.0)));
        let factory = definition.into_web_factory().bind(&registration).unwrap();
        let request = MeasurementRequest {
            key: MeasurementKey::new(1).unwrap(),
            node: NodeId::new(1).unwrap(),
            element_type: registration.element_type,
            environment_epoch: 5,
            constraints: MeasureConstraints {
                known_dimensions: [None, None],
                available_space: [AvailableSpace::MaxContent; 2],
            },
            payload: MeasurementPayload::Custom(CustomMeasurePayload {
                version: 1,
                data: WhiskerValue::Bytes(Vec::new()),
            }),
        };
        let module_request = ModuleMeasureRequest::from(&request);
        assert!(matches!(
            factory.measurer.unwrap()(&module_request),
            Some(size) if size == MeasuredSize::new(90.0, 28.0)
        ));
    }
}
