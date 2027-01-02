//! Objects of the module contract: identity, lifetime and the call path to
//! their Host implementation. `docs/module-contract.md` is the specification.

use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::future::{Future, poll_fn};
use std::marker::PhantomData;
use std::ops::Deref;
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::pin::{Pin, pin};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll, Waker};

use futures_util::FutureExt;
use futures_util::future::{AbortHandle, AbortRegistration, Abortable};

use crate::RuntimeDispatcher;
use crate::lifetime::{Execution, NestedExecution};
use crate::native_surface::NativeSurface;
use crate::reactive::error::{ErrorPhase, catch};
use crate::reactive::{Owner, RwSignal, on_cleanup, untrack};
use crate::running_method::calling;
use crate::runtime_context::{self, WeakRuntimeContext, current_runtime_context};
use crate::view::{Element, run_view_member};
pub use whisker_value::WhiskerValue;

mod measure;
mod style;
mod view;
mod without_self;
pub use measure::*;
pub use style::*;
pub use view::*;
pub use without_self::*;

/// Why a call to a module's Host implementation gave no value.
#[derive(Clone, Debug, PartialEq)]
pub enum ModuleError {
    /// This platform has no implementation.
    Unavailable,
    /// The object no longer exists.
    Detached,
    /// The Host threw an unexpected exception.
    Host {
        /// The exception's description.
        message: String,
    },
}

impl fmt::Display for ModuleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "not available on this platform",
            Self::Detached => "the object no longer exists",
            Self::Host { message } => message,
        })
    }
}

impl std::error::Error for ModuleError {}

/// What a Host threw, before [`Failure`] gives it a type.
#[doc(hidden)]
#[derive(Debug, PartialEq)]
pub enum Thrown {
    Module(ModuleError),
    /// The module's own error type.
    Typed {
        /// The [`Shape::CHECK`] of the type that the Host packed.
        check: u64,
        /// For a caller that expects another type.
        message: String,
        value: Vec<u8>,
    },
}

impl Thrown {
    /// Reads the description, the check value and the packed error of a typed one.
    pub fn unpack(bytes: &[u8]) -> Self {
        let mut reader = Reader::new(bytes);
        Self::Typed {
            message: String::read(&mut reader),
            check: i64::read(&mut reader) as u64,
            value: reader.bytes.to_vec(),
        }
    }
}

impl From<ModuleError> for Thrown {
    fn from(error: ModuleError) -> Self {
        Self::Module(error)
    }
}

impl From<Thrown> for ModuleError {
    fn from(thrown: Thrown) -> Self {
        match thrown {
            Thrown::Module(error) => error,
            Thrown::Typed { message, .. } => Self::Host { message },
        }
    }
}

/// The error type of a method.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be the error of a module's method",
    label = "it needs `#[whisker::data]` and `impl From<ModuleError>`"
)]
pub trait Failure: From<ModuleError> {
    fn from_thrown(thrown: Thrown) -> Self;
}

impl Failure for ModuleError {
    fn from_thrown(thrown: Thrown) -> Self {
        thrown.into()
    }
}

impl<E: Field + From<ModuleError>> Failure for E {
    fn from_thrown(thrown: Thrown) -> Self {
        match thrown {
            Thrown::Typed { check, value, .. } if check == E::CHECK => E::unpack(&value),
            thrown => ModuleError::from(thrown).into(),
        }
    }
}

/// What a Rust implementation of a module receives when Whisker creates it.
#[non_exhaustive]
pub struct ModuleContext<T> {
    /// Calls the object's `#[whisker::handlers]`.
    pub handlers: Handlers<T>,
}

/// Calls the `#[whisker::handlers]` of one object from its Rust implementation.
///
/// It has a method for each handler, which returns at once and works from any
/// thread. The handler runs later on the UI thread, in the order of the calls.
/// Nothing happens once the object has ended.
///
/// A handler with an answer runs inside the call instead, which is only possible
/// on the UI thread and after the constructor. The answer is `None` once the
/// object has ended.
pub struct Handlers<T> {
    id: Id,
    object: PhantomData<fn() -> T>,
}

impl<T> Clone for Handlers<T> {
    fn clone(&self) -> Self {
        Self::of(self.id)
    }
}

impl<T> Handlers<T> {
    fn of(id: Id) -> Self {
        Self {
            id,
            object: PhantomData,
        }
    }
}

impl<T: Module> Handlers<T> {
    /// Ends the object, from any thread. Handlers called before this still run, later ones do not.
    ///
    /// Its running `async` methods return [`ModuleError::Detached`]. It takes effect on the UI
    /// thread. In the constructor, `new` returns an object that has already ended.
    pub fn end(&self) {
        end(self.id);
    }
}

impl<T: Handled> Handlers<T> {
    #[doc(hidden)]
    pub fn __ask<R>(&self, handler: impl FnOnce(T) -> Option<R>) -> Option<R> {
        ask(self.id, |receiver| {
            handler(*receiver.object().downcast_ref().expect("its type"))
        })
    }

    #[doc(hidden)]
    pub fn __notify(&self, handler: impl FnOnce(T) + Send + 'static) {
        notify(
            self.id,
            Notification::Rust(Box::new(|receiver| {
                handler(*receiver.object().downcast_ref().expect("its type"))
            })),
        );
    }
}

impl<T: Handled> Deref for Handlers<T> {
    type Target = T::Calls;

    fn deref(&self) -> &T::Calls {
        T::calls(self)
    }
}

/// What a handler returns when it has no answer but the Host waits until it has finished.
///
/// ```ignore
/// #[whisker::handlers]
/// impl Canvas {
///     fn destroyed(&self) -> Done {
///         self.release_surface();
///         Done
///     }
/// }
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Done;

/// Identifies one object. Never reused within a process.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(i64);

impl Id {
    pub const fn number(self) -> i64 {
        self.0
    }

    const fn new(slot: u32, generation: u32) -> Self {
        Self(((generation as i64) << 32) | slot as i64)
    }

    const fn slot(self) -> usize {
        self.0 as u32 as usize
    }

    const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// Implemented by `#[whisker::module]`.
#[doc(hidden)]
pub trait Module: Copy + 'static {
    /// Creates the fields, which belong to the current Owner.
    fn from_id(id: Id) -> Self;

    fn id(self) -> Id;

    /// Gives the fields to `owner`. Returns the Owner they had, or `None` without fields.
    fn move_fields(self, owner: Owner) -> Option<Owner>;
}

/// A field of a `#[whisker::module]`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a field of a module",
    label = "a field is an `RwSignal` whose type implements `Default`"
)]
pub trait ModuleField: Copy {
    fn create() -> Self;

    fn move_to(self, owner: Owner) -> Option<Owner>;
}

impl<T: Default + 'static> ModuleField for RwSignal<T> {
    fn create() -> Self {
        Self::new(T::default())
    }

    fn move_to(self, owner: Owner) -> Option<Owner> {
        owner.adopt(self.node())
    }
}

/// Implemented by `#[whisker::handlers]`.
#[doc(hidden)]
pub trait Handled: Copy + 'static {
    const CHECK: u64;
    /// The `dyn` trait whose methods [`Handlers`] has.
    type Calls: ?Sized;

    fn calls(handlers: &Handlers<Self>) -> &Self::Calls;
    /// Writes the answer, if the handler has one. Returns whether the handler ran to its end.
    fn receive(self, handler: u32, reader: &mut Reader<'_>, answer: &mut Vec<u8>) -> bool;

    /// What a View written in C++ can call. Empty without C++ sources.
    const EVENTS: &'static [ViewEvent<Self>] = &[];
}

