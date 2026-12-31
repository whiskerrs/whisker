//! What each window has for itself inside the one runtime they share.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::SurfaceRuntime;
use crate::anim_hook::AnimationState;
use crate::reactive::runtime::ReactiveRuntime;
use crate::reactive::{Owner, with_runtime};
use crate::runtime_local::Locals;
use crate::runtime_wake::RuntimeWakeHandle;
use crate::view::Element;
use crate::view::renderer::{DynRenderer, ViewOperation};

/// One window, or the place outside every window, where the contents of `runtime_local!` live.
pub(crate) struct Window {
    /// 0 outside every window.
    pub(crate) id: u64,
    closed: Cell<bool>,
    surface: Option<SurfaceRuntime>,
    wake: Option<RuntimeWakeHandle>,
    /// What the Host knows the window by, or null.
    pub(crate) host: Cell<*mut c_void>,
    /// Whether renderer calls are free to change the surface without opening a batch.
    in_turn: Cell<bool>,
    pub(crate) renderer: RefCell<Option<Rc<dyn DynRenderer>>>,
    pub(crate) operations: RefCell<Vec<ViewOperation>>,
    pub(crate) animation: RefCell<AnimationState>,
    pub(crate) locals: RefCell<Locals>,
    /// The parent of the values in `locals`.
    pub(crate) owner: Cell<Option<Owner>>,
}

impl Window {
    pub(crate) fn outside() -> Rc<Self> {
        Rc::new(Self {
            id: 0,
            closed: Cell::new(false),
            surface: None,
            wake: None,
            host: Cell::new(std::ptr::null_mut()),
            in_turn: Cell::new(false),
            renderer: RefCell::default(),
            operations: RefCell::default(),
            animation: RefCell::new(AnimationState::new()),
            locals: RefCell::default(),
            owner: Cell::new(None),
        })
    }

    pub(crate) fn open(id: u64, surface: SurfaceRuntime, wake: RuntimeWakeHandle) -> Rc<Self> {
        Rc::new(Self {
            id,
            wake: Some(wake),
            renderer: RefCell::new(Some(surface.renderer().into())),
            surface: Some(surface),
            ..Rc::into_inner(Self::outside()).expect("it was just created")
        })
    }

    /// The window that the code running now belongs to.
    pub(crate) fn current() -> Rc<Self> {
        with_runtime(|rt| rt.window.clone())
    }

    pub(crate) fn is_outside(&self) -> bool {
        self.id == 0
    }

    /// Runs `f` as code of this window.
    pub(crate) fn run<R>(self: &Rc<Self>, f: impl FnOnce() -> R) -> R {
        let _entered = Entered::new(|rt| rt.enter_window(self));
        f()
    }

    /// Runs `f` as the work that the Host gave to this window. `f` batches its changes itself.
    pub(crate) fn run_turn<R>(self: &Rc<Self>, f: impl FnOnce() -> R) -> R {
        struct Turn<'a>(&'a Window, bool);
        impl Drop for Turn<'_> {
            fn drop(&mut self) {
                self.0.in_turn.set(self.1);
            }
        }
        let _turn = Turn(self, self.in_turn.replace(true));
        self.run(f)
    }

    /// Called before each change of the scene. The first change that the turn of another window
    /// makes here opens a batch, which [`finish_changes`] ends.
    pub(crate) fn before_change(self: &Rc<Self>) {
        if self.in_turn.get() {
            return;
        }
        let Some(surface) = &self.surface else {
            return;
        };
        self.in_turn.set(true);
        surface.begin_mutation_batch();
        with_runtime(|rt| rt.changed_windows.push(self.clone()));
    }

    /// Asks the Host for a frame of this window.
    pub(crate) fn wake(&self) {
        match &self.wake {
            Some(wake) => wake.wake(),
            None => crate::runtime_wake::wake_runtime(),
        }
    }
}

impl ReactiveRuntime {
    /// Makes `window` the current one and returns the one before, unless it already was.
    pub(crate) fn enter_window(&mut self, window: &Rc<Window>) -> Option<Rc<Window>> {
        if Rc::ptr_eq(window, &self.window) {
            return None;
        }
        let window = if window.closed.get() {
            &self.outside
        } else {
            window
        };
        Some(std::mem::replace(&mut self.window, window.clone()))
    }

    pub(crate) fn enter_window_of(&mut self, owner: Owner) -> Option<Rc<Window>> {
        let window = &self.owners.get(owner)?.window;
        if Rc::ptr_eq(window, &self.window) {
            return None;
        }
        let window = window.clone();
        self.enter_window(&window)
    }
}

/// Goes back to the window before when dropped.
pub(crate) struct Entered(Option<Rc<Window>>);

impl Entered {
    pub(crate) fn new(enter: impl FnOnce(&mut ReactiveRuntime) -> Option<Rc<Window>>) -> Self {
        Self(with_runtime(enter))
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            with_runtime(|rt| rt.window = before);
        }
    }
}

