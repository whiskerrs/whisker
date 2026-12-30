//! Render the Android host project under `gen/android/` from an
//! [`Config`].
//!
//! The output mirrors a small AGP-flavoured Android Studio project:
//!
//! ```text
//! gen/android/
//! ├── app/
//! │   ├── build.gradle.kts
//! │   └── src/main/
//! │       ├── AndroidManifest.xml
//! │       ├── jniLibs/                          (populated at build time)
//! │       └── kotlin/<package-path>/MainActivity.kt
//! ├── build.gradle.kts
//! ├── settings.gradle.kts
//! ├── gradle.properties
//! ├── gradlew
//! ├── gradlew.bat
//! └── gradle/wrapper/
//!     ├── gradle-wrapper.jar
//!     └── gradle-wrapper.properties
//! ```
//!
//! The package path under `kotlin/` is `applicationId` with dots
//! converted to slashes: `rs.whisker.examples.helloworld` →
//! `rs/whisker/examples/helloworld/`.

use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use whisker_config::Config;
use whisker_plugin::FileEntry;

use crate::fingerprint;
use crate::render::render;

pub mod application;
mod module_glue;
mod project_render;
pub(crate) use module_glue::add_module_glue;
pub use module_glue::kotlin_module_glue;
pub use project_render::{AndroidProjectInputs, render_project, sync_project};

// Text templates go through `{{placeholder}}` substitution; the gradle
// wrapper jar is copied verbatim, and `gradlew` needs the +x bit on
// Unix, so each group is written separately below.

const COLORS_XML: &str = include_str!("templates/android/app/src/main/res/values/colors.xml");
const STYLES_XML: &str = include_str!("templates/android/app/src/main/res/values/styles.xml");
const STYLES_V31_XML: &str =
    include_str!("templates/android/app/src/main/res/values-v31/styles.xml");
const MAIN_ACTIVITY_KT: &str =
    include_str!("templates/android/app/src/main/kotlin/MainActivity.kt");
const GRADLE_PROPERTIES: &str = include_str!("templates/android/gradle.properties");
const GRADLEW: &str = include_str!("templates/android/gradlew");
const GRADLEW_BAT: &str = include_str!("templates/android/gradlew.bat");
const GRADLE_WRAPPER_PROPERTIES: &str =
    include_str!("templates/android/gradle/wrapper/gradle-wrapper.properties");
const GRADLE_WRAPPER_JAR: &[u8] =
    include_bytes!("templates/android/gradle/wrapper/gradle-wrapper.jar");

/// Inputs the Android renderer pulls out of `Config`, plus a few
/// values the cli passes in (the dylib name, the workspace location).
/// Struct rather than a tuple so the fingerprint serialization stays
/// stable as fields are added.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AndroidInputs {
    pub app_name: String,
    /// Static Host background configured in `whisker.rs` (`#RRGGBB`).
    pub background: String,
    pub version: String,
    pub build_number: u32,
    pub application_id: String,
    pub min_sdk: u32,
    pub target_sdk: u32,
    /// Crate name with hyphens replaced by underscores — what
    /// `System.loadLibrary` and `keepDebugSymbols` reference.
    pub rust_lib_name: String,
    /// Path the generated `settings.gradle.kts` writes into the
    /// `whisker { workspace = file(...) }` block. The Settings
    /// plugin resolves it relative to `gen/android/`, so callers
    /// typically pass `../..` (or similar) — the path to the cargo
    /// workspace root containing the user app's `Cargo.toml`.
    pub whisker_workspace_path: PathBuf,
    /// Whisker source checkout whose `platforms/android` builds the Host
    /// runtime and Gradle plugin. `None` uses the published artifacts unless
    /// `whisker_workspace_path` is a Whisker source checkout.
    #[serde(default)]
    pub whisker_host_sdk_path: Option<PathBuf>,
    /// Cargo crate name of the user app. Echoed into
    /// `whisker { userPackage = "..." }`. The Settings plugin
    /// walks the cargo dep graph rooted here for
    /// `[package.metadata.whisker.module.platforms]` module deps.
    pub whisker_user_package: String,
    /// Version for `rs.whisker:whisker-runtime-android:<this>` and its
    /// sibling SDK coordinates.
    pub whisker_sdk_version: String,
    /// `rs.whisker:rs.whisker.gradle.plugin:<this>` version pinned in
    /// `pluginManagement.plugins`. Independent of `whisker_sdk_version`
    /// — gradle-plugin and SDK release on separate `gradle-plugin-v*` /
    /// `sdk-v*` tag streams.
    pub whisker_gradle_plugin_version: String,
    /// gh-pages Maven URL hosting Whisker's plugins + SDK. Templates
    /// declare it in both `pluginManagement.repositories` and
    /// `dependencyResolutionManagement.repositories`.
    pub whisker_maven_url: String,
    /// Schemes of the deep links that `MainActivity` opens.
    #[serde(default)]
    pub main_activity_url_schemes: Vec<String>,
    /// `android:screenOrientation` of `MainActivity`.
    #[serde(default)]
    pub main_activity_screen_orientation: Option<String>,
    /// Bump whenever the template *shape* changes (added file, renamed
    /// placeholder, …). The fingerprint mixes this in, so without a
    /// bump existing `gen/` trees keep their stale output.
    pub template_version: u32,
    /// Application Cargo inputs included in the generation fingerprint.
    pub cargo_selection: crate::CargoSelection,
}

