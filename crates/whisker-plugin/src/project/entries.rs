//! Each project's app and its other entries by the ID that declarations refer to.

#![allow(missing_docs)]

use super::*;
use std::collections::BTreeMap;

pub fn apple_targets(project: &AppleProject) -> BTreeMap<&str, &AppleTarget> {
    with_app(&project.app, &project.targets)
}

pub fn windows_executables(project: &WindowsProject) -> BTreeMap<&str, &WindowsExecutable> {
    with_app(&project.app, &project.executables)
}

pub fn linux_executables(project: &LinuxProject) -> BTreeMap<&str, &DesktopExecutable> {
    with_app(&project.app, &project.executables)
}

fn with_app<'a, T>(app: &'a T, others: &'a BTreeMap<String, T>) -> BTreeMap<&'a str, &'a T> {
    let others = others.iter().map(|(id, entry)| (id.as_str(), entry));
    others.chain([("app", app)]).collect()
}

pub fn android_modules(project: &AndroidProject) -> BTreeMap<String, AndroidModule> {
    let app = &project.app;
    let mut android = app.android.clone();
    let main = android.source_sets.entry("main".into()).or_default();
    main.manifest = Some(app.manifest.clone());
    let module = AndroidModule {
        directory: ProjectPath::new("app").expect("a portable path"),
        kind: AndroidModuleKind::Application(AndroidApplication {
            android,
            application_id: Some(app.application_id.clone()),
            dynamic_features: app.dynamic_features.clone(),
            asset_packs: app.asset_packs.clone(),
        }),
        build: app.build.clone(),
        dependencies: app.dependencies.clone(),
    };
    let mut modules = project.modules.clone();
    modules.insert(":app".into(), module);
    modules
}
