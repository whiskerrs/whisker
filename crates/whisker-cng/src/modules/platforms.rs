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
/// make a crate a module by itself.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ManifestRaw {
    #[serde(default)]
    pub module: Option<ModuleSectionRaw>,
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
    /// Cargo feature that only the generated application turns on. Linux only.
    pub feature: Option<String>,
    pub sources: Option<String>,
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

pub(super) fn resolve_platforms(
    package: &str,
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
            manifest_dir,
            ModulePlatform::Android,
            raw.android.as_ref(),
        )?,
        ios: resolve_platform(package, manifest_dir, ModulePlatform::Ios, raw.ios.as_ref())?,
        web: resolve_platform(package, manifest_dir, ModulePlatform::Web, raw.web.as_ref())?,
        macos: resolve_platform(
            package,
            manifest_dir,
            ModulePlatform::Macos,
            raw.macos.as_ref(),
        )?,
        windows: resolve_platform(
            package,
            manifest_dir,
            ModulePlatform::Windows,
            raw.windows.as_ref(),
        )?,
        linux: resolve_platform(
            package,
            manifest_dir,
            ModulePlatform::Linux,
            raw.linux.as_ref(),
        )?,
    })
}

fn resolve_platform(
    package: &str,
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
    anyhow::ensure!(
        raw.feature.is_none() || (raw.module.is_some() && platform == ModulePlatform::Linux),
        "module `{package}` metadata.whisker.module.platforms.{}.feature is only supported beside `module` for `linux`",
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
        ModulePlatform::Android => {
            let kotlin_package = kotlin_package.with_context(|| {
                format!(
                    "module `{package}` needs the Kotlin package of its classes: metadata.whisker.module.platforms.android.package"
                )
            })?;
            resolve_native_manifest(
                package,
                platform,
                &path,
                "build.gradle.kts",
                NativeManifestKind::Gradle,
                Some(kotlin_package),
            )
        }
        ModulePlatform::Ios | ModulePlatform::Macos => resolve_native_manifest(
            package,
            platform,
            &path,
            "Package.swift",
            NativeManifestKind::SwiftPm,
            None,
        ),
        ModulePlatform::Web => {
            anyhow::ensure!(
                path.file_name().and_then(|name| name.to_str()) == Some("package.json"),
                "module `{package}` web manifest must point to `package.json`, got {}",
                path.display(),
            );
            resolve_typescript(package, &path)
        }
        ModulePlatform::Windows | ModulePlatform::Linux => Err(anyhow!(
            "module `{package}` metadata.whisker.module.platforms.{}.manifest is not supported; name a Rust module of the crate with `module`{}",
            platform.name(),
            if platform == ModulePlatform::Windows {
                " or a folder of C++ sources with `sources`"
            } else {
                ""
            },
        )),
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
    Ok(ResolvedPlatformImplementation::TypeScript(
        crate::without_verbatim_prefix(&folder),
    ))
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
            path: crate::without_verbatim_prefix(&path),
            kind,
            kotlin_package: kotlin_package.map(Into::into),
        },
    ))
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
        let raw: ManifestRaw = serde_json::from_value(serde_json::json!({
            "module": { "platforms": {
                "ios": { "kind": "common" },
                "linux": { "module": "linux" }
            }}
        }))
        .unwrap();
        let platforms =
            resolve_platforms("whisker-map", &root, &raw.module.unwrap().platforms).unwrap();
        assert_eq!(platforms.ios, Some(ResolvedPlatformImplementation::Common));
        assert!(matches!(
            platforms.linux,
            Some(ResolvedPlatformImplementation::RustModule { .. })
        ));
        assert!(platforms.web.is_none());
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
        let resolved =
            resolve_platform("whisker-map", &root, ModulePlatform::Windows, Some(&raw)).unwrap();
        assert_eq!(
            resolved,
            Some(ResolvedPlatformImplementation::CppSources(
                root.join("windows")
            ))
        );
        let linux = resolve_platform("whisker-map", &root, ModulePlatform::Linux, Some(&raw));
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
            manifest: Some("web/package.json".into()),
            module: None,
            feature: None,
            sources: None,
        };
        let error = resolve_platform(
            "whisker-map",
            Path::new("/module"),
            ModulePlatform::Web,
            Some(&raw),
        )
        .unwrap_err();
        assert!(error.to_string().contains("exactly one"));
    }

    #[test]
    fn a_manifest_belongs_to_the_build_system_of_its_platform() {
        let resolve = |platform, manifest| {
            resolve_platform_manifest("a", Path::new("/"), platform, manifest, None)
                .unwrap_err()
                .to_string()
        };
        for (platform, manifest, message) in [
            (
                ModulePlatform::Android,
                "build.gradle.kts",
                "Kotlin package",
            ),
            (ModulePlatform::Web, "web/Cargo.toml", "package.json"),
            (ModulePlatform::Macos, "macos/Cargo.toml", "Package.swift"),
            (ModulePlatform::Linux, "linux/Cargo.toml", "`module`"),
            (ModulePlatform::Windows, "windows/Cargo.toml", "`sources`"),
        ] {
            let error = resolve(platform, manifest);
            assert!(error.contains(message), "{error}");
        }
    }

    fn web_with(package_json: &str) -> Result<Option<ResolvedPlatformImplementation>> {
        let root = tempdir();
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(root.join("web/package.json"), package_json).unwrap();
        let raw = serde_json::from_value(serde_json::json!({ "manifest": "web/package.json" }));
        let raw: PlatformDeclarationRaw = raw.unwrap();
        resolve_platform("a", &root, ModulePlatform::Web, Some(&raw))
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
            resolve_platform("a", Path::new("/"), platform, Some(&raw))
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
