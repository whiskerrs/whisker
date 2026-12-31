//! Back-interception registry of each window — Whisker's analogue of
//! React Native's `BackHandler`.
//!
//! [`on_back`] registers a handler for the platform back action
//! (Android's hardware button / back gesture). While a registration is
//! *active* — its [`BackGuard`] alive and its owning scope not paused —
//! the back action is delivered to the most recent active handler
//! instead of popping the navigation stack, and the platform's
//! interactive back preview is suppressed for that screen. With no
//! active handler and nothing left to pop, the platform default runs
//! (the app exits or moves to the background).
//!
//! Registration means consumption: there is no boolean return to
//! decline an event, because Android's predictive back requires the
//! interception decision *before* the gesture starts. Scope the guard
//! to the screen instead — a registration made inside a component is
//! tied to that component's scope, so a screen buried in the back
//! stack (paused) stops intercepting until it is on top again.
//!
//! Delivery is wired by `whisker-router`'s internal platform navigation
//! driver; without a router mounted the registry is inert and the platform
//! default applies.
//! Main-thread only, like [`crate::focus`].

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use whisker_runtime::reactive::{Owner, RwSignal, on_cleanup};
use whisker_runtime::window_host;

struct Entry {
    id: u64,
    owner: Option<Owner>,
    handler: Rc<dyn Fn()>,
}

impl Entry {
    fn is_active(&self) -> bool {
        self.owner.is_none_or(|o| o.is_alive() && !o.is_paused())
    }
}

struct BackState {
    handlers: Vec<Entry>,
    next_id: u64,
    revision: RwSignal<u64>,
}

#[derive(Clone)]
struct Exit {
    window: *mut std::ffi::c_void,
    leave: Rc<dyn Fn()>,
}

type SharedBackState = Rc<RefCell<BackState>>;

whisker_runtime::window_local! {
    static BACK_HANDLERS: SharedBackState = Rc::new(RefCell::new(BackState {
        handlers: Vec::new(),
        next_id: 0,
        revision: RwSignal::new(0),
    }));
}

whisker_runtime::runtime_local! {
    /// One for each window that can leave the app, from the oldest to the newest.
    static EXIT_APP: RefCell<Vec<Exit>> = RefCell::default();
}

fn state() -> SharedBackState {
    BACK_HANDLERS.with(Clone::clone)
}

fn bump_revision(state: &SharedBackState) {
    let revision = state.borrow().revision;
    revision.try_update(|revision| *revision += 1);
}

fn track_changes(state: &SharedBackState) {
    let revision = state.borrow().revision;
    let _ = revision.get();
}

/// Retains an [`on_back`] handler until this guard drops or its registering Owner is disposed.
#[must_use = "the handler is unregistered when the guard drops"]
pub struct BackGuard {
    id: u64,
    state: Weak<RefCell<BackState>>,
}

impl Drop for BackGuard {
    fn drop(&mut self) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        let removed = {
            let mut state = state.borrow_mut();
            let Some(index) = state.handlers.iter().position(|entry| entry.id == self.id) else {
                return;
            };
            state.handlers.remove(index)
        };
        bump_revision(&state);
        drop(removed);
    }
}

/// Intercept the platform back action while both the returned guard and its Owner live.
///
/// The handler fires instead of a stack pop or an app exit whenever
/// back is triggered with this registration active. Registrations
/// stack: the most recent active one wins, so a screen pushed on top
/// of a guarded screen can install its own. A registration made
/// inside a component deactivates while that component's scope is
/// paused (e.g. buried in the router's back stack).
///
/// ```ignore
/// // Root screen: confirm before leaving the app.
/// let show_exit_dialog = RwSignal::new(false);
/// let _guard = back::on_back(move || show_exit_dialog.set(true));
/// // The dialog's "exit" button then calls `back::exit_app()`.
/// ```
///
/// # Panics
///
/// Outside a window, for example in a value of `runtime_local!`.
pub fn on_back(handler: impl Fn() + 'static) -> BackGuard {
    let state = state();
    let id = {
        let mut state = state.borrow_mut();
        let id = state.next_id;
        state.next_id = id.saturating_add(1);
        id
    };
    let cleanup = BackGuard {
        id,
        state: Rc::downgrade(&state),
    };
    let scoped = whisker_runtime::lifetime::Scoped::new((handler, cleanup));
    let handler = move || {
        scoped.with(|(handler, _)| handler());
    };
    state.borrow_mut().handlers.push(Entry {
        id,
        owner: Owner::current(),
        handler: Rc::new(handler),
    });
    bump_revision(&state);
    BackGuard {
        id,
        state: Rc::downgrade(&state),
    }
}

/// Trigger the platform's default back-out-of-the-app behavior
/// (Android: finish or move the task to the background, matching what
/// an unhandled back press would have done). Call from an [`on_back`]
/// handler once the user confirms leaving. No-op where no platform
/// exit is wired (iOS, or no router mounted).
pub fn exit_app() {
    let here = window_host();
    let exit = EXIT_APP.with(|exits| {
        let exits = exits.borrow();
        let own = exits.iter().rfind(|exit| exit.window == here);
        own.or(exits.last()).cloned()
    });
    if let Some(exit) = exit {
        (exit.leave)();
    }
}

