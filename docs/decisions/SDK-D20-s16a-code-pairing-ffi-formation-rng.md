# SDK-D20 — S16a: formation randomness through `Rng`, code pairing for Swift and Kotlin

**Status:** ACCEPTED — owner decision 2026-12-14 ("S16a jetzt, S16b danach"): S16 is split. S16a (this record) brings formation randomness under the core's `Rng` and CP-PC-001 code pairing to the platforms through the existing `circlepost-mls` UniFFI surface. S16b creates `circlepost-ffi`, moves Swift onto it and applies the names of SDK-D16 item 9.
**Date:** 2026-12-14
**Baseline:** CirclePost `0.1.0-draft.23`, F2, errata CP-E03 and CP-E04 (both in force). This record changes no wire format, no CirclePost document and no CP-FP-001 or CP-PC-001 transcript.
**Implements:** the two items [SDK-D19](SDK-D19-cpace-admission-code-pairing.md) §4 moved to S16: formation randomness through `Rng`, and a platform surface for code pairing.

## Why S16 is split

[SDK-D16](SDK-D16-rust-sdk-architecture.md) §10 plans S16 as "`circlepost-ffi`; Swift onto the FFI, names of item 9; iOS app on the new XCFramework". `circlepost-ffi` replaces the whole UniFFI part of `circlepost-mls`: an app links one Rust static library, so a second UniFFI library beside `circlepost-mls` is not an option. That move, the Swift migration and the renames are one large change that is checked on a Mac.

Code pairing and the `Rng` routing do not need it. S16a puts them on the surface the platforms use today, so the demo apps can pair by code now; S16b later moves that surface, together with the rest, into `circlepost-ffi` without changing its shape.

## 1. Formation randomness through `Rng`

Every random value the formation machine draws now comes from a `&mut dyn Rng` argument (SDK-D16 item 3): formation signing seeds, recipient secrets, slot, invitation, session and envelope IDs, pairing challenges, codes, codeSessionIDs and CPace scalars. `formation::keys::random_bytes` takes the `Rng` and is infallible; `getrandom` is no longer called anywhere in `formation`.

- Signatures: `create`, `scan_invitation`, `pairing_qr`, `scan_response`, `consent`, `receive`, `finalize`, `on_finalization`, `abort`, `confirm_code`, `CodeEntry::on_c2`, `FormationState::emit`, `FormationSigner::generate` and `envelope::new_envelope_id` take `rng` (as their last argument where they had others).
- `circlepost-mls` passes `OsRng`, so its UniFFI functions keep their signatures. Its own member IDs and admission nonces also come from `OsRng` through `random_bytes`.
- Exception: the HPKE ephemeral key of each circlepost-oob-v1 envelope is drawn by `hpke-rs` 0.7 from its own OS-seeded PRNG. Injecting it would need `hpke-rs`'s test PRNG features, which the workspace would also switch on for OpenMLS. The envelope ID inside the sealed record still comes from `Rng`.
- Test: `formation_randomness_comes_from_the_injected_rng` runs a formation and a code run twice from the same `CountingRng` and gets the same state, code, C2 and sas; another start gives different ones.

## 2. Code pairing in the UniFFI surface

New in `circlepost-mls` (`src/code_pairing_api.rs`), next to the `formation_*` functions. The formation state stays durable in the store; a code run does not (PC-3, PC-4, PC-9) and lives in a UniFFI object the platform holds. Releasing the object, or a crash, consumes the code.

