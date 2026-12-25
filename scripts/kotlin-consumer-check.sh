#!/usr/bin/env bash
# New apps that take the SDK from the Maven repository of a release, outside of
# this checkout. The one for the JVM runs: it loads the native library from its
# jar and opens the engine. With ANDROID_HOME an Android app is built too, and
# has to contain the libraries.
#
#   scripts/kotlin-consumer-check.sh build/maven
#
# docs/guides/install.md shows the parts between "guide:" lines.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
maven="$(cd "${1:?usage: scripts/kotlin-consumer-check.sh <Maven repository>}" && pwd)"
version="$("$root/scripts/release-version.sh")"
work="$(cd "$(mktemp -d)" && pwd -P)"
# On Windows the Kotlin compiler can still hold a jar open.
trap 'rm -rf "$work" || true' EXIT
grep -q "circlepost:circlepost:$version\")" "$0" || { echo "this script and docs/guides/install.md name another version than $version" >&2; exit 1; }
plugin() { sed -n "s/.*\(id(\"$1\")\|kotlin(\"$1\")\) version \"\([^\"]*\)\".*/\2/p" "$root/kotlin/build.gradle.kts"; }
grep -q "kotlin(\"android\") version \"$(plugin jvm)\" apply false" "$0" || { echo "this script and docs/guides/install.md name another Kotlin than $(plugin jvm)" >&2; exit 1; }

settings() { # directory
  mkdir -p "$1"
  cp -R "$maven" "$1/circlepost-maven"
  cat > "$1/settings.gradle.kts" <<EOF
pluginManagement { repositories { google(); maven("https://maven-central.storage-download.googleapis.com/maven2/"); mavenCentral(); gradlePluginPortal() } }
dependencyResolutionManagement {
    repositories {
        // guide: repository
        maven(uri("circlepost-maven")) { content { includeGroup("io.github.thorfuchs.circlepost") } }
        // guide: end
        google()
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
    }
}
rootProject.name = "app"
EOF
}

settings "$work/jvm"
cat > "$work/jvm/build.gradle.kts" <<EOF
plugins {
    kotlin("jvm") version "$(plugin jvm)"
    application
}
dependencies {
    // guide: jvm
    implementation("io.github.thorfuchs.circlepost:circlepost:0.1.0")
    runtimeOnly("io.github.thorfuchs.circlepost:circlepost-natives:0.1.0")
    // guide: end
    implementation("io.github.thorfuchs.circlepost:circlepost-chat:$version")
}
application { mainClass = "AppKt" }
EOF
mkdir -p "$work/jvm/src/main/kotlin"
cat > "$work/jvm/src/main/kotlin/App.kt" <<'EOF'
import java.io.File
import org.circlepost.AuthorizationKey
import org.circlepost.CircleStorage

fun main(arguments: Array<String>) {
    CircleStorage.openEngine(File(arguments[0])).use { println("PASS an app on ${System.getProperty("os.name")} with key ${AuthorizationKey.generate().keyId}") }
}
EOF
# No path to a library built here: it has to come from the jar.
env -u CIRCLEPOST_FFI_LIB_DIR "$root/kotlin/gradlew" --project-dir "$work/jvm" --console=plain --no-daemon -q run --args=data

[ -n "${ANDROID_HOME:-}" ] || { echo "no ANDROID_HOME: no Android app"; exit; }
[ -d "$maven/io/github/thorfuchs/circlepost/circlepost-android" ] || { echo "no Android library in $maven" >&2; exit 1; }
settings "$work/android"
cat > "$work/android/build.gradle.kts" <<EOF
plugins {
    id("com.android.application") version "$(plugin com.android.application)"
    // guide: android-kotlin
    kotlin("android") version "2.5.0" apply false
    // guide: end
}
android {
    namespace = "org.example.app"
    compileSdk = 37
    defaultConfig { minSdk = 29 }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
dependencies {
    // guide: android
    implementation("io.github.thorfuchs.circlepost:circlepost-android:0.1.0")
    // guide: end
}
EOF
echo "org.gradle.jvmargs=-Xmx2g" > "$work/android/gradle.properties"
mkdir -p "$work/android/src/main/kotlin"
echo '<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application /></manifest>' > "$work/android/src/main/AndroidManifest.xml"
cat > "$work/android/src/main/kotlin/App.kt" <<'EOF'
import android.content.Context
import org.circlepost.android.AndroidCircleStorage

val storage: Any = AndroidCircleStorage
fun directory(context: Context) = context.noBackupFilesDir
EOF
"$root/kotlin/gradlew" --project-dir "$work/android" --console=plain --no-daemon -q assembleDebug
apk="$(find "$work/android/build/outputs/apk" -name '*.apk')"
for abi in arm64-v8a x86_64; do
  for library in libcirclepost_ffi.so libjnidispatch.so; do
    unzip -l "$apk" | grep -q " lib/$abi/$library$" || { echo "the app has no lib/$abi/$library" >&2; exit 1; }
  done
done
echo "PASS an Android app with the libraries"
