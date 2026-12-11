# SDK-D09 — S11: Circle Monitor, a macOS app for the local provider

**Status:** ACCEPTED as a local development tool for macOS 15 and later. Its kit is also tested on Linux. It makes no conformance claim and is not distributed.
**Date:** 2026-12-11 (owner decision: a macOS SwiftUI app that starts the provider and shows which Circles exist, what happens and who sends what, never contents)

## Decision

1. **Its own package, `monitor/`,** next to `provider/`. It depends on the provider package by path and does not depend on the SDK.
   - `CircleMonitorKit` has no SwiftUI. It holds:
     - `ProviderHost`: the provider, its HTTP listener and the optional loopback test control listener, all in the app's process;
     - `ActivityLog`: the newest 5000 requests, plus counters per Circle and per member;
     - `MonitorModel`: observable state on the main actor;
     - German labels;
     - the F1 capabilities fixture.
   - `CircleMonitor` is the SwiftUI app. It is defined only when the manifest is built on macOS.
2. **Metadata only, enforced by the provider.** The app reads two sources and nothing else:
   - the existing `ProviderEvent` stream;
   - `CircleProvider.overview()`, new in this step. It is a read transaction over the store that returns Circles (state, formation outcome, head, retention floor, number and size of stored messages, closure) and members (state, formation confirmation, active key ID, number of keys, pending rotation expiry, stored messages).

   Neither source carries a payload, a message ID, a key, a signature, a nonce, a commitment or a descriptor. A test checks this for the overview. The interface says so in its footer.
3. **The provider starts with the app, not with the window.** `applicationDidFinishLaunching` starts it, so the provider also runs when no window is shown. Without a window server (a sandboxed shell) the app ran its provider, but SwiftUI created no window.
4. **The fixture is embedded as source** (`CapabilitiesFixture.swift`), not as an SPM resource. A hand-built `.app` then needs no resource bundle. A test checks that the bytes equal the SDK test fixture (SHA-256 `da258261…e063`).
5. **The app is a provider for the interop suite.** `--log-requests` prints the start line and the request lines of `circle-provider`. With `CIRCLE_INTEROP_PROVIDER=monitor`, `scripts/circle-s04-interop.sh` starts one fresh app process per test.

   A provider shared by all tests is not possible. The clock test moves the provider's clock days ahead, while the following tests form their Circles at system time, because OpenMLS checks KeyPackage lifetimes against the system clock. A trial against one shared app failed for that reason: 2/9, the rest with `authentication_failed`.
6. **App bundle.** `scripts/build-monitor-app.sh` builds `Circle Monitor.app`:
   - release build;
   - `Info.plist` with identifier `org.circle.monitor`;
   - ad-hoc signature, made on the system volume and then copied with `ditto`.

   It is not notarized and not distributed.
7. **Settings** are saved in UserDefaults: address and port (default `127.0.0.1:8787`), origin, test control and data directory. Settings given on the command line are not saved. The clock menu moves the provider clock forward, from one minute to 31 days.

## Evidence (2026-12-10/11)

- **Linux** (Swift 6.4.3):
  - `swift test --package-path monitor`: 6 tests in 3 suites pass, three runs in a row. They cover the log counters and capacity, the labels, the fixture equality, and a real start of the provider on loopback. In that start, discovery answers 200 and an unknown Circle answers 401. The test control and the app's clock move the same clock. The database reopens, the provider stops and the port is closed, and a second start begins with an empty log. A taken port fails the start.
  - `swift test --package-path provider`: 11 tests in 5 suites pass, including the new overview test.
- **macOS** (Xcode 27.2, Apple Swift 6.4.2):
  - both packages build without warnings;
  - `swift test` on the monitor: 6/6; on the provider: 11/11;
  - interop with `CIRCLE_INTEROP_PROVIDER=monitor`: **9 of 9**, 313 requests. The provider-observed table is byte-identical to the Node and Swift CLI runs of SDK-D08 (SHA-256 `a441f826…7654`).
- **Interface.** The bundled app was opened with `open` (ad-hoc signature verified with `codesign --verify --strict`). It ran three SDK interop tests against it (two-member formation and exchange, eight members, foreign member): all passed. The app then wrote its window as PNGs with `--snapshot`. They show 102 requests and 3 Circles (forming, closed with 8 members, active), the status counters, and the member table with the creator and the confirmations. No content appears. The pictures are in `docs/images/` (build `eb4eeea`; since then the key column shows `ausstehend (n)` for a member without an active key, and the member table columns are narrower. A second UI run on the final build was not done).
- No Rust change, so the XCFramework from `2c9d72a` still applies.

## Not covered yet (NOT_RUN)

- The local network and TLS (S15). The app listens on loopback only.
- Accessibility review, dark mode screenshots, localization beyond German.
- Long runs with large stores. The overview reads every Circle on each refresh, and the log keeps 5000 entries.
- Signing with a Developer ID and notarization.
- Independent review.
