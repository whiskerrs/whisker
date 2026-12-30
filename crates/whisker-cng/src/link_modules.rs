//! Links the Host code of modules, and the Host SDK it uses, into the generated project.

#[cfg(test)]
mod tests;

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use whisker_plugin::Plugin;
use whisker_plugin::project::{PackagePath, Project, ProjectPath};

use crate::ProjectDependencyGraph;
use crate::modules::{ModulePlatform, ResolvedModule};

/// The plugin that links modules on iOS, macOS, Windows, Linux, and the Web.
///
/// Gradle links them on Android. The other plugins and `whisker.rs` can order themselves
/// around it by its name, `whisker-modules`.
pub(crate) struct LinkModules {
    graph: ProjectDependencyGraph,
    workspace_root: PathBuf,
}

impl LinkModules {
    /// Links the modules of `graph`, which belongs to an app in the workspace at `workspace_root`.
    pub(crate) fn new(graph: &ProjectDependencyGraph, workspace_root: &Path) -> Self {
        Self {
            graph: graph.clone(),
            workspace_root: workspace_root.to_path_buf(),
        }
    }

    /// Swift package root of the Host SDK that belongs to the Rust crates.
    fn swift_host_sdk(&self, app_dir: &Path) -> Result<PathBuf> {
        match &self.graph.host_sdk {
            Some(root) => crate::host_sdk::swift_package_root(&app_dir.join("gen"), root),
            None => Ok(self.workspace_root.clone()),
        }
    }
}

impl Plugin for LinkModules {
    const NAME: &'static str = "whisker-modules";
    type Config = ();

    fn apply(&self, project: &mut Project, app_dir: &Path, _: &()) -> Result<()> {
        let modules = &self.graph.modules;
        match project {
            Project::Ios(ios) => {
                let sdk = self.swift_host_sdk(app_dir)?;
                crate::ios_modules::link(ios, modules, &sdk, ModulePlatform::Ios)
            }
            Project::Macos(macos) => {
                let sdk = self.swift_host_sdk(app_dir)?;
                crate::ios_modules::link(macos, modules, &sdk, ModulePlatform::Macos)
            }
            Project::Windows(windows) => {
                let host = crate::generator::rust_host_dependency(
                    &self.workspace_root,
                    &self.graph,
                    "windows",
                );
                crate::desktop::modules::link_windows(windows, modules, &host)
            }
            Project::Linux(linux) => crate::desktop::modules::link_linux(linux, modules),
            Project::Web(web) => crate::web::link_modules(web, modules),
            Project::Android(_) => Ok(()),
        }
    }
}

impl ResolvedModule {
    /// Names a file or folder of this module without the place where Cargo keeps the package.
    pub(crate) fn package_path(&self, path: &Path) -> Result<PackagePath> {
        let relative = path
            .strip_prefix(&self.manifest_dir)
            .with_context(|| format!("{} is outside of `{}`", path.display(), self.package))?;
        let parts: Option<Vec<_>> = relative.iter().map(|part| part.to_str()).collect();
        let parts = parts.with_context(|| format!("{} is not UTF-8", path.display()))?;
        Ok(PackagePath {
            package: self.package.clone(),
            path: ProjectPath::new(parts.join("/"))?,
        })
    }
}
