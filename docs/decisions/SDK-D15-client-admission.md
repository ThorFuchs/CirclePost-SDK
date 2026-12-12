# SDK-D15 — Client admission in the SDK (CP-CA-001, enrollment tokens)

**Status:** PROPOSED (2026-12-12). This record implements [CSDK-CA-001](../spec/CSDK-CA-001-client-admission.md). That document is itself PROPOSED and not in force until the owner approves it. CP-CA-001 is a candidate optional profile of CirclePost `0.1.0-draft.23`.
**Scope:** Rust core (`circle-mls`), the Swift SDK (`CircleSDK`, `CircleFormation`), the Kotlin SDK (`circle-sdk`, `circle-core`) and the interop runner.

## Decisions

1. **Token cryptography lives once, in the Rust core** (CA-4). The `admission` module uses `blind-rsa-signatures =0.19.0` (`default-features = false`) for RFC 9474 RSABSSA-SHA384-PSS-Deterministic and RFC 9578 token type 2. It exposes these operations through UniFFI:
   - `admission_token_challenge`, `admission_token_key_id`;
   - `admission_blind`, `admission_finalize`, `admission_verify_token`;
   - `admission_token_header`, `admission_request_digest`;
   - `admission_issuance_body`, `admission_parse_issuance_response`.

   The client performs only public-key operations and unblinding. It performs no private-key operation, so the RSA Marvin timing issue does not apply to it.

   Checks: RFC 9474 A.3 and all five RFC 9578 A.2 vectors.
2. **Wire layer.**
   - `issueAdmissionTokens` (`POST /v1/admission/tokens`) is an unauthenticated operation in both clients, like discovery. It sends JSON and no CirclePost proof.
   - `provisionCircle` and `confirmActivation` take an optional `admissionToken`. It is sent as `CirclePost-Admission-Token`, outside the signature. The client rejects any value that is not a 472-character canonical base64url type-2 token.
   - The Kotlin `ClientAdmissionCapability` now checks `tokenKeyID = SHA-256(publicKey)`, as Swift already did.
3. **`AdmissionWallet`, one per (local profile, pinned origin)** (CA-3). It lives in `CircleFormation` and in `org.circle.core`.
   - **Storage.** It writes one owner-only file in the profile directory, `admission-<host>[_<port>].json`, by atomic replace. Tokens are keyed by tokenKeyID.
   - **Refill (CA-5).** The wallet asks for tokens only when a formation step needs one and fewer than two are left. It then asks for `min(maxTokensPerRequest, 64)` tokens with the longest-valid advertised key. It never refills on a timer.
   - **Rate limits.** A `429` stores `Retry-After`. The wallet then spends any tokens it still holds; an empty wallet reports `rateLimited(notBefore)`.
   - **Bad tokens.** Tokens that do not verify are discarded and reported (CA-4).
4. **Binding.** `AdmissionBinding` has two keys: `provision/<formationID>` and `activation/<formationID>/<memberID>`.
   - The first send of a request takes one token and stores it with the binding (CA-6, CA-7). Every retry of that request sends the same token. A `503` or an unknown outcome keeps the binding.
   - **After a 2xx answer** the token is deleted and the binding is marked admitted. Later sends of the same request carry no token, because the provider answers an identical retry without evaluating a token (CirclePost-Server and the Node harness both do). Without this rule, the creator's re-provision after `202 pending` would spend a fresh token every time.
   - **Cleanup.** `forget(formationID)` drops the records of a formation that has ended.
5. **Driver (CA-8).** `FormationProviderDriver` takes an optional wallet.
   - **First 403.** On a definite `403 circlepost.admission_required` the driver discards the token and sends once more with a fresh one, within the same `send`.
   - **Second 403.** It is handed to the core unchanged. The core pauses (401/403/404 need explicit reconciliation); the SDK calls this situation `admissionRejected`.
   - **No token available.** If the wallet cannot supply a token, the driver does not send. It throws `rateLimited`, `noIssuerKey` or `invalidIssuance` to the app. The core has already counted the request as possibly exposed.
6. **Attesters.**
   - Implemented: `AdmissionAttester` (Swift protocol, Kotlin interface) and `EnrollmentTokenAttester` (CA-11).
   - Enrollment token rules: the token is exactly 32 bytes, from raw bytes or pasted base64url. `description`/`toString` is redacted. The app keeps the token in the profile's secret store.
   - Attester choice: the first registered attester that the provider advertises (CA-12). If none is advertised, the wallet constructor fails with `admissionUnavailable` (CA-2).
   - Not yet implemented: App Attest (CA-9) and Android Key Attestation (CA-10).
7. **Interop runner.** `CIRCLE_INTEROP_ADMISSION=provision|provision,activation`:
   - generates a fresh RSA 2048 issuer key (openssl) and one enrollment token;
   - starts the provider with `--admission`;
   - runs only the admission interop tests (`AdmissionInteropTests`, Kotlin `AdmissionInteropTest`).

   Without the variable those tests are left out. The Node harness accepts `provision` only (see CirclePost-Cloudflare README: activation redemption needs a per-origin spent set inside each Circle object's transaction).

## Evidence (Linux x86_64, 2026-12-12)

| Check | Result |
|---|---|
| `cargo test --locked`, `cargo clippy -D warnings` (cargo 1.97.0; commit e01556c) | all pass: 5 admission tests (RFC 9474 A.3, RFC 9578 A.2 ×5, CirclePost challenge/digest/body, wallet round trip, key strictness), the other suites unchanged; clippy clean |
| `swift test` (Swift 6.4.3) | 54/54 |
| `scripts/circle-mls-swift-smoke.sh` | all pass. Formation tests 17: 2 new wallet tests and 2 new driver tests (503 keeps the token, admitted retries carry none, one refusal leads to one fresh token, two refusals pause the core). The interop tests are skipped there. |
| Kotlin `gradlew test` (Gradle 9.9.4, JDK 21.0.13) | 74/74: 62 SDK, 6 MLS smoke, 6 core including 3 admission tests |
| Interop, Swift client, CirclePost-Server `5daaec4`, `provision,activation` | 1/1, 13 requests: 2 issuances, 1 rejected issuance (`admission_rejected`), 1 refused provision without a token (`admission_required`), 1 admitted provision, 3 admitted activations |
| Interop, Swift client, Node harness (CirclePost-Cloudflare `6381a5d`, Node 22.23.5), `provision` | 1/1, 12 requests |
| Interop, Kotlin client, Swift server `provision,activation` / Node harness `provision` | 1/1 and 1/1 |
| Regression without admission: Swift client and Swift server; Kotlin client and Node harness | 10/10 (335 requests) and 3/3 (64 requests) |

Not run: macOS, the iOS simulator and devices, the XCFramework build, App Attest, Android Key Attestation, envelope credentials (CA-13 to CA-16). This is local evidence only; it is not CirclePost conformance, and CP-CA-001 §9 stays NOT_RUN.

## Open points

- The issuer's `issuedAt` window answer (`403 admission_rejected`) is the providers' interpretation. CP-CA-001 names no code for it.
- On the Cloudflare/Durable Object split, `required: ["provision","activation"]` is not implementable as written (see above). This needs a decision in the profile before it can leave candidate status.
- `CircleChatKit` does not yet pass a wallet to its driver. Apps that use the chat kit against an admission provider need that wiring (and CA-2 reporting in the UI).
