//! Builds generated Xcode projects, without the Whisker SDK, Cargo, and signing.
#![cfg(all(feature = "generate", target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::process::Command;

use whisker_cng::Config;
use whisker_plugin::{FileEntry, project::*};

struct Root(PathBuf);

impl Root {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("whisker-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("inspect {}", self.0.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn path(path: &str) -> ProjectPath {
    ProjectPath::new(path).unwrap()
}

fn setting(value: &str) -> AppleBuildSetting {
    AppleBuildSetting::String(value.into())
}

fn source(path: AppleBuildPath) -> AppleSource {
    AppleSource {
        path,
        platform_filters: vec![],
        compiler_flags: vec![],
    }
}

fn file(project: &mut AppleProject, at: &str, text: &str) {
    let entry = FileEntry::text(text);
    let file = ProjectFile::Generated { entry };
    project.files.insert(path(at), file);
}

/// Leave of the app only its target, with `main` as its source.
fn only_the_target(project: &mut AppleProject, main: &str) {
    project.swift_packages.clear();
    project.files.clear();
    let app = &mut project.app;
    app.dependencies.clear();
    app.embeds.clear();
    app.scripts.clear();
    app.resources.clear();
    app.info_plist.remove("UILaunchStoryboardName");
    for key in [
        "OTHER_LDFLAGS",
        "FRAMEWORK_SEARCH_PATHS",
        "LIBRARY_SEARCH_PATHS",
        "CODE_SIGN_IDENTITY",
    ] {
        app.build_settings.remove(key);
    }
    app.sources = vec![source(AppleBuildPath::Project(path("Sources/main.swift")))];
    file(project, "Sources/main.swift", main);
}

fn add_product(project: &mut AppleProject, name: &str, kind: &str, destination: &str, code: &str) {
    let at = format!("{name}/main.swift");
    file(project, &at, code);
    let string = |value: &str| PropertyListValue::String(value.into());
    let target = AppleTarget {
        product_name: name.into(),
        product_type: Some(format!("com.apple.product-type.{kind}")),
        sources: vec![source(AppleBuildPath::Project(path(&at)))],
        info_plist: [
            ("CFBundleIdentifier", "$(PRODUCT_BUNDLE_IDENTIFIER)"),
            ("CFBundleExecutable", "$(EXECUTABLE_NAME)"),
            ("CFBundleShortVersionString", "0.1.0"),
            ("CFBundleVersion", "1"),
        ]
        .map(|(key, value)| (key.into(), string(value)))
        .into(),
        build_settings: [(
            "PRODUCT_BUNDLE_IDENTIFIER".into(),
            setting(&format!("test.whisker.fixture.{name}")),
        )]
        .into(),
        ..Default::default()
    };
    project.targets.insert(name.into(), target);
    embed(
        project,
        AppleEmbedSource::Target {
            target: name.into(),
        },
        destination,
    );
}

fn embed(project: &mut AppleProject, source: AppleEmbedSource, destination: &str) {
    project.app.embeds.push(AppleEmbed {
        source,
        platform_filters: vec![],
        destination: path(destination),
        code_sign_on_copy: false,
        remove_headers_on_copy: false,
    });
}

/// Resources that Xcode compiles, and a source file that a script writes.
fn add_compiled_inputs(project: &mut AppleProject) {
    file(
        project,
        "Notes.xcdatamodeld/Notes.xcdatamodel/contents",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<model type="com.apple.IDECoreDataModeler.DataModel" documentVersion="1.0" lastSavedToolsVersion="22222" systemVersion="23A344" minimumToolsVersion="Automatic" sourceLanguage="Swift" userDefinedModelVersionIdentifier="">
<entity name="Note" representedClassName="Note" syncable="YES"><attribute name="text" optional="YES" attributeType="String"/></entity>
</model>"#,
    );
    file(
        project,
        "Localizable.xcstrings",
        r#"{"sourceLanguage":"en","version":"1.0","strings":{"hello":{"localizations":{"ja":{"stringUnit":{"state":"translated","value":"こんにちは"}}}}}}"#,
    );
    for resource in ["Notes.xcdatamodeld", "Localizable.xcstrings"] {
        let path = path(resource);
        project.app.resources.push(AppleResource::Process { path });
    }
    let generated = AppleBuildPath::Expression {
        expression: "$(DERIVED_FILE_DIR)/Generated.swift".into(),
    };
    project.app.sources.push(source(generated.clone()));
    project.app.scripts.push(AppleBuildScript {
        name: "Generate".into(),
        position: AppleScriptPosition::BeforeSources,
        shell: "/bin/sh".into(),
        script: "echo 'let generated: Int32 = 1' > \"$SCRIPT_OUTPUT_FILE_0\"\n".into(),
        inputs: vec![],
        outputs: vec![generated],
        input_file_lists: vec![],
        output_file_lists: vec![],
        based_on_dependency_analysis: None,
    });
}

/// Link and embed an XCFramework that is a folder of the app crate.
fn add_xcframework(project: &mut AppleProject, crate_dir: &Path, sdk: &str, target: &str) {
    std::fs::write(crate_dir.join("answer.c"), "int answer(void) { return 1; }").unwrap();
    run(Command::new("xcrun")
        .args(["--sdk", sdk, "clang", "-dynamiclib", "-target", target])
        .args(["answer.c", "-install_name", "@rpath/libAnswer.dylib"])
        .args(["-o", "libAnswer.dylib"])
        .current_dir(crate_dir));
    run(Command::new("xcodebuild")
        .args(["-create-xcframework", "-library", "libAnswer.dylib"])
        .args(["-output", "Answer.xcframework"])
        .current_dir(crate_dir));
    let at = path("Vendor/Answer.xcframework");
    let source = path("Answer.xcframework");
    let copy = ProjectFile::AppDirectory { source };
    project.files.insert(at.clone(), copy);
    project.app.dependencies.push(AppleDependency::File {
        path: at.clone(),
        weak: false,
        platform_filters: vec![],
    });
    embed(project, AppleEmbedSource::File { path: at }, "Frameworks");
}

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The built app.
fn build(root: &Path, sdk: &str, destination: &str, products: &str) -> PathBuf {
    run(Command::new("xcodebuild")
        .args(["-project", "Fixture.xcodeproj", "-scheme", "Fixture"])
        .args(["-configuration", "Debug", "-sdk", sdk])
        .args(["-destination", destination, "-derivedDataPath", "build"])
        .args(["-quiet", "ARCHS=arm64", "CODE_SIGNING_ALLOWED=NO", "build"])
        .current_dir(root));
    root.join("build/Build/Products")
        .join(products)
        .join("Fixture.app")
}

fn assert_files(app: &Path, files: &[&str]) {
    for file in files {
        assert!(app.join(file).is_file(), "{file} is not in the app");
    }
}

fn config() -> Config {
    let mut config = Config::default();
    config.name("Fixture").bundle_id("test.whisker.fixture");
    config
}

const MAIN: &str =
    "@_silgen_name(\"answer\") func answer() -> Int32\nprint(answer() + generated)\n";

#[test]
#[ignore = "requires Xcode and an iOS Simulator SDK"]
fn xcode_builds_an_ios_app_with_extensions_a_framework_and_resources() {
    use whisker_cng::ios::*;
    let inputs = inputs_from(&config(), "/workspace".into(), "fixture".into()).unwrap();
    let Project::Ios(mut project) = inputs.project().unwrap() else {
        panic!()
    };
    let root = Root::new("ios-app");
    only_the_target(&mut project, MAIN);
    add_compiled_inputs(&mut project);
    let crate_dir = Root::new("ios-crate");
    add_xcframework(
        &mut project,
        &crate_dir.0,
        "iphonesimulator",
        "arm64-apple-ios15.0-simulator",
    );
    let class = "import Foundation\nfinal class Entry: NSObject {}\n";
    add_product(&mut project, "Share", "app-extension", "PlugIns", class);
    // A type without an entry in the renderer.
    add_product(
        &mut project,
        "Stickers",
        "app-extension.messages",
        "PlugIns",
        class,
    );
    sync_project(
        &root.0,
        &IosProjectInputs {
            project: *project,
            packages: Default::default(),
            project_name: "Fixture".into(),
            app_crate_dir: Some(crate_dir.0.clone()),
            cargo_selection: Default::default(),
            template_version: 1,
        },
    )
    .unwrap();
    let app = build(
        &root.0,
        "iphonesimulator",
        "generic/platform=iOS Simulator",
        "Debug-iphonesimulator",
    );
    assert_files(
        &app,
        &[
            "Fixture",
            "PlugIns/Share.appex/Share",
            "PlugIns/Stickers.appex/Stickers",
            "Frameworks/libAnswer.dylib",
            "Notes.momd/Notes.mom",
            "ja.lproj/Localizable.strings",
        ],
    );
}

#[test]
#[ignore = "requires Xcode"]
fn xcode_builds_a_macos_app_with_an_xpc_service_a_framework_and_resources() {
    use whisker_cng::macos::*;
    let inputs = inputs_from(
        &config(),
        "fixture".into(),
        "/fixture".into(),
        "/workspace".into(),
    )
    .unwrap();
    let Project::Macos(mut project) = inputs.project().unwrap() else {
        panic!()
    };
    let root = Root::new("macos-app");
    only_the_target(&mut project, MAIN);
    let mut icon = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(16, 16)
        .write_to(&mut icon, image::ImageFormat::Png)
        .unwrap();
    let entry = FileEntry::binary(icon.get_ref());
    project.files.insert(
        path("AppIcon.iconset/icon_16x16.png"),
        ProjectFile::Generated { entry },
    );
    let path = path("AppIcon.iconset");
    project.app.resources.push(AppleResource::Process { path });
    add_compiled_inputs(&mut project);
    let crate_dir = Root::new("macos-crate");
    add_xcframework(
        &mut project,
        &crate_dir.0,
        "macosx",
        "arm64-apple-macos14.0",
    );
    // A type without an entry in the renderer.
    add_product(
        &mut project,
        "Worker",
        "xpc-service",
        "Contents/XPCServices",
        "print(1)\n",
    );
    sync_project(
        &root.0,
        &MacosProjectInputs {
            project: *project,
            packages: Default::default(),
            project_name: "Fixture".into(),
            app_crate_dir: Some(crate_dir.0.clone()),
            cargo_selection: Default::default(),
            template_version: 1,
        },
    )
    .unwrap();
    let app = build(&root.0, "macosx", "platform=macOS", "Debug").join("Contents");
    assert_files(
        &app,
        &[
            "MacOS/Fixture",
            "XPCServices/Worker.xpc/Contents/MacOS/Worker",
            "Frameworks/libAnswer.dylib",
            "Resources/AppIcon.icns",
            "Resources/Notes.momd/Notes.mom",
            "Resources/ja.lproj/Localizable.strings",
        ],
    );
    let output = Command::new(app.join("MacOS/Fixture")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "2\n");
}
