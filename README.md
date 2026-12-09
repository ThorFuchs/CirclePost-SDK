# Circle-SDK

Native SDK for accountless, local-first, end-to-end encrypted Circles on the Circle Delivery API (CDA).

**Status:** CIR-S00 bootstrap. The owner authorized SDK implementation on 2026-12-09. The SDK targets the frozen CDA baseline **F1** (edition `0.1.0-draft.20`, frozen 2026-12-09). There is no supported release yet, and no conformance or security claim.

## One specification, multiple implementations

[Circle-Delivery-API](https://github.com/ThorFuchs/Circle-Delivery-API) owns the language-independent normative contracts: CDA-0001 and its profiles, the MLS profile CDA-MLS-001, OpenAPI, test vectors and the reference provider. This repository implements them and defines no competing wire protocol. Questions about the specification are resolved upstream.

## Layout

| Path | Content |
|---|---|
| `Package.swift`, `Sources/CircleSDK` | Swift package `CircleSDK` (iOS 17+, macOS 14+, Linux for CI) |
| `Sources/CircleSDK/Auth` | RFC 9421 Ed25519 request signing with the CDA component and parameter order, RFC 9530 `Content-Digest`, Circle-scoped authorization keys |
| `Sources/CircleSDK/HTTP` | Pinned provider origin, canonical target grammar (CDA-AP-001 §13), the 12 CDA operations |
| `Sources/CircleSDK/Encoding` | Canonical base64url, 16-octet identifiers, `m1` message IDs, exact UInt64 decimals, strict bounded JSON parser, RFC 8785 JCS |
| `Sources/CircleSDK/Model` | Strict response models (LogHead, AppendReceipt, LogMessage, MessagePage, LeaveReceipt, Problem) |
| `Tests/CircleSDKTests` | Tests against byte-exact specification fixtures (see `Fixtures/README.md`) |
| `rust/circle-mls` | CDA-MLS-001 engine facade over OpenMLS; to be bound to Swift with UniFFI ([SDK-D01](docs/decisions/SDK-D01-mls-engine.md), accepted) |

## Build and test

```bash
swift test
```

```bash
cargo test --manifest-path rust/circle-mls/Cargo.toml
```

## Verified so far

- **Swift: 16/16 tests pass on Linux (Swift 6.4.3).** They include a byte-exact reproduction of the specification's RFC 9421 Ed25519 signature vector: the same signature base and, on Linux, the same signature bytes.
- **OpenMLS engine-fit spike: 6/6 tests pass.** They cover formation to epoch 1, the readiness exporter, exact AAD, staged commit with crash reload and own echo, a lost commit race, and no retained past-epoch secrets.

This is local evidence only. It is not CDA conformance, not native-device evidence and not an independent review.

## Roadmap

| Step | Content | State |
|---|---|---|
| S00 | Package, transport-independent CDA signing and encoding, MLS engine decision | in progress |
| S01 | URLSession transport (no-store, no redirects, retry with fresh proof), error mapping, Fetch/Append/Head/Leave client | next |
| S02 | `circle-mls` facade: formation, framed log records, ordered receive, staged commits; transactional SQLite storage; UniFFI XCFramework | next |
| S03 | Asynchronous formation (CDA-FP-001): QR/OOB transfer, JCS commitments, activation | planned |
| S04 | Two-endpoint Core/Pull interop against a local reference provider | planned |

## Consumer independence

EquiVetica is an intended consumer, not a normative dependency. The SDK must stay usable by any application.
