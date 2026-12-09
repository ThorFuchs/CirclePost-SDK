# SDK-D01 — MLS engine: OpenMLS behind a Rust facade

**Status:** ACCEPTED (owner decision 2026-12-09). The engine-fit spike passed (6/6); mls-rs remains the documented fallback.
**Date:** 2026-12-09
**Specification:** CDA-MLS-001 (circle-mls-v1), CDA-FP-001. CDA edition 0.1.0-draft.20.

## Decision

1. Circle uses **OpenMLS** (`openmls` =0.9.2, `openmls_rust_crypto` =0.6.0) as the MLS engine.
2. The engine is wrapped in our own Rust crate **`circle-mls`** (`rust/circle-mls`). The crate exposes only the operations of the Circle MLS profile: formation, readiness exporter, framed log record with exact AAD, staged self-update, own-echo merge or discard, and ordered receive. It never exposes raw MLS group APIs.
3. `circle-mls` is bound to Swift with **UniFFI** and shipped as an XCFramework inside the `CircleSDK` Swift package. Kotlin uses the same crate later.
4. The profile policy is enforced inside `circle-mls`, not in Swift: suite 0x0001 only, PrivateMessage only, no proposals other than the initial Add, empty-proposal Commits with a path, `max_past_epochs = 0`, and roster/credential pinning. Swift and Kotlin therefore cannot diverge.

## Why OpenMLS

| Criterion | OpenMLS 0.9.2 | mls-rs 0.58 (AWS) |
|---|---|---|
| RFC 9420 completeness, suite 0x0001 | yes | yes |
| Shipped to iOS through UniFFI in production | yes (Wire core-crypto, XMTP libxmtp) | the `mls-rs-uniffi` crate is unmaintained (0.1.0, 2024) |
| Staged/pending commit, explicit merge/clear | yes (`StagedCommit`, `merge_pending_commit`, `clear_pending_commit`) | yes |
| Persistence model | `StorageProvider` trait; first-party SQLite storage crate (`openmls_sqlite_storage` 0.3.0) | `GroupStateStorage` snapshot writes |
| Exporter, epoch authenticator, AAD | yes | yes |
| Ecosystem / downloads | ~1.7 M, release 2026-12-08 | ~0.5 M, release 2026-11-18 |

Both engines are technically capable. OpenMLS wins because it has a proven path to iOS with the same tooling (UniFFI) and a larger user base. mls-rs remains the documented fallback. Because the facade isolates the engine, switching would affect only `circle-mls`.

## Spike evidence (local, 2026-12-09)

`rust/circle-mls/tests/openmls_profile_spike.rs`: **6/6 tests pass** (Linux x86_64, rustc from the session toolchain).

| Test | Profile requirement covered |
|---|---|
| `formation_epoch1_roster_and_authenticator` | MLS-001 §2 / FP-001: raw 16-byte group_id; BasicCredential identity is the raw MemberID. One Add Commit carries all KeyPackages with a populated UpdatePath. Welcome has wire_format 3 with ratchet_tree. Every endpoint is at epoch 1 with the same 32-byte epoch authenticator and the same roster. GroupContext is TLS-serializable. |
| `readiness_exporter_is_group_common_and_does_not_consume_ratchet` | FP-001 §5.4.1: `MLS-Exporter("CIR/async/1/readiness", ctx, 32)` is identical across members; regular messaging still works afterwards. |
| `private_message_with_exact_authenticated_data` | MLS-001 §3: wire_format 2 (PrivateMessage); the exact JCS AAD array is authenticated and returned to the receiver; the verified sender leaf has the expected MemberID. |
| `staged_self_update_survives_reload_and_merges_on_own_echo` | MLS-001 §4/§6: empty-proposal Commit with path, sent as PrivateMessage, not merged at creation. The staged branch survives `MlsGroup::load` (simulated crash) and is merged on own echo. The peer integrates it to the same epoch authenticator. |
| `competing_commit_loses_and_staged_branch_is_discarded` | MLS-001 §4: when a peer's Commit wins the log slot, the local staged branch is cleared and the peer Commit merged; both members converge. |
| `no_previous_epoch_secrets_retained` | MLS-001 §5: with `max_past_epochs(0)`, an old-epoch record does not decrypt. |

**Not covered by the spike (open in `circle-mls` implementation):**
- Atomic persistence of engine state together with the cursor, outbox and application effect in one SQLite transaction (MLS-001 §5/§6). This needs a custom `StorageProvider` on the SDK's own database, transaction-scoped.
- Policy rejection of disallowed proposal and commit types on receive.
- KeyPackage lifetime and single-use rules (FP-001).
- iOS/macOS XCFramework build and device tests (requires Xcode).
- Interop vectors against a second engine; independent crypto review (Q3).

## Consequences

- The SDK build needs a Rust toolchain plus cross-compilation for the `aarch64-apple-ios`, `aarch64-apple-ios-sim` and macOS targets. A prebuilt XCFramework can be attached to SDK releases so that app developers do not need Rust.
- The `CircleSDK` Swift networking and authentication layer (RFC 9421, Content-Digest, JCS) stays pure Swift and does not depend on this crate.
