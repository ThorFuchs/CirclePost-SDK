# SDK-D19 — S15b-2: CPace library admission and code pairing in `circlepost-core`

**Status:** ACCEPTED — owner decision 2026-12-14 ("pakery + Initiator-Responder"): admit `pakery-cpace` 0.6.2; CPace runs in the initiator-responder setting with the invitee as party A. The CirclePost text for the mode is erratum [CP-E04](https://github.com/ThorFuchs/circlepost-spec/blob/main/spec/errata/CP-E04-cpace-roles.md) (IN FORCE 2026-12-14, edition draft.23 unchanged).
**Date:** 2026-12-14
**Baseline:** CirclePost `0.1.0-draft.23`, F2, errata CP-E03 and CP-E04 (both in force).
**Implements:** [SDK-D18](SDK-D18-s15b-session-formation-pairing.md) §3 and question 2 (a): "admit `pakery-cpace` or `pake-cpace` after running the draft-21 B.3 vectors in this repo".

## 1. Library admission (CP-PC-001 PC-6)

Source of the vectors: `https://www.ietf.org/archive/id/draft-irtf-cfrg-cpace-21.txt`, Appendix B.3 (CPace-Ristretto255-SHA512). Datatracker lists revision 21 as the latest on 2026-12-14.

| Candidate | Result |
|---|---|
| `pakery-cpace` 0.6.2 with `pakery-crypto` 0.6.2 (`ristretto255`, `cpace`), MIT OR Apache-2.0, `#![forbid(unsafe_code)]` | **Passes every B.3 vector**: generator string, hash and generator (B.3.1), Ya and Yb from the given scalars (B.3.2, B.3.3), K both ways (B.3.4), ISK in the initiator-responder and the parallel setting (B.3.5, B.3.6), the session-id outputs (B.3.7), `scalar_mult` with valid input (B.3.10), and rejection of the non-canonical point and the identity (B.3.11) on both sides. **Admitted.** |
| `pake-cpace` 0.1.8 | Not admissible: implements an earlier draft (DSIs `CPaceRistretto255-1`/`-2`, different generator string), so it cannot reproduce the draft-21 vectors. |

The vectors are in `rust/circlepost-core/tests/cpace_vectors.rs` and run with every `cargo test`. The scalars are injected through the core's `Rng` (pakery draws 64 octets per scalar and reduces them modulo the group order, so the little-endian vector scalar followed by 32 zero octets reproduces it).

Pins: `pakery-cpace`, `pakery-core` and `pakery-crypto` exactly `=0.6.2`. A new version needs the vectors again before the pin moves.

Cost: `pakery-crypto` brings `curve25519-dalek` 5.1, `sha2` 0.11, `hkdf`/`hmac` 0.13, `digest` 0.11 and `rand_core` 0.10 next to the 4.1/0.10/0.12 stack that OpenMLS and the core already use. Accepted: both are maintained RustCrypto/dalek lines, and the alternative (CPace glue written in house on `curve25519-dalek` 4.1.3) would be new protocol code without review.

## 2. CPace roles (CP-E04)

CP-PC-001 fixed the inputs (PC-7) but not the CPace setting. The draft (§6.3) requires `transcript_ir` when the protocol flow enforces the message order, and its party A is the one that speaks first. In CP-PC-001 the invitee speaks first (C1 carries `yb`), so:

- CPace party **A = invitee**, share in C1 (`yb` on the wire), `ADa = "CirclePost/code/1/invitee"`;
- CPace party **B = initiator**, share in C2 (`ya` on the wire), `ADb = "CirclePost/code/1/initiator"`;
- `ISK = H(lv_cat("CPaceRistretto255_ISK", sid, K) ‖ lv_cat(yb, ADinvitee) ‖ lv_cat(ya, ADinitiator))`.

The AD labels stay with their CirclePost roles; only the letter A/B and the transcript order are fixed. This maps directly onto pakery's API: the invitee uses `CpaceInitiator` (start, then finish on C2), the initiator uses the one-shot `CpaceResponder` on C1. `tests/cpace_vectors.rs` pins the mapping by recomputing the ISK with `derive_isk` from K and the two ADs.

## 3. Code pairing in the formation machine

- `formation::cpace`: the two CPace roles over pakery, and an adapter from the core's `Rng` to `rand_core` 0.10. The `Pake` trait of the S15b-2 interim commit is removed: it only existed to defer the library choice.
- `formation::code_session`: the runs of both roles (module documentation has the call order).
  - Initiator: `FormationState::offer_code` opens a fresh **code-mode** pairing session (new Q1 and sessionID, PC-1, PC-4) and returns a `CodeOffer` with the code and the announce message. `on_c1` takes the first C1 (the exact same C1 again gets the same C2, any other later C1 is ignored, PC-10). `on_c3` checks tagV; a wrong tag consumes the code and counts against the slot. After three failed runs `offer_code` refuses until `continue_code_pairing` (PC-5). A good tag gives a `VerifiedCode` with the sas; only `confirm_code` (the user confirmed equal digits) pins Q2 and sends the challenge, `reject_code` counts a failure. Because the challenge, and therefore the attestation, waits for the confirmation, PC-15 holds before step 5.
  - Invitee: `CodeEntry::start` (typed code and announce) gives C1; `on_c2` verifies tagI before Q1 is used and returns `WrongCode` without sending anything (PC-11), or the new formation state, C3 and the sas to show before consent.
- `pairing`: a session has a `code` flag (serde default `false`); `scan_response` never pins Q2 for a code-mode session and the code path never for a QR session (PC-13). Q is `H("CirclePost/code/1/pair-code", {q1, q2, codeTranscript: T})` in code mode (PC-14) on both sides. Switching a slot between QR and code retires the unpinned session of the other mode and opens a new invitation generation. Slots count `code_failures` (serde default 0), so existing stored states still load.
- Code runs are not durable. Password, CPace scalar, ISK, kI, kV live only in these values and are erased on drop (PC-3, PC-9); a crash consumes the code (PC-4).

## 4. Not in S15b-2

- No UniFFI or `circlepost-ffi` surface for code pairing yet; the platforms get it with `circlepost-ffi` (S16/S17). The UniFFI bindings are unchanged.
- No carrier (Bluetooth, local network, relay). The core produces and consumes the four messages only.
- SDK-D18 §"Not in S15b-1" planned to route the formation module's own randomness (`getrandom` in `keys`, `envelope`, `pairing`) through `Rng` in S15b-2. The code-pairing tests did not need it (they use `OsRng` and check behaviour, not bytes), and it changes the signatures that `circlepost-mls` wraps. Moved to S16 together with the `circlepost-ffi` formation surface.

## Verification (Linux container, 2026-12-14, cargo 1.97.0)

| Check | Result |
|---|---|
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | clean |
| `cargo test --locked --workspace` | all pass; new: `cpace_vectors` 6, `code_pairing` 7 (4 vector and message tests from the interim commit, plus 3 end-to-end) |
| End to end (`tests/code_pairing.rs::e2e`) | a code run from `offer_code` to the bound slot: C1/C2/C3, equal sas on both sides, QR scan refused on the code session, then challenge, response, confirm, consent, acceptance and attestation through `receive`; a wrong code detected by the invitee; three forged C3 stop the slot until the user continues |
| `scripts/circlepost-mls-bindings.sh --check` | bindings up to date |

No conformance claim follows from these tests. CP-PC-001 stays a design candidate (§7 of the profile): constant-time review, carrier robustness and usability are still open.
