//! Build and execute the application's generator without compiling its library.

use anyhow::{Context, Result, ensure};
use cargo_metadata::{Metadata, Package};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{GenerationReport, GenerationTarget};

/// Execute `whisker.rs` to generate the selected projects and return their report.
///
/// An empty target list generates all supported platforms. This builds a
/// separate executable containing CNG and discovered plugin dependencies,
/// avoiding compilation of the application library. Registered binaries supply
/// their own `main`; legacy `configure(&mut Config)` files receive a generation
/// entry point. Every invocation runs generation, including fingerprint checks.
/// Arbitrary application dependencies and features are not copied into this
/// executable. Registered binaries use the application's resolved CNG dependency;
/// legacy files use this CNG implementation's generation entry point.
pub fn generate(manifest_path: &Path, targets: &[GenerationTarget]) -> Result<GenerationReport> {
    generate_with_selection(manifest_path, targets, &crate::CargoSelection::default())
}

/// Generate projects with explicit application Cargo features and target.
pub fn generate_with_selection(
    manifest_path: &Path,
    targets: &[GenerationTarget],
    selection: &crate::CargoSelection,
) -> Result<GenerationReport> {
    generate_with_runner(manifest_path, targets, selection, &mut |command| {
        command.status()
    })
}

/// [`generate_with_selection`], handing the generator's command to `run` so
/// the caller decides where its output goes.
pub fn generate_with_runner(
    manifest_path: &Path,
    targets: &[GenerationTarget],
    selection: &crate::CargoSelection,
    run: &mut dyn FnMut(&mut Command) -> std::io::Result<std::process::ExitStatus>,
) -> Result<GenerationReport> {
    anyhow::ensure!(
        selection.target.is_none() || targets.len() == 1,
        "--cargo-target requires exactly one generation platform"
    );
    let manifest = crate::without_verbatim_prefix(
        &manifest_path
            .canonicalize()
            .context("resolve application manifest")?,
    );
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path(&manifest)
        .features(cargo_metadata::CargoOpt::AllFeatures)
        .exec()
        .context("resolve generator dependencies")?;
    let package = package_at(&metadata, &manifest)
        .context("generation requires an application package manifest")?;
    let crate_dir = manifest.parent().context("manifest has no parent")?;
    let source = crate_dir.join("whisker.rs");
    ensure!(
        source.is_file(),
        "no whisker.rs next to {}",
        manifest.display()
    );
    let canonical_source = source.canonicalize()?;
    let has_main = package.targets.iter().any(|target| {
        target.kind.iter().any(|kind| kind == "bin")
            && target.src_path.as_std_path().canonicalize().ok().as_ref() == Some(&canonical_source)
    });
    // Config types are host dependencies. Discover their declarations from
    // each requested runtime graph, but build the generator with its own
    // host features (application features must not enable host SDKs here).
    let mut plugins = Vec::new();
    let platforms = if targets.is_empty() {
        &GenerationTarget::ALL[..]
    } else {
        targets
    };
    for &platform in platforms {
        plugins.extend(
            crate::ProjectDependencyGraph::resolve_with_selection(
                &manifest,
                &package.name,
                &selection.for_platform(platform),
            )?
            .cng_plugins,
        );
    }
    let cng = if has_main {
        direct_dependency(&metadata, package, "whisker-cng")
    } else {
        None
    };
    if let Some(cng) = cng {
        ensure_generator_matches_cli(&cng.version, env!("CARGO_PKG_VERSION"))?;
    }
    let config = cng.and_then(|cng| direct_dependency(&metadata, cng, "whisker-config"));
    let cng_spec = dependency_spec(cng, Path::new(env!("CARGO_MANIFEST_DIR")), true);
    let config_spec = dependency_spec(
        config,
        &Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("whisker-config"),
        true,
    );
    let generator_dir = crate_dir.join("target/.whisker/generator");
    std::fs::create_dir_all(generator_dir.join("src"))?;
    let mut dependencies = format!("whisker-cng = {cng_spec}\nwhisker-config = {config_spec}\n");
    let mut seen = std::collections::BTreeSet::new();
    for plugin in plugins {
        if seen.insert(plugin.source_crate.clone()) {
            let package = metadata.packages.iter().find(|package| {
                package
                    .manifest_path
                    .parent()
                    .map(|path| path.as_std_path())
                    == Some(plugin.source_manifest_dir.as_path())
            });
            dependencies.push_str(&format!(
                "{} = {}\n",
                plugin.source_crate,
                dependency_spec(package, &plugin.source_manifest_dir, false)
            ));
        }
    }
    let entry = if has_main {
        source.clone()
    } else {
        let entry = generator_dir.join("src/main.rs");
        std::fs::write(
            &entry,
            format!(
                "include!({:?});\nfn main() {{ whisker_cng::run(configure); }}\n",
                source.to_string_lossy()
            ),
        )?;
        entry
    };
    let patches = workspace_patches(metadata.workspace_root.as_std_path())?;
    std::fs::write(
        generator_dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"__whisker_generator_{}\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\n{dependencies}\n[[bin]]\nname = \"__whisker_generator_{}\"\npath = {}\n\n[workspace]\n{patches}",
            package.name.replace('-', "_"),
            package.name.replace('-', "_"),
            toml_path(&entry),
        ),
    )?;
    seed_lockfile(metadata.workspace_root.as_std_path(), &generator_dir)?;

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let report = ReportFile(crate_dir.join(format!(
        "target/.whisker/reports/{}-{}.json",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .args(["run", "--quiet", "--release", "--manifest-path"])
        .arg(generator_dir.join("Cargo.toml"))
        .arg("--target")
        .arg(crate::generator::host_target()?)
        .arg("--target-dir")
        .arg(crate::without_verbatim_prefix(
            metadata
                .target_directory
                .join(".whisker/generator-build")
                .as_std_path(),
        ))
        .arg("--")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--report-path")
        .arg(&report.0)
        .env(crate::runner::QUIET_ENV, "1")
        .current_dir(crate_dir);
    selection.apply(&mut command);
    if let Some(target) = &selection.target {
        command.arg("--cargo-target").arg(target);
    }
    for target in targets {
        command.arg("--target").arg(target.as_str());
    }
    let status = run(&mut command).context("execute Whisker project generator")?;
    ensure!(
        status.success(),
        "Whisker project generation failed ({status})"
    );
    let generated: GenerationReport = serde_json::from_slice(&std::fs::read(&report.0).context(
        "generator did not write its completion report; whisker.rs must call whisker_cng::run",
    )?)
    .context("read generation report")?;
    ensure!(
        generated.schema_version == 1,
        "unsupported generation report version {}",
        generated.schema_version
    );
    ensure!(
        generated.selection == *selection,
        "generator did not preserve the requested Cargo selection; update the application whisker-cng dependency"
    );
    ensure!(
        generated.crate_dir.canonicalize().ok() == crate_dir.canonicalize().ok()
            && generated.package == package.name,
        "generator reported a different application"
    );
    let expected = if targets.is_empty() {
        &GenerationTarget::ALL[..]
    } else {
        targets
    };
    ensure!(
        expected
            .iter()
            .all(|target| generated.projects.contains_key(target)),
        "generator did not complete every requested platform"
    );
    Ok(generated)
}

/// The package at `manifest`, compared in canonical form because on Windows only
/// one of the two paths may start with `\\?\`.
pub(crate) fn package_at<'a>(metadata: &'a Metadata, manifest: &Path) -> Option<&'a Package> {
    let manifest = manifest.canonicalize().ok()?;
    metadata.packages.iter().find(|package| {
        package
            .manifest_path
            .canonicalize()
            .is_ok_and(|path| path == manifest)
    })
}