| Item | Role |
|---|---|
| `formation_offer_code(formation_id, slot_id, now) -> FormationCodeOffer` | Creator: fresh code-mode session for an unbound slot (PC-1); refused after three failed runs (PC-5) |
| `FormationCodeOffer`: `code()`, `announce()`, `expires_at()`, `slot_id()`, `on_c1(c1, now) -> C2?` | The run; only the first C1 counts, the same C1 gets the same C2 (PC-10) |
| `formation_code_check(offer, c3, now) -> CodeCheck` | `Verified { sas }` or `WrongCode { failures }`; a failure is stored on the slot |
| `formation_confirm_code(offer, now) -> FormationOutput` | The person saw the same sas on both screens: Q2 pinned with the code-mode Q (PC-14), challenge envelope out |
| `formation_reject_code(offer) -> u32` | The sas differs: failed run (PC-4, PC-5) |
| `formation_continue_code_pairing(formation_id, slot_id)` | The person continues after the PC-5 stop |
| `FormationCodeEntry(code, announce)`, `c1()` | Invitee: the run for a typed code (CPace party A) |
| `formation_code_join(entry, c2, authorization_key, now) -> CodeJoin` | `Joined { c3, sas, status }` stores the attempt like `formation_scan_invitation`; `WrongCode` stores nothing (PC-11) |
| `code_message_info(bytes) -> CodeMessageInfo`, `code_nameplate(code)` | Carrier routing without parsing JSON: kind, nameplate (A, C1), codeSessionID; the nameplate of a typed code |

After `Joined` and `formation_confirm_code` the CP-FP-001 exchange continues unchanged: challenge, response, confirmation, consent, acceptance, attestation.

Limits: the code and the sas cross the FFI as `String` and are not erased on the platform side. The Rust copies are erased when the run object is released.

## 3. Carrier support

The four code messages use the same carrier as the formation envelopes. `FormationHub` (CircleChatKit, Swift):

- `receive` tells code messages from envelopes with `code_message_info` and answers with `EnvelopeDisposition.code(CodeEvent)`: `.started`, `.answered`, `.joined(formationID, sas)`, `.verified(slotID, sas)`, `.wrongCode`. A code message for no run on this device is `.notForThisDevice`, so a mesh forwards it like an envelope.
- Creator: `offerCode` (sends the announce), `confirmCode`, `rejectCode`, `continueCodePairing`. Invitee: `enterCode`; a code typed before its announce arrives starts when it arrives (up to 16 announces are remembered). `retransmit` also re-sends live announces and pending C1s.
- `ChatDevice.enterCode` and `codeJoined` keep the key and the record as after a scan.
- `Rendezvous.tag(nameplate:)`: before the run the invitee knows no FormationID, so both devices announce a tag of the code's nameplate while the code is live. The nameplate is public in the announce anyway; the password part never goes into a tag.

Kotlin has no carrier or hub yet; it gets the bindings and a smoke test. A Kotlin hub follows with the Android demo (S17).

## 4. Not in S16a (S16b)

- `circlepost-ffi` crate, Swift onto it, one `CirclePost` product, the names of SDK-D16 item 9, iOS app on the new XCFramework.
- Formation storage tables stay in `circlepost-mls` (SDK-D18).
- The iOS demo UI for code pairing (show code, type code, compare sas).

## Verification (Linux container, 2026-12-14)

| Check | Result |
|---|---|
| `cargo clippy --locked --workspace --all-targets -- -D warnings` (cargo 1.97.0) | clean |
| `cargo test --locked --workspace` | all pass; new: `circlepost-core` `code_pairing` +1 (randomness from `Rng`), `circlepost-mls` `tests/code_pairing.rs` 4 (one slot by code and one by QR reach the complete readiness set; wrong code and PC-5 stop; rejected sas; non-code bytes) |
| `scripts/circlepost-mls-bindings.sh` | Swift and Kotlin bindings regenerated and committed |
| Swift smoke package (Swift 6.4.3, Linux) | all pass; new `FormationHubTests`: two devices form by code over the in-memory mesh up to readiness, the code typed before the announce arrives; a wrong code is seen by the invitee and stores nothing |
| Kotlin JVM tests | new `codePairingAcrossFfi`; not run in the container (Maven Central answered 429), CI runs it |

No conformance claim follows from these tests. CP-PC-001 stays a design candidate.
