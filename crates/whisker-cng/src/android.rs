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
use whisker_plugin::{ApplicationAttribute, FileEntry, MetaDataEntry};

use crate::compose::{EnabledTargets, Engine};
use crate::fingerprint;
use crate::render::{escape_xml, render};

pub mod application;
pub(crate) mod builtins;
mod project_render;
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
    /// `<uses-permission android:name="…"/>` rows from the engine's
    /// post-pipeline IR, emitted after the template's hardcoded
    /// `INTERNET` permission and dedup'd across plugins.
    #[serde(default)]
    pub extra_permissions: Vec<String>,
    /// `<meta-data android:name="…" android:value="…"/>` rows from the
    /// engine's post-pipeline IR, emitted inside `<application>` in
    /// insertion order.
    #[serde(default)]
    pub extra_meta_data: Vec<MetaDataEntry>,
    /// Attributes on the `<application>` tag itself (e.g.
    /// `android:enableOnBackInvokedCallback="true"`) from the engine's
    /// post-pipeline IR. Dedup'd by attribute name (last writer wins).
    #[serde(default)]
    pub extra_application_attributes: Vec<ApplicationAttribute>,
    /// `MainActivity` deep-link schemes. See `AndroidManifest::main_activity_url_schemes`.
    #[serde(default)]
    pub main_activity_url_schemes: Vec<String>,
    /// `MainActivity`'s `android:screenOrientation`. See
    /// `AndroidManifest::main_activity_screen_orientation`.
    #[serde(default)]
    pub main_activity_screen_orientation: Option<String>,
    /// Overrides `<application android:theme>`. `None` → the template
    /// default. See `AndroidManifest::application_theme`.
    #[serde(default)]
    pub android_theme: Option<String>,
    /// Extra `MainActivity.kt` imports. See
    /// `AndroidManifest::main_activity_imports`.
    #[serde(default)]
    pub main_activity_imports: Vec<String>,
    /// `MainActivity.onCreate` statements before `super.onCreate`. See
    /// `AndroidManifest::main_activity_pre_super`.
    #[serde(default)]
    pub main_activity_pre_super: Vec<String>,
    /// `MainActivity.onCreate` statements after `super.onCreate`. See
    /// `AndroidManifest::main_activity_post_super`.
    #[serde(default)]
    pub main_activity_post_super: Vec<String>,
    /// Extra entries the renderer drops into the app module's
    /// `plugins { … }` block, just after the baseline Whisker /
    /// AGP / Kotlin plugin ids. Bare ids (e.g.
    /// `"com.google.gms.google-services"`) get wrapped in
    /// `id("…")`; raw `id(...)` lines pass through verbatim so
    /// users can attach `version "…"` / `apply false` qualifiers.
    #[serde(default)]
    pub extra_gradle_plugins: Vec<String>,
    /// Extra raw lines the renderer drops into the app module's
    /// `dependencies { … }` block. Each entry is emitted verbatim
    /// (e.g.
    /// `"implementation(\"com.google.firebase:firebase-analytics:21.5.0\")"`).
    #[serde(default)]
    pub extra_gradle_dependencies: Vec<String>,
    /// Plugin-supplied additional files dropped into `gen/android/`.
    /// Keys are relative paths (validated at write time); values are
    /// [`FileEntry`]s — UTF-8 contents + optional POSIX mode.
    ///
    /// Mode is coarser here than in the iOS renderer: `write_file`
    /// takes a `bool` executable flag, so any mode with the
    /// user-execute bit set becomes 0o755 and everything else 0o644.
    #[serde(default)]
    pub extra_files: BTreeMap<PathBuf, FileEntry>,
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
            project: {
                let result = crate::ProjectEngine::with_initializer(
                    application::ApplicationPlugin::new(inputs.clone()),
                )
                .compose(
                    &Config::default(),
                    &whisker_plugin::project::ProjectIr::Android(Box::default()),
                )?;
                let whisker_plugin::project::ProjectIr::Android(project) = result.project else {
                    unreachable!("project engine preserves platform")
                };
                *project
            },
            app_crate_dir: None,
            cargo_selection: inputs.cargo_selection.clone(),
            template_version: inputs.template_version,
        },
    )
}

