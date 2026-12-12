# SDK-D14 — CirclePost edition 0.1.0-draft.23 (erratum CP-E01)

**Status:** ACCEPTED (erratum CP-E01 approved by the owner on 2026-12-11; applied 2026-12-12)
**Scope:** whole repository. Normative source: CirclePost-Spec `spec/errata/CP-E01-circlepost-rename.md`, spec commit `41b70ab`.

## Decisions

1. **Wire identifiers follow CP-E01 exactly.** Error codes `circlepost.*` (`cda.provider_unavailable` → `circlepost.delivery_service_unavailable`), headers `CirclePost-Member-ID`, `CirclePost-Message-ID`, `CirclePost-Admission-Token`, signature tag `circlepost-v1`, profile IDs `circlepost-*`, all domain-separation and MLS-Exporter labels `CirclePost/1/…` and `CirclePost/formation/1/…`, `urn:circlepost:`, the field `deliveryOrigin`, OOB format `circlepost-oob-v1`, QR prefix `CP1:`. The default RFC 9421 signature label is `sig`. Exact edition equality: `0.1.0-draft.23`.
2. **No migration of local state.** The Rust core's schema version is 3; a database of an earlier edition (version 2 = draft.22 included) is refused. Apps discard it, as with draft.22.
3. **Public type names.** `CDA*`/`Cda*` types become `CirclePost*` (`CirclePostClient`, `CirclePostError`, `CirclePostOperation`, `CirclePostTransport`, Kotlin `CirclePostException` …); `ProviderOrigin` becomes `DeliveryOrigin`; the Rust/UniFFI function `cda_edition()` becomes `circlepost_edition()` (Swift and Kotlin `circlepostEdition()`). Module and package names (`CircleSDK`, `circle-mls`, `org.circle.*`) and the remaining "provider" names in the API (`FormationProviderDriver`, `ProviderRequest`) stay until the Rust SDK architecture decision, so that apps change names only once more.
4. **Implementations moved out.** The Swift local Delivery Service (`provider/`) and the Circle Monitor (`monitor/`) live in CirclePost-Server (CP-E01 §6). The interop runner takes a CirclePost-Cloudflare checkout (Node harness, default) or a CirclePost-Server checkout (`CIRCLE_INTEROP_PROVIDER=swift|monitor`).
5. **Fixtures and vectors** are byte-exact copies of CirclePost-Spec `test-vectors/` and `conformance/wire-contract.json` at `41b70ab`; the generated wire contracts (Swift, Kotlin) are regenerated from it.

## Evidence (Linux x86_64, 2026-12-12)

| Check | Result |
|---|---|
| `cargo test --locked` (cargo 1.97.0), `cargo clippy -D warnings` | all pass: 20 facade, 14 formation (F02A/F02B/PC-001 and the formation fixtures byte-exact against draft.23), 18 pairing, 8 finalization, 12 provider, 6 spike, 8 unit; clippy clean |
| `scripts/circle-mls-bindings.sh --check` | bindings up to date (regenerated from the rebuilt library) |
| `swift test` (Swift 6.4.3) | 54/54 |
| `scripts/circle-mls-swift-smoke.sh` | 34 pass, 10 interop tests skipped (they run only through the interop script) |
| Kotlin `gradlew test` (Gradle 9.9.4, JDK 21) | 71/71 |
| Interop, Swift client, Node harness (CirclePost-Cloudflare `90e61d0`, Node 22.23.5) | 10/10, 335 requests |
| Interop, Swift client, Swift server (CirclePost-Server `5eb46c3`) | 10/10, 334 and 333 requests in two runs |
| Interop, Kotlin client, Node harness | 3/3, 64 requests |

All request tables are identical except for the number of `401 circlepost.authentication_failed` answers to `POST /v1/formations/{id}/activation` (Node 2, Swift 1 and 0). These are early activation attempts of members that arrive before the creator's provision; an unknown formation scope gets the uniform 401, and the driver retries. Their number depends on timing.

Not run: macOS, the iOS simulator and devices, the XCFramework build, the monitor app as interop provider (macOS only). This is local evidence only; it is not CirclePost conformance.
