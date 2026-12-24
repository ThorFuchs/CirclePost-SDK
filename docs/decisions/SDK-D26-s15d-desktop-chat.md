# SDK-D26 — S15d: chat for computers, as an app and in the browser

**Status:** ACCEPTED by the owner on 2026-12-24, with every recommendation of §6.
**Date:** 2026-12-24
**Baseline:** CirclePost `0.1.0-draft.23`, F2, errata CP-E03 to CP-E12. This record changes no wire format.
**Implements:** [SDK-D16](SDK-D16-rust-sdk-architecture.md) §5, §6 and step S15d of its §10. §3.2 and §3.4 change two points of SDK-D16.

## 1. Starting point

- Android and iOS have a demo chat app. Computers have only `circlepost-cli`, a developer tool.
- The Rust SDK, the key stores of the three systems and the carrier for the local network exist ([SDK-D24](SDK-D24-s15c-rust-sdk-and-cli.md), [SDK-D25](SDK-D25-s19-lan-carrier-for-computers.md)).
- What the Kotlin and Swift chat libraries do beyond the SDK (formation flow, chat history, state of sent messages) exists in Rust only inside the command line, mixed with its questions, and without a history.

## 2. Steps

| Step | Content | Check |
|---|---|---|
| **S15d-1** | Crate `circlepost-chat`: everything of the chat but its interface. `circlepost-cli` uses it for the formation | the tests of the command line stay green unchanged; two and three devices in one process; formation with the Kotlin side |
| **S15d-2** | `tauri-plugin-circlepost` and the example app `circlepost-chat-tauri` with the web interface `circlepost-chat-web` | the interface in a browser engine on Linux; the app starts and forms a Circle on Linux; it builds and starts on Windows and macOS |
| **S15d-3** | `circlepost-localhost` and the example `circlepost-chat-local`: the same interface in the normal browser | attacks of §3.4 as tests; two browsers form a Circle and chat |

One pull request per step.

## 3. Design

### 3.1 `circlepost-chat`

The Rust counterpart of `CircleChatKit` and `kotlin/circlepost-chat`, with the same rules:

- **`ChatDevice`** holds one engine, its keys, the history and the carrier. The application gives it commands (create a Circle, type a code, confirm the digits, consent, send, leave) and receives its state and changes as events. It never asks a question itself, so a window, a browser and a terminal can use it.
- **History** in an SQLite database of its own next to the engine: Circles, messages and the delivery state of own messages (`not sent`, `sending`, `stored`, `failed`). A message is stored before the engine is told that it was read. Like the engine database it is readable only by the user, and **not encrypted**.
- **Format** `circle-chat/1`, moved here from the command line.
- **Pairing** by typed code over the local network. The texts of the QR codes remain as a way to copy by hand. No camera.
- One process per directory: a second start of the app reports that it is open already. The command line keeps its own profiles.

### 3.2 One set of commands for both routes

The interface speaks to the Rust side with JSON commands and events. They are defined once in `circlepost-chat`; the Tauri plugin and the local server only carry them.

- Keys, MLS state and server credentials never reach the interface. Codes, digits, names and messages do.
- **Change to SDK-D16 §6:** the plugin therefore offers the chat with its text format, not the SDK for any format. An application with a format of its own uses the crate `circlepost` in its Rust part and writes its own few commands. A generic plugin would need a second set of commands that no example uses.

### 3.3 The app (`circlepost-chat-tauri`)

- **Tauri 2** (2.13.1 today). Version 3 is an alpha and is not used.
- **Interface** in plain HTML, CSS and JavaScript modules, without a framework, Node.js or a build step. It is an example that others read, and it adds no npm dependencies. Text from others is only ever set as text, never as HTML.
- **Rights:** the page may call only the commands of the plugin. No access to files, programs or other web pages; the content security policy allows only the app's own files.
- **Languages:** German, as in the phone apps.
- **A workspace of its own** in `demo/desktop`, so that the SDK and its checks need neither Tauri nor WebKit.
- Messages arrive while the app is open. No push, no icon in the menu bar, no start with the computer.
- **No installers and no signature.** Whoever wants to try the app builds it. On macOS an app with a window makes the system ask for access to the local network; without a signature it may ask again after each build.

### 3.4 The browser route (`circlepost-localhost`)

The shell of SDK-D16 §5: only `127.0.0.1` and `::1`, a random port, exact `Host` and `Origin`, no CORS, the strict headers, files only from the binary.

