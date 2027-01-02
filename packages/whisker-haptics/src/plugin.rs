//! Whisker plugin for the haptics module.

use std::path::Path;
use whisker_plugin::{Plugin, project::Project};

/// Adds `android.permission.VIBRATE` to the app, which Android grants without asking.
///
/// It has no options, and runs in every app that depends on this crate.
pub struct WhiskerHaptics;

impl Plugin for WhiskerHaptics {
    const NAME: &'static str = "whisker-haptics";
    type Config = ();

    fn apply(&self, project: &mut Project, _app_dir: &Path, _: &()) -> anyhow::Result<()> {
        if let Project::Android(android) = project {
            android.app.manifest.element(
                "uses-permission",
                &[("android:name", "android.permission.VIBRATE")],
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declares_the_vibrate_permission_once() {
        let mut project = serde_json::from_str(include_str!(
            "../../../crates/whisker-plugin/src/project/fixtures/android.json"
        ))
        .unwrap();
        for _ in 0..2 {
            WhiskerHaptics
                .apply(&mut project, Path::new("."), &())
                .unwrap();
        }
        let Project::Android(android) = project else {
            unreachable!()
        };
        let manifest = format!("{:?}", android.app.manifest);
        assert_eq!(manifest.matches("permission.VIBRATE").count(), 1);
    }
}
