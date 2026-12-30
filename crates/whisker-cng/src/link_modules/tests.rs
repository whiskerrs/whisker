//! Generated projects for a module that declares a contract.

use std::path::{Path, PathBuf};

use whisker_plugin::Plugin;
use whisker_plugin::project::{
    GradleDependency, GradleDependencySource, PackagePath, Project, ProjectFile, ProjectPath,
};

use super::LinkModules;
use crate::ios::{IosProjectInputs, inputs_from, sync_project};
use crate::modules::{
    NativeManifestKind, ResolvedModulePlatforms, ResolvedNativeManifest,
    ResolvedPlatformImplementation,
};
use crate::{Config, PackageFolders, ProjectDependencyGraph, ProjectEngine, ResolvedModule};

const CONTRACT: &str = "
    #[whisker::module] struct Notes {}
    #[whisker::methods(Notes)] trait NotesSpec { fn new() -> Result<Self, ModuleError>; }
";

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("whisker-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let fixture = Self(root);
        fixture.write("module/src/lib.rs", CONTRACT);
        fixture.write("module/apple/Package.swift", "// author");
        fixture.write("module/apple/vendored/A.xcframework/x.txt", "author");
        fixture.write("module/apple/Sources/ANotes/Notes.swift", "// author");
        fixture.write("module/apple/Sources/ANotes/Parts/Part.swift", "// author");
        fixture.write("module/example/Cargo.toml", "author");
        fixture
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn module(&self) -> ResolvedModule {
        let root = self.0.join("module");
        ResolvedModule {
            package: "a-notes".into(),
            platforms: ResolvedModulePlatforms {
                ios: Some(ResolvedPlatformImplementation::NativeManifest(
                    ResolvedNativeManifest {
                        path: root.join("apple/Package.swift"),
                        kind: NativeManifestKind::SwiftPm,
                        kotlin_package: None,
                    },
                )),
                ..Default::default()
            },
            git: None,
            registry_version: None,
            lib_source: Some(root.join("src/lib.rs")),
            manifest_dir: root,
        }
    }

    fn sync(&self, out: &Path, modules: Vec<ResolvedModule>) -> bool {
        let mut config = Config::default();
        config.name("Notes").bundle_id("test.notes");
        config.ios(|ios| {
            ios.scheme("Notes");
        });
        let inputs = inputs_from(&config, self.0.clone(), "notes".into()).unwrap();
        let graph = ProjectDependencyGraph {
            packages: modules
                .iter()
                .map(|module| (module.package.clone(), module.manifest_dir.clone()))
                .collect(),
            modules,
            cng_plugins: Vec::new(),
            host_sdk: None,
            whisker_git: None,
        };
        let project = ProjectEngine::new(&self.0)
            .register(LinkModules::new(&graph, &self.0))
            .compose(&config, inputs.project().unwrap())
            .unwrap()
            .project;
        let Project::Ios(project) = project else {
            unreachable!()
        };
        let inputs = IosProjectInputs {
            project: *project,
            packages: graph.packages,
            project_name: "Notes".into(),
            app_crate_dir: None,
            cargo_selection: Default::default(),
            template_version: 1,
        };
        sync_project(out, &inputs).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn the_swift_package_links_to_the_author_and_adds_the_glue() {
    let fixture = Fixture::new("links");
    // The module's own example app. A link to `example` would contain itself.
    let out = fixture.0.join("module/example/gen/ios");
    assert!(fixture.sync(&out, vec![fixture.module()]));
    assert!(
        !fixture.sync(&out, vec![fixture.module()]),
        "nothing changed"
    );

    let package = out.join("whisker_modules/packages/a-notes");
    let target = package.join("Sources/ANotes");
    for link in [
        package.join("Package.swift"),
        package.join("vendored"),
        target.join("Notes.swift"),
        target.join("Parts"),
    ] {
        assert!(link.is_symlink(), "{}", link.display());
        assert!(link.exists(), "{}", link.display());
    }
    let glue = std::fs::read_to_string(target.join("WhiskerModuleGlue.swift")).unwrap();
    assert!(glue.contains("_whiskerRegisterModules_ANotes"));
    let manifest = std::fs::read_to_string(out.join("whisker_modules/Package.swift")).unwrap();
    assert!(manifest.contains(r#".package(name: "a-notes", path: "packages/a-notes")"#));

    fixture.write("module/apple/Sources/ANotes/More.swift", "// author");
    assert!(
        fixture.sync(&out, vec![fixture.module()]),
        "a file was added"
    );
    assert!(target.join("More.swift").is_symlink());

    assert!(fixture.sync(&out, Vec::new()));
    assert!(!package.exists());
    for file in [
        "apple/Sources/ANotes/Parts/Part.swift",
        "apple/vendored/A.xcframework/x.txt",
    ] {
        assert!(fixture.0.join("module").join(file).is_file(), "{file}");
    }
}

#[cfg(unix)]
#[test]
fn host_code_without_a_contract_is_linked_too() {
    let fixture = Fixture::new("no-contract");
    fixture.write("module/src/lib.rs", "pub fn nothing() {}");
    let out = fixture.0.join("app/gen/ios");
    assert!(fixture.sync(&out, vec![fixture.module()]));
    let target = out.join("whisker_modules/packages/a-notes/Sources/ANotes");
    assert!(target.join("Notes.swift").is_symlink());
    let glue = std::fs::read_to_string(target.join("WhiskerModuleGlue.swift")).unwrap();
    assert!(glue.contains("_whiskerRegisterModules_ANotes() {\n}\n"));
}

#[test]
fn a_package_path_leads_to_one_package_of_the_app() {
    let fixture = Fixture::new("package-path");
    let folder = |name: &str| (name.to_owned(), fixture.0.join("module"));
    let packages: PackageFolders = [folder("notes"), folder("twice"), folder("twice")]
        .into_iter()
        .collect();
    let resolve = |package: &str, path: &str| {
        let path = ProjectPath::new(path).unwrap();
        packages
            .resolve(&PackagePath {
                package: package.into(),
                path,
            })
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        resolve("notes", "apple"),
        Ok(fixture.0.join("module/apple"))
    );
    for (package, path, message) in [
        ("notes", "gone", "`notes` has no gone"),
        ("twice", "apple", "several versions of `twice`"),
        ("other", "apple", "does not depend on `other`"),
    ] {
        assert!(resolve(package, path).unwrap_err().contains(message));
    }
}

#[test]
fn a_mac_links_only_its_modules_and_its_own_platform_version() {
    let fixture = Fixture::new("macos");
    let mut config = Config::default();
    config.name("Notes").bundle_id("test.notes");
    let root = fixture.0.clone();
    let inputs =
        crate::macos::inputs_from(&config, "notes".into(), root.clone(), root.clone()).unwrap();
    let mut project = inputs.project().unwrap();
    let graph = ProjectDependencyGraph {
        modules: vec![fixture.module()],
        cng_plugins: Vec::new(),
        host_sdk: None,
        whisker_git: None,
        packages: PackageFolders::default(),
    };
    LinkModules::new(&graph, &root)
        .apply(&mut project, &root, &())
        .unwrap();
    let Project::Macos(macos) = project else {
        unreachable!()
    };
    assert!(macos.swift_packages.contains_key("whisker_modules"));
    let path = ProjectPath::new("whisker_modules/Package.swift").unwrap();
    let ProjectFile::Generated { entry } = &macos.files[&path] else {
        panic!("Package.swift is not generated")
    };
    let manifest = String::from_utf8(entry.to_bytes().unwrap()).unwrap();
    assert!(manifest.contains("platforms: [.macOS(.v14)]"));
    assert!(!manifest.contains("a-notes"), "the module is only for iOS");
}

struct AddDependency;

impl Plugin for AddDependency {
    const NAME: &'static str = "a-dependency";
    type Config = ();

    fn apply(&self, project: &mut Project, _: &Path, _: &()) -> anyhow::Result<()> {
        let Project::Android(android) = project else {
            unreachable!()
        };
        android.app.dependencies.push(GradleDependency {
            configuration: "implementation".into(),
            source: GradleDependencySource::Maven("test:first:1".into()),
        });
        Ok(())
    }
}

#[test]
fn gradle_modules_come_before_every_other_dependency_of_the_app() {
    let fixture = Fixture::new("gradle");
    fixture.write("module/android/build.gradle.kts", "// author");
    let mut module = fixture.module();
    module.platforms.android = Some(ResolvedPlatformImplementation::NativeManifest(
        ResolvedNativeManifest {
            path: module.manifest_dir.join("android/build.gradle.kts"),
            kind: NativeManifestKind::Gradle,
            kotlin_package: Some("test.notes".into()),
        },
    ));
    let graph = ProjectDependencyGraph {
        packages: Default::default(),
        modules: vec![module],
        cng_plugins: Vec::new(),
        host_sdk: None,
        whisker_git: None,
    };
    let mut config = Config::default();
    config.name("Notes").bundle_id("test.notes");
    let inputs = crate::android::inputs_from(
        &config,
        "notes".into(),
        fixture.0.clone(),
        "notes".into(),
        "0".into(),
        "0".into(),
        "https://example.invalid/maven".into(),
    )
    .unwrap();
    let project = ProjectEngine::new(&fixture.0)
        .register(LinkModules::new(&graph, &fixture.0))
        .register(AddDependency)
        .compose(&config, inputs.project().unwrap())
        .unwrap()
        .project;
    let Project::Android(android) = project else {
        unreachable!()
    };
    let link = &android.package_modules[":a-notes"];
    assert_eq!(
        (link.package.as_str(), link.path.as_str()),
        ("a-notes", "android")
    );
    assert_eq!(
        android.app.dependencies[0].source,
        GradleDependencySource::Project(":a-notes".into())
    );
    let text = |path: &str| match &android.files[&ProjectPath::new(path).unwrap()] {
        ProjectFile::Generated { entry } => String::from_utf8(entry.to_bytes().unwrap()).unwrap(),
        other => panic!("{other:?}"),
    };
    let generated = "rs/whisker/runtime/generated";
    assert!(
        text(&format!(
            "app/src/main/kotlin/{generated}/WhiskerModuleBehaviors.kt"
        ))
        .contains("        ANotesBehaviors.registerAll()\n        WhiskerAppEvents.start()\n")
    );
    assert!(
        text(&format!(
            "whisker_modules/a-notes/{generated}/ANotesBehaviors.kt"
        ))
        .contains("object ANotesBehaviors")
    );
}
