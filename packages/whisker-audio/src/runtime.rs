use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use whisker::platform_module::WhiskerValue;
use whisker::runtime::module::ModuleSubscription;
use whisker::{ArcReadSignal, ArcRwSignal, PlatformModule, ReadSignal};

/// Current playback state. Updated by the native side and read
/// through the reactive signal returned by [`Player::status`].
///
/// All times are in seconds. `duration` is `0.0` until the native
/// player has finished its async load — UI that renders a progress
/// bar can branch on `is_loaded` to fade in once the value is
/// meaningful.
///
/// `#[non_exhaustive]` so the surface can grow without breaking
/// downstream code. Read fields directly; `PlaybackStatus { position,
/// duration, .. }` is the supported destructure form. Construction
/// from outside the crate is deliberately unsupported — the value is
/// produced by the native module, never by the consumer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct PlaybackStatus {
    /// Current playback position from the start, in seconds.
    pub position: f64,
    /// Total media duration in seconds. `0.0` while still loading
    /// or for live streams without a known length.
    pub duration: f64,
    /// `true` once the player has loaded the source headers and
    /// reported a meaningful duration. `false` during the initial
    /// load and after a seek to an unbuffered region.
    pub is_loaded: bool,
    /// `true` while the engine is actively producing audio. Flips
    /// to `false` on `pause()`, `stop()`, and at end-of-media
    /// (unless `set_loop(true)` is set).
    pub is_playing: bool,
}

/// Typed handle for one audio player. Cheap to clone (`Rc`-based
/// refcount); the underlying native player releases only after the
/// last clone drops.
///
/// # Example
///
/// ```ignore
/// use whisker_audio::Player;
///
/// let player = Player::new("https://example.com/clip.mp3");
/// player.play();
/// // Drop the last `player` clone to release the native engine.
/// ```
///
/// Methods are fire-and-forget — the native side reports state
/// changes through [`Player::status`] rather than method returns.
#[derive(Clone)]
pub struct Player {
    inner: Rc<PlayerInner>,
}

// Owned half of `Player`. Stashes the bridge-side id and runs
// `release` from `Drop`, so the last clone disposing releases the
// native player without manual book-keeping.
struct PlayerInner {
    id: u64,
    status: ArcRwSignal<PlaybackStatus>,
    runtime: Rc<RefCell<AudioRuntimeState>>,
}

impl PlayerInner {
    fn invoke(&self, method: &str, mut args: Vec<WhiskerValue>) -> WhiskerValue {
        // Native side keys its player map on arg 0; prepend so
        // callers don't have to remember the convention.
        args.insert(0, WhiskerValue::Int(self.id as i64));
        PlatformModule::named("whisker-audio:WhiskerAudio").invoke(method, args)
    }
}

impl Drop for PlayerInner {
    fn drop(&mut self) {
        // Best-effort: a bridge teardown before us turns this into a
        // silent `WhiskerValue::Error`; the OS reclaims at exit.
        let _ = PlatformModule::named("whisker-audio:WhiskerAudio")
            .invoke("release", vec![WhiskerValue::Int(self.id as i64)]);
        self.runtime.borrow_mut().entries.remove(&self.id);
    }
}

