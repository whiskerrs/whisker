//! Android cargo + gradle orchestration. Shared by `whisker-cli`, the
//! `whisker-build` binary (gradle plugin path) and
//! `whisker-dev-server`'s full reload path.
//!
//! Three phases:
//!
//! 1. [`cargo_build_dylib`] — cross-compile the user crate as an ELF
//!    `.so`. Production uses a stripped, LTO'd `cdylib`; hot reload uses a
//!    `dylib` so its Rust symbols remain available to the patcher.
//!
//! 2. [`stage_jni_libs`] — drop the self-contained Rust `.so` into the gen
//!    tree's `app/src/main/jniLibs/<abi>/`.
//!
//! 3. [`run_gradle_assemble`] — invoke `gradle :app:assemble{Release,Debug}`
//!    against the generated project. Output is `app-{release,debug}.apk`
//!    under `app/build/outputs/apk/<profile>/`.
//!
//! hot reload fat-build capture (see [`crate::capture`]) is opt-in via
//! the `capture` field on [`CargoBuild`] — dev-server's full reload
//! cold rebuild passes `Some(&shims)`; gradle-plugin and direct gradle invocations pass `None`.

use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Profile;
use crate::capture::{CaptureShims, capture_env_vars};

// ----- NDK toolchain resolution --------------------------------------------

/// NDK versions Whisker is known to link against, newest first.
///
/// Newest wins so the bare-clang toolchain follows current Android ABI and
/// page-alignment behavior. Older entries remain supported for existing
/// development machines; Whisker supplies the 16 KB linker flag itself.
const PREFERRED_NDKS: &[&str] = &[
    "27.1.12297006",
    "27.0.12077973",
    "26.3.11579264",
    "26.1.10909125",
    "25.1.8937393",
    "23.1.7779620",
];

/// Toolchain paths for a given (ABI, API level) pair.
pub struct AndroidToolchain {
    pub ndk: PathBuf,
    pub clang: PathBuf,
    pub clang_cpp: PathBuf,
    pub ar: PathBuf,
    pub triple: &'static str,
}

pub fn resolve_toolchain(abi: &str, api: u32) -> Result<AndroidToolchain> {
    let ndk = ndk_home()?;
    let host = host_tag()?;
    let bin = ndk.join("toolchains/llvm/prebuilt").join(host).join("bin");
    let clang_prefix = clang_target_prefix(abi)?;
    let clang = bin.join(format!("{clang_prefix}{api}-clang"));
    let clang_cpp = bin.join(format!("{clang_prefix}{api}-clang++"));
    let ar = bin.join("llvm-ar");
    for p in [&clang, &clang_cpp, &ar] {
        if !p.exists() {
            return Err(anyhow!(
                "expected NDK toolchain binary not found: {} \
                 (check `sdkmanager --install \"ndk;{}\"`)",
                p.display(),
                PREFERRED_NDKS[0],
            ));
        }
    }
    Ok(AndroidToolchain {
        ndk,
        clang,
        clang_cpp,
        ar,
        triple: abi_to_triple(abi)?,
    })
}

/// Android SDK root: `ANDROID_HOME`, then `ANDROID_SDK_ROOT`, then the
/// location Android Studio installs to on macOS.
pub fn android_home() -> Result<PathBuf> {
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(p) = std::env::var_os(var).map(PathBuf::from)
            && p.is_dir()
        {
            return Ok(p);
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let cand = home.join("Library/Android/sdk");
        if cand.is_dir() {
            return Ok(cand);
        }
    }
    Err(anyhow!(
        "ANDROID_HOME not set and no SDK at $HOME/Library/Android/sdk",
    ))
}

fn ndk_home() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("ANDROID_NDK_HOME").map(PathBuf::from)
        && p.is_dir()
    {
        return Ok(p);
    }
    let ndk_dir = android_home()?.join("ndk");
    for v in PREFERRED_NDKS {
        let cand = ndk_dir.join(v);
        if cand.is_dir() {
            return Ok(cand);
        }
    }
    Err(anyhow!(
        "no supported NDK at {} (need one of: {})",
        ndk_dir.display(),
        PREFERRED_NDKS.join(", "),
    ))
}

fn host_tag() -> Result<&'static str> {
    if cfg!(target_os = "macos") {
        Ok("darwin-x86_64") // universal, runs on Apple Silicon too
    } else if cfg!(target_os = "linux") {
        Ok("linux-x86_64")
    } else if cfg!(target_os = "windows") {
        Ok("windows-x86_64")
    } else {
        Err(anyhow!("unsupported host OS for Android cross-compile"))
    }
}

