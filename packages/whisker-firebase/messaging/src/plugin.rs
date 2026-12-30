use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;
use whisker_plugin::{Plugin, project::*};

/// Push notification setup for the main iOS app. Android needs no project changes:
/// the messaging module's library manifest declares its service and permission.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhiskerFirebaseMessagingConfig {
    /// The `aps-environment` entitlement: `development` or `production`. Xcode switches
    /// to production when exporting for the App Store, so development suits most apps.
    pub aps_environment: String,
    /// Add the `remote-notification` background mode so iOS can deliver messages while
    /// the app is suspended.
    pub background_remote_notifications: bool,
}

impl Default for WhiskerFirebaseMessagingConfig {
    fn default() -> Self {
        Self {
            aps_environment: "development".into(),
            background_remote_notifications: true,
        }
    }
}

pub struct WhiskerFirebaseMessaging;

impl Plugin for WhiskerFirebaseMessaging {
    const NAME: &'static str = "whisker-firebase-messaging";
    type Config = WhiskerFirebaseMessagingConfig;

    fn validate(&self, config: &Self::Config) -> Result<()> {
        ensure!(
            matches!(
                config.aps_environment.as_str(),
                "development" | "production"
            ),
            "whisker-firebase-messaging: aps_environment must be `development` or `production`"
        );
        Ok(())
    }

    fn apply(&self, project: &mut Project, _: &Path, config: &Self::Config) -> Result<()> {
        let Project::Ios(ios) = project else {
            return Ok(());
        };
        let target = &mut ios.app;
        target.entitlements.insert(
            "aps-environment".into(),
            PropertyListValue::String(config.aps_environment.clone()),
        );
        if config.background_remote_notifications {
            let mode = PropertyListValue::String("remote-notification".into());
            match target
                .info_plist
                .entry("UIBackgroundModes".into())
                .or_insert_with(|| PropertyListValue::Array(Vec::new()))
            {
                PropertyListValue::Array(modes) => {
                    if !modes.contains(&mode) {
                        modes.push(mode);
                    }
                }
                _ => anyhow::bail!("UIBackgroundModes must be an array"),
            }
        }
        Ok(())
    }
}
