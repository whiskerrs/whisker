//! Whisker module-system — discovery + manifest parsing.
//!
//! A dependency becomes a Whisker module by declaring its supported
//! platforms under `[package.metadata.whisker.module.platforms]`.
//! Each platform is either implemented entirely by the common Rust
//! crate (`kind = "common"`) or names where its Host code is.
//! CNG resolves those declarations from Cargo's dependency graph and
//! feeds each Host contribution to the corresponding build system.
//!
//! This module is platform-neutral — it just produces the
//! `ResolvedModule` list. CNG renderers turn the list into complete
//! Host-project dependencies; build orchestration only compiles the
//! generated project.
//!
//! ## Schema
//!
//! ```toml
//! [package.metadata.whisker.module.platforms]
//! android = { manifest = "android/build.gradle.kts", package = "com.example.player" }
//! ios = { manifest = "apple/Package.swift" }
//! web = { manifest = "web/package.json" }
//! linux = { module = "linux" }
//! windows = { sources = "windows" }
//! ```
//!
//! All paths are resolved relative to the directory containing the
//! manifest (the crate's `Cargo.toml`). The resolver returns
//! absolute paths so downstream build-system integration does not
//! have to know where Cargo originally found the module.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use cargo_metadata::Metadata;
use serde::Serialize;

mod platforms;

use platforms::{ManifestRaw, resolve_platforms};
pub use platforms::{
    ModulePlatform, NativeManifestKind, ResolvedModulePlatforms, ResolvedNativeManifest,
    ResolvedPlatformImplementation,
};

/// A single discovered module after its metadata has been resolved
/// against the cargo dep tree. `package` carries the cargo crate
/// name (handy for diagnostics) and `manifest_dir` is the absolute
/// path of the directory the crate's `Cargo.toml` lives in.
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedModule {
    pub package: String,
    pub manifest_dir: PathBuf,
    /// Explicit support and implementation selected for each Host.
    pub platforms: ResolvedModulePlatforms,
    /// Git source of the package.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<crate::GitSource>,
    /// Version of a package resolved from a registry, which is required by version rather than by its cache path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry_version: Option<String>,
    /// Root source file of the package's library, where its module contract is read from.
    #[serde(skip)]
    pub lib_source: Option<PathBuf>,
}

impl ResolvedModule {
    /// The contract in the package's source, if it declares one.
    pub(crate) fn contract(&self) -> Result<Option<crate::contract::Contract>> {
        let Some(source) = &self.lib_source else {
            return Ok(None);
        };
        crate::contract::Contract::read(source)
            .with_context(|| format!("read the module contract of `{}`", self.package))
    }

    /// The contract behind the Kotlin or Swift classes for `platform`. `None` without such classes.
    /// It is empty when the crate declares none, since its classes can still adopt `AppEvents`.
    pub(crate) fn native_contract(
        &self,
        platform: ModulePlatform,
    ) -> Result<Option<(&ResolvedNativeManifest, crate::contract::Contract)>> {
        let Some(manifest) = self.native_manifest(platform) else {
            return Ok(None);
        };
        Ok(Some((manifest, self.contract()?.unwrap_or_default())))
    }

    /// Cargo feature behind which the module crate has its implementation for `platform`.
    pub fn host_feature(&self, platform: ModulePlatform) -> Option<&str> {
        match self.implementation(platform)? {
            ResolvedPlatformImplementation::RustModule { feature, .. } => feature.as_deref(),
            _ => None,
        }
    }

    fn implementation(&self, platform: ModulePlatform) -> Option<&ResolvedPlatformImplementation> {
        match platform {
            ModulePlatform::Macos => self.platforms.macos.as_ref(),
            ModulePlatform::Windows => self.platforms.windows.as_ref(),
            ModulePlatform::Linux => self.platforms.linux.as_ref(),
            ModulePlatform::Android => self.platforms.android.as_ref(),
            ModulePlatform::Ios => self.platforms.ios.as_ref(),
            ModulePlatform::Web => self.platforms.web.as_ref(),
        }
    }

    /// Directory of C++ sources that implement the module on Windows.
    pub fn windows_sources(&self) -> Option<&Path> {
        match self.platforms.windows.as_ref()? {
            ResolvedPlatformImplementation::CppSources(path) => Some(path),
            _ => None,
        }
    }

    /// Folder of the TypeScript sources that implement the module on the Web.
    pub fn typescript(&self) -> Option<&Path> {
        match self.platforms.web.as_ref()? {
            ResolvedPlatformImplementation::TypeScript(folder) => Some(folder),
            _ => None,
        }
    }

