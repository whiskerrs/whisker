//! Native GTK4 Linux Host for Whisker.
//!
//! Each scene node is a GTK widget placed with Rust-computed geometry and
//! painted through `gtk::Snapshot`; text is measured and drawn with Pango.

#![cfg(target_os = "linux")]
#![warn(missing_docs)]

use std::error::Error;
use std::fmt;

use whisker::{Element, ElementModuleDefinition};

pub use app::request_view_frame;
pub use gtk4;
pub use module::{LinuxEventEmitter, LinuxModuleDefinition, LinuxView, LinuxViewDefinition};

mod app;
mod color;
mod cursor;
mod module;
mod node;
mod paint;
mod scene;
mod text;

#[cfg(all(test, feature = "host-conformance"))]
#[path = "../tests/host_conformance/mod.rs"]
mod host_conformance_tests;

/// Configuration for one standalone Linux window.
#[derive(Clone, Debug)]
pub struct LinuxAppConfig {
    title: String,
    width: i32,
    height: i32,
    background_rgb: [u8; 3],
    modules: Vec<LinuxModuleDefinition>,
}

impl LinuxAppConfig {
    /// Creates the default window configuration.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            width: 1024,
            height: 720,
            background_rgb: [255, 255, 255],
            modules: Vec::new(),
        }
    }

    /// Sets the window background shown behind Whisker content.
    pub fn with_background_rgb(mut self, red: u8, green: u8, blue: u8) -> Self {
        self.background_rgb = [red, green, blue];
        self
    }

    /// Installs one module's element schema and Host implementation.
    pub fn with_module(
        mut self,
        _elements: ElementModuleDefinition,
        host: impl Into<LinuxModuleDefinition>,
    ) -> Self {
        self.modules.push(host.into());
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
    whisker::__module::use_rust_hosts();
    whisker::__module::set_view_frames(app::push_view_frame);
    whisker::__module::set_host_spawner(|body| {
        gtk4::glib::MainContext::default().spawn_local(body);
    });
    app::run_application(config, application, application_hash)
}
