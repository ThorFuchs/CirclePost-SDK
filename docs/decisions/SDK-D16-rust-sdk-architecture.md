# SDK-D16 — Rust SDK architecture and `circlepost-*` names

**Status:** PROPOSED (2026-12-12). Not in force until the owner approves it. Items 1–7 record what the owner already agreed in conversation; the questions in §Open owner decisions are not yet decided.
**Date:** 2026-12-12
**Baseline:** CirclePost `0.1.0-draft.23`, frozen baseline F2 (CP-E02 in force). This record changes no wire format, no CirclePost document and no CP-FP-001 transcript.
**Settles:** SDK-D14 item 3. That item kept module and package names (`CircleSDK`, `circle-mls`, `org.circle.*`) and the remaining `Provider` names until this decision, so that applications rename only once more.

## Context

The SDK has two full client stacks today, Swift and Kotlin. Both call one Rust engine, `rust/circle-mls`, through UniFFI. The Rust engine holds MLS (OpenMLS 0.9.2), formation (CP-FP-001), the session state machine and the admission token core (SDK-D15). The CirclePost layer (wire types, RFC 9421 signing, JCS, error mapping, typed client for every operation) exists twice, in Swift and in Kotlin.

| Layer | Lines (2026-12-12) |
|---|---|
| `rust/circle-mls` | ~3.5k, plus ~3.4k in `formation/` |
| Swift `CircleSDK` / `CircleCore` / `CircleFormation` | 2561 / 521 / 449 |
| Swift `CircleChatKit` / `CircleChatSQLite` | 1071 / 311 |
| Kotlin `circle-sdk` / `circle-core` | 2395 / 868 |

Desktop clients (macOS, Linux, Windows) and a terminal client need a third stack. The owner decided that this stack is Rust and that there is no browser SDK.

## Decision

### 1. Rust is the third full SDK; no browser SDK

- Rust, Swift and Kotlin are the three full SDKs.
- There is no WASM/browser SDK. No key, no MLS state and no CirclePost signing runs in a browser. A web UI is only a view onto a local Rust process (items 5 and 6).

### 2. Crates

All crates live in one Cargo workspace under `rust/`. Names use the `circlepost-` prefix; the names were free on crates.io when checked.

| Crate | Role | I/O | Replaces |
|---|---|---|---|
| `circlepost-mls` | CP-MLS-001 engine facade over OpenMLS (unchanged scope) | SQLite only | `circle-mls` (rename) |
| `circlepost-core` | Sans-I/O protocol core: wire types, JCS, RFC 9421 request signing and response checks, error mapping, formation (CP-FP-001), code pairing (CP-PC-001), session (Append, Pull, Leave, closure, rotation, retention gaps), client admission (CP-CA-001), local profiles (CSDK-LP-001) | none: no network, no async, no clock, no randomness of its own | the Swift and Kotlin CirclePost and session layers, `formation_api`, `provider.rs` |
| `circlepost` | The async Rust SDK for applications (tokio) | network, files, OS secrets | — |
| `circlepost-ffi` | UniFFI surface of `circlepost-core` for Swift and Kotlin | none | the UniFFI part of `circle-mls` |
| `circlepost-localhost` | Optional hardened loopback HTTP server for a local web UI (item 5) | loopback socket | — |
| `tauri-plugin-circlepost` | Tauri v2 plugin: commands and events, no open port (item 6) | IPC | — |
| `circlepost-cli` | Developer and test tool; later the base of the terminal client | terminal | — |
| `circlepost-chat` | Chat library: the message format of `CircleChatKit` and a chat store, so desktop and iPhone chat in the same Circle | none | — |

`circlepost-chat` is an application library, not part of the SDK contract. The SDK stays usable by any application (see *Consumer independence* in the README).

### 3. `circlepost-core` is sans-I/O

The core never performs I/O. It is driven by an effect loop:

1. The caller passes an input: an application command (`send`, `leave`, `startFormation`, …), an HTTP response, a carrier message or `tick(now)`.
2. The core updates its state in one SQLite transaction and returns effects: HTTP requests to send (fully signed), carrier messages, timers (`wakeAt`), and events for the application.
3. The caller performs the effects and feeds the results back.