pub fn abi_to_triple(abi: &str) -> Result<&'static str> {
    match abi {
        "arm64-v8a" => Ok("aarch64-linux-android"),
        "armeabi-v7a" => Ok("armv7-linux-androideabi"),
        "x86_64" => Ok("x86_64-linux-android"),
        "x86" => Ok("i686-linux-android"),
        other => Err(anyhow!("unknown Android ABI: {other}")),
    }
}

fn clang_target_prefix(abi: &str) -> Result<&'static str> {
    match abi {
        "arm64-v8a" => Ok("aarch64-linux-android"),
        "armeabi-v7a" => Ok("armv7a-linux-androideabi"),
        "x86_64" => Ok("x86_64-linux-android"),
        "x86" => Ok("i686-linux-android"),
        other => Err(anyhow!("unknown Android ABI: {other}")),
    }
}

// ----- cargo build ----------------------------------------------------------

pub struct CargoBuild<'a> {
    pub workspace_root: &'a Path,
    pub package: &'a str,
    pub toolchain: &'a AndroidToolchain,
    pub profile: Profile,
    /// Cargo features to forward (`--features <each>`). Empty for prod.
    pub features: &'a [String],
    /// `Some` → fold rustc/linker shim env vars into the cargo
    /// invocation, populating the hot reload capture caches. `None` →
    /// plain build. Dev-server passes `Some(&shims)` for its initial
    /// fat build and full reloads; gradle-plugin invocations pass
    /// `None` (no hot reload in prod).
    pub capture: Option<&'a CaptureShims>,
}

/// Run `cargo rustc --crate-type {cdylib,dylib} --target <triple>` against the
/// user crate. Returns the absolute path to the produced `.so`.
pub fn cargo_build_dylib(b: &CargoBuild<'_>) -> Result<PathBuf> {
    // Version-script: rustc auto-generates one that lists Rust-mangled
    // symbols in `global:` and ends with `local: *;`, which would
    // demote `Java_*` and `JNI_OnLoad` to LOCAL — `System.loadLibrary`
    // would then fail to find them. We pass a second, additive
    // version-script listing the JNI symbols; lld unions multiple
    // anonymous scripts, so JNI exports survive without touching
    // rustc's Rust-symbol list.
    let vs_dir = b.workspace_root.join("target/.whisker");
    std::fs::create_dir_all(&vs_dir).with_context(|| format!("create {}", vs_dir.display()))?;
    let vs_path = vs_dir.join("android-jni-exports.ver");
    std::fs::write(
        &vs_path,
        b"{\n  global:\n    Java_*;\n    JNI_OnLoad;\n    whisker_view_create;\n    whisker_view_present_bytes;\n    whisker_view_tick;\n    whisker_view_drive_background;\n    whisker_view_pause;\n    whisker_view_resume;\n    whisker_view_destroy;\n    whisker_view_dispatch_event;\n    whisker_view_dispatch_pointer;\n    whisker_view_dispatch_wheel;\n    whisker_view_dispatch_module_event;\n    whisker_view_dispatch_resource_event;\n};\n",
    )
    .with_context(|| format!("write {}", vs_path.display()))?;

    let triple = b.toolchain.triple;
    let triple_env = triple.replace('-', "_");
    let triple_upper = triple_env.to_uppercase();

    let crate_type = crate_type_for(b.capture.is_some(), b.features);
    let mut cmd = Command::new("cargo");
    if b.profile == Profile::Debug {
        configure_development_profile(&mut cmd, b.package);
    }
    cmd.arg("rustc")
        .args(["--target", triple])
        .args(["-p", b.package])
        .args(["--crate-type", crate_type])
        .arg("--message-format=json-render-diagnostics");
    if let Some(flag) = b.profile.cargo_flag() {
        cmd.arg(flag);
    }
    let selection = whisker_cng::ProjectDependencyGraph::native_build_selection(
        b.workspace_root,
        b.package,
        whisker_cng::GenerationTarget::Android,
        triple,
        b.features,
    )?;
    selection.apply(&mut cmd);
    for feat in b.features {
        cmd.args(["--features", feat]);
    }
    cmd.arg("--").args([
        "-C".to_string(),
        format!("link-arg=-Wl,--version-script={}", vs_path.display()),
        // 16 KB page alignment. Android 15 runs on devices with a 16 KB
        // page size, where a library laid out for 4 KB pages fails to
        // load, and Play rejects an upload that contains one. The NDK
        // links this way by default from r27 — but only through its own
        // build systems, not through the bare clang driver cargo calls,
        // so the flag has to be explicit. Passed here rather than in
        // `RUSTFLAGS` because that reaches host build scripts too,
        // where the macOS linker rejects it outright.
        "-C".to_string(),
        "link-arg=-Wl,-z,max-page-size=16384".to_string(),
    ]);
    if crate_type == "dylib" {
        cmd.arg(crate::capture::SAVE_TEMPS);
    }

    cmd.env(format!("CC_{triple_env}"), &b.toolchain.clang);
    cmd.env(format!("CXX_{triple_env}"), &b.toolchain.clang_cpp);
    cmd.env(format!("AR_{triple_env}"), &b.toolchain.ar);
    let linker_env = format!("CARGO_TARGET_{triple_upper}_LINKER");
    if std::env::var_os(&linker_env).is_none() {
        cmd.env(&linker_env, &b.toolchain.clang);
    }
    cmd.env("ANDROID_NDK_HOME", &b.toolchain.ndk);
    if b.profile == Profile::Release {
        configure_minimum_release_profile(&mut cmd);
    }
    cmd.current_dir(b.workspace_root);

    // hot reload capture shims (rustc-shim + linker-shim + cache dirs).
    // `CARGO_TARGET_<triple>_LINKER` set above is overridden here so
    // the linker shim wins for this triple — the shim forwards to
    // `WHISKER_REAL_LINKER` after writing its capture JSON. Host-only
    // artifacts (build scripts, proc-macros) keep their default
    // linker since the env is keyed by target triple.
    if let Some(c) = b.capture {
        std::fs::create_dir_all(&c.rustc_cache_dir)
            .with_context(|| format!("create rustc cache dir {}", c.rustc_cache_dir.display()))?;
        std::fs::create_dir_all(&c.linker_cache_dir)
            .with_context(|| format!("create linker cache dir {}", c.linker_cache_dir.display()))?;
        for (k, v) in capture_env_vars(c) {
            cmd.env(k, v);
        }
    }

    // Snapshot the output `.so`'s mtime so the step summary can say
    // whether cargo relinked or no-op'd — the signal that answers "did
    // my change reach native code?" when a stale `.so` is suspected.
    let lib_name = format!("lib{}.so", b.package.replace('-', "_"));
    let so_path = whisker_cng::cargo_target_dir(b.workspace_root)
        .join(triple)
        .join(b.profile.dir_name())
        .join(&lib_name);
    let so_mtime = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let before = so_mtime(&so_path);

    let cargo_step = crate::ui::step(
        crate::ui::OperationKind::Compile,
        format!("{} ({triple})", b.package),
    );
    let (status, messages) = cargo_step
        .pipe_collecting_json(&mut cmd)
        .with_context(|| format!("spawn cargo for {triple}"))?;
    if !status.success() {
        cargo_step.fail(status.to_string());
        return Err(anyhow!("cargo build failed ({status}) for {triple}"));
    }
    crate::gc::record_and_sweep(
        &crate::gc::BuildScope {
            workspace_root: b.workspace_root,
            triple,
            profile_dir: b.profile.dir_name(),
            variant: crate_type,
        },
        &messages,
    );
    cargo_step.done(match (before, so_mtime(&so_path)) {
        (None, Some(_)) => "linked",
        (Some(b), Some(a)) if a > b => "relinked",
        (_, Some(_)) => "up-to-date",
        (_, None) => "",
    });

    if !so_path.is_file() {
        return Err(anyhow!(
            "cargo finished but {} is missing",
            so_path.display(),
        ));
    }
    Ok(so_path)
}

