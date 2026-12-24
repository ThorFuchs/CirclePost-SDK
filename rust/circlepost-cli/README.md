# circlepost-cli

A developer and test tool for CirclePost ([SDK-D24](../../docs/decisions/SDK-D24-s15c-rust-sdk-and-cli.md)). It forms Circles and chats from the command line, on the crate [`circlepost`](../circlepost/README.md). It is not a chat for end users; that is S18.

## A chat in two terminals

Build with `cargo build -p circlepost-cli` in `rust/`. The two terminals may be on two computers in the same local network.

```sh
# Terminal 1
circlepost-cli -p anna profile create --label Anna --server https://delivery.example
circlepost-cli -p anna circle new --lan Eva    # shows a code

# Terminal 2
circlepost-cli -p eva profile create --label Eva --server https://delivery.example
circlepost-cli -p eva circle join --lan        # asks for the code
```

Instead of `--lan`, `--via DIR` uses a directory that both can reach, for networks that block the discovery. Both terminals then show four digits and ask whether they are the same. After that:

```sh
circlepost-cli -p eva watch
circlepost-cli -p anna send "Hello"
```

For a server on the same computer without TLS add `--loopback-port PORT` to `profile create`. `--server` stays the origin that the server was started with.

## Commands

| Command | What it does |
|---|---|
| `profile create`, `profile list` | A profile is one local identity with a server, keys and Circles. `-p` or `CIRCLEPOST_PROFILE` chooses it |
| `circle new --lan NAME…` | Forms a Circle and shows one code after the other. With `--text` it shows texts to copy instead |
| `circle join --lan` | Joins with a code or such a text |
| `circle resume --lan`, `circle stop --lan` | Goes on with an interrupted formation, or ends it |
| `circle list` | Circles and formations with the start of their ID |
| `send [TEXT]` | Sends the text, or standard input |
| `pull`, `watch` | Shows new messages once, or as they arrive |
| `leave` | Leaves, which closes the Circle for everybody |

With more than one Circle, `--circle` takes the first characters of its ID. Codes and messages go to standard output, everything else to standard error. The exit code is 0, 1 after a failure or 2 after wrong usage.

## Good to know

- **Keys.** They are in the key store of the operating system. `--keys plain-file` keeps them in unencrypted files; use it only for tests. The database with the MLS state is unencrypted in either case and readable only by you.
- **The local network** (`--lan`, [`circlepost-lan`](../circlepost-lan/README.md)) has the format of the Android and iOS demo apps. The connection is not encrypted, the content of the envelopes is. Devices are found only while such a command runs, so keep it open until the Circle is active. Guest networks and firewalls often block it.
- **The shared directory** carries encrypted envelopes and pairing messages, no codes, keys or chat messages. Somebody who can write to it can disturb a formation, not read it. Delete it when the Circle is active for everybody.
- **Arguments are visible** to other programs and in the shell history. `send` without a text reads standard input, and codes are never arguments.
- **Several terminals** can use one profile at the same time, for example `watch` and `send`.
- **Messages** have the format of the demo apps (`circle-chat/1`). They are shown once and stored nowhere.
- A profile answers in a formation once. After a refused comparison of the digits it needs a new formation.

## Tests

`cargo test -p circlepost-cli` runs the program in several terminals up to the registration with the server, over a directory and over the real network of the computer. `CommandLineTest` in `kotlin/circlepost-chat` forms Circles between it and the Kotlin side of the Android app. `CIRCLE_INTEROP_CLIENT=cli scripts/circle-s04-interop.sh CHECKOUT` runs whole chats against a local server.
