//! iOS cargo + xcframework + xcodebuild orchestration. Shared by
//! the `whisker-build` binary (xcodebuild Build Phase) and `whisker-dev-server`'s install
//! step.
//!
//! Two entry points:
//!
//! 1. [`build_framework_for_xcode_run_script`] — the path xcodebuild's
//!    "Whisker Prebuild" Build Phase invokes via the `whisker-build
//!    ios` CLI. Cross-compiles the user crate as a Mach-O `.dylib`
//!    for each requested arch (`$ARCHS` from Xcode), lipo-fuses sim
//!    slices when both are requested, wraps the result into a
//!    `WhiskerDriver.framework/` and drops it at
//!    `$BUILT_PRODUCTS_DIR/Frameworks/`. xcodebuild's link step picks
//!    it up via `OTHER_LDFLAGS += -framework WhiskerDriver` and the
//!    "Whisker Embed Framework" phase copies it into the `.app`
//!    bundle.
//!
//! 2. [`run_xcodebuild_app`] — invoke `xcodebuild` against the
//!    cng-generated `<scheme>.xcodeproj` under `gen/ios/`, returning
//!    the produced `.app`. Trigger #1 above runs from inside this
//!    xcodebuild invocation via the Build Phase.
//!
//! Why `dylib` (not `staticlib`)? subsecond's hot-patch model needs
//! the dylib's `.dynsym` available to read mangled Rust symbols
//! against at runtime. Matches the Android side's choice. See
//! `docs/hot-reload-internals.md`.
//!
//! hot reload fat-build capture (see [`crate::capture`]) is opt-in via
//! the `capture` parameter on the per-arch cargo helper. The
//! dev-server wires it up by setting `RUSTC_WORKSPACE_WRAPPER` /
//! `CARGO_TARGET_*_LINKER` / `CARGO_TARGET_*_RUSTFLAGS` env vars on
//! the xcodebuild Command (see `whisker-dev-server::installer`); the
//! variables propagate through to the Build Phase shell, the
//! `whisker build-ios` subprocess, and finally cargo. Direct `xcodebuild`
//! sets no env so the build runs without capture.

use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Remote SwiftPM source for the `Whisker` package — provides the native
/// module authoring API and `WhiskerModuleCodegenPlugin`. The generated aggregator `Package.swift`
/// and every module manifest reference this single identity (`whisker`,
/// the lowercased last URL path component) so the SwiftPM build graph has
/// one `WhiskerRuntime`. This is what lets iOS apps build outside the
/// monorepo — no `platforms/ios` local path required.
///
/// Keep in lockstep with the `Package.swift` at the repo root and the
/// `v<version>` git tag published for SwiftPM to resolve.
pub use whisker_cng::ios_modules::{WHISKER_IOS_SPM_URL, WHISKER_IOS_SPM_VERSION};

use crate::capture::{CaptureShims, capture_env_vars_for_triple};

pub const FRAMEWORK_NAME: &str = "WhiskerDriver";

/// Retained mobile entry points Swift calls across the framework boundary.
///
/// Leading underscore is the Mach-O C-symbol prefix; `ld64`'s
/// `-exported_symbol` flag expects it.
const BRIDGE_EXPORTS: &[&str] = &[
    "_whisker_view_create",
    "_whisker_view_tick",
    "_whisker_view_drive_background",
    "_whisker_view_pause",
    "_whisker_view_resume",
    "_whisker_view_destroy",
    "_whisker_view_dispatch_event",
    "_whisker_view_dispatch_pointer",
    "_whisker_view_dispatch_wheel",
    "_whisker_view_dispatch_module_event",
    "_whisker_view_dispatch_resource_event",
    "_whisker_aslr_anchor",
    // ld64 matches wildcards, so module crates export their own C ABI under this prefix.
    "_whisker_module_*",
];