/// Build the `{{var}}` table from `inputs`.
pub(crate) fn template_vars(inputs: &AndroidInputs) -> HashMap<&'static str, String> {
    let mut v = HashMap::new();
    v.insert("app_name", inputs.app_name.clone());
    v.insert("background", inputs.background.clone());
    v.insert("version", inputs.version.clone());
    v.insert("build_number", inputs.build_number.to_string());
    v.insert("android_application_id", inputs.application_id.clone());
    v.insert(
        "deep_link_schemes",
        inputs
            .main_activity_url_schemes
            .iter()
            .map(|scheme| project_render::quote(&scheme.to_ascii_lowercase()))
            .collect::<Vec<_>>()
            .join(", "),
    );

    v.insert(
        "android_application_class",
        application_class_name(&inputs.app_name),
    );
    v.insert("android_min_sdk", inputs.min_sdk.to_string());
    v.insert("android_target_sdk", inputs.target_sdk.to_string());
    v.insert("android_project_name", project_name(&inputs.app_name));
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
    v.insert("whisker_maven_url", inputs.whisker_maven_url.clone());
    v.insert(
        "extra_uses_permissions",
        render_extra_permissions(&inputs.extra_permissions),
    );
    v.insert(
        "extra_application_meta_data",
        render_extra_meta_data(&inputs.extra_meta_data),
    );
    v.insert(
        "extra_application_attributes",
        render_extra_application_attributes(&inputs.extra_application_attributes),
    );
    v.insert(
        "main_activity_launch_mode",
        if inputs.main_activity_url_schemes.is_empty() {
            String::new()
        } else {
            "\n            android:launchMode=\"singleTask\"".to_string()
        },
    );
    v.insert(
        "extra_main_activity_intent_filter",
        render_main_activity_intent_filter(&inputs.main_activity_url_schemes),
    );
    v.insert(
        "extra_gradle_plugins",
        render_extra_gradle_plugins(&inputs.extra_gradle_plugins),
    );
    v.insert(
        "extra_gradle_dependencies",
        render_extra_gradle_dependencies(&inputs.extra_gradle_dependencies),
    );
    v.insert(
        "android_theme",
        inputs
            .android_theme
            .clone()
            .unwrap_or_else(|| "@style/Theme.Whisker".to_string()),
    );
    let (main_activity_imports, main_activity_pre_super, main_activity_post_super) =
        render_main_activity(
            &inputs.main_activity_imports,
            &inputs.main_activity_pre_super,
            &inputs.main_activity_post_super,
        );
    v.insert("main_activity_imports", main_activity_imports);
    v.insert("main_activity_pre_super", main_activity_pre_super);
    v.insert("main_activity_post_super", main_activity_post_super);
    v
}

/// Render `MainActivity.kt`'s extra imports + `onCreate` override body.
///
/// Returns `(imports, pre_super, post_super)`:
/// - `imports` — extra `import` lines to append after the baseline
///   Android imports (each prefixed with a leading `\n`), or
///   empty. `android.os.Bundle` is already part of the shell template.
/// - `pre_super` / `post_super` — statements indented for the generated
///   `onCreate`. The native shell always owns the method body.
fn render_main_activity(
    imports: &[String],
    pre_super: &[String],
    post_super: &[String],
) -> (String, String, String) {
    let mut import_lines: Vec<String> = Vec::new();
    for i in imports {
        if i != "android.os.Bundle" && !import_lines.contains(i) {
            import_lines.push(i.clone());
        }
    }
    let imports_str = import_lines
        .iter()
        .map(|i| format!("\nimport {i}"))
        .collect::<String>();

    let indent = |lines: &[String]| {
        lines
            .iter()
            .map(|l| format!("        {l}\n"))
            .collect::<String>()
    };
    (imports_str, indent(pre_super), indent(post_super))
}

