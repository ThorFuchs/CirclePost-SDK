<!-- description: Put an iPhone, an Android phone and a Mac in one Circle, with a server on the Mac. -->
# Try it on real phones

An iPhone, an Android phone and a Mac form one Circle with the [demo chats](demos.md). The server runs on the Mac, and the phones reach it over HTTPS in your Wi-Fi. **Nobody has done this yet.** Write test messages only.

You need a Mac with Xcode, XcodeGen, Rust and OpenSSL 3 or 4, an iPhone with iOS 18 or later and an Android phone with Android 10 or later. All three have to be in the same Wi-Fi, and it has to let its devices reach each other. Guest networks often do not.

## Start the server

Everybody in a Circle uses the same address of the server, and it cannot change later. This page uses `my-mac.local`. Take the name of your Mac in lower case, which System Settings shows under General, Sharing.

In a checkout of [CirclePost-Server](https://github.com/ThorFuchs/CirclePost-Server):

<!-- run: not here, the server for the phones, because they need the local network -->
```bash
swift build --package-path server --product circle-provider
scripts/local-ca.sh ~/circlepost-ca my-mac.local
server/.build/debug/circle-provider \
  --capabilities vendor/circlepost-spec/capabilities-core.json \
  --host 0.0.0.0 --port 8443 --origin https://my-mac.local:8443 \
  --tls-certificate ~/circlepost-ca/server.pem \
  --tls-key ~/circlepost-ca/server-key.pem
```

If macOS asks whether the program may accept connections, allow it. More about the certificate is in [TLS on the local network](https://github.com/ThorFuchs/CirclePost-Server/blob/main/docs/guides/tls.md).

## Trust the certificate

Each device needs `ca.pem`, and only that file. The others are secret.

- **Mac:** open `ca.pem` in Keychain Access, then set it to Always Trust.
- **iPhone:** send it with AirDrop and install the profile in Settings. Then switch on full trust under General, About, Certificate Trust Settings.
- **Android:** copy it to the phone. Search the settings for "CA certificate" and install it from there.

Now open `https://my-mac.local:8443/v1/capabilities` in the browser of each device. Go on only when each one shows a page of JSON without a warning.

If the Android phone does not find the name, use the IPv4 address of the Mac for all devices instead. Make a new certificate for it in a new directory, and start the server with that address in `--origin`.

## Install the apps

In a checkout of this repository:

**iPhone.** Make the Xcode project and open it. It loads the published core, so you do not have to build one.

<!-- run: not here, the iPhone app, because it needs a Mac and a phone -->
```bash
cd demo/ios
xcodegen generate
open CircleChat.xcodeproj
```

Choose your team under Signing & Capabilities for the target CircleChat, choose the iPhone, and run. The iPhone asks you to switch on the developer mode the first time.

**Android.** The [README](../../demo/android/README.md#run) builds the app and installs it over USB. It has to be a debug build, because only that one trusts a certificate you installed yourself.

**Mac.** Start the chat in a window:

<!-- run: not here, the window, because it needs a desktop -->
```bash
cd demo/desktop
cargo run -p circlepost-chat-tauri
```

## Set the address

In the settings of both phone apps, enter `https://my-mac.local:8443` as the HTTPS origin. Switch off **Server auf diesem Mac** on the iPhone and **Server über das USB-Kabel (adb)** on Android. Then end both apps and open them again.

## Form the Circle and write

1. On the iPhone, create a Circle with two other people. Allow the access to the local network when iOS asks.
2. Pair the Android phone with QR codes, and the Mac with a code.
3. Join on both, then start the Circle on the iPhone.
4. Write from each device, and look whether both others show the message.
5. Switch one phone to flight mode, write to it from another device, and switch it back.
6. End an app and open it again. The chat has to be there, and new messages have to arrive.

Write down what fails and at which step, with the versions of both systems. The server prints each request with its status, but no content.

## Clean up

Stop the server with Ctrl-C. Remove the certificate from all three devices and delete `~/circlepost-ca`.
