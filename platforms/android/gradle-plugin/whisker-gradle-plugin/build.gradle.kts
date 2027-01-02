plugins {
    `kotlin-dsl`
    `java-gradle-plugin`
    `maven-publish`
}

group = "rs.whisker"
version = "0.1.0"

dependencies {
    // AGP's `AndroidComponentsExtension` — the modern (8.0+) variant
    // API the plugin reaches into to register the per-variant cargo
    // tasks. `compileOnly` because the consuming project always
    // brings its own AGP version and we don't want to drag a second
    // copy into the classpath.
    compileOnly("com.android.tools.build:gradle:8.6.1")
    testImplementation(kotlin("test"))
    testImplementation("org.ow2.asm:asm:9.6")
}

gradlePlugin {
    plugins {
        create("whiskerProject") {
            id = "rs.whisker.gradle"
            implementationClass = "rs.whisker.gradle.WhiskerProjectPlugin"
            displayName = "Whisker project plugin"
            description =
                "Builds the Rust library of a Whisker app and finds the AppEvents objects of its modules."
        }
    }
}

publishing {
    repositories {
        maven {
            name = "ghPages"
            url = uri(providers.gradleProperty("publishUrl").orElse("file://${rootProject.layout.buildDirectory.get()}/repo").get())
        }
    }
}

kotlin {
    jvmToolchain(17)
}