- **Change to SDK-D16 §5: no session cookie.** Cookies are not separated by port ([RFC 6265](https://www.rfc-editor.org/rfc/rfc6265#section-8.5) §8.5): another web server on the same computer would receive the cookie as soon as the browser visits it. Instead the page exchanges the token of the opened address for a secret in its session storage, which browsers do separate by port, and sends it as a header with each request. A foreign page cannot send that header either.
- The address with the token is not a program argument, because other users of the computer can read those. The program writes a small file that only the user can read and opens it; the file leads to the address. The token works once and for 60 seconds.
- Events come as a streamed response, so WebSocket is not needed.
- `axum` 0.8 serves the requests.

### 3.5 Dependencies

`circlepost-chat` adds none that the workspace does not have. `circlepost-localhost` adds `axum`. The app adds about 220 crates through Tauri, in its own workspace. On Linux it needs WebKitGTK 4.1, on Windows WebView2, which Windows 10 and 11 include.

## 4. Trial (Linux, 2026-12-24)

A window with Tauri 2.13.1, the crates `circlepost` and `circlepost-lan` built in, on a virtual display:

- It builds with `rusqlite` 0.40 (SDK-D23). The page called a command that opened the engine and started the carrier, and an event from Rust reached the page.
- The process listened on no TCP port after that.
- The OSV database lists no advisory for the 216 crates that Tauri added.

Not tried: Windows, macOS.

## 5. Limits

- It is an example for developers, not a product: no updates, no notifications, one device per membership.
- `tauri-driver` tests a window only on Windows and Linux. On macOS CI checks that the app builds and starts; the interface itself is tested in a browser engine.
- A person or program with the user's own rights on the computer can read the databases, as with the command line.
- The test of a computer with real phones (S19-3) stays open, and this step needs it before desktop ↔ iPhone can be called tested.
- Nothing is published to crates.io or elsewhere.

## 6. Questions for the owner (answered: as recommended)

1. **Steps of §2**, one pull request each, the app before the browser route. Recommended: yes.
2. **Example without installers and signature (§3.3).** Alternative: signed installers, which need certificates from Apple and for Windows. Recommended: example.
3. **The two changes to SDK-D16**: one set of commands with the chat format (§3.2), and a header instead of a cookie (§3.4). Recommended: yes.

## 7. S15d-1: result (2026-12-24)

`rust/circlepost-chat` exists and `circlepost-cli` forms its Circles with it. Differences from §3:

- **The history holds only messages.** Which Circles there are, their members and their state come from the engine each time, so the two databases cannot contradict each other. The history also notes what the person removed, because the engine never forgets a formation.
- **One state instead of many events.** The device publishes everything there is to show as one value, and only its changes. A window that was busy or opens late misses nothing. A counter per Circle says when to read its messages again.
- **No automatic second send.** A message that was not sent stays visible as such, and the person sends it again.
- **After a restart** the four digits of a code can no longer be shown. The state then has none, and the interface must ask whether they were compared.

One fault of the command line was found and corrected on the way: whoever missed a message of a formation and then its stop could not read the stop, and waited until the formation expired. Now the missed messages are sent before it.

Tested on Linux:

- Two and three devices in one process with a provider in memory: pairing by code and by text, wrong codes, differing digits, declining, stopping, restarts in between, messages written at the same moment, no network, an unanswered send with a restart, leaving and removing. Once over the real network interfaces.
- The tests of the command line are unchanged and pass, also the three with the local CirclePost-Cloudflare provider.
- The Kotlin chat module passes its tests, among them a Circle formed by the Kotlin side and the command line.

Not tested: `ChatDevice` against a real provider (the command line covers the same SDK calls there), a real phone.

## 8. S15d-2: result (2026-12-24)

`demo/desktop` holds the app: `tauri-plugin-circlepost` (two commands: `run` for a `Command`, `watch` for the `State`), the web interface in `web`, the window in `circlepost-chat-tauri`, and `setup` with what the browser route needs as well (options, directory, key store). Differences from §3:

- **The digits after a restart.** An invitee whose app was closed between the digits and the consent cannot join any more, as in the phone apps: nobody can say whether they were compared. This also affects whoever joined with an invitation text.
- **Languages:** German only, the texts are in `web/app.js`.

`tests/window.py` drives two real windows on Linux through WebKitWebDriver: a Circle with a code, messages in both directions, a new start, leaving and removing, against a local CirclePost-Cloudflare provider. It also checks that names and messages stay text, that the page can call nothing but the chat, reaches no other address and cannot be led to another page, and that a second start says that the chat is open already. CI runs it without a provider, up to the registration of the Circle.

Not tested: a real phone, the system key store from the window, a screen reader. On Windows and macOS CI only checks that the app builds, starts and opens the chat; the interface there has not been looked at.

## 9. S15d-3: result (2026-12-24)

`rust/circlepost-localhost` is the shell, `demo/desktop/circlepost-chat-local` the program that serves the interface of `demo/desktop/web` with it. Only `web/transport.js` knows which of the two ways it uses. Differences from §3.4 and SDK-D16 §5:

- **Only `127.0.0.1`**, not `::1` too. One address means one exact `Host` and `Origin`, and nothing is gained by a second one.
- **The file that leads to the page** belongs to the temporary directory of the user and goes after a minute, or with the program. Browsers in a sandbox may not read it, so the terminal shows the address as well.
- **Requests of other pages** are also refused by `Sec-Fetch-Site`, where the browser sends it. The one exception is opening the page itself, which holds nothing without a session.
- Each opened page has its own session, so two tabs work. A session ends with its tab or with the program.

`circlepost-localhost/tests/attacks.rs` sends raw requests: foreign, missing and doubled `Host` and `Origin`, an absolute target, requests marked as cross-site, preflights, wrong, used and missing tokens and sessions, the other addresses of the computer. `demo/desktop/tests/browser.py` drives two real browsers through the same steps as `tests/window.py`, and checks that a foreign page reads nothing, that an address works once, and that nothing of it is left after the end.

Not tested: Firefox and Safari, the browser route on Windows and macOS beyond its start, a real phone.
