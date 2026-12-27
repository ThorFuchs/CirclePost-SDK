<!-- description: What works, what comes next and what has to happen before a stable version. -->
# Roadmap

The order can change, and there are no dates. What was tested where is in [Status](status.md), and the reasons for the design are in the [decision records](decisions.md).

## Next

- **Real phones.** An iPhone, an Android phone and a computer in one Circle, over HTTPS in the local network. The steps are in [Try it on real phones](guides/devices.md). Nobody has done them yet.
- **Computer and phone.** The local network carrier works between computers. A formation between a computer and a phone is open ([SDK-D25](decisions/SDK-D25-s19-lan-carrier-for-computers.md)).

- **A newer SQLite where the SDK brings its own.** `rusqlite` stays at 0.40 because of the SQLite of iOS 18 and macOS 15 ([SDK-D23](decisions/SDK-D23-apple-distribution-and-sqlite.md)), and its copy of SQLite has a known weakness for database files that an attacker has written ([RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459)). The options are a newer `rusqlite` with a higher minimum system, or a separate build of SQLite.

## Before a stable version

- A conformance run. All 235 cases of the [catalogue](https://github.com/ThorFuchs/CirclePost-Spec/tree/main/conformance) are NOT_RUN.
- An independent review of the security.
- Client admission without access codes, with App Attest and Android Key Attestation ([CSDK-CA-001](spec/CSDK-CA-001-client-admission.md)).
- Push. Today an app has to fetch.
- Packages on Maven Central and crates.io, and signed command line files.

## Done

The numbers are those of the decision records.

| Step | Content | Record |
|---|---|---|
| S00 to S02 | Signing and encoding, client over URLSession, MLS engine on OpenMLS | [D01](decisions/SDK-D01-mls-engine.md) |
| S03 | Formation of a Circle by QR code | [D02](decisions/SDK-D02-formation-in-rust-core.md) |
| S04 to S06 | Two and more clients with a server: life of a Circle, key changes, expiry, rate limits | [D03](decisions/SDK-D03-s04-interop-harness.md), [D04](decisions/SDK-D04-s05-circle-lifecycle.md), [D05](decisions/SDK-D05-s06-closing-the-gaps.md) |
| S07, S08 | iOS: keys, storage, recovery after a crash | [D06](decisions/SDK-D06-s07-ios.md), [D07](decisions/SDK-D07-s08-app-integration.md) |
| S10, S11 | Server in Swift and Circle Monitor, now in [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server) | [D08](decisions/SDK-D08-s10-swift-provider.md), [D09](decisions/SDK-D09-s11-monitor-app.md) |
| S12 | Kotlin SDK | [D10](decisions/SDK-D10-s12-kotlin-sdk.md) |
| S13, S14 | Demo chat for iOS, profiles, message history, edition draft.23, client admission with access codes | [D11](decisions/SDK-D11-s13-ios-demo-chat.md), [D13](decisions/SDK-D13-s14-profiles-and-chat-store.md), [D14](decisions/SDK-D14-cp-e01-draft23.md), [D15](decisions/SDK-D15-client-admission.md) |
| S15 | Rust core without input and output, pairing with a code, Rust SDK, command line tool, chat for computers | [D16](decisions/SDK-D16-rust-sdk-architecture.md) to [D19](decisions/SDK-D19-cpace-admission-code-pairing.md), [D24](decisions/SDK-D24-s15c-rust-sdk-and-cli.md), [D26](decisions/SDK-D26-s15d-desktop-chat.md) |
| S16 | One Rust library for all platforms, Swift SDK on it | [D20](decisions/SDK-D20-s16a-code-pairing-ffi-formation-rng.md), [D21](decisions/SDK-D21-s16b-circlepost-ffi.md) |
| S17 | Kotlin SDK on the same library, Android library and demo chat | [D22](decisions/SDK-D22-s17-kotlin-on-the-core.md) |
| S18 | Chat in the terminal | [D27](decisions/SDK-D27-s18-terminal-chat.md) |
| 0.1.0 | First downloads for Swift, Kotlin, Rust and the command line | [D23](decisions/SDK-D23-apple-distribution-and-sqlite.md), [D28](decisions/SDK-D28-kotlin-rust-and-command-line-downloads.md) |
