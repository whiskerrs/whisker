//! The plugin that makes the icon of the app for every platform from one PNG.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use whisker_plugin::{Plugin, project::Project};

#[cfg(feature = "generate")]
mod images;

/// Makes the icon of the app from one square PNG of at least 1024×1024 pixels.
///
/// ```
/// use whisker_cng::{AppIcon, Config};
///
/// fn configure(app: &mut Config) {
///     app.plugin::<AppIcon>(|icon| {
///         icon.source("assets/icon.png")
///             .ios_icon("assets/AppIcon.icon")
///             .android_foreground("assets/icon-fg.png")
///             .android_background_color("#1E90FF")
///             .android_monochrome("assets/icon-fg.png");
///     });
/// }
/// ```
///
/// Only `source` is required. A project without this plugin has no icon of its own.
///
/// | Platform | Icon |
/// |---|---|
/// | iOS | An asset catalog without transparency, or the Icon Composer bundle of `ios_icon` |
/// | Android | Images for every density, and an adaptive icon for API level 26 and later |
/// | macOS | An icon set |
/// | Windows | The icon of the executable |
/// | Linux | An image in the icon theme, named by the desktop entry |
/// | Web | None. See [`WebConfig::favicon`](crate::WebConfig::favicon) |
pub struct AppIcon;

/// Options of [`AppIcon`]. Paths are relative to the app crate.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AppIconConfig {
    /// Source image path, relative to the app crate root. Square
    /// PNG, 1024×1024 or larger.
    pub source: Option<PathBuf>,
    /// Icon Composer bundle (`.icon`) for iOS. When set it replaces
    /// the PNG-derived asset catalog: actool renders every
    /// appearance (default / dark / clear / tinted Liquid Glass
    /// variants on iOS 26+, flattened fallbacks on older OS
    /// versions) from the bundle's layered definition. Building
    /// requires Xcode 26+. [`Self::source`] is still required — it
    /// keeps feeding the Android icons.
    #[serde(default)]
    pub ios_icon: Option<PathBuf>,
    /// Adaptive-icon foreground layer (Android 26+). Square PNG with
    /// transparency; launchers mask to the central ~66%, so keep the
    /// artwork inside that safe zone. Falls back to [`Self::source`]
    /// when unset.
    #[serde(default)]
    pub android_foreground: Option<PathBuf>,
    /// Adaptive-icon background layer as an image. Mutually
    /// exclusive with [`Self::android_background_color`].
    #[serde(default)]
    pub android_background: Option<PathBuf>,
    /// Adaptive-icon background layer as a flat color
    /// (`#RRGGBB` / `#AARRGGBB`). Defaults to white when neither
    /// background field is set.
    #[serde(default)]
    pub android_background_color: Option<String>,
    /// Monochrome layer for Android 13+ themed icons. Square PNG;
    /// launchers tint it, only its alpha/luminance matters.
    #[serde(default)]
    pub android_monochrome: Option<PathBuf>,
}

impl AppIconConfig {
    /// Set the source image (path relative to the app crate root,
    /// e.g. `c.source("assets/icon.png")`).
    pub fn source(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.source = Some(path.into());
        self
    }

    /// Set an Icon Composer bundle for iOS (path relative to the app
    /// crate root, e.g. `c.ios_icon("assets/AppIcon.icon")`).
    pub fn ios_icon(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.ios_icon = Some(path.into());
        self
    }

    /// Set the adaptive-icon foreground image (Android 26+).
    pub fn android_foreground(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.android_foreground = Some(path.into());
        self
    }

    /// Set the adaptive-icon background image (Android 26+).
    pub fn android_background(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.android_background = Some(path.into());
        self
    }

    /// Set the adaptive-icon background color (`#RRGGBB` /
    /// `#AARRGGBB`, Android 26+).
    pub fn android_background_color(&mut self, color: impl Into<String>) -> &mut Self {
        self.android_background_color = Some(color.into());
        self
    }

    /// Set the monochrome layer for Android 13+ themed icons.
    pub fn android_monochrome(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.android_monochrome = Some(path.into());
        self
    }
}

impl Plugin for AppIcon {
    const NAME: &'static str = "whisker-app-icon";
    type Config = AppIconConfig;

    fn validate(&self, cfg: &AppIconConfig) -> Result<()> {
        if cfg.source.is_none() {
            // No source → the whole plugin no-ops, so android_* only
            // configs are a mistake worth flagging.
            let adaptive_set = cfg.android_foreground.is_some()
                || cfg.android_background.is_some()
                || cfg.android_background_color.is_some()
                || cfg.android_monochrome.is_some();
            if adaptive_set {
                bail!(
                    "android_* adaptive-icon options are set but \
                     `source` is not — nothing would be generated. Set \
                     `c.source(\"assets/icon.png\")` too (it feeds the iOS icon and \
                     the Android legacy mipmaps).",
                );
            }
            return Ok(());
        }

        let paths = [
            (cfg.source.as_deref(), "source"),
            (cfg.android_foreground.as_deref(), "android_foreground"),
            (cfg.android_background.as_deref(), "android_background"),
            (cfg.android_monochrome.as_deref(), "android_monochrome"),
        ];
        for (path, field) in paths {
            let Some(path) = path else { continue };
            if path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                bail!(
                    "{field} `{}` contains `..` — icon paths must be \
                     relative to the app crate root and may not escape it.",
                    path.display(),
                );
            }
            if path.extension().and_then(|e| e.to_str()) != Some("png") {
                bail!(
                    "{field} `{}` is not a .png — only PNG sources \
                     are supported.",
                    path.display(),
                );
            }
        }

        if let Some(icon) = &cfg.ios_icon {
            if icon
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                bail!(
                    "ios_icon `{}` contains `..` — icon paths must be \
                     relative to the app crate root and may not escape it.",
                    icon.display(),
                );
            }
            if icon.extension().and_then(|e| e.to_str()) != Some("icon") {
                bail!(
                    "ios_icon `{}` is not a `.icon` bundle — expected \
                     an Icon Composer export (Xcode 26's Icon Composer app produces a \
                     `Something.icon` folder).",
                    icon.display(),
                );
            }
        }

        if cfg.android_background.is_some() && cfg.android_background_color.is_some() {
            bail!(
                "android_background (image) and \
                 android_background_color are both set — an adaptive icon has one \
                 background layer, pick one.",
            );
        }
        if let Some(color) = &cfg.android_background_color {
            let hex = color.strip_prefix('#').unwrap_or("");
            let hex_ok = matches!(hex.len(), 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
            if !hex_ok {
                bail!(
                    "android_background_color `{color}` is not a \
                     `#RRGGBB` / `#AARRGGBB` hex color.",
                );
            }
        }
        Ok(())
    }

    fn apply(&self, project: &mut Project, app_dir: &Path, cfg: &AppIconConfig) -> Result<()> {
        let Some(source) = &cfg.source else {
            return Ok(());
        };
        #[cfg(feature = "generate")]
        return images::apply(project, app_dir, cfg, source);
        #[cfg(not(feature = "generate"))]
        {
            let _ = (project, app_dir, source);
            bail!("enable whisker-cng's `generate` feature to make icons")
        }
    }
}

#[cfg(all(test, feature = "generate"))]
mod tests;
