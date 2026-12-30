//! Platform generation, plugin preparation, and Host version selection.

use crate::runner::{GenerationReport, GenerationTarget as Target, PlatformSync};
use crate::{DiscoveredPlugin, Engine, ProjectDependencyGraph, SubprocessPlugin};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use whisker_config::Config;

pub(crate) fn generate_config(
    manifest: &Path,
    config: Config,
    targets: &[Target],
    selection: &crate::CargoSelection,
) -> Result<GenerationReport> {
    anyhow::ensure!(
        selection.target.is_none() || targets.len() == 1,
        "--cargo-target requires exactly one generation platform"
    );
    let manifest = crate::without_verbatim_prefix(&manifest.canonicalize()?);
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path(&manifest)
        .no_deps()
        .exec()
        .context("resolve application workspace")?;
    let package = crate::project::package_at(&metadata, &manifest)
        .context("--manifest-path must identify an application package, not a virtual workspace")?;
    let crate_dir = manifest.parent().context("manifest has no parent")?;
    let workspace_root = &crate::without_verbatim_prefix(metadata.workspace_root.as_std_path());
    let targets = if targets.is_empty() {
        &Target::ALL[..]
    } else {
        targets
    };
    let mut projects = std::collections::BTreeMap::new();
    for &target in targets {
        if projects.contains_key(&target) {
            continue;
        }
        let selection = selection.for_platform(target);
        selection.validate_platform(target)?;
        let graph =
            ProjectDependencyGraph::resolve_with_selection(&manifest, &package.name, &selection)?;
        projects.insert(
            target,
            sync_with_graph(
                target,
                &config,
                crate_dir,
                workspace_root,
                &package.name,
                &graph,
                &selection,
            )?,
        );
    }
    Ok(GenerationReport {
        schema_version: 1,
        selection: selection.clone(),
        crate_dir: crate_dir.to_path_buf(),
        workspace_root: workspace_root.to_path_buf(),
        package: package.name.clone(),
        config,
        projects,
    })
}

/// Run the platform-appropriate sync for `target`. Returns the gen
/// directory the caller should hand to gradle / xcodebuild — useful
/// even for the fast-path (`regenerated == false`) case.
pub fn sync_for_target(
    target: Target,
    app_config: &Config,
    crate_dir: &Path,
    workspace_root: &Path,
    package: &str,
) -> Result<PlatformSync> {
    let selection = crate::CargoSelection::load(workspace_root, package, target)?;
    let graph = ProjectDependencyGraph::resolve_with_selection(
        &workspace_root.join("Cargo.toml"),
        package,
        &selection,
    )
    .with_context(|| format!("resolve Whisker dependencies for `{package}`"))?;
    sync_with_graph(
        target,
        app_config,
        crate_dir,
        workspace_root,
        package,
        &graph,
        &selection,
    )
}

fn sync_with_graph(
    target: Target,
    app_config: &Config,
    crate_dir: &Path,
    workspace_root: &Path,
    package: &str,
    graph: &ProjectDependencyGraph,
    selection: &crate::CargoSelection,
) -> Result<PlatformSync> {
    selection.validate_platform(target)?;
    if matches!(
        target,
        Target::Web | Target::Macos | Target::Windows | Target::Linux
    ) {
        anyhow::ensure!(
            selection
                .features
                .iter()
                .all(|feature| !feature.contains('/')),
            "Cargo Host generation requires application feature names; declare a Cargo feature in the application to forward dependency features"
        );
    }
    let result = match target {
        Target::Android => sync_android(
            app_config,
            crate_dir,
            workspace_root,
            package,
            graph,
            selection,
        ),
        Target::Ios => sync_ios(
            app_config,
            crate_dir,
            workspace_root,
            package,
            graph,
            selection,
        ),
        Target::Macos => sync_macos(
            app_config,
            crate_dir,
            workspace_root,
            package,
            graph,
            selection,
        ),
        Target::Windows | Target::Linux => sync_desktop(
            target,
            app_config,
            crate_dir,
            workspace_root,
            package,
            graph,
            selection,
        ),
        Target::Web => sync_web(
            app_config,
            crate_dir,
            workspace_root,
            package,
            graph,
            selection,
        ),
    }?;
    selection.save(&result.gen_dir)?;
    graph.save(&result.gen_dir)?;
    Ok(result)
}

/// SDK version pinned into the cng-generated
/// `app/build.gradle.kts` (`rs.whisker:whisker-runtime-android:<this>`).
/// Bumped alongside the `sdk-v*` release tag.
///
/// Not every `sdk-v*` tag needs a bump here — read the SDK diff and
/// move this only when apps must pick the release up, such as a Host
/// runtime ABI change or a Kotlin API consumed by applications/modules.
// 0.1.21 is the first published Android SDK release that ships WhiskerView in
// the standalone whisker-runtime-android AAR. 0.1.20 failed before publishing.
pub const WHISKER_SDK_VERSION: &str = "0.1.30";
/// Gradle plugin version pinned into the generated
/// `settings.gradle.kts` `pluginManagement.plugins` + `plugins`
/// blocks. Bumped independently from the SDK via the
/// `gradle-plugin-v*` release tag. The Settings plugin and the
/// Project plugin ship as separate Maven artifacts but share this
/// version.
// 0.5.0 ships the package-scoped module-report contract and the build-process
// fixes required by the standalone new-architecture Android Host.
const WHISKER_GRADLE_PLUGIN_VERSION: &str = "0.5.1";
const WHISKER_MAVEN_URL: &str = "https://whiskerrs.github.io/whisker/maven";

