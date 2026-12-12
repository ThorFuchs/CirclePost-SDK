# SDK-D17 — S15a: Rust workspace, `circlepost-mls` rename, `circlepost-core`

**Status:** DONE for Linux (2026-12-12). Not yet built for Apple or Android targets in this step; see §Open.
**Date:** 2026-12-12
**Baseline:** CirclePost `0.1.0-draft.23`, frozen baseline F2 (CP-E02 in force). This record changes no wire format, no CirclePost document and no CP-FP-001 transcript.
**Implements:** [SDK-D16](SDK-D16-rust-sdk-architecture.md) step S15a.

## Scope

S15a has three parts:

1. A Cargo workspace under `rust/`.
2. The rename of `circle-mls` to `circlepost-mls`.
3. The first crate of the new Rust SDK, `circlepost-core`. It is the sans-I/O CirclePost layer: wire types, strict JSON and JCS, RFC 9421 request signing, the response contract and typed calls for the 13 operations.

Formation, pairing, session, admission and profiles stay in `circlepost-mls`, Swift and Kotlin for now. They move into `circlepost-core` in S15b–S15d (SDK-D16 §Plan).

## 1. Workspace

- `rust/Cargo.toml` is the workspace:
  - members: `circlepost-mls`, `circlepost-core`;
  - resolver 2.
- One `rust/Cargo.lock` and one target directory, `rust/target`.
- `[profile.release.build-override] strip = false` moved from the crate to the workspace, because Cargo reads profiles only at the workspace root.
- The scripts honour `CARGO_TARGET_DIR` and otherwise use `rust/target`.
- CI job `circle-mls` is now `rust`. It runs these on the whole workspace with `--locked`, then the bindings check and the Swift smoke test:
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `cargo build --workspace`

## 2. Rename `circle-mls` → `circlepost-mls`

**Changed now:**

| Item | Before | After |
|---|---|---|
| Directory | `rust/circle-mls` | `rust/circlepost-mls` |
| Crate and library | `circle-mls`, `libcircle_mls` | `circlepost-mls`, `libcirclepost_mls` |
| UniFFI namespace, C header, module map | `circle_mls`, `circle_mlsFFI.h` | `circlepost_mls`, `circlepost_mlsFFI.h` |
| Generated Swift / Kotlin | `circle_mls.swift`, `circle_mls.kt` | `circlepost_mls.swift`, `circlepost_mls.kt` |
| Scripts | `circle-mls-bindings.sh`, `circle-mls-swift-smoke.sh` | `circlepost-mls-bindings.sh`, `circlepost-mls-swift-smoke.sh` |
| `Package.swift` | links `circle_mls` | links `circlepost_mls` |
| Kotlin Gradle | loads `libcircle_mls` from `rust/circle-mls/target` | loads `libcirclepost_mls` from `rust/target` |

**Kept until S16 (Swift) and S17 (Kotlin):**

| Item | Why it is kept |
|---|---|
| Swift target `CircleMLS` and XCFramework `CircleMLSFFI` | S16 replaces the Swift products with one product `CirclePost` (SDK-D16 decision 2); renaming them now would rename applications twice. |
| Kotlin Gradle module `circle-mls` and package `org.circle.mls` / `org.circle.*` | The same reason, for S17. UniFFI `package_name` stays `org.circle.mls`. |
| Environment variable `CIRCLE_MLS_LIB_DIR` | Used by applications' build scripts. It is renamed together with the Kotlin module. |
| SQLite file name `circle-mls.sqlite` (`CircleStorage`) | Existing installations keep their MLS state. A rename needs a migration, which S16 decides. |
| Mentions of `circle-mls` in fixture provenance and in D-records up to D16 | These are history and keep the name they had. |

**Consequence for the Apple build:**

