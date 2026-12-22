# SDK-D24 — S15c: Rust SDK `circlepost` and `circlepost-cli`

**Status:** PROPOSED. Nothing is implemented. §5 needs the owner's decision.
**Date:** 2026-12-22
**Baseline:** CirclePost `0.1.0-draft.23`, F2, errata CP-E03 to CP-E12. This record changes no wire format.
**Implements:** [SDK-D16](SDK-D16-rust-sdk-architecture.md) §4 and step S15c of its §10.

## 1. Starting point

- `circlepost-core` holds the client, the session and formation without I/O. `circlepost-mls` holds the engine with SQLite. Swift and Kotlin already run on both through `circlepost-ffi`, so every protocol rule this step needs exists and is covered by interop tests.
- A Rust application can use both crates directly today, but must write its own transport, key store and command loop.

## 2. Steps

| Step | Content | Check |
|---|---|---|
| **S15c-1** | Crate `circlepost`: transport, key store for files, storage directory, client, Circle session, formation delivery, admission tokens | unit tests against an in-memory provider; interop with the Rust client against both servers |
| **S15c-2** | Key store of the operating system; pull loop with an event stream | unit tests with a paused clock; Secret Service in a container; macOS and Windows on CI runners |
| **S15c-3** | `circlepost-cli` | a scripted chat of two profiles against both servers |

One pull request per step.

## 3. Design

### 3.1 Crate `circlepost`

It has the parts of the Swift module `CirclePost`, with the same names where Rust allows it:

| Part | Content |
|---|---|
| `CirclePostClient` | every CirclePost operation, over the core client |
| `CircleSession` | `send`, `pull`, `leave`, key rotation, resume, over the core session |
| `CircleMember`, `CircleStorage` | one membership with its key; the directory layout |
| `FormationDeliveryDriver` | provision and activation. The formation itself stays with the engine, and the carrier with the application |
| `AuthorizationKeyStore` | trait; a file store in S15c-1, the system store in S15c-2 |
| `Transport` | trait; the default uses `reqwest` |

- **Blocking work.** Engine calls write to SQLite with `synchronous=FULL`. They run on tokio's blocking pool, and a Circle runs one command at a time.
- **Cancellation.** A dropped future may stop between a request and its result. The engine then still holds the attempt, and `resume` settles it, as after a crash. A test drops each command at every step.
- **Transport.** `rustls` only, no redirects, no retries, no cookies, no proxy unless the application sets one, bounded bodies. A request that may have been sent is reported as an unknown outcome. `reqwest` retries some failed requests by itself on reused connections; S15c-1 has to show with a test that a prepared request is sent once.
- **TLS roots.** The certificate store of the operating system, plus roots the application adds (needed for S20).

### 3.2 Keys

- **File store.** One file per key, readable only by the user (mode 0600), written to a new file, synced and renamed. The key is **not encrypted** on disk. This is stated in the API name (`PlainFileKeyStore`) and the documentation. It is for servers and tests.
- **System store.** macOS Keychain, Windows Credential Manager, Linux Secret Service, through `keyring-core` and one store crate per platform. The keyring project recommends this over its `keyring` crate, which SDK-D16 §4 names, for applications that need the full interface. If the system store is not available, that is an error. The SDK never falls back to the file store by itself.

### 3.3 Pull loop

It starts at 2 s after activity, doubles to 60 s when idle, adds jitter, and never asks earlier than `Retry-After` allows. The application can wake it. Events arrive in order and are acknowledged by the application; an event that was not acknowledged comes again after a restart.

### 3.4 `circlepost-cli`

A developer tool, not an end-user product: `profile`, `circle new|join|list`, `send`, `pull`, `watch`, `leave`. Two terminals exchange formation envelopes through a shared directory or by typed code over the same directory; the network carrier for desktops stays in S19. Codes, keys and message texts never go into logs.

## 4. Limits

- `rusqlite` stays at 0.40 (SDK-D23). An application that links another `rusqlite` version cannot be built together with this crate, because Cargo allows one `libsqlite3-sys` per program.
- Nothing is published to crates.io in this step.
- No desktop push, no attestation, one device per membership (SDK-D16 §7).

## 5. Questions for the owner

1. **Steps and scope of §2.** Recommended: yes.
2. **File store without encryption, only by explicit choice (§3.2).** Alternative: a password for the file, which a server or a test would then have to store next to it. Recommended: without encryption, with the plain name.
3. **CLI scope (§3.4): developer tool.** Alternative: polish it as a chat for end users now, which S18 plans anyway. Recommended: developer tool.
