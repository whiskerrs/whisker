use super::*;
use serde_json::{Value, json};
fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/ios.json")).unwrap()
}
fn project(v: Value) -> AppleProject {
    serde_json::from_value(v["project"].clone()).unwrap()
}

#[test]
fn apple_layers_generated_paths_embeds_schemes_and_aggregate_round_trip() {
    let mut v = fixture();
    let a = &mut v["project"];
    a["configurations"] = json!({"Debug":{"xcconfig":"Config/Debug.xcconfig"},"Release":{}});
    a["default_configuration"] = json!("Debug");
    a["build_settings"] = json!({"OTHER_LDFLAGS":["$(inherited)","-framework","UIKit"]});
    a["targets"]["generate"] = json!({"product_name":"Generate","kind":"aggregate","scripts":[{"name":"generate","position":"before_sources","shell":"/bin/sh","script":"generate","outputs":[{"expression":"$(DERIVED_FILE_DIR)/Generated.swift"}],"input_file_lists":["Config/Inputs.xcfilelist"],"based_on_dependency_analysis":true}]});
    let app = &mut a["app"];
    app["dependencies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"target","target":"generate","link":false}));
    app["sources"].as_array_mut().unwrap().push(json!({"path":{"expression":"$(DERIVED_FILE_DIR)/Generated.swift"},"platform_filters":["ios"]}));
    app["headers"] = json!([{"path":"Headers/API.h","visibility":"public"}]);
    app["embeds"].as_array_mut().unwrap().push(json!({"source":{"kind":"file","path":"Vendor/SDK.xcframework"},"destination":"Frameworks","code_sign_on_copy":true,"remove_headers_on_copy":true}));
    a["schemes"]["Example"]["test_plans"] = json!(["Tests/Smoke.xctestplan"]);
    a["schemes"]["Example"]["default_test_plan"] = json!("Tests/Smoke.xctestplan");
    let p = project(v);
    validate_apple(&p).unwrap();
    assert_eq!(
        p,
        serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap()
    );
    let mut invalid = p.clone();
    invalid.targets.get_mut("generate").unwrap().product_type = Some("anything".into());
    assert!(
        validate_apple(&invalid)
            .unwrap_err()
            .to_string()
            .contains("aggregate")
    );
    let mut invalid = p.clone();
    invalid
        .schemes
        .get_mut("Example")
        .unwrap()
        .test_configuration = Some("Typo".into());
    assert!(
        validate_apple(&invalid)
            .unwrap_err()
            .to_string()
            .contains("configuration")
    );
}
#[test]
fn apple_filtered_edges_do_not_create_false_union_cycles() {
    let mut v = fixture();
    let p = &mut v["project"];
    p["app"]["embeds"] = json!([]);
    p["app"]["dependencies"] =
        json!([{"kind":"target","target":"share","link":false,"platform_filters":["ios"]}]);
    p["targets"]["share"]["dependencies"] =
        json!([{"kind":"target","target":"app","link":false,"platform_filters":["macos"]}]);
    validate_apple(&project(v.clone())).unwrap();
    v["project"]["targets"]["share"]["dependencies"][0]["platform_filters"] = json!(["ios"]);
    assert!(
        validate_apple(&project(v))
            .unwrap_err()
            .to_string()
            .contains("cyclic")
    );
}
#[test]
fn macos_bundle_root_files_remain_separate_from_resources() {
    let v: Value = serde_json::from_str(include_str!("../fixtures/macos.json")).unwrap();
    let mut p = project(v);
    p.app.bundle_files.push(serde_json::from_value(json!({"source":"LaunchAgent.plist","destination":"Contents/Library/LaunchAgents/com.example.agent.plist","kind":"file"})).unwrap());
    validate_apple(&p).unwrap();
}

#[test]
fn scheme_action_scopes_and_privacy_plists_stay_separate() {
    let mut value = fixture();
    value["project"]["schemes"]["Example"]["action_options"] = json!({
        "run":{"arguments":["--tag","one","--tag","two"],"environment":{"MODE":"local"}},
        "test":{"environment":{"MODE":"test"},"pre_actions":[{"name":"prepare","script":"echo prepare","environment_target":"app"}]}
    });
    value["project"]["schemes"]["Example"]["build_for"] =
        json!({"app":{"archiving":false,"testing":true}});
    value["project"]["app"]["resource_plists"] = json!({"PrivacyInfo.xcprivacy":{"type":"dict","value":{"NSPrivacyTracking":{"type":"boolean","value":false}}}});
    let p = project(value);
    validate_apple(&p).unwrap();
    assert_eq!(
        p.schemes["Example"].action_options[&AppleSchemeAction::Run]
            .arguments
            .len(),
        4
    );
    assert_eq!(
        p.schemes["Example"].action_options[&AppleSchemeAction::Test].environment["MODE"],
        "test"
    );
    assert_eq!(
        p,
        serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap()
    );
    let mut bad = p;
    bad.schemes
        .get_mut("Example")
        .unwrap()
        .action_options
        .get_mut(&AppleSchemeAction::Test)
        .unwrap()
        .pre_actions[0]
        .environment_target = Some("missing".into());
    assert!(
        validate_apple(&bad)
            .unwrap_err()
            .to_string()
            .contains("environment")
    );
}

#[test]
fn the_app_target_can_link_and_embed_a_build_output() {
    let mut p = project(fixture());
    let path = AppleBuildPath::Expression {
        expression: "$(BUILT_PRODUCTS_DIR)/Driver.framework".into(),
    };
    p.app.dependencies.push(AppleDependency::BuildOutput {
        path: path.clone(),
        weak: false,
        platform_filters: vec![],
    });
    p.app.embeds.push(AppleEmbed {
        source: AppleEmbedSource::BuildOutput { path },
        destination: ProjectPath::new("Frameworks").unwrap(),
        code_sign_on_copy: true,
        remove_headers_on_copy: true,
        platform_filters: vec![],
    });
    validate_apple(&p).unwrap();
    assert_eq!(
        p,
        serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap()
    );
}

#[test]
fn no_other_target_can_take_the_id_of_the_app() {
    let mut p = project(fixture());
    p.targets.insert("app".into(), p.app.clone());
    let error = validate_apple(&p).unwrap_err().to_string();
    assert!(error.contains("belongs to the app itself"), "{error}");
}
