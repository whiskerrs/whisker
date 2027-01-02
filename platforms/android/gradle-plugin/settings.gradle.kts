// Build of the Whisker Gradle plugin `rs.whisker.gradle`, which generated apps apply.

pluginManagement {
    repositories {
        gradlePluginPortal()
        google()
        mavenCentral()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

rootProject.name = "whisker-gradle"
include(":whisker-gradle-plugin")
