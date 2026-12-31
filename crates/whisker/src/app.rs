//! The app as a whole, outside every window.

use std::rc::Rc;

use whisker_runtime::app_host;

/// Runs `handler` each time the user starts the app while it is running already, as with a click on
/// its icon in the Dock of macOS.
///
/// There is one handler, and a later call replaces it. It also runs while windows are open. Without
/// one, Whisker brings the open window to the front.
///
/// ```ignore
/// #[whisker::main]
/// fn app() {
///     let shown = Rc::new(Cell::new(None::<Window>));
///     app::on_reopen(move || match shown.get().filter(|window| window.is_open()) {
///         Some(window) => window.focus(),
///         None => shown.set(window::open(WindowOptions::new("Notes"), || render! { Home() }).ok()),
///     });
/// }
/// ```
///
/// # Panics
///
/// Outside Whisker's runtime.
pub fn on_reopen(handler: impl Fn() + 'static) {
    app_host::on_reopen(Rc::new(handler));
}

/// Leaves the app, without asking anyone.
///
/// On macOS the process ends. On Android the app closes as it does when nothing handles the back
/// button. iOS and the Web have no such thing, so it does nothing there. The current code runs to
/// its end first.
///
/// # Panics
///
/// Outside Whisker's runtime.
pub fn exit() {
    app_host::exit_app();
}
