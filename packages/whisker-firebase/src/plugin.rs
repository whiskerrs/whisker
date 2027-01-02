use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;
use whisker_firebase_core::__private::{IOS_CONFIG, read_app_file};
use whisker_plugin::{Plugin, project::*};

/// App-relative Firebase configuration files, downloaded from the Firebase console.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhiskerFirebaseConfig {
    pub android_config: String,
    pub ios_config: String,
}
impl Default for WhiskerFirebaseConfig {
    fn default() -> Self {
        Self {
            android_config: "google-services.json".into(),
            ios_config: "GoogleService-Info.plist".into(),
        }
    }
}
/// Installs shared Firebase application configuration in the main mobile target.
/// Service SDKs belong to optional module crates, not to this plugin.
pub struct WhiskerFirebase;
impl Plugin for WhiskerFirebase {
    const NAME: &'static str = "whisker-firebase";
    type Config = WhiskerFirebaseConfig;

    fn apply(&self, project: &mut Project, app_dir: &Path, config: &Self::Config) -> Result<()> {
        match project {
            Project::Android(android) => {
                let source = ProjectPath::new(&config.android_config)?;
                let bytes = read_app_file(app_dir, &source)?;
                let json: serde_json::Value = serde_json::from_slice(&bytes)
                    .context("whisker-firebase: invalid google-services.json")?;
                let app = &mut android.app;
                let id = app.application_id.as_str();
                let client = json["client"]
                    .as_array()
                    .and_then(|clients| {
                        clients.iter().find(|client| {
                            client["client_info"]["android_client_info"]["package_name"].as_str()
                                == Some(id)
                        })
                    })
                    .with_context(|| {
                        format!(
                            "google-services.json has no client for Android application ID `{id}`"
                        )
                    })?;
                validate_api_key(
                    client["api_key"][0]["current_key"].as_str(),
                    "google-services.json",
                )?;
                ensure!(
                    json["project_info"]["project_id"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty()),
                    "google-services.json has no project_id"
                );
                if matches!(
                    app.android.sdk.min,
                    None | Some(AndroidApiLevel::Release(0..=22))
                ) {
                    app.android.sdk.min = Some(AndroidApiLevel::Release(23));
                }
                let destination = ProjectPath::new("app/google-services.json")?;
                let google_services = "com.google.gms.google-services";
                if !app.build.plugins.iter().any(|p| p.id == google_services) {
                    app.build.plugins.push(GradlePlugin {
                        id: google_services.into(),
                        version: None,
                        alias: None,
                        apply: true,
                    });
                }
                android
                    .settings
                    .plugin_management
                    .plugins
                    .insert(google_services.into(), "4.5.0".into());
                android
                    .files
                    .insert(destination, ProjectFile::AppFile { source });
            }
            Project::Ios(ios) => {
                let source = ProjectPath::new(&config.ios_config)?;
                let bytes = read_app_file(app_dir, &source)?;
                let value = plist::Value::from_reader(std::io::Cursor::new(bytes))
                    .context("whisker-firebase: invalid GoogleService-Info.plist")?;
                let values = value
                    .as_dictionary()
                    .context("Firebase plist must be a dictionary")?;
                for key in ["GOOGLE_APP_ID", "API_KEY", "PROJECT_ID", "BUNDLE_ID"] {
                    ensure!(
                        values
                            .get(key)
                            .and_then(plist::Value::as_string)
                            .is_some_and(|v| !v.is_empty()),
                        "GoogleService-Info.plist is missing `{key}`"
                    );
                }
                validate_api_key(
                    values.get("API_KEY").and_then(plist::Value::as_string),
                    "GoogleService-Info.plist",
                )?;
                let target = &mut ios.app;
                let id = target.build_settings.get("PRODUCT_BUNDLE_IDENTIFIER");
                let Some(AppleBuildSetting::String(id)) = id else {
                    anyhow::bail!("Firebase requires a literal PRODUCT_BUNDLE_IDENTIFIER");
                };
                ensure!(
                    values["BUNDLE_ID"].as_string() == Some(id.as_str()),
                    "GoogleService-Info.plist BUNDLE_ID does not match `{id}`"
                );
                let destination = ProjectPath::new(IOS_CONFIG)?;
                target.resources.push(AppleResource::Copy {
                    resource: Resource {
                        source: destination.clone(),
                        destination: ProjectPath::new("GoogleService-Info.plist")?,
                        kind: ResourceKind::File,
                    },
                });
                ios.files
                    .insert(destination, ProjectFile::AppFile { source });
            }
            _ => {}
        }
        Ok(())
    }
}

/// Firebase Installations (used by Messaging and others) aborts at launch on a malformed key.
fn validate_api_key(key: Option<&str>, file: &str) -> Result<()> {
    let key = key.with_context(|| format!("{file} has no API key"))?;
    ensure!(
        key.len() == 39
            && key.starts_with('A')
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "{file} has a malformed API key; download the file again from the Firebase console"
    );
    Ok(())
}
