//! Skips `xcodebuild` on iOS Simulator rebuilds whose native inputs are
//! unchanged.
//!
//! With the Rust framework already built by the dev server, the rest of an
//! `xcodebuild` run is package resolution and build planning that costs tens
//! of seconds while only re-embedding and re-signing one framework. The
//! fingerprint covers every input Xcode reads besides that framework: the
//! generated project, the local Swift packages it references (their Rust
//! sources excluded), the Xcode selection, the Whisker CLI and the build
//! options. Any change falls back to a full `xcodebuild`.

use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

/// Set to `1` to always run `xcodebuild`.
pub const NO_NATIVE_CACHE_ENV: &str = "WHISKER_NO_NATIVE_CACHE";

const STAMP_FILE: &str = "whisker-native-inputs.fingerprint";

/// Directory names never read by Xcode as package inputs.
const SKIPPED_DIRS: &[&str] = &[
    "target",
    ".git",
    ".build",
    ".swiftpm",
    "build",
    "node_modules",
    "xcuserdata",
];

pub struct NativeInputs<'a> {
    pub project_dir: &'a Path,
    pub derived: &'a Path,
    pub scheme: &'a str,
    pub features: &'a [String],
    pub hot_reload: bool,
}

pub fn disabled() -> bool {
    std::env::var(NO_NATIVE_CACHE_ENV).is_ok_and(|v| !v.is_empty() && v != "0")
}

pub fn products_dir(derived: &Path) -> PathBuf {
    derived.join("Build/Products/Debug-iphonesimulator")
}

pub fn app_path(derived: &Path, scheme: &str) -> PathBuf {
    products_dir(derived).join(format!("{scheme}.app"))
}

fn stamp_path(derived: &Path) -> PathBuf {
    derived.join(STAMP_FILE)
}

/// Fingerprint of everything besides the Rust framework that the last
/// `xcodebuild` consumed.
pub fn fingerprint(inputs: &NativeInputs<'_>) -> Result<String> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    inputs.scheme.hash(&mut hasher);
    inputs.features.hash(&mut hasher);
    inputs.hot_reload.hash(&mut hasher);
    let exe = std::env::current_exe().context("resolve current Whisker CLI executable")?;
    hash_file_meta(&exe, &mut hasher);
    hash_xcode(&mut hasher);
    hash_tree(inputs.project_dir, &mut hasher)?;
    for dir in local_packages(inputs.derived, inputs.project_dir) {
        hash_tree(&dir, &mut hasher)?;
    }
    Ok(format!("{:016x}", hasher.finish()))
}

/// Whether the last successful `xcodebuild` saw the same native inputs
/// and its app bundle is still in place.
pub fn is_fresh(inputs: &NativeInputs<'_>, fingerprint: &str) -> bool {
    app_path(inputs.derived, inputs.scheme).is_dir()
        && std::fs::read_to_string(stamp_path(inputs.derived))
            .is_ok_and(|stored| stored.trim() == fingerprint)
}

pub fn record(derived: &Path, fingerprint: &str) {
    if let Err(e) = std::fs::write(stamp_path(derived), fingerprint) {
        whisker_build::ui::debug(format!("native input stamp not written: {e}"));
    }
}

pub fn forget(derived: &Path) {
    let _ = std::fs::remove_file(stamp_path(derived));
}

/// Put the freshly staged framework into the existing app bundle and
/// re-sign both the way Xcode's Simulator build does.
pub fn embed_framework(derived: &Path, scheme: &str) -> Result<()> {
    let name = whisker_build::ios::FRAMEWORK_NAME;
    let staged = products_dir(derived)
        .join("Frameworks")
        .join(format!("{name}.framework"));
    if !staged.join(name).is_file() {
        bail!("staged framework missing at {}", staged.display());
    }
    let app = app_path(derived, scheme);
    let embedded = app.join("Frameworks").join(format!("{name}.framework"));
    if embedded.exists() {
        std::fs::remove_dir_all(&embedded)
            .with_context(|| format!("remove {}", embedded.display()))?;
    }
    run(Command::new("/usr/bin/ditto").arg(&staged).arg(&embedded))?;
    run(Command::new("/usr/bin/codesign")
        .args([
            "--force",
            "--sign",
            "-",
            "--timestamp=none",
            "--preserve-metadata=identifier,entitlements,flags",
            "--generate-entitlement-der",
        ])
        .arg(&embedded))?;
    // Ad-hoc Simulator signing reads the app's entitlements from its
    // `__ENTITLEMENTS` section, so re-sealing needs no entitlements file.
    run(Command::new("/usr/bin/codesign")
        .args([
            "--force",
            "--sign",
            "-",
            "--timestamp=none",
            "--preserve-metadata=identifier,entitlements,flags",
            "--generate-entitlement-der",
        ])
        .arg(&app))?;
    Ok(())
}

