# SDK-D10 — S12: Kotlin SDK for the JVM and Android

**Status:** ACCEPTED for the JVM (tested on Linux, JDK 21, bytecode level 17). Android is the target of S14 and has not been run yet. No conformance claim.
**Date:** 2026-12-11 (owner plan: a Kotlin SDK in the same monorepo, for an Android demo chat and iOS ↔ Android exchange later)

## Decision

1. **One Gradle build, `kotlin/`, with three modules.**
   - It uses a pinned wrapper: Gradle 9.9.4, with the distribution SHA-256 in `gradle-wrapper.properties`.
   - Kotlin 2.5.0 compiles to JVM 17 bytecode, the level Android also accepts.
   - `explicitApi()` applies to the SDK modules.

   | Module | Role |
   |---|---|
   | `circle-sdk` | The CDA layer. A port of the Swift `CircleSDK` target: canonical base64url and identifiers, the strict JSON parser and JCS, the RFC 9421 signer, the 12 operations, the generated wire contract, `ResponseValidator`, the strict models, `CdaClient` and `OkHttpTransport`. |
   | `circle-mls` | The UniFFI Kotlin bindings of `rust/circle-mls` over JNA. |
   | `circle-core` | `CircleSession` (Core/Pull, leave, rotation) and `FormationProviderDriver`. A port of the Swift `CircleCore` and `CircleFormation` targets. |

2. **Same behaviour as Swift, checked with the same bytes.**
   - The `circle-sdk` tests read the specification fixtures straight from `Tests/CircleSDKTests/Fixtures`; nothing is copied.
   - The Swift tests are ported case by case.
   - `scripts/generate-wire-contract.py` now writes `WireContract.swift` and `WireContract.kt` from the same `wire-contract.json`. The Swift file did not change, and both test suites compare the table with the fixture.
3. **Ed25519 through Bouncy Castle's lightweight API (`bcprov-jdk18on` 1.87),** not JCA.
   - Android ships Ed25519 in JCA only from API 33.
   - JCA cannot derive a public key from a raw 32-octet private key.
   - Signatures are RFC 8032 deterministic. The Kotlin signer therefore reproduces the `Signature` header of the specification vector byte for byte, not only a valid signature.
4. **Transport over OkHttp 5.5.1, not `HttpURLConnection`.**
   - The JDK `HttpURLConnection` may resend a POST once on a stale keep-alive connection (`sun.net.http.retryPost`). That would replay a signed nonce, and the provider's `nonce_replayed` answer would hide a stored Append.
   - OkHttp runs with `retryOnConnectionFailure(false)`, no redirects, no cache, no cookies, no authenticator, and `Accept-Encoding: identity`.
   - The body limit is enforced while streaming.
   - A loopback variant (`OkHttpTransport.loopback(port)`) sends the exact origin-form target to `127.0.0.1` for local interop, as the Swift transport does.
5. **Numbers.**
   - Sequences, cursors and heads are `ULong` (decimal strings on the wire, up to 2^64−1). The fixture head 9007199254740993 stays exact.
   - JSON integers are `Long`, at most 2^53−1.
   - Byte strings in wire models are `Octets`, an immutable value type, so data classes compare by content.
6. **Bindings.**
   - `rust/circle-mls/uniffi.toml` sets the Kotlin package `org.circle.mls` and the library name `circle_mls`.
   - `scripts/circle-mls-bindings.sh` now generates and `--check`s both languages. The generated Swift bindings are unchanged.
   - The Kotlin bindings are committed under `rust/circle-mls/bindings/kotlin`, like the Swift ones.
   - Tests load `libcircle_mls` from `cargo build` through `jna.library.path`, or from `CIRCLE_MLS_LIB_DIR` if set. On Android the library will come from the app's `jniLibs` (S14).
7. **Interop.**
   - `CIRCLE_INTEROP_CLIENT=kotlin scripts/circle-s04-interop.sh <CDA>` runs the Kotlin interop tests. They are JUnit tag `interop`, Gradle task `:circle-core:interopTest`.
   - Each test gets a fresh provider, as the Swift tests do. The provider is Node, Swift or the monitor app, chosen with `CIRCLE_INTEROP_PROVIDER`.
   - The script prints one line per test, and a skipped test fails the run.
8. **CI.**
   - The `circle-mls` job checks both bindings.
   - It then runs `kotlin/gradlew test` against the library it has just built.

## Evidence (2026-12-11, Linux container, OpenJDK 21.0.13, Gradle 9.9.4, Kotlin 2.5.0)

- **`circle-sdk`: 57 tests pass.**
  - They cover encoding, the strict parser and JCS (including the JCS of `circle-provision.json` matching `circle-provision.jcs.json`), UTF-8 well-formedness against the JDK's strict decoder, models, capabilities negatives, the validator, the client and the wire contract.
  - The signature vector is reproduced exactly.
  - 10 transport tests run against a loopback JDK HTTP server:
    - redirect not followed;
    - declared and streamed oversize refused;
    - no cookies;
    - a 401 challenge is delivered, not handled;
    - a bodyless POST has no `Content-Type`;
    - the loopback rewrite.
- **`circle-mls`: 5 tests pass.** They port the Swift smoke test over JNA:
  - formation and message round trip;
  - errors cross the boundary;
  - state survives a reopen;
  - asynchronous pairing;
  - finalization to readiness and provider activation.
- **`circle-core`: 2 unit tests pass** (driver outcome mapping, and credential refusal without sending).
- **Interop: 3 of 3 against the Node provider and 3 of 3 against the Swift provider** (CDA `a7e4532`), 63 requests each. The provider-observed tables are identical (SHA-256 of the table text `e1b66a2d…ebf2`). The tests cover:
  - discovery;
  - activation (provision; 202, then 200 for the confirmations);
  - Append and Fetch both ways;
  - a self-update Commit to epoch 2;
  - a `head_changed` conflict resolved by Pull;
  - an exact Append replay (201, then 200, same receipt);
  - a key rotation, after which the old key gets 403 `authorization_key_inactive`;
  - Leave, with closure seen by the other member, and a send after closure refused;
  - `authentication_failed` before provisioning, and 401 for a foreign member;
  - three members across a provider restart.
- **Swift regression run (Swift client, Node provider), after the script change.**
  - The first run passed 8 of 9 tests. `testRateLimitsDeferTheExactRecordUntilTheWindowPasses` asserted the same `Retry-After` on two refusals, and the harness counts down in whole seconds, so it saw 58 instead of 59.
  - The test now accepts the same value or one second less. That test passed on its own three times (86 requests).
  - The full run then passed 9 of 9 with 314 requests. Compared with the earlier 313, there is one more `202 POST …/activation`: which confirmation completes the readiness set depends on timing. Every other row is identical.
- No Rust source changed, so the XCFramework from `2c9d72a` still applies. `uniffi.toml` affects only the Kotlin bindings.

## Not covered yet (NOT_RUN)

- Android: emulator or device, `jniLibs` for arm64-v8a and x86_64, the cleartext policy for loopback, and an Android key store (S14). `AuthorizationKeyStore` has only an in-memory implementation in Kotlin.
- Swift ↔ Kotlin endpoints in the same Circle (S14).
- The Kotlin port of `CircleMember` and `CircleStorage` (the app facade of S08), the clock and gap-closing interop tests, and the eight-member formation.
- macOS (arm64) runs of the Kotlin tests.
