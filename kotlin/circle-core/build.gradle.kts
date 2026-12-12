// Core/Pull session and formation provider driver over the CirclePost client
// (circle-sdk) and the Rust core (circle-mls). Port of the Swift CircleCore
// and CircleFormation targets.
plugins {
    kotlin("jvm")
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}

kotlin {
    explicitApi()
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    api(project(":circle-sdk"))
    api(project(":circle-mls"))
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testImplementation("com.squareup.okhttp3:okhttp:5.5.1")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

val circleMlsLibDir: String = providers.environmentVariable("CIRCLE_MLS_LIB_DIR")
    .getOrElse(rootDir.resolve("../rust/circle-mls/target/debug").canonicalPath)

tasks.test {
    useJUnitPlatform {
        // Interop tests need a running local provider: see interopTest.
        excludeTags("interop")
    }
    systemProperty("jna.library.path", circleMlsLibDir)
    testLogging {
        events("failed")
        exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
    }
}

// Run by scripts/circle-s04-interop.sh with CIRCLE_INTEROP_CLIENT=kotlin: one
// test per fresh provider, endpoints in CIRCLEPOST_S04_PORT/ORIGIN/CONTROL.
val interopTest by tasks.registering(Test::class) {
    description = "Interop tests against a local CirclePost provider (scripts/circle-s04-interop.sh)."
    group = "verification"
    testClassesDirs = sourceSets.test.get().output.classesDirs
    classpath = sourceSets.test.get().runtimeClasspath
    useJUnitPlatform { includeTags("interop") }
    systemProperty("jna.library.path", circleMlsLibDir)
    for (name in listOf("CIRCLEPOST_S04_PORT", "CIRCLEPOST_S04_ORIGIN", "CIRCLEPOST_S04_CONTROL", "CIRCLEPOST_S04_ENROLLMENT")) {
        providers.environmentVariable(name).orNull?.let { environment(name, it) }
    }
    outputs.upToDateWhen { false }
    testLogging {
        events("passed", "skipped", "failed")
        exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
    }
}
