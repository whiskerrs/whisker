//! Plugins that edit a platform project.

use crate::project::Project;
use anyhow::Result;
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;

/// A plugin that edits the project of the platform being generated.
///
/// Whisker declares the standard project first. Plugins that `whisker.rs` does not
/// name run next in name order, and plugins it names run last in the order it names
/// them. Each plugin sees the edits of the plugins before it, so a later plugin wins.
///
/// ```
/// use std::path::Path;
/// use whisker_plugin::{Plugin, project::Project};
///
/// struct Notes;
/// impl Plugin for Notes {
///     const NAME: &'static str = "notes";
///     type Config = ();
///     fn apply(&self, project: &mut Project, _: &Path, _: &()) -> anyhow::Result<()> {
///         if let Project::Web(web) = project {
///             web.title = "Notes".into();
///         }
///         Ok(())
///     }
/// }
/// ```
pub trait Plugin {
    /// Name that other plugins and the crate's metadata use for this plugin.
    const NAME: &'static str;

    /// Options that `whisker.rs` sets, or `()`.
    type Config: Serialize + DeserializeOwned + Default;

    /// Plugins whose edits this one reads. They run first, whatever `whisker.rs` says.
    fn after(&self) -> &'static [&'static str] {
        &[]
    }

    /// Plugins that read the edits of this one. They run later, whatever `whisker.rs` says.
    fn before(&self) -> &'static [&'static str] {
        &[]
    }

    /// Check the options before [`apply`](Self::apply) runs.
    fn validate(&self, _config: &Self::Config) -> Result<()> {
        Ok(())
    }

    /// Edit `project`. `app_dir` is the directory of the app crate.
    ///
    /// An error stops the generation. The plugin may read files, and generation
    /// writes the project to disk after every plugin has run.
    fn apply(&self, project: &mut Project, app_dir: &Path, config: &Self::Config) -> Result<()>;
}
