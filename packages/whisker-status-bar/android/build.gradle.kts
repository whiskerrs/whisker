// Gradle build for the `whisker-status-bar` module's Android half.

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "rs.whisker.modules.statusbar"
    compileSdk = 34

    defaultConfig {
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
    implementation("androidx.core:core-ktx:1.13.1")
}
