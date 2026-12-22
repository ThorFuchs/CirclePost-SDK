plugins {
    kotlin("jvm") version "2.5.0" apply false
    // Declared here so that it shares a class loader with the Kotlin plugin;
    // applied only in circlepost-android.
    id("com.android.library") version "9.5.3" apply false
}
