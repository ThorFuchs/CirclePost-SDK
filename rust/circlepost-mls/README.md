# circlepost-mls

The CP-MLS-001 engine facade of the Circle SDK. It wraps OpenMLS 0.9.2 (ciphersuite `0x0001`) and keeps all MLS and log state for any number of Circles in one SQLite database. The engine choice is recorded in [SDK-D01](../../docs/decisions/SDK-D01-mls-engine.md).

It implements CirclePost edition `0.1.0-draft.23` (`profile::CIRCLEPOST_EDITION`, exported as `circlepost_edition()`), including erratum CDA-E04 (draft.22): the service assigns the CircleID at the first provision, the client never proposes one, and the MLS group_id is the FormationID.

## Identifiers

| Identifier | Chosen by | Used for |
|---|---|---|
| FormationID | the creating client | every formation record, QR root, transfer, readiness context, the routing descriptor D, the formation routes `/v1/formations/{formationID}`, and the raw MLS group_id |
| CircleID | the provider, at the first admitted provision | provider routes `/v1/circles/{circleID}/…` and the log AAD `["CirclePost/1/MLS-log",origin,circleID,memberID,messageID,atHead]` |

A membership is created and formed under its FormationID. It is pinned to the CircleID from the first validated CircleStatus (`pin_circle_id`, or automatically through `formation_provider_outcome`). Only then is it addressable by the ordinary operations, which all take the pinned CircleID. A later different CircleID is a sticky conflict. A CircleID already pinned by another local membership is refused.

The database schema is version 2 (`PRAGMA user_version`). A database of an earlier edition is refused on open; E04 state cannot be migrated.

## Contract

- **Transactions.** Every operation runs in one `IMMEDIATE` SQLite transaction. The MLS provider snapshot, cursor, epoch, outbox, attempt record and event queue commit together or not at all. An error changes nothing. A blocked Circle stores only the block reason.
- **Formation** (keyed by FormationID).
  - `begin_formation` returns the signature key for the roster.
  - `create_key_package` makes the one KeyPackage, with a lifetime of at most 86 400 s.
  - `create_group` / `join_group` check the pinned roster (MemberID as BasicCredential, signature key) and reach epoch 1 with group_id = FormationID.
  - `readiness_exporter` derives the readiness value (`CirclePost/formation/1/readiness`).
  - `pin_circle_id` pins the provider-assigned CircleID.
- **Ordinary operations** (keyed by the pinned CircleID): everything below.
- **Send.**
  - `prepare_application` / `prepare_self_update` require the cursor to be at the head the caller states. They allow one unresolved attempt per Circle.
  - The prepared record is durable before it is returned. A self-update is a staged commit with an empty proposal list and an UpdatePath.
  - `record_receipt` checks the provider's Append receipt against the record.
- **Receive.**
  - `receive` takes log entries strictly in order. It checks framing (exactly one `PrivateMessage`), epoch, sender, and the log AAD `["CirclePost/1/MLS-log",origin,circleID,memberID,messageID,atHead]`.
  - It merges staged commits on their own echo and peer commits on receipt.
  - A slot taken by another record resolves the unresolved attempt as not accepted.
  - Any violation blocks the Circle permanently (`ReceiveOutcome::Blocked`).
- **Events.** Received plaintext stays queued until `acknowledge_events`.
- **Closure.** `mark_closed` and `erase`.

## Formation primitives (CP-FP-001)

The `formation` module holds the byte-exact building blocks of `circlepost-formation-async-v1` ([SDK-D02](../../docs/decisions/SDK-D02-formation-in-rust-core.md), accepted). The primitives hold no state and decide no admission on their own; the `pairing` state machine builds on them.

