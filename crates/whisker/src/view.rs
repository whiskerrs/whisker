//! What `#[whisker::view]` expands to: the struct's fields, its builder and its element.

use std::cell::RefCell;
use std::rc::Rc;

use whisker_runtime::event::BindType;
use whisker_runtime::module_object::{
    Arguments, Failure, Field, Id, Measured, ModuleError, OBJECT, Object, Returned, ViewClass,
    ViewEvent, ViewMeasure, ViewStyles, attach_view, view_class, wait_view, warn_missing_view,
};
use whisker_runtime::reactive::{RwSignal, Signal, StoredValue, effect, on_cleanup, on_mount};
use whisker_runtime::value::WhiskerValue;
use whisker_runtime::view::{
    Element, bind_view_measure, bind_view_styles, create_element, create_element_by_name,
    run_view_member, set_event_listener, set_view_content, set_view_member,
};
use whisker_runtime::{
    ElementProviderMetadata, ElementTag, MODULE_CONTAINER_ELEMENT_NAME, MODULE_VIEW_ELEMENT_NAME,
};

use crate::css::{Color, Direction, FontStyle, TextAlign};
use crate::{
    ChildPolicy, CommandId, ElementCommandSchema, ElementEventSchema, ElementMeasurement,
    ElementPropertySchema, ElementRef, ElementSchema, ElementValueKind, EventId, PropertyId,
};

/// Implemented by `#[whisker::view]`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a View",
    label = "a trait without `new` belongs to a struct with `#[whisker::view]`"
)]
pub trait View: Named {
    /// `#[whisker::view(children)]`
    const HAS_CHILDREN: bool;

    fn link(self) -> Link;
    /// Gives the signals their starting values and removes the app's closures.
    fn reset(self);
    /// Removes the app's closures.
    fn clear(self);
}

/// The props a View's trait declares. Implemented by `#[whisker::methods]`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no trait that declares its props and operations",
    label = "add a trait with `#[whisker::methods({Self})]`, which can be empty"
)]
pub trait Declared: View + Object {
    type Props: Default;
    /// One [`Missing`] for each required prop.
    type Missing;
    /// The styles that the View applies itself.
    const STYLES: ViewStyles;
    /// `None` when the size of the content does not matter to layout.
    const MEASURED: Option<Measured>;
    /// For an implementation in C++, which only Windows can have.
    const CPP: Option<CppMembers> = None;
}

/// What a View in C++ registers handlers for.
#[derive(Clone, Copy, Default)]
pub struct CppMembers {
    pub props: &'static [CppMember],
    pub operations: &'static [CppMember],
}

/// The number, the name, and the type of what it receives.
pub type CppMember = (u32, &'static str, ElementValueKind);

/// The element that the Windows Host creates for `T`.
pub fn cpp_element<T: Declared>() -> ElementProviderMetadata {
    let members = T::CPP.unwrap_or_default();
    ElementProviderMetadata::named(ElementSchema {
        name: T::NAME.to_owned(),
        child_policy: if T::HAS_CHILDREN {
            ChildPolicy::Elements
        } else {
            ChildPolicy::None
        },
        measurement: match T::MEASURED {
            Some(_) => ElementMeasurement::Custom,
            None => ElementMeasurement::None,
        },
        text_style: false,
        properties: members
            .props
            .iter()
            .chain(has_answers::<T>().then_some(&CPP_OBJECT))
            .map(|&(member, name, value)| ElementPropertySchema {
                property: PropertyId::new(member).expect("members are numbered from FIRST_METHOD"),
                name: name.to_owned(),
                value,
            })
            .collect(),
        events: events::<T>()
            .zip(1..)
            .map(|(event, id)| ElementEventSchema {
                event: EventId::new(id).expect("events are numbered from 1"),
                name: event.name.to_owned(),
                detail: None,
            })
            .collect(),
        commands: members
            .operations
            .iter()
            .map(|&(member, name, arguments)| ElementCommandSchema {
                command: CommandId::new(member).expect("members are numbered from FIRST_METHOD"),
                name: name.to_owned(),
                arguments,
            })
            .collect(),
    })
}

/// The prop that tells a View in C++ which object to ask. Its number is free, because the props of
/// authors come after it.
const CPP_OBJECT: CppMember = (1, "whisker-object", ElementValueKind::Int);

fn handlers<T: Object>() -> &'static [ViewEvent<T>] {
    T::HANDLERS.map_or(&[], |handlers| handlers.events)
}