/// Framework wiring: install the platform exit implementation
/// [`exit_app`] calls. Registered by the platform gesture component.
pub fn set_exit_impl(f: impl Fn() + 'static) {
    let leave: Rc<dyn Fn()> = Rc::new(f);
    let exit = Exit {
        window: window_host(),
        leave: leave.clone(),
    };
    EXIT_APP.with(|exits| exits.borrow_mut().push(exit));
    on_cleanup(move || {
        EXIT_APP.with(|exits| {
            exits
                .borrow_mut()
                .retain(|exit| !Rc::ptr_eq(&exit.leave, &leave))
        });
    });
}

/// Framework wiring: whether an active (non-paused) handler exists
/// right now — the dispatch / preview-suppression predicate. Reads
/// the registry's revision signal, so calling inside an `effect`
/// re-runs it on register / unregister.
pub fn has_active_handler() -> bool {
    let state = state();
    track_changes(&state);
    state.borrow().handlers.iter().any(Entry::is_active)
}

/// Framework wiring: whether ANY registration exists, paused or not —
/// the platform enabled-state predicate. Pause is deliberately
/// ignored here: a pop's survivor stays paused until its settle
/// animation finishes, and an enabled state computed through the
/// pause filter would fall to the OS default in exactly that window,
/// exiting past a guarded root. A paused-but-registered guard keeps
/// the platform callback enabled; [`dispatch`]'s pause filter still
/// routes the action to the pop instead of the buried handler.
pub fn has_any_handler() -> bool {
    let state = state();
    track_changes(&state);
    !state.borrow().handlers.is_empty()
}

/// Framework wiring: deliver one back action to the most recent
/// active handler. Returns `false` when no handler consumed it and
/// the caller should fall back to its own behavior (pop / default).
pub fn dispatch() -> bool {
    let state = state();
    let handler = state
        .borrow()
        .handlers
        .iter()
        .rev()
        .find(|e| e.is_active())
        .map(|e| e.handler.clone());
    match handler {
        Some(f) => {
            f();
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::test::__in_window;

    #[test]
    fn dispatch_runs_the_most_recent_handler_and_reports_consumption() {
        __in_window(|| {
            let hits: Rc<RefCell<Vec<&str>>> = Rc::new(RefCell::new(Vec::new()));
            let (h1, h2) = (hits.clone(), hits.clone());
            let _a = on_back(move || h1.borrow_mut().push("a"));
            let _b = on_back(move || h2.borrow_mut().push("b"));
            assert!(dispatch());
            assert_eq!(*hits.borrow(), vec!["b"]);
        });
    }

    #[test]
    fn dropping_the_guard_unregisters() {
        __in_window(|| {
            let hits = Rc::new(Cell::new(0));
            let h = hits.clone();
            let guard = on_back(move || h.set(h.get() + 1));
            assert!(has_active_handler());
            drop(guard);
            assert!(!has_active_handler());
            assert!(!dispatch());
            assert_eq!(hits.get(), 0);
        });
    }

    #[test]
    fn paused_owner_deactivates_its_handler() {
        __in_window(|| {
            let owner = Owner::new(None);
            let hits = Rc::new(Cell::new(0));
            let h = hits.clone();
            let _guard = owner.with(|| on_back(move || h.set(h.get() + 1)));
            assert!(has_active_handler());
            owner.pause();
            assert!(!has_active_handler());
            assert!(!dispatch());
            owner.resume();
            assert!(dispatch());
            assert_eq!(hits.get(), 1);
        });
    }

    #[test]
    fn paused_owner_still_counts_for_the_enabled_predicate() {
        __in_window(|| {
            let owner = Owner::new(None);
            let _guard = owner.with(|| on_back(|| {}));
            owner.pause();
            assert!(!has_active_handler());
            assert!(has_any_handler());
        });
    }

    #[test]
    fn paused_top_falls_through_to_the_next_active_handler() {
        __in_window(|| {
            let hits: Rc<RefCell<Vec<&str>>> = Rc::new(RefCell::new(Vec::new()));
            let (h1, h2) = (hits.clone(), hits.clone());
            let _under = on_back(move || h1.borrow_mut().push("under"));
            let top_owner = Owner::new(None);
            let _top = top_owner.with(|| on_back(move || h2.borrow_mut().push("top")));
            top_owner.pause();
            assert!(dispatch());
            assert_eq!(*hits.borrow(), vec!["under"]);
        });
    }

    #[test]
    fn exit_app_routes_through_the_installed_impl() {
        __in_window(|| {
            let hits = Rc::new(Cell::new(0));
            let h = hits.clone();
            exit_app();
            let older = Owner::new(None);
            older.with(|| set_exit_impl(move || h.set(h.get() + 1)));
            let newer = Owner::new(None);
            newer.with(|| set_exit_impl(|| panic!("its owner is gone")));
            newer.dispose();
            exit_app();
            older.dispose();
            exit_app();
            assert_eq!(hits.get(), 1);
        });
    }

    #[test]
    fn a_disposed_owner_unregisters_its_handler() {
        __in_window(|| {
            let owner = Owner::new(None);
            let guard = owner.with(|| on_back(|| panic!("its owner is gone")));
            owner.dispose();
            assert!(!dispatch());
            drop(guard);
        });
    }

    #[test]
    fn guard_can_outlive_its_window() {
        drop(__in_window(|| on_back(|| {})));
    }
}