/// A handler that a View written in C++ calls by name.
#[doc(hidden)]
pub struct ViewEvent<T: 'static> {
    pub name: &'static str,
    /// Whether the C++ side waits for it.
    pub is_answered: bool,
    /// `None` when the values do not have the types of the handler's arguments.
    pub run: fn(T, &view::Arguments<'_>, Option<&NativeSurface>) -> Option<WhiskerValue>,
}

/// The handlers of a module as a value, because a module may have none.
#[doc(hidden)]
pub struct HandlerTable<T: 'static> {
    check: u64,
    receive: Receive<T>,
    pub events: &'static [ViewEvent<T>],
}

type Receive<T> = fn(T, u32, &mut Reader<'_>, &mut Vec<u8>) -> bool;

/// `Probe::<T>::HANDLERS` is the table when `T` is [`Handled`], and `None` from [`NotHandled`]
/// otherwise, because the compiler prefers the inherent constant.
#[doc(hidden)]
pub struct Probe<T>(PhantomData<T>);

impl<T: Handled> Probe<T> {
    pub const HANDLERS: Option<HandlerTable<T>> = Some(HandlerTable {
        check: <T as Handled>::CHECK,
        receive: T::receive,
        events: T::EVENTS,
    });
}

#[doc(hidden)]
pub trait NotHandled<T: 'static> {
    const HANDLERS: Option<HandlerTable<T>> = None;
}

impl<T: 'static> NotHandled<T> for Probe<T> {}

/// The same function as `whisker_macro_syntax::contract::object_check`.
#[doc(hidden)]
pub const fn object_check<T: 'static>(methods: u64, handlers: &Option<HandlerTable<T>>) -> u64 {
    match handlers {
        Some(handlers) => hash_number(methods, handlers.check),
        None => methods,
    }
}

/// Implemented by `#[whisker::methods]`.
#[doc(hidden)]
pub trait Object: Copy + 'static {
    /// `<crate>:<struct>`, the name generated glue registers.
    const NAME: &'static str;
    const CHECK: u64;
    const HANDLERS: Option<HandlerTable<Self>>;

    /// The constructor of the Rust implementation this crate has for the target.
    fn linked() -> Option<Rc<dyn Any>>;
}

/// Lets `H` stand in for the Host of an object. Implemented by `#[whisker::methods]`.
#[doc(hidden)]
pub trait Hosts<H>: Object {
    /// The constructor calls `created` with each new implementation.
    fn constructor(created: Created<H>) -> Rc<dyn Any>;
}

#[doc(hidden)]
pub type Created<H> = Rc<dyn Fn(Id, &Rc<H>)>;

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum Argument<'a> {
    Object(Id),
    Bool(bool),
    Integer(i64),
    Number(f64),
    Case(u32),
    Text(&'a str),
    /// What [`Field::pack`] made of an argument that is not one plain value.
    Bytes(&'a [u8]),
    /// A `&[u8]`, which the Host reads without a copy and only during the call.
    Borrowed(&'a [u8]),
    /// The number of an `async` call, which the Host gives back to [`finish`].
    Call(i64),
    /// The window that the call belongs to.
    Window,
}

/// The position of an enum's case. Implemented by `#[whisker::data]`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be an argument of a View yet",
    label = "of the types with `#[whisker::data]`, only an enum without values is implemented so far"
)]
pub trait Case {
    fn position(&self) -> u32;
}

/// Data as an argument of an object's method. Implemented by `#[whisker::data]`.
#[doc(hidden)]
pub trait Argued {
    /// `packed` holds the bytes of data that is not one plain value.
    fn argument<'a>(&self, packed: &'a mut Vec<u8>) -> Argument<'a>;
}

#[doc(hidden)]
pub fn packed_argument<'a>(value: &impl Field, packed: &'a mut Vec<u8>) -> Argument<'a> {
    value.write(packed);
    Argument::Bytes(packed)
}

#[doc(hidden)]
pub fn pack_optional_text(text: Option<&str>) -> Vec<u8> {
    let mut bytes = Vec::new();
    text.is_some().write(&mut bytes);
    if let Some(text) = text {
        write_text(text, &mut bytes);
    }
    bytes
}

/// What a Host method returned, before [`Returned`] gives it a type.
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct Answer {
    pub integer: i64,
    pub number: f64,
    pub text: Option<String>,
    pub bytes: Vec<u8>,
}

/// The generated glue of one class, reached through the platform's boundary.
#[doc(hidden)]
pub trait NativeClass {
    fn check(&self) -> u64;
    fn call(&self, method: u32, arguments: &[Argument<'_>]) -> Result<Answer, Thrown>;

    /// The number by which a frame names the class of a View.
    fn view(&self) -> u32 {
        0
    }
}

#[doc(hidden)]
pub type ResolveNative = fn(&str) -> Option<&'static dyn NativeClass>;

static RESOLVE_NATIVE: OnceLock<ResolveNative> = OnceLock::new();

/// Marks the process as an app, where objects have their real implementations.
///
/// Without it every object is `Unavailable`, so that `cargo test` on a desktop
/// does not run the implementation meant for apps on it.
#[doc(hidden)]
pub fn set_native_resolver(resolve: ResolveNative) {
    let _ = RESOLVE_NATIVE.set(resolve);
}

/// For Hosts written in Rust, which have no generated glue to resolve.
#[doc(hidden)]
pub fn use_rust_hosts() {
    set_native_resolver(|_| None);
}

/// The body of an `async` method of a Rust implementation.
#[doc(hidden)]
pub type HostFuture<R, E> = Pin<Box<dyn Future<Output = Result<R, E>>>>;

#[doc(hidden)]
pub type SpawnHost = fn(Pin<Box<dyn Future<Output = ()>>>);

static SPAWN_HOST: OnceLock<SpawnHost> = OnceLock::new();

/// Runs `async` methods of Rust implementations on the platform's event loop.
///
/// Without it, as in tests, they run as a part of the task that waits for them.
#[doc(hidden)]
pub fn set_host_spawner(spawn: SpawnHost) {
    let _ = SPAWN_HOST.set(spawn);
}

#[derive(Clone)]
enum Target {
    Native(&'static dyn NativeClass),
    /// Holds the `Rc<dyn …Spec>` of a Rust implementation.
    Rust(Rc<dyn Any>),
}

struct Live {
    target: Target,
    owner: Owner,
    /// `None` when the module has no handlers.
    receiver: Option<Rc<dyn Receiver>>,
    /// The Owner of the fields, which outlive the object.
    fields: Option<Owner>,
    /// Where handlers with an answer run, because the Host calls them from outside.
    context: WeakRuntimeContext,
}

/// An object that has ended while notifications sent before that wait.
struct Ending {
    receiver: Rc<dyn Receiver>,
    fields: Option<Owner>,
    /// What the constructor sent and [`connect`] has not applied.
    waiting: Vec<Notification>,
}

struct Slot {
    generation: u32,
    live: Option<Live>,
}

#[derive(Default)]
struct Objects {
    slots: Vec<Slot>,
    free: Vec<u32>,
}

impl Objects {
    fn reserve(&mut self) -> Id {
        let slot = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot {
                generation: 0,
                live: None,
            });
            u32::try_from(self.slots.len() - 1).expect("too many module objects")
        });
        let generation = next_generation();
        self.slots[slot as usize].generation = generation;
        Id::new(slot, generation)
    }

    fn get(&self, id: Id) -> Option<&Live> {
        let slot = self.slots.get(id.slot())?;
        slot.live
            .as_ref()
            .filter(|_| slot.generation == id.generation())
    }

    fn get_mut(&mut self, id: Id) -> Option<&mut Live> {
        let slot = self.slots.get_mut(id.slot())?;
        slot.live
            .as_mut()
            .filter(|_| slot.generation == id.generation())
    }

