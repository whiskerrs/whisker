// `whisker-module` — minimal Android surface for third-party
// Whisker modules. Carries `WhiskerValue`, `WhiskerUI` /
// `WhiskerContext` typealiases, `WhiskerApplication`. Separate from
// `:whisker-runtime` so modules pull in just the types they need
// (no host-side `WhiskerActivity` / `WhiskerView` /
// `WhiskerModuleRegistry`).
//
// Published independently as `rs.whisker:whisker-module-android` so native
// modules can depend on the authoring API without pulling in WhiskerView and
// the Host renderer.

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    `maven-publish`
}

group = "rs.whisker"
version = "0.0.0-dev"

android {
    // AGP namespace MUST be distinct from `:whisker-runtime`'s
    // (which also lives under the `rs.whisker.runtime` Kotlin
    // package) — otherwise AGP errors out with "Namespace is used
    // in multiple modules". The Kotlin sources inside can still
    // declare `package rs.whisker.runtime` for stable external
    // imports; this AGP-level namespace just disambiguates the
    // R class.
    namespace = "rs.whisker.runtime.moduleapi"
    compileSdk = 34

    defaultConfig {
        minSdk = 24

        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }

    publishing {
        singleVariant("release") {
            withSourcesJar()
            withJavadocJar()
        }
    }
}

dependencies {
    // `WhiskerInsetsDispatcher` exposes `WindowInsetsCompat` in its
    // public API and calls `ViewCompat.setOnApplyWindowInsetsListener` /
    // `getRootWindowInsets`. `api` (not `implementation`) so consuming
    // modules see `WindowInsetsCompat` on their compile classpath when
    // they write an inset callback.
    api("androidx.core:core-ktx:1.13.1")
    // `launchForResult` takes its `ActivityResultContract`. The version every generated app has.
    api("androidx.activity:activity:1.8.2")
    // The version `androidx.lifecycle` already brings into every app.
    api("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.7.3")
    implementation("androidx.swiperefreshlayout:swiperefreshlayout:1.1.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.7.3")

    // No annotation re-export needed (Phase M / Issue #59): a
    // module's `build.gradle.kts` depends on this AAR alone for
    // runtime types; the `ksp(...)` processor stays separate as a
    // build-time dep.
}

publishing {
    publications {
        register<MavenPublication>("release") {
            afterEvaluate {
                from(components["release"])
            }
            artifactId = "whisker-module-android"
            pom {
                name.set("Whisker module API (Android)")
                description.set(
                    "Minimal Android surface for third-party Whisker modules — " +
                        "WhiskerValue, Whisker* typealiases, WhiskerApplication.",
                )
                url.set("https://github.com/whiskerrs/whisker")
                licenses {
                    license {
                        name.set("MIT")
                        url.set("https://github.com/whiskerrs/whisker/blob/main/LICENSE-MIT")
                    }
                }
            }
        }
    }
    repositories {
        maven {
            name = "ghPages"
            url = uri(providers.gradleProperty("publishUrl").orElse("file://${rootProject.layout.buildDirectory.get()}/repo").get())
        }
    }
}
