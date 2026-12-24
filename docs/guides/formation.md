<!-- description: How a Circle comes into being: pairing, consent, completion and the registration with the server. -->
# Formation

Two to eight people form a Circle while their devices can reach each other. Nobody can join later. The rules are in [CP-FP-001](https://github.com/ThorFuchs/CirclePost-Spec/blob/main/spec/profiles/CP-FP-001-circle-formation.md); this page shows what an app does.

```
Anna's device                                  Eva's device
create                 invitation (Q1)  --->   read it
read the answer   <--- answer (Q2)
      <------------ envelopes: check each other ------------>
                                               Eva agrees
complete  <-------- envelopes: keys and readiness ---------->
activate  <-------- each with the server ------------------->  activate
```

## Pair each person

There are two ways, and both end in the same state:

- **Two QR codes.** Anna's screen shows Q1, Eva's device scans it and shows Q2, and Anna's device scans that. Both must be scanned directly from the screen, not sent through another channel.
- **A code** such as `123-ABCD-EFGH`. Anna's screen shows it, Eva types it, and both compare four digits on their screens. A code works once. After three failed attempts for a person the SDK stops, and only the person may go on.

Show an invitation or a code only on the screen of the device that made it.

## Carry the envelopes

During the formation the devices exchange encrypted envelopes. The SDK does not care how they travel. An app hands every outgoing envelope to a *carrier* and every incoming one back:

| | Outgoing | Incoming |
|---|---|---|
| Swift | `FormationHub.connect(outbound:)` | `FormationHub.receive(_:)` |
| Kotlin | `FormationHub.connect(outbound)` | `FormationHub.receive(envelope)` |
| Rust | `Carrier` of the crate `circlepost-chat` | `FormationHub::poll()` |

Ready carriers use the local network: `LanCarrier` in Swift and Kotlin, `Way::Lan` in Rust. An envelope for somebody else, one that comes twice and one that comes too early are normal. The hub sorts them out.

## Ask before joining

The devices check each other first. Then the stage becomes *awaiting consent*, and the app asks the person. Nothing is joined before that answer.

## Register the Circle

When every device is ready, each one runs the activation. The first request reserves the Circle, and the server assigns its ID. The Circle is active once every member has confirmed.

Two IDs belong to a Circle:

- The **FormationID** is chosen by the device that creates the Circle. Keys and local records are stored under it.
- The **CircleID** comes from the server. Every later request uses it.

## When something goes wrong

The core writes down every step before it acts. After a crash, open the storage again and go on: hand the open envelopes out once more with `retransmit`, or `resume` in Rust, and run the activation again. A formation that has expired or was cancelled cannot be revived. Discard it, which erases its keys, and start a new one.
