//! The Host viewport as a reactive value.

use crate::reactive::{ReadSignal, RwSignal};
use whisker_style::StyleEnvironment;

/// The Host viewport in logical pixels, plus the physical pixels per logical pixel.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

crate::window_local! {
    static VIEWPORT: RwSignal<Viewport> = RwSignal::new(Viewport::default());
}

/// Reactive accessor for the viewport of the window that the caller belongs to.
///
/// The value changes when the Host resizes, for example on rotation.
///
/// # Panics
///
/// Outside a window, for example in a value of `runtime_local!`.
pub fn viewport() -> ReadSignal<Viewport> {
    VIEWPORT.with(|signal| signal.read_only())
}

pub(crate) fn publish(environment: StyleEnvironment) {
    let next = Viewport {
        width: environment.viewport_width(),
        height: environment.viewport_height(),
        scale: environment.scale_factor(),
    };
    VIEWPORT.with(|signal| {
        if signal.get_untracked() != next {
            signal.set(next);
        }
    });
}
