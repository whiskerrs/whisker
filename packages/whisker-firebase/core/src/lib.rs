//! Firebase application initialization and shared types for Whisker on Android and iOS.
//!
//! Service crates (`whisker-firebase-firestore`, `-auth`, `-storage`) build on the
//! error type, [`Timestamp`], and listener plumbing defined here.
mod error;
mod listener;
mod project;
mod timestamp;

use std::collections::BTreeMap;
use whisker::ModuleError;
use whisker::platform_module::WhiskerValue;

pub use error::{FirebaseError, Result};
pub use listener::ListenerRegistration;
pub use timestamp::Timestamp;

#[doc(hidden)]
pub mod __private {
    pub use crate::listener::{
        Listeners, listen, listen_event, registration, signal_from_listener,
    };
    pub use crate::project::{
        IOS_CONFIG, android_app, ios_app_target, read_app_file, set_collection_default,
    };
    pub use crate::timestamp::TIMESTAMP_NAME;
    pub use crate::{describe, string_field, unwrap_response};
}

const SERVICE: &str = "app";

#[whisker::module]
struct DefaultApp {}

#[whisker::methods(DefaultApp)]
trait DefaultAppSpec {
    fn new() -> Result<Self, NativeError>;
    fn initialize(&self) -> Result<AppInfo, NativeError>;
}

#[whisker::data]
struct AppInfo {
    name: String,
    app_id: String,
    project_id: String,
    storage_bucket: Option<String>,
}

/// An error of the Host. Its code belongs to [`FirebaseError`].
#[whisker::data]
#[derive(Clone, Debug)]
struct NativeError {
    code: String,
    message: String,
}

impl From<ModuleError> for NativeError {
    fn from(error: ModuleError) -> Self {
        let (code, message) = describe(error);
        Self { code, message }
    }
}

impl From<NativeError> for FirebaseError {
    fn from(error: NativeError) -> Self {
        Self::new(SERVICE, error.code, error.message)
    }
}

whisker::runtime_local! {
    static APP: Result<DefaultApp, NativeError> = DefaultApp::new();
}

/// The code and the message of a [`FirebaseError`] for a Host that could not be reached.
#[doc(hidden)]
pub fn describe(error: ModuleError) -> (String, String) {
    if error == ModuleError::Unavailable && !cfg!(any(target_os = "android", target_os = "ios")) {
        let message = "Firebase currently supports Android and iOS";
        return ("unsupported-platform".into(), message.into());
    }
    ("bridge-error".into(), error.to_string())
}

/// The configured default Firebase application.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FirebaseApp {
    pub name: String,
    pub app_id: String,
    pub project_id: String,
    /// The default Cloud Storage bucket, when the configuration file declares one.
    pub storage_bucket: Option<String>,
}
impl FirebaseApp {
    /// Initialize (or retrieve) the default app from the bundled configuration file.
    /// Repeated calls reuse the native app. Service entry points call this for you.
    pub fn initialize() -> Result<Self> {
        if whisker::runtime_dispatcher().is_none() {
            return Err(NativeError::from(ModuleError::Unavailable).into());
        }
        let info = APP.with(Clone::clone)?.initialize()?;
        Ok(Self {
            name: info.name,
            app_id: info.app_id,
            project_id: info.project_id,
            storage_bucket: info.storage_bucket.filter(|bucket| !bucket.is_empty()),
        })
    }
}

#[doc(hidden)]
pub fn string_field(
    service: &'static str,
    fields: &BTreeMap<String, WhiskerValue>,
    key: &str,
) -> Result<String> {
    match fields.get(key) {
        Some(WhiskerValue::String(value)) => Ok(value.clone()),
        _ => Err(FirebaseError::invalid_response(
            service,
            format!("missing {key}"),
        )),
    }
}

/// Decode the shared native result envelope `{value}` / `{error: {code, message}}`.
#[doc(hidden)]
pub fn unwrap_response(service: &'static str, value: WhiskerValue) -> Result<WhiskerValue> {
    match value {
        WhiskerValue::Error(message) => Err(FirebaseError::new(service, "bridge-error", message)),
        WhiskerValue::Map(mut fields) => {
            if let Some(WhiskerValue::Map(error)) = fields.remove("error") {
                return Err(FirebaseError::new(
                    service,
                    string_field(service, &error, "code")?,
                    string_field(service, &error, "message")?,
                ));
            }
            fields
                .remove("value")
                .ok_or_else(|| FirebaseError::invalid_response(service, "missing result value"))
        }
        _ => Err(FirebaseError::invalid_response(
            service,
            "expected result envelope",
        )),
    }
}

#[cfg(test)]
mod tests {
    use whisker::ModuleContext;

    use super::*;

    struct FakeApp;

    impl DefaultAppSpec for FakeApp {
        fn new(_: ModuleContext<DefaultApp>) -> Result<Self, NativeError> {
            Ok(Self)
        }

        fn initialize(&self) -> Result<AppInfo, NativeError> {
            Ok(AppInfo {
                name: "[DEFAULT]".into(),
                app_id: "1:2:android:3".into(),
                project_id: "demo".into(),
                storage_bucket: Some(String::new()),
            })
        }
    }

    #[whisker::test]
    async fn an_empty_bucket_is_none() {
        whisker::test::set_host::<DefaultApp, FakeApp>();
        let app = FirebaseApp::initialize().unwrap();
        assert_eq!(
            (app.project_id.as_str(), app.storage_bucket),
            ("demo", None)
        );
    }

    #[whisker::test]
    async fn a_missing_host_is_an_unsupported_platform() {
        let error = FirebaseApp::initialize().unwrap_err();
        assert_eq!(
            (error.service, error.code.as_str()),
            ("app", "unsupported-platform")
        );
        let elsewhere = std::thread::spawn(FirebaseApp::initialize).join().unwrap();
        assert_eq!(elsewhere.unwrap_err(), error);
    }
}
