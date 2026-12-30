#![cfg(feature = "generate")]
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use whisker_cng::{Config, ProjectEngine, ios::*};
use whisker_plugin::{FileEntry, Plugin, project::*};

fn inputs() -> IosInputs {
    let mut config = Config::default();
    config
        .name("NativeFixture")
        .bundle_id("test.whisker.fixture");
    inputs_from(
        &config,
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
        "native-fixture".into(),
    )
    .unwrap()
}
fn base() -> IosProjectInputs {
    let Project::Ios(project) = inputs().project().unwrap() else {
        panic!()
    };
    IosProjectInputs {
        project: *project,
        packages: Default::default(),
        project_name: "NativeFixture".into(),
        app_crate_dir: None,
        cargo_selection: Default::default(),
        template_version: 40,
    }
}
fn text(files: &BTreeMap<ProjectPath, FileEntry>, path: &str) -> String {
    String::from_utf8(files[&ProjectPath::new(path).unwrap()].to_bytes().unwrap()).unwrap()
}
fn string(v: &str) -> PropertyListValue {
    PropertyListValue::String(v.into())
}
fn setting(v: &str) -> AppleBuildSetting {
    AppleBuildSetting::String(v.into())
}
fn temp() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "whisker-ios-ir-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}
struct Share;
impl Plugin for Share {
    const NAME: &'static str = "a-share";
    type Config = ();
    fn apply(&self, project: &mut Project, _: &Path, _: &()) -> anyhow::Result<()> {
        let Project::Ios(project) = project else {
            return Ok(());
        };
        let source = ProjectPath::new("Share/ShareViewController.swift")?;
        project.targets.insert(
            "share".into(),
            AppleTarget {
                product_name: "Share".into(),
                product_type: Some("com.apple.product-type.app-extension".into()),
                sources: vec![AppleSource {
                    path: AppleBuildPath::Project(source.clone()),
                    compiler_flags: vec![],
                    platform_filters: vec![],
                }],
                build_settings: [
                    (
                        "PRODUCT_BUNDLE_IDENTIFIER".into(),
                        setting("test.whisker.fixture.share"),
                    ),
                    ("SWIFT_VERSION".into(), setting("5.9")),
                    ("APPLICATION_EXTENSION_API_ONLY".into(), setting("YES")),
                    ("SKIP_INSTALL".into(), setting("YES")),
                    ("TARGETED_DEVICE_FAMILY".into(), setting("1,2")),
                ]
                .into(),
                info_plist: [
                    (
                        "CFBundleIdentifier".into(),
                        string("$(PRODUCT_BUNDLE_IDENTIFIER)"),
                    ),
                    ("CFBundleExecutable".into(), string("$(EXECUTABLE_NAME)")),
                    ("CFBundleName".into(), string("$(PRODUCT_NAME)")),
                    ("CFBundlePackageType".into(), string("XPC!")),
                    ("CFBundleShortVersionString".into(), string("0.1.0")),
                    ("CFBundleVersion".into(), string("1")),
                    (
                        "NSExtension".into(),
                        PropertyListValue::Dict(
                            [
                                (
                                    "NSExtensionPointIdentifier".into(),
                                    string("com.apple.share-services"),
                                ),
                                (
                                    "NSExtensionPrincipalClass".into(),
                                    string("$(PRODUCT_MODULE_NAME).ShareViewController"),
                                ),
                                (
                                    "NSExtensionAttributes".into(),
                                    PropertyListValue::Dict(
                                        [(
                                            "NSExtensionActivationRule".into(),
                                            PropertyListValue::Boolean(true),
                                        )]
                                        .into(),
                                    ),
                                ),
                            ]
                            .into(),
                        ),
                    ),
                ]
                .into(),
                entitlements: [(
                    "com.apple.security.application-groups".into(),
                    PropertyListValue::Array(vec![string("group.test.whisker.fixture")]),
                )]
                .into(),
                ..Default::default()
            },
        );
        project.files.insert(
            source,
            ProjectFile::Generated {
                entry: FileEntry::text(
                    "import UIKit\nfinal class ShareViewController: UIViewController {}\n",
                ),
            },
        );
        project.app.embeds.push(AppleEmbed {
            source: AppleEmbedSource::Target {
                target: "share".into(),
            },
            destination: ProjectPath::new("PlugIns")?,
            code_sign_on_copy: false,
            remove_headers_on_copy: false,
            platform_filters: vec![],
        });
        Ok(())
    }
}
fn with_share() -> IosProjectInputs {
    let mut engine = ProjectEngine::new(".");
    engine.register(Share);
    let result = engine
        .compose(&Config::default(), inputs().project().unwrap())
        .unwrap();
    let Project::Ios(project) = result.project else {
        panic!()
    };
    IosProjectInputs {
        project: *project,
        ..base()
    }
}
#[test]
fn extension_is_a_separate_product_with_sources_metadata_dependency_and_embed() {
    let input = with_share();
    let files = render_project(&input).unwrap();
    let source = text(&files, "NativeFixture.xcodeproj/project.pbxproj");
    let pbx = plist::Value::from_reader_ascii(source.as_bytes()).unwrap();
    let objects = pbx.as_dictionary().unwrap()["objects"]
        .as_dictionary()
        .unwrap();
    let native: Vec<_> = objects
        .values()
        .filter(|o| {
            o.as_dictionary()
                .unwrap()
                .get("isa")
                .and_then(|v| v.as_string())
                == Some("PBXNativeTarget")
        })
        .collect();
    assert_eq!(native.len(), 2);
    assert!(source.contains("PBXTargetDependency") && source.contains("dstSubfolderSpec = 13"));
    assert!(source.contains("Share/ShareViewController.swift in Sources"));
    assert!(source.contains("CodeSignOnCopy") && source.contains("WhiskerDriver.framework"));
    let info = plist::Value::from_reader_xml(text(&files, "Metadata/share/Info.plist").as_bytes())
        .unwrap();
    assert_eq!(
        info.as_dictionary().unwrap()["NSExtension"]
            .as_dictionary()
            .unwrap()["NSExtensionPointIdentifier"]
            .as_string(),
        Some("com.apple.share-services")
    );
    assert!(files.contains_key(&ProjectPath::new("Metadata/share/App.entitlements").unwrap()));
    assert!(
        text(
            &files,
            "NativeFixture.xcodeproj/xcshareddata/xcschemes/NativeFixture.xcscheme"
        )
        .contains("BlueprintIdentifier")
    );
    assert_eq!(files, render_project(&input).unwrap());
}
#[test]
fn edits_of_the_app_target_reach_its_metadata_and_build_phases() {
    let mut input = base();
    let app = &mut input.project.app;
    app.info_plist.insert(
        "NSCameraUsageDescription".into(),
        string("Tom & Jerry's <café>"),
    );
    app.info_plist.insert(
        "UIBackgroundModes".into(),
        PropertyListValue::Array(vec![string("audio"), string("fetch")]),
    );
    app.entitlements
        .insert("aps-environment".into(), string("development"));
    app.sources.push(AppleSource {
        path: AppleBuildPath::Project(ProjectPath::new("Sources/Helper.swift").unwrap()),
        compiler_flags: vec![],
        platform_filters: vec![],
    });
    app.resources.push(AppleResource::Process {
        path: ProjectPath::new("GoogleService-Info.plist").unwrap(),
    });
    app.dependencies.push(AppleDependency::SystemFramework {
        name: "AVFoundation.framework".into(),
        weak: false,
        platform_filters: vec![],
    });
    let flags = "say \"hi\"";
    app.build_settings.insert("FLAGS".into(), setting(flags));
    for path in ["Sources/Helper.swift", "GoogleService-Info.plist"] {
        input.project.files.insert(
            ProjectPath::new(path).unwrap(),
            ProjectFile::Generated {
                entry: FileEntry::text(""),
            },
        );
    }

    let files = render_project(&input).unwrap();
    let info = plist::Value::from_reader_xml(text(&files, "Info.plist").as_bytes()).unwrap();
    assert_eq!(
        info.as_dictionary().unwrap()["NSCameraUsageDescription"].as_string(),
        Some("Tom & Jerry's <café>")
    );
    assert_eq!(
        info.as_dictionary().unwrap()["UIBackgroundModes"].as_array(),
        Some(&vec!["audio".into(), "fetch".into()])
    );
    let entitlements = text(&files, "Metadata/app/App.entitlements");
    let entitlements = plist::Value::from_reader_xml(entitlements.as_bytes()).unwrap();
    assert_eq!(
        entitlements.as_dictionary().unwrap()["aps-environment"].as_string(),
        Some("development")
    );
    let source = text(&files, "NativeFixture.xcodeproj/project.pbxproj");
    for entry in [
        "Helper.swift in Sources",
        "GoogleService-Info.plist in Resources",
        "AVFoundation.framework in Frameworks",
    ] {
        assert!(source.contains(entry), "{entry}:\n{source}");
    }
    let pbx = plist::Value::from_reader_ascii(source.as_bytes()).unwrap();
    let configurations = pbx.as_dictionary().unwrap()["objects"]
        .as_dictionary()
        .unwrap()
        .values()
        .filter_map(|object| {
            object
                .as_dictionary()?
                .get("buildSettings")?
                .as_dictionary()
        })
        .filter(|settings| settings.get("FLAGS").and_then(|v| v.as_string()) == Some(flags));
    assert_eq!(configurations.count(), 2, "Debug and Release");
}
#[test]
fn staged_inputs_affect_fingerprint_and_invalid_output_preserves_existing_project() {
    let root = temp();
    std::fs::write(root.join("input.txt"), "one").unwrap();
    let mut input = base();
    input.app_crate_dir = Some(root.clone());
    input.project.files.insert(
        ProjectPath::new("data.txt").unwrap(),
        ProjectFile::AppFile {
            source: ProjectPath::new("input.txt").unwrap(),
        },
    );
    let out = root.join("gen");
    assert!(sync_project(&out, &input).unwrap());
    assert!(!sync_project(&out, &input).unwrap());
    std::fs::write(root.join("input.txt"), "two").unwrap();
    assert!(sync_project(&out, &input).unwrap());
    let old = std::fs::read(out.join(".whisker-fingerprint")).unwrap();
    input.project.files.insert(
        ProjectPath::new("Info.plist").unwrap(),
        ProjectFile::Generated {
            entry: FileEntry::text("bad"),
        },
    );
    assert!(sync_project(&out, &input).is_err());
    assert_eq!(
        std::fs::read(out.join(".whisker-fingerprint")).unwrap(),
        old
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn application_adopts_single_scene_lifecycle_through_scene_delegate() {
    let files = render_project(&base()).unwrap();
    let plist = plist::Value::from_reader_xml(text(&files, "Info.plist").as_bytes()).unwrap();
    let manifest = plist.as_dictionary().unwrap()["UIApplicationSceneManifest"]
        .as_dictionary()
        .unwrap();
    assert_eq!(
        manifest["UIApplicationSupportsMultipleScenes"].as_boolean(),
        Some(false)
    );
    let roles = manifest["UISceneConfigurations"].as_dictionary().unwrap();
    let configs = roles["UIWindowSceneSessionRoleApplication"]
        .as_array()
        .unwrap();
    assert_eq!(configs.len(), 1);
    let config = configs[0].as_dictionary().unwrap();
    assert_eq!(
        config["UISceneDelegateClassName"].as_string(),
        Some("$(PRODUCT_MODULE_NAME).SceneDelegate")
    );
    let scene = text(&files, "Sources/SceneDelegate.swift");
    for expected in [
        "UIWindow(windowScene:",
        "WhiskerApp.shared.prefersStatusBarHidden(self)",
        "WhiskerApp.shared.preferredStatusBarStyle(self)",
    ] {
        assert!(scene.contains(expected), "{expected}");
    }
    assert!(
        text(&files, "Sources/AppDelegate.swift")
            .contains("UNUserNotificationCenter.current().delegate = WhiskerApp.shared")
    );
    assert!(
        text(&files, "NativeFixture.xcodeproj/project.pbxproj")
            .contains("SceneDelegate.swift in Sources")
    );
}
#[test]
fn iphone_only_app_targets_the_iphone_device_family() {
    let mut config = Config::default();
    config
        .name("NativeFixture")
        .bundle_id("test.whisker.fixture")
        .orientations([whisker_cng::Orientation::Portrait])
        .ios(|ios| {
            ios.devices([whisker_cng::IosDevice::Iphone]);
        });
    let inputs = inputs_from(
        &config,
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
        "native-fixture".into(),
    )
    .unwrap();
    let Project::Ios(project) = inputs.project().unwrap() else {
        panic!()
    };
    let app = &project.app;
    assert_eq!(app.build_settings["TARGETED_DEVICE_FAMILY"], setting("1"));
    assert!(
        !app.info_plist
            .contains_key("UISupportedInterfaceOrientations~ipad")
    );
    assert!(!app.info_plist.contains_key("UIRequiresFullScreen"));
    assert!(base().project.app.build_settings["TARGETED_DEVICE_FAMILY"] == setting("1,2"));
}
#[test]
fn configuration_and_plist_values_are_serialized_without_loss() {
    let mut input = base();
    let app = &mut input.project.app;
    app.info_plist
        .insert("Data".into(), PropertyListValue::Data(vec![0, 255]));
    app.info_plist.insert(
        "Date".into(),
        PropertyListValue::Date("2026-01-01T00:00:00Z".into()),
    );
    app.info_plist.insert(
        "Mixed".into(),
        PropertyListValue::Array(vec![string("a"), PropertyListValue::Integer(2)]),
    );
    app.configurations.insert(
        "Release".into(),
        AppleBuildConfiguration {
            xcconfig: Some(ProjectPath::new("Release.xcconfig").unwrap()),
            settings: [("SWIFT_VERSION".into(), setting("6.0"))].into(),
        },
    );
    let files = render_project(&input).unwrap();
    let plist = plist::Value::from_reader_xml(text(&files, "Info.plist").as_bytes()).unwrap();
    assert_eq!(
        plist.as_dictionary().unwrap()["Data"].as_data(),
        Some(&[0, 255][..])
    );
    assert!(
        text(&files, "NativeFixture.xcodeproj/project.pbxproj")
            .contains("baseConfigurationReference")
    );
    input
        .project
        .app
        .info_plist
        .insert("Bad".into(), PropertyListValue::Real(f64::INFINITY));
    assert!(render_project(&input).is_err());
}
#[test]
fn conditional_links_and_embeds_preserve_the_union_of_target_dependencies() {
    let mut input = with_share();
    let app = &mut input.project.app;
    app.embeds.last_mut().unwrap().platform_filters = vec!["ios".into()];
    app.dependencies.push(AppleDependency::Target {
        target: "share".into(),
        link: false,
        weak: false,
        platform_filters: vec!["maccatalyst".into()],
    });
    let filters = |input: &IosProjectInputs| {
        let files = render_project(input).unwrap();
        let source = text(&files, "NativeFixture.xcodeproj/project.pbxproj");
        let pbx = plist::Value::from_reader_ascii(source.as_bytes()).unwrap();
        let objects = pbx.as_dictionary().unwrap()["objects"]
            .as_dictionary()
            .unwrap();
        let dep = objects
            .values()
            .find(|v| v.as_dictionary().unwrap()["isa"].as_string() == Some("PBXTargetDependency"))
            .unwrap()
            .as_dictionary()
            .unwrap();
        dep.get("platformFilters").map(|v| {
            v.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_string().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        filters(&input),
        Some(vec!["maccatalyst".into(), "ios".into()])
    );
    input
        .project
        .app
        .embeds
        .last_mut()
        .unwrap()
        .platform_filters
        .clear();
    assert_eq!(filters(&input), None);
}
#[test]
fn implicit_configurations_do_not_silently_drop_custom_target_or_scheme_settings() {
    let mut input = base();
    input.project.configurations.clear();
    input.project.default_configuration = None;
    input
        .project
        .app
        .configurations
        .insert("Staging".into(), Default::default());
    assert!(
        render_project(&input)
            .unwrap_err()
            .to_string()
            .contains("unknown target configuration")
    );
    input.project.app.configurations.clear();
    input
        .project
        .schemes
        .get_mut("NativeFixture")
        .unwrap()
        .run_configuration = "Staging".into();
    assert!(
        render_project(&input)
            .unwrap_err()
            .to_string()
            .contains("unknown scheme configuration")
    );
    input
        .project
        .configurations
        .insert("Staging".into(), Default::default());
    input
        .project
        .configurations
        .insert("Release".into(), Default::default());
    input
        .project
        .configurations
        .insert("Debug".into(), Default::default());
    render_project(&input).unwrap();
}
#[test]
#[ignore = "requires Xcode and an iOS Simulator SDK; run explicitly on macOS"]
fn xcode_builds_app_and_embedded_share_extension() {
    let root = temp();
    let mut input = with_share();
    // Compile the target graph in isolation from the separately tested Whisker
    // SDK/Cargo integration; no remote package resolution or signing is needed.
    input.project.swift_packages.clear();
    input.project.files.clear();
    let app = &mut input.project.app;
    app.dependencies.clear();
    app.scripts.clear();
    app.resources.clear();
    app.embeds
        .retain(|e| matches!(e.source, AppleEmbedSource::Target { .. }));
    app.embeds[0].platform_filters = vec!["ios".into()];
    for k in [
        "OTHER_LDFLAGS",
        "FRAMEWORK_SEARCH_PATHS",
        "CODE_SIGN_IDENTITY",
    ] {
        app.build_settings.remove(k);
    }
    app.info_plist.remove("UILaunchStoryboardName");
    for (path, code) in [
        (
            "Sources/AppDelegate.swift",
            "import UIKit\n@main final class AppDelegate: UIResponder, UIApplicationDelegate {}\n",
        ),
        (
            "Sources/SceneDelegate.swift",
            "import UIKit\nfinal class SceneDelegate: UIResponder, UIWindowSceneDelegate {}\n",
        ),
        (
            "Share/ShareViewController.swift",
            "import UIKit\nfinal class ShareViewController: UIViewController {}\n",
        ),
    ] {
        input.project.files.insert(
            ProjectPath::new(path).unwrap(),
            ProjectFile::Generated {
                entry: FileEntry::text(code),
            },
        );
    }
    sync_project(&root, &input).unwrap();
    let output = std::process::Command::new("xcodebuild")
        .args(["-project"])
        .arg(root.join("NativeFixture.xcodeproj"))
        .args([
            "-scheme",
            "NativeFixture",
            "-configuration",
            "Debug",
            "-sdk",
            "iphonesimulator",
            "-destination",
            "generic/platform=iOS Simulator",
            "-derivedDataPath",
        ])
        .arg(root.join("build"))
        .args(["CODE_SIGNING_ALLOWED=NO", "build"])
        .output()
        .unwrap();
    std::fs::write(
        root.join("xcodebuild.log"),
        [output.stdout, output.stderr].concat(),
    )
    .unwrap();
    assert!(
        output.status.success(),
        "xcodebuild failed; inspect {}",
        root.display()
    );
    assert!(
        root.join(
            "build/Build/Products/Debug-iphonesimulator/NativeFixture.app/PlugIns/Share.appex/Share"
        )
        .is_file()
    );
    eprintln!("native fixture built at {}", root.display());
}

#[test]
fn a_link_cannot_replace_a_generated_file() {
    for path in ["Info.plist", "sources", "Info.plist/file", "Free"] {
        let mut inputs = base();
        let source = PackagePath {
            package: "a".into(),
            path: ProjectPath::new("ios").unwrap(),
        };
        let link = ProjectFile::PackageLink { source };
        inputs
            .project
            .files
            .insert(ProjectPath::new(path).unwrap(), link);
        assert_eq!(render_project(&inputs).is_ok(), path == "Free", "{path}");
    }
}
