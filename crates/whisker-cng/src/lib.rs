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
pub use runner::{GenerationReport, GenerationTarget, PlatformSync, run};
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
    ResolvedPlatformImplementation, ResolvedRustHostSource, ResolvedRustModuleContribution,
    build_modules_report, discover as discover_modules, refresh_gradle_module_cache,
};
#[cfg(feature = "generate")]
pub use project_compose::{ProjectComposition, ProjectEngine, ProjectStep};
#[cfg(feature = "generate")]
pub use target_dir::cargo_target_dir;
#[cfg(feature = "generate")]
#[doc(hidden)]
pub use verbatim::without_verbatim_prefix;
#[cfg(feature = "generate")]
pub use web::{WebInputs, sync as sync_web};
pub use whisker_config::*;

/// One Cargo module crate and target definition wired into a generated Rust Host.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg(feature = "generate")]
pub struct RustElementModuleInput {
    /// Cargo package name of the platform-neutral element crate.
    pub package: String,
    /// Absolute platform-neutral module crate directory.
    pub crate_path: std::path::PathBuf,
    /// Git source of the element crate, which is otherwise linked by path.
    pub git: Option<GitSource>,
    /// Registry version of the element crate, which is otherwise linked by path.
    pub registry_version: Option<String>,
    pub host: RustElementModuleHost,
}

/// Where the implementation for the target of a [`RustElementModuleInput`] is.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg(feature = "generate")]
pub enum RustElementModuleHost {
    /// A separate Host library.
    Package {
        name: String,
        dependency: RustHostDependency,
    },
    /// The module crate itself, behind this Cargo feature.
    Feature(String),
}

/// Cargo dependency source selected for a Rust Host contribution.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg(feature = "generate")]
pub enum RustHostDependency {
    /// Nested package available in a local path or git checkout.
    Path(std::path::PathBuf),
    /// Separately published Host package at the common module's version.
    Registry { version: String },
    /// Package in the same git repository as its module crate.
    Git(GitSource),
}

#[cfg(feature = "generate")]
fn rust_element_module_dependencies(modules: &[RustElementModuleInput]) -> String {
    modules
        .iter()
        .map(|module| {
            let (features, host) = match &module.host {
                RustElementModuleHost::Feature(feature) => {
                    (format!("features = [{feature:?}], "), String::new())
                }
                RustElementModuleHost::Package { name, dependency } => {
                    let dependency = match dependency {
                        RustHostDependency::Path(path) => {
                            format!("path = {:?}", path.display().to_string())
                        }
                        RustHostDependency::Registry { version } => {
                            format!("version = {:?}", format!("={version}"))
                        }
                        RustHostDependency::Git(git) => git.dependency_fields(),
                    };
                    let host = format!("\n{name} = {{ package = {name:?}, {dependency} }}");
                    (String::new(), host)
                }
            };
            // A path into the registry cache is a different source than the application's
            // registry requirement, so the element would be registered twice.
            let crate_dependency = match (&module.git, &module.registry_version) {
                (Some(git), _) => git.dependency_fields(),
                (None, Some(version)) => format!("version = {:?}", format!("={version}")),
                (None, None) => format!("path = {:?}", module.crate_path.display().to_string()),
            };
            format!(
                "{name} = {{ package = {name:?}, {crate_dependency}, {features}default-features = false }}{host}",
                name = module.package,
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(feature = "generate")]
fn rust_element_module_config(modules: &[RustElementModuleInput]) -> String {
    modules
        .iter()
        .filter_map(|module| {
            let RustElementModuleHost::Package { name, .. } = &module.host else {
                return None;
            };
            Some(format!(
                "\n            .with_module(\n                {}::__whisker_element_module_definition(),\n                {}::__whisker_module_definition(),\n            )",
                rust_crate_name(&module.package),
                rust_crate_name(name),
            ))
        })
        .collect()
}

#[cfg(feature = "generate")]
fn rust_crate_name(package: &str) -> String {
    package
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(all(test, feature = "generate"))]
mod rust_host_dependency_tests {
    use super::*;

    #[test]
    fn registry_host_dependency_is_pinned_to_the_common_module_version() {
        let dependencies = rust_element_module_dependencies(&[RustElementModuleInput {
            package: "whisker-example".into(),
            crate_path: "/cargo/registry/whisker-example-1.2.3".into(),
            git: None,
            registry_version: Some("1.2.3".into()),
            host: RustElementModuleHost::Package {
                name: "whisker-example-web".into(),
                dependency: RustHostDependency::Registry {
                    version: "1.2.3".into(),
                },
            },
        }]);

        assert!(dependencies.contains(
            "whisker-example-web = { package = \"whisker-example-web\", version = \"=1.2.3\" }"
        ));
        assert!(
            !dependencies
                .contains("whisker-example-web = { package = \"whisker-example-web\", path =")
        );
        assert!(dependencies.contains(
            "whisker-example = { package = \"whisker-example\", version = \"=1.2.3\", default-features = false }"
        ));
        assert!(!dependencies.contains("/cargo/registry"));
    }

    #[test]
    fn a_feature_turns_on_the_implementation_inside_the_module_crate() {
        let modules = [RustElementModuleInput {
            package: "whisker-example".into(),
            crate_path: "/packages/whisker-example".into(),
            git: None,
            registry_version: None,
            host: RustElementModuleHost::Feature("gtk".into()),
        }];
        assert_eq!(
            rust_element_module_dependencies(&modules),
            "whisker-example = { package = \"whisker-example\", path = \"/packages/whisker-example\", features = [\"gtk\"], default-features = false }"
        );
        assert_eq!(rust_element_module_config(&modules), "");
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
