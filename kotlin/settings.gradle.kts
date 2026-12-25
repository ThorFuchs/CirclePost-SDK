// CirclePost Kotlin SDK. JVM and Android share these modules.
pluginManagement {
    repositories {
        // Android tools and androidx only; everything else is on Maven Central.
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        // Google's mirror of Maven Central: Central answers shared CI runners with 429.
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositories {
        // Android tools and androidx only; everything else is on Maven Central.
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
    }
}

rootProject.name = "circlepost-kotlin"
include("circlepost-ffi", "circlepost", "circlepost-chat", "circlepost-natives")

// The Android library and the demo app need an Android SDK. Without one the JVM modules build
// and test as before.
if (providers.environmentVariable("ANDROID_HOME").isPresent || file("local.properties").exists()) {
    include("circlepost-android", "demo-android")
    project(":demo-android").projectDir = file("../demo/android")
}