fn sync_android(
    app_config: &Config,
    crate_dir: &Path,
    workspace_root: &Path,
    package: &str,
    graph: &ProjectDependencyGraph,
    selection: &crate::CargoSelection,
) -> Result<PlatformSync> {
    // The Settings plugin reads `workspace` as a `file(...)`, which
    // Gradle resolves relative to `gen/android/`. Pass an absolute
    // path — the template embeds it verbatim, and absolute keeps the
    // generated tree independent of where `gen/android` sits on disk.
    let workspace_path = workspace_root.to_path_buf();
    let discovered = &graph.cng_plugins;
    let builtins = Engine::with_builtins();
    anyhow::ensure!(
        discovered.iter().all(|p| !builtins.contains_plugin(&p.name)
            && p.name != crate::android::application::ApplicationPlugin::NAME),
        "discovered Android plugins must not reuse a built-in plugin name"
    );

    let binaries = build_discovered_plugins(workspace_root, package, selection, discovered)?;
    let has_legacy = discovered
        .iter()
        .any(|p| p.protocol == crate::discovery::PluginProtocol::Legacy);
    let mut legacy = if has_legacy {
        Engine::with_builtins()
    } else {
        Engine::new()
    }
    .with_app_crate_dir(crate_dir);
    let mut project_binaries = Vec::new();
    for (plugin, binary) in discovered.iter().zip(binaries) {
        match plugin.protocol {
            crate::discovery::PluginProtocol::Legacy => {
                legacy.register_subprocess(
                    SubprocessPlugin::new(&plugin.name, binary)
                        .after(plugin.after.clone())
                        .before(plugin.before.clone()),
                );
            }
            crate::discovery::PluginProtocol::Project => {
                project_binaries.push((&plugin.name, binary));
            }
        }
    }
    // A legacy binary sees only the legacy context, before application declarations.
    // Never send the declarative IR through a context-replacement mobile binary.
    let project_names: std::collections::BTreeSet<_> = discovered
        .iter()
        .filter(|p| p.protocol == crate::discovery::PluginProtocol::Project)
        .map(|p| p.name.as_str())
        .chain([crate::android::application::ApplicationPlugin::NAME])
        .collect();
    let mut legacy_config: Config = serde_json::from_value(serde_json::to_value(app_config)?)?;
    legacy_config
        .plugins
        .retain(|name, _| has_legacy && !project_names.contains(name.as_str()));
    let mut project_config: Config = serde_json::from_value(serde_json::to_value(app_config)?)?;
    project_config
        .plugins
        .retain(|name, _| !has_legacy || project_names.contains(name.as_str()));
    let mut inputs = crate::android::inputs_from_with_engine(
        &legacy,
        &legacy_config,
        package.replace('-', "_"),
        workspace_path,
        package.to_string(),
        WHISKER_SDK_VERSION.to_string(),
        WHISKER_GRADLE_PLUGIN_VERSION.to_string(),
        WHISKER_MAVEN_URL.to_string(),
    )?;
    inputs.whisker_host_sdk_path = graph.host_sdk.clone();
    let template_version = inputs.template_version;
    let mut projects = if has_legacy {
        // Built-in and legacy changes are already in inputs. The application
        // plugin imports them once, before the new project contributions.
        crate::ProjectEngine::with_initializer(crate::android::application::ApplicationPlugin::new(
            inputs,
        ))
    } else {
        crate::ProjectEngine::with_android_application(inputs)
    }
    .with_app_crate_dir(crate_dir);
    for (name, binary) in project_binaries {
        projects.register_subprocess(name, binary);
    }
    let result = projects
        .compose(
            &project_config,
            &whisker_plugin::project::ProjectIr::Android(Box::default()),
        )
        .context("compose Android project plugins")?;
    let whisker_plugin::project::ProjectIr::Android(project) = result.project else {
        unreachable!("project engine preserves platform")
    };
    anyhow::ensure!(
        project.application == ":app" && project.modules[":app"].directory.as_str() == "app",
        "Whisker Android build driver requires primary module :app at app; additional modules may use other paths"
    );
    let mut project = *project;
    crate::android::add_module_glue(&mut project, &graph.modules)?;
    let inputs = crate::android::AndroidProjectInputs {
        project,
        app_crate_dir: Some(crate_dir.to_path_buf()),
        cargo_selection: selection.clone(),
        template_version,
    };
    let gen_dir = crate_dir.join("gen/android");
    let template_version = inputs.template_version;
    let regenerated =
        crate::android::sync_project(&gen_dir, &inputs).context("render gen/android")?;
    // Gradle is the build driver after CNG finishes. Seed the module report
    // that the Settings/Project plugins share so a fresh generated project
    // can immediately run `./gradlew assembleDebug` without a preceding
    // `whisker run` or `whisker build` invocation.
    let mut report = crate::modules::build_modules_report_from_resolved(
        workspace_root,
        package,
        &graph.modules,
    )?;
    report.selection = selection.clone();
    crate::modules::write_gradle_report(workspace_root, &report)
        .context("stage Android module dependency report")?;
    Ok(PlatformSync {
        gen_dir,
        regenerated,
        template_version: Some(template_version),
    })
}

