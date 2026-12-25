# circlepost

The CirclePost SDK for Rust applications on tokio ([SDK-D24](../../docs/decisions/SDK-D24-s15c-rust-sdk-and-cli.md)). The protocol runs in [`circlepost-core`](../circlepost-core/README.md) and the MLS state in [`circlepost-mls`](../circlepost-mls/README.md). This crate adds the transport, the key store and the types that connect them. The names follow the Swift module `CirclePost` and the Kotlin package `org.circlepost`.

It is not published to crates.io: use it from Git with the tag of a version.

| Type | Content |
|---|---|
| `CircleStorage`, `CircleEngine` | the engine database in a directory only the user can read; engine calls on tokio's blocking pool |
| `CirclePostClient` | every CirclePost operation as an `async` call |
| `FormationDeliveryDriver` | provision, activation and abort of a formation. The formation itself runs on `CircleEngine::mls`; the application carries its envelopes |
| `CircleMember` | one membership with its keys: open, adopt the formation key, rotate, recover, leave, erase |
| `CircleSession` | send, pull, self-update, resume, leave, events |
| `CircleWatch` | keeps pulling and hands out new events; reports an outage once and ends with the Circle |
| `AuthorizationKeyStore` | trait, with `SystemKeyStore` (macOS keychain, Windows Credential Manager, Secret Service), `PlainFileKeyStore` and `InMemoryKeyStore` |
| `AdmissionWallet` | client admission tokens (CP-CA-001) |
| `Transport`, `HttpTransport` | trait, and HTTPS over `reqwest` and `rustls` |

## Use

```rust
use std::sync::Arc;
use circlepost::{CircleStorage, CirclePostClient, CircleMember, DeliveryOrigin, HttpTransport, SystemKeyStore, CircleWatch, WatchUpdate};

let engine = CircleStorage::open_engine(directory).await?;
let client = CirclePostClient::new(DeliveryOrigin::parse("https://delivery.example")?, HttpTransport::new()?);
let keys = Arc::new(SystemKeyStore::open("org.example.chat")?);

let member = CircleMember::open(engine, client, formation_id, keys).await?;
let session = member.session().await?;
session.send("Hallo", Some("intent-1")).await?;

let mut watch = CircleWatch::new(session.clone());
loop {
    match watch.next().await? {
        // Store the event first, then acknowledge it.
        WatchUpdate::Event(event) => session.acknowledge(event.sequence).await?,
        WatchUpdate::Interrupted(_) | WatchUpdate::Restored => {}
        WatchUpdate::Closed { .. } => break,
    }
}
```

## What to know

- **`PlainFileKeyStore` does not encrypt.** Each key is a file that only the user can read (mode 0600 on Unix). It is meant for servers and tests; an application on a person's computer uses `SystemKeyStore`. Neither replaces the other by itself: without a system store, `SystemKeyStore::open` fails.
- **Feature `system-keys`**, on by default, adds `SystemKeyStore` and its dependencies. A server can turn it off.
- **Dropped futures.** A dropped call stops as after a crash. `resume_pending`, `leave` or `CircleMember::recover` settles what was open.
- **One command at a time.** Commands on one Circle wait for each other, also between processes that open the same directory with `CircleStorage` (on a local disk).
- **Transport.** No redirects, retries, cookies or system proxy. The roots are those of the operating system; `HttpTransport::builder()` adds others and sets a proxy. A private CA and the certificates it signs need different names, or Windows refuses them.
- **`rusqlite` 0.40.** An application that links another `rusqlite` version cannot be built together with this crate (SDK-D23).

## Tests

```bash
cargo test --manifest-path rust/Cargo.toml -p circlepost
scripts/system-keys-test.sh   # writes to the system's key store; on Linux to one of its own
CIRCLE_INTEROP_CLIENT=rust scripts/circle-s04-interop.sh <circlepost-cloudflare checkout>
CIRCLE_INTEROP_PROVIDER=swift CIRCLE_INTEROP_CLIENT=rust scripts/circle-s04-interop.sh <circlepost-server checkout>
```
