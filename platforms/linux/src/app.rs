//! The GTK application, and what the app asks of it outside every window.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib};
use gtk4 as gtk;
use whisker::ModuleError;
use whisker::runtime::app_host::{self, AppHost, Application, WindowOptions};
use whisker_driver::shared_runtime::{end_shared_runtime, shared_runtime};
use whisker_driver::{ffi_app, host_loop};

use crate::window::{LinuxWindow, close_all_windows, frontmost_window, push_view_frame, window_of};
use crate::{LinuxAppConfig, LinuxError};

/// What every window of the app has in common.
pub(crate) struct AppParts {
    pub(crate) app: gtk::Application,
    pub(crate) background_rgb: [u8; 3],
    pub(crate) application: Application,
    pub(crate) application_hash: fn() -> u64,
}

/// Runs the app, or tells the process that runs it already about this launch when `app_id` is given.
pub(crate) fn run(
    config: LinuxAppConfig,
    app_id: Option<&str>,
    application: Application,
    application_hash: fn() -> u64,
) -> Result<(), LinuxError> {
    whisker::__module::use_rust_hosts();
    whisker::__module::set_view_frames(push_view_frame);
    gtk::init().map_err(|error| LinuxError(format!("initialize GTK: {error}")))?;
    host_loop::use_event_loop(|| {
        Box::new(|| {
            glib::idle_add_full(glib::Priority::DEFAULT, || {
                host_loop::run_next();
                glib::ControlFlow::Break
            });
        })
    });
    let mut app_id = app_id.and_then(registered_id);
    let arguments: Vec<_> = std::env::args_os()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let failure = Rc::new(RefCell::new(None));
    let started = Rc::new(Cell::new(false));
    let mut refusals = 0;
    let mut lost = false;
    loop {
        let app = gtk::Application::builder()
            .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
            .build();
        app.set_application_id(app_id.as_deref());
        app.connect_command_line(|app, _| {
            app.activate();
            glib::ExitCode::SUCCESS
        });
        let (failure, config, started_now) = (failure.clone(), config.clone(), started.clone());
        app.connect_activate(move |app| {
            if started_now.replace(true) {
                return reopen();
            }
            if let Err(error) = activate(app, &config, application, application_hash) {
                *failure.borrow_mut() = Some(error);
                app.quit();
            }
        });
        // This and the launch itself fail when the process that ran the app ends meanwhile.
        if let Err(error) = app.register(gio::Cancellable::NONE) {
            let Some(id) = &app_id else {
                return Err(LinuxError(format!("register the app: {error}")));
            };
            refusals += 1;
            if refusals < 50 {
                std::thread::sleep(Duration::from_millis(20));
            } else {
                eprintln!("whisker: the app can run twice, as D-Bus refuses the ID {id}: {error}");
                app_id = None;
            }
            continue;
        }
        if lost && app.is_remote() {
            // GLib aborts when a process passes on its command line twice.
            app.activate();
            if let Some(connection) = app.dbus_connection() {
                let _ = connection.flush_sync(gio::Cancellable::NONE);
            }
            break;
        }
        let told = app.run_with_args(&arguments) == glib::ExitCode::SUCCESS;
        if started.get() || told {
            break;
        }
        lost = true;
    }
    close_all_windows();
    end_shared_runtime();
    match failure.borrow_mut().take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn activate(
    app: &gtk::Application,
    config: &LinuxAppConfig,
    application: Application,
    application_hash: fn() -> u64,
) -> Result<(), LinuxError> {
    let parts = Rc::new(AppParts {
        app: app.clone(),
        background_rgb: config.background_rgb,
        application,
        application_hash,
    });
    let size = (config.width, config.height);
    let host = GtkApp {
        parts: parts.clone(),
        default_size: size,
    };
    app_host::set_app_host(&shared_runtime(), Rc::new(host));
    if ffi_app::start(application) {
        return LinuxWindow::open(&parts, &config.title, size)?.mount();
    }
    // GTK ends an application without a window otherwise. `app::exit()` ends this one.
    std::mem::forget(app.hold());
    Ok(())
}

/// The ID that stands for the app on D-Bus. An installed copy of the app does not take the place of
/// one under development.
fn registered_id(app_id: &str) -> Option<String> {
    let suffix = if cfg!(feature = "hot-reload") {
        ".dev"
    } else {
        ""
    };
    let app_id = format!("{app_id}{suffix}");
    if gio::Application::id_is_valid(&app_id) {
        return Some(app_id);
    }
    eprintln!("whisker: Linux does not accept the ID {app_id}, so the app can run twice");
    None
}

fn reopen() {
    if ffi_app::reopen() {
        return;
    }
    let window = frontmost_window().filter(|window| window.window.is_visible());
    if let Some(window) = window {
        later(move || window.window.present());
    }
}

/// Runs `work` in a new turn of the event loop.
pub(crate) fn later(work: impl FnOnce() + 'static) {
    let mut work = Some(work);
    glib::idle_add_local_full(glib::Priority::DEFAULT, move || {
        if let Some(work) = work.take() {
            work();
        }
        glib::ControlFlow::Break
    });
}

struct GtkApp {
    parts: Rc<AppParts>,
    default_size: (i32, i32),
}

impl AppHost for GtkApp {
    fn open_window(&self, options: &WindowOptions) -> Result<(), ModuleError> {
        let window = LinuxWindow::open(&self.parts, options.__title(), self.default_size)
            .map_err(|LinuxError(message)| ModuleError::Host { message })?;
        if let Some((width, height)) = options.__size() {
            window.set_content_size(width.round() as i32, height.round() as i32);
        }
        later(move || mount(window));
        Ok(())
    }

    fn focus_window(&self, window: *mut c_void) {
        if let Some(window) = window_of(window) {
            later(move || window.window.present());
        }
    }

    fn close_window(&self, window: *mut c_void) {
        if let Some(window) = window_of(window) {
            later(move || window.window.close());
        }
    }

    fn exit(&self, _window: *mut c_void) {
        let app = self.parts.app.clone();
        later(move || app.quit());
    }
}

fn mount(window: Rc<LinuxWindow>) {
    let runtime = shared_runtime();
    // An event loop that Rust runs, such as that of a dialog, also gets here.
    if runtime.is_entered() {
        return runtime.after_leaving(move || later(move || mount(window)));
    }
    if let Err(error) = window.mount() {
        eprintln!("whisker: {error}");
        window.window.close();
    }
}

#[cfg(all(test, feature = "host-conformance"))]
mod nested_loop_tests;
#[cfg(all(test, feature = "host-conformance"))]
mod window_tests;
