<!-- description: How a client gets the tokens for a server that creates Circles only for admitted clients. -->
# Client admission

A server can refuse to create Circles for unknown clients. This keeps strangers from filling it. The server says so in its capabilities, and the client then needs a token for each new Circle. The profile is optional, and the server cannot link a token to the client that got it.

> **Proposed, not in force.** The profile [CP-CA-001](https://github.com/ThorFuchs/CirclePost-Spec/blob/main/spec/profiles/CP-CA-001-client-admission.md) is a candidate, and so is the client side, [CSDK-CA-001](../spec/CSDK-CA-001-client-admission.md). Only enrollment tokens are implemented. App Attest for iOS and Key Attestation for Android are not.

## What an app does

1. Ask the server for its capabilities. Without `clientAdmission` nothing is needed.
2. Get an enrollment token from the person who runs the server, and make an `EnrollmentTokenAttester` from it.
3. Create one `AdmissionWallet` per profile and server, in the directory of the profile.
4. Give the wallet to the `FormationDeliveryDriver`.

The driver then takes a token when it needs one. The wallet asks for new ones only when a Circle is about to be formed, never on a timer, because regular requests would show when somebody uses the app.

## What can go wrong

| Error | Meaning |
|---|---|
| admission unavailable | The server wants a kind of proof that the app does not have |
| admission rejected | The server refused a fresh token as well |
| not before | The server asks to wait before the next request |

`circlepost-chat` for computers does not support such servers yet.

## Try it

The [server guide](https://github.com/ThorFuchs/CirclePost-Server/blob/main/docs/guides/admission.md) sets up a local server with an enrollment token. The interop tests run whole formations against it:

<!-- run: not here, the interop tests, because they need a checkout of the server -->
```bash
CIRCLE_INTEROP_PROVIDER=swift CIRCLE_INTEROP_ADMISSION=provision scripts/circle-s04-interop.sh ../CirclePost-Server
```

How it was built is in [SDK-D15](../decisions/SDK-D15-client-admission.md).
