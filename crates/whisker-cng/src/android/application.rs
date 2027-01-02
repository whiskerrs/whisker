//! Whisker's Android application policy, expressed as project declarations.
use super::*;
use whisker_plugin::project::*;

impl AndroidInputs {
    /// The standard project, before any plugin edits it.
    pub fn project(&self) -> Result<Project> {
        Ok(Project::Android(Box::new(declarations(self)?)))
    }
}

pub(super) fn declarations(inputs: &AndroidInputs) -> Result<AndroidProject> {
    crate::background::AppBackground::parse(&inputs.background)?;
    anyhow::ensure!(
        inputs.application_id.split('.').all(|part| {
            !part.is_empty()
                && part.chars().enumerate().all(|(i, c)| {
                    c == '_' || c.is_ascii_alphabetic() || i > 0 && c.is_ascii_digit()
                })
        }),
        "Android application ID must contain valid package identifiers"
    );

    anyhow::ensure!(
        inputs.main_activity_url_schemes.iter().all(|scheme| {
            !scheme.is_empty()
                && scheme.bytes().enumerate().all(|(index, byte)| {
                    byte.is_ascii_alphabetic()
                        || index > 0
                            && (byte.is_ascii_digit() || matches!(byte, b'+' | b'-' | b'.'))
                })
        }),
        "registered Android URL schemes must follow URI scheme syntax"
    );
    let mut vars = template_vars(inputs);
    // These substitutions occur inside Kotlin string literals in the Host
    // snippets; model-owned IDs/metadata are rendered separately below.
    for key in [
        "whisker_workspace_path",
        "whisker_host_sdk_path",
        "whisker_user_package",
        "whisker_sdk_version",
        "whisker_gradle_plugin_version",
        "rust_lib_name",
    ] {
        let quoted = super::project_render::quote(&vars[key]);
        vars.insert(key, quoted[1..quoted.len() - 1].to_owned());
    }

    let repositories = |portal: bool| {
        let mut repos = vec![GradleRepository {
            id: "whisker".into(),
            // A 503 from GitHub Pages disables the repository and fails the build, so it must
            // never be asked for anything it does not host.
            expression: format!(
                r#"maven {{ url = uri({}); content {{ includeGroupByRegex("""rs\.whisker(\..+)?""") }} }}"#,
                super::project_render::quote(&inputs.whisker_maven_url)
            ),
        }];
        if portal {
            repos.push(GradleRepository {
                id: "gradlePluginPortal".into(),
                expression: "gradlePluginPortal()".into(),
            });
        }
        repos.extend(["google", "mavenCentral"].map(|id| GradleRepository {
            id: id.into(),
            expression: format!("{id}()"),
        }));
        repos
    };
    let mut build = AndroidBuild {
        namespace: inputs.application_id.clone(),
        sdk: AndroidSdk {
            compile: Some(AndroidCompileSdk::Release {
                api: inputs.target_sdk,
                minor: None,
                extension: None,
            }),
            min: Some(AndroidApiLevel::Release(inputs.min_sdk)),
            target: Some(AndroidApiLevel::Release(inputs.target_sdk)),
        },
        default_config: Default::default(),
        default_config_statements: vec![
            format!(
                "versionCode = {}\nversionName = {}",
                inputs.build_number,
                super::project_render::quote(&inputs.version)
            ),
            // Whisker builds only arm64-v8a. Without the filter, a dependency's
            // other ABIs (x86, x86_64, armeabi-v7a) are packaged too, and the
            // app cannot start on those devices anyway.
            "ndk {\n    abiFilters += listOf(\"arm64-v8a\")\n}".into(),
        ],
        variants: Default::default(),
        source_sets: Default::default(),
        statements: vec![render(
            include_str!("../templates/android/host-android.gradle.kts"),
            &vars,
        )?],
    };
    // Signing local variables and build types share lexical scope. Keep this
    // native policy together, after the structured variants in the renderer.
    for name in ["debug", "release"] {
        build.variants.build_types.insert(
            name.into(),
            AndroidBuildType {
                statements: vec!["isMinifyEnabled = false".into()],
                ..Default::default()
            },
        );
    }
    build.statements.push("buildTypes {\n    getByName(\"release\") {\n        if (whiskerKeystore != null) { signingConfig = signingConfigs.getByName(\"whiskerRelease\") }\n    }\n}".into());
    build.source_sets.insert(
        "debug".into(),
        AndroidSourceSet {
            manifest: Some(element(
                "manifest",
                &[
                    (
                        "xmlns:android",
                        "http://schemas.android.com/apk/res/android",
                    ),
                    ("xmlns:tools", "http://schemas.android.com/tools"),
                ],
                vec![element(
                    "application",
                    &[
                        ("android:usesCleartextTraffic", "true"),
                        ("tools:replace", "android:usesCleartextTraffic"),
                    ],
                    vec![],
                )],
            )),
            ..Default::default()
        },
    );
    build.source_sets.insert(
        "main".into(),
        AndroidSourceSet {
            sources: vec![
                ProjectPath::new("app/src/main/java")?,
                ProjectPath::new("app/src/main/kotlin")?,
            ],
            ..Default::default()
        },
    );
    let mut app = AndroidApp {
        application_id: inputs.application_id.clone(),
        manifest: manifest(inputs),
        android: build,
        dynamic_features: vec![],
        asset_packs: vec![],
        build: GradleBuildScript {
            plugins: [
                "com.android.application",
                "org.jetbrains.kotlin.android",
                "rs.whisker.gradle",
            ]
            .map(|id| plugin(id, None, true))
            .into(),
            ..Default::default()
        },
        dependencies: vec![GradleDependency {
            configuration: "implementation".into(),
            source: GradleDependencySource::Maven("androidx.activity:activity:1.8.2".into()),
        }],
    };
    app.build.statements.push(render(
        include_str!("../templates/android/host-app.gradle.kts"),
        &vars,
    )?);
    app.build.statements.push(format!("dependencies {{\n    if (rootProject.findProject(\":whisker-runtime\") != null) {{\n        implementation(project(\":whisker-runtime\"))\n    }} else {{\n        implementation({})\n    }}\n}}", super::project_render::quote(&format!("rs.whisker:whisker-runtime-android:{}", inputs.whisker_sdk_version))));
    let mut project = AndroidProject {
        app,
        modules: BTreeMap::new(),
        package_modules: BTreeMap::new(),
        settings: GradleSettings {
            plugin_management: GradlePluginManagement {
                statements: vec![render(
                    include_str!("../templates/android/local-plugin-management.gradle.kts"),
                    &vars,
                )?],
                repositories: repositories(true),
                plugins: [(
                    "rs.whisker.gradle".into(),
                    inputs.whisker_gradle_plugin_version.clone(),
                )]
                .into(),
                ..Default::default()
            },
            dependency_resolution: GradleDependencyResolution {
                repositories_mode: Some(GradleRepositoriesMode::FailOnProjectRepos),
                repositories: repositories(false),
                ..Default::default()
            },
            statements: vec![
                format!(
                    "rootProject.name = {}",
                    super::project_render::quote(&project_name(&inputs.app_name))
                ),
                render(
                    include_str!("../templates/android/host-settings.gradle.kts"),
                    &vars,
                )?,
            ],
            ..Default::default()
        },
        root_build: GradleBuildScript {
            plugins: vec![
                plugin("com.android.application", Some("8.10.1"), false),
                plugin("com.android.library", Some("8.10.1"), false),
                plugin("org.jetbrains.kotlin.android", Some("2.0.21"), false),
            ],
            statements: vec![render(
                include_str!("../templates/android/host-root.gradle.kts"),
                &vars,
            )?],
            ..Default::default()
        },
        properties: GRADLE_PROPERTIES
            .lines()
            .filter_map(|s| s.split_once('='))
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
        files: BTreeMap::new(),
    };
    let activity = format!(
        "app/src/main/kotlin/{}/MainActivity.kt",
        inputs.application_id.replace('.', "/")
    );
    for (path, template) in [
        (activity.as_str(), MAIN_ACTIVITY_KT),
        (
            "app/src/main/kotlin/rs/whisker/runtime/generated/AppRustLibrary.kt",
            APP_RUST_LIBRARY_KT,
        ),
        ("app/src/main/res/values/colors.xml", COLORS_XML),
        ("app/src/main/res/values/styles.xml", STYLES_XML),
        ("app/src/main/res/values-v31/styles.xml", STYLES_V31_XML),
        (
            "gradle/wrapper/gradle-wrapper.properties",
            GRADLE_WRAPPER_PROPERTIES,
        ),
    ] {
        project.files.insert(
            ProjectPath::new(path)?,
            ProjectFile::Generated {
                entry: FileEntry::text(render(template, &vars)?),
            },
        );
    }
    let mut wrapper = FileEntry::text(GRADLEW);
    wrapper.mode = Some(0o755);
    for (path, entry) in [
        ("gradlew", wrapper),
        ("gradlew.bat", FileEntry::text(GRADLEW_BAT)),
        (
            "gradle/wrapper/gradle-wrapper.jar",
            FileEntry::binary(GRADLE_WRAPPER_JAR),
        ),
    ] {
        project
            .files
            .insert(ProjectPath::new(path)?, ProjectFile::Generated { entry });
    }
    Ok(project)
}

