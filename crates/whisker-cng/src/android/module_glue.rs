//! Generated Kotlin of modules that declare a contract.

use std::path::Path;

use anyhow::{Context, Result};
use whisker_plugin::FileEntry;
use whisker_plugin::project::{AndroidProjectIr, ProjectFile, ProjectPath};

use crate::contract::Contract;
use crate::modules::{ModulePlatform, ResolvedModule, crate_to_behaviors_class};

/// The root build script adds each folder to the Kotlin sources of the
/// Gradle project with the same name.
pub(crate) fn add_module_glue(
    project: &mut AndroidProjectIr,
    modules: &[ResolvedModule],
) -> Result<()> {
    for module in modules {
        let Some(manifest) = module.native_manifest(ModulePlatform::Android) else {
            continue;
        };
        let Some(contract) = module.contract()? else {
            continue;
        };
        let name = &module.package;
        let package = manifest.kotlin_package.as_deref().with_context(|| {
            format!(
                "module `{name}` needs the Kotlin package of its classes: metadata.whisker.module.platforms.android.package"
            )
        })?;
        for (path, text) in render(&contract, name, package)? {
            project.files.insert(
                ProjectPath::new(format!("whisker_modules/{name}/{path}"))?,
                ProjectFile::Generated {
                    entry: FileEntry::text(text),
                },
            );
        }
    }
    Ok(())
}

/// The generated files of one module crate, by path. Empty without a contract.
#[doc(hidden)]
pub fn kotlin_module_glue(
    name: &str,
    lib_source: &Path,
    kotlin_package: &str,
) -> Result<Vec<(String, String)>> {
    match Contract::read(lib_source)? {
        Some(contract) => render(&contract, name, kotlin_package),
        None => Ok(Vec::new()),
    }
}

fn render(contract: &Contract, name: &str, package: &str) -> Result<Vec<(String, String)>> {
    crate::contract::render_kotlin(contract, name, &crate_to_behaviors_class(name), package)
        .with_context(|| format!("generate the Kotlin code of `{name}`"))
}
