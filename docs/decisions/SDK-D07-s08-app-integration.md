# SDK-D07 — S08: App integration on iOS

**Status:** ACCEPTED for Linux, macOS and the iOS simulator. The Keychain store and the file protection class still need a signed run (PENDING).
**Date:** 2026-12-10 (owner decision: "App-Integration iOS")

## Decision

1. **`AuthorizationKeyStore` (CircleSDK).**
   - Each Circle has two slots, `active` and `pending`.
   - Storage form: the 22-character keyID followed by the 32-octet raw private key. It is public so an app can write its own store.
   - `InMemoryAuthorizationKeyStore` is for tests and for platforms without a keychain.
   - `KeychainAuthorizationKeyStore` stores each slot as a generic password with:
     - service `org.circle.sdk.authorization-key` and account `<circleID>.<slot>`;
     - an optional access group;
     - the data protection keychain;
     - `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, so the app can pull in the background and the key never leaves the device;
     - no iCloud sync.
2. **`CircleStorage` (CircleCore).**
   - The engine lives in its own directory, as `circle-mls.sqlite` plus its `-wal`/`-shm` files.
   - The directory is excluded from backups. A restored copy would replay MLS epochs and already-used keys.
   - On iOS the directory and the database files carry `completeUntilFirstUserAuthentication`. This is the strongest protection class that still allows background Pull after the first unlock.
3. **`CircleMember` (CircleCore)** is the facade for apps. It holds the engine, the CDA client and the key store, and it keeps the key lifecycle correct:
   - `session()` always signs with the stored active key.
   - `rotateKey()` handles rotation (CDA-KL-001). The new key is stored in the pending slot before Phase 1. It becomes active only after confirmation, and then the pending slot is cleared.
   - `recover()` runs once at startup and finishes an interrupted rotation:
     - interrupted after Phase 1: the rotation is confirmed;
     - interrupted after confirmation but before promotion: Phase 1 with the retired key returns 403, and the confirmed retry replays;
     - interrupted after promotion: only the pending slot is cleared.
   - An expired rotation (410) deletes the spent pending key, and the old key stays active.
   - `erase()` erases the engine and then both key slots.
4. **Keychain test only in a signed host.** SPM test bundles and unsigned simulator test runners have no keychain entitlement (`errSecMissingEntitlement`, −34018), so the Keychain test skips there. The data protection class is checked only on a device, because the simulator reports none.

## Evidence (2026-12-10)

- **Linux** (Swift 6.4.3), CDA `a7e4532`:
  - smoke package: 13 formation, session and member tests pass against the fake provider, 7 of them new for S08;
  - root `swift test`: 52 tests pass;
  - interop: **9 of 9** tests pass, 313 requests, one harness per test.
- **macOS** (Xcode 27.2, Apple Swift 6.4.2):
  - `swift test`: 14 formation tests ran, all passed except the Keychain test, which skipped (−34018);
  - interop: **9 of 9**, 313 requests.
- **iOS 27.2 simulator** ("iPhone 18 Pro Max"):
  - `xcodebuild test`: TEST SUCCEEDED, with the Keychain test skipped (−34018) and the file protection check compiled out;
  - interop: **9 of 9**, 313 requests.
- **New interop test** `AppIntegrationInteropTests` against the real harness (40 requests). It covers:
  - formation key adoption and a rotation, after which the formation key is refused with 403;
  - a crash after Phase 1, with a provider restart and recovery;
  - a crash after confirmation, with recovery through the confirmed retry;
  - an expired rotation after +3600 s, where the old key stays active;
  - Leave, then erase, after which both slots are empty.
- No Rust change, so the XCFramework from `2c9d72a` still applies.

## Not covered yet (NOT_RUN)

- The Keychain store and the file protection class on a signed device: the iPhone run from SDK-D06 covers both.
- Background execution (BGTaskScheduler, Pull in the background) and Push.
- Keychain access groups shared with app extensions.
- Independent review.