    /// Frees a reserved or live id. `None` if it was not live.
    fn release(&mut self, id: Id) -> Option<Live> {
        let slot = self
            .slots
            .get_mut(id.slot())
            .filter(|slot| slot.generation == id.generation())?;
        slot.generation = 0;
        self.free.push(id.slot() as u32);
        slot.live.take()
    }
}

/// Counts across threads, because [`ROUTES`] holds the ids of every thread, and stays above 0,
/// which marks a free slot.
fn next_generation() -> u32 {
    static CREATED: AtomicU32 = AtomicU32::new(0);
    CREATED.fetch_add(1, Ordering::Relaxed) % i32::MAX as u32 + 1
}

thread_local! {
    static OBJECTS: RefCell<Objects> = RefCell::default();
    static ENDING: RefCell<HashMap<Id, Ending>> = RefCell::default();
    static NATIVE_CLASSES: RefCell<HashMap<TypeId, &'static dyn NativeClass>> = RefCell::default();
}

/// Constructors of Rust implementations, per runtime.
#[derive(Default)]
struct Implementations(HashMap<TypeId, Rc<dyn Any>>);

enum Implementation {
    Native(&'static dyn NativeClass),
    Rust(Rc<dyn Any>),
}

fn implementation<T: Object>() -> Option<Implementation> {
    let rust = crate::runtime_local::state::<Implementations>()
        .borrow()
        .0
        .get(&TypeId::of::<T>())
        .cloned();
    if rust.is_some() {
        return rust.map(Implementation::Rust);
    }
    let resolve = RESOLVE_NATIVE.get()?;
    match T::linked() {
        Some(constructor) => Some(Implementation::Rust(constructor)),
        None => native_class::<T>(*resolve).map(Implementation::Native),
    }
}

fn native_class<T: Object>(resolve: ResolveNative) -> Option<&'static dyn NativeClass> {
    let key = TypeId::of::<T>();
    if let Some(class) = NATIVE_CLASSES.with_borrow(|classes| classes.get(&key).copied()) {
        return Some(class);
    }
    let class = resolve(T::NAME)?;
    assert!(
        class.check() == T::CHECK,
        "the generated Host code of {} does not match its Rust contract; rebuild with `whisker build` or `whisker run`",
        T::NAME
    );
    NATIVE_CLASSES.with_borrow_mut(|classes| classes.insert(key, class));
    Some(class)
}

/// What creates the Host's half of an object.
#[doc(hidden)]
pub enum Creator<'a, T: Object> {
    Native(Id, &'a dyn NativeClass),
    Rust(&'a dyn Any, ModuleContext<T>),
}

/// Creates an object that ends with the current Owner. `run` returns the object of a Rust
/// implementation.
#[doc(hidden)]
pub fn create<T: Object + Module, E: Failure>(
    run: impl FnOnce(Creator<'_, T>) -> Result<Option<Rc<dyn Any>>, E>,
) -> Result<T, E> {
    assert!(
        crate::runtime_dispatcher().is_some(),
        "{} can only be created on the UI thread, inside Whisker's runtime",
        T::NAME
    );
    struct Pending {
        id: Id,
        owner: Owner,
        committed: bool,
    }
    impl Drop for Pending {
        fn drop(&mut self) {
            if !self.committed {
                routes().remove(&self.id);
                OBJECTS.with_borrow_mut(|objects| objects.release(self.id));
                self.owner.dispose();
            }
        }
    }

    let implementation = implementation::<T>().ok_or(ModuleError::Unavailable)?;
    let mut pending = Pending {
        owner: Owner::new(None),
        id: OBJECTS.with_borrow_mut(Objects::reserve),
        committed: false,
    };
    let id = pending.id;
    routes().insert(
        id,
        Route::Connecting {
            waiting: Vec::new(),
            ended: false,
        },
    );
    let target = calling(
        || format!("{}::new", T::NAME),
        || -> Result<Target, E> {
            Ok(match implementation {
                Implementation::Native(class) => {
                    run(Creator::Native(id, class))?;
                    Target::Native(class)
                }
                Implementation::Rust(constructor) => {
                    let context = ModuleContext {
                        handlers: Handlers::of(id),
                    };
                    let created = run(Creator::Rust(&*constructor, context))?;
                    Target::Rust(created.expect("a Rust implementation is an object"))
                }
            })
        },
    )?;
    let owner = pending.owner;
    let object = T::from_id(id);
    let receiver = T::HANDLERS
        .map(|handlers| -> Rc<dyn Receiver> { Rc::new(Receiving::new(object, &handlers)) });
    OBJECTS.with_borrow_mut(|objects| {
        objects.slots[id.slot()].live = Some(Live {
            target,
            owner,
            receiver,
            fields: Owner::current(),
            context: current_runtime_context().expect("`runtime_dispatcher` was there"),
        });
    });
    pending.committed = true;
    owner.with(|| on_cleanup(move || close(id)));
    connect(id);
    Ok(object)
}

/// The Rust object that the handlers of one Host object reach.
trait Receiver {
    fn receive(&self, handler: u32, reader: &mut Reader<'_>, answer: &mut Vec<u8>) -> bool;
    fn receive_named(
        &self,
        handler: &str,
        arguments: &Arguments<'_>,
        surface: Option<&NativeSurface>,
    ) -> Option<WhiskerValue>;
    fn object(&self) -> &dyn Any;
}

struct Receiving<T: 'static> {
    object: T,
    receive: Receive<T>,
    events: &'static [ViewEvent<T>],
}

impl<T: Copy + 'static> Receiving<T> {
    fn new(object: T, handlers: &HandlerTable<T>) -> Self {
        Self {
            object,
            receive: handlers.receive,
            events: handlers.events,
        }
    }
}

impl<T: Copy + 'static> Receiver for Receiving<T> {
    fn receive(&self, handler: u32, reader: &mut Reader<'_>, answer: &mut Vec<u8>) -> bool {
        (self.receive)(self.object, handler, reader, answer)
    }

    fn receive_named(
        &self,
        handler: &str,
        arguments: &Arguments<'_>,
        surface: Option<&NativeSurface>,
    ) -> Option<WhiskerValue> {
        let event = self
            .events
            .iter()
            .find(|event| event.is_answered && event.name == handler);
        let answer = event.and_then(|event| (event.run)(self.object, arguments, surface));
        if answer.is_none() {
            eprintln!(
                "[whisker] no handler with an answer named `{handler}` takes these arguments"
            );
        }
        answer
    }

    fn object(&self) -> &dyn Any {
        &self.object
    }
}

type RustCall = Box<dyn FnOnce(&dyn Receiver) + Send>;

enum Notification {
    Packed {
        handler: u32,
        arguments: Vec<u8>,
    },
    Rust(RustCall),
    /// The Host ends the object. Always the last one.
    End,
}

impl Notification {
    fn apply(self, receiver: &dyn Receiver) {
        match self {
            Self::Packed { handler, arguments } => {
                receiver.receive(handler, &mut Reader::new(&arguments), &mut Vec::new());
            }
            Self::Rust(call) => call(receiver),
            Self::End => {}
        }
    }
}

/// Where notifications of an object go. An object that has ended has none.
enum Route {
    /// `new` has not returned yet and applies them itself.
    Connecting {
        waiting: Vec<Notification>,
        /// The Host has ended the object, so nothing more is added.
        ended: bool,
    },
    Connected(RuntimeDispatcher),
    /// The Host has ended the object, and the runtime does not know it yet.
    Ending(RuntimeDispatcher),
}

