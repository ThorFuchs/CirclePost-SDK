# Specification fixtures

Byte-exact copies from ThorFuchs/Circle-Delivery-API `protocol/fixtures/` (and `wire-contract.json` from `protocol/conformance/`), edition 0.1.0-draft.22 (F1 plus errata E01–E04), source commit `9b873a1ade342c33f9f45ea2d9a2a3226135b2bc`. Do not edit here; update upstream and re-copy. SHA-256:

```
ba554da7206e7b78054db527b14b66735878231e54b101cdc7cc27cf8ce3b412  append-receipt.json
f6477a84b99cadd6ffbbe8cdbcea9c07ea7219c52e640232e7048a7d0d38889a  capabilities-core.json
137aae2a54bd978fb23d6fdb48befb86f23107f74ac0115006d9429d5308906d  capabilities-push.json
3b61d57e46f9e4ce50178d5e99c7d1990592deb019adc6c78d3e431e7544b65e  circle-provision.jcs.json
146c1c97f88156783e457403e849584f00946e7cdf6673d694cbec53520b8190  circle-provision.json
0d44e6471c5b582b6e48570bd6dde66b39bbcdc9ed287216943275844a2ef22a  cursor-expired.json
ebb0430e20903d90b3d33f73aeafabea301c00a9de5f876adf064167b44e4de9  http-signature-request.json
32ec117c999e11288dfcb0476c8a03430d78a7c29102bbaef4fe361d8501c2cb  leave-receipt-first.json
b81524994f6535cb202adf95aaa18339f19bdfb6b4d1bc28e123ba0200e77d65  log-head-closed.json
1b9c47d61d4bda33a091352bd149b9aa0ea6d780245b25ce2583843f2dbbf431  message-page-closed.json
f978189fd5387fe5daed5b989641ad7bf47e4d3a72a6c718ab99b52e12644e3a  message-page.json
92516367e164b33e6f303415cc3e4db2e9f42be97938e34f2f280d5f67752d74  wire-contract.json
```

`Sources/CircleSDK/HTTP/WireContract.swift` is generated from `wire-contract.json` by `scripts/generate-wire-contract.py`; `WireContractTests` fails if the two diverge. The wire contract lists 13 operations; the optional CDA-CA-001 `issueAdmissionTokens` is not implemented by this SDK (`WireContractTests.unimplemented`).
