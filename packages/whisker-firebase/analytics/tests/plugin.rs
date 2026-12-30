use std::path::Path;
use whisker_cng::{Config, Engine, android, ios};
use whisker_firebase_analytics::{WhiskerFirebaseAnalytics, WhiskerFirebaseAnalyticsConfig};
use whisker_plugin::project::*;

fn config() -> Config {
    let mut config = Config::default();
    config
        .name("AnalyticsTest")
        .bundle_id("rs.whisker.analyticstest");
    config
}

fn ios_project() -> Project {
    let dir = std::env::temp_dir().join(format!("whisker-analytics-test-{}", std::process::id()));
    ios::inputs_from_with_engine(
        &Engine::new(),
        &config(),
        dir.join("whisker_modules"),
        dir,
        "fixture".into(),
    )
    .unwrap()
    .project()
    .unwrap()
}

fn android_project() -> Project {
    android::inputs_from_with_engine(
        &Engine::new(),
        &config(),
        "fixture".into(),
        "../..".into(),
        "fixture".into(),
        "0.1.21".into(),
        "0.1.0".into(),
        "https://example.invalid/maven".into(),
    )
    .unwrap()
    .project()
    .unwrap()
}

fn apply(mut project: Project, config: &WhiskerFirebaseAnalyticsConfig) -> Project {
    WhiskerFirebaseAnalytics
        .apply(&mut project, Path::new("."), config)
        .unwrap();
    project
}

#[test]
fn ios_links_with_objc_once_and_keeps_existing_flags() {
    let Project::Ios(ios) = apply(ios_project(), &Default::default()) else {
        panic!()
    };
    let target = &ios.app;
    let AppleBuildSetting::String(flags) = &target.build_settings["OTHER_LDFLAGS"] else {
        panic!()
    };
    assert!(flags.starts_with("$(inherited)") && flags.contains("-framework WhiskerDriver"));
    assert!(flags.ends_with(" -ObjC"));
    let again = apply(Project::Ios(ios.clone()), &Default::default());
    let Project::Ios(again) = again else { panic!() };
    assert_eq!(
        again.app.build_settings["OTHER_LDFLAGS"],
        target.build_settings["OTHER_LDFLAGS"]
    );
    assert!(
        !target
            .info_plist
            .contains_key("FIREBASE_ANALYTICS_COLLECTION_ENABLED")
    );
}

#[test]
fn collection_default_reaches_plist_and_manifest() {
    let config = WhiskerFirebaseAnalyticsConfig {
        collection_enabled: Some(false),
    };
    let Project::Ios(ios) = apply(ios_project(), &config) else {
        panic!()
    };
    assert_eq!(
        ios.app.info_plist["FIREBASE_ANALYTICS_COLLECTION_ENABLED"],
        PropertyListValue::Boolean(false)
    );
    assert_eq!(
        apply(android_project(), &Default::default()),
        android_project()
    );
    let Project::Android(android) = apply(android_project(), &config) else {
        panic!()
    };
    let manifest = format!("{:?}", android.app.manifest);
    assert!(
        manifest.contains("firebase_analytics_collection_enabled")
            && manifest.contains("\"false\"")
    );
}
