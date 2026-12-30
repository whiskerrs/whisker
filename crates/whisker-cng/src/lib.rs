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

mod runner;
mod selection;
pub use runner::{GenerationReport, GenerationTarget, Overwrite, PlatformSync, run};
pub use selection::CargoSelection;
#[cfg(feature = "generate")]
mod generator;
#[cfg(feature = "generate")]
pub use generator::{WHISKER_SDK_VERSION, sync_for_target};
#[cfg(feature = "generate")]
mod project;
#[cfg(feature = "generate")]
pub use project::{generate, generate_with_runner, generate_with_selection, run_store};

#[cfg(feature = "generate")]
pub mod android;
#[cfg(feature = "generate")]
mod background;
#[cfg(feature = "generate")]
pub mod compose;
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
pub mod macos;
#[cfg(feature = "generate")]
pub mod modules;
#[cfg(feature = "generate")]
mod overwrites;
#[cfg(feature = "generate")]
mod plugin_order;
#[cfg(feature = "generate")]
pub mod plugins;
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
pub use compose::{EnabledTargets, Engine, SubprocessPlugin};
#[cfg(feature = "generate")]
pub use dependency_graph::ProjectDependencyGraph;
#[cfg(feature = "generate")]
pub use discovery::{DiscoveredPlugin, discover_plugins};
#[cfg(feature = "generate")]
pub use ios::{IosInputs, sync as sync_ios};
#[cfg(feature = "generate")]
pub use macos::{MacosInputs, sync as sync_macos};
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
pub use web::{WebInputs, sync as sync_web};
pub use whisker_config::*;

/// A module crate whose implementation a generated Rust Host turns on with a Cargo feature.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg(feature = "generate")]
pub struct RustModuleInput {
    /// Cargo package name of the module crate.
    pub package: String,
    /// Absolute directory of the module crate.
    pub crate_path: std::path::PathBuf,
    /// Git source of the module crate, which is otherwise linked by path.
    pub git: Option<GitSource>,
    /// Registry version of the module crate, which is otherwise linked by path.
    pub registry_version: Option<String>,
    /// Cargo feature that turns on the implementation.
    pub feature: String,
}

#[cfg(feature = "generate")]
fn rust_module_dependencies(modules: &[RustModuleInput]) -> String {
    modules
        .iter()
        .map(|module| {
            let source = match (&module.git, &module.registry_version) {
                (Some(git), _) => git.dependency_fields(),
                (None, Some(version)) => format!("version = {:?}", format!("={version}")),
                (None, None) => {
                    format!("path = {:?}", module.crate_path.display().to_string())
                }
            };
            format!(
                "{name} = {{ package = {name:?}, {source}, features = [{:?}], default-features = false }}",
                module.feature,
                name = module.package,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(all(test, feature = "generate"))]
mod rust_module_tests {
    use super::*;

    #[test]
    fn a_feature_turns_on_the_implementation_inside_the_module_crate() {
        let mut module = RustModuleInput {
            package: "whisker-example".into(),
            crate_path: "/packages/whisker-example".into(),
            git: None,
            registry_version: None,
            feature: "gtk".into(),
        };
        assert_eq!(
            rust_module_dependencies(std::slice::from_ref(&module)),
            "whisker-example = { package = \"whisker-example\", path = \"/packages/whisker-example\", features = [\"gtk\"], default-features = false }"
        );
        module.registry_version = Some("1.2.3".into());
        assert_eq!(
            rust_module_dependencies(&[module]),
            "whisker-example = { package = \"whisker-example\", version = \"=1.2.3\", features = [\"gtk\"], default-features = false }"
        );
    }
}

#[cfg(feature = "generate")]
mod project_files;
#[cfg(feature = "generate")]
mod project_plist;

#[cfg(feature = "generate")]
pub mod desktop;
#[cfg(feature = "generate")]
mod project_xml;