static ROUTES: Mutex<BTreeMap<Id, Route>> = Mutex::new(BTreeMap::new());

fn routes() -> MutexGuard<'static, BTreeMap<Id, Route>> {
    ROUTES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn notify(id: Id, notification: Notification) {
    let ends = matches!(notification, Notification::End);
    let mut routes = routes();
    let Some(route) = routes.get_mut(&id) else {
        return;
    };
    let dispatcher = match route {
        Route::Connecting { waiting, ended } => {
            if !*ended {
                waiting.push(notification);
                *ended = ends;
            }
            return;
        }
        Route::Connected(dispatcher) => dispatcher.clone(),
        Route::Ending(_) => return,
    };
    if ends {
        *route = Route::Ending(dispatcher.clone());
    }
    drop(routes);
    dispatcher.post(move || deliver(id, notification));
}

fn end(id: Id) {
    notify(id, Notification::End);
}

/// The number that Hosts use for ending an object instead of a handler's.
const END: u32 = u32::MAX;

/// Queues a call of a handler, from any thread. `arguments` is what generated glue packed.
#[doc(hidden)]
pub fn notify_packed(id: i64, handler: u32, arguments: Vec<u8>) {
    let notification = match handler {
        END => Notification::End,
        _ => Notification::Packed { handler, arguments },
    };
    notify(Id(id), notification);
}

/// Applies what the constructor sent, then sends the rest through the runtime's queue.
fn connect(id: Id) {
    let dispatcher = crate::runtime_dispatcher().expect("`create` checked it");
    loop {
        let waiting = match routes().get_mut(&id) {
            Some(Route::Connecting { waiting, .. }) if !waiting.is_empty() => {
                std::mem::take(waiting)
            }
            Some(route) => {
                *route = Route::Connected(dispatcher);
                return;
            }
            // It ended meanwhile.
            None => {
                let ending = ENDING.with_borrow_mut(|ending| {
                    ending
                        .get_mut(&id)
                        .map(|ending| std::mem::take(&mut ending.waiting))
                });
                for notification in ending.into_iter().flatten() {
                    deliver(id, notification);
                }
                forget(id);
                return;
            }
        };
        for notification in waiting {
            deliver(id, notification);
        }
    }
}

fn deliver(id: Id, notification: Notification) {
    if matches!(notification, Notification::End) {
        if target(id).is_some() {
            detach_calls(id);
            close(id);
        }
        return;
    }
    let live = OBJECTS.with_borrow(|objects| {
        let live = objects.get(id)?;
        Some((live.receiver.clone()?, Some(live.owner)))
    });
    let ending = || {
        ENDING.with_borrow(|ending| {
            let ending = ending.get(&id)?;
            Some((ending.receiver.clone(), ending.fields))
        })
    };
    let Some((receiver, owner)) = live.or_else(ending) else {
        return;
    };
    if owner.is_some_and(|owner| !owner.is_alive()) {
        return;
    }
    let _execution = Execution::enter();
    catch(owner, ErrorPhase::Callback, || {
        let run = || untrack(|| notification.apply(&*receiver));
        match owner {
            Some(owner) => owner.with(run),
            None => run(),
        }
    });
}

