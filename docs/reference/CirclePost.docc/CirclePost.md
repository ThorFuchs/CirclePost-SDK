# ``CirclePost``

Form a Circle, send and read encrypted messages, and keep its keys.

## Overview

Most apps need three types. ``FormationDeliveryDriver`` registers a new Circle with the server, ``CircleMember`` holds one membership with its keys, and ``CircleSession`` sends, pulls and leaves.

A shared Rust core prepares and checks every request. This module sends it, signs it with a key that the core never sees, and keeps the state on the device. The types of the core that you meet on the way, such as ``FormationStatus`` and ``CircleEvent``, are listed in <doc:Engine>.

`KeychainAuthorizationKeyStore`, the key store for iOS and macOS, is missing here: this reference is built on Linux, where it does not exist.

## Topics

### Read and write a Circle

- ``CircleMember``
- ``CircleSession``
- ``SendOutcome``
- ``PullResult``
- ``LeaveOutcome``
- ``CircleSessionError``
- ``CircleMemberError``

### Register a new Circle

- ``FormationDeliveryDriver``
- ``FormationDeliveryRun``
- ``FormationDeliveryError``

### Keys and storage

- ``CircleStorage``
- ``AuthorizationKey``
- ``AuthorizationKeyStore``
- ``AuthorizationKeySlot``
- ``AuthorizationKeyStoreError``
- ``FileAuthorizationKeyStore``
- ``FileAuthorizationKeyStoreError``
- ``InMemoryAuthorizationKeyStore``
- ``AuthorizationKeySigner``

### Talk to a server

- ``CirclePostClient``
- ``MemberCredential``
- ``DeliveryOrigin``
- ``CirclePostTransport``
- ``URLSessionTransport``
- ``SignedRequest``
- ``HTTPResponse``
- ``TransportError``
- ``CirclePostError``
- ``CanonicalTarget``

### Client admission

- ``AdmissionWallet``
- ``AdmissionAttester``
- ``EnrollmentTokenAttester``
- ``AdmissionBinding``
- ``AdmissionError``

### Answers of a server

- ``CirclePostEdition``
- ``Capabilities``
- ``CapabilityLimits``
- ``PushCapability``
- ``ClientAdmissionCapability``
- ``PinnedOffer``
- ``AppendResult``
- ``AppendReceipt``
- ``CircleStatusResult``
- ``CircleStatus``
- ``CircleState``
- ``LogHead``
- ``LogMessage``
- ``MessagePage``
- ``PayloadDigest``
- ``LeaveReceipt``
- ``AuthorizationKeyRotationStatus``
- ``AdmissionTokenResponse``
- ``Problem``

### Identifiers and encoding

- ``CircleID``
- ``FormationID``
- ``MemberID``
- ``KeyID``
- ``MessageID``
- ``SignatureNonce``
- ``Identifier16``
- ``CanonicalDecimal``
- ``Base64URL``
- ``JSONValue``
- ``StrictJSON``
- ``JCS``
- ``CirclePostEncodingError``

### The core

- <doc:Engine>
- ``CoreSessionDriver``
