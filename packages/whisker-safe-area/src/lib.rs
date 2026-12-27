//! The space that system bars, a notch or a home indicator take from the edges
//! of the screen, as a signal.
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker_safe_area::safe_area_insets;
//!
//! #[component]
//! fn screen() -> Element {
//!     let insets = safe_area_insets();
//!     let style = computed(move || {
//!         let insets = insets.get();
//!         Css::new()
//!             .padding_top(px(insets.top as f32))
//!             .padding_bottom(px(insets.bottom as f32))
//!     });
//!     render! { View(style: style) { /* … */ } }
//! }
//! ```
//!
//! iOS reports the `safeAreaInsets` of the Whisker view, and Android the system
//! bars and the display cutout of the window. Whisker's Activity draws behind
//! the system bars on Android, so the values are the padding that a view of the
//! whole screen needs. Every edge is zero on the Web and on desktop platforms.

use whisker::{ModuleError, ReadSignal, RwSignal};

/// The insets in points on iOS and in dp on Android, the units of `px` in styles.
///
/// `leading` is the left edge and `trailing` the right one, also in a
/// right-to-left layout.
#[whisker::data]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SafeAreaInsets {
    pub top: f64,
    pub leading: f64,
    pub trailing: f64,
    pub bottom: f64,
}

#[whisker::module]
struct SafeArea {
    insets: RwSignal<SafeAreaInsets>,
}

#[whisker::methods(SafeArea)]
trait SafeAreaSpec {
    fn new() -> Result<Self, ModuleError>;
}

#[whisker::handlers]
impl SafeArea {
    fn on_change(&self, insets: SafeAreaInsets) {
        self.insets.set(insets);
    }
}

whisker::window_local! {
    static INSETS: ReadSignal<SafeAreaInsets> = match SafeArea::new() {
        Ok(area) => area.insets.read_only(),
        Err(ModuleError::Unavailable) => RwSignal::new(SafeAreaInsets::default()).read_only(),
        Err(error) => panic!("the safe area could not be read: {error}"),
    };
}

/// The current insets.
///
/// Every call in a window returns the same signal, which lives as long as the
/// window and not only as long as the component that asked first.
///
/// Call it on the UI thread. It panics on any other thread.
pub fn safe_area_insets() -> ReadSignal<SafeAreaInsets> {
    INSETS.with(|insets| *insets)
}

#[cfg(test)]
mod tests {
    use whisker::test::{set_host, settled};
    use whisker::{Handlers, ModuleContext, Owner};

    use super::*;

    struct Screen(Handlers<SafeArea>);

    impl SafeAreaSpec for Screen {
        fn new(context: ModuleContext<SafeArea>) -> Result<Self, ModuleError> {
            context.handlers.on_change(top(24.0));
            Ok(Self(context.handlers))
        }
    }

    fn top(top: f64) -> SafeAreaInsets {
        SafeAreaInsets {
            top,
            ..Default::default()
        }
    }

    #[whisker::test]
    async fn readers_share_one_signal_that_starts_with_the_current_insets() {
        let screens = set_host::<SafeArea, Screen>();
        let component = Owner::new(None);
        let first = component.with(safe_area_insets);
        assert_eq!(first.get(), top(24.0));
        component.dispose();

        screens.alive()[0].0.on_change(top(48.0));
        settled().await;
        assert_eq!(first.get(), top(48.0));
        assert_eq!(safe_area_insets().get(), top(48.0));
        assert_eq!(screens.alive().len(), 1);
    }

    #[whisker::test]
    async fn every_edge_is_zero_without_an_implementation() {
        assert_eq!(safe_area_insets().get(), SafeAreaInsets::default());
    }
}
