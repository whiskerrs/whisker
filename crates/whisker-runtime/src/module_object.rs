//! Objects of the module contract: identity, lifetime and the call path to
//! their Host implementation. `docs/module-contract.md` is the specification.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::future::{Future, poll_fn};
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::pin::{Pin, pin};
use std::rc::{Rc, Weak};
use std::sync::OnceLock;
use std::task::{Context, Poll, Waker};

use futures_util::FutureExt;
use futures_util::future::{AbortHandle, Abortable};

use crate::reactive::{Owner, on_cleanup};
use crate::running_method::calling;
use crate::runtime_context;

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

/// What a Rust implementation of a module receives when Whisker creates it.
#[non_exhaustive]
pub struct ModuleContext<T> {
    id: Id,
    object: PhantomData<fn() -> T>,
}

/// Identifies one object. Never reused within a process.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

/// Implemented by `#[whisker::methods]`.
#[doc(hidden)]
pub trait Object: Copy + 'static {
    /// `<crate>:<struct>`, the name generated glue registers.
    const NAME: &'static str;
    const CHECK: u64;

    fn from_id(id: Id) -> Self;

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
    Case(u32),
    Text(&'a str),
    /// The number of an `async` call, which the Host gives back to [`finish`].
    Call(i64),
}

/// The position of an enum's case. Implemented by `#[whisker::data]`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be an argument of a module's method yet",
    label = "only an enum with `#[whisker::data]` is implemented so far"
)]
pub trait Case {
    fn position(&self) -> u32;
}

/// What a Host method returned, before [`Returned`] gives it a type.
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct Answer {
    pub integer: i64,
    pub text: Option<String>,
    pub bytes: Vec<u8>,
}

/// The generated glue of one class, reached through the platform's boundary.
#[doc(hidden)]
pub trait NativeClass {
    fn check(&self) -> u64;
    fn call(&self, method: u32, arguments: &[Argument<'_>]) -> Result<Answer, ModuleError>;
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
pub type HostFuture<R> = Pin<Box<dyn Future<Output = Result<R, ModuleError>>>>;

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
                generation: 1,
                live: None,
            });
            u32::try_from(self.slots.len() - 1).expect("too many module objects")
        });
        Id::new(slot, self.slots[slot as usize].generation)
    }

    fn get(&self, id: Id) -> Option<&Live> {
        let slot = self.slots.get(id.slot())?;
        slot.live
            .as_ref()
            .filter(|_| slot.generation == id.generation())
    }

    /// Frees a reserved or live id. `None` if it was not live.
    fn release(&mut self, id: Id) -> Option<Live> {
        let slot = self
            .slots
            .get_mut(id.slot())
            .filter(|slot| slot.generation == id.generation())?;
        let live = slot.live.take();
        // A slot whose generation cannot grow is retired, because ids are never reused.
        if slot.generation < i32::MAX as u32 {
            slot.generation += 1;
            self.free.push(id.slot() as u32);
        }
        live
    }
}

