# Admission test vectors

`admission-rfc9578-issuer.pem` and `admission-rfc9578-issuer-spki.hex` are the issuer private key `skI` and public key `pkI` of RFC 9578 Appendix A.2 (Issuance Protocol 2), transcribed from the RFC text; the same files as CirclePost-Server's admission tests. The Kotlin admission tests sign blinded messages with this key (raw RSA, RFC 9474 BlindSign) as an in-process issuer. Test data only.
