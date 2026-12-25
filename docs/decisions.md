<!-- description: Why the SDK is built the way it is: 26 records with their status. -->
# Decisions

Each record says what was decided, why, and what was tested at the time. A record is not rewritten later, so older ones use earlier names: CDA for CirclePost, provider for Delivery Service, `circle-mls` for `circlepost-mls`.

| Record | About | Status |
|---|---|---|
| [SDK-D01](decisions/SDK-D01-mls-engine.md) | The MLS engine: OpenMLS | Accepted |
| [SDK-D02](decisions/SDK-D02-formation-in-rust-core.md) | Formation in the Rust core | Accepted |
| [SDK-D03](decisions/SDK-D03-s04-interop-harness.md) | Two clients against a local server | Accepted |
| [SDK-D04](decisions/SDK-D04-s05-circle-lifecycle.md) | The life of a Circle over HTTP | Accepted |
| [SDK-D05](decisions/SDK-D05-s06-closing-the-gaps.md) | Abort, expired key changes, rate limits and eight members | Accepted |
| [SDK-D06](decisions/SDK-D06-s07-ios.md) | The core on iOS | Accepted for the simulator; a run on an iPhone is open |
| [SDK-D07](decisions/SDK-D07-s08-app-integration.md) | Keys and storage in an iOS app | Accepted; the keychain on a signed device is open |
| [SDK-D08](decisions/SDK-D08-s10-swift-provider.md) | The development server in Swift | Accepted; the server is now in CirclePost-Server |
| [SDK-D09](decisions/SDK-D09-s11-monitor-app.md) | Circle Monitor for macOS | Accepted; the app is now in CirclePost-Server |
| [SDK-D10](decisions/SDK-D10-s12-kotlin-sdk.md) | The Kotlin SDK | Accepted for the JVM |
| [SDK-D11](decisions/SDK-D11-s13-ios-demo-chat.md) | The demo chat for iOS | Accepted for the simulator |
| [SDK-D12](decisions/SDK-D12-tui-library-spike.md) | Libraries for a terminal interface | Superseded by SDK-D16 |
| [SDK-D13](decisions/SDK-D13-s14-profiles-and-chat-store.md) | Local profiles and the message store | Accepted |
| [SDK-D14](decisions/SDK-D14-cp-e01-draft23.md) | Edition draft.23 and the CirclePost names | Accepted |
| [SDK-D15](decisions/SDK-D15-client-admission.md) | Client admission | Proposed |
| [SDK-D16](decisions/SDK-D16-rust-sdk-architecture.md) | The architecture of the Rust SDK | Accepted |
| [SDK-D17](decisions/SDK-D17-s15a-rust-workspace-and-core.md) | The Rust workspace and `circlepost-core` | Done |
| [SDK-D18](decisions/SDK-D18-s15b-session-formation-pairing.md) | Session and formation in the core | Accepted |
| [SDK-D19](decisions/SDK-D19-cpace-admission-code-pairing.md) | Pairing with a code (CPace) | Accepted |
| [SDK-D20](decisions/SDK-D20-s16a-code-pairing-ffi-formation-rng.md) | Randomness of a formation, codes for Swift and Kotlin | Accepted |
| [SDK-D21](decisions/SDK-D21-s16b-circlepost-ffi.md) | One library for Swift and Kotlin: `circlepost-ffi` | Accepted |
| [SDK-D22](decisions/SDK-D22-s17-kotlin-on-the-core.md) | Kotlin on the core, and Android | Accepted |
| [SDK-D23](decisions/SDK-D23-apple-distribution-and-sqlite.md) | Distribution for Apple platforms, one SQLite | Accepted |
| [SDK-D24](decisions/SDK-D24-s15c-rust-sdk-and-cli.md) | The Rust SDK and the command line tool | Accepted |
| [SDK-D25](decisions/SDK-D25-s19-lan-carrier-for-computers.md) | The local network for computers | Accepted |
| [SDK-D26](decisions/SDK-D26-s15d-desktop-chat.md) | The chat for computers | Accepted |
| [SDK-D27](decisions/SDK-D27-s18-terminal-chat.md) | The chat in the terminal | Accepted |
| [SDK-D28](decisions/SDK-D28-kotlin-rust-and-command-line-downloads.md) | Downloads for Kotlin, Rust and the command line | Accepted |

“Accepted” is a decision of the project. It is not a review by somebody else.

## SDK specifications

- [CSDK-LP-001](spec/CSDK-LP-001-local-profiles.md): local profiles.
- [CSDK-CA-001](spec/CSDK-CA-001-client-admission.md): client admission, proposed.