/// A hot-reload build must be a `dylib` even when Gradle's `build-android`
/// runs it without a capture envelope, because that build is the `.so` the
/// APK ships: a `cdylib` garbage-collects upstream generic instances that a
/// patch may reference, and its `dlopen` then fails on the missing symbol.
fn crate_type_for(capture: bool, features: &[String]) -> &'static str {
    if capture
        || features
            .iter()
            .any(|feature| feature.contains("hot-reload"))
    {
        "dylib"
    } else {
        "cdylib"
    }
}

/// Keep the app crate quick to compile and hot-patch while running framework
/// and dependency code at a speed suitable for a UI event loop.
fn configure_development_profile(cmd: &mut Command, package: &str) {
    cmd.args(["--config", "profile.dev.opt-level=2"]);
    cmd.args([
        "--config",
        &format!("profile.dev.package.{package:?}.opt-level=0"),
    ]);
}

fn configure_minimum_release_profile(cmd: &mut Command) {
    cmd.env("CARGO_PROFILE_RELEASE_LTO", "fat")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1")
        .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "z")
        .env("CARGO_PROFILE_RELEASE_STRIP", "symbols")
        .env("CARGO_PROFILE_RELEASE_PANIC", "abort");
}

// ----- jniLibs staging ------------------------------------------------------

