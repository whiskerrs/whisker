//! JavaScript between Rust and the TypeScript classes of modules.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use whisker_plugin::FileEntry;
use whisker_plugin::project::{ProjectFile, ProjectFiles, ProjectPath, Resource, ResourceKind};

use super::TypeScriptSources;
use crate::contract::typescript;
use crate::modules::ResolvedModule;

const FOLDER: &str = "whisker_modules";

/// One module whose Web implementation is TypeScript.
#[derive(Clone, Debug, serde::Serialize)]
pub struct TypeScriptModule {
    /// Cargo package name.
    pub package: String,
    pub sources: TypeScriptSources,
    /// Generated files by name.
    pub glue: BTreeMap<String, String>,
}

pub(crate) fn typescript_modules(modules: &[ResolvedModule]) -> Result<Vec<TypeScriptModule>> {
    let modules = modules
        .iter()
        .filter_map(|module| Some((module, module.typescript()?)));
    modules
        .map(|(module, sources)| {
            generate(module, sources)
                .with_context(|| format!("generate the JavaScript code of `{}`", module.package))
        })
        .collect()
}

fn generate(module: &ResolvedModule, sources: &Path) -> Result<TypeScriptModule> {
    let contract = module.contract()?.context(
        "a Web implementation in TypeScript needs a struct with `#[whisker::module]` in the crate",
    )?;
    for name in typescript::RESERVED_FILES {
        ensure!(
            !sources.join(name).exists(),
            "{name} has the name of a generated file. Rename it."
        );
    }
    let mut glue: BTreeMap<_, _> = typescript::render(&contract, &module.package)?
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text))
        .collect();
    // The author of a published module has checked it, and the app developer may not have `tsc`.
    let checked = module.registry_version.is_none() && module.git.is_none();
    if checked {
        let config = serde_json::to_string_pretty(&typescript::tsconfig(sources))?;
        glue.insert("tsconfig.json".into(), config);
    }
    Ok(TypeScriptModule {
        package: module.package.clone(),
        sources: TypeScriptSources {
            folder: sources.to_path_buf(),
            checked,
        },
        glue,
    })
}

pub(super) fn sources(modules: &[TypeScriptModule]) -> BTreeMap<String, TypeScriptSources> {
    modules
        .iter()
        .map(|module| (module.package.clone(), module.sources.clone()))
        .collect()
}

/// Imports that run before the application starts, so that Rust finds the classes.
pub(super) fn imports(modules: &[TypeScriptModule], base_path: &str) -> String {
    modules
        .iter()
        .map(|module| {
            format!(
                "      import \"{base_path}{FOLDER}/{}/glue.js\";\n",
                module.package
            )
        })
        .collect()
}

/// Adds the generated files and returns those the browser loads.
pub(super) fn add(files: &mut ProjectFiles, modules: &[TypeScriptModule]) -> Result<Vec<Resource>> {
    let mut resources = Vec::new();
    if modules.is_empty() {
        return Ok(resources);
    }
    let shared = [
        (
            "runtime.js",
            include_str!("../templates/web/whisker_modules/runtime.js"),
        ),
        ("package.json", "{ \"type\": \"module\" }\n"),
    ];
    let shared = shared
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text));
    let own = modules.iter().flat_map(|module| {
        let files = module.glue.iter();
        files.map(|(name, text)| (format!("{}/{name}", module.package), text.as_str()))
    });
    for (name, text) in shared.chain(own) {
        let path = ProjectPath::new(format!("{FOLDER}/{name}"))?;
        if name.ends_with(".js") {
            resources.push(Resource {
                source: path.clone(),
                destination: path.clone(),
                kind: ResourceKind::File,
            });
        }
        let entry = FileEntry::text(text);
        files.insert(path, ProjectFile::Generated { entry });
    }
    Ok(resources)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::modules::{ResolvedModulePlatforms, ResolvedPlatformImplementation};

    const CONTRACT: &str = "
        #[whisker::module] struct Door {}
        #[whisker::methods(Door)] trait DoorSpec { fn new() -> Result<Self, ModuleError>; }
    ";

    fn module(name: &str, contract: &str) -> (PathBuf, ResolvedModule) {
        let root = std::env::temp_dir().join(format!("whisker-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(root.join("web")).unwrap();
        std::fs::write(root.join("lib.rs"), contract).unwrap();
        let module = ResolvedModule {
            package: "a-door".into(),
            manifest_dir: root.clone(),
            ios_swift_sources: Vec::new(),
            android_kotlin_sources: Vec::new(),
            android_jni_sources: Vec::new(),
            platforms: ResolvedModulePlatforms {
                web: Some(ResolvedPlatformImplementation::TypeScript(root.join("web"))),
                ..Default::default()
            },
            git: None,
            registry_version: None,
            lib_source: Some(root.join("lib.rs")),
        };
        (root, module)
    }

    #[test]
    fn the_page_loads_the_classes_from_the_base_path() {
        let (root, module) = module("web-glue", CONTRACT);
        let mut config = whisker_config::Config::default();
        config.name("App");
        let mut inputs =
            super::super::inputs_from(&config, "app".into(), root.clone(), "\"1\"".into()).unwrap();
        inputs.base_path = "/sub/".into();
        inputs.typescript_modules = typescript_modules(&[module]).unwrap();
        let out = root.join("gen/web");
        super::super::sync(&out, &inputs).unwrap();

        let page = std::fs::read_to_string(out.join("index.html")).unwrap();
        assert!(page.contains("import \"/sub/whisker_modules/a-door/glue.js\";"));
        let plan = super::super::load_build_plan(&out).unwrap();
        let sources = &plan.typescript["a-door"];
        assert_eq!(sources.folder, root.join("web"));
        assert!(sources.checked);
        let published: Vec<_> = plan.distribution.keys().map(ProjectPath::as_str).collect();
        assert_eq!(
            published,
            [
                "index.html",
                "whisker_modules/a-door/glue.js",
                "whisker_modules/a-door/whisker.js",
                "whisker_modules/runtime.js",
            ]
        );
        assert!(out.join("whisker_modules/a-door/tsconfig.json").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_local_modules_are_checked() {
        let (root, mut module) = module("web-glue-published", CONTRACT);
        module.registry_version = Some("1.2.3".into());
        let modules = typescript_modules(&[module]).unwrap();
        assert!(!modules[0].sources.checked);
        assert!(!modules[0].glue.contains_key("tsconfig.json"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explains_sources_that_cannot_be_connected() {
        let (root, module) = module("web-glue-errors", CONTRACT);
        std::fs::write(root.join("web/whisker.ts"), "").unwrap();
        let error = format!("{:#}", typescript_modules(&[module]).unwrap_err());
        assert!(error.contains("whisker.ts has the name of a generated file"));
        std::fs::remove_dir_all(root).unwrap();

        let (root, module) = self::module("web-glue-nothing", "pub fn nothing() {}");
        let error = format!("{:#}", typescript_modules(&[module]).unwrap_err());
        assert!(error.contains("#[whisker::module]"), "{error}");
        std::fs::remove_dir_all(root).unwrap();
    }
}
