//! Audio playback for Android, iOS and the Web, with an API like
//! [Expo's `expo-audio`](https://docs.expo.dev/versions/latest/sdk/audio/).
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker_audio::Player;
//!
//! #[component]
//! fn screen() -> Element {
//!     let player = Player::new("https://example.com/clip.mp3").expect("audio is available");
//!     let status = player.status();
//!
//!     render! {
//!         View(style: css!(flex_direction: FlexDirection::Column, padding: px(16))) {
//!             Text(value: computed(move || format!(
//!                 "{:.1}s / {:.1}s",
//!                 status.get().position,
//!                 status.get().duration,
//!             )))
//!             View(on_tap: move |_| player.play()) { Text(value: "play") }
//!             View(on_tap: move |_| player.pause()) { Text(value: "pause") }
//!         }
//!     }
//! }
//! ```
//!
//! It plays with `AVPlayer` on iOS, Media3 ExoPlayer on Android and
//! `HTMLAudioElement` on the Web.

/// Whisker plugin — adds `Info.plist` / `AndroidManifest.xml`
/// entries when the consuming app declares
/// `app.plugin::<WhiskerAudio>(|c| …)` in `whisker.rs`. Always
/// available — independent of the `runtime` feature so the
/// `whisker.rs` config Probe (which pulls this crate with
/// `default-features = false`) can still resolve `WhiskerAudio`.
mod plugin;
pub use plugin::*;

/// Player + reactive `PlaybackStatus` runtime. Gated behind the
/// default-on `runtime` feature so the config probe build path can
/// skip the heavyweight `whisker` umbrella crate (mobile Host bridge,
/// driver, render layer). Apps depending on `whisker-audio` for
/// actual playback get this re-exported automatically; the probe
/// only sees the plugin types.
#[cfg(feature = "runtime")]
mod runtime;
#[cfg(feature = "runtime")]
pub use runtime::*;
