# CirclePost Kotlin SDK

The Kotlin SDK for the JVM and Android, over the Rust core ([SDK-D22](../docs/decisions/SDK-D22-s17-kotlin-on-the-core.md)). It makes no conformance claim.

| Module | Package | Contents |
|---|---|---|
| `circlepost` | `org.circlepost` | `CirclePostClient`, `CircleSession` (Append, paged Pull, exact resend, self-update, Leave, key rotation), `CircleMember` (session plus key lifecycle), `CircleStorage`, `FormationDeliveryDriver`, `AdmissionWallet`, `AuthorizationKey` (Ed25519), `OkHttpTransport` (never retries or redirects by itself), and the identifiers and strict JSON/JCS |
| `circlepost-ffi` | `org.circlepost.mls`, `org.circlepost.ffi` | UniFFI Kotlin bindings of `libcirclepost_ffi` (generated in `rust/circlepost-ffi/bindings/kotlin`), loaded over JNA |
| `circlepost-chat` | `org.circlepost.chat` | Demo chat logic, the counterpart of `Sources/CircleChatKit`: formation with QR and code pairing, a carrier for the local network (DNS-SD and TCP), message store in files, chat. Pure JVM |
| `circlepost-android` | `org.circlepost.android` | Android library (Android 10 and later, arm64-v8a and x86_64): the native libraries, `AndroidKeystoreAuthorizationKeyStore`, `AndroidCircleStorage`. Part of the build only with an Android SDK (`ANDROID_HOME`) |
| `circlepost-natives` | | `libcirclepost_ffi` for Linux, macOS and Windows in a jar, for apps on a computer. The workflow *Packages* fills it ([SDK-D28](../docs/decisions/SDK-D28-kotlin-rust-and-command-line-downloads.md)) |

The core prepares and checks every request and answer and decides what a session does next. Kotlin sends each prepared request once and signs with a key that never enters Rust memory.

Edition: CirclePost `0.1.0-draft.23` (frozen baseline F2), exact equality at discovery. Under E04 the Provider assigns the CircleID: `provisionCircle`, `confirmActivation` and `abortFormation` take the client's `FormationId` and go to `/v1/formations/{formationID}`; every other operation takes the Provider-assigned `CircleId` under `/v1/circles/{circleID}`. The circlepost-mls core pins the CircleID from its first validated provider status (`FormationStatus.circleId`, `null` before) and treats a different later value as a conflict; open the session with `CircleSession.forFormation`. The optional client admission profile (CP-CA-001) is implemented for enrollment tokens ([SDK-D15](../docs/decisions/SDK-D15-client-admission.md), PROPOSED). `AdmissionWallet` keeps tokens per profile directory and origin. `FormationDeliveryDriver(admission = …)` sends a bound token with provision and, if required, with activation. `CirclePostClient.issueAdmissionTokens` is the unauthenticated issuance call.

Toolchain: Gradle 9.9.4 (pinned wrapper with checksum), Kotlin 2.5.0, bytecode for JVM 17. Dependencies: Bouncy Castle `bcprov-jdk18on` 1.87, OkHttp 5.5.1, kotlinx-coroutines 1.11.0, JNA 5.19.1.

## Test

```bash
cargo build --lib --manifest-path rust/Cargo.toml -p circlepost-ffi
cargo build --bins --examples --manifest-path rust/Cargo.toml -p circlepost-cli -p circlepost-lan  # for circlepost-chat
```

```bash
kotlin/gradlew --project-dir kotlin test
```

- The tests load `libcirclepost_ffi` from `rust/target/debug`. Set `CIRCLEPOST_FFI_LIB_DIR` to load it from another directory.
- The `circlepost` tests read the specification fixtures from `Tests/Fixtures`, the same files as the Swift tests.

Interop against a local provider, with one provider per test:

```bash
CIRCLE_INTEROP_CLIENT=kotlin scripts/circle-s04-interop.sh ../CirclePost-Cloudflare
```

The provider defaults to the Node harness. Set `CIRCLE_INTEROP_PROVIDER=swift` and pass a CirclePost-Server checkout to use the Swift provider instead.

## Regenerate

```bash
scripts/circlepost-ffi-bindings.sh
```

The script writes the Swift and the Kotlin bindings together. CI fails if the committed bindings drift.

## Android

```bash
ANDROID_NDK_HOME=… scripts/build-android-libs.sh
```

```bash
kotlin/gradlew --project-dir kotlin :circlepost-android:api29DebugAndroidTest
```

- The first command needs NDK 28 or later and writes `build/android/jniLibs`. The second one needs `ANDROID_HOME` and KVM; Gradle downloads and starts the emulator itself.
- Engine calls block on storage and MLS work. Call them from a background dispatcher.
- State and keys are under `noBackupFilesDir`. Do not move them into a backup.

## Packages

`publishAllPublicationsToReleaseRepository` writes a Maven repository to `build/maven`, and `scripts/kotlin-consumer-check.sh build/maven` tries it in new apps. `circlepost-natives` takes the libraries from `build/natives`, one directory for each system as JNA names it, such as `linux-x86-64`.

## Not yet

- Nothing on Maven Central, and no run on a real Android device.
