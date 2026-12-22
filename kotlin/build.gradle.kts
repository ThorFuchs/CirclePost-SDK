plugins {
    kotlin("jvm") version "2.5.0" apply false
    // Declared here so that it shares a class loader with the Kotlin plugin;
    // applied only in circlepost-android and demo/android.
    id("com.android.library") version "9.5.3" apply false
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0" apply false
}
