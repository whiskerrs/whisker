use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;
use whisker_firebase_core::__private::set_collection_default;
use whisker_plugin::{Plugin, project::*};

/// Analytics project settings. Adding the crate enables it with the defaults.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhiskerFirebaseAnalyticsConfig {
    /// Collection at first launch, before any `set_collection_enabled` call.
    /// `Some(false)` collects nothing until the app enables it (e.g. after consent);
    /// `None` keeps the SDK default (enabled).
    pub collection_enabled: Option<bool>,
}

pub struct WhiskerFirebaseAnalytics;

impl Plugin for WhiskerFirebaseAnalytics {
    const NAME: &'static str = "whisker-firebase-analytics";
    type Config = WhiskerFirebaseAnalyticsConfig;

    fn apply(&self, project: &mut Project, _: &Path, config: &Self::Config) -> Result<()> {
        match project {
            Project::Ios(ios) => {
                // GoogleAppMeasurement is a static binary target whose Objective-C categories
                // are dropped without -ObjC, silently disabling Analytics.
                let flags = ios
                    .app
                    .build_settings
                    .entry("OTHER_LDFLAGS".into())
                    .or_insert_with(|| AppleBuildSetting::String("$(inherited)".into()));
                match flags {
                    AppleBuildSetting::String(flags) => {
                        if !flags.split_whitespace().any(|flag| flag == "-ObjC") {
                            flags.push_str(" -ObjC");
                        }
                    }
                    AppleBuildSetting::List(flags) => {
                        if !flags.iter().any(|flag| flag == "-ObjC") {
                            flags.push("-ObjC".into());
                        }
                    }
                }
            }
            Project::Android(_) => {}
            _ => return Ok(()),
        }
        if let Some(enabled) = config.collection_enabled {
            set_collection_default(
                project,
                "FIREBASE_ANALYTICS_COLLECTION_ENABLED",
                "firebase_analytics_collection_enabled",
                enabled,
            );
        }
        Ok(())
    }
}
