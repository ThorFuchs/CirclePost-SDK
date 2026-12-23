# SDK-D25 — S19: local network carrier for computers

**Status:** ACCEPTED. The owner accepted every recommendation of §5 on 2026-12-23. S19-1 (§6) and S19-2 (§7) are implemented.
**Date:** 2026-12-23
**Baseline:** CirclePost `0.1.0-draft.23`, F2, errata CP-E03 to CP-E12. This record changes no wire format.
**Implements:** step S19 of [SDK-D16](SDK-D16-rust-sdk-architecture.md) §10 for macOS, Windows and Linux. Android and iOS have their side since S17 ([SDK-D22](SDK-D22-s17-kotlin-on-the-core.md) §3.8).

## 1. Starting point

- Phones form a Circle over the local network: DNS-SD `_circle-lan._tcp` and TCP, format in the header of [`LanCarrier.kt`](../../kotlin/circlepost-chat/src/main/kotlin/org/circlepost/chat/LanCarrier.kt).
- `circlepost-cli` forms a Circle only through a directory that both terminals can reach. A computer and a phone have no such directory, so they cannot form one together.
- The carrier matters only while a Circle is formed. Messages of an active Circle go through the server as before.

## 2. Steps

| Step | Content | Check |
|---|---|---|
| **S19-1** | Crate `circlepost-lan`: discovery, connections, frames | unit tests over real TCP with a simulated discovery, with the same cases as the Kotlin and Swift tests; real discovery between two processes on Linux, and on the macOS and Windows runners as far as they allow multicast |
| **S19-2** | `circlepost-cli` uses it | two and three terminals without a shared directory; the command line together with the Kotlin carrier in one formation |
| **S19-3** | Computer with a phone | the command line on a Mac with the iOS app and with the Android app; needs the owner's devices |

One pull request per step.

## 3. Design

### 3.1 Crate `circlepost-lan`

A crate of its own, because a server that uses `circlepost` needs no discovery. The command line uses it now, the terminal chat (S18) and the desktop examples (S15d) later. It knows no engine and no keys: it takes tags and octets and returns octets.

- **Interface.** `set_tags` starts, changes or ends the announcement; an empty set ends everything. `send` goes to every peer, and `forward` passes an envelope for somebody else on once. Events: an envelope with its peer, a new connection (time to send again), the current peers.
- **Rules.** Those of the phones, unchanged: random instance name, only the smaller name connects, both sides say hello first, 16 connections, 256 queued envelopes per peer, 360,448 octets per envelope, a lost connection is dialed again after 0.5 to 15 seconds, keepalive notices a vanished peer after about 25 seconds.
- **Several addresses.** A computer often has more networks than a phone (cable, Wi-Fi, VPN, containers). The carrier tries each announced address in turn.
- **Tags.** The rendezvous tags of `Rendezvous.kt` and `Rendezvous.swift`, with common test vectors.

### 3.2 Discovery: `mdns-sd`

Recommended is [`mdns-sd`](https://crates.io/crates/mdns-sd) 0.23 (Apache-2.0 or MIT, Rust 1.71, no entry in the OSV database). It speaks mDNS itself, so one code path serves all three systems and nothing has to be installed.

| Alternative | Why not |
|---|---|
| `zeroconf`, `astro-dnssd` | use the service of each system: they need Avahi and its development files on Linux, and `zeroconf` needs Bonjour on Windows |
| `libmdns` | only announces, does not look for services |
| `simple-mdns`, `searchlight` | hardly used; the latter had its last release in 2023 |

A trial on Linux on 2026-12-23, also next to a running Avahi, which uses the same port:

- The crate found a service that Avahi announced. Avahi found one of the crate, and noticed when it left.
- A changed TXT entry reached another instance of the crate within a second. Android's own discovery does not report such a change; the demo app has to ask again.

### 3.3 `circlepost-cli`

`circle new`, `join`, `resume` and `stop` take `--lan` in place of `--via DIR`. The directory stays, for tests and for networks that block multicast. The steps, the code and the four digits are the same. When nobody is found for 20 seconds, the program names the usual reasons: another network, a guest network, a firewall.

A new connection makes the program send the current envelopes again, and it forwards envelopes for others, as the apps do.

### 3.4 Permissions of the systems

- **macOS** allows tools that are started from Terminal or over SSH. An application with its own window makes macOS ask the person, and needs a signature to be recognized again ([TN3179](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy)). That concerns S15d.
- **Windows** may ask about its firewall on the first start.
- **Linux** distributions with an active firewall may block incoming connections. Then a formation works only if the other side accepts the connection.

## 4. Limits

- **The connection is not encrypted**, as on the phones. The content of envelopes is. Somebody in the same network sees that two devices take part in one attempt, and the routing members of the envelopes. An encrypted connection would need a new format on all platforms.
- Anybody in the network can announce a service with a tag they saw and be connected. The core refuses their envelopes, as today.
- No connection beyond the local network, and none where devices are isolated from each other, as in many guest networks.
- No background service: the announcement exists only while a formation command runs.
- Nothing is published to crates.io.

## 5. Questions for the owner

1. **Steps of §2.** Recommended: yes, one pull request each.
2. **Crate and library (§3.1, §3.2).** Recommended: `circlepost-lan` with `mdns-sd`. It is a new dependency.
3. **Unencrypted connection as on the phones (§4).** Recommended: yes, so that computers and phones understand each other without changes to the apps.

## 6. S19-1: result

The crate [`rust/circlepost-lan`](../../rust/circlepost-lan/README.md) has the interface and the rules of §3.1. Differences from the phones:

- It tries every address of a peer, 4 seconds each, and loopback addresses last.
- It gives up an address as soon as the peer no longer announces it. On Windows a connection to a closed port takes seconds to fail, so a peer that had started again was found late.
- A carrier can be closed so that the program waits until the others have been told.
- The host name in the announcement is the random device name, not the name of the computer.

**Checks on Linux (2026-12-23)**

- 19 tests, most of them with the cases of `LanCarrierTest.kt` over real TCP, among them a peer that stops reading, too many connections, broken frames and strangers.
- One test with two carriers over real multicast DNS: no connection without a shared attempt, one after the tags change, and again after a pause.
- By hand: a service announced by Avahi is found and connected.

Not tested: a phone or the Kotlin and Swift carriers on the other side, two computers.

## 7. S19-2: result

`circle new`, `join`, `resume` and `stop` take `--lan` or `--via DIR`; one of them is required. Details that §3.3 leaves open:

- Before a code run the program looks for devices with the code's nameplate, afterwards for those of the formation.
- The invitee's last message of a code run is sent again after a lost connection too. The apps do not do that. No test covers it.
- `resume` looks for the others for 10 seconds before it asks whether to start a pairing again: their answer may still be on its way.
- `stop` waits up to 10 seconds to tell everybody who has joined, and says when somebody was not found.
- `LanCarrier::close` now sends what is still queued.

**Checks on Linux (2026-12-23)**

- Terminals over real multicast DNS on one computer: two and three people, closed terminals, a missed answer, a stop. With a local server also a chat of three.
- The command line with the Kotlin carrier and the logic of the Android app (JVM), once as creator and once as invitee, up to the registration with the server.

Not tested: a phone, the Swift carrier, two computers.