/// Copy the retained runtime `so` into `abi_dir`.
/// Lower-level than [`stage_jni_libs`] — the caller hands in the
/// already-resolved abi leaf directory rather than the gen-android
/// root. Used by the `whisker build-android` binary path, where the
/// Gradle plugin computes the destination as
/// `<buildDir>/intermediates/whisker_jni_libs/<variant>/<abi>/` and
/// passes it in via `--jni-libs-dir`.
pub fn stage_so_files(abi_dir: &Path, so: &Path, _tc: &AndroidToolchain, _abi: &str) -> Result<()> {
    std::fs::create_dir_all(abi_dir).with_context(|| format!("mkdir -p {}", abi_dir.display()))?;

    let so_name = so
        .file_name()
        .ok_or_else(|| anyhow!("so path has no filename: {}", so.display()))?;
    let dst_so = abi_dir.join(so_name);
    std::fs::copy(so, &dst_so)
        .with_context(|| format!("copy {} → {}", so.display(), dst_so.display()))?;

    let stale_libcxx = abi_dir.join("libc++_shared.so");
    if stale_libcxx.is_file() {
        std::fs::remove_file(&stale_libcxx)
            .with_context(|| format!("remove stale {}", stale_libcxx.display()))?;
    }
    warn_if_not_16k_aligned(&dst_so);

    crate::ui::info(crate::ui::labeled(
        "stage",
        format!("jniLibs ({})", so_name.to_string_lossy()),
    ));
    Ok(())
}

/// Page size a 16 KB-page device needs every loadable segment aligned
/// to. Android 15 ships such devices, `dlopen` fails on a library laid
/// out for 4 KB pages, and Play rejects an upload containing one.
const REQUIRED_PAGE_ALIGN: u64 = 16 * 1024;

/// Say so when a staged library would not load on a 16 KB-page device.
///
/// A warning rather than an error: a machine whose newest NDK predates
/// r27 can still build and run on 4 KB devices, and failing there would
/// block development outright. The message names the library, because
/// the two this stages come from different places — one is linked here,
/// the other copied out of the NDK.
fn warn_if_not_16k_aligned(so: &Path) {
    let Some(align) = max_load_align(so) else {
        return;
    };
    if align >= REQUIRED_PAGE_ALIGN {
        return;
    }
    crate::ui::warn(format!(
        "{} is aligned to {} bytes, not {REQUIRED_PAGE_ALIGN} — it will not load on a \
         16 KB-page device, and Play rejects uploads containing it. Install NDK r27 or \
         newer (`sdkmanager 'ndk;{}'`).",
        so.file_name().unwrap_or(so.as_os_str()).to_string_lossy(),
        align,
        PREFERRED_NDKS[0],
    ));
}

/// The largest `p_align` across an ELF64 shared object's loadable
/// segments, or `None` when the file isn't one this can read.
///
/// Hand-parsed rather than pulled from a crate: the two fields needed
/// sit at fixed offsets, and a build tool that only ever reads its own
/// freshly linked output does not need a general ELF reader.
fn max_load_align(so: &Path) -> Option<u64> {
    const PT_LOAD: u32 = 1;
    const E_PHOFF: usize = 0x20;
    const E_PHENTSIZE: usize = 0x36;
    const E_PHNUM: usize = 0x38;
    const P_ALIGN: usize = 0x30;

    let bytes = std::fs::read(so).ok()?;
    // ELF64, little-endian — every Android ABI Whisker targets.
    if bytes.get(..5)? != b"\x7fELF\x02" || bytes.get(5)? != &1u8 {
        return None;
    }
    let u16_at = |off: usize| -> Option<usize> {
        Some(u16::from_le_bytes(bytes.get(off..off + 2)?.try_into().ok()?) as usize)
    };
    let u32_at = |off: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(off..off + 4)?.try_into().ok()?,
        ))
    };
    let u64_at = |off: usize| -> Option<u64> {
        Some(u64::from_le_bytes(
            bytes.get(off..off + 8)?.try_into().ok()?,
        ))
    };

    let phoff = u64_at(E_PHOFF)? as usize;
    let phentsize = u16_at(E_PHENTSIZE)?;
    let phnum = u16_at(E_PHNUM)?;
    (0..phnum)
        .filter_map(|i| {
            let ph = phoff.checked_add(i.checked_mul(phentsize)?)?;
            (u32_at(ph)? == PT_LOAD).then(|| u64_at(ph + P_ALIGN))?
        })
        .max()
}

/// Copy `so` into `gen/android/app/src/main/jniLibs/<abi>/`. The
/// Gradle-plugin path goes through
/// [`stage_so_files`] directly.
pub fn stage_jni_libs(
    gen_android: &Path,
    abi: &str,
    so: &Path,
    tc: &AndroidToolchain,
) -> Result<()> {
    let dst_dir = gen_android.join("app/src/main/jniLibs").join(abi);
    stage_so_files(&dst_dir, so, tc, abi)
}

// ----- gradle ---------------------------------------------------------------

