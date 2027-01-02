//! Checks the TypeScript of local modules with `tsc` and turns all of it into JavaScript.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use swc_common::errors::Handler;
use swc_common::{SourceMap, sync::Lrc};
use swc_ts_fast_strip::{Mode, Options, operate};
use whisker_cng::web::WebBuildPlan;
use whisker_plugin::FileEntry;
use whisker_plugin::project::ProjectPath;

const HELP: &str = "the types of local Whisker modules are checked with `tsc` 5.8 or newer, which `npm install --global typescript` installs";

/// Checks local modules against their contracts.
pub(crate) fn check(project_dir: &Path, plan: &WebBuildPlan) -> Result<()> {
    let modules: Vec<_> = plan
        .typescript
        .iter()
        .filter(|(_, sources)| sources.checked)
        .collect();
    if modules.is_empty() {
        return Ok(());
    }
    let step = crate::ui::ticking_step(
        crate::ui::OperationKind::Compile,
        format!("TypeScript types of {} module(s)", modules.len()),
    );
    let parallel = std::thread::available_parallelism().map_or(1, |count| count.get());
    let mut failures = Vec::new();
    for group in modules.chunks(parallel) {
        std::thread::scope(|scope| {
            let running: Vec<_> = group
                .iter()
                .map(|(path, sources)| {
                    scope.spawn(|| check_folder(project_dir, path.as_str(), &sources.folder))
                })
                .collect();
            for thread in running {
                let result = thread
                    .join()
                    .unwrap_or_else(|_| Err(anyhow!("the thread that ran `tsc` stopped")));
                failures.extend(result.err().map(|error| format!("{error:#}")));
            }
        });
    }
    if failures.is_empty() {
        step.done("");
        return Ok(());
    }
    step.fail("");
    // Every module reports the same missing compiler.
    failures.dedup();
    bail!(failures.join("\n"))
}

fn check_folder(project_dir: &Path, path: &str, sources: &Path) -> Result<()> {
    let compiler = compiler(sources);
    let config = project_dir.join(path).join("tsconfig.json");
    let result = Command::new(&compiler)
        .current_dir(sources.parent().unwrap_or(sources))
        .arg("--project")
        .arg(config)
        .output()
        .with_context(|| format!("{HELP}. Cannot run {}", compiler.display()))?;
    if result.status.success() {
        return Ok(());
    }
    let report = String::from_utf8_lossy(&result.stdout);
    let help = if report.contains("erasableSyntaxOnly'") {
        HELP
    } else {
        ""
    };
    bail!(
        "the TypeScript of `{path}` does not compile:\n{report}{}{help}",
        String::from_utf8_lossy(&result.stderr)
    )
}

/// Prefers the version a module installs for itself.
fn compiler(sources: &Path) -> PathBuf {
    let name = if cfg!(windows) { "tsc.cmd" } else { "tsc" };
    sources
        .ancestors()
        .map(|folder| folder.join("node_modules/.bin").join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| name.into())
}

/// The JavaScript to publish, by its place in the distribution.
pub(crate) fn javascript(plan: &WebBuildPlan) -> Result<BTreeMap<ProjectPath, FileEntry>> {
    let mut files = BTreeMap::new();
    for (path, sources) in &plan.typescript {
        let path = path.as_str();
        collect(&sources.folder, path, &mut files)
            .with_context(|| format!("read the TypeScript of `{path}`"))?;
    }
    Ok(files)
}

fn collect(
    folder: &Path,
    destination: &str,
    files: &mut BTreeMap<ProjectPath, FileEntry>,
) -> Result<()> {
    let entries =
        std::fs::read_dir(folder).with_context(|| format!("read {}", folder.display()))?;
    for entry in entries {
        let path = entry?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        let name = name.with_context(|| format!("{} is not UTF-8", path.display()))?;
        if path.is_dir() {
            if name != "node_modules" {
                collect(&path, &format!("{destination}/{name}"), files)?;
            }
        } else if let Some(stem) = name.strip_suffix(".ts")
            && !stem.ends_with(".d")
        {
            let code = erase_types(&path)?;
            files.insert(
                ProjectPath::new(format!("{destination}/{stem}.js"))?,
                FileEntry::binary(code.as_bytes()),
            );
        }
    }
    Ok(())
}