    pub fn native_manifest(&self, platform: ModulePlatform) -> Option<&ResolvedNativeManifest> {
        let implementation = match platform {
            ModulePlatform::Android => self.platforms.android.as_ref(),
            ModulePlatform::Ios => self.platforms.ios.as_ref(),
            ModulePlatform::Macos => self.platforms.macos.as_ref(),
            _ => None,
        }?;
        match implementation {
            ResolvedPlatformImplementation::NativeManifest(manifest) => Some(manifest),
            _ => None,
        }
    }
}

/// Walk the cargo dep graph of `app_package` (resolved at
/// `manifest_path`) and return every dependency that declares a
/// `[package.metadata.whisker.module.platforms]` table in its `Cargo.toml`.
///
/// Ordering: `cargo metadata`'s topological order, deduplicated by
/// package id (a diamond dep landed twice gets resolved once).
/// Downstream consumers can rely on a stable order across calls
/// for the same workspace state.
///
/// Errors:
/// - `cargo metadata` failure (workspace broken, manifest_path
///   invalid, etc.) propagates with the `cargo_metadata` error.
/// - Metadata parse failure (`[package.metadata.whisker]` exists
///   but has unknown sections / fields) propagates with the
///   offending crate name attached.
/// - A declared manifest that is absent or has the wrong kind/package name
///   errors eagerly rather than silently dropping a Host implementation.
pub fn discover(manifest_path: &Path, app_package: &str) -> Result<Vec<ResolvedModule>> {
    Ok(crate::ProjectDependencyGraph::resolve(manifest_path, app_package)?.modules)
}

pub(crate) fn discover_from_metadata(
    metadata: &Metadata,
    app_package: &str,
) -> Result<Vec<ResolvedModule>> {
    // Walk the resolution graph rather than `metadata.packages`: it
    // has already been restricted by Cargo's package-scoped runtime tree.
    let resolve = metadata
        .resolve
        .as_ref()
        .ok_or_else(|| anyhow!("cargo metadata returned no resolve graph"))?;
    let root_id = resolve
        .root
        .as_ref()
        .filter(|id| {
            metadata
                .packages
                .iter()
                .any(|p| &p.id == *id && p.name == app_package)
        })
        .cloned()
        .or_else(|| {
            metadata
                .packages
                .iter()
                .find(|p| p.name == app_package)
                .map(|p| p.id.clone())
        })
        .ok_or_else(|| anyhow!("cargo package `{app_package}` not found in the workspace"))?;

    let mut visit: Vec<&cargo_metadata::PackageId> = vec![&root_id];
    let mut seen: std::collections::HashSet<&cargo_metadata::PackageId> = Default::default();
    let mut module_pkg_ids: Vec<cargo_metadata::PackageId> = Vec::new();

    while let Some(pkg_id) = visit.pop() {
        if !seen.insert(pkg_id) {
            continue;
        }
        if let Some(node) = resolve.nodes.iter().find(|n| &n.id == pkg_id) {
            for dep in &node.deps {
                visit.push(&dep.pkg);
            }
        }
        // The root app declares native sources directly, never through
        // module metadata.
        if pkg_id != &root_id {
            module_pkg_ids.push(pkg_id.clone());
        }
    }

    let mut resolved: Vec<ResolvedModule> = Vec::new();
    for id in module_pkg_ids {
        let pkg = metadata
            .packages
            .iter()
            .find(|p| p.id == id)
            .expect("dep id came from `resolve.nodes`; must exist in metadata.packages");
        let manifest_dir = pkg
            .manifest_path
            .parent()
            .map(|p| crate::without_verbatim_prefix(p.as_std_path()))
            .ok_or_else(|| {
                anyhow!(
                    "dep `{}` manifest_path has no parent: {}",
                    pkg.name,
                    pkg.manifest_path,
                )
            })?;
        let Some(whisker_meta) = pkg.metadata.get("whisker") else {
            continue;
        };
        let manifest: ManifestRaw =
            serde_json::from_value(whisker_meta.clone()).with_context(|| {
                format!("parse [package.metadata.whisker] in {}", pkg.manifest_path,)
            })?;
        let Some(module) = &manifest.module else {
            continue;
        };

        let registry_source = pkg
            .source
            .as_ref()
            .is_some_and(|source| source.repr.starts_with("registry+"));
        let platforms = resolve_platforms(&pkg.name, &manifest_dir, &module.platforms)?;
        ensure_macro_reads(&pkg.name, pkg.manifest_path.as_std_path(), &platforms)?;
        resolved.push(ResolvedModule {
            package: pkg.name.clone(),
            manifest_dir,
            platforms,
            git: pkg
                .source
                .as_ref()
                .and_then(|source| crate::GitSource::parse(&source.repr)),
            registry_version: registry_source.then(|| pkg.version.to_string()),
            lib_source: pkg
                .targets
                .iter()
                .find(|target| target.kind.iter().any(|kind| kind.ends_with("lib")))
                .map(|target| target.src_path.clone().into()),
        });
    }

    // Stable order keeps the gen tree byte-identical between runs, so
    // gradle / cargo don't re-run downstream tasks on a permutation.
    resolved.sort_by(|a, b| a.package.cmp(&b.package));
    Ok(resolved)
}

