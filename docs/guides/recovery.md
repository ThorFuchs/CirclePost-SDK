<!-- description: What to do after a crash, a lost answer or a dead connection, so that nothing is sent twice or lost. -->
# Recovery after a crash

The core writes down what it is about to do before it does it. So an app can stop at any moment, and the next start knows what is open. A cancelled call counts as a crash.

## At every start

1. Open the engine database with `CircleStorage`.
2. For each Circle call `recover()`. It finishes a key change.
3. Settle the open message:

<!-- tabs -->

### Swift

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#resume -->
```swift
if let outcome = try await session.resumePending() {
    print("the open message is settled: \(outcome)")
}
```

### Kotlin

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#resume -->
```kotlin
session.resumePending()?.let { println("the open message is settled: $it") }
```

### Rust

<!-- from: rust/circlepost-chat/tests/guide.rs#resume -->
```rust
if let Some(outcome) = session.resume_pending().await? {
    println!("the open message is settled: {outcome:?}");
}
```

<!-- end tabs -->

4. Pull, store the events and acknowledge them.
5. For every formation that is not finished, hand out its envelopes again and run the activation, see [Formation](formation.md#when-something-goes-wrong).

## What can be open

| What was interrupted | What is certain | What to call |
|---|---|---|
| Sending | The server may have the record or not | `resumePending()`, in Rust `resume_pending()`: it sends exactly the same record, which is stored once at most |
| Pulling | What was not acknowledged comes again | `pull()`, then `events()` |
| Leaving | The server may have closed the Circle | `leave()` again: it returns the original receipt |
| Changing the key | The old or the new key is valid | `recover()` |
| Forming a Circle | Every completed step is kept | the activation again |

## Rules that keep it safe

- **Never build the same message anew while its record is open.** The first one may already be stored, and the others would see it twice.
- **Ask for the state, do not remember the error.** An error can come before or after the server stored a record. `intentState` knows which, see [The states of a message](message-states.md).
- **Do not go back.** A restored copy of the database is not a recovery, see [Keys and storage](keys-and-storage.md#keep-the-database-out-of-backups).
