# Changelog

## 0.1.0 (not released yet)

The first pre-release of the SDK: for Swift (iOS 18, macOS 15), Kotlin (JVM 17, Android 10), Rust and the command line. It is for trying things out: there is no support, and the interface can change with every version. Use an exact version.

**What is in it**

- `CirclePost`: client, session, keys and formation, over the shared Rust core.
- `CirclePostChat` and `CirclePostChatSQLite`: the logic of a chat app and its message history.
- `circlepost-kotlin-maven.zip`: a Maven repository with `circlepost`, `circlepost-chat`, `circlepost-android`, and `circlepost-natives` for computers.
- The Rust crates `circlepost` and `circlepost-chat`, from Git with the tag of this version.
- `circlepost-cli` for Linux, macOS and Windows. The files are not signed.
- Protocol edition `0.1.0-draft.23` only. State of another edition is refused, not migrated.

**What you should know first**

- Nothing has run on a real iPhone yet, only on macOS and in the iOS simulator.
- Nobody has reviewed the security independently, and no conformance case has been run.
- Forming a Circle needs the clock of the computer. A `clock` of your own that is far from it works only for Circles that exist already.
- You need a Delivery Service, such as [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server). There is no public one.
- Nothing is on Maven Central or crates.io.