/// The handlers that C++ calls with `Emit`.
fn events<T: Object>() -> impl Iterator<Item = &'static ViewEvent<T>> {
    handlers::<T>().iter().filter(|event| !event.is_answered)
}

/// Whether C++ has handlers to call with `Ask`.
fn has_answers<T: Object>() -> bool {
    handlers::<T>().iter().any(|event| event.is_answered)
}

/// Marks a required prop that the builder does not have yet.
pub struct Missing;

/// Marks a required prop that the builder has.
pub struct Present;

/// What an [`ElementRef`] can point at.
#[diagnostic::on_unimplemented(
    message = "an `ElementRef` cannot point at `{Self}`",
    label = "this is neither a `#[whisker::view]` nor a component with an `element_ref: ElementRef<Self>`"
)]
pub trait Referent: Copy + 'static {
    fn create() -> Self;
}

impl Referent for () {
    fn create() -> Self {}
}

/// A View, or a component whose author wrote its struct.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is neither a View nor a component that a reference can point at"
)]
pub trait Named: Copy + 'static {
    /// Creates the fields, which belong to the current Owner.
    fn create() -> Self;
}

impl<T: Named> Referent for T {
    fn create() -> Self {
        <T as Named>::create()
    }
}

/// Lets `reference` point at `element` until the current Owner ends.
pub fn bind(reference: impl Into<ElementRef>, element: Element) {
    let reference = reference.into();
    reference.__bind(element);
    // A swap of branches mounts the new element before this cleanup runs, so a shared reference
    // may already point at the new one.
    on_cleanup(move || {
        if reference.element() == Some(element) {
            reference.__unbind();
        }
    });
}

/// A reference that the builder of `T` accepts.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot point at `{T}`",
    label = "use `ElementRef::<{T}>::new()`"
)]
pub trait PointsAt<T> {
    fn parts(self) -> (ElementRef, Option<T>);
}

impl<T: Named> PointsAt<T> for ElementRef<T> {
    fn parts(self) -> (ElementRef, Option<T>) {
        (self.into(), Some(self.__value()))
    }
}

impl<T: Named> PointsAt<T> for ElementRef {
    fn parts(self) -> (ElementRef, Option<T>) {
        (self, None)
    }
}

type Closure<T, O> = Rc<dyn Fn(T) -> O>;

/// The closure an app passed for an event of a [`#[whisker::view]`](macro@crate::view).
///
/// The struct has it as a field, and a handler calls it with [`run`](Self::run).
///
/// ```ignore
/// #[whisker::view]
/// pub struct Video { on_ended: EventCallback<f64> }
///
/// #[whisker::handlers]
/// impl Video {
///     fn ended(&self, at: f64) { self.on_ended.run(at); }
/// }
///
/// render! { Video(src: "a.mp4", on_ended: move |at| log(at)) }
/// ```
///
/// It is empty until `render!` passes a closure and after the View has left the screen.
pub struct EventCallback<T: 'static = (), O: 'static = ()>(RwSignal<Option<Closure<T, O>>>);

impl<T, O> Clone for EventCallback<T, O> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, O> Copy for EventCallback<T, O> {}

impl<T, O> EventCallback<T, O> {
    /// Calls the app's closure. `None` when there is none.
    pub fn run(&self, argument: T) -> Option<O> {
        let callback = self.0.try_get_untracked()??;
        Some(callback(argument))
    }

    #[doc(hidden)]
    pub fn __set(&self, callback: Option<Rc<dyn Fn(T) -> O>>) {
        self.0.try_set(callback);
    }
}

/// A field of a `#[whisker::view]`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a field of a View",
    label = "a field is an `EventCallback` or an `RwSignal` whose type implements `Default`"
)]
pub trait ViewField: Copy {
    fn create() -> Self;
    fn reset(self);
    fn clear(self) {}
}

impl<T: Default + 'static> ViewField for RwSignal<T> {
    fn create() -> Self {
        Self::new(T::default())
    }

    fn reset(self) {
        self.try_set(T::default());
    }
}

