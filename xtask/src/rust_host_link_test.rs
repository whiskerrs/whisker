//! Generated Rust Host consumer link tests.
//!
//! Every module with an implementation for Web or Linux is linked through
//! the same CNG-generated bootstrap used by applications. This catches a
//! missing common element-schema export, a missing Host module definition, or
//! TypeScript that does not follow its contract before a package reaches users.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use whisker_cng::GenerationTarget;

const PACKAGE: &str = "rust-host-link-test";

pub fn run(root: &Path, host: &str) -> Result<()> {
    let fixture = root.join("tests/rust-host-link-test");
    let target = match host {
        "linux" => GenerationTarget::Linux,
        "web" => GenerationTarget::Web,
        _ => bail!("unknown Rust Host {host:?}; expected linux or web"),
    };
    let gen_dir = sync_project(&fixture, target)?;
    let target_dir = root.join("target/xtask/rust-host-link-test").join(host);
    if target == GenerationTarget::Web {
        // Also checks the TypeScript of modules.
        whisker_build::web::build(&whisker_build::web::WebBuild {
            dist_dir: gen_dir.join("dist"),
            project_dir: gen_dir,
            target_dir,
            package: format!("{PACKAGE}-whisker-web"),
            profile: whisker_build::Profile::Debug,
            features: Vec::new(),
            capture: None,
            development: false,
        })?;
        return Ok(());
    }

    let mut command = Command::new(super::cargo());
    command
        .current_dir(root)
        .env("CARGO_TARGET_DIR", target_dir)
        .arg("check")
        .arg("--manifest-path")
        .arg(gen_dir.join("Cargo.toml"));
    super::run(&mut command).with_context(|| format!("link generated {host} Host"))
}

fn sync_project(fixture: &Path, target: GenerationTarget) -> Result<PathBuf> {
    let manifest_path = fixture.join("Cargo.toml");

    let platform_dir = match target {
        GenerationTarget::Linux => "linux",
        GenerationTarget::Web => "web",
        _ => unreachable!("Rust Host link test only supports Linux and Web"),
    };
    let gen_dir = fixture.join("gen").join(platform_dir);
    if gen_dir.exists() {
        fs::remove_dir_all(&gen_dir)
            .with_context(|| format!("remove stale {}", gen_dir.display()))?;
    }

    let manifest = whisker_cli::manifest::resolve_with_selection(
        Some(&manifest_path),
        target,
        &Default::default(),
    )
    .context("generate the link-test application")?;
    ensure!(manifest.package == PACKAGE, "unexpected link-test package");
    let sync = manifest
        .projects
        .get(&target)
        .context("generator did not produce the link-test project")?;
    ensure!(
        sync.regenerated,
        "clean link-test project was not regenerated"
    );
    Ok(sync.gen_dir.clone())
}
