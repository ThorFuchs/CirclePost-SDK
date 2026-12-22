// Circle Chat for Android (SDK-D22 S17d): the counterpart of demo/ios. Built
// from the Gradle project in kotlin/, only with an Android SDK.
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "org.circlepost.demo.chat"
    compileSdk = 37

    defaultConfig {
        applicationId = "org.circlepost.demo.chat"
        minSdk = 29
        // From 37 on, the local network needs the runtime permission
        // ACCESS_LOCAL_NETWORK, which the app does not ask for yet.
        targetSdk = 36
        versionCode = 1
        versionName = "1"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures { compose = true }

    sourceSets.getByName("androidTest") {
        // The in-memory provider of the SDK tests and its fixtures.
        kotlin.directories.add("../../kotlin/circlepost/src/testShared/kotlin")
        resources.directories.add("../../Tests/Fixtures")
    }

    packaging {
        resources.excludes += setOf("META-INF/LICENSE*", "META-INF/versions/9/OSGI-INF/MANIFEST.MF")
    }

    // An emulator that Gradle creates and starts itself.
    testOptions.managedDevices.localDevices.create("api29") {
        device = "Pixel 2"
        apiLevel = 29
        systemImageSource = "aosp"
        require64Bit = true
    }

    lint { disable += "OldTargetApi" }
}

dependencies {
    implementation(project(":circlepost-android"))
    implementation(project(":circlepost-chat")) { exclude(group = "net.java.dev.jna", module = "jna") }
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    // QR codes: ZXing and its camera view.
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    androidTestImplementation(platform("androidx.compose:compose-bom:2026.09.00"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    // Only the assertions, which the shared test sources use.
    androidTestImplementation("org.junit.jupiter:junit-jupiter-api:6.1.3")
}