/// Execute the application's `store.rs` and return the report it wrote,
/// or `None` when the application has no `store.rs`.
///
/// The executable links `whisker` alone — none of the generator's
/// plugins — so it cannot be broken by, or break, project generation.
pub fn run_store(manifest_path: &Path) -> Result<Option<Vec<u8>>> {
    let manifest = crate::without_verbatim_prefix(
        &manifest_path
            .canonicalize()
            .context("resolve application manifest")?,
    );
    let crate_dir = manifest.parent().context("manifest has no parent")?;
    let source = crate_dir.join("store.rs");
    if !source.is_file() {
        return Ok(None);
    }
    let metadata = cargo_metadata::MetadataCommand::new()
        .manifest_path(&manifest)
        .features(cargo_metadata::CargoOpt::AllFeatures)
        .exec()
        .context("resolve store.rs dependencies")?;
    let package = package_at(&metadata, &manifest)
        .context("store.rs requires an application package manifest")?;
    let whisker = direct_dependency(&metadata, package, "whisker");
    if let Some(whisker) = whisker {
        ensure_matches_cli("whisker", &whisker.version, env!("CARGO_PKG_VERSION"))?;
    }
    // A registry `whisker` is replaced by this CLI's own: the same
    // version once released, but a CLI built from a checkout carries a
    // `whisker::store` the registry copy of that version may lack.
    let whisker_spec = dependency_spec(
        whisker.filter(|package| {
            !package
                .source
                .as_ref()
                .is_some_and(|source| source.is_crates_io())
        }),
        &Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("whisker"),
        true,
    );

    let program_dir = crate_dir.join("target/.whisker/store");
    std::fs::create_dir_all(&program_dir)?;
    let name = format!("__whisker_store_{}", package.name.replace('-', "_"));
    let patches = workspace_patches(metadata.workspace_root.as_std_path())?;
    std::fs::write(
        program_dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\nwhisker = {whisker_spec}\n\n[[bin]]\nname = \"{name}\"\npath = {}\n\n[workspace]\n{patches}",
            toml_path(&source),
        ),
    )?;
    seed_lockfile(metadata.workspace_root.as_std_path(), &program_dir)?;

    let report = ReportFile(crate_dir.join(format!(
        "target/.whisker/reports/store-{}.json",
        std::process::id()
    )));
    std::fs::create_dir_all(report.0.parent().context("report path has no parent")?)?;
    let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(["run", "--quiet", "--release", "--manifest-path"])
        .arg(program_dir.join("Cargo.toml"))
        .arg("--target")
        .arg(crate::generator::host_target()?)
        .arg("--target-dir")
        .arg(crate::without_verbatim_prefix(
            metadata
                .target_directory
                .join(".whisker/store-build")
                .as_std_path(),
        ))
        .arg("--")
        .arg("--report-path")
        .arg(&report.0)
        .current_dir(crate_dir)
        .status()
        .context("execute store.rs")?;
    ensure!(status.success(), "store.rs failed ({status})");
    std::fs::read(&report.0)
        .context("store.rs did not write its report; its main must call whisker::store::run")
        .map(Some)
}

