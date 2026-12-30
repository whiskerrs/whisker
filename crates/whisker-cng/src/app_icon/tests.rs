use super::*;
use crate::GenerationTarget as Target;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::sync::atomic::{AtomicU64, Ordering};
use whisker_config::Config;
use whisker_plugin::project::*;

/// The directory of an app with a square `icon.png`.
struct App(PathBuf);

impl App {
    fn new(size: u32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "whisker-app-icon-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let app = Self(root);
        app.image("icon.png", size, size, [200, 10, 10, 0]);
        app
    }

    fn image(&self, path: &str, width: u32, height: u32, color: [u8; 4]) {
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(width, height, Rgba(color)))
            .save_with_format(self.0.join(path), ImageFormat::Png)
            .unwrap();
    }

    fn icon_bundle(&self, path: &str) {
        std::fs::create_dir_all(self.0.join(path).join("Assets")).unwrap();
        std::fs::write(self.0.join(path).join("icon.json"), "{}").unwrap();
        std::fs::write(self.0.join(path).join("Assets/glyph.png"), "glyph").unwrap();
    }

    fn apply(&self, target: Target, options: &AppIconConfig) -> Result<Project> {
        let mut project = standard(target);
        AppIcon.validate(options)?;
        AppIcon.apply(&mut project, &self.0, options)?;
        Ok(project)
    }

    fn error(&self, options: &AppIconConfig) -> String {
        let error = self.apply(Target::Android, options).unwrap_err();
        format!("{error:#}")
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn standard(target: Target) -> Project {
    let mut config = Config::default();
    config.name("IconApp").bundle_id("rs.whisker.icon");
    let (package, dir) = ("icon-app".to_owned(), PathBuf::from("/app"));
    match target {
        Target::Ios => crate::ios::inputs_from(&config, dir.clone(), dir, package)
            .unwrap()
            .project(),
        Target::Android => crate::android::inputs_from(
            &config,
            "icon_app".into(),
            dir,
            package,
            "0.1.0".into(),
            "0.1.0".into(),
            "https://example.invalid/maven".into(),
        )
        .unwrap()
        .project(),
        Target::Macos => crate::macos::inputs_from(&config, package, dir.clone(), dir)
            .unwrap()
            .project(),
        Target::Windows | Target::Linux => {
            crate::desktop::inputs_from(&config, target, package, dir, "\"1\"".into())
                .unwrap()
                .project()
        }
        Target::Web => crate::web::inputs_from(&config, package, dir, "\"1\"".into())
            .unwrap()
            .project(),
    }
    .unwrap()
}

fn icon() -> AppIconConfig {
    let mut options = AppIconConfig::default();
    options.source("icon.png");
    options
}

fn bytes(files: &ProjectFiles, path: &str) -> Vec<u8> {
    match files.get(&ProjectPath::new(path).unwrap()) {
        Some(ProjectFile::Generated { entry }) => entry.to_bytes().unwrap(),
        other => panic!("{path}: {other:?}"),
    }
}

fn text(files: &ProjectFiles, path: &str) -> String {
    String::from_utf8(bytes(files, path)).unwrap()
}

fn decode(files: &ProjectFiles, path: &str) -> DynamicImage {
    image::load_from_memory_with_format(&bytes(files, path), ImageFormat::Png).unwrap()
}

fn has(files: &ProjectFiles, path: &str) -> bool {
    files.contains_key(&ProjectPath::new(path).unwrap())
}

fn ios(app: &App, options: &AppIconConfig) -> AppleProject {
    let Project::Ios(ios) = app.apply(Target::Ios, options).unwrap() else {
        unreachable!()
    };
    *ios
}

fn android(app: &App, options: &AppIconConfig) -> AndroidProject {
    let Project::Android(android) = app.apply(Target::Android, options).unwrap() else {
        unreachable!()
    };
    *android
}

/// The Xcode project file, which shows how Xcode treats the icon.
fn pbxproj(ios: AppleProject) -> String {
    let files = crate::ios::render_project(&crate::ios::IosProjectInputs {
        project: ios,
        links: Default::default(),
        project_name: "IconApp".into(),
        app_crate_dir: None,
        cargo_selection: Default::default(),
        template_version: 1,
    })
    .unwrap();
    let path = ProjectPath::new("IconApp.xcodeproj/project.pbxproj").unwrap();
    String::from_utf8(files[&path].to_bytes().unwrap()).unwrap()
}

#[test]
fn without_a_source_nothing_changes() {
    let app = App::new(1);
    for target in Target::ALL {
        let project = app.apply(target, &AppIconConfig::default()).unwrap();
        assert_eq!(project, standard(target));
    }
    assert_eq!(
        app.apply(Target::Web, &icon()).unwrap(),
        standard(Target::Web)
    );
}

#[test]
fn ios_gets_an_opaque_asset_catalog() {
    let ios = ios(&App::new(1024), &icon());
    let catalog = "Assets.xcassets/AppIcon.appiconset";
    assert!(has(&ios.files, "Assets.xcassets/Contents.json"));
    let contents = text(&ios.files, &format!("{catalog}/Contents.json"));
    assert!(contents.contains("AppIcon.png"), "{contents}");
    let image = decode(&ios.files, &format!("{catalog}/AppIcon.png"));
    assert_eq!((image.width(), image.height()), (1024, 1024));
    assert!(!image.color().has_alpha());
    assert_eq!(image.to_rgb8().get_pixel(512, 512).0, [255, 255, 255]);

    let pbxproj = pbxproj(ios);
    for entry in [
        "path = \"Assets.xcassets\"",
        "folder.assetcatalog",
        "ASSETCATALOG_COMPILER_APPICON_NAME = \"AppIcon\"",
    ] {
        assert!(pbxproj.contains(entry), "{entry}:\n{pbxproj}");
    }
}

#[test]
fn an_icon_composer_bundle_replaces_the_asset_catalog() {
    let app = App::new(1024);
    app.icon_bundle("Fancy.icon");
    let mut options = icon();
    options.ios_icon("Fancy.icon");
    let ios = ios(&app, &options);
    assert_eq!(bytes(&ios.files, "AppIcon.icon/Assets/glyph.png"), b"glyph");
    assert!(has(&ios.files, "AppIcon.icon/icon.json"));
    assert!(!has(&ios.files, "Assets.xcassets/Contents.json"));

    let pbxproj = pbxproj(ios);
    for entry in [
        "AppIcon.icon in Resources",
        "folder.iconcomposer.icon",
        "ASSETCATALOG_COMPILER_APPICON_NAME = \"AppIcon\"",
    ] {
        assert!(pbxproj.contains(entry), "{entry}:\n{pbxproj}");
    }
}

#[test]
fn a_wrong_icon_composer_bundle_is_an_error() {
    let app = App::new(1024);
    std::fs::create_dir_all(app.0.join("Empty.icon")).unwrap();
    for (bundle, expected) in [("No.icon", "not a directory"), ("Empty.icon", "icon.json")] {
        let mut options = icon();
        options.ios_icon(bundle);
        let error = app.apply(Target::Ios, &options).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn android_gets_an_image_for_every_density_and_an_adaptive_icon() {
    let android = android(&App::new(1024), &icon());
    let res = "app/src/main/res";
    for (density, plain, adaptive) in [
        ("mdpi", 48, 108),
        ("hdpi", 72, 162),
        ("xhdpi", 96, 216),
        ("xxhdpi", 144, 324),
        ("xxxhdpi", 192, 432),
    ] {
        for (name, size) in [("ic_launcher", plain), ("ic_launcher_foreground", adaptive)] {
            let image = decode(
                &android.files,
                &format!("{res}/mipmap-{density}/{name}.png"),
            );
            assert_eq!((image.width(), image.height()), (size, size), "{density}");
            assert!(image.color().has_alpha());
        }
        for name in ["ic_launcher_background", "ic_launcher_monochrome"] {
            let path = format!("{res}/mipmap-{density}/{name}.png");
            assert!(!has(&android.files, &path), "{path}");
        }
    }
    let xml = text(
        &android.files,
        &format!("{res}/mipmap-anydpi-v26/ic_launcher.xml"),
    );
    assert!(xml.contains("@color/ic_launcher_background"), "{xml}");
    assert!(xml.contains("@mipmap/ic_launcher_foreground"), "{xml}");
    assert!(!xml.contains("monochrome"), "{xml}");
    let color = text(
        &android.files,
        &format!("{res}/values/ic_launcher_background.xml"),
    );
    assert!(color.contains("#FFFFFF"), "{color}");

    let mut manifest = android.app.manifest;
    let application = manifest.element("application", &[]);
    assert_eq!(
        application.attributes["android:icon"],
        "@mipmap/ic_launcher"
    );
}

#[test]
fn android_layers_come_from_their_own_images() {
    let app = App::new(1024);
    app.image("layer.png", 432, 432, [0, 60, 120, 255]);
    let res = "app/src/main/res";
    let xml = format!("{res}/mipmap-anydpi-v26/ic_launcher.xml");
    let color = format!("{res}/values/ic_launcher_background.xml");

    let mut options = icon();
    options
        .android_foreground("layer.png")
        .android_background_color("#1E90FF")
        .android_monochrome("layer.png");
    let project = android(&app, &options);
    assert!(text(&project.files, &xml).contains("@mipmap/ic_launcher_monochrome"));
    assert!(text(&project.files, &color).contains("#1E90FF"));
    let foreground = format!("{res}/mipmap-mdpi/ic_launcher_foreground.png");
    let pixel = decode(&project.files, &foreground).to_rgba8();
    assert_eq!(pixel.get_pixel(50, 50).0, [0, 60, 120, 255]);
    assert!(has(
        &project.files,
        &format!("{res}/mipmap-hdpi/ic_launcher_monochrome.png")
    ));

    let mut options = icon();
    options.android_background("layer.png");
    let project = android(&app, &options);
    assert!(text(&project.files, &xml).contains("@mipmap/ic_launcher_background"));
    assert!(!has(&project.files, &color));
}

#[test]
fn macos_gets_an_icon_set() {
    let Project::Macos(macos) = App::new(1024).apply(Target::Macos, &icon()).unwrap() else {
        unreachable!()
    };
    let set = "Resources/AppIcon.iconset";
    for (name, size) in [("icon_16x16", 16), ("icon_512x512@2x", 1024)] {
        let image = decode(&macos.files, &format!("{set}/{name}.png"));
        assert_eq!((image.width(), image.height()), (size, size), "{name}");
    }
    let files = macos
        .files
        .keys()
        .filter(|path| path.as_str().starts_with(set));
    assert_eq!(files.count(), 10);
    assert_eq!(
        macos.app.info_plist["CFBundleIconFile"],
        PropertyListValue::String("AppIcon".into())
    );
    assert!(macos.app.resources.contains(&AppleResource::Process {
        path: ProjectPath::new(set).unwrap()
    }));
}

#[test]
fn windows_gets_an_ico_file_and_linux_a_theme_icon() {
    let app = App::new(1024);
    let Project::Windows(windows) = app.apply(Target::Windows, &icon()).unwrap() else {
        unreachable!()
    };
    assert_eq!(windows.app.icon.unwrap().as_str(), "AppIcon.ico");
    let ico = bytes(&windows.files, "AppIcon.ico");
    let image = image::load_from_memory_with_format(&ico[22..], ImageFormat::Png).unwrap();
    assert_eq!((image.width(), image.height()), (256, 256));
    assert_eq!(ico[14..18], (ico.len() as u32 - 22).to_le_bytes());

    let Project::Linux(linux) = app.apply(Target::Linux, &icon()).unwrap() else {
        unreachable!()
    };
    assert_eq!(decode(&linux.files, "AppIcon.png").width(), 256);
    assert_eq!(
        linux.resources[0].destination.as_str(),
        "share/icons/hicolor/256x256/apps/rs.whisker.icon.png"
    );
    let entry = linux.desktop_entries.values().next().unwrap();
    assert_eq!(
        entry.entries["Icon"],
        DesktopEntryValue::String("rs.whisker.icon".into())
    );
}

#[test]
fn a_wrong_image_is_an_error() {
    assert!(App::new(512).error(&icon()).contains("1024×1024"));
    let app = App::new(1024);
    app.image("wide.png", 1024, 512, [0; 4]);
    app.image("small.png", 256, 256, [0; 4]);
    let source = |path: &str| {
        let mut options = AppIconConfig::default();
        options.source(path);
        app.error(&options)
    };
    assert!(source("missing.png").contains("could not be read"));
    assert!(source("wide.png").contains("must be square"));
    let mut options = icon();
    options.android_foreground("small.png");
    let error = app.error(&options);
    assert!(
        error.contains("android_foreground") && error.contains("432×432"),
        "{error}"
    );
}

#[test]
fn options_that_cannot_work_are_errors() {
    let error = |edit: fn(&mut AppIconConfig)| {
        let mut options = icon();
        edit(&mut options);
        AppIcon.validate(&options).unwrap_err().to_string()
    };
    for (message, expected) in [
        (
            error(|icon| {
                icon.source("../icon.png");
            }),
            "..",
        ),
        (
            error(|icon| {
                icon.source("icon.jpg");
            }),
            "not a .png",
        ),
        (
            error(|icon| {
                icon.android_monochrome("../mono.png");
            }),
            "..",
        ),
        (
            error(|icon| {
                icon.ios_icon("AppIcon.png");
            }),
            ".icon",
        ),
        (
            error(|icon| {
                icon.ios_icon("../AppIcon.icon");
            }),
            "..",
        ),
        (
            error(|icon| {
                icon.android_background_color("blue");
            }),
            "hex color",
        ),
        (
            error(|icon| {
                icon.android_background("bg.png")
                    .android_background_color("#FFFFFF");
            }),
            "pick one",
        ),
        (
            error(|icon| {
                icon.source = None;
                icon.android_foreground("fg.png");
            }),
            "`source` is not",
        ),
    ] {
        assert!(message.contains(expected), "{expected}: {message}");
    }
}
