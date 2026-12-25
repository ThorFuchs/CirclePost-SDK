// libcirclepost_ffi for computers, where JNA looks for it in a jar: one
// directory for each system, such as linux-x86-64. The release workflow builds
// the libraries on each system and collects them in build/natives (SDK-D28).
// Android gets its libraries from circlepost-android.
plugins {
    `java-library`
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}

val libraries: File = rootDir.resolve("../build/natives")

tasks.processResources {
    from(libraries) { include("*/libcirclepost_ffi.so", "*/libcirclepost_ffi.dylib", "*/circlepost_ffi.dll") }
    from(rootDir.resolve("../rust/circlepost-ffi/THIRD-PARTY-NOTICES.txt")) { into("META-INF") }
}

val checkLibraries by tasks.registering {
    description = "Fails if build/natives has no library."
    val directory = libraries
    doLast { check(directory.walk().any { it.isFile }) { "no libraries in $directory" } }
}

// Only a jar that leaves the build needs them.
tasks.withType<PublishToMavenRepository>().configureEach { dependsOn(checkLibraries) }