/// Replaces types with spaces, so that lines and columns stay the same.
fn erase_types(path: &Path) -> Result<String> {
    let source =
        std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let map: Lrc<SourceMap> = Default::default();
    let report = Report::default();
    let handler = Handler::with_emitter_writer(Box::new(report.clone()), Some(map.clone()));
    let options = Options {
        module: Some(true),
        filename: Some(path.display().to_string()),
        mode: Mode::StripOnly,
        ..Default::default()
    };
    operate(&map, &handler, source, options)
        .map(|output| output.code)
        .map_err(|error| anyhow!("{error}\n{}", report.text()))
}

#[derive(Clone, Default)]
struct Report(Arc<Mutex<Vec<u8>>>);

impl Report {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl Write for Report {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHISKER: &str = "export declare abstract class DoorSpec {
        abstract open(wide: boolean): void;
        abstract close(): void;
    }";

    fn project(name: &str) -> (PathBuf, WebBuildPlan) {
        let root =
            std::env::temp_dir().join(format!("whisker-typescript-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let sources = root.join("door/web");
        let generated = root.join("app/whisker_modules/door");
        let write = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(sources.join("package.json"), "{ \"type\": \"module\" }");
        write(
            sources.join("parts/hinge.ts"),
            "export const swing = (by: number) => by;",
        );
        write(generated.join("whisker.d.ts"), WHISKER);
        write(root.join("app/package.json"), "{ \"type\": \"module\" }");
        write(
            generated.join("tsconfig.json"),
            &serde_json::json!({
                "compilerOptions": {
                    "module": "nodenext", "types": [], "strict": true, "erasableSyntaxOnly": true,
                    "noEmit": true, "rootDirs": [sources, "."],
                },
                "include": [format!("{}/**/*.ts", sources.display()), "./*.d.ts"],
            })
            .to_string(),
        );
        let plan = serde_json::from_value(serde_json::json!({
            "version": 2,
            "wasm": {
                "manifest": "Cargo.toml", "package": "a", "target": "a", "kind": "cdylib",
                "features": [], "default_features": true,
            },
            "document": "index.html", "base_path": "/", "generated_artifacts": {},
            "distribution": {}, "typescript": { "whisker_modules/door": { "folder": sources, "checked": true } },
        }));
        (root, plan.unwrap())
    }

    fn door(root: &Path, method: &str) {
        std::fs::write(
            root.join("door/web/Door.ts"),
            format!(
                "import {{ DoorSpec }} from \"./whisker.js\";
                 import {{ swing }} from \"./parts/hinge.js\";
                 export class Door extends DoorSpec {{ {method} close() {{ swing(0); }} }}"
            ),
        )
        .unwrap();
    }

    #[test]
    #[ignore = "needs tsc"]
    fn a_class_that_follows_the_contract_is_accepted() {
        let (root, plan) = project("valid");
        door(&root, "open(wide: boolean) { swing(wide ? 90 : 10); }");
        check(&root.join("app"), &plan).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn publishes_the_javascript_of_every_file() {
        let (root, plan) = project("javascript");
        door(&root, "open(wide: boolean) { swing(wide ? 90 : 10); }");
        let write = |name: &str, text: &str| {
            let path = root.join("door/web").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("own.d.ts", "declare const own: number;");
        write("node_modules/other/index.ts", "export {};");
        let files = javascript(&plan).unwrap();
        let hinge = files.values().nth(1).unwrap().to_bytes().unwrap();
        assert_eq!(hinge, b"export const swing = (by        ) => by;");
        let names: Vec<_> = files.keys().map(ProjectPath::as_str).collect();
        assert_eq!(
            names,
            [
                "whisker_modules/door/Door.js",
                "whisker_modules/door/parts/hinge.js"
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "needs tsc"]
    fn a_class_that_does_not_follow_the_contract_stops_the_build() {
        let (root, plan) = project("invalid");
        door(&root, "");
        let error = check(&root.join("app"), &plan).unwrap_err().to_string();
        assert!(
            error.contains("TypeScript of `whisker_modules/door`"),
            "{error}"
        );
        assert!(error.contains("web/Door.ts(3,"), "{error}");
        door(&root, "enum Wide { Yes }");
        assert!(check(&root.join("app"), &plan).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn syntax_that_is_more_than_types_is_reported_with_its_place() {
        let (root, plan) = project("syntax");
        for text in ["\nexport enum Wide { Yes }", "\nexport const = 1;"] {
            std::fs::write(root.join("door/web/Door.ts"), text).unwrap();
            let error = format!("{:#}", javascript(&plan).unwrap_err());
            assert!(
                error.contains("TypeScript of `whisker_modules/door`"),
                "{error}"
            );
            assert!(error.contains("Door.ts:2:"), "{error}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
