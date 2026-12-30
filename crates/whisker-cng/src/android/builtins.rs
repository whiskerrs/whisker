//! Existing configuration helpers contributing to the declarative main module.
//! Configuration and icon decoding stay shared with the mobile implementations.
use super::application;
use super::*;
use whisker_plugin::project::*;
use whisker_plugin::{GenerateContext, Plugin};

pub(crate) fn apply<P: Plugin>(
    plugin: &P,
    project: &mut AndroidProject,
    app_dir: &Path,
    cfg: &P::Config,
) -> Result<()> {
    let mut scratch = GenerateContext {
        android: Some(Default::default()),
        app_crate_dir: Some(app_dir.into()),
        ..Default::default()
    };
    Plugin::apply(plugin, &mut scratch, cfg)?;
    if scratch.journal.records.is_empty() {
        return Ok(());
    }
    let delta = scratch.android.expect("Android builtin context");
    let app = &mut project.app;
    if !delta.manifest.permissions.is_empty()
        || !delta.manifest.application_attributes.is_empty()
        || !delta.manifest.application_meta_data.is_empty()
    {
        let manifest = &mut app.manifest;
        for permission in delta.manifest.permissions {
            let node = XmlNode::Element(application::element(
                "uses-permission",
                &[("android:name", &permission)],
                vec![],
            ));
            if !manifest.children.contains(&node) {
                manifest.children.insert(0, node);
            }
        }
        let application = manifest.element("application", &[]);
        for a in delta.manifest.application_attributes {
            application.attributes.insert(a.name, a.value);
        }
        for m in delta.manifest.application_meta_data {
            application
                .children
                .push(XmlNode::Element(application::element(
                    "meta-data",
                    &[("android:name", &m.name), ("android:value", &m.value)],
                    vec![],
                )));
        }
    }
    for p in delta.gradle.apply_plugins {
        application::add_plugin(&mut app.build, &p);
    }
    if !delta.gradle.dependencies.is_empty() {
        app.build.statements.push(format!(
            "dependencies {{\n{}\n}}",
            delta.gradle.dependencies.join("\n")
        ));
    }
    for (path, entry) in delta.extra_files {
        crate::render::validate_extra_file_path(&path)?;
        project.files.insert(
            ProjectPath::new(path.to_string_lossy())?,
            ProjectFile::Generated { entry },
        );
    }
    Ok(())
}
