//! Android JVM unit tests.
//!
//! The SDK module and the module packages each keep JUnit tests under a
//! `test` source set, but no single Gradle build contains all of them: the
//! packages are normally built inside a generated application. This command
//! writes a throwaway Gradle build that includes the local SDK module and
//! every package with an `android/src/test/kotlin` directory, adds the
//! generated Kotlin of module contracts, then runs `testDebugUnitTest`
//! across them. Packages resolve `whisker-module-android`
//! and the KSP processor to the local sources, as a generated application
//! with a local Host SDK does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

pub fn run(root: &Path) -> Result<()> {
    let packages = packages_with_unit_tests(root)?;
    let project = root.join("target/xtask/android-unit-test");
    fs::create_dir_all(&project).with_context(|| format!("create {}", project.display()))?;
    fs::write(
        project.join("settings.gradle.kts"),
        settings(root, &packages),
    )?;
    fs::write(project.join("build.gradle.kts"), BUILD)?;
    write_glue(&project.join("whisker_modules"), &packages)?;
    fs::copy(
        root.join("platforms/android/gradle.properties"),
        project.join("gradle.properties"),
    )
    .context("copy the SDK gradle.properties")?;

    let wrapper = if cfg!(windows) {
        root.join("platforms/android/gradle-plugin/gradlew.bat")
    } else {
        root.join("platforms/android/gradle-plugin/gradlew")
    };
    super::run(
        Command::new(wrapper)
            .current_dir(&project)
            .arg("--no-daemon")
            .arg("--project-dir")
            .arg(&project)
            .arg("testDebugUnitTest"),
    )
}

struct TestedPackage {
    name: String,
    /// The folder of `build.gradle.kts`.
    gradle: PathBuf,
    /// The Kotlin package of a module contract's classes.
    kotlin_package: Option<String>,
    lib_source: PathBuf,
}

fn write_glue(folder: &Path, packages: &[TestedPackage]) -> Result<()> {
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    for package in packages {
        let Some(kotlin_package) = &package.kotlin_package else {
            continue;
        };
        let files =
            whisker_cng::kotlin_module_glue(&package.name, &package.lib_source, kotlin_package)?;
        for (path, text) in files {
            let path = folder.join(&package.name).join(path);
            fs::create_dir_all(path.parent().context("a generated file has a folder")?)?;
            fs::write(path, text)?;
        }
    }
    Ok(())
}

/// Packages under `packages/` that carry JVM unit tests.
fn packages_with_unit_tests(root: &Path) -> Result<Vec<TestedPackage>> {
    let mut packages = Vec::new();
    for entry in fs::read_dir(root.join("packages")).context("read packages/")? {
        let path = entry?.path();
        if !path.join("android/src/test/kotlin").is_dir() {
            continue;
        }
        let manifest: toml_edit::DocumentMut =
            fs::read_to_string(path.join("Cargo.toml"))?.parse()?;
        let text = |item: Option<&toml_edit::Item>| item?.as_str().map(str::to_owned);
        let package = &manifest["package"];
        let android = &package["metadata"]["whisker"]["module"]["platforms"]["android"];
        let gradle = text(android.get("manifest"))
            .with_context(|| format!("{} has tests but no Android manifest", path.display()))?;
        packages.push(TestedPackage {
            name: text(package.get("name")).context("a package has a name")?,
            gradle: path
                .join(gradle)
                .parent()
                .context("a manifest has a folder")?
                .into(),
            kotlin_package: text(android.get("package")),
            lib_source: path.join("src/lib.rs"),
        });
    }
    packages.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(packages)
}

fn settings(root: &Path, packages: &[TestedPackage]) -> String {
    let path = |relative: &str| kotlin_string(&root.join(relative));
    let mut settings = format!(
        r#"pluginManagement {{
    repositories {{
        gradlePluginPortal()
        google()
        mavenCentral()
    }}
}}

dependencyResolutionManagement {{
    repositories {{
        google()
        mavenCentral()
    }}
}}

rootProject.name = "whisker-android-unit-test"
include(":whisker-module")
project(":whisker-module").projectDir = file({module})
includeBuild(file({ksp})) {{
    dependencySubstitution {{
        substitute(module("rs.whisker:ksp")).using(project(":ksp"))
    }}
}}
"#,
        module = path("platforms/android/module"),
        ksp = path("platforms/android/ksp"),
    );
    for package in packages {
        settings.push_str(&format!(
            "include(\":{name}\")\nproject(\":{name}\").projectDir = file({})\n",
            kotlin_string(&package.gradle),
            name = package.name,
        ));
    }
    settings
}

const BUILD: &str = r#"plugins {
    id("com.android.library") version "8.6.1" apply false
    id("org.jetbrains.kotlin.android") version "2.0.21" apply false
}

subprojects {
    plugins.withId("org.jetbrains.kotlin.android") {
        val glue = rootDir.resolve("whisker_modules/${project.name}")
        if (glue.isDirectory) {
            extensions.configure<org.jetbrains.kotlin.gradle.dsl.KotlinAndroidProjectExtension> {
                sourceSets.getByName("main").kotlin.srcDir(glue)
            }
        }
    }
    configurations.all {
        resolutionStrategy.dependencySubstitution {
            substitute(module("rs.whisker:whisker-module-android")).using(project(":whisker-module"))
        }
    }
}
"#;

fn kotlin_string(path: &Path) -> String {
    format!(
        "\"{}\"",
        path.display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_browser_redirect_tests_are_included() {
        let root = super::super::workspace_root().unwrap();
        let packages = packages_with_unit_tests(&root).unwrap();
        let names: Vec<_> = packages.iter().map(|package| &package.name).collect();
        assert_eq!(
            names,
            ["whisker-input", "whisker-svg", "whisker-web-browser"]
        );
        let settings = settings(&root, &packages);
        assert!(settings.contains("include(\":whisker-module\")"));
        assert!(settings.contains("include(\":whisker-web-browser\")"));
    }

    #[test]
    fn kotlin_string_escapes_template_and_escape_characters() {
        assert_eq!(kotlin_string(Path::new("a\\b\"$c")), "\"a\\\\b\\\"\\$c\"");
    }
}
