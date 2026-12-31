//! The windows of the app.

use std::marker::PhantomData;
use std::rc::Rc;

use whisker_runtime::app_host;
pub use whisker_runtime::app_host::WindowOptions;

use crate::{Element, ModuleError};

/// One window of the app.
///
/// Dropping it does not close the window. Its methods do nothing once the window has closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Window {
    id: u64,
    _ui_thread: PhantomData<*const ()>,
}

impl Window {
    /// Brings the window to the front, once the current code has run. Does nothing on a phone.
    pub fn focus(&self) {
        app_host::focus_window(self.id);
    }

    /// Closes the window without asking, once the current code has run. Does nothing on a phone.
    pub fn close(&self) {
        app_host::close_window(self.id);
    }
}

/// Opens a window that shows `content`.
///
/// The window has its own layout, `window_local!` values and components, and shares everything else
/// with the other windows. `content` runs again when Hot Reload rebuilds the window.
///
/// ```ignore
/// let window = window::open(WindowOptions::new("Notes").size(800.0, 600.0), || render! { Home() })?;
/// ```
///
/// # Errors
///
/// [`ModuleError::Unavailable`] on a platform whose apps have one window, and [`ModuleError::Host`]
/// when the system could not create it.
///
/// # Panics
///
/// Outside Whisker's runtime.
pub fn open(
    options: WindowOptions,
    content: impl Fn() -> Element + 'static,
) -> Result<Window, ModuleError> {
    let content = move || crate::__main_runtime::call_window_content(&content);
    app_host::open_window(&options, Rc::new(content)).map(window)
}

/// The window that the current code belongs to.
///
/// # Panics
///
/// Outside every window, as in an `app()` that returns nothing.
pub fn current() -> Window {
    let id = app_host::current_window().expect("`window::current()` was called outside a window");
    window(id)
}

fn window(id: u64) -> Window {
    Window {
        id,
        _ui_thread: PhantomData,
    }
}