/// `cargo rustc --release --crate-type {cdylib,dylib} --target <triple>` for one
/// iOS triple. Appends `-Wl,-exported_symbol,<sym>` for every entry in
/// [`BRIDGE_EXPORTS`] so Swift can dlsym them across the framework
/// boundary.
///
/// `--release` is always set regardless of `capture` — iOS dev's
/// hot reload capture wants the same optimised codegen prod ships. The
/// only thing that changes when `capture` is `Some` is the env-var
/// envelope (RUSTC_WORKSPACE_WRAPPER, the linker shim, debug-assertions,
/// export-dynamic) — see [`crate::capture_env_vars`].
fn cargo_build_ios_dylib(
    workspace_root: &Path,
    package: &str,
    triple: &str,
    features: &[String],
    capture: Option<&CaptureShims>,
    step: &crate::ui::Step,
) -> Result<()> {
    let mut cmd = Command::new("cargo");
    let hot_reload = features
        .iter()
        .any(|feature| feature.contains("hot-reload"));
    let crate_type = if hot_reload { "dylib" } else { "cdylib" };
    cmd.args([
        "rustc",
        "--release",
        "-p",
        package,
        "--target",
        triple,
        "--crate-type",
        crate_type,
        "--message-format=json-render-diagnostics",
    ]);
    cmd.envs(release_profile_env(hot_reload));
    let generation_target = if triple.ends_with("-apple-darwin") {
        whisker_cng::GenerationTarget::Macos
    } else {
        whisker_cng::GenerationTarget::Ios
    };
    let selection = whisker_cng::ProjectDependencyGraph::native_build_selection(
        workspace_root,
        package,
        generation_target,
        triple,
        features,
    )?;
    selection.apply(&mut cmd);
    for feat in features {
        cmd.args(["--features", feat]);
    }
    cmd.arg("--");
    for sym in BRIDGE_EXPORTS {
        cmd.arg(format!("-Clink-arg=-Wl,-exported_symbol,{sym}"));
    }
    cmd.args(strip_link_args(hot_reload));
    if hot_reload {
        cmd.arg(crate::capture::SAVE_TEMPS);
    }
    if let Some(c) = capture {
        std::fs::create_dir_all(&c.rustc_cache_dir)
            .with_context(|| format!("create rustc cache dir {}", c.rustc_cache_dir.display()))?;
        std::fs::create_dir_all(&c.linker_cache_dir)
            .with_context(|| format!("create linker cache dir {}", c.linker_cache_dir.display()))?;
        // Override with this iteration's triple: any slice built
        // without `-Cdebug-assertions=on` silently loses subsecond's
        // JumpTable dispatch and never sees a patch.
        for (k, v) in capture_env_vars_for_triple(c, Some(triple)) {
            cmd.env(k, v);
        }
    }
    cmd.current_dir(workspace_root);
    let (status, messages) = step.pipe_collecting_json(&mut cmd).context("spawn cargo")?;
    if !status.success() {
        return Err(anyhow!("cargo rustc failed for {triple} ({status})"));
    }
    crate::gc::record_and_sweep(
        &crate::gc::BuildScope {
            workspace_root,
            triple,
            profile_dir: "release",
            variant: crate_type,
        },
        &messages,
    );
    Ok(())
}

/// Cargo release-profile overrides for one Apple dylib slice.
///
/// `STRIP` stays `none` because rustc strips Apple dylibs with
/// `rust-objcopy`, which can leave the LINKEDIT string pool 4-byte
/// aligned, and Xcode's `ld` then rejects the app link with
/// "mis-aligned LINKEDIT string pool"; [`strip_link_args`] strips instead.
fn release_profile_env(hot_reload: bool) -> Vec<(&'static str, &'static str)> {
    let mut env = vec![("CARGO_PROFILE_RELEASE_STRIP", "none")];
    if hot_reload {
        // Cargo turns incremental off for `release`, which would recompile the app crate from scratch on every reload.
        env.push(("CARGO_PROFILE_RELEASE_INCREMENTAL", "true"));
    } else {
        env.extend([
            ("CARGO_PROFILE_RELEASE_LTO", "fat"),
            ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1"),
            ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "z"),
            ("CARGO_PROFILE_RELEASE_PANIC", "abort"),
        ]);
    }
    env
}

/// `ld` flags that strip the slice at link time: `-S` drops the debug
/// map, and production adds `-x` for local symbols, which hot reload
/// keeps because patches are resolved against them.
fn strip_link_args(hot_reload: bool) -> &'static [&'static str] {
    if hot_reload {
        &["-Clink-arg=-Wl,-S"]
    } else {
        &["-Clink-arg=-Wl,-S", "-Clink-arg=-Wl,-x"]
    }
}

