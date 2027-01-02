#![cfg(feature = "generate")]
use std::path::{Path, PathBuf};
use whisker_cng::{Config, ProjectEngine, android::*};
use whisker_plugin::{FileEntry, Plugin, project::*};

fn application_inputs() -> AndroidInputs {
    let mut config = Config::default();
    config.name("IR & App").bundle_id("test.ir.app");
    inputs_for(&config)
}
fn inputs_for(config: &Config) -> AndroidInputs {
    inputs_from(
        config,
        "ir_app".into(),
        PathBuf::from("../.."),
        "ir-app".into(),
        "0.1.25".into(),
        "0.5.0".into(),
        "https://example.invalid/maven".into(),
    )
    .unwrap()
}
fn base() -> AndroidProjectInputs {
    AndroidProjectInputs {
        project: {
            let Project::Android(project) = application_inputs().project().unwrap() else {
                panic!()
            };
            *project
        },
        packages: Default::default(),
        app_crate_dir: None,
        cargo_selection: Default::default(),
        template_version: 40,
    }
}
fn text(files: &std::collections::BTreeMap<ProjectPath, FileEntry>, path: &str) -> String {
    String::from_utf8(files[&ProjectPath::new(path).unwrap()].to_bytes().unwrap()).unwrap()
}
fn temp() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "whisker-android-project-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn manifest_for(config: &Config) -> String {
    let Project::Android(project) = inputs_for(config).project().unwrap() else {
        panic!()
    };
    let mut input = base();
    input.project = *project;
    text(
        &render_project(&input).unwrap(),
        "app/src/main/AndroidManifest.xml",
    )
}
#[test]
fn main_activity_survives_rotation_and_honours_orientations() {
    let mut config = Config::default();
    config.name("App").bundle_id("test.app");
    let manifest = manifest_for(&config);
    assert!(manifest.contains("android:configChanges=\"orientation|screenSize|"));
    assert!(!manifest.contains("android:screenOrientation"));

    config.orientations([whisker_cng::Orientation::Portrait]);
    let manifest = manifest_for(&config);
    assert!(manifest.contains("android:screenOrientation=\"portrait\""));
}
#[test]
fn published_sdk_coordinates_follow_the_app_sdk_version_in_every_module() {
    let root = text(&render_project(&base()).unwrap(), "build.gradle.kts");
    assert!(root.contains(
        r#"requested.name == "whisker-module-android") {
                    useVersion("0.1.25")"#
    ));
    assert!(!root.contains("{{"));
}
#[test]
fn edits_of_the_app_reach_the_manifest_the_build_script_and_the_files() {
    let mut input = base();
    let app = &mut input.project.app;
    let camera = [("android:name", "android.permission.CAMERA")];
    app.manifest.element("uses-permission", &camera);
    app.manifest.element("uses-permission", &camera);
    let application = app.manifest.element("application", &[]);
    application
        .attributes
        .insert("android:theme".into(), "@style/MyTheme".into());
    let key = [("android:name", "maps.key"), ("android:value", "a\"b")];
    application.element("meta-data", &key);
    app.build.plugins.push(GradlePlugin {
        id: "example.plugin".into(),
        version: None,
        alias: None,
        apply: true,
    });
    let raw = "alias(libs.plugins.native)";
    app.build.plugin_statements.push(raw.into());
    app.dependencies.push(GradleDependency {
        configuration: "kapt".into(),
        source: GradleDependencySource::Maven("example:processor:1".into()),
    });
    let mut script = FileEntry::binary(&[0, 1, 0xfe, 0xff]);
    script.mode = Some(0o755);
    let path = ProjectPath::new("app/src/main/assets/tool").unwrap();
    input
        .project
        .files
        .insert(path, ProjectFile::Generated { entry: script });

    let out = temp();
    sync_project(&out, &input).unwrap();
    let read = |path: &str| std::fs::read_to_string(out.join(path)).unwrap();
    let manifest = read("app/src/main/AndroidManifest.xml");
    assert_eq!(manifest.matches("android.permission.CAMERA").count(), 1);
    assert_eq!(manifest.matches("android:theme=").count(), 1);
    assert!(manifest.contains("@style/MyTheme") && manifest.contains("IR &amp; App"));
    assert!(manifest.contains("a&quot;b"), "{manifest}");
    let gradle = read("app/build.gradle.kts");
    for line in [
        "id(\"example.plugin\")",
        raw,
        "add(\"kapt\", \"example:processor:1\")",
    ] {
        assert!(gradle.contains(line), "{line}:\n{gradle}");
    }
    let file = out.join("app/src/main/assets/tool");
    assert_eq!(std::fs::read(&file).unwrap(), [0, 1, 0xfe, 0xff]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
    std::fs::remove_dir_all(out).unwrap();
}
#[test]
fn extra_modules_variants_and_scoped_files_are_rendered() {
    let mut input = base();
    let mut build = input.project.app.android.clone();
    build.namespace = "test.ir.library".into();
    build.statements.clear();
    build.default_config_statements.clear();
    build.sdk.compile = Some(AndroidCompileSdk::Release {
        api: 35,
        minor: None,
        extension: Some(1),
    });
    build.variants.flavor_dimensions = vec!["environment".into()];
    build.variants.product_flavors.insert(
        "staging".into(),
        AndroidProductFlavor {
            dimension: "environment".into(),
            matching_fallbacks: vec!["demo".into()],
            missing_dimension_strategies: Default::default(),
            values: AndroidVariantValues {
                manifest_placeholders: [("host".into(), "\"example.invalid\"".into())].into(),
                ..Default::default()
            },
            statements: vec![],
        },
    );
    build.default_config.build_config_fields.insert(
        "ENABLED".into(),
        AndroidBuildConfigField {
            type_name: "boolean".into(),
            value: "\"true\"".into(),
        },
    );
    build.default_config.res_values.insert(
        "string".into(),
        [("label".into(), "\"Label\"".into())].into(),
    );
    build.source_sets.clear();
    build.source_sets.insert(
        "main".into(),
        AndroidSourceSet {
            manifest: Some(XmlElement::new("manifest")),
            sources: vec![ProjectPath::new("shared/kotlin").unwrap()],
            ..Default::default()
        },
    );
    let library = AndroidModule {
        directory: ProjectPath::new("native/library").unwrap(),
        kind: AndroidModuleKind::Library(build),
        build: GradleBuildScript {
            plugins: vec![GradlePlugin {
                id: "com.android.library".into(),
                version: None,
                alias: None,
                apply: true,
            }],
            ..Default::default()
        },
        dependencies: vec![],
    };
    input.project.modules.insert(":library".into(), library);
    input.project.app.dependencies.push(GradleDependency {
        configuration: "implementation".into(),
        source: GradleDependencySource::Project(":library".into()),
    });
    input.project.modules.insert(
        ":tool".into(),
        AndroidModule {
            directory: ProjectPath::new("tools").unwrap(),
            kind: AndroidModuleKind::Jvm,
            build: GradleBuildScript {
                plugins: vec![GradlePlugin {
                    id: "java-library".into(),
                    version: None,
                    alias: None,
                    apply: true,
                }],
                ..Default::default()
            },
            dependencies: vec![],
        },
    );
    let files = render_project(&input).unwrap();
    assert!(
        text(&files, "settings.gradle.kts")
            .contains("project(\":library\").projectDir = file(\"native/library\")")
    );
    let script = text(&files, "native/library/build.gradle.kts");
    assert!(script.contains("compileSdk = 35") && script.contains("compileSdkExtension = 1"));
    assert!(!script.contains("applicationId"));
    assert!(script.contains("buildConfigField(\"boolean\", \"ENABLED\", \"true\")"));
    assert!(script.contains("resValue(\"string\", \"label\", \"Label\")"));

    assert!(
        script.contains("dimension = \"environment\"")
            && script.contains("rootProject.file(\"shared/kotlin\")")
    );
    assert!(!text(&files, "tools/build.gradle.kts").contains("android {"));
    assert!(text(&files, "app/build.gradle.kts").contains("project(\":library\")"));
    assert!(
        files.contains_key(
            &ProjectPath::new("native/library/src/main/AndroidManifest.xml").unwrap()
        )
    );
}
#[test]
fn a_module_of_a_package_is_included_from_the_folder_of_the_package() {
    let dir = temp();
    let folder = dir.join("android");
    std::fs::create_dir_all(&folder).unwrap();
    let mut input = base();
    input.packages = [("a-notes".to_owned(), dir.clone())].into_iter().collect();
    input.project.package_modules.insert(
        ":a-notes".into(),
        PackagePath {
            package: "a-notes".into(),
            path: ProjectPath::new("android").unwrap(),
        },
    );
    input.project.app.dependencies.push(GradleDependency {
        configuration: "implementation".into(),
        source: GradleDependencySource::Project(":a-notes".into()),
    });
    let error = render_project(&input).unwrap_err().to_string();
    assert!(error.contains("has no build script"), "{error}");

    std::fs::write(folder.join("build.gradle.kts"), "").unwrap();
    let files = render_project(&input).unwrap();
    let included = format!(
        "includePackageModule(\":a-notes\", file({:?}))\n",
        folder.display().to_string()
    );
    assert!(text(&files, "settings.gradle.kts").contains(&included));
    assert!(text(&files, "app/build.gradle.kts").contains("project(\":a-notes\")"));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn staged_directory_content_changes_invalidate_fingerprint_and_failures_preserve_output() {
    let dir = temp();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/file.txt"), "one").unwrap();
    let mut input = base();
    input.app_crate_dir = Some(dir.clone());
    input.project.files.insert(
        ProjectPath::new("app/src/main/assets").unwrap(),
        ProjectFile::AppDirectory {
            source: ProjectPath::new("assets").unwrap(),
        },
    );
    let out = dir.join("gen/android");
    assert!(sync_project(&out, &input).unwrap());
    assert!(!sync_project(&out, &input).unwrap());
    std::fs::write(dir.join("assets/file.txt"), "two").unwrap();
    assert!(sync_project(&out, &input).unwrap());
    assert_eq!(
        std::fs::read_to_string(out.join("app/src/main/assets/file.txt")).unwrap(),
        "two"
    );
    let before = std::fs::read(out.join(".whisker-fingerprint")).unwrap();
    input.project.files.insert(
        ProjectPath::new("app/build.gradle.kts").unwrap(),
        ProjectFile::Generated {
            entry: FileEntry::text("mask structured build"),
        },
    );
    assert!(
        sync_project(&out, &input)
            .unwrap_err()
            .to_string()
            .contains("multiple owners")
    );
    assert_eq!(
        before,
        std::fs::read(out.join(".whisker-fingerprint")).unwrap()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn unresolved_xml_prefix_and_unsupported_backend_fields_fail_explicitly() {
    let mut input = base();
    input.project.app.android.sdk.compile = Some(AndroidCompileSdk::Release {
        api: 36,
        minor: Some(1),
        extension: None,
    });
    assert!(format!("{:#}", render_project(&input).unwrap_err()).contains("minor compile"));
    let mut input = base();
    input
        .project
        .app
        .manifest
        .attributes
        .insert("tools:node".into(), "merge".into());
    assert!(
        render_project(&input)
            .unwrap_err()
            .to_string()
            .contains("unbound XML prefix")
    );
}

struct EditApplication;
impl Plugin for EditApplication {
    const NAME: &'static str = "a-edit-application";
    type Config = ();
    fn apply(&self, project: &mut Project, _: &Path, _: &()) -> anyhow::Result<()> {
        let Project::Android(project) = project else {
            unreachable!()
        };
        project.app.application_id = "test.changed.id".into();
        project.app.android.sdk.min = Some(AndroidApiLevel::Release(28));
        // The ABI filter is a plain statement, so a project can drop it.
        project
            .app
            .android
            .default_config_statements
            .retain(|statement| !statement.contains("abiFilters"));
        project
            .files
            .remove(&ProjectPath::new("app/src/main/res/values/colors.xml")?);
        Ok(())
    }
}

#[test]
fn a_plugin_can_change_and_remove_standard_declarations() {
    let mut engine = ProjectEngine::new(".");
    engine.register(EditApplication);
    let result = engine
        .compose(&Config::default(), application_inputs().project().unwrap())
        .unwrap();
    let Project::Android(project) = result.project else {
        panic!()
    };
    let files = render_project(&AndroidProjectInputs {
        project: *project,
        ..base()
    })
    .unwrap();
    let script = text(&files, "app/build.gradle.kts");
    assert!(script.contains("applicationId = \"test.changed.id\""));
    assert!(script.contains("minSdk = 28"));
    assert!(script.contains("versionCode = "));
    assert!(!script.contains("abiFilters"));
    assert!(!files.contains_key(&ProjectPath::new("app/src/main/res/values/colors.xml").unwrap()));
}