/// What the Host knows the current window by. Null outside every window, and once the Host has
/// closed the window.
#[doc(hidden)]
pub fn window_host() -> *mut c_void {
    Window::current().host.get()
}

/// A number for one more window. Above 0, and never given out twice in a process.
pub(crate) fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

pub(crate) fn is_open(id: u64) -> bool {
    with_runtime(|rt| rt.windows.iter().any(|window| window.id == id))
}

/// What the Host knows an open window by, or null.
pub(crate) fn host_of(id: u64) -> *mut c_void {
    with_runtime(|rt| {
        let window = rt.windows.iter().find(|window| window.id == id);
        window.map_or(std::ptr::null_mut(), |window| window.host.get())
    })
}

/// Runs `f` as code outside every window.
pub(crate) fn run_outside<R>(f: impl FnOnce() -> R) -> R {
    let _entered = Entered::new(|rt| {
        let outside = rt.outside.clone();
        rt.enter_window(&outside)
    });
    f()
}

/// Shows what [`Window::before_change`] began, and asks the Hosts of those windows for a frame.
pub(crate) fn finish_changes() {
    for window in with_runtime(|rt| std::mem::take(&mut rt.changed_windows)) {
        window.in_turn.set(false);
        if window.closed.get() {
            continue;
        }
        if let Some(surface) = &window.surface
            && let Err(error) = surface.finish_mutation_batch()
        {
            surface.defer_binding_error(error);
        }
        window.wake();
    }
}

/// Asks the Hosts of all windows for a frame.
pub(crate) fn wake_all() {
    let windows = with_runtime(|rt| rt.windows.clone());
    if windows.is_empty() {
        crate::runtime_wake::wake_runtime();
    }
    for window in windows {
        window.wake();
    }
}

/// Adds a window to the entered runtime.
pub(crate) fn add(window: &Rc<Window>) {
    with_runtime(|rt| rt.windows.push(window.clone()));
}

/// Cleans up everything that belongs to `window`: its components, what [`Owner::detached_root`]
/// made there, and then the values of `window_local!`, newest first.
pub(crate) fn close(window: &Rc<Window>) {
    if window.closed.get() {
        return;
    }
    window.run_turn(|| {
        dispose_roots(window);
        dispose_locals(window);
    });
    window.closed.set(true);
    window.renderer.take();
    with_runtime(|rt| rt.windows.retain(|other| !Rc::ptr_eq(other, window)));
}

/// Cleans up what is left when the runtime ends.
pub(crate) fn shut_down() {
    for window in with_runtime(|rt| rt.windows.clone()) {
        close(&window);
    }
    let outside = with_runtime(|rt| rt.outside.clone());
    outside.run(|| {
        dispose_roots(&outside);
        crate::task::clear();
        dispose_locals(&outside);
    });
}

fn dispose_roots(window: &Rc<Window>) {
    let roots: Vec<Owner> = with_runtime(|rt| {
        rt.owners
            .iter()
            .filter(|(owner, scope)| {
                scope.parent.is_none()
                    && scope.keeper.is_none()
                    && Rc::ptr_eq(&scope.window, window)
                    && Some(*owner) != window.owner.get()
            })
            .map(|(owner, _)| owner)
            .collect()
    });
    for root in roots {
        root.dispose();
    }
}

fn dispose_locals(window: &Rc<Window>) {
    crate::runtime_local::dispose_values(window);
    if let Some(owner) = window.owner.get() {
        owner.dispose();
    }
    drop(window.locals.take());
    drop(window.animation.replace(AnimationState::new()));
}

const BLOCK: u32 = 1 << 12;

thread_local! {
    /// The window of each run of [`BLOCK`] element ids. Ids are never given out twice, so that an
    /// element of one window cannot be taken for one of another.
    static ELEMENT_BLOCKS: RefCell<HashMap<u32, Weak<Window>>> = RefCell::default();
    static NEXT_BLOCK: Cell<u32> = const { Cell::new(0) };
}

/// The id after `last` for an element made in the current window. `None` when none is left.
pub(crate) fn next_element_id(last: Option<u32>) -> Option<u32> {
    if let Some(next) = last.map(|last| last + 1)
        && !next.is_multiple_of(BLOCK)
    {
        return Some(next);
    }
    let block = NEXT_BLOCK.get();
    let first = block * BLOCK;
    if first >= crate::view::renderer::PHANTOM_BASE {
        return None;
    }
    NEXT_BLOCK.set(block + 1);
    let window = Rc::downgrade(&Window::current());
    ELEMENT_BLOCKS.with_borrow_mut(|blocks| {
        blocks.retain(|_, window| window.strong_count() > 0);
        blocks.insert(block, window);
    });
    Some(first)
}

/// The window that `element` is in, or the current one for an element without a window.
pub(crate) fn of(element: Element) -> Rc<Window> {
    ELEMENT_BLOCKS
        .with_borrow(|blocks| blocks.get(&(element.id() / BLOCK))?.upgrade())
        .filter(|window| !window.is_outside())
        .unwrap_or_else(Window::current)
}