/// Build a `<FRAMEWORK_NAME>.framework/` directory inside `parent`,
/// copying the dylib at `dylib_src` to the framework's main binary,
/// and assembling Headers/, Modules/, Info.plist. Sets the binary's
/// LC_ID_DYLIB to `@rpath/<FRAMEWORK_NAME>.framework/<FRAMEWORK_NAME>`
/// so the embedding app's `@executable_path/Frameworks` rpath
/// resolves it at runtime.
///
/// Returns the path to the constructed `.framework` directory.
fn build_framework_dir(parent: &Path, dylib_src: &Path) -> Result<PathBuf> {
    let fw_dir = parent.join(format!("{FRAMEWORK_NAME}.framework"));
    crate::ui::debug(format!("stage {}", fw_dir.display()));
    if fw_dir.exists() {
        std::fs::remove_dir_all(&fw_dir)?;
    }
    std::fs::create_dir_all(&fw_dir)?;

    // Main binary: copy dylib, rename to `<FRAMEWORK_NAME>` (no
    // extension, no `lib` prefix — Apple's flat-framework convention).
    let binary_dst = fw_dir.join(FRAMEWORK_NAME);
    std::fs::copy(dylib_src, &binary_dst)
        .with_context(|| format!("copy {} → {}", dylib_src.display(), binary_dst.display()))?;

    // `crates/whisker-driver-sys/build.rs` already passes
    // `-Wl,-install_name,…`; rewriting it here too covers the lipo'd
    // fat binary and any invocation that missed the build-script flag.
    let install_name = format!("@rpath/{FRAMEWORK_NAME}.framework/{FRAMEWORK_NAME}");
    let status = Command::new("install_name_tool")
        .args(["-id", &install_name])
        .arg(&binary_dst)
        .status()
        .context("spawn install_name_tool")?;
    if !status.success() {
        return Err(anyhow!(
            "install_name_tool failed on {} ({status})",
            binary_dst.display(),
        ));
    }

    let hdr_dir = fw_dir.join("Headers");
    std::fs::create_dir_all(&hdr_dir)?;
    std::fs::write(
        hdr_dir.join("whisker.h"),
        "#pragma once\n\n/*\n * Link-only application framework. The stable typed Host ABI is declared by\n * WhiskerCBridge/whisker_mobile.h so this wrapper cannot drift from it.\n */\n",
    )?;

    // The repo-level modulemap is a plain `module …` declaration; a
    // framework needs the `framework module` keyword for Xcode to
    // `import` it.
    let mod_dir = fw_dir.join("Modules");
    std::fs::create_dir_all(&mod_dir)?;
    std::fs::write(
        mod_dir.join("module.modulemap"),
        format!(
            "framework module {FRAMEWORK_NAME} {{\n    \
             header \"whisker.h\"\n    \
             export *\n\
             }}\n"
        ),
    )?;

    // Info.plist — Apple's mandatory bundle metadata. Without this,
    // codesign on the embedded framework fails with "bundle format
    // unrecognized, invalid, or unsuitable".
    std::fs::write(
        fw_dir.join("Info.plist"),
        framework_info_plist(&min_os_version()),
    )?;

    Ok(fw_dir)
}

// ----- Xcode Run Script Phase entry point -----------------------------------

/// Inputs from an Xcode Run Script Build Phase invocation of the
/// `whisker-build` binary. Mirrors the Xcode environment 1:1 — the
/// caller (binary's `run_ios`) parses argv into one of these and
/// hands it to [`build_framework_for_xcode_run_script`].
pub struct XcodeRunScriptInputs<'a> {
    pub workspace_root: &'a Path,
    pub package: &'a str,
    /// `PLATFORM_NAME` — `"iphoneos"` or `"iphonesimulator"`. Drives
    /// the internal arch-to-Rust-triple mapping.
    pub platform: &'a str,
    /// `ARCHS`, split on whitespace by the caller. Each entry is
    /// `"arm64"` or `"x86_64"`. Multi-arch is only meaningful when
    /// `platform == "iphonesimulator"` — the iphoneos slice is always
    /// arm64 today.
    pub archs: &'a [&'a str],
    /// Cargo `--features` to forward to each slice's cross-compile.
    /// `whisker run` populates `["whisker/hot-reload"]` so the user
    /// dylib carries the dev-runtime WebSocket client; direct `xcodebuild` invocations
    /// leaves this empty for prod.
    pub features: &'a [String],
    /// Hot reload capture envelope; `None` when the caller's environment
    /// already carries it (xcodebuild's Build Phase) or the build is plain.
    pub capture: Option<&'a CaptureShims>,
}

