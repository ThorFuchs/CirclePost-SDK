<!-- description: What has been tested, on which platform, and what has not. -->
# Status

There is no supported release yet, and no conformance or security claim. This page lists what ran and where. A simulator or an emulator is not a device, and nothing here has run on a real phone.

## At a glance

| Part | Tested on | Not tested yet |
|---|---|---|
| Swift SDK | Linux, macOS, iOS simulator | a real iPhone |
| Kotlin SDK | JVM on Linux, Android emulator | a real Android device |
| Rust SDK and command line | Linux; without a server also Windows and macOS | |
| Demo chats for iOS, Android and computers | iOS simulator, Android emulator, two windows, two browsers and two terminals on Linux | an iPhone and an Android phone in one Circle |

The [conformance catalogue](https://github.com/ThorFuchs/CirclePost-Spec/tree/main/conformance) has 235 cases. All of them are NOT_RUN: the tests below are the project's own and do not count as a conformance run.

## What CI runs

| Check | Where | When |
|---|---|---|
| Rust core, engine, SDK, chat logic and command line tool, with the fixtures and vectors of the specification | Linux; the SDK, the chat logic and the tool also on Windows and macOS | Linux and Windows on every pull request, macOS when code for Apple platforms or Rust changes |
| Swift tests | Linux against the library just built; macOS 15 against the XCFramework | Linux on every pull request, macOS as above |
| Kotlin tests | JVM 17 on Linux | every pull request |
| Android library, and the demo chat | emulators with Android 10 and 16; the demo chat with Android 10 | every pull request |
| Interop: each of the three clients with [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server) and with [CirclePost-Cloudflare](https://github.com/ThorFuchs/CirclePost-Cloudflare) in workerd | Linux, over loopback | when a client changes, on every push to main, and every Monday with the newest servers |
| Chat for computers | two windows, two browsers and two terminals on Linux; start on Windows and macOS | when it or the Rust code changes |
| Files of a release, used by a new app | Linux, Windows and macOS | when they change, and for a release |
| Code and commands of the guides | Linux | every pull request |

The interop runs cover formation, sending and fetching, key changes, leaving, expired messages, rate limits, lost answers, a restart of the server and a Circle of eight. The [decision records](decisions.md) say what was tested by hand, and with which result, when a part was built.

## What this does not show

- It is not a conformance run and not an independent review. The tests were written by the project itself.
- Push, App Attest and Android Key Attestation are not implemented.
- The keychain and the file protection of a signed app on a real iPhone, and the key store of a real Android device, were never tried.