/// Render the Android project into `out_dir` (typically
/// `<crate_dir>/gen/android`). Returns whether files were actually
/// rewritten — `false` means the cached fingerprint matched and the
/// existing tree was reused.
pub fn sync(out_dir: &Path, inputs: &AndroidInputs) -> Result<bool> {
    sync_project(
        out_dir,
        &AndroidProjectInputs {
            project: application::declarations(inputs)?,
            app_crate_dir: None,
            cargo_selection: inputs.cargo_selection.clone(),
            template_version: inputs.template_version,
        },
    )
}

/// Build the `{{var}}` table from `inputs`.
pub(crate) fn template_vars(inputs: &AndroidInputs) -> HashMap<&'static str, String> {
    let mut v = HashMap::new();
    v.insert("background", inputs.background.clone());
    v.insert("android_application_id", inputs.application_id.clone());

    v.insert("rust_lib_name", inputs.rust_lib_name.clone());
    v.insert(
        "whisker_workspace_path",
        inputs.whisker_workspace_path.display().to_string(),
    );
    v.insert(
        "whisker_host_sdk_path",
        inputs
            .whisker_host_sdk_path
            .as_ref()
            .unwrap_or(&inputs.whisker_workspace_path)
            .display()
            .to_string(),
    );
    v.insert("whisker_user_package", inputs.whisker_user_package.clone());
    v.insert("whisker_sdk_version", inputs.whisker_sdk_version.clone());
    v.insert(
        "whisker_gradle_plugin_version",
        inputs.whisker_gradle_plugin_version.clone(),
    );
    v
}

/// `rootProject.name`. Lowercase, hyphenated form of the app name —
/// e.g. `Podcast` → `podcast-android`. Matches the existing
/// example convention (gradle warns on uppercase project names).
fn project_name(app_name: &str) -> String {
    let mut out = String::new();
    for (i, c) in app_name.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('-');
        }
        out.extend(c.to_lowercase());
    }
    if out.is_empty() {
        out.push_str("whisker-app");
    }
    format!("{out}-android")
}

