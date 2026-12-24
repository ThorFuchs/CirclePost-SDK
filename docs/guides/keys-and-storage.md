<!-- description: Which secrets a device holds, where each platform keeps them, and what must never go into a backup. -->
# Keys and storage

A device holds two kinds of secrets for each Circle:

- The **authorization key** signs requests to the server. Your app chooses the store for it.
- The **engine database** `circle-mls.sqlite` holds the MLS keys, the reading position and open records. The SDK keeps it in a directory that you choose. It is not encrypted by the SDK.

## Choose a key store

| Platform | Store | Where the key is |
|---|---|---|
| iOS, macOS | `KeychainAuthorizationKeyStore` | Keychain, only on this device, readable after the first unlock |
| Android | `AndroidKeystoreAuthorizationKeyStore` | a file encrypted with a key of the Android Keystore |
| Rust on macOS, Windows, Linux | `SystemKeyStore` | Keychain, Credential Manager or Secret Service |
| Swift on Linux | `FileAuthorizationKeyStore` | unencrypted files that only the user can read |
| Rust, servers and tests | `PlainFileKeyStore` | unencrypted files that only the user can read |
| Tests | `InMemoryAuthorizationKeyStore`, in Rust `InMemoryKeyStore` | in memory, gone with the process |

A store of your own implements `AuthorizationKeyStore`. Saving must be durable when the call returns, and a key that cannot be read must be an error, never “no key”.

## Keep the database out of backups

**Never restore the database and never copy it to another device.** A restored state would use keys a second time and contradict the server's log. `CircleStorage` creates the directory with that in mind:

- On iOS and macOS it is excluded from backups. On iOS it also gets a protection class that allows reading in the background after the first unlock.
- `AndroidCircleStorage` uses `noBackupFilesDir`.
- In Rust only the user can read it. Excluding it from backups is up to you.

Messages that your app stores are its own responsibility.

## Change the authorization key

<!-- tabs -->

### Swift

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#rotate -->
```swift
let renewed = try await member.rotateKey()
```

### Kotlin

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#rotate -->
```kotlin
val renewed = member.rotateKey()
```

### Rust

<!-- from: rust/circlepost-chat/tests/guide.rs#rotate -->
```rust
let renewed = member.rotate_key().await?;
```

<!-- end tabs -->

The new key is stored first, then registered, and used only once the server has confirmed it. If the app stops in between, `recover()` finishes the change at the next start.

## Erase a Circle

After a Circle has closed and everything was read, this deletes the MLS keys and the authorization keys. With `abandon` it also deletes a Circle that is still open or blocked.

Swift:

<!-- from: rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/GuideTests.swift#erase -->
```swift
try member.erase()
```

Kotlin:

<!-- from: kotlin/circlepost-chat/src/test/kotlin/org/circlepost/chat/GuideTest.kt#erase -->
```kotlin
member.erase()
```

Rust:

<!-- from: rust/circlepost-chat/tests/guide.rs#erase -->
```rust
member.erase(false).await?;
```

The rules are in [CP-KL-001](https://github.com/ThorFuchs/CirclePost-Spec/blob/main/spec/profiles/CP-KL-001-authorization-key-lifecycle.md).
