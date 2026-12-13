import java.util.Properties

plugins {
    id("com.android.application")
}

// A release is signed with the owner's own key, which never enters the
// repository: a properties file outside it names the keystore (storeFile,
// relative to the file, or absolute), its password (storePassword,
// keyPassword) and the key (keyAlias). Its path is the Gradle property
// tessera.signing, or TESSERA_SIGNING, or else
// ~/.config/tessera/android-signing/signing.properties. With none there,
// a release builds unsigned.
val signingFile = file(
    (findProperty("tessera.signing") as String?)
        ?: System.getenv("TESSERA_SIGNING")
        ?: "${System.getProperty("user.home")}/.config/tessera/android-signing/signing.properties",
)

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

    signingConfigs {
        if (signingFile.isFile) {
            create("release") {
                val said = Properties().apply { signingFile.inputStream().use { load(it) } }
                fun setting(name: String) = said.getProperty(name)
                    ?: throw GradleException("$signingFile names no $name")
                storeFile = signingFile.parentFile.resolve(setting("storeFile"))
                storePassword = setting("storePassword")
                keyAlias = setting("keyAlias")
                keyPassword = setting("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("release")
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

    // Leave out the dependency list Google's tools add to an APK: it is
    // encrypted for Google only, and F-Droid rejects it.
    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }
}

// The Rust core and its Kotlin bindings, built fresh before every build
// (build-core.sh): into jniLibs/ and java/uniffi/, both ignored by git.
val buildCore = tasks.register<Exec>("buildCore") {
    description = "Builds the Rust core for Android and generates its Kotlin bindings."
    workingDir = rootDir
    commandLine("./build-core.sh")
    // The NDK named by ndkVersion, the same one that packages the app.
    val ndk = androidComponents.sdkComponents.ndkDirectory
    doFirst { environment("ANDROID_NDK_HOME", ndk.get().asFile.path) }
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
