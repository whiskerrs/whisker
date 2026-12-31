//! The runtime half of `#[whisker::view]`. A frame creates the Host object of a View and
//! carries its props and operations, so this module only tracks which object an element has.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use whisker_engine::whisker_protocol::{NodeId, Operation, WhiskerValue};

use futures_channel::oneshot;

use super::{
    Answer, Argument, CALLS, Call, Callee, Case, Failure, Field, Handled, Handlers, HostFuture, Id,
    Implementation, Live, ModuleError, NativeClass, OBJECTS, Object, Objects, Reader, Receiver,
    Receiving, Returned, Route, RustMeasure, Target, detach_calls, implementation, routes,
    run_body, target,
};
use crate::reactive::{Owner, on_cleanup};
use crate::runtime_context::current_runtime_context;
use crate::view::{Element, run_view_member};

/// What a Rust implementation of a View receives when Whisker creates it.
#[non_exhaustive]
pub struct ViewContext<T> {
    /// Calls the View's `#[whisker::handlers]`.
    pub handlers: Handlers<T>,
}

type ViewFrame = Box<dyn FnOnce(f64)>;

static REQUEST_FRAME: OnceLock<fn(ViewFrame)> = OnceLock::new();

/// How the Rust Host of this platform calls back with the time of the next frame in milliseconds.
#[doc(hidden)]
pub fn set_view_frames(request: fn(ViewFrame)) {
    let _ = REQUEST_FRAME.set(request);
}

impl<T: 'static> ViewContext<T> {
    /// Calls `callback` once before Whisker's own update of the next frame, with the time in
    /// seconds, unless the View has ended by then. Does nothing in tests, which have no frames.
    pub fn request_frame(&self, callback: impl FnOnce(f64) + 'static) {
        let id = self.handlers.id;
        let Some(request) = REQUEST_FRAME.get() else {
            return;
        };
        let frame: ViewFrame = Box::new(move |time| {
            if OBJECTS.with_borrow(|objects| objects.get(id).is_some()) {
                callback(time / 1000.0);
            }
        });
        let live = OBJECTS.with_borrow(|objects| {
            let live = objects.get(id)?;
            Some((live.owner, live.context.clone()))
        });
        // The Host asks the window that the View is in.
        match live {
            Some((owner, context)) => {
                context.enter(|| owner.with(|| request(frame)));
            }
            None => request(frame),
        }
    }
}

impl<T: Handled> ViewContext<T> {
    #[doc(hidden)]
    pub fn id(&self) -> Id {
        self.handlers.id
    }
}

/// The member that gives an element its object: its [`Id`] and the number of its class.
#[doc(hidden)]
pub const OBJECT: u32 = 0;

/// An argument of a prop or an operation, as the value a frame carries.
#[doc(hidden)]
pub trait Passed {
    fn to_value(&self) -> WhiskerValue;
}

macro_rules! passed {
    ($($ty:ty => |$value:ident| $made:expr;)*) => {$(
        impl Passed for $ty {
            fn to_value(&self) -> WhiskerValue {
                let $value = self;
                $made
            }
        }
    )*};
}

passed! {
    bool => |value| WhiskerValue::Bool(*value);
    i32 => |value| WhiskerValue::Int(i64::from(*value));
    i64 => |value| WhiskerValue::Int(*value);
    f32 => |value| WhiskerValue::Float(f64::from(*value));
    f64 => |value| WhiskerValue::Float(*value);
    str => |value| WhiskerValue::String(value.to_owned());
    String => |value| WhiskerValue::String(value.clone());
    [u8] => |value| WhiskerValue::Bytes(value.to_vec());
}

#[doc(hidden)]
pub fn case_value(case: &impl Case) -> WhiskerValue {
    WhiskerValue::Int(i64::from(case.position()))
}

#[doc(hidden)]
pub fn collection_value(collection: &impl Field) -> WhiskerValue {
    WhiskerValue::Bytes(collection.pack())
}

/// The arguments of one prop or operation as a Rust implementation reads them.
#[doc(hidden)]
pub struct Arguments<'a>(&'a [WhiskerValue]);

impl<'a> Arguments<'a> {
    /// One argument stands for itself, and an operation with more has an array.
    pub fn of(value: &'a WhiskerValue) -> Self {
        Self(match value {
            WhiskerValue::Null => &[],
            WhiskerValue::Array(values) => values,
            value => std::slice::from_ref(value),
        })
    }

    pub fn bool(&self, index: usize) -> bool {
        matches!(self.0[index], WhiskerValue::Bool(true))
    }

    pub fn integer(&self, index: usize) -> i64 {
        match self.0[index] {
            WhiskerValue::Int(value) => value,
            _ => 0,
        }
    }

    pub fn number(&self, index: usize) -> f64 {
        match self.0[index] {
            WhiskerValue::Float(value) => value,
            _ => 0.0,
        }
    }

