//! Whisker plugin + config for the splash screen.
//!
//! [`WhiskerSplashScreenConfig`] is the `whisker.rs` builder (image /
//! background / resize / dark variant). [`WhiskerSplashScreen`]'s
//! [`Plugin::apply`] turns it into the native launch screen.
//!
//! **Android** (Android 12 `SplashScreen` API): sets the app theme to a
//! generated splash theme and emits the theme + icon drawable.
//!
//! **iOS** (`UILaunchScreen`, iOS 14+): replaces the launch storyboard with
//! the `UILaunchScreen` Info.plist dict (background color + centered image)
//! and emits the matching `.colorset` / `.imageset` under `Assets.xcassets`. The image
//! is emitted `@3x`, so `image_width` isn't honored exactly yet (needs
//! image resizing — a follow-up).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use whisker_plugin::{FileEntry, Plugin, project::*};

/// How the splash image is scaled, matching `expo-splash-screen`'s
/// `resizeMode`. (Android 12's animated-icon slot always centers +
/// fits; this is carried for the iOS launch screen + future parity.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizeMode {
    /// Fit the whole image, preserving aspect ratio. The default.
    #[default]
    Contain,
    /// Fill the screen, cropping overflow.
    Cover,
    /// Native size (iOS falls back to `Contain`, matching Expo).
    Native,
}

/// Dark-mode overrides for the splash. Unset fields fall back to light.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SplashDarkConfig {
    #[serde(default)]
    pub image: Option<PathBuf>,
    #[serde(default)]
    pub background_color: Option<String>,
}

impl SplashDarkConfig {
    /// Dark-mode splash image (path relative to the app crate root).
    pub fn image(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.image = Some(path.into());
        self
    }

    /// Dark-mode background color (e.g. `"#000000"`).
    pub fn background_color(&mut self, color: impl Into<String>) -> &mut Self {
        self.background_color = Some(color.into());
        self
    }
}

/// The `whisker.rs` splash-screen config. Mirrors `expo-splash-screen`'s
/// plugin props.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WhiskerSplashScreenConfig {
    /// Centered splash image (path relative to the app crate root).
    #[serde(default)]
    pub image: Option<PathBuf>,
    /// Displayed image width in dp. `None` → the platform default.
    #[serde(default)]
    pub image_width: Option<u32>,
    /// How the image is scaled.
    #[serde(default)]
    pub resize_mode: ResizeMode,
    /// Background color behind the image (e.g. `"#ffffff"`). `None` →
    /// white.
    #[serde(default)]
    pub background_color: Option<String>,
    /// Optional dark-mode overrides.
    #[serde(default)]
    pub dark: Option<SplashDarkConfig>,
}

impl WhiskerSplashScreenConfig {
    /// Centered splash image (path relative to the app crate root).
    pub fn image(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.image = Some(path.into());
        self
    }

    /// Displayed image width in dp.
    pub fn image_width(&mut self, width: u32) -> &mut Self {
        self.image_width = Some(width);
        self
    }

    /// How the image is scaled (see [`ResizeMode`]).
    pub fn resize_mode(&mut self, mode: ResizeMode) -> &mut Self {
        self.resize_mode = mode;
        self
    }

    /// Background color behind the image (e.g. `"#ffffff"`).
    pub fn background_color(&mut self, color: impl Into<String>) -> &mut Self {
        self.background_color = Some(color.into());
        self
    }

    /// Configure dark-mode overrides.
    pub fn dark(&mut self, f: impl FnOnce(&mut SplashDarkConfig)) -> &mut Self {
        let mut dark = self.dark.take().unwrap_or_default();
        f(&mut dark);
        self.dark = Some(dark);
        self
    }

    /// Background color, defaulting to white.
    fn bg(&self) -> &str {
        self.background_color.as_deref().unwrap_or("#ffffff")
    }
}

/// The plugin the Whisker engine drives, and the config-plugin marker.
pub struct WhiskerSplashScreen;

const ANDROID_THEME: &str = "@style/Theme.Whisker.Splash";
const ANDROID_BG_COLOR: &str = "whisker_splash_background";
const ANDROID_ICON: &str = "whisker_splash_icon";
/// The app's normal theme, restored after the splash (`postSplashScreenTheme`).
/// Must match the manifest template's default.
const ANDROID_POST_THEME: &str = "@style/Theme.Whisker";

impl Plugin for WhiskerSplashScreen {
    const NAME: &'static str = "whisker-splash-screen";
    type Config = WhiskerSplashScreenConfig;

    fn apply(&self, project: &mut Project, app_dir: &Path, cfg: &Self::Config) -> Result<()> {
        match project {
            Project::Android(android) => apply_android(android, cfg, read_image(app_dir, cfg)?),
            Project::Ios(ios) => apply_ios(ios, cfg, read_image(app_dir, cfg)?),
            _ => Ok(()),
        }
    }
}