/// Cross-compile + framework-wrap path for the Xcode Run Script
/// Phase. Cargo-builds one dylib per requested arch, lipo-fuses sim
/// slices when both archs are requested, wraps the result into a
/// `WhiskerDriver.framework/` and drops it at
/// `<built_products_dir>/Frameworks/<FRAMEWORK_NAME>.framework/`
/// where xcodebuild's link step picks it up via
/// `OTHER_LDFLAGS += -framework WhiskerDriver`.
///
/// Returns the path to the produced `.framework` directory.
pub fn build_framework_for_xcode_run_script(
    inputs: &XcodeRunScriptInputs<'_>,
    built_products_dir: &Path,
) -> Result<PathBuf> {
    if inputs.archs.is_empty() {
        return Err(anyhow!("--archs is empty; Xcode passed no ARCHS"));
    }

    let lib_stem = inputs.package.replace('-', "_");
    let cargo_dylib_name = format!("lib{lib_stem}.dylib");

    let mut slice_paths: Vec<PathBuf> = Vec::with_capacity(inputs.archs.len());
    for arch in inputs.archs {
        let triple = map_arch_to_triple(inputs.platform, arch)?;
        let s = crate::ui::step(
            crate::ui::OperationKind::Compile,
            format!("{} ({triple})", inputs.package),
        );
        cargo_build_ios_dylib(
            inputs.workspace_root,
            inputs.package,
            triple,
            inputs.features,
            inputs.capture,
            &s,
        )?;
        s.done("");
        slice_paths.push(
            whisker_cng::cargo_target_dir(inputs.workspace_root)
                .join(triple)
                .join("release")
                .join(&cargo_dylib_name),
        );
    }

    // Scratch area for lipo + wrap, under `target/` so `cargo clean`
    // reaps it.
    let out_dir = inputs
        .workspace_root
        .join("target/whisker-driver/run-script");
    if out_dir.exists() {
        std::fs::remove_dir_all(&out_dir)
            .with_context(|| format!("rm -rf {}", out_dir.display()))?;
    }
    std::fs::create_dir_all(&out_dir).with_context(|| format!("mkdir -p {}", out_dir.display()))?;

    let combined_dylib: PathBuf = if slice_paths.len() == 1 {
        slice_paths.into_iter().next().expect("checked len == 1")
    } else {
        let fat = out_dir.join(&cargo_dylib_name);
        crate::ui::debug(format!("lipo {}", fat.display()));
        let mut cmd = Command::new("lipo");
        cmd.arg("-create");
        for p in &slice_paths {
            if !p.is_file() {
                return Err(anyhow!("expected dylib not built: {}", p.display()));
            }
            cmd.arg(p);
        }
        cmd.args(["-output"]).arg(&fat);
        let status = cmd.status().context("spawn lipo")?;
        if !status.success() {
            return Err(anyhow!("lipo failed ({status})"));
        }
        fat
    };

    if inputs.platform == "macosx" {
        return publish_macos_library(&combined_dylib, built_products_dir);
    }
    let staged_fw = build_framework_dir(&out_dir, &combined_dylib)?;

    // Xcode's embed-frameworks phase scans `Frameworks/` at link time.
    let frameworks_dst = built_products_dir.join("Frameworks");
    std::fs::create_dir_all(&frameworks_dst)
        .with_context(|| format!("mkdir -p {}", frameworks_dst.display()))?;
    let published_fw = frameworks_dst.join(format!("{FRAMEWORK_NAME}.framework"));
    if published_fw.exists() {
        std::fs::remove_dir_all(&published_fw)
            .with_context(|| format!("rm -rf {}", published_fw.display()))?;
    }
    copy_dir_recursive(&staged_fw, &published_fw)?;
    crate::ui::info(crate::ui::labeled(
        "stage",
        format!("Frameworks ({FRAMEWORK_NAME}.framework)"),
    ));
    Ok(published_fw)
}

/// Places the app library where the macOS target links and embeds it.
fn publish_macos_library(dylib: &Path, built_products_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(built_products_dir)
        .with_context(|| format!("mkdir -p {}", built_products_dir.display()))?;
    let published = built_products_dir.join(whisker_cng::macos::DRIVER_LIBRARY);
    std::fs::copy(dylib, &published)
        .with_context(|| format!("copy {} → {}", dylib.display(), published.display()))?;
    let install_name = format!("@rpath/{}", whisker_cng::macos::DRIVER_LIBRARY);
    let status = Command::new("install_name_tool")
        .args(["-id", &install_name])
        .arg(&published)
        .status()
        .context("spawn install_name_tool")?;
    if !status.success() {
        return Err(anyhow!(
            "install_name_tool failed on {} ({status})",
            published.display()
        ));
    }
    crate::ui::info(crate::ui::labeled(
        "stage",
        whisker_cng::macos::DRIVER_LIBRARY,
    ));
    Ok(published)
}