fn sync_ios(
    app_config: &Config,
    crate_dir: &Path,
    workspace_root: &Path,
    package: &str,
    graph: &ProjectDependencyGraph,
    selection: &crate::CargoSelection,
) -> Result<PlatformSync> {
    let gen_dir = crate_dir.join("gen/ios");
    let discovered = &graph.cng_plugins;
    let builtin = Engine::with_builtins();
    anyhow::ensure!(
        discovered.iter().all(|p| !builtin.contains_plugin(&p.name)
            && p.name != crate::ios::application::ApplicationPlugin::NAME),
        "discovered iOS plugins must not reuse a built-in plugin name"
    );
    let has_legacy = discovered
        .iter()
        .any(|p| p.protocol == crate::discovery::PluginProtocol::Legacy);
    let mut legacy = if has_legacy {
        Engine::with_builtins()
    } else {
        Engine::new()
    }
    .with_app_crate_dir(crate_dir);
    let mut project_binaries = Vec::new();
    for (plugin, binary) in discovered.iter().zip(build_discovered_plugins(
        workspace_root,
        package,
        selection,
        discovered,
    )?) {
        match plugin.protocol {
            crate::discovery::PluginProtocol::Legacy => {
                legacy.register_subprocess(
                    SubprocessPlugin::new(&plugin.name, binary)
                        .after(plugin.after.clone())
                        .before(plugin.before.clone()),
                );
            }
            crate::discovery::PluginProtocol::Project => {
                project_binaries.push((&plugin.name, binary));
            }
        }
    }
    let project_names: std::collections::BTreeSet<_> = discovered
        .iter()
        .filter(|p| p.protocol == crate::discovery::PluginProtocol::Project)
        .map(|p| p.name.as_str())
        .chain([crate::ios::application::ApplicationPlugin::NAME])
        .collect();
    let mut legacy_config: Config = serde_json::from_value(serde_json::to_value(app_config)?)?;
    legacy_config
        .plugins
        .retain(|name, _| has_legacy && !project_names.contains(name.as_str()));
    let mut project_config: Config = serde_json::from_value(serde_json::to_value(app_config)?)?;
    project_config
        .plugins
        .retain(|name, _| !has_legacy || project_names.contains(name.as_str()));
    let mut inputs = crate::ios::inputs_from_with_engine(
        &legacy,
        &legacy_config,
        gen_dir.join("whisker_modules"),
        workspace_root.to_path_buf(),
        package.to_string(),
    )?;
    inputs.cargo_selection = selection.clone();
    inputs.modules = graph.modules.clone();
    inputs.host_sdk = swift_host_sdk(crate_dir, graph)?;
    let project_name = inputs.scheme.clone();
    let template_version = inputs.template_version;
    let mut projects = if has_legacy {
        crate::ProjectEngine::with_initializer(crate::ios::application::ApplicationPlugin::new(
            inputs,
        ))
    } else {
        crate::ProjectEngine::with_ios_application(inputs)
    }
    .with_app_crate_dir(crate_dir);
    for (name, binary) in project_binaries {
        projects.register_subprocess(name, binary);
    }
    let result = projects
        .compose(
            &project_config,
            &whisker_plugin::project::ProjectIr::Ios(Default::default()),
        )
        .context("compose iOS project plugins")?;
    let whisker_plugin::project::ProjectIr::Ios(project) = result.project else {
        unreachable!()
    };
    anyhow::ensure!(
        project
            .apple
            .schemes
            .get(&project_name)
            .is_some_and(|s| s.run_target.as_ref() == Some(&project.apple.application))
            && project.apple.targets[&project.apple.application].product_name == project_name,
        "Whisker iOS build driver requires the configured main scheme and application product name"
    );
    let regenerated = crate::ios::sync_project(
        &gen_dir,
        &crate::ios::IosProjectInputs {
            project,
            links: crate::ios_modules::module_links(
                &graph.modules,
                crate::modules::ModulePlatform::Ios,
            )?,
            project_name,
            app_crate_dir: Some(crate_dir.to_path_buf()),
            cargo_selection: selection.clone(),
            template_version,
        },
    )
    .context("render gen/ios")?;
    Ok(PlatformSync {
        gen_dir,
        regenerated,
        template_version: Some(template_version),
    })
}

