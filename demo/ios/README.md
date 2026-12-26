# Circle Chat for iOS (demo)

Circle Chat is a small iOS demo chat on the `CirclePost` Swift module and `CirclePostFFI.xcframework`. Two to eight people form a Circle by scanning each other's QR codes or by typing a short code, then chat through a CirclePost provider. It is for local development only, with no conformance claim. Decisions and evidence: [SDK-D11](../../docs/decisions/SDK-D11-s13-ios-demo-chat.md) and [SDK-D21 §4](../../docs/decisions/SDK-D21-s16b-circlepost-ffi.md).

| Part | Where |
|---|---|
| Formation hub, archive, chat, device facade (platform-neutral, tested on Linux) | `Sources/CircleChatKit` |
| Local network link that iPhone and Android share (`LanCarrier`) | `Sources/CircleChatKit` |
| SwiftUI app, nearby link (MultipeerConnectivity), both links as one carrier (`DeviceCarrier`), QR display and scan | `demo/ios/CircleChat` |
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
2. Person A taps **Paaren** next to person B's name and chooses QR codes or a code (see below).
3. **Person B** taps the join button and pairs the same way.
4. The devices check each other directly (see [below](#how-the-devices-reach-each-other)). Then person B opens the invitation and taps **Beitreten**.
5. Once every person is paired, person A taps **Circle starten**.
6. Both apps confirm the Circle with the provider. Once it is active, the chat opens from the list.

**With QR codes:** person A shows Q1, person B scans it and shows Q2, and person A scans Q2.

**With a code** (CP-PC-001):

1. Person A chooses **Code zeigen**. The app shows a code of the form `NNN-PPPP-PPPP`.
2. Person B chooses **Code** and types it. Read the code from the screen or say it in person; never send it in a message.
3. Both screens show the same four digits. Person A confirms them, and person B sees them again next to **Beitreten**.

A code works once and expires. After three failed attempts for a person, the app stops and warns before it shows another code. The code and the digits are never stored: if person B's app restarts before joining, the invitation can only be cancelled.

The simulator has no camera. In debug builds, the QR text can instead be copied on one device and pasted on the other. The simulators share the Mac's pasteboard. This is a development shortcut, not the direct scan that CP-FP-001 requires.

Both flows also run automated on two simulators, with their own Node provider on port 8787. A third flow, `lan`, pairs by code with the nearby link switched off. `CIRCLE_CHAT_FLOWS=lan` runs only that flow:

```bash
scripts/circle-chat-ios.sh uitest <udid-anna> <udid-ben>
```

## Run on an iPhone

An iPhone cannot reach the loopback of the Mac. Switch off **Server auf diesem Mac** in the settings, and the requests go to the origin over HTTPS. [Try it on real phones](../../docs/guides/devices.md) has all steps.

## How the devices reach each other

While a Circle forms, the devices exchange the formation envelopes directly. The app uses two links at the same time:

- **Nearby** (MultipeerConnectivity): only between Apple devices. Works without a shared WLAN, and the link itself is encrypted.
- **Same WLAN** (DNS-SD and TCP): also reaches the Android demo. Both devices must be in the same network, and the network must let its devices reach each other. Guest networks often do not.

A device found over both links gets each envelope over the nearby link only. If that link drops, the app switches to the WLAN and sends again.

The WLAN link itself is not encrypted. The contents of the envelopes are, but others in the same network can see that a Circle is being formed, the random device name, the random tag of the attempt and the sizes. The device name changes with every start of the app and never contains a person's name. The app announces itself only while a Circle is forming.

The format of the WLAN link, which both platforms must keep:

| Part | Format |
|---|---|
| DNS-SD | type `_circle-lan._tcp`; instance `cc-` and 8 random lowercase hex digits, of which only these 11 characters count; TXT `t` holds the announced tags |
| Connection | the device with the smaller name opens it; a new connection from the same device replaces the old one |
| Frame | 4 octets length (big-endian) of what follows, 1 octet type, content |
| Type 0, hello | first frame in each direction, once: name, line feed, announced tags |
| Type 1 | one envelope, at most 360448 octets |

Any other frame, an unexpected name or no shared tag closes the connection.

iOS asks for access to the local network the first time. Without it, neither link finds other devices.

## Chat payload `circle-chat/1`

A chat message is the UTF-8 JSON object `{"v":1,"type":"text","text":…}`:

- the keys appear in exactly this order, in JCS form, with no whitespace;
- the text is at most 4096 UTF-8 octets;
- anything else is shown as an unsupported message.

The Android demo (S14) uses the same format.
