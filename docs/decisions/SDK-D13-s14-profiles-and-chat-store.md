# SDK-D13 — S14: local profiles and the ChatStore

**Status:** ACCEPTED (owner decisions 2026-12-11)
**Scope:** `Sources/CircleChatKit`, new `Sources/CircleChatSQLite`, `Sources/CircleSDK/Auth`. Normative contract: [CSDK-LP-001](../spec/CSDK-LP-001-local-profiles.md). Related CDA erratum: E01 (in force).

## Decisions

1. **Profiles as specified in CSDK-LP-001.** Several profiles per operating-system account; different profiles may run in parallel, the same profile only once.
2. **Swift-SQLite's model layer instead of SwiftData** on macOS and Linux (owner, 2026-12-11). One storage for both desktop platforms; the UI can follow the database through `SQLiteModelContext` / `SQLiteLiveQuery` on the same `SQLiteModelStore` instead of polling.
3. **The iOS app keeps the JSON archive for now.** It goes through the same `ChatStore` protocol and can switch later.

## What was built

- `ChatStore` (async protocol) with one definition of a message batch, `ChatStoreChange` (`append` without duplicates by id or log sequence, `ownEcho`, `setDelivery`), applied atomically. `CircleChat` collects all engine events of a Pull into one batch and acknowledges them only after the batch is durable. `ChatDevice` takes any `ChatStore`; the default is the JSON `ChatArchive`.
- `CircleChatSQLite.SQLiteChatStore`: tables `chat_circles` and `chat_messages` (unsigned values as decimal text, insertion order per Circle, `UNIQUE (circle_id, position)`), every write through one `SQLiteModelStore` as a conditional batch. A batch reads only the rows it can touch.
- `ProfileRegistry`, `LocalProfile`, `OpenProfile`, `ProfileLock`: `profiles.json` (0600), one directory per ProfileID (0700), an advisory `flock` per profile. Two handles exclude each other even in one process; the lock goes with the process; an open profile cannot be deleted; deletion erases keys through a caller-supplied closure, then the directory.
- `FileAuthorizationKeyStore` (CircleSDK): one 0600 file per Circle and slot, written via a fresh 0600 temporary file, `fsync`, `rename` and a directory sync. `deleteAll()` here and on `KeychainAuthorizationKeyStore`.
- The package minimums rise to **iOS 18 / macOS 15** (those of Swift-SQLite); the iOS demo's deployment target follows.

## Evidence (Linux, Swift 6.4.3, x86_64)

| Check | Result |
|---|---|
| `scripts/circle-mls-swift-smoke.sh` | all suites pass; CircleChatKitTests 14/14: ChatStore contract on JSON and on SQLite (same assertions, including reopen), 5 profile/key-file tests, 3 formation mesh tests, 4 payload tests |
| Mesh with mixed stores | odd devices use SQLite + key files, even devices JSON + memory, in the same formations |
| `scripts/circle-s04-interop.sh` against the Node CDA harness | 10/10, 334 requests (same total as S13); the chat test reads Ben's lines back from his SQLite file |
| macOS 27.3, Swift 6.4.2 (Apple), XCFramework unchanged | root package `swift test --skip CircleInteropTests`: all suites pass, including CircleSDKTests 52/52 and CircleChatKitTests 14/14 |
| iOS app (Xcode 27.2, deployment target iOS 18) | builds for the simulator; two-device UI test on two iOS 27.2 simulators passes again (Anna and Ben, about 92 s each, 28 provider requests) |

Not run: a cross-process lock test (the in-process test uses two file descriptions, which `flock` treats the same way), CSDK-LP-001 LP-1 wire inspection (no ProfileID exists anywhere on the request path; an explicit check comes with the profile-aware apps).