/// The CLI and the application's generator exchange arguments and a report
/// whose shape is only guaranteed within one release.
fn ensure_generator_matches_cli(
    application: &cargo_metadata::semver::Version,
    cli: &str,
) -> Result<()> {
    ensure!(
        application.to_string() == cli,
        "this app resolves whisker-cng {application}, but this whisker CLI is {cli}; they must be the same version.\n\
         Update the app: set `whisker` and `whisker-cng` to \"{cli}\" in Cargo.toml, or run \
         `cargo update -p whisker -p whisker-cng` if its version requirements already allow {cli}.\n\
         Or install the matching CLI: `cargo install whisker-cli --version {application} --locked`"
    );
    Ok(())
}

fn ensure_matches_cli(
    name: &str,
    application: &cargo_metadata::semver::Version,
    cli: &str,
) -> Result<()> {
    ensure!(
        application.to_string() == cli,
        "this app resolves {name} {application}, but this whisker CLI is {cli}; they must be the same version.\n\
         Update the app: set `{name}` to \"{cli}\" in Cargo.toml.\n\
         Or install the matching CLI: `cargo install whisker-cli --version {application} --locked`"
    );
    Ok(())
}

struct ReportFile(PathBuf);
impl Drop for ReportFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn direct_dependency<'a>(
    metadata: &'a Metadata,
    package: &Package,
    name: &str,
) -> Option<&'a Package> {
    let node = metadata
        .resolve
        .as_ref()?
        .nodes
        .iter()
        .find(|node| node.id == package.id)?;
    node.deps
        .iter()
        .filter(|dep| {
            dep.dep_kinds
                .iter()
                .any(|kind| kind.kind == cargo_metadata::DependencyKind::Normal)
        })
        .filter_map(|dep| {
            metadata
                .packages
                .iter()
                .find(|package| package.id == dep.pkg)
        })
        .find(|package| package.name == name)
}

fn dependency_spec(package: Option<&Package>, fallback: &Path, default_features: bool) -> String {
    let features = if default_features {
        ""
    } else {
        ", default-features = false"
    };
    if let Some(package) = package.filter(|package| {
        package
            .source
            .as_ref()
            .is_some_and(|source| source.is_crates_io())
    }) {
        return format!(
            "{{ version = {:?}{features} }}",
            format!("={}", package.version)
        );
    }
    // A path to the git checkout would be a different source than registry
    // requirements patched to the same repository, duplicating shared crates.
    if let Some(git) = package
        .and_then(|package| package.source.as_ref())
        .and_then(|source| git_dependency(&source.repr))
    {
        return format!("{{ {git}{features} }}");
    }
    let path = package
        .and_then(|package| package.manifest_path.parent())
        .map(|path| path.as_std_path())
        .unwrap_or(fallback);
    if path.join("Cargo.toml").is_file() {
        format!("{{ path = {}{features} }}", toml_path(path))
    } else {
        format!(
            "{{ version = {:?}{features} }}",
            format!("={}", env!("CARGO_PKG_VERSION"))
        )
    }
}

