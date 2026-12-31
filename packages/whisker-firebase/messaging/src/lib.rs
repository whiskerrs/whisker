//! Firebase Cloud Messaging for Whisker on Android and iOS (default app).
//!
//! ```ignore
//! use whisker_firebase::messaging::{Messaging, PermissionOptions};
//!
//! let messaging = Messaging::instance()?;
//! messaging.request_permission(PermissionOptions::default()).await?;
//! let token = messaging.token().await?; // send to your server
//! let _on_message = messaging.on_message(|message| {
//!     println!("{:?}: {:?}", message.notification, message.data);
//! })?;
//! if let Some(message) = messaging.initial_message().await? {
//!     // The app was launched by tapping this notification.
//! }
//! ```
//!
//! [`background_handler!`] receives messages while the app is in the background.
//!
//! Adding this crate installs a CNG plugin that enables push notifications for the app:
//! the `aps-environment` entitlement and the `remote-notification` background mode on
//! iOS, and the messaging service and `POST_NOTIFICATIONS` permission on Android.
mod background;
mod native;
mod plugin;

pub use plugin::{WhiskerFirebaseMessaging, WhiskerFirebaseMessagingConfig};
pub use whisker_firebase_core::{FirebaseError, ListenerRegistration, Result, Timestamp};

#[doc(hidden)]
pub mod __private {
    #[cfg(not(target_arch = "wasm32"))]
    pub use crate::background::BACKGROUND_HANDLERS;
    pub use crate::background::{BackgroundHandler, BoxedFuture};
    #[cfg(not(target_arch = "wasm32"))]
    pub use linkme;
    pub use whisker::__hot::call;
}

use native::{MessageData, client};
use std::collections::BTreeMap;
use whisker_firebase_core::FirebaseApp;

const SERVICE: &str = "messaging";

/// Firebase Cloud Messaging for the default app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Messaging {
    _private: (),
}

impl Messaging {
    /// Initialize the default Firebase app if needed and return its Messaging instance.
    pub fn instance() -> Result<Self> {
        background::handler();
        FirebaseApp::initialize()?;
        Ok(Self { _private: () })
    }

    /// Ask the user to allow notifications, then register for remote notifications.
    ///
    /// Shows the system prompt the first time on iOS and on Android 13+; later calls
    /// return the current settings. Android 12 and earlier need no prompt.
    pub async fn request_permission(
        &self,
        options: PermissionOptions,
    ) -> Result<NotificationSettings> {
        let authorization_status = client()?.request_permission(options).await?;
        Ok(NotificationSettings {
            authorization_status,
        })
    }

    /// The current notification permission, without prompting.
    pub async fn notification_settings(&self) -> Result<NotificationSettings> {
        let authorization_status = client()?.authorization_status().await?;
        Ok(NotificationSettings {
            authorization_status,
        })
    }

    /// The FCM registration token that your server uses to address this app instance.
    ///
    /// On iOS the token is only usable once APNs registration succeeds, which requires
    /// the `aps-environment` entitlement and [`request_permission`](Self::request_permission).
    pub async fn token(&self) -> Result<String> {
        Ok(client()?.token().await?)
    }

    /// Invalidate the current token. A new one is created on the next [`token`](Self::token)
    /// call, or at the next launch while auto-init is enabled.
    pub async fn delete_token(&self) -> Result<()> {
        Ok(client()?.delete_token().await?)
    }

    /// The APNs device token as lowercase hex, once iOS has provided it. Always `None` on Android.
    pub fn apns_token(&self) -> Result<Option<String>> {
        Ok(client()?.apns_token()?)
    }

    /// Receive messages sent to `/topics/{topic}`.
    pub async fn subscribe_to_topic(&self, topic: &str) -> Result<()> {
        validate_topic(topic)?;
        Ok(client()?.subscribe(topic).await?)
    }

    pub async fn unsubscribe_from_topic(&self, topic: &str) -> Result<()> {
        validate_topic(topic)?;
        Ok(client()?.unsubscribe(topic).await?)
    }

    /// Whether a token is generated automatically at launch.
    pub fn is_auto_init_enabled(&self) -> Result<bool> {
        Ok(client()?.is_auto_init_enabled()?)
    }

    /// Persisted across launches. Disable it to generate tokens only after user consent.
    pub fn set_auto_init_enabled(&self, enabled: bool) -> Result<()> {
        Ok(client()?.set_auto_init_enabled(enabled)?)
    }

    /// How iOS presents notifications that arrive while the app is in the foreground.
    /// Android shows no notification for foreground messages; handle them in [`on_message`](Self::on_message).
    pub fn set_foreground_presentation(&self, options: ForegroundPresentation) -> Result<()> {
        Ok(client()?.set_foreground_presentation(options)?)
    }

    /// Called with each new token, e.g. after the previous one was invalidated.
    pub fn on_token_refresh(
        &self,
        callback: impl Fn(String) + 'static,
    ) -> Result<ListenerRegistration> {
        native::on_token_refresh(callback)
    }