Reasons:
- There is no async across FFI. Swift and Kotlin drive the same loop with URLSession/OkHttp and their own concurrency.
- Every protocol rule is tested deterministically, with fixtures and without a network.
- The same core runs in tokio, in a Tauri process, in a CLI and in tests.

Injected interfaces (synchronous traits; UniFFI callback interfaces where a platform provides them):

| Trait | Purpose | Default |
|---|---|---|
| `Store` | Engine and session state | SQLite (`rusqlite`, bundled), inside the core |
| `KeyStore` | CirclePost authorization keys and other secrets, per profile key namespace (CSDK-LP-001) | none in the core; each SDK provides one |
| `Clock` | Current time | passed with every input (`now`) |
| `Rng` | Randomness | OS CSPRNG; fixed seed in tests |
| `Carrier` | Out-of-band transfer of formation envelopes (QR, nearby, network) | the application |
| `AdmissionSource` | Enrollment and attestation inputs for CP-CA-001 issuance | the application |

HTTP is not a trait of the core: requests and responses are effects and inputs. The transport belongs to each SDK.

### 4. `circlepost` (Rust SDK)

- Runtime: **tokio only** (owner decision). No runtime abstraction.
- Transport: `reqwest` with rustls; no redirects, no silent retries, bounded bodies, `Cache-Control: no-store` behaviour as in the Swift and Kotlin transports.
- Secrets: the `keyring` crate (macOS Keychain, Windows Credential Manager, Linux Secret Service), with a file key store for headless use.
- Pull: an adaptive pull loop (short interval while a Circle is active, backing off when idle, honouring `Retry-After`). CirclePost has no long-poll or wait parameter; long-polling would need an erratum and is not part of this decision.
- Features: `reqwest`, `sqlite`, `keyring` (all default), so that embedders can replace any of them.
- API: one `CirclePostClient` per profile; `circles()`, `send()`, an event stream, and the formation flow (create, join, code pairing, QR text).

### 5. `circlepost-localhost` (optional)

For a browser UI on the same machine. The security shell is always compiled in; only the generic App API is behind a feature (owner decision).

Security shell:
- binds to `127.0.0.1` (and `::1`) only, on a random port;
- a single-use, short-lived token in the opened URL is exchanged for a session cookie (`HttpOnly`, `SameSite=Strict`, `Path=/`); the token is then void;
- exact `Host` check (`127.0.0.1:<port>`, `localhost:<port>`) against DNS rebinding;
- exact `Origin` check on every state-changing request and on WebSocket upgrade; no CORS;
- headers: `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`;
- the UI is embedded in the binary; no files are served from disk.

Feature `app-api`: a generic local API (list Circles, send, events over WebSocket or SSE, the formation flow). Applications with their own local API leave the feature off and mount their own routes inside the shell.

### 6. `tauri-plugin-circlepost`

Tauri v2 plugin: commands and events over Tauri IPC, with v2 permissions. It opens no port. It is the recommended route for desktop apps; `circlepost-localhost` is for setups without a webview shell.

### 7. Platform limits for desktop and terminal clients

- Client admission: enrollment tokens only. Desktop platforms have no App Attest or Android Key Attestation.
- Pull only: there is no desktop push in this decision.
- One device per membership, as on iOS and Android.

Left open on purpose (application concerns, not SDK): UI, QR rendering and webcam scanning, the application message format beyond `circlepost-chat`, an application's own local API, desktop push, multiple devices per person.

### 8. Swift and Kotlin move onto `circlepost-ffi`

`circlepost-ffi` replaces the Swift and Kotlin protocol layers step by step. The platform SDKs keep only what needs the platform:

| Kept in Swift / Kotlin | Moves to `circlepost-core` |
|---|---|
| Transport (URLSession / OkHttp) | wire types, signing, response checks, error mapping |
| `KeyStore` (Keychain / Android Keystore) | formation driver, session, rotation, leave |
| App Attest / Key Attestation | admission token handling (already in Rust) |
| Push registration and wake-up | profile rules (CSDK-LP-001) |
| Nearby carriers (MultipeerConnectivity, …) | code pairing |

