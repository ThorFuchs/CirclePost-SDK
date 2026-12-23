# circlepost

The CirclePost SDK for Rust applications on tokio ([SDK-D24](../../docs/decisions/SDK-D24-s15c-rust-sdk-and-cli.md)). The protocol runs in [`circlepost-core`](../circlepost-core/README.md) and the MLS state in [`circlepost-mls`](../circlepost-mls/README.md). This crate adds the transport, the key store and the types that connect them. The names follow the Swift module `CirclePost` and the Kotlin package `org.circlepost`.

It is not published to crates.io.

| Type | Content |
|---|---|
| `CircleStorage`, `CircleEngine` | the engine database in a directory only the user can read; engine calls on tokio's blocking pool |
| `CirclePostClient` | every CirclePost operation as an `async` call |
| `FormationDeliveryDriver` | provision, activation and abort of a formation. The formation itself runs on `CircleEngine::mls`; the application carries its envelopes |
| `CircleMember` | one membership with its keys: open, adopt the formation key, rotate, recover, leave, erase |
| `CircleSession` | send, pull, self-update, resume, leave, events |
| `AuthorizationKeyStore` | trait, with `InMemoryKeyStore` and `PlainFileKeyStore` |
| `AdmissionWallet` | client admission tokens (CP-CA-001) |
| `Transport`, `HttpTransport` | trait, and HTTPS over `reqwest` and `rustls` |

## Use

```rust
use std::sync::Arc;
use circlepost::{CircleStorage, CirclePostClient, CircleMember, DeliveryOrigin, HttpTransport, PlainFileKeyStore};

let engine = CircleStorage::open_engine(directory).await?;
let client = CirclePostClient::new(DeliveryOrigin::parse("https://delivery.example")?, HttpTransport::new()?);
let keys = Arc::new(PlainFileKeyStore::open(directory.join("keys"))?);

let member = CircleMember::open(engine, client, formation_id, keys).await?;
let session = member.session().await?;
session.send("Hallo", Some("intent-1")).await?;
session.pull().await?;
for event in session.events().await? {
    // Store the event first, then acknowledge it.
    session.acknowledge(event.sequence).await?;
}
```

## What to know

- **`PlainFileKeyStore` does not encrypt.** Each key is a file that only the user can read (mode 0600 on Unix). It is meant for servers and tests. The key store of the operating system follows in S15c-2.
- **Dropped futures.** A dropped call stops as after a crash. `resume_pending`, `leave` or `CircleMember::recover` settles what was open.
- **One command at a time.** Commands on one Circle wait for each other within a process. Do not open one database from two processes.
- **Transport.** No redirects, retries, cookies or system proxy. The roots are those of the operating system; `HttpTransport::builder()` adds others and sets a proxy.
- **`rusqlite` 0.40.** An application that links another `rusqlite` version cannot be built together with this crate (SDK-D23).

## Tests

```bash
cargo test --manifest-path rust/Cargo.toml -p circlepost
CIRCLE_INTEROP_CLIENT=rust scripts/circle-s04-interop.sh <circlepost-cloudflare checkout>
CIRCLE_INTEROP_PROVIDER=swift CIRCLE_INTEROP_CLIENT=rust scripts/circle-s04-interop.sh <circlepost-server checkout>
```
