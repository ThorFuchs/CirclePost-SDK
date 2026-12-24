# circlepost-chat

A chat app for computers without its interface ([SDK-D26](../../docs/decisions/SDK-D26-s15d-desktop-chat.md)): it forms Circles, keeps the messages, sends and receives. The counterpart of `CircleChatKit` in Swift and `kotlin/circlepost-chat`, and an example, not a product.

```rust
let keys = Arc::new(SystemKeyStore::open("org.example.chat")?);
// Whoever invites chooses the server: refuse here what the app should not talk to.
let client: ClientFactory = Arc::new(|origin| Ok(CirclePostClient::new(origin, HttpTransport::new()?)));
let device = ChatDevice::open(directory, keys, Carrier::open(Way::Lan)?, client).await?;

let mut states = device.state();
device.run(Command::EnterCode { code: "123-ABCD-EFGH".into() }).await?;
while states.changed().await.is_ok() {
    show(&states.borrow_and_update());
}
```

- **`Command`** is what a person does, **`State`** is everything there is to show. Both are also JSON, so that a window and a browser use the same set. No key, MLS state or credential is in them.
- **It asks no questions.** Where a person must decide, the state says so (`Stage::Consent`, `SlotPairing::Compare`) and the device waits.
- **`Circle::revision`** changes with the messages of a Circle; then ask for them with `Command::Messages`.
- **`FormationHub`** is the part that forms Circles, for programs with a flow of their own. `circlepost-cli` uses it.

## Good to know

- Names and texts come from other people. Show them as text, never as markup.
- `Delivery` says what is known about an own message: `NotSent`, `Sending`, `Stored`, `Failed`. `Stored` does not mean that anybody has read it. Only the person sends a message again (`Command::SendAgain`).
- A typed code that was wrong is used up, and the other device does not notice: the person there offers a new one.
- The directory belongs to one running program. The engine database and `chat.sqlite` are readable only by the user and **not encrypted**. Keep them out of backups.
- Servers that admit only known clients (CP-CA-001) are not supported.

## Tests

`cargo test -p circlepost-chat`. `tests/device.rs` runs two and three devices in one process with a provider in memory; one of the tests uses the real network interfaces.
