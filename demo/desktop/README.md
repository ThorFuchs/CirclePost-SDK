# CirclePost chat for computers

An example for developers ([SDK-D26](../../docs/decisions/SDK-D26-s15d-desktop-chat.md)): the chat of the phone apps for macOS, Windows and Linux. There are no installers and no signature; whoever wants to try it builds it.

| Directory | Content |
|---|---|
| `web` | The interface: HTML, CSS and JavaScript modules, no build step |
| `tauri-plugin-circlepost` | Gives the page the commands and the state of [`circlepost-chat`](../../rust/circlepost-chat/README.md) |
| `circlepost-chat-tauri` | The app with a window |
| `circlepost-chat-local` | The same interface in the normal browser, over [`circlepost-localhost`](../../rust/circlepost-localhost/src/lib.rs) |
| `circlepost-chat-terminal` | The chat in a terminal, for computers without a graphical desktop ([SDK-D27](../../docs/decisions/SDK-D27-s18-terminal-chat.md)) |
| `setup` | Options, directory and key store |

## Try it

```sh
cd demo/desktop
cargo run -p circlepost-chat-tauri
```

Linux needs `libwebkit2gtk-4.1-dev`, `librsvg2-dev` and `libxdo-dev` (names of Debian and Ubuntu), and a key store such as GNOME Keyring. Windows needs WebView2, which Windows 10 and 11 include. macOS asks whether the app may find devices in the local network.

Two people on one computer, with a local server on port 8787:

```sh
cargo run -p circlepost-chat-tauri -- --home /tmp/anna --loopback-port 8787
cargo run -p circlepost-chat-tauri -- --home /tmp/eva --loopback-port 8787
```

`--via DIRECTORY` forms Circles over a shared directory instead of the network. `--plain-file-keys` keeps the keys in unencrypted files.

In the normal browser instead of a window, with the same options:

```sh
cargo run -p circlepost-chat-local
```

The program opens the page and prints its address. The address works once and for a minute; Enter in the terminal makes a new one. The chat runs until Ctrl-C ends the program. Some browsers may not read the small file that leads to the page, such as those installed as a Snap or Flatpak: open the printed address there. `--no-browser` only prints it.

In a terminal, also with the same options:

```sh
cargo run -p circlepost-chat-terminal
```

It needs none of the packages above but the key store. Everything works with the keyboard, and the last line names the keys. A computer without a graphical desktop often has no key store; then only `--plain-file-keys` works. Over SSH the program finds the devices in the network of that computer, not in yours: use invitation texts then.

All three use the same directory, so only one of them can be open at a time.

## Good to know

- In a browser its extensions can read the page, and programs that run with your rights can read the address. The app with a window has no extensions.
- Messages arrive while the app is open. There is no push.
- Keys are in the key store of the system. The messages and the state of the encryption are in files that only you can read, **not encrypted**. Keep the directory out of backups.
- On Windows the terminal program cannot tell a paste from typing: a line break in it sends the message.
- The page may use the chat and nothing else: no files, no programs, no other addresses. Text from others only ever becomes a text node (`web/dom.js`).

## Tests

```sh
cargo test --workspace
cargo build && xvfb-run -a python3 tests/window.py   # Linux, needs webkit2gtk-driver
python3 tests/browser.py                             # Linux, needs Chrome and chromedriver
python3 tests/terminal.py                            # Linux, needs tmux
python3 tests/start.py                               # every system: app and browser route start
```

`--port PORT` lets the first three go on with a chat over a local server for `https://delivery.example:8443`.
