//! Generate platform projects by executing an application's `whisker.rs`.
//!
//! Call [`run`] from the configuration binary's `main`. The `generate` feature
//! enables project generation, plugin builds, and Cargo dependency discovery.
//! Applications can disable default features and enable `generate` only through
//! their configuration binary's required feature. Configuration types and the
//! [`run`] interface remain available to editors with generation disabled.
//!
//! ```no_run
//! whisker_cng::run(|app| {
//!     app.name("My App").bundle_id("com.example.myapp");
//! });
//! ```

mod app_icon;
mod runner;
mod selection;
pub use app_icon::{AppIcon, AppIconConfig};
pub use runner::{GenerationReport, GenerationTarget, Overwrite, PlatformSync, run};
pub use selection::CargoSelection;
#[cfg(feature = "generate")]
mod generator;
#[cfg(feature = "generate")]
pub use generator::WHISKER_SDK_VERSION;
#[cfg(feature = "generate")]
mod generate;
#[cfg(feature = "generate")]
pub use generate::{generate, generate_with_runner, generate_with_selection, run_store};

#[cfg(feature = "generate")]
pub mod android;
#[cfg(feature = "generate")]
mod application;
#[cfg(feature = "generate")]
mod background;
#[cfg(feature = "generate")]
mod contract;
#[cfg(feature = "generate")]
pub mod dependency_graph;
#[cfg(feature = "generate")]
pub mod discovery;
#[cfg(feature = "generate")]
mod fingerprint;
#[cfg(feature = "generate")]
mod git_source;
#[cfg(feature = "generate")]
pub use git_source::GitSource;
#[cfg(feature = "generate")]
mod host_sdk;
#[cfg(feature = "generate")]
pub mod ios;
#[cfg(feature = "generate")]
pub mod ios_modules;
#[cfg(feature = "generate")]
mod link_modules;
#[cfg(feature = "generate")]
pub mod macos;
#[cfg(feature = "generate")]
pub mod modules;
#[cfg(feature = "generate")]
mod overwrites;
#[cfg(feature = "generate")]
mod plugin_order;
#[cfg(feature = "generate")]
pub mod project_compose;
#[cfg(feature = "generate")]
mod render;
#[cfg(feature = "generate")]
mod target_dir;
#[cfg(feature = "generate")]
mod verbatim;
#[cfg(feature = "generate")]
pub mod web;

#[cfg(feature = "generate")]
pub use android::{AndroidInputs, kotlin_module_glue, sync as sync_android};
#[cfg(feature = "generate")]
pub use dependency_graph::{PackageFolders, ProjectDependencyGraph};
#[cfg(feature = "generate")]
pub use discovery::{DiscoveredPlugin, discover_plugins};
#[cfg(feature = "generate")]
pub use ios::IosInputs;
#[cfg(feature = "generate")]
pub use macos::MacosInputs;
#[cfg(feature = "generate")]
pub use modules::{
    ModulePlatform, NativeManifestKind, ResolvedModule, ResolvedNativeManifest,
    ResolvedPlatformImplementation, build_modules_report, discover as discover_modules,
    refresh_gradle_module_cache,
};
#[cfg(feature = "generate")]
pub use project_compose::{ProjectComposition, ProjectEngine};
#[cfg(feature = "generate")]
pub use target_dir::cargo_target_dir;
#[cfg(feature = "generate")]
#[doc(hidden)]
pub use verbatim::without_verbatim_prefix;
#[cfg(feature = "generate")]
pub use web::WebInputs;
pub use whisker_config::*;

#[cfg(feature = "generate")]
mod project_files;
#[cfg(feature = "generate")]
mod project_plist;

#[cfg(feature = "generate")]
pub mod desktop;
#[cfg(feature = "generate")]
mod project_xml;
