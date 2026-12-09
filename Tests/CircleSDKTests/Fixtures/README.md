# Specification fixtures

Byte-exact copies from ThorFuchs/Circle-Delivery-API `protocol/fixtures/` (and `wire-contract.json` from `protocol/conformance/`), edition 0.1.0-draft.20, Frozen Baseline F1, source commit `79618c9d7a23f0f3a35ccd42f2c06e41d91a3b38`. Do not edit here; update upstream and re-copy. SHA-256:

```
ba554da7206e7b78054db527b14b66735878231e54b101cdc7cc27cf8ce3b412  append-receipt.json
da258261b314435b3f31be869dcfe3234c352b55daedffffdb86e3655735e063  capabilities-core.json
a53c5efe5ded8e142a27c198a25b48fbb3efb4378672edb2d021e3e4822f519c  capabilities-push.json
4ffe15baeb5e8933fa0b327701c12137e05fe84cd5524f6727e6512ae767462b  circle-provision.jcs.json
f7b19c2f1516f9fff0f66b0ef8b90e2e29bf2876fa4f8b4e81d286fd4074436c  circle-provision.json
0d44e6471c5b582b6e48570bd6dde66b39bbcdc9ed287216943275844a2ef22a  cursor-expired.json
ebb0430e20903d90b3d33f73aeafabea301c00a9de5f876adf064167b44e4de9  http-signature-request.json
32ec117c999e11288dfcb0476c8a03430d78a7c29102bbaef4fe361d8501c2cb  leave-receipt-first.json
b81524994f6535cb202adf95aaa18339f19bdfb6b4d1bc28e123ba0200e77d65  log-head-closed.json
1b9c47d61d4bda33a091352bd149b9aa0ea6d780245b25ce2583843f2dbbf431  message-page-closed.json
f978189fd5387fe5daed5b989641ad7bf47e4d3a72a6c718ab99b52e12644e3a  message-page.json
f1df69a37adcf5d827b8719ff2c2d3dffc42f3a61660e17eca0feda9a1a5523b  wire-contract.json
```

`Sources/CircleSDK/HTTP/WireContract.swift` is generated from `wire-contract.json` by `scripts/generate-wire-contract.py`; `WireContractTests` fails if the two diverge.
