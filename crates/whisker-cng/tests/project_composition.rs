#![cfg(feature = "generate")]

#[path = "fixtures/project_support.rs"]
mod support;
use anyhow::Result;
use std::path::Path;
use support::Fixture;
use whisker_cng::{Config, Overwrite, ProjectEngine};
use whisker_plugin::{Plugin, project::*};

fn fixture(platform: &str) -> Project {
    let source = match platform {
        "ios" => include_str!("../../whisker-plugin/src/project/fixtures/ios.json"),
        "android" => include_str!("../../whisker-plugin/src/project/fixtures/android.json"),
        "macos" => include_str!("../../whisker-plugin/src/project/fixtures/macos.json"),
        "windows" => include_str!("../../whisker-plugin/src/project/fixtures/windows.json"),
        "linux" => include_str!("../../whisker-plugin/src/project/fixtures/linux.json"),
        "web" => include_str!("../../whisker-plugin/src/project/fixtures/web.json"),
        _ => panic!("unknown fixture"),
    };
    serde_json::from_str(source).unwrap()
}

fn engine(subprocess: bool) -> ProjectEngine {
    let mut e = ProjectEngine::new("app-root");
    if subprocess {
        e.register_subprocess(
            "fixture-project",
            env!("CARGO_BIN_EXE_whisker-cng-fixture-project-plugin"),
        );
    } else {
        e.register(Fixture);
    }
    e
}

struct First {
    edit: fn(&mut Project),
    before: &'static [&'static str],
    after: &'static [&'static str],
}
impl Plugin for First {
    const NAME: &'static str = "first";
    type Config = ();
    fn before(&self) -> &'static [&'static str] {
        self.before
    }
    fn after(&self) -> &'static [&'static str] {
        self.after
    }
    fn apply(&self, project: &mut Project, _: &Path, _: &()) -> Result<()> {
        (self.edit)(project);
        Ok(())
    }
}
fn first(edit: fn(&mut Project)) -> First {
    First {
        edit,
        before: &[],
        after: &[],
    }
}
fn set_property(project: &mut Project, key: &str, value: &str) {
    let Project::Android(android) = project else {
        unreachable!()
    };
    android.properties.insert(key.into(), value.into());
}

#[test]
fn six_platforms_roundtrip_through_typed_and_subprocess_plugins() {
    for platform in ["ios", "android", "macos", "windows", "linux", "web"] {
        let base = fixture(platform);
        let mut cfg = Config::default();
        cfg.plugin::<Fixture>(|c| {
            c.expected = Some(base.clone());
            c.expected_app_dir = Some("app-root".into());
            c.result = Some(base.clone());
        });
        for subprocess in [false, true] {
            let result = engine(subprocess).compose(&cfg, base.clone()).unwrap();
            assert_eq!(result.project, base);
            assert!(result.overwrites.is_empty());
        }
    }
}

struct After {
    expected: Project,
}
impl Plugin for After {
    const NAME: &'static str = "after";
    type Config = ();
    fn after(&self) -> &'static [&'static str] {
        &["fixture-project"]
    }
    fn apply(&self, project: &mut Project, _: &Path, _: &()) -> Result<()> {
        assert_eq!(*project, self.expected);
        Ok(())
    }
}

#[test]
fn a_large_project_survives_a_subprocess_between_two_plugins() {
    let base = fixture("android");
    let mut before = base.clone();
    set_property(&mut before, "first.property", &"a".repeat(200_000));
    let mut next = before.clone();
    set_property(&mut next, "subprocess.property", &"b".repeat(200_000));
    let mut cfg = Config::default();
    cfg.plugin::<Fixture>(|c| {
        c.expected = Some(before.clone());
        c.result = Some(next.clone());
    });
    for subprocess in [false, true] {
        let mut e = engine(subprocess);
        e.register(first(|p| {
            set_property(p, "first.property", &"a".repeat(200_000));
        }));
        e.register(After {
            expected: next.clone(),
        });
        let result = e.compose(&cfg, base.clone()).unwrap();
        assert_eq!(result.project, next);
        assert!(result.overwrites.is_empty());
    }
}

