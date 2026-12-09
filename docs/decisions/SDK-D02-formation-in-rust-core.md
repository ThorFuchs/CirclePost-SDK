# SDK-D02 — Asynchronous formation lives in the Rust core

**Status:** ACCEPTED (owner decision 2026-12-09).
**Date:** 2026-12-09
**Specification:** CDA-FP-001 (`cda-formation-async-v1`) of the frozen baseline F1 (tag `cda-f1`, commit `79618c9`).

## Decision

1. The CDA-FP-001 formation protocol is implemented in the Rust crate `circle-mls`, module `formation`, not in Swift. This covers:
   - restricted JCS;
   - domain-separated commitments;
   - strict Ed25519 and X25519 key and signature admission;
   - signed records;
   - the QR roots;
   - the `cir-oob-v1` HPKE envelope;
   - later, the formation state machine and its persistence.
2. Swift (and Kotlin later) gets only a narrow UniFFI API over that module. Swift handles the camera, QR display, human consent UI and the CDA HTTP calls. It does not handle formation bytes or keys.
3. The cryptography uses crates that OpenMLS already pulls in, pinned to the same versions:
   - `ed25519-dalek` 2.2.0;
   - `curve25519-dalek` 4.1.3;
   - `hpke-rs` 0.7.0 with the RustCrypto provider.

   No crate is added to the dependency tree; only direct edges to existing crates are added.

## Why

- **One implementation for every platform.** CDA-FP-001 is mostly exact bytes: JCS with UTF-16 key order, canonical base64url, and domain-separated preimages. One byte difference breaks commitments for every member. A single implementation, tested against the frozen vectors, removes divergence between Swift and Kotlin.
- **Strict key admission.** CDA-FP-001 §2.3 requires subgroup checks, small-order and alias checks, and `S < L` signature rules. CryptoKit does not expose these. `curve25519-dalek` and `ed25519-dalek` do (`is_torsion_free`, `verify_strict`).
- **HPKE.** CryptoKit HPKE needs iOS 17 or later and does not expose the DH and encoding checks listed above. `hpke-rs` is already part of the OpenMLS build and checks for an all-zero DH result.
- **Formation feeds the MLS engine.** Steps such as KeyPackage selection, Welcome verification, transcript T, the readiness exporter and the roster comparison need the engine state that lives in `circle-mls`. Keeping the formation logic next to the engine avoids moving secrets across the FFI.

## Evidence (S03a, 2026-12-09, Linux x86_64)

`rust/circle-mls/tests/formation.rs` has 12 tests. All pass. Clippy with `-D warnings` is clean.

| Test | Evidence |
|---|---|
| `f02a_graph_checkpoints_match_frozen_vectors` | Port of the F02A recipe. For n = 2, 3, 5 and 8 it reproduces every checkpoint byte-exactly: I, B, F0, R0, C, R, graphDigest, ready0Signature, ready0PreimageDigest and provisionBytes. Real Ed25519 signatures; a tampered ready statement is rejected. |
| `f02a_jcs_unicode_order_and_raw_rejections` | The UTF-16 ordering witness and all 12 frozen raw-JSON negatives. |
| `jcs_bounds_and_escapes` | 16/17 depth and 128/129 item bounds, escapes, and the integer profile. |
| `x25519_admission_rejects_aliases_and_low_order_inputs` | The 5 low-order u-values, p, p+1, 2^255−1, the high-bit alias and a short key. |
| `ed25519_admission_rejects_identity_small_order_and_noncanonical` | Rejects an identity key, a small-order key, a mixed-order key and a noncanonical key. Rejects signatures with S = L, a small-order R, or S + L. |
| `rfc9180_a11_known_answer` | RFC 9180 A.1.1: enc, ciphertext and open. |
| `f02b_pairing_transfers_and_relay_match_frozen_vectors` | Port of the F02B recipe, compared against the frozen values. Matches byte-exactly: both QR texts, the pairing transcript, the 5 transfer digests, the 5 envelope digests, the relay digest, the known answer and the fullFixtureDigest. Every envelope is opened and verified by the production path. |
| `f02b_known_answer_envelope_opens` | The frozen known-answer envelope opens to the frozen plaintext and verifies. |
| `f02b_envelope_negatives_are_rejected` | The 14 frozen envelope negatives, in frozen order. The outsider envelope decrypts but is rejected because its signer is not authorized. |
| `envelope_outer_shape_and_bounds`, `production_seal_roundtrips_with_fresh_randomness`, `qr_decode_rejects_noncanonical_and_foreign_texts` | Closed shapes, noncanonical bytes, a fresh HPKE context per envelope, the recipient scope, and the QR prefix and length rules. |

Deterministic envelopes in the tests are built from the public hpke-rs API: `DeriveKeyPair(ikm)` and the receiver context at sequence 0. The production `seal` always uses fresh randomness and has no seed parameter.

## Evidence (S03b, 2026-12-09, Linux x86_64): pairing and binding state machine

The pairing and binding state machine of CDA-FP-001 §3 and §5.3.1 is in `src/formation/pairing.rs`, and its UniFFI API in `src/formation_api.rs`. It covers both roles. Each attempt's state, replay facts and prepared outbound envelopes live in the same SQLite database as the MLS facade, written in one transaction per call.

`rust/circle-mls/tests/pairing.rs` has 18 tests. All pass. Clippy with `-D warnings` is clean.

