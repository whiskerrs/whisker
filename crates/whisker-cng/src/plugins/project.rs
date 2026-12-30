//! Runs the configuration helpers for iOS and Android on the platform project.
use super::*;
use anyhow::Result;
use std::path::Path;
use whisker_plugin::{
    Plugin, PluginConfig,
    project::{self, Project},
};

macro_rules! project_builtin {
    ($($ty:expr),+ $(,)?) => {
        impl crate::ProjectEngine {
            /// An engine with the plugins that Whisker itself provides.
            pub fn with_builtins(app_dir: impl Into<std::path::PathBuf>) -> Self {
                let mut engine = Self::new(app_dir);
                $(engine.register(Builtin($ty));)+
                engine
            }
        }
    };
}
project_builtin!(
    android_permissions::AndroidPermissions,
    android_meta_data::AndroidMetaData,
    android_application_attributes::AndroidApplicationAttributes,
    android_gradle_plugins::GradlePlugins,
    android_gradle_dependencies::GradleDependencies,
    android_extra_files::AndroidExtraFiles,
    app_icon::AppIcon,
    info_plist_extra::InfoPlistExtra,
    ios_extra_files::IosExtraFiles,
    ios_pbxproj_ops::IosPbxprojOps,
);

struct Builtin<P>(P);

impl<P: Plugin> project::Plugin for Builtin<P> {
    const NAME: &'static str = P::Config::NAME;
    type Config = P::Config;

    fn after(&self) -> &'static [&'static str] {
        self.0.after()
    }

    fn before(&self) -> &'static [&'static str] {
        self.0.before()
    }

    fn validate(&self, config: &P::Config) -> Result<()> {
        self.0.validate(config)
    }

    fn apply(&self, project: &mut Project, app_dir: &Path, config: &P::Config) -> Result<()> {
        match project {
            Project::Android(project) => {
                crate::android::builtins::apply(&self.0, project, app_dir, config)
            }
            Project::Ios(project) => crate::ios::builtins::apply(&self.0, project, app_dir, config),
            _ => Ok(()),
        }
    }
}
