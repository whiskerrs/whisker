//! Existing mobile helpers contributing to the main iOS target.
use super::*;
use whisker_plugin::{GenerateContext, Plugin, project::*};
pub(crate) fn apply<P: Plugin>(
    plugin: &P,
    project: &mut AppleProject,
    app_dir: &Path,
    cfg: &P::Config,
) -> Result<()> {
    let mut scratch = GenerateContext {
        ios: Some(Default::default()),
        app_crate_dir: Some(app_dir.into()),
        ..Default::default()
    };
    Plugin::apply(plugin, &mut scratch, cfg)?;
    if scratch.journal.records.is_empty() {
        return Ok(());
    }
    let delta = scratch.ios.expect("iOS context");
    let target = &mut project.app;
    target.info_plist.extend(
        delta
            .info_plist
            .iter()
            .map(|(k, v)| (k.clone(), application::legacy_value(v))),
    );
    application::apply_ops(target, &delta.pbxproj_ops)?;
    for (path, entry) in delta.extra_files {
        crate::render::validate_extra_file_path(&path)?;
        project.files.insert(
            ProjectPath::new(path.to_str().context("non-UTF-8 plugin path")?)?,
            ProjectFile::Generated { entry },
        );
    }
    Ok(())
}