/// Swift package root for the Host SDK resolved with the Rust crates.
fn swift_host_sdk(crate_dir: &Path, graph: &ProjectDependencyGraph) -> Result<Option<PathBuf>> {
    graph
        .host_sdk
        .as_deref()
        .map(|root| crate::host_sdk::swift_package_root(&crate_dir.join("gen"), root))
        .transpose()
}

fn sync_macos(
    app_config: &Config,
    crate_dir: &Path,
    workspace_root: &Path,
    package: &str,
    graph: &ProjectDependencyGraph,
    selection: &crate::CargoSelection,
) -> Result<PlatformSync> {
    let gen_dir = crate_dir.join("gen/macos");
    let mut inputs = crate::macos::inputs_from(
        app_config,
        package.to_string(),
        crate_dir.to_path_buf(),
        workspace_root.to_path_buf(),
    )?;
    inputs.cargo_selection = selection.clone();
    inputs.modules = graph.modules.clone();
    inputs.host_sdk = swift_host_sdk(crate_dir, graph)?;
    let template_version = inputs.template_version;
    let project_name = inputs.app_name.clone();
    let discovered: Vec<_> = graph
        .cng_plugins
        .iter()
        .filter(|p| p.protocol == crate::discovery::PluginProtocol::Project)
        .cloned()
        .collect();
    let builtin = Engine::with_builtins();
    anyhow::ensure!(
        discovered.iter().all(|p| !builtin.contains_plugin(&p.name)
            && p.name != crate::macos::application::ApplicationPlugin::NAME),
        "discovered macOS plugins must not reuse a built-in plugin name"
    );
    let mut project_config: Config = serde_json::from_value(serde_json::to_value(app_config)?)?;
    for plugin in graph
        .cng_plugins
        .iter()
        .filter(|p| p.protocol == crate::discovery::PluginProtocol::Legacy)
    {
        project_config.plugins.remove(&plugin.name);
    }
    let mut engine =
        crate::ProjectEngine::with_macos_application(inputs).with_app_crate_dir(crate_dir);
    for (plugin, binary) in discovered.iter().zip(build_discovered_plugins(
        workspace_root,
        package,
        selection,
        &discovered,
    )?) {
        engine.register_subprocess(&plugin.name, binary);
    }
    let result = engine
        .compose(
            &project_config,
            &whisker_plugin::project::ProjectIr::Macos(Default::default()),
        )
        .context("compose macOS project plugins")?;
    let whisker_plugin::project::ProjectIr::Macos(project) = result.project else {
        unreachable!()
    };
    anyhow::ensure!(
        project
            .apple
            .schemes
            .get(&project_name)
            .is_some_and(|s| s.run_target.as_ref() == Some(&project.apple.application))
            && project.apple.targets[&project.apple.application].product_name == project_name,
        "Whisker macOS build driver requires the configured main scheme and application product name"
    );
    let regenerated = crate::macos::sync_project(
        &gen_dir,
        &crate::macos::MacosProjectInputs {
            project,
            links: crate::ios_modules::module_links(
                &graph.modules,
                crate::modules::ModulePlatform::Macos,
            )?,
            project_name,
            app_crate_dir: Some(crate_dir.to_path_buf()),
            cargo_selection: selection.clone(),
            template_version,
        },
    )
    .context("render gen/macos")?;
    Ok(PlatformSync {
        gen_dir,
        regenerated,
        template_version: Some(template_version),
    })
}

/// Cargo dependency on the Rust Host crate in `platforms/<platform>`, from
/// the source the application resolved `whisker` from.
fn rust_host_dependency(
    workspace_root: &Path,
    graph: &ProjectDependencyGraph,
    platform: &str,
) -> String {
    let in_tree_host = workspace_root.join("platforms").join(platform);
    let source_host = graph
        .host_sdk
        .as_ref()
        .map(|root| root.join("platforms").join(platform));
    if in_tree_host.join("Cargo.toml").is_file() {
        format!("{{ path = {:?} }}", in_tree_host.display().to_string())
    } else if let Some(git) = &graph.whisker_git {
        format!("{{ {} }}", git.dependency_fields())
    } else if let Some(host) = source_host.filter(|host| host.join("Cargo.toml").is_file()) {
        format!("{{ path = {:?} }}", host.display().to_string())
    } else {
        format!("{:?}", env!("CARGO_PKG_VERSION"))
    }
}

/// Element modules with a Rust Host for `platform`, each named from the
/// source its package resolved from.
fn rust_element_modules(
    graph: &ProjectDependencyGraph,
    platform: crate::modules::ModulePlatform,
) -> Vec<crate::RustElementModuleInput> {
    graph
        .modules
        .iter()
        .filter_map(|module| {
            let host = if let Some(feature) = module.host_feature(platform) {
                crate::RustElementModuleHost::Feature(feature.to_owned())
            } else {
                let contribution = module.rust_host(platform)?.clone();
                let dependency = match (contribution.source, &module.git) {
                    (crate::modules::ResolvedRustHostSource::Path(_), Some(git)) => {
                        crate::RustHostDependency::Git(git.clone())
                    }
                    (crate::modules::ResolvedRustHostSource::Path(path), None) => {
                        crate::RustHostDependency::Path(path)
                    }
                    (crate::modules::ResolvedRustHostSource::Registry { version }, _) => {
                        crate::RustHostDependency::Registry { version }
                    }
                };
                crate::RustElementModuleHost::Package {
                    name: contribution.package,
                    dependency,
                }
            };
            Some(crate::RustElementModuleInput {
                package: module.package.clone(),
                crate_path: module.manifest_dir.clone(),
                git: module.git.clone(),
                registry_version: module.registry_version.clone(),
                host,
            })
        })
        .collect()
}

