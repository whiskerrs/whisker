//! Shared CNG plugin edits for service crates.
use anyhow::{Context, Result, ensure};
use std::path::Path;
use whisker_plugin::project::*;

/// Write a collection default read by the SDK at startup: an Info.plist key on iOS and
/// an `<application>` meta-data entry on Android.
pub fn set_collection_default(
    project: &mut Project,
    ios_key: &str,
    android_key: &str,
    enabled: bool,
) {
    match project {
        Project::Ios(ios) => {
            let info_plist = &mut ios.app.info_plist;
            info_plist.insert(ios_key.into(), PropertyListValue::Boolean(enabled));
        }
        Project::Android(android) => {
            let application = android.app.manifest.element("application", &[]);
            application
                .element("meta-data", &[("android:name", android_key)])
                .attributes
                .insert("android:value".into(), enabled.to_string());
        }
        _ => {}
    }
}

/// Where `whisker-firebase` places `GoogleService-Info.plist` in the iOS project. Service
/// plugins that run after it find the user's file through this entry.
pub const IOS_CONFIG: &str = "firebase/GoogleService-Info.plist";

/// Read an app-relative input file, rejecting a symlink at any path component.
pub fn read_app_file(app_dir: &Path, source: &ProjectPath) -> Result<Vec<u8>> {
    let mut path = app_dir.to_path_buf();
    for part in Path::new(source.as_str()).components() {
        path.push(part);
        ensure!(
            !std::fs::symlink_metadata(&path)
                .with_context(|| format!(
                    "Firebase configuration file unavailable: {}",
                    path.display()
                ))?
                .file_type()
                .is_symlink(),
            "Firebase configuration must not contain symlinks"
        );
    }
    std::fs::read(&path).with_context(|| format!("read Firebase configuration {}", path.display()))
}
