# Circle Kotlin SDK

This is the Kotlin port of the Circle SDK, for the JVM and Android. Its decisions and evidence are in [SDK-D10](../docs/decisions/SDK-D10-s12-kotlin-sdk.md). It makes no conformance claim.

| Module | Package | Contents |
|---|---|---|
| `circle-sdk` | `org.circle.sdk` | CirclePost layer: `Octets`, canonical base64url, identifiers and decimals, the strict JSON parser and JCS, the RFC 9421 Ed25519 `RequestSigner`, the 13 `CirclePostOperation`s (Core, Push and the optional `issueAdmissionTokens`), the generated `WireContract`, `ResponseValidator`, strict models, `CirclePostClient`, and `OkHttpTransport` (never retries or redirects by itself) |
| `circle-mls` | `org.circle.mls`, `org.circlepost.ffi` | UniFFI Kotlin bindings of `libcirclepost_ffi` (namespaces `circlepost_mls` and `circlepost_ffi`, [SDK-D21](../docs/decisions/SDK-D21-s16b-circlepost-ffi.md); generated in `rust/circlepost-ffi/bindings/kotlin`), loaded over JNA |
| `circle-core` | `org.circle.core` | `CircleSession` (Append, paged Pull, exact resend, self-update, Leave, key rotation) and `FormationProviderDriver` |

Edition: CirclePost `0.1.0-draft.23` (frozen baseline F2), exact equality at discovery. Under E04 the Provider assigns the CircleID: `provisionCircle`, `confirmActivation` and `abortFormation` take the client's `FormationId` and go to `/v1/formations/{formationID}`; every other operation takes the Provider-assigned `CircleId` under `/v1/circles/{circleID}`. The circlepost-mls core pins the CircleID from its first validated provider status (`FormationStatus.circleId`, `null` before) and treats a different later value as a conflict; open the session with `CircleSession.forFormation`. The optional client admission profile (CP-CA-001) is implemented for enrollment tokens ([SDK-D15](../docs/decisions/SDK-D15-client-admission.md), PROPOSED). `org.circle.core.AdmissionWallet` keeps tokens per profile directory and origin. `FormationProviderDriver(admission = …)` sends a bound token with provision and, if required, with activation. `CirclePostClient.issueAdmissionTokens` is the unauthenticated issuance call.

Toolchain: Gradle 9.9.4 (pinned wrapper with checksum), Kotlin 2.5.0, bytecode for JVM 17. Dependencies: Bouncy Castle `bcprov-jdk18on` 1.87, OkHttp 5.5.1, kotlinx-coroutines 1.11.0, JNA 5.19.1.

## Test

```bash
cargo build --lib --manifest-path rust/Cargo.toml -p circlepost-ffi
```

```bash
kotlin/gradlew --project-dir kotlin test
```

- The `circle-mls` and `circle-core` tests load `libcirclepost_ffi` from `rust/target/debug`. Set `CIRCLE_MLS_LIB_DIR` to load it from another directory.
- The `circle-sdk` tests read the specification fixtures from `Tests/CircleSDKTests/Fixtures`, the same files as the Swift tests.

Interop against a local provider, with one provider per test:

```bash
CIRCLE_INTEROP_CLIENT=kotlin scripts/circle-s04-interop.sh ../CirclePost-Spec
```

The provider defaults to the Node harness. Set `CIRCLE_INTEROP_PROVIDER=swift` to use the Swift provider instead.

## Regenerate

```bash
scripts/circlepost-ffi-bindings.sh
```

```bash
python3 scripts/generate-wire-contract.py <path/to/wire-contract.json>
```

Both scripts write the Swift and the Kotlin files together. CI fails if the committed bindings drift, and the Swift and Kotlin tests both compare the wire contract with the fixture.

## Not yet

- Android: `jniLibs`, an Android key store, and a device or emulator run. These come in S14.
- The `CircleMember` and `CircleStorage` facade.
- The clock and gap-closing interop tests.