/// Delete the previous gen tree but keep `app/build/`, `.gradle/`, and
/// `app/src/main/jniLibs/` — wiping those forces a cold gradle rebuild
/// and a dylib re-copy on every sync.
fn clean_managed_tree(out_dir: &Path) -> Result<()> {
    if !out_dir.exists() {
        return Ok(());
    }
    let keep = ["app/build", ".gradle", "app/src/main/jniLibs"];
    for entry in
        std::fs::read_dir(out_dir).with_context(|| format!("read_dir {}", out_dir.display()))?
    {
        let entry = entry?;
        let rel = entry
            .path()
            .strip_prefix(out_dir)
            .map(|p| p.to_path_buf())
            .ok();
        if let Some(rel) = rel
            && keep.iter().any(|k| rel == Path::new(k))
        {
            continue;
        }
        // Only the files we own under `app/`; recurse one level.
        if entry.file_name() == "app" && entry.path().is_dir() {
            clean_under_app(&entry.path())?;
            continue;
        }
        // `sync` overwrites the fingerprint itself.
        if entry.file_name() == ".whisker-fingerprint" {
            continue;
        }
        remove_path(&entry.path())?;
    }
    Ok(())
}

fn clean_under_app(app_dir: &Path) -> Result<()> {
    for entry in
        std::fs::read_dir(app_dir).with_context(|| format!("read_dir {}", app_dir.display()))?
    {
        let entry = entry?;
        // Keep gradle's `build/` output and the jniLibs subtree.
        if entry.file_name() == "build" {
            continue;
        }
        if entry.path().is_dir() && entry.file_name() == "src" {
            clean_under_src(&entry.path())?;
            continue;
        }
        remove_path(&entry.path())?;
    }
    Ok(())
}

fn clean_under_src(src_dir: &Path) -> Result<()> {
    for entry in
        std::fs::read_dir(src_dir).with_context(|| format!("read_dir {}", src_dir.display()))?
    {
        let entry = entry?;
        if entry.path().is_dir() && entry.file_name() == "main" {
            clean_under_main(&entry.path())?;
            continue;
        }
        remove_path(&entry.path())?;
    }
    Ok(())
}

fn clean_under_main(main_dir: &Path) -> Result<()> {
    for entry in
        std::fs::read_dir(main_dir).with_context(|| format!("read_dir {}", main_dir.display()))?
    {
        let entry = entry?;
        // Keep the jniLibs subtree — the dylib drops here.
        if entry.file_name() == "jniLibs" {
            continue;
        }
        remove_path(&entry.path())?;
    }
    Ok(())
}

fn remove_path(p: &Path) -> Result<()> {
    if p.is_dir() {
        std::fs::remove_dir_all(p).with_context(|| format!("rm -rf {}", p.display()))
    } else {
        std::fs::remove_file(p).with_context(|| format!("rm {}", p.display()))
    }
}

fn write_file(path: &Path, bytes: &[u8], executable: bool) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("mkdir -p {}", parent.display()))?;
    }
    std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()))?;
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    Ok(())
}