- The XCFramework contains `circlepost_mlsFFI.h` and `libcirclepost_mls.a`.
- An XCFramework built before this change no longer matches `Package.swift`.
- It has to be rebuilt on the Mac with `scripts/build-xcframework.sh`, and the iOS app has to be reinstalled.

## 3. `circlepost-core`

### Design

- **Sans-I/O.** The crate:
  - opens no socket;
  - has no async runtime;
  - reads no clock: `now` is an argument;
  - draws no randomness of its own: callers pass an `Rng`, and `OsRng` is the production implementation.
- **Effect loop.** A call is prepared into an `HttpRequest`. The application's carrier sends it and returns an `HttpResponse` or a `TransportFailure`. `PreparedCall::complete` turns that into a typed `Reply` or a `CirclePostError`.
  - `effect.rs` holds the shape of the later state machines: `Effect::Send` / `Effect::WakeAt`, `Input::Response` / `Input::Tick`, `Exchanges`.
  - S15b's formation and session machines use these types.
- **Embedded wire contract.** `contract/wire-contract.json` is a byte-exact copy of the specification's `conformance/wire-contract.json` from tag `cp-f2`. A test checks its SHA-256.
  - Every operation's method, path, content type, response limit, status set and problem codes come from this file.
  - None of them is retyped in code.
- **Two JSON readers.**
  - The trusted contract is read with `serde_json`.
  - Every untrusted body is read by `json::JsonValue::parse`. It implements CP-0001 Appendix G:
    - no BOM;
    - RFC 3629 UTF-8;
    - no duplicate member names after unescaping;
    - integers up to 2^53−1 and no fractions or exponents;
    - depth 16;
    - at most 128 entries per container.
  - `canonical()` writes RFC 8785 JCS, with keys sorted by UTF-16 code units.
- **Signing.**
  - `AuthorizationSigner` is a trait, so the key can stay in a platform keystore.
  - `Ed25519AuthorizationKey` is the software implementation, using `ed25519-dalek` 2.2.0.
  - Signature base, components and parameters follow CP-0001 §RFC 9421:
    - components: `@method`, `@target-uri`, `circlepost-member-id`, `content-digest`, `content-type`, `circlepost-message-id`;
    - parameters: `created`, `expires`, `keyid`, `nonce`, `tag="circlepost-v1"`.
  - Every request sends `Cache-Control: no-store, no-cache`.
- **Response contract.** `ValidatedResponse` checks status, `Content-Type`, `Cache-Control`, size limit and the `Problem` shape against the contract before a body is decoded.
  - A body that fails is `UntrustedResponse`.
  - Status and code sets that the contract does not allow are `InconsistentResponse`.
  - `outcome_unknown()` marks the errors where a mutating request may have taken effect.
- **Typed models.** `model.rs` has the wire objects used by the 13 operations. Each is a `WireObject` that rejects unknown and missing members:
  - `Capabilities` and the pinned offer;
  - `CircleStatus`;
  - `LogHead`, `AppendReceipt`, `MessagePage`, `LeaveReceipt`;
  - `AuthorizationKeyRotationStatus`, `AdmissionTokenResponse`;
  - `Problem`.
- **Dependencies:**
  - `ed25519-dalek =2.2.0`, `sha2 0.10`, `base64 0.22`, `getrandom 0.2`, `zeroize 1`, `thiserror 2`, `serde_json 1`;
  - no `serde` derive, no HTTP crate, no async crate.

### Tests

There are 50 tests. They run against 13 fixtures copied from the specification at `8485e615e7e43f81e1795ee23f6714762dc179ef` (tag `cp-f2`); `tests/fixtures/README.md` pins their SHA-256 values.

