//! Native GTK4 Linux Host for Whisker.
//!
//! Each scene node is a GTK widget placed with Rust-computed geometry and
//! painted through `gtk::Snapshot`; text is measured and drawn with Pango.

#![cfg(target_os = "linux")]
#![warn(missing_docs)]

use std::error::Error;
use std::fmt;

use whisker::__main_runtime::Application;
use whisker::Element;

pub use gtk4;
pub use view::LinuxView;
pub use window::request_view_frame;

mod app;
mod color;
mod cursor;
mod node;
mod paint;
mod scene;
mod text;
mod view;
mod window;

#[cfg(all(test, feature = "host-conformance"))]
#[path = "../tests/host_conformance/mod.rs"]
mod host_conformance_tests;

/// Configuration of the app and of its first window.
#[derive(Clone, Debug)]
pub struct LinuxAppConfig {
    title: String,
    width: i32,
    height: i32,
    background_rgb: [u8; 3],
}

impl LinuxAppConfig {
    /// Creates the default window configuration.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            width: 1024,
            height: 720,
            background_rgb: [255, 255, 255],
        }
    }

    /// Sets the window background shown behind Whisker content.
    pub fn with_background_rgb(mut self, red: u8, green: u8, blue: u8) -> Self {
        self.background_rgb = [red, green, blue];
        self
    }
}

/// Failure while creating or running the GTK Host.
#[derive(Debug)]
pub struct LinuxError(pub(crate) String);

impl fmt::Display for LinuxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for LinuxError {}

/// Runs a Whisker application in a GTK window until the window closes.
pub fn run(config: LinuxAppConfig, application: fn() -> Element) -> Result<(), LinuxError> {
    run_with_application_hash(config, application, || 0)
}

/// Runs a Whisker application; Hot Reload remounts the root when the hash changes.
pub fn run_with_application_hash(
    config: LinuxAppConfig,
    application: fn() -> Element,
    application_hash: fn() -> u64,
) -> Result<(), LinuxError> {
    __run(config, Application::Window(application), application_hash)
}

/// The entry point of generated apps, for both forms of `app()`.
#[doc(hidden)]
pub fn __run(
    config: LinuxAppConfig,
    application: Application,
    application_hash: fn() -> u64,
) -> Result<(), LinuxError> {
    whisker::__module::use_rust_hosts();
    whisker::__module::set_view_frames(window::push_view_frame);
    app::run_application(config, application, application_hash)
}
