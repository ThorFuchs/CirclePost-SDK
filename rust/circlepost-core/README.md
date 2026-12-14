# circlepost-core

The sans-I/O CirclePost V1 client core ([SDK-D16](../../docs/decisions/SDK-D16-rust-sdk-architecture.md), [SDK-D17](../../docs/decisions/SDK-D17-s15a-rust-workspace-and-core.md), [SDK-D18](../../docs/decisions/SDK-D18-s15b-session-formation-pairing.md)). It holds the protocol rules that need no platform, and it performs no I/O:

- no network: it prepares requests and interprets responses;
- no clock: every call takes `now` (UTC Unix seconds);
- no own randomness: nonces, identifiers and keys come through the `Rng` trait (`OsRng` for production, `CountingRng` for tests). Exception until S15b-2: the formation module (moved from `circlepost-mls`) still draws its keys and IDs from the OS source directly (`formation::keys::random_bytes`).

Edition: CirclePost `0.1.0-draft.23`, frozen baseline F2. Discovery of any other edition is incompatible.

## Modules

| Module | Content |
|---|---|
| `encoding` | Canonical base64url, `Id16` (CircleID, FormationID, MemberID, keyID, nonce), canonical decimals, `m1` MessageIDs, `DeliveryOrigin`, the canonical target grammar (CP-AP-001 §13), UTC timestamps (CP-0001 G.1) |
| `json` | Strict bounded JSON (CP-0001 Appendix G) and RFC 8785 JCS |
| `contract` | The wire contract, embedded as a byte-exact copy of CirclePost-Spec `conformance/wire-contract.json` |
| `operation` | The 12 core operations and the optional CP-CA-001 issuance: method, target, content, response bound |
| `signing` | RFC 9421 Ed25519 request signing with the CirclePost component and parameter order; RFC 9530 `Content-Digest`; the `AuthorizationSigner` trait, so that a platform key store can hold the private key |
| `response` | The response contract (status, codes, media, `no-store`, content coding, 401 challenge, `Retry-After`) and `CirclePostError` with `outcome_unknown()` |
| `model` | Strict wire objects: Capabilities (edition compatibility, offer pin, Push, client admission), CircleStatus, LogHead, AppendReceipt, MessagePage, LeaveReceipt, AuthorizationKeyRotationStatus, AdmissionTokenResponse, Problem |
| `client` | `CirclePostClient`: typed calls as `PreparedCall` (request plus the checks its answer must pass); no retries |
| `effect` | The effect loop: `Effect::Send`/`WakeAt`, `Input::Response`/`Tick`, and `Exchanges` for requests in flight |
| `engine` | The MLS engine contract: `MlsEngine` (formation) and `SessionEngine` (session), `EngineError`; `circlepost-mls` implements both over OpenMLS |
| `formation` | CP-FP-001 formation (moved from `circlepost-mls` in S15b): primitives, the pairing and finalization state machine, `delivery` (provision, activation, abort lifecycle) and `exchange` (signed requests and outcome mapping for `delivery`) |
| `session` | The Core/Pull session as a sans-I/O machine: Pull, Send, SelfUpdate, ResumePending, Leave, RotateKey (port of the Swift `CircleSession`) |

## Use

```rust
use circlepost_core::{CirclePostClient, Credential, DeliveryOrigin, Ed25519AuthorizationKey, Exchanges, Effect, Input};
use circlepost_core::rng::OsRng;

let client = CirclePostClient::new(DeliveryOrigin::parse("https://delivery.example")?);
let mut exchanges = Exchanges::new();
let Effect::Send { id, request } = exchanges.start(client.capabilities(now, &mut OsRng)?) else { unreachable!() };
// The driver sends `request` once, with no redirects, caches, cookies or retries,
// reading at most `request.response_limit` body octets, and reports the result:
let (_, reply) = exchanges.complete(id, transport_result).expect("in flight");
```

## Tests

```bash
cargo test --manifest-path rust/Cargo.toml -p circlepost-core
```

The fixtures in `tests/fixtures` are byte-exact copies from CirclePost-Spec at tag `cp-f2`; `tests/encoding.rs` checks their digests.
