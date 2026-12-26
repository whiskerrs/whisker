//! `whisker-audio` — audio playback for Whisker apps.
//!
//! **API shape — 3 (Clone value-type handle).** See
//! [`docs/module-api-design.md`](https://github.com/whiskerrs/whisker/blob/main/docs/module-api-design.md)
//! §"Shape 3". A view-less native resource: [`Player::new`] returns
//! a `Clone` handle, methods (`play` / `pause` / `seek_to` / …)
//! drive the underlying engine, and [`Player::status`] exposes a
//! reactive [`PlaybackStatus`] signal driven by native playback
//! callbacks. The native player releases when the last clone drops.
//!
//! Backed by AVPlayer (iOS), AndroidX Media3 ExoPlayer (Android), and
//! `HTMLAudioElement` (Web).
//! The surface mirrors the imperative half of
//! [Expo's `expo-audio`](https://docs.expo.dev/versions/latest/sdk/audio/):
//! a player object you call `play` / `pause` / `seek_to` on, plus a
//! status field that ticks as the underlying engine reports
//! progress.
//!
//! ## Usage
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker_audio::Player;
//!
//! #[component]
//! fn screen() -> Element {
//!     // Constructed once on mount; the handle owns the native
//!     // player and releases it when the surrounding owner disposes.
//!     let player = Player::new("https://example.com/clip.mp3");
//!     let status = player.status();
//!
//!     render! {
//!         View(style: css!(flex_direction: FlexDirection::Column, padding: px(16))) {
//!             Text(value: computed(move || format!(
//!                 "{:.1}s / {:.1}s",
//!                 status.get().position,
//!                 status.get().duration,
//!             )))
//!             View(on_tap: {
//!                 let p = player.clone();
//!                 move |_| p.play()
//!             }) { Text(value: "play") }
//!             View(on_tap: {
//!                 let p = player.clone();
//!                 move |_| p.pause()
//!             }) { Text(value: "pause") }
//!         }
//!     }
//! }
//! ```
//!
//! ## Implementation notes
//!
//! - [`Player`] is `Clone` — internally an `Rc<PlayerInner>`. Each
//!   clone shares the same native player; the underlying player is
//!   released only after the last clone drops.
//! - Methods (`play`, `pause`, `stop`, `seek_to`, `set_source`,
//!   `set_volume`, `set_loop`) dispatch through
//!   `whisker::PlatformModule::named("whisker-audio:WhiskerAudio").invoke(method, args)`.
//! - The Host module emits a per-player `statusChanged` event every
//!   time playback state changes (and at a ~200 ms cadence while
//!   playing). Each Whisker runtime owns its subscription and status
//!   table, so multiple runtime instances remain isolated.
//!
//! ## Native source
//!
//! Contributors: the matching platform module lives at
//!
//! - iOS: `packages/whisker-audio/ios/Sources/WhiskerAudio/AudioModule.swift`
//! - Android: `packages/whisker-audio/android/src/main/kotlin/rs/whisker/modules/audio/AudioModule.kt`
//! - Web: `packages/whisker-audio/web/src/lib.rs`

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

/// Empty visual schema paired with the service-only Web audio Host module.
#[cfg(feature = "runtime")]
#[doc(hidden)]
pub fn __whisker_element_module_definition() -> whisker::ElementModuleDefinition {
    whisker::ElementModuleDefinition::new(
        env!("CARGO_PKG_NAME"),
        std::iter::empty::<whisker::ElementProviderMetadata>(),
    )
}