impl Player {
    /// Construct a new player playing from `source` (HTTP/HTTPS or
    /// `file://`). The native player starts loading immediately;
    /// playback begins when [`Player::play`] is called.
    ///
    /// Returns a `Player` handle. The native player stays alive as
    /// long as at least one clone of the handle does — drop the
    /// last clone (typically by letting the surrounding component
    /// owner dispose) to release.
    pub fn new(source: impl Into<String>) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let source = source.into();
        let runtime = AUDIO.with(Clone::clone);
        let status = ArcRwSignal::new(PlaybackStatus::default());
        runtime.borrow_mut().entries.insert(id, status.clone());
        PlatformModule::named("whisker-audio:WhiskerAudio").invoke(
            "create",
            vec![WhiskerValue::Int(id as i64), WhiskerValue::String(source)],
        );
        Self {
            inner: Rc::new(PlayerInner {
                id,
                status,
                runtime,
            }),
        }
    }

    /// Start or resume playback from the current position.
    ///
    /// No-op if no source is loaded yet — the player will not start
    /// queuing playback ahead of the load completing; call again
    /// after `is_loaded` transitions to `true` (or simply call once
    /// at user gesture time and let the native player schedule).
    ///
    /// `PlaybackStatus` effect: `is_playing` → `true` (the next
    /// status tick); `position` resumes ticking from the current
    /// value.
    pub fn play(&self) {
        let _ = self.inner.invoke("play", vec![]);
    }

    /// Pause playback at the current position.
    ///
    /// `PlaybackStatus` effect: `is_playing` → `false`; `position`
    /// stops advancing but keeps its current value. The source and
    /// loaded state are untouched, so [`Self::play`] resumes from
    /// the same spot.
    pub fn pause(&self) {
        let _ = self.inner.invoke("pause", vec![]);
    }

    /// Stop playback and rewind to position 0. The native player
    /// stays loaded — [`Self::play`] resumes from the start
    /// without re-fetching.
    ///
    /// `PlaybackStatus` effect: `is_playing` → `false`; `position`
    /// → `0.0`. `duration` and `is_loaded` are preserved.
    pub fn stop(&self) {
        let _ = self.inner.invoke("stop", vec![]);
    }

    /// Seek to an absolute position (seconds from the start).
    ///
    /// Values outside `[0, duration]` are clamped on the native
    /// side. Seeking on a paused player keeps it paused; seeking
    /// while playing keeps it playing — there is no implicit
    /// play / pause toggle.
    ///
    /// `PlaybackStatus` effect: `position` jumps to the requested
    /// value on the next status tick. If the destination falls
    /// outside the buffered region the native player may stall
    /// briefly while re-buffering — surface to users via the
    /// `is_loaded` flag if needed (the platform side flips
    /// `is_loaded` back to `false` while it waits).
    pub fn seek_to(&self, position_seconds: f64) {
        let _ = self
            .inner
            .invoke("seekTo", vec![WhiskerValue::Float(position_seconds)]);
    }

    /// Replace the loaded media with `source`. Pass an empty string
    /// to release the current source without queueing a new one.
    ///
    /// **The player is reset by this call.** `PlaybackStatus`
    /// effects: `is_loaded` → `false` (until the new source's
    /// headers arrive); `duration` → `0.0`; `position` → `0.0`;
    /// `is_playing` → `false`. Equivalently to constructing a fresh
    /// [`Player`], you should re-call [`Self::play`] after the
    /// status reports `is_loaded = true` if you want auto-resume
    /// behaviour across source swaps.
    ///
    /// Passing the same source string again is *not* a no-op — the
    /// native player still tears down and re-loads. Compare with
    /// the previous source in user code if you want to skip the
    /// reload.
    pub fn set_source(&self, source: impl Into<String>) {
        let _ = self
            .inner
            .invoke("setSource", vec![WhiskerValue::String(source.into())]);
    }

    /// Set output gain on `[0.0, 1.0]`. Values outside the range
    /// get clamped on the native side.
    ///
    /// Does not affect `PlaybackStatus` — `is_playing` and
    /// `position` stay where they are. Setting volume to `0.0` is
    /// the conventional "mute" path; the native player keeps
    /// running.
    pub fn set_volume(&self, value: f64) {
        let _ = self
            .inner
            .invoke("setVolume", vec![WhiskerValue::Float(value)]);
    }

    /// Loop the source: when playback reaches the end, the native
    /// player rewinds to 0 and resumes. Idempotent — calling with
    /// the same flag again is a no-op.
    ///
    /// Does not affect `PlaybackStatus` until a loop boundary
    /// actually fires. At the wrap point the `position` resets to
    /// `0.0` and `is_playing` stays `true` (no momentary
    /// `false`-tick).
    pub fn set_loop(&self, looping: bool) {
        let _ = self
            .inner
            .invoke("setLoop", vec![WhiskerValue::Bool(looping)]);
    }

    /// Reactive playback status (position / duration / loaded /
    /// playing flags). First call from any clone installs the
    /// per-player signal and the process-level subscription that
    /// dispatches `statusChanged` events to the matching handle.
    ///
    /// Reads from the returned `ReadSignal<PlaybackStatus>` register
    /// the calling effect / computed as a dependent, so a `text`
    /// bound to `status.get().position` re-renders as the native
    /// player ticks through the file.
    ///
    /// Tick cadence: ≈ 200 ms while playing, plus an immediate
    /// tick on every state transition (`play` / `pause` / `stop`
    /// / `seekTo` / `setSource` / load-completion / loop-wrap).
    /// The first tick after `Player::new` lands once the native
    /// side has resolved the source URL and reports a non-zero
    /// `duration` — at that point `is_loaded` flips to `true`.
    /// All clones of the same `Player` see the identical signal.
    pub fn status(&self) -> ReadSignal<PlaybackStatus> {
        let (read, _write): (ArcReadSignal<_>, _) = self.inner.status.clone().split();
        read.into()
    }
}

