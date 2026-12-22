# Specification fixtures

Byte-exact copies from ThorFuchs/CirclePost-Spec `test-vectors/fixtures/`, edition 0.1.0-draft.23, frozen baseline F2 (tag `cp-f2`), source commit `8485e615e7e43f81e1795ee23f6714762dc179ef`. `../../contract/wire-contract.json` is the copy of `conformance/wire-contract.json` from the same commit (SHA-256 `ed5fa647e95739d7aab523a49805f464be9bea68eeb63a182ed026440e6f6a45`). Do not edit here; update upstream and re-copy. `tests/encoding.rs` checks every digest below.

```
ba554da7206e7b78054db527b14b66735878231e54b101cdc7cc27cf8ce3b412  append-receipt.json
d81155a34844c1315991af00dc1a57ddac1d5540289508650ea7e6f3e7967864  capabilities-core.json
a409efa4d48f49f23ce335660e27d4985c9802e4f0fc43263a87961872c038f5  capabilities-push.json
d7af9386451142ed61b41863196a9f7fe6a5b3a4616de9d13dc68d8a8e05f29f  circle-provision.jcs.json
0caf7697dd688c00e756a6b765fcbdbc67b2d87c4784db425bb1c577b4c758fa  circle-provision.json
1814c0db4ad4be6b4439219b3d6b6e9b748fa61cde220b8c8a84861f38425d8a  cursor-expired.json
34f1310083e10e935b08208b28327eaf84dedd0f17d1e93201b69fa5dbb20f9b  http-policy-boundaries.json
17ac9b8c8b28ed087ccf0e2cda5ef3f21a0d8b995b018b0a0ad8dc0c9044f27e  http-request-cases.json
6cdb4c9fc849eafc8e94c5ae68ac6ac5e9776943bce7a158f3a16ddea1a3c7b1  http-signature-request.json
32ec117c999e11288dfcb0476c8a03430d78a7c29102bbaef4fe361d8501c2cb  leave-receipt-first.json
aa66fa8e2e2374cf1d80d5044e111f1d8a2c52d0ddd6cbc019b9d4464267fe0c  leave-receipt-later.json
b81524994f6535cb202adf95aaa18339f19bdfb6b4d1bc28e123ba0200e77d65  log-head-closed.json
1b9c47d61d4bda33a091352bd149b9aa0ea6d780245b25ce2583843f2dbbf431  message-page-closed.json
f978189fd5387fe5daed5b989641ad7bf47e4d3a72a6c718ab99b52e12644e3a  message-page.json
326787d11f385e66b39c11a78cf66f5f418f9a42456a914dd95b3a253afe3504  wire-boundaries.json
```

`wire-boundaries.json` (CP-E09) is newer than F2: source commit `229942ed5d2042d47dc80352eaed74abed01a74c` of CirclePost-Spec, edition still 0.1.0-draft.23.

`http-request-cases.json` (CP-E10 to CP-E12) comes from source commit `27137784085fbbda2428df307286e86fc2145335`, same edition.
