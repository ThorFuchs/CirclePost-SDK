# SDK-D21 — S16b: `circlepost-ffi`, Swift onto the FFI

**Status:** §1 and §2 ACCEPTED — owner decisions 2026-12-14: continue with S16b ("Lass uns genauso weiterbauen") and cut it into three steps ("Drei Schritte (b-1, b-2, b-3)"); S16b-1 is implemented. §3 item 1 ACCEPTED — owner decision 2026-12-14 ("Swift-Callback (Schlüssel bleibt)"); §3.5 records the first part of S16b-2 as implemented. §3.6 ACCEPTED — owner decision 2026-12-14 ("hast mein Okay dafür, für den nächsten Schritt") and implemented as recorded there. §3.7 ACCEPTED — owner decision 2026-12-14 ("Das ist genau richtig so … Lass uns das genauso machen") and implemented as recorded in §3.8. §4 ACCEPTED — owner decision 2026-12-16 (start on the Mac) and implemented as recorded in §4.1.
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

### 3.6 S16b-2b (implemented)

Proposed as: (1) run the interop suite through both paths against both servers and compare the request tables; (2) if they match, retire `CircleSession`'s own CirclePost logic and move `FormationDeliveryDriver` onto the same pattern; (3) one Swift product `CirclePost`. Implemented:

1. **Interop parity.** Baseline on main (`81deb3f`, Swift `CircleSession`): `scripts/circle-s04-interop.sh` 10/10 against the Node harness of `circlepost-cloudflare` (`6381a5d`, 335 requests) and 10/10 against `circle-provider` of `circlepost-server` (`5daaec4`, 333 requests). Through the core: 10/10 against both, and the provider-side tables (count, status, method, route, problem code) are identical to the baseline for both servers. One of two runs against the Swift server observed one extra `401 POST /v1/formations/{id}/activation circlepost.authentication_failed` (334 requests); the formation path is unchanged by this step, and the second run matched the baseline exactly.
2. **`CircleSession` runs in the core.** Its public API and error types stay; each command runs as a `CoreSessionDriver` command over the client's transport, signing with the Swift key. `SessionException.CirclePost` now carries the core's `CirclePostError` case by case (`CirclePostFailure`, with the whole `CoreProblem` and `Retry-After`), so Swift callers still see `CirclePostError.problem(Problem, retryAfterSeconds:)`. The Swift Append/Pull/Leave/rotation logic is gone; `CirclePostClient.transport` became public for the driver. `FormationDeliveryDriver` and `AdmissionWallet` still use the Swift client: they move in §3.7, because the formation delivery requests need their own FFI preparation surface.
3. **Product.** `CirclePost` (target `CirclePost`) re-exports `CircleSDK`, `CircleCore`, `CircleFormation` and `CircleMLS`; `CirclePostChat` and `CirclePostChatSQLite` are the chat products. The products `CircleMLS`, `CircleFormation`, `CircleCore`, `CircleChatKit` and `CircleChatSQLite` are gone; `CircleSDK` stays for Linux and the pure-Swift client until §3.7. `demo/ios/project.yml` uses `CirclePost` and `CirclePostChat`.

### 3.7 Retire the Swift CirclePost client (accepted)

1. Formation delivery (provision, activation, abort) prepared, signed and checked in the core over the FFI, like the session; `FormationDeliveryDriver` and `AdmissionWallet` become transport-only.
2. Delete the Swift CirclePost layer (`CircleSDK` client, signing, response contract) and its unit tests, which the core's tests cover; keep the key stores and `URLSessionTransport`.
3. One module `CirclePost`. Two UniFFI names collide with Swift names in one module and are renamed then: `circlepost-mls` `AuthorizationKey` → `AuthorizationPublicKey` and `CircleStatus` → `EngineStatus` (Kotlin follows in S17).

### 3.8 S16b-2c (implemented)

