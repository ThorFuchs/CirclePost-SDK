# SDK-D04 — S05 Circle lifecycle over HTTP

**Status:** ACCEPTED (continues SDK-D03; owner instruction 2026-12-10: "genauso weiterbauen").
**Date:** 2026-12-10
**Specification:** CDA-CL-001, CDA-KL-001 and CDA-MLS-001 of the frozen baseline F1 (tag `cda-f1`).

## Decision

1. **Leave is durable before it is sent.** The core has a new call, `begin_leave`. It persists a leave intent in the same SQLite database. From then on no record can be prepared, and `CircleStatus.leaving` reports the intent.
   - A pending record may still resolve through the log.
   - `CircleSession.leave()` writes the intent first. It then drains to the head and sends the Leave.
   - It closes the engine at the receipt's `finalHead`.
   - An unknown outcome returns `LeaveOutcome.pending`. Calling `leave()` again (same key, fresh proof) returns the provider's original receipt.
2. **Drain before leaving.** After its own Leave, a Member can do only one thing at the provider: replay its receipt. Everything else returns a generic 404. So `leave()` pulls to the head first.
   - Pull asks nothing of the provider once a closed Circle is drained to its final head.
   - Records stored between that read and the Leave cannot be read any more. Such a Circle is erased with `erase(abandon: true)`.
3. **Pull observes closure.** A page with `stateAtRead: closed` closes the engine at `headAtRead`, then Pull drains to it. This is idempotent: a different final head is an engine error.
   - Every send fails afterwards with `CircleSessionError.closed`, whether it is refused locally or by the provider's `410 cda.circle_closed`.
   - A record prepared before closure stays pending in the engine. The log can never resolve it, so it ends with `erase`.
4. **A retention gap blocks and never skips.** `cda.cursor_expired` with a floor beyond the next sequence calls the new core method `mark_gap`. It sets a sticky block (`retention_gap: sequences a..b expired before integration`) at the durable cursor.
   - Later Pulls do not fetch again.
   - Recovery is abandonment (`erase(abandon: true)`) or a new Circle.
5. **Key rotation is two phases from the session.** `rotateAuthorizationKey(to:retain:)` calls `retain(newKey)` before Phase 1. The app must store the key durably and securely there.
   - Phase 1 is signed by the old key; Phase 2 (`confirm`) by the new key. The call returns the new `MemberCredential`, and `with(credential:)` gives the session that uses it.
   - **Resume.** Repeat the call with the retained key. A pending rotation repeats exactly. If an earlier attempt already confirmed, Phase 1 meets `403 cda.authorization_key_inactive` for the retired old key and the confirmation replays the confirmed status.
   - Rotation is refused locally during a leave intent and after closure.
6. **Harness test control.** The CDA harness has a separate loopback control listener (`--control-port`). It is not part of the CDA surface.
   - `POST /clock` moves the harness clock forward. The SDK clients follow the same offset for signatures and MessageIDs.
   - `POST /restart` drops every provider execution and reopens storage from disk.
   - The clock never moves back, so the script starts a fresh harness for each test class.

## Evidence (S05, 2026-12-10, Linux x86_64)

Toolchain: Swift 6.4.3, Node v22.23.5, Rust stable with OpenMLS 0.9.2. CDA harness at `e03f0d1` (S04 harness plus its test control).

Command: `scripts/circle-s04-interop.sh /path/to/Circle-Delivery-API` (CDA `e03f0d1`). Result: 4 of 4 interop tests pass, with 104 requests answered by three fresh harnesses.

`LifecycleInteropTests.testThreeMembersRotateRestartAndCloseOverTheLocalProvider` covers:
- **Formation and activation.** Three members, each with its own file database, are paired and bound one after another, then finalized offline with routed transfers. They are activated over HTTP: provision 201, then 202, 202 and 200.
- **Core traffic.** Each member sends and everyone integrates every record.
- **Key rotation.**
  - Rotation by Cleo: Phase 1 201 and confirm 200.
  - The old key is refused with `403 cda.authorization_key_inactive`.
  - A resume with the retained key settles to the same credential: Phase 1 gets 403 and the confirm replays.
  - A send with the new key works.
  - A pending rotation by Anna repeats exactly (200). A second one gets `409 cda.authorization_key_rotation_pending`.
- **Restart.** The harness restarts between a stored Append and its reply. The exact record replays from disk with 200, and `resumePending()` accepts it.
- **Leave and closure.**
  - Ben's first Leave reply is discarded. `leave()` returns the identical receipt, the engine is closed and the leave intent is set.
  - Ben's send gets `.leaving`.
  - Anna's record prepared before closure gets `410 cda.circle_closed` and `.closed(finalHead)`.
  - Cleo's Pull observes closure (closedAt equal to the receipt's). Her send and rotation are refused locally, and the provider refuses rotation with `410 cda.circle_closed`.
  - The head reads closed at the final head. Cleo's own Leave after closure returns the same final head.
  - All three are drained and erased.

