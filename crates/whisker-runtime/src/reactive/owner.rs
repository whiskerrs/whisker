//! Owner / scope API surface.
//!
//! [`Owner`] is the public-facing handle for a reactive scope —
//! the lifetime unit that ties together signals, effects, computed
//! values, view element handles, and cleanup callbacks. Disposing
//! an `Owner` cascades into its children, frees every node it
//! allocated, releases the element handles it owned, and runs its
//! cleanup callbacks in LIFO order.
//!
//! ## When to reach for these methods
//!
//! - Application code: **almost never**. `#[component]`,
//!   `provide_context`, `on_cleanup` etc. set up and tear down
//!   owners for you automatically.
//! - Framework extension code (custom control-flow primitives, a
//!   router, a custom list virtualizer): when you need to mount
//!   sub-trees whose lifetime is shorter than the surrounding
//!   component — that's where `Owner::new` / `owner.with` /
//!   `owner.dispose` come in.
//! - Tests: hand-driving owner lifecycle is convenient for
//!   reactive unit tests.
//!
//! See the crate-level docs for the conceptual model.
//!
//! The [`Owner`] type is a `Copy` handle.

use std::rc::Rc;

use super::error::invariant;
use super::runtime::{NodeId, Owner, Scope};
use super::with_runtime;
use crate::window::{Entered, Window};

impl Owner {
    /// Create a new owner. If `parent` is `None` the current
    /// top-of-stack owner is used (or the owner becomes a root if
    /// the stack is empty).
    ///
    /// The new owner inherits its parent's `paused` flag — so a
    /// sub-component mounted while its containing route is
    /// suspended starts paused, and its effects won't fire until
    /// the route resumes.
    pub fn new(parent: Option<Owner>) -> Owner {
        with_runtime(|rt| {
            invariant!(
                !rt.shutting_down,
                "cannot create an owner during runtime shutdown"
            );
            let parent = parent.or_else(|| rt.current_owner());
            invariant!(
                parent
                    .is_none_or(|parent| rt.owners.get(parent).is_some_and(|owner| !owner.closing)),
                "cannot create a child of a disposed owner"
            );
            let parent_scope = parent.and_then(|parent| rt.owners.get(parent));
            let paused = parent_scope.is_some_and(|scope| scope.paused);
            let window = parent_scope.map_or(&rt.window, |scope| &scope.window);
            let mut scope = Scope::new(parent, window.clone());
            scope.paused = paused;
            let id = rt.owners.insert(scope);
            if let Some(p) = parent
                && let Some(parent_scope) = rt.owners.get_mut(p)
            {
                parent_scope.children.push(id);
            }
            id
        })
    }

    /// Creates a parentless owner whose Copy handle does not dispose it on drop. It belongs to the
    /// window it is created in, which disposes it when it closes.
    /// Call `dispose` explicitly; use [`crate::runtime_local!`] for Runtime-owned caches.
    pub fn detached_root() -> Owner {
        with_runtime(|rt| {
            invariant!(
                !rt.shutting_down,
                "cannot create an owner during runtime shutdown"
            );
            rt.insert_root()
        })
    }

    /// Push `self` as the current scope, run `f`, pop back.
    /// Reactive primitives (`signal()`, `effect()`, `computed()`,
    /// view elements created via `render!`) allocated inside `f`
    /// will belong to this owner.
    pub fn with<R>(self, f: impl FnOnce() -> R) -> R {
        let _window = Entered::new(|rt| {
            rt.owner_stack.push(self);
            rt.enter_window_of(self)
        });
        struct Restore(Owner);
        impl Drop for Restore {
            fn drop(&mut self) {
                with_runtime(|rt| {
                    let popped = rt.owner_stack.pop();
                    debug_assert_eq!(popped, Some(self.0));
                });
            }
        }
        let _restore = Restore(self);
        f()
    }

    pub(crate) fn service() -> Self {
        Self::of_window(&with_runtime(|rt| rt.outside.clone()))
    }

    /// The parent of the values that `window` keeps in `window_local!`.
    pub(crate) fn of_window(window: &Rc<Window>) -> Self {
        if let Some(owner) = window.owner.get() {
            return owner;
        }
        let owner = window.run(Self::detached_root);
        window.owner.set(Some(owner));
        owner
    }

