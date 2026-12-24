<!-- description: Send, pull and acknowledge in an app, and keep watching for new messages. -->
# Sessions

A session is how one member reads and writes one Circle. It holds no state of its own: everything lasting is in the engine database. You can create one whenever you need it.

<!-- tabs -->

### Swift

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#member -->
```swift
let member = try await anna.chat(circle.formationID).member
try await member.recover()
let session = try member.session()
```

### Kotlin

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#member -->
```kotlin
val member = anna.chat(circle.formationId).member
member.recover()
val session = member.session()
```

### Rust

<!-- from: rust/circlepost-chat/tests/guide.rs#member -->
```rust
let member = CircleMember::open(engine, client, FormationId::parse(&circle)?, keys).await?;
member.recover().await?;
let session = member.session().await?;
```

<!-- end tabs -->

`recover()` finishes a key change that was interrupted. Call it once after the start, before the first session.

## Send

A send reads up to the newest record, encrypts the message for exactly that place and sends it once.

Swift:

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#send -->
```swift
switch try await session.send(Data("Hello Eva".utf8), intentRef: "message-1") {
case let .accepted(_, sequence): print("stored as number \(sequence)")
case .notAccepted: print("somebody else was faster: send it again")
case .pending: print("no answer yet: call resumePending() later")
}
```

Kotlin:

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#send -->
```kotlin
when (val outcome = session.send("Hello Eva".encodeToByteArray(), intentRef = "message-1")) {
    is SendOutcome.Accepted -> println("stored as number ${outcome.sequence}")
    is SendOutcome.NotAccepted -> println("somebody else was faster: send it again")
    is SendOutcome.Pending -> println("no answer yet: call resumePending() later")
}
```

Rust:

<!-- from: rust/circlepost-chat/tests/guide.rs#send -->
```rust
match session.send("Hello Eva", Some("message-1")).await? {
    SendOutcome::Accepted { sequence, .. } => println!("stored as number {sequence}"),
    SendOutcome::NotAccepted { .. } => println!("somebody else was faster: send it again"),
    SendOutcome::Pending { .. } => println!("no answer yet: call resume_pending() later"),
}
```

`message-1` is your app's own name for this message. With it you can ask later what became of it, see [The states of a message](message-states.md).

If another member was faster, the encrypted record is void. Send the same text again under the same name.

## Pull

A pull reads every record up to the newest one, in order. New messages are then waiting as events.

Swift:

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#pull -->
```swift
_ = try await session.pull()
for event in try session.events() {
    if event.kind == .application, let text = event.plaintext {
        store(String(decoding: text, as: UTF8.self))
    }
    try session.acknowledge(through: event.sequence)
}
```

Kotlin:

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#pull -->
```kotlin
session.pull()
for (event in session.events()) {
    val text = event.plaintext
    if (event.kind == EventKind.APPLICATION && text != null) store(text.decodeToString())
    session.acknowledge(event.sequence)
}
```

Rust:

<!-- from: rust/circlepost-chat/tests/guide.rs#pull -->
```rust
session.pull().await?;
for event in session.events().await? {
    if let (EventKind::Application, Some(text)) = (event.kind, event.plaintext) {
        store(String::from_utf8_lossy(&text).into_owned());
    }
    session.acknowledge(event.sequence).await?;
}
```

Store what an event brings **before** you acknowledge it. The SDK hands out a text only until then, and it keeps no history. After a crash between the two steps the event comes again, so your store has to recognise it by its number or message ID.

Three results need attention:

- **Blocked.** The server no longer has a record that this device has not read. The SDK never skips one, so the Circle stays blocked on this device. Tell the person that messages are missing.
- **Closed.** A member has left. Nothing can be sent any more, and what was read stays readable.
- **An error.** Nothing was lost. Try again later, and not before the time in `Retry-After`.

## Keep watching

There are no push messages yet, so an app asks again and again. In Rust, `CircleWatch` does it with growing pauses:

<!-- from: rust/circlepost-chat/tests/guide.rs#watch -->
```rust
let mut watch = CircleWatch::new(session.clone());
loop {
    match watch.next().await? {
        // Store what the event brings first, then acknowledge it.
        WatchUpdate::Event(event) => session.acknowledge(event.sequence).await?,
        WatchUpdate::Interrupted(error) => println!("offline: {error}"),
        WatchUpdate::Restored => println!("online again"),
        WatchUpdate::Closed { .. } => break,
    }
}
```

In Swift and Kotlin, call `pull()` when the app comes to the foreground and then at growing intervals. `CircleChat.refresh()` of the chat library also sends open messages again and stores the new ones.

## Leave

Leaving closes the Circle for everybody, because the membership of a Circle never changes. After an unclear answer call `leave()` again: it returns the original receipt.

The rules are in [CP-0001](https://github.com/ThorFuchs/CirclePost-Spec/blob/main/spec/CP-0001-circlepost-protocol.md) and [CP-CL-001](https://github.com/ThorFuchs/CirclePost-Spec/blob/main/spec/profiles/CP-CL-001-circle-closure.md).