fn sync_desktop(
    target: Target,
    app_config: &Config,
    crate_dir: &Path,
    workspace_root: &Path,
    package: &str,
    graph: &ProjectDependencyGraph,
    selection: &crate::CargoSelection,
) -> Result<PlatformSync> {
    let gen_dir = crate_dir.join("gen").join(target.as_str());
    let dependency = rust_host_dependency(workspace_root, graph, target.as_str());
    let mut inputs = crate::desktop::inputs_from(
        app_config,
        target,
        package.to_string(),
        crate_dir.to_path_buf(),
        dependency,
    )?;
    inputs.cargo_selection = selection.clone();
    let module_platform = if target == Target::Windows {
        crate::modules::ModulePlatform::Windows
    } else {
        crate::modules::ModulePlatform::Linux
    };
    inputs.element_modules = rust_element_modules(graph, module_platform);
    if target == Target::Windows {
        inputs.windows_sources = graph
            .modules
            .iter()
            .filter_map(|module| module.windows_sources().map(Path::to_path_buf))
            .collect();
    }
    let application_name = if target == Target::Windows {
        crate::desktop::application::WindowsApplicationPlugin::NAME
    } else {
        crate::desktop::application::LinuxApplicationPlugin::NAME
    };
    let empty = inputs.empty_project()?;
    let discovered: Vec<_> = graph
        .cng_plugins
        .iter()
        .filter(|p| p.protocol == crate::discovery::PluginProtocol::Project)
        .cloned()
        .collect();
    let builtin = Engine::with_builtins();
    anyhow::ensure!(
        discovered
            .iter()
            .all(|p| !builtin.contains_plugin(&p.name) && p.name != application_name),
        "discovered desktop plugins must not reuse a built-in plugin name"
    );
    let mut project_config: Config = serde_json::from_value(serde_json::to_value(app_config)?)?;
    for plugin in graph
        .cng_plugins
        .iter()
        .filter(|p| p.protocol == crate::discovery::PluginProtocol::Legacy)
    {
        project_config.plugins.remove(&plugin.name);
    }
    let mut engine = if target == Target::Windows {
        crate::ProjectEngine::with_windows_application(inputs)
    } else {
        crate::ProjectEngine::with_linux_application(inputs)
    }
    .with_app_crate_dir(crate_dir);
    for (plugin, binary) in discovered.iter().zip(build_discovered_plugins(
        workspace_root,
        package,
        selection,
        &discovered,
    )?) {
        engine.register_subprocess(&plugin.name, binary);
    }
    let result = engine
        .compose(&project_config, &empty)
        .context("compose desktop project plugins")?;
    let regenerated = crate::desktop::sync_project(
        &gen_dir,
        &crate::desktop::DesktopProjectInputs {
            project: result.project,
            app_crate_dir: Some(crate_dir.to_path_buf()),
            cargo_selection: selection.clone(),
        },
    )?;
    Ok(PlatformSync {
        gen_dir,
        regenerated,
        template_version: Some(1),
    })
}