thread_local! {
    /// The answer of the last call of [`ask_packed`], which keeps the memory for the next one.
    static ANSWER: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

/// Runs a handler with an answer and gives `read` the packed answer. `None` once the object has
/// ended.
#[doc(hidden)]
pub fn ask_packed<R>(
    id: i64,
    handler: u32,
    arguments: &[u8],
    surface: Option<&NativeSurface>,
    read: impl FnOnce(&[u8]) -> R,
) -> Option<R> {
    // The handler can call the Host, which can ask again.
    let mut answer = ANSWER.take();
    answer.clear();
    let mut reader = Reader {
        bytes: arguments,
        surface,
    };
    let answered = ask(Id(id), |receiver| {
        receiver
            .receive(handler, &mut reader, &mut answer)
            .then_some(())
    });
    let read = answered.map(|()| read(&answer));
    ANSWER.set(answer);
    read
}

/// Runs a handler with an answer for a View written in C++, which knows its name. `None` once the
/// object has ended.
#[doc(hidden)]
pub fn ask_named(
    id: i64,
    handler: &str,
    arguments: &WhiskerValue,
    surface: Option<&NativeSurface>,
) -> Option<WhiskerValue> {
    ask(Id(id), |receiver| {
        receiver.receive_named(handler, &Arguments::of(arguments), surface)
    })
}

/// Runs a handler with an answer, also while Rust waits for the Host.
fn ask<R>(id: Id, handler: impl FnOnce(&dyn Receiver) -> Option<R>) -> Option<R> {
    if matches!(
        routes().get(&id)?,
        Route::Ending(_) | Route::Connecting { ended: true, .. }
    ) {
        return None;
    }
    let live = OBJECTS.with_borrow(|objects| {
        let live = objects.get(id)?;
        Some((live.receiver.clone()?, live.owner, live.context.clone()))
    });
    let (receiver, owner, context) = live.expect(
        "a handler with an answer is only called on the UI thread and after the constructor",
    );
    let run = || {
        if !owner.is_alive() {
            return None;
        }
        let _execution = NestedExecution::enter();
        catch(Some(owner), ErrorPhase::Callback, || {
            owner.with(|| untrack(|| handler(&*receiver)))
        })?
    };
    context.enter(run)?
}

fn forget(id: Id) {
    let ending = ENDING.try_with(|ending| ending.borrow_mut().remove(&id));
    drop(ending);
}

/// Keeps the receiver of an ended object until what was sent before its end has arrived.
fn finish_notifications(id: Id, route: Route, receiver: Rc<dyn Receiver>, fields: Option<Owner>) {
    if fields.is_some_and(|fields| !fields.is_alive()) {
        return;
    }
    let (waiting, dispatcher) = match route {
        Route::Connecting { waiting, .. } => (waiting, None),
        Route::Connected(dispatcher) | Route::Ending(dispatcher) if dispatcher.pending() > 0 => {
            (Vec::new(), Some(dispatcher))
        }
        _ => return,
    };
    let ending = Ending {
        receiver,
        fields,
        waiting,
    };
    ENDING.with_borrow_mut(|all| all.insert(id, ending));
    if let Some(dispatcher) = dispatcher {
        // Dropped without running when the runtime ends first.
        struct Forget(Id);
        impl Drop for Forget {
            fn drop(&mut self) {
                forget(self.0);
            }
        }
        let last = Forget(id);
        dispatcher.post(move || drop(last));
    }
}

/// Ends an object. Does nothing when it has already ended.
#[doc(hidden)]
pub fn close(id: Id) {
    let Some(live) = OBJECTS.with_borrow_mut(|objects| objects.release(id)) else {
        return;
    };
    let route = routes().remove(&id);
    if let (Some(route), Some(receiver)) = (route, live.receiver) {
        finish_notifications(id, route, receiver, live.fields);
    }
    live.owner.dispose();
    match live.target {
        Target::Native(class) => {
            let _ = class.call(CLOSE, &[Argument::Object(id)]);
        }
        Target::Rust(implementation) => drop(implementation),
    }
}

const CLOSE: u32 = 1;
const CANCEL: u32 = 2;

fn target(id: Id) -> Option<Target> {
    OBJECTS.with_borrow(|objects| objects.get(id).map(|live| live.target.clone()))
}

/// Calls a method that returns `Result`. `S` is the `Rc<dyn …Spec>` of a Rust implementation.
#[doc(hidden)]
pub fn call<S: 'static, R: Returned, E: Failure>(
    name: &'static str,
    id: Id,
    method: u32,
    arguments: &[Argument<'_>],
    rust: impl FnOnce(&S) -> Result<R, E>,
) -> Result<R, E> {
    let target = target(id).ok_or(ModuleError::Detached)?;
    calling(
        || name.to_owned(),
        || match target {
            Target::Native(class) => match class.call(method, arguments) {
                Ok(answer) => Ok(R::from_answer(answer)),
                Err(thrown) => Err(E::from_thrown(thrown)),
            },
            Target::Rust(implementation) => rust(specific(&implementation)),
        },
    )
}

/// Calls a method without a return value, which does nothing after the object ended.
#[doc(hidden)]
pub fn run<S: 'static>(
    name: &'static str,
    id: Id,
    method: u32,
    arguments: &[Argument<'_>],
    rust: impl FnOnce(&S),
) {
    let Some(target) = target(id) else {
        return;
    };
    let call = || match target {
        Target::Native(class) => {
            if let Err(thrown) = class.call(method, arguments) {
                let error = ModuleError::from(thrown);
                panic!("a method without `Result` failed: {error}");
            }
        }
        Target::Rust(implementation) => rust(specific(&implementation)),
    };
    calling(|| name.to_owned(), call)
}

/// Calls an `async` method. Nothing starts before the first poll. The last of `arguments` is a
/// placeholder for the number of the call.
#[doc(hidden)]
pub async fn wait<S: 'static, R: Returned + 'static, E: Failure + 'static>(
    id: Id,
    method: u32,
    arguments: &mut [Argument<'_>],
    rust: impl FnOnce(&S) -> HostFuture<R, E>,
) -> Result<R, E> {
    let body = match target(id).ok_or(ModuleError::Detached)? {
        Target::Native(class) => {
            let call = Call::begin(id, Callee::Object(class));
            if let Some(last) = arguments.last_mut() {
                *last = Argument::Call(call.number);
            }
            class.call(method, arguments).map_err(E::from_thrown)?;
            return call.answer().await;
        }
        Target::Rust(implementation) => rust(specific(&implementation)),
    };
    run_body(id, body).await
}

/// Runs the body of an `async` method of a Rust implementation.
async fn run_body<R: 'static, E: Failure + 'static>(
    id: Id,
    body: HostFuture<R, E>,
) -> Result<R, E> {
    let dispatcher = crate::runtime_dispatcher().expect("the object was created in a runtime");
    let (_cancel, registration) = BodyCall::begin(id);
    let Some(spawn) = SPAWN_HOST.get() else {
        let result = Abortable::new(body, registration)
            .await
            .unwrap_or_else(|_| Err(ModuleError::Detached.into()));
        // What the body sent arrives before its result, as it does on a platform.
        let (sender, receiver) = futures_channel::oneshot::channel();
        dispatcher.post(move || {
            let _ = sender.send(());
        });
        dispatcher.post_tasks();
        let _ = receiver.await;
        return result;
    };
    let (sender, receiver) = futures_channel::oneshot::channel();
    spawn(Box::pin(async move {
        let mut body = pin!(Abortable::new(
            AssertUnwindSafe(body).catch_unwind(),
            registration
        ));
        let result = poll_fn(|context| {
            // A synchronous method can run the event loop before it returns.
            if runtime_context::is_active() {
                let waker = context.waker().clone();
                runtime_context::after_leaving(move || waker.wake());
                return Poll::Pending;
            }
            body.as_mut().poll(context)
        });
        match result.await {
            Ok(result) => drop(sender.send(result)),
            Err(_) => drop(sender),
        }
        dispatcher.post_tasks();
    }));
    match receiver.await {
        Ok(Ok(result)) => result,
        // The caller's error boundary handles a panic, as it does for a synchronous method.
        Ok(Err(panic)) => resume_unwind(panic),
        Err(_) => Err(ModuleError::Detached.into()),
    }
}

enum Progress {
    /// The task that waits, once it was polled.
    Waiting {
        id: Id,
        task: Option<(Waker, RuntimeDispatcher)>,
    },
    Finished(Result<Answer, Thrown>),
}

#[derive(Default)]
struct Calls {
    last: i64,
    running: HashMap<i64, Progress>,
    /// Those into Rust implementations.
    bodies: HashMap<i64, (Id, AbortHandle)>,
    /// Those that wait for the frame with which a Rust implementation of a View starts them.
    /// Holds an `oneshot::Sender<HostFuture<_>>`.
    starting: HashMap<i64, (Id, Box<dyn Any>)>,
}

impl Calls {
    fn next(&mut self) -> i64 {
        self.last += 1;
        self.last
    }
}

thread_local!(static CALLS: RefCell<Calls> = RefCell::default());

/// One `async` call into generated glue. Dropping it cancels the Host's work.
struct Call {
    number: i64,
    id: Id,
    callee: Callee,
}

enum Callee {
    Object(&'static dyn NativeClass),
    /// A View receives its operations with a frame.
    View(Element),
}

impl Call {
    fn begin(id: Id, callee: Callee) -> Self {
        let number = CALLS.with_borrow_mut(|calls| {
            let number = calls.next();
            calls
                .running
                .insert(number, Progress::Waiting { id, task: None });
            number
        });
        Self { number, id, callee }
    }

    async fn answer<R: Returned, E: Failure>(self) -> Result<R, E> {
        match self.await {
            Ok(answer) => Ok(R::from_answer(answer)),
            Err(thrown) => Err(E::from_thrown(thrown)),
        }
    }
}

impl Future for Call {
    type Output = Result<Answer, Thrown>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        CALLS.with_borrow_mut(|calls| {
            if let Some(Progress::Waiting { task, .. }) = calls.running.get_mut(&self.number) {
                *task = crate::runtime_dispatcher()
                    .map(|dispatcher| (context.waker().clone(), dispatcher));
                return Poll::Pending;
            }
            match calls.running.remove(&self.number) {
                Some(Progress::Finished(result)) => Poll::Ready(result),
                _ => panic!("a module call was polled after it finished"),
            }
        })
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        let progress = CALLS.with_borrow_mut(|calls| calls.running.remove(&self.number));
        if let Some(Progress::Waiting { .. }) = progress {
            match self.callee {
                Callee::Object(class) => {
                    let arguments = [Argument::Object(self.id), Argument::Call(self.number)];
                    let _ = class.call(CANCEL, &arguments);
                }
                Callee::View(element) if target(self.id).is_some() => {
                    run_view_member(element, CANCEL, WhiskerValue::Int(self.number));
                }
                Callee::View(_) => {}
            }
        }
    }
}

/// One `async` call into a Rust implementation. Dropping it cancels the body.
struct BodyCall(i64);

impl BodyCall {
    fn begin(id: Id) -> (Self, AbortRegistration) {
        let (abort, registration) = AbortHandle::new_pair();
        let number = CALLS.with_borrow_mut(|calls| {
            let number = calls.next();
            calls.bodies.insert(number, (id, abort));
            number
        });
        (Self(number), registration)
    }
}

impl Drop for BodyCall {
    fn drop(&mut self) {
        let body = CALLS.with_borrow_mut(|calls| calls.bodies.remove(&self.0));
        if let Some((_, abort)) = body {
            abort.abort();
        }
    }
}

/// Cancels the running `async` calls of an object that the Host ended.
fn detach_calls(id: Id) {
    let (numbers, bodies, has_stopped) = CALLS.with_borrow_mut(|calls| {
        let count = calls.starting.len();
        calls.starting.retain(|_, (of, _)| *of != id);
        let has_stopped = calls.starting.len() < count;
        let numbers = calls.running.iter().filter_map(|(number, progress)| {
            matches!(progress, Progress::Waiting { id: of, .. } if *of == id).then_some(*number)
        });
        let bodies = calls.bodies.values().filter(|(of, _)| *of == id);
        (
            numbers.collect::<Vec<_>>(),
            bodies.map(|(_, abort)| abort.clone()).collect::<Vec<_>>(),
            has_stopped,
        )
    });
    if (has_stopped || !bodies.is_empty())
        && let Some(dispatcher) = crate::runtime_dispatcher()
    {
        dispatcher.post_tasks();
    }
    for abort in bodies {
        abort.abort();
    }
    for number in numbers {
        finish(number, Err(ModuleError::Detached.into()));
        if let Some(Target::Native(class)) = target(id) {
            let _ = class.call(CANCEL, &[Argument::Object(id), Argument::Call(number)]);
        }
    }
}

/// Gives an `async` call its result, on the UI thread. Does nothing after the call was cancelled.
#[doc(hidden)]
pub fn finish(call: i64, result: Result<Answer, Thrown>) {
    let task = CALLS.with_borrow_mut(|calls| match calls.running.get_mut(&call) {
        Some(progress @ Progress::Waiting { .. }) => {
            match std::mem::replace(progress, Progress::Finished(result)) {
                Progress::Waiting { task, .. } => task,
                Progress::Finished(_) => None,
            }
        }
        _ => None,
    });
    if let Some((waker, dispatcher)) = task {
        waker.wake();
        dispatcher.post_tasks();
    }
}

fn specific<S: 'static>(implementation: &Rc<dyn Any>) -> &S {
    implementation
        .downcast_ref::<S>()
        .expect("a Rust implementation has the type its constructor made")
}

