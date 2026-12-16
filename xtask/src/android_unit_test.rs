//! Android JVM unit tests.
//!
//! The SDK module and the module packages each keep JUnit tests under a
//! `test` source set, but no single Gradle build contains all of them: the
//! packages are normally built inside a generated application. This command
//! writes a throwaway Gradle build that includes the local SDK module and
//! every package with an `android/src/test/kotlin` directory, then runs
//! `testDebugUnitTest` across them. Packages resolve `whisker-module-android`
//! and the KSP processor to the local sources, as a generated application
//! with a local Host SDK does.

use std::fs;
use std::path::Path;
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

/// Package directory names under `packages/` that carry JVM unit tests.
fn packages_with_unit_tests(root: &Path) -> Result<Vec<String>> {
    let mut packages = Vec::new();
    for entry in fs::read_dir(root.join("packages")).context("read packages/")? {
        let path = entry?.path();
        if path.join("build.gradle.kts").is_file() && path.join("android/src/test/kotlin").is_dir()
        {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                packages.push(name.to_owned());
            }
        }
    }
    packages.sort();
    Ok(packages)
}

fn settings(root: &Path, packages: &[String]) -> String {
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
            "include(\":{package}\")\nproject(\":{package}\").projectDir = file({})\n",
            path(&format!("packages/{package}")),
        ));
    }
    settings
}

const BUILD: &str = r#"plugins {
    id("com.android.library") version "8.6.1" apply false
    id("org.jetbrains.kotlin.android") version "2.0.21" apply false
}

subprojects {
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
        assert!(packages.iter().any(|name| name == "whisker-web-browser"));
        let settings = settings(&root, &packages);
        assert!(settings.contains("include(\":whisker-module\")"));
        assert!(settings.contains("include(\":whisker-web-browser\")"));
    }

    #[test]
    fn kotlin_string_escapes_template_and_escape_characters() {
        assert_eq!(kotlin_string(Path::new("a\\b\"$c")), "\"a\\\\b\\\"\\$c\"");
    }
}
