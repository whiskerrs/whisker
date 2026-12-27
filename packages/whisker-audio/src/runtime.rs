use whisker::{ModuleError, ReadSignal, RwSignal};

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
#[whisker::data]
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

/// One audio player.
///
/// It lasts as long as the component that created it, and is `Copy`, so
/// closures can use it without cloning. To play on after the user leaves the
/// screen, create it in [`runtime_local!`](whisker::runtime_local), or keep it
/// with [`shared`](Self::shared).
///
/// ```ignore
/// let player = Player::new("https://example.com/clip.mp3")?;
/// player.play();
/// ```
///
/// Methods report nothing. Their effects appear in [`status`](Self::status).
#[whisker::module]
pub struct Player {
    status: RwSignal<PlaybackStatus>,
}

/// What each platform implements for [`Player`]. A test can install its own
/// implementation with `whisker::test::set_host`.
#[whisker::methods(Player)]
pub trait PlayerSpec {
    /// Creates a player for `source`, an `https://`, `http://` or `file://`
    /// URL, and starts loading it. An empty string loads nothing.
    ///
    /// Returns [`ModuleError::Unavailable`] on macOS, Windows and Linux.
    fn new(source: &str) -> Result<Self, ModuleError>;

    /// Starts or resumes playback. While the source still loads, playback
    /// starts once it can.
    fn play(&self);

    /// Pauses at the current position.
    fn pause(&self);

    /// Pauses and goes back to the start. The source stays loaded.
    fn stop(&self);

    /// Goes to a position in seconds from the start, limited to the length of
    /// the source. Does not start or pause playback.
    fn seek_to(&self, position_seconds: f64);

    /// Replaces the source, even when it is the same one again.
    ///
    /// The status is reset until the new source has loaded. An empty string
    /// only releases the current source.
    fn set_source(&self, source: &str);

    /// Sets the volume from `0.0` to `1.0`. Other values are limited to that
    /// range.
    fn set_volume(&self, value: f64);

    /// Whether playback starts again from the beginning when it reaches the
    /// end.
    fn set_loop(&self, looping: bool);
}

#[whisker::handlers]
impl Player {
    fn on_status(&self, status: PlaybackStatus) {
        self.status.set(status);
    }
}

