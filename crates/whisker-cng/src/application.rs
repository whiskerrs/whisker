//! Values of the standard projects that come from the app's configuration.

use anyhow::{Result, anyhow};
use whisker_config::{Config, IosDevice, Orientation};
use whisker_plugin::project::PropertyListValue;

pub(crate) struct IosApplication {
    pub app_name: String,
    pub version: String,
    pub build_number: u32,
    pub scheme: String,
    pub bundle_id: String,
    pub deployment_target: String,
    pub orientations: Vec<Orientation>,
    pub devices: Vec<IosDevice>,
}

pub(crate) fn ios(config: &Config) -> Result<IosApplication> {
    let app_name = config
        .name
        .clone()
        .ok_or_else(|| anyhow!("whisker.rs: app.name(\"…\") is required"))?;
    let bundle_id = config.ios.bundle_id.clone().or(config.bundle_id.clone());
    let orientations = if config.ios.orientations.is_empty() {
        &config.orientations
    } else {
        &config.ios.orientations
    };
    Ok(IosApplication {
        scheme: config.ios.scheme.clone().unwrap_or(app_name.clone()),
        app_name,
        version: version(config.version.as_deref()),
        build_number: config.build_number.unwrap_or(1),
        bundle_id: bundle_id.ok_or_else(|| {
            anyhow!(
                "whisker.rs: app.ios(|i| i.bundle_id(\"…\")) (or app.bundle_id) is required for iOS"
            )
        })?,
        deployment_target: config
            .ios
            .deployment_target
            .clone()
            .unwrap_or_else(|| "15.0".into()),
        orientations: orientations.clone(),
        devices: config.ios.devices.clone(),
    })
}

/// `TARGETED_DEVICE_FAMILY` for the devices, where an empty list means every device.
pub(crate) fn device_family(devices: &[IosDevice]) -> String {
    [(IosDevice::Iphone, "1"), (IosDevice::Ipad, "2")]
        .iter()
        .filter(|(device, _)| devices.is_empty() || devices.contains(device))
        .map(|(_, family)| *family)
        .collect::<Vec<_>>()
        .join(",")
}

/// `Info.plist` entries for the orientations, where an empty list means every orientation.
pub(crate) fn orientation_plist(
    orientations: &[Orientation],
    devices: &[IosDevice],
) -> Vec<(String, PropertyListValue)> {
    let supported = if orientations.is_empty() {
        &Orientation::all()[..]
    } else {
        orientations
    };
    let supported = PropertyListValue::Array(
        supported
            .iter()
            .map(|orientation| PropertyListValue::String(orientation.plist_value().into()))
            .collect(),
    );
    let key = "UISupportedInterfaceOrientations";
    let mut entries = vec![(key.into(), supported.clone())];
    if devices.is_empty() || devices.contains(&IosDevice::Ipad) {
        entries.push((format!("{key}~ipad"), supported));
        // iPadOS ignores a restriction in an app that can share the screen.
        if !orientations.is_empty() {
            entries.push((
                "UIRequiresFullScreen".into(),
                PropertyListValue::Boolean(true),
            ));
        }
    }
    entries
}

pub(crate) struct AndroidApplication {
    pub app_name: String,
    pub version: String,
    pub build_number: u32,
    pub application_id: String,
    pub min_sdk: u32,
    pub target_sdk: u32,
}

pub(crate) fn android(config: &Config) -> Result<AndroidApplication> {
    let application_id = config
        .android
        .application_id
        .clone()
        .or(config.bundle_id.clone());
    Ok(AndroidApplication {
        app_name: config
            .name
            .clone()
            .ok_or_else(|| anyhow!("whisker.rs: app.name(\"…\") is required"))?,
        version: version(config.version.as_deref()),
        build_number: config.build_number.unwrap_or(1),
        application_id: application_id.ok_or_else(|| anyhow!(
            "whisker.rs: app.android(|a| a.application_id(\"…\")) (or app.bundle_id) is required for Android"
        ))?,
        min_sdk: config.android.min_sdk.unwrap_or(24),
        target_sdk: config.android.target_sdk.unwrap_or(34),
    })
}

pub(crate) struct MacosApplication {
    pub app_name: String,
    pub bundle_id: String,
    pub version: String,
    pub build_number: u32,
    pub minimum_system_version: String,
}