fn run(cmd: &mut Command) -> Result<()> {
    let out = cmd
        .output()
        .with_context(|| format!("spawn {:?}", cmd.get_program()))?;
    if !out.status.success() {
        bail!(
            "{:?} failed ({}): {}",
            cmd.get_program(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn hash_xcode(hasher: &mut impl Hasher) {
    let developer_dir = std::env::var_os("DEVELOPER_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            Command::new("xcode-select")
                .arg("-p")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        });
    if let Some(dir) = developer_dir {
        dir.hash(hasher);
        hash_file_meta(&dir.join("../Info.plist"), hasher);
    }
}

/// Local (`fileSystem`) packages SwiftPM resolved for the last build.
/// Remote ones are pinned by `Package.resolved` inside the project.
fn local_packages(derived: &Path, project_dir: &Path) -> BTreeSet<PathBuf> {
    let state = derived.join("SourcePackages/workspace-state.json");
    let Ok(text) = std::fs::read_to_string(&state) else {
        return BTreeSet::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return BTreeSet::new();
    };
    json.pointer("/object/dependencies")
        .and_then(|d| d.as_array())
        .into_iter()
        .flatten()
        .filter(|dep| {
            dep.pointer("/packageRef/kind").and_then(|k| k.as_str()) == Some("fileSystem")
        })
        .filter_map(|dep| dep.pointer("/packageRef/location")?.as_str())
        .map(PathBuf::from)
        .filter(|dir| !dir.starts_with(project_dir))
        .collect()
}

fn hash_tree(root: &Path, hasher: &mut impl Hasher) -> Result<()> {
    let mut stack = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if dir == root && e.kind() == std::io::ErrorKind::NotFound => {
                root.hash(hasher);
                return Ok(());
            }
            Err(e) => return Err(e).with_context(|| format!("read {}", dir.display())),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !SKIPPED_DIRS.contains(&name.as_ref()) {
                    stack.push(path);
                }
            } else if !is_rust_only(&name) {
                files.push(path);
            }
        }
    }
    files.sort();
    for file in files {
        file.hash(hasher);
        hash_file(&file, hasher);
    }
    Ok(())
}

/// Files only cargo reads; edits to them reach the app through the
/// framework, which is re-embedded on every build.
fn is_rust_only(name: &str) -> bool {
    name.ends_with(".rs") || name == "Cargo.toml" || name == "Cargo.lock" || name == ".DS_Store"
}

/// Files up to this size are hashed by content: the CLI rewrites some
/// generated files with identical bytes on every run.
const CONTENT_HASH_LIMIT: u64 = 256 * 1024;

fn hash_file(path: &Path, hasher: &mut impl Hasher) {
    let small = std::fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.len() <= CONTENT_HASH_LIMIT);
    match small.then(|| std::fs::read(path)).and_then(Result::ok) {
        Some(bytes) => bytes.hash(hasher),
        None => hash_file_meta(path, hasher),
    }
}

fn hash_file_meta(path: &Path, hasher: &mut impl Hasher) {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            meta.len().hash(hasher);
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .hash(hasher);
        }
        Err(_) => 0u8.hash(hasher),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "whisker-native-cache-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tree_hash(root: &Path) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        hash_tree(root, &mut h).unwrap();
        h.finish()
    }

    #[test]
    fn rust_sources_and_build_dirs_do_not_change_the_hash() {
        let root = scratch("rust");
        std::fs::write(root.join("Package.swift"), "// swift").unwrap();
        let before = tree_hash(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "fn main() {}").unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]").unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::write(root.join("target/debug/x.swift"), "x").unwrap();
        assert_eq!(before, tree_hash(&root));
    }

    #[test]
    fn native_sources_change_the_hash() {
        let root = scratch("swift");
        std::fs::create_dir_all(root.join("ios/Sources")).unwrap();
        std::fs::write(root.join("ios/Sources/A.swift"), "a").unwrap();
        let before = tree_hash(&root);
        std::fs::write(root.join("ios/Sources/A.swift"), "a").unwrap();
        assert_eq!(before, tree_hash(&root), "rewriting identical bytes");
        std::fs::write(root.join("ios/Sources/A.swift"), "ab").unwrap();
        assert_ne!(before, tree_hash(&root));
        let edited = tree_hash(&root);
        std::fs::write(root.join("ios/Sources/B.m"), "b").unwrap();
        assert_ne!(edited, tree_hash(&root));
    }

    #[test]
    fn local_packages_come_from_the_swiftpm_state() {
        let derived = scratch("state");
        std::fs::create_dir_all(derived.join("SourcePackages")).unwrap();
        std::fs::write(
            derived.join("SourcePackages/workspace-state.json"),
            r#"{"object":{"dependencies":[
                {"packageRef":{"kind":"fileSystem","location":"/pkgs/a"}},
                {"packageRef":{"kind":"remoteSourceControl","location":"https://x/y.git"}},
                {"packageRef":{"kind":"fileSystem","location":"/proj/gen/ios/whisker_modules"}}
            ]}}"#,
        )
        .unwrap();
        let found = local_packages(&derived, Path::new("/proj/gen/ios"));
        assert_eq!(found, BTreeSet::from([PathBuf::from("/pkgs/a")]));
    }

    #[test]
    fn stamp_requires_matching_fingerprint_and_app_bundle() {
        let derived = scratch("stamp");
        let inputs = NativeInputs {
            project_dir: Path::new("/nonexistent"),
            derived: &derived,
            scheme: "App",
            features: &[],
            hot_reload: true,
        };
        record(&derived, "abc");
        assert!(!is_fresh(&inputs, "abc"), "no app bundle yet");
        std::fs::create_dir_all(app_path(&derived, "App")).unwrap();
        assert!(is_fresh(&inputs, "abc"));
        assert!(!is_fresh(&inputs, "abd"));
        forget(&derived);
        assert!(!is_fresh(&inputs, "abc"));
    }
}
