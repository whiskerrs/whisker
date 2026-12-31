//! Handlers without `&self`, which the Host calls with no object and before any window exists.

use super::*;
use crate::RuntimeContext;
use crate::task::spawn_local;

/// The handlers without `&self` of the modules linked into the app.
#[cfg(not(target_arch = "wasm32"))]
#[linkme::distributed_slice]
#[doc(hidden)]
pub static LINKED_HANDLERS: [ClassHandlers];

/// The handlers without `&self` of one module.
#[doc(hidden)]
pub struct ClassHandlers {
    /// [`Object::NAME`]
    pub name: &'static str,
    /// [`Object::CHECK`]
    pub check: u64,
    /// Runs a handler by its number and writes the answer of a synchronous one.
    pub call: fn(u32, &mut Reader<'_>, &mut Vec<u8>) -> Outcome,
}

/// What a handler without `&self` leaves to do.
#[doc(hidden)]
pub enum Outcome {
    Finished,
    /// The body of an `async` handler, which gives its packed answer.
    Running(Pin<Box<dyn Future<Output = Vec<u8>>>>),
}

/// The Host's side of an `async` handler. Gets the packed answer, or `None` when there will be none.
#[doc(hidden)]
pub type ReplyFunction = Box<dyn FnOnce(Option<&[u8]>) + Send>;

struct Reply(Option<ReplyFunction>);

impl Reply {
    fn send(mut self, answer: Vec<u8>) {
        self.finish(Some(answer));
    }

    fn finish(&mut self, answer: Option<Vec<u8>>) {
        let Some(reply) = self.0.take() else {
            return;
        };
        let send = move || reply(answer.as_deref());
        // The Host goes on inside the reply and may call Rust.
        if runtime_context::is_active() {
            runtime_context::after_leaving(send);
        } else {
            send();
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.finish(None);
    }
}

/// The Owner of one call, which ends with it.
struct CallOwner(Owner);

impl CallOwner {
    fn new() -> Self {
        Self(Owner::new(Some(Owner::service())))
    }
}

impl Drop for CallOwner {
    fn drop(&mut self) {
        self.0.dispose();
    }
}

/// The `async` handlers that run, by the numbers the Host gave them.
#[derive(Default)]
struct Requests(HashMap<i64, CallOwner>);

/// Ends an `async` handler with everything it has created.
fn end_request(number: i64) {
    let requests = crate::runtime_local::state::<Requests>();
    let owner = requests.borrow_mut().0.remove(&number);
    drop(owner);
}

#[cfg(not(target_arch = "wasm32"))]
fn linked(name: &str) -> Option<&'static ClassHandlers> {
    LINKED_HANDLERS.iter().find(|class| class.name == name)
}

#[cfg(target_arch = "wasm32")]
fn linked(_: &str) -> Option<&'static ClassHandlers> {
    None
}

/// One handler without `&self`.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct ClassHandler {
    class: &'static ClassHandlers,
    number: u32,
}

impl ClassHandler {
    /// # Panics
    ///
    /// When the app has no such module, or `check` is not that of its contract.
    pub fn find(name: &str, check: u64, number: u32) -> Self {
        let class = linked(name).filter(|class| class.check == check);
        let class = class.unwrap_or_else(|| {
            panic!(
                "the generated Host code of {name} does not match its Rust contract; rebuild with `whisker build` or `whisker run`"
            )
        });
        Self { class, number }
    }

    /// `None` when it panicked and an error boundary took the panic.
    fn run(self, owner: &CallOwner, arguments: &[u8], answer: &mut Vec<u8>) -> Option<Outcome> {
        let mut reader = Reader::new(arguments);
        catch(Some(owner.0), ErrorPhase::Callback, || {
            let call = || (self.class.call)(self.number, &mut reader, answer);
            owner.0.with(|| untrack(call))
        })
    }

    /// Queues it, from any thread.
    pub fn notify(self, dispatcher: &RuntimeDispatcher, arguments: Vec<u8>) {
        dispatcher.post(move || {
            let _execution = Execution::enter();
            self.run(&CallOwner::new(), &arguments, &mut Vec::new());
        });
    }

    /// Runs it on the UI thread and gives `read` the packed answer. `None` when Rust is already
    /// running.
    pub fn ask<R>(
        self,
        runtime: &RuntimeContext,
        arguments: &[u8],
        read: impl FnOnce(&[u8]) -> R,
    ) -> Option<R> {
        if runtime.is_entered() {
            return None;
        }
        let mut answer = ANSWER.take();
        answer.clear();
        let outcome = runtime.enter(|| {
            let _execution = Execution::enter();
            self.run(&CallOwner::new(), arguments, &mut answer)
        });
        let read = outcome.map(|_| read(&answer));
        ANSWER.set(answer);
        read
    }

    /// Starts an `async` one, from any thread. The Host chooses `call` for [`cancel_request`].
    pub fn request(
        self,
        dispatcher: &RuntimeDispatcher,
        call: i64,
        arguments: Vec<u8>,
        reply: ReplyFunction,
    ) {
        let reply = Reply(Some(reply));
        dispatcher.post(move || {
            let _execution = Execution::enter();
            let owner = CallOwner::new();
            let outcome = self.run(&owner, &arguments, &mut Vec::new());
            let Some(Outcome::Running(body)) = outcome else {
                return;
            };
            let dispatcher = crate::runtime_dispatcher().expect("a runtime runs this");
            owner.0.with(|| {
                spawn_local(async move {
                    let answer = body.await;
                    // The task cannot dispose the Owner it belongs to.
                    dispatcher.post(move || {
                        end_request(call);
                        reply.send(answer);
                    });
                })
            });
            let requests = crate::runtime_local::state::<Requests>();
            requests.borrow_mut().0.insert(call, owner);
        });
    }
}

/// Drops the body of an `async` handler, from any thread. Does nothing once it has finished.
#[doc(hidden)]
pub fn cancel_request(dispatcher: &RuntimeDispatcher, call: i64) {
    dispatcher.post(move || end_request(call));
}
