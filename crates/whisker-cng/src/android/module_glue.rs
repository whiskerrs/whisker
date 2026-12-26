//! Generated Kotlin of modules that declare a contract.

use anyhow::{Context, Result};
use whisker_plugin::FileEntry;
use whisker_plugin::project::{AndroidProjectIr, ProjectFile, ProjectPath};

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
        let files = crate::contract::render_kotlin(
            &contract,
            name,
            &crate_to_behaviors_class(name),
            package,
        )
        .with_context(|| format!("generate the Kotlin code of `{name}`"))?;
        for (path, text) in files {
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
