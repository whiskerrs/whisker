//! Runtime support for Whisker's asset system.
//!
//! App authors place assets under their crate's `assets/` directory and
//! reference them with the [`asset!`], [`asset_str!`] and [`asset_bytes!`]
//! macros:
//!
//! ```ignore
//! use whisker_asset::asset;
//! let logo_url = asset!("images/logo.png"); // -> resolve("images/logo.png")
//! ```
//!
//! [`asset!`] lowers to a runtime call to [`resolve`], which puts the place the
//! [`WhiskerAsset`] plugin bundles files into in front of the path.

use std::sync::OnceLock;

pub use whisker_asset_macros::{asset, asset_bytes, asset_str};

/// Whisker build plugin — bundles the app's declared assets into the
/// generated projects (Android, iOS, macOS, Windows, Linux, and Web) so the
/// runtime resolver above finds them. Wired up by the consuming app via
/// `app.project_plugin::<WhiskerAsset>(|c| c.dir("assets"))` in `whisker.rs`.
/// See [`plugin`] for the full surface.
mod plugin;
pub use plugin::{WhiskerAsset, WhiskerAssetConfig};

/// Resolve a logical asset path (relative to the app's `assets/` dir) to a
/// platform-absolute path or URL.
///
/// | Platform | `resolve("images/logo.png")` |
/// |---|---|
/// | Android | `file:///android_asset/whisker/images/logo.png` |
/// | iOS | `file://<app>/whisker_assets/images/logo.png` |
/// | macOS | `<app>/Contents/Resources/whisker_assets/images/logo.png` |
/// | Windows | `<directory of the executable>/whisker_assets/images/logo.png` |
/// | Linux | `<prefix>/share/<executable>/whisker_assets/images/logo.png` |
/// | Web | `/images/logo.png` behind the deployment prefix, percent-encoded |
///
/// Outside a packaged app, such as in a unit test, it returns the relative path.
///
/// A leading `/` is stripped and `..` is resolved within the path, so the result
/// never leaves the bundled files.
pub fn resolve(rel: &str) -> String {
    static BASE: OnceLock<Option<String>> = OnceLock::new();
    join(
        BASE.get_or_init(platform_base).as_deref(),
        &normalize(rel),
        cfg!(target_arch = "wasm32"),
    )
}

fn join(base: Option<&str>, rel: &str, encode: bool) -> String {
    let Some(base) = base else {
        return rel.to_owned();
    };
    let mut joined = String::with_capacity(base.len() + 1 + rel.len());
    joined.push_str(base.trim_end_matches('/'));
    joined.push('/');
    if encode {
        percent_encode(rel, &mut joined);
    } else {
        joined.push_str(rel);
    }
    joined
}

fn percent_encode(rel: &str, url: &mut String) {
    use std::fmt::Write;
    for byte in rel.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            url.push(byte as char);
        } else {
            write!(url, "%{byte:02X}").unwrap();
        }
    }
}

#[cfg(target_os = "android")]
fn platform_base() -> Option<String> {
    Some("file:///android_asset/whisker".to_owned())
}

#[cfg(target_os = "ios")]
fn platform_base() -> Option<String> {
    ios_base(&std::env::current_exe().ok()?)
}

#[cfg(target_os = "macos")]
fn platform_base() -> Option<String> {
    let assets = macos_assets(&std::env::current_exe().ok()?)?;
    assets
        .is_dir()
        .then(|| assets.to_string_lossy().into_owned())
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn platform_base() -> Option<String> {
    let assets = desktop_assets(&std::env::current_exe().ok()?, cfg!(target_os = "linux"))?;
    assets
        .is_dir()
        .then(|| assets.to_string_lossy().replace('\\', "/"))
}

#[cfg(target_arch = "wasm32")]
fn platform_base() -> Option<String> {
    web_sys::window()?
        .document()?
        .query_selector(&format!("meta[name='{}']", plugin::WEB_BASE_META))
        .ok()??
        .get_attribute("content")
}

#[cfg(not(any(
    target_arch = "wasm32",
    target_os = "android",
    target_os = "ios",
    target_os = "macos",
    target_os = "windows",
    target_os = "linux"
)))]
fn platform_base() -> Option<String> {
    None
}