    pub fn text(&self, index: usize) -> &'a str {
        match &self.0[index] {
            WhiskerValue::String(value) => value,
            _ => "",
        }
    }

    pub fn bytes(&self, index: usize) -> &'a [u8] {
        match &self.0[index] {
            WhiskerValue::Bytes(value) => value,
            _ => &[],
        }
    }

    /// An argument from a View written in C++.
    pub fn named<T: Field>(&self, index: usize) -> Option<T> {
        T::from_value(self.0.get(index).unwrap_or(&WhiskerValue::Null))
    }

    pub fn case<T: Field>(&self, index: usize) -> T {
        T::read(&mut Reader::new(
            &(self.integer(index) as u32).to_le_bytes(),
        ))
    }

    /// The content of a `#[measure]`.
    pub fn packed<T: Field>(&self, index: usize) -> T {
        T::read(&mut Reader::new(self.bytes(index)))
    }

    /// A style that can be absent.
    pub fn optional<T: Field>(&self, index: usize) -> Option<T> {
        match &self.0[index] {
            WhiskerValue::Bytes(bytes) => Option::read(&mut Reader::new(bytes)),
            _ => None,
        }
    }

    pub fn collection<T: Field + Default>(&self, index: usize) -> T {
        match &self.0[index] {
            WhiskerValue::Bytes(bytes) => T::unpack(bytes),
            _ => T::default(),
        }
    }
}

/// Runs an `async` operation, which starts with the next frame. `arguments` receives the number
/// of the call, which has to be the last argument.
#[doc(hidden)]
pub async fn wait_view<R: Returned + 'static, E: Failure + 'static>(
    id: Id,
    element: Element,
    member: u32,
    arguments: impl FnOnce(i64) -> WhiskerValue,
) -> Result<R, E> {
    match target(id).ok_or(ModuleError::Detached)? {
        Target::Native(_) => {
            let call = Call::begin(id, Callee::View(element));
            run_view_member(element, member, arguments(call.number));
            call.answer().await
        }
        Target::Rust(_) => {
            let (sender, receiver) = oneshot::channel::<HostFuture<R, E>>();
            let starting = Starting::begin(id, Box::new(sender));
            run_view_member(element, member, arguments(starting.0));
            let body = receiver.await.map_err(|_| ModuleError::Detached)?;
            run_body(id, body).await
        }
    }
}

/// One `async` operation before its frame. Dropping it prevents the start.
struct Starting(i64);

impl Starting {
    fn begin(id: Id, sender: Box<dyn Any>) -> Self {
        Self(CALLS.with_borrow_mut(|calls| {
            let number = calls.next();
            calls.starting.insert(number, (id, sender));
            number
        }))
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        CALLS.with_borrow_mut(|calls| calls.starting.remove(&self.0));
    }
}

/// Hands the body of an `async` operation to [`wait_view`], unless it stopped waiting.
#[doc(hidden)]
pub fn start_view_call<R: 'static, E: 'static>(number: i64, body: HostFuture<R, E>) {
    let starting = CALLS.with_borrow_mut(|calls| calls.starting.remove(&number));
    if let Some((_, sender)) = starting {
        let sender = sender.downcast::<oneshot::Sender<HostFuture<R, E>>>();
        let _ = sender.expect("the type of its contract").send(body);
        if let Some(dispatcher) = crate::runtime_dispatcher() {
            dispatcher.post_tasks();
        }
    }
}