/// How the app's audio session treats the silent switch and other
/// apps' audio, passed to [`set_audio_mode`]
///
/// This is an app-wide setting, not a per-[`Player`] one: every player
/// in the process shares one audio session. It mirrors the
/// `playsInSilentMode` and `interruptionMode` options of Expo's
/// `setAudioModeAsync`, but the [`Default`] keeps Whisker's existing
/// behavior (`plays_in_silent_mode: true` with
/// [`InterruptionMode::DoNotMix`]) where Expo defaults to
/// `mixWithOthers`.
///
/// On iOS the two fields select the session category:
///
/// | `plays_in_silent_mode` | `interruption_mode` | category |
/// |---|---|---|
/// | `false` | [`MixWithOthers`](InterruptionMode::MixWithOthers) | `.ambient` |
/// | `false` | [`DoNotMix`](InterruptionMode::DoNotMix) | `.soloAmbient` |
/// | `false` | [`DuckOthers`](InterruptionMode::DuckOthers) | rejected, see [`AudioModeError`] |
/// | `true` | [`MixWithOthers`](InterruptionMode::MixWithOthers) | `.playback` + `.mixWithOthers` |
/// | `true` | [`DuckOthers`](InterruptionMode::DuckOthers) | `.playback` + `.duckOthers` |
/// | `true` | [`DoNotMix`](InterruptionMode::DoNotMix) | `.playback` |
///
/// # Example
///
/// ```rust
/// use whisker_audio::{AudioMode, InterruptionMode};
///
/// // Interface sounds: muted by the silent switch, mixed with music
/// // that another app is playing.
/// let mode = AudioMode {
///     plays_in_silent_mode: false,
///     interruption_mode: InterruptionMode::MixWithOthers,
/// };
/// assert!(mode.validate().is_ok());
/// ```
///
/// # Trade-off
///
/// A session that follows the silent switch (`plays_in_silent_mode:
/// false`) also stops when the screen locks, even if the app sets
/// `enable_background_playback` in its `WhiskerAudio` plugin config.
/// Keep `plays_in_silent_mode: true` for music, podcasts and other
/// playback that should continue in the background.
///
/// # Platform support
///
/// - **iOS:** both fields apply as in the table above.
/// - **Android:** both fields are ignored for now. Playback is not
///   suppressed when the ringer mode is silent or vibrate, and no
///   audio focus is requested, so players always mix with other apps.
/// - **Web:** both fields are ignored; browsers expose neither a silent
///   switch nor audio-focus control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioMode {
    /// `true` keeps players audible while the iOS Ring/Silent switch
    /// is set to silent. `false` lets the switch mute them.
    pub plays_in_silent_mode: bool,
    /// How playback interacts with audio from other apps.
    pub interruption_mode: InterruptionMode,
}

impl Default for AudioMode {
    fn default() -> Self {
        Self {
            plays_in_silent_mode: true,
            interruption_mode: InterruptionMode::DoNotMix,
        }
    }
}

impl AudioMode {
    /// Check that the platform can honor this combination
    ///
    /// [`set_audio_mode`] runs the same check before it reaches the
    /// host, so calling this directly is only needed to validate a
    /// mode ahead of time, for example when it comes from user
    /// settings.
    ///
    /// # Errors
    ///
    /// Returns [`AudioModeError::DuckOthersInSilentMode`] when
    /// `plays_in_silent_mode` is `false` and `interruption_mode` is
    /// [`InterruptionMode::DuckOthers`]. iOS has no session category
    /// that follows the silent switch and lowers other apps' volume.
    pub fn validate(&self) -> Result<(), AudioModeError> {
        if !self.plays_in_silent_mode && self.interruption_mode == InterruptionMode::DuckOthers {
            return Err(AudioModeError::DuckOthersInSilentMode);
        }
        Ok(())
    }
}

/// How the app's playback interacts with audio from other apps
///
/// Part of [`AudioMode`]. Mirrors Expo's `interruptionMode`; Expo's
/// Android-only `doNotMixPersistent` has no counterpart yet. The
/// enum is `#[non_exhaustive]` so variants can be added without a
/// breaking change. Ignored on Android and Web for now, see
/// [`AudioMode`]'s platform notes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum InterruptionMode {
    /// Play alongside other apps' audio at full volume.
    MixWithOthers,
    /// Pause or silence other apps' audio while playing. The default,
    /// matching Whisker's behavior before [`set_audio_mode`] existed.
    #[default]
    DoNotMix,
    /// Lower other apps' volume while playing. Requires
    /// `plays_in_silent_mode: true`.
    DuckOthers,
}

