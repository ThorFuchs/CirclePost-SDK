<!-- description: Two people form a Circle and write to each other from two terminals. -->
# The command line tool

`circlepost-cli` is a developer and test tool. It forms Circles and sends messages from terminals. It is not a chat for end users.

## Set it up

[Build it](build.md#command-line) and start a [local server](https://github.com/ThorFuchs/CirclePost-Server/blob/main/docs/guides/quick-start.md) on port 8080 with the origin `https://delivery.example:8443`. Then give each terminal the tool and a common place for the profiles:

```bash
export PATH="$PWD/rust/target/debug:$PATH" CIRCLEPOST_HOME="$(mktemp -d)"
circlepost-cli -p anna profile create --label Anna --server https://delivery.example:8443 --loopback-port 8080 --keys plain-file
circlepost-cli -p eva profile create --label Eva --server https://delivery.example:8443 --loopback-port 8080 --keys plain-file
circlepost-cli profile list
```

```text
Created the profile 'anna'.
Created the profile 'eva'.
anna	Anna	https://delivery.example:8443
eva	Eva	https://delivery.example:8443
```

A profile is one local identity with a server, keys and Circles. `--loopback-port` reaches a server on the same computer without TLS. `--keys plain-file` keeps the keys in unencrypted files. Use it only for tests: without it they are in the key store of the operating system.

## Two people

<!-- run: not here, the command line, because scripts/tour.py runs it in three terminals -->
```bash
circlepost-cli -p anna circle new --via meeting Eva
circlepost-cli -p eva circle join --via meeting
```

The first command shows a code, the second one asks for it. Then both show four digits and ask whether they are the same.

<!-- run: not here, the command line, because scripts/tour.py runs it in three terminals -->
```bash
circlepost-cli -p anna send "Hello Eva"
circlepost-cli -p eva pull
circlepost-cli -p anna leave --yes
```

On two computers in the same local network use `--lan` instead of `--via meeting`.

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
- **The local network** (`--lan`, [`circlepost-lan`](../../rust/circlepost-lan/README.md)) has the format of the Android and iOS demo apps. The connection is not encrypted, the content of the envelopes is. Devices are found only while such a command runs, so keep it open until the Circle is active. Guest networks and firewalls often block it.
- **The shared directory** carries encrypted envelopes and pairing messages, no codes, keys or chat messages. Somebody who can write to it can disturb a formation, not read it. Delete it when the Circle is active for everybody.
- **Arguments are visible** to other programs and in the shell history. `send` without a text reads standard input, and codes are never arguments.
- **Several terminals** can use one profile at the same time, for example `watch` and `send`.
- **Messages** have the format of the demo apps (`circle-chat/1`). They are shown once and stored nowhere.
- A profile answers in a formation once. After a refused comparison of the digits it needs a new formation.