pub(crate) fn macos(config: &Config) -> Result<MacosApplication> {
    Ok(MacosApplication {
        app_name: config
            .name
            .clone()
            .ok_or_else(|| anyhow!("whisker.rs: app.name(\"…\") is required for macOS"))?,
        bundle_id: config
            .bundle_id
            .clone()
            .ok_or_else(|| anyhow!("whisker.rs: app.bundle_id(\"…\") is required for macOS"))?,
        version: version(config.version.as_deref()),
        build_number: config.build_number.unwrap_or(1),
        minimum_system_version: "14.0".into(),
    })
}

pub(crate) struct WebApplication {
    pub app_name: String,
    pub base_path: String,
}

pub(crate) fn web(config: &Config) -> Result<WebApplication> {
    Ok(WebApplication {
        app_name: config
            .name
            .clone()
            .ok_or_else(|| anyhow!("whisker.rs: app.name(\"…\") is required for Web"))?,
        base_path: normalize_web_base_path(config.web.base_path.as_deref().unwrap_or("/"))?,
    })
}

fn version(value: Option<&str>) -> String {
    value.unwrap_or("0.1.0").into()
}

/// The active Web adapter accepts a directory prefix with an optional final slash.
/// Its resolved value matches the trailing-slash contract of the Web project.
pub(crate) fn normalize_web_base_path(path: &str) -> Result<String> {
    if !path.starts_with('/')
        || path.contains("//")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-._~".contains(&b))
        || path.split('/').any(|part| matches!(part, "." | ".."))
    {
        anyhow::bail!(
            "Web base path must be an absolute URL path without query, fragment, or dot segments: {path}"
        );
    }
    Ok(format!("{}/", path.trim_end_matches('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrestricted_orientations_cover_phone_and_ipad() {
        let entries = orientation_plist(&[], &[]);
        assert_eq!(
            entries
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>(),
            [
                "UISupportedInterfaceOrientations",
                "UISupportedInterfaceOrientations~ipad"
            ]
        );
        assert_eq!(entries[0].1, entries[1].1);
        assert!(matches!(&entries[0].1, PropertyListValue::Array(all) if all.len() == 4));
    }

    #[test]
    fn restricted_orientations_need_the_full_screen_on_ipad() {
        let entries = orientation_plist(&[Orientation::Portrait], &[]);
        assert_eq!(
            entries[0].1,
            PropertyListValue::Array(vec![PropertyListValue::String(
                "UIInterfaceOrientationPortrait".into()
            )])
        );
        let full_screen = (
            "UIRequiresFullScreen".into(),
            PropertyListValue::Boolean(true),
        );
        assert_eq!(entries[2], full_screen);

        let iphone = orientation_plist(&[Orientation::Portrait], &[IosDevice::Iphone]);
        assert_eq!(iphone, entries[..1]);
    }

    #[test]
    fn device_set_selects_targeted_device_family() {
        assert_eq!(device_family(&[]), "1,2");
        assert_eq!(device_family(&[IosDevice::Iphone]), "1");
        assert_eq!(device_family(&[IosDevice::Ipad]), "2");
        assert_eq!(device_family(&[IosDevice::Ipad, IosDevice::Iphone]), "1,2");
    }

    #[test]
    fn values_of_one_platform_come_before_the_shared_ones() {
        let mut config = Config::default();
        config
            .name("Demo")
            .bundle_id("shared.id")
            .orientations([Orientation::Portrait]);
        let app = ios(&config).unwrap();
        assert_eq!(
            (app.bundle_id.as_str(), app.scheme.as_str()),
            ("shared.id", "Demo")
        );
        assert_eq!(app.deployment_target, "15.0");
        assert_eq!(app.orientations, [Orientation::Portrait]);
        assert_eq!(android(&config).unwrap().application_id, "shared.id");

        config.ios(|ios| {
            ios.bundle_id("ios.id").orientations = vec![Orientation::LandscapeLeft];
        });
        config.android(|android| {
            android.application_id("android.id");
        });
        let app = ios(&config).unwrap();
        assert_eq!(app.bundle_id, "ios.id");
        assert_eq!(app.orientations, [Orientation::LandscapeLeft]);
        assert_eq!(android(&config).unwrap().application_id, "android.id");
    }
}
