# Circle Chat for Android (demo)

The Android counterpart of [`demo/ios`](../ios/README.md), on `kotlin/circlepost-android` and `kotlin/circlepost-chat`. Two to eight people form a Circle by scanning each other's QR codes or by typing a short code, then chat through a CirclePost provider. It is for local development only, with no conformance claim. Decision and evidence: [SDK-D22 §3.8](../../docs/decisions/SDK-D22-s17-kotlin-on-the-core.md).

Requirements: Android 10 (API 29) or later, and all devices in the same Wi-Fi while a Circle forms. Some guest networks block connections between devices.

## Run

You need the Android SDK (`ANDROID_HOME`), the NDK and Rust.

```bash
ANDROID_NDK_HOME=<ndk> scripts/build-android-libs.sh
kotlin/gradlew --project-dir kotlin :demo-android:installDebug
adb reverse tcp:8787 tcp:8787
```

The app sends every provider request to `127.0.0.1:8787` on the device. `adb reverse` forwards it to a provider on the computer, for example `circle-provider`. With the switch in the settings off, the requests go to the origin over HTTPS instead, see [Try it on real phones](../../docs/guides/devices.md). A debug build also trusts certificate authorities that you installed on the phone.

## Test

`:demo-android:api29DebugAndroidTest` starts its own emulator; `:demo-android:connectedDebugAndroidTest` uses a running one. The test needs no provider and no second device.
