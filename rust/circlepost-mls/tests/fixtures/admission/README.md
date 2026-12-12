# Client admission vectors

`rfc-vectors.json` (SHA-256 `3dd105c843ada7d19bf9265b7fa4a645dd99029fcfd06561714033a7c68e404e`) holds:

- `rfc9474_A3_deterministic`: RFC 9474 Appendix A.3, RSABSSA-SHA384-PSS-Deterministic (4096-bit key), transcribed from the RFC text. `derived_pkcs1_public_der` and `derived_pkcs1_private_der` are DER encodings of its key, computed from p, q, e and d.
- `rfc9578_A2`: the five RFC 9578 Appendix A.2 vectors for Issuance Protocol 2 (token type 0x0002), transcribed from the RFC text. The RFC's `blind` is the blind r; `derived_blind_inverse` is r⁻¹ mod n, the unblinding factor.
- `circlepost`: a CP-CA-001 TokenChallenge for `delivery.example:8443`, and an issuance request digest and JCS body (enrollment-token attester; the first two RFC 9578 blinded messages; the RFC 9578 key). Computed in Python, independently of the circle-mls JCS code.

The CirclePost specification has no CP-CA-001 vectors yet (CP-CA-001 §9: NOT_RUN). These are SDK test inputs, not specification vectors.
