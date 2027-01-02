//! Generation of the iOS SwiftPM module aggregator.
//!
//! This is part of CNG output: after `gen/ios` has been synchronized, Xcode
//! can resolve and compile every native module without a preceding
//! `whisker run`/`whisker build` staging step.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;

use anyhow::{Context, Result};
use whisker_plugin::FileEntry;
use whisker_plugin::project::*;

use crate::modules::{ModulePlatform, NativeManifestKind, ResolvedModule};

/// Canonical remote Swift package containing Whisker's iOS Host SDK.
pub const WHISKER_IOS_SPM_URL: &str = "https://github.com/whiskerrs/whisker.git";
/// Exact Swift package version used by generated consumer projects.
pub const WHISKER_IOS_SPM_VERSION: &str = "0.1.26";

/// Adds the package of the modules and makes the app depend on it.
pub(crate) fn link(
    apple: &mut AppleProject,
    modules: &[ResolvedModule],
    whisker_source: &Path,
    platform: ModulePlatform,
) -> Result<()> {
    let id = "whisker_modules";
    let path = ProjectPath::new(id)?;
    let package = SwiftPackage::Local { path };
    apple.swift_packages.insert(id.into(), package);
    apple.app.dependencies.insert(
        0,
        AppleDependency::SwiftProduct {
            package: id.into(),
            product: "WhiskerModules".into(),
            weak: false,
            platform_filters: vec![],
        },
    );
    for (path, entry) in module_files(modules, whisker_source, platform)? {
        apple.files.insert(path, ProjectFile::Generated { entry });
    }
    for (path, source) in module_links(modules, platform)? {
        apple
            .files
            .insert(path, ProjectFile::PackageLink { source });
    }
    Ok(())
}

/// The `whisker_modules/` SwiftPM package, which is the only one the Xcode
/// project references:
///
/// ```text
/// whisker_modules/
/// ├── Package.swift                       depends on the Host SDK and on every module
/// ├── Sources/WhiskerModules/
/// │   └── RegisterAll.swift               registers the built-in elements and the modules
/// └── packages/<crate>/                   one per module
///     ├── Package.swift                   link to the author's file
///     └── Sources/<Target>/
///         ├── Player.swift                link to the author's file
///         └── WhiskerModuleGlue.swift     generated from the Rust contract
/// ```
///
/// SwiftPM compiles only files below a package, so each module gets a folder
/// that adds the glue to links created by [`module_links`].
pub(crate) fn module_files(
    modules: &[ResolvedModule],
    whisker_source: &Path,
    platform: ModulePlatform,
) -> Result<BTreeMap<ProjectPath, FileEntry>> {
    // The module manifest is authoritative; unsupported and common-only
    // implementations do not enter SwiftPM's graph.
    let ios_modules: Vec<&ResolvedModule> = modules
        .iter()
        .filter(|m| {
            m.native_manifest(platform)
                .is_some_and(|manifest| manifest.kind == NativeManifestKind::SwiftPm)
        })
        .collect();

    // A Whisker source checkout contains the root Swift package that owns
    // WhiskerModule and WhiskerRuntime. Prefer it for the
    // framework workspace and for git or path `whisker` dependencies so the
    // Host sources match the Rust revision. Registry consumers do not have
    // this layout and continue to resolve the released package.
    let local_whisker_package = whisker_source
        .join("platforms/ios/Sources/WhiskerRuntime")
        .is_dir()
        .then_some(whisker_source);

    let mut files = BTreeMap::new();
    for module in &ios_modules {
        let Some((manifest, contract)) = module.native_contract(platform)? else {
            continue;
        };
        let target = crate_to_spm_target(&module.package);
        anyhow::ensure!(
            manifest
                .path
                .parent()
                .is_some_and(|folder| folder != module.manifest_dir
                    && folder.join(target_sources(&target)).is_dir()),
            "module `{}` needs its Package.swift in a folder such as `ios` or `apple`, with the Swift files in `Sources/{target}` beside it",
            module.package,
        );
        let glue = crate::contract::render_swift(&contract, &module.package, &target)
            .with_context(|| format!("generate the Swift code of `{}`", module.package))?;
        files.insert(
            ProjectPath::new(format!(
                "{}/{}/WhiskerModuleGlue.swift",
                linked_package(&module.package),
                target_sources(&target)
            ))?,
            FileEntry::text(glue),
        );
    }
    files.insert(
        ProjectPath::new("whisker_modules/Package.swift")?,
        FileEntry::text(render_platform_modules_package_swift(
            local_whisker_package,
            &ios_modules,
            platform,
        )),
    );
    files.insert(
        ProjectPath::new("whisker_modules/Sources/WhiskerModules/RegisterAll.swift")?,
        FileEntry::text(render_register_all_swift(&ios_modules)),
    );
    Ok(files)
}

fn linked_package(crate_name: &str) -> String {
    format!("whisker_modules/packages/{crate_name}")
}

fn target_sources(target: &str) -> String {
    format!("Sources/{target}")
}

