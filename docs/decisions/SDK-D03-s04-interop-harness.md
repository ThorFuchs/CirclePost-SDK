# SDK-D03 — S04 interop against the CDA repository's local provider harness

**Status:** ACCEPTED (owner decision 2026-12-10: "CDA-Harness").
**Date:** 2026-12-10
**Specification:** CDA-0001, CDA-AP-001, CDA-FP-001 §6 and CDA-MLS-001 of the frozen baseline F1 (tag `cda-f1`).

## Decision

1. S04 (two-endpoint Core/Pull interop) runs against the candidate reference components of the Circle-Delivery-API repository, not against a provider written in this repository.
   - These are `NamespaceAdmission` and `DeliveryStore` in `providers/cloudflare/src`, unchanged.
   - A loopback-only research harness serves them: `providers/cloudflare/research/s04-local-provider`, CDA commit `c49b16c`.
   - The SDK and the harness are separate implementations of the same specification.
2. The harness stands in for the TLS edge. It listens on plain HTTP on `127.0.0.1`, and its verifier view is the configured external origin (`https://provider.example:8443`).
   - To reach it, the SDK gets one narrow transport option: `URLSessionTransport(loopbackPort:)`.
   - Every request stays signed for the pinned https origin. Only scheme and authority are replaced, and only to `127.0.0.1` or `localhost`.
   - `ProviderOrigin` still admits https origins only.
3. Core/Pull in Swift is the new product `CircleCore` (`CircleSession`). The circle-mls core prepares and integrates records; the session only transports.
   - **Pull is authoritative.** A record counts as accepted only once its exact own echo has been integrated.
   - **No retargeting.** A pending record is never prepared again with different bytes, MessageID or atHead.
   - **Exact resend.** After an unknown outcome (transport failure, 503, 429), `resumePending()` sends exactly the same request again, with a fresh HTTP proof (CDA-AP-001 §9, AC-03).
   - **Head changed.** A `409 cda.head_changed` is resolved by Pull. The winner's entry voids the own record, which returns `notAccepted`. Re-preparing for the same intent is the app's choice.
4. Findings in the candidate components or the specification become erratum proposals in the CDA repository, never silent edits there or workarounds here.

## Why

- **Independent implementations.** Testing the SDK against a provider written to the same reading of the specification would mostly test that reading. The CDA candidate components were written separately and already carry their own design evidence.
- **No new runtime.** Node's built-in SQLite and a minimal Durable Object storage shim run the components unchanged. The only addition is the pinned `@noble/curves` 2.4.0 that the components already use. Hosting in workerd/Miniflare is possible later.
- **CI boundary.** The SDK's CI cannot check out the private CDA repository, so the interop test skips itself without the harness. The same flows run in CI against the in-process fake provider (`CircleSessionTests`). The interop run is reproducible locally with one script.

## Evidence (S04, 2026-12-10, Linux x86_64)

Toolchain: Swift 6.4.3, Node v22.23.5, circle-mls with OpenMLS 0.9.2.

Command: `scripts/circle-s04-interop.sh /path/to/Circle-Delivery-API` (CDA `c49b16c`). The script stages the harness, starts it, runs `CircleInteropTests` and prints every request the harness answered. Result: 2 of 2 tests pass.

`testTwoEndpointsFormActivateAndExchangeOverTheLocalProvider` covers:
- two endpoints with separate file databases, paired and finalized locally and offline;
- activation through `FormationProviderDriver`: provision 201; creator 202 pending; invitee 200 active; creator 200 active; formation keys erased on both;
- head 0 and active;
- Append and Fetch in both directions;
- a self-update Commit, with both endpoints at epoch 2;
- a send in epoch 2;
- a stale record at head 4 after the other endpoint took slot 5: `409 cda.head_changed`, resolved by Pull to `notAccepted`;
- a stored Append whose reply is discarded: the exact retry gets 200 with the identical receipt, `resumePending()` accepts it at 6 and the peer integrates it once;
- provider head 6, both cursors 6, nothing pending or blocked.

`testTheProviderRefusesAForeignMemberAndAnUnknownCircle` covers:
- `401 cda.authentication_failed` before provisioning;
- `401` for a member who is not on the roster, after provisioning.

The harness answered these 37 requests:

| Count | Status | Request |
|---|---|---|
| 1 | 200 | GET /v1/capabilities |
| 2 | 201 | PUT /v1/circles/{id} |
| 2 | 202 | POST /v1/circles/{id}/activation |
| 2 | 200 | POST /v1/circles/{id}/activation |
| 6 | 201 | POST /v1/circles/{id}/messages?atHead=N |
| 2 | 200 | POST /v1/circles/{id}/messages?atHead=N (exact replays) |
| 1 | 409 | POST /v1/circles/{id}/messages?atHead=N `cda.head_changed` |
| 17 | 200 | GET /v1/circles/{id}/messages?after=N |
| 2 | 200 | GET /v1/circles/{id}/head |
| 2 | 401 | GET /v1/circles/{id}/head `cda.authentication_failed` |

The candidate components and the SDK agreed on every exchange, so no erratum is proposed.

CI coverage without the harness:
- `CircleSessionTests` runs against the in-process fake provider. It covers paged Pull (2 rows per page), own-echo acceptance, a 503 that leaves the record pending, refusal of a second record while one is pending, a byte-exact resend, a lost slot, and a self-update followed by traffic in epoch 2.
- `URLSessionTransportTests` checks the loopback rewrite and its host restriction.
- The smoke package passes 8 of 8 tests on Linux, with the 2 interop tests skipped.

## Not covered yet (NOT_RUN)

- Leave and closure (`mark_closed`, final head, leave receipts), key rotation, and formation abort over HTTP.
- Retention expiry and `cda.cursor_expired` gaps, rate limits and capacity, and 3–8 members.
- A restart of the harness or of an endpoint mid-run.
- workerd/Miniflare hosting, a real TLS edge, any Cloudflare deployment, and the provider conformance catalogue.
- Interop in CI, which the private repository boundary prevents.
- macOS/iOS runs of `CircleCore` (the XCFramework must be rebuilt), iPhone runs, and independent review.

## Consequences

- `CircleSDK` gains `URLSessionTransport(loopbackPort:host:)`.
- New products on the Mac (with the XCFramework): `CircleCore` and `CircleFormation`.
- The smoke package builds `CircleSDK`, `CircleFormation` and `CircleCore` from the package sources so that the same tests run on Linux.
