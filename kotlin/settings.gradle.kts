// CirclePost Kotlin SDK. JVM and Android share these modules.
pluginManagement {
    repositories {
        // Google's mirror of Maven Central: Central answers shared CI runners with 429.
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositories {
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
    }
}

rootProject.name = "circlepost-kotlin"
include("circlepost-ffi", "circlepost")