// The layouts are functions of the executable's path so that any build machine can test them.
#[cfg(any(target_os = "ios", test))]
fn ios_base(exe: &std::path::Path) -> Option<String> {
    Some(format!("file://{}/whisker_assets", exe.parent()?.display()))
}

#[cfg(any(target_os = "macos", test))]
fn macos_assets(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let directory = exe.parent()?;
    directory
        .ends_with("Contents/MacOS")
        .then(|| directory.with_file_name("Resources").join("whisker_assets"))
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn desktop_assets(exe: &std::path::Path, linux: bool) -> Option<std::path::PathBuf> {
    let directory = exe.parent()?;
    if linux {
        if directory.file_name()? != "bin" {
            return None;
        }
        Some(
            directory
                .parent()?
                .join("share")
                .join(exe.file_name()?)
                .join("whisker_assets"),
        )
    } else {
        Some(directory.join("whisker_assets"))
    }
}

/// Mirrors the compile-time validation in `whisker-asset-macros`.
fn normalize(rel: &str) -> String {
    // Windows treats both separators as traversal delimiters. Logical asset
    // declarations already reject backslashes; runtime callers need the same boundary.
    let portable = rel.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in portable.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn outside_a_packaged_app_the_path_stays_relative() {
        assert_eq!(resolve("images/logo.png"), "images/logo.png");
        assert_eq!(resolve("/a/./b/../c.png"), "a/c.png");
    }

    #[test]
    fn a_path_cannot_leave_the_bundled_files() {
        assert_eq!(normalize("/images/logo.png"), "images/logo.png");
        assert_eq!(normalize("images/../../../etc/passwd"), "etc/passwd");
        assert_eq!(normalize(r"photos\..\..\logo.png"), "logo.png");
    }

    #[test]
    fn a_native_base_keeps_the_path_as_written() {
        for base in ["C:/Program Files/Example", "C:/Program Files/Example/"] {
            assert_eq!(
                join(Some(base), "photos/日本 1.jpg", false),
                "C:/Program Files/Example/photos/日本 1.jpg"
            );
        }
    }

    #[test]
    fn a_web_base_keeps_its_prefix_and_encodes_the_path() {
        assert_eq!(
            join(Some("/app/"), "photos/日本 #1%.jpg", true),
            "/app/photos/%E6%97%A5%E6%9C%AC%20%231%25.jpg"
        );
        assert_eq!(join(Some("/"), "photos/a.jpg", true), "/photos/a.jpg");
    }

    #[test]
    fn ios_finds_the_assets_in_the_bundle() {
        assert_eq!(
            ios_base(Path::new("/private/var/My App.app/My App")).as_deref(),
            Some("file:///private/var/My App.app/whisker_assets")
        );
    }

    #[test]
    fn macos_finds_the_assets_only_in_a_bundle() {
        assert_eq!(
            macos_assets(Path::new("/Applications/A.app/Contents/MacOS/A")),
            Some(PathBuf::from(
                "/Applications/A.app/Contents/Resources/whisker_assets"
            ))
        );
        assert_eq!(macos_assets(Path::new("/tmp/target/debug/a")), None);
    }

    #[test]
    fn distribution_paths_are_independent_of_working_directory() {
        assert_eq!(
            desktop_assets(Path::new("/opt/example/bin/example"), true),
            Some(PathBuf::from("/opt/example/share/example/whisker_assets"))
        );
        assert_eq!(
            desktop_assets(Path::new("/portable/example.exe"), false),
            Some(PathBuf::from("/portable/whisker_assets"))
        );
        assert_eq!(
            desktop_assets(Path::new("/tmp/target/debug/example"), true),
            None
        );
    }
}
