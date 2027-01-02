//! Runs plugins on a platform project.
//!
//! The caller supplies the standard project of the platform. The engine runs typed
//! or subprocess plugins on it one after another and checks the result. It never
//! writes files.

use crate::{Overwrite, overwrites::Writers, plugin_order::Step};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use whisker_config::Config;
use whisker_plugin::protocol::{self, Descriptor, Request, Response};
use whisker_plugin::{Plugin, project::Project};

/// A structurally valid project that every plugin has edited.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectComposition {
    /// Final declarations. Native schema/build validation belongs to a backend.
    pub project: Project,
    /// Values of one plugin that a later plugin changed or removed.
    pub overwrites: Vec<Overwrite>,
}

/// The plugins of one app.
///
/// All subprocesses are preflighted before any plugin edits the project. Duplicate
/// names, missing ordering references, and cycles are errors. A plugin without
/// options in the configuration runs with its defaults.
///
/// [`AppIcon`](crate::AppIcon) is a plugin of every engine.
pub struct ProjectEngine {
    plugins: Vec<Box<dyn Runner>>,
    app_dir: PathBuf,
}

impl ProjectEngine {
    /// An engine for the app crate in `app_dir`.
    pub fn new(app_dir: impl Into<PathBuf>) -> Self {
        Self {
            plugins: vec![Box::new(Typed(crate::AppIcon))],
            app_dir: app_dir.into(),
        }
    }

    /// Register a plugin of this process.
    pub fn register<P: Plugin + 'static>(&mut self, plugin: P) -> &mut Self {
        self.plugins.push(Box::new(Typed(plugin)));
        self
    }

    /// Register a binary implementing the versioned project protocol.
    /// Its declared name must match `name`. Ordering comes from the binary's
    /// preflight descriptor, not a second caller-maintained set of constraints.
    pub fn register_subprocess(
        &mut self,
        name: impl Into<String>,
        binary: impl Into<PathBuf>,
    ) -> &mut Self {
        self.plugins.push(Box::new(Subprocess {
            name: name.into(),
            binary: binary.into(),
        }));
        self
    }

    /// Run every plugin on `project`: first those `config` does not name, in name order,
    /// then those it names and its own edits, in its order.
    ///
    /// References between declarations may be incomplete until the last plugin has run.
    pub fn compose(&self, config: &Config, mut project: Project) -> Result<ProjectComposition> {
        let descriptors = self
            .plugins
            .iter()
            .map(|plugin| plugin.describe())
            .collect::<Result<Vec<_>>>()
            .context("preflight plugins")?;
        for (name, _) in config.plugins.plugins() {
            ensure!(
                descriptors.iter().any(|plugin| plugin.name == name),
                "plugin `{name}` is configured but not registered"
            );
        }
        let edits: Vec<_> = config.plugins.edits().collect();
        let steps: Vec<_> = descriptors
            .iter()
            .map(|plugin| Step {
                name: &plugin.name,
                after: plugin.after.iter().map(String::as_str).collect(),
                before: plugin.before.iter().map(String::as_str).collect(),
            })
            .chain(edits.iter().map(|(name, _)| Step {
                name,
                after: Vec::new(),
                before: Vec::new(),
            }))
            .collect();
        let mut writers = None;
        for index in crate::plugin_order::sort(&steps, config.plugins.names())? {
            let name = steps[index].name;
            let before = project.clone();
            match self.plugins.get(index) {
                Some(plugin) => plugin.apply(
                    &descriptors[index],
                    &mut project,
                    &self.app_dir,
                    config.plugins.get(name).unwrap_or(&Value::Null),
                ),
                None => edits[index - self.plugins.len()].1.apply(&mut project),
            }
            .with_context(|| format!("`{name}` failed"))?;
            ensure!(
                std::mem::discriminant(&before) == std::mem::discriminant(&project),
                "`{name}` changed the platform"
            );
            if project != before {
                let writers = match &mut writers {
                    Some(writers) => writers,
                    None => writers.insert(Writers::new(&before)?),
                };
                writers.record(name, &project)?;
            }
        }
        project
            .validate_structure()
            .context("validate composed project structure")?;
        Ok(ProjectComposition {
            project,
            overwrites: writers.map(Writers::finish).unwrap_or_default(),
        })
    }
}

trait Runner {
    fn describe(&self) -> Result<Descriptor>;
    fn apply(
        &self,
        descriptor: &Descriptor,
        project: &mut Project,
        app_dir: &Path,
        config: &Value,
    ) -> Result<()>;
}

struct Typed<P>(P);
impl<P: Plugin> Runner for Typed<P> {
    fn describe(&self) -> Result<Descriptor> {
        Ok(Descriptor::of(&self.0))
    }
    fn apply(
        &self,
        _: &Descriptor,
        project: &mut Project,
        app_dir: &Path,
        config: &Value,
    ) -> Result<()> {
        protocol::apply(&self.0, project, app_dir, config)
    }
}

struct Subprocess {
    name: String,
    binary: PathBuf,
}
impl Runner for Subprocess {
    fn describe(&self) -> Result<Descriptor> {
        match exchange(&self.binary, &self.name, &Request::Describe)? {
            Response::Describe { descriptor } => {
                ensure!(
                    descriptor.name == self.name,
                    "plugin identity mismatch: expected `{}`, received `{}`",
                    self.name,
                    descriptor.name
                );
                Ok(descriptor)
            }
            _ => bail!("plugin `{}` returned a project during preflight", self.name),
        }
    }
    fn apply(
        &self,
        descriptor: &Descriptor,
        project: &mut Project,
        app_dir: &Path,
        config: &Value,
    ) -> Result<()> {
        let request = Request::Apply {
            descriptor: descriptor.clone(),
            config: config.clone(),
            project: Box::new(project.clone()),
            app_dir: app_dir.into(),
        };
        match exchange(&self.binary, &self.name, &request)? {
            Response::Apply {
                descriptor: actual,
                project: edited,
            } => {
                ensure!(
                    &actual == descriptor,
                    "plugin `{}` changed its descriptor after preflight",
                    self.name
                );
                *project = *edited;
                Ok(())
            }
            _ => bail!(
                "plugin `{}` returned a descriptor instead of a project",
                self.name
            ),
        }
    }
}

fn exchange(binary: &Path, name: &str, request: &Request) -> Result<Response> {
    let bytes = protocol::encode(request)?;
    let mut child = Command::new(binary)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("spawn plugin `{name}` ({})", binary.display()))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    // Drain stdout concurrently with writing stdin. A rejecting child may reply
    // before consuming a large request; a valid response may also exceed pipe size.
    let output = std::thread::scope(|scope| -> Result<_> {
        let writer = scope.spawn(move || stdin.write_all(&bytes));
        let output = child
            .wait_with_output()
            .with_context(|| format!("wait for plugin `{name}`"))?;
        let written = writer
            .join()
            .map_err(|_| anyhow::anyhow!("plugin writer panicked"))?;
        ensure!(
            output.status.success(),
            "plugin `{name}` exited with {}; check stderr",
            output.status
        );
        written.with_context(|| format!("write request to plugin `{name}`"))?;
        Ok(output)
    })?;
    protocol::decode(&output.stdout).with_context(|| format!("response from plugin `{name}`"))
}
