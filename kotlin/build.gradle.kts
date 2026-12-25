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

// The Maven artifacts (SDK-D28): publishAllPublicationsToReleaseRepository writes
// them to build/maven. circlepost-android configures its own component.
val published = setOf("circlepost-ffi", "circlepost", "circlepost-chat", "circlepost-natives", "circlepost-android")
subprojects {
    if (name !in published) return@subprojects
    group = "io.github.thorfuchs.circlepost"
    version = providers.gradleProperty("circlepostVersion").get()
    apply(plugin = "maven-publish")
    plugins.withId("java-base") {
        // Two modules read sources from outside their directory, so the jar takes the source sets.
        if (name != "circlepost-android") extensions.configure<JavaPluginExtension> { withSourcesJar() }
    }
    extensions.configure<PublishingExtension> {
        repositories.maven(rootDir.resolve("../build/maven")) { name = "release" }
        publications.withType<MavenPublication>().configureEach {
            pom {
                name = artifactId
                description = "CirclePost SDK for Kotlin, a developer preview"
                url = "https://github.com/ThorFuchs/CirclePost-SDK"
                licenses {
                    license {
                        name = "Apache-2.0"
                        url = "https://www.apache.org/licenses/LICENSE-2.0.txt"
                    }
                }
                scm { url = "https://github.com/ThorFuchs/CirclePost-SDK" }
            }
        }
    }
    // The Android plugin adds its component late, and from(null) would publish
    // a module without files: so when it is there.
    val wanted = if (name == "circlepost-android") "release" else "java"
    components.matching { it.name == wanted }.all {
        val component = this
        extensions.configure<PublishingExtension> { publications.create<MavenPublication>("maven") { from(component) } }
    }
}