/// Links that make the folder of a module look like the author's package.
fn module_links(
    modules: &[ResolvedModule],
    platform: ModulePlatform,
) -> Result<BTreeMap<ProjectPath, PackagePath>> {
    let mut links = BTreeMap::new();
    for module in modules {
        let Some(manifest) = module
            .native_manifest(platform)
            .filter(|manifest| manifest.kind == NativeManifestKind::SwiftPm)
        else {
            continue;
        };
        let sources = target_sources(&crate_to_spm_target(&module.package));
        let mut source = manifest
            .path
            .parent()
            .context("Package.swift without a directory")?
            .to_path_buf();
        let mut link = linked_package(&module.package);
        // Real folders lead down to the target. Everything beside them is a link.
        for next in Path::new(&sources).iter().map(Some).chain([None]) {
            link_entries(&mut links, module, &source, &link, next)
                .with_context(|| format!("link the Swift files of `{}`", module.package))?;
            if let Some(next) = next {
                source.push(next);
                link = format!("{link}/{}", next.to_string_lossy());
            }
        }
    }
    Ok(links)
}

fn link_entries(
    links: &mut BTreeMap<ProjectPath, PackagePath>,
    module: &ResolvedModule,
    source: &Path,
    link: &str,
    except: Option<&OsStr>,
) -> Result<()> {
    let entries =
        std::fs::read_dir(source).with_context(|| format!("read {}", source.display()))?;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if Some(name.as_os_str()) == except {
            continue;
        }
        let name = name.to_str().context("file name is not UTF-8")?;
        if name.starts_with('.') {
            continue;
        }
        let link = ProjectPath::new(format!("{link}/{name}"))?;
        links.insert(link, module.package_path(&entry.path())?);
    }
    Ok(())
}

