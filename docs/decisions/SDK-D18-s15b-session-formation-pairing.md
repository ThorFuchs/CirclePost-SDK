# SDK-D18 — S15b: session and formation in `circlepost-core`, code pairing

**Status:** ACCEPTED — owner decision 2026-12-14: all recommendations of §Open questions approved. S15b-1 DONE for Linux (§S15b-1 result); S15b-2 done in [SDK-D19](SDK-D19-cpace-admission-code-pairing.md) (CP-E03 in force, CP-E04 in force).
**Date:** 2026-12-14
**Baseline:** CirclePost `0.1.0-draft.23`, frozen baseline F2 (CP-E02 in force). Parts 1 and 2 change no wire format, no CirclePost document and no CP-FP-001 transcript. Part 3 may need a CirclePost erratum (question 2).
**Implements:** [SDK-D16](SDK-D16-rust-sdk-architecture.md) §10 step S15b: "Session and formation in `circlepost-core` (from `circle-mls` and the Swift layer); code pairing CP-PC-001 (was S16)". Follows [SDK-D17](SDK-D17-s15a-rust-workspace-and-core.md) §Open.

## Where the code is today

| Concern | Where | Notes |
|---|---|---|
| CP-FP-001 formation state machine | `circlepost-mls/src/formation/` (`pairing.rs` 1067, `finalize.rs` 678, `stop.rs`, `records.rs`, `envelope.rs`, `keys.rs`, `qr.rs`, `commitment.rs`, `jcs.rs`) | Already behind a small `Engine` trait (`finalize.rs`) for the MLS work, run in the caller's SQLite transaction |
| Formation delivery lifecycle (provision, activation, abort) | `circlepost-mls/src/formation/provider.rs` (367) + Swift `FormationProviderDriver` / Kotlin equivalent | The Rust side decides, the platform sends |
| Formation UniFFI surface | `circlepost-mls/src/formation_api.rs` (811) | Used by Swift and Kotlin |
| Session engine (prepare, receive, receipts, gaps, closure, erase) | `circlepost-mls/src/circle.rs` (969) | MLS state, same SQLite file |
| Session orchestration (Append, Pull, Leave, resume, key rotation) | Swift `CircleCore/CircleSession.swift` (323) and Kotlin `circle-core` | Two copies of the same rules |
| CirclePost wire layer | `circlepost-core` (S15a) | Sans-I/O, 50 tests |
| CP-PC-001 code pairing | nowhere | Only the Q1/Q2 texts and QR mode are checked against the vectors (`tests/formation.rs`); CPace, SAS and tags are not implemented |

## Proposal

### 1. Crate direction: the core defines the engine trait, `circlepost-mls` implements it

