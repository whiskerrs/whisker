//! Core data structures for the reactive runtime.
//!
//! The runtime is a single thread-local `ReactiveRuntime` holding two
//! generational slot maps (`owners` and `nodes`) plus a bit of
//! transient bookkeeping for the currently-running effect and the
//! pending-effects queue.
//!
//! All public reactive primitives (`ReadSignal`, `WriteSignal`,
//! `RwSignal`) are `Copy` newtypes around a `NodeId`. They look their
//! value up through the runtime on every operation. Cloning a handle
//! is just an integer copy; the lifetime of the underlying state is
//! bounded by the owning [`Scope`] (looked up via its [`Owner`] handle),
//! not by the handle. `computed()` returns a `ReadSignal<T>` that happens
//! to be backed by a `NodeData::Computed` node — externally
//! indistinguishable from a primitive signal.
//!
//! This module defines the types only. The thread-local instance and
//! the orchestration logic live in `mod.rs` and the sibling files.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use slotmap::{SlotMap, new_key_type};

use crate::window::Window;

new_key_type! {
    struct OwnerKey;

    /// Identifier for a [`ReactiveNode`] slot. Generational like
    /// [`Owner`].
    pub struct NodeId;
}

/// Handle to a scope of the reactive tree. Disposing the scope
/// invalidates every copy of its handle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Owner(OwnerKey);

/// The scopes, by their [`Owner`].
#[derive(Default)]
pub struct Owners(SlotMap<OwnerKey, Scope>);

impl Owners {
    pub fn insert(&mut self, scope: Scope) -> Owner {
        Owner(self.0.insert(scope))
    }

    pub fn get(&self, owner: Owner) -> Option<&Scope> {
        self.0.get(owner.0)
    }

    pub fn get_mut(&mut self, owner: Owner) -> Option<&mut Scope> {
        self.0.get_mut(owner.0)
    }

    pub fn remove(&mut self, owner: Owner) -> Option<Scope> {
        self.0.remove(owner.0)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Owner, &Scope)> {
        self.0.iter().map(|(key, scope)| (Owner(key), scope))
    }
}

/// The mutable payload of a [`ReactiveNode`]. Signals carry a value,
/// effects carry a compute closure, computed values carry both.
///
/// The compute closure is wrapped in `Rc<RefCell<…>>` so the
/// scheduler can grab a clone of the handle before invoking it,
/// keeping the runtime borrow short-lived. User code inside the
/// closure can then re-borrow the runtime freely.
pub enum NodeData {
    Signal {
        value: Rc<RefCell<dyn Any>>,
    },
    Effect {
        compute: Rc<RefCell<dyn FnMut()>>,
    },
    Computed {
        value: Rc<RefCell<dyn Any>>,
        compute: Rc<RefCell<dyn FnMut()>>,
    },
}

impl NodeData {
    /// Borrow the stored value if this node carries one. `None` for
    /// pure effects (which have no observable value).
    pub fn value(&self) -> Option<&Rc<RefCell<dyn Any>>> {
        match self {
            NodeData::Signal { value } => Some(value),
            NodeData::Computed { value, .. } => Some(value),
            NodeData::Effect { .. } => None,
        }
    }
}

/// One node in the reactive graph.
///
/// `sources` records what this node read in its last run (downstream
/// dependencies); `subscribers` records who reads us. Both sets are
/// kept in sync by the effect/computed runner — on each re-run, the runner
/// re-derives `sources` by tracking signal reads during the closure,
/// then sets `subscribers` on the new sources symmetrically.
///
/// `arc_sources` is the equivalent for `ArcSignal`-family reads: Arc-
/// backed signals don't live in the arena, so they can't be referenced
/// by `NodeId`. Instead, each Arc signal whose value this node read
/// hands the node a `Rc<dyn ArcSubscription>` clone of its inner; on
/// re-run / disposal, the node iterates this list to tell each signal
/// "drop me from your subscriber list" via [`ArcSubscription::unsubscribe`].
/// The signal itself stays alive (Arc refcount) regardless.
pub struct ReactiveNode {
    pub owner: Owner,
    pub data: NodeData,
    pub sources: HashSet<NodeId>,
    pub subscribers: HashSet<NodeId>,
    pub arc_sources: Vec<Rc<dyn ArcSubscription>>,
}

/// Cleanup interface that Arc-backed signals expose so the scheduler
/// and owner-disposal code can detach a node from a signal's subscriber
/// list without knowing the signal's concrete type.
///
/// The signal owns a `Vec<NodeId>` of subscribers; when a node either
/// (a) re-runs and rebuilds its source set or (b) gets disposed with
/// its owner, the runtime walks the node's `arc_sources` and calls
/// `unsubscribe(node_id)` on each so the signal's bookkeeping stays in
/// sync. The signal's value lives on as long as someone holds an Arc
/// to it — disposal here only severs the back-reference.
pub trait ArcSubscription {
    /// Drop `subscriber` from this signal's subscriber list. No-op if
    /// it was never present (e.g. already pruned by an earlier
    /// `notify`).
    fn unsubscribe(&self, subscriber: NodeId);
}

