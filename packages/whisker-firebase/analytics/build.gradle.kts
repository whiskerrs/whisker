plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    id("com.google.devtools.ksp") version "2.0.21-1.0.27"
}

android {
    namespace = "rs.whisker.modules.firebaseanalytics"
    compileSdk = 35
    defaultConfig { minSdk = 23 }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
        // play-services-measurement 23.x ships Kotlin 2.2 metadata; Whisker apps compile with Kotlin 2.0.
        freeCompilerArgs += "-Xskip-metadata-version-check"
    }
    sourceSets.getByName("main").kotlin.srcDirs("android/src/main/kotlin")
}

ksp {
    arg("whisker.moduleName", "WhiskerFirebaseAnalytics")
    arg("whisker.crateName", "whisker-firebase-analytics")
}

dependencies {
    // Play Services (basement/base) still declares androidx.fragment:fragment:1.1.0,
    // which Google Play Console flags as an outdated SDK. Raise the floor so the
    // resolved version is a reviewed release without adding a direct dependency.
    constraints {
        implementation("androidx.fragment:fragment:1.8.9") {
            because("play-services-basement pins fragment 1.1.0; Google Play requires 1.2.1+")
        }
    }
    implementation("rs.whisker:whisker-module-android:0.1.21")
    ksp("rs.whisker:ksp:0.1.21")
    implementation(platform("com.google.firebase:firebase-bom:34.19.0"))
    implementation("com.google.firebase:firebase-analytics")
}
