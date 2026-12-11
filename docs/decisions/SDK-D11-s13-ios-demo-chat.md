# SDK-D11 — S13: iOS demo chat

**Status:** ACCEPTED for the iOS simulator, with two simulators and a local provider on the Mac. Not yet run on an iPhone, which needs TLS (S15) and owner signing. No conformance claim.
**Date:** 2026-12-11 (owner decisions: nearby direct carrier for formation envelopes; Circles of 2 to 8 people)

## Decision

1. **`CircleChatKit` (new target)** holds the chat logic without UI, so it builds on Linux and in CI. It is part of the root package when the XCFramework exists, and is symlinked into the smoke package.
   - **`FormationHub`** (an actor) calls the core for each formation step: create, Q1, scan Q1/Q2, consent, finalize, stop/discard, retransmit.
     - It hands every outbound cir-oob-v1 envelope to a carrier, and every received one back to the core.
     - The core decides admission, order, replay and deadlines.
     - A device without the recipient key reports `.notForThisDevice`.
     - An envelope that arrives before its prerequisites (`(deferred)`) is held, at most 64 of them, and offered again after the next accepted envelope.
   - **`ChatDevice`** ties together the engine (`CircleStorage`), the hub, the archive and an `AuthorizationKeyStore`:
     - The formation's authorization key is stored for its CircleID right after create or scan, before any provider request.
     - Activation runs `FormationProviderDriver` (`activateUntilSettled`): it sleeps until each scheduled request is due and polls while it waits for the others.
     - Only a locally `activated` formation becomes a chat.
     - Labels come from the bound roster the core verified.
   - **`ChatArchive`** keeps the app's own data: the Circle list and the shown messages. The engine gives each plaintext out once, as an event until acknowledged, and the own echo carries no plaintext. So the app stores received texts, and its own texts under their `intentRef`, **before** it acknowledges. The archive uses the same directory rules as the engine: no backup, and `completeUntilFirstUserAuthentication`.
   - **`CircleChat`** (one per Circle, operations run one at a time):
     - refresh = resend a due pending record, Pull, archive;
     - send = store as *sending*, then send; *stored* only after the own echo is integrated;
     - a head change prepares the record again, up to 3 times;
     - Leave.
   - **Payload `circle-chat/1`:** exactly `{"v":1,"type":"text","text":…}` in JCS form, with at most 4096 UTF-8 octets. A receiver checks that it re-encodes to the same bytes; anything else is *unsupported*, never guessed. S14 uses the same format.
2. **Carrier: MultipeerConnectivity, nearby and direct** (owner decision; CDA-FP-001 §5.3 forbids a hidden file service or a CDA mailbox).
   - Encryption is required.
   - A device announces and browses only while a formation is unfinished. It uses rendezvous tags, a 12-character SHA-256 hash of the FormationID, which every member learns from Q1.
   - Only the peer with the smaller random peer name invites; the other side accepts only invitations with a known tag.
   - Every envelope goes to every connected peer. A peer without the key forwards it once (bounded memory), so readiness also reaches members that see only the creator.
   - The peer name is random, never the person's label.
   - Correlation note: a nearby observer can tell that two devices take part in the same attempt, as with the recipient key digest in each envelope.
3. **Trust root unchanged:** direct mutual QR scanning (§3.3).
   - On a device the app scans with VisionKit's `DataScannerViewController`.
   - Where there is no camera (the simulator), only in debug builds, the QR text can be copied and pasted through the Mac's shared pasteboard. The app marks this as a development shortcut that does not equal a direct scan.
   - The UI shows the distinctions §5.6 asks for:
     - intended roster; personally paired (creator) versus initiator-attested (invitee);
     - group verified; readiness x of n;
     - provider pending; active;
     - stopped.
4. **App (`demo/ios`):**
   - SwiftUI for iOS 17, built from an XcodeGen spec; the generated project is not committed. The app target uses Swift language mode 5.
   - Keys go to the Keychain under its own service.
   - Development transport: loopback to `127.0.0.1:<port>`, signed for the pinned HTTPS origin. Defaults are `https://provider.example:8443` and port 8787, as the Circle Monitor uses. ATS allows only local networking.
   - `scripts/circle-chat-ios.sh` does `generate | build | run | uitest`. The derived data stays on the system volume, because codesign fails on exFAT.

## Evidence (2026-12-11)

- **Linux** (Swift 6.4.3):
  - **`CircleChatKitTests`, 7 of 7 pass**, run three times in a row:
    - payload format and negatives;
    - rendezvous tags and envelope memory;
    - three devices forming over an in-memory mesh **in real time** to `readinessComplete`, with equal labels and attempt;
    - retransmissions that change nothing;
    - garbage that is rejected;
    - a local stop before binding.
  - **New interop test `ChatInteropTests`** against the CDA Node harness (CDA `a7e4532`). Three ChatDevices:
    - form over the mesh;
    - activate in parallel over HTTP;
    - chat, with the same lines in the same order on all three, and their own lines *stored*;
    - Cleo's Leave closes the Circle for everyone;
    - a send after closure is refused;
    - the archive keeps the conversation.
  - 21 requests; passed 4 runs in a row.
  - Full suite: **10 of 10**, 334 requests.
- **macOS 27.2 / Xcode 27.2, iOS 27.2 simulators** ("iPhone 18 Pro Max" and a second simulator, "Circle Chat B"):
  - the app builds and launches on both;
  - **two-device UI test `TwoDeviceChatUITests`: Anna and Ben both pass, in two runs.**
    - Anna creates the Circle, shows Q1, takes Q2 and starts the Circle.
    - Ben takes Q1, shows Q2 and consents.
    - The formation envelopes travel **over MultipeerConnectivity between the two simulators**.
    - Activation and chat go through the local Node harness.
    - Each side sees the other's line, and its own line as *stored*.
  - The QR texts travel between the two test processes through files, in place of cameras.
  - The second run (script-started provider) saw 29 requests:

    | Count | Status | Request |
    |---:|---|---|
    | 1 | 201 | provision |
    | 1 | 401 | activation `authentication_failed` (Ben confirmed before Anna's provision; the core retries) |
    | 1 | 202 | activation |
    | 2 | 200 | activation |
    | 2 | 201 | Append |
    | 22 | 200 | Fetch (2-second polling) |

- No Rust change, so the XCFramework from `2c9d72a` still applies.

## Not covered yet (NOT_RUN)

- An iPhone: camera scanning, MultipeerConnectivity between real devices, Keychain and file protection with signing, and HTTPS to a provider (S15).
- 3 to 8 people through the UI. The kit covers 3 on Linux; the UI covers 2.
- Background Pull and Push: the app polls every 2 seconds only while a chat is open.
- Erasing a left Circle from the app, and key rotation from the app (`CircleMember.rotateKey` exists).
- The local network permission prompt on a device, accessibility, and offline restart in the middle of a formation (retransmit on reconnect is built in, but not tested through the UI).
- Android (S14).
