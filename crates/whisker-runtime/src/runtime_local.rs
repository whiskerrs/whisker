//! Lazy values and internal subsystem state, one for the runtime or one for each window.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::reactive::{Owner, untrack, with_runtime};
use crate::window::Window;

#[derive(Default)]
pub(crate) struct Locals {
    state: HashMap<TypeId, Box<dyn Any>>,
    values: HashMap<TypeId, Value>,
    initialized: Vec<TypeId>,
    closing: bool,
}

enum Value {
    Initializing,
    Ready { value: Box<dyn Any>, owner: Owner },
}

/// Returns one typed state cell owned by the currently entered runtime.
///
/// The lookup happens when a subsystem first captures its state. Hot paths can
/// retain the returned `Rc` and do not need to repeat the type-map lookup.
#[doc(hidden)]
pub fn state<T: Default + 'static>() -> Rc<RefCell<T>> {
    state_in(&with_runtime(|rt| rt.outside.clone()))
}

/// As [`state`], but each window has its own cell. Code outside every window shares one.
#[doc(hidden)]
pub fn window_state<T: Default + 'static>() -> Rc<RefCell<T>> {
    state_in(&Window::current())
}

fn state_in<T: Default + 'static>(window: &Window) -> Rc<RefCell<T>> {
    window
        .locals
        .borrow_mut()
        .state
        .entry(TypeId::of::<T>())
        .or_insert_with(|| Box::new(Rc::new(RefCell::new(T::default()))))
        .downcast_ref::<Rc<RefCell<T>>>()
        .expect("runtime-local TypeId entry has a consistent type")
        .clone()
}

struct Key<T: 'static> {
    id: fn() -> TypeId,
    initialize: fn() -> T,
    name: &'static str,
}

impl<T: 'static> Key<T> {
    fn get(&self, window: &Rc<Window>, kind: &str) -> Rc<T> {
        let key = (self.id)();
        {
            let mut locals = window.locals.borrow_mut();
            match locals.values.get(&key) {
                Some(Value::Ready { value, .. }) => {
                    return value
                        .downcast_ref::<Rc<T>>()
                        .expect("runtime-local key type")
                        .clone();
                }
                Some(Value::Initializing) => {
                    panic!("recursive {kind} initialization: {}", self.name)
                }
                None => {
                    assert!(
                        !locals.closing && !with_runtime(|rt| rt.shutting_down),
                        "cannot initialize {kind} during shutdown: {}",
                        self.name
                    );
                    locals.values.insert(key, Value::Initializing);
                }
            }
        }
        struct Rollback<'a> {
            window: &'a Window,
            key: TypeId,
            owner: Option<Owner>,
        }
        impl Drop for Rollback<'_> {
            fn drop(&mut self) {
                if let Some(owner) = self.owner {
                    self.window.locals.borrow_mut().values.remove(&self.key);
                    owner.dispose();
                }
            }
        }
        let owner = Owner::new(Some(Owner::of_window(window)));
        let mut rollback = Rollback {
            window,
            key,
            owner: Some(owner),
        };
        let value = Rc::new(owner.with(|| untrack(self.initialize)));
        rollback.owner = None;
        let mut locals = window.locals.borrow_mut();
        locals.values.insert(
            key,
            Value::Ready {
                value: Box::new(value.clone()),
                owner,
            },
        );
        locals.initialized.push(key);
        value
    }
}

/// A declaration-specific key for a lazily initialized value in each Runtime.
/// Declare keys with [`crate::runtime_local!`]. Values need not be `Send` or `Sync`.
pub struct RuntimeLocalKey<T: 'static>(Key<T>);

impl<T: 'static> RuntimeLocalKey<T> {
    #[doc(hidden)]
    pub const fn new(id: fn() -> TypeId, initialize: fn() -> T, name: &'static str) -> Self {
        Self(Key {
            id,
            initialize,
            name,
        })
    }

    /// Borrows the current Runtime's value, initializing it once on first use.
    /// Initialization is untracked and owns its signals, subscriptions and tasks.
    /// Panics outside an entered Runtime or on recursive initialization of this key.
    pub fn with<R>(&'static self, f: impl FnOnce(&T) -> R) -> R {
        assert!(
            crate::runtime_dispatcher().is_some(),
            "runtime_local requires an entered Runtime"
        );
        let outside = with_runtime(|rt| rt.outside.clone());
        f(&self.0.get(&outside, "runtime_local"))
    }
}

