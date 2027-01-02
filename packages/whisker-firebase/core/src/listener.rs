//! What the listeners of the service crates share.
use crate::{FirebaseError, Result};
use std::any::Any;
use std::rc::Rc;
use whisker::{ModuleError, Owner, ReadSignal, RwSignal, Shared, on_cleanup};

/// What the app does with a value that a listener receives.
pub struct Callback<T>(Option<Rc<dyn Fn(T)>>);

impl<T: 'static> Callback<T> {
    pub fn new(callback: impl Fn(T) + 'static) -> Self {
        Self(Some(Rc::new(callback)))
    }

    pub fn call(this: RwSignal<Self>, value: T) {
        // The callback can drop its registration, which frees the signal.
        if let Some(callback) = this.with_untracked(|callback| callback.0.clone()) {
            callback(value);
        }
    }
}

impl<T> Default for Callback<T> {
    fn default() -> Self {
        Self(None)
    }
}

/// Only the registration keeps the listener that `start` creates. The component that calls this
/// can go away.
pub fn listen<T, E>(start: impl FnOnce() -> Result<Shared<T>, E>) -> Result<ListenerRegistration>
where
    T: Copy + 'static,
    E: From<ModuleError> + Into<FirebaseError>,
{
    if whisker::runtime_dispatcher().is_none() {
        return Err(E::from(ModuleError::Unavailable).into());
    }
    let creator = Owner::detached_root();
    let listener = creator.with(start);
    creator.dispose();
    Ok(ListenerRegistration {
        _listener: Box::new(listener.map_err(Into::into)?),
    })
}

/// Expose a listener as a reactive signal owned by the current component.
/// The listener is removed when that owner is disposed.
///
/// # Panics
/// In debug builds, when called outside a reactive owner (e.g. from a detached task).
pub fn signal_from_listener<T: Clone + 'static>(
    initial: T,
    subscribe: impl FnOnce(Box<dyn Fn(T)>) -> Result<ListenerRegistration>,
    on_error: impl FnOnce(FirebaseError) -> T,
) -> ReadSignal<T> {
    let signal = RwSignal::new(initial);
    match subscribe(Box::new(move |value| {
        signal.try_set(value);
    })) {
        Ok(registration) => on_cleanup(move || drop(registration)),
        Err(error) => signal.set(on_error(error)),
    }
    signal.read_only()
}

/// Keeps a native listener (snapshot, auth state, …) active.
///
/// Dropping the registration removes the listener, matching the SDKs' `remove()` /
/// unsubscribe functions. Keep it alive for as long as you need updates.
#[must_use = "the listener is removed as soon as the registration is dropped"]
pub struct ListenerRegistration {
    _listener: Box<dyn Any>,
}

impl ListenerRegistration {
    /// Remove the listener now. Equivalent to dropping the registration.
    pub fn remove(self) {}
}

impl std::fmt::Debug for ListenerRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListenerRegistration")
            .finish_non_exhaustive()
    }
}
