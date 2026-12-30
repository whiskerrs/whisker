//! Whisker plugin for the router.
//!
//! Android delivers `handleOnBackStarted` and `handleOnBackProgressed`, which drive the
//! predictive back gesture, only to apps whose manifest has
//! `android:enableOnBackInvokedCallback="true"`.

use std::path::Path;
use whisker_plugin::{Plugin, project::Project};

/// Lets Android deliver the progress of the back gesture to the router.
///
/// It has no options, and runs in every app that depends on this crate.
pub struct RouterPlugin;

impl Plugin for RouterPlugin {
    const NAME: &'static str = "whisker-router";
    type Config = ();

    fn apply(&self, project: &mut Project, _app_dir: &Path, _: &()) -> anyhow::Result<()> {
        if let Project::Android(android) = project {
            let application = android.app.manifest.element("application", &[]);
            application
                .attributes
                .insert("android:enableOnBackInvokedCallback".into(), "true".into());
        }
        Ok(())
    }
}
