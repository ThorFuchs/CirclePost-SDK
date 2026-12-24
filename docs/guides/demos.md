<!-- description: Circle Chat for iPhone and Android, two small apps on the SDK. -->
# Circle Chat

Circle Chat is a small demo chat on the SDK, once for iOS and once for Android. Two to eight people form a Circle with QR codes or a short code and then write to each other. The apps are examples for developers. They are not in a store, and their interface is German.

| | iOS | Android |
|---|---|---|
| Source | [`demo/ios`](../../demo/ios) | [`demo/android`](../../demo/android) |
| Interface | SwiftUI | Jetpack Compose |
| Logic | `CircleChatKit` | `circlepost-chat` |
| Finds other devices with | MultipeerConnectivity and the local network | the local network |
| Runs on | iOS 18 or later | Android 10 or later |
| Tested on | two iOS simulators | the Android emulator |

A simulator and an emulator are not devices. Nobody has run the apps on a real phone yet, and an iPhone and an Android phone have not been in one Circle.

## Run them

- **iOS.** You need a Mac with Xcode and XcodeGen. The [README](../../demo/ios/README.md#run-on-two-simulators) leads through two simulators.
- **Android.** You need the Android SDK, the NDK and Rust. The [README](../../demo/android/README.md#run) has the commands.

Both talk to a server on your computer, for example the one from the [server guide](https://github.com/ThorFuchs/CirclePost-Server/blob/main/docs/guides/quick-start.md) on port 8787.

## What to look at

- **Forming a Circle** is most of the work. The hub, `FormationHub`, moves the envelopes, and the screens only show its state.
- **The history** belongs to the app. The SDK hands out each text once, see [Sessions](sessions.md#pull).
- **The state of an own message** comes from the SDK and not from the app's memory, see [The states of a message](message-states.md).
