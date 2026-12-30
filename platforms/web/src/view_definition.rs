use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

use whisker_protocol::{
    CommandId, ElementRegistration, MeasuredSize, ModuleMeasureRequest, PropertyId,
};

use crate::WhiskerValue;
use crate::elements::{WebElementFactory, WebEventEmitter, WebNativeConstructor, WebNativeElement};

type WebViewConstructor<T> =
    Rc<dyn Fn(&web_sys::Document, WebEventEmitter) -> Result<T, wasm_bindgen::JsValue>>;
type WebElementGetter<T> = Rc<dyn Fn(&T) -> web_sys::Element>;
type WebPropSetter<T> = Rc<dyn Fn(&mut T, &WhiskerValue) -> Result<(), wasm_bindgen::JsValue>>;
type WebPropClearer<T> = Rc<dyn Fn(&mut T) -> Result<(), wasm_bindgen::JsValue>>;
type WebCommandHandler<T> = Rc<dyn Fn(&mut T, &WhiskerValue) -> Result<(), wasm_bindgen::JsValue>>;
pub(crate) type WebMeasurementHandler = Rc<dyn Fn(&ModuleMeasureRequest) -> Option<MeasuredSize>>;

struct WebPropBinding<T> {
    set: WebPropSetter<T>,
    clear: WebPropClearer<T>,
}

impl<T> Clone for WebPropBinding<T> {
    fn clone(&self) -> Self {
        Self {
            set: Rc::clone(&self.set),
            clear: Rc::clone(&self.clear),
        }
    }
}

/// Declares the properties, events and commands of one built-in element.
pub(crate) struct WebViewDefinition<T> {
    name: String,
    create: WebViewConstructor<T>,
    element: WebElementGetter<T>,
    properties: HashMap<String, WebPropBinding<T>>,
    events: HashSet<String>,
    commands: HashMap<String, WebCommandHandler<T>>,
    pub(crate) measurement: Option<WebMeasurementHandler>,
    plain_text: bool,
    scroll_content: bool,
}