impl Player {
    /// The state of playback. It changes on every transition, and about every
    /// 200 ms while playing.
    pub fn status(&self) -> ReadSignal<PlaybackStatus> {
        self.status.read_only()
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
#[whisker::data]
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
/// let tap = Player::new("https://example.com/tap.wav")?;
/// tap.play();
/// ```
///
/// # Errors
///
/// Returns the [`AudioModeError`] from [`AudioMode::validate`].
///
/// # Panics
///
/// Panics outside the UI thread.
pub fn set_audio_mode(mode: AudioMode) -> Result<(), AudioModeError> {
    mode.validate()?;
    if let Some(session) = SESSION.with(|session| *session) {
        session.set_mode(mode.plays_in_silent_mode, mode.interruption_mode);
    }
    Ok(())
}

#[whisker::module]
struct AudioSession {}

#[whisker::methods(AudioSession)]
trait AudioSessionSpec {
    fn new() -> Result<Self, ModuleError>;
    fn set_mode(&self, plays_in_silent_mode: bool, interruption_mode: InterruptionMode);
}

whisker::runtime_local! {
    static SESSION: Option<AudioSession> = match AudioSession::new() {
        Ok(session) => Some(session),
        Err(ModuleError::Unavailable) => None,
        Err(error) => panic!("the audio session could not be created: {error}"),
    };
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use whisker::test::{set_host, settled};
    use whisker::{Handlers, ModuleContext, Owner};

    use super::*;

    struct Speaker {
        handlers: Handlers<Player>,
        calls: RefCell<Vec<String>>,
    }

    impl Speaker {
        fn log(&self, call: impl Into<String>) {
            self.calls.borrow_mut().push(call.into());
        }
    }

    impl PlayerSpec for Speaker {
        fn new(context: ModuleContext<Player>, source: &str) -> Result<Self, ModuleError> {
            Ok(Self {
                handlers: context.handlers,
                calls: RefCell::new(vec![format!("new {source}")]),
            })
        }

        fn play(&self) {
            self.log("play");
            self.handlers.on_status(PlaybackStatus {
                position: 12.0,
                is_playing: true,
                ..PlaybackStatus::default()
            });
        }

        fn pause(&self) {
            self.log("pause");
        }

        fn stop(&self) {
            self.log("stop");
        }

        fn seek_to(&self, position_seconds: f64) {
            self.log(format!("seek {position_seconds}"));
        }

        fn set_source(&self, source: &str) {
            self.log(format!("source {source}"));
        }

        fn set_volume(&self, value: f64) {
            self.log(format!("volume {value}"));
        }

        fn set_loop(&self, looping: bool) {
            self.log(format!("loop {looping}"));
        }
    }

    #[whisker::test]
    async fn the_status_follows_the_player_until_its_component_is_gone() {
        let speakers = set_host::<Player, Speaker>();
        let screen = Owner::new(None);
        let player = screen.with(|| Player::new("a.mp3")).unwrap();
        let status = player.status();
        assert_eq!(status.get(), PlaybackStatus::default());
        player.play();
        settled().await;
        assert!(status.get().is_playing);
        assert_eq!(status.get().position, 12.0);
        player.seek_to(1.5);
        assert_eq!(
            *speakers.alive()[0].calls.borrow(),
            ["new a.mp3", "play", "seek 1.5"]
        );
        screen.dispose();
        settled().await;
        assert!(speakers.alive().is_empty());
        // A closure can outlive the screen.
        player.play();
    }

    #[whisker::test]
    async fn a_shared_player_goes_on_after_its_component_is_gone() {
        let speakers = set_host::<Player, Speaker>();
        let screen = Owner::new(None);
        let shared = screen.with(|| Player::new("a.mp3")).unwrap().shared();
        screen.dispose();
        settled().await;
        let player = shared.get();
        player.play();
        settled().await;
        assert_eq!(player.status().get().position, 12.0);
        assert_eq!(speakers.alive().len(), 1);
    }

    #[whisker::test]
    async fn without_an_implementation_a_player_is_unavailable() {
        assert_eq!(Player::new("a.mp3").err(), Some(ModuleError::Unavailable));
        assert_eq!(set_audio_mode(AudioMode::default()), Ok(()));
    }

    struct Session(RefCell<Vec<(bool, InterruptionMode)>>);

    impl AudioSessionSpec for Session {
        fn new(_: ModuleContext<AudioSession>) -> Result<Self, ModuleError> {
            Ok(Self(RefCell::default()))
        }

        fn set_mode(&self, plays_in_silent_mode: bool, interruption_mode: InterruptionMode) {
            self.0
                .borrow_mut()
                .push((plays_in_silent_mode, interruption_mode));
        }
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

    #[whisker::test]
    async fn set_audio_mode_sends_both_settings() {
        let sessions = set_host::<AudioSession, Session>();
        let modes = [
            (false, InterruptionMode::MixWithOthers),
            (false, InterruptionMode::DoNotMix),
            (true, InterruptionMode::MixWithOthers),
            (true, InterruptionMode::DoNotMix),
            (true, InterruptionMode::DuckOthers),
        ];
        for (plays_in_silent_mode, interruption_mode) in modes {
            let mode = AudioMode {
                plays_in_silent_mode,
                interruption_mode,
            };
            assert_eq!(set_audio_mode(mode), Ok(()));
        }
        assert_eq!(*sessions.alive()[0].0.borrow(), modes);
    }

    #[whisker::test]
    async fn set_audio_mode_rejects_ducking_in_silent_mode_before_the_host() {
        let sessions = set_host::<AudioSession, Session>();
        let mode = AudioMode {
            plays_in_silent_mode: false,
            interruption_mode: InterruptionMode::DuckOthers,
        };
        assert_eq!(mode.validate(), Err(AudioModeError::DuckOthersInSilentMode));
        assert_eq!(
            set_audio_mode(mode),
            Err(AudioModeError::DuckOthersInSilentMode)
        );
        assert!(sessions.alive().is_empty());
        assert_eq!(
            AudioModeError::DuckOthersInSilentMode.to_string(),
            "InterruptionMode::DuckOthers requires plays_in_silent_mode: true"
        );
    }
}