/// A scope record in the reactive tree. Created when a component
/// mounts, disposed when the component unmounts. Tracks the reactive
/// nodes allocated inside it (so they can be freed on disposal) and
/// the child scopes (so disposal cascades).
///
/// The public-facing API surface is the [`Owner`]
/// handle; `Scope` is the data record that
/// handle dereferences to via the runtime's `owners`. Users
/// (and even framework extension authors) never name `Scope`
/// directly.
///
/// `contexts` is the per-scope context bag for `provide_context` /
/// `use_context`. `cleanups` is the LIFO callback queue from
/// `on_cleanup`.
pub struct Scope {
    /// The one that code of this scope runs in, also during the work of another window.
    pub(crate) window: Rc<Window>,
    pub(crate) closing: bool,
    pub(crate) registrations: SlotMap<slotmap::DefaultKey, Box<dyn FnOnce()>>,
    pub parent: Option<Owner>,
    /// Disposes this scope instead of `parent`, which then serves only for lookups.
    pub(crate) keeper: Option<Owner>,
    pub children: Vec<Owner>,
    pub nodes: Vec<NodeId>,
    // `Rc` (not `Box`) so `with_context` can clone the handle out under
    // a short borrow and invoke the user closure with the runtime
    // released — the closure may re-enter, and the value must survive
    // the closure re-providing the same type mid-call.
    pub contexts: HashMap<TypeId, Rc<dyn Any>>,
    pub cleanups: Vec<Box<dyn FnOnce()>>,
    /// Function-pointer fingerprint of the component fn that created
    /// this scope, mapping subsecond-patched fn pointers back to live
    /// owners on hot reload. `None` for non-component scopes (the
    /// root, or manually-created scopes in tests).
    pub mount_fn: Option<*const ()>,
    /// Element handles created via `view::create_element` while this
    /// scope was at the top of the owner stack. Released through
    /// `view::release_element` on disposal, so the renderer's element
    /// map doesn't accumulate dangling native pointers across `<Show>`
    /// flips, `<For>` item removals, and per-component remounts.
    pub elements: Vec<crate::view::Element>,
    /// When `true`, effects / computeds owned by this scope skip
    /// flush — they're deferred onto [`ReactiveRuntime::deferred`]
    /// until the owner is resumed.
    ///
    /// Cascades down the owner tree: `Owner::pause` / `Owner::resume`
    /// walk descendants and mirror the flag; new scopes inherit the
    /// parent's flag at `Owner::new` time. Used by `StackLayout`
    /// to freeze back-stack entries that are mounted-but-off-screen.
    pub paused: bool,
    /// Set by [`super::error::set_error_boundary`]: panics under this
    /// scope are delivered here instead of unwinding further.
    pub(crate) error_boundary: Option<super::error::BoundaryHandler>,
    pub(crate) hot_patch_reset: Option<Rc<dyn Fn()>>,
}

impl Scope {
    pub(crate) fn new(parent: Option<Owner>, window: Rc<Window>) -> Self {
        Self {
            window,
            parent,
            keeper: None,
            closing: false,
            registrations: SlotMap::new(),
            children: Vec::new(),
            nodes: Vec::new(),
            contexts: HashMap::new(),
            cleanups: Vec::new(),
            mount_fn: None,
            elements: Vec::new(),
            paused: false,
            error_boundary: None,
            hot_patch_reset: None,
        }
    }
}