/// Invoke `./gradlew :app:assemble{Release,Debug}` on the gen tree.
/// Returns the path to the produced APK.
///
/// `features` is forwarded to the gradle plugin's `WhiskerBuildTask`
/// via the `WHISKER_FEATURES` env var (space-separated). The Kotlin
/// task splits it back into `--features <feat>` args on every
/// `whisker build-android` invocation so the resulting `.so` carries
/// the dev-runtime WebSocket client when `whisker run` asks for
/// `whisker/hot-reload`. Empty list → env stays unset and the gradle
/// plugin builds the release-shaped `.so` it always has.
///
/// `capture` is forwarded to the gradle subprocess as the same env
/// envelope `cargo_build_dylib` would apply directly. The env vars
/// inherit naturally to the gradle plugin's `whisker build-android`
/// subprocess and then to cargo, so the gradle-built `.so` picks up
/// the same `-Cdebug-assertions=on` / `--export-dynamic` flags. Without this the gradle-built `.so` lacks `--export-dynamic`
/// and the patch dylib dlopen fails with `cannot locate symbol` for any
/// inter-crate reference.
pub fn run_gradle_assemble(
    gen_android: &Path,
    profile: Profile,
    features: &[String],
    capture: Option<&CaptureShims>,
) -> Result<PathBuf> {
    let task = match profile {
        Profile::Release => ":app:assembleRelease",
        Profile::Debug => ":app:assembleDebug",
    };
    let gradle_step = crate::ui::step(crate::ui::OperationKind::Gradle, task.to_string());
    let mut cmd = gradle_command(gen_android, task)?;
    cmd.env_remove("WHISKER_FEATURES");
    if !features.is_empty() {
        cmd.env("WHISKER_FEATURES", features.join(" "));
    }
    if let Some(c) = capture {
        for (k, v) in capture_env_vars(c) {
            cmd.env(k, v);
        }
    }
    // Piping folds gradle's per-task chatter and the JVM daemon
    // advisory block into the spinner instead of scrollback.
    let status = gradle_step
        .pipe(&mut cmd)
        .with_context(|| format!("spawn {}", gen_android.join("gradlew").display()))?;
    if !status.success() {
        gradle_step.fail(format!("{status}"));
        return Err(anyhow!("gradle {task} failed ({status})"));
    }
    gradle_step.done("");
    Ok(built_apk(gen_android, profile)?.path)
}

/// An APK that Gradle built, and the ID it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Apk {
    /// The file.
    pub path: PathBuf,
    /// `applicationId` with the suffixes of its build type and product flavor.
    pub application_id: String,
}

/// The APK of the last [`run_gradle_assemble`] with `profile`.
pub fn built_apk(gen_android: &Path, profile: Profile) -> Result<Apk> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Metadata {
        application_id: String,
        elements: Vec<Element>,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Element {
        output_file: String,
    }
    let outputs = gen_android.join("app/build/outputs/apk");
    let build_type = profile.dir_name();
    let mut apks = Vec::new();
    // `debug/`, or `<flavor>/debug/` with product flavors.
    let flavors = subdirectories(&outputs)
        .filter(|flavor| !flavor.ends_with("androidTest"))
        .map(|flavor| flavor.join(build_type));
    for variant in std::iter::once(outputs.join(build_type)).chain(flavors) {
        let metadata = variant.join("output-metadata.json");
        if !metadata.is_file() {
            continue;
        }
        let metadata: Metadata = serde_json::from_slice(&std::fs::read(&metadata)?)
            .with_context(|| format!("read {}", metadata.display()))?;
        apks.extend(metadata.elements.into_iter().map(|element| Apk {
            path: variant.join(element.output_file),
            application_id: metadata.application_id.clone(),
        }));
    }
    apks.retain(|apk| apk.path.is_file());
    only(apks, |apk| &apk.path, "APK", &outputs)
}

fn subdirectories(directory: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
}

fn only<T>(mut found: Vec<T>, path: impl Fn(&T) -> &Path, kind: &str, outputs: &Path) -> Result<T> {
    if found.len() > 1 {
        let mut paths: Vec<_> = found
            .iter()
            .map(|found| format!("  {}", path(found).display()))
            .collect();
        paths.sort();
        return Err(anyhow!(
            "Whisker cannot choose between these {kind}s. Product flavors and ABI splits are not \
             supported. Delete the {kind}s that an earlier build left.\n{}",
            paths.join("\n"),
        ));
    }
    found
        .pop()
        .ok_or_else(|| anyhow!("no {kind} under {}", outputs.display()))
}

