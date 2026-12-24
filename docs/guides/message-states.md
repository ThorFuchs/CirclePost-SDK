<!-- description: The four states of an own message, and the words an app may use for them. -->
# The states of a message

After a send, an app knows less than people think. The SDK keeps the possible states apart, and an app must not show one as another. The rule is in section 9 of [CP-MLS-001](https://github.com/ThorFuchs/CirclePost-Spec/blob/main/spec/profiles/CP-MLS-001-circle-mls-profile.md).

<!-- tabs -->

### Swift

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#state -->
```swift
switch try session.intentState("message-1") {
case .accepted: print("stored on the server")
case .notSent, .notAccepted: print("not sent: the person may send it again")
case .unresolved: print("being sent: nobody knows yet")
}
```

### Kotlin

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#state -->
```kotlin
when (session.intentState("message-1")) {
    is IntentState.Accepted -> println("stored on the server")
    is IntentState.NotSent, is IntentState.NotAccepted -> println("not sent: the person may send it again")
    is IntentState.Unresolved -> println("being sent: nobody knows yet")
}
```

### Rust

<!-- from: rust/circlepost-chat/tests/guide.rs#state -->
```rust
match session.intent_state("message-1").await? {
    IntentState::Accepted { .. } => println!("stored on the server"),
    IntentState::NotSent | IntentState::NotAccepted { .. } => println!("not sent: the person may send it again"),
    IntentState::Unresolved { .. } => println!("being sent: nobody knows yet"),
}
```

<!-- end tabs -->

| State | What is known | What to show |
|---|---|---|
| `NotSent` | No record was made. The text exists only in your app | Not sent. Offer to send it |
| `Unresolved` | A record was made. It may be on the server or not | Being sent |
| `Accepted` | This device has read the record back from the log | Sent, or stored on the server |
| `NotAccepted` | The record is certainly not in the log | Not sent. Offer to send it again |

In Swift the names begin with a small letter.

## What no state says

- **Not that anybody has received or read it.** CirclePost has no receipts. Do not show “delivered” or two ticks.
- **Not that the history is complete.** If records are missing, `historyIncomplete` of the engine's status says so. Show it, also when the Circle is closed.

## When a message is sent again

An unresolved record may be sent again as it is, at any time. A new record for the same text is allowed only after `NotSent` or `NotAccepted`, and only because the person or your app wants it. The chat libraries follow this in `ChatMessage.Delivery`, in Rust `Delivery`.

After a while the server refuses a record that has waited too long. If a pull then shows that it is not in the log, its state becomes `NotAccepted`.