| Module | Content |
|---|---|
| `jcs` | Restricted RFC 8785 JCS: UTF-16 key order, integers up to 2^53−1, exact-bytes parser with the 262 144-byte, 16-level and 128-item bounds |
| `commitment` | `H(label, obj)`, all formation labels, the signed-record preimage |
| `keys` | Strict Ed25519 key and signature admission (subgroup, small order, canonical R, S < L, `verify_strict`), X25519 admission (canonical u < p, no high bit, no low-order point), per-attempt formation signer |
| `qr` | `CP1:` texts for `pair-qr-init` and `pair-qr-response` with closed shapes; Q1 link, credential, pair and transcript commitments |
| `envelope` | `circlepost-oob-v1`: HPKE Base X25519/HKDF-SHA256/AES-128-GCM with exact info and empty AAD; closed transfer shape for the ten kinds; signer, manifest and time verification |
| `records` | Closed shapes of the manifest and the six signed record types (no `circleID`); label rules; H window |
| `pairing` | The pairing and binding state machine for both roles (crate-internal) |
| `finalize` | Finalization up to G03: FStart, offers, selection lock and initial group, T/C/R from engine state, readiness (crate-internal) |

### Pairing API (UniFFI)

| Role | Call | Result |
|---|---|---|
| Creator | `formation_create` | Freezes M at H = now: fresh IDs and keys, invitations, own binding |
| Creator | `formation_pairing_qr` | Q1 text for one unbound slot. A live session is shown again; after expiry a new generation is issued (at most 32) |
| Invitee | `formation_scan_invitation` | Admits Q1, generates MemberID and keys (including the MLS key), returns the Q2 text |
| Creator | `formation_scan_response` | Pins Q2, returns the encrypted challenge |
| Both | `formation_receive` | Admits one envelope (attempt chosen by recipient key digest); returns the response envelopes |
| Invitee | `formation_consent` | The person's explicit consent; returns the acceptance |
| Both | `formation_retransmit`, `formation_stop`, `formation_status` | Exact cached retries, sticky stop, progress for the UI |

### Finalization API (UniFFI)

| Role | Call | Result |
|---|---|---|
| Creator | `formation_finalize` | Fixes the one FStart at F = now (all slots bound); one finalization-start envelope per noncreator. E = F + 86400 |
| Invitee | `formation_receive` (finalization-start) | Verifies B completely and FStart, creates the one KeyPackage (lifetime now..E) and the signed offer |
| Creator | `formation_receive` (keypackage-offer) | Verifies each offer and its KeyPackage at admission. The last offer locks the selection, creates the group at epoch 1 and returns initial-group plus the own readiness for every noncreator |
| Invitee | `formation_receive` (initial-group) | Verifies the selection with its own exact offer, joins through the Welcome, derives T, C and R itself (a differing claim halts) and returns its readiness for every other member |
| Both | `formation_receive` (readiness) | Verifies one original ready statement, directly or relayed, including the recomputed exporter witness. Readiness before the group is rejected without allocation and must be delivered again |
| Both | `formation_activation` | After G03: R, C, F, E and, on the creator, the exact JCS bytes of the nine-field CirclePost provision body (seven-field D plus C and R, no CircleID) |

### Provider and abort API (UniFFI)

| Role | Call | Result |
|---|---|---|
| Both | `formation_provider_step` | The next CirclePost request (provision `PUT /v1/formations/{formationID}`, own activation `POST …/activation`, provider abort `POST …/formation-abort`) with FormationID, exact body, signing member and key; or wait until a time; or idle with the reason. Exposure flag and attempt are durable before it returns |
| Both | `formation_provider_outcome` | Integrates the answer to one dispatch (CircleStatus, Problem with Retry-After, or unknown). The first validated CircleStatus pins its CircleID (`FormationStatus.circle_id`); a different one later halts. Local activation only on a matching `200 active`; until then `prepare_application` refuses application records |
| Both | `formation_provider_resume` | Explicit new episode after a pause or after E (reconciliation of an exposed request, at most 8 attempts) |
| Both | `formation_abort` | Local stop before activation; advisory abort transfers to bound members; optionally a provider abort before E |
| Both | `formation_discard` | Explicit discard after a stop: keys and MLS state are erased |

Custody is applied on every save. Once active, the temporary formation keys and cached transfers are erased. When aborted, expired, stopped without exposure, or discarded, the MLS state is erased as well. `Sources/CirclePost/Formation` (Swift) carries the requests over `CirclePostClient`.

Engine work (KeyPackage, group creation, Welcome, exporter) runs in the same SQLite transaction as the formation state. If E passes without the complete readiness set, the attempt stops.

