subprojects {
    // The Android library plugin alone does not create the Kotlin source sets, and adds nothing without a warning.
    plugins.withId("org.jetbrains.kotlin.android") {
        val glue = rootDir.resolve("whisker_modules/${project.name}")
        if (glue.isDirectory) {
            extensions.configure<org.jetbrains.kotlin.gradle.dsl.KotlinAndroidProjectExtension> {
                sourceSets.getByName("main").kotlin.srcDir(glue)
            }
        }
    }
    configurations.configureEach {
        if (rootProject.findProject(":whisker-module") != null) {
            resolutionStrategy.dependencySubstitution {
                substitute(module("rs.whisker:whisker-module-android"))
                    .using(project(":whisker-module"))
            }
        } else {
            // A library module resolves its own compile classpath, so nothing else raises the SDK version it declares to the app's.
            resolutionStrategy.eachDependency {
                if (requested.group == "rs.whisker" && requested.name in setOf("whisker-module-android", "ksp")) {
                    useVersion("{{whisker_sdk_version}}")
                }
            }
        }
    }
}
