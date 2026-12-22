// CirclePost Kotlin SDK. JVM and Android share these modules.
pluginManagement {
    repositories {
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositories {
        mavenCentral()
    }
}

rootProject.name = "circlepost-kotlin"
include("circlepost-ffi", "circlepost")
