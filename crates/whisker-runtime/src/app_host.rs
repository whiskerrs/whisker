//! What an app asks of its platform outside every element: to open windows, and to end.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use crate::module_object::ModuleError;
use crate::reactive::Owner;
use crate::view::Element;
use crate::window::{self, Window};
use crate::{RuntimeContext, runtime_context, runtime_local};

/// How a new window looks.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowOptions {
    title: String,
    size: Option<(f32, f32)>,
}

impl WindowOptions {
    /// A window of the platform's default size.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            size: None,
        }
    }

    /// The size of the content in logical pixels, without the title bar.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = Some((width, height));
        self
    }

    #[doc(hidden)]
    pub fn __title(&self) -> &str {
        &self.title
    }

    #[doc(hidden)]
    pub fn __size(&self) -> Option<(f32, f32)> {
        self.size
    }
}

/// Builds what a window shows, again after each Hot Reload that needs it.
#[doc(hidden)]
pub type WindowContent = Rc<dyn Fn() -> Element>;

/// The function under `#[whisker::main]`.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum Application {
    /// Fills the window that the platform opens at startup.
    Window(fn() -> Element),
    /// Runs once at startup, without a window.
    Startup(fn()),
}

/// The platform's side, on the UI thread. `window` is what [`crate::RuntimeInstance::set_host`]
/// received.
#[doc(hidden)]
pub trait AppHost {
    /// Creates a window and its [`crate::RuntimeInstance`] before it returns. Rust is running.
    fn open_window(&self, options: &WindowOptions) -> Result<(), ModuleError>;
    /// Rust is not running, as in the two below.
    fn focus_window(&self, window: *mut c_void);
    fn close_window(&self, window: *mut c_void);
    /// `window` is where the app asked for it, or null.
    fn exit(&self, window: *mut c_void);
}

struct Opening {
    id: u64,
    content: WindowContent,
}

#[derive(Default)]
struct App {
    host: Option<Rc<dyn AppHost>>,
    /// The window that [`open_window`] waits for.
    opening: Option<Opening>,
    reopen: Option<Rc<dyn Fn()>>,
}

fn app() -> Rc<RefCell<App>> {
    runtime_local::state::<App>()
}

/// Without a Host, as on the Web, no window can be opened and [`exit_app`] does nothing.
#[doc(hidden)]
pub fn set_app_host(context: &RuntimeContext, host: Rc<dyn AppHost>) {
    context.enter(|| app().borrow_mut().host = Some(host));
}

/// The number and the content of a new window. No content when the app did not open it itself.
pub(crate) fn begin_window() -> (u64, Option<WindowContent>) {
    match app().borrow_mut().opening.take() {
        Some(opening) => (opening.id, Some(opening.content)),
        None => (window::next_id(), None),
    }
}

/// Opens a window and returns its number, which is never given out twice.
#[doc(hidden)]
pub fn open_window(options: &WindowOptions, content: WindowContent) -> Result<u64, ModuleError> {
    assert_running("opening a window");
    let app = app();
    let host = app.borrow().host.clone().ok_or(ModuleError::Unavailable)?;
    let id = window::next_id();
    app.borrow_mut().opening = Some(Opening { id, content });
    let opened = host.open_window(options);
    let unused = app.borrow_mut().opening.take();
    opened?;
    if unused.is_some() || !window::is_open(id) {
        return Err(ModuleError::Host {
            message: "the platform did not create the window".to_owned(),
        });
    }
    Ok(id)
}

/// The number of the current window, or `None` outside every window.
#[doc(hidden)]
pub fn current_window() -> Option<u64> {
    let window = Window::current();
    (!window.is_outside()).then_some(window.id)
}

/// Does nothing once the window has closed.
#[doc(hidden)]
pub fn focus_window(id: u64) {
    ask_host("focusing a window", id, |host, window| {
        if !window.is_null() {
            host.focus_window(window);
        }
    });
}

/// Does nothing once the window has closed.
#[doc(hidden)]
pub fn close_window(id: u64) {
    ask_host("closing a window", id, |host, window| {
        if !window.is_null() {
            host.close_window(window);
        }
    });
}

#[doc(hidden)]
pub fn exit_app() {
    let window = current_window().unwrap_or_default();
    ask_host("leaving the app", window, |host, window| host.exit(window));
}

fn assert_running(what: &str) {
    assert!(
        runtime_context::is_active(),
        "{what} is only possible on the UI thread, inside Whisker's runtime"
    );
}

/// Calls the Host after the current work, because it can close windows and call Rust meanwhile.
fn ask_host(what: &str, window: u64, ask: impl FnOnce(&dyn AppHost, *mut c_void) + 'static) {
    assert_running(what);
    let Some(host) = app().borrow().host.clone() else {
        return;
    };
    let context = runtime_context::current_runtime_context().expect("it was asserted");
    runtime_context::after_leaving(move || {
        if let Some(window) = context.enter(|| window::host_of(window)) {
            ask(&*host, window);
        }
    });
}

/// Replaces what [`reopen`] calls.
#[doc(hidden)]
pub fn on_reopen(handler: Rc<dyn Fn()>) {
    let before = app().borrow_mut().reopen.replace(handler);
    drop(before);
}

/// Runs an [`Application::Startup`], outside every window.
#[doc(hidden)]
pub fn start_app(context: &RuntimeContext, app: impl FnOnce()) {
    context.enter(|| Owner::service().with(app));
}

/// Tells the app that the user started it again. Returns `false` when it does not handle that.
#[doc(hidden)]
pub fn reopen(context: &Rc<RuntimeContext>) -> bool {
    let Some(handler) = context.enter_or_stay(|| app().borrow().reopen.clone()) else {
        return false;
    };
    let entered = context.clone();
    let run = move || entered.enter(|| Owner::service().with(|| handler()));
    if context.is_entered() {
        context.after_leaving(run);
    } else {
        run();
    }
    true
}
