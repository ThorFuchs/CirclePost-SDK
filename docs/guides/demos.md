<!-- description: Circle Chat for iPhone, Android and computers, small apps on the SDK. -->
# Circle Chat

Circle Chat is a small demo chat on the SDK, for iOS, Android and computers. Two to eight people form a Circle with QR codes or a short code and then write to each other. The apps are examples for developers. They are not in a store, and their interface is German.

| | iOS | Android | Computers |
|---|---|---|---|
| Source | [`demo/ios`](../../demo/ios) | [`demo/android`](../../demo/android) | [`demo/desktop`](../../demo/desktop) |
| Interface | SwiftUI | Jetpack Compose | HTML in a Tauri window or in the browser, or the terminal |
| Logic | `CircleChatKit` | `circlepost-chat` for Kotlin | `circlepost-chat` for Rust |
| Finds other devices with | MultipeerConnectivity and the local network | the local network | the local network |
| Runs on | iOS 18 or later | Android 10 or later | Linux, macOS and Windows |
| Tested on | two iOS simulators | the Android emulator | two windows, two Chromium browsers and two terminals on Linux |

On macOS and Windows, CI only checks that the app builds, starts and opens the chat. A simulator and an emulator are not devices. Nobody has run the apps on a real phone yet, and an iPhone and an Android phone have not been in one Circle.

## How it looks

First both people compare four digits. Then they write to each other. The names and texts in the pictures are test data.

| iOS simulator: do both devices show the same digits? | iOS simulator: the chat |
|---|---|
| ![Four large digits, below them the buttons for the same and for other digits](../images/circle-chat-ios-digits.png) | ![A chat with one own message, marked as stored, and one answer](../images/circle-chat-ios-chat.png) |

| Android emulator: do both devices show the same digits? | Android emulator: the chat |
|---|---|
| ![Four large digits, below them the buttons for the same and for other digits](../images/circle-chat-android-digits.png) | ![A chat with one own message, marked as stored, and one answer](../images/circle-chat-android-chat.png) |

The same two steps in a window on Linux:

![A window with the list of Circles on the left and four digits with two buttons on the right](../images/circle-chat-linux-digits.png)

![A window with the list of Circles on the left and a chat with two messages on the right](../images/circle-chat-linux-chat.png)

The tests of the apps take these pictures. The workflow [`pictures.yml`](../../.github/workflows/pictures.yml) runs them.

## Run them

- **iOS.** You need a Mac with Xcode and XcodeGen. The [README](../../demo/ios/README.md#run-on-two-simulators) leads through two simulators.
- **Android.** You need the Android SDK, the NDK and Rust. The [README](../../demo/android/README.md#run) has the commands.
- **Computers.** You need Rust and, on Linux, WebKitGTK. The [README](../../demo/desktop/README.md#try-it) has the commands for one window and for two people on one computer. `circlepost-chat-local` shows the same chat in your normal browser instead of a window. Other computers cannot reach it. `circlepost-chat-terminal` is the chat for a terminal, also over SSH.

All of them talk to a server on your computer, for example the one from the [server guide](https://github.com/ThorFuchs/CirclePost-Server/blob/main/docs/guides/quick-start.md) on port 8787. For real phones, [Try it on real phones](devices.md) has the steps.

On a Mac, the [Playground](https://thorfuchs.github.io/CirclePost/playground/) shows several people and the server in one window. It uses the same `CircleChatKit` as the iOS app.

## What to look at

- **Forming a Circle** is most of the work. The hub, `FormationHub`, moves the envelopes, and the screens only show its state.
- **The history** belongs to the app. The SDK hands out each text once, see [Sessions](sessions.md#pull).
- **The state of an own message** comes from the SDK and not from the app's memory, see [The states of a message](message-states.md).