| File | Tests | Covers |
|---|---|---|
| `tests/encoding.rs` | 14 | Contract digest and admission codes; fixture digests; Id16, MessageId, origin, UTC timestamps; strict-JSON rejections; JCS fixture and UTF-16 key order; no normalization of member names |
| `tests/signing.rs` | 5 | The RFC 9421 vector `http-signature-request.json`: same signature base and same Ed25519 signature bytes; Content-Digest; parameter bounds |
| `tests/response.rs` | 18 | Every decoded fixture; status, media type, cache, size and Problem checks; admission problems per operation; Retry-After |
| `tests/client.rs` | 13 | Request shape of each operation, bounds (`payload` 1..=65536, JSON ≤ 16384, `atHead`), admission-token header, page checks, the effect loop |

The Swift `CircleSDKTests` cases for encoding, response contract, models and client were ported where they apply to this layer.

## Implementation discovery: duplicate member names and Unicode normalization

CP-0001 Appendix G says: "no duplicate object member names after JSON unescaping, no normalization of strings".

- Names are therefore compared as Unicode scalar sequences.
- `"é"` (é) and `"é"` (e + combining acute) are two distinct members.

| Implementation | Behaviour |
|---|---|
| `circlepost-core` (Rust) | Compares the unescaped names as Rust `String`s, which is byte and scalar equality. Distinct names are kept; `{"é":1,"é":2}` is rejected. Test: `member_names_are_not_normalized`. |
| Swift strict parser (`CircleSDK/Encoding/JSON.swift`) | Keys are `[String: JSONValue]`, and Swift `String` equality is Unicode canonical equivalence. It rejects `{"é":1,"é":2}` as a duplicate, and would fold the two names if it did not. |
| Kotlin strict parser (`circle-sdk/.../Json.kt`) | Kotlin `String.equals` compares UTF-16 code units, so it behaves like Rust. Read from the code; no test added in this step. |

Assessment:

- No wire object in the F2 baseline has a member name outside ASCII, so no conforming message differs between the two.
- The difference only decides which non-conforming documents are rejected.
- Swift is stricter than the text and than Rust and Kotlin, not weaker, so this is no security gap.
- The specification text is unambiguous, so this is no erratum proposal.
- It is an SDK fix candidate. S16 removes it, because the Swift client then uses `circlepost-core`'s parser through `circlepost-ffi`.
- Until then it is recorded here and not patched in Swift.

## Verification (Linux container, 2026-12-12)

Toolchain: cargo 1.97.0 (c980f4866 2026-06-30), rustc 1.97.0 (2d8144b78 2026-07-07), Swift 6.4.3, Gradle wrapper of `kotlin/`.

| Check | Result |
|---|---|
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | clean |
| `cargo test --locked --workspace`: `circlepost-core` | 50 passed, 0 failed |
| `cargo test --locked --workspace`: `circlepost-mls` | 91 passed, 0 failed (8 unit; 5 admission, 20 facade, 8 finalization, 14 formation, 6 OpenMLS profile, 18 pairing, 12 provider) |
| `scripts/circlepost-mls-bindings.sh --check` | generated Swift and Kotlin bindings match |
| `kotlin/gradlew --offline test` | BUILD SUCCESSFUL |
| `scripts/circlepost-mls-swift-smoke.sh` | 38 passed, 0 failed, in three runs of 6, 17 and 15; 11 interop tests skipped (no local provider harness) |
| Root `swift test` | 54 passed, 0 failed (`CircleSDKTests`; needs no XCFramework on Linux) |

Not run in this step:

- the XCFramework build;
- iOS simulator or device;
- Android emulator;
- the interop harness against CirclePost-Server.

No conformance claim follows from these tests.

## Open

- **Owner, on the Mac:**
  - rebuild the XCFramework (`scripts/build-xcframework.sh`);
  - rebuild and reinstall the iOS app;
  - library and header names changed (§2).
- **S15b:** move formation (CP-FP-001) and pairing (CP-PC-001) out of `circlepost-mls` into `circlepost-core` as effect-loop state machines.
- **S16:** Swift on `circlepost-ffi`:
  - one product `CirclePost`;
  - decide the SQLite file name migration;
  - remove the Swift duplicate-name divergence above.
