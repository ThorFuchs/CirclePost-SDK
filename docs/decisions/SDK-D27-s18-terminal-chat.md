# SDK-D27 — S18: chat in the terminal

**Status:** ACCEPTED by the owner on 2026-12-24, with every recommendation of §6.
**Date:** 2026-12-24
**Baseline:** CirclePost `0.1.0-draft.23`, F2, errata CP-E03 to CP-E12. This record changes no wire format.
**Implements:** step S18 of [SDK-D16](SDK-D16-rust-sdk-architecture.md) §10. §2.1 changes one point of it.

## 1. Starting point

- `circlepost-chat` has everything of a chat but its interface, and never asks a question itself ([SDK-D26](SDK-D26-s15d-desktop-chat.md)). The window and the browser are two interfaces on it.
- Both need a graphical desktop. A server or a computer reached over SSH has none.
- `circlepost-cli` is a developer tool with one command per step. It shows no chat.

## 2. Design

One step, one pull request: the example `circlepost-chat-terminal`, the third interface on `circlepost-chat`.

### 2.1 On `circlepost-chat`, not on `circlepost-cli`

SDK-D16 planned this chat on the command line tool, because the logic of a chat was to be there. It is in `circlepost-chat` now. The tool stays as it is, for developers and scripts.

The program is a member of the workspace `demo/desktop` and shares `circlepost-chat-setup` with the other two: the same options, the same directory, the same key store. So the same person can use the window today and the terminal tomorrow, but only one of them at a time.

### 2.2 Interface

- The whole terminal: the Circles on the left, the open one on the right, the line for the next message at the bottom. In a narrow terminal only one side is visible at a time.
- Everything works with the keyboard, and the bottom line names the keys that work now. The mouse stays with the terminal, so that marking and copying work as usual.
- The same steps and words as in the window, in German: form a Circle, show or type a code, compare the digits, consent, chat, leave.
- Colors only support what the text says already. `NO_COLOR` turns them off.

### 2.3 Rules for a terminal

- **Text from others cannot steer the terminal.** Control characters and direction marks are replaced, with the function that `circlepost-cli` has. It moves to `circlepost-chat`.
- **Codes and messages do not stay behind.** The program uses the second screen of the terminal, which has no history. The terminal is put back in order at the end, also after a crash.
- **Pasted text is only text.** A line break in it does not send the message, and no key in it triggers anything.
- **Invitation texts** are longer than a line. They are shown alone, without frames, so that the terminal copies them as one line.
- Leaving a Circle and removing it ask once more, as in the window.

### 2.4 Dependencies

`ratatui` 0.30 with `crossterm` 0.29 draws the screen and reads the keys. Both run on Linux, macOS and Windows. They add 21 crates to the workspace `demo/desktop`, and none to the SDK.

Alternatives: `cursive` has had no release since August 2024. SwiftTUI ([SDK-D12](SDK-D12-tui-library-spike.md)) would need the chat a second time in Swift. A program that asks line by line would be `circlepost-cli` again, and could not show a message that arrives while somebody types.

## 3. Check

- The screens and keys without a terminal, with a state made by hand.
- Two real terminals on Linux (`tmux`) form a Circle and chat, as in `tests/window.py`: against a local provider, and in CI up to the registration.
- Names and messages with escape sequences, a terminal of 40 columns, a paste with line breaks, the end of the program with Ctrl-C.
- On Windows and macOS CI checks that it builds, not more.

## 4. Trial (Linux, 2026-12-24)

A small program with `ratatui` 0.30.2 in `tmux` 3.4: umlauts, an emoji, a combined accent and Hebrew letters take the right width; an escape sequence in a text does not reach the terminal; a text of 240 characters in a window of 80 columns is copied as one line. The OSV database lists no advisory for the 63 crates.

## 5. Limits

- An example for developers, without installers, like the window.
- No notifications beyond a mark in the list.
- A screen reader reads a full-screen terminal program poorly. The window is the better choice there.
- A server without a desktop often has no key store. Then only `--plain-file-keys` works, which has to be chosen.
- Over SSH the program finds the devices in the network of the remote computer, not in that of the person. Invitation texts work anywhere.

## 6. Questions for the owner (answered: as recommended)

1. **On `circlepost-chat` instead of `circlepost-cli` (§2.1).** Recommended: yes.
2. **Full screen (§2.2).** Alternative: line by line, simpler and better for screen readers, but messages arrive between what somebody types. Recommended: full screen.

## 7. Result (2026-12-24)

`demo/desktop/circlepost-chat-terminal` is the program. Keys go into `app.rs` and commands come out; it knows neither the terminal nor the device. `view.rs` draws. Differences from §2:

- **A button is chosen by what it does, not by its place.** When a new state takes the chosen button away, none is chosen, and Enter does nothing until the person chooses again. So nobody confirms the digits by pressing Enter once too often.
- **Name and server** are suggested from the Circles that exist. Nothing is stored for that.
- **Direction marks in own texts** are left out when they are typed or pasted, because the terminal could not show them.

`tests/terminal.py` drives two terminals in `tmux` on Linux: a Circle with a code, a name with an escape sequence, messages in both directions, a paste with a line break, a terminal of 40 columns, a new start, leaving and removing, against a local CirclePost-Cloudflare provider. A second Circle is formed with invitation texts, copied out of one terminal and pasted into the other. After Ctrl-C and after a `SIGTERM` the shell is usable again, and no code, message or invitation is left in its history. CI runs it without a provider, up to the registration of the Circles.

Not tested: other terminals than `tmux`, a real phone, the system key store. On Windows and macOS CI builds the program and tests screens and keys without a terminal. On Windows the program cannot tell a paste from typing, so a line break in it sends the message there.