    /// Called for each message received while the app is in the foreground.
    ///
    /// This includes data-only messages. [`background_handler!`] receives them in the
    /// background.
    pub fn on_message(
        &self,
        callback: impl Fn(RemoteMessage) + 'static,
    ) -> Result<ListenerRegistration> {
        native::on_message(callback)
    }

    /// Called when the user taps a notification while the app keeps running.
    /// Taps that (re)create the app are returned by [`initial_message`](Self::initial_message)
    /// instead; on Android this includes taps while backgrounded, which recreate the activity.
    pub fn on_message_opened_app(
        &self,
        callback: impl Fn(RemoteMessage) + 'static,
    ) -> Result<ListenerRegistration> {
        native::on_tap(callback)
    }

    /// The notification whose tap launched the app, returned once.
    pub async fn initial_message(&self) -> Result<Option<RemoteMessage>> {
        let message = client()?.take_initial_message().await?;
        Ok(message.map(Into::into))
    }
}

fn validate_topic(topic: &str) -> Result<()> {
    let topic = topic.strip_prefix("/topics/").unwrap_or(topic);
    let valid = !topic.is_empty()
        && topic.len() <= 900
        && topic
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.~%".contains(c));
    if valid {
        Ok(())
    } else {
        Err(FirebaseError::invalid_argument(
            SERVICE,
            "topic names use letters, digits, and -_.~% (at most 900 characters)",
        ))
    }
}

/// What to ask for in [`Messaging::request_permission`] (iOS; Android asks for all).
#[whisker::data]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PermissionOptions {
    pub alert: bool,
    pub badge: bool,
    pub sound: bool,
    /// Deliver quietly to Notification Center without prompting (iOS provisional authorization).
    pub provisional: bool,
}

impl Default for PermissionOptions {
    fn default() -> Self {
        Self {
            alert: true,
            badge: true,
            sound: true,
            provisional: false,
        }
    }
}

impl PermissionOptions {
    pub fn provisional(mut self, provisional: bool) -> Self {
        self.provisional = provisional;
        self
    }
}

/// iOS presentation of foreground notifications. All enabled by default.
#[whisker::data]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ForegroundPresentation {
    pub banner: bool,
    pub list: bool,
    pub sound: bool,
    pub badge: bool,
}

impl Default for ForegroundPresentation {
    fn default() -> Self {
        Self::all()
    }
}

impl ForegroundPresentation {
    pub fn all() -> Self {
        Self {
            banner: true,
            list: true,
            sound: true,
            badge: true,
        }
    }

    /// Deliver foreground messages only to [`Messaging::on_message`].
    pub fn none() -> Self {
        Self {
            banner: false,
            list: false,
            sound: false,
            badge: false,
        }
    }
}

#[whisker::data]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuthorizationStatus {
    /// The user has not been asked yet (iOS).
    NotDetermined,
    Denied,
    Authorized,
    /// Notifications are delivered quietly (iOS).
    Provisional,
    /// Temporarily authorized for an App Clip (iOS).
    Ephemeral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct NotificationSettings {
    pub authorization_status: AuthorizationStatus,
}

impl NotificationSettings {
    /// Whether notifications can be shown, including quietly.
    pub fn is_allowed(&self) -> bool {
        matches!(
            self.authorization_status,
            AuthorizationStatus::Authorized
                | AuthorizationStatus::Provisional
                | AuthorizationStatus::Ephemeral
        )
    }
}

/// The notification part of a message, shown by the system when the app is in the background.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Notification {
    pub title: Option<String>,
    pub body: Option<String>,
    pub image_url: Option<String>,
}

/// A message received from FCM.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RemoteMessage {
    pub message_id: Option<String>,
    /// The sender ID or `/topics/{topic}`.
    pub from: Option<String>,
    pub collapse_key: Option<String>,
    pub sent_time: Option<Timestamp>,
    /// Custom key/value pairs from the message's `data` field.
    pub data: BTreeMap<String, String>,
    pub notification: Option<Notification>,
}

impl From<MessageData> for RemoteMessage {
    fn from(message: MessageData) -> Self {
        let text = |value: Option<String>| value.filter(|value| !value.is_empty());
        Self {
            message_id: text(message.message_id),
            from: text(message.from),
            collapse_key: text(message.collapse_key),
            sent_time: message
                .sent_millis
                .filter(|millis| *millis > 0)
                .and_then(|millis| Timestamp::from_millis(millis).ok()),
            data: message.data,
            notification: message.notification.map(|notification| Notification {
                title: text(notification.title),
                body: text(notification.body),
                image_url: text(notification.image_url),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_are_validated_before_native_dispatch() {
        for topic in ["news", "/topics/news", "a-b_c.d~e%f"] {
            assert!(validate_topic(topic).is_ok(), "{topic}");
        }
        for topic in ["", "has space", "/topics/", "日本語", &"x".repeat(901)] {
            assert!(validate_topic(topic).is_err(), "{topic}");
        }
    }
}
