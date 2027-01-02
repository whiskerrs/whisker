use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use whisker_plugin::{Plugin, project::Project};

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureConfig {
    /// The project after this plugin. Without it the plugin changes nothing.
    pub result: Option<Project>,
    pub expected: Option<Project>,
    pub expected_app_dir: Option<PathBuf>,
    #[serde(default)]
    pub reject: bool,
}
pub struct Fixture;
impl Plugin for Fixture {
    const NAME: &'static str = "fixture-project";
    type Config = FixtureConfig;
    fn validate(&self, config: &FixtureConfig) -> Result<()> {
        ensure!(!config.reject, "fixture configuration rejected");
        Ok(())
    }
    fn apply(&self, project: &mut Project, app_dir: &Path, config: &FixtureConfig) -> Result<()> {
        if let Some(expected) = &config.expected {
            ensure!(project == expected, "edits of earlier plugins were lost");
        }
        if let Some(expected) = &config.expected_app_dir {
            ensure!(app_dir == expected, "app directory was lost");
        }
        if let Some(result) = &config.result {
            *project = result.clone();
        }
        Ok(())
    }
}
