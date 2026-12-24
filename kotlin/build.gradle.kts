plugins {
    // The API reference of the site: docs/build.sh runs dokkaGenerate.
    id("org.jetbrains.dokka") version "2.3.1"
    kotlin("jvm") version "2.5.0" apply false
    // Declared here so that it shares a class loader with the Kotlin plugin;
    // applied only in circlepost-android and demo/android.
    id("com.android.library") version "9.5.3" apply false
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0" apply false
}

dependencies {
    // Not circlepost-ffi: its generated bindings are no API for applications.
    for (module in listOf(":circlepost", ":circlepost-chat", ":circlepost-android")) findProject(module)?.let { dokka(it) }
}

dokka {
    moduleName = "CirclePost for Kotlin"
}

subprojects {
    if (name in setOf("circlepost", "circlepost-chat", "circlepost-android")) {
        apply(plugin = "org.jetbrains.dokka")
        extensions.configure<org.jetbrains.dokka.gradle.DokkaExtension> {
            dokkaPublications.configureEach { failOnWarning = true }
            dokkaSourceSets.configureEach {
                includes.from("Module.md")
                sourceLink {
                    localDirectory = rootDir.resolve("..")
                    // docs/build.sh passes the commit; main is only for a local look.
                    val commit = providers.gradleProperty("docsCommit").getOrElse("main")
                    remoteUrl = uri("https://github.com/ThorFuchs/CirclePost-SDK/blob/$commit")
                    remoteLineSuffix = "#L"
                }
            }
        }
    }
}
