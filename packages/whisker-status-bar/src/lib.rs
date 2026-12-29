//! Shows, hides and colors the status bar of the system on iOS and Android.
//!
//! ```ignore
//! use whisker_status_bar::StatusBarStyle;
//!
//! whisker_status_bar::set_style(StatusBarStyle::Light);
//! whisker_status_bar::set_hidden(true);
//! ```
//!
//! What was set last stays until the window ends. Other platforms have no
//! status bar, so the functions do nothing there.
//!
//! Call the functions on the UI thread. They panic on any other thread.
//!
//! An iOS app that embeds a `WhiskerView` answers the two status bar questions
//! of its root view controller with `WhiskerApp.shared`.

use whisker::ModuleError;

/// The color of the clock and icons.
#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusBarStyle {
    /// Light, for a dark background.
    Light,
    /// Dark, for a light background.
    Dark,
}

#[whisker::module]
struct StatusBar {}

#[whisker::methods(StatusBar)]
trait StatusBarSpec {
    fn new() -> Result<Self, ModuleError>;
    fn set_hidden(&self, hidden: bool);
    fn set_style(&self, style: StatusBarStyle);
}

whisker::window_local! {
    static STATUS_BAR: Option<StatusBar> = match StatusBar::new() {
        Ok(status_bar) => Some(status_bar),
        Err(ModuleError::Unavailable) => None,
        Err(error) => panic!("the status bar could not be reached: {error}"),
    };
}

/// Hides the status bar, or shows it again.
pub fn set_hidden(hidden: bool) {
    if let Some(status_bar) = STATUS_BAR.with(|status_bar| *status_bar) {
        status_bar.set_hidden(hidden);
    }
}

/// Sets the color of the clock and icons.
pub fn set_style(style: StatusBarStyle) {
    if let Some(status_bar) = STATUS_BAR.with(|status_bar| *status_bar) {
        status_bar.set_style(style);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use whisker::ModuleContext;
    use whisker::test::set_host;

    use super::*;

    #[derive(Default)]
    struct Bar {
        calls: RefCell<Vec<String>>,
    }

    impl StatusBarSpec for Bar {
        fn new(_: ModuleContext<StatusBar>) -> Result<Self, ModuleError> {
            Ok(Self::default())
        }

        fn set_hidden(&self, hidden: bool) {
            self.calls.borrow_mut().push(format!("hidden {hidden}"));
        }

        fn set_style(&self, style: StatusBarStyle) {
            self.calls.borrow_mut().push(format!("{style:?}"));
        }
    }

    #[whisker::test]
    async fn a_window_has_one_status_bar() {
        let bars = set_host::<StatusBar, Bar>();
        set_hidden(true);
        set_style(StatusBarStyle::Light);
        assert_eq!(bars.alive().len(), 1);
        assert_eq!(*bars.alive()[0].calls.borrow(), ["hidden true", "Light"]);
    }

    #[whisker::test]
    async fn nothing_happens_without_an_implementation() {
        set_hidden(true);
        set_style(StatusBarStyle::Dark);
    }
}