/// An object kept beyond the component that created it.
///
/// `player.shared()` makes one. The object and its signals stay until the creator and every clone
/// of the `Shared` are gone. The object relates to it as [`RwSignal`] does to
/// [`ArcRwSignal`](crate::reactive::ArcRwSignal).
///
/// ```ignore
/// photos.update(|list| list.push(photo.shared()));
/// // Later, in another component:
/// let photo = photos.get()[0].get();
/// ```
///
/// Ending the object, with `close()` or from the Host, takes effect in spite of a `Shared`.
pub struct Shared<T> {
    object: T,
    share: Rc<Share>,
}

impl<T: Copy> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self {
            object: self.object,
            share: self.share.clone(),
        }
    }
}

impl<T: Copy> Shared<T> {
    /// The object, which stays at least as long as the component that calls this.
    pub fn get(&self) -> T {
        if self.share.is_entered()
            && let Some(owner) = Owner::current()
        {
            hold(self.share.id, owner);
        }
        self.object
    }
}

/// What the clones of one [`Shared`] have in common.
struct Share {
    id: Id,
    dispatcher: RuntimeDispatcher,
    runtime: Rc<()>,
}

impl Share {
    /// Whether the runtime of the object is entered and free to change.
    fn is_entered(&self) -> bool {
        crate::reactive::try_with_runtime(|rt| Rc::ptr_eq(&rt.identity, &self.runtime))
            .unwrap_or(false)
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let id = self.id;
        if self.is_entered() {
            give_up(id, None);
        } else {
            self.dispatcher.post(move || give_up(id, None));
        }
    }
}

struct Kept {
    /// Has the signals of the object, which can have ended.
    fields: Owner,
    /// The creator and the components that called [`Shared::get`].
    holders: Vec<Owner>,
    share: Weak<Share>,
}

#[derive(Default)]
struct AllKept(HashMap<Id, Kept>);

/// Keeps an object until its [`Shared`] is gone.
#[doc(hidden)]
pub fn share<T: Module>(object: T) -> Shared<T> {
    let id = object.id();
    let dispatcher = crate::runtime_dispatcher()
        .expect("`shared` can only be called on the UI thread, inside Whisker's runtime");
    let all = crate::runtime_local::state::<AllKept>();
    let existing = all
        .borrow()
        .0
        .get(&id)
        .and_then(|kept| kept.share.upgrade());
    if let Some(share) = existing {
        return Shared { object, share };
    }
    let share = Rc::new(Share {
        id,
        dispatcher,
        runtime: crate::reactive::with_runtime(|rt| rt.identity.clone()),
    });
    if let Some(kept) = all.borrow_mut().0.get_mut(&id) {
        kept.share = Rc::downgrade(&share);
        return Shared { object, share };
    }
    let live = OBJECTS.with_borrow(|objects| {
        let live = objects.get(id)?;
        Some((live.owner, live.fields))
    });
    let creator = live.and_then(|(_, creator)| creator);
    // `None` during shutdown, when nothing can be kept.
    let Some(fields) = Owner::kept(creator) else {
        return Shared { object, share };
    };
    let creator = object.move_fields(fields).or(creator);
    if let Some((owner, _)) = live {
        owner.keep();
    }
    OBJECTS.with_borrow_mut(|objects| {
        if let Some(live) = objects.get_mut(id) {
            live.fields = Some(fields);
        }
    });
    ENDING.with_borrow_mut(|ending| {
        if let Some(ending) = ending.get_mut(&id) {
            ending.fields = Some(fields);
        }
    });
    let kept = Kept {
        fields,
        holders: Vec::new(),
        share: Rc::downgrade(&share),
    };
    all.borrow_mut().0.insert(id, kept);
    if let Some(creator) = creator {
        hold(id, creator);
    }
    Shared { object, share }
}

/// Keeps a shared object at least until `holder` is gone.
fn hold(id: Id, holder: Owner) {
    // In its own handler, an object would keep itself.
    if OBJECTS.with_borrow(|objects| objects.get(id).is_some_and(|live| live.owner == holder)) {
        return;
    }
    let all = crate::runtime_local::state::<AllKept>();
    let mut all = all.borrow_mut();
    let Some(kept) = all.0.get_mut(&id) else {
        return;
    };
    // Last, because other cleanups can still use the object.
    if !kept.holders.contains(&holder) && holder.on_last_cleanup(move || give_up(id, Some(holder)))
    {
        kept.holders.push(holder);
    }
}

/// Ends a shared object when neither a holder nor a [`Shared`] is left.
fn give_up(id: Id, holder: Option<Owner>) {
    let all = crate::runtime_local::state::<AllKept>();
    let unused = {
        let mut all = all.borrow_mut();
        let Some(kept) = all.0.get_mut(&id) else {
            return;
        };
        kept.holders.retain(|other| Some(*other) != holder);
        if !kept.holders.is_empty() || kept.share.strong_count() > 0 {
            return;
        }
        all.0.remove(&id)
    };
    close(id);
    if let Some(kept) = unused {
        kept.fields.dispose();
    }
}

type Made<H> = Rc<RefCell<Vec<(Id, Weak<H>)>>>;

/// Implementations made by [`set_host`].
pub struct Fakes<H> {
    created: Made<H>,
}

impl<H> Fakes<H> {
    /// The implementations whose object has not ended, in creation order.
    pub fn alive(&self) -> Vec<Rc<H>> {
        self.created
            .borrow_mut()
            .retain(|(id, _)| OBJECTS.with_borrow(|objects| objects.get(*id).is_some()));
        self.created
            .borrow()
            .iter()
            .filter_map(|(_, implementation)| implementation.upgrade())
            .collect()
    }
}

/// Makes the entered runtime create `H` for each new `T`.
///
/// It affects only this runtime, so one test does not change another.
pub fn set_host<T: Hosts<H>, H: 'static>() -> Fakes<H> {
    assert!(
        crate::runtime_dispatcher().is_some(),
        "set_host requires an entered Runtime, such as the body of `#[whisker::test]`"
    );
    let created = Made::<H>::default();
    let record = created.clone();
    let constructor = T::constructor(Rc::new(move |id, implementation| {
        record
            .borrow_mut()
            .push((id, Rc::downgrade(implementation)));
    }));
    crate::runtime_local::state::<Implementations>()
        .borrow_mut()
        .0
        .insert(TypeId::of::<T>(), constructor);
    Fakes { created }
}

