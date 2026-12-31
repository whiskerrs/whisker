//! The app as a whole, for Hosts behind the C boundary.

use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;

use whisker_driver_sys::{MobileAppHost, MobileWindowOptions, WhiskerStringRef};
use whisker_runtime::ModuleError;
use whisker_runtime::app_host::{self, AppHost, Application, WindowOptions};

use crate::shared_runtime::shared_runtime;

static HOST: OnceLock<MobileAppHost> = OnceLock::new();

/// Must run before the runtime exists. Later calls do nothing.
///
/// # Safety
///
/// `host` points to a readable [`MobileAppHost`], whose functions live as long as the process.
pub unsafe fn set_app_host(host: *const MobileAppHost) {
    // SAFETY: the caller guarantees the pointer.
    let _ = HOST.set(unsafe { *host });
}

pub(crate) fn connect(runtime: &whisker_runtime::RuntimeContext) {
    if let Some(host) = HOST.get() {
        app_host::set_app_host(runtime, Rc::new(ForeignHost(host)));
    }
}

/// Runs the app unless it only fills a window, and returns whether the Host has to open that.
pub fn start(application: Application) -> bool {
    match application {
        Application::Window(_) => true,
        Application::Startup(app) => {
            app_host::start_app(&shared_runtime(), app);
            false
        }
    }
}

pub fn reopen() -> bool {
    app_host::reopen(&shared_runtime())
}

struct ForeignHost(&'static MobileAppHost);

impl AppHost for ForeignHost {
    fn open_window(&self, options: &WindowOptions) -> Result<(), ModuleError> {
        let open = self.0.open_window.ok_or(ModuleError::Unavailable)?;
        let title = options.__title();
        let (width, height) = options.__size().unwrap_or_default();
        let options = MobileWindowOptions {
            title: WhiskerStringRef {
                ptr: title.as_ptr().cast(),
                len: title.len(),
            },
            width,
            height,
        };
        if open(&options) {
            return Ok(());
        }
        Err(ModuleError::Host {
            message: "the platform could not create the window".to_owned(),
        })
    }

    fn focus_window(&self, window: *mut c_void) {
        if let Some(focus) = self.0.focus_window {
            focus(window);
        }
    }

    fn close_window(&self, window: *mut c_void) {
        if let Some(close) = self.0.close_window {
            close(window);
        }
    }

    fn exit(&self, window: *mut c_void) {
        if let Some(exit) = self.0.exit {
            exit(window);
        }
    }
}