/// `#[whisker::methods]` reads `module = "…"` with its own small reader, so a
/// form it does not know would leave the module without an implementation.
fn ensure_macro_reads(
    package: &str,
    cargo_toml: &Path,
    platforms: &ResolvedModulePlatforms,
) -> Result<()> {
    let ResolvedModulePlatforms {
        android,
        ios,
        web,
        macos,
        windows,
        linux,
    } = platforms;
    let declared: std::collections::BTreeMap<_, _> = [
        ("android", android),
        ("ios", ios),
        ("web", web),
        ("macos", macos),
        ("windows", windows),
        ("linux", linux),
    ]
    .into_iter()
    .filter_map(|(platform, implementation)| match implementation {
        Some(ResolvedPlatformImplementation::RustModule { module, feature }) => {
            let module = whisker_macro_syntax::contract::RustModule {
                module: module.clone(),
                feature: feature.clone(),
            };
            Some((platform.to_owned(), module))
        }
        _ => None,
    })
    .collect();
    let has_windows_sources =
        matches!(windows, Some(ResolvedPlatformImplementation::CppSources(_)));
    if declared.is_empty() && !has_windows_sources {
        return Ok(());
    }
    let source = std::fs::read_to_string(cargo_toml)
        .with_context(|| format!("read {}", cargo_toml.display()))?;
    anyhow::ensure!(
        whisker_macro_syntax::contract::rust_modules(&source) == declared
            && whisker_macro_syntax::contract::has_windows_sources(&source) == has_windows_sources,
        "module `{package}`: write each platform on one line of [package.metadata.whisker.module.platforms], like `linux = {{ module = \"desktop\" }}`"
    );
    Ok(())
}

/// Name of the generated Kotlin object that registers a module's classes, like
/// `WhiskerRouterBehaviors` for `whisker-router`.
pub fn crate_to_behaviors_class(crate_name: &str) -> String {
    let mut out = pascal_case(crate_name);
    out.push_str("Behaviors");
    out
}

/// `whisker-router` → `WhiskerRouter`. SwiftPM module names follow
/// the package name in `ios/Package.swift`; the canonical Expo-style
/// layout uses the PascalCase form of the crate name.
pub fn crate_to_swift_module(crate_name: &str) -> String {
    pascal_case(crate_name)
}

fn pascal_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut next_upper = true;
    for ch in s.chars() {
        if ch == '-' || ch == '_' {
            next_upper = true;
            continue;
        }
        if next_upper {
            out.extend(ch.to_uppercase());
            next_upper = false;
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tempdir() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "whisker-module-discovery-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn plugin_only_dependency_is_not_a_module() {
        let root = tempdir();
        std::fs::create_dir_all(root.join("app/src")).unwrap();
        std::fs::create_dir_all(root.join("plugin/src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"app\", \"plugin\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nplugin = { path = \"../plugin\" }\n",
        )
        .unwrap();
        std::fs::write(root.join("app/src/lib.rs"), "pub fn app() {}\n").unwrap();
        std::fs::write(
            root.join("plugin/Cargo.toml"),
            "[package]\nname = \"plugin\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[package.metadata.whisker.plugins.example]\nbin = \"example-plugin\"\n",
        )
        .unwrap();
        std::fs::write(root.join("plugin/src/lib.rs"), "pub fn plugin() {}\n").unwrap();

        let modules = discover(&root.join("Cargo.toml"), "app").unwrap();
        assert!(modules.is_empty());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn discovers_the_implementation_of_each_platform() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("tests/cng-module-fixture/Cargo.toml");
        let modules = discover(&workspace, "cng-module-fixture").unwrap();
        let platforms = |package: &str| {
            let module = modules.iter().find(|module| module.package == package);
            &module.unwrap().platforms
        };
        let widget = platforms("cng-test-widget");
        assert!(matches!(
            &widget.web,
            Some(ResolvedPlatformImplementation::TypeScript(folder)) if folder.ends_with("widget/web")
        ));
        assert!(matches!(
            &widget.linux,
            Some(ResolvedPlatformImplementation::RustModule { module, feature: Some(feature) })
                if module == "linux" && feature == "gtk"
        ));
        let service = platforms("cng-test-service");
        for platform in [&service.ios, &service.web, &service.linux] {
            assert!(matches!(
                platform,
                Some(ResolvedPlatformImplementation::Common)
            ));
        }
    }
}