    /// Makes the runtime dispose `self` instead of the parent, from which contexts and error
    /// boundaries are still looked up. `None` during shutdown.
    pub(crate) fn keep(self) -> Option<()> {
        let keeper = Self::keeper()?;
        with_runtime(|rt| {
            let scope = rt.owners.get_mut(self)?;
            if let Some(before) = scope.keeper.replace(keeper).or(scope.parent) {
                rt.forget_child(before, self);
            }
            rt.owners.get_mut(keeper)?.children.push(self);
            // The parent's disposal has marked them when it waits for the current work.
            let mut kept = vec![self];
            while let Some(owner) = kept.pop() {
                if let Some(scope) = rt.owners.get_mut(owner) {
                    scope.closing = false;
                    kept.extend(scope.children.iter().copied());
                }
            }
            Some(())
        })?;
        self.resume();
        Some(())
    }

    /// An owner that the runtime disposes, with `parent` for lookups. `None` during shutdown.
    pub(crate) fn kept(parent: Option<Owner>) -> Option<Owner> {
        let keeper = Self::keeper()?;
        let owner = Self::new(Some(keeper));
        with_runtime(|rt| {
            let window = parent
                .and_then(|parent| rt.owners.get(parent))
                .map(|parent| parent.window.clone());
            let scope = rt.owners.get_mut(owner).expect("it was just created");
            scope.keeper = Some(keeper);
            scope.parent = parent;
            if let Some(window) = window {
                scope.window = window;
            }
        });
        Some(owner)
    }

    fn keeper() -> Option<Owner> {
        if with_runtime(|rt| rt.shutting_down) {
            return None;
        }
        Some(Self::service()).filter(|service| service.is_alive())
    }

    /// Takes over a node, which is then freed with `self`. Returns the owner it had.
    pub(crate) fn adopt(self, node: NodeId) -> Option<Owner> {
        with_runtime(|rt| {
            let before = std::mem::replace(&mut rt.nodes.get_mut(node)?.owner, self);
            if let Some(scope) = rt.owners.get_mut(before) {
                scope.nodes.retain(|other| *other != node);
            }
            rt.owners.get_mut(self)?.nodes.push(node);
            Some(before)
        })
    }

    /// Runs `f` after the cleanups that exist and before the nodes are freed. `false` when
    /// `self` is gone.
    pub(crate) fn on_last_cleanup(self, f: impl FnOnce() + 'static) -> bool {
        with_runtime(|rt| match rt.owners.get_mut(self) {
            Some(scope) => {
                scope.cleanups.insert(0, Box::new(f));
                true
            }
            None => false,
        })
    }

    /// Whether this owner still accepts new work.
    #[doc(hidden)]
    pub fn is_alive(self) -> bool {
        with_runtime(|rt| rt.owners.get(self).is_some_and(|scope| !scope.closing))
    }

    /// Dispose `self`, freeing all its descendants, nodes, and
    /// running its cleanup callbacks.
    ///
    /// Recursive — disposes children first, then this owner. Safe
    /// to call even if the owner has already been disposed (no-op).
    pub fn dispose(self) {
        let drain = with_runtime(|rt| {
            if rt.owners.get(self).is_none_or(|scope| scope.closing) {
                return false;
            }
            let mut pending = vec![self];
            while let Some(owner) = pending.pop() {
                if let Some(scope) = rt.owners.get_mut(owner) {
                    scope.closing = true;
                    pending.extend(scope.children.iter().copied());
                }
            }
            rt.disposing.push(self);
            rt.execution_depth == 0
        });
        if drain {
            Self::drain_disposals();
        }
    }

    pub(crate) fn drain_disposals() {
        loop {
            let owners = with_runtime(|rt| std::mem::take(&mut rt.disposing));
            if owners.is_empty() {
                break;
            }
            for owner in owners {
                let report_to = with_runtime(|rt| rt.owners.get(owner).and_then(|o| o.parent));
                owner.dispose_now(report_to);
            }
        }
    }

