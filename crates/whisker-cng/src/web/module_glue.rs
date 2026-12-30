//! JavaScript between Rust and the TypeScript classes of modules.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use whisker_plugin::FileEntry;
use whisker_plugin::project::*;

use crate::contract::typescript;
use crate::modules::ResolvedModule;

const FOLDER: &str = "whisker_modules";

/// Adds the modules whose Web implementation is TypeScript.
pub(crate) fn link(web: &mut WebProject, modules: &[ResolvedModule]) -> Result<()> {
    let modules: Vec<_> = modules
        .iter()
        .filter_map(|module| Some((module, module.typescript()?)))
        .collect();
    if modules.is_empty() {
        return Ok(());
    }
    let runtime = include_str!("../templates/web/whisker_modules/runtime.js");
    add(web, FOLDER, "runtime.js", runtime)?;
    add(web, FOLDER, "package.json", "{ \"type\": \"module\" }\n")?;
    for (module, sources) in modules {
        let package = &module.package;
        let folder = format!("{FOLDER}/{package}");
        let glue = glue(module, sources)
            .with_context(|| format!("generate the JavaScript code of `{package}`"))?;
        for (name, text) in glue {
            add(web, &folder, &name, &text)?;
        }
        web.typescript
            .insert(ProjectPath::new(&folder)?, module.package_path(sources)?);
        // The browser runs module scripts in order, so Rust finds the classes when it starts.
        web.head.push(WebHtmlContribution {
            id: format!("{package}-glue"),
            element: HtmlElement {
                name: "script".into(),
                attributes: [
                    ("type".into(), Some("module".into())),
                    (
                        "src".into(),
                        Some(format!("{}{folder}/glue.js", web.base_path)),
                    ),
                ]
                .into(),
                children: vec![],
            },
        });
    }
    Ok(())
}

/// Generated files by name.
fn glue(module: &ResolvedModule, sources: &Path) -> Result<BTreeMap<String, String>> {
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
    if module.registry_version.is_none() && module.git.is_none() {
        let config = serde_json::to_string_pretty(&typescript::tsconfig(sources))?;
        glue.insert("tsconfig.json".into(), config);
    }
    Ok(glue)
}

/// Stages a file, and publishes it if the browser loads it.
fn add(web: &mut WebProject, folder: &str, name: &str, text: &str) -> Result<()> {
    let path = ProjectPath::new(format!("{folder}/{name}"))?;
    if name.ends_with(".js") {
        web.resources.push(Resource {
            source: path.clone(),
            destination: path.clone(),
            kind: ResourceKind::File,
        });
    }
    let entry = FileEntry::text(text);
    web.files.insert(path, ProjectFile::Generated { entry });
    Ok(())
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

    fn inputs(module: ResolvedModule, base_path: &str) -> Result<super::super::WebProjectInputs> {
        let root = module.manifest_dir.clone();
        let mut config = whisker_config::Config::default();
        config.name("App").web(|web| {
            web.base_path(base_path);
        });
        let inputs =
            super::super::inputs_from(&config, "app".into(), root.clone(), "\"1\"".into())?;
        let Project::Web(mut project) = inputs.project()? else {
            unreachable!()
        };
        link(&mut project, &[module])?;
        Ok(super::super::WebProjectInputs {
            project: *project,
            packages: [("a-door".to_owned(), root)].into_iter().collect(),
            app_crate_dir: None,
            cargo_selection: inputs.cargo_selection,
            template_version: 1,
        })
    }

    #[test]
    fn the_page_loads_the_classes_before_the_application() {
        let (root, module) = module("web-glue", CONTRACT);
        let out = root.join("gen/web");
        super::super::sync_project(&out, &inputs(module, "/sub").unwrap()).unwrap();

        let page = std::fs::read_to_string(out.join("index.html")).unwrap();
        let glue = "<script src=\"/sub/whisker_modules/a-door/glue.js\" type=\"module\">";
        assert!(page.find(glue).unwrap() < page.find("import init").unwrap());
        let plan = super::super::load_build_plan(&out).unwrap();
        let folder = ProjectPath::new("whisker_modules/a-door").unwrap();
        let sources = &plan.typescript[&folder];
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
        let out = root.join("gen/web");
        super::super::sync_project(&out, &inputs(module, "/").unwrap()).unwrap();
        let plan = super::super::load_build_plan(&out).unwrap();
        assert!(plan.typescript.values().all(|sources| !sources.checked));
        assert!(!out.join("whisker_modules/a-door/tsconfig.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explains_sources_that_cannot_be_connected() {
        let (root, module) = module("web-glue-errors", CONTRACT);
        std::fs::write(root.join("web/whisker.ts"), "").unwrap();
        let error = format!("{:#}", inputs(module, "/").unwrap_err());
        assert!(error.contains("whisker.ts has the name of a generated file"));
        std::fs::remove_dir_all(root).unwrap();

        let (root, module) = self::module("web-glue-nothing", "pub fn nothing() {}");
        let error = format!("{:#}", inputs(module, "/").unwrap_err());
        assert!(error.contains("#[whisker::module]"), "{error}");
        std::fs::remove_dir_all(root).unwrap();
    }
}