struct Shared<const FIRST: bool>;
impl<const FIRST: bool> Plugin for Shared<FIRST> {
    const NAME: &'static str = if FIRST { "a" } else { "b" };
    type Config = ();
    fn apply(&self, project: &mut Project, _: &Path, _: &()) -> Result<()> {
        set_property(project, "shared", Self::NAME);
        Ok(())
    }
}

#[test]
fn the_plugin_that_the_configuration_names_last_wins_and_is_reported() {
    let run = |config: &Config| {
        let mut e = ProjectEngine::new("app-root");
        e.register(Shared::<false>).register(Shared::<true>);
        let result = e.compose(config, fixture("android")).unwrap();
        let Project::Android(android) = result.project else {
            unreachable!()
        };
        (android.properties["shared"].clone(), result.overwrites)
    };
    let overwrite = |written_by: &str, overwritten_by: &str| {
        vec![Overwrite {
            path: "properties.shared".into(),
            written_by: written_by.into(),
            overwritten_by: overwritten_by.into(),
        }]
    };
    let (value, overwrites) = run(&Config::default());
    assert_eq!((value.as_str(), overwrites), ("b", overwrite("a", "b")));
    let mut config = Config::default();
    config.plugin::<Shared<false>>(|_| {});
    config.plugin::<Shared<true>>(|_| {});
    let (value, overwrites) = run(&config);
    assert_eq!((value.as_str(), overwrites), ("a", overwrite("b", "a")));
}

#[test]
fn an_edit_of_the_configuration_runs_where_it_is_written() {
    let run = |config: &Config| {
        let mut e = ProjectEngine::new("app-root");
        e.register(Shared::<true>);
        let result = e.compose(config, fixture("android")).unwrap();
        let Project::Android(android) = result.project else {
            unreachable!()
        };
        (android.properties["shared"].clone(), result.overwrites)
    };
    let edit = |project: &mut Project| {
        set_property(project, "shared", "edited");
        Ok(())
    };
    let overwrite = |written_by: &str, overwritten_by: &str| {
        vec![Overwrite {
            path: "properties.shared".into(),
            written_by: written_by.into(),
            overwritten_by: overwritten_by.into(),
        }]
    };
    let mut config = Config::default();
    config.project(edit);
    let expected = ("edited".into(), overwrite("a", "app.project"));
    assert_eq!(run(&config), expected, "after an unnamed plugin");

    config.plugin::<Shared<true>>(|_| {});
    let expected = ("a".into(), overwrite("app.project", "a"));
    assert_eq!(run(&config), expected, "before a plugin named later");

    config.project(|_| anyhow::bail!("no camera"));
    let error = ProjectEngine::new("app-root")
        .register(Shared::<true>)
        .compose(&config, fixture("android"))
        .unwrap_err();
    assert_eq!(format!("{error:#}"), "`app.project (2)` failed: no camera");
}

#[test]
fn changing_the_standard_project_is_not_reported() {
    let mut e = ProjectEngine::new("app-root");
    e.register(first(|project| {
        let Project::Web(web) = project else {
            unreachable!()
        };
        web.title = "Plugin title".into();
        web.head.clear();
    }));
    let result = e.compose(&Config::default(), fixture("web")).unwrap();
    let Project::Web(web) = result.project else {
        unreachable!()
    };
    assert_eq!(web.title, "Plugin title");
    assert!(web.head.is_empty());
    assert!(result.overwrites.is_empty());
}