    /// `report_to` is the live owner above the disposed subtree; the
    /// subtree's own scopes are removed before their cleanups run.
    fn dispose_now(self, report_to: Option<Owner>) {
        // Everything is pulled out under a short borrow rather than
        // held across the recursion — deeper levels re-enter the
        // runtime.
        let children;
        let nodes;
        let cleanups;
        let keeper;
        let mount_fn;
        let elements;
        let registrations;
        let window;
        {
            let removed = with_runtime(|rt| rt.owners.remove(self));
            let Some(o) = removed else { return };
            window = o.window;
            children = o.children;
            nodes = o.nodes;
            cleanups = o.cleanups;
            keeper = o.keeper.or(o.parent);
            mount_fn = o.mount_fn;
            elements = o.elements;
            registrations = o.registrations;
        }

        // A component owner must leave the hot-reload registry, or
        // `owners_for_fn` hands remount logic a dangling Owner.
        if let Some(fp) = mount_fn {
            with_runtime(|rt| {
                if let Some(list) = rt.component_owners.get_mut(&fp) {
                    list.retain(|o| *o != self);
                    if list.is_empty() {
                        rt.component_owners.remove(&fp);
                    }
                }
            });

            // Likewise its remountable MountSites: an orphan site
            // survives cascading disposal and the next
            // `remount_components_for` then operates on freed parent /
            // body_root handles.
            //
            // `site.owner` is `None` *during* a remount (the
            // take-then-reinstall window in `remount_one`), so this
            // scan can't evict a site that is mid-flight.
            let stale = with_runtime(|rt| {
                let stale: Vec<super::component::MountId> = rt
                    .mount_sites
                    .iter()
                    .filter_map(|(id, site)| {
                        if site.owner == Some(self) {
                            Some(*id)
                        } else {
                            None
                        }
                    })
                    .collect();
                for id in &stale {
                    rt.mount_sites.remove(id);
                    if let Some(list) = rt.fn_ptr_mounts.get_mut(&fp) {
                        list.retain(|m| m != id);
                        if list.is_empty() {
                            rt.fn_ptr_mounts.remove(&fp);
                        }
                    }
                }
                stale
            });
            // Element ids are reused, so a pending entry must not outlive its site.
            super::component::forget_pending_mounts(&stale);
        }

        if let Some(keeper) = keeper {
            with_runtime(|rt| rt.forget_child(keeper, self));
        }

        for child in children {
            child.dispose_now(report_to);
        }

        let _window = Entered::new(|rt| rt.enter_window(&window));

        // Cleanups run before this owner's nodes are freed, so an
        // `on_cleanup` can still read and write the signals it closed
        // over (what Solid / Leptos / React all allow). Children are
        // already disposed above, so a *child's* signal still reads as
        // gone. LIFO, and with no runtime borrow held — a cleanup may
        // re-enter the runtime.
        for (_, cancel) in registrations {
            cancel();
        }

        // Caught one by one so a failing cleanup neither skips the rest
        // nor, during an unwind's `drain_disposals`, double-panics.
        for cleanup in cleanups.into_iter().rev() {
            super::error::catch(report_to, super::error::ErrorPhase::Cleanup, cleanup);
        }

        // Freeing a node also detaches it from every subscriber list
        // it was on, so no live node notifies a freed slot later.
        // Arc-signal back-refs are collected here and unsubscribed
        // below, outside the borrow — those callees re-enter the
        // runtime.
        let mut removed_nodes = Vec::new();
        let arc_unsubscribes: Vec<(Rc<dyn super::runtime::ArcSubscription>, NodeId)> =
            with_runtime(|rt| {
                let mut out: Vec<(Rc<dyn super::runtime::ArcSubscription>, NodeId)> = Vec::new();
                for node_id in &nodes {
                    // A cleanup can have moved it with `adopt`.
                    if rt.nodes.get(*node_id).is_none_or(|node| node.owner != self) {
                        continue;
                    }
                    let mut node = rt.nodes.remove(*node_id).expect("it was just there");
                    for source in std::mem::take(&mut node.sources) {
                        if let Some(src_node) = rt.nodes.get_mut(source) {
                            src_node.subscribers.remove(node_id);
                        }
                    }
                    // A signal this owner held may have been read by an
                    // outer effect, so clear the reverse edge too.
                    for sub in std::mem::take(&mut node.subscribers) {
                        if let Some(sub_node) = rt.nodes.get_mut(sub) {
                            sub_node.sources.remove(node_id);
                        }
                    }
                    for arc_src in std::mem::take(&mut node.arc_sources) {
                        out.push((arc_src, *node_id));
                    }
                    removed_nodes.push(node);
                }
                // A scheduled node left in these queues would be re-run
                // from its freed slot on the next flush / resume.
                rt.pending.retain(|n| !nodes.contains(n));
                rt.deferred.retain(|n| !nodes.contains(n));
                out
            });

        // An Arc-backed signal outlives its subscribers, so pruning
        // here is what keeps its list from accumulating dead
        // `NodeId`s across transient subscribers.
        drop(removed_nodes);
        for (arc_src, subscriber) in arc_unsubscribes {
            arc_src.unsubscribe(subscriber);
        }

        // Element release comes after the child recursion so the
        // renderer sees children released before their parents, and
        // runs with no runtime borrow held so a renderer may call back
        // into the reactive system.
        for handle in elements {
            crate::view::release_element(handle);
        }
    }

