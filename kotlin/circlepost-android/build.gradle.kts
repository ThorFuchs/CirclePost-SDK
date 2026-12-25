// The Android parts of the CirclePost Kotlin SDK (SDK-D22 §3.3): the native
// libraries, the key store over the Android Keystore, and the storage
// location. Built only with an Android SDK (settings.gradle.kts). The native
// libraries come from scripts/build-android-libs.sh and are not committed.
plugins {
    id("com.android.library")
}

val nativeLibraries: File = rootDir.resolve("../build/android/jniLibs")

android {
    namespace = "org.circlepost.android"
    compileSdk = 37

    defaultConfig {
        minSdk = 29
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        consumerProguardFiles("consumer-rules.pro")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") { jniLibs.directories.add(nativeLibraries.path) }
        getByName("androidTest") {
            kotlin.directories.add("../circlepost/src/testShared/kotlin")
            resources.directories.add("../../Tests/Fixtures")
        }
    }

    publishing {
        singleVariant("release") { withSourcesJar() }
    }

    packaging {
        resources.excludes += setOf("META-INF/LICENSE*", "META-INF/versions/9/OSGI-INF/MANIFEST.MF")
    }

    // Emulators that Gradle creates and starts itself: the oldest supported
    // Android and a current one.
    testOptions.managedDevices.localDevices {
        create("api29") {
            device = "Pixel 2"
            apiLevel = 29
            systemImageSource = "aosp"
            require64Bit = true
        }
        create("api36") {
            device = "Pixel 2"
            apiLevel = 36
            systemImageSource = "google_apis"
            require64Bit = true
        }
    }
}

kotlin {
    explicitApi()
}

dependencies {
    // JNA comes as its AAR, which carries the Android libraries of JNA itself.
    api(project(":circlepost")) { exclude(group = "net.java.dev.jna", module = "jna") }
    api("net.java.dev.jna:jna:5.19.1@aar")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
    // Only the assertions, which the shared test sources use.
    androidTestImplementation("org.junit.jupiter:junit-jupiter-api:6.1.3")
}

val checkNativeLibraries by tasks.registering {
    description = "Fails if scripts/build-android-libs.sh has not been run."
    val expected = listOf("arm64-v8a", "x86_64").map { nativeLibraries.resolve("$it/libcirclepost_ffi.so") }
    doLast {
        val missing = expected.filterNot { it.exists() }
        check(missing.isEmpty()) { "run scripts/build-android-libs.sh first, missing: $missing" }
    }
}

// Only what packages the libraries needs them; unit tests and lint do not.
tasks.matching { it.name.startsWith("merge") && it.name.endsWith("JniLibFolders") }.configureEach {
    dependsOn(checkNativeLibraries)
}
