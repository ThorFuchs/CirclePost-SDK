# SDK-D21 — S16b: `circlepost-ffi`, Swift onto the FFI

**Status:** §1 and §2 ACCEPTED — owner decisions 2026-12-14: continue with S16b ("Lass uns genauso weiterbauen") and cut it into three steps ("Drei Schritte (b-1, b-2, b-3)"); S16b-1 is implemented. §3 item 1 ACCEPTED — owner decision 2026-12-14 ("Swift-Callback (Schlüssel bleibt)"); §3.5 records the first part of S16b-2 as implemented. §3.6 and §4 are PROPOSED.
**Date:** 2026-12-14
**Baseline:** CirclePost `0.1.0-draft.23`, F2, errata CP-E03 and CP-E04 (both in force). This record changes no wire format, no CirclePost document and no transcript.
**Implements:** [SDK-D16](SDK-D16-rust-sdk-architecture.md) §10 step S16 after [SDK-D20](SDK-D20-s16a-code-pairing-ffi-formation-rng.md) (S16a).

## 1. Three steps

| Step | Content | Where it can be checked |
|---|---|---|
| **S16b-1** | `circlepost-ffi` becomes the one UniFFI library; `Delivery*` names of SDK-D16 item 9 | Linux: cargo, Swift smoke package, Kotlin JVM (CI) |
| **S16b-2** | The core's client (signing, response checks) and session machine over the FFI; the Swift CirclePost and session layers retire behind one `CirclePost` product | Linux plus the interop suite against both servers (SDK-D16 item 8) |
| **S16b-3** | iOS demo app on the new XCFramework, code pairing in its UI | a Mac |

Recommended: one pull request per step. S16b-1 is mechanical; S16b-2 needs the design choices of §3; S16b-3 needs Xcode.

## 2. S16b-1 (implemented)

### 2.1 One library, two namespaces

An app links one Rust static library. UniFFI attributes need a scaffolding per crate, and two crates cannot share one namespace (duplicate symbols), so:

- `rust/circlepost-ffi` is the only `staticlib`/`cdylib` crate (`libcirclepost_ffi`). `circlepost-mls` is a plain `lib` and keeps its UniFFI attributes; its namespace `circlepost_mls` ships inside `libcirclepost_ffi`.
- `circlepost-ffi` has its own namespace `circlepost_ffi` for surface over `circlepost-core` that needs no engine or store. It starts with the CP-PC-001 carrier helpers of SDK-D20 (`code_message_info`, `code_nameplate`, `CodeMessageKind`, `CodeMessageInfo`), moved there from `circlepost-mls`. S16b-2 adds the client and session surface here.
- Swift: both namespaces use **one C module**, `circlepost_ffiFFI` (`ffi_module_name` in both `uniffi.toml`). UniFFI writes one module map per namespace; `scripts/circlepost-ffi-bindings.sh` replaces them with one module map over both headers. Both Swift files compile into one Swift module (today still `CircleMLS`).
- Kotlin: one package per namespace (`org.circle.mls`, `org.circlepost.ffi`); both load `circlepost_ffi` through JNA. Shared UniFFI helpers would clash in one Kotlin package.

Moved: bindings to `rust/circlepost-ffi/bindings`, the Swift smoke package to `rust/circlepost-ffi/swift-smoke`, the scripts to `scripts/circlepost-ffi-bindings.sh` and `scripts/circlepost-ffi-swift-smoke.sh`. The XCFramework is `CirclePostFFI.xcframework` (binary target `CirclePostFFI`).

### 2.2 Names (SDK-D16 item 9)

| Before | After |
|---|---|
| UniFFI `ProviderRequest`, `ProviderStep`, `ProviderOutcome`, `ProviderOperation`, `ProviderObservation`, `ProviderCircleStatus`, `ProviderProgress` | `DeliveryRequest`, `DeliveryStep`, `DeliveryOutcome`, `DeliveryOperation`, `DeliveryObservation`, `DeliveryCircleStatus`, `DeliveryProgress` |
| `formation_provider_step` / `_outcome` / `_resume` | `formation_delivery_step` / `_outcome` / `_resume` |
| `FormationStatus.provider` | `FormationStatus.delivery` |
| Swift `FormationProviderDriver`, `FormationProviderRun`, `FormationProviderError` | `FormationDeliveryDriver`, `FormationDeliveryRun`, `FormationDeliveryError` |
| core `formation::delivery::ProviderState` | `DeliveryState` (the serialized field name `provider` stays, so stored states load) |

Kept on purpose:
- `circlepost-mls/src/provider.rs` is the OpenMLS crypto and storage provider, not a CirclePost delivery service; SDK-D16 item 9 meant the formation module, which is `formation/delivery.rs` since S15b.
- Kotlin class names (`FormationProviderDriver`, …, `org.circle.*`) change with the Kotlin move in S17 (SDK-D16 owner decision 3). Kotlin code uses the new UniFFI type names now.
- Swift module and product names (`CircleSDK`, `CircleCore`, `CircleFormation`, `CircleMLS`) change once, in S16b-2, when the one `CirclePost` product replaces them.

## 3. S16b-2 (proposal)

