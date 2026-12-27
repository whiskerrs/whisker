//! The on-screen keyboard: how much of the screen it covers, and a way to
//! dismiss it.
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker_keyboard::keyboard_height;
//!
//! #[component]
//! fn form() -> Element {
//!     let height = keyboard_height();
//!     let style = computed(move || Css::new().padding_bottom(px(height.get() as f32)));
//!     render! { ScrollView(style: style) { /* fields … */ } }
//! }
//! ```
//!
//! The height is always zero on the Web, where the browser resizes the page
//! itself, and on desktop platforms, where [`dismiss`] does nothing.

use whisker::{ModuleError, ReadSignal, RwSignal};

#[whisker::module]
struct Keyboard {
    height: RwSignal<f64>,
}

#[whisker::methods(Keyboard)]
trait KeyboardSpec {
    fn new() -> Result<Self, ModuleError>;
    fn dismiss(&self);
}

#[whisker::handlers]
impl Keyboard {
    fn on_change(&self, height: f64) {
        self.height.set(height);
    }
}

whisker::window_local! {
    static KEYBOARD: Option<Keyboard> = match Keyboard::new() {
        Ok(keyboard) => Some(keyboard),
        Err(ModuleError::Unavailable) => None,
        Err(error) => panic!("the keyboard could not be observed: {error}"),
    };
    static HEIGHT: ReadSignal<f64> = KEYBOARD
        .with(|keyboard| keyboard.map(|keyboard| keyboard.height))
        .unwrap_or_else(|| RwSignal::new(0.0))
        .read_only();
}

/// Takes the focus from the focused input, which hides the keyboard.
///
/// Without the focus, a hardware keyboard does not type into an input that has
/// left the screen. Does nothing when no input has the focus.
///
/// Call it on the UI thread. It panics on any other thread.
pub fn dismiss() {
    if let Some(keyboard) = KEYBOARD.with(|keyboard| *keyboard) {
        keyboard.dismiss();
    }
}

/// How much the keyboard covers from the bottom of the screen, in points on iOS
/// and in dp on Android. Zero while it is hidden.
///
/// Every call in a window returns the same signal, which lives as long as the
/// window.
///
/// Call it on the UI thread. It panics on any other thread.
pub fn keyboard_height() -> ReadSignal<f64> {
    HEIGHT.with(|height| *height)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use whisker::test::{set_host, settled};
    use whisker::{Handlers, ModuleContext};

    use super::*;

    struct Screen {
        handlers: Handlers<Keyboard>,
        dismissed: Cell<u32>,
    }

    impl KeyboardSpec for Screen {
        fn new(context: ModuleContext<Keyboard>) -> Result<Self, ModuleError> {
            Ok(Self {
                handlers: context.handlers,
                dismissed: Cell::new(0),
            })
        }

        fn dismiss(&self) {
            self.dismissed.set(self.dismissed.get() + 1);
            self.handlers.on_change(0.0);
        }
    }

    #[whisker::test]
    async fn the_height_follows_the_keyboard_until_it_is_dismissed() {
        let screens = set_host::<Keyboard, Screen>();
        let height = keyboard_height();
        assert_eq!(height.get(), 0.0);
        screens.alive()[0].handlers.on_change(291.0);
        settled().await;
        assert_eq!(height.get(), 291.0);

        dismiss();
        settled().await;
        assert_eq!(height.get(), 0.0);
        assert_eq!(screens.alive().len(), 1);
        assert_eq!(screens.alive()[0].dismissed.get(), 1);
    }

    #[whisker::test]
    async fn nothing_happens_without_an_implementation() {
        dismiss();
        assert_eq!(keyboard_height().get(), 0.0);
    }
}