/// Shared skeleton for one `./gradlew <task>` invocation against a
/// synced `gen/android/` tree: JDK resolution, gradlew existence,
/// plain-console piping, and TUI/verbose env forwarding.
///
/// `--console=plain` forces gradle to emit line-by-line output
/// instead of its default `auto` heuristic, which on a TTY upgrades
/// to ANSI-escape-driven in-place progress redraws. We pipe gradle
/// through `Step::pipe` so the ANSI codes never reach a real
/// terminal — but our line-based classifier doesn't know how to
/// strip them, and the curated TUI's inline viewport gets corrupted
/// by cursor-moving sequences leaking through. Plain console mode
/// side-steps both.
///
/// The TUI/verbose env vars are set on the outermost gradle
/// invocation (not relied on via inheritance) because the gradle
/// Plugin sits behind a published Maven artifact — older plugin
/// versions whose `exec {}` block doesn't explicitly forward env
/// names won't propagate them to grandchild processes on every
/// gradle version.
fn gradle_command(gen_android: &Path, task: &str) -> Result<Command> {
    let java_home = resolve_java_home()?;
    let gradlew = gen_android.join("gradlew");
    if !gradlew.is_file() {
        return Err(anyhow!(
            "gradlew missing at {} — has the gen tree been synced?",
            gradlew.display(),
        ));
    }
    let mut cmd = Command::new(&gradlew);
    cmd.arg(task);
    if gradle_daemon_enabled() {
        // A warm daemon skips JVM start-up and plugin loading; idle ones exit after 30 minutes.
        cmd.arg("-Dorg.gradle.daemon.idletimeout=1800000");
    } else {
        cmd.arg("--no-daemon");
    }
    cmd.arg("--console=plain")
        .current_dir(gen_android)
        .env("JAVA_HOME", &java_home)
        // Keep Gradle's nested `modules` / `build-android` calls on the
        // exact CLI that launched this build. This is essential for local
        // `cargo run`: PATH may still contain an older installed Whisker.
        // Android Studio builds do not pass this env and the plugins retain
        // their normal PATH fallback.
        .env(
            "WHISKER_CLI",
            std::env::current_exe().context("resolve current Whisker CLI executable")?,
        );
    // Gradle only reads `ANDROID_HOME` / `local.properties`, not the default install location.
    if let Ok(sdk) = android_home() {
        cmd.env("ANDROID_HOME", sdk);
    }
    if crate::ui::is_verbose() {
        cmd.env("WHISKER_VERBOSE", "1");
    }
    crate::ui::mark_nested(&mut cmd);
    Ok(cmd)
}

/// Set to `0` to start a fresh Gradle JVM for every build.
pub const GRADLE_DAEMON_ENV: &str = "WHISKER_GRADLE_DAEMON";

fn gradle_daemon_enabled() -> bool {
    !matches!(
        std::env::var(GRADLE_DAEMON_ENV).as_deref(),
        Ok("0" | "false")
    )
}

/// Release artifact kinds `whisker build` produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseArtifact {
    /// `.aab` for Play Store upload (`:app:bundleRelease`).
    AppBundle,
    /// `.apk` for direct / internal distribution
    /// (`:app:assembleRelease`).
    Apk,
}

/// The `.aab` of the last [`run_gradle_release`].
pub fn release_bundle(gen_android: &Path) -> Result<PathBuf> {
    let outputs = gen_android.join("app/build/outputs/bundle");
    let bundles = subdirectories(&outputs)
        // `release/`, or `<flavor>Release/` with product flavors.
        .filter(|variant| {
            variant
                .to_string_lossy()
                .to_lowercase()
                .ends_with("release")
        })
        .flat_map(|variant| std::fs::read_dir(variant).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "aab"))
        .collect();
    only(bundles, |path: &PathBuf| path, "app bundle", &outputs)
}

/// Run the release gradle task for `artifact`, with signing material
/// injected through `signing_env` (the `WHISKER_ANDROID_*` variables
/// the generated `app/build.gradle.kts` reads — see the template).
/// The values point into a credential staging dir that outlives this
/// call and vanishes after the build; nothing is written to the gen
/// tree. Returns the produced artifact path.
pub fn run_gradle_release(
    gen_android: &Path,
    artifact: ReleaseArtifact,
    signing_env: &[(String, String)],
) -> Result<PathBuf> {
    let task = match artifact {
        ReleaseArtifact::AppBundle => ":app:bundleRelease",
        ReleaseArtifact::Apk => ":app:assembleRelease",
    };
    let gradle_step = crate::ui::step(crate::ui::OperationKind::Gradle, task.to_string());
    let mut cmd = gradle_command(gen_android, task)?;
    cmd.env_remove("WHISKER_FEATURES");
    for (k, v) in signing_env {
        cmd.env(k, v);
    }
    let status = gradle_step
        .pipe(&mut cmd)
        .with_context(|| format!("spawn {}", gen_android.join("gradlew").display()))?;
    if !status.success() {
        gradle_step.fail(format!("{status}"));
        return Err(anyhow!("gradle {task} failed ({status})"));
    }
    gradle_step.done("");
    let found = match artifact {
        ReleaseArtifact::AppBundle => release_bundle(gen_android)?,
        ReleaseArtifact::Apk => built_apk(gen_android, Profile::Release)?.path,
    };
    ensure_release_artifact_signed(artifact, &found)?;
    Ok(found)
}