fn read_image(app_dir: &Path, cfg: &WhiskerSplashScreenConfig) -> Result<Option<Vec<u8>>> {
    let Some(relative) = &cfg.image else {
        return Ok(None);
    };
    let path = app_dir.join(relative);
    std::fs::read(&path)
        .map(Some)
        .with_context(|| format!("read splash image {}", path.display()))
}

fn add(files: &mut ProjectFiles, path: &str, entry: FileEntry) -> Result<()> {
    files.insert(ProjectPath::new(path)?, ProjectFile::Generated { entry });
    Ok(())
}

/// Point the app theme at a generated splash theme, and emit it and the icon drawable.
fn apply_android(
    android: &mut AndroidProject,
    cfg: &WhiskerSplashScreenConfig,
    image: Option<Vec<u8>>,
) -> Result<()> {
    let application = android.app.manifest.element("application", &[]);
    application
        .attributes
        .insert("android:theme".into(), ANDROID_THEME.into());

    let icon_item = if image.is_some() {
        format!(
            "\n        <item name=\"windowSplashScreenAnimatedIcon\">@drawable/{ANDROID_ICON}</item>"
        )
    } else {
        String::new()
    };
    let styles = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <resources>\n\
         \x20   <color name=\"{ANDROID_BG_COLOR}\">{bg}</color>\n\
         \x20   <style name=\"Theme.Whisker.Splash\" parent=\"Theme.SplashScreen\">\n\
         \x20       <item name=\"windowSplashScreenBackground\">@color/{ANDROID_BG_COLOR}</item>{icon_item}\n\
         \x20       <item name=\"postSplashScreenTheme\">{ANDROID_POST_THEME}</item>\n\
         \x20   </style>\n\
         </resources>\n",
        bg = cfg.bg(),
    );
    add(
        &mut android.files,
        "app/src/main/res/values/whisker_splash.xml",
        FileEntry::text(styles),
    )?;
    // `-nodpi` so the system scales the one bitmap into the icon slot.
    if let Some(bytes) = image {
        add(
            &mut android.files,
            &format!("app/src/main/res/drawable-nodpi/{ANDROID_ICON}.png"),
            FileEntry::binary(&bytes),
        )?;
    }
    Ok(())
}

const IOS_IMAGE_NAME: &str = "WhiskerSplashLogo";
const IOS_COLOR_NAME: &str = "WhiskerSplashBackground";

/// Generate the iOS launch screen: a `UILaunchScreen` Info.plist dict
/// referencing an asset-catalog color (+ image), and the matching
/// `.colorset` / `.imageset` under the existing `Assets.xcassets`.
///
/// `UILaunchScreen` shows the image at its natural point size; the
/// image is emitted at `@3x`, so `image_width` is not yet honored
/// exactly (that needs image resizing — a follow-up). iOS 14+.
fn apply_ios(
    ios: &mut AppleProject,
    cfg: &WhiskerSplashScreenConfig,
    image: Option<Vec<u8>>,
) -> Result<()> {
    let catalog = "Resources/Assets.xcassets";
    let (r, g, b) = parse_hex_rgb(cfg.bg());
    add(
        &mut ios.files,
        &format!("{catalog}/{IOS_COLOR_NAME}.colorset/Contents.json"),
        FileEntry::text(colorset_json(r, g, b)),
    )?;
    let mut launch = BTreeMap::from([
        (
            "UIColorName".into(),
            PropertyListValue::String(IOS_COLOR_NAME.into()),
        ),
        (
            "UIImageRespectsSafeAreaInsets".into(),
            PropertyListValue::Boolean(false),
        ),
    ]);
    if let Some(bytes) = image {
        let folder = format!("{catalog}/{IOS_IMAGE_NAME}.imageset");
        add(
            &mut ios.files,
            &format!("{folder}/Contents.json"),
            FileEntry::text(imageset_json()),
        )?;
        add(
            &mut ios.files,
            &format!("{folder}/logo.png"),
            FileEntry::binary(&bytes),
        )?;
        launch.insert(
            "UIImageName".into(),
            PropertyListValue::String(IOS_IMAGE_NAME.into()),
        );
    }
    let info_plist = &mut ios.app.info_plist;
    info_plist.insert("UILaunchScreen".into(), PropertyListValue::Dict(launch));
    // iOS prefers a storyboard when both are set.
    info_plist.remove("UILaunchStoryboardName");
    Ok(())
}

/// `#RRGGBB` (or `RRGGBB`) → sRGB components in `0.0..=1.0`. Falls back
/// to white on a malformed value.
fn parse_hex_rgb(hex: &str) -> (f32, f32, f32) {
    let h = hex.trim().trim_start_matches('#');
    let comp = |i: usize| {
        h.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .map(|v| v as f32 / 255.0)
    };
    match (comp(0), comp(2), comp(4)) {
        (Some(r), Some(g), Some(b)) if h.len() >= 6 => (r, g, b),
        _ => (1.0, 1.0, 1.0),
    }
}

