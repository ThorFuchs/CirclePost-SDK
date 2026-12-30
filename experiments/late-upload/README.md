# Late uploads: an experiment

A phone may start a background upload long after the app asked for it. A CirclePost signature is valid for 300 seconds. This experiment measures how old a signature is when the upload really arrives. It belongs to section 9 of the proposal [CP-E15](https://github.com/ThorFuchs/CirclePost-Spec/blob/claude/project-thread-qv7q8p/spec/errata/CP-E15-file-store.md), a file store for large files.

It is no part of the SDK, no Delivery Service and no example for an app. It sends random bytes over plain HTTP with throwaway keys. **Use it only in a network that you trust.** Nothing has run on a real phone yet.

| File | What it is |
|---|---|
| `server.py` | receives the parts, checks each signature, logs times and header fields, and reports. It stores no content and refuses no part for its age |
| `ios/` | app for iPhone with a background session, for candidates A and B of the proposal |
| `android/` | app for Android with a user-initiated job (from Android 14) and a foreground service |

- **A:** the app signs all parts when it hands them over, for 24 hours.
- **B:** the app signs each part again in `willBeginDelayedRequest`, for 300 seconds.
- On Android the app's own code runs during the transfer, so it signs each part at its start.

## Prepare

**Server**, on a computer in the same Wi-Fi as the phone, with Python 3.11 or later:

```bash
python3 -m pip install cryptography
python3 server.py serve
```

The apps need its address, for example `http://192.168.0.2:8790`. The computer must stay awake: on a Mac, `caffeinate -is python3 server.py serve`.

**iPhone** with iOS 18 or later, from a Mac with Xcode and XcodeGen:

```bash
cd ios && xcodegen generate && open LateUpload.xcodeproj
```

Choose your team under "Signing & Capabilities" and run the app on the phone. Then **stop it in Xcode and start it from the Home Screen**: with the debugger attached, iOS does not suspend an app. Allow the local network when iOS asks.

**Android** 10 or later, with an Android SDK and `ANDROID_HOME`:

```bash
cd android && ../../../kotlin/gradlew -p . installDebug
```

## Run

Each run sends 16 parts of 4 MiB. Wait for the end of one run before the next, because a new run cancels the old one. Swiping the app away on the iPhone cancels all transfers, so do not do it during a run.

| Run | Settings | Then |
|---|---|---|
| 1 | iPhone, A, "Let the system choose the time" on | lock the phone and leave it, first without Wi-Fi, later with Wi-Fi and power, best over night |
| 2 | iPhone, B, start after 60 seconds, the rest as in run 1 | the same |
| 2b | iPhone, B, start after 3600 seconds | lock the phone at once |
| 3 | iPhone, A and then B, "End the app when it goes to the background" on | hand over, go to the Home Screen, lock the phone |
| 4 | iPhone, A and then B, break in part 3 | lock the phone |
| 5 | iPhone, A and then B, 100 kbit/s | lock the phone; each part needs almost 6 minutes |
| 6 | Android 14 or later, once with break in part 3 and once without | lock the phone; in one run turn Wi-Fi off and on |
| 7 | Android before 14, or the foreground service chosen in the app | the same |

After each run open the app and tap **Send the log to the server**. If parts are missing, the app can hand them over again.

**Mobile data.** The server is only in the local network, so without Wi-Fi the parts wait. A run over mobile data needs an address that the phone reaches from outside. This experiment does not set one up.

## Read the result

```bash
python3 server.py report
```

For each run it says how old the signatures were, whether a signature came twice, how often the callback came, and which header fields the system added. The rule of the proposal is:

- **B**, if in every run with B the line "300 s until the header fields would do" says yes.
- Otherwise **A**, with the largest value of "shortest of 3600, 21600 and 86400 s that would do" over all runs with A.

A part that the server cut off counts as well, because a real service would have seen its signature too. A few runs on one or two phones show that something fails. They do not prove that it always works.

The data lies in `data/`, with the names of the phones and local addresses. Look at it before you share it.

## Check the experiment itself

`python3 -m unittest test_server` tests the server. `../../../kotlin/gradlew -p . assembleDebug lintDebug` in `android/` builds the Android app.
