// Circle Kotlin SDK (S12). JVM and Android share these modules.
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

rootProject.name = "circle-kotlin"
include("circle-sdk", "circle-mls", "circle-core")