/// Refuse to hand back an UNSIGNED release artifact — Android
/// rejects it at install time with an opaque "app can't be
/// installed" dialog, so failing here with the real cause is
/// strictly better. Unsigned output means the generated gradle
/// script never saw the `WHISKER_ANDROID_*` signingConfig (a gen
/// tree from before signing support, or a bypassed sync).
///
/// Detection is per-format: an unsigned APK announces itself via the
/// `-unsigned` filename AGP gives it; an unsigned AAB keeps the same
/// filename, so it's checked with `jarsigner -verify` (bundles are
/// v1/jar-signed — unlike APKs, whose v2+ signatures jarsigner can't
/// see).
fn ensure_release_artifact_signed(artifact: ReleaseArtifact, path: &Path) -> Result<()> {
    let unsigned = match artifact {
        ReleaseArtifact::Apk => path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().contains("-unsigned")),
        ReleaseArtifact::AppBundle => {
            let jarsigner = resolve_java_home()?.join("bin/jarsigner");
            let out = Command::new(&jarsigner)
                .arg("-verify")
                .arg(path)
                .output()
                .with_context(|| format!("spawn {}", jarsigner.display()))?;
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );
            text.contains("jar is unsigned")
        }
    };
    if unsigned {
        return Err(anyhow!(
            "{} is UNSIGNED — the generated gradle project predates release-signing \
             support. Re-run the build (the gen tree regenerates automatically); if \
             this persists, delete gen/android/ and try again.",
            path.display(),
        ));
    }
    Ok(())
}

/// Java 17 home for AGP 8.x. Looks at JAVA_HOME first; otherwise tries
/// `/usr/libexec/java_home -v 17` on macOS, then the JDK bundled with
/// Android Studio, which is what Android Studio itself runs Gradle with.
///
/// Public because the CLI's `whisker credential android` reuses it to
/// locate `keytool` (`<java_home>/bin/keytool`) for upload-keystore
/// generation — same JDK the gradle build will run under.
pub fn resolve_java_home() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("JAVA_HOME").map(PathBuf::from)
        && p.is_dir()
    {
        return Ok(p);
    }
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("/usr/libexec/java_home")
            .args(["-v", "17"])
            .output()
            .context("spawn /usr/libexec/java_home -v 17")?;
        if out.status.success() {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let p = PathBuf::from(&path);
            if p.is_dir() {
                return Ok(p);
            }
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(jbr) = android_studio_jdks(home.as_deref())
        .into_iter()
        .find(|path| path.join("bin/java").is_file())
    {
        return Ok(jbr);
    }
    Err(anyhow!(
        "JAVA_HOME unset and no JDK 17 found (checked `/usr/libexec/java_home -v 17` \
         and Android Studio's bundled JDK); install JDK 17 or set JAVA_HOME",
    ))
}