1. **`CoreClient` in `circlepost-ffi`** (`src/client.rs`). Every CirclePost operation is prepared in the core (target, headers, `Content-Digest`, signature base), signed through the `AuthorizationSigner` callback, and returned as a `CoreCall` that Swift sends once over any `CirclePostTransport`; `CoreCall.complete` checks the raw answer against the core's response contract and returns a `CoreReply` (capabilities, circle status, head, append receipt, page, leave receipt, push, rotation, admission tokens). Formation calls (provision, activation, abort) carry the pinned CircleID and the optional admission token. Errors: `CoreClientError.CirclePost` (the core's `CirclePostFailure` with `outcome_unknown`) and `InvalidInput`.
2. **Swift `CirclePostClient` runs over `CoreClient`.** Same public methods and `CirclePostError` cases; each call prepares a `CoreCall`, sends the signed request, and completes it in the core. `FormationDeliveryDriver` and `AdmissionWallet` are unchanged callers of that client, so formation delivery is now prepared, signed and checked by the core. Deleted: `Operation.swift`, `WireContract.swift`, `ResponseValidator`, `RequestSigner`, the Swift response parsers (`Model/*`), and their unit tests (`SigningTests`, `ResponseValidatorTests`, `WireContractTests`, `ModelTests`), which `circlepost-core`'s own tests cover against the same fixtures. Kept: key stores, `URLSessionTransport`, the encoding helpers the chat uses (base64url, identifiers, strict JSON, JCS), and plain model structs built from the core's records.
3. **One module `CirclePost`** (`Sources/CirclePost`: `Auth`, `Client`, `Encoding`, `FFI` (symlinks to the committed bindings), `Formation`, `HTTP`, `Model`, `Session`). The modules `CircleSDK`, `CircleCore`, `CircleFormation`, `CircleMLS` and the re-exporting umbrella are gone; apps write `import CirclePost` (plus `CircleChatKit` for the chat). Renames as proposed: `AuthorizationKey` → `AuthorizationPublicKey`, `CircleStatus` → `EngineStatus` in `circlepost-mls`. Because the Kotlin bindings are generated from the same interface, the Kotlin tests that build an `org.circle.mls.AuthorizationKey` use the new name now; the Kotlin SDK itself still follows in S17.
4. **Package.** Root `Package.swift` (now named `CirclePost`) has the products `CirclePost`, `CirclePostChat`, `CirclePostChatSQLite` when the XCFramework exists and no products otherwise (Linux); its test targets point at the swift-smoke test directories, so a Mac runs the same tests. `rust/circlepost-ffi/swift-smoke` builds the same sources on Linux and gained `CirclePostClientTests` (the former `ClientTests`, `EncodingTests`, `URLSessionTransportTests`, now against the core; a redirect is checked through the client). The specification fixtures moved to `Tests/Fixtures`, shared with the Kotlin `circle-sdk` tests; `scripts/generate-wire-contract.py` writes only the Kotlin table. CI's `swift-linux` job now checks the root manifest (`swift build`); the Swift tests run in the swift-smoke step. `demo/ios/project.yml` names the package `CirclePost`.
5. **Interop parity.** 10/10 against both servers, and both provider-side tables are identical to the S16b-2b baseline (Node 335, Swift 333 requests). The extra `401 POST /v1/formations/{id}/activation` seen once in §3.6 is a race in `ChatInteropTests` that exists on both paths: three devices activate concurrently and an invitee can reach the server before the creator's provision is committed, which the Swift server answers with 401 (no formation record yet) and the core retries. Four runs of that test on the S16b-2b head showed 2, 1, 2 and 0 such 401s; three runs through the new client showed 2, 1 and 0.

## 4. S16b-3 (proposal)

The iOS demo app (`demo/ios`) on `CirclePost` and `CirclePostFFI.xcframework`, with code pairing in its formation screens (show code, type code, compare the four-digit sas before consent). Built and tested on a Mac; the container has no Xcode.

### 4.1 Implemented