- `circlepost-core` gets a public trait `MlsEngine` (today's `formation::finalize::Engine`, plus the session operations of `circle.rs`: prepare application/self-update, pending record, record receipt, receive, status, events, mark closed/gap, begin leave, erase).
- `circlepost-core` owns its own tables (formation attempts, formation inputs, session cursors, leave intents, rotation state) and takes a `rusqlite::Transaction` from the caller, so formation state and MLS state still change in **one** transaction (SDK-D02, SDK-D16 item 3). `rusqlite` (bundled) becomes a dependency of the core, as SDK-D16 item 3 already foresees for the `Store` default.
- `circlepost-mls` depends on `circlepost-core`, implements `MlsEngine` over OpenMLS, and keeps its UniFFI functions (`formation_*`, `prepare_*`, `receive`, …) with unchanged signatures. They become thin wrappers that call the core. Swift and Kotlin keep working unchanged until S16 (Swift) and S17 (Kotlin) replace them with `circlepost-ffi`.
- `circlepost-core` does **not** depend on OpenMLS. Tests in the core use a fake engine; the end-to-end tests with real MLS stay in `circlepost-mls`.

Alternative: the core depends on `circlepost-mls`. Simpler to start, but the core would pull OpenMLS and UniFFI into every consumer, and `circlepost-mls` could no longer offer the formation API to Swift and Kotlin without a cycle.

### 2. What moves

| From | To | How |
|---|---|---|
| `formation/{commitment,envelope,jcs,keys,qr,records,stop,pairing,finalize}.rs` | `circlepost-core/src/formation/` | Moved as is; the closed-object reader switches to the core's strict `json::JsonValue` where it reads untrusted input. `jcs.rs` is merged into the core's `canonical()` after a byte-exact comparison on all formation vectors |
| `formation/provider.rs` | `circlepost-core/src/formation/delivery.rs` (SDK-D16 item 9 name) | Becomes an effect-loop machine: it emits `Effect::Send` with the fully signed `HttpRequest` from the S15a client instead of a `ProviderRequest` the platform has to sign |
| Swift `CircleSession` / Kotlin `circle-core` session rules | `circlepost-core/src/session.rs` | One effect-loop machine: `send`, `selfUpdate`, `resumePending`, `pull`, `leave`, `rotateAuthorizationKey`, closure and retention gaps. Same rules: Pull is authoritative, a prepared record is never retargeted or resent with different bytes, a durable leave intent suspends sends and rotation |
| — | `effect.rs` | `Effect` gains `Carrier(Vec<u8>)` and `Event(…)`; `Input` gains `Command(…)` and `Carrier(Vec<u8>)` (SDK-D17 §3) |

Swift and Kotlin session and delivery drivers stay in place in S15b. They are retired in S16/S17 once the interop suite passes through `circlepost-ffi` with identical request tables (SDK-D16 item 8).

### 3. CP-PC-001 code pairing

- Code (Crockford base32, nameplate and password, PC-1…PC-5), the four carrier messages (§4), HKDF derivations `kI`, `kV`, `sas`, transcript `T` and the tags in `circlepost-core/src/formation/code.rs`, checked byte-exact against `CP-PC-001-vectors.json` (synthetic CPace inputs).
- The code session plugs into the formation machine as the alternative to the two QR observations (CP-PC-001 scope).
- The PAKE itself depends on question 2.

## Open questions for the owner (decided 2026-12-14: all as recommended)

1. **Crate direction (§1).** Recommended: the core defines `MlsEngine`, `circlepost-mls` depends on the core and keeps its UniFFI surface as wrappers until S16/S17.

2. **CPace library (CP-PC-001 PC-6).** PC-6 names `CPace-X25519-SHA512` and requires "an admitted library that passes the published test vectors". Checked on crates.io on 2026-12-14:

   | Crate | Suite | Vectors | Notes |
   |---|---|---|---|
   | `pake-cpace` 0.1.8 (jedisct1, author of libsodium) | Ristretto255-SHA512 only | compatible with the C reference | depends on `curve25519-dalek` ^4.1, already in the workspace |
   | `pakery-cpace` 0.6.2 | Ristretto255 (and a non-draft P-256) | draft-irtf-cfrg-cpace-21 Appendix B.3 (Ristretto255) | young, `rand_core` 0.10 |
   | X25519 suite | none found | — | `curve25519-dalek` 4.1.3 and 5.1.0 expose no Elligator2 map for Montgomery points; an in-house suite would need its own field arithmetic |

   Options:
   - **(a) Recommended:** propose a CirclePost erratum that changes PC-6 to `CPace-Ristretto255-SHA512` (still a candidate) and regenerates the CP-PC-001 vectors; admit `pakery-cpace` or `pake-cpace` after running the draft-21 B.3 vectors in this repo, as SDK-D15 did for `blind-rsa-signatures`.
   - (b) Keep X25519 and write the suite in-house (Elligator2 and field arithmetic). Not recommended: new constant-time crypto code without review.
   - (c) Defer the PAKE: S15b ships the code format, messages and derivations behind a `Pake` trait and leaves code pairing disabled until a library is admitted.

3. **Order.** Recommended: S15b-1 (parts 1 and 2: formation and session into the core, no behaviour change, all existing tests green) as one PR; S15b-2 (part 3, code pairing) as a second PR after question 2 is decided. Part 2 alone touches about 4k lines of Rust.

## S15b-1 result (2026-12-14)

**Crate direction.** As recommended. `circlepost-core` has the module `engine` with `EngineError`, `RosterEntry`, `FormationResult`, the formation trait `MlsEngine` (the former `formation::finalize::Engine`) and a session trait `SessionEngine`. `circlepost-mls` depends on `circlepost-core`, re-exports `circlepost_core::formation` as `circlepost_mls::formation` (existing paths keep working), converts between `EngineError` and `CircleMlsError` 1:1 and implements both traits. The UniFFI surface is unchanged: `scripts/circlepost-mls-bindings.sh --check` reports the committed Swift and Kotlin bindings as current.

**Moved.**
- `formation/{commitment,envelope,finalize,jcs,keys,pairing,qr,records,stop}.rs` into `circlepost-core/src/formation/`, unchanged apart from imports; `formation/provider.rs` became `formation/delivery.rs` (SDK-D16 item 9). The base64url, identifier and origin helpers they used from `circlepost-mls::profile` are copied to `formation/util.rs`.
- `tests/formation.rs` and `tests/fixtures/formation` into `circlepost-core` (fixture bytes unchanged).
- The core gains `serde` (derive), `curve25519-dalek =4.1.3` and `hpke-rs =0.7.0`, the versions `circlepost-mls` and OpenMLS already use. SDK-D17's "no `serde` derive" no longer holds for the formation module, whose durable state is serde JSON.

**New in the core.**
- `formation::exchange`: turns a due delivery step into the signed `PreparedCall` (provision, activation, abort; admission token only with the first two) and a completed call into the delivery `Outcome`, with the same mapping as the Swift `FormationProviderDriver`: validated CircleStatus and conforming Problem are trusted, everything else is unknown.
- `session`: the Core/Pull session as a sans-I/O machine (`Session::start(Command)` / `on_response`, one command at a time, keys passed with every call). Port of the Swift `CircleSession` rules: Pull is authoritative; Send/SelfUpdate pull first and refuse while leaving or with a pending record; head change resolves through Pull; 503 and 429 `rate_limited` keep the record pending; 410 `circle_closed` drains and fails closed; Resume sends the identical record with a fresh proof; retention gap (`cursor_expired` with a floor beyond the next sequence) blocks; Leave makes the intent durable, pulls (ignoring a failed pull) and closes on the receipt; key rotation registers with the old key and confirms with the new one, treating `authorization_key_inactive` and `rotation_conflict` as a possibly confirmed earlier attempt.

**Not in S15b-1.**
- Formation storage stays in `circlepost-mls` (`store.rs`, `formation_api.rs`); the core owns no tables yet. Moving them needs the shared-transaction API and is done with `circlepost-ffi` (S16).
- The Swift and Kotlin session and delivery drivers stay in use; they are retired in S16/S17 (SDK-D16 item 8).
- The formation module still draws keys and IDs with `getrandom` directly instead of the core's `Rng`. S15b-2 routes it through `Rng`, which the code-pairing tests need anyway.
- The admission wallet's retry after `admission_required` (CA-8) stays in the platform drivers.

**Verification (Linux container, 2026-12-14, cargo 1.97.0).**

| Check | Result |
|---|---|
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | clean |
| `cargo test --locked --workspace`: `circlepost-core` | 80 passed (client 13, encoding 14, formation 14, formation_exchange 3, response 18, session 13, signing 5) |
| `cargo test --locked --workspace`: `circlepost-mls` | 79 passed (8 unit; admission 5, facade 20, finalization 8, OpenMLS profile 6, pairing 18, provider 12, session 2) |
| `scripts/circlepost-mls-bindings.sh --check` | bindings up to date |
| `kotlin/gradlew test` | BUILD SUCCESSFUL |
| Root `swift test`, `scripts/circlepost-mls-swift-smoke.sh` | not run here (no Swift toolchain in this container); CI job `swift-linux` and the smoke step of job `rust` run them |

`circlepost-mls/tests/session.rs` drives the core's session machine over the real OpenMLS engine for two members through a minimal in-test Delivery Service: an accepted send with its own echo, the peer's Pull, a reply, and a lost race resolved as not accepted.

No conformance claim follows from these tests.

## Verification plan

- `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`: the 91 `circlepost-mls` tests and the 50 `circlepost-core` tests stay green; the formation and pairing tests that need no MLS move to the core.
- `scripts/circlepost-mls-bindings.sh --check`: generated Swift and Kotlin bindings unchanged after S15b-1.
- `kotlin/gradlew --offline test`, root `swift test`, `scripts/circlepost-mls-swift-smoke.sh`.
- New: session machine tests in the core against a fake engine and the F2 fixtures (Append/Pull/Leave request tables per status and code).

No conformance claim follows from these tests.