impl<T, O> ViewField for EventCallback<T, O> {
    fn create() -> Self {
        Self(RwSignal::new(None))
    }

    fn reset(self) {
        self.clear();
    }

    fn clear(self) {
        self.__set(None);
    }
}

/// The elements a View's struct is on. More than one is an error, except during an update.
#[derive(Clone, Copy)]
pub struct Link(StoredValue<Rc<RefCell<Uses>>>);

#[derive(Default)]
struct Uses {
    /// The last one is current.
    elements: Vec<(Element, Target)>,
    was_attached: bool,
}

/// What receives the operations of a View.
#[derive(Clone, Copy)]
enum Target {
    Object(Id),
    Cpp,
    /// This platform has no implementation.
    Missing,
}

impl Link {
    pub fn create() -> Self {
        Self(StoredValue::new(Rc::default()))
    }

    fn current(self) -> Option<(Element, Target)> {
        self.0.try_get()?.borrow().elements.last().copied()
    }

    /// Queues an operation. Does nothing while the View is not on screen.
    pub fn run(self, member: u32, arguments: impl FnOnce() -> WhiskerValue) {
        match self.current() {
            None | Some((_, Target::Missing)) => {}
            Some((element, _)) => run_view_member(element, member, arguments()),
        }
    }

    /// Runs an `async` operation, whose last argument is the number `arguments` receives.
    pub async fn wait<R: Returned + 'static, E: Failure + 'static>(
        self,
        member: u32,
        arguments: impl FnOnce(i64) -> WhiskerValue,
    ) -> Result<R, E> {
        match self.current().ok_or(ModuleError::Detached)? {
            (element, Target::Object(id)) => wait_view(id, element, member, arguments).await,
            _ => Err(ModuleError::Unavailable.into()),
        }
    }
}

/// The element of one View while its builder collects props and events.
pub struct Placed<T> {
    pub element: Element,
    /// Taken by [`attach`](Self::attach).
    class: Option<ViewClass>,
    has_host: bool,
    is_cpp: bool,
    reference: Option<(ElementRef, Option<T>)>,
}

impl<T: Declared> Placed<T> {
    pub fn create() -> Self {
        let class = view_class::<T>();
        let is_cpp = class.is_none() && T::CPP.is_some();
        let element = if class.is_some() {
            create_element_by_name(if T::HAS_CHILDREN {
                MODULE_CONTAINER_ELEMENT_NAME
            } else {
                MODULE_VIEW_ELEMENT_NAME
            })
        } else if is_cpp {
            create_element_by_name(T::NAME)
        } else {
            warn_missing_view(T::NAME);
            create_element(ElementTag::View)
        };
        Self {
            element,
            has_host: class.is_some() || is_cpp,
            is_cpp,
            class,
            reference: None,
        }
    }

    pub fn point(&mut self, reference: impl PointsAt<T>) {
        self.reference = Some(reference.parts());
    }

    /// Puts the children inside. Only the builder of a `#[whisker::view(children)]` has it.
    pub fn body(&self, compose: impl FnOnce(&mut crate::ChildrenBuilder)) {
        let mut body = crate::ChildrenBuilder::new();
        compose(&mut body);
        body.finish().attach_to(self.element);
    }