/// Xcode `ARCHS` value for the Simulator slice this host runs natively.
pub fn host_simulator_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        "arm64"
    }
}

/// Translate Xcode's `(PLATFORM_NAME, ARCH)` pair into the matching
/// Rust target triple. Pairs that can't appear in a real Xcode
/// build (`iphoneos` + `x86_64`, the long-deprecated armv7 device
/// slice) hit the catch-all so the binary surfaces a clear error
/// before cargo even starts.
fn map_arch_to_triple(platform: &str, arch: &str) -> Result<&'static str> {
    match (platform, arch) {
        ("iphoneos", "arm64") => Ok("aarch64-apple-ios"),
        ("iphonesimulator", "arm64") => Ok("aarch64-apple-ios-sim"),
        ("iphonesimulator", "x86_64") => Ok("x86_64-apple-ios"),
        ("macosx", "arm64") => Ok("aarch64-apple-darwin"),
        ("macosx", "x86_64") => Ok("x86_64-apple-darwin"),
        (p, a) => Err(anyhow!(
            "unsupported (PLATFORM_NAME, ARCH) pair: ({p}, {a})"
        )),
    }
}

/// `cp -R src dst` — file by file so we don't drag in a `fs_extra`
/// dep just for one call site. The framework dir is shallow enough
/// (Headers/, Modules/, plus the binary + Info.plist) that an
/// inline walk is cheaper than vendoring a crate.
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst).with_context(|| format!("mkdir -p {}", dst.display()))?;
    for entry in std::fs::read_dir(src).with_context(|| format!("readdir {}", src.display()))? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)
                .with_context(|| format!("copy {} → {}", from.display(), to.display()))?;
        }
    }
    Ok(())
}

/// The app's iOS deployment target, straight from the environment
/// xcodebuild runs the Build Phase with — the same value the app
/// target itself compiles against, and the value cargo hands the Rust
/// dylib. Falls back to whisker's own floor outside xcodebuild.
fn min_os_version() -> String {
    std::env::var("IPHONEOS_DEPLOYMENT_TARGET").unwrap_or_else(|_| DEFAULT_MIN_OS.to_string())
}

const DEFAULT_MIN_OS: &str = "13.0";

/// Minimal Info.plist that satisfies codesign + dyld for an embedded
/// iOS framework. CFBundleExecutable must match the binary filename
/// (= `FRAMEWORK_NAME`).
///
/// `MinimumOSVersion` tracks the app's deployment target rather than a
/// constant: App Store validation rejects the upload when an embedded
/// framework disagrees with the app about its minimum
/// ("The bundle …/WhiskerDriver.framework does not support the minimum
/// OS Version specified in the Info.plist", 90208), and the dylib
/// inside really is built for whatever xcodebuild passed down.
fn framework_info_plist(min_os: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>{FRAMEWORK_NAME}</string>
    <key>CFBundleIdentifier</key>
    <string>rs.whisker.{lower}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>{FRAMEWORK_NAME}</string>
    <key>CFBundlePackageType</key>
    <string>FMWK</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>MinimumOSVersion</key>
    <string>{min_os}</string>
</dict>
</plist>
"#,
        lower = FRAMEWORK_NAME.to_lowercase(),
    )
}

// ----- xcodebuild -----------------------------------------------------------