Every call is one IMMEDIATE transaction: state, replay facts (envelope ID, digest, semantic key, cached response) and prepared envelopes are durable before the call returns. The app passes a trusted UTC `now`; a regressing clock fails closed.

`tests/pairing.rs` and `tests/finalization.rs` run real devices end to end (2, 3 and 8 members up to G03); `src/formation_api_tests.rs` sends authentic but deviating transfers signed with real device keys. The tests in `circlepost-core/tests/formation.rs` (moved there in S15b, [SDK-D18](../../docs/decisions/SDK-D18-s15b-session-formation-pairing.md)) port the draft.23 F02A and F02B recipes and compare every vector value, the two-member formation and provision fixtures byte for byte, and the Q1/Q2 texts and QR-mode Q of the CP-PC-001 vectors. The code-pairing derivations of CP-PC-001 (CPace, SAS, tags) follow in S15b-2. The copied vectors are in `circlepost-core/tests/fixtures/formation`.

Since S15b the formation module lives in `circlepost-core` and is re-exported here as `circlepost_mls::formation`; this crate implements the core's `MlsEngine` and `SessionEngine` (`session_engine.rs`) and keeps the UniFFI functions unchanged until S16/S17.

## Swift bindings

The crate exports its API with UniFFI 0.33 (`#[uniffi::export]`, namespace `circlepost_mls`). Since S16b-1 it is no longer a library of its own for the platforms: it ships inside `libcirclepost_ffi` ([`rust/circlepost-ffi`](../circlepost-ffi), [SDK-D21](../../docs/decisions/SDK-D21-s16b-circlepost-ffi.md)). The generated bindings of both namespaces are committed in `rust/circlepost-ffi/bindings`.

```bash
cargo build --manifest-path rust/Cargo.toml -p circlepost-ffi
```

```bash
scripts/circlepost-ffi-bindings.sh          # regenerate
```

```bash
scripts/circlepost-ffi-bindings.sh --check  # CI: committed bindings match the interface
```

```bash
scripts/circlepost-ffi-swift-smoke.sh       # Swift smoke tests against the static library
```

```bash
scripts/circle-s04-interop.sh ../CirclePost-Cloudflare   # S04–S06: interop against the Node harness (one per test); CIRCLE_INTEROP_PROVIDER=swift with ../CirclePost-Server
```

```bash
scripts/build-xcframework.sh            # macOS only: CirclePostFFI.xcframework + zip checksum
```

The XCFramework holds static libraries for `aarch64-apple-ios`, the iOS simulator (`arm64` + `x86_64`) and macOS (`arm64` + `x86_64`). Deployment targets are iOS 17 and macOS 14, matching `Package.swift`. The first build ran on 2026-12-09 on macOS 27.3 with Xcode 27.2 and rustc 1.94.1. The 86 MB zip is not committed. The root `Package.swift` picks it up from `build/xcframework` as the binary target `CirclePostFFI` behind the `CirclePost` product. The first build of `CirclePostFFI.xcframework` (S16b-1) still has to run on a Mac. A hosted, checksummed zip replaces the local path once distribution is decided.

## Evidence

The evidence is:
- the Rust tests: 20 facade (`tests/facade.rs`), 2 session over `circlepost-core` (`tests/session.rs`), 18 pairing (`tests/pairing.rs`), 8 finalization (`tests/finalization.rs`), 12 provider (`tests/provider.rs`) and 6 OpenMLS spike (`tests/openmls_profile_spike.rs`), plus 8 unit tests (draft.23, run on Linux with cargo 1.97.0 on 2026-12-14); the 14 formation-vector tests moved to `circlepost-core`;
- the Swift smoke package: 5 binding tests, 6 driver and session tests against an in-process fake provider (leave/closure, retention gap and rotation expiry included), and 10 interop tests that run only with `scripts/circle-s04-interop.sh`. On draft.23 they pass 10/10 against the Node harness of CirclePost-Cloudflare and against CirclePost-Server ([SDK-D14](../../docs/decisions/SDK-D14-cp-e01-draft23.md)).

The binding tests ran on Linux, and the first three also on macOS. Everything else ran on Linux only. This is local evidence only. It is not CirclePost conformance or iPhone-device evidence.
