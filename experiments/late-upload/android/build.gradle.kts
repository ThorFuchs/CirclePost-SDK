plugins {
    id("com.android.application") version "9.5.3"
}

android {
    namespace = "org.circlepost.experiment.lateupload"
    compileSdk = 36

    defaultConfig {
        applicationId = "org.circlepost.experiment.lateupload"
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "1"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging { resources.excludes += "META-INF/**" }
}

dependencies {
    // Ed25519 for Android before 13, which has none of its own.
    implementation("org.bouncycastle:bcprov-jdk18on:1.82")
}
