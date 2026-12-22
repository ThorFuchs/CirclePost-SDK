// The CirclePost Kotlin SDK: client, Core/Pull session, formation driver and key
// handling over the Rust core (circlepost-ffi, SDK-D22). Pure JVM; the native
// library comes with circlepost-ffi.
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
    api(project(":circlepost-ffi"))
    // Ed25519 only: the authorization key signs in Kotlin.
    implementation("org.bouncycastle:bcprov-jdk18on:1.87")
    implementation("com.squareup.okhttp3:okhttp:5.5.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

// The specification fixtures are shared with the Swift SDK, byte for byte.
sourceSets.test {
    // Shared with the tests of circlepost-android: the in-memory provider and
    // the offline formation.
    kotlin.srcDir("src/testShared/kotlin")
    resources.srcDir("../../Tests/Fixtures")
}

val circlepostFfiLibDir: String = providers.environmentVariable("CIRCLEPOST_FFI_LIB_DIR")
    .getOrElse(rootDir.resolve("../rust/target/debug").canonicalPath)

tasks.test {
    useJUnitPlatform {
        // Interop tests need a running local provider: see interopTest.
        excludeTags("interop")
    }
    systemProperty("jna.library.path", circlepostFfiLibDir)
    inputs.files(fileTree(circlepostFfiLibDir) { include("libcirclepost_ffi.so", "libcirclepost_ffi.dylib") })
        .withPropertyName("circlepostFfiLibrary")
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
    systemProperty("jna.library.path", circlepostFfiLibDir)
    for (name in listOf("CIRCLEPOST_S04_PORT", "CIRCLEPOST_S04_ORIGIN", "CIRCLEPOST_S04_CONTROL", "CIRCLEPOST_S04_ENROLLMENT")) {
        providers.environmentVariable(name).orNull?.let { environment(name, it) }
    }
    outputs.upToDateWhen { false }
    testLogging {
        events("passed", "skipped", "failed")
        exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
    }
}
