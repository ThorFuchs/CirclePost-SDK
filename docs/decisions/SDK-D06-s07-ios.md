# SDK-D06 — S07: CircleCore on iOS

**Status:** ACCEPTED for the simulator; iPhone run PENDING (owner decision 2026-12-10: "iOS / iPhone").
**Date:** 2026-12-10

## Decision

1. **Same tests, same package.** iOS runs the root package's own tests through `xcodebuild` against `CircleMLSFFI.xcframework`, with no separate test app. The scheme is `CircleSDK-Package`.
2. **Interop on the simulator.** A simulator shares the Mac's loopback interface, so the interop tests run there against the local harness.
   - `scripts/circle-s04-interop.sh` takes `CIRCLE_INTEROP_DESTINATION`.
   - It builds once with `xcodebuild build-for-testing`, then runs each test with its own harness through `test-without-building -only-testing:`.
   - The harness values reach the test process as `TEST_RUNNER_CDA_S04_*` environment variables of `xcodebuild`.
3. **No interop on the iPhone.** `URLSessionTransport(loopbackPort:)` admits only `127.0.0.1`/`localhost`, by design (SDK-D03). The device therefore runs every test except interop, which skips itself. Reaching a harness from the device would need a real TLS origin; that belongs to a later step.
4. **Signing stays with the owner.** Device tests need the owner's development team and a connected, unlocked, trusted iPhone. This session does not read the Mac's credential store.

## Evidence (2026-12-10, macOS 27 / Xcode 27.2, Apple Swift 6.4.2, iOS 27.2 simulator "iPhone 18 Pro Max")

- `xcodebuild test -scheme CircleSDK-Package -destination 'platform=iOS Simulator,id=…'`: TEST SUCCEEDED.
  - 52 `CircleSDKTests`;
  - 5 `CircleMLSSmokeTests` (bindings over the XCFramework);
  - 6 formation and session tests against the fake provider, covering activation, Core/Pull, leave/closure, retention gap and rotation expiry;
  - 8 interop tests skipped without a harness.
- `CIRCLE_INTEROP_DESTINATION='platform=iOS Simulator,id=…' scripts/circle-s04-interop.sh <CDA checkout>` (CDA `a7e4532`): **8 of 8 interop tests pass in the simulator**, one harness each. The harnesses answered the same 273 requests as on Linux and macOS, with an identical status distribution. That covers formation and activation (2, 3 and 8 members), Core/Pull, rotation (including expiry), restart, Leave/closure, the retention gap and rate limits.
- XCFramework built from `2c9d72a` (no Rust change since).

## iPhone (PENDING, run by the owner)

With the iPhone connected, unlocked and trusted, run in the Circle-SDK checkout on the Mac:

    xcodebuild test -scheme CircleSDK-Package \
      -destination 'platform=iOS,name=<iPhone name>' \
      -derivedDataPath /tmp/circle-ios-device \
      -allowProvisioningUpdates DEVELOPMENT_TEAM=<team ID> CODE_SIGN_STYLE=Automatic

Expected: TEST SUCCEEDED with the interop tests skipped.

## Not covered yet (NOT_RUN)

- The iPhone run above.
- Interop from a device (needs a reachable TLS origin).
- App-level integration: background execution, keychain storage of authorization keys, data protection classes of the engine database.
- Independent review.
