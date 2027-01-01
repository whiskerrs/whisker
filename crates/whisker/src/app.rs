//! The app as a whole, outside every window.

use std::rc::Rc;

use whisker_runtime::app_host;

/// Runs `handler` each time the user starts the app while it is running already: with a click on its
/// icon in the Dock of macOS, or by launching it again on Linux and Windows, where an app runs once.
///
/// There is one handler, and a later call replaces it. It also runs while windows are open. Without
/// one, Whisker brings the open window to the front.
///
/// ```ignore
/// runtime_local!(static MAIN: Cell<Option<Window>> = const { Cell::new(None) });
///
/// #[whisker::main]
/// fn app() {
///     app::on_reopen(show_main);
///     show_main();
/// }
///
/// fn show_main() {
///     if let Some(window) = MAIN.with(Cell::get) {
///         return window.focus();
///     }
///     let _ = window::open(WindowOptions::new("Notes"), || {
///         MAIN.with(|main| main.set(Some(window::current())));
///         on_cleanup(|| MAIN.with(|main| main.set(None)));
///         render! { Home() }
///     });
/// }
/// ```
///
/// # Panics
///
/// Outside Whisker's runtime.
pub fn on_reopen(handler: impl Fn() + 'static) {
    app_host::on_reopen(Rc::new(move || crate::__hot::call(&handler)));
}

/// Leaves the app, without asking anyone.
///
/// On macOS, Linux, and Windows the process ends. On Android the app closes as it does when nothing handles the back
/// button. iOS and the Web have no such thing, so it does nothing there. The current code runs to
/// its end first.
///
/// # Panics
///
/// Outside Whisker's runtime.
pub fn exit() {
    app_host::exit_app();
}