thread_local! {
    static OBJECTS: RefCell<Objects> = RefCell::default();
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

/// Creates an object that ends with the current Owner.
#[doc(hidden)]
pub fn create<T: Object>(
    arguments: impl FnOnce(Id, &dyn NativeClass) -> Result<Answer, ModuleError>,
    rust: impl FnOnce(&dyn Any, ModuleContext<T>) -> Result<Rc<dyn Any>, ModuleError>,
) -> Result<T, ModuleError> {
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
    let target = calling(
        || format!("{}::new", T::NAME),
        || {
            Ok(match implementation {
                Implementation::Native(class) => {
                    arguments(id, class)?;
                    Target::Native(class)
                }
                Implementation::Rust(constructor) => Target::Rust(rust(
                    &*constructor,
                    ModuleContext {
                        id,
                        object: PhantomData,
                    },
                )?),
            })
        },
    )?;
    let owner = pending.owner;
    OBJECTS.with_borrow_mut(|objects| {
        objects.slots[id.slot()].live = Some(Live { target, owner });
    });
    pending.committed = true;
    owner.with(|| on_cleanup(move || close(id)));
    Ok(T::from_id(id))
}

/// Ends an object. Does nothing when it has already ended.
#[doc(hidden)]
pub fn close(id: Id) {
    let Some(live) = OBJECTS.with_borrow_mut(|objects| objects.release(id)) else {
        return;
    };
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
pub fn call<S: 'static, R: Returned>(
    name: &'static str,
    id: Id,
    method: u32,
    arguments: &[Argument<'_>],
    rust: impl FnOnce(&S) -> Result<R, ModuleError>,
) -> Result<R, ModuleError> {
    let target = target(id).ok_or(ModuleError::Detached)?;
    calling(
        || name.to_owned(),
        || match target {
            Target::Native(class) => class.call(method, arguments).map(R::from_answer),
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
            if let Err(error) = class.call(method, arguments) {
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
pub async fn wait<S: 'static, R: Returned + 'static>(
    id: Id,
    method: u32,
    arguments: &mut [Argument<'_>],
    rust: impl FnOnce(&S) -> HostFuture<R>,
) -> Result<R, ModuleError> {
    let body = match target(id).ok_or(ModuleError::Detached)? {
        Target::Native(class) => {
            let call = Call::begin(id, class);
            if let Some(last) = arguments.last_mut() {
                *last = Argument::Call(call.number);
            }
            class.call(method, arguments)?;
            return call.await.map(R::from_answer);
        }
        Target::Rust(implementation) => rust(specific(&implementation)),
    };
    let Some(spawn) = SPAWN_HOST.get() else {
        return body.await;
    };
    struct Cancel(AbortHandle);
    impl Drop for Cancel {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let (abort, registration) = AbortHandle::new_pair();
    let _cancel = Cancel(abort);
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
        if let Ok(result) = result.await {
            let _ = sender.send(result);
        }
    }));
    match receiver.await {
        Ok(Ok(result)) => result,
        // The caller's error boundary handles a panic, as it does for a synchronous method.
        Ok(Err(panic)) => resume_unwind(panic),
        Err(_) => Err(ModuleError::Detached),
    }
}

enum Progress {
    Waiting(Option<Waker>),
    Finished(Result<Answer, ModuleError>),
}

#[derive(Default)]
struct Calls {
    last: i64,
    running: HashMap<i64, Progress>,
}

thread_local!(static CALLS: RefCell<Calls> = RefCell::default());

/// One `async` call into generated glue. Dropping it cancels the Host's work.
struct Call {
    number: i64,
    id: Id,
    class: &'static dyn NativeClass,
}

impl Call {
    fn begin(id: Id, class: &'static dyn NativeClass) -> Self {
        let number = CALLS.with_borrow_mut(|calls| {
            calls.last += 1;
            calls.running.insert(calls.last, Progress::Waiting(None));
            calls.last
        });
        Self { number, id, class }
    }
}

impl Future for Call {
    type Output = Result<Answer, ModuleError>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        CALLS.with_borrow_mut(|calls| {
            if let Some(Progress::Waiting(waker)) = calls.running.get_mut(&self.number) {
                *waker = Some(context.waker().clone());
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
        if let Some(Progress::Waiting(_)) = progress {
            let _ = self.class.call(
                CANCEL,
                &[Argument::Object(self.id), Argument::Call(self.number)],
            );
        }
    }
}

/// Gives an `async` call its result, on the UI thread. Does nothing after the call was cancelled.
#[doc(hidden)]
pub fn finish(call: i64, result: Result<Answer, ModuleError>) {
    let waker = CALLS.with_borrow_mut(|calls| match calls.running.get_mut(&call) {
        Some(progress @ Progress::Waiting(_)) => {
            match std::mem::replace(progress, Progress::Finished(result)) {
                Progress::Waiting(waker) => waker,
                Progress::Finished(_) => None,
            }
        }
        _ => None,
    });
    if let Some(waker) = waker {
        waker.wake();
    }
}

fn specific<S: 'static>(implementation: &Rc<dyn Any>) -> &S {
    implementation
        .downcast_ref::<S>()
        .expect("a Rust implementation has the type its constructor made")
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
        self.id
    }
}

/// Reads the values generated glue packs into one buffer.
#[doc(hidden)]
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(length);
        self.0 = rest;
        taken
    }

    fn flag(&mut self) -> bool {
        self.take(1)[0] != 0
    }

    fn length(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().expect("four bytes"))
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

impl Shape for str {
    const CHECK: u64 = hash_text(HASH_START, "str");
}

impl Shape for String {
    const CHECK: u64 = hash_text(HASH_START, "String");
}

impl<T: Shape> Shape for Option<T> {
    const CHECK: u64 = hash_number(hash_text(HASH_START, "Option"), T::CHECK);
}

impl Field for bool {
    fn read(reader: &mut Reader<'_>) -> Self {
        reader.flag()
    }
}

impl Field for String {
    fn read(reader: &mut Reader<'_>) -> Self {
        let length = reader.length();
        let bytes = reader.take(length as usize);
        String::from_utf8_lossy(bytes).into_owned()
    }
}

impl<T: Field> Field for Option<T> {
    fn read(reader: &mut Reader<'_>) -> Self {
        reader.flag().then(|| T::read(reader))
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

impl Returned for String {
    fn from_answer(answer: Answer) -> Self {
        answer.text.expect("generated glue returned the text")
    }
}

impl Returned for Option<String> {
    fn from_answer(answer: Answer) -> Self {
        answer.text
    }
}

#[doc(hidden)]
pub fn unpack<T: Field>(answer: &Answer) -> T {
    T::read(&mut Reader(&answer.bytes))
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

        fn call(&self, method: u32, arguments: &[Argument<'_>]) -> Result<Answer, ModuleError> {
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

        let mut first = Call::begin(id, &CLASS);
        let mut second = Call::begin(id, &CLASS);
        assert!(Pin::new(&mut first).poll(&mut context).is_pending());
        finish(second.number, Err(ModuleError::Unavailable));
        assert!(matches!(
            Pin::new(&mut second).poll(&mut context),
            Poll::Ready(Err(ModuleError::Unavailable))
        ));
        let cancelled = first.number;
        drop((first, second));
        assert_eq!(*CLASS.0.lock().unwrap(), [(CANCEL, cancelled)]);

        finish(cancelled, Ok(Answer::default()));
        assert!(CALLS.with_borrow(|calls| calls.running.is_empty()));
    }

    #[test]
    fn reads_the_layout_the_hosts_pack() {
        let bytes = [2, 0, 0, 0, 0xC3, 0xA9, 1, 0, 1, 0, 0, 0, 0];
        let mut reader = Reader(&bytes);
        assert_eq!(String::read(&mut reader), "é");
        assert!(bool::read(&mut reader));
        assert_eq!(Option::<String>::read(&mut reader), None);
        assert_eq!(Option::<String>::read(&mut reader), Some(String::new()));
        assert!(reader.0.is_empty());
    }
}
