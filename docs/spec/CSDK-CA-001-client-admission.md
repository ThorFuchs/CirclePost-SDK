# CSDK-CA-001 — Client admission and envelope credentials in the SDK

**Status:** PROPOSED (2026-12-11). CDA errata E03 and E04 are incorporated in CirclePost edition 0.1.0-draft.23, where CP-CA-001 is a candidate optional profile. Not in force until the owner approves this text.
**Scope:** Circle SDK (Swift, Kotlin, Rust core) and the apps built on it. This document is the client side of the draft CirclePost profile CP-CA-001 (`CirclePost-Spec/spec/profiles/CP-CA-001-client-admission.md`) and of the non-normative envelope blueprint CP-02B.
**Related:** CDA-D15 (rationale and measurements), CSDK-LP-001 (local profiles).

The keywords MUST, MUST NOT, SHOULD and MAY are used as in RFC 2119 and RFC 8174.

## 1. Purpose

Some providers create Circles only for admitted client software (CP-CA-001). Others sit behind an access envelope such as Cloudflare Access, a proxy or mTLS (CP-02B). This document defines how the SDK:

1. obtains and spends admission tokens;
2. produces attestation evidence on each platform;
3. carries envelope credentials;
4. keeps all of this from linking local profiles or Circles.

## 2. Discovery and pinning

- **CA-1:** The SDK validates `clientAdmission` exactly as CP-CA-001 §2 and CP-0001 Appendix G.3 (as amended by E03) define. It treats the object as part of the offer pinned for that origin. An unknown attester name, more than two issuer keys, or `clientAdmission` without `client-admission` in `supportedOptionalFeatures` makes the provider incompatible.
- **CA-2:** If the provider requires admission and the app has configured no attester the provider accepts, the SDK reports `admissionUnavailable` before any formation step that would reach the provider. The app can then tell the user early, instead of failing at provisioning.

## 3. Token wallet

- **CA-3:** Tokens are stored per (local profile, pinned origin, `tokenKeyID`), in the profile's directory (CSDK-LP-001). They are never shared across profiles.
- **CA-4:** Blinding, finalization and verification follow RFC 9474 and RFC 9578, token type 2. They are implemented once in the Rust core and exposed through UniFFI to Swift and Kotlin. The `blind-rsa-signatures` crate is to be evaluated against RFC 9474 test vectors. The Swift development provider can use swift-crypto `_CryptoExtras` `_RSA.BlindSigning` on the issuer side. A finalized token that does not verify against the advertised key is discarded and reported.
- **CA-5:** Refill rules:
  - refill when fewer than two tokens are left and the profile is about to form or join a Circle;
  - request at most `maxTokensPerRequest`;
  - respect `429` Retry-After;
  - never refill in the background on a timer.

  Background refills at regular times would make issuance a usage signal.
- **CA-6:** Before the first `PUT /v1/formations/{formationID}` of a formation attempt, the SDK takes one token out of the wallet and stores it durably with that attempt's formation record. Every retry of the same provision sends the same token. The token is deleted only once the outcome is known. A lost token is never replaced automatically within the same attempt.
- **CA-7:** The same rule applies to activation when `required` contains `activation`: one token per Membership, bound to its activation record.
- **CA-8:** On `403 circlepost.admission_required`, the SDK discards that token and retries once with a fresh token, only if the provision has certainly not been reserved (a definite 403, not an uncertain outcome). A second 403 is reported as `admissionRejected`.

## 4. Attesters

```
protocol AdmissionAttester {          // Kotlin: interface; Rust core: trait for test doubles
  var name: String { get }            // "apple-app-attest" | "android-key-attestation" | "enrollment-token"
  func evidence(requestDigest: [UInt8], profile: ProfileID, origin: Origin) async throws -> Evidence
}
```

The SDK computes `requestDigest` (CP-CA-001 §4.1) and the attester only produces evidence for it. Where the platform allows, an attester keeps one credential per (profile, origin), so that issuance cannot link profiles (CA-001 §6.3).

- **CA-9 `apple-app-attest`** (iOS 18+, and macOS where `DCAppAttestService.isSupported`):
  - the first time: `generateKey`, then `attestKey(keyId, clientDataHash: requestDigest)`;
  - for later refills: `generateAssertion(keyId, clientDataHash: requestDigest)`.
  - The `keyId` is stored in the profile's key namespace.
  - If the key is invalidated (reinstall, `DCError.invalidKey`), generate a new key and attest again.
  - Not available in the simulator. Tests use a test double of the protocol.
- **CA-10 `android-key-attestation`** (Kotlin):
  - the first time: a P-256 key in the Android Keystore, generated with `setAttestationChallenge(requestDigest)`, StrongBox if available; send the certificate chain;
  - for later refills: an ECDSA signature over `requestDigest` with the same key.
  - The key alias contains the ProfileID hash, never the ProfileID itself (CSDK-LP-001 LP-1).
- **CA-11 `enrollment-token`** (every platform, the default for Linux and the TUI):
  - the app or the user provides the token (configuration file, environment, CLI argument, or pasted text);
  - it is stored in the profile's secret store (0600 file or Keychain).
  - The SDK never logs it and never puts it into telemetry.
- **CA-12:** An app may register several attesters. The SDK picks the first one that is both registered and advertised by the provider.

## 5. Envelope credentials (CP-02B)

- **CA-13:** `EnvelopeCredentials` is a hook the app provides per pinned origin. It returns additional header fields, or a TLS client identity, and the SDK applies it to every request to that origin: discovery, CirclePost routes, admission issuance.
- **CA-14:** The SDK refuses envelope header names `Authorization`, `Cookie`, `Content-*`, `Signature`, `Signature-Input`, `CirclePost-*` and `Host`, and any field that already occurs in the request. Cookies stay disabled (`URLSessionConfiguration.ephemeral`, `httpShouldSetCookies = false`; OkHttp without a cookie jar).
- **CA-15:** A 401 or 403 without the CirclePost challenge (`WWW-Authenticate: CirclePost-Signature realm="circlepost-v1"`) or without a CirclePost Problem body is reported as `envelopeRejected`. It is never interpreted as a CirclePost result and never triggers CirclePost retry logic.
- **CA-16:** Envelope credentials are kept per local profile, like every other secret (CSDK-LP-001).

## 6. Implementation status

Implemented on Linux, recorded in [SDK-D15](../decisions/SDK-D15-client-admission.md) (PROPOSED). This changes nothing in the text above.
- Rust token core with the RFC 9474 and RFC 9578 vectors.
- Swift and Kotlin `AdmissionWallet`, `EnrollmentTokenAttester` and the driver rules CA-5 to CA-8 (CA-2, CA-3, CA-11, CA-12).
- Issuance and redemption in CirclePost-Server and in the Node harness of CirclePost-Cloudflare (provision only there).
- Interop on Linux with enrollment tokens.

Not claimed (open in S14b):
- App Attest on a physical iPhone (CA-9).
- Key Attestation on an Android device or emulator, with the emulator's limits recorded (CA-10).
- Envelope credentials (CA-13 to CA-16).
- The `admissionUnavailable` report in apps (CircleChatKit does not pass a wallet yet).
