# Circle Chat for iOS (demo, S13)

Circle Chat is a small iOS demo chat on top of the Circle SDK. Two to eight people form a Circle by scanning each other's QR codes, then chat through a CirclePost provider. It is for local development only, with no conformance claim. Decision and evidence: [SDK-D11](../../docs/decisions/SDK-D11-s13-ios-demo-chat.md).

| Part | Where |
|---|---|
| Formation hub, archive, chat, device facade (platform-neutral, tested on Linux) | `Sources/CircleChatKit` |
| SwiftUI app, nearby carrier (MultipeerConnectivity), QR display and scan | `demo/ios/CircleChat` |
| Two-device UI test | `demo/ios/CircleChatUITests` |
| Xcode project (XcodeGen spec; the generated project is not committed) | `demo/ios/project.yml` |

## Run on two simulators

You need a Mac with Xcode, XcodeGen and the XCFramework (`scripts/build-xcframework.sh`).

1. Start a local provider on port 8787, for example with the Circle Monitor.
2. Build, install and launch the app on two simulators:

```bash
scripts/circle-chat-ios.sh run <udid-a> <udid-b>
```

Then form a Circle and chat:

1. **Person A** taps **+**, enters names and opens the new Circle.
2. Person A taps **Paaren** next to person B's name. The app shows a QR code (Q1).
3. **Person B** taps the scan button and scans Q1. The app then shows Q2.
4. Person A taps **Antwort-Code scannen** and scans Q2.
5. The devices check each other over the nearby link. Then person B taps **Beitreten**.
6. Once every person is paired, person A taps **Circle starten**.
7. Both apps confirm the Circle with the provider. Once it is active, the chat opens from the list.

The simulator has no camera. In debug builds, the QR text can instead be copied on one device and pasted on the other. The simulators share the Mac's pasteboard. This is a development shortcut, not the direct scan that CP-FP-001 requires.

The whole flow also runs automated on two simulators, with its own Node provider on port 8787:

```bash
scripts/circle-chat-ios.sh uitest <udid-anna> <udid-ben>
```

## Chat payload `circle-chat/1`

A chat message is the UTF-8 JSON object `{"v":1,"type":"text","text":…}`:

- the keys appear in exactly this order, in JCS form, with no whitespace;
- the text is at most 4096 UTF-8 octets;
- anything else is shown as an unsupported message.

The Android demo (S14) uses the same format.
