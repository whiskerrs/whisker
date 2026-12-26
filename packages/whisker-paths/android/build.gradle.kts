// Gradle build for the `whisker-paths` module's Android half.

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "rs.whisker.modules.paths"
    compileSdk = 34

    defaultConfig {
        // Only needs Context.getCacheDir/getFilesDir, available since
        // API 1 — floor at 21 to match whisker-local-store.
        minSdk = 21
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
}

dependencies {
    implementation("rs.whisker:whisker-module-android:0.1.21")
}
