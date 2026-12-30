use std::path::Path;
use whisker_cng::{Config, Engine, ProjectEngine, android, ios};
use whisker_firebase_messaging::WhiskerFirebaseMessaging;
use whisker_plugin::project::*;

fn config() -> Config {
    let mut config = Config::default();
    config
        .name("MessagingTest")
        .bundle_id("rs.whisker.messagingtest");
    config
}

fn compose_ios(config: &Config) -> anyhow::Result<Box<AppleProject>> {
    let dir = std::env::temp_dir().join(format!("whisker-messaging-test-{}", std::process::id()));
    let inputs = ios::inputs_from_with_engine(
        &Engine::new(),
        &self::config(),
        dir.join("whisker_modules"),
        dir,
        "fixture".into(),
    )?;
    let mut engine = ProjectEngine::new(".");
    engine.register(WhiskerFirebaseMessaging);
    match engine.compose(config, inputs.project()?)?.project {
        Project::Ios(ios) => Ok(ios),
        _ => unreachable!(),
    }
}

#[test]
fn ios_app_gets_push_entitlement_and_background_mode() {
    let mut ios = compose_ios(&config()).unwrap();
    // Keep modes contributed by other plugins, such as whisker-audio.
    ios.app.info_plist.insert(
        "UIBackgroundModes".into(),
        PropertyListValue::Array(vec![PropertyListValue::String("audio".into())]),
    );
    let mut project = Project::Ios(ios);
    WhiskerFirebaseMessaging
        .apply(&mut project, Path::new("."), &Default::default())
        .unwrap();
    let Project::Ios(ios) = project else { panic!() };
    let target = &ios.app;
    assert_eq!(
        target.entitlements["aps-environment"],
        PropertyListValue::String("development".into())
    );
    assert_eq!(
        target.info_plist["UIBackgroundModes"],
        PropertyListValue::Array(vec![
            PropertyListValue::String("audio".into()),
            PropertyListValue::String("remote-notification".into()),
        ])
    );
}

#[test]
fn configuration_selects_the_environment_and_rejects_typos() {
    let mut config = config();
    config.project_plugin::<WhiskerFirebaseMessaging>(|messaging| {
        messaging.aps_environment = "production".into();
        messaging.background_remote_notifications = false;
    });
    let ios = compose_ios(&config).unwrap();
    let target = &ios.app;
    assert_eq!(
        target.entitlements["aps-environment"],
        PropertyListValue::String("production".into())
    );
    assert!(!target.info_plist.contains_key("UIBackgroundModes"));

    let mut config = self::config();
    config.project_plugin::<WhiskerFirebaseMessaging>(|messaging| {
        messaging.aps_environment = "prod".into();
    });
    assert!(compose_ios(&config).is_err());
}

#[test]
fn android_project_is_unchanged() {
    let config = config();
    let inputs = android::inputs_from_with_engine(
        &Engine::new(),
        &config,
        "fixture".into(),
        "../..".into(),
        "fixture".into(),
        "0.1.21".into(),
        "0.1.0".into(),
        "https://example.invalid/maven".into(),
    )
    .unwrap();
    let standard = inputs.project().unwrap();
    let mut engine = ProjectEngine::new(".");
    engine.register(WhiskerFirebaseMessaging);
    let result = engine.compose(&config, standard.clone()).unwrap();
    assert_eq!(result.project, standard);
}