fn sync_web(
    app_config: &Config,
    crate_dir: &Path,
    workspace_root: &Path,
    package: &str,
    graph: &ProjectDependencyGraph,
    selection: &crate::CargoSelection,
) -> Result<PlatformSync> {
    let gen_dir = crate_dir.join("gen/web");
    let dependency = rust_host_dependency(workspace_root, graph, "web");
    let mut inputs = crate::web::inputs_from(
        app_config,
        package.to_string(),
        crate_dir.to_path_buf(),
        dependency,
    )?;
    inputs.cargo_selection = selection.clone();
    inputs.element_modules = rust_element_modules(graph, crate::modules::ModulePlatform::Web);
    inputs.typescript_modules = crate::web::typescript_modules(&graph.modules)?;
    let typescript = inputs
        .typescript_modules
        .iter()
        .map(|module| (module.package.clone(), module.sources.clone()))
        .collect();
    let template_version = inputs.template_version;
    let base_path = inputs.base_path.clone();
    let generated_package = inputs.generated_package.clone();
    // Legacy mobile plugins have no Web context. Preserve their previous no-op
    // behavior without starting their executables; new project plugins run here.
    let discovered: Vec<_> = graph
        .cng_plugins
        .iter()
        .filter(|p| p.protocol == crate::discovery::PluginProtocol::Project)
        .cloned()
        .collect();
    let builtin = Engine::with_builtins();
    anyhow::ensure!(
        discovered.iter().all(|p| !builtin.contains_plugin(&p.name)
            && p.name != crate::web::application::ApplicationPlugin::NAME),
        "discovered Web plugins must not reuse a built-in plugin name"
    );
    let mut project_config: Config = serde_json::from_value(serde_json::to_value(app_config)?)?;
    for plugin in graph
        .cng_plugins
        .iter()
        .filter(|p| p.protocol == crate::discovery::PluginProtocol::Legacy)
    {
        project_config.plugins.remove(&plugin.name);
    }
    let mut engine =
        crate::ProjectEngine::with_web_application(inputs).with_app_crate_dir(crate_dir);
    for (plugin, binary) in discovered.iter().zip(build_discovered_plugins(
        workspace_root,
        package,
        selection,
        &discovered,
    )?) {
        engine.register_subprocess(&plugin.name, binary);
    }
    let result = engine
        .compose(
            &project_config,
            &whisker_plugin::project::ProjectIr::Web(Box::default()),
        )
        .context("compose Web project plugins")?;
    let whisker_plugin::project::ProjectIr::Web(project) = result.project else {
        unreachable!()
    };
    anyhow::ensure!(
        project.base_path == base_path,
        "Web build/run driver requires the configured base_path; set it in Config.web"
    );
    anyhow::ensure!(
        project
            .wasm
            .as_ref()
            .is_some_and(|w| w.package == generated_package),
        "Web build/run driver requires the configured generated package name"
    );
    let regenerated = crate::web::sync_project(
        &gen_dir,
        &crate::web::WebProjectInputs {
            project: *project,
            typescript,
            app_crate_dir: Some(crate_dir.to_path_buf()),
            cargo_selection: selection.clone(),
            template_version,
        },
    )
    .context("render gen/web")?;
    Ok(PlatformSync {
        gen_dir,
        regenerated,
        template_version: Some(template_version),
    })
}

/// Compile plugin executables into the workspace's Cargo target directory.
///
/// Plugins are discovered from the application's selected Cargo graph, so a
/// plugin crate may be reachable only through an application feature (an
/// optional dependency). Cargo cannot address such a package unless the build
/// enables that feature, so the plugin is built with the application's feature
/// selection. Plugins always run on the host, so `selection.target` is unused.
fn build_discovered_plugins(
    workspace_root: &Path,
    app_package: &str,
    selection: &crate::CargoSelection,
    discovered: &[DiscoveredPlugin],
) -> Result<Vec<PathBuf>> {
    if discovered.is_empty() {
        return Ok(Vec::new());
    }
    let host = host_target()?;
    let members = workspace_member_dirs(workspace_root)?;
    let mut binaries = Vec::new();
    for plugin in discovered {
        let is_member = std::fs::canonicalize(&plugin.source_manifest_dir)
            .is_ok_and(|dir| members.contains(&dir));
        let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .arg("build")
            .arg("--quiet")
            .arg("--manifest-path")
            .arg(workspace_root.join("Cargo.toml"))
            .args(plugin_package_args(
                app_package,
                selection,
                plugin,
                is_member,
            ))
            .arg("--bin")
            .arg(&plugin.bin_target_name)
            .arg("--target")
            .arg(&host)
            .arg("--target-dir")
            .arg(crate::cargo_target_dir(workspace_root))
            .arg("--message-format=json-render-diagnostics")
            .current_dir(workspace_root)
            .output()
            .with_context(|| format!("build CNG plugin `{}`", plugin.name))?;
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        anyhow::ensure!(
            output.status.success(),
            "CNG plugin `{}` build failed: {}",
            plugin.name,
            output.status
        );
        let binary = cargo_metadata::Message::parse_stream(std::io::Cursor::new(&output.stdout))
            .filter_map(Result::ok)
            .find_map(|message| match message {
                cargo_metadata::Message::CompilerArtifact(artifact)
                    if artifact.target.name == plugin.bin_target_name =>
                {
                    artifact.executable
                }
                _ => None,
            })
            .with_context(|| format!("no executable produced for plugin `{}`", plugin.name))?;
        binaries.push(binary.into_std_path_buf());
    }
    Ok(binaries)
}

/// Canonical directories of the workspace members.
fn workspace_member_dirs(workspace_root: &Path) -> Result<std::collections::HashSet<PathBuf>> {
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path(workspace_root.join("Cargo.toml"))
        .no_deps()
        .exec()
        .context("resolve workspace members for CNG plugins")?;
    Ok(metadata
        .workspace_packages()
        .into_iter()
        .filter_map(|package| package.manifest_path.parent())
        .filter_map(|dir| std::fs::canonicalize(dir).ok())
        .collect())
}

