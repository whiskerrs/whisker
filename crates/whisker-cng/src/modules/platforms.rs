//! Module platform declarations and manifest resolution.
//!
//! This is the implementation behind module discovery's small interface:
//! callers receive a resolved support map and never need to infer platform
//! support from directory names.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

/// Top-level shape of `[package.metadata.whisker]`.
///
/// `module` is the module-system opt-in. `plugins` belongs to CNG and does not
/// make a crate a module by itself. The legacy fields remain readable only so
/// packages can migrate independently; new manifests must use `module`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ManifestRaw {
    #[serde(default)]
    pub module: Option<ModuleSectionRaw>,
    // Legacy module metadata. Remove after all published packages have moved
    // to `module.platforms`.
    #[serde(default)]
    pub ios: Option<IosSectionRaw>,
    #[serde(default)]
    pub android: Option<AndroidSectionRaw>,
    #[serde(default)]
    pub web: Option<RustHostSectionRaw>,
    /// Parsed separately by CNG plugin discovery.
    #[serde(default, rename = "plugins")]
    pub _plugins: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ModuleSectionRaw {
    pub platforms: PlatformDeclarationsRaw,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PlatformDeclarationsRaw {
    pub android: Option<PlatformDeclarationRaw>,
    pub ios: Option<PlatformDeclarationRaw>,
    pub web: Option<PlatformDeclarationRaw>,
    pub macos: Option<PlatformDeclarationRaw>,
    pub windows: Option<PlatformDeclarationRaw>,
    pub linux: Option<PlatformDeclarationRaw>,
}

/// One platform declaration. Exactly one of `kind`, `manifest`, `module` and `sources` is required.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PlatformDeclarationRaw {
    pub kind: Option<String>,
    pub manifest: Option<String>,
    /// Kotlin package of the classes behind a module contract. Android only.
    pub package: Option<String>,
    /// Path inside the crate of the Rust module with the classes behind a module contract.
    pub module: Option<String>,
    /// Cargo feature that only the generated application of the platform turns on.
    pub feature: Option<String>,
    pub sources: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RustHostSectionRaw {
    pub package: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct IosSectionRaw {
    #[serde(default)]
    pub swift_sources: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AndroidSectionRaw {
    #[serde(default)]
    pub kotlin_sources: Vec<String>,
    #[serde(default)]
    pub jni_sources: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ResolvedModulePlatforms {
    pub android: Option<ResolvedPlatformImplementation>,
    pub ios: Option<ResolvedPlatformImplementation>,
    pub web: Option<ResolvedPlatformImplementation>,
    pub macos: Option<ResolvedPlatformImplementation>,
    pub windows: Option<ResolvedPlatformImplementation>,
    pub linux: Option<ResolvedPlatformImplementation>,
}

/// The implementation behind one declared platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ResolvedPlatformImplementation {
    /// The parent Rust crate is the complete implementation.
    Common,
    /// A native build-system manifest (Gradle or SwiftPM).
    NativeManifest(ResolvedNativeManifest),
    /// A Rust Host adapter linked by Cargo.
    RustHost(ResolvedRustModuleContribution),
    /// A Rust module inside the crate, which `#[whisker::methods]` links by itself.
    RustModule {
        module: String,
        /// A Cargo feature that only the generated application turns on.
        feature: Option<String>,
    },
    /// A folder of TypeScript sources beside their `package.json`.
    TypeScript(PathBuf),
    /// A directory of C++ sources compiled into the generated Windows application.
    CppSources(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedNativeManifest {
    pub path: PathBuf,
    pub kind: NativeManifestKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kotlin_package: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum NativeManifestKind {
    Gradle,
    SwiftPm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModulePlatform {
    Android,
    Ios,
    Web,
    Macos,
    Windows,
    Linux,
}

impl ModulePlatform {
    fn name(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Web => "web",
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }
}

/// One existence-checked Rust Host library shipped beside a module package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedRustModuleContribution {
    pub package: String,
    pub source: ResolvedRustHostSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ResolvedRustHostSource {
    Path(PathBuf),
    Registry { version: String },
}

pub(super) fn resolve_platforms(
    package: &str,
    package_version: &str,
    registry_source: bool,
    manifest_dir: &Path,
    raw: &PlatformDeclarationsRaw,
) -> Result<ResolvedModulePlatforms> {
    if raw.android.is_none()
        && raw.ios.is_none()
        && raw.web.is_none()
        && raw.macos.is_none()
        && raw.windows.is_none()
        && raw.linux.is_none()
    {
        return Err(anyhow!(
            "module `{package}` must declare at least one platform under metadata.whisker.module.platforms"
        ));
    }

    Ok(ResolvedModulePlatforms {
        android: resolve_platform(
            package,
            package_version,
            registry_source,
            manifest_dir,
            ModulePlatform::Android,
            raw.android.as_ref(),
        )?,
        ios: resolve_platform(
            package,
            package_version,
            registry_source,
            manifest_dir,
            ModulePlatform::Ios,
            raw.ios.as_ref(),
        )?,
        web: resolve_platform(
            package,
            package_version,
            registry_source,
            manifest_dir,
            ModulePlatform::Web,
            raw.web.as_ref(),
        )?,
        macos: resolve_platform(
            package,
            package_version,
            registry_source,
            manifest_dir,
            ModulePlatform::Macos,
            raw.macos.as_ref(),
        )?,
        windows: resolve_platform(
            package,
            package_version,
            registry_source,
            manifest_dir,
            ModulePlatform::Windows,
            raw.windows.as_ref(),
        )?,
        linux: resolve_platform(
            package,
            package_version,
            registry_source,
            manifest_dir,
            ModulePlatform::Linux,
            raw.linux.as_ref(),
        )?,
    })
}

fn resolve_platform(
    package: &str,
    package_version: &str,
    registry_source: bool,
    manifest_dir: &Path,
    platform: ModulePlatform,
    raw: Option<&PlatformDeclarationRaw>,
) -> Result<Option<ResolvedPlatformImplementation>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    anyhow::ensure!(
        raw.package.is_none() || (platform == ModulePlatform::Android && raw.manifest.is_some()),
        "module `{package}` metadata.whisker.module.platforms.{}.package is only supported beside `manifest` for `android`",
        platform.name(),
    );
    // The other applications do not name module crates in a Cargo.toml.
    anyhow::ensure!(
        raw.feature.is_none()
            || (raw.module.is_some()
                && matches!(platform, ModulePlatform::Linux | ModulePlatform::Windows)),
        "module `{package}` metadata.whisker.module.platforms.{}.feature is only supported beside `module` for `linux` and `windows`",
        platform.name(),
    );
    let declared = [&raw.kind, &raw.manifest, &raw.module, &raw.sources];
    anyhow::ensure!(
        declared.iter().filter(|value| value.is_some()).count() == 1,
        "module `{package}` metadata.whisker.module.platforms.{} must declare exactly one of `kind`, `manifest`, `module` and `sources`",
        platform.name(),
    );
    if let Some(module) = &raw.module {
        anyhow::ensure!(
            syn::parse_str::<syn::Path>(module).is_ok(),
            "module `{package}` metadata.whisker.module.platforms.{}.module must be the path of a Rust module inside the crate, got {module:?}",
            platform.name(),
        );
        return Ok(Some(ResolvedPlatformImplementation::RustModule {
            module: module.clone(),
            feature: raw.feature.clone(),
        }));
    }
    if let Some(sources) = raw.sources.as_deref() {
        return resolve_cpp_sources(package, manifest_dir, platform, sources).map(Some);
    }
    match (raw.kind.as_deref(), raw.manifest.as_deref()) {
        (Some("common"), None) => Ok(Some(ResolvedPlatformImplementation::Common)),
        (Some(kind), None) => Err(anyhow!(
            "module `{package}` metadata.whisker.module.platforms.{}.kind must be `common`, got {kind:?}",
            platform.name(),
        )),
        (None, Some(path)) => resolve_platform_manifest(
            package,
            package_version,
            registry_source,
            manifest_dir,
            platform,
            path,
            raw.package.as_deref(),
        )
        .map(Some),
        _ => unreachable!("exactly one value is declared"),
    }
}

fn resolve_cpp_sources(
    package: &str,
    manifest_dir: &Path,
    platform: ModulePlatform,
    raw_path: &str,
) -> Result<ResolvedPlatformImplementation> {
    anyhow::ensure!(
        platform == ModulePlatform::Windows,
        "module `{package}` metadata.whisker.module.platforms.{}.sources is only supported for `windows`",
        platform.name(),
    );
    let relative = Path::new(raw_path);
    anyhow::ensure!(
        !raw_path.trim().is_empty() && relative.is_relative(),
        "module `{package}` metadata.whisker.module.platforms.windows.sources must be a directory relative to Cargo.toml",
    );
    let path = manifest_dir.join(relative);
    anyhow::ensure!(
        path.is_dir(),
        "module `{package}` declares Windows sources at {}, which is not a directory",
        path.display(),
    );
    Ok(ResolvedPlatformImplementation::CppSources(path))
}

fn resolve_platform_manifest(
    package: &str,
    package_version: &str,
    registry_source: bool,
    manifest_dir: &Path,
    platform: ModulePlatform,
    raw_path: &str,
    kotlin_package: Option<&str>,
) -> Result<ResolvedPlatformImplementation> {
    if raw_path.trim().is_empty() {
        return Err(anyhow!(
            "module `{package}` metadata.whisker.module.platforms.{}.manifest must not be empty",
            platform.name(),
        ));
    }
    let relative = Path::new(raw_path);
    if relative.is_absolute() {
        return Err(anyhow!(
            "module `{package}` metadata.whisker.module.platforms.{}.manifest must be relative to Cargo.toml",
            platform.name(),
        ));
    }
    let path = manifest_dir.join(relative);
    match platform {
        ModulePlatform::Android => resolve_native_manifest(
            package,
            platform,
            &path,
            "build.gradle.kts",
            NativeManifestKind::Gradle,
            kotlin_package,
        ),
        ModulePlatform::Ios => resolve_native_manifest(
            package,
            platform,
            &path,
            "Package.swift",
            NativeManifestKind::SwiftPm,
            None,
        ),
        ModulePlatform::Macos
            if path.file_name().and_then(|name| name.to_str()) == Some("Package.swift") =>
        {
            resolve_native_manifest(
                package,
                platform,
                &path,
                "Package.swift",
                NativeManifestKind::SwiftPm,
                None,
            )
        }
        ModulePlatform::Web
            if path.file_name().and_then(|name| name.to_str()) == Some("package.json") =>
        {
            resolve_typescript(package, &path)
        }
        ModulePlatform::Web
        | ModulePlatform::Macos
        | ModulePlatform::Windows
        | ModulePlatform::Linux => {
            resolve_rust_manifest(package, package_version, registry_source, platform, &path)
        }
    }
}

fn resolve_typescript(package: &str, manifest: &Path) -> Result<ResolvedPlatformImplementation> {
    let source = std::fs::read_to_string(manifest)
        .with_context(|| format!("read {} of module `{package}`", manifest.display()))?;
    let parsed: serde_json::Value = serde_json::from_str(&source)
        .with_context(|| format!("parse {} of module `{package}`", manifest.display()))?;
    anyhow::ensure!(
        parsed.get("type").and_then(serde_json::Value::as_str) == Some("module"),
        "module `{package}` needs `\"type\": \"module\"` in {}",
        manifest.display(),
    );
    let has_dependencies = parsed
        .get("dependencies")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|dependencies| !dependencies.is_empty());
    anyhow::ensure!(
        !has_dependencies,
        "module `{package}` lists npm dependencies in {}, which are not supported yet",
        manifest.display(),
    );
    let folder = manifest
        .parent()
        .context("package.json without a directory")?
        .canonicalize()
        .with_context(|| format!("canonicalize the folder of {}", manifest.display()))?;
    Ok(ResolvedPlatformImplementation::TypeScript(folder))
}

fn resolve_native_manifest(
    package: &str,
    platform: ModulePlatform,
    path: &Path,
    expected_file_name: &str,
    kind: NativeManifestKind,
    kotlin_package: Option<&str>,
) -> Result<ResolvedPlatformImplementation> {
    if path.file_name().and_then(|name| name.to_str()) != Some(expected_file_name) {
        return Err(anyhow!(
            "module `{package}` {} manifest must point to `{expected_file_name}`, got {}",
            platform.name(),
            path.display(),
        ));
    }
    let path = path.canonicalize().with_context(|| {
        format!(
            "module `{package}` declares {} manifest {}, but it does not exist",
            platform.name(),
            path.display(),
        )
    })?;
    Ok(ResolvedPlatformImplementation::NativeManifest(
        ResolvedNativeManifest {
            path,
            kind,
            kotlin_package: kotlin_package.map(Into::into),
        },
    ))
}

fn resolve_rust_manifest(
    package: &str,
    package_version: &str,
    registry_source: bool,
    platform: ModulePlatform,
    cargo_toml: &Path,
) -> Result<ResolvedPlatformImplementation> {
    if cargo_toml.file_name().and_then(|name| name.to_str()) != Some("Cargo.toml") {
        return Err(anyhow!(
            "module `{package}` {} manifest must point to a Cargo.toml, got {}",
            platform.name(),
            cargo_toml.display(),
        ));
    }
    // Desktop Hosts may share one crate, so the suffix comes from its directory.
    let suffix = cargo_toml
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or(platform.name());
    let expected_package = format!("{package}-{suffix}");
    if !cargo_toml.is_file() {
        if registry_source {
            return Ok(ResolvedPlatformImplementation::RustHost(
                ResolvedRustModuleContribution {
                    package: expected_package,
                    source: ResolvedRustHostSource::Registry {
                        version: package_version.to_string(),
                    },
                },
            ));
        }
        return Err(anyhow!(
            "module `{package}` declares {} manifest {}, but it does not exist",
            platform.name(),
            cargo_toml.display(),
        ));
    }
    let source = std::fs::read_to_string(cargo_toml).with_context(|| {
        format!(
            "read {} Host manifest {}",
            platform.name(),
            cargo_toml.display()
        )
    })?;
    let manifest: toml::Value = toml::from_str(&source).with_context(|| {
        format!(
            "parse {} Host manifest {}",
            platform.name(),
            cargo_toml.display()
        )
    })?;
    let actual_package = manifest
        .get("package")
        .and_then(|value| value.get("name"))
        .and_then(toml::Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| {
            anyhow!(
                "{} must declare a non-empty [package].name",
                cargo_toml.display()
            )
        })?;
    if actual_package != expected_package {
        return Err(anyhow!(
            "module `{package}` {} Host package must be named `{expected_package}`, but {} declares `{actual_package}`",
            platform.name(),
            cargo_toml.display(),
        ));
    }
    let root = cargo_toml
        .parent()
        .expect("Cargo.toml has a parent")
        .canonicalize()
        .with_context(|| format!("canonicalize {} Host crate", cargo_toml.display()))?;
    Ok(ResolvedPlatformImplementation::RustHost(
        ResolvedRustModuleContribution {
            package: actual_package.to_string(),
            source: ResolvedRustHostSource::Path(root),
        },
    ))
}

pub(super) fn resolve_legacy_platforms(
    package: &str,
    package_version: &str,
    manifest_dir: &Path,
    manifest: &ManifestRaw,
) -> Result<ResolvedModulePlatforms> {
    let android_path = manifest_dir.join("build.gradle.kts");
    let ios_path = manifest_dir.join("Package.swift");
    Ok(ResolvedModulePlatforms {
        android: android_path
            .is_file()
            .then_some(ResolvedPlatformImplementation::NativeManifest(
                ResolvedNativeManifest {
                    path: android_path,
                    kind: NativeManifestKind::Gradle,
                    kotlin_package: None,
                },
            )),
        ios: ios_path
            .is_file()
            .then_some(ResolvedPlatformImplementation::NativeManifest(
                ResolvedNativeManifest {
                    path: ios_path,
                    kind: NativeManifestKind::SwiftPm,
                    kotlin_package: None,
                },
            )),
        web: resolve_legacy_rust_host(
            package,
            package_version,
            "web",
            manifest_dir,
            manifest.web.as_ref(),
        )?
        .map(ResolvedPlatformImplementation::RustHost),
        macos: None,
        windows: None,
        linux: None,
    })
}

fn resolve_legacy_rust_host(
    package: &str,
    package_version: &str,
    target: &str,
    manifest_dir: &Path,
    published: Option<&RustHostSectionRaw>,
) -> Result<Option<ResolvedRustModuleContribution>> {
    if let Some(published) = published
        && published.package.trim().is_empty()
    {
        return Err(anyhow!(
            "module `{package}` metadata.whisker.{target}.package must not be empty"
        ));
    }
    let cargo_toml = manifest_dir.join(target).join("Cargo.toml");
    if !cargo_toml.is_file() {
        return Ok(published.map(|published| ResolvedRustModuleContribution {
            package: published.package.clone(),
            source: ResolvedRustHostSource::Registry {
                version: package_version.to_string(),
            },
        }));
    }
    let source = std::fs::read_to_string(&cargo_toml)
        .with_context(|| format!("read {target} Host manifest {}", cargo_toml.display()))?;
    let manifest: toml::Value = toml::from_str(&source)
        .with_context(|| format!("parse {target} Host manifest {}", cargo_toml.display()))?;
    let host_package = manifest
        .get("package")
        .and_then(|value| value.get("name"))
        .and_then(toml::Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| {
            anyhow!(
                "module `{package}` {target}/Cargo.toml must declare a non-empty [package].name"
            )
        })?;
    if let Some(published) = published
        && published.package != host_package
    {
        return Err(anyhow!(
            "module `{package}` metadata.whisker.{target}.package is {:?}, but {target}/Cargo.toml declares package {:?}",
            published.package,
            host_package,
        ));
    }
    let host_root = cargo_toml
        .parent()
        .expect("Cargo.toml has a parent")
        .canonicalize()
        .with_context(|| format!("canonicalize {target} Host crate {}", cargo_toml.display()))?;
    Ok(Some(ResolvedRustModuleContribution {
        package: host_package.to_string(),
        source: ResolvedRustHostSource::Path(host_root),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tempdir() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "whisker-module-platforms-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn resolves_explicit_platform_contract_without_directory_guessing() {
        let root = tempdir();
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(
            root.join("web/Cargo.toml"),
            "[package]\nname = \"whisker-map-web\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let raw: ManifestRaw = serde_json::from_value(serde_json::json!({
            "module": { "platforms": {
                "ios": { "kind": "common" },
                "web": { "manifest": "web/Cargo.toml" }
            }}
        }))
        .unwrap();
        let platforms = resolve_platforms(
            "whisker-map",
            "1.2.3",
            false,
            &root,
            &raw.module.unwrap().platforms,
        )
        .unwrap();
        assert_eq!(platforms.ios, Some(ResolvedPlatformImplementation::Common));
        let web = match platforms.web.unwrap() {
            ResolvedPlatformImplementation::RustHost(host) => host,
            other => panic!("expected Rust Host, got {other:?}"),
        };
        assert_eq!(web.package, "whisker-map-web");
        assert!(matches!(web.source, ResolvedRustHostSource::Path(_)));
        assert!(platforms.android.is_none());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn windows_sources_resolve_to_a_directory() {
        let root = std::env::temp_dir().join(format!("whisker-cpp-sources-{}", std::process::id()));
        std::fs::create_dir_all(root.join("windows")).unwrap();
        let raw = PlatformDeclarationRaw {
            package: None,
            kind: None,
            manifest: None,
            module: None,
            feature: None,
            sources: Some("windows".into()),
        };
        let resolved = resolve_platform(
            "whisker-map",
            "1.2.3",
            false,
            &root,
            ModulePlatform::Windows,
            Some(&raw),
        )
        .unwrap();
        assert_eq!(
            resolved,
            Some(ResolvedPlatformImplementation::CppSources(
                root.join("windows")
            ))
        );
        let linux = resolve_platform(
            "whisker-map",
            "1.2.3",
            false,
            &root,
            ModulePlatform::Linux,
            Some(&raw),
        );
        assert!(
            linux
                .unwrap_err()
                .to_string()
                .contains("only supported for `windows`")
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn rejects_ambiguous_platform_declarations() {
        let raw = PlatformDeclarationRaw {
            package: None,
            kind: Some("common".into()),
            manifest: Some("web/Cargo.toml".into()),
            module: None,
            feature: None,
            sources: None,
        };
        let error = resolve_platform(
            "whisker-map",
            "1.2.3",
            false,
            Path::new("/module"),
            ModulePlatform::Web,
            Some(&raw),
        )
        .unwrap_err();
        assert!(error.to_string().contains("exactly one"));
    }

    #[test]
    fn registry_rust_hosts_use_the_conventional_package_name() {
        let resolved = resolve_platform_manifest(
            "whisker-map",
            "1.2.3",
            true,
            Path::new("/cargo/registry/whisker-map-1.2.3"),
            ModulePlatform::Web,
            "web/Cargo.toml",
            None,
        )
        .unwrap();
        assert_eq!(
            resolved,
            ResolvedPlatformImplementation::RustHost(ResolvedRustModuleContribution {
                package: "whisker-map-web".into(),
                source: ResolvedRustHostSource::Registry {
                    version: "1.2.3".into()
                },
            })
        );
    }

    #[test]
    fn desktop_hosts_share_the_crate_named_by_its_directory() {
        for platform in [ModulePlatform::Windows, ModulePlatform::Linux] {
            let resolved = resolve_platform_manifest(
                "whisker-map",
                "1.2.3",
                true,
                Path::new("/cargo/registry/whisker-map-1.2.3"),
                platform,
                "desktop/Cargo.toml",
                None,
            )
            .unwrap();
            assert!(matches!(
                resolved,
                ResolvedPlatformImplementation::RustHost(host) if host.package == "whisker-map-desktop"
            ));
        }
    }

    #[test]
    fn published_legacy_host_falls_back_to_the_outer_package_version() {
        let contribution = resolve_legacy_rust_host(
            "whisker-example",
            "1.2.3",
            "web",
            Path::new("/definitely/not/a/module/package"),
            Some(&RustHostSectionRaw {
                package: "whisker-example-web-host".into(),
            }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(contribution.package, "whisker-example-web-host");
        assert_eq!(
            contribution.source,
            ResolvedRustHostSource::Registry {
                version: "1.2.3".into()
            }
        );
    }

    fn web_with(package_json: &str) -> Result<Option<ResolvedPlatformImplementation>> {
        let root = tempdir();
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(root.join("web/package.json"), package_json).unwrap();
        let raw = serde_json::from_value(serde_json::json!({ "manifest": "web/package.json" }));
        let raw: PlatformDeclarationRaw = raw.unwrap();
        resolve_platform("a", "1.0.0", false, &root, ModulePlatform::Web, Some(&raw))
    }

    #[test]
    fn a_package_json_marks_the_folder_of_the_typescript_sources() {
        let Some(ResolvedPlatformImplementation::TypeScript(folder)) =
            web_with(r#"{ "type": "module", "dependencies": {} }"#).unwrap()
        else {
            panic!("expected TypeScript sources");
        };
        assert!(folder.ends_with("web"));
        let error =
            web_with(r#"{ "type": "module", "dependencies": { "hls.js": "1" } }"#).unwrap_err();
        assert!(error.to_string().contains("not supported yet"), "{error}");
    }

    #[test]
    fn a_platform_has_one_implementation() {
        let resolve_on = |platform, value| {
            let raw: PlatformDeclarationRaw = serde_json::from_value(value).unwrap();
            resolve_platform("a", "1.0.0", false, Path::new("/"), platform, Some(&raw))
        };
        let resolve = |value| resolve_on(ModulePlatform::Android, value);
        assert_eq!(
            resolve(serde_json::json!({ "module": "hosts::android" })).unwrap(),
            Some(ResolvedPlatformImplementation::RustModule {
                module: "hosts::android".into(),
                feature: None,
            })
        );
        let with_feature = serde_json::json!({ "module": "linux", "feature": "gtk" });
        assert_eq!(
            resolve_on(ModulePlatform::Linux, with_feature.clone()).unwrap(),
            Some(ResolvedPlatformImplementation::RustModule {
                module: "linux".into(),
                feature: Some("gtk".into()),
            })
        );
        assert!(resolve(with_feature).is_err());
        for value in [
            serde_json::json!({}),
            serde_json::json!({ "module": "android", "manifest": "build.gradle.kts" }),
            serde_json::json!({ "module": "src/android.rs" }),
        ] {
            assert!(resolve(value.clone()).is_err(), "{value}");
        }
    }
}
