use super::*;
use crate::project::Project;
use serde_json::{Value, json};

fn json_fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/android.json")).unwrap()
}

fn project(value: Value) -> AndroidProject {
    let Project::Android(project) = serde_json::from_value(value).unwrap() else {
        unreachable!()
    };
    *project
}

fn check(project: AndroidProject) -> anyhow::Result<()> {
    Project::Android(Box::new(project)).validate_structure()
}

fn expanded_fixture() -> Value {
    let mut value = json_fixture();
    let project = &mut value["project"];
    let modules = &mut project["modules"];
    modules[":jvm"] = json!({"directory":"jvm", "kind":{"kind":"jvm"}});
    modules[":custom"] = json!({"directory":"custom", "kind":{"kind":"custom"},
        "build":{"plugins":[{"id":"com.android.kotlin.multiplatform.library","apply":true}],
        "statements":["kotlin { androidLibrary { namespace = \"com.example.kmp\" } }"]}});
    modules[":external"] = json!({"directory":"external", "kind":{"kind":"external","config":{"build_file":"external/custom.gradle.kts"}}});
    modules[":pack"] = json!({"directory":"pack", "kind":{"kind":"asset_pack","config":{
        "pack_name":"photos", "delivery":"fast-follow", "assets":["pack/src/main/assets"]}}});
    modules[":tests"] = json!({"directory":"tests", "kind":{"kind":"test","config":{
        "target":":app", "android":{"namespace":"com.example.tests"}}}});
    project["app"]["asset_packs"] = json!([":pack"]);
    project["app"]["dependencies"] = json!([
        {"configuration":"implementation","source":{"kind":"project","value":":external"}},
        {"configuration":"testImplementation","source":{"kind":"project","value":":jvm"}},
        {"configuration":"implementation","source":{"kind":"project","value":":custom"}}
    ]);
    let android = &mut project["app"]["android"];
    android.as_object_mut().unwrap().remove("sdk");
    android["variants"] = json!({
        "flavor_dimensions":["tier"],
        "product_flavors":{"free":{"dimension":"tier","missing_dimension_strategies":{"store":["play","direct"]}}},
        "build_types":{"staging":{"matching_fallbacks":["debug","release"],"statements":["isDebuggable = true"]}}
    });
    android["source_sets"]["main"]["java_resources"] = json!(["app/src/main/resources"]);
    android["source_sets"]["main"]["aidl"] = json!(["app/src/main/aidl"]);
    android["source_sets"]["main"]["shaders"] = json!(["app/src/main/shaders"]);
    android["source_sets"]["main"]["baseline_profiles"] = json!(["app/src/main/baselineProfiles"]);
    value["project"]["settings"]["android_sdk"] = json!({
        "compile":{"kind":"release","api":36,"minor":1,"extension":2},
        "min":{"kind":"release","value":24},
        "target":{"kind":"preview","value":"FuturePreview"}
    });
    value["project"]["settings"]["plugin_management"]["plugins"] =
        json!({"com.android.settings":"9.2.0"});
    value["project"]["settings"]["plugins"] = json!([{"id":"com.android.settings","apply":true}]);
    value["project"]["root_build"] = json!({
        "imports":["java.util.Properties"], "buildscript":["repositories { mavenCentral() }"],
        "plugins":[{"id":"com.android.application","alias":"libs.plugins.android.application","apply":false}]
    });
    value
}

#[test]
fn all_roles_inherited_sdk_and_scopes_round_trip() {
    let project = project(expanded_fixture());
    check(project.clone()).unwrap();
    let wire = serde_json::to_value(&project).unwrap();
    let decoded: AndroidProject = serde_json::from_value(wire).unwrap();
    assert_eq!(decoded, project);
    let app = &project.app;
    assert_eq!(app.android.sdk, AndroidSdk::default());
    let source = &app.android.source_sets["main"];
    assert_ne!(source.android_resources, source.java_resources);
    assert_eq!(project.settings.plugins[0].id, "com.android.settings");
    assert_eq!(
        project.root_build.plugins[0].alias.as_deref(),
        Some("libs.plugins.android.application")
    );
}

