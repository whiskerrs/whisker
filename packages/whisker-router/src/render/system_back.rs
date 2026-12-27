//! Android's system back: the button, and the gesture with its preview.

use std::sync::atomic::{AtomicBool, Ordering};

use whisker::runtime::reactive::{effect, on_mount};
use whisker::{ModuleError, RwSignal, computed};

use crate::core::RouteState;
use crate::render::handle::{RouterHandle, StackBridge, use_navigator};
use crate::render::platform_navigation::{begin, scrub, settle};
use crate::render::transition::{self, SwipeEdge};

/// Where a back gesture came from.
#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackEdge {
    Left,
    Right,
    /// The button was pressed, which has no preview.
    Button,
}

#[whisker::module]
pub(crate) struct SystemBack {
    /// The screens the current gesture moves.
    gesture: RwSignal<Option<StackBridge>>,
}

#[whisker::methods(SystemBack)]
pub(crate) trait SystemBackSpec {
    fn new() -> Result<Self, ModuleError>;
    /// While disabled, Android handles back itself and leaves the app.
    fn set_enabled(&self, enabled: bool);
    /// The radius of the display's corners in dp, or `None` before there is an Activity.
    fn corner_radius(&self) -> Result<Option<f64>, ModuleError>;
    fn exit_app(&self);
}

#[whisker::handlers]
impl SystemBack {
    fn on_start(&self, edge: BackEdge) {
        self.read_corner_radius();
        self.gesture.set(match edge {
            BackEdge::Left => begin(&use_navigator(), SwipeEdge::Left),
            BackEdge::Right => begin(&use_navigator(), SwipeEdge::Right),
            BackEdge::Button => None,
        });
    }

    /// `progress` goes from 0 to 1. `touch_y` is a fraction of the screen's height.
    fn on_progress(&self, progress: f64, touch_y: f64) {
        self.gesture.with_untracked(|gesture| {
            let Some(bridge) = gesture else { return };
            transition::set_gesture_pivot_y(touch_y as f32);
            // The gesture moves only the preview. `settle` runs the rest of the transition.
            let progress = (progress as f32).clamp(0.0, 1.0);
            scrub(bridge, progress * (1.0 - transition::PB_PREVIEW_SPLIT));
        });
    }

    fn on_cancel(&self) {
        if let Some(bridge) = self.take_gesture() {
            settle(&use_navigator(), &bridge, false, None);
        }
    }

    fn on_commit(&self) {
        let nav = use_navigator();
        match self.take_gesture() {
            Some(bridge) => settle(&nav, &bridge, true, None),
            None if whisker::back::dispatch() => {}
            None => {
                let _ = nav.back();
            }
        }
    }
}

impl SystemBack {
    fn take_gesture(&self) -> Option<StackBridge> {
        let gesture = self.gesture.get();
        self.gesture.set(None);
        gesture
    }

    fn read_corner_radius(&self) {
        static KNOWN: AtomicBool = AtomicBool::new(false);
        if KNOWN.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(Some(radius)) = self.corner_radius() {
            transition::set_device_corner_radius(radius as f32);
            KNOWN.store(true, Ordering::Relaxed);
        }
    }
}

/// Connects the system back to `nav`, which the calling component's context provides.
pub(super) fn install(nav: RouterHandle) {
    let back = match SystemBack::new() {
        Ok(back) => back,
        Err(ModuleError::Unavailable) => return,
        Err(error) => panic!("the system back could not be observed: {error}"),
    };
    on_mount(move || back.read_corner_radius());
    whisker::back::set_exit_impl(move || back.exit_app());

    // Read from the state, because a `Stack` registers its bridge only after the state changed.
    let enabled = computed(move || {
        let state = nav.state().get();
        let can_pop = state
            .active_chain()
            .iter()
            .any(|node| matches!(node, RouteState::Stack(stack) if stack.history.len() > 1));
        // The screen a pop reveals stays paused until the pop settles, so paused handlers count.
        can_pop || whisker::back::has_any_handler()
    });
    effect(move || back.set_enabled(enabled.get()));
}