/// Configuration for an `xcodebuild` invocation against the
/// CNG-generated `gen/ios/<scheme>.xcodeproj`.
/// Run `xcodebuild -configuration <configuration>` and return the
/// produced `.app` directory.
pub fn run_xcodebuild_app(args: &XcodebuildArgs<'_>) -> Result<PathBuf> {
    let project = args
        .gen_ios
        .join(format!("{}.xcodeproj", args.xcodeproj_name));
    if !project.is_dir() {
        return Err(anyhow!(
            "Xcode project missing at {} — did `xcodegen generate` run?",
            project.display(),
        ));
    }

    let xc_step = crate::ui::step(
        crate::ui::OperationKind::Xcodebuild,
        args.xcodeproj_name.to_string(),
    );
    let destination = match args.sdk {
        "iphonesimulator" => "generic/platform=iOS Simulator".to_string(),
        "iphoneos" => "generic/platform=iOS".to_string(),
        other => return Err(anyhow!("unknown SDK: {other}")),
    };

    let mut cmd = Command::new("xcodebuild");
    cmd.arg("-project")
        .arg(&project)
        .args(["-scheme", args.scheme])
        .args(["-configuration", args.configuration])
        .args(["-destination", &destination])
        .arg("-derivedDataPath")
        .arg(args.derived_data)
        // The WhiskerModuleCodegenPlugin is a SwiftPM build-tool plugin;
        // Xcode gates plugins behind an interactive trust prompt that a
        // headless build can't answer, so skip validation (the plugin
        // ships from Whisker's own `whisker` SPM package).
        .arg("-skipPackagePluginValidation")
        // `@WhiskerModule` is implemented by a Swift compiler macro.
        // Xcode has a separate trust gate for compiler macros, so the
        // package-plugin flag above is not sufficient on a clean host.
        .arg("-skipMacroValidation")
        .args(["-quiet", "build"]);
    if let Some(p) = args.whisker_runtime_path {
        cmd.env("WHISKER_IOS_RUNTIME", p);
    }
    if let Some(p) = args.whisker_ios_macros_path {
        cmd.env("WHISKER_IOS_MACROS", p);
    }
    crate::ui::mark_nested(&mut cmd);
    let status = xc_step
        .pipe_filtered(&mut cmd, is_xcodebuild_noise)
        .context("spawn xcodebuild")?;
    if !status.success() {
        xc_step.fail(status.to_string());
        return Err(anyhow!("xcodebuild failed ({status})"));
    }
    xc_step.done("");

    let product_subdir = match args.sdk {
        "iphonesimulator" => format!("{}-iphonesimulator", args.configuration),
        "iphoneos" => format!("{}-iphoneos", args.configuration),
        _ => unreachable!("checked above"),
    };
    let app = args
        .derived_data
        .join("Build/Products")
        .join(product_subdir)
        .join(format!("{}.app", args.scheme));
    if !app.is_dir() {
        return Err(anyhow!(
            "xcodebuild succeeded but {} is missing",
            app.display(),
        ));
    }
    Ok(app)
}

// ============================================================================
// Release (ipa) pipeline — `whisker build ipa`
// ============================================================================

/// ExportOptions.plist `method` values. Spelled exactly like Apple's
/// plist values (and Flutter's `--export-method`), so the string the
/// user typed matches what xcodebuild's own errors echo back —
/// deliberately NOT fastlane's hyphen-less `adhoc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportMethod {
    /// App Store / TestFlight distribution.
    AppStoreConnect,
    /// Device-limited distribution (Firebase App Distribution etc.);
    /// requires tester UDIDs registered on the developer portal.
    AdHoc,
}

impl ExportMethod {
    pub fn plist_value(self) -> &'static str {
        match self {
            ExportMethod::AppStoreConnect => "app-store-connect",
            ExportMethod::AdHoc => "ad-hoc",
        }
    }
}

/// Signing inputs for the release pipeline. All auth flows through
/// the App Store Connect API key (whisker's one true path — no
/// Xcode-session dependence, identical local and CI), with the
/// cloud-managed distribution certificate doing the actual signing
/// at export time.
pub struct ReleaseSigning<'a> {
    pub team_id: &'a str,
    /// Absolute path to `AuthKey_<key_id>.p8` — points into the
    /// caller's credential staging dir.
    pub key_path: &'a Path,
    pub key_id: &'a str,
    pub issuer_id: &'a str,
}

pub struct IosReleaseInputs<'a> {
    /// `gen/ios/` — synced by cng before this runs.
    pub gen_dir: &'a Path,
    pub scheme: &'a str,
    pub workspace_root: &'a Path,
    /// User app crate name — namespaces the archive/export output dir.
    pub package: &'a str,
    pub method: ExportMethod,
    pub signing: ReleaseSigning<'a>,
}

fn release_out_root(workspace_root: &Path, package: &str) -> PathBuf {
    workspace_root
        .join("target/whisker/ios-release")
        .join(package)
}

/// The `.ipa` the last [`archive_and_export`] for `package` left on
/// disk. Export names it after the app's product name, so this scans
/// rather than guesses.
pub fn exported_ipa(workspace_root: &Path, package: &str) -> Option<PathBuf> {
    std::fs::read_dir(release_out_root(workspace_root, package).join("export"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "ipa"))
}

