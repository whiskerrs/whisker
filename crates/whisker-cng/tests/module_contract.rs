//! Generated projects for a module that declares a contract.

use std::path::{Path, PathBuf};

use whisker_cng::modules::{
    ModulePlatform, NativeManifestKind, ResolvedModulePlatforms, ResolvedNativeManifest,
    ResolvedPlatformImplementation,
};
use whisker_cng::{Config, ResolvedModule};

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
        fixture.write(
            "module/Package.swift",
            r#"path: "ios/Sources/ANotes", "./vendored/A.xcframework""#,
        );
        fixture.write("module/vendored/A.xcframework/x.txt", "author");
        fixture.write("module/ios/Sources/ANotes/Notes.swift", "// author");
        fixture.write("module/ios/Sources/ANotes/Parts/Part.swift", "// author");
        fixture.write("module/ios/Frameworks/x.txt", "author");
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
            ios_swift_sources: Vec::new(),
            android_kotlin_sources: Vec::new(),
            android_jni_sources: Vec::new(),
            platforms: ResolvedModulePlatforms {
                ios: Some(ResolvedPlatformImplementation::NativeManifest(
                    ResolvedNativeManifest {
                        path: root.join("Package.swift"),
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
        let mut inputs = whisker_cng::ios::inputs_from(
            &config,
            out.join("whisker_modules"),
            self.0.clone(),
            "notes".into(),
        )
        .unwrap();
        inputs.modules = modules;
        whisker_cng::ios::sync(out, &inputs).unwrap()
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
    let target = package.join("ios/Sources/ANotes");
    for link in [
        package.join("Package.swift"),
        package.join("ios/Frameworks"),
        package.join("vendored"),
        target.join("Notes.swift"),
        target.join("Parts"),
    ] {
        assert!(link.is_symlink(), "{}", link.display());
        assert!(link.exists(), "{}", link.display());
    }
    assert!(!package.join("example").exists());
    let glue = std::fs::read_to_string(target.join("WhiskerModuleGlue.swift")).unwrap();
    assert!(glue.contains("_whiskerRegisterModules_ANotes"));
    let manifest = std::fs::read_to_string(out.join("whisker_modules/Package.swift")).unwrap();
    assert!(manifest.contains(r#".package(name: "a-notes", path: "packages/a-notes")"#));

    fixture.write("module/ios/Sources/ANotes/More.swift", "// author");
    assert!(
        fixture.sync(&out, vec![fixture.module()]),
        "a file was added"
    );
    assert!(target.join("More.swift").is_symlink());

    assert!(fixture.sync(&out, Vec::new()));
    assert!(!package.exists());
    for file in [
        "ios/Sources/ANotes/Parts/Part.swift",
        "ios/Frameworks/x.txt",
    ] {
        assert!(fixture.0.join("module").join(file).is_file(), "{file}");
    }
}

#[test]
fn a_module_without_a_contract_stays_in_its_own_folder() {
    let fixture = Fixture::new("legacy");
    fixture.write("module/src/lib.rs", "pub fn nothing() {}");
    let out = fixture.0.join("app/gen/ios");
    fixture.sync(&out, vec![fixture.module()]);
    assert!(!out.join("whisker_modules/packages").exists());
    let manifest = std::fs::read_to_string(out.join("whisker_modules/Package.swift")).unwrap();
    let own = fixture
        .module()
        .native_manifest(ModulePlatform::Ios)
        .unwrap()
        .path
        .clone();
    assert!(manifest.contains(own.parent().unwrap().to_str().unwrap()));
}
