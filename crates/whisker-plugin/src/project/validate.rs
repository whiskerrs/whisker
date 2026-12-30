//! Platform-independent structural validation without filesystem access

use super::*;
use anyhow::{Result, ensure};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub(super) fn project(project: &Project) -> Result<()> {
    match project {
        Project::Ios(apple) | Project::Macos(apple) => super::apple::validate_apple(apple),
        Project::Android(android) => {
            no_links(&android.files)?;
            files(&android.files)?;
            super::android::validate_android(android)
        }
        Project::Windows(windows) => {
            no_links(&windows.files)?;
            super::desktop::validate_windows(windows)
        }
        Project::Linux(linux) => {
            no_links(&linux.files)?;
            super::desktop::validate_linux(linux)
        }
        Project::Web(web) => {
            no_links(&web.files)?;
            super::web::validate_web(web)
        }
    }
}

pub(super) fn ids<'a>(ids: impl IntoIterator<Item = &'a String>) -> Result<()> {
    for id in ids {
        ensure!(
            !id.trim().is_empty() && !id.chars().any(char::is_control),
            "invalid empty/control-character project ID: {id:?}"
        );
    }
    Ok(())
}

pub(super) fn reference<K: Ord + std::borrow::Borrow<str>, T>(
    items: &BTreeMap<K, T>,
    id: &str,
    owner: &str,
) -> Result<()> {
    ensure!(
        items.contains_key(id),
        "{owner} references unknown ID {id:?}"
    );
    Ok(())
}

fn no_links(files: &ProjectFiles) -> Result<()> {
    for (path, file) in files {
        ensure!(
            !matches!(file, ProjectFile::PackageLink { .. }),
            "only iOS and macOS projects can have links: {}",
            path.as_str()
        );
    }
    Ok(())
}

pub(super) fn files(files: &ProjectFiles) -> Result<()> {
    unique_paths(files.keys(), "staged project files")
}

pub(super) fn unique_paths<'a>(
    paths: impl IntoIterator<Item = &'a ProjectPath>,
    owner: &str,
) -> Result<()> {
    let mut all = BTreeSet::new();
    for path in paths {
        ensure!(
            all.insert(path.as_str()),
            "{owner}: duplicate destination {}",
            path.as_str()
        );
    }
    for path in &all {
        for (index, _) in path.match_indices('/') {
            let ancestor = &path[..index];
            ensure!(
                !all.contains(ancestor),
                "{owner}: overlapping destinations {ancestor} and {path}"
            );
        }
    }
    Ok(())
}

pub(super) fn acyclic(graph: BTreeMap<&str, BTreeSet<&str>>) -> Result<()> {
    let mut pending: BTreeMap<_, _> = graph.iter().map(|(id, edges)| (*id, edges.len())).collect();
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (id, edges) in &graph {
        for edge in edges {
            dependents.entry(edge).or_default().push(id);
        }
    }
    let mut ready: VecDeque<_> = pending
        .iter()
        .filter_map(|(id, count)| (*count == 0).then_some(*id))
        .collect();
    while let Some(id) = ready.pop_front() {
        for dependent in dependents.get(id).into_iter().flatten() {
            let count = pending
                .get_mut(dependent)
                .expect("validated graph reference");
            *count -= 1;
            if *count == 0 {
                ready.push_back(*dependent);
            }
        }
    }
    let blocked: Vec<_> = pending
        .into_iter()
        .filter_map(|(id, count)| (count != 0).then_some(id))
        .collect();
    ensure!(
        blocked.is_empty(),
        "cyclic project dependencies involving: {}",
        blocked.join(", ")
    );
    Ok(())
}
