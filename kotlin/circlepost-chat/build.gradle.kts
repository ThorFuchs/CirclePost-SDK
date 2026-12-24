// Demo chat logic for Android and the JVM (SDK-D22 S17d), the counterpart of
// Sources/CircleChatKit: formation over a carrier, archive, chat. Pure JVM.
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
    api(project(":circlepost"))
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

sourceSets.test {
    kotlin.srcDir("../circlepost/src/testShared/kotlin")
}

val circlepostFfiLibDir: String = providers.environmentVariable("CIRCLEPOST_FFI_LIB_DIR")
    .getOrElse(rootDir.resolve("../rust/target/debug").canonicalPath)

tasks.test {
    useJUnitPlatform()
    systemProperty("jna.library.path", circlepostFfiLibDir)
    inputs.files(fileTree(circlepostFfiLibDir) { include("libcirclepost_ffi.so", "libcirclepost_ffi.dylib") })
        .withPropertyName("circlepostFfiLibrary")
    // Built by cargo next to the library, for CommandLineTest.
    systemProperty("circlepost.programs", circlepostFfiLibDir)
    inputs.files(fileTree(circlepostFfiLibDir) { include("circlepost-cli", "examples/dns-sd") }).withPropertyName("circlepostPrograms")
    testLogging {
        events("failed")
        exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
    }
}