#[test]
fn sdk_supports_release_preview_addon_and_absence() {
    for compile in [
        json!({"kind":"release","api":36,"minor":1,"extension":4}),
        json!({"kind":"preview","codename":"FuturePreview"}),
        json!({"kind":"add_on","api":35,"vendor":"Vendor","name":"Addon"}),
        Value::Null,
    ] {
        let mut value = json_fixture();
        value["project"]["app"]["android"]["sdk"]["compile"] = compile;
        let project = project(value);
        check(project.clone()).unwrap();
        assert_eq!(
            project,
            serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap()
        );
    }
}

#[test]
fn disjoint_configuration_edges_are_not_rejected_as_a_module_cycle() {
    let mut value = json_fixture();
    let modules = &mut value["project"]["modules"];
    for (id, dir, config, target) in [
        (":a", "a", "debugImplementation", ":b"),
        (":b", "b", "releaseImplementation", ":a"),
    ] {
        modules[id] = json!({"directory":dir,"kind":{"kind":"library","config":{"namespace":format!("com.example.{dir}")}},
            "dependencies":[{"configuration":config,"source":{"kind":"project","value":target}}]});
    }
    let mut project = project(value);
    check(project.clone()).unwrap();
    project.modules.get_mut(":a").unwrap().dependencies[0].source =
        GradleDependencySource::Project(":missing".into());
    assert!(
        check(project)
            .unwrap_err()
            .to_string()
            .contains("unknown ID")
    );
}

#[test]
fn role_relationships_and_external_ownership_are_validated() {
    let mut value = expanded_fixture();
    value["project"]["modules"][":photos"]["kind"]["config"]["base"] = json!(":shared");
    assert!(check(project(value)).is_err());
    let mut value = expanded_fixture();
    value["project"]["modules"][":tests"]["kind"]["config"]["target"] = json!(":pack");
    assert!(
        check(project(value))
            .unwrap_err()
            .to_string()
            .contains("test module")
    );
    let mut value = expanded_fixture();
    value["project"]["app"]["asset_packs"] = json!([":shared"]);
    assert!(
        check(project(value))
            .unwrap_err()
            .to_string()
            .contains("not an asset pack")
    );
    let mut value = expanded_fixture();
    value["project"]["modules"][":external"]["build"] =
        json!({"statements":["println(\"ignored?\")"]});
    assert!(
        check(project(value))
            .unwrap_err()
            .to_string()
            .contains("external module")
    );
    let mut value = expanded_fixture();
    value["project"]["app"]["android"]["variants"]["product_flavors"]["free"]["dimension"] =
        json!("missing");
    assert!(
        check(project(value))
            .unwrap_err()
            .to_string()
            .contains("undeclared dimension")
    );
}

#[test]
fn the_app_owns_its_module_id_and_its_main_manifest() {
    let mut value = json_fixture();
    value["project"]["modules"][":app"] = json!({"directory":"other", "kind":{"kind":"jvm"}});
    let error = check(project(value)).unwrap_err().to_string();
    assert!(error.contains("belongs to the app itself"), "{error}");

    let mut value = json_fixture();
    value["project"]["app"]["android"]["source_sets"]["main"]["manifest"] =
        json!({"name":"manifest"});
    let error = check(project(value)).unwrap_err().to_string();
    assert!(error.contains("AndroidApp::manifest"), "{error}");

    let mut value = json_fixture();
    value["project"]["modules"][":shared"]["directory"] = json!("app");
    let error = check(project(value)).unwrap_err().to_string();
    assert!(
        error.contains("duplicate Android module directory"),
        "{error}"
    );
}

#[test]
fn a_dependency_can_name_a_module_of_a_package() {
    let mut value = json_fixture();
    value["project"]["app"]["dependencies"] = json!([
        {"configuration":"implementation", "source":{"kind":"project", "value":":a-notes"}}
    ]);
    let error = check(project(value.clone())).unwrap_err().to_string();
    assert!(error.contains("unknown ID"), "{error}");

    let source = json!({"package":"a-notes", "path":"android"});
    value["project"]["package_modules"] = json!({ ":a-notes": source.clone() });
    check(project(value.clone())).unwrap();

    value["project"]["package_modules"][":other"] = source.clone();
    let error = check(project(value.clone())).unwrap_err().to_string();
    assert!(error.contains("two Gradle modules use"), "{error}");

    value["project"]["package_modules"] = json!({ ":app": source });
    let error = check(project(value)).unwrap_err().to_string();
    assert!(error.contains(":app is both"), "{error}");
}