/// Convert a Cargo git source id such as
/// `git+https://host/repo?branch=main#<commit>` into the inline-table fields
/// that request the same source; the locked commit comes from the lockfile.
fn git_dependency(repr: &str) -> Option<String> {
    let source = repr.strip_prefix("git+")?;
    let source = source.split_once('#').map_or(source, |(source, _)| source);
    let (url, query) = source.split_once('?').unwrap_or((source, ""));
    let mut fields = format!("git = {}", toml_string(url));
    for (key, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
        if matches!(key, "branch" | "tag" | "rev") {
            fields.push_str(&format!(
                ", {key} = {}",
                toml_string(&percent_decode(value)?)
            ));
        }
    }
    Some(fields)
}

fn percent_decode(value: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut rest = value.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

/// Start a helper package from the application's lockfile so it builds the
/// revisions the application resolved (a git `branch` would otherwise follow
/// the remote), while keeping helper-only entries until that lockfile changes.
fn seed_lockfile(workspace: &Path, program_dir: &Path) -> Result<()> {
    let Ok(application) = std::fs::read(workspace.join("Cargo.lock")) else {
        return Ok(());
    };
    let lock = program_dir.join("Cargo.lock");
    let seed = program_dir.join("Cargo.lock.application");
    if lock.is_file() && std::fs::read(&seed).is_ok_and(|seed| seed == application) {
        return Ok(());
    }
    std::fs::write(&lock, &application)?;
    std::fs::write(&seed, &application)?;
    Ok(())
}

fn toml_string(value: &str) -> String {
    toml::Value::String(value.to_owned()).to_string()
}

fn toml_path(path: &Path) -> String {
    toml_string(&crate::without_verbatim_prefix(path).to_string_lossy())
}

fn workspace_patches(workspace: &Path) -> Result<String> {
    let document: toml::Value = std::fs::read_to_string(workspace.join("Cargo.toml"))?.parse()?;
    let Some(mut patches) = document.get("patch").cloned() else {
        return Ok(String::new());
    };
    if let Some(registries) = patches.as_table_mut() {
        for registry in registries
            .iter_mut()
            .map(|(_, value)| value)
            .filter_map(toml::Value::as_table_mut)
        {
            for dependency in registry
                .iter_mut()
                .map(|(_, value)| value)
                .filter_map(toml::Value::as_table_mut)
            {
                if let Some(path) = dependency.get("path").and_then(toml::Value::as_str) {
                    dependency.insert(
                        "path".into(),
                        toml::Value::String(
                            crate::without_verbatim_prefix(&workspace.join(path))
                                .to_string_lossy()
                                .into_owned(),
                        ),
                    );
                }
            }
        }
    }
    let mut table = toml::value::Table::new();
    table.insert("patch".into(), patches);
    Ok(toml::to_string(&table)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generator_version_must_match_the_cli() {
        let cli = env!("CARGO_PKG_VERSION");
        let same: cargo_metadata::semver::Version = cli.parse().unwrap();
        assert!(ensure_generator_matches_cli(&same, cli).is_ok());

        let older: cargo_metadata::semver::Version = "0.0.1".parse().unwrap();
        let message = ensure_generator_matches_cli(&older, cli)
            .unwrap_err()
            .to_string();
        assert!(message.contains("whisker-cng 0.0.1"), "{message}");
        assert!(
            message.contains(&format!("whisker CLI is {cli}")),
            "{message}"
        );
        assert!(
            message.contains("cargo install whisker-cli --version 0.0.1 --locked"),
            "{message}"
        );
    }

    #[test]
    fn registry_dependencies_keep_their_source_identity_and_resolved_version() {
        let metadata = cargo_metadata::MetadataCommand::new()
            .manifest_path(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .no_deps()
            .exec()
            .unwrap();
        let mut package = metadata
            .packages
            .into_iter()
            .find(|package| package.name == "whisker-cng")
            .unwrap();
        package.source = Some(cargo_metadata::Source {
            repr: "registry+https://github.com/rust-lang/crates.io-index".into(),
        });
        package.version = "99.1.2".parse().unwrap();
        let spec = dependency_spec(Some(&package), Path::new("/unused"), false);
        let manifest: toml::Value = format!("[dependencies]\nwhisker-cng = {spec}")
            .parse()
            .unwrap();
        let dependency = &manifest["dependencies"]["whisker-cng"];
        assert_eq!(dependency["version"].as_str(), Some("=99.1.2"));
        assert_eq!(dependency["default-features"].as_bool(), Some(false));
        assert!(dependency.get("path").is_none());
    }

    #[test]
    fn git_dependencies_keep_their_source_identity() {
        let metadata = cargo_metadata::MetadataCommand::new()
            .manifest_path(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .no_deps()
            .exec()
            .unwrap();
        let mut package = metadata
            .packages
            .into_iter()
            .find(|package| package.name == "whisker-cng")
            .unwrap();
        let precise = "a49233deac7e3f4ceda3593e9131134784592412";
        for (query, reference) in [
            ("?branch=main", Some(("branch", "main"))),
            ("?branch=fix%2Fnested", Some(("branch", "fix/nested"))),
            ("?tag=v0.2.1", Some(("tag", "v0.2.1"))),
            ("?rev=a49233d", Some(("rev", "a49233d"))),
            ("", None),
        ] {
            package.source = Some(cargo_metadata::Source {
                repr: format!("git+https://github.com/mathrunet/whisker{query}#{precise}"),
            });
            let spec = dependency_spec(Some(&package), Path::new("/unused"), false);
            let manifest: toml::Value = format!("[dependencies]\nwhisker-cng = {spec}")
                .parse()
                .unwrap();
            let dependency = manifest["dependencies"]["whisker-cng"].as_table().unwrap();
            let mut expected = toml::value::Table::new();
            expected.insert(
                "git".into(),
                "https://github.com/mathrunet/whisker".to_owned().into(),
            );
            if let Some((kind, value)) = reference {
                expected.insert(kind.into(), value.to_owned().into());
            }
            expected.insert("default-features".into(), false.into());
            assert_eq!(dependency, &expected, "{query}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn package_is_found_when_either_manifest_path_is_noncanonical() {
        let root =
            std::env::temp_dir().join(format!("whisker-cng-package-at-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        std::os::unix::fs::symlink(workspace, root.join("linked")).unwrap();
        let linked = root.join("linked/crates/whisker-cng/Cargo.toml");
        let metadata = cargo_metadata::MetadataCommand::new()
            .manifest_path(&linked)
            .no_deps()
            .exec()
            .unwrap();
        let canonical = linked.canonicalize().unwrap();
        let packages = [&canonical, &linked].map(|manifest| package_at(&metadata, manifest));
        std::fs::remove_dir_all(&root).unwrap();
        for package in packages {
            assert_eq!(package.unwrap().name, "whisker-cng");
        }
    }

    #[test]
    fn helper_lockfile_follows_the_application_lockfile() {
        let root =
            std::env::temp_dir().join(format!("whisker-cng-seed-lockfile-{}", std::process::id()));
        let program = root.join("target/.whisker/generator");
        std::fs::create_dir_all(&program).unwrap();
        std::fs::write(root.join("Cargo.lock"), "application v1").unwrap();
        seed_lockfile(&root, &program).unwrap();
        assert_eq!(
            std::fs::read_to_string(program.join("Cargo.lock")).unwrap(),
            "application v1"
        );

        // Cargo extends the helper lockfile with helper-only packages; an
        // unchanged application lockfile must not discard them.
        std::fs::write(program.join("Cargo.lock"), "application v1 + helper").unwrap();
        seed_lockfile(&root, &program).unwrap();
        assert_eq!(
            std::fs::read_to_string(program.join("Cargo.lock")).unwrap(),
            "application v1 + helper"
        );

        std::fs::write(root.join("Cargo.lock"), "application v2").unwrap();
        seed_lockfile(&root, &program).unwrap();
        assert_eq!(
            std::fs::read_to_string(program.join("Cargo.lock")).unwrap(),
            "application v2"
        );

        std::fs::remove_file(program.join("Cargo.lock")).unwrap();
        seed_lockfile(&root, &program).unwrap();
        assert_eq!(
            std::fs::read_to_string(program.join("Cargo.lock")).unwrap(),
            "application v2"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