    /// Pause `self` (and its descendants): effects and computeds
    /// whose scope is the paused subtree skip flush. Their
    /// scheduled re-runs land on the runtime's `deferred` list
    /// until [`Owner::resume`] drains them back.
    ///
    /// Idempotent — pausing an already-paused owner is a no-op.
    /// The cascade walks the children tree breadth-first; new
    /// descendants created while paused inherit the flag via
    /// [`Owner::new`].
    ///
    /// Used by `StackLayout` to freeze back-stack entries that are
    /// mounted-but-off-screen, matching iOS
    /// `UINavigationController` / Android Fragment back-stack
    /// semantics: state survives but no CPU is spent on
    /// signal-driven re-renders behind the top route.
    pub fn pause(self) {
        with_runtime(|rt| {
            let mut stack = vec![self];
            while let Some(id) = stack.pop() {
                let Some(o) = rt.owners.get_mut(id) else {
                    continue;
                };
                if o.paused {
                    continue;
                }
                o.paused = true;
                stack.extend(o.children.iter().copied());
            }
        });
    }

    /// Resume `self` (and its descendants): clear the paused flag
    /// and move any of its deferred effects back onto the pending
    /// queue so they fire on the next flush.
    ///
    /// Idempotent. Re-queues every deferred node whose owner is no longer paused —
    /// including descendants resumed by this cascade, and any
    /// deferred node whose owner happens to have been unpaused by
    /// an earlier call.
    pub fn resume(self) {
        let any_resumed = with_runtime(|rt| {
            let mut stack = vec![self];
            let mut any = false;
            while let Some(id) = stack.pop() {
                let Some(o) = rt.owners.get_mut(id) else {
                    continue;
                };
                if !o.paused {
                    continue;
                }
                o.paused = false;
                any = true;
                stack.extend(o.children.iter().copied());
            }
            if !any {
                return false;
            }
            // Nodes disposed while their owner was paused are still
            // listed here; they get dropped rather than re-queued.
            let deferred = std::mem::take(&mut rt.deferred);
            for node in deferred {
                let still_paused = rt
                    .nodes
                    .get(node)
                    .and_then(|n| rt.owners.get(n.owner))
                    .map(|o| o.paused);
                match still_paused {
                    Some(false) => {
                        if !rt.pending.contains(&node) {
                            rt.pending.push(node);
                        }
                    }
                    Some(true) => rt.deferred.push(node),
                    None => {} // node or owner is gone; drop silently
                }
            }
            true
        });
        if any_resumed {
            crate::runtime_wake::wake_runtime();
        }
    }

    /// Whether `self` is currently paused. Mainly for tests;
    /// production code should drive pause / resume from the
    /// lifecycle layer and not branch on the flag directly.
    pub fn is_paused(self) -> bool {
        with_runtime(|rt| rt.owners.get(self).map(|o| o.paused).unwrap_or(false))
    }

    /// The owner currently at the top of the scope stack, if any —
    /// the scope that new signals, effects, and cleanups would
    /// register against. Lets registries capture the scope of the
    /// code that called them (see `whisker-driver`'s `back` module).
    pub fn current() -> Option<Owner> {
        with_runtime(|rt| rt.current_owner())
    }
}

/// Register a callback to run when the current owner is disposed.
/// Calls accumulate in LIFO order, mirroring Solid / Leptos
/// `onCleanup` semantics.
///
/// No-op (with a warning in `debug`) if there is no current owner.
///
/// Kept as a free function (not a method on [`Owner`]) because it
/// operates on whatever owner happens to be at the top of the
/// runtime's owner stack — the caller can't sensibly name it.
pub fn on_cleanup(f: impl FnOnce() + 'static) {
    let registered = with_runtime(|rt| {
        let Some(owner_id) = rt.current_owner() else {
            return false;
        };
        if let Some(scope) = rt.owners.get_mut(owner_id) {
            scope.cleanups.push(Box::new(f));
            return true;
        }
        false
    });
    if !registered {
        debug_assert!(
            false,
            "on_cleanup called outside any owner — registration ignored"
        );
    }
}
