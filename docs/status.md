<!-- description: What has been tested, on which platform, and what has not. -->
# Status

There is a first pre-release for Swift but no supported release, and no conformance or security claim. This page lists what ran and where. A simulator or an emulator is not a device, and nothing here has run on a real phone.

## At a glance

| Part | Tested on | Not tested yet |
|---|---|---|
| Swift SDK | Linux, macOS, iOS simulator | a real iPhone |
| Kotlin SDK | JVM on Linux, Android emulator | a real Android device |
| Rust SDK and command line | Linux; without a server also Windows and macOS | |
| Demo chats for iOS, Android and computers | iOS simulator, Android emulator, two windows, two browsers and two terminals on Linux | an iPhone and an Android phone in one Circle |

The [conformance catalogue](https://github.com/ThorFuchs/CirclePost-Spec/tree/main/conformance) has 235 cases. All of them are NOT_RUN: the tests below are the project's own and do not count as a conformance run.

## Verified so far

- **Swift: 51/51 tests pass on Linux (Swift 6.4.3), on macOS 27.3 and on the iOS 27.2 simulator (Xcode 27.2).** They include:
  - a byte-exact reproduction of the specification's RFC 9421 Ed25519 signature vector (same signature base and, on Linux, the same signature bytes);
  - parity of the generated wire contract with the F1 `wire-contract.json`;
  - response-contract cases: no-store, content coding, redirects, unknown status or code, media type, Problem status and cursor fields, the 401 challenge and `Retry-After`;
  - discovery compatibility and request-consistency checks on receipts, pages and rotation status;
  - URLSession against a loopback server: redirect not followed, oversize body refused (declared and streamed), cookies neither stored nor sent, `Accept-Encoding: identity`.
- **`circlepost-core` (S15a, S15b, S16a): 94/94 tests pass on Linux** (S15a: 50; S15b-1 adds the 14 moved formation-vector tests, 3 delivery-exchange tests and 13 session tests against a fake engine; S15b-2 adds 7 CP-PC-001 code-pairing tests and the 6 CPace draft-21 B.3 vector tests of [SDK-D19](decisions/SDK-D19-cpace-admission-code-pairing.md); S16a adds 1 test that formation randomness comes from the injected `Rng`, [SDK-D20](decisions/SDK-D20-s16a-code-pairing-ffi-formation-rng.md)) (cargo 1.97.0, clippy `-D warnings` clean). They reproduce the specification's RFC 9421 signature vector byte-exactly (same base and same signature), the JCS fixture, every decoded fixture and the edition-F2 wire contract, and port the Swift encoding, response-contract, model and client cases ([SDK-D17](decisions/SDK-D17-s15a-rust-workspace-and-core.md)).
- **OpenMLS engine-fit spike: 6/6 tests pass.** They cover formation to epoch 1, the readiness exporter, exact AAD, staged commit with crash reload and own echo, a lost commit race, and no retained past-epoch secrets.
- **`circlepost-mls` facade: 14/14 tests pass** (`tests/facade.rs`, clippy `-D warnings` clean). They cover:
  - formation with bound roster, KeyPackage lifetime and Welcome checks, and rollback of failed formation;
  - application records, own echo, delivery and the event queue;
  - the single unresolved attempt and the reconciled-head rule;
  - losing attempts and competing commits resolved by log order, and self-update merged on its own echo;
  - sticky blocks on stale epochs, relabelled positions (AAD), forged metadata and framing;
  - receipt checks, state surviving a reopen with a staged commit, and closure through erase.
- **Formation primitives (CP-FP-001): 12/12 tests pass** (`rust/circlepost-core/tests/formation.rs` since S15b, clippy `-D warnings` clean). The Rust core reproduces the frozen F02A and F02B review vectors of `cda-f1` byte-exactly:
  - the commitment graph for 2, 3, 5 and 8 members;
  - both QR texts, the pairing transcript, every transfer and envelope digest, the relay and the full fixture digest;
  - RFC 9180 A.1.1;
  - the 12 raw-JSON and 14 envelope negatives.

  It also covers strict Ed25519 and X25519 admission ([SDK-D02](decisions/SDK-D02-formation-in-rust-core.md), accepted).
- **Pairing and binding state machine (CP-FP-001 §3, §5.3.1): 18/18 tests pass** (`rust/circlepost-mls/tests/pairing.rs`). They cover:
  - both roles, durable in the same SQLite database;
  - full runs with 3 and 8 people;
  - exact duplicate replies, conflict halt, reopen, clock regression, expiry and reissue;
  - all 7 F02B pairing mutations against the real implementation.
- **Swift bindings: 3/3 smoke tests pass on Linux, natively on macOS 27.3 (Apple Swift 6.4.2) and, through the `CircleMLS` product and the XCFramework, on the iOS 27.2 simulator.** They cover formation plus a message round trip, error mapping across the FFI, and a file-backed reopen with a staged self-update. A fourth test (Linux so far) runs a complete CP-FP-001 pairing across the FFI.

- **Two-endpoint interop (S04): 2/2 tests pass on Linux** against the CirclePost repository's loopback harness of the unchanged candidate `NamespaceAdmission`/`DeliveryStore` (`scripts/circle-s04-interop.sh <CirclePost checkout>`): formation activation, Append/Fetch both ways, a self-update Commit, a `head_changed` conflict and an exact Append retry after a lost reply.
- **Circle lifecycle (S05): 4/4 interop tests pass on Linux** against the same harness with its loopback test control:
  - three members;
  - key rotation, including resume and refusal of the old key;
  - a provider restart between a stored Append and its reply;
  - Leave/closure with exact receipt replay and 410 for late sends;
  - a retention gap blocked without skipping;
  - the 404 after closedAt + R.
- **Gaps closed (S06): 8/8 interop tests pass on Linux**, one fresh harness per test:
  - formation abort after provisioning;
  - expiry of a pending key rotation;
  - per-Member rate limits on both lanes with `Retry-After`;
  - a Circle of 8 members.

This is local evidence only. It is not CirclePost conformance, not native-device evidence and not an independent review.