| Area | Tests |
|---|---|
| Full runs | Pairing of 3 and of 8 people up to AllBound with the bound roster B. The invitee's Circle membership starts once the manifest is verified. |
| Replay custody | An exact duplicate returns the identical cached response: no new signature and no new HPKE seal. Envelope-ID reuse with different authenticated bytes is a sticky conflict halt. Rejected inputs allocate nothing. Retransmission stops at the Q1 cutoff. |
| Durability and time | Reopen mid-pairing from a file database. The clock may not regress. Expiry at equality. A new invitation generation and session after expiry, with the old Q2 refused. Sticky local stop. |
| F02B pairing mutations | All 7 run against the real implementation: `wrong-qr-link`, `qr-key-substitution`, `wrong-challenge-echo`, `wrong-credential-bundle`, `wrong-transcript-in-acceptance` and `late-binding` against the creator; `wrong-confirm-echo` against the invitee. |
| Further negatives | Rejected: an outsider signer, the wrong phase, a wrong transfer expiry, a future issuedAt, a manifest or invitation not pinned by Q1, and a member or key reused across concurrent sessions. Creator input validation covers labels, member count, origin, the authorization key and the deadline horizon. |

Swift: `testAsynchronousPairingAcrossFFI` in the smoke package covers a complete pairing and a duplicate across the FFI. The package passes 4/4 on Linux.

## Evidence (S03c, 2026-12-09, Linux x86_64): finalization to G03

Finalization (CDA-FP-001 §3.2, §4, §5.2, §5.4) is in `src/formation/finalize.rs`; the UniFFI calls `formation_finalize`, `formation_activation` and `formation_mark_activated` are in `src/formation_api.rs`. KeyPackage creation, group creation, the Welcome join and the readiness exporter run in the same SQLite transaction as the formation state. The offer and its private KeyPackage state, the selection lock and the group, and the consumed Welcome and the own readiness statement therefore commit together or not at all.

The transcript T, the descriptor D and the ready body use exactly the field sets of the F02A recipe that `tests/formation.rs` checks against the frozen vectors. The group context digest, Welcome digest and epoch authenticator come from the real engine state. Every device derives C and R itself.

`tests/finalization.rs` has 8 tests and `src/formation_api_tests.rs` has 8. All pass. Clippy with `-D warnings` is clean. The full suite passes with `--locked`: 8 unit, 14 facade, 8 finalization, 12 formation, 6 spike and 18 pairing tests.

| Area | Tests |
|---|---|
| Full runs | 2, 3 and 8 members, from pairing to G03 on every device: one R and one C everywhere, epoch 1, every slot bound, `readiness_count` = n. Real time is used because OpenMLS checks KeyPackage lifetimes against the system clock. |
| Activation gate | No application record before activation. `formation_activation` gives F, E, R, C and, on the creator only, the exact JCS provision body (10 fields). Marking activation with another value than R is refused. After activation the creator may send; a device that has not marked activation still may not. |
| Order and custody | There is never a second FStart. With one offer of two, the selection stays open and activation is refused. Exact duplicates return the cached offer, or the initial-group and readiness bundle. Retransmit returns the exact prepared envelopes. A replayed Welcome is only a duplicate. Readiness before the group is rejected without allocation and admitted later. Reopen from a file database at Finalizing and at G03. |
| Creator negatives | Offers are rejected for: a wrong F0, a wrong digest, revision 2, offered before F, a transfer expiry other than E, or a package that is not the offered one. Rejection allocates nothing, and the genuine offer still completes. An identical offer in a new envelope is a duplicate; a second different offer is a sticky conflict halt. Another member's KeyPackage and a KeyPackage ending after E are refused at offer admission: nothing is stored and no group is created. |
| Invitee negatives | FStart is rejected for: E ≠ F + 86400, a bound roster that does not match its commitment, or F before H. A damaged Welcome is rejected without allocation, and the genuine group is still admitted afterwards. A selection without the invitee's own exact offer is rejected. A wrong R claim next to a valid Welcome is a sticky conflict halt. |
| Readiness | A ready statement relayed by another bound member is counted. The same statement directly is a duplicate. A wrong exporter witness is a conflict halt. A ready claiming another member's slot is rejected. |

Swift: `testFinalizationToReadinessAndActivationAcrossFFI` runs pairing, FStart, offer, group, readiness, activation and the first application record across the FFI. The smoke package passes 5/5 on Linux.

## Not covered yet (NOT_RUN)

- CDA activation itself: the Swift provider call with the provision body and the verification of the provider's answer (S03d). `formation_mark_activated` currently relies on the app calling it only after the provider's verified confirmation.
- Advisory abort transfers (§5.2.1).
- The local monotonic pairing timer. The core measures the 1800 s bound on the nonregressing trusted clock that the app passes in. A native monotonic timer remains an app-side qualification item.
- Erasing temporary formation keys and KeyPackage private state after the attempt ends or fails.
- Camera/QR UX, macOS/iOS runs of the new API (the XCFramework must be rebuilt), and iPhone device runs.
- Independent cryptographic review and cross-implementation interop. No conformance claim is made.

## Consequences

- `circle-mls` grows from an MLS facade into the Circle client core for MLS and formation. The crate name stays.
- Formation keys and HPKE private keys stay in Rust. Persistence will use the same SQLite database and the same one-transaction-per-operation rule as the MLS facade.