/// Convention: SwiftPM library product / target name is the
/// `PascalCase`-ised cargo crate name. So `whisker-local-store` →
/// `WhiskerLocalStore`. Module authors MUST follow this convention
/// in their hand-written `Package.swift` for the aggregator's
/// `.product(name:, package:)` lookups to resolve.
///
/// Deterministic + reversible — same input always yields same
/// output, no separator chars beyond `-` are touched.
fn crate_to_spm_target(crate_name: &str) -> String {
    let mut out = String::new();
    let mut next_upper = true;
    for ch in crate_name.chars() {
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

/// iOS floor for the aggregator when no module asks for more.
const DEFAULT_IOS_PLATFORM_MAJOR: u32 = 13;

/// `.iOS(.v15)` → `15`, read from the `platforms:` list. `None` for a
/// manifest that declares no iOS floor or spells it some other way
/// (e.g. the `.iOS("16.4")` string form) — such a module just doesn't
/// raise the aggregator's floor.
#[doc(hidden)]
pub fn parse_ios_platform_major(manifest: &str) -> Option<u32> {
    const NEEDLE: &str = ".iOS(.v";
    let rest = &manifest[manifest.find(NEEDLE)? + NEEDLE.len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The aggregator's iOS floor: the highest any module package declares.
///
/// SwiftPM refuses to resolve a dependency whose minimum platform is
/// higher than its consumer's, so pinning one version here caps what a
/// module may require — `whisker-revenuecat` needs iOS 15 (RevenueCatUI's
/// Customer Center) and could never resolve against a hardcoded `.v13`.
/// Reading it back off the modules keeps that a module-local decision.
fn ios_platform_major(modules: &[&ResolvedModule]) -> u32 {
    modules
        .iter()
        .filter_map(|m| m.native_manifest(ModulePlatform::Ios))
        .filter_map(|manifest| std::fs::read_to_string(&manifest.path).ok())
        .filter_map(|manifest| parse_ios_platform_major(&manifest))
        .chain(std::iter::once(DEFAULT_IOS_PLATFORM_MAJOR))
        .max()
        .unwrap_or(DEFAULT_IOS_PLATFORM_MAJOR)
}

/// Render `Package.swift` for the generated `WhiskerModules`
/// aggregator. Depends on the current checkout's `WhiskerRuntime` package
/// while developing Whisker, or the released package from consumer
/// workspaces, plus each discovered module package via local-path SwiftPM
/// dependency.
#[doc(hidden)]
pub fn render_modules_package_swift(
    local_whisker_package: Option<&Path>,
    modules: &[&ResolvedModule],
) -> String {
    render_platform_modules_package_swift(local_whisker_package, modules, ModulePlatform::Ios)
}

/// macOS floor shared by the Host SDK and every generated aggregator.
pub const MACOS_PLATFORM_MAJOR: u32 = 14;

fn render_platform_modules_package_swift(
    local_whisker_package: Option<&Path>,
    modules: &[&ResolvedModule],
    platform: ModulePlatform,
) -> String {
    let mut out = String::new();
    out.push_str(
        "// swift-tools-version:5.9\n\
         //\n\
         // AUTO-GENERATED by whisker-cng. Do NOT edit — re-run\n\
         // `whisker run` to refresh.\n\
         //\n\
         // The Whisker Host SDK is pinned to\n\
         // its released source package; each Whisker module ships its\n\
         // own SwiftPM package and is a local-path dependency.\n\
         // SwiftPM resolves the transitive build graph; the user\n\
         // app's pbxproj only references THIS aggregator package\n\
         // via `XCLocalSwiftPackageReference`.\n\
         //\n\
         // RegisterAll.swift (next to this file) imports each\n\
         // module and calls its per-target register fn from a\n\
         // top-level `WhiskerModuleBehaviors.registerAll()`.\n\n",
    );
    out.push_str("import PackageDescription\n\n");
    out.push_str("let package = Package(\n");
    out.push_str("    name: \"WhiskerModules\",\n");
    if platform == ModulePlatform::Macos {
        out.push_str(&format!(
            "    platforms: [.macOS(.v{MACOS_PLATFORM_MAJOR})],\n"
        ));
    } else {
        out.push_str(&format!(
            "    platforms: [.iOS(.v{})],\n",
            ios_platform_major(modules)
        ));
    }
    out.push_str("    products: [\n");
    out.push_str("        .library(name: \"WhiskerModules\", targets: [\"WhiskerModules\"]),\n");
    out.push_str("    ],\n");
    out.push_str("    dependencies: [\n");
    if let Some(path) = local_whisker_package {
        out.push_str(&format!(
            "        .package(name: \"whisker\", path: {path:?}),\n",
            path = path.display().to_string(),
        ));
    } else {
        out.push_str(&format!(
            "        .package(url: {WHISKER_IOS_SPM_URL:?}, exact: {WHISKER_IOS_SPM_VERSION:?}),\n",
        ));
    }
    for m in modules {
        // SwiftPM identifies a local package by its folder's name, which has to be unique.
        out.push_str(&format!(
            "        .package(name: {pkg:?}, path: {path:?}),\n",
            pkg = m.package,
            path = format!("packages/{}", m.package),
        ));
    }
    out.push_str("    ],\n");
    out.push_str("    targets: [\n");
    out.push_str("        .target(\n");
    out.push_str("            name: \"WhiskerModules\",\n");
    out.push_str("            dependencies: [\n");
    out.push_str("                .product(name: \"WhiskerModule\", package: \"whisker\"),\n");
    out.push_str("                .product(name: \"WhiskerRuntime\", package: \"whisker\"),\n");
    for m in modules {
        let target = crate_to_spm_target(&m.package);
        out.push_str(&format!(
            "                .product(name: {target:?}, package: {pkg:?}),\n",
            pkg = m.package
        ));
    }
    out.push_str("            ],\n");
    out.push_str("            path: \"Sources/WhiskerModules\"\n");
    out.push_str("        ),\n");
    out.push_str("    ]\n");
    out.push_str(")\n");
    out
}

/// Render `RegisterAll.swift` for the aggregator. Imports every
/// module's SwiftPM library and exposes the top-level
/// `WhiskerModuleBehaviors.registerAll()` entry point the
/// AppDelegate calls. Per-target work happens inside each
/// module's generated `_whiskerRegisterModules_<TargetName>()`.
#[doc(hidden)]
pub fn render_register_all_swift(modules: &[&ResolvedModule]) -> String {
    let mut out = String::new();
    out.push_str(
        "// AUTO-GENERATED by whisker-cng. Do NOT edit — re-run\n\
         // `whisker run` to refresh.\n\
         //\n\
         // Aggregates every Whisker module's per-target register fn,\n\
         // which is in its `WhiskerModuleGlue.swift`, into a single\n\
         // `WhiskerModuleBehaviors.registerAll()` entry point.\n\
         // The user app's AppDelegate calls this once at launch —\n\
         // the actual per-module registration work runs inside each\n\
         // `_whiskerRegisterModules_<TargetName>()`.\n\n",
    );
    out.push_str("import Foundation\n");
    out.push_str("@_exported import WhiskerModule\n");
    out.push_str("@_exported import WhiskerRuntime\n");
    for m in modules {
        let target = crate_to_spm_target(&m.package);
        out.push_str(&format!("import {target}\n"));
    }
    out.push('\n');
    out.push_str("@objc public final class WhiskerModuleBehaviors: NSObject {\n");
    out.push_str("    private static var registered = false\n");
    out.push_str("    private static let lock = NSLock()\n");
    out.push('\n');
    out.push_str("    @objc public static func registerAll() {\n");
    out.push_str("        lock.lock()\n");
    out.push_str("        defer { lock.unlock() }\n");
    out.push_str("        if registered { return }\n");
    out.push_str("        registered = true\n");
    out.push_str("        WhiskerRust.connect()\n");
    out.push_str("        WhiskerBuiltInElements.install()\n");
    if modules.is_empty() {
        out.push_str("        // (no Whisker module dependencies)\n");
    }
    let targets: Vec<_> = modules
        .iter()
        .map(|m| crate_to_spm_target(&m.package))
        .collect();
    for target in &targets {
        out.push_str(&format!("        _whiskerRegisterModules_{target}()\n"));
    }
    out.push_str(&format!(
        "#if canImport(UIKit)\n        AppEventReceivers.start({targets:?}, beside: WhiskerModuleBehaviors.self)\n#endif\n"
    ));
    out.push_str("    }\n}\n");
    out
}
