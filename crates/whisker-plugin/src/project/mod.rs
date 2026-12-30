//! Declarative project models for iOS, Android, macOS, Windows, Linux, and Web
//!
//! These types describe the desired project, including build products and OS
//! metadata. They do not contain Xcode object IDs or requests to edit templates.
//! Plugin authors and generator implementors can construct and inspect them
//! without a platform SDK. [`Project::validate_structure`] checks references
//! before a backend interprets platform-specific settings.
//!
//! A [`Plugin`] edits these models. Whisker declares the standard project, runs
//! every plugin on it, and writes the result to disk.
//!
//! Maps use stable, caller-chosen IDs; ordered lists preserve build or document
//! order. File references are relative to the generated project. External app
//! files must be staged through [`ProjectFile`]. No implicit target, file, or
//! dependency is inserted by these types. Platform assemblers supply defaults.
//! Unknown fields fail deserialization rather than silently losing declarations.
//! The separate [`protocol`] requires exact wire/schema agreement before any
//! project data is sent to a subprocess.

#![warn(missing_docs)]

mod android;
mod apple;
mod desktop;
mod entries;
mod files;
mod plugin;
pub mod protocol;
mod validate;
mod web;
mod xml;

pub use android::*;
pub use apple::*;
pub use desktop::*;
pub use files::*;
pub use plugin::*;
pub use web::*;
pub use xml::*;

#[doc(hidden)]
pub mod __private {
    pub use super::entries::*;
}

use serde::{Deserialize, Serialize};

/// One platform's complete project declaration
///
/// The platform discriminator separates OS behavior even where the underlying
/// build structures are shared, as with iOS and macOS. Package formats belong
/// to their respective platform models and are optional.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "platform",
    content = "project",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Project {
    /// An iOS application and its additional targets.
    Ios(Box<AppleProject>),
    /// An Android application and its Gradle modules.
    Android(Box<AndroidProject>),
    /// A macOS application bundle and its additional targets.
    Macos(Box<AppleProject>),
    /// A Windows application with optional MSIX packaging.
    Windows(Box<WindowsProject>),
    /// A Linux desktop application with optional package recipes.
    Linux(Box<LinuxProject>),
    /// A Web document, static resources, and optional PWA metadata.
    Web(Box<WebProject>),
}

impl Project {
    /// Check project IDs, entry points, graph references, and dependency cycles
    ///
    /// Returns an error for a missing main product, unknown target/module/package
    /// reference, cyclic per-platform Apple build graph, invalid staged file tree, or undeclared
    /// executable in a desktop package. This does not read the filesystem or
    /// validate native XML schemas, build-setting names, signing credentials,
    /// resource existence, or support in a particular renderer. Android dependency
    /// cycles are delegated to Gradle because configurations select different graphs.
    pub fn validate_structure(&self) -> anyhow::Result<()> {
        validate::project(self)
    }
}

#[cfg(test)]
mod tests;
