<!-- description: Build the SDK for Swift, Kotlin and Rust from a checkout. -->
# Build it

An app does not need this page: it loads a version, see [Add it to an app](install.md). Build from a checkout to change the SDK or to use a commit after the last version.

<!-- run: not here, the clone, because CI has the checkout already -->
```bash
git clone https://github.com/ThorFuchs/CirclePost-SDK.git
cd CirclePost-SDK
```

You need [Rust](https://rustup.rs) for every language. The first build takes a few minutes.

## Swift

On a Mac with Xcode, build the XCFramework once. It holds the Rust core for iOS, the iOS simulator and macOS.

<!-- run: not here, the XCFramework, because it needs a Mac -->
```bash
scripts/build-xcframework.sh
```

Then add the checkout to your app as a local package. It needs iOS 18 or macOS 15. The package takes your build only if `CIRCLEPOST_FFI_PATH=build/xcframework/CirclePostFFI.xcframework` is set, and the published one otherwise.

| Product | `import` | Content |
|---|---|---|
| `CirclePost` | `CirclePost` | Client, session, keys, formation: everything an app needs |
| `CirclePostChat` | `CircleChatKit` | The logic of a chat app: formation over a carrier, messages, history |
| `CirclePostChatSQLite` | `CircleChatSQLite` | The history of the chat in SQLite |

The products have the newer names; the modules keep theirs for now. On Linux the package `rust/circlepost-ffi/swift-smoke` builds the same sources.

## Kotlin

The JVM modules need a JDK 17 or later and the Rust library:

<!-- run: last line -->
```bash
cargo build --locked --lib -p circlepost-ffi --manifest-path rust/Cargo.toml
```

```text
Finished `dev` profile […] target(s) in …
```

<!-- run: not here, Gradle, because the checks of the Kotlin SDK run it -->
```bash
kotlin/gradlew --project-dir kotlin :circlepost:build
```

An app for Android 10 or later uses the module `circlepost-android`. It also needs the Android SDK and the NDK, see the [README of the Kotlin SDK](../../kotlin/README.md#android).

## Rust

Use the crate by its path. A server can turn off the feature `system-keys`.

```toml
[dependencies]
circlepost = { path = "../CirclePost-SDK/rust/circlepost" }
```

| Crate | Content |
|---|---|
| `circlepost` | Client, session, keys: everything an app needs |
| `circlepost-chat` | The logic of a chat app without its interface |
| `circlepost-lan` | Finds other devices in the local network during a formation |
| `circlepost-localhost` | Serves the web interface of a program to the browser on the same computer |
| `circlepost-core` | The protocol without input and output. The other SDKs build on it |

## Command line

<!-- run: last line -->
```bash
cargo build --locked -p circlepost-cli --manifest-path rust/Cargo.toml
```

```text
Finished `dev` profile […] target(s) in …
```

```bash
rust/target/debug/circlepost-cli --version
```

```text
circlepost-cli 0.1.0
```

Next: [Your first Circle](first-circle.md).