/// The reactive runtime itself. One per thread (held in a
/// `thread_local!` slot in `mod.rs`).
///
/// All public reactive operations route through here. The pattern is
/// always:
///
/// 1. Open a short `with_borrow_mut` to read or mutate `owners` /
///    `nodes` / `current_*`.
/// 2. If user code needs to run (effect / computed closure), drop the
///    borrow first by cloning the necessary handles out, then call
///    the closure.
/// 3. Re-open a short borrow to restore book-keeping.
///
/// This keeps the `RefCell` borrow window narrow enough that user code
/// running inside a closure can re-enter the runtime (read signals,
/// write signals, register new effects) without panicking.
pub struct ReactiveRuntime {
    pub(crate) identity: Rc<()>,
    /// The window that the running code belongs to, or `outside`.
    pub(crate) window: Rc<Window>,
    pub(crate) outside: Rc<Window>,
    /// The open ones.
    pub(crate) windows: Vec<Rc<Window>>,
    /// Those whose scene the work of another window has changed.
    pub(crate) changed_windows: Vec<Rc<Window>>,
    pub(crate) execution_depth: usize,
    pub(crate) disposing: Vec<Owner>,
    pub(crate) shutting_down: bool,
    pub owners: Owners,
    pub nodes: SlotMap<NodeId, ReactiveNode>,
    /// Owner stack: the topmost is the "current" owner — new signals,
    /// effects, computed values, and lifecycle hooks register against it. Push
    /// when entering a `Owner::with` (or `#[component]`) scope, pop on
    /// exit.
    pub owner_stack: Vec<Owner>,
    /// The effect/computed currently being computed, if any. Signal reads
    /// inside this effect register a `sources`/`subscribers` link
    /// against it.
    pub current_tracker: Option<NodeId>,
    /// Queue of effect/computed nodes scheduled to re-run on the next flush.
    /// Populated by signal writes; drained by [`super::scheduler::flush`].
    pub pending: Vec<NodeId>,
    /// Nodes that were scheduled to run but whose owner is `paused`.
    /// Sit here until their owner is resumed; on resume, drain back
    /// into [`Self::pending`] so the deferred work fires. See
    /// `Owner::pause` / `Owner::resume` for the lifecycle.
    pub deferred: Vec<NodeId>,
    /// True while [`super::scheduler::flush`] is actively draining `pending`.
    /// Used to avoid recursive flushes (signal writes inside a running
    /// effect just enqueue; we keep draining the queue until empty
    /// rather than recursing).
    pub flushing: bool,
    /// Count of completed outermost flushes.
    pub flush_generation: u64,
    /// Component-fn-pointer → list of live owners that ran that fn.
    /// Populated by `register_component`; the hot-reload path reads it
    /// to find which owners to dispose when a fn body gets
    /// subsecond-patched.
    pub component_owners: HashMap<*const (), Vec<Owner>>,
    /// Side table of remountable component mount sites
    /// (`#[component]` with all-`Clone` props), keyed by a stable
    /// `MountId`. Hot-reload remount walks this table on every
    /// patch; ordinary `mount_component` (FnOnce body) does not
    /// register here.
    pub(crate) mount_sites: HashMap<super::component::MountId, super::component::MountSite>,
    /// Component-fn-pointer → list of remountable mount sites that
    /// ran that fn. Mirror of `component_owners` indexed by
    /// `MountId` instead of `Owner` so it survives the dispose +
    /// re-create cycle on each hot-reload remount (the owner is
    /// fresh every time, the mount id is stable).
    pub fn_ptr_mounts: HashMap<*const (), Vec<super::component::MountId>>,
    /// Monotonic counter for fresh `MountId`s.
    pub mount_id_counter: u64,
    /// Pending on_mount callbacks, in the order they were registered.
    /// Drained by [`super::flush_mounts`] once a component's view has
    /// been appended to its parent.
    pub pending_mounts: Vec<Box<dyn FnOnce()>>,
    /// Caught panics waiting for delivery to their boundary.
    pub(crate) failures: Vec<super::error::Failure>,
}

impl ReactiveRuntime {
    pub fn new() -> Self {
        let outside = Window::outside();
        Self {
            identity: Rc::new(()),
            window: outside.clone(),
            outside,
            windows: Vec::new(),
            changed_windows: Vec::new(),
            execution_depth: 0,
            disposing: Vec::new(),
            shutting_down: false,
            owners: Owners::default(),
            nodes: SlotMap::with_key(),
            owner_stack: Vec::new(),
            current_tracker: None,
            pending: Vec::new(),
            deferred: Vec::new(),
            flushing: false,
            flush_generation: 0,
            component_owners: HashMap::new(),
            pending_mounts: Vec::new(),
            mount_sites: HashMap::new(),
            fn_ptr_mounts: HashMap::new(),
            mount_id_counter: 0,
            failures: Vec::new(),
        }
    }

    /// Inserts a scope without a parent, which belongs to the current window.
    pub(crate) fn insert_root(&mut self) -> Owner {
        self.owners.insert(Scope::new(None, self.window.clone()))
    }

    pub(crate) fn forget_child(&mut self, parent: Owner, child: Owner) {
        if let Some(scope) = self.owners.get_mut(parent) {
            scope.children.retain(|other| *other != child);
        }
    }

    /// Current top-of-stack owner. `None` outside any owner scope (the
    /// pre-mount state, basically only relevant for tests).
    pub fn current_owner(&self) -> Option<Owner> {
        self.owner_stack.last().copied()
    }
}

impl Default for ReactiveRuntime {
    fn default() -> Self {
        Self::new()
    }
}