impl<T> ModuleContext<T> {
    #[doc(hidden)]
    pub fn id(&self) -> Id {
        self.handlers.id
    }
}

/// Reads the values generated glue packs into one buffer.
#[doc(hidden)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    /// Comes beside the bytes, because only the platform's boundary can convert it.
    surface: Option<&'a NativeSurface>,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            surface: None,
        }
    }

    fn take(&mut self, length: usize) -> &'a [u8] {
        let (taken, rest) = self.bytes.split_at(length);
        self.bytes = rest;
        taken
    }

    pub fn surface(&mut self) -> NativeSurface {
        self.surface
            .expect("generated glue passes a surface to this handler")
            .clone()
    }

    fn flag(&mut self) -> bool {
        self.take(1)[0] != 0
    }

    fn array<const N: usize>(&mut self) -> [u8; N] {
        self.take(N).try_into().expect("this many bytes")
    }

    fn length(&mut self) -> u32 {
        u32::from_le_bytes(self.array())
    }

    /// The position of an enum's case.
    pub fn position(&mut self) -> u32 {
        self.length()
    }
}

/// The check value of a type, computed from the type the compiler resolved.
#[doc(hidden)]
pub trait Shape {
    const CHECK: u64;
}

/// A value inside a packed buffer.
#[doc(hidden)]
pub trait Field: Shape + Sized {
    fn read(reader: &mut Reader<'_>) -> Self;
    fn write(&self, bytes: &mut Vec<u8>);

    /// The value for a View written in C++, which reads fields and cases by name.
    fn to_value(&self) -> WhiskerValue;
    /// `None` when `value` has another type.
    fn from_value(value: &WhiskerValue) -> Option<Self>;

    fn pack(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.write(&mut bytes);
        bytes
    }

    fn unpack(bytes: &[u8]) -> Self {
        Self::read(&mut Reader::new(bytes))
    }

    /// Text has its own place in an answer, everything else is packed.
    fn from_optional(answer: Answer) -> Option<Self> {
        Option::unpack(&answer.bytes)
    }
}

#[doc(hidden)]
pub fn fields_value<const N: usize>(fields: [(&str, WhiskerValue); N]) -> WhiskerValue {
    WhiskerValue::map(fields)
}

/// A field that is missing counts as `None`.
#[doc(hidden)]
pub fn field_from_value<T: Field>(value: &WhiskerValue, name: &str) -> Option<T> {
    let WhiskerValue::Map(fields) = value else {
        return None;
    };
    T::from_value(fields.get(name).unwrap_or(&WhiskerValue::Null))
}

#[doc(hidden)]
pub fn case_name_value(name: &str) -> WhiskerValue {
    WhiskerValue::String(name.to_owned())
}

#[doc(hidden)]
pub fn case_name(value: &WhiskerValue) -> Option<&str> {
    match value {
        WhiskerValue::String(name) => Some(name),
        _ => None,
    }
}

/// The name of an enum's case that has values.
#[doc(hidden)]
pub fn case_type(value: &WhiskerValue) -> Option<&str> {
    match value {
        WhiskerValue::Map(fields) => case_name(fields.get("type")?),
        _ => None,
    }
}

/// A method's return value.
#[doc(hidden)]
pub trait Returned: Shape + Sized {
    fn from_answer(answer: Answer) -> Self;
}

impl Shape for () {
    const CHECK: u64 = hash_text(HASH_START, "()");
}

impl Shape for bool {
    const CHECK: u64 = hash_text(HASH_START, "bool");
}

impl Shape for i32 {
    const CHECK: u64 = hash_text(HASH_START, "i32");
}

impl Shape for i64 {
    const CHECK: u64 = hash_text(HASH_START, "i64");
}

impl Shape for f32 {
    const CHECK: u64 = hash_text(HASH_START, "f32");
}

impl Shape for f64 {
    const CHECK: u64 = hash_text(HASH_START, "f64");
}

impl Shape for NativeSurface {
    const CHECK: u64 = hash_text(HASH_START, "NativeSurface");
}

impl Shape for str {
    const CHECK: u64 = hash_text(HASH_START, "str");
}

impl Shape for &str {
    const CHECK: u64 = str::CHECK;
}

impl Shape for [u8] {
    const CHECK: u64 = hash_text(HASH_START, "bytes");
}

impl Shape for Vec<u8> {
    const CHECK: u64 = hash_text(HASH_START, "Vec<u8>");
}

impl Shape for String {
    const CHECK: u64 = hash_text(HASH_START, "String");
}

impl<T: Shape> Shape for Option<T> {
    const CHECK: u64 = hash_number(hash_text(HASH_START, "Option"), T::CHECK);
}

impl<T: Shape> Shape for Vec<T> {
    const CHECK: u64 = hash_number(hash_text(HASH_START, "Vec"), T::CHECK);
}

impl<T: Shape> Shape for BTreeMap<String, T> {
    const CHECK: u64 = hash_number(hash_text(HASH_START, "BTreeMap"), T::CHECK);
}

impl Field for bool {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::Bool(*self)
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        match value {
            WhiskerValue::Bool(value) => Some(*value),
            _ => None,
        }
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        reader.flag()
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        bytes.push(u8::from(*self));
    }
}

impl Field for i32 {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::Int(i64::from(*self))
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        i64::from_value(value)?.try_into().ok()
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        Self::from_le_bytes(reader.array())
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend(self.to_le_bytes());
    }
}

impl Field for i64 {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::Int(*self)
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        match value {
            WhiskerValue::Int(value) => Some(*value),
            _ => None,
        }
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        Self::from_le_bytes(reader.array())
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend(self.to_le_bytes());
    }
}

impl Field for f32 {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::Float(f64::from(*self))
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        Some(f64::from_value(value)? as f32)
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        Self::from_le_bytes(reader.array())
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend(self.to_le_bytes());
    }
}

impl Field for f64 {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::Float(*self)
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        match value {
            WhiskerValue::Float(value) => Some(*value),
            WhiskerValue::Int(value) => Some(*value as f64),
            _ => None,
        }
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        Self::from_le_bytes(reader.array())
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        bytes.extend(self.to_le_bytes());
    }
}

impl Field for String {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::String(self.clone())
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        match value {
            WhiskerValue::String(value) => Some(value.clone()),
            _ => None,
        }
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        let length = reader.length();
        let bytes = reader.take(length as usize);
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        write_text(self, bytes);
    }

    fn from_optional(answer: Answer) -> Option<Self> {
        answer.text
    }
}

impl<T: Field> Field for Option<T> {
    fn to_value(&self) -> WhiskerValue {
        self.as_ref().map_or(WhiskerValue::Null, T::to_value)
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        match value {
            WhiskerValue::Null => Some(None),
            value => T::from_value(value).map(Some),
        }
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        reader.flag().then(|| T::read(reader))
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        self.is_some().write(bytes);
        if let Some(value) = self {
            value.write(bytes);
        }
    }
}

impl Returned for () {
    fn from_answer(_: Answer) -> Self {}
}

impl Returned for bool {
    fn from_answer(answer: Answer) -> Self {
        answer.integer != 0
    }
}

impl Returned for i32 {
    fn from_answer(answer: Answer) -> Self {
        answer.integer as Self
    }
}

impl Returned for i64 {
    fn from_answer(answer: Answer) -> Self {
        answer.integer
    }
}

