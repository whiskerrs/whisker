use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;
use whisker_firebase_core::__private::{IOS_CONFIG, read_app_file};
use whisker_plugin::{Plugin, project::*};

/// Phone sign-in setup for the main iOS app. Android needs no project changes.
///
/// The plugin reads `GoogleService-Info.plist` from the path set by `whisker-firebase`'s
/// `ios_config`, so the file is configured in one place.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WhiskerFirebaseAuthConfig {
    /// Register the app's encoded Firebase app ID as a URL scheme. Without APNs, phone
    /// sign-in returns from its reCAPTCHA through it, and the SDK stops the app if it is missing.
    pub phone_url_scheme: bool,
}

impl Default for WhiskerFirebaseAuthConfig {
    fn default() -> Self {
        Self {
            phone_url_scheme: true,
        }
    }
}

pub struct WhiskerFirebaseAuth;

impl Plugin for WhiskerFirebaseAuth {
    const NAME: &'static str = "whisker-firebase-auth";
    type Config = WhiskerFirebaseAuthConfig;

    /// `whisker-firebase` adds the configuration file this plugin reads.
    fn after(&self) -> &'static [&'static str] {
        &["whisker-firebase"]
    }

    fn apply(&self, project: &mut Project, app_dir: &Path, config: &Self::Config) -> Result<()> {
        let Project::Ios(ios) = project else {
            return Ok(());
        };
        if !config.phone_url_scheme {
            return Ok(());
        }
        let Some(ProjectFile::AppFile { source }) = ios.files.get(&ProjectPath::new(IOS_CONFIG)?)
        else {
            anyhow::bail!(
                "whisker-firebase-auth: whisker-firebase did not add GoogleService-Info.plist"
            );
        };
        let plist = read_app_file(app_dir, source)
            .with_context(|| format!("whisker-firebase-auth: read {}", source.as_str()))?;
        let scheme = PropertyListValue::String(encoded_app_id(&plist)?);
        let target = &mut ios.app;
        let PropertyListValue::Array(url_types) = target
            .info_plist
            .entry("CFBundleURLTypes".into())
            .or_insert_with(|| PropertyListValue::Array(Vec::new()))
        else {
            anyhow::bail!("whisker-firebase-auth: CFBundleURLTypes must be an array");
        };
        let registered = url_types.iter().any(|url_type| {
            matches!(url_type, PropertyListValue::Dict(fields)
                if matches!(fields.get("CFBundleURLSchemes"), Some(PropertyListValue::Array(schemes)) if schemes.contains(&scheme)))
        });
        if !registered {
            url_types.push(PropertyListValue::Dict(
                [(
                    "CFBundleURLSchemes".into(),
                    PropertyListValue::Array(vec![scheme]),
                )]
                .into(),
            ));
        }
        Ok(())
    }
}

/// `1:123:ios:abc` becomes `app-1-123-ios-abc`, the scheme the Firebase console lists.
fn encoded_app_id(plist: &[u8]) -> Result<String> {
    let value = plist::Value::from_reader(std::io::Cursor::new(plist))
        .context("whisker-firebase-auth: invalid GoogleService-Info.plist")?;
    let id = value
        .as_dictionary()
        .and_then(|values| values.get("GOOGLE_APP_ID"))
        .and_then(plist::Value::as_string)
        .filter(|id| !id.is_empty())
        .context("whisker-firebase-auth: GoogleService-Info.plist is missing `GOOGLE_APP_ID`")?;
    ensure!(
        id.chars().all(|c| c.is_ascii_alphanumeric() || c == ':'),
        "whisker-firebase-auth: GoogleService-Info.plist has a malformed GOOGLE_APP_ID"
    );
    Ok(format!("app-{}", id.replace(':', "-")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plist(app_id: &str) -> Vec<u8> {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>GOOGLE_APP_ID</key><string>{app_id}</string></dict></plist>"#
        )
        .into_bytes()
    }

    #[test]
    fn app_ids_encode_as_the_console_url_scheme() {
        assert_eq!(
            encoded_app_id(&plist("1:1234567890:ios:0123abcd")).unwrap(),
            "app-1-1234567890-ios-0123abcd"
        );
        assert!(encoded_app_id(&plist("")).is_err());
        assert!(encoded_app_id(&plist("1:2:ios:a/b")).is_err());
        assert!(encoded_app_id(b"not a plist").is_err());
    }
}
