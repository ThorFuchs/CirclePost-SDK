# Changelog

## 0.1.0 (not released yet)

The first pre-release of the Swift package, for iOS 18 and macOS 15. It is for trying things out: there is no support, and the interface can change with every version. Use an exact version.

**What is in it**

- `CirclePost`: client, session, keys and formation, over the shared Rust core.
- `CirclePostChat` and `CirclePostChatSQLite`: the logic of a chat app and its message history.
- Protocol edition `0.1.0-draft.23` only. State of another edition is refused, not migrated.

**What you should know first**

- Nothing has run on a real iPhone yet, only on macOS and in the iOS simulator.
- Nobody has reviewed the security independently, and no conformance case has been run.
- Forming a Circle needs the clock of the computer. A `clock` of your own that is far from it works only for Circles that exist already.
- You need a Delivery Service, such as [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server). There is no public one.
- The Kotlin and Rust SDKs have no download. Build them from a checkout.