/// Pull the Android-relevant subset of `Config` into the renderer
/// input struct. Errors out on required-but-missing fields (an
/// applicationId is mandatory; everything else has a default).
pub fn inputs_from(
    app_config: &Config,
    rust_lib_name: String,
    whisker_workspace_path: PathBuf,
    whisker_user_package: String,
    whisker_sdk_version: String,
    whisker_gradle_plugin_version: String,
    whisker_maven_url: String,
) -> Result<AndroidInputs> {
    let crate::application::AndroidApplication {
        app_name,
        version,
        build_number,
        application_id,
        min_sdk,
        target_sdk,
    } = crate::application::android(app_config)?;
    let background = crate::background::AppBackground::resolve(app_config)?;

    Ok(AndroidInputs {
        app_name,
        background: background.hex().to_string(),
        version,
        build_number,
        application_id,
        min_sdk,
        target_sdk,
        rust_lib_name,
        whisker_workspace_path,
        whisker_host_sdk_path: None,
        whisker_user_package,
        whisker_sdk_version,
        whisker_gradle_plugin_version,
        whisker_maven_url,
        main_activity_url_schemes: app_config.url_schemes.clone(),
        main_activity_screen_orientation: whisker_config::Orientation::android_screen_orientation(
            &app_config.orientations,
        )
        .map(str::to_owned),
        template_version: 51,
        cargo_selection: crate::CargoSelection::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique_tempdir() -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let p = std::env::temp_dir().join(format!("whisker-cng-android-test-{pid}-{n}"));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn host_sdk_path_selects_local_android_sources() {
        let mut inputs = sample_inputs();
        assert_eq!(template_vars(&inputs)["whisker_host_sdk_path"], "../..");
        inputs.whisker_host_sdk_path = Some(PathBuf::from("/checkouts/whisker/4c4fdcf"));
        assert_eq!(
            template_vars(&inputs)["whisker_host_sdk_path"],
            "/checkouts/whisker/4c4fdcf"
        );
        let project = crate::android::application::declarations(&inputs).unwrap();
        let settings = format!("{:?}", project.settings);
        assert!(settings.contains("/checkouts/whisker/4c4fdcf/platforms/android/gradle-plugin"));
        assert!(settings.contains("file(\\\"/checkouts/whisker/4c4fdcf\\\")"));
    }

    fn sample_inputs() -> AndroidInputs {
        AndroidInputs {
            app_name: "HelloWorld".into(),
            background: "#FFFFFF".into(),
            version: "0.1.0".into(),
            build_number: 1,
            application_id: "rs.whisker.examples.helloworld".into(),
            min_sdk: 24,
            target_sdk: 34,
            rust_lib_name: "hello_world".into(),
            whisker_workspace_path: PathBuf::from("../.."),
            whisker_host_sdk_path: None,
            whisker_user_package: "hello-world".into(),
            whisker_sdk_version: "0.1.0".into(),
            whisker_gradle_plugin_version: "0.1.0".into(),
            whisker_maven_url: "https://whiskerrs.github.io/whisker/maven".into(),
            main_activity_url_schemes: Vec::new(),
            main_activity_screen_orientation: None,
            template_version: 50,
            cargo_selection: crate::CargoSelection::default(),
        }
    }

    #[test]
    fn generated_activity_only_composes_the_sdk_view() {
        assert!(MAIN_ACTIVITY_KT.contains("import androidx.activity.ComponentActivity"));
        assert!(MAIN_ACTIVITY_KT.contains("class MainActivity : ComponentActivity()"));
        assert!(MAIN_ACTIVITY_KT.contains("import rs.whisker.runtime.WhiskerView"));
        assert!(MAIN_ACTIVITY_KT.contains("WhiskerWindow.enableEdgeToEdge(this)"));
        assert!(
            MAIN_ACTIVITY_KT
                .contains("window.setBackgroundDrawableResource(R.color.whisker_background)")
        );
        assert!(MAIN_ACTIVITY_KT.contains("setContentView(WhiskerView(this))"));
        assert!(MAIN_ACTIVITY_KT.contains("override fun onNewIntent(intent: Intent)"));
        let project = application::declarations(&sample_inputs()).unwrap();
        assert!(project.app.dependencies.iter().any(|d| matches!(&d.source,
            whisker_plugin::project::GradleDependencySource::Maven(v) if v == "androidx.activity:activity:1.8.2")));
    }

    #[test]
    fn inputs_resolve_static_background_from_app_config() {
        let mut config = Config::default();
        config
            .name("Background")
            .bundle_id("rs.whisker.background")
            .background("#101018");

        let inputs = inputs_from(
            &config,
            "background".into(),
            PathBuf::from("../.."),
            "background".into(),
            "0.1.0".into(),
            "0.1.0".into(),
            "https://example.invalid/maven".into(),
        )
        .unwrap();

        assert_eq!(inputs.background, "#101018");
    }

    #[test]
    fn project_name_lowercases_and_appends_android_suffix() {
        assert_eq!(project_name("HelloWorld"), "hello-world-android");
    }

    #[test]
    fn cleartext_is_disabled_in_main_and_enabled_only_in_debug() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        sync(&out, &sample_inputs()).unwrap();
        let main = std::fs::read_to_string(out.join("app/src/main/AndroidManifest.xml")).unwrap();
        assert!(main.contains("android:usesCleartextTraffic=\"false\""));
        let debug = std::fs::read_to_string(out.join("app/src/debug/AndroidManifest.xml")).unwrap();
        assert!(debug.contains("android:usesCleartextTraffic=\"true\""));
        assert!(debug.contains("tools:replace=\"android:usesCleartextTraffic\""));
        assert!(!out.join("app/src/release/AndroidManifest.xml").exists());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn sync_writes_known_files_to_out_dir() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        let regenerated = sync(&out, &sample_inputs()).expect("sync");
        assert!(regenerated);

        for expected in [
            "app/build.gradle.kts",
            "app/src/main/AndroidManifest.xml",
            "app/src/main/res/values/colors.xml",
            "app/src/main/res/values/styles.xml",
            "app/src/main/res/values-v31/styles.xml",
            "app/src/main/kotlin/rs/whisker/examples/helloworld/MainActivity.kt",
            "build.gradle.kts",
            "settings.gradle.kts",
            "gradle.properties",
            "gradlew",
            "gradlew.bat",
            "gradle/wrapper/gradle-wrapper.properties",
            "gradle/wrapper/gradle-wrapper.jar",
            ".whisker-fingerprint",
        ] {
            assert!(out.join(expected).exists(), "missing: {expected}");
        }
        assert!(
            !out.join("app/src/main/kotlin/rs/whisker/runtime/WhiskerView.kt")
                .exists(),
            "the generated app must consume WhiskerView from the Android SDK"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sync_projects_static_background_into_android_startup_resources() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        let mut inputs = sample_inputs();
        inputs.background = "#101018".into();
        sync(&out, &inputs).unwrap();

        let colors =
            std::fs::read_to_string(out.join("app/src/main/res/values/colors.xml")).unwrap();
        let styles =
            std::fs::read_to_string(out.join("app/src/main/res/values/styles.xml")).unwrap();
        let styles_v31 =
            std::fs::read_to_string(out.join("app/src/main/res/values-v31/styles.xml")).unwrap();
        let manifest =
            std::fs::read_to_string(out.join("app/src/main/AndroidManifest.xml")).unwrap();

        assert!(colors.contains("<color name=\"whisker_background\">#101018</color>"));
        assert!(
            styles.contains(
                "<item name=\"android:windowBackground\">@color/whisker_background</item>"
            )
        );
        assert!(styles_v31.contains(
            "<item name=\"android:windowSplashScreenBackground\">@color/whisker_background</item>"
        ));
        assert!(manifest.contains("android:theme=\"@style/Theme.Whisker\""));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sync_substitutes_placeholders_in_generated_files() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        sync(&out, &sample_inputs()).unwrap();

        let manifest =
            std::fs::read_to_string(out.join("app/src/main/AndroidManifest.xml")).unwrap();
        assert!(!manifest.contains("android:name=\".HelloWorldApplication\""));
        assert!(manifest.contains("android:label=\"HelloWorld\""));
        assert!(!manifest.contains("{{"));
        // The activity opts out of system keyboard avoidance — the app
        // lays out around the IME inset itself.
        assert!(manifest.contains("android:windowSoftInputMode=\"adjustResize\""));

        let main_activity = std::fs::read_to_string(
            out.join("app/src/main/kotlin/rs/whisker/examples/helloworld/MainActivity.kt"),
        )
        .unwrap();
        assert!(main_activity.starts_with("package rs.whisker.examples.helloworld\n"));

        let settings = std::fs::read_to_string(out.join("settings.gradle.kts")).unwrap();
        assert!(!settings.contains("lynx"));
        assert_eq!(
            settings
                .matches(r#"maven { url = uri("https://whiskerrs.github.io/whisker/maven"); content { includeGroupByRegex("""rs\.whisker(\..+)?""") } }"#)
                .count(),
            2,
            "the published SDK repository must resolve plugins and AARs",
        );
        assert!(settings.contains("id(\"rs.whisker\") version \"0.1.0\""));
        assert!(settings.contains("includeBuild(localGradlePlugin.path)"));
        assert!(settings.contains("userPackage = \"hello-world\""));

        let app_gradle = std::fs::read_to_string(out.join("app/build.gradle.kts")).unwrap();
        assert!(app_gradle.contains("id(\"rs.whisker.gradle\")"));
        assert!(!app_gradle.contains("whisker_module_deps.gradle.kts"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sync_is_idempotent_when_fingerprint_matches() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        let first = sync(&out, &sample_inputs()).unwrap();
        assert!(first);
        let second = sync(&out, &sample_inputs()).unwrap();
        assert!(!second, "second sync should be a no-op");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sync_regenerates_when_inputs_change() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        sync(&out, &sample_inputs()).unwrap();
        let mut next = sample_inputs();
        next.target_sdk = 36;
        let regenerated = sync(&out, &next).unwrap();
        assert!(regenerated);
        let app_gradle = std::fs::read_to_string(out.join("app/build.gradle.kts")).unwrap();
        assert!(app_gradle.contains("compileSdk = 36"));
        assert!(app_gradle.contains("targetSdk = 36"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn app_packages_only_the_built_abi() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        sync(&out, &sample_inputs()).unwrap();
        let app_gradle = std::fs::read_to_string(out.join("app/build.gradle.kts")).unwrap();
        let default_config = &app_gradle[app_gradle.find("defaultConfig {").unwrap()..];
        assert!(default_config.contains("abiFilters += listOf(\"arm64-v8a\")"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sync_upgrades_cached_android_build_tools() {
        let mut config = Config::default();
        config.name("HelloWorld").bundle_id("rs.whisker.hello");
        let inputs = inputs_from(
            &config,
            "hello_world".into(),
            PathBuf::from("../.."),
            "hello-world".into(),
            "0.1.0".into(),
            "0.1.0".into(),
            "https://example.invalid/maven".into(),
        )
        .unwrap();
        let mut previous = inputs.clone();
        previous.template_version = 35;
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        sync(&out, &previous).unwrap();
        let build = out.join("build.gradle.kts");
        let wrapper = out.join("gradle/wrapper/gradle-wrapper.properties");
        std::fs::write(
            &build,
            std::fs::read_to_string(&build)
                .unwrap()
                .replace("8.10.1", "8.6.1"),
        )
        .unwrap();
        std::fs::write(
            &wrapper,
            std::fs::read_to_string(&wrapper)
                .unwrap()
                .replace("8.11.1", "8.10.2"),
        )
        .unwrap();

        assert!(sync(&out, &inputs).unwrap());
        let build = std::fs::read_to_string(build).unwrap();
        assert!(build.contains("id(\"com.android.application\") version \"8.10.1\""));
        assert!(build.contains("id(\"com.android.library\") version \"8.10.1\""));
        assert!(
            std::fs::read_to_string(wrapper)
                .unwrap()
                .contains("gradle-8.11.1-bin.zip")
        );
        assert!(!sync(&out, &inputs).unwrap());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sync_preserves_jnilibs_across_regeneration() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        sync(&out, &sample_inputs()).unwrap();
        let jni = out.join("app/src/main/jniLibs/arm64-v8a");
        std::fs::create_dir_all(&jni).unwrap();
        let dylib = jni.join("libhello_world.so");
        std::fs::write(&dylib, b"FAKE_DYLIB").unwrap();

        let mut next = sample_inputs();
        next.min_sdk = 25;
        sync(&out, &next).unwrap();
        assert!(dylib.exists(), "dylib was wiped by re-sync");
        assert_eq!(std::fs::read(&dylib).unwrap(), b"FAKE_DYLIB");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn inputs_from_errors_when_application_id_unset() {
        let cfg = Config {
            name: Some("X".into()),
            ..Config::default()
        };
        let err = inputs_from(
            &cfg,
            "x".into(),
            PathBuf::new(),
            "x".into(),
            "0.1.0".into(),
            "0.1.0".into(),
            "https://whiskerrs.github.io/whisker/maven".into(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("application_id"), "got: {err:#}");
    }
}
