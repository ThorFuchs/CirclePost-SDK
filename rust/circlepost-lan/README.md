# circlepost-lan

Carries the envelopes of a CirclePost formation between devices in the same local network ([SDK-D25](../../docs/decisions/SDK-D25-s19-lan-carrier-for-computers.md)), in the format of the Android and iOS demo apps. It is for macOS, Windows and Linux; messages of an active Circle do not use it.

```rust
let (carrier, mut events) = LanCarrier::new()?;
carrier.set_tags([rendezvous::tag_of_formation(&formation_id)].into())?;
while let Some(event) = events.recv().await {
    match event {
        // Send again what the peer may have missed.
        LanEvent::Connected { .. } => for e in retransmit()? { carrier.send(&e)? },
        // To the engine. If it holds no key for the envelope: carrier.forward(&envelope, &peer)
        LanEvent::Envelope { envelope, peer } => receive(envelope, peer)?,
        LanEvent::Disconnected { .. } => {}
    }
}
```

`set_tags` with an empty set ends the announcement and every connection. Call `close` before the program exits: it sends what is still queued, and the others notice at once.

## Good to know

- **Not encrypted.** The content of an envelope is, the connection is not. Others in the network see which devices take part in one attempt, and the routing members of the envelopes. The name of a device is random and new for every carrier.
- **Anybody can connect** who announces a tag they saw. Hand every envelope to the engine; it admits or refuses it.
- **Discovery** is multicast DNS through [`mdns-sd`](https://crates.io/crates/mdns-sd), next to Bonjour or Avahi if they run. Guest networks and firewalls often block it.

## Tests

`cargo test -p circlepost-lan`. `tests/network.rs` uses the real network interfaces of the computer; the other tests simulate the discovery and connect over loopback. `examples/dns-sd.rs` lends the discovery to tests of the Kotlin carrier.