/// Package selection for one plugin build.
///
/// A workspace member is always addressable, and Cargo applies feature flags
/// to every selected member, so it is built alone to keep its own default
/// features. Any other package exists in the resolve only through the
/// application's selected features: select the application too and qualify
/// its feature names (`--features` on a non-member alone is rejected).
/// `--no-default-features` then reaches only the application, because Cargo
/// never applies command-line features to packages outside the workspace.
fn plugin_package_args(
    app_package: &str,
    selection: &crate::CargoSelection,
    plugin: &DiscoveredPlugin,
    is_member: bool,
) -> Vec<String> {
    if is_member {
        return vec!["--package".into(), plugin.source_crate.clone()];
    }
    let mut args = vec![
        "--package".into(),
        app_package.into(),
        "--package".into(),
        plugin.source_crate.clone(),
    ];
    if selection.no_default_features {
        args.push("--no-default-features".into());
    }
    for feature in selection
        .features
        .iter()
        .flat_map(|s| s.split(|c: char| c == ',' || c.is_whitespace()))
        .filter(|s| !s.is_empty())
    {
        args.push("--features".into());
        // `dep/feature` already names its package; a bare name belongs to
        // the application and would be ambiguous with two selected packages.
        args.push(if feature.contains('/') {
            feature.to_owned()
        } else {
            format!("{app_package}/{feature}")
        });
    }
    args
}