impl<T> WebViewDefinition<T>
where
    T: 'static,
{
    /// Declares how DOM-backed state is created and which DOM element is
    /// mounted as its content object.
    pub(crate) fn new(
        name: impl Into<String>,
        create: impl Fn(&web_sys::Document, WebEventEmitter) -> Result<T, wasm_bindgen::JsValue>
        + 'static,
        element: impl Fn(&T) -> web_sys::Element + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            create: Rc::new(create),
            element: Rc::new(element),
            properties: HashMap::new(),
            events: HashSet::new(),
            commands: HashMap::new(),
            measurement: None,
            plain_text: false,
            scroll_content: false,
        }
    }

    /// Declares that this DOM implementation consumes normalized plain text.
    pub(crate) fn plain_text(mut self) -> Self {
        self.plain_text = true;
        self
    }

    /// Declares the Host-local scroll presentation used by this element.
    pub(crate) fn scroll_container(mut self) -> Self {
        self.scroll_content = true;
        self
    }

    /// Declares one property by its stable Host name.
    pub(crate) fn prop(
        mut self,
        property: impl Into<String>,
        set: impl Fn(&mut T, &WhiskerValue) -> Result<(), wasm_bindgen::JsValue> + 'static,
        clear: impl Fn(&mut T) -> Result<(), wasm_bindgen::JsValue> + 'static,
    ) -> Self {
        let property = property.into();
        assert!(!property.trim().is_empty(), "Web property name is empty");
        assert!(
            self.properties
                .insert(
                    property.clone(),
                    WebPropBinding {
                        set: Rc::new(set),
                        clear: Rc::new(clear),
                    },
                )
                .is_none(),
            "duplicate Web property binding for {property}"
        );
        self
    }

    /// Declares one event by its stable Host name.
    pub(crate) fn event(mut self, event: impl Into<String>) -> Self {
        let event = event.into();
        assert!(!event.trim().is_empty(), "Web event name is empty");
        assert!(
            self.events.insert(event.clone()),
            "duplicate Web event binding for {event}"
        );
        self
    }

    /// Declares one command by its stable Host name.
    pub(crate) fn command(
        mut self,
        command: impl Into<String>,
        handler: impl Fn(&mut T, &WhiskerValue) -> Result<(), wasm_bindgen::JsValue> + 'static,
    ) -> Self {
        let command = command.into();
        assert!(!command.trim().is_empty(), "Web command name is empty");
        assert!(
            self.commands
                .insert(command.clone(), Rc::new(handler))
                .is_none(),
            "duplicate Web command binding for {command}"
        );
        self
    }

    /// Supplies synchronous Host intrinsic measurement for Custom or
    /// ReplacedContent schemas. `None` means unsupported for this request.
    pub(crate) fn measurement(
        mut self,
        measure: impl Fn(&ModuleMeasureRequest) -> Option<MeasuredSize> + 'static,
    ) -> Self {
        assert!(
            self.measurement.replace(Rc::new(measure)).is_none(),
            "duplicate Web Measurement binding for {}",
            self.name
        );
        self
    }

    pub(crate) fn bind(
        &self,
        registration: &ElementRegistration,
    ) -> Result<WebNativeConstructor, String> {
        if registration.child_policy.accepts_plain_text() != self.plain_text {
            return Err(format!(
                "plain-text policy differs: Host={}, Rust={:?}",
                self.plain_text, registration.child_policy
            ));
        }
        if registration.text_style {
            return Err("inherited text style is not supported".into());
        }
        let needs_host_measurement = matches!(
            registration.measurement,
            whisker_protocol::ElementMeasurement::ReplacedContent
                | whisker_protocol::ElementMeasurement::Custom
        );
        if needs_host_measurement != self.measurement.is_some() {
            return Err(format!(
                "measurement capability differs: Host={}, Rust={:?}",
                self.measurement.is_some(),
                registration.measurement
            ));
        }
        let schema_properties = registration
            .properties
            .iter()
            .map(|property| property.name.clone())
            .collect::<HashSet<_>>();
        let schema_events = registration
            .events
            .iter()
            .map(|event| event.name.clone())
            .collect::<HashSet<_>>();
        let schema_commands = registration
            .commands
            .iter()
            .map(|command| command.name.clone())
            .collect::<HashSet<_>>();
        let declared_properties = self.properties.keys().cloned().collect::<HashSet<_>>();
        let declared_commands = self.commands.keys().cloned().collect::<HashSet<_>>();
        if declared_properties != schema_properties {
            return Err(format!(
                "property declarations differ: Host={declared_properties:?}, Rust={schema_properties:?}"
            ));
        }
        if self.events != schema_events {
            return Err(format!(
                "event declarations differ: Host={:?}, Rust={schema_events:?}",
                self.events
            ));
        }
        if declared_commands != schema_commands {
            return Err(format!(
                "command declarations differ: Host={declared_commands:?}, Rust={schema_commands:?}"
            ));
        }
        let properties = registration
            .properties
            .iter()
            .map(|schema| (schema.property, self.properties[&schema.name].clone()))
            .collect();
        let commands = registration
            .commands
            .iter()
            .map(|schema| (schema.command, Rc::clone(&self.commands[&schema.name])))
            .collect();
        let definition = Rc::new(BoundWebViewDefinition {
            create: Rc::clone(&self.create),
            element: Rc::clone(&self.element),
            properties,
            commands,
        });
        Ok(Rc::new(move |document, emitter| {
            Ok(Box::new(DeclaredWebElement {
                state: (definition.create)(document, emitter)?,
                definition: definition.clone(),
            }))
        }))
    }
}

impl<T> WebViewDefinition<T>
where
    T: 'static,
{
    pub(crate) fn into_web_factory(self) -> WebElementFactory {
        let name = self.name.clone();
        let plain_text = self.plain_text;
        let scroll_content = self.scroll_content;
        WebElementFactory::declared(name, self, plain_text, scroll_content)
    }
}

struct BoundWebViewDefinition<T> {
    create: WebViewConstructor<T>,
    element: WebElementGetter<T>,
    properties: HashMap<PropertyId, WebPropBinding<T>>,
    commands: HashMap<CommandId, WebCommandHandler<T>>,
}

struct DeclaredWebElement<T> {
    state: T,
    definition: Rc<BoundWebViewDefinition<T>>,
}

impl<T> fmt::Debug for DeclaredWebElement<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DeclaredWebElement(..)")
    }
}

impl<T> WebNativeElement for DeclaredWebElement<T>
where
    T: 'static,
{
    fn element(&self) -> web_sys::Element {
        (self.definition.element)(&self.state)
    }

    fn set_property(
        &mut self,
        property: PropertyId,
        value: &WhiskerValue,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let binding = self
            .definition
            .properties
            .get(&property)
            .expect("Web Host validates property IDs");
        (binding.set)(&mut self.state, value)
    }

    fn clear_property(&mut self, property: PropertyId) -> Result<(), wasm_bindgen::JsValue> {
        let binding = self
            .definition
            .properties
            .get(&property)
            .expect("Web Host validates property IDs");
        (binding.clear)(&mut self.state)
    }

    fn invoke_command(
        &mut self,
        command: CommandId,
        arguments: &WhiskerValue,
    ) -> Result<(), wasm_bindgen::JsValue> {
        let handler = self
            .definition
            .commands
            .get(&command)
            .expect("Web Host validates command IDs");
        handler(&mut self.state, arguments)
    }
}