impl Returned for f32 {
    fn from_answer(answer: Answer) -> Self {
        answer.number as Self
    }
}

impl Returned for f64 {
    fn from_answer(answer: Answer) -> Self {
        answer.number
    }
}

impl Returned for String {
    fn from_answer(answer: Answer) -> Self {
        answer.text.expect("generated glue returned the text")
    }
}

impl<T: Field> Returned for Option<T> {
    fn from_answer(answer: Answer) -> Self {
        T::from_optional(answer)
    }
}

fn write_text(text: &str, bytes: &mut Vec<u8>) {
    write_length(text.len(), bytes);
    bytes.extend(text.as_bytes());
}

fn write_length(length: usize, bytes: &mut Vec<u8>) {
    let length = u32::try_from(length).expect("an argument of less than 4 GiB");
    bytes.extend(length.to_le_bytes());
}

impl<T: Field> Field for Vec<T> {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::Array(self.iter().map(T::to_value).collect())
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        match value {
            WhiskerValue::Array(items) => items.iter().map(T::from_value).collect(),
            _ => None,
        }
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        (0..reader.length()).map(|_| T::read(reader)).collect()
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        write_length(self.len(), bytes);
        for item in self {
            item.write(bytes);
        }
    }
}

impl Field for Vec<u8> {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::Bytes(self.clone())
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        match value {
            WhiskerValue::Bytes(bytes) => Some(bytes.clone()),
            _ => None,
        }
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        let length = reader.length();
        reader.take(length as usize).to_vec()
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        write_length(self.len(), bytes);
        bytes.extend(self);
    }
}

impl<T: Field> Field for BTreeMap<String, T> {
    fn to_value(&self) -> WhiskerValue {
        WhiskerValue::map(self.iter().map(|(key, value)| (key, value.to_value())))
    }

    fn from_value(value: &WhiskerValue) -> Option<Self> {
        let WhiskerValue::Map(entries) = value else {
            return None;
        };
        let entries = entries.iter();
        entries
            .map(|(key, value)| Some((key.clone(), T::from_value(value)?)))
            .collect()
    }

    fn read(reader: &mut Reader<'_>) -> Self {
        (0..reader.length())
            .map(|_| (String::read(reader), T::read(reader)))
            .collect()
    }

    fn write(&self, bytes: &mut Vec<u8>) {
        write_length(self.len(), bytes);
        for (key, value) in self {
            write_text(key, bytes);
            value.write(bytes);
        }
    }
}

impl Returned for Vec<u8> {
    fn from_answer(answer: Answer) -> Self {
        answer.bytes
    }
}

impl<T: Field> Returned for Vec<T> {
    fn from_answer(answer: Answer) -> Self {
        Self::unpack(&answer.bytes)
    }
}

impl<T: Field> Returned for BTreeMap<String, T> {
    fn from_answer(answer: Answer) -> Self {
        Self::unpack(&answer.bytes)
    }
}

#[doc(hidden)]
pub fn unknown_handler(object: &str, number: u32) -> ! {
    panic!("the Host called handler {number} of `{object}`, which does not exist")
}

#[doc(hidden)]
pub fn unknown_case(name: &str, position: u32) -> ! {
    panic!("the Host returned case {position} of `{name}`, which does not exist")
}

/// The same functions as `whisker_macro_syntax::contract::check_value`.
#[doc(hidden)]
pub const HASH_START: u64 = 0xcbf2_9ce4_8422_2325;

const fn hash_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    let mut index = 0;
    while index < bytes.len() {
        hash = (hash ^ bytes[index] as u64).wrapping_mul(0x0000_0100_0000_01b3);
        index += 1;
    }
    hash
}

#[doc(hidden)]
pub const fn hash_text(hash: u64, text: &str) -> u64 {
    hash_number(hash_bytes(hash, text.as_bytes()), text.len() as u64)
}

#[doc(hidden)]
pub const fn hash_number(hash: u64, number: u64) -> u64 {
    hash_bytes(hash, &number.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Recording(std::sync::Mutex<Vec<(u32, i64)>>);

    impl NativeClass for Recording {
        fn check(&self) -> u64 {
            0
        }

        fn call(&self, method: u32, arguments: &[Argument<'_>]) -> Result<Answer, Thrown> {
            let Some(Argument::Call(call)) = arguments.last() else {
                panic!("an async call has a number");
            };
            self.0.lock().unwrap().push((method, *call));
            Ok(Answer::default())
        }
    }

    #[test]
    fn dropping_a_call_cancels_it_unless_it_has_finished() {
        static CLASS: Recording = Recording(std::sync::Mutex::new(Vec::new()));
        let id = Id::new(3, 1);
        let mut context = Context::from_waker(Waker::noop());

        let mut first = Call::begin(id, Callee::Object(&CLASS));
        let mut second = Call::begin(id, Callee::Object(&CLASS));
        assert!(Pin::new(&mut first).poll(&mut context).is_pending());
        finish(second.number, Err(ModuleError::Unavailable.into()));
        assert!(matches!(
            Pin::new(&mut second).poll(&mut context),
            Poll::Ready(Err(Thrown::Module(ModuleError::Unavailable)))
        ));
        let cancelled = first.number;
        drop((first, second));
        assert_eq!(*CLASS.0.lock().unwrap(), [(CANCEL, cancelled)]);

        finish(cancelled, Ok(Answer::default()));
        assert!(CALLS.with_borrow(|calls| calls.running.is_empty()));
    }

    #[test]
    fn a_vec_is_packed_like_the_fields_of_data() {
        let packed = vec![Some(String::from("é")), None].pack();
        assert_eq!(packed, [2, 0, 0, 0, 1, 2, 0, 0, 0, 0xC3, 0xA9, 0]);
        assert_eq!(vec![-2_i32].pack(), [1, 0, 0, 0, 0xFE, 0xFF, 0xFF, 0xFF]);
        assert_eq!(vec![0.5_f32].pack(), [1, 0, 0, 0, 0, 0, 0, 0x3F]);
        let map = BTreeMap::from([(String::from("b"), true), (String::from("a"), false)]);
        let packed = map.pack();
        assert_eq!(
            packed,
            [2, 0, 0, 0, 1, 0, 0, 0, b'a', 0, 1, 0, 0, 0, b'b', 1]
        );
        assert_eq!(BTreeMap::unpack(&packed), map);
        assert_eq!(Vec::<bool>::new().pack(), [0; 4]);
    }

    #[test]
    fn reads_the_layout_the_hosts_pack() {
        let bytes = [2, 0, 0, 0, 0xC3, 0xA9, 1, 0, 1, 0, 0, 0, 0];
        let mut reader = Reader::new(&bytes);
        assert_eq!(String::read(&mut reader), "é");
        assert!(bool::read(&mut reader));
        assert_eq!(Option::<String>::read(&mut reader), None);
        assert_eq!(Option::<String>::read(&mut reader), Some(String::new()));
        assert!(reader.bytes.is_empty());
    }

    #[test]
    fn reads_an_optional_answer_from_text_or_bytes() {
        let answer = |text: Option<&str>, bytes: &[u8]| Answer {
            text: text.map(Into::into),
            bytes: bytes.into(),
            ..Answer::default()
        };
        assert_eq!(Option::<String>::from_answer(answer(None, &[])), None);
        assert_eq!(
            Option::<String>::from_answer(answer(Some("a"), &[])),
            Some("a".into())
        );
        assert_eq!(Option::<i32>::from_answer(answer(None, &[0])), None);
        assert_eq!(
            Option::<i32>::from_answer(answer(None, &[1, 7, 0, 0, 0])),
            Some(7)
        );
    }
}
