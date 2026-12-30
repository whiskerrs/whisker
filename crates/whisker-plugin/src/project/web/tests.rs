use super::*;
use serde_json::{Value, json};
fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/web.json")).unwrap()
}
fn project(v: Value) -> WebProject {
    serde_json::from_value(v["project"].clone()).unwrap()
}
#[test]
fn web_output_paths_are_encoded_and_owned() {
    let mut p = project(fixture());
    validate_web(&p).unwrap();
    assert_eq!(
        p.output_url(&ProjectPath::new("写真/a #?%.js").unwrap())
            .unwrap(),
        "/example/%E5%86%99%E7%9C%9F/a%20%23%3F%25.js"
    );
    p.base_path = "//elsewhere/".into();
    assert!(validate_web(&p).is_err());
    let mut p = project(fixture());
    p.resources[0].destination = p.document.clone();
    assert!(validate_web(&p).is_err());
    let mut p = project(fixture());
    p.resources[0].destination = ProjectPath::new("pkg").unwrap();
    assert!(
        validate_web(&p)
            .unwrap_err()
            .to_string()
            .contains("overlapping")
    );
}
#[test]
fn worker_defaults_headers_and_directory_coverage_round_trip() {
    let mut v = fixture();
    let w = &mut v["project"];
    w["service_workers"]["main"]["scope"] = Value::Null;
    w["service_workers"]["main"]["update_via_cache"] = json!("none");
    w["service_workers"]["nested"] = json!({"script":"offline/worker.js","kind":"classic"});
    w["resources"]
        .as_array_mut()
        .unwrap()
        .push(json!({"source":"offline","destination":"offline","kind":"directory"}));
    w["response_headers"] = json!([{"id":"isolation","scope":{"kind":"all"},"headers":{"cross-origin-opener-policy":"same-origin"}}]);
    let p = project(v);
    validate_web(&p).unwrap();
    assert_eq!(
        p,
        serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap()
    );
    let mut bad = p.clone();
    bad.service_workers.get_mut("nested").unwrap().scope = Some("/example/".into());
    assert!(
        validate_web(&bad)
            .unwrap_err()
            .to_string()
            .contains("duplicate service worker")
    );
    let mut bad = p.clone();
    bad.service_workers.get_mut("nested").unwrap().script =
        ProjectPath::new("not-distributed.js").unwrap();
    assert!(
        validate_web(&bad)
            .unwrap_err()
            .to_string()
            .contains("not distributed")
    );
    let mut bad = p;
    bad.response_headers[0]
        .headers
        .insert("x-header".into(), "bad\r\nvalue".into());
    assert!(validate_web(&bad).is_err());
}
#[test]
fn html_rejects_ambiguous_or_unserializable_structures() {
    for element in [
        json!({"name":"img","children":[{"kind":"text","value":"bad"}]}),
        json!({"name":"script","children":[{"kind":"element","value":{"name":"span"}}]}),
        json!({"name":"script","children":[{"kind":"text","value":"</scr"},{"kind":"text","value":"ipt>"}]}),
        json!({"name":"meta","attributes":{"name":"a","NAME":"b"}}),
        json!({"name":"title"}),
        json!({"name":"link","attributes":{"rel":"manifest"}}),
    ] {
        let mut v = fixture();
        v["project"]["head"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"invalid","element":element}));
        assert!(validate_web(&project(v)).is_err());
    }
}
