//! Draws the images and declares them in the project of each platform.

use super::AppIconConfig;
use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, ImageFormat, imageops::FilterType};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use whisker_plugin::{FileEntry, project::*};

/// Minimum source edge — the App Store's marketing-icon slot takes
/// 1024 verbatim, and anything smaller would upscale blurrily.
const MIN_SOURCE_PX: u32 = 1024;

/// iOS single-size catalog edge.
const IOS_ICON_PX: u32 = 1024;

/// Android legacy launcher densities: `mipmap-<qualifier>/ic_launcher.png`
/// edge in px (48dp × density scale).
const ANDROID_DENSITIES: &[(&str, u32)] = &[
    ("mdpi", 48),
    ("hdpi", 72),
    ("xhdpi", 96),
    ("xxhdpi", 144),
    ("xxxhdpi", 192),
];

/// Adaptive-icon layer densities: `mipmap-<qualifier>/ic_launcher_*.png`
/// edge in px (108dp × density scale — the adaptive canvas, of which
/// launchers show the central ~66%).
const ADAPTIVE_DENSITIES: &[(&str, u32)] = &[
    ("mdpi", 108),
    ("hdpi", 162),
    ("xhdpi", 216),
    ("xxhdpi", 324),
    ("xxxhdpi", 432),
];

/// Minimum edge for explicitly-supplied adaptive layers: the largest
/// rendered density (xxxhdpi). Smaller would upscale.
const MIN_ADAPTIVE_LAYER_PX: u32 = 432;

/// Top-level `Assets.xcassets/Contents.json`. actool wants the
/// catalog root to be a valid container.
const XCASSETS_ROOT_CONTENTS: &str = r#"{
  "info" : {
    "author" : "whisker",
    "version" : 1
  }
}
"#;

/// Single-size appiconset (Xcode 14+): one universal 1024×1024 entry;
/// actool generates every device size from it.
const APPICONSET_CONTENTS: &str = r#"{
  "images" : [
    {
      "filename" : "AppIcon.png",
      "idiom" : "universal",
      "platform" : "ios",
      "size" : "1024x1024"
    }
  ],
  "info" : {
    "author" : "whisker",
    "version" : 1
  }
}
"#;

pub(super) fn apply(
    project: &mut Project,
    app_dir: &Path,
    cfg: &AppIconConfig,
    source: &Path,
) -> Result<()> {
    if matches!(project, Project::Web(_)) {
        return Ok(());
    }
    let icon = load(app_dir, source, "source", MIN_SOURCE_PX)?;
    match project {
        Project::Ios(ios) => apply_ios(ios, app_dir, cfg, &icon),
        Project::Android(android) => apply_android(android, app_dir, cfg, &icon),
        Project::Macos(macos) => apply_macos(macos, &icon),
        Project::Windows(windows) => apply_windows(windows, &icon),
        Project::Linux(linux) => apply_linux(linux, &icon),
        Project::Web(_) => Ok(()),
    }
}

fn add(files: &mut ProjectFiles, path: impl Into<String>, entry: FileEntry) -> Result<ProjectPath> {
    let path = ProjectPath::new(path)?;
    files.insert(path.clone(), ProjectFile::Generated { entry });
    Ok(path)
}

fn apply_ios(
    ios: &mut AppleProject,
    app_dir: &Path,
    cfg: &AppIconConfig,
    icon: &DynamicImage,
) -> Result<()> {
    let files = &mut ios.files;
    let resource = if let Some(bundle) = &cfg.ios_icon {
        for (path, bytes) in collect_icon_bundle(app_dir, bundle)? {
            let path = path.to_str().context("ios_icon has a non-UTF-8 path")?;
            let path = format!("AppIcon.icon/{}", path.replace('\\', "/"));
            add(files, path, FileEntry::binary(&bytes))?;
        }
        "AppIcon.icon"
    } else {
        for (path, contents) in [
            ("Assets.xcassets/Contents.json", XCASSETS_ROOT_CONTENTS),
            (
                "Assets.xcassets/AppIcon.appiconset/Contents.json",
                APPICONSET_CONTENTS,
            ),
        ] {
            add(files, path, FileEntry::text(contents))?;
        }
        let image = encode_png(&flatten_onto_white(icon, IOS_ICON_PX))?;
        add(
            files,
            "Assets.xcassets/AppIcon.appiconset/AppIcon.png",
            FileEntry::binary(&image),
        )?;
        "Assets.xcassets"
    };
    ios.app.resources.push(AppleResource::Process {
        path: ProjectPath::new(resource)?,
    });
    ios.app.build_settings.insert(
        "ASSETCATALOG_COMPILER_APPICON_NAME".into(),
        AppleBuildSetting::String("AppIcon".into()),
    );
    Ok(())
}