/// `xcodebuild archive` → `xcodebuild -exportArchive` → `.ipa`.
///
/// Signing setup is passed as command-line build settings
/// (`DEVELOPMENT_TEAM` / `CODE_SIGN_STYLE=Automatic`), NOT baked
/// into the generated pbxproj — the gen tree stays team-agnostic and
/// `whisker run` (simulator) never sees signing at all.
/// `-allowProvisioningUpdates` + the API-key flags let xcodebuild
/// mint dev certificates, register the bundle id, and (re)generate
/// profiles headlessly on both dev machines and CI.
///
/// The archive is kept on disk between runs: adding ad-hoc test
/// devices only needs the export step re-run, and xcodebuild archive
/// itself overwrites stale archives.
pub fn archive_and_export(inputs: &IosReleaseInputs<'_>) -> Result<PathBuf> {
    let IosReleaseInputs {
        gen_dir,
        scheme,
        workspace_root,
        package,
        method,
        signing,
    } = inputs;
    let xcode_project = gen_dir.join(format!("{scheme}.xcodeproj"));
    if !xcode_project.is_dir() {
        return Err(anyhow!(
            "Xcode project missing at {} — has the gen tree been synced?",
            xcode_project.display(),
        ));
    }
    let out_root = release_out_root(workspace_root, package);
    std::fs::create_dir_all(&out_root).with_context(|| format!("mkdir {}", out_root.display()))?;
    let archive_path = out_root.join(format!("{scheme}.xcarchive"));

    // ---- archive ---------------------------------------------------
    let archive_step = crate::ui::step(
        crate::ui::OperationKind::Xcodebuild,
        format!("archive {scheme}"),
    );
    let mut cmd = Command::new("xcodebuild");
    cmd.env_remove("WHISKER_FEATURES");
    cmd.arg("-project")
        .arg(&xcode_project)
        .args(["-scheme", scheme])
        .args(["-configuration", "Release"])
        .args(["-destination", "generic/platform=iOS"])
        .arg("-archivePath")
        .arg(&archive_path)
        // SwiftPM build-tool plugins sit behind an interactive trust
        // prompt headless builds can't answer.
        .arg("-skipPackagePluginValidation")
        .arg("-skipMacroValidation")
        .arg("-allowProvisioningUpdates")
        .arg("-authenticationKeyPath")
        .arg(signing.key_path)
        .args(["-authenticationKeyID", signing.key_id])
        .args(["-authenticationKeyIssuerID", signing.issuer_id])
        .arg("archive")
        // Command-line build settings override the pbxproj: the
        // template's dev-loop identity stays untouched, release
        // builds get automatic signing under the credential's team.
        .arg(format!("DEVELOPMENT_TEAM={}", signing.team_id))
        .arg("CODE_SIGN_STYLE=Automatic")
        .arg("CODE_SIGN_IDENTITY=Apple Development")
        .current_dir(gen_dir);
    quiet_unless_verbose(&mut cmd);
    crate::ui::mark_nested(&mut cmd);
    let status = archive_step
        .pipe_filtered(&mut cmd, is_xcodebuild_noise)
        .context("spawn xcodebuild archive")?;
    if !status.success() {
        archive_step.fail(format!("{status}"));
        return Err(anyhow!("xcodebuild archive failed ({status})"));
    }
    archive_step.done("");

    // ---- export ----------------------------------------------------
    let options_path = out_root.join("ExportOptions.plist");
    std::fs::write(
        &options_path,
        export_options_plist(*method, signing.team_id),
    )
    .with_context(|| format!("write {}", options_path.display()))?;
    let export_dir = out_root.join("export");

    let export_step = crate::ui::step(
        crate::ui::OperationKind::Xcodebuild,
        format!("export {}", method.plist_value()),
    );
    let mut cmd = Command::new("xcodebuild");
    cmd.arg("-exportArchive")
        .arg("-archivePath")
        .arg(&archive_path)
        .arg("-exportOptionsPlist")
        .arg(&options_path)
        .arg("-exportPath")
        .arg(&export_dir)
        .arg("-allowProvisioningUpdates")
        .arg("-authenticationKeyPath")
        .arg(signing.key_path)
        .args(["-authenticationKeyID", signing.key_id])
        .args(["-authenticationKeyIssuerID", signing.issuer_id]);
    quiet_unless_verbose(&mut cmd);
    crate::ui::mark_nested(&mut cmd);
    let status = export_step
        .pipe_filtered(&mut cmd, is_xcodebuild_noise)
        .context("spawn xcodebuild -exportArchive")?;
    if !status.success() {
        export_step.fail(format!("{status}"));
        return Err(anyhow!(
            "xcodebuild -exportArchive failed ({status}) — if this is a signing error, \
             re-check the stored key with `whisker credential ios`",
        ));
    }
    export_step.done("");

    let ipa = exported_ipa(workspace_root, package).ok_or_else(|| {
        anyhow!(
            "export succeeded but no .ipa found under {}",
            export_dir.display(),
        )
    })?;
    Ok(ipa)
}