`ClockInteropTests.testRetentionGapBlocksTheLaggingMemberAndClosureExpires` covers:
- Anna sends three records. The clock moves R + 1 = 7 776 001 s.
- Ben's Pull gets `410 cda.cursor_expired` (floor 4) and blocks with cursor 0: `retention_gap: sequences 1..3`.
- The head reads 3 with floor 4. Ben's send is blocked, and a later Pull does not fetch.
- Anna still sends at 4. Ben abandons and erases. Anna leaves (final head 4) and erases.
- The clock moves R + 1 again. Both Members get `404 cda.resource_not_found` on head.

The S04 tests still pass (2 of 2).

The three harnesses answered these 104 requests:

| Count | Status | Request |
|---|---|---|
| 1 | 200 | GET /v1/capabilities |
| 4 | 201 | PUT /v1/circles/{id} |
| 5 | 202 | POST /v1/circles/{id}/activation |
| 7 | 200 | POST /v1/circles/{id}/activation |
| 15 | 201 | POST /v1/circles/{id}/messages?atHead=N |
| 3 | 200 | POST /v1/circles/{id}/messages?atHead=N (exact replays, one across the restart) |
| 1 | 409 | POST /v1/circles/{id}/messages?atHead=N `cda.head_changed` |
| 1 | 410 | POST /v1/circles/{id}/messages?atHead=N `cda.circle_closed` |
| 43 | 200 | GET /v1/circles/{id}/messages?after=N |
| 1 | 410 | GET /v1/circles/{id}/messages?after=N `cda.cursor_expired` |
| 1 | 404 | GET /v1/circles/{id}/messages?after=N `cda.resource_not_found` (the departed Ben's drain inside the Leave retry; expected) |
| 5 | 200 | GET /v1/circles/{id}/head |
| 2 | 401 | GET /v1/circles/{id}/head `cda.authentication_failed` |
| 1 | 403 | GET /v1/circles/{id}/head `cda.authorization_key_inactive` |
| 2 | 404 | GET /v1/circles/{id}/head `cda.resource_not_found` (after closedAt + R) |
| 4 | 200 | POST /v1/circles/{id}/leave |
| 2 | 201 | PUT .../authorization-key-rotations/{id} |
| 1 | 200 | PUT .../authorization-key-rotations/{id} (exact pending retry) |
| 1 | 403 | PUT .../authorization-key-rotations/{id} `cda.authorization_key_inactive` |
| 1 | 409 | PUT .../authorization-key-rotations/{id} `cda.authorization_key_rotation_pending` |
| 1 | 410 | PUT .../authorization-key-rotations/{id} `cda.circle_closed` |
| 2 | 200 | POST .../authorization-key-rotations/{id}/confirm |

The candidate components and the SDK agreed on every exchange, so no erratum is proposed. One reading was confirmed in the components rather than assumed: a departed Member is served only its receipt replay, which is why decision 2 drains first.

CI coverage without the harness:
- **Rust:** `leave_intent_suspends_sends_and_survives_closure` and `retention_gap_blocks_sticky_at_the_durable_cursor` (facade 16/16).
- **Swift against the in-process fake provider:**
  - `testLeaveClosesForEveryoneAndTheLateRecordIsRefused`: the leave drains first, receipt replay, `.leaving`, a drained Pull without a request, 410 for the late record, rotation refused after closure, erase.
  - `testRetentionGapBlocksAtTheDurableCursorWithoutSkipping`.
- The smoke package passes 10 of 10 tests on Linux, with the 4 interop tests skipped.

## macOS run (2026-12-10, macOS 27, Apple Swift 6.4.2, Node v26.14.0)

- Root package against the rebuilt `CircleMLSFFI.xcframework`: all suites pass — 52 SDK tests, 5 binding smoke tests, 5 formation/session tests against the fake provider (leave/closure and gap included); interop skipped as expected.
- `scripts/circle-s04-interop.sh` against CDA `028554f`: 4 of 4 interop tests pass with the same 104 requests as on Linux.
- Fixed on the way: the XCFramework script now uses rustup's toolchain even when Homebrew's `rust` comes first in PATH (`2c9d72a`); the smoke package declares the root package's platform minimums (`2f8092b`); the harness starts when its path is reached through the macOS `/var` → `/private/var` link (CDA `028554f`).

## Not covered yet (NOT_RUN)

- Formation abort over HTTP. It is covered only against the fake provider (S03d).
- Expiry of a pending rotation (3600 s) and `410 cda.authorization_key_rotation_expired`.
- Rate limits and capacity, 4–8 members over HTTP, and Push.
- An endpoint crash between `begin_leave` and the Leave. The durable intent is covered by Rust tests, not over HTTP.
- workerd/Miniflare hosting, a real TLS edge, any deployment, and the provider conformance catalogue.
- Interop in CI, which the private repository boundary prevents.
- iOS simulator and iPhone runs of `CircleCore`, and independent review.

## Consequences

- New core calls in circle-mls: `begin_leave` and `mark_gap`, plus `CircleStatus.leaving` (new table `leave_intent`). The UniFFI bindings are regenerated.
- `CircleCore` gains:
  - `leave()`, `LeaveOutcome`, `erase(abandon:)`;
  - `rotateAuthorizationKey(to:retain:)` and `with(credential:)`;
  - `PullResult.closedAt`;
  - `CircleSessionError.closed` and `.leaving`.
- `scripts/circle-s04-interop.sh` starts one harness per test class with the control listener and accepts test class names as arguments.