/// Render `apply_plugins` entries as Kotlin DSL lines inside the
/// `plugins { … }` block. Two shapes:
///
///   - Bare gradle plugin id (e.g. `"com.google.gms.google-services"`)
///     → wrapped in `id("…")`.
///   - Anything containing a `(` character (e.g. `id("…") version "X"`,
///     `alias(libs.plugins.foo)`, `kotlin("jvm")`) → emitted
///     verbatim. Bare gradle plugin ids never contain `(`, which is
///     what makes the character a safe discriminator.
fn render_extra_gradle_plugins(entries: &[String]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for entry in entries {
        if entry.contains('(') {
            out.push_str(&format!("    {entry}\n"));
        } else {
            out.push_str(&format!("    id(\"{entry}\")\n"));
        }
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

fn render_extra_gradle_dependencies(entries: &[String]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for entry in entries {
        out.push_str(&format!("    {entry}\n"));
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

/// Render the engine-supplied permissions as `<uses-permission>`
/// rows, dedup'd. Empty input → empty string so the template still
/// parses when no plugin contributed.
fn render_extra_permissions(perms: &[String]) -> String {
    if perms.is_empty() {
        return String::new();
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = String::new();
    for p in perms {
        if seen.insert(p.as_str()) {
            out.push_str(&format!(
                "    <uses-permission android:name=\"{}\" />\n",
                escape_xml(p),
            ));
        }
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

fn render_extra_meta_data(entries: &[MetaDataEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for e in entries {
        out.push_str(&format!(
            "        <meta-data android:name=\"{}\" android:value=\"{}\" />\n",
            escape_xml(&e.name),
            escape_xml(&e.value),
        ));
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

/// Render `<application>`-tag attributes as `android:name="value"`
/// lines, one per attribute, indented to sit under the template's
/// `<application` open tag. Dedup'd by attribute name (LAST writer
/// wins — a later plugin overriding `enableOnBackInvokedCallback`
/// replaces an earlier one). Empty input → empty string.
fn render_extra_application_attributes(attrs: &[ApplicationAttribute]) -> String {
    if attrs.is_empty() {
        return String::new();
    }
    // Keep last-writer-wins while preserving first-seen order for a
    // deterministic, readable manifest.
    let mut order: Vec<&str> = Vec::new();
    let mut by_name: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for a in attrs {
        if by_name.insert(a.name.as_str(), a.value.as_str()).is_none() {
            order.push(a.name.as_str());
        }
    }
    let mut out = String::new();
    for name in order {
        let value = by_name[name];
        out.push_str(&format!(
            "        {}=\"{}\"\n",
            escape_xml(name),
            escape_xml(value),
        ));
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

/// A second `<intent-filter>` for `MainActivity` catching each
/// scheme's `VIEW` deep links. Empty input → empty string.
fn render_main_activity_intent_filter(schemes: &[String]) -> String {
    if schemes.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\n            <intent-filter>\n                <action android:name=\"android.intent.action.VIEW\" />\n                <category android:name=\"android.intent.category.DEFAULT\" />\n                <category android:name=\"android.intent.category.BROWSABLE\" />\n",
    );
    for scheme in schemes {
        out.push_str(&format!(
            "                <data android:scheme=\"{}\" />\n",
            escape_xml(scheme),
        ));
    }
    out.push_str("            </intent-filter>");
    out
}

/// Application class. `HelloWorld` → `HelloWorldApplication`. Strips
/// non-identifier characters and ensures the leading char is alpha.
fn application_class_name(app_name: &str) -> String {
    let cleaned: String = app_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if cleaned.is_empty() {
        return "WhiskerApp_Application".into();
    }
    format!("{cleaned}Application")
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

/// Convert `rs.whisker.examples.helloworld` → `rs/whisker/examples/helloworld`.
/// Used to build the on-disk path under `app/src/main/kotlin/`.
#[cfg(test)]
fn application_id_to_path(application_id: &str) -> PathBuf {
    application_id
        .split('.')
        .filter(|s| !s.is_empty())
        .fold(PathBuf::new(), |acc, seg| acc.join(seg))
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
///
/// Thin wrapper over [`inputs_from_with_engine`] using
/// [`Engine::with_builtins`] — call that form directly to register
/// additional plugins.
// Eight arguments — over clippy's seven-arg default. Bundling them
// behind a builder or a config struct would just push the same value
// list one level deeper without changing the call site, so allow.
#[allow(clippy::too_many_arguments)]
pub fn inputs_from(
    app_config: &Config,
    rust_lib_name: String,
    whisker_workspace_path: PathBuf,
    whisker_user_package: String,
    whisker_sdk_version: String,
    whisker_gradle_plugin_version: String,
    whisker_maven_url: String,
) -> Result<AndroidInputs> {
    inputs_from_with_engine(
        &Engine::with_builtins(),
        app_config,
        rust_lib_name,
        whisker_workspace_path,
        whisker_user_package,
        whisker_sdk_version,
        whisker_gradle_plugin_version,
        whisker_maven_url,
    )
}

/// Like [`inputs_from`] but takes a pre-built [`Engine`] so the
/// caller can register additional plugins (e.g. subprocess plugins
/// discovered from `[package.metadata.whisker.plugins]`).
#[allow(clippy::too_many_arguments)]
pub fn inputs_from_with_engine(
    engine: &Engine,
    app_config: &Config,
    rust_lib_name: String,
    whisker_workspace_path: PathBuf,
    whisker_user_package: String,
    whisker_sdk_version: String,
    whisker_gradle_plugin_version: String,
    whisker_maven_url: String,
) -> Result<AndroidInputs> {
    // The engine seeds the IR from `Config` and plugins may override
    // any of it, so everything below reads the post-pipeline IR.
    let ctx = engine
        .compose(app_config, EnabledTargets::android_only())
        .context("compose Whisker CNG plugin pipeline for Android")?;
    let android_ir = ctx
        .android
        .as_ref()
        .expect("EnabledTargets::android_only guarantees Some");

    let crate::plugins::application::AndroidApplication {
        app_name,
        version,
        build_number,
        application_id,
        min_sdk,
        target_sdk,
    } = crate::plugins::application::android(android_ir)?;
    let background = crate::background::AppBackground::resolve(app_config)?;

    let extra_permissions = android_ir.manifest.permissions.clone();
    let extra_meta_data = android_ir.manifest.application_meta_data.clone();
    let extra_application_attributes = android_ir.manifest.application_attributes.clone();
    let main_activity_url_schemes = android_ir.manifest.main_activity_url_schemes.clone();
    let main_activity_screen_orientation =
        android_ir.manifest.main_activity_screen_orientation.clone();
    let android_theme = android_ir.manifest.application_theme.clone();
    let main_activity_imports = android_ir.manifest.main_activity_imports.clone();
    let main_activity_pre_super = android_ir.manifest.main_activity_pre_super.clone();
    let main_activity_post_super = android_ir.manifest.main_activity_post_super.clone();
    let extra_gradle_plugins = android_ir.gradle.apply_plugins.clone();
    let extra_gradle_dependencies = android_ir.gradle.dependencies.clone();
    let extra_files = android_ir.extra_files.clone();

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
        extra_permissions,
        extra_meta_data,
        extra_application_attributes,
        main_activity_url_schemes,
        main_activity_screen_orientation,
        android_theme,
        main_activity_imports,
        main_activity_pre_super,
        main_activity_post_super,
        extra_gradle_plugins,
        extra_gradle_dependencies,
        extra_files,
        template_version: 48,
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
            extra_permissions: Vec::new(),
            extra_meta_data: Vec::new(),
            extra_application_attributes: Vec::new(),
            main_activity_url_schemes: Vec::new(),
            main_activity_screen_orientation: None,
            android_theme: None,
            main_activity_imports: Vec::new(),
            main_activity_pre_super: Vec::new(),
            main_activity_post_super: Vec::new(),
            extra_gradle_plugins: Vec::new(),
            extra_gradle_dependencies: Vec::new(),
            extra_files: BTreeMap::new(),
            template_version: 48,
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
        assert!(
            MAIN_ACTIVITY_KT.contains(
                "WhiskerAppContext.dispatchDeepLink(intent, setOf({{deep_link_schemes}}))"
            )
        );
        assert!(
            !MAIN_ACTIVITY_KT
                .contains("intent.dataString?.let(WhiskerAppContext::dispatchDeepLink)")
        );
        let project = application::declarations(&sample_inputs()).unwrap();
        assert!(project.modules[":app"].dependencies.iter().any(|d| matches!(&d.source,
            whisker_plugin::project::GradleDependencySource::Maven(v) if v == "androidx.activity:activity:1.8.2")));
    }

    #[test]
    fn generated_activity_passes_only_registered_schemes_to_the_sdk_gate() {
        let mut inputs = sample_inputs();
        inputs.main_activity_url_schemes = vec!["EXAMPLE".into()];
        let root = unique_tempdir();
        let output = root.join("gen/android");
        sync(&output, &inputs).unwrap();
        let path =
            output.join("app/src/main/kotlin/rs/whisker/examples/helloworld/MainActivity.kt");
        let activity = std::fs::read_to_string(&path).unwrap();
        assert!(
            activity.contains("WhiskerAppContext.dispatchDeepLink(intent, setOf(\"example\"))")
        );
        assert!(!activity.contains("intent.dataString"));
        inputs.main_activity_url_schemes.clear();
        sync(&output, &inputs).unwrap();
        let activity = std::fs::read_to_string(path).unwrap();
        assert!(activity.contains("WhiskerAppContext.dispatchDeepLink(intent, setOf())"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn extra_files_writes_binary_contents_via_base64() {
        let mut inputs = sample_inputs();
        let raw = vec![0x00u8, 0x01, 0xfe, 0xff];
        inputs.extra_files.insert(
            PathBuf::from("app/src/main/assets/whisker/images/logo.png"),
            FileEntry::binary(&raw),
        );
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        sync(&out, &inputs).unwrap();
        let written =
            std::fs::read(out.join("app/src/main/assets/whisker/images/logo.png")).unwrap();
        assert_eq!(written, raw);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn template_vars_carry_required_keys() {
        let inputs = sample_inputs();
        let vars = template_vars(&inputs);
        assert_eq!(
            vars["android_application_id"],
            "rs.whisker.examples.helloworld"
        );
        assert_eq!(vars["android_application_class"], "HelloWorldApplication");
        assert_eq!(vars["android_min_sdk"], "24");
        assert_eq!(vars["android_target_sdk"], "34");
        assert_eq!(vars["rust_lib_name"], "hello_world");
        assert_eq!(vars["build_number"], "1");
        assert_eq!(vars["version"], "0.1.0");
    }

    #[test]
    fn android_theme_defaults_and_overrides() {
        let mut inputs = sample_inputs();
        assert_eq!(
            template_vars(&inputs)["android_theme"],
            "@style/Theme.Whisker"
        );
        inputs.android_theme = Some("@style/Theme.App.Splash".into());
        assert_eq!(
            template_vars(&inputs)["android_theme"],
            "@style/Theme.App.Splash"
        );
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
    fn main_activity_has_no_injections_by_default() {
        let (imports, pre, post) = render_main_activity(&[], &[], &[]);
        assert_eq!(imports, "");
        assert_eq!(pre, "");
        assert_eq!(post, "");
    }

    #[test]
    fn main_activity_injects_oncreate_with_pre_super() {
        let (imports, pre, post) = render_main_activity(
            &["androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen".into()],
            &["installSplashScreen()".into()],
            &[],
        );
        assert!(imports.contains(
            "\nimport androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen"
        ));
        assert_eq!(pre, "        installSplashScreen()\n");
        assert_eq!(post, "");
    }

    #[test]
    fn application_class_strips_punctuation() {
        assert_eq!(
            application_class_name("Hello World"),
            "HelloWorldApplication"
        );
        assert_eq!(application_class_name("My-App"), "MyAppApplication");
    }

    #[test]
    fn project_name_lowercases_and_appends_android_suffix() {
        assert_eq!(project_name("HelloWorld"), "hello-world-android");
    }

    #[test]
    fn application_id_to_path_splits_on_dots() {
        assert_eq!(
            application_id_to_path("rs.whisker.examples.helloworld"),
            PathBuf::from("rs/whisker/examples/helloworld"),
        );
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
        assert!(settings.contains("rs.whisker:ksp"));
        assert!(settings.contains("id(\"rs.whisker\") version \"0.1.0\""));
        assert!(settings.contains("includeBuild(localGradlePlugin.path)"));
        assert!(settings.contains("userPackage = \"hello-world\""));

        let app_gradle = std::fs::read_to_string(out.join("app/build.gradle.kts")).unwrap();
        assert!(app_gradle.contains("id(\"rs.whisker.gradle\")"));
        assert!(!app_gradle.contains("whisker_module_deps.gradle.kts"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn application_attributes_render_on_the_application_tag() {
        let tmp = unique_tempdir();
        let out = tmp.join("gen/android");
        let mut inputs = sample_inputs();
        inputs.extra_application_attributes = vec![
            ApplicationAttribute {
                name: "android:enableOnBackInvokedCallback".into(),
                value: "true".into(),
            },
            // Duplicate name → last-writer-wins, rendered once.
            ApplicationAttribute {
                name: "android:enableOnBackInvokedCallback".into(),
                value: "true".into(),
            },
        ];
        sync(&out, &inputs).unwrap();

        let manifest =
            std::fs::read_to_string(out.join("app/src/main/AndroidManifest.xml")).unwrap();
        assert!(
            manifest.contains("android:enableOnBackInvokedCallback=\"true\""),
            "attribute should appear in the manifest:\n{manifest}"
        );
        assert_eq!(
            manifest
                .matches("android:enableOnBackInvokedCallback")
                .count(),
            1,
            "deduped to a single occurrence"
        );
        let app_open = manifest.find("<application").unwrap();
        let app_close = app_open + manifest[app_open..].find('>').unwrap();
        let attr_pos = manifest.find("enableOnBackInvokedCallback").unwrap();
        assert!(
            attr_pos > app_open && attr_pos < app_close,
            "attribute must sit inside the <application …> open tag"
        );
        assert!(!manifest.contains("{{"));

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
    fn render_main_activity_intent_filter_empty_is_empty() {
        assert_eq!(render_main_activity_intent_filter(&[]), "");
    }

    #[test]
    fn render_main_activity_intent_filter_includes_scheme() {
        let out = render_main_activity_intent_filter(&["giga".to_string()]);
        assert!(out.contains("android:scheme=\"giga\""));
        assert!(out.contains("android.intent.action.VIEW"));
    }

    #[test]
    fn template_vars_set_launch_mode_only_when_scheme_present() {
        let mut inputs = sample_inputs();
        assert_eq!(template_vars(&inputs)["main_activity_launch_mode"], "");
        inputs.main_activity_url_schemes = vec!["giga".to_string()];
        assert!(template_vars(&inputs)["main_activity_launch_mode"].contains("singleTask"));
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