1. **App.** `demo/ios` builds against the module `CirclePost`, `CircleChatKit` and the `CirclePostFFI.xcframework` of `scripts/build-xcframework.sh`; no source change was needed for the switch itself. The next step of a formation (start, consent) now stands above the roster, because the consent button was below the visible area once the four digits were added.
2. **Creator.** Per person, a choice between QR codes and a code; each method starts only when chosen, because a slot has one live session (PC-13). The code screen shows the code, its remaining validity and the PC-16 warning, then the four digits with "same" and "different". A used code needs a new one (PC-4). After three failed runs the app says that someone may have used a wrong or overheard code, and goes on only when the person says so (PC-5).
3. **Invitee.** Types the code, sees the four digits at once and again next to the consent button (PC-15). The code and the digits are in memory only. The app stores just the fact that an attempt was paired by code: after a restart before the consent, it offers no consent, only cancelling.
4. **Carrier.** While a code is live, both devices also announce `Rendezvous.tag(nameplate:)`; the invitee knows no FormationID before the run.
5. **`CircleChatKit`.** `cancelCodeEntry()` on `FormationHub` and `ChatDevice`; a second typed code ends the first run, so its key cannot be stored for the wrong attempt; `pairingQR` drops the slot's code offer; `offerCode` throws `CodePairingError.stoppedAfterFailures` at the PC-5 stop.
6. **Limits.** The core holds one attempt per formation and device. A device whose digits were rejected cannot join the same Circle again; it needs a new one. A real iPhone, the camera and more than two people through the UI are NOT_RUN.

## Verification of S16b-3 (Mac, Xcode 27.2, iOS 27.2 simulators, 2026-12-22)

| Check | Result |
|---|---|
| `scripts/build-xcframework.sh` (iOS, simulator, macOS) | builds; bindings up to date |
| `swift test` (root package, macOS, XCFramework) | all pass; interop tests skipped without a server; new `FormationHubTests` for cancelled and replaced codes and for the PC-5 stop |
| `scripts/circle-chat-ios.sh uitest`, code flow | pass on both simulators: same four digits on both screens, consent, start, one message each way |
| `scripts/circle-chat-ios.sh uitest`, QR flow | pass on both simulators |
| interop on an iOS simulator, Node harness (`circlepost-cloudflare` `6381a5d`), merged with the Swift-SQLite 1.7.0 update and its script fix | 10/10, 335 requests, as in the S16b-2b baseline |
| iPhone, interop on iOS against the Swift server | not run |

## Verification of S16b-2c (Linux container, 2026-12-14)

| Check | Result |
|---|---|
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | all pass |
| `scripts/circlepost-ffi-bindings.sh --check` | bindings up to date |
| `scripts/circlepost-ffi-swift-smoke.sh` (Swift 6.4.3) | all pass, including the new `CirclePostClientTests` (29) through the core |
| root `swift build` (Linux, no XCFramework) | builds, no products; manifest with a stand-in XCFramework directory lists all ten targets |
| Kotlin JVM tests (`kotlin/gradlew test`) | pass |
| interop, Node harness (`circlepost-cloudflare` `6381a5d`) | 10/10; table identical to the baseline (335 requests) |
| interop, Swift server (`circlepost-server` `5daaec4`) | 10/10; table identical to the baseline (333 requests); see §3.8 item 5 for the activation race |
| `scripts/build-xcframework.sh`, iOS | not run (needs macOS) |

## Verification of S16b-2b (Linux container, 2026-12-14)

| Check | Result |
|---|---|
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | all pass |
| `scripts/circlepost-ffi-bindings.sh --check` | bindings up to date |
| `scripts/circlepost-ffi-swift-smoke.sh` (Swift 6.4.3) | all pass, `CircleSessionTests` now through the core; `CoreSessionDriverTests` checks both paths against the recorded Swift request table; new `CirclePostTests` (one import) |
| `swift test` (root package, Linux) | pass |
| interop, Node harness (`circlepost-cloudflare` `6381a5d`) | 10/10; table identical to the baseline (335 requests) |
| interop, Swift server (`circlepost-server` `5daaec4`) | 10/10 twice; second run identical to the baseline (333), first run one extra activation 401 (see §3.6) |
| Kotlin JVM tests | CI |
| `scripts/build-xcframework.sh`, iOS | not run (needs macOS) |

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