pub(super) fn plugin(id: &str, version: Option<&str>, apply: bool) -> GradlePlugin {
    GradlePlugin {
        id: id.into(),
        version: version.map(Into::into),
        alias: None,
        apply,
    }
}
pub(crate) fn element(name: &str, attrs: &[(&str, &str)], children: Vec<XmlElement>) -> XmlElement {
    XmlElement {
        name: name.into(),
        attributes: attrs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
        children: children.into_iter().map(XmlNode::Element).collect(),
    }
}
fn manifest(i: &AndroidInputs) -> XmlElement {
    let mut activity = element(
        "activity",
        &[
            ("android:name", ".MainActivity"),
            ("android:exported", "true"),
            ("android:windowSoftInputMode", "adjustResize"),
            // A recreated Activity would start a fresh Rust runtime and drop all app state.
            (
                "android:configChanges",
                "orientation|screenSize|screenLayout|smallestScreenSize|keyboard|keyboardHidden|navigation",
            ),
        ],
        vec![element(
            "intent-filter",
            &[],
            vec![
                element(
                    "action",
                    &[("android:name", "android.intent.action.MAIN")],
                    vec![],
                ),
                element(
                    "category",
                    &[("android:name", "android.intent.category.LAUNCHER")],
                    vec![],
                ),
            ],
        )],
    );
    if let Some(orientation) = &i.main_activity_screen_orientation {
        activity
            .attributes
            .insert("android:screenOrientation".into(), orientation.clone());
    }
    if !i.main_activity_url_schemes.is_empty() {
        activity
            .attributes
            .insert("android:launchMode".into(), "singleTask".into());
        let mut children = vec![
            element(
                "action",
                &[("android:name", "android.intent.action.VIEW")],
                vec![],
            ),
            element(
                "category",
                &[("android:name", "android.intent.category.DEFAULT")],
                vec![],
            ),
            element(
                "category",
                &[("android:name", "android.intent.category.BROWSABLE")],
                vec![],
            ),
        ];
        children.extend(
            i.main_activity_url_schemes
                .iter()
                .map(|s| element("data", &[("android:scheme", s)], vec![])),
        );
        activity
            .children
            .push(XmlNode::Element(element("intent-filter", &[], children)));
    }
    let app = element(
        "application",
        &[
            ("android:label", &i.app_name),
            ("android:usesCleartextTraffic", "false"),
            ("android:theme", "@style/Theme.Whisker"),
        ],
        vec![activity],
    );
    let mut root = element(
        "manifest",
        &[(
            "xmlns:android",
            "http://schemas.android.com/apk/res/android",
        )],
        vec![],
    );
    root.children.push(XmlNode::Element(app));
    root
}