/// Limits `xcodebuild` to warnings and errors; a release archive otherwise
/// prints every compile, link and sign command.
fn quiet_unless_verbose(cmd: &mut Command) {
    if !crate::ui::is_verbose() {
        cmd.arg("-quiet");
    }
}

/// The ExportOptions.plist for one export. Nothing secret in here —
/// it lands under `target/whisker/ios-release/` and is regenerated
/// every run.
fn export_options_plist(method: ExportMethod, team_id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>method</key>
	<string>{}</string>
	<key>signingStyle</key>
	<string>automatic</string>
	<key>teamID</key>
	<string>{}</string>
	<key>destination</key>
	<string>export</string>
</dict>
</plist>
"#,
        method.plist_value(),
        team_id,
    )
}

/// `xcodebuild`'s `-quiet` flag silences progress chatter but the
/// underlying compiler still emits diagnostics. Framework deprecation
/// cascades can produce hundreds of non-actionable lines on every build, so
/// the concise UI filters warning chains while verbose mode preserves them.
///
/// Approach: drop anything that looks like a clang / xcodebuild
/// warning chain — the `warning:` line, the `note:` follow-ups,
/// the source-line listings (`  217 |`, `      |   ^`), the
/// "in file included from" / "N warnings generated." summaries,
/// and the `[MT] IDERunDestination` IDE chatter.
///
/// Real errors are preserved: lines containing `error:` /
/// `fatal error:` / `** BUILD FAILED **` always fall through.
pub fn is_xcodebuild_noise(raw: &str) -> bool {
    // `--verbose` means "show me the full tool output", deprecation
    // chain included.
    if crate::ui::is_verbose() {
        return false;
    }

    let line = raw.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '·');

    // Xcode's header for a step that printed diagnostics and still succeeded.
    if line.starts_with("error: the following command failed with exit code 0") {
        return true;
    }

    // First, so a `warning:`-prefixed error isn't suppressed below.
    if line.starts_with("error:")
        || line.contains(" error:")
        || line.starts_with("fatal error:")
        || line.starts_with("** BUILD FAILED")
        || line.starts_with("** BUILD INTERRUPTED")
    {
        return false;
    }

    // `2026-05-21 18:21:52.770 xcodebuild[54160:34595363] [MT] IDERunDestination …`
    if raw.starts_with("20") && raw.contains("xcodebuild[") && raw.contains("] [MT] ") {
        return true;
    }

    // Headers and trailers framing a Swift diagnostic.
    if line.starts_with("SwiftCompile ")
        || line.starts_with("SwiftEmitModule ")
        || line.starts_with("CompileC ")
        || (line.starts_with("[#") && line.contains("]: <https://"))
    {
        return true;
    }

    // A destination warning followed by one `{ platform:… }` line per match.
    if line
        .starts_with("--- xcodebuild: WARNING: Using the first of multiple matching destinations")
        || line.starts_with("{ platform:")
    {
        return true;
    }

    // The xcframework command's success line.
    if line.starts_with("xcframework successfully written out to:") {
        return true;
    }

    // Diagnostic chain: warnings, notes, source listings, summary.
    if line.starts_with("warning:")
        || line.contains(" warning:")
        || line.starts_with("note:")
        || line.contains(" note:")
        || line.starts_with("In file included from")
        || line.ends_with(" warnings generated.")
        || line.ends_with(" warning generated.")
    {
        return true;
    }

    // Source-line listings rendered alongside the warning chain:
    //   `217 | #import "FrameworkHeader.h"`
    //   `    | ^`
    //   `56 |`        (empty source line for context)
    // After trimming leading whitespace and ALL leading digits, the
    // remainder always starts with `|` — trimming a single character
    // would miss multi-digit line numbers.
    let after_digits = line
        .trim_start()
        .trim_start_matches(|c: char| c.is_ascii_digit() || c.is_ascii_whitespace());
    if after_digits.starts_with('|') {
        return true;
    }

    false
}

#[cfg(test)]
mod tests;

mod swift_modules;

pub use swift_modules::XcodebuildArgs;
#[cfg(test)]
use whisker_cng::ios_modules::{
    parse_ios_platform_major, render_modules_package_swift, render_register_all_swift,
};
