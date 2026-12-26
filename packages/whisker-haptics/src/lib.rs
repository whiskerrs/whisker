//! Haptic feedback for Whisker apps, like
//! [`expo-haptics`](https://docs.expo.dev/versions/latest/sdk/haptics/).
//!
//! - [`impact`] is a physical bump, for a tap on a button or card.
//! - [`selection`] is a light tick, for a value that changes in steps.
//! - [`notification`] is a longer pattern for a success, a warning or an error.
//!
//! ```ignore
//! use whisker_haptics::ImpactStyle;
//!
//! whisker_haptics::impact(ImpactStyle::Light);
//! ```
//!
//! Call the functions on the UI thread. They panic on any other thread.
//!
//! iOS uses `UIFeedbackGenerator`, Android `Vibrator`, and the Web the
//! Vibration API. Desktop platforms and browsers without it do nothing.
//!
//! ## Android permission
//!
//! Android needs `android.permission.VIBRATE`, and a call without it stops the
//! app. The plugin of this crate adds it to an app that calls
//! `app.plugin::<WhiskerHaptics>(|_| {})` in `whisker.rs`.

mod plugin;
pub use plugin::*;

// `whisker.rs` uses only the plugin and turns this feature off, so that it
// builds without the `whisker` crate.
#[cfg(feature = "runtime")]
mod runtime;
#[cfg(feature = "runtime")]
pub use runtime::{ImpactStyle, NotificationType, impact, notification, selection};