/// Asset-catalog `Contents.json` for the single `@3x` splash image.
fn imageset_json() -> String {
    "{\n  \"images\" : [\n    {\n      \"idiom\" : \"universal\",\n      \
     \"filename\" : \"logo.png\",\n      \"scale\" : \"3x\"\n    }\n  ],\n  \
     \"info\" : {\n    \"author\" : \"whisker\",\n    \"version\" : 1\n  }\n}\n"
        .to_string()
}

/// Asset-catalog `Contents.json` for the splash background color.
fn colorset_json(r: f32, g: f32, b: f32) -> String {
    format!(
        "{{\n  \"colors\" : [\n    {{\n      \"idiom\" : \"universal\",\n      \
         \"color\" : {{\n        \"color-space\" : \"srgb\",\n        \
         \"components\" : {{\n          \"red\" : \"{r:.3}\",\n          \
         \"green\" : \"{g:.3}\",\n          \"blue\" : \"{b:.3}\",\n          \
         \"alpha\" : \"1.000\"\n        }}\n      }}\n    }}\n  ],\n  \
         \"info\" : {{\n    \"author\" : \"whisker\",\n    \"version\" : 1\n  }}\n}}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(source: &str) -> Project {
        serde_json::from_str(source).unwrap()
    }

    fn android() -> Project {
        fixture(include_str!(
            "../../../crates/whisker-plugin/src/project/fixtures/android.json"
        ))
    }

    fn text<'a>(files: &'a ProjectFiles, path: &str) -> &'a str {
        match &files[&ProjectPath::new(path).unwrap()] {
            ProjectFile::Generated { entry } => &entry.contents,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn builder_captures_config() {
        let mut cfg = WhiskerSplashScreenConfig::default();
        cfg.image("assets/splash.png")
            .resize_mode(ResizeMode::Contain)
            .background_color("#ffffff");
        assert_eq!(cfg.image, Some(PathBuf::from("assets/splash.png")));
        assert_eq!(cfg.resize_mode, ResizeMode::Contain);
        assert_eq!(cfg.bg(), "#ffffff");
    }

    #[test]
    fn android_uses_a_generated_theme() {
        let mut project = android();
        let mut cfg = WhiskerSplashScreenConfig::default();
        cfg.background_color("#123456");
        WhiskerSplashScreen
            .apply(&mut project, Path::new("."), &cfg)
            .unwrap();
        let Project::Android(mut android) = project else {
            unreachable!()
        };
        let application = android.app.manifest.element("application", &[]);
        assert_eq!(application.attributes["android:theme"], ANDROID_THEME);
        let styles = text(&android.files, "app/src/main/res/values/whisker_splash.xml");
        assert!(styles.contains("#123456"));
        assert!(styles.contains("parent=\"Theme.SplashScreen\""));
        assert!(styles.contains("postSplashScreenTheme"));
        assert!(!styles.contains("windowSplashScreenAnimatedIcon"));
    }

    #[test]
    fn a_missing_image_is_an_error_with_its_path() {
        let mut cfg = WhiskerSplashScreenConfig::default();
        cfg.image("assets/missing.png");
        let error = WhiskerSplashScreen
            .apply(&mut android(), Path::new("/no-app"), &cfg)
            .unwrap_err();
        assert!(error.to_string().contains("/no-app/assets/missing.png"));
    }

    #[test]
    fn ios_replaces_the_launch_storyboard() {
        let mut project = fixture(include_str!(
            "../../../crates/whisker-plugin/src/project/fixtures/ios.json"
        ));
        let Project::Ios(ios) = &mut project else {
            unreachable!()
        };
        ios.app.info_plist.insert(
            "UILaunchStoryboardName".into(),
            PropertyListValue::String("LaunchScreen".into()),
        );
        let mut cfg = WhiskerSplashScreenConfig::default();
        cfg.background_color("#ff0000");
        WhiskerSplashScreen
            .apply(&mut project, Path::new("."), &cfg)
            .unwrap();
        let Project::Ios(ios) = project else {
            unreachable!()
        };
        let PropertyListValue::Dict(launch) = &ios.app.info_plist["UILaunchScreen"] else {
            panic!()
        };
        assert_eq!(
            launch["UIColorName"],
            PropertyListValue::String(IOS_COLOR_NAME.into())
        );
        assert!(!launch.contains_key("UIImageName"));
        assert!(!ios.app.info_plist.contains_key("UILaunchStoryboardName"));
        let color = text(
            &ios.files,
            &format!("Resources/Assets.xcassets/{IOS_COLOR_NAME}.colorset/Contents.json"),
        );
        assert!(color.contains("\"red\" : \"1.000\""));
        assert!(color.contains("\"green\" : \"0.000\""));
    }

    #[test]
    fn parse_hex_rgb_handles_hex_and_junk() {
        assert_eq!(parse_hex_rgb("#ffffff"), (1.0, 1.0, 1.0));
        assert_eq!(parse_hex_rgb("000000"), (0.0, 0.0, 0.0));
        assert_eq!(parse_hex_rgb("#ff0000").0, 1.0);
        assert_eq!(parse_hex_rgb("nope"), (1.0, 1.0, 1.0)); // malformed → white
    }
}
