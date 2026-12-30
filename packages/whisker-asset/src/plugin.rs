//! The plugin that adds the assets to the platform projects.
//!
//! Configure with `app.plugin::<WhiskerAsset>(|c| { c.dir("assets"); });`.
//! Paths are relative to the app crate. Directory contents retain their relative
//! paths; individual files use their basename. The plugin declares each
//! input as an AppFile; renderers read, fingerprint, and copy the bytes.
//! Android uses the application module's main assets/whisker directory, iOS/macOS copy
//! a whisker_assets folder into the application bundle, and Web distributes the
//! logical paths at its configured URL prefix. Windows uses a sibling asset
//! directory; Linux uses `share/<executable>/whisker_assets`.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};
use whisker_plugin::{Plugin, project::*};

const NAMESPACE: &str = "whisker_assets";
const WEB_STAGING: &str = "whisker_assets";
pub(crate) const WEB_BASE_META: &str = "whisker-asset-base";

/// Asset roots relative to the app crate. Symlinks and escaping paths are rejected.
#[derive(Default, Serialize, Deserialize)]
pub struct WhiskerAssetConfig {
    /// Directories to bundle recursively. Every regular file beneath
    /// each entry is included, keyed by its path relative to that
    /// directory.
    #[serde(default)]
    pub dirs: Vec<PathBuf>,
    /// Individual files to bundle. Keyed by the file's basename (its
    /// path relative to its own parent directory).
    #[serde(default)]
    pub files: Vec<PathBuf>,
}

impl WhiskerAssetConfig {
    /// Bundle a directory recursively. Path is relative to the app
    /// crate root, e.g. `c.dir("assets")`.
    pub fn dir(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.dirs.push(path.into());
        self
    }

    /// Bundle a single file. Path is relative to the app crate root,
    /// e.g. `c.file("branding/logo.png")`. The file bundles under its
    /// **basename** — `branding/logo.png` → `<ns>/logo.png` — so
    /// `resolve("logo.png")` finds it. Use [`Self::dir`] to preserve a
    /// subdirectory layout.
    pub fn file(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.files.push(path.into());
        self
    }
}

/// Bundles the configured assets with the app.
pub struct WhiskerAsset;

// Normalize host separators without lossy Unicode conversion. Accept ./assets
// as before, while retaining ProjectPath's portable, app-relative contract.
fn project_path(path: &Path) -> Result<ProjectPath> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::Normal(value) => parts.push(value.to_str().context("non-UTF-8 asset path")?),
            Component::CurDir => {}
            _ => anyhow::bail!(
                "whisker-asset: path `{}` must be relative to the app crate and contain no ..",
                path.display()
            ),
        }
    }
    ProjectPath::new(parts.join("/"))
}

// logical path -> app-relative source. Keeping sources in the project lets the common
// staging layer preserve file modes and notice changes in bytes on regeneration.
fn collect(cfg: &WhiskerAssetConfig, root: &Path) -> Result<BTreeMap<ProjectPath, ProjectPath>> {
    let mut assets = BTreeMap::new();
    for (path, directory) in cfg
        .dirs
        .iter()
        .map(|p| (p, true))
        .chain(cfg.files.iter().map(|p| (p, false)))
    {
        let source = project_path(path)?;
        let mut abs = root.to_path_buf();
        for part in source.as_str().split('/') {
            abs.push(part);
            let metadata = std::fs::symlink_metadata(&abs).with_context(|| {
                format!(
                    "whisker-asset: declared input does not exist or cannot be read: {}",
                    abs.display()
                )
            })?;
            ensure!(
                !metadata.file_type().is_symlink(),
                "whisker-asset: symlink input is not supported: {}",
                abs.display()
            );
        }
        ensure!(
            if directory {
                abs.is_dir()
            } else {
                abs.is_file()
            },
            "whisker-asset: input kind mismatch: {}",
            abs.display()
        );
        let logical_root = if directory {
            abs.clone()
        } else {
            abs.parent().unwrap().to_path_buf()
        };
        collect_path(root, &logical_root, &abs, &mut assets)?;
    }
    Ok(assets)
}
fn collect_path(
    root: &Path,
    logical_root: &Path,
    path: &Path,
    assets: &mut BTreeMap<ProjectPath, ProjectPath>,
) -> Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    ensure!(
        !metadata.file_type().is_symlink(),
        "whisker-asset: symlink input is not supported: {}",
        path.display()
    );
    if metadata.is_dir() {
        let mut entries = std::fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            collect_path(root, logical_root, &entry.path(), assets)?;
        }
    } else {
        ensure!(
            metadata.is_file(),
            "whisker-asset: input is not a regular file: {}",
            path.display()
        );
        let rel = project_path(path.strip_prefix(logical_root)?)?;
        let source = project_path(path.strip_prefix(root)?)?;
        if let Some(prior) = assets.get(&rel) {
            anyhow::bail!(
                "whisker-asset: two assets collide at `{}`: `{}` and `{}`",
                rel.as_str(),
                prior.as_str(),
                source.as_str()
            );
        }
        assets.insert(rel, source);
    }
    Ok(())
}
fn staged(assets: &BTreeMap<ProjectPath, ProjectPath>, prefix: &str) -> Result<ProjectFiles> {
    assets
        .iter()
        .map(|(rel, source)| {
            Ok((
                ProjectPath::new(format!("{prefix}/{}", rel.as_str()))?,
                ProjectFile::AppFile {
                    source: source.clone(),
                },
            ))
        })
        .collect()
}

