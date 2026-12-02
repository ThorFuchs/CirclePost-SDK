# Circle-SDK

Native SDK implementation home for accountless, local-first, end-to-end encrypted Circles.

**Status:** Repository established. Specification-first development. No runtime implementation, supported SDK release, or security/conformance claim yet.

## One specification, multiple implementations

[Circle-Delivery-API](https://github.com/ThorFuchs/Circle-Delivery-API) owns the language-independent normative Circle and CDA contracts, MLS profile, OpenAPI, portable test vectors, and reference provider. This repository implements explicitly admitted revisions of those contracts. It does not define a competing wire protocol.

| Reference | Revision | Status |
|---|---|---|
| CDA working specification baseline | [0.1.0-draft.18 / AC-05](https://github.com/ThorFuchs/Circle-Delivery-API/commit/48fbd1985b72363482c49d00e0ec1860c587e50c) | Review baseline only; not an SDK release target |
| Circle formation reconciliation and repository topology | [CIR-F01A / PR #2](https://github.com/ThorFuchs/Circle-Delivery-API/pull/2), reviewed revision [de2e4c50](https://github.com/ThorFuchs/Circle-Delivery-API/blob/de2e4c50afb36bd5f10288676fb76347c795205c/specification/review/CIR-F01A-profile-reconciliation.md) | Open draft; profile decisions and qualification pending |
| Swift JSON infrastructure candidate | [Swift-JSON 1.10.0](https://github.com/ThorFuchs/Swift-JSON/tree/1.10.0), commit `564ca8ce5ea057edc847666c4223da20084fc59c` | Candidate; no dependency added; JCS qualification separate |

An implementation qualification record must bind the exact SDK commit, admitted specification commit and edition, fixture revision or digest, tested platform, engine revision and evidence scope. Specification and provider evidence does not establish SDK conformance.

## Intended implementation boundary

Native Swift and Kotlin consumer APIs and native UI; an independently qualified MLS engine/adapter; provider-neutral delivery integration; local state, persistence and recovery subject to the normative contracts. No consumer-domain objects or authoritative server-side user data. Module names, toolchain floors, engine, dependency pins and distribution details are subject to implementation-phase decisions.

## Roadmap and admission

| Stage | Owner | Status |
|---|---|---|
| CIR-F01A — Profile Decision Review | Specification repository | In review |
| CIR-F01B — Normative Specification Integration | Specification repository | Pending |
| CIR-F02 — Wire Contracts & Conformance | Specification repository | Pending |
| CIR-F03 — Specification Qualification | Specification repository | Pending |
| CIR-S00 — SDK Bootstrap | This repository | Not authorized yet |
| CIR-S01 — Native SDK Implementation | This repository | Not started |

Before CIR-S00, identify the admitted specification target and approved bootstrap scope; inspect and reconcile the archived CIR-00 seed rather than importing obsolete assumptions. Preserve the existing repository license and history. Before implementing interoperability behavior, resolve relevant specification questions upstream. No live provider deployment, package publication, security claims or production credentials are authorized by this README.

## Consumer independence

EquiVetica is an intended consumer, not a normative dependency. SDK implementation and conformance must remain usable independently of any particular application.
