<!-- description: Form a Circle, send, pull and leave: the same path in Swift, Kotlin, Rust and on the command line. -->
# Your first Circle

Anna and Eva form a Circle, Anna writes to Eva, Eva reads it, and Anna leaves. Every language takes the same steps, because the same Rust core decides them.

You need a [local server](https://github.com/ThorFuchs/CirclePost-Server/blob/main/docs/guides/quick-start.md) and the SDK, [as a download](install.md) or [built on your computer](build.md). `server` stands for the origin the server was started with, `transport` for the connection to it and `keys` for a [key store](keys-and-storage.md).

<!-- tabs -->

### Swift

`ChatDevice` comes from the product `CirclePostChat`, whose module is called `CircleChatKit`.

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#open -->
```swift
let device = try ChatDevice(directory: directory, keys: keys, makeClient: { origin in
    CirclePostClient(origin: try DeliveryOrigin(origin), transport: transport)
})
```

**Form a Circle.** Anna creates it and shows the invitation, for example as a QR code. Eva's device reads it and shows an answer, which Anna's device reads.

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#create -->
```swift
let circle = try await anna.createCircle(ownLabel: "Anna", otherLabels: ["Eva"], deliveryOrigin: server)
let slot = try await anna.status(circle.formationID).slots.first { !$0.own }!
let invitation = try await anna.hub.pairingQR(formationID: circle.formationID, slotID: slot.slotId)
```

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#join -->
```swift
let (joined, answer) = try await eva.scanInvitation(invitation)
```

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#answer -->
```swift
try await anna.hub.scanResponse(formationID: circle.formationID, qrText: answer)
```

From here on the two devices exchange envelopes, see [Formation](formation.md). Eva agrees, and Anna completes the Circle once everybody has joined.

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#consent -->
```swift
if try await eva.status(joined.formationID).stage == .awaitingConsent {
    try await eva.hub.consent(formationID: joined.formationID)
}
```

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#finalize -->
```swift
if try await anna.status(circle.formationID).stage == .allBound {
    try await anna.hub.finalize(formationID: circle.formationID)
}
```

Then both devices register the Circle with the server. This waits for the other device.

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#activate -->
```swift
let progress = try await anna.activateUntilSettled(circle.formationID)
guard progress == .activated else { throw ChatDeviceError.unknownFormation(circle.formationID) }
```

**Send.** The session belongs to one member of one Circle.

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#member -->
```swift
let member = try await anna.chat(circle.formationID).member
try await member.recover()
let session = try member.session()
```

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#send -->
```swift
switch try await session.send(Data("Hello Eva".utf8), intentRef: "message-1") {
case let .accepted(_, sequence): print("stored as number \(sequence)")
case .notAccepted: print("somebody else was faster: send it again")
case .pending: print("no answer yet: call resumePending() later")
}
```

**Pull.** Eva's device asks for what is new. Store each message before you acknowledge it.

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

**Leave.** This closes the Circle for everybody.

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#leave -->
```swift
switch try await member.leave() {
case let .left(receipt): print("closed at number \(receipt.finalHead)")
case .pending: print("no answer yet: call leave() again")
}
```

### Kotlin

`ChatDevice` is in the module `circlepost-chat`. The calls block on storage, so make them on a background dispatcher.

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#open -->
```kotlin
val device = ChatDevice(
    engine = CircleStorage.openEngine(File(directory, "engine")),
    store = FileChatStore(File(directory, "chat")),
    keys = keys,
    makeClient = { origin -> CirclePostClient(DeliveryOrigin(origin), transport) },
)
```

**Form a Circle.** Anna creates it and shows the invitation, for example as a QR code. Eva's device reads it and shows an answer, which Anna's device reads.

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#create -->
```kotlin
val circle = anna.createCircle(ownLabel = "Anna", otherLabels = listOf("Eva"), deliveryOrigin = server)
val slot = anna.status(circle.formationId).slots.first { !it.own }
val invitation = anna.hub.pairingQr(circle.formationId, slot.slotId)
```

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#join -->
```kotlin
val (joined, answer) = eva.scanInvitation(invitation)
```

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#answer -->
```kotlin
anna.hub.scanResponse(circle.formationId, answer)
```

From here on the two devices exchange envelopes, see [Formation](formation.md). Eva agrees, and Anna completes the Circle once everybody has joined.

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#consent -->
```kotlin
if (eva.status(joined.formationId).stage == FormationStage.AWAITING_CONSENT) {
    eva.hub.consent(joined.formationId)
}
```

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#finalize -->
```kotlin
if (anna.status(circle.formationId).stage == FormationStage.ALL_BOUND) {
    anna.hub.finalizeFormation(circle.formationId)
}
```

Then both devices register the Circle with the server. This waits for the other device.

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#activate -->
```kotlin
val progress = anna.activateUntilSettled(circle.formationId)
check(progress == ActivationProgress.Activated) { "not active: $progress" }
```

**Send.** The session belongs to one member of one Circle.

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#member -->
```kotlin
val member = anna.chat(circle.formationId).member
member.recover()
val session = member.session()
```

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#send -->
```kotlin
when (val outcome = session.send("Hello Eva".encodeToByteArray(), intentRef = "message-1")) {
    is SendOutcome.Accepted -> println("stored as number ${outcome.sequence}")
    is SendOutcome.NotAccepted -> println("somebody else was faster: send it again")
    is SendOutcome.Pending -> println("no answer yet: call resumePending() later")
}
```

**Pull.** Eva's device asks for what is new. Store each message before you acknowledge it.

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#pull -->
```kotlin
session.pull()
for (event in session.events()) {
    val text = event.plaintext
    if (event.kind == EventKind.APPLICATION && text != null) store(text.decodeToString())
    session.acknowledge(event.sequence)
}
```

**Leave.** This closes the Circle for everybody.

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#leave -->
```kotlin
when (val outcome = member.leave()) {
    is LeaveOutcome.Left -> println("closed at number ${outcome.receipt.finalHead}")
    is LeaveOutcome.Pending -> println("no answer yet: call leave() again")
}
```

### Rust

`FormationHub` is in the crate `circlepost-chat`, everything else in `circlepost`. `meeting` is a directory that both devices can reach; `Way::Lan` uses the local network instead.

<!-- from: rust/circlepost-chat/tests/guide.rs#open -->
```rust
let client = CirclePostClient::new(DeliveryOrigin::parse(&server)?, transport.clone());
let engine = CircleStorage::open_engine(&directory).await?;
let mut anna = FormationHub::new(engine.clone(), keys.clone(), Carrier::open(Way::Directory(&meeting))?);
```

**Form a Circle.** Anna creates it and shows the invitation. Eva's device reads it and shows an answer, which Anna's device reads.

<!-- from: rust/circlepost-chat/tests/guide.rs#create -->
```rust
let circle = anna.create(&server, "Anna", vec!["Eva".into()]).await?.formation_id;
let slots = engine.formation_status(&circle).await?.slots;
let slot = slots.iter().find(|slot| !slot.own).expect("a place for Eva");
let invitation = anna.invitation(&circle, &slot.slot_id).await?;
```

<!-- from: rust/circlepost-chat/tests/guide.rs#join -->
```rust
let (joined, answer) = eva.accept_invitation(&invitation).await?;
```

<!-- from: rust/circlepost-chat/tests/guide.rs#answer -->
```rust
anna.accept_answer(&circle, &answer).await?;
```

From here on the two devices exchange envelopes: call `poll()` on both hubs several times a second, see [Formation](formation.md). Eva agrees, and Anna completes the Circle once everybody has joined.

<!-- from: rust/circlepost-chat/tests/guide.rs#consent -->
```rust
if eva_engine.formation_status(&joined.formation_id).await?.stage == FormationStage::AwaitingConsent {
    eva.consent(&joined.formation_id).await?;
}
```

<!-- from: rust/circlepost-chat/tests/guide.rs#finalize -->
```rust
if engine.formation_status(&circle).await?.stage == FormationStage::AllBound {
    anna.finalize(&circle).await?;
}
```

Then both devices register the Circle with the server. This waits for the other device.

<!-- from: rust/circlepost-chat/tests/guide.rs#activate -->
```rust
let member_id = MemberId::parse(&engine.formation_status(&circle).await?.member_id)?;
let key = keys.load(FormationId::parse(&circle)?, circlepost::AuthorizationKeySlot::Active)?.expect("the key that the hub saved");
let driver = FormationDeliveryDriver::new(engine, client, MemberCredential::new(member_id, key));
while driver.run(&circle).await?.status().stage != FormationStage::Activated {
    tokio::time::sleep(Duration::from_secs(3)).await;
}
```

**Send.** The session belongs to one member of one Circle.

<!-- from: rust/circlepost-chat/tests/guide.rs#member -->
```rust
let member = CircleMember::open(engine, client, FormationId::parse(&circle)?, keys).await?;
member.recover().await?;
let session = member.session().await?;
```

<!-- from: rust/circlepost-chat/tests/guide.rs#send -->
```rust
match session.send("Hello Eva", Some("message-1")).await? {
    SendOutcome::Accepted { sequence, .. } => println!("stored as number {sequence}"),
    SendOutcome::NotAccepted { .. } => println!("somebody else was faster: send it again"),
    SendOutcome::Pending { .. } => println!("no answer yet: call resume_pending() later"),
}
```

**Pull.** Eva's device asks for what is new. Store each message before you acknowledge it.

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

**Leave.** This closes the Circle for everybody.

<!-- from: rust/circlepost-chat/tests/guide.rs#leave -->
```rust
match member.leave().await? {
    LeaveOutcome::Left(receipt) => println!("closed at number {}", receipt.final_head),
    LeaveOutcome::Pending { .. } => println!("no answer yet: call leave() again"),
}
```

### Command line

Each person has a terminal and a profile. `meeting` is a directory that both can reach.

**Form a Circle.** Anna's terminal shows a code, and Eva types it in. Both compare four digits.

<!-- run: not here, the command line, because scripts/tour.py runs it in three terminals -->
```bash
circlepost-cli -p anna circle new --via meeting Eva
circlepost-cli -p eva circle join --via meeting
```

**Send.**

<!-- run: not here, the command line, because scripts/tour.py runs it in three terminals -->
```bash
circlepost-cli -p anna send "Hello Eva"
```

**Pull.**

<!-- run: not here, the command line, because scripts/tour.py runs it in three terminals -->
```bash
circlepost-cli -p eva pull
```

**Leave.** This closes the Circle for everybody.

<!-- run: not here, the command line, because scripts/tour.py runs it in three terminals -->
```bash
circlepost-cli -p anna leave --yes
```

[The command line tool](command-line.md) shows how to set up the profiles.

<!-- end tabs -->

## What the server saw

It stored encrypted records and put them in order. It knows the number of members, their random IDs and when they wrote. It does not know the names, the texts or the invitation.

## Next

- [Formation](formation.md): how the devices find each other and who has to agree.
- [Sessions](sessions.md): send, pull and acknowledge in a real app.
- [The states of a message](message-states.md): what your app may show, and what it must not claim.