    /// Gives the element its object, which is the reference's when the app passed one.
    pub fn attach(&mut self) -> T {
        let element = self.element;
        let view = self
            .reference
            .and_then(|(_, view)| view)
            .unwrap_or_else(<T as Named>::create);
        let link = view.link();
        if let Some(measured) = T::MEASURED.filter(|_| self.has_host) {
            bind_view_measure(element, ViewMeasure::of::<T>(self.class.as_ref(), measured));
        }
        let target = match self.class.take() {
            Some(class) => {
                let (id, object) = attach_view(view, class);
                set_view_member(element, OBJECT, object);
                Target::Object(id)
            }
            None if self.is_cpp => {
                if has_answers::<T>() {
                    let (id, _) = attach_view(view, ViewClass::cpp());
                    let (member, _, _) = CPP_OBJECT;
                    set_view_member(element, member, WhiskerValue::Int(id.number()));
                }
                Target::Cpp
            }
            None => Target::Missing,
        };
        if self.has_host && !T::STYLES.is_empty() {
            bind_view_styles(element, T::STYLES);
        }
        let was_attached = link.0.try_get().is_some_and(|uses| {
            let mut uses = uses.borrow_mut();
            uses.elements.push((element, target));
            std::mem::replace(&mut uses.was_attached, true)
        });
        if was_attached {
            view.reset();
        }
        if self.is_cpp {
            for event in events::<T>() {
                set_event_listener(
                    element,
                    event.name,
                    BindType::Bind,
                    Box::new(move |body| receive(view, event, &body)),
                );
            }
        }
        on_cleanup(move || {
            let is_current = link
                .current()
                .is_some_and(|(current, _)| current == element);
            if let Some(uses) = link.0.try_get() {
                uses.borrow_mut()
                    .elements
                    .retain(|(other, _)| *other != element);
            }
            if is_current {
                view.clear();
            }
        });
        on_mount(move || {
            let count = link
                .0
                .try_get()
                .map_or(0, |uses| uses.borrow().elements.len());
            assert!(
                count <= 1,
                "one `ElementRef` points at {count} `{}` elements at once; give each its own",
                T::NAME
            );
        });
        view
    }

    /// Sends a prop now and whenever its signal changes.
    pub fn prop<V: 'static>(
        &self,
        member: u32,
        value: Signal<V>,
        to_value: impl Fn(&V) -> WhiskerValue + 'static,
    ) {
        if !self.has_host {
            return;
        }
        let element = self.element;
        match value {
            Signal::Stored(value) => {
                set_view_member(element, member, value.with(to_value));
            }
            Signal::Dynamic(signal) => {
                effect(move || set_view_member(element, member, signal.with(&to_value)));
            }
        }
    }

    /// Passes the content to `#[measure]` now and whenever its signal changes.
    pub fn content<V: Field + 'static>(&self, value: Signal<V>) {
        if !self.has_host {
            return;
        }
        let (element, is_cpp) = (self.element, self.is_cpp);
        let to_value = move |value: &V| {
            if is_cpp {
                return value.to_value();
            }
            let mut bytes = Vec::new();
            value.write(&mut bytes);
            WhiskerValue::Bytes(bytes)
        };
        match value {
            Signal::Stored(value) => set_view_content(element, value.with(to_value)),
            Signal::Dynamic(signal) => {
                effect(move || set_view_content(element, signal.with(to_value)));
            }
        }
    }

    pub fn finish(self) -> Element {
        if let Some((reference, _)) = self.reference {
            bind(reference, self.element);
        }
        self.element
    }
}

/// Calls the handler with the value that the C++ side passed to `Emit`.
fn receive<T: Object>(view: T, event: &ViewEvent<T>, body: &WhiskerValue) {
    let value = match body {
        WhiskerValue::Map(body) => body.get("detail"),
        _ => None,
    };
    let value = value.unwrap_or(&WhiskerValue::Null);
    if (event.run)(view, &Arguments::of(value), None).is_none() {
        eprintln!(
            "[whisker] {} emitted `{}` with {value:?}, which its handler does not take",
            T::NAME,
            event.name
        );
    }
}

/// `0xAARRGGBB`
pub fn color(argb: i64) -> Color {
    let [alpha, red, green, blue] = (argb as u32).to_be_bytes();
    Color::Rgba(red, green, blue, f32::from(alpha) / 255.0)
}

/// An enum of `whisker::css` by the position of its case.
pub fn style_case<T: StyleCase>(position: i64) -> T {
    T::CASES[position as usize]
}

/// Has the cases in the order in which `whisker_macro_syntax` declares them for the Hosts.
pub trait StyleCase: Copy + 'static {
    const CASES: &'static [Self];
}

impl StyleCase for FontStyle {
    const CASES: &'static [Self] = &[Self::Normal, Self::Italic, Self::Oblique];
}

impl StyleCase for TextAlign {
    const CASES: &'static [Self] = &[
        Self::Left,
        Self::Right,
        Self::Center,
        Self::Start,
        Self::End,
    ];
}

impl StyleCase for Direction {
    const CASES: &'static [Self] = &[Self::Ltr, Self::Rtl];
}
