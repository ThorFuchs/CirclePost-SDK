# SDK-D24 — S15c: Rust SDK `circlepost` and `circlepost-cli`

**Status:** ACCEPTED. The owner accepted every recommendation of §5 on 2026-12-23. All three steps are implemented (§6 to §8).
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

## 6. S15c-1: result

The crate [`rust/circlepost`](../../rust/circlepost/README.md) has the parts of §3.1 and the file store of §3.2. The core gained one method, `Ed25519AuthorizationKey::seed`, so that a store can save a key.

**Findings**

- **Sent once.** `reqwest` sends a request again after some HTTP/2 refusals; that is switched off. `hyper` moves a request to another connection only if the first one took nothing of it. A test with a server that closes the connection after reading a POST sees the request once and reports an unknown outcome.
- **`Content-Length: 0`.** `hyper` sends no length for a POST or PUT without a body, and some proxies answer that with 411. The transport sets the header.
- **Dropped futures.** The turn of a Circle is held by the blocking work, not only by the future. Without that, a dropped send whose engine call still runs collides with the next command. Taking the guard out makes the test `sends_dropped_at_any_moment_are_settled` fail.

**Checks on Linux (2026-12-23)**

- `circlepost`: 41 tests pass, among them a send, pull, self-update, leave, key rotation and formation delivery that are dropped at every request, before and after the server got it. The whole workspace passes; clippy has no findings.
- Interop with the Rust client: 10/10 against CirclePost-Cloudflare `60bd09c` (Node) and CirclePost-Server `290c2d9`. The request table has 306 requests and is identical to that of the Kotlin client on the same day. One of two runs against CirclePost-Server had 307: one more `202` on activation, which depends on when the members poll.
- Client admission (CP-CA-001): passes for `provision` against both servers and for `provision,activation` against CirclePost-Server. The Node server supports tokens on provision only and refuses to start with the second setting.

**Not tested:** macOS and Windows, a server over HTTP/2, a public server with a certificate from the system's roots.

## 7. S15c-2: result

**`SystemKeyStore`** uses `keyring-core` 1.1 with `apple-native-keyring-store` (login keychain), `windows-native-keyring-store` and `zbus-secret-service-keyring-store` 2.0. It is behind the feature `system-keys`, on by default, because a server needs neither it nor the D-Bus client.

- The key is stored as base64url text; KDE Wallet takes no binary data.
- On Windows the entry is local to the computer. The default of the store crate would let it roam with the profile, but a member exists on one device.
- Each call opens a new connection to the Secret Service, so a restarted service does no harm.
- A locked or missing store is an error, never "no key". Both are tested with GNOME Keyring on a private D-Bus (`scripts/system-keys-test.sh`).

**`CircleWatch`** is the pull loop of §3.3. `next` returns an event, an outage (once), its end, or the closed Circle.

- The intervals are 2 s doubling to 60 s, each up to a quarter longer at random. A wake pulls at once, at most once per second, and never before `Retry-After`.
- A Pull runs as a task of its own, so `next` can stand in a `select!`: dropping it neither loses an event nor repeats a request.
- An outage is a transport failure, an answer outside the contract (captive portal, proxy), 429, 503 or a wrong device clock. Every other refusal and a blocked Circle go to the application as an error.
- The engine acknowledges by sequence, and several events can share one. An application takes the fate of its own sends from the outcome of the send or from `intent_state`.

Not tested: KDE Wallet, KeePassXC, the unlock dialogs, a signed macOS application.

## 8. S15c-3: result

[`circlepost-cli`](../../rust/circlepost-cli/README.md) has the commands of §3.4, plus `circle resume` and `circle stop`: a formation takes several people and minutes, so a closed terminal must not end it, and an abandoned one must not leave keys behind.

- **Carrier.** One file per message in the shared directory, named after its SHA-256. A repeated message is the same file, and a terminal that starts later still finds it.
- **Pairing.** By code (CP-PC-001) with the comparison of the four digits, or with the invitation and answer texts of the QR codes, copied by hand.
- **Output.** Codes and messages go to standard output only. Control characters and direction marks from other people are replaced before they reach the terminal.
- **Message format.** That of the demo apps, `circle-chat/1`.

**Changes to `circlepost`**

- **Several processes on one database.** `watch` in one terminal and `send` in another use the same profile. `CircleStorage::open_engine` now takes a lock file per Circle, so that their commands wait for each other as they already did within a process. Without the lock the test `processes_take_turns_on_one_database` fails.
- `CircleEngine::formation_ids` lists the formations of a database. The FFI does not export it.

**Checks on Linux (2026-12-23)**

- Without a server: wrong code, differing digits, a terminal closed in the middle, declined consent, a Circle for another server, three people with texts.
- Whole chats of two and three profiles, with two Circles and parallel terminals, pass against CirclePost-Cloudflare `60bd09c` (Node) and CirclePost-Server `290c2d9`.
- Client admission passes for `provision` against the Node server and for `provision,activation` against CirclePost-Server.

Not tested: a chat between the command line and a demo app, a shared directory on a network drive, a public server.