/// A declaration-specific key for a lazily initialized value in each window.
/// Declare keys with [`crate::window_local!`]. Values need not be `Send` or `Sync`.
pub struct WindowLocalKey<T: 'static>(Key<T>);

impl<T: 'static> WindowLocalKey<T> {
    #[doc(hidden)]
    pub const fn new(id: fn() -> TypeId, initialize: fn() -> T, name: &'static str) -> Self {
        Self(Key {
            id,
            initialize,
            name,
        })
    }

    /// Borrows the value of the window that the caller belongs to, initializing it on first use.
    /// Initialization is untracked and owns its signals, subscriptions and tasks.
    ///
    /// # Panics
    ///
    /// Outside a window, and on recursive initialization of this key.
    pub fn with<R>(&'static self, f: impl FnOnce(&T) -> R) -> R {
        let window = Window::current();
        assert!(
            !window.is_outside(),
            "`{}` has one value for each window, and this code belongs to none. Values of \
             `runtime_local!`, the handlers of objects kept there, and closures given to a \
             `RuntimeDispatcher` run outside every window",
            self.0.name
        );
        f(&self.0.get(&window, "window_local"))
    }

    /// Borrows the value if the current window has one already.
    #[doc(hidden)]
    pub fn with_existing<R>(&'static self, f: impl FnOnce(&T) -> R) -> Option<R> {
        let window = Window::current();
        let value = match window.locals.borrow().values.get(&(self.0.id)())? {
            Value::Ready { value, .. } => value.downcast_ref::<Rc<T>>()?.clone(),
            Value::Initializing => return None,
        };
        Some(f(&value))
    }
}

/// Declares lazily initialized Runtime-local values with independent keys.
///
/// ```ignore
/// whisker::runtime_local! {
///     static INFO: DeviceInfo = load_device_info();
/// }
/// let name = INFO.with(|info| info.name.clone());
/// ```
#[macro_export]
macro_rules! runtime_local {
    ($( $(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = $init:expr; )+) => {
        $(
            $(#[$attr])*
            $vis static $name: $crate::runtime_local::RuntimeLocalKey<$ty> = {
                struct Key;
                $crate::runtime_local::RuntimeLocalKey::new(
                    || ::std::any::TypeId::of::<Key>(), || $init, stringify!($name)
                )
            };
        )+
    };
}

/// Declares lazily initialized values that each window has for itself, such as
/// the size of the keyboard over it. Written like [`runtime_local!`].
///
/// A value is created on first use in a window and cleaned up with it.
///
/// ```ignore
/// whisker::window_local! {
///     static HEIGHT: ReadSignal<f64> = observe_keyboard();
/// }
/// let height = HEIGHT.with(|height| *height);
/// ```
#[macro_export]
macro_rules! window_local {
    ($( $(#[$attr:meta])* $vis:vis static $name:ident: $ty:ty = $init:expr; )+) => {
        $(
            $(#[$attr])*
            $vis static $name: $crate::runtime_local::WindowLocalKey<$ty> = {
                struct Key;
                $crate::runtime_local::WindowLocalKey::new(
                    || ::std::any::TypeId::of::<Key>(), || $init, stringify!($name)
                )
            };
        )+
    };
}

/// Drops the values of `window`, newest first.
pub(crate) fn dispose_values(window: &Window) {
    let keys = {
        let mut locals = window.locals.borrow_mut();
        locals.closing = true;
        std::mem::take(&mut locals.initialized)
    };
    for key in keys.into_iter().rev() {
        let entry = window.locals.borrow_mut().values.remove(&key);
        if let Some(Value::Ready { value, owner }) = entry {
            owner.with(|| drop(value));
            owner.dispose();
        }
    }
}
