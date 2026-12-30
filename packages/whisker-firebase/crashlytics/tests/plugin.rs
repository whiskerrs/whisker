use std::path::Path;
use whisker_cng::{Config, Engine, android, ios};
use whisker_firebase_crashlytics::{WhiskerFirebaseCrashlytics, WhiskerFirebaseCrashlyticsConfig};
use whisker_plugin::project::*;

fn config() -> Config {
    let mut config = Config::default();
    config
        .name("CrashlyticsTest")
        .bundle_id("rs.whisker.crashlyticstest");
    config
}

fn apply(mut project: Project, config: &WhiskerFirebaseCrashlyticsConfig) -> Project {
    WhiskerFirebaseCrashlytics
        .apply(&mut project, Path::new("."), config)
        .unwrap();
    project
}

#[test]
fn android_app_applies_the_gradle_plugin_once() {
    let project = android::inputs_from_with_engine(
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
    .unwrap();
    let config = WhiskerFirebaseCrashlyticsConfig {
        collection_enabled: Some(false),
        ..Default::default()
    };
    let once = apply(project, &config);
    let Project::Android(android) = apply(once, &config) else {
        panic!()
    };
    assert_eq!(
        android.settings.plugin_management.plugins["com.google.firebase.crashlytics"],
        "3.0.8"
    );
    let applied = android
        .app
        .build
        .plugins
        .iter()
        .filter(|p| p.id == "com.google.firebase.crashlytics" && p.apply);
    assert_eq!(applied.count(), 1);
    assert!(
        format!("{:?}", android.app.manifest).contains("firebase_crashlytics_collection_enabled")
    );
}

#[test]
fn ios_app_uploads_symbols_only_when_enabled() {
    let dir = std::env::temp_dir().join(format!("whisker-crashlytics-test-{}", std::process::id()));
    let project = || {
        ios::inputs_from_with_engine(
            &Engine::new(),
            &config(),
            dir.join("whisker_modules"),
            dir.clone(),
            "fixture".into(),
        )
        .unwrap()
        .project()
        .unwrap()
    };
    let Project::Ios(ios) = apply(project(), &Default::default()) else {
        panic!()
    };
    let target = &ios.app;
    let script = target
        .scripts
        .iter()
        .find(|s| s.name == "Upload Crashlytics symbols")
        .unwrap();
    assert!(script.script.contains("\"$CONFIGURATION\" = \"Release\""));
    assert!(script.script.contains("firebase-ios-sdk/Crashlytics/run"));
    let config = WhiskerFirebaseCrashlyticsConfig {
        upload_symbols: false,
        ..Default::default()
    };
    let Project::Ios(ios) = apply(project(), &config) else {
        panic!()
    };
    assert!(
        ios.app
            .scripts
            .iter()
            .all(|s| s.name != "Upload Crashlytics symbols")
    );
}
