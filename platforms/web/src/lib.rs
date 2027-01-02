//! Browser DOM Host for Whisker.
//!
//! Rust remains authoritative for style resolution and Taffy layout. This Host
//! synchronously measures browser text and applies the resulting semantic frame
//! transaction to DOM nodes using explicit geometry.

#![warn(missing_docs)]

use whisker_value::WhiskerValue;

mod application;
mod capabilities;
mod dom;
mod elements;
mod input;
mod measure;
mod module_object;
mod paint;
mod scene;

#[cfg(feature = "hot-reload")]
pub use application::apply_hot_patch;
pub use application::{
    handle_resource_command, register_resource_url, request_view_frame, run,
    run_with_application_hash,
};
pub use dom::WebError;
pub(crate) use dom::{js_error, px, set_style};
pub use scene::resource_service::{WebResourceService, WebResourceState};
pub use scene::resource_store::WebResourceStore;

#[cfg(all(test, target_arch = "wasm32"))]
#[path = "tests/host_conformance.rs"]
mod host_conformance_tests;

mod text_element;
mod view_definition;

/// Configuration for one browser surface.
#[derive(Clone, Debug)]
pub struct WebAppConfig {
    /// Document title.
    pub title: String,
    /// DOM element id used as the surface root.
    pub root_id: String,
}

impl WebAppConfig {
    /// Creates a browser configuration rooted at `#whisker-root`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            root_id: "whisker-root".to_string(),
        }
    }
}
