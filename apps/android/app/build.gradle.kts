plugins {
    id("com.android.application")
}

android {
    namespace = "app.tessera.phone"
    // The newest AndroidX libraries compile against 37; the app still
    // targets 36 (targetSdk), so nothing in how it runs changes.
    compileSdk = 37
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "app.tessera.phone"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        ndk {
            // Phones, and the emulator on a PC.
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        buildConfig = true
    }
}

// The Rust core and its Kotlin bindings, built fresh before every build
// (build-core.sh): into jniLibs/ and java/uniffi/, both ignored by git.
val buildCore = tasks.register<Exec>("buildCore") {
    description = "Builds the Rust core for Android and generates its Kotlin bindings."
    workingDir = rootDir
    commandLine("./build-core.sh")
}
tasks.named("preBuild") { dependsOn(buildCore) }

dependencies {
    implementation("androidx.core:core-ktx:1.19.1")
    implementation("androidx.activity:activity-ktx:1.13.0")
    implementation("androidx.work:work-runtime-ktx:2.12.0")
    implementation("androidx.camera:camera-camera2:1.7.0")
    implementation("androidx.camera:camera-lifecycle:1.7.0")
    implementation("androidx.camera:camera-view:1.7.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    // The generated bindings call the core through JNA.
    implementation("net.java.dev.jna:jna:5.19.1@aar")
}
