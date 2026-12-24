<!-- circlepost-banner:start -->
<h1 align="center" id="circlepost-sdk">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/identity/dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/identity/light.svg">
    <img alt="CirclePost SDK" src="docs/identity/light.png" width="100%">
  </picture>
</h1>
<!-- circlepost-banner:end -->

[![CI](https://github.com/ThorFuchs/CirclePost-SDK/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/ThorFuchs/CirclePost-SDK/actions/workflows/ci.yml)
[![Protocol edition 0.1.0-draft.23](https://img.shields.io/badge/protocol-0.1.0--draft.23-9E1B5B.svg)](https://github.com/ThorFuchs/CirclePost-Spec)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)

**The client SDK for CirclePost: private, end-to-end encrypted Circles without accounts, for Swift and Kotlin apps on a shared Rust core.**

## What CirclePost is

CirclePost lets a small group of two to eight people exchange messages privately. Such a group is called a Circle. There are no accounts, phone numbers or directories: members meet by scanning a QR code or typing a short code. Messages are end-to-end encrypted with MLS ([RFC 9420](https://www.rfc-editor.org/rfc/rfc9420)). The server in between, the Delivery Service, stores the encrypted messages for a limited time and keeps them in order. It cannot read them.

An app uses this SDK to form a Circle, encrypt and sign its messages, send and fetch them, and keep its state on the device.

## How the repositories fit together

```text
app + CirclePost-SDK  --- HTTPS /v1 --->  Delivery Service
encrypts and signs                        stores and orders encrypted messages
                                          (CirclePost-Server or CirclePost-Cloudflare)

CirclePost-Spec defines what both sides must do.
```

| Repository | Role |
|---|---|
| [CirclePost-Spec](https://github.com/ThorFuchs/CirclePost-Spec) | The protocol: normative text, OpenAPI, test vectors and conformance catalogue |
| **CirclePost-SDK** (this repository) | The client side: a Rust core with Swift and Kotlin SDKs, and a demo chat |
| [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server) | A self-hosted Delivery Service in Swift, and the Circle Monitor app for macOS |
| [CirclePost-Cloudflare](https://github.com/ThorFuchs/CirclePost-Cloudflare) | A Delivery Service on Cloudflare Workers and Durable Objects, as a deployment example |

The specification decides. A change to the protocol starts there as a numbered [erratum](https://github.com/ThorFuchs/CirclePost-Spec/blob/main/spec/errata/README.md), and the implementations follow.

This repository implements the client side and defines no wire protocol of its own. Questions about the specification are resolved in CirclePost-Spec.

## Status

**There is no supported release yet, and no conformance or security claim.**

- The SDK targets exactly one protocol edition, **`0.1.0-draft.23`**, with no fallback. Local state of an earlier edition is refused, not migrated.
- The Delivery Service assigns the CircleID when a Circle is first provisioned. The three formation operations use `/v1/formations/{formationID}`, every other operation `/v1/circles/{circleID}`. The MLS group_id is the FormationID.
- What works today is listed under [Verified so far](#verified-so-far), what comes next under [Roadmap](#roadmap).

## Layout

| Path | Content |
|---|---|
| `Package.swift`, `Sources/CirclePost` | Swift package with the one module `CirclePost` (iOS 18+, macOS 15+) over the Rust core ([SDK-D21](docs/decisions/SDK-D21-s16b-circlepost-ffi.md) §3.7): `CirclePostClient` (the core prepares, signs through `AuthorizationKeySigner` and checks every call; Swift sends it over `CirclePostTransport`), `CircleSession` (Core/Pull session in the core), formation delivery and `AdmissionWallet`, authorization keys and their stores, `URLSessionTransport`, the committed UniFFI bindings (`Sources/CirclePost/FFI`, symlinks) |
| `Tests/Fixtures` | Byte-exact specification fixtures shared by the Swift client tests and the Kotlin `circlepost` tests (see `Fixtures/README.md`) |
| `rust/Cargo.toml` | Cargo workspace of the `circlepost-*` crates ([SDK-D16](docs/decisions/SDK-D16-rust-sdk-architecture.md)); one lock file and one target directory `rust/target` |
| `rust/circlepost-core` | Sans-I/O CirclePost client core: wire domains, strict JSON and JCS, the embedded wire contract, the 13 operations, RFC 9421 signing, the response contract, typed calls and the effect loop ([SDK-D17](docs/decisions/SDK-D17-s15a-rust-workspace-and-core.md), [README](rust/circlepost-core/README.md)) |
| `rust/circlepost-mls` | CP-MLS-001 engine facade over OpenMLS 0.9.2 with transactional SQLite state ([SDK-D01](docs/decisions/SDK-D01-mls-engine.md), accepted); see its [README](rust/circlepost-mls/README.md) |
| `rust/circlepost` | The SDK for Rust applications on tokio: HTTPS transport, key store, client, `CircleSession`, `CircleMember`, formation delivery ([SDK-D24](docs/decisions/SDK-D24-s15c-rust-sdk-and-cli.md), [README](rust/circlepost/README.md)) |
| `rust/circlepost-lan` | Carrier for formation envelopes in the local network, for desktop applications, in the format of the demo apps ([SDK-D25](docs/decisions/SDK-D25-s19-lan-carrier-for-computers.md)) |
| `rust/circlepost-chat` | A chat app for computers without its interface: formation, message history, sending ([SDK-D26](docs/decisions/SDK-D26-s15d-desktop-chat.md), [README](rust/circlepost-chat/README.md)) |
| `rust/circlepost-localhost` | Serves the web interface of a program to the browser on the same computer, and to nobody else ([SDK-D26 §3.4](docs/decisions/SDK-D26-s15d-desktop-chat.md)) |
| `rust/circlepost-cli` | Developer and test tool for the command line: form a Circle over a shared directory, send, pull, watch, leave ([SDK-D24](docs/decisions/SDK-D24-s15c-rust-sdk-and-cli.md), [README](rust/circlepost-cli/README.md)) |
| `rust/circlepost-ffi` | The one UniFFI library the platforms link (`libcirclepost_ffi`): the `circlepost_mls` namespace and its own `circlepost_ffi` namespace over `circlepost-core` ([SDK-D21](docs/decisions/SDK-D21-s16b-circlepost-ffi.md)) |
| `rust/circlepost-ffi/bindings/swift` | Committed UniFFI 0.33 Swift bindings of both namespaces over one C module `circlepost_ffiFFI` (generated; CI fails if they drift from the Rust interface) |
| `rust/circlepost-ffi/swift-smoke` | Linux package of the same Swift sources (symlinked) against the cargo-built static library, with all Swift tests (`CirclePostClientTests`, `CirclePostTests`, `CircleMLSSmokeTests`, `CircleFormationTests`, `CircleChatKitTests`, `CircleInteropTests`) |
| *(moved)* | The Swift local Delivery Service (formerly `provider/`) and the Circle Monitor app (formerly `monitor/`) now live in [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server) (CP-E01 §6); [SDK-D08](docs/decisions/SDK-D08-s10-swift-provider.md) and [SDK-D09](docs/decisions/SDK-D09-s11-monitor-app.md) record their origin |
| `Sources/CircleChatSQLite`, `docs/spec` | The ChatStore on Swift-SQLite; SDK-level specifications such as [CSDK-LP-001 local profiles](docs/spec/CSDK-LP-001-local-profiles.md) |
| `Sources/CircleChatKit`, `demo/ios` | Demo chat: platform-neutral chat logic (formation over a nearby carrier, archive, chat) and the iOS SwiftUI app with MultipeerConnectivity, QR and code pairing ([SDK-D11](docs/decisions/SDK-D11-s13-ios-demo-chat.md), [README](demo/ios/README.md)) |
| `demo/android` | The demo chat for Android (Jetpack Compose) on `kotlin/circlepost-chat`, with a carrier for the local network ([SDK-D22 §3.8](docs/decisions/SDK-D22-s17-kotlin-on-the-core.md)) |
| `kotlin/` | Kotlin SDK for the JVM and Android (Gradle 9.9.4, Kotlin 2.5.0, JVM 17): `circlepost` (client, `CircleSession`, `CircleMember`, formation driver, over the Rust core), `circlepost-ffi` (UniFFI Kotlin bindings over JNA) and `circlepost-android` (Android library: native libraries, key store, storage) ([SDK-D22](docs/decisions/SDK-D22-s17-kotlin-on-the-core.md), [README](kotlin/README.md)) |
| `rust/circlepost-ffi/bindings/kotlin` | Committed UniFFI Kotlin bindings, packages `org.circlepost.mls` and `org.circlepost.ffi` (generated; CI fails if they drift) |
| `scripts/` | Bindings generator/check (Swift and Kotlin), Swift smoke runner, macOS XCFramework build, iOS demo chat (`circle-chat-ios.sh`), test of the system key store (`system-keys-test.sh`), S04 interop runner against a CirclePost-Cloudflare or CirclePost-Server checkout (`CIRCLE_INTEROP_PROVIDER=node\|swift\|monitor`, `CIRCLE_INTEROP_CLIENT=swift\|kotlin\|rust`) |

## Build and test

```bash
scripts/circlepost-ffi-swift-smoke.sh   # Linux: builds libcirclepost_ffi, runs all Swift tests
```

On a Mac, the root package has the products `CirclePost` (one import for the Rust core over `libcirclepost_ffi`: client, session, formation, MLS), `CirclePostChat` and `CirclePostChatSQLite` (SDK-D16 owner decision 2, [SDK-D21](docs/decisions/SDK-D21-s16b-circlepost-ffi.md)) once `scripts/build-xcframework.sh` has built `build/xcframework/CirclePostFFI.xcframework`; `swift test` then runs the same tests as the smoke package. Until then, and on Linux, the root package has no products. An app uses it as a local package (`.package(path: "../circlepost-sdk")`) until a hosted, checksummed XCFramework release exists (proposed in [SDK-D23](docs/decisions/SDK-D23-apple-distribution-and-sqlite.md)).

```bash
cargo test --workspace --manifest-path rust/Cargo.toml
```

On a Mac, `scripts/build-xcframework.sh` builds `build/xcframework/CirclePostFFI.xcframework` (iOS device, iOS simulator and macOS; arm64 and x86_64) with its zip checksum.

## Verified so far

- **Swift: 51/51 tests pass on Linux (Swift 6.4.3), on macOS 27.3 and on the iOS 27.2 simulator (Xcode 27.2).** They include:
  - a byte-exact reproduction of the specification's RFC 9421 Ed25519 signature vector (same signature base and, on Linux, the same signature bytes);
  - parity of the generated wire contract with the F1 `wire-contract.json`;
  - response-contract cases: no-store, content coding, redirects, unknown status or code, media type, Problem status and cursor fields, the 401 challenge and `Retry-After`;
  - discovery compatibility and request-consistency checks on receipts, pages and rotation status;
  - URLSession against a loopback server: redirect not followed, oversize body refused (declared and streamed), cookies neither stored nor sent, `Accept-Encoding: identity`.
- **`circlepost-core` (S15a, S15b, S16a): 94/94 tests pass on Linux** (S15a: 50; S15b-1 adds the 14 moved formation-vector tests, 3 delivery-exchange tests and 13 session tests against a fake engine; S15b-2 adds 7 CP-PC-001 code-pairing tests and the 6 CPace draft-21 B.3 vector tests of [SDK-D19](docs/decisions/SDK-D19-cpace-admission-code-pairing.md); S16a adds 1 test that formation randomness comes from the injected `Rng`, [SDK-D20](docs/decisions/SDK-D20-s16a-code-pairing-ffi-formation-rng.md)) (cargo 1.97.0, clippy `-D warnings` clean). They reproduce the specification's RFC 9421 signature vector byte-exactly (same base and same signature), the JCS fixture, every decoded fixture and the edition-F2 wire contract, and port the Swift encoding, response-contract, model and client cases ([SDK-D17](docs/decisions/SDK-D17-s15a-rust-workspace-and-core.md)).
- **OpenMLS engine-fit spike: 6/6 tests pass.** They cover formation to epoch 1, the readiness exporter, exact AAD, staged commit with crash reload and own echo, a lost commit race, and no retained past-epoch secrets.
- **`circlepost-mls` facade: 14/14 tests pass** (`tests/facade.rs`, clippy `-D warnings` clean). They cover:
  - formation with bound roster, KeyPackage lifetime and Welcome checks, and rollback of failed formation;
  - application records, own echo, delivery and the event queue;
  - the single unresolved attempt and the reconciled-head rule;
  - losing attempts and competing commits resolved by log order, and self-update merged on its own echo;
  - sticky blocks on stale epochs, relabelled positions (AAD), forged metadata and framing;
  - receipt checks, state surviving a reopen with a staged commit, and closure through erase.
- **Formation primitives (CP-FP-001): 12/12 tests pass** (`rust/circlepost-core/tests/formation.rs` since S15b, clippy `-D warnings` clean). The Rust core reproduces the frozen F02A and F02B review vectors of `cda-f1` byte-exactly:
  - the commitment graph for 2, 3, 5 and 8 members;
  - both QR texts, the pairing transcript, every transfer and envelope digest, the relay and the full fixture digest;
  - RFC 9180 A.1.1;
  - the 12 raw-JSON and 14 envelope negatives.

  It also covers strict Ed25519 and X25519 admission ([SDK-D02](docs/decisions/SDK-D02-formation-in-rust-core.md), accepted).
- **Pairing and binding state machine (CP-FP-001 §3, §5.3.1): 18/18 tests pass** (`rust/circlepost-mls/tests/pairing.rs`). They cover:
  - both roles, durable in the same SQLite database;
  - full runs with 3 and 8 people;
  - exact duplicate replies, conflict halt, reopen, clock regression, expiry and reissue;
  - all 7 F02B pairing mutations against the real implementation.
- **Swift bindings: 3/3 smoke tests pass on Linux, natively on macOS 27.3 (Apple Swift 6.4.2) and, through the `CircleMLS` product and the XCFramework, on the iOS 27.2 simulator.** They cover formation plus a message round trip, error mapping across the FFI, and a file-backed reopen with a staged self-update. A fourth test (Linux so far) runs a complete CP-FP-001 pairing across the FFI.

- **Two-endpoint interop (S04): 2/2 tests pass on Linux** against the CirclePost repository's loopback harness of the unchanged candidate `NamespaceAdmission`/`DeliveryStore` (`scripts/circle-s04-interop.sh <CirclePost checkout>`): formation activation, Append/Fetch both ways, a self-update Commit, a `head_changed` conflict and an exact Append retry after a lost reply.
- **Circle lifecycle (S05): 4/4 interop tests pass on Linux** against the same harness with its loopback test control:
  - three members;
  - key rotation, including resume and refusal of the old key;
  - a provider restart between a stored Append and its reply;
  - Leave/closure with exact receipt replay and 410 for late sends;
  - a retention gap blocked without skipping;
  - the 404 after closedAt + R.
- **Gaps closed (S06): 8/8 interop tests pass on Linux**, one fresh harness per test:
  - formation abort after provisioning;
  - expiry of a pending key rotation;
  - per-Member rate limits on both lanes with `Retry-After`;
  - a Circle of 8 members.

This is local evidence only. It is not CirclePost conformance, not native-device evidence and not an independent review.

## Roadmap

| Step | Content | State |
|---|---|---|
| S00 | Package, transport-independent CirclePost signing and encoding, MLS engine decision | done |
| S01 | URLSession transport (no-store, no redirects, bounded bodies), response contract and error mapping, typed client for all 12 operations | done; Linux, macOS and iOS simulator; iPhone run pending |
| S02 | `circle-mls` facade: formation, framed log records, ordered receive, staged commits; transactional SQLite storage; UniFFI bindings and XCFramework script | done; XCFramework built on macOS 27.3 / Xcode 27.2 (iOS arm64, iOS simulator arm64+x86_64, macOS arm64+x86_64); iPhone run pending |
| S03 | Asynchronous formation (CP-FP-001): QR/OOB transfer, JCS commitments, activation | S03a done: formation primitives match the F02A/F02B vectors. S03b done: pairing and binding state machine with UniFFI API (Linux). S03c done: finalization through the complete readiness set (G03) and the activation gate (Linux). S03d done: CirclePost provision/activation/abort scheduled by the core and sent from Swift (`CircleFormation`), advisory abort, key erasure (Linux, fake provider). |
| S04 | Two-endpoint Core/Pull interop against a local reference provider | done (Linux, [SDK-D03](docs/decisions/SDK-D03-s04-interop-harness.md)): `CircleCore` session (Append, paged Pull, exact resend, head-changed resolution, self-update); two SDK endpoints form, activate and exchange over real HTTP against the CirclePost repository's local harness of the candidate DeliveryStore (2/2, 37 requests). Leave/closure, rotation, retention gaps and 3–8 members NOT_RUN. |
| S05 | Circle lifecycle over HTTP: Leave/closure, key rotation, retention gaps, more members, restart | done (Linux, [SDK-D04](docs/decisions/SDK-D04-s05-circle-lifecycle.md)): durable leave intent and gap block in the core; `CircleSession` Leave with exact receipt replay, closure via Pull, two-phase rotation with resume, sticky retention-gap block; 3 members, provider restart and the test clock against the CirclePost harness (4/4, 104 requests). Formation abort over HTTP, rotation expiry, rate limits and 4–8 members over HTTP NOT_RUN. |
| S06 | Close the NOT_RUN gaps over HTTP | done (Linux, [SDK-D05](docs/decisions/SDK-D05-s06-closing-the-gaps.md)): formation abort after provisioning, pending-rotation expiry (`rotationExpired`), data and control rate limits with `Retry-After`, 8 members; one harness per test (8/8, 273 requests). Circle capacity, daily Append budget, key budget and Push NOT_RUN. |
| S07 | CircleCore on iOS | simulator done ([SDK-D06](docs/decisions/SDK-D06-s07-ios.md)): all package tests pass on the iOS 27.2 simulator against the XCFramework, and all 8 interop tests pass there against the local harness (273 requests). iPhone run pending (owner signing); interop from a device needs a TLS origin. |
| S08 | App integration on iOS | done for Linux, macOS and the simulator ([SDK-D07](docs/decisions/SDK-D07-s08-app-integration.md)): `AuthorizationKeyStore` (Keychain, AfterFirstUnlockThisDeviceOnly, active/pending slots), `CircleStorage` (own directory, no backup, completeUntilFirstUserAuthentication) and the `CircleMember` facade with crash-safe rotation and `recover()`. 9/9 interop tests pass on Linux, macOS and the iOS simulator (313 requests). Keychain and file protection need a signed device run. |
| S10 | Local development provider in Swift | done for Linux, macOS and the iOS simulator ([SDK-D08](docs/decisions/SDK-D08-s10-swift-provider.md)): `provider/` ports the Node S04 harness to Hummingbird 2 and Swift-SQLite, with a strict Ed25519 key check that agrees with noble-curves on 640 vectors and a metadata-only event stream. Interop: 9/9 against both the Swift and the Node provider on Linux (313 requests each, same per-status and per-code counts), and 9/9 against the Swift provider on macOS and with the iOS simulator. All four runs give a byte-identical provider-observed table. |
| S11 | macOS monitor app for the local provider (metadata only, never contents) | done ([SDK-D09](docs/decisions/SDK-D09-s11-monitor-app.md)): `monitor/` runs the provider in the app and shows provider status, Circles, members and every request; `CircleProvider.overview()` gives Circle and member metadata without payloads, keys or commitments. Interop: 9/9 against a fresh app process per test on macOS (313 requests, same table as the CLI providers); kit tests pass on Linux and macOS. |
| S12 | Kotlin SDK | done for the JVM on Linux ([SDK-D10](docs/decisions/SDK-D10-s12-kotlin-sdk.md)): `kotlin/` ports the CirclePost layer (shared byte-exact fixtures, exact signature vector, generated wire contract, OkHttp transport without silent retries), the UniFFI Kotlin bindings over JNA and `CircleSession`/formation driver. Tests: 57 SDK, 5 MLS smoke, 2 core. Interop with the Kotlin client: 3/3 against both the Node and the Swift provider (63 requests each, identical table). Android, macOS and Swift ↔ Kotlin in one Circle NOT_RUN. |
| S13 | iOS demo chat | done for the iOS simulator ([SDK-D11](docs/decisions/SDK-D11-s13-ios-demo-chat.md)): `CircleChatKit` (formation hub over a nearby carrier, archive, chat) and the SwiftUI app `demo/ios` with QR pairing and MultipeerConnectivity. Kit: 7 tests on Linux; new chat interop test (3 devices, 21 requests; suite 10/10, 334 requests). Two-device UI test on two iOS 27.2 simulators: Anna creates, Ben joins, both chat, with envelopes over MultipeerConnectivity (29 requests). iPhone, 3–8 people through the UI and background Pull NOT_RUN. |
| S14 | Local profiles and ChatStore | done for Linux, macOS and the iOS simulator ([SDK-D13](docs/decisions/SDK-D13-s14-profiles-and-chat-store.md), [CSDK-LP-001](docs/spec/CSDK-LP-001-local-profiles.md)): profiles with a per-profile lock and key namespace, `FileAuthorizationKeyStore`, async `ChatStore` with atomic message batches, `CircleChatSQLite` on Swift-SQLite's model layer. Kit tests 14/14 on Linux and macOS; interop 10/10 on Linux (334 requests) with JSON and SQLite devices in the same Circles; iOS app builds with iOS 18 and its two-simulator UI test passes. |
| S14c | Edition draft.23: CirclePost rename (CP-E01) | done for Linux ([SDK-D14](docs/decisions/SDK-D14-cp-e01-draft23.md)): Rust core, Swift and Kotlin SDK on the CirclePost identifiers, labels and error codes; fixtures and vectors byte-exact from CirclePost-Spec; the Swift Delivery Service and the monitor moved to CirclePost-Server. Interop: Swift client 10/10 against the Node harness (CirclePost-Cloudflare) and against CirclePost-Server, Kotlin client 3/3. Public `CDA*`/`Cda*` types became `CirclePost*`, `ProviderOrigin` became `DeliveryOrigin`; module names are unchanged until the Rust SDK architecture decision. |
| S14b | Edition draft.22: provider-assigned CircleIDs (CDA-E04) and client admission against Circle-creation abuse (CDA-E03) | in progress. E04 is implemented in the Rust core, the Swift provider and the Swift SDK (`CircleSDK`, `CircleFormation`, `CircleCore`, `CircleChatKit`, `CircleChatSQLite`; Linux: interop 10/10 against both the Node and the Swift provider, 335 requests each). Client admission with enrollment tokens is implemented for Linux ([SDK-D15](docs/decisions/SDK-D15-client-admission.md), PROPOSED): a Rust token core (RFC 9474/9578 type 2), the Swift and Kotlin `AdmissionWallet` per profile and origin, and `FormationProviderDriver` sending a bound token with provision (and activation) plus one retry after `admission_required`. Interop with `CIRCLE_INTEROP_ADMISSION` passes against CirclePost-Server and the Node harness. App Attest, Android Key Attestation and envelope credentials are open. Design (formation routes under `/v1/formations/{formationID}`, MLS group_id = formationID, no permanent ID records; [CSDK-CA-001](docs/spec/CSDK-CA-001-client-admission.md); CirclePost proposal E03 with draft profile CP-CA-001, decision CDA-D15, envelope blueprint CP-02B): Privacy Pass tokens at Circle creation, issued against App Attest, Android Key Attestation or operator enrollment tokens; envelope-credential hook |
| S15a | Rust workspace, `circlepost-mls` rename, `circlepost-core`: sans-I/O CirclePost layer (wire types, JCS, RFC 9421 signing, response contract) ([SDK-D16](docs/decisions/SDK-D16-rust-sdk-architecture.md)) | done for Linux ([SDK-D17](docs/decisions/SDK-D17-s15a-rust-workspace-and-core.md)): workspace `rust/`, `circle-mls` renamed to `circlepost-mls` (library, UniFFI namespace, scripts, Swift and Kotlin wiring), `circlepost-core` with 50 tests against the F2 fixtures. Swift and Kotlin still use their own CirclePost layers until S16/S17. |
| S15b | Session and formation in `circlepost-core`; direct code pairing (CP-PC-001) | S15b-1 done for Linux ([SDK-D18](docs/decisions/SDK-D18-s15b-session-formation-pairing.md), accepted): formation (CP-FP-001) moved into `circlepost-core` behind `MlsEngine`, `circlepost-mls` depends on the core and keeps its UniFFI surface; formation delivery exchange and the session machine in the core. S15b-2 done for Linux ([SDK-D19](docs/decisions/SDK-D19-cpace-admission-code-pairing.md)): `pakery-cpace` 0.6.2 admitted against the draft-21 B.3 vectors, CP-PC-001 code pairing in the formation machine (CP-E04 in force). |
| S15c | Rust SDK `circlepost` (tokio, reqwest, keyring) and `circlepost-cli`; interop with the Rust client against both servers | done in three steps ([SDK-D24](docs/decisions/SDK-D24-s15c-rust-sdk-and-cli.md), accepted): the crate `circlepost`; the key store of the operating system and a pull loop; `circlepost-cli`. The Rust client passes interop 10/10 against both servers with the request table of the Kotlin client, and chats of several terminals pass against both |
| S15d | `circlepost-chat`, `circlepost-localhost`, `tauri-plugin-circlepost`; chat examples (web, Tauri, local); desktop ↔ iPhone in one Circle | done ([SDK-D26](docs/decisions/SDK-D26-s15d-desktop-chat.md), accepted): `circlepost-chat`, the app with Tauri and the browser route ([demo/desktop](demo/desktop/README.md)); a computer with a real phone is S19-3 |
| S16 | `circlepost-ffi`; Swift SDK onto the FFI, one `CirclePost` product, `FormationDelivery*` names | split ([SDK-D20](docs/decisions/SDK-D20-s16a-code-pairing-ffi-formation-rng.md), accepted). S16a done for Linux: formation randomness through the core's `Rng`; CP-PC-001 code pairing in the `circlepost-mls` UniFFI surface (Swift and Kotlin bindings) and over the carrier in `FormationHub`. S16b ([SDK-D21](docs/decisions/SDK-D21-s16b-circlepost-ffi.md)) in three steps: S16b-1 done for Linux: `circlepost-ffi` is the one UniFFI library (two namespaces, one Swift C module), `Delivery*` names of SDK-D16 item 9. S16b-2a done: the core session over the FFI with a Swift signer callback (`CoreSessionDriver`). S16b-2b done for Linux: `CircleSession` runs in the core; the interop suite passes 10/10 against both servers with request tables identical to the Swift implementation; one `CirclePost` product. S16b-2c done for Linux (SDK-D21 §3.7/§3.8): the Swift CirclePost client runs over the core (`CoreClient`), formation delivery and admission included; one module `CirclePost`; interop tables still identical. S16b-3 done for the iOS simulator: the demo app on `CirclePost` and the XCFramework, with code pairing in its formation screens; two-device UI test by QR and by code. iPhone NOT_RUN. |
| S17 | Client rules of CP-E06 in the core; Kotlin SDK onto the FFI (`org.circlepost.*`); Android library and demo chat, iOS ↔ Android | all four steps implemented ([SDK-D22](docs/decisions/SDK-D22-s17-kotlin-on-the-core.md), accepted). S17a (release after the admission window) and S17b (Kotlin over the core) done for Linux, with the client states of CP-E08. S17c (Android library) and the demo chat for Android (S17d) pass their tests on emulators. NOT_RUN: iOS and Android in one Circle, physical devices |
| S18 | Linux terminal chat on `circlepost-cli` (supersedes the SwiftTUI plan of [SDK-D12](docs/decisions/SDK-D12-tui-library-spike.md)) | planned |
| S19 | Network carrier (DNS-SD + TCP) for desktop; Android and iOS have it since S17 | in progress in three steps ([SDK-D25](docs/decisions/SDK-D25-s19-lan-carrier-for-computers.md), accepted): the crate `circlepost-lan` and `circlepost-cli --lan` over it are done; a computer with a phone is open |
| S20 | LAN TLS with a local CA, real devices | planned |

The plan for S15–S20 follows [SDK-D16](docs/decisions/SDK-D16-rust-sdk-architecture.md) (accepted 2026-12-12): Rust is the third full SDK with the `circlepost-*` crates, and Swift and Kotlin move onto one sans-I/O core.

## Consumer independence

The SDK depends on no particular app and must stay usable by any application.
