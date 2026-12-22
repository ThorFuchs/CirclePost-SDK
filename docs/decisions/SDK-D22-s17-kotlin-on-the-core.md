# SDK-D22 — S17: Kotlin onto the core, outcome rules of CP-E06, Android

**Status:** ACCEPTED — owner decision 2026-12-22 ("Ja, Kotlin und Android", with all recommendations of §4). §1 is done. S17a (§3.4), S17b (§3.5), the client states of CP-E08 (§3.6) and S17c (§3.7) are implemented.
**Date:** 2026-12-22
**Baseline:** CirclePost `0.1.0-draft.23`, F2, errata CP-E03 and CP-E04. CP-E05 and CP-E06 were accepted by the owner on 2026-12-22 and are in [CirclePost-Spec PR 5](https://github.com/ThorFuchs/CirclePost-Spec/pull/5), not merged when this was written. This record changes no wire format.
**Implements:** [SDK-D16](SDK-D16-rust-sdk-architecture.md) §10 step S17 after S16b-2 ([SDK-D21](SDK-D21-s16b-circlepost-ffi.md)). S16b-3 (iOS app) is independent of it.

## 1. Preparation (done)

- Swift-SQLite is raised from 1.5.1 to 1.7.0 in both manifests and lock files. No source change. Swift-JSON is not a dependency of this repository, so its version 2 changes nothing here.
- `scripts/circle-s04-interop.sh` passed the service values to iOS test runs under the old names `TEST_RUNNER_CDA_S04_*`, while the tests read `CIRCLEPOST_S04_*`. The names now match. Checked later on a Mac, together with the pending iOS app changes: 10/10 in the iOS 27.2 simulator against the Node harness, and `swift test` on macOS passes with Swift-SQLite 1.7.0.
- Baseline for the retirement rule (SDK-D16 item 8), Kotlin client before the move: 3/3 interop tests against each server, 64 requests each, identical tables (§Verification).

## 2. Steps

| Step | Content | Where it can be checked |
|---|---|---|
| **S17a** | The client rules of CP-E06 in the Rust core. Swift gets them at once, Kotlin with S17b | Linux: cargo, Swift smoke package, interop with the test clock |
| **S17b** | Kotlin runs over `CoreClient` and `CoreSession`; the Kotlin CirclePost and session layers retire; names of SDK-D16 item 9 | Linux: JVM tests, interop against both servers |
| **S17c** | Android library: native libraries, key store, storage; tests on an emulator | CI on a hosted Linux runner |
| **S17d** | Android demo chat, iOS ↔ Android in one Circle | emulator in CI; a Mac and devices for iOS ↔ Android |

One pull request per step. S17a waits for the merge of the specification PR, because its wording is normative.

## 3. Design

### 3.1 S17a: outcome rules

**Release after a closed admission window (CP-MLS-001 §9).** Today `on_append` returns `Refused` for `410 circlepost.message_id_expired`, and the outbox row stays. In a quiet Circle that Member can then never send again.

1. After that answer to an exact retry, the session starts a new Pull. Its snapshot is therefore requested after the 410.
2. If the snapshot shows an active Circle whose head equals `atHead`, and no receipt is stored for the attempt, a new engine operation settles the attempt as not accepted. In one transaction it records the disposition, drops only the staged branch and deletes the outbox row. Sender generations are not rolled back.
3. If the head is beyond `atHead`, only the existing successor-slot rule applies.
4. A stored receipt, a block, or a failed Pull leaves the attempt pending.
5. The command ends with the existing outcome `NotAccepted`, so the FFI types do not change.
6. A receipt or record that arrives later for a released attempt is the sticky safety conflict of §4.

**Cancelled records.** `ResumePending` skips them today. It will send the exact retry only when the signature's `created` is at least `issuedAt + 86460`; the same steps then settle it. A cancelled intent is never replaced.

**Leave without a receipt (CP-CL-001 §5).** The behaviour already allows repeating Leave. The comments that tell an application to retry "before `receiptExpiresAt`" are wrong for a client without a receipt and are corrected. No denial is reported as a confirmed departure.

**Push off (CP-PM-001 §6).** The SDK sends push registration and unregistration as single calls and keeps no push state. The durable unregister intent per Circle needs a table and a session command. Recommended: build it with the first push integration, not in S17, and document until then that the application owns the intent.

### 3.2 S17b: Kotlin over the core

- **Signing.** Kotlin implements the `AuthorizationSigner` callback over its own key, as Swift does. The private key does not enter Rust memory. Bouncy Castle stays for Ed25519 only.
- **Client and session.** `CirclePostClient` keeps its public suspend functions and exceptions and runs over `CoreClient`/`CoreCall`. `CircleSession` runs over `CoreSession`. OkHttp stays the transport and sends each prepared request once.
- **Deleted afterwards:** the Kotlin signing, wire contract, response validator, response parsers and session rules, with the tests that the core covers. `scripts/generate-wire-contract.py` then has no output left and goes too.
- **Retirement rule.** The old layers go only when the interop table against both servers equals the baseline of §1. `CircleMember`, `CircleStorage` and the clock and gap tests, which Kotlin never had, are ported from Swift in this step.
- **Names.**

| Today | New |
|---|---|
| Gradle modules `circle-sdk`, `circle-core` | `circlepost` |
| Gradle module `circle-mls` | `circlepost-ffi` |
| Packages `org.circle.sdk`, `org.circle.core` | `org.circlepost` |
| UniFFI package `org.circle.mls` | `org.circlepost.mls` (`org.circlepost.ffi` stays) |
| `FormationProviderDriver`, `…Run`, `…Exception` | `FormationDeliveryDriver`, `…Run`, `…Exception` |
| `CIRCLE_MLS_LIB_DIR` | `CIRCLEPOST_FFI_LIB_DIR` |

The database file name `circle-mls.sqlite` stays, so stored state keeps loading.

### 3.3 S17c: Android library

- A separate Gradle module `circlepost-android` adds the Android parts, so the JVM modules still build without an Android SDK.
- `libcirclepost_ffi.so` for `arm64-v8a` and `x86_64`, built with `cargo` and the NDK. JNA comes as its AAR; the 64-bit libraries in 5.19.1 are aligned to 16 KB pages. Our own library is checked for the same alignment in CI.
- **Keys at rest.** The Ed25519 key is encrypted with an AES-GCM key held in the Android Keystore and decrypted only to sign. This does not depend on a device's Ed25519 support in the Keystore. The raw key is in app memory while signing, as with the software key on iOS.
- **Storage.** The engine database is in `noBackupFilesDir`: restored MLS state is not qualified.
- **CI.** GitHub's `ubuntu-24.04` image lists NDK 27, 29 and 30 and the platform packages. The first task of S17c is a build that proves cross-compiling the bundled SQLite and the crypto crates; this has not been tried yet.

### 3.4 S17a (implemented)

- `Session` answers `410 circlepost.message_id_expired` with a Pull and then settles the attempt as designed in §3.1. The own record found in the log by that Pull is reported as accepted.
- `SessionEngine::release_expired` in `circlepost-mls` changes disposition, staged Commit, outbox and event in one transaction. It refuses when a receipt is known or the cursor is not at `atHead`. The event carries the cursor's sequence. The FFI interface and the bindings are unchanged.
- `ResumePending` sends a cancelled record only from `issuedAt + 86460` on.
- The Leave comments in Rust, Swift and Kotlin no longer name `receiptExpiresAt` as a limit the client knows.
- Kotlin's own session kept the old behaviour until S17b (§3.5).

| Check (Linux, 2026-12-22) | Result |
|---|---|
| `cargo clippy … -D warnings`, `cargo test --locked --workspace` | clean, all pass; new: 4 session tests with the fake engine, 2 with OpenMLS |
| `scripts/circlepost-ffi-bindings.sh --check` | up to date |
| `scripts/circlepost-ffi-swift-smoke.sh` | all pass |
| interop `ClockInteropTests`, Node harness and Swift server | 2/2 each; the new test loses an Append, passes the window, is refused with the 410, releases the record and sends again |

### 3.5 S17b (implemented)

- `CirclePostClient` runs over `CoreClient`, `CircleSession` over `CoreSession`. The Kotlin signing, wire contract, response validator, parsers and session rules are gone, and so is `scripts/generate-wire-contract.py`. The names are those of §3.2.
- Changes for callers besides the names: `CirclePostClient` no longer has `prepare`, `exchange` and `signatureLifetime` (the core always signs for 300 s). The three formation calls take an optional `pinnedCircleId`; another CircleID is then `CirclePostException.CircleIdConflict`. `ClientAdmissionCapability.IssuerKey.publicKey` holds the DER bytes. `AuthorizationKeyStore` is keyed by the FormationID, as in Swift. Engine errors inside a session command arrive as `SessionException.Engine`.
- `PinnedOffer` still carries the admission part, which the core's pinned offer lacks; `head` compares only what the core compares, as before.
- New: `CircleMember`, `CircleStorage`, an in-memory provider for the unit tests, and seven interop tests (clock, gap closing, `CircleMember`) next to the three old ones.

| Check (Linux, 2026-12-22) | Result |
|---|---|
| `kotlin/gradlew test` | 61 pass. Fewer than the 76 before: the model, validator and signing tests went with their code, which `rust/circlepost-core` tests |
| interop, the three baseline tests, each server | 3/3, 64 requests; both tables equal the baseline below (retirement rule met) |
| interop, the seven new tests, each server | 7/7, 242 requests; the two tables are identical |
| interop, admission (`provision` and `provision,activation`), Swift server | 1/1 each |
| `scripts/circlepost-ffi-bindings.sh --check` | up to date |
| macOS, iOS, Android | not run |

### 3.6 States a client must keep apart (CP-E08, implemented)

CP-E08 adds a client rule to CP-MLS-001 §9: *not sent*, *unresolved*, *accepted*, *not accepted* and *history incomplete* must not be shown as one another. It was accepted by the owner on 2026-12-22 and is in [CirclePost-Spec PR 8](https://github.com/ThorFuchs/CirclePost-Spec/pull/8), not merged when this was written.

Found by the check:

- `SendOutcome` already separates accepted, not accepted and pending. An error thrown by `send`, however, can come before or after the record was prepared, and nothing told the application which.
- `Session` took an attempt that was no longer pending for a lost one. If another session of the same Member had integrated the own echo meanwhile, an accepted record was reported as not accepted.
- `CircleChat` showed a message written offline as being sent, for ever, and did the same with one that a later Pull proved not accepted.
- After an own Leave with records still unread, nothing marked the history as incomplete.

Changes:

- `CircleMls.intentState` (Rust, Swift, Kotlin; also on `CircleSession`) returns `NotSent`, `Unresolved`, `Accepted` or `NotAccepted` for an intent reference, from durable state, also after acknowledgement, an error, a crash or an erasure. It needs one additional table, `attempt_intent`. The schema version stays, and an existing database is completed when it is opened. Only attempts that were settled and acknowledged before that are unknown and read as `NotSent`.
- `EngineStatus.historyIncomplete` is the fifth state, one per Circle.
- `Session` reads the durable disposition of the record instead of inferring it.
- `ChatMessage.Delivery` has the new case `notSent`; `sending`, `stored` and `failed` mean unresolved, accepted and not accepted. `CircleChat` takes them from `intentState` after every operation. `ChatState` has `historyIncomplete`.
- The iOS app shows the new case as „noch nicht gesendet“ and `failed` as „nicht angenommen“. A notice for an incomplete history, also in a closed Circle, follows separately. The app was not built for this change (no Mac).

A record that is still open when the Circle closes stays *unresolved*: CP-MLS-001 names no evidence for that case.

| Check (Linux, 2026-12-22) | Result |
|---|---|
| `cargo clippy … -D warnings`, `cargo test --locked --workspace` | clean, 194 pass |
| `scripts/circlepost-ffi-bindings.sh --check` | up to date |
| `scripts/circlepost-ffi-swift-smoke.sh` | all pass, four new state tests |
| `kotlin/gradlew test` | 62 pass, one new |
| interop, Swift client, each server | all pass, 346 requests; the two tables are identical |
| interop, Kotlin client, each server | 10/10, 306 requests; the two tables are identical |
| macOS, iOS, Android | not run |

### 3.7 S17c (implemented)

1. `scripts/build-android-libs.sh` builds `libcirclepost_ffi.so` for `arm64-v8a` (6.6 MB) and `x86_64` (7.3 MB) at API 29 with NDK 29. It fails if a load segment is not aligned to 16 KB or if the library needs anything but the system libraries of Android. The bundled SQLite and the crypto crates cross-compile without changes.
2. `circlepost-android` is part of the Gradle build only if an Android SDK is present. It takes JNA as its AAR.
3. `AndroidKeystoreAuthorizationKeyStore`: one file per key under `noBackupFilesDir`, AES-256-GCM with a key that stays in the Android Keystore. The file name (FormationID and slot) is authenticated. A save is synced to storage before it returns. A file that cannot be decrypted is an error and never "no key". The Keystore key does not require an unlocked device, so that an app can receive in the background.
4. The UniFFI bindings need no Android option: below API 33 they fall back to the cleaner of JNA by themselves.
5. The in-memory provider and the offline formation of the JVM tests moved to `circlepost/src/testShared`; the Android tests run the same formation.

| Check | Result |
|---|---|
| `circlepost-android` tests, emulator with Android 10 (API 29, x86_64, without hardware acceleration) in the Linux container | 7 pass: 5 of the key store; formation, sending, receiving, key rotation and erasure against the in-memory provider; storage location |
| CI job `android`: emulators with API 29 and API 36, with hardware acceleration | pass (pull request 11) |
| `arm64-v8a` library | built and checked, never executed |
| real device, network against a real provider from Android | not run |

### 3.8 S17d (in progress)

The chat logic is the module `circlepost-chat` (`org.circlepost.chat`), a port of `Sources/CircleChatKit` with the same payload format, rendezvous tags and message states. Its tests run on the JVM: formation of two and three devices by QR and by code over an in-memory carrier, then activation, chat, an unknown outcome and Leave against the in-memory provider (17 pass). Differences from Swift: the message store is one file format of its own and reports unreadable content as an error instead of an empty chat.

**Carrier.** `LanCarrier` connects devices in the same local network with DNS-SD (`_circle-lan._tcp`) and TCP, with the rules of the iOS carrier (SDK-D11 §2): random instance name, rendezvous tags in the TXT entry `t`, only the smaller name connects, an envelope for another device is forwarded once. The frame format is in the header of `LanCarrier.kt`. A lost connection is dialed again, and a newer connection of a peer replaces the older one; on Android TCP keepalive notices a vanished peer after about 25 seconds. DNS-SD itself is an interface that the app implements with Android's `NsdManager`. Before Android 14 the system refuses to resolve a service while another discovery of the process does, and it reports each service once; the app therefore asks again after a failure, as long as the service is announced (`NsdDiscoveryTest`). Tests run over real TCP connections on the JVM, with a formation of three devices of which two never see each other. The owner chose this carrier on 2026-12-22 (instead of Google Nearby or Android only); it pulls the network carrier of S19 forward.

Difference from MultipeerConnectivity: the connection is not encrypted. The content of an envelope is, but others in the same network see its routing members and which devices take part.

**App.** `demo/android` (Gradle module `:demo-android`, Jetpack Compose) has the screens and rules of `demo/ios`: formation with QR scans or a typed code, the four digits next to the consent, chat, Leave. It also shows `historyIncomplete`. Screenshots are blocked while a code or the digits are visible, except in debug builds.

Its instrumented test drives the app through its screens. A second device in the same process pairs with it by code over Android's own DNS-SD and TCP; both activate, send a message each way against the in-memory provider, and the app leaves. It passes on an x86_64 emulator with Android 10 (API 29).

Not checked: two physical devices, the camera scan, a real provider, iOS ↔ Android. The app targets API 36: from 37 on, Android asks for the runtime permission `ACCESS_LOCAL_NETWORK`, which the app does not request yet.

The iOS app has its side of the carrier since pull request 6, with the same format (`Sources/CircleChatKit/LanCarrier.swift`). It keeps MultipeerConnectivity next to it.

Open: a Circle between an iPhone and an Android device.

## 4. Questions for the owner (decided 2026-12-22: all as recommended)

1. **Order.** S15c (Rust SDK and command line tool) and S15d are also open. Recommended: S17 first, following SDK-D16 owner decision 3 (Swift, then Kotlin), so that no second protocol implementation has to follow new errata.
2. **S17a before the Kotlin move.** Recommended: yes. The rule is then written once, in the core.
3. **Lowest Android version.** Recommended: Android 10 (API 29).
4. **Push unregister intent.** Recommended: with the first push integration (§3.1).

## Verification of §1 (Linux container, 2026-12-22)

Swift 6.4.3, cargo 1.97.0, Swift-SQLite 1.7.0.

| Check | Result |
|---|---|
| `cargo test --locked --workspace` | all pass |
| `scripts/circlepost-ffi-bindings.sh --check` | up to date |
| `scripts/circlepost-ffi-swift-smoke.sh` | all pass; the 11 interop tests are skipped there |
| root `swift build` (Linux, no XCFramework) | builds, no products |
| `kotlin/gradlew test` | 76 passed |
| interop, Swift client, Node harness (`circlepost-cloudflare` `6381a5d`) | 10/10, 335 requests |
| interop, Swift client, Swift server (`circlepost-server` `5daaec4`) | 10/10, 334 requests; one is the activation 401 race of SDK-D21 §3.8 |
| interop, Kotlin client, each server | 3/3, 64 requests; the two tables are identical |
| macOS, iOS | see §1; not part of this Linux run |
| Android | not run |

The Kotlin baseline table, the same for both servers:

```text
   1  200 GET /v1/capabilities
   2  200 GET /v1/circles/{id}/head
  30  200 GET /v1/circles/{id}/messages?after=N
   1  200 POST /v1/circles/{id}/leave
   1  200 POST /v1/circles/{id}/members/{id}/authorization-key-rotations/{id}/confirm
   2  200 POST /v1/circles/{id}/messages?atHead=N
   5  200 POST /v1/formations/{id}/activation
   9  201 POST /v1/circles/{id}/messages?atHead=N
   1  201 PUT /v1/circles/{id}/members/{id}/authorization-key-rotations/{id}
   3  201 PUT /v1/formations/{id}
   4  202 POST /v1/formations/{id}/activation
   3  401 GET /v1/circles/{id}/head circlepost.authentication_failed
   1  403 GET /v1/circles/{id}/head circlepost.authorization_key_inactive
   1  409 POST /v1/circles/{id}/messages?atHead=N circlepost.head_changed
total 64
```

This is local evidence only. No conformance claim follows from it.