pub(crate) fn host_target() -> Result<String> {
    let output = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg("-vV")
        .output()
        .context("read Rust host target")?;
    anyhow::ensure!(output.status.success(), "rustc -vV failed");
    String::from_utf8(output.stdout)?
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_owned))
        .context("rustc did not report a host target")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tempdir() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "whisker-cng-project-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn fixture_modules_are_wired_into_generated_hosts() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("tests/cng-module-fixture");
        let crate_dir = tempdir();
        let mut config = Config::default();
        config
            .name("CNG Module Fixture")
            .bundle_id("rs.whisker.cngfixture");

        let macos = sync_for_target(
            Target::Macos,
            &config,
            &crate_dir,
            &workspace,
            "cng-module-fixture",
        )
        .unwrap();
        let macos_registrar = std::fs::read_to_string(
            macos
                .gen_dir
                .join("whisker_modules/Sources/WhiskerModules/RegisterAll.swift"),
        )
        .unwrap();
        assert!(macos_registrar.contains("_whiskerRegisterModules_CngTestWidget()"));
        assert!(!macos_registrar.contains("CngTestService"));

        let web = sync_for_target(
            Target::Web,
            &config,
            &crate_dir,
            &workspace,
            "cng-module-fixture",
        )
        .unwrap();
        let web_source = std::fs::read_to_string(web.gen_dir.join("src/lib.rs")).unwrap();
        assert!(web_source.contains("cng_test_widget::__whisker_element_module_definition()"));
        assert!(web_source.contains("cng_test_widget_web::__whisker_module_definition()"));
        assert!(web_source.contains("cng_test_service_web::__whisker_module_definition()"));

        let ios = sync_for_target(
            Target::Ios,
            &config,
            &crate_dir,
            &workspace,
            "cng-module-fixture",
        )
        .unwrap();
        let package =
            std::fs::read_to_string(ios.gen_dir.join("whisker_modules/Package.swift")).unwrap();
        let registrar = std::fs::read_to_string(
            ios.gen_dir
                .join("whisker_modules/Sources/WhiskerModules/RegisterAll.swift"),
        )
        .unwrap();
        assert!(package.contains("CngTestWidget"));
        assert!(registrar.contains("_whiskerRegisterModules_CngTestWidget()"));
        assert!(!registrar.contains("CngTestService"));
        std::fs::remove_dir_all(crate_dir).ok();
    }

    fn git_graph(modules: Vec<crate::ResolvedModule>) -> ProjectDependencyGraph {
        ProjectDependencyGraph {
            modules,
            cng_plugins: Vec::new(),
            host_sdk: Some(PathBuf::from("/cargo/git/checkouts/whisker-1/1dc9ebc")),
            whisker_git: crate::GitSource::parse(
                "git+https://github.com/whiskerrs/whisker?branch=next#1dc9ebcdbaba82ec",
            ),
        }
    }

    #[test]
    fn rust_hosts_share_the_git_source_of_whisker() {
        let dependency = rust_host_dependency(&tempdir(), &git_graph(Vec::new()), "web");
        assert_eq!(
            dependency,
            r#"{ git = "https://github.com/whiskerrs/whisker", branch = "next" }"#
        );
    }

    #[test]
    fn git_modules_link_their_crate_and_host_from_git() {
        let module = crate::ResolvedModule {
            package: "whisker-example".into(),
            manifest_dir: PathBuf::from(
                "/cargo/git/checkouts/whisker-1/1dc9ebc/packages/whisker-example",
            ),
            ios_swift_sources: Vec::new(),
            android_kotlin_sources: Vec::new(),
            android_jni_sources: Vec::new(),
            platforms: crate::modules::ResolvedModulePlatforms {
                web: Some(crate::ResolvedPlatformImplementation::RustHost(
                    crate::ResolvedRustModuleContribution {
                        package: "whisker-example-web".into(),
                        source: crate::ResolvedRustHostSource::Path(PathBuf::from(
                            "/cargo/git/checkouts/whisker-1/1dc9ebc/packages/whisker-example/web",
                        )),
                    },
                )),
                ..Default::default()
            },
            git: crate::GitSource::parse(
                "git+https://github.com/whiskerrs/whisker?branch=next#1dc9ebcdbaba82ec",
            ),
            registry_version: None,
            lib_source: None,
        };
        let dependencies = crate::rust_element_module_dependencies(&rust_element_modules(
            &git_graph(vec![module]),
            crate::modules::ModulePlatform::Web,
        ));
        let git = r#"git = "https://github.com/whiskerrs/whisker", branch = "next""#;
        assert!(dependencies.contains(&format!(
            r#"whisker-example = {{ package = "whisker-example", {git}, default-features = false }}"#
        )));
        assert!(dependencies.contains(&format!(
            r#"whisker-example-web = {{ package = "whisker-example-web", {git} }}"#
        )));
        assert!(!dependencies.contains("/cargo/git/checkouts"));
    }

    /// Write a library package with a plugin `[[bin]]` that fails to compile
    /// unless its own default feature is enabled.
    fn plugin_package(dir: &Path) {
        std::fs::create_dir_all(dir.join("src/bin")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "").unwrap();
        std::fs::write(
            dir.join("src/bin/plug_cng.rs"),
            "#[cfg(not(feature = \"own\"))]\ncompile_error!(\"default feature disabled\");\nfn main() {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = 'plug'\nversion = '0.1.0'\nedition = '2021'\n\
             [features]\ndefault = ['own']\nown = []\n\
             [[bin]]\nname = 'plug-cng'\npath = 'src/bin/plug_cng.rs'\n\
             [package.metadata.whisker.plugins.plug-cng]\nbin = 'plug-cng'\n",
        )
        .unwrap();
    }

    fn app_package(dir: &Path, manifest: &str) {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "").unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = 'app'\nversion = '0.1.0'\nedition = '2021'\n{manifest}"),
        )
        .unwrap();
    }

    fn build_selected_plugins(
        workspace_root: &Path,
        manifest: &Path,
        selection: &crate::CargoSelection,
    ) -> Result<Vec<PathBuf>> {
        let graph = ProjectDependencyGraph::resolve_with_selection(manifest, "app", selection)?;
        assert_eq!(
            graph
                .cng_plugins
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["plug-cng"]
        );
        build_discovered_plugins(workspace_root, "app", selection, &graph.cng_plugins)
    }

    #[test]
    fn plugins_behind_application_features_build_with_that_selection() {
        // A standalone app workspace, as `whisker new` generates, where the
        // plugin crate is reachable only through the `voice` feature.
        let root = tempdir();
        plugin_package(&root.join("plug"));
        app_package(
            &root.join("app"),
            "[workspace]\n[features]\ndefault = []\nvoice = ['dep:plug']\n\
             [dependencies]\nplug = { path = '../plug', optional = true }\n",
        );
        let workspace = root.join("app");
        let selection = crate::CargoSelection {
            features: vec!["voice".into()],
            no_default_features: true,
            target: None,
        }
        .for_platform(Target::Ios);
        let binaries =
            build_selected_plugins(&workspace, &workspace.join("Cargo.toml"), &selection).unwrap();
        assert_eq!(binaries.len(), 1);
        assert!(binaries[0].is_file(), "{}", binaries[0].display());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn workspace_member_plugins_keep_their_own_default_features() {
        // `--no-default-features` applies to every selected member, so a
        // member plugin must not be built alongside the application.
        let root = tempdir();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nresolver = '2'\nmembers = ['app', 'plug']\n",
        )
        .unwrap();
        plugin_package(&root.join("plug"));
        app_package(
            &root.join("app"),
            "[features]\nvoice = ['dep:plug']\n\
             [dependencies]\nplug = { path = '../plug', optional = true, default-features = false }\n",
        );
        let selection = crate::CargoSelection {
            features: vec!["voice".into()],
            no_default_features: true,
            target: None,
        }
        .for_platform(Target::Ios);
        let binaries = build_selected_plugins(&root, &root.join("Cargo.toml"), &selection).unwrap();
        assert!(binaries[0].is_file(), "{}", binaries[0].display());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn plugin_package_args_select_the_application_for_external_plugins() {
        let plugin = DiscoveredPlugin {
            name: "plug-cng".into(),
            source_crate: "plug".into(),
            source_manifest_dir: PathBuf::from("/plug"),
            bin_target_name: "plug-cng".into(),
            protocol: crate::discovery::PluginProtocol::Project,
            after: Vec::new(),
            before: Vec::new(),
        };
        let selection = crate::CargoSelection {
            features: vec!["voice,runtime/dev".into(), "extra".into()],
            no_default_features: true,
            target: Some("aarch64-apple-ios".into()),
        };
        assert_eq!(
            plugin_package_args("app", &selection, &plugin, false),
            [
                "--package",
                "app",
                "--package",
                "plug",
                "--no-default-features",
                "--features",
                "app/voice",
                "--features",
                "runtime/dev",
                "--features",
                "app/extra",
            ]
        );
        assert_eq!(
            plugin_package_args("app", &selection, &plugin, true),
            ["--package", "plug"]
        );
    }
}
