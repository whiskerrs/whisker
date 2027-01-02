use whisker_cng::project::{
    AppleBuildPath, AppleBuildSetting, AppleEmbed, AppleEmbedSource, AppleProject, AppleSource,
    AppleTarget, ProjectFile, ProjectPath, PropertyListValue, XmlElement, XmlNode,
};
use whisker_cng::{Config, Project};

fn main() {
    whisker_cng::run(configure);
}

fn configure(app: &mut Config) {
    app.name("Mobile Link Test")
        .bundle_id("rs.whisker.mobilelinktest")
        .version("0.0.0")
        .build_number(1)
        .android(|android| {
            android.min_sdk(24).target_sdk(34);
        })
        .ios(|ios| {
            ios.scheme("MobileLinkTest").deployment_target("15.0");
        });

    app.project(|project| {
        match project {
            Project::Ios(ios) => {
                ios.app.info_plist.insert(
                    "UIBackgroundModes".into(),
                    PropertyListValue::Array(vec![PropertyListValue::String("fetch".into())]),
                );
                add_widget(ios, "IPHONEOS_DEPLOYMENT_TARGET", "17.0");
            }
            Project::Macos(macos) => add_widget(macos, "MACOSX_DEPLOYMENT_TARGET", "14.0"),
            _ => {}
        }
        Ok(())
    });

    // The widget and the manifest entries that plugins often need.
    app.project(|project| {
        let Project::Android(android) = project else {
            return Ok(());
        };
        for (path, source) in [
            (
                "kotlin/rs/whisker/mobilelinktest/LinkTestWidget.kt",
                "LinkTestWidget.kt",
            ),
            (
                "res/xml/link_test_widget.xml",
                "res/xml/link_test_widget.xml",
            ),
            (
                "res/layout/link_test_widget.xml",
                "res/layout/link_test_widget.xml",
            ),
        ] {
            android.files.insert(
                ProjectPath::new(format!("app/src/main/{path}"))?,
                ProjectFile::AppFile {
                    source: ProjectPath::new(format!("widget/android/{source}"))?,
                },
            );
        }

        let manifest = &mut android.app.manifest;
        let camera = [("android:name", "android.hardware.camera")];
        manifest
            .element("uses-feature", &camera)
            .attributes
            .insert("android:required".into(), "false".into());
        manifest
            .element("queries", &[])
            .element("package", &[("android:name", "com.example.maps")]);

        let application = manifest.element("application", &[]);
        application
            .attributes
            .insert("android:largeHeap".into(), "true".into());
        application.element(
            "meta-data",
            &[
                ("android:name", "test.key"),
                ("android:value", "test-value"),
            ],
        );

        let activity = application.element("activity", &[("android:name", ".MainActivity")]);
        activity
            .attributes
            .insert("android:windowSoftInputMode".into(), "adjustPan".into());
        let mut link = XmlElement::new("intent-filter");
        link.element("action", &[("android:name", "android.intent.action.VIEW")]);
        link.element(
            "category",
            &[("android:name", "android.intent.category.DEFAULT")],
        );
        link.element(
            "category",
            &[("android:name", "android.intent.category.BROWSABLE")],
        );
        link.element("data", &[("android:scheme", "linktest")]);
        activity.children.push(XmlNode::Element(link));

        let receiver = application.element(
            "receiver",
            &[
                ("android:name", ".LinkTestWidget"),
                ("android:exported", "false"),
            ],
        );
        receiver.element("intent-filter", &[]).element(
            "action",
            &[("android:name", "android.appwidget.action.APPWIDGET_UPDATE")],
        );
        receiver.element(
            "meta-data",
            &[
                ("android:name", "android.appwidget.provider"),
                ("android:resource", "@xml/link_test_widget"),
            ],
        );
        Ok(())
    });
}

fn add_widget(project: &mut AppleProject, deployment_target: &str, version: &str) {
    let path = |path: &str| ProjectPath::new(path).unwrap();
    let app = &mut project.app;
    let extension = PropertyListValue::Dict(
        [(
            "NSExtensionPointIdentifier".into(),
            PropertyListValue::String("com.apple.widgetkit-extension".into()),
        )]
        .into(),
    );
    let mut build_settings: std::collections::BTreeMap<_, _> = [
        ("GENERATE_INFOPLIST_FILE", "YES"),
        (
            "PRODUCT_BUNDLE_IDENTIFIER",
            "rs.whisker.mobilelinktest.widget",
        ),
        ("SKIP_INSTALL", "YES"),
        (deployment_target, version),
    ]
    .map(|(key, value)| (key.to_owned(), AppleBuildSetting::String(value.into())))
    .into();
    for (setting, key) in [
        ("MARKETING_VERSION", "CFBundleShortVersionString"),
        ("CURRENT_PROJECT_VERSION", "CFBundleVersion"),
    ] {
        if let Some(PropertyListValue::String(version)) = app.info_plist.get(key) {
            build_settings.insert(setting.into(), AppleBuildSetting::String(version.clone()));
        }
    }

    app.embeds.push(AppleEmbed {
        source: AppleEmbedSource::Target {
            target: "widget".into(),
        },
        destination: path("PlugIns"),
        platform_filters: vec![],
        code_sign_on_copy: false,
        remove_headers_on_copy: false,
    });
    project.files.insert(
        path("Widget/Widget.swift"),
        ProjectFile::AppFile {
            source: path("widget/Widget.swift"),
        },
    );
    project.targets.insert(
        "widget".into(),
        AppleTarget {
            product_name: "LinkTestWidget".into(),
            product_type: Some("com.apple.product-type.app-extension".into()),
            sources: vec![AppleSource {
                path: AppleBuildPath::Project(path("Widget/Widget.swift")),
                platform_filters: vec![],
                compiler_flags: vec![],
            }],
            info_plist: [("NSExtension".into(), extension)].into(),
            build_settings,
            ..Default::default()
        },
    );
}