impl InterruptionMode {
    fn wire_name(self) -> &'static str {
        match self {
            Self::MixWithOthers => "mixWithOthers",
            Self::DoNotMix => "doNotMix",
            Self::DuckOthers => "duckOthers",
        }
    }
}

/// Why [`set_audio_mode`] or [`AudioMode::validate`] refused a mode
///
/// `#[non_exhaustive]` so new platform restrictions can be reported
/// without a breaking change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AudioModeError {
    /// [`InterruptionMode::DuckOthers`] was combined with
    /// `plays_in_silent_mode: false`. iOS cannot duck other audio
    /// from a session that follows the silent switch.
    DuckOthersInSilentMode,
}

impl std::fmt::Display for AudioModeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuckOthersInSilentMode => {
                f.write_str("InterruptionMode::DuckOthers requires plays_in_silent_mode: true")
            }
        }
    }
}

impl std::error::Error for AudioModeError {}

/// Set how every [`Player`] in the app treats the silent switch and
/// other apps' audio
///
/// The mode is validated first; an impossible combination returns an
/// error and leaves the current mode unchanged. A valid mode takes
/// effect the next time a player is created. Players that already
/// exist keep the session they started with until then. Without a
/// call, the [`AudioMode::default`] applies, which matches Whisker's
/// behavior before this setting existed. See [`AudioMode`] for the
/// iOS mapping and the settings Android and Web ignore.
///
/// # Example
///
/// ```ignore
/// use whisker_audio::{AudioMode, InterruptionMode, Player, set_audio_mode};
///
/// set_audio_mode(AudioMode {
///     plays_in_silent_mode: false,
///     interruption_mode: InterruptionMode::MixWithOthers,
/// })
/// .expect("ambient interface sounds are a valid mode");
/// let tap = Player::new("https://example.com/tap.wav");
/// tap.play();
/// ```
///
/// # Errors
///
/// Returns the [`AudioModeError`] from [`AudioMode::validate`].
pub fn set_audio_mode(mode: AudioMode) -> Result<(), AudioModeError> {
    mode.validate()?;
    let _ = PlatformModule::named("whisker-audio:WhiskerAudio").invoke(
        "setAudioMode",
        vec![
            WhiskerValue::Bool(mode.plays_in_silent_mode),
            WhiskerValue::String(mode.interruption_mode.wire_name().to_owned()),
        ],
    );
    Ok(())
}

// Atomic so any thread that managed to construct a `Player` can
// allocate; the dispatch path that consumes the id is main-thread-only.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
struct AudioRuntimeState {
    entries: HashMap<u64, ArcRwSignal<PlaybackStatus>>,
    subscription: Option<ModuleSubscription>,
}

whisker::runtime_local! {
    static AUDIO: Rc<RefCell<AudioRuntimeState>> = {
        let runtime = Rc::new(RefCell::new(AudioRuntimeState::default()));
        install_status_listener(&runtime);
        runtime
    };
}

/// One-shot install of the `statusChanged` subscription. Stale
/// events for ids that were already released drop silently.
fn install_status_listener(runtime: &Rc<RefCell<AudioRuntimeState>>) {
    if runtime.borrow().subscription.is_some() {
        return;
    }
    let weak_runtime = Rc::downgrade(runtime);
    let sub = PlatformModule::named("whisker-audio:WhiskerAudio").on_event(
        "statusChanged",
        move |payload| {
            let Some(runtime) = weak_runtime.upgrade() else {
                return;
            };
            let WhiskerValue::Map(fields) = payload else {
                return;
            };
            let id = match fields.get("playerId") {
                Some(WhiskerValue::Int(v)) => *v as u64,
                Some(WhiskerValue::Float(v)) => *v as u64,
                _ => return,
            };
            let status = PlaybackStatus {
                position: read_f64(&fields, "position"),
                duration: read_f64(&fields, "duration"),
                is_loaded: read_bool(&fields, "isLoaded"),
                is_playing: read_bool(&fields, "isPlaying"),
            };
            let runtime = runtime.borrow();
            if let Some(rw) = runtime.entries.get(&id) {
                rw.set(status);
            }
        },
    );
    runtime.borrow_mut().subscription = Some(sub);
}

