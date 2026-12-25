<!-- description: What is where in the repository, and how to build and test it. -->
# Work on the SDK

The repository implements the client side and defines no protocol of its own. A question about the protocol is answered in [CirclePost-Spec](https://github.com/ThorFuchs/CirclePost-Spec). The SDK depends on no particular app and must stay usable by any application.

## Build and test

<!-- run: not here, the tests, because other checks of the same commit run them -->
```bash
scripts/circlepost-ffi-swift-smoke.sh   # Linux: builds libcirclepost_ffi, runs all Swift tests
```

On a Mac, the root package has the products `CirclePost` (one import for the Rust core over `libcirclepost_ffi`: client, session, formation, MLS), `CirclePostChat` and `CirclePostChatSQLite` (SDK-D16 owner decision 2, [SDK-D21](decisions/SDK-D21-s16b-circlepost-ffi.md)) once `scripts/build-xcframework.sh` has built `build/xcframework/CirclePostFFI.xcframework`; `swift test` then runs the same tests as the smoke package. Until then, and on Linux, the root package has no products. An app uses it as a local package (`.package(path: "../circlepost-sdk")`) until the first release. [Release the Swift package](releasing.md) has the steps, and says how to work with your own build afterwards.

<!-- run: not here, the tests, because other checks of the same commit run them -->
```bash
cargo test --workspace --manifest-path rust/Cargo.toml
```

On a Mac, `scripts/build-xcframework.sh` builds `build/xcframework/CirclePostFFI.xcframework` (iOS device, iOS simulator and macOS; arm64 and x86_64) with its zip checksum.

`scripts/guide-tests.sh` runs the code of the guides against a checkout of [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server). [docs/README.md](README.md) says how to build this site.

## What is where

| Path | Content |
|---|---|
| `Package.swift`, `Sources/CirclePost` | Swift package with the one module `CirclePost` (iOS 18+, macOS 15+) over the Rust core ([SDK-D21](decisions/SDK-D21-s16b-circlepost-ffi.md) §3.7): `CirclePostClient` (the core prepares, signs through `AuthorizationKeySigner` and checks every call; Swift sends it over `CirclePostTransport`), `CircleSession` (Core/Pull session in the core), formation delivery and `AdmissionWallet`, authorization keys and their stores, `URLSessionTransport`, the committed UniFFI bindings (`Sources/CirclePost/FFI`, symlinks) |
| `Tests/Fixtures` | Byte-exact specification fixtures shared by the Swift client tests and the Kotlin `circlepost` tests (see `Fixtures/README.md`) |
| `rust/Cargo.toml` | Cargo workspace of the `circlepost-*` crates ([SDK-D16](decisions/SDK-D16-rust-sdk-architecture.md)); one lock file and one target directory `rust/target` |
| `rust/circlepost-core` | Sans-I/O CirclePost client core: wire domains, strict JSON and JCS, the embedded wire contract, the 13 operations, RFC 9421 signing, the response contract, typed calls and the effect loop ([SDK-D17](decisions/SDK-D17-s15a-rust-workspace-and-core.md), [README](../rust/circlepost-core/README.md)) |
| `rust/circlepost-mls` | CP-MLS-001 engine facade over OpenMLS 0.9.2 with transactional SQLite state ([SDK-D01](decisions/SDK-D01-mls-engine.md), accepted); see its [README](../rust/circlepost-mls/README.md) |
| `rust/circlepost` | The SDK for Rust applications on tokio: HTTPS transport, key store, client, `CircleSession`, `CircleMember`, formation delivery ([SDK-D24](decisions/SDK-D24-s15c-rust-sdk-and-cli.md), [README](../rust/circlepost/README.md)) |
| `rust/circlepost-lan` | Carrier for formation envelopes in the local network, for desktop applications, in the format of the demo apps ([SDK-D25](decisions/SDK-D25-s19-lan-carrier-for-computers.md)) |
| `rust/circlepost-chat` | A chat app for computers without its interface: formation, message history, sending ([SDK-D26](decisions/SDK-D26-s15d-desktop-chat.md), [README](../rust/circlepost-chat/README.md)) |
| `rust/circlepost-localhost` | Serves the web interface of a program to the browser on the same computer, and to nobody else ([SDK-D26 §3.4](decisions/SDK-D26-s15d-desktop-chat.md)) |
| `rust/circlepost-cli` | Developer and test tool for the command line: form a Circle over a shared directory, send, pull, watch, leave ([SDK-D24](decisions/SDK-D24-s15c-rust-sdk-and-cli.md), [README](../rust/circlepost-cli/README.md)) |
| `rust/circlepost-ffi` | The one UniFFI library the platforms link (`libcirclepost_ffi`): the `circlepost_mls` namespace and its own `circlepost_ffi` namespace over `circlepost-core` ([SDK-D21](decisions/SDK-D21-s16b-circlepost-ffi.md)) |
| `rust/circlepost-ffi/bindings/swift` | Committed UniFFI 0.33 Swift bindings of both namespaces over one C module `circlepost_ffiFFI` (generated; CI fails if they drift from the Rust interface) |
| `rust/circlepost-ffi/swift-smoke` | Linux package of the same Swift sources (symlinked) against the cargo-built static library, with all Swift tests (`CirclePostClientTests`, `CirclePostTests`, `CircleMLSSmokeTests`, `CircleFormationTests`, `CircleChatKitTests`, `CircleInteropTests`) |
| *(moved)* | The Swift local Delivery Service (formerly `provider/`) and the Circle Monitor app (formerly `monitor/`) now live in [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server) (CP-E01 §6); [SDK-D08](decisions/SDK-D08-s10-swift-provider.md) and [SDK-D09](decisions/SDK-D09-s11-monitor-app.md) record their origin |
| `Sources/CircleChatSQLite`, `docs/spec` | The ChatStore on Swift-SQLite; SDK-level specifications such as [CSDK-LP-001 local profiles](spec/CSDK-LP-001-local-profiles.md) |
| `Sources/CircleChatKit`, `demo/ios` | Demo chat: platform-neutral chat logic (formation over a nearby carrier, archive, chat) and the iOS SwiftUI app with MultipeerConnectivity, QR and code pairing ([SDK-D11](decisions/SDK-D11-s13-ios-demo-chat.md), [README](../demo/ios/README.md)) |
| `demo/android` | The demo chat for Android (Jetpack Compose) on `kotlin/circlepost-chat`, with a carrier for the local network ([SDK-D22 §3.8](decisions/SDK-D22-s17-kotlin-on-the-core.md)) |
| `demo/desktop` | The demo chat for computers, with Tauri, in the browser or in the terminal, on `rust/circlepost-chat` ([SDK-D26](decisions/SDK-D26-s15d-desktop-chat.md), [SDK-D27](decisions/SDK-D27-s18-terminal-chat.md)) |
| `kotlin/` | Kotlin SDK for the JVM and Android (Gradle 9.9.4, Kotlin 2.5.0, JVM 17): `circlepost` (client, `CircleSession`, `CircleMember`, formation driver, over the Rust core), `circlepost-ffi` (UniFFI Kotlin bindings over JNA) and `circlepost-android` (Android library: native libraries, key store, storage) ([SDK-D22](decisions/SDK-D22-s17-kotlin-on-the-core.md), [README](../kotlin/README.md)) |
| `rust/circlepost-ffi/bindings/kotlin` | Committed UniFFI Kotlin bindings, packages `org.circlepost.mls` and `org.circlepost.ffi` (generated; CI fails if they drift) |
| `scripts/` | Bindings generator/check (Swift and Kotlin), Swift smoke runner, macOS XCFramework build, iOS demo chat (`circle-chat-ios.sh`), a new app that uses the Swift package (`swift-consumer-check.sh`), the licences of the crates in the library (`third-party-notices.py`), test of the system key store (`system-keys-test.sh`), S04 interop runner against a CirclePost-Cloudflare or CirclePost-Server checkout (`CIRCLE_INTEROP_PROVIDER=node\|swift\|monitor`, `CIRCLE_INTEROP_CLIENT=swift\|kotlin\|rust`; CI runs all three clients against both servers in `interop.yml`, and every Monday against their current main) |

## One protocol edition

- The SDK targets exactly one protocol edition, **`0.1.0-draft.23`**, with no fallback. Local state of an earlier edition is refused, not migrated.
- The Delivery Service assigns the CircleID when a Circle is first provisioned. The three formation operations use `/v1/formations/{formationID}`, every other operation `/v1/circles/{circleID}`. The MLS group_id is the FormationID.