/// A Rust implementation of a View.
#[doc(hidden)]
pub trait ViewHost {
    fn run(&self, member: u32, arguments: &Arguments<'_>);
    fn props_applied(&self);
}

/// A new implementation, and what the Rust Host of this platform places in the element.
#[doc(hidden)]
pub type NewViewHost = (Rc<dyn ViewHost>, Option<Rc<dyn Any>>);

#[doc(hidden)]
pub struct RustClass {
    create: Box<dyn Fn(Id) -> NewViewHost>,
    pub(super) measure: Option<RustMeasure>,
}

/// The Host side a new View of one type gets.
#[doc(hidden)]
#[derive(Clone)]
pub struct ViewClass(pub(super) Target);

impl ViewClass {
    /// A class in C++, whose objects only receive handlers with an answer. Everything else goes
    /// through the element's name.
    pub fn cpp() -> Self {
        struct Cpp;

        impl NativeClass for Cpp {
            fn check(&self) -> u64 {
                0
            }

            fn call(&self, _: u32, _: &[Argument<'_>]) -> Result<Answer, super::Thrown> {
                Err(ModuleError::Unavailable.into())
            }
        }

        Self(Target::Native(&Cpp))
    }
}

/// `None` when this platform has no implementation.
#[doc(hidden)]
pub fn view_class<T: Object>() -> Option<ViewClass> {
    Some(ViewClass(match implementation::<T>()? {
        Implementation::Native(class) => Target::Native(class),
        Implementation::Rust(constructor) => Target::Rust(constructor),
    }))
}

/// Creates the Rust half of a View's object, which ends with the current Owner. The value is
/// what the element's member [`OBJECT`] has to be.
#[doc(hidden)]
pub fn attach_view<T: Object>(view: T, class: ViewClass) -> (Id, WhiskerValue) {
    let dispatcher =
        crate::runtime_dispatcher().expect("a View is only built inside Whisker's runtime");
    let owner = Owner::current().unwrap_or_else(|| Owner::new(None));
    let id = OBJECTS.with_borrow_mut(Objects::reserve);
    let number = match &class.0 {
        Target::Native(class) => class.view(),
        Target::Rust(_) => 0,
    };
    let receiver = T::HANDLERS
        .map(|handlers| -> Rc<dyn Receiver> { Rc::new(Receiving::new(view, &handlers)) });
    if receiver.is_some() {
        routes().insert(id, Route::Connected(dispatcher));
    }
    OBJECTS.with_borrow_mut(|objects| {
        objects.slots[id.slot()].live = Some(Live {
            target: class.0,
            owner,
            receiver,
            fields: None,
            context: current_runtime_context().expect("a View is only built inside a runtime"),
        });
    });
    owner.with(|| on_cleanup(move || detach_view(id)));
    let object = WhiskerValue::Array(vec![
        WhiskerValue::Int(id.number()),
        WhiskerValue::Int(i64::from(number)),
    ]);
    (id, object)
}

/// Notifications that have not arrived are dropped, because by then the struct can belong to
/// another element. The Host object goes with its node.
fn detach_view(id: Id) {
    OBJECTS.with_borrow_mut(|objects| objects.release(id));
    routes().remove(&id);
    detach_calls(id);
}

/// The Host objects of the Views in one scene whose implementation is written in Rust.
#[doc(hidden)]
#[derive(Default)]
pub struct RustViews(HashMap<NodeId, RustView>);

struct RustView {
    id: Id,
    host: Rc<dyn ViewHost>,
    has_new_props: bool,
}

impl RustViews {
    /// Applies the members of Views in one frame: props, then `props_applied`, then operations.
    /// `place` receives the content of each new View before its props.
    pub fn apply(
        &mut self,
        operations: &[Operation],
        snapshot: bool,
        mut place: impl FnMut(NodeId, Rc<dyn Any>),
    ) {
        if snapshot {
            self.0.clear();
        }
        self.0
            .retain(|_, view| OBJECTS.with_borrow(|objects| objects.get(view.id).is_some()));
        let mut changed = Vec::new();
        for operation in operations {
            let Operation::SetProperty {
                node,
                property,
                value,
            } = operation
            else {
                continue;
            };
            match property.as_view_member() {
                Some(OBJECT) => {
                    if let Some(content) = self.create(*node, &Arguments::of(value)) {
                        place(*node, content);
                    }
                }
                Some(member) => self.run(*node, member, value),
                None => continue,
            }
            if let Some(view) = self.0.get_mut(node)
                && !std::mem::replace(&mut view.has_new_props, true)
            {
                changed.push(*node);
            }
        }
        for node in changed {
            if let Some(view) = self.0.get_mut(&node) {
                view.has_new_props = false;
                view.host.props_applied();
            }
        }
        for operation in operations {
            if let Operation::InvokeCommand {
                node,
                command,
                arguments,
            } = operation
                && let Some(member) = command.as_view_member()
            {
                self.run(*node, member, arguments);
            }
        }
    }

    fn create(&mut self, node: NodeId, object: &Arguments<'_>) -> Option<Rc<dyn Any>> {
        let id = Id(object.integer(0));
        let class = OBJECTS.with_borrow(|objects| match &objects.get(id)?.target {
            Target::Rust(class) => Rc::clone(class).downcast::<RustClass>().ok(),
            Target::Native(_) => None,
        })?;
        let (host, content) = (class.create)(id);
        let view = RustView {
            id,
            host,
            has_new_props: false,
        };
        self.0.insert(node, view);
        content
    }

    fn run(&self, node: NodeId, member: u32, value: &WhiskerValue) {
        if let Some(view) = self.0.get(&node) {
            view.host.run(member, &Arguments::of(value));
        }
    }
}

/// What `#[whisker::methods]` returns as the constructor of an implementation of a View.
#[doc(hidden)]
pub fn view_constructor(
    create: impl Fn(Id) -> NewViewHost + 'static,
    measure: Option<RustMeasure>,
) -> Rc<dyn Any> {
    Rc::new(RustClass {
        create: Box::new(create),
        measure,
    })
}

#[doc(hidden)]
pub fn view_context<T>(id: Id) -> ViewContext<T> {
    ViewContext {
        handlers: Handlers::of(id),
    }
}

thread_local!(static MISSING: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) });

/// Says once per type that this platform has no implementation.
#[doc(hidden)]
pub fn warn_missing_view(name: &'static str) {
    let is_new = MISSING.with_borrow_mut(|names| {
        let is_new = !names.contains(&name);
        if is_new {
            names.push(name);
        }
        is_new
    });
    if is_new {
        eprintln!("[whisker] {name} has no implementation on this platform and stays an empty box");
    }
}
