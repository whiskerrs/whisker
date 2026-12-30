//! The plugin that lets the app record, and play in the background.
//!
//! ```ignore
//! use whisker_audio::WhiskerAudio;
//!
//! app.plugin::<WhiskerAudio>(|audio| {
//!     audio
//!         .microphone_permission("Record audio clips for podcasts.")
//!         .record_audio_android(true)
//!         .enable_background_playback(true);
//! });
//! ```
//!
//! Without options it changes nothing.

use serde::{Deserialize, Serialize};
use std::path::Path;
use whisker_plugin::{
    Plugin,
    project::{Project, PropertyListValue},
};

/// Typed config the user spells in `whisker.rs` via
/// `app.plugin::<WhiskerAudio>(|c| …)`.
#[derive(Default, Serialize, Deserialize)]
pub struct WhiskerAudioConfig {
    /// `NSMicrophoneUsageDescription` text. `None` → don't add
    /// the key; iOS will deny `AVAudioSession` recording attempts
    /// at runtime if the user app actually tries to record.
    #[serde(default)]
    pub microphone_permission: Option<String>,
    /// When true, append `android.permission.RECORD_AUDIO` to the
    /// generated `AndroidManifest.xml`. Required for any Android
    /// audio capture API path. Default: `false`.
    #[serde(default)]
    pub record_audio_android: bool,
    /// When true, advertise audio recording in
    /// `Info.plist.UIBackgroundModes`. Default: `false`.
    #[serde(default)]
    pub enable_background_recording: bool,
    /// When true, advertise audio playback in
    /// `Info.plist.UIBackgroundModes`. Default: `false`.
    #[serde(default)]
    pub enable_background_playback: bool,
}

impl WhiskerAudioConfig {
    /// Fluent setter for [`Self::microphone_permission`].
    pub fn microphone_permission(&mut self, description: impl Into<String>) -> &mut Self {
        self.microphone_permission = Some(description.into());
        self
    }
    /// Fluent setter for [`Self::record_audio_android`].
    pub fn record_audio_android(&mut self, enabled: bool) -> &mut Self {
        self.record_audio_android = enabled;
        self
    }
    /// Fluent setter for [`Self::enable_background_recording`].
    pub fn enable_background_recording(&mut self, enabled: bool) -> &mut Self {
        self.enable_background_recording = enabled;
        self
    }
    /// Fluent setter for [`Self::enable_background_playback`].
    pub fn enable_background_playback(&mut self, enabled: bool) -> &mut Self {
        self.enable_background_playback = enabled;
        self
    }
}

/// The plugin. [`WhiskerAudioConfig`] has its options.
pub struct WhiskerAudio;

impl Plugin for WhiskerAudio {
    const NAME: &'static str = "whisker-audio";
    type Config = WhiskerAudioConfig;

    fn apply(
        &self,
        project: &mut Project,
        _app_dir: &Path,
        cfg: &WhiskerAudioConfig,
    ) -> anyhow::Result<()> {
        match project {
            Project::Ios(ios) => {
                let info = &mut ios.app.info_plist;
                if let Some(description) = &cfg.microphone_permission {
                    info.insert(
                        "NSMicrophoneUsageDescription".into(),
                        PropertyListValue::String(description.clone()),
                    );
                }
                if cfg.enable_background_recording || cfg.enable_background_playback {
                    let modes = info
                        .entry("UIBackgroundModes".into())
                        .or_insert_with(|| PropertyListValue::Array(Vec::new()));
                    let PropertyListValue::Array(modes) = modes else {
                        anyhow::bail!("UIBackgroundModes is not an array");
                    };
                    let audio = PropertyListValue::String("audio".into());
                    if !modes.contains(&audio) {
                        modes.push(audio);
                    }
                }
            }
            Project::Android(android) if cfg.record_audio_android => {
                android.app.manifest.element(
                    "uses-permission",
                    &[("android:name", "android.permission.RECORD_AUDIO")],
                );
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn ios() -> Project {
        serde_json::from_str(include_str!(
            "../../../crates/whisker-plugin/src/project/fixtures/ios.json"
        ))
        .unwrap()
    }

    fn android() -> Project {
        serde_json::from_str(include_str!(
            "../../../crates/whisker-plugin/src/project/fixtures/android.json"
        ))
        .unwrap()
    }

    fn info_plist(
        before: BTreeMap<String, PropertyListValue>,
        cfg: &WhiskerAudioConfig,
    ) -> BTreeMap<String, PropertyListValue> {
        let mut project = ios();
        if let Project::Ios(ios) = &mut project {
            ios.app.info_plist = before;
        }
        WhiskerAudio
            .apply(&mut project, Path::new("."), cfg)
            .unwrap();
        let Project::Ios(ios) = project else {
            unreachable!()
        };
        ios.app.info_plist
    }

    fn modes(names: &[&str]) -> PropertyListValue {
        PropertyListValue::Array(
            names
                .iter()
                .map(|name| PropertyListValue::String((*name).into()))
                .collect(),
        )
    }

    #[test]
    fn without_options_nothing_changes() {
        let cfg = WhiskerAudioConfig::default();
        assert!(info_plist(BTreeMap::new(), &cfg).is_empty());
        let mut project = android();
        WhiskerAudio
            .apply(&mut project, Path::new("."), &cfg)
            .unwrap();
        assert_eq!(project, android());
    }

    #[test]
    fn the_microphone_description_is_in_the_info_plist() {
        let mut cfg = WhiskerAudioConfig::default();
        cfg.microphone_permission("Record audio clips.");
        assert_eq!(
            info_plist(BTreeMap::new(), &cfg)["NSMicrophoneUsageDescription"],
            PropertyListValue::String("Record audio clips.".into()),
        );
    }

    #[test]
    fn the_audio_background_mode_joins_the_others_once() {
        for (recording, playback) in [(true, false), (false, true), (true, true)] {
            let mut cfg = WhiskerAudioConfig::default();
            cfg.enable_background_recording(recording)
                .enable_background_playback(playback);
            let info = info_plist(BTreeMap::new(), &cfg);
            assert_eq!(info["UIBackgroundModes"], modes(&["audio"]));
            let others = [("UIBackgroundModes".into(), modes(&["fetch"]))].into();
            let info = info_plist(others, &cfg);
            assert_eq!(info["UIBackgroundModes"], modes(&["fetch", "audio"]));
            assert_eq!(info_plist(info.clone(), &cfg), info);
        }
    }

    #[test]
    fn android_declares_the_permission_once() {
        let mut cfg = WhiskerAudioConfig::default();
        cfg.record_audio_android(true);
        let mut project = android();
        for _ in 0..2 {
            WhiskerAudio
                .apply(&mut project, Path::new("."), &cfg)
                .unwrap();
        }
        let Project::Android(android) = project else {
            unreachable!()
        };
        let manifest = format!("{:?}", android.app.manifest);
        assert_eq!(manifest.matches("permission.RECORD_AUDIO").count(), 1);
    }
}
