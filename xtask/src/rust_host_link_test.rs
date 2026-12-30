//! Generated Rust Host consumer link tests.
//!
//! Every module with an implementation for Web or Linux is linked through
//! the same CNG-generated bootstrap used by applications. This catches a
//! missing common element-schema export, a missing Host module definition, or
//! TypeScript that does not follow its contract before a package reaches users.
//!
//! The modules that `whisker new-module` writes are linked the same way.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use toml_edit::{DocumentMut, Item, value};
use whisker_cli::new_module::{ModuleShape, NewModuleArgs};
use whisker_cng::GenerationTarget;

const PACKAGE: &str = "rust-host-link-test";
const NEW_MODULES_PACKAGE: &str = "new-modules-link-test";

pub fn run(root: &Path, host: &str) -> Result<()> {
    let target = match host {
        "linux" => GenerationTarget::Linux,
        "web" => GenerationTarget::Web,
        _ => bail!("unknown Rust Host {host:?}; expected linux or web"),
    };
    link(
        root,
        &root.join("tests/rust-host-link-test"),
        PACKAGE,
        target,
    )?;
    let new_modules = write_new_modules(root)?;
    link(root, &new_modules, NEW_MODULES_PACKAGE, target)
}

/// An application that has one module of every shape.
fn write_new_modules(root: &Path) -> Result<PathBuf> {
    let app = root.join("target/xtask").join(NEW_MODULES_PACKAGE);
    if app.exists() {
        fs::remove_dir_all(&app).with_context(|| format!("remove stale {}", app.display()))?;
    }
    for (name, shape) in [
        ("whisker-new-view", ModuleShape::View),
        ("whisker-new-object", ModuleShape::Object),
    ] {
        whisker_cli::new_module::run(NewModuleArgs {
            name: name.into(),
            path: Some(app.clone()),
            shape,
        })?;
        use_this_checkout(root, &app.join(name).join("Cargo.toml"))?;
    }
    fs::create_dir_all(app.join("src"))?;
    let root = root.display();
    fs::write(
        app.join("Cargo.toml"),
        format!(
            r#"[package]
name = "{NEW_MODULES_PACKAGE}"
version = "0.0.0"
edition = "2024"

[workspace]

[lib]
crate-type = ["rlib"]

[dependencies]
whisker = {{ path = "{root}/crates/whisker" }}
whisker-new-view = {{ path = "whisker-new-view" }}
whisker-new-object = {{ path = "whisker-new-object" }}
"#
        ),
    )?;
    fs::write(
        app.join("src/lib.rs"),
        r#"use whisker::prelude::*;
use whisker_new_object::NewObject;
use whisker_new_view::NewView;

#[whisker::main]
fn app() -> Element {
    let greeting = NewObject::new().and_then(|object| object.greet("Whisker"));
    render! {
        View {
            NewView(highlighted: true, style: css!(width: px(100), height: px(100)))
            Text(value: greeting.unwrap_or_default())
        }
    }
}
"#,
    )?;
    fs::copy(
        format!("{root}/tests/rust-host-link-test/whisker.rs"),
        app.join("whisker.rs"),
    )?;
    fs::copy(format!("{root}/Cargo.lock"), app.join("Cargo.lock"))?;
    Ok(app)
}

/// The generated Host project is a workspace of its own, where a `[patch]` of the app has no effect.
fn use_this_checkout(root: &Path, manifest: &Path) -> Result<()> {
    let mut text: DocumentMut = fs::read_to_string(manifest)?.parse()?;
    let point = |dependency: &mut Item, path: &str| {
        let mut table = dependency.as_inline_table().cloned().unwrap_or_default();
        table.remove("version");
        table.insert("path", root.join(path).display().to_string().into());
        *dependency = value(table);
    };
    point(&mut text["dependencies"]["whisker"], "crates/whisker");
    point(&mut text["dev-dependencies"]["whisker"], "crates/whisker");
    if let Some(targets) = text.get_mut("target").and_then(Item::as_table_like_mut) {
        for (_, target) in targets.iter_mut() {
            point(
                &mut target["dependencies"]["whisker-linux"],
                "platforms/linux",
            );
        }
    }
    fs::write(manifest, text.to_string())?;
    Ok(())
}

fn link(root: &Path, app: &Path, package: &str, target: GenerationTarget) -> Result<()> {
    let host = platform_dir(target);
    let gen_dir = sync_project(app, package, target)?;
    let target_dir = root.join("target/xtask/rust-host-link-test").join(host);
    if target == GenerationTarget::Web {
        // Also checks the TypeScript of modules.
        whisker_build::web::build(&whisker_build::web::WebBuild {
            dist_dir: gen_dir.join("dist"),
            project_dir: gen_dir,
            target_dir,
            package: format!("{package}-whisker-web"),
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

fn platform_dir(target: GenerationTarget) -> &'static str {
    match target {
        GenerationTarget::Linux => "linux",
        GenerationTarget::Web => "web",
        _ => unreachable!("Rust Host link test only supports Linux and Web"),
    }
}

fn sync_project(app: &Path, package: &str, target: GenerationTarget) -> Result<PathBuf> {
    let manifest_path = app.join("Cargo.toml");
    let gen_dir = app.join("gen").join(platform_dir(target));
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
    ensure!(manifest.package == package, "unexpected link-test package");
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