#[test]
fn a_plugin_cannot_switch_platforms() {
    let mut cfg = Config::default();
    cfg.plugin::<Fixture>(|c| c.result = Some(fixture("android")));
    for subprocess in [false, true] {
        let error = engine(subprocess)
            .compose(&cfg, fixture("web"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("changed the platform"), "{error}");
    }
}

#[test]
fn references_may_be_completed_by_later_plugins_but_must_exist_at_end() {
    for platform in ["ios", "android"] {
        let complete = fixture(platform);
        let mut base = complete.clone();
        match &mut base {
            Project::Ios(ios) => {
                ios.targets.remove("share").unwrap();
            }
            Project::Android(android) => {
                android.modules.remove(":shared").unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            ProjectEngine::new("app-root")
                .compose(&Config::default(), base.clone())
                .is_err()
        );
        for subprocess in [false, true] {
            let mut cfg = Config::default();
            cfg.plugin::<Fixture>(|c| c.result = Some(complete.clone()));
            let result = engine(subprocess).compose(&cfg, base.clone()).unwrap();
            assert_eq!(result.project, complete);
        }
    }
}

#[test]
fn ordering_errors_and_unregistered_config_fail_before_any_plugin_runs() {
    let compose = |e: &ProjectEngine, cfg: &Config| {
        format!("{:#}", e.compose(cfg, fixture("web")).unwrap_err())
    };
    for (before, after, expected) in [
        (&["missing"][..], &[][..], "no plugin"),
        (&["first"][..], &[][..], "itself"),
        (&["fixture-project"][..], &["fixture-project"][..], "cycle"),
    ] {
        let mut e = engine(false);
        e.register(First {
            edit: |_| panic!("ran"),
            before,
            after,
        });
        let error = compose(&e, &Config::default());
        assert!(error.contains(expected), "{error}");
    }
    let mut e = engine(false);
    e.register(Fixture);
    assert!(compose(&e, &Config::default()).contains("same name"));
    let mut cfg = Config::default();
    cfg.plugin::<Fixture>(|_| {});
    assert!(compose(&ProjectEngine::new("app-root"), &cfg).contains("not registered"));
}

#[test]
fn default_config_and_validation_are_identical_in_both_modes() {
    for subprocess in [false, true] {
        let e = engine(subprocess);
        let base = fixture("web");
        let result = e.compose(&Config::default(), base.clone()).unwrap();
        assert_eq!(result.project, base);
        let mut cfg = Config::default();
        cfg.plugin::<Fixture>(|c| c.reject = true);
        assert!(e.compose(&cfg, base.clone()).is_err());
        cfg.plugin::<Fixture>(|_| {}); // last configuration wins
        assert!(e.compose(&cfg, base.clone()).is_ok());
        cfg.plugins.insert(
            "fixture-project",
            serde_json::json!({"reject":"not-a-bool"}),
        );
        assert!(e.compose(&cfg, base).is_err());
    }
}

#[test]
fn incompatible_and_wrong_identity_binaries_fail_preflight() {
    for (name, binary, expected) in [
        (
            "incompatible",
            env!("CARGO_BIN_EXE_whisker-cng-fixture-project-incompatible"),
            "unsupported plugin protocol/schema",
        ),
        (
            "wrong-name",
            env!("CARGO_BIN_EXE_whisker-cng-fixture-project-plugin"),
            "identity mismatch",
        ),
    ] {
        let mut e = ProjectEngine::new("app-root");
        e.register(first(|_| panic!("ran")));
        e.register_subprocess(name, binary);
        let error = format!(
            "{:#}",
            e.compose(&Config::default(), fixture("web")).unwrap_err()
        );
        assert!(
            error.contains("preflight") && error.contains(expected),
            "{error}"
        );
    }
}

#[test]
fn responses_are_checked_even_after_successful_preflight() {
    for (fault, expected) in [
        ("schema", "unsupported"),
        ("descriptor", "changed its descriptor"),
        ("phase", "instead of a project"),
        ("unversioned", "protocol"),
    ] {
        let mut cfg = Config::default();
        cfg.plugins.insert(
            "fixture-project",
            serde_json::json!({"__wire_fault": fault}),
        );
        let error = format!(
            "{:#}",
            engine(true).compose(&cfg, fixture("web")).unwrap_err()
        );
        assert!(error.contains(expected), "{error}");
    }
}
