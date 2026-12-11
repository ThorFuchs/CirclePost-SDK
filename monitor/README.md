# Circle Monitor: macOS app for the local provider

A SwiftUI app for macOS 15 and later. It runs the local CDA development provider
([`provider/`](../provider/README.md)) in its own process and shows what
happens in it:

- **Provider:** whether it runs, where it listens, the origin it serves, its
  data directory and the test clock offset.
- **Circles:** every Circle in the store, with its state, its formation
  outcome, head, retention floor and the number and size of stored messages.
- **Members** of a Circle: their state, whether they confirmed the formation,
  the active key ID and the number of registered keys, a pending key
  rotation, their stored messages, their requests and their last operation.
- **Requests:** every answered request with time, Circle, member, operation,
  status, problem code, sequence, payload size and Circle state.

![All requests: counters, status classes and the request log](../docs/images/circle-monitor-requests.png)

![One Circle: state, counters, members and its requests](../docs/images/circle-monitor-circle.png)

The pictures show the app after three SDK interop tests ran against it
(build `eb4eeea`).

**Metadata only.** The app never shows a message payload, a message ID, a
public or private key, a signature, a nonce, a formation commitment or a
descriptor. The provider never hands them out: the monitor reads only the
`ProviderEvent` stream and `CircleProvider.overview()`, which leave them out.
A test checks that the overview contains no payload, no public key and no
commitment.

**Local development only.** The app makes no conformance, qualification or
security claim. It listens on the loopback interface; the local network with
TLS comes in S15.

## Layout

| Target | Content |
|---|---|
| `CircleMonitorKit` | `ProviderHost` (provider, HTTP listener and optional test control listener in this process), `ActivityLog` (request log and counters), `MonitorModel` (observable state for the interface), German labels, the embedded capabilities fixture (edition 0.1.0-draft.22). Builds on Linux too; CI tests it there. |
| `CircleMonitor` | The SwiftUI app (macOS only): sidebar with provider status and Circles, request table, Circle detail with member table, toolbar and menu for start/stop, clock and database restart. |

## Run

```bash
swift run --package-path monitor CircleMonitor
```

On an exFAT or FAT volume, add `--scratch-path` on the system volume (for
example `/tmp/circle-monitor-build`).

`scripts/build-monitor-app.sh` builds a double-clickable, ad-hoc signed
`Circle Monitor.app` into `build/`.

The settings (Cmd-,) choose the listen address and port (default
`127.0.0.1:8787`), the origin the clients pin (default
`https://provider.example:8443`), an optional loopback test control port and
the data directory (default: a new temporary directory per start). The
provider always offers the baseline of edition 0.1.0-draft.22
(`capabilities-core.json`). A data directory written by an earlier edition is
refused at start (fresh stores only, no migration).

The **clock** menu moves the provider's test clock forward (one minute up to
31 days), for formation expiry, rotation expiry and retention. The clock never
moves back; stop and start the provider for a fresh one.

## Development options

| Option | Meaning |
|---|---|
| `--start` | Start the provider at launch |
| `--port N`, `--control-port N`, `--origin URL`, `--dir PATH` | Override the settings for this launch (not saved) |
| `--log-requests` | Print the `circle-provider` start line and request lines |
| `--snapshot PATH` | Write the window as a PNG every `--snapshot-after` seconds (default 5) |
| `--select-circle` | Also write the newest Circle to `PATH-circle.png` |
| `--quit-after-snapshot` | Quit after the first snapshot |

With `--log-requests`, `scripts/circle-s04-interop.sh` runs the interop suite
against the app (`CIRCLE_INTEROP_PROVIDER=monitor`, one fresh app process per
test).
