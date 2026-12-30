//! Application metadata and plugin configuration types.
//!
//! [`Config`] provides the builder used by `whisker_cng::run` in `whisker.rs`.
//! This crate contains configuration data; project generation belongs to
//! `whisker-cng`.

mod plugins;
pub mod store;

pub use plugins::{PluginConfigs, ProjectEdit};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use whisker_plugin::Plugin;
pub use whisker_plugin::{
    FileEntry,
    project::{self, Project},
};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Config {
    pub name: Option<String>,
    pub bundle_id: Option<String>,
    pub version: Option<String>,
    pub build_number: Option<u32>,
    /// Static application background written into generated Host startup
    /// metadata. This is visible before Rust renders its first frame and
    /// behind transparent Whisker content; it is distinct from the CSS
    /// `background_color` painted by an Element.
    ///
    /// Values use the `#RRGGBB` form. CNG validates the value before writing
    /// platform projects. When omitted, generated Hosts use `#FFFFFF`.
    #[serde(default)]
    pub background: Option<String>,
    /// Custom URL schemes for incoming deep links (e.g. `"giga"`).
    /// Currently only wired into Android's manifest; iOS's
    /// `ASWebAuthenticationSession` doesn't need one registered.
    ///
    /// A list, not one scheme: an app that signs into several OAuth
    /// providers routinely needs one per provider, because some issuers
    /// dictate the redirect's scheme (Google's "iOS" client type
    /// requires the reversed-client-ID form) while others take the
    /// app's own.
    #[serde(default)]
    pub url_schemes: Vec<String>,
    /// Orientations the app supports on iOS and Android. Empty (the
    /// default) means every orientation the platform allows — see
    /// [`Config::orientations`].
    #[serde(default)]
    pub orientations: Vec<Orientation>,
    pub ios: IosConfig,
    pub android: AndroidConfig,
    #[serde(default)]
    pub web: WebConfig,
    /// What [`plugin`](Self::plugin) and [`project`](Self::project) were called with.
    #[serde(default)]
    pub plugins: PluginConfigs,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct WebConfig {
    /// URL path under which the Web app is served; defaults to `/`.
    pub base_path: Option<String>,
    /// SVG, PNG, or ICO favicon path relative to the application directory.
    pub favicon: Option<PathBuf>,
}

impl WebConfig {
    pub fn base_path(&mut self, path: impl Into<String>) -> &mut Self {
        self.base_path = Some(path.into());
        self
    }

    pub fn favicon(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.favicon = Some(path.into());
        self
    }
}

impl Config {
    pub fn name(&mut self, name: impl Into<String>) -> &mut Self {
        self.name = Some(name.into());
        self
    }

    pub fn bundle_id(&mut self, id: impl Into<String>) -> &mut Self {
        self.bundle_id = Some(id.into());
        self
    }

    pub fn version(&mut self, v: impl Into<String>) -> &mut Self {
        self.version = Some(v.into());
        self
    }

    pub fn build_number(&mut self, n: u32) -> &mut Self {
        self.build_number = Some(n);
        self
    }

    /// Set the generated Host's static application background (`#RRGGBB`).
    ///
    /// This is not a CSS declaration. Use Element `background_color` for
    /// backgrounds that change after the Whisker runtime starts.
    pub fn background(&mut self, color: impl Into<String>) -> &mut Self {
        self.background = Some(color.into());
        self
    }

    /// Claim a custom URL scheme for incoming deep links. Call it once
    /// per scheme — each call adds one. See [`Self::url_schemes`]'s
    /// field doc for why an app may need several.
    pub fn url_scheme(&mut self, s: impl Into<String>) -> &mut Self {
        let scheme = s.into();
        if !self.url_schemes.contains(&scheme) {
            self.url_schemes.push(scheme);
        }
        self
    }

    /// Restrict the orientations the app supports on iOS and Android.
    ///
    /// On iOS a restricted set also declares `UIRequiresFullScreen`, the
    /// only way Apple accepts fewer than four orientations from an
    /// iPad-capable app. On Android it sets `android:screenOrientation`,
    /// which Android 16 ignores on displays 600dp or wider.
    pub fn orientations(&mut self, o: impl IntoIterator<Item = Orientation>) -> &mut Self {
        self.orientations = o.into_iter().collect();
        self
    }

    pub fn ios(&mut self, f: impl FnOnce(&mut IosConfig)) -> &mut Self {
        f(&mut self.ios);
        self
    }

    pub fn android(&mut self, f: impl FnOnce(&mut AndroidConfig)) -> &mut Self {
        f(&mut self.android);
        self
    }

    pub fn web(&mut self, f: impl FnOnce(&mut WebConfig)) -> &mut Self {
        f(&mut self.web);
        self
    }

    /// Set the options of a plugin.
    ///
    /// The plugins named here run in the order of the calls, after the plugins that
    /// `whisker.rs` does not name. A second call for the same plugin replaces the first
    /// and moves the plugin to the end.
    ///
    /// Panics if the options cannot be written as JSON.
    pub fn plugin<P: Plugin>(&mut self, configure: impl FnOnce(&mut P::Config)) -> &mut Self {
        let mut config = P::Config::default();
        configure(&mut config);
        let json = serde_json::to_value(&config)
            .unwrap_or_else(|e| panic!("options of plugin `{}`: {e}", P::NAME));
        self.plugins.insert(P::NAME, json);
        self
    }

    /// Edit the generated projects without a plugin.
    ///
    /// `edit` runs once for each generated platform, in the order of the calls to this
    /// function and to [`plugin`](Self::plugin). It sees the edits of everything before it.
    ///
    /// ```
    /// use whisker_config::{Config, Project, project::PropertyListValue};
    ///
    /// fn configure(app: &mut Config) {
    ///     app.project(|project| {
    ///         if let Project::Ios(ios) = project {
    ///             ios.app.info_plist.insert(
    ///                 "NSCameraUsageDescription".into(),
    ///                 PropertyListValue::String("Scans receipts.".into()),
    ///             );
    ///         }
    ///         Ok(())
    ///     });
    /// }
    /// ```
    pub fn project(
        &mut self,
        edit: impl Fn(&mut Project) -> anyhow::Result<()> + 'static,
    ) -> &mut Self {
        self.plugins.push_edit(ProjectEdit::new(edit));
        self
    }
}

/// A screen orientation the app declares support for.
///
/// Landscape sides follow UIKit's `UIInterfaceOrientation`: `LandscapeLeft`
/// has the bottom of the device on the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    Portrait,
    PortraitUpsideDown,
    LandscapeLeft,
    LandscapeRight,
}