impl Plugin for WhiskerAsset {
    const NAME: &'static str = "whisker-asset";
    type Config = WhiskerAssetConfig;

    fn validate(&self, cfg: &Self::Config) -> Result<()> {
        for path in cfg.dirs.iter().chain(&cfg.files) {
            project_path(path)?;
        }
        Ok(())
    }

    fn apply(&self, project: &mut Project, app_dir: &Path, cfg: &Self::Config) -> Result<()> {
        let assets = collect(cfg, app_dir)?;
        if assets.is_empty() {
            return Ok(());
        }
        match project {
            Project::Android(android) => {
                android
                    .files
                    .extend(staged(&assets, "app/src/main/assets/whisker")?);
                let root = ProjectPath::new("app/src/main/assets")?;
                let sources = &mut android.app.android.source_sets;
                let main = sources.entry("main".into()).or_default();
                if !main.assets.contains(&root) {
                    main.assets.push(root);
                }
            }
            Project::Ios(apple) | Project::Macos(apple) => {
                apple.app.resources.push(AppleResource::Copy {
                    resource: directory_resource(NAMESPACE.into())?,
                });
                apple.files.extend(staged(&assets, NAMESPACE)?);
            }
            Project::Web(web) => {
                ensure!(
                    !web.base_path.is_empty(),
                    "whisker-asset: Web application must declare base_path first"
                );
                web.files.extend(staged(&assets, WEB_STAGING)?);
                for path in assets.keys() {
                    web.resources.push(Resource {
                        source: ProjectPath::new(format!("{WEB_STAGING}/{}", path.as_str()))?,
                        destination: path.clone(),
                        kind: ResourceKind::File,
                    });
                }
                web.head.push(WebHtmlContribution {
                    id: WEB_BASE_META.into(),
                    element: HtmlElement {
                        name: "meta".into(),
                        attributes: [
                            ("name".into(), Some(WEB_BASE_META.into())),
                            ("content".into(), Some(web.base_path.clone())),
                        ]
                        .into(),
                        children: vec![],
                    },
                });
            }
            Project::Windows(windows) => {
                let directory = windows
                    .app
                    .executable
                    .destination
                    .as_str()
                    .rsplit_once('/')
                    .map(|(dir, _)| format!("{dir}/"))
                    .unwrap_or_default();
                windows.files.extend(staged(&assets, NAMESPACE)?);
                windows
                    .resources
                    .push(directory_resource(format!("{directory}{NAMESPACE}"))?);
            }
            Project::Linux(linux) => {
                let binary = linux
                    .app
                    .destination
                    .as_str()
                    .strip_prefix("bin/")
                    .filter(|s| !s.contains('/'))
                    .context(
                        "whisker-asset: Linux application must be installed directly in bin/",
                    )?;
                let destination = format!("share/{binary}/{NAMESPACE}");
                linux.files.extend(staged(&assets, NAMESPACE)?);
                linux.resources.push(directory_resource(destination)?);
            }
        }
        Ok(())
    }
}

fn directory_resource(destination: String) -> Result<Resource> {
    Ok(Resource {
        source: ProjectPath::new(NAMESPACE)?,
        destination: ProjectPath::new(destination)?,
        kind: ResourceKind::Directory,
    })
}
