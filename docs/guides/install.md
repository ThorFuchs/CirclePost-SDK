<!-- description: Load version 0.1.0 into an app: Swift, Kotlin, Android and Rust, or the command line tool. -->
# Add it to an app

Version 0.1.0 is a preview for developers. There is no support, and the interface can change with every version, so name the exact version. Nobody has reviewed the security independently: use it with test messages, not for conversations that have to stay private.

## Swift

For iOS 18 and macOS 15. SwiftPM loads the Rust core as a finished library, so you need no Rust.

- In Xcode, add the package `https://github.com/ThorFuchs/CirclePost-SDK.git` with the rule *Exact Version* 0.1.0.
- In a `Package.swift`, add `.package(url: "https://github.com/ThorFuchs/CirclePost-SDK.git", exact: "0.1.0")`.

| Product | `import` | Content |
|---|---|---|
| `CirclePost` | `CirclePost` | Client, session, keys, formation: everything an app needs |
| `CirclePostChat` | `CircleChatKit` | The logic of a chat app: formation over a carrier, messages, history |
| `CirclePostChatSQLite` | `CircleChatSQLite` | The history of the chat in SQLite |

## Kotlin and Android

For the JVM 17 and Android 10. The packages are not on Maven Central. Load `circlepost-kotlin-maven.zip` from the [release](https://github.com/ThorFuchs/CirclePost-SDK/releases), unpack it into the directory `circlepost-maven` of your project, and add that to the repositories in `settings.gradle.kts`:

<!-- from: scripts/kotlin-consumer-check.sh#repository -->
```kotlin
maven(uri("circlepost-maven")) { content { includeGroup("io.github.thorfuchs.circlepost") } }
```

The packages are built with Kotlin 2.5, so an app needs that version too. The Android Gradle plugin brings an older one with it. Name the version in the `plugins` block of the top `build.gradle.kts`:

<!-- from: scripts/kotlin-consumer-check.sh#android-kotlin -->
```kotlin
kotlin("android") version "2.5.0" apply false
```

An Android app then needs one dependency. The libraries are for `arm64-v8a` and `x86_64`:

<!-- from: scripts/kotlin-consumer-check.sh#android -->
```kotlin
implementation("io.github.thorfuchs.circlepost:circlepost-android:0.1.0")
```

An app for computers takes the library for Linux, macOS and Windows beside it. Linux needs glibc 2.35 or later:

<!-- from: scripts/kotlin-consumer-check.sh#jvm -->
```kotlin
implementation("io.github.thorfuchs.circlepost:circlepost:0.1.0")
runtimeOnly("io.github.thorfuchs.circlepost:circlepost-natives:0.1.0")
```

`circlepost-chat` adds the logic of a chat app.

## Rust

For Linux, macOS and Windows. The crates are not on crates.io. A server can turn off the feature `system-keys`.

```toml
[dependencies]
circlepost = { git = "https://github.com/ThorFuchs/CirclePost-SDK.git", tag = "0.1.0" }
```

`circlepost-chat` in the same place adds the logic of a chat app. [Build it](build.md#rust) lists all crates.

## Command line

The [release](https://github.com/ThorFuchs/CirclePost-SDK/releases) has `circlepost-cli` for Linux, macOS and Windows. The files are not signed, so macOS and Windows warn about a file that a browser loaded. With curl there is no warning on a Mac:

<!-- run: not here, it loads a published file -->
```bash
curl -L https://github.com/ThorFuchs/CirclePost-SDK/releases/download/0.1.0/circlepost-cli-macos.tar.gz | tar -xz circlepost-cli
./circlepost-cli --version
```

Next: [Your first Circle](first-circle.md).