1. **Signing across the FFI.** Recommended: a UniFFI callback interface `AuthorizationSigner { key_id(), sign(base) }` that Swift implements over its Keychain key (CryptoKit Ed25519), so the CirclePost authorization private key never enters Rust memory. The core signs the RFC 9421 base it builds. Alternative: pass the 32-octet seed per call (simpler, but the key crosses the boundary each time).
2. **Effect loop.** The core's `Effect`/`Input` loop as UniFFI records: Swift sends the prepared HTTP requests with URLSession and feeds status, headers and body back. No async across the FFI (SDK-D16 item 3).
3. **Retirement rule.** Swift `CircleSDK`, `CircleCore` (session) and `CircleFormation` retire only when the interop suite passes through the FFI with identical per-status and per-code request tables against both servers (SDK-D16 item 8). Until then both paths exist and the suite compares them.
4. **Product.** One Swift product `CirclePost` (module `CirclePost`) over `CirclePostFFI`; `CirclePostChat` and `CirclePostChatSQLite` for the chat libraries (SDK-D16 owner decision 2).

### 3.5 S16b-2a (implemented)

- `circlepost-ffi` exports `CoreSession` (namespace `circlepost_ffi`): one Member's core `Session` for one Circle over a `CircleMls` engine, pinned to a participant-approved delivery origin. `start(command, signer, next, now)` and `on_response(id, result, signer, next, now)` return a `SessionStep`: `Send { id, request }` (send exactly once), `Done { completion }` or `Ignored`. Commands: `Pull`, `Send`, `SelfUpdate`, `ResumePending`, `Leave`, `RotateKey`. Errors are `SessionException` (the core's `SessionError`, the CirclePost problem code and whether the outcome is unknown). One command runs at a time (`Busy`).
- `AuthorizationSigner` is a UniFFI callback interface (`key_id()`, `sign(message)`); the core builds the RFC 9421 base and asks the platform to sign it. A refusing key store (`SignerError.KeyStore`) ends the command before anything is sent.
- HTTP crosses as plain records (`CoreHttpRequest`, `CoreHttpResponse`, `CoreHttpResult`, `CoreTransportFailure`); response checks stay in the core.
- Swift: `CoreSessionDriver` (module `CircleCore`) sends each prepared request once over any `CirclePostTransport` (`URLSessionTransport` in apps) and feeds the raw answer back; `AuthorizationKeySigner` signs with the Swift `AuthorizationKey` (Keychain or in-memory store). `SignedRequest` got a public initializer for requests prepared by the core. `CircleSession` stays until §3.6.
- Local parity: one scripted run (sends, paged Pull, outcome-unknown 503 with exact resend, self-update, Leave, drained Pull) gives the same outcomes and the same request table (method, path with `after`/`atHead`, Member) through `CoreSessionDriver` and through `CircleSession` against the in-process fake provider.

### 3.6 S16b-2b (proposal)

1. Run the interop suite (`scripts/circle-s04-interop.sh`, SDK-D16 item 8) through both paths against both servers (`circlepost-server`, `circlepost-cloudflare`) and compare per-status and per-code request tables, key rotation included.
2. If they match: retire Swift `CircleSession` and the request signing and checks in `CircleSDK` that only it uses; move `FormationDeliveryDriver` onto the same pattern.
3. One Swift product `CirclePost` (module `CirclePost`) over `CirclePostFFI`, plus `CirclePostChat` and `CirclePostChatSQLite` (item 4).

## 4. S16b-3 (proposal)

The iOS demo app (`demo/ios`) on `CirclePost` and `CirclePostFFI.xcframework`, with code pairing in its formation screens (show code, type code, compare the four-digit sas before consent). Built and tested on a Mac; the container has no Xcode.

## Verification of S16b-2a (Linux container, 2026-12-14)

| Check | Result |
|---|---|
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | all pass; new `circlepost-ffi/tests/session.rs` (4: send and pull of two members, busy and stale answers, refusing key store, malformed input) |
| `scripts/circlepost-ffi-bindings.sh --check` | bindings up to date |
| `scripts/circlepost-ffi-swift-smoke.sh` (Swift 6.4.3, Linux) | all pass; new `CoreSessionDriverTests` (3, incl. the request-table comparison with `CircleSession`) |
| Kotlin JVM tests | new `coreSessionRefusesMalformedInputAtTheBoundary`; run by CI (Maven Central answers 429 in the container) |

## Verification of S16b-1 (Linux container, 2026-12-14)

| Check | Result |
|---|---|
| `cargo clippy --locked --workspace --all-targets -- -D warnings` (cargo 1.97.0) | clean |
| `cargo test --locked --workspace` | all pass; new `circlepost-ffi/tests/code_messages.rs` (2) |
| `scripts/circlepost-ffi-bindings.sh --check` | bindings up to date |
| `scripts/circlepost-ffi-swift-smoke.sh` (Swift 6.4.3, Linux) | all pass: both namespaces in one Swift module over one C module; interop targets compile (skipped without a server) |
| Kotlin JVM tests | not run in the container (Maven Central answered 429); CI runs them |
| `scripts/build-xcframework.sh` | not run (needs macOS) |
