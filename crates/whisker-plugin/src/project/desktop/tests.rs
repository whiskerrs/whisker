use super::*;
use serde_json::{Value, json};
fn windows() -> WindowsProject {
    let v: Value = serde_json::from_str(include_str!("../fixtures/windows.json")).unwrap();
    serde_json::from_value(v["project"].clone()).unwrap()
}
fn linux() -> LinuxProject {
    let v: Value = serde_json::from_str(include_str!("../fixtures/linux.json")).unwrap();
    serde_json::from_value(v["project"].clone()).unwrap()
}
fn resource(path: &str) -> Resource {
    Resource {
        source: ProjectPath::new("source").unwrap(),
        destination: ProjectPath::new(path).unwrap(),
        kind: crate::project::ResourceKind::File,
    }
}
#[test]
fn windows_names_and_case_collisions_are_platform_specific() {
    for path in [
        "example.EXE",
        "DATA.BIN",
        "Example.exe/child",
        "NUL.txt",
        "a/LPT¹.log",
        "folder./x",
        "file?.txt",
    ] {
        let mut p = windows();
        p.resources.push(resource(path));
        assert!(validate_windows(&p).is_err(), "accepted {path}");
    }
    let mut l = linux();
    l.resources
        .extend([resource("data/Name"), resource("data/name")]);
    validate_linux(&l).unwrap();
    let mut w = windows();
    w.resources.push(resource("日本語/名前.txt"));
    validate_windows(&w).unwrap();
}
#[test]
fn independent_msix_packages_and_fixed_version_fields_round_trip() {
    let mut w = windows();
    let mut auxiliary = w.packages["main"].clone();
    auxiliary.executables.clear();
    w.packages.insert("resources".into(), auxiliary);
    let v = w.app.version_info.as_mut().unwrap();
    v.flags_mask = Some(0x3f);
    v.flags = Some(1);
    v.file_os = Some(0x40004);
    v.file_type = Some(1);
    validate_windows(&w).unwrap();
    assert_eq!(
        w,
        serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap()
    );
    let mut bad = w.clone();
    bad.packages
        .get_mut("main")
        .unwrap()
        .resources
        .push(resource("appxmanifest.XML"));
    assert!(validate_windows(&bad).is_err());
    let mut bad = w.clone();
    bad.packages.get_mut("main").unwrap().executables.clear();
    assert!(
        validate_windows(&bad)
            .unwrap_err()
            .to_string()
            .contains("application executable")
    );
    let mut bad = w;
    bad.app
        .version_info
        .as_mut()
        .unwrap()
        .strings
        .insert("040904B0".into(), BTreeMap::new());
    assert!(
        validate_windows(&bad)
            .unwrap_err()
            .to_string()
            .contains("translation")
    );
}
#[test]
fn flatpak_native_properties_commands_and_fragment_modules_round_trip() {
    let mut p = linux();
    let LinuxPackage::Flatpak { manifest } = p.packages.get_mut("flatpak").unwrap() else {
        panic!()
    };
    manifest.command = FlatpakCommand::Native {
        command: ProjectPath::new("wrapper").unwrap(),
    };
    manifest
        .properties
        .insert("sdk-extensions".into(), json!(["org.example.Extension"]));
    manifest.modules.push(FlatpakModule::File(
        ProjectPath::new("packaging/deps.yaml").unwrap(),
    ));
    validate_linux(&p).unwrap();
    assert_eq!(
        p,
        serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap()
    );
    let mut bad = p;
    let LinuxPackage::Flatpak { manifest } = bad.packages.get_mut("flatpak").unwrap() else {
        panic!()
    };
    manifest
        .properties
        .insert("command".into(), json!("hidden"));
    assert!(
        validate_linux(&bad)
            .unwrap_err()
            .to_string()
            .contains("reserved")
    );
}
#[test]
fn desktop_lists_and_actions_are_checked() {
    let mut p = linux();
    let entry = p.desktop_entries.values_mut().next().unwrap();
    entry
        .append_list("MimeType", &["application/x-a;b".into()])
        .unwrap();
    assert_eq!(
        entry.entries["MimeType"],
        DesktopEntryValue::List(vec![
            "x-scheme-handler/example".into(),
            "application/x-a;b".into()
        ])
    );
    assert!(entry.append_list("Name", &["bad".into()]).is_err());
    validate_linux(&p).unwrap();
    let mut bad = p.clone();
    bad.desktop_entries
        .values_mut()
        .next()
        .unwrap()
        .append_list("Actions", &["Missing".into()])
        .unwrap();
    assert!(
        validate_linux(&bad)
            .unwrap_err()
            .to_string()
            .contains("desktop action")
    );
}
#[test]
fn linux_xml_roots_are_checked() {
    let mut bad = linux();
    bad.mime_packages.values_mut().next().unwrap().name = "wrong".into();
    assert!(validate_linux(&bad).is_err());
}
#[test]
fn no_other_executable_can_take_the_id_of_the_app() {
    let mut w = windows();
    w.executables.insert("app".into(), w.app.clone());
    let error = validate_windows(&w).unwrap_err().to_string();
    assert!(error.contains("belongs to the app itself"), "{error}");
    let mut l = linux();
    l.executables.insert("app".into(), l.app.clone());
    let error = validate_linux(&l).unwrap_err().to_string();
    assert!(error.contains("belongs to the app itself"), "{error}");
}