Trade-off: today Swift and Kotlin are two independent client implementations of CirclePost. After the move there is one client protocol implementation. Mitigations:
- the CirclePost-Spec test vectors and fixtures run against `circlepost-core` byte-exact;
- interop stays real: two independent servers (CirclePost-Server in Swift, the Node harness in CirclePost-Cloudflare) are exercised by the interop suite;
- the Swift and Kotlin layers are retired only when the same interop suite passes through `circlepost-ffi` with identical per-status and per-code request tables.

### 9. Names in Swift and Kotlin

Renamed once, together with the move to `circlepost-ffi`:

| Today | New |
|---|---|
| Swift package products `CircleSDK`, `CircleCore`, `CircleFormation` | `CirclePost` (one product over `circlepost-ffi`), `CirclePostFormation` if a separate product stays |
| `CircleChatKit`, `CircleChatSQLite` | `CirclePostChat`, `CirclePostChatSQLite` |
| Kotlin `org.circle.*`, Gradle modules `circle-sdk`, `circle-core`, `circle-mls` | `org.circlepost.*`, `circlepost`, `circlepost-ffi` |
| `FormationProviderDriver`, `FormationProviderRun`, `FormationProviderError` (Swift and Kotlin) | `FormationDeliveryDriver`, `FormationDeliveryRun`, `FormationDeliveryError` |
| `ProviderRequest` | `DeliveryRequest` |
| Rust `provider.rs`, `formation/provider.rs` | `delivery.rs`, `formation/delivery.rs` |

"Circle" stays as the product term for a group (`Circle`, `CircleID`, `CircleSession`). Only the SDK and package names carry `CirclePost`.

### 10. Sprint plan

| Sprint | Content |
|---|---|
| S15a | Workspace and renames: `circlepost-mls`, `circlepost-core` skeleton, effect loop, wire types, RFC 9421 signing and JCS against the Spec fixtures |
| S15b | Session and formation in `circlepost-core` (from `circle-mls` and the Swift layer); code pairing CP-PC-001 (was S16) |
| S15c | `circlepost` (tokio, reqwest, keyring), `circlepost-cli`; interop suite with the Rust client against both servers |
| S15d | `circlepost-chat`, `circlepost-localhost`, `tauri-plugin-circlepost`; examples `circlepost-chat-web` (one UI with a Tauri bridge and an HTTP bridge), `circlepost-chat-tauri`, `circlepost-chat-local`; desktop ↔ iPhone in one Circle |
| S16 | `circlepost-ffi`; Swift onto the FFI, names of item 9; iOS app on the new XCFramework |
| S17 | Kotlin onto the FFI; Android demo chat, iOS ↔ Android (was S19) |
| S18 | Linux terminal chat on `circlepost-cli` (replaces the SwiftTUI plan of SDK-D12) |
| S19 | Network carrier (DNS-SD + TCP) for desktop and Android (was S15) |
| S20 | LAN TLS with a local CA, real devices (unchanged) |

The macOS SwiftUI chat app (old S17) is covered by `circlepost-chat-tauri`; a native SwiftUI app can follow on top of S16.

## Consequences

- One protocol implementation for three platforms; new errata are implemented once.
- Desktop and terminal clients exist without a browser crypto stack.
- Swift and Kotlin applications rename once (item 9), not repeatedly.
- SDK-D12 (SwiftTUI) is superseded for the terminal client.
- The loss of a second independent client implementation is accepted, under the mitigations of item 8.
- Nothing is published to crates.io, npm, Maven or a package index by this decision.

## Open owner decisions

1. **Name of the SDK crate:** `circlepost` (recommended: `use circlepost::…`) or `circlepost-sdk`.
2. **Swift product layout:** one product `CirclePost`, or keep separate products (`CirclePost`, `CirclePostFormation`).
3. **Migration order:** Swift first (S16, recommended: the iOS demo exists) or Kotlin first.
4. **SDK-D12:** mark it superseded by this record for the terminal client.