impl Orientation {
    /// The `UIInterfaceOrientation*` string the plist key expects.
    pub fn plist_value(self) -> &'static str {
        match self {
            Orientation::Portrait => "UIInterfaceOrientationPortrait",
            Orientation::PortraitUpsideDown => "UIInterfaceOrientationPortraitUpsideDown",
            Orientation::LandscapeLeft => "UIInterfaceOrientationLandscapeLeft",
            Orientation::LandscapeRight => "UIInterfaceOrientationLandscapeRight",
        }
    }

    /// The `android:screenOrientation` value for a supported set, or `None`
    /// for an empty set. Android has no value for an arbitrary mix of a
    /// portrait and a landscape side, so those become `user`.
    pub fn android_screen_orientation(set: &[Orientation]) -> Option<&'static str> {
        use Orientation::*;
        let has = |o| set.contains(&o);
        let portrait = (has(Portrait), has(PortraitUpsideDown));
        let landscape = (has(LandscapeLeft), has(LandscapeRight));
        Some(match (portrait, landscape) {
            ((false, false), (false, false)) => return None,
            ((true, false), (false, false)) => "portrait",
            ((false, true), (false, false)) => "reversePortrait",
            ((true, true), (false, false)) => "userPortrait",
            ((false, false), (false, true)) => "landscape",
            ((false, false), (true, false)) => "reverseLandscape",
            ((false, false), (true, true)) => "userLandscape",
            ((true, true), (true, true)) => "fullUser",
            _ => "user",
        })
    }

    /// Every orientation — the default, and the only set App Store
    /// validation accepts from an iPad-capable app that doesn't also
    /// declare `UIRequiresFullScreen`.
    pub fn all() -> Vec<Orientation> {
        vec![
            Orientation::Portrait,
            Orientation::PortraitUpsideDown,
            Orientation::LandscapeLeft,
            Orientation::LandscapeRight,
        ]
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct IosConfig {
    /// CFBundleIdentifier of the iOS app. Used by `xcrun simctl
    /// install / terminate / launch` and as the right-hand side of
    /// the `am start -n` style component string. Falls back to the
    /// top-level [`Config::bundle_id`] if unset (since iOS and
    /// Android often share a bundle id but not always).
    pub bundle_id: Option<String>,
    /// Xcode scheme + the `<scheme>.app` filename xcodebuild
    /// produces. With XcodeGen-generated projects these always
    /// match the project name.
    pub scheme: Option<String>,
    pub deployment_target: Option<String>,
    /// iOS-only override of [`Config::orientations`]; non-empty wins.
    #[serde(default)]
    pub orientations: Vec<Orientation>,
    /// Devices the app runs on natively. Empty (the default) means iPhone
    /// and iPad — see [`IosConfig::devices`].
    #[serde(default)]
    pub devices: Vec<IosDevice>,
}

impl IosConfig {
    pub fn bundle_id(&mut self, id: impl Into<String>) -> &mut Self {
        self.bundle_id = Some(id.into());
        self
    }

    pub fn scheme(&mut self, s: impl Into<String>) -> &mut Self {
        self.scheme = Some(s.into());
        self
    }

    pub fn deployment_target(&mut self, t: impl Into<String>) -> &mut Self {
        self.deployment_target = Some(t.into());
        self
    }

    #[deprecated(note = "use `Config::orientations`, which covers iOS and Android")]
    pub fn orientations(&mut self, o: impl IntoIterator<Item = Orientation>) -> &mut Self {
        self.orientations = o.into_iter().collect();
        self
    }

    /// Restrict the devices the app runs on natively (`TARGETED_DEVICE_FAMILY`).
    ///
    /// The App Store still offers an iPhone-only app on iPad, where it runs
    /// scaled in compatibility mode.
    pub fn devices(&mut self, d: impl IntoIterator<Item = IosDevice>) -> &mut Self {
        self.devices = d.into_iter().collect();
        self
    }
}

/// An Apple device family an iOS app can run on natively.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IosDevice {
    Iphone,
    Ipad,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AndroidConfig {
    pub package: Option<String>,
    pub min_sdk: Option<u32>,
    pub target_sdk: Option<u32>,
    /// Android `applicationId` (= JVM package the launcher invokes).
    /// Used as the left side of `am start -n <id>/<launcher>`.
    /// Distinct from `package` (the Kotlin/Java package the manifest
    /// declares for `R.java` lookups), which is purely a build-time
    /// convention.
    pub application_id: Option<String>,
    /// Launcher activity class name, with a leading dot. `am start
    /// -n` expands `.MainActivity` against `application_id`.
    /// Defaults to `.MainActivity` if unset.
    pub launcher_activity: Option<String>,
}

impl AndroidConfig {
    pub fn package(&mut self, p: impl Into<String>) -> &mut Self {
        self.package = Some(p.into());
        self
    }

    pub fn min_sdk(&mut self, v: u32) -> &mut Self {
        self.min_sdk = Some(v);
        self
    }

    pub fn target_sdk(&mut self, v: u32) -> &mut Self {
        self.target_sdk = Some(v);
        self
    }

    pub fn application_id(&mut self, id: impl Into<String>) -> &mut Self {
        self.application_id = Some(id.into());
        self
    }

    pub fn launcher_activity(&mut self, a: impl Into<String>) -> &mut Self {
        self.launcher_activity = Some(a.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[derive(Default, Serialize, Deserialize)]
    struct PermissionsConfig {
        camera_reason: Option<String>,
        permissions: Vec<String>,
    }

    impl PermissionsConfig {
        fn camera_reason(&mut self, r: impl Into<String>) -> &mut Self {
            self.camera_reason = Some(r.into());
            self
        }
        fn add(&mut self, p: impl Into<String>) -> &mut Self {
            self.permissions.push(p.into());
            self
        }
    }

    struct Permissions;
    impl Plugin for Permissions {
        const NAME: &'static str = "whisker-permissions";
        type Config = PermissionsConfig;
        fn apply(&self, _: &mut Project, _: &Path, _: &PermissionsConfig) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[derive(Default, Serialize, Deserialize)]
    struct FirebaseConfig {
        google_service_path: Option<String>,
    }

    impl FirebaseConfig {
        fn google_service_path(&mut self, p: impl Into<String>) -> &mut Self {
            self.google_service_path = Some(p.into());
            self
        }
    }

    struct Firebase;
    impl Plugin for Firebase {
        const NAME: &'static str = "whisker-firebase";
        type Config = FirebaseConfig;
        fn apply(&self, _: &mut Project, _: &Path, _: &FirebaseConfig) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn plugin_call_stores_serialized_config_keyed_by_name() {
        let mut app = Config::default();
        app.plugin::<Firebase>(|c| {
            c.google_service_path("ios/GoogleService-Info.plist");
        });

        assert_eq!(app.plugins.names().count(), 1);
        let v = app
            .plugins
            .get("whisker-firebase")
            .expect("entry keyed by Plugin::NAME");
        assert_eq!(
            v.get("google_service_path").and_then(|x| x.as_str()),
            Some("ios/GoogleService-Info.plist"),
        );
    }

    #[test]
    fn plugin_default_config_round_trips() {
        let mut app = Config::default();
        app.plugin::<Firebase>(|_| {});
        let v = app.plugins.get("whisker-firebase").unwrap();
        assert!(v.is_object());
        assert!(v.get("google_service_path").unwrap().is_null());
    }

    #[test]
    fn plugin_call_replaces_prior_entry_for_same_type() {
        let mut app = Config::default();
        app.plugin::<Firebase>(|c| {
            c.google_service_path("old.plist");
        });
        app.plugin::<Firebase>(|c| {
            c.google_service_path("new.plist");
        });

        assert_eq!(app.plugins.names().count(), 1);
        assert_eq!(
            app.plugins.get("whisker-firebase").unwrap()["google_service_path"],
            "new.plist",
        );
    }

    #[test]
    fn multiple_distinct_plugins_coexist() {
        let mut app = Config::default();
        app.plugin::<Firebase>(|c| {
            c.google_service_path("ios/GoogleService-Info.plist");
        });
        app.plugin::<Permissions>(|c| {
            c.camera_reason("Take photos for the app")
                .add("android.permission.CAMERA");
        });

        let names: Vec<_> = app.plugins.names().collect();
        assert_eq!(names, vec!["whisker-firebase", "whisker-permissions"]);
        assert_eq!(
            app.plugins.get("whisker-permissions").unwrap()["permissions"][0],
            "android.permission.CAMERA",
        );
    }

    #[test]
    fn appconfig_round_trips_through_json_with_plugins_field() {
        let mut app = Config::default();
        app.name("Demo");
        app.plugin::<Firebase>(|c| {
            c.google_service_path("ios/GoogleService-Info.plist");
        });

        let json = serde_json::to_string(&app).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.name.as_deref(), Some("Demo"));
        assert!(back.plugins.get("whisker-firebase").is_some());
    }

    #[test]
    fn background_is_static_app_config_and_round_trips() {
        let mut app = Config::default();
        app.background("#101018");

        let json = serde_json::to_string(&app).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();

        assert_eq!(back.background.as_deref(), Some("#101018"));
    }

    #[test]
    fn appconfig_deserializes_without_plugins_field() {
        // `#[serde(default)]` keeps a dev-server readable by a probe
        // binary predating the `plugins` field.
        let json = r#"{"name":"OldApp","ios":{},"android":{}}"#;
        let back: Config = serde_json::from_str(json).unwrap();
        assert_eq!(back.name.as_deref(), Some("OldApp"));
        assert_eq!(back.plugins.names().count(), 0);
    }

    #[test]
    fn android_screen_orientation_covers_each_set() {
        use Orientation::*;
        let map = Orientation::android_screen_orientation;
        assert_eq!(map(&[]), None);
        assert_eq!(map(&[Portrait]), Some("portrait"));
        assert_eq!(map(&[PortraitUpsideDown]), Some("reversePortrait"));
        assert_eq!(map(&[Portrait, PortraitUpsideDown]), Some("userPortrait"));
        assert_eq!(map(&[LandscapeRight]), Some("landscape"));
        assert_eq!(map(&[LandscapeLeft]), Some("reverseLandscape"));
        assert_eq!(map(&[LandscapeLeft, LandscapeRight]), Some("userLandscape"));
        assert_eq!(map(&Orientation::all()), Some("fullUser"));
        assert_eq!(
            map(&[Portrait, LandscapeLeft, LandscapeRight]),
            Some("user")
        );
    }

    #[test]
    fn url_scheme_accumulates_and_dedupes() {
        let mut c = Config::default();
        c.url_scheme("giga")
            .url_scheme("com.googleusercontent.apps.123")
            .url_scheme("giga");
        assert_eq!(
            c.url_schemes,
            vec![
                "giga".to_string(),
                "com.googleusercontent.apps.123".to_string()
            ]
        );
    }
}
