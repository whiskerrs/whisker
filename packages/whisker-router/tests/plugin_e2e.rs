//! `RouterPlugin` in the generated Android project, both in the same process and as the
//! binary that `whisker run` starts.

use std::path::PathBuf;
use whisker_cng::{Config, ProjectEngine, android};
use whisker_router::RouterPlugin;

fn manifest(engine: &ProjectEngine, label: &str) -> String {
    let mut config = Config::default();
    config
        .name("RouterSmoke")
        .bundle_id("rs.whisker.routersmoke");
    let inputs = android::inputs_from(
        &config,
        "router_smoke".into(),
        PathBuf::from("../.."),
        "router-smoke".into(),
        "0.1.0".into(),
        "0.1.0".into(),
        "https://example.invalid/maven".into(),
    )
    .unwrap();
    let composed = engine.compose(&config, inputs.project().unwrap()).unwrap();
    let whisker_cng::Project::Android(project) = composed.project else {
        unreachable!()
    };
    let out = std::env::temp_dir().join(format!("whisker-router-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let inputs = android::AndroidProjectInputs {
        project: *project,
        packages: Default::default(),
        app_crate_dir: None,
        cargo_selection: Default::default(),
        template_version: inputs.template_version,
    };
    android::sync_project(&out, &inputs).unwrap();
    let manifest = std::fs::read_to_string(out.join("app/src/main/AndroidManifest.xml")).unwrap();
    std::fs::remove_dir_all(out).unwrap();
    manifest
}

fn assert_opt_in(manifest: &str) {
    let attribute = "android:enableOnBackInvokedCallback=\"true\"";
    assert_eq!(manifest.matches(attribute).count(), 1, "{manifest}");
    let application = manifest.split("<application").nth(1).unwrap();
    let tag = application.split('>').next().unwrap();
    assert!(tag.contains(attribute), "{manifest}");
}

#[test]
fn the_application_opts_into_the_progress_of_the_back_gesture() {
    let mut engine = ProjectEngine::new(".");
    engine.register(RouterPlugin);
    assert_opt_in(&manifest(&engine, "in-process"));

    let mut engine = ProjectEngine::new(".");
    engine.register_subprocess(
        "whisker-router",
        env!("CARGO_BIN_EXE_whisker-router-plugin"),
    );
    assert_opt_in(&manifest(&engine, "subprocess"));
}
