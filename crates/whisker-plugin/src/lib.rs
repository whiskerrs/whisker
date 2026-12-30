//! Plugins for the platform projects that Whisker generates.
//!
//! A [`Plugin`] edits a [`project::Project`], which describes everything in the
//! generated iOS, Android, macOS, Windows, Linux, or Web project. A crate that offers
//! a plugin also has a binary for it, which Whisker builds and runs:
//!
//! ```no_run
//! use std::path::Path;
//! use whisker_plugin::{Plugin, anyhow, project::Project};
//!
//! struct Camera;
//!
//! impl Plugin for Camera {
//!     const NAME: &'static str = "camera";
//!     type Config = ();
//!
//!     fn apply(&self, project: &mut Project, _: &Path, _: &()) -> anyhow::Result<()> {
//!         if let Project::Android(android) = project {
//!             android.app.manifest.element(
//!                 "uses-permission",
//!                 &[("android:name", "android.permission.CAMERA")],
//!             );
//!         }
//!         Ok(())
//!     }
//! }
//!
//! fn main() -> anyhow::Result<()> {
//!     whisker_plugin::run_as_subprocess(Camera)
//! }
//! ```
//!
//! `Cargo.toml` names the binary, under the name of the plugin:
//!
//! ```toml
//! [package.metadata.whisker.plugins.camera]
//! bin = "camera-plugin"
//! ```
//!
//! The binary writes only its answer to stdout, so messages belong on stderr.

#![warn(missing_docs)]

mod file_entry;
mod plugin;
pub mod project;
pub mod protocol;

pub use file_entry::FileEntry;
pub use plugin::Plugin;
pub use protocol::run_as_subprocess;

pub use anyhow;
pub use serde_json;