fn apply_android(
    android: &mut AndroidProject,
    app_dir: &Path,
    cfg: &AppIconConfig,
    icon: &DynamicImage,
) -> Result<()> {
    let files = &mut android.files;
    // Read by API level 25 and earlier, and by launchers without adaptive icons.
    for (density, size) in ANDROID_DENSITIES {
        add(files, mipmap(density, "ic_launcher"), png(icon, *size)?)?;
    }

    let layer = |path: &Option<PathBuf>, field: &str| {
        path.as_ref()
            .map(|path| load(app_dir, path, field, MIN_ADAPTIVE_LAYER_PX))
            .transpose()
    };
    let foreground = layer(&cfg.android_foreground, "android_foreground")?;
    let background = layer(&cfg.android_background, "android_background")?;
    let monochrome = layer(&cfg.android_monochrome, "android_monochrome")?;
    for (name, image) in [
        (
            "ic_launcher_foreground",
            Some(foreground.as_ref().unwrap_or(icon)),
        ),
        ("ic_launcher_background", background.as_ref()),
        ("ic_launcher_monochrome", monochrome.as_ref()),
    ] {
        let Some(image) = image else { continue };
        for (density, size) in ADAPTIVE_DENSITIES {
            add(files, mipmap(density, name), png(image, *size)?)?;
        }
    }
    let background_resource = if background.is_some() {
        "@mipmap/ic_launcher_background"
    } else {
        let color = cfg.android_background_color.as_deref().unwrap_or("#FFFFFF");
        add(
            files,
            "app/src/main/res/values/ic_launcher_background.xml",
            FileEntry::text(background_color_xml(color)),
        )?;
        "@color/ic_launcher_background"
    };
    add(
        files,
        "app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml",
        FileEntry::text(adaptive_icon_xml(background_resource, monochrome.is_some())),
    )?;
    let application = android.app.manifest.element("application", &[]);
    application
        .attributes
        .insert("android:icon".into(), "@mipmap/ic_launcher".into());
    Ok(())
}

fn mipmap(density: &str, name: &str) -> String {
    format!("app/src/main/res/mipmap-{density}/{name}.png")
}

fn apply_macos(macos: &mut AppleProject, icon: &DynamicImage) -> Result<()> {
    for size in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            add(
                &mut macos.files,
                format!("Resources/AppIcon.iconset/icon_{size}x{size}{suffix}.png"),
                png(icon, size * scale)?,
            )?;
        }
    }
    macos.app.resources.push(AppleResource::Process {
        path: ProjectPath::new("Resources/AppIcon.iconset")?,
    });
    macos.app.info_plist.insert(
        "CFBundleIconFile".into(),
        PropertyListValue::String("AppIcon".into()),
    );
    Ok(())
}

