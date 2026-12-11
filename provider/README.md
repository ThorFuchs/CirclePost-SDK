# circle-provider: local CDA development provider in Swift

A local provider for the CDA Core/Pull surface, written in Swift with
[Hummingbird 2](https://github.com/hummingbird-project/hummingbird),
[Swift-SQLite](https://github.com/ThorFuchs/Swift-SQLite) and
[Swift-JSON](https://github.com/ThorFuchs/Swift-JSON). It is a port of the Node
S04 local provider harness of Circle-Delivery-API
(`providers/cloudflare/local-provider`, formerly
`providers/cloudflare/research/s04-local-provider`), so that the SDKs and the
demo apps can run against a provider without Node.

**Local development only.** It makes no conformance, qualification or
security claim and is not deployed. The Node harness in the CDA repository
(`providers/cloudflare/local-provider`) stays the reference: where the two
differ, the Node harness is right.

It implements edition **0.1.0-draft.22** (CDA erratum E04): the formation
operations live under the client FormationID (`PUT /v1/formations/{formationID}`,
`POST /v1/formations/{formationID}/activation`,
`POST /v1/formations/{formationID}/formation-abort`); every other operation
stays under `/v1/circles/{circleID}`. The provider generates the CircleID
(16 CSPRNG octets, canonical base64url) at the first admitted provision and
returns it in every formation response; a repeated provision of the same
descriptor answers the same CircleID. The namespace keeps only current
records (FormationID -> CircleID, phase `reserved` or `committed`), counted
against `namespaceCapacity.maxLiveCircles`; there is no tombstone and no
lifetime ceiling. The capabilities fixture must be edition 0.1.0-draft.22,
with `namespaceCapacity` holding exactly `maxLiveCircles`. Optional client
admission (CDA-CA-001) is not implemented.

## Layout

| Target | Content |
|---|---|
| `CircleProvider` | HTTP-framework-free core: routing (`classifyRawTarget`), the request proof profile (RFC 9421 Ed25519, RFC 9530 digest, nonce, proof time), the formation descriptor and its commitments (RFC 8785 through Swift-JSON), strict Ed25519 key validation, the Core/Pull operations and the SQLite store. `CircleProvider.handle(_:)` takes one raw request and answers it. `events` streams metadata about every answered request (Circle, operation, member, status, sequence, payload size), and `overview()` reads the Circles and their members (state, head, counters, active key ID); never contents, keys or commitments. The Circle Monitor app ([`monitor/`](../monitor/README.md)) shows both. |
| `CircleProviderServer` | Hummingbird adapter in front of the core: plain HTTP/1.1 that stands in for a TLS edge whose verifier view is the configured origin, as the Node listener does. Also the loopback test control listener. |
| `circle-provider` | Command line, compatible with `server.mjs` |
| `CircleProviderTests` | Ed25519 edge cases and agreement with noble-curves, routing, strict JSON, in-process flows |

## Run

```bash
swift run --package-path provider circle-provider \
  --capabilities ../Circle-Delivery-API/protocol/fixtures/capabilities-core.json
```

| Option | Default | Meaning |
|---|---|---|
| `--capabilities` | required | The discovery fixture (edition 0.1.0-draft.22); the service offer is derived from it |
| `--origin` | `https://provider.example:8443` | The external CDA origin the clients pin |
| `--host` | `127.0.0.1` | Listen address |
| `--port` | `0` (any) | Listen port |
| `--dir` | a new temporary directory | Holds `circle-provider.sqlite`. Fresh stores only: a store written by an earlier edition (schema version 1, draft.20) is refused at start, never migrated |
| `--control-port` | off | Enables the loopback test control: `POST /clock {"advanceSeconds":n}`, `POST /restart`, `GET /clock` |

It prints the same start line as the Node harness (with
`"implementation":"swift"`) and one log line per answered request: method,
target, status and problem code.

`scripts/circle-s04-interop.sh` runs the interop suite against it with
`CIRCLE_INTEROP_PROVIDER=swift`.

## Differences from the Node harness

The wire behaviour is meant to be the same. These are the known differences:

1. **Storage.** One SQLite database for the whole namespace, with a
   `circle_id` column, instead of one file per Circle plus a namespace file.
   The namespace records (`circle_records`) live in the same database.
2. **One transaction per request.** The Node harness admits a request
   (nonce, rate counter) and executes it in two cuts. Here both run in one
   write transaction that commits on every CDA answer, including denials. Only
   an internal fault rolls back; its nonce is then not consumed. A first
   provision reserves and commits its namespace record in that one
   transaction, so no uncertain `reserved` record survives a fault (the Node
   harness keeps one, with its live slot, after an execution loss).
3. **No integrity self-audit.** The schema catalog pin, the bounded restart
   audits, the per-Circle offer pin, the formation snapshot recheck and
   execution revocation are not ported. This provider is the only writer of
   its own database.
4. **Retention expiry** removes every due message in one transaction. The
   Node harness removes 128 per request and answers 503 while more remain.
5. **Sequences** are SQLite integers (Int64). A head above 2^63−2 answers 503;
   the Node harness goes up to 2^64−2.
6. **Retirement** is the private maintenance call
   `CircleProvider.retire(circleID:)`, not reachable over HTTP (as in the Node
   harness). Once every window of a terminal Circle has ended (retention after
   closure, Leave receipts, the formation grace E+300, nonces) it deletes all
   the Circle's rows and its namespace record in one transaction: no tombstone,
   the live slot is released, and a later provision of the same FormationID
   creates an unrelated Circle with a new CircleID. The Node harness does this
   in bounded batches with a per-Circle retirement seal.
7. **Signature verification** uses CryptoKit/BoringSSL (cofactorless
   RFC 8032), where the Node harness uses noble-curves with `zip215: false`.
   Both accept every signature an honest signer makes; they can disagree only
   on crafted signatures. The strict public key check itself (canonical
   encoding, not the identity, prime-order subgroup) is implemented here,
   because CryptoKit offers none. It agrees with noble-curves 2.4.0 on 640
   recorded vectors (`Tests/CircleProviderTests/Vectors`).
8. **HTTP edge.** SwiftNIO parses HTTP/1.1. It rejects malformed framing
   itself and drops connection-specific fields such as `Transfer-Encoding`
   before the provider sees them.
