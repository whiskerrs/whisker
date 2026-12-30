//! `whisker new-module <name>` creates the crate of a Whisker module.
//!
//! The crate has a contract with a class for every platform, and it compiles as it is.
//! `whisker-foo` becomes a View or an object named `Foo`.

use anyhow::{Context, Result, anyhow, bail};
use clap::Args;
use std::path::PathBuf;

/// `whisker new-module` CLI arguments.
#[derive(Args, Debug)]
pub struct NewModuleArgs {
    /// The name of the crate, such as `whisker-camera`. Letters, digits, `-` and `_`,
    /// starting with a letter.
    pub name: String,

    /// The folder that receives `<name>/`. Defaults to the current one.
    #[arg(long)]
    pub path: Option<PathBuf>,

    /// What the module adds.
    #[arg(long, value_enum, default_value_t = ModuleShape::View)]
    pub shape: ModuleShape,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleShape {
    /// An element that `render!` places on screen.
    View,
    /// An object that Rust creates and calls, without anything on screen.
    Object,
}

pub fn run(args: NewModuleArgs) -> Result<()> {
    validate_crate_name(&args.name)?;
    let name = type_name(&args.name)?;
    let parent = args.path.unwrap_or_else(|| PathBuf::from("."));
    let folder = parent.join(&args.name);
    if folder.exists() {
        bail!(
            "{}: directory already exists. Pick a different name or remove it.",
            folder.display(),
        );
    }
    for (path, text) in files(&args.name, &name, args.shape) {
        let path = folder.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create {}", parent.display()))?;
        }
        std::fs::write(&path, text).with_context(|| format!("write {}", path.display()))?;
    }

    let folder = folder.display();
    eprintln!(
        "Created the Whisker module {folder}\n\
         \n\
         Next steps:\n  \
         1. Change the contract in src/lib.rs, and the class of each platform with it.\n  \
         2. In your app: `cargo add --path {folder}`.\n  \
         3. See https://whisker.rs/docs/authoring-a-module for the full reference."
    );
    Ok(())
}

macro_rules! template {
    ($path:literal) => {
        include_str!(concat!("templates/new_module/", $path, ".in"))
    };
}

fn files(crate_name: &str, name: &str, shape: ModuleShape) -> Vec<(String, String)> {
    let ident = crate_name.replace('-', "_");
    let swift = whisker_cng::modules::crate_to_swift_module(crate_name);
    let whisker = whisker_dep_version();
    let (desktop, usage, windows_include) = match shape {
        ModuleShape::View => (
            template!("view/Cargo.toml"),
            template!("view/README.md"),
            "    \"windows/**/*.cpp\",\n",
        ),
        ModuleShape::Object => (
            template!("object/Cargo.toml"),
            template!("object/README.md"),
            "",
        ),
    };
    let fill = |template: &str| {
        template
            .replace("{{desktop}}\n", desktop)
            .replace("{{usage}}\n", usage)
            .replace("{{windows_include}}", windows_include)
            .replace("{{crate}}", crate_name)
            .replace("{{ident}}", &ident)
            .replace("{{name}}", name)
            .replace("{{swift}}", &swift)
            .replace("{{whisker}}", &whisker)
            .replace("{{android_sdk}}", whisker_cng::WHISKER_SDK_VERSION)
            .replace(
                "{{apple_sdk}}",
                whisker_cng::ios_modules::WHISKER_IOS_SPM_VERSION,
            )
    };

    let kotlin = format!("android/src/main/kotlin/rs/whisker/modules/{ident}/{name}.kt");
    let apple = format!("apple/Sources/{swift}/{name}.swift");
    let web = format!("web/{name}.ts");
    let mut files = vec![
        ("Cargo.toml".into(), template!("Cargo.toml")),
        ("README.md".into(), template!("README.md")),
        (".gitignore".into(), template!("gitignore")),
        (
            "android/build.gradle.kts".into(),
            template!("build.gradle.kts"),
        ),
        ("apple/Package.swift".into(), template!("Package.swift")),
        ("web/package.json".into(), template!("package.json")),
    ];
    files.extend(match shape {
        ModuleShape::View => vec![
            ("src/lib.rs".into(), template!("view/lib.rs")),
            ("src/linux.rs".into(), template!("view/linux.rs")),
            (kotlin, template!("view/Host.kt")),
            (apple, template!("view/Host.swift")),
            (web, template!("view/Host.ts")),
            (format!("windows/{name}.cpp"), template!("view/Host.cpp")),
        ],
        ModuleShape::Object => vec![
            ("src/lib.rs".into(), template!("object/lib.rs")),
            ("src/desktop.rs".into(), template!("object/desktop.rs")),
            (kotlin, template!("object/Host.kt")),
            (apple, template!("object/Host.swift")),
            (web, template!("object/Host.ts")),
        ],
    });
    files
        .into_iter()
        .map(|(path, template)| (path, fill(template)))
        .collect()
}

/// The `major.minor` of this CLI, which every Whisker crate is released with.
fn whisker_dep_version() -> String {
    let mut parts = env!("CARGO_PKG_VERSION").split('.');
    let major = parts.next().unwrap_or("0");
    let minor = parts.next().unwrap_or("0");
    format!("{major}.{minor}")
}

/// Validate a cargo crate name. Rejects empty / non-letter-prefixed /
/// non-`[a-z0-9_-]+` inputs with an actionable message.
fn validate_crate_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("crate name must not be empty");
    }
    let first = name.chars().next().unwrap();
    if !first.is_ascii_alphabetic() {
        bail!(
            "crate name must start with a letter, got {first:?}. Try \
             `whisker-{name}` instead."
        );
    }
    for ch in name.chars() {
        if !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
            return Err(anyhow!(
                "crate name {name:?} contains invalid character {ch:?}. \
                 Use only ASCII letters / digits / `-` / `_`."
            ));
        }
    }
    Ok(())
}

/// `whisker-blur-view` is `BlurView`, and `foo-bar` is `FooBar`.
fn type_name(crate_name: &str) -> Result<String> {
    let short = crate_name.strip_prefix("whisker-").unwrap_or(crate_name);
    let name = whisker_cng::modules::crate_to_swift_module(short);
    if !name.starts_with(|first: char| first.is_ascii_alphabetic()) {
        bail!(
            "crate name {crate_name:?} needs a letter after `whisker-`, which starts a type name"
        );
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_is_named_after_the_crate() {
        assert_eq!(type_name("whisker-foo").unwrap(), "Foo");
        assert_eq!(type_name("whisker-blur-view").unwrap(), "BlurView");
        assert_eq!(type_name("foo-bar").unwrap(), "FooBar");
        assert!(type_name("whisker-3d").is_err());
        assert!(type_name("whisker-").is_err());
    }

    #[test]
    fn validate_rejects_invalid() {
        assert!(validate_crate_name("").is_err());
        assert!(validate_crate_name("1foo").is_err());
        assert!(validate_crate_name("whisker foo").is_err());
        assert!(validate_crate_name("whisker-foo").is_ok());
        assert!(validate_crate_name("whisker_foo").is_ok());
    }

    #[test]
    fn no_placeholder_is_left() {
        for shape in [ModuleShape::View, ModuleShape::Object] {
            for (path, text) in files("whisker-foo", "Foo", shape) {
                assert!(!text.contains("{{"), "{path}: {text}");
            }
        }
    }
}
