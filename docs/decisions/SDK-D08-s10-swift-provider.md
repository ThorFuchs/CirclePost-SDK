# SDK-D08 — S10: Local development provider in Swift

**Status:** ACCEPTED as a local development provider for Linux, macOS and the iOS simulator (as the clients' counterpart). It is not a reference implementation, makes no conformance claim and is not deployed.
**Date:** 2026-12-10 (owner decision: local reference provider in Swift with Hummingbird and Swift-SQLite)

## Decision

1. **Monorepo.** The provider lives in Circle-SDK under `provider/`, as its own Swift package. The SDK package does not depend on it, and the provider does not depend on the SDK. That keeps the provider an independent second implementation of the wire behaviour. The later steps build on it:

   | Step | Content |
   |---|---|
   | S11 | macOS SwiftUI monitor app that starts the provider and shows metadata only (Circles, operations, members, status), never contents |
   | S12 | Kotlin SDK |
   | S13 | iOS demo chat |
   | S14 | Android demo chat, iOS ↔ Android |
   | S15 | LAN TLS with a local CA, real devices |

2. **Stack.**
   - HTTP: Hummingbird 2.29.0 on SwiftNIO 2.106.0.
   - Database: the owner's Swift-SQLite 1.5.1. Each request runs in one `writeOrRollback` transaction.
   - JSON: the owner's Swift-JSON 1.11.0. It is strict on duplicates, surrogates and control characters, and it writes RFC 8785. The CDA profile adds the rest: depth 16, 128 members, canonical safe integers.
   - Signatures: swift-crypto 5.2.0 (CryptoKit on Apple platforms, BoringSSL on Linux).
   - `Package.resolved` is committed.
3. **Port, not a new design.** The core (`CircleProvider`) is a port of the Node S04 local provider harness and the candidate modules of Circle-Delivery-API: `classifyRawTarget`, request authentication, formation descriptor, first provision, namespace admission, delivery store and service offer. The Node harness stays the reference: where the two differ, Node is right. The eight known differences are listed in [provider/README.md](../../provider/README.md). None of them shows on the wire in the interop suite.
4. **Strict Ed25519 public keys.** CryptoKit has no strict key check, so the provider implements one in its own field and point arithmetic:
   - canonical encoding;
   - not the identity;
   - prime-order subgroup;
   - re-encoding equals the input.

   It agrees with noble-curves 2.4.0 (the Node harness's library) on 640 recorded vectors: 121 valid, 519 invalid.
5. **Metadata event stream.** `CircleProvider.events` reports each answered request with time, method, operation, Circle, member, status, problem code, sequence, payload size and Circle state. It never carries contents. This is the interface for the S11 monitor app.
6. **The interop script selects the provider.** `CIRCLE_INTEROP_PROVIDER=swift|node`, default `node`. The Swift provider takes the same command line as `server.mjs` (`--capabilities`, `--origin`, `--port`, `--control-port`, `--dir`) and prints the same start line, with `"implementation":"swift"`.
7. **CI.** The new job `provider-linux` runs `swift test --package-path provider` in `swift:6.4-noble`.

## Evidence (2026-12-10)

Both providers ran against the same specification checkout, CDA `a7e4532` (F1).

- **Linux** (Swift 6.4.3, Node v22.23.5):
  - `swift build` of the provider: no warnings;
  - `swift test --package-path provider`: 10 tests in 4 suites pass, including all 640 noble agreement vectors;
  - interop with `CIRCLE_INTEROP_PROVIDER=swift`: **9 of 9**, 313 requests;
  - interop with the Node harness: **9 of 9**, 313 requests.
- **The two providers answered the same.** Both runs give the same count per status, method, route and problem code, including the 429, 410, 409 and 403 answers.
- **macOS** (Xcode 27.2, Apple Swift 6.4.2):
  - `swift test --package-path provider`: 10 tests in 4 suites pass, here with CryptoKit;
  - interop with the Swift provider: **9 of 9**, 313 requests.
- **iOS 27.2 simulator** ("iPhone 18 Pro Max"): the SDK interop tests ran under `xcodebuild` against the Swift provider on the Mac: **9 of 9**, 313 requests.
- **Same answers on every platform.** The provider-observed table (count per status, method, route and problem code) is byte-identical in all four runs: Swift on Linux, Node on Linux, Swift on macOS, and Swift with the iOS simulator. SHA-256 `a441f8268bef342f06bdb3b2be154826909e697f9fa0ae3337297444f8127654`.
- No Rust change, so the XCFramework from `2c9d72a` still applies.

## Not covered yet (NOT_RUN)

- Integrity self-audit, retirement, and the batched retention expiry of the Node harness. These are differences 3, 4 and 6 in the README.
- Crafted signatures on which cofactorless verification and ZIP-215-off noble verification could disagree.
- TLS. The provider speaks plain HTTP/1.1 on loopback (S15).
- Push, Circle capacity, the daily Append budget and the key budget over HTTP, as for the Node harness.
- Independent review.