fn read_f64(fields: &BTreeMap<String, WhiskerValue>, key: &str) -> f64 {
    match fields.get(key) {
        Some(WhiskerValue::Float(v)) => *v,
        Some(WhiskerValue::Int(v)) => *v as f64,
        _ => 0.0,
    }
}

fn read_bool(fields: &BTreeMap<String, WhiskerValue>, key: &str) -> bool {
    matches!(fields.get(key), Some(WhiskerValue::Bool(true)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use whisker::Owner;
    use whisker::runtime::module::{ModuleHost, with_module_host};
    use whisker::runtime::{RuntimeContext, RuntimeWakeHandle};

    #[test]
    fn status_subscription_outlives_the_first_component_and_ends_with_its_runtime() {
        let runtime = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
        let observations = Rc::new(RefCell::new(Vec::new()));
        let log = observations.clone();
        let host = ModuleHost::new(
            |_, _, _, _, _| false,
            move |_, _, active| log.borrow_mut().push(active),
        );
        let player = runtime.enter(|| {
            with_module_host(&host, || {
                let owner = Owner::new(None);
                let player = owner.with(|| Player::new("test.mp3"));
                owner.dispose();
                host.dispatch_event(
                    PlatformModule::named("whisker-audio:WhiskerAudio").name(),
                    "statusChanged",
                    WhiskerValue::Map(BTreeMap::from([
                        ("playerId".into(), WhiskerValue::Int(player.inner.id as i64)),
                        ("position".into(), WhiskerValue::Float(12.0)),
                    ])),
                );
                assert_eq!(player.inner.status.get().position, 12.0);
                assert_eq!(*observations.borrow(), vec![true]);
                player
            })
        });
        runtime.shutdown();
        assert_eq!(*observations.borrow(), vec![true, false]);
        drop(player);
    }

    type HostCalls = Vec<(String, Vec<WhiskerValue>)>;

    fn record_audio_mode_calls(mode: AudioMode) -> (Result<(), AudioModeError>, HostCalls) {
        let runtime = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
        let calls = Rc::new(RefCell::new(Vec::new()));
        let log = calls.clone();
        let host = ModuleHost::new(
            move |_, method, args, _, _| {
                log.borrow_mut().push((method.to_owned(), args.to_vec()));
                true
            },
            |_, _, _| {},
        );
        let result = runtime.enter(|| with_module_host(&host, || set_audio_mode(mode)));
        runtime.shutdown();
        let calls = calls.borrow().clone();
        (result, calls)
    }

    #[test]
    fn default_audio_mode_keeps_playback_without_mixing() {
        assert_eq!(
            AudioMode::default(),
            AudioMode {
                plays_in_silent_mode: true,
                interruption_mode: InterruptionMode::DoNotMix,
            }
        );
    }

    #[test]
    fn set_audio_mode_sends_both_settings() {
        let cases = [
            (false, InterruptionMode::MixWithOthers, "mixWithOthers"),
            (false, InterruptionMode::DoNotMix, "doNotMix"),
            (true, InterruptionMode::MixWithOthers, "mixWithOthers"),
            (true, InterruptionMode::DoNotMix, "doNotMix"),
            (true, InterruptionMode::DuckOthers, "duckOthers"),
        ];
        for (plays_in_silent_mode, interruption_mode, wire) in cases {
            let (result, calls) = record_audio_mode_calls(AudioMode {
                plays_in_silent_mode,
                interruption_mode,
            });
            assert_eq!(result, Ok(()));
            assert_eq!(
                calls,
                vec![(
                    "setAudioMode".to_owned(),
                    vec![
                        WhiskerValue::Bool(plays_in_silent_mode),
                        WhiskerValue::String(wire.to_owned()),
                    ]
                )]
            );
        }
    }

    #[test]
    fn set_audio_mode_rejects_ducking_in_silent_mode_before_the_host() {
        let mode = AudioMode {
            plays_in_silent_mode: false,
            interruption_mode: InterruptionMode::DuckOthers,
        };
        assert_eq!(mode.validate(), Err(AudioModeError::DuckOthersInSilentMode));
        let (result, calls) = record_audio_mode_calls(mode);
        assert_eq!(result, Err(AudioModeError::DuckOthersInSilentMode));
        assert!(calls.is_empty());
        assert_eq!(
            AudioModeError::DuckOthersInSilentMode.to_string(),
            "InterruptionMode::DuckOthers requires plays_in_silent_mode: true"
        );
    }
}
