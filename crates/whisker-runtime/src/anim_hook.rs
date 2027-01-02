//! Frame-driving hook for the continuous animation engine.
//!
//! The animation engine (`whisker-animation`) is a *separate* crate
//! that depends on this one — so this runtime crate cannot name its
//! `AnimationScheduler` directly (that would be a dependency cycle).
//! Instead the runtime exposes a tiny inversion-of-control surface:
//!
//! - The engine registers a **per-frame step callback** via
//!   [`Frames::set_step_callback`]. The callback advances every active
//!   controller by the elapsed wall-clock time and returns whether
//!   *any* controller is still animating.
//! - Each frame, the driver's `tick_frame` calls [`step`], which
//!   invokes the registered callback and latches its "still animating"
//!   result into a flag.
//! - [`is_animating`] reports that flag. The reactive scheduler's
//!   [`has_pending_work`](crate::reactive::has_pending_work) ORs it in,
//!   so the host keeps its vsync loop running while an animation is in
//!   flight and releases it the moment the last controller finishes —
//!   matching the runtime's level-triggered idle model.
//!
//! This keeps the runtime ignorant of *how* animation works (curves,
//! tweens, springs) while still owning the one thing only it can own:
//! the decision to keep ticking. Engine logic, types, and tests all
//! live in `whisker-animation`.
//!
//! Each window has its own animations, which advance with its frames. Those made outside every
//! window, for example in `runtime_local!`, advance with the frames of any window.

use std::rc::{Rc, Weak};

use crate::window::Window;

/// Signature of the engine's per-frame advance callback.
///
/// Receives the current monotonic timestamp in **milliseconds**
/// (injectable for tests; the driver feeds it a real monotonic clock).
/// Returns `true` if at least one controller is still animating after
/// this step — i.e. the host should schedule another frame.
pub type StepCallback = Box<dyn FnMut(f64) -> bool>;

pub(crate) struct AnimationState {
    step: Option<StepCallback>,
    animating: bool,
}

impl AnimationState {
    pub(crate) const fn new() -> Self {
        Self {
            step: None,
            animating: false,
        }
    }
}

/// The frames that the code running now is shown by.
#[derive(Clone)]
pub struct Frames(Weak<Window>);

impl Frames {
    /// Those of the current window.
    pub fn current() -> Self {
        Self(Rc::downgrade(&Window::current()))
    }

    /// Registers the engine's per-frame step callback, replacing any previous one.
    pub fn set_step_callback(&self, callback: StepCallback) {
        if let Some(window) = self.0.upgrade() {
            window.animation.borrow_mut().step = Some(callback);
        }
    }

    /// Directly sets the animating flag. The engine calls this when a
    /// controller is registered *between* frames (e.g. `forward()` from an
    /// event handler) so `has_pending_work()` reports busy immediately —
    /// before the next `step` has run.
    pub fn mark_animating(&self, active: bool) {
        if let Some(window) = self.0.upgrade() {
            window.animation.borrow_mut().animating = active;
        }
    }

    /// Asks the Host for a frame.
    pub fn wake(&self) {
        let Some(window) = self.0.upgrade() else {
            return;
        };
        if window.is_outside() {
            crate::window::wake_all();
        } else {
            window.wake();
        }
    }
}

/// Advance the animation engine by one frame at monotonic time
/// `now_ms` (milliseconds). Invokes the registered step callback (if
/// any) and latches whether anything is still animating.
///
/// Called once per frame from the driver's `tick_frame`. A no-op (and
/// clears the animating flag) when no engine is registered.
pub fn step(now_ms: f64) {
    step_window(&Window::current(), now_ms);
    let outside =
        crate::reactive::with_runtime(|rt| (!rt.window.is_outside()).then(|| rt.outside.clone()));
    if let Some(outside) = outside {
        step_window(&outside, now_ms);
    }
}

fn step_window(window: &Window, now_ms: f64) {
    // Take the callback out of the cell so the engine body — which may
    // re-enter the runtime to write signals — never runs while we hold
    // the borrow. Mirrors the scheduler's compute-Rc pattern.
    let callback = window.animation.borrow_mut().step.take();
    let Some(mut callback) = callback else {
        window.animation.borrow_mut().animating = false;
        return;
    };
    let still = callback(now_ms);
    let mut animation = window.animation.borrow_mut();
    animation.step = Some(callback);
    animation.animating = still;
}

/// Whether any controller that the frames of the current window advance was still animating as of
/// the last [`step`].
///
/// `has_pending_work()` ORs this in so the host keeps ticking while an
/// animation is in flight.
pub fn is_animating() -> bool {
    crate::reactive::with_runtime(|rt| {
        rt.window.animation.borrow().animating || rt.outside.animation.borrow().animating
    })
}

/// (Test only) clear the registered callback and animating flag.
#[doc(hidden)]
pub fn __reset_for_tests() {
    *Window::current().animation.borrow_mut() = AnimationState::new();
}