fn android_studio_jdks(home: Option<&Path>) -> Vec<PathBuf> {
    let mut apps = vec![PathBuf::from("/Applications")];
    if let Some(home) = home {
        apps.push(home.join("Applications"));
    }
    let mut jdks: Vec<PathBuf> = apps
        .into_iter()
        .map(|dir| dir.join("Android Studio.app/Contents/jbr/Contents/Home"))
        .collect();
    jdks.push(PathBuf::from("/opt/android-studio/jbr"));
    if let Some(home) = home {
        jdks.push(home.join("android-studio/jbr"));
    }
    jdks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_studio_jdks_cover_system_and_user_installs() {
        let jdks = android_studio_jdks(Some(Path::new("/Users/dev")));
        assert!(jdks.contains(&PathBuf::from(
            "/Applications/Android Studio.app/Contents/jbr/Contents/Home"
        )));
        assert!(jdks.contains(&PathBuf::from(
            "/Users/dev/Applications/Android Studio.app/Contents/jbr/Contents/Home"
        )));
        assert!(jdks.contains(&PathBuf::from("/Users/dev/android-studio/jbr")));
    }

    #[test]
    fn hot_reload_builds_are_dylibs_with_or_without_capture() {
        let hot_reload = ["whisker/hot-reload".to_string()];
        assert_eq!(crate_type_for(true, &[]), "dylib");
        assert_eq!(crate_type_for(false, &hot_reload), "dylib");
        assert_eq!(crate_type_for(false, &[]), "cdylib");
    }

    #[test]
    fn development_profile_optimizes_dependencies_but_not_the_app_crate() {
        let mut command = Command::new("cargo");
        configure_development_profile(&mut command, "list-benchmark");
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert_eq!(
            args,
            [
                "--config",
                "profile.dev.opt-level=2",
                "--config",
                "profile.dev.package.\"list-benchmark\".opt-level=0",
            ],
        );
    }

    #[test]
    fn gradle_uses_the_current_whisker_cli_for_nested_builds() {
        let tmp = std::env::temp_dir().join(format!(
            "whisker-build-gradle-cli-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("gradlew"), "#!/bin/sh\n").unwrap();

        let command = gradle_command(&tmp, ":app:assembleDebug").unwrap();
        let configured = command
            .get_envs()
            .find_map(|(key, value)| (key == "WHISKER_CLI").then_some(value))
            .flatten();
        assert_eq!(
            configured,
            Some(std::env::current_exe().unwrap().as_os_str())
        );
        if let Ok(sdk) = android_home() {
            let passed = command
                .get_envs()
                .find_map(|(key, value)| (key == "ANDROID_HOME").then_some(value))
                .flatten();
            assert_eq!(passed, Some(sdk.as_os_str()));
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn finds_the_only_apk_with_its_id_and_the_only_release_bundle() {
        let gen_android =
            std::env::temp_dir().join(format!("whisker-build-apk-test-{}", std::process::id()));
        let outputs = gen_android.join("app/build/outputs/apk");
        let variant = |directory: &str, id: &str, file: &str| {
            let directory = outputs.join(directory);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join(file), "").unwrap();
            let metadata = serde_json::json!({
                "version": 3, "applicationId": id, "elements": [{"outputFile": file}],
            });
            std::fs::write(directory.join("output-metadata.json"), metadata.to_string()).unwrap();
        };
        assert!(built_apk(&gen_android, Profile::Debug).is_err());

        variant("debug", "org.demo.dev", "renamed.apk");
        variant("release", "org.demo", "app-release.apk");
        variant("androidTest/debug", "org.demo.test", "app-test.apk");
        assert_eq!(
            built_apk(&gen_android, Profile::Debug).unwrap(),
            Apk {
                path: outputs.join("debug/renamed.apk"),
                application_id: "org.demo.dev".into(),
            }
        );

        variant("free/debug", "org.demo.free", "app-free-debug.apk");
        let error = built_apk(&gen_android, Profile::Debug).unwrap_err();
        assert!(error.to_string().contains("free/debug/app-free-debug.apk"));
        let bundles = gen_android.join("app/build/outputs/bundle");
        let bundle = |directory: &str, file: &str| {
            std::fs::create_dir_all(bundles.join(directory)).unwrap();
            std::fs::write(bundles.join(directory).join(file), "").unwrap();
        };
        bundle("debug", "app-debug.aab");
        assert!(release_bundle(&gen_android).is_err());
        bundle("release", "app-release.aab");
        assert_eq!(
            release_bundle(&gen_android).unwrap(),
            bundles.join("release/app-release.aab")
        );
        bundle("freeRelease", "app-free-release.aab");
        assert!(release_bundle(&gen_android).is_err());
        let _ = std::fs::remove_dir_all(&gen_android);
    }

    #[test]
    fn a_file_that_is_not_an_elf_reads_as_unknown() {
        let path = std::env::temp_dir().join("whisker-build-not-an-elf");
        std::fs::write(&path, b"MZ not an elf at all").unwrap();
        assert_eq!(max_load_align(&path), None);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn unsigned_apk_is_rejected() {
        let tmp = std::env::temp_dir().join("whisker-build-unsigned-apk-test");
        let _ = std::fs::create_dir_all(&tmp);
        let unsigned = tmp.join("app-release-unsigned.apk");
        std::fs::write(&unsigned, b"zip").unwrap();
        let err = ensure_release_artifact_signed(ReleaseArtifact::Apk, &unsigned).unwrap_err();
        assert!(err.to_string().contains("UNSIGNED"), "got: {err:#}");

        // A properly named release APK passes the filename check.
        let signed = tmp.join("app-release.apk");
        std::fs::write(&signed, b"zip").unwrap();
        assert!(ensure_release_artifact_signed(ReleaseArtifact::Apk, &signed).is_ok());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn abi_to_triple_maps_known_abis() {
        assert_eq!(abi_to_triple("arm64-v8a").unwrap(), "aarch64-linux-android");
        assert_eq!(abi_to_triple("x86_64").unwrap(), "x86_64-linux-android");
        assert!(abi_to_triple("bogus").is_err());
    }

    #[test]
    fn clang_target_prefix_uses_armv7a_for_armeabi() {
        assert_eq!(
            clang_target_prefix("armeabi-v7a").unwrap(),
            "armv7a-linux-androideabi",
        );
        // arm64 prefix matches the rust triple.
        assert_eq!(
            clang_target_prefix("arm64-v8a").unwrap(),
            "aarch64-linux-android",
        );
    }
}
