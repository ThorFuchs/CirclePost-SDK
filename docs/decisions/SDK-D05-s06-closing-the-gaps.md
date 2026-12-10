# SDK-D05 — S06: closing the NOT_RUN gaps of S03–S05 over HTTP

**Status:** ACCEPTED (owner decision 2026-12-10: "Lücken schließen").
**Date:** 2026-12-10
**Specification:** CDA-FP-001 §6, CDA-KL-001, CDA-AP-001 rate limits and CDA-0001 roster bounds of the frozen baseline F1 (tag `cda-f1`).

## Decision

1. **One harness per test.** `scripts/circle-s04-interop.sh` starts a fresh harness (own storage, own test clock, own control listener) for every interop test, no longer one per class.
   - Any test may now move the clock.
   - Arguments filter by substring of `Class/testMethod`.
2. **Expired rotation.** Resuming a rotation whose pending registration expired (3600 s) ends with `CircleSessionError.rotationExpired(newKeyID:)`.
   - Phase 1 for a retained key that the provider already knows gets `409 cda.authorization_key_rotation_conflict`. The session then lets the confirmation decide; `410 cda.authorization_key_rotation_expired` maps to the new error.
   - The old key stays active. The expired key is spent: the app rotates to a fresh key.
3. **No new behaviour for rate limits.**
   - `429 cda.rate_limited` on a send already leaves the exact record pending with the provider's `Retry-After` (S04).
   - Pull surfaces the 429 as `CDAError.problem`. The app waits `Retry-After` and pulls again.
4. **Waits on the test clock.** The test-only `Harness.fastDriver` lets the formation driver's waits advance the harness clock instead of sleeping. Nothing changes in the SDK.

## Evidence (S06, 2026-12-10, Linux x86_64)

Toolchain: Swift 6.4.3, Node v22.23.5, OpenMLS 0.9.2. CDA harness at `028554f`.

Command: `scripts/circle-s04-interop.sh /path/to/Circle-Delivery-API`. Result: 8 of 8 interop tests pass, one harness each, 273 requests.

The 4 new `GapClosingInteropTests`:
- **Formation abort.**
  - Provision 201; the creator's confirmation gets 202 pending.
  - `formationAbort(providerAbort: true)` makes the driver send `formation-abort` (200). The creator observes `aborted`, and keys and MLS state are erased.
  - The invitee's confirmation gets `410 cda.formation_aborted`, so it observes `aborted` and is never activated.
  - Core head gets `404 cda.resource_not_found` for both.
- **Rotation expiry.**
  - Phase 1 gets 201, then the clock moves 3600 s.
  - Resuming with the retained key gets 409 conflict, then `410 cda.authorization_key_rotation_expired`: `.rotationExpired`.
  - The old key still reads head 200. The expired key gets `403 cda.authorization_key_inactive`.
  - A fresh key rotates, and a send with it is accepted.
- **Rate limits.**
  - Exactly 60 head reads in a fresh minute (the F1 `dataRequestsPerMemberPerMinute`). The 61st gets `429 cda.rate_limited` with `Retry-After` 1…60.
  - Pull is refused with 429. A prepared record goes `.pending(reason: "cda.rate_limited", retryAfter:)` with the provider's value.
  - Meanwhile the same Member's control lane still registers a rotation (201).
  - Another Member's exact pending rotation retries: exactly 12 succeed (the F1 `controlRequestsPerMemberPerMinute`), the 13th gets 429. That Member's data lane is untouched.
  - After `Retry-After` on the clock, the same record is accepted at 1, and the peer integrates it once.
- **Eight members** (the F1 maximum).
  - Paired, bound and finalized offline. Activation over HTTP: 7 × 202, then 200 for all.
  - Every member sends; one self-update to epoch 2; a send in epoch 2.
  - All eight integrate everything (cursor 10, epoch 2).
  - One leaves (final head 10), and all drain, close and erase.

The tests of S04 and S05 still pass (4 of 4).

Provider-observed requests new in S06 beyond S04/S05:
- `200 formation-abort`;
- `410 activation cda.formation_aborted`;
- `409 rotation cda.authorization_key_rotation_conflict` and `410 confirm cda.authorization_key_rotation_expired`;
- `429 cda.rate_limited` on head, Fetch, Append and rotation;
- 8 × `201 PUT /v1/circles/{id}` in total over the run.

The candidate components and the SDK agreed on every exchange, so no erratum is proposed.

CI coverage without the harness: `testAResumedRotationWhoseKeyExpiredEndsWithRotationExpired` (fake provider). The smoke package passes 11 of 11 tests on Linux, with the 8 interop tests skipped.

## Not covered yet (NOT_RUN)

- Circle capacity (`cda.circle_capacity`, retained messages and bytes) and the daily new-Append budget (120 per Member per day).
- Key budget exhaustion (64 lifetime keys).
- Push.
- workerd/Miniflare hosting, a real TLS edge, any deployment, and the provider conformance catalogue.
- Interop in CI, which the private repository boundary prevents.
- iOS simulator and iPhone runs of `CircleCore`, and independent review.