fn apply_windows(windows: &mut WindowsProject, icon: &DynamicImage) -> Result<()> {
    // Windows reads a 256px entry of an ICO file as PNG.
    let image = png(icon, 256)?.to_bytes()?;
    let mut ico = vec![0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0];
    ico.extend_from_slice(&(image.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend(image);
    windows.app.icon = Some(add(
        &mut windows.files,
        "AppIcon.ico",
        FileEntry::binary(&ico),
    )?);
    Ok(())
}

fn apply_linux(linux: &mut LinuxProject, icon: &DynamicImage) -> Result<()> {
    let source = add(&mut linux.files, "AppIcon.png", png(icon, 256)?)?;
    linux.resources.push(Resource {
        source,
        destination: ProjectPath::new(format!(
            "share/icons/hicolor/256x256/apps/{}.png",
            linux.app_id
        ))?,
        kind: ResourceKind::File,
    });
    let entry = ProjectPath::new(format!("share/applications/{}.desktop", linux.app_id))?;
    let entry = linux
        .desktop_entries
        .get_mut(&entry)
        .context("the app has no desktop entry")?;
    entry.entries.insert(
        "Icon".into(),
        DesktopEntryValue::String(linux.app_id.clone()),
    );
    Ok(())
}

/// Recursively read an Icon Composer bundle into `(rel, bytes)`
/// pairs, sorted so the downstream inputs fingerprint stays stable.
fn collect_icon_bundle(crate_root: &Path, bundle: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let abs = crate_root.join(bundle);
    if !abs.is_dir() {
        bail!(
            "ios_icon `{}` is not a directory (resolved to `{}`, \
             relative to the app crate root) — expected an Icon Composer bundle, \
             which is a `Something.icon` folder.",
            bundle.display(),
            abs.display(),
        );
    }
    if !abs.join("icon.json").is_file() {
        bail!(
            "ios_icon `{}` has no `icon.json` — this doesn't look \
             like an Icon Composer export.",
            bundle.display(),
        );
    }
    let mut out = Vec::new();
    collect_bundle_dir(&abs, &abs, &mut out)?;
    Ok(out)
}

fn collect_bundle_dir(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| anyhow::anyhow!("read dir `{}`: {e}", dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()
        .map_err(|e| anyhow::anyhow!("read dir entry under `{}`: {e}", dir.display()))?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_bundle_dir(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .expect("path is under root by construction")
                .to_path_buf();
            let bytes = std::fs::read(&path)
                .map_err(|e| anyhow::anyhow!("read `{}`: {e}", path.display()))?;
            out.push((rel, bytes));
        }
    }
    Ok(())
}

/// A square PNG of at least `min` pixels, set as `field` in the options.
fn load(app_dir: &Path, path: &Path, field: &str, min: u32) -> Result<DynamicImage> {
    let absolute = app_dir.join(path);
    let bytes = std::fs::read(&absolute)
        .with_context(|| format!("{field}: could not be read: {}", absolute.display()))?;
    let image = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
        .with_context(|| format!("{field} `{}` is not a decodable PNG", path.display()))?;
    let (width, height) = (image.width(), image.height());
    ensure!(
        width == height,
        "{field} `{}` is {width}×{height}, but it must be square",
        path.display()
    );
    ensure!(
        width >= min,
        "{field} `{}` is {width}×{height}, but at least {min}×{min} is required",
        path.display()
    );
    Ok(image)
}

/// The `mipmap-anydpi-v26/ic_launcher.xml` adaptive-icon definition.
fn adaptive_icon_xml(background_ref: &str, monochrome: bool) -> String {
    let monochrome_line = if monochrome {
        "\n    <monochrome android:drawable=\"@mipmap/ic_launcher_monochrome\"/>"
    } else {
        ""
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="{background_ref}"/>
    <foreground android:drawable="@mipmap/ic_launcher_foreground"/>{monochrome_line}
</adaptive-icon>
"#
    )
}

/// The `values/ic_launcher_background.xml` flat-color resource used
/// when no background image is configured.
fn background_color_xml(color: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<resources>
    <color name="ic_launcher_background">{color}</color>
</resources>
"#
    )
}

/// Resize to `px` and composite over opaque white, dropping alpha.
/// App Store validation rejects the 1024 marketing icon when it has
/// an alpha channel ("can't be transparent"), so the iOS copy is
/// always emitted as 8-bit RGB.
fn flatten_onto_white(img: &DynamicImage, px: u32) -> DynamicImage {
    let rgba = img.resize_exact(px, px, FilterType::Lanczos3).to_rgba8();
    let mut out = image::RgbImage::new(px, px);
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        let blend = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
        out.put_pixel(x, y, image::Rgb([blend(p[0]), blend(p[1]), blend(p[2])]));
    }
    DynamicImage::ImageRgb8(out)
}

fn encode_png(img: &DynamicImage) -> Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png)
        .context("encode PNG")?;
    Ok(buf.into_inner())
}

/// The image at `size` pixels as PNG.
fn png(image: &DynamicImage, size: u32) -> Result<FileEntry> {
    Ok(FileEntry::binary(&encode_png(&image.resize_exact(
        size,
        size,
        FilterType::Lanczos3,
    ))?))
}
