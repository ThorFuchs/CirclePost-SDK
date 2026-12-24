# Types of the Rust core

What the shared core hands to Swift, generated from its interface.

## Overview

``CircleMls`` is the engine: `CircleStorage.openEngine(in:)` returns it. ``FormationStatus``, ``EngineStatus``, ``CircleEvent`` and ``IntentState`` are what an app reads from it. The rest connects the core with the types of this module, and an app rarely needs it.

## Topics

### For apps

- ``CircleMls``
- ``FormationStatus``
- ``FormationStage``
- ``FormationSlot``
- ``SlotState``
- ``FormationRole``
- ``InvitationScan``
- ``EngineStatus``
- ``Phase``
- ``CircleEvent``
- ``EventKind``
- ``IntentState``
- ``CircleMlsError``

### Between the core and this module

- ``AdmissionPending``
- ``AuthorizationPublicKey``
- ``AuthorizationSigner``
- ``AuthorizationSignerImpl``
- ``BlockReason``
- ``CircleMlsProtocol``
- ``CirclePostFailure``
- ``CodeCheck``
- ``CodeJoin``
- ``CodeMessageInfo``
- ``CodeMessageKind``
- ``CoreAppendReceipt``
- ``CoreCall``
- ``CoreCallProtocol``
- ``CoreCapabilities``
- ``CoreCapabilityLimits``
- ``CoreCircleState``
- ``CoreCircleStatus``
- ``CoreClient``
- ``CoreClientAdmission``
- ``CoreClientError``
- ``CoreClientProtocol``
- ``CoreFormationOutcome``
- ``CoreFormationState``
- ``CoreHttpHeader``
- ``CoreHttpRequest``
- ``CoreHttpResponse``
- ``CoreHttpResult``
- ``CoreIssuerKey``
- ``CoreLeaveReceipt``
- ``CoreLogHead``
- ``CoreLogMessage``
- ``CoreMessagePage``
- ``CorePinnedOffer``
- ``CoreProblem``
- ``CorePushCapability``
- ``CoreReply``
- ``CoreRotationState``
- ``CoreRotationStatus``
- ``CoreSession``
- ``CoreSessionProtocol``
- ``CoreTransportFailure``
- ``DeliveryCircleStatus``
- ``DeliveryObservation``
- ``DeliveryOperation``
- ``DeliveryOutcome``
- ``DeliveryProgress``
- ``DeliveryRequest``
- ``DeliveryStep``
- ``FormationActivation``
- ``FormationCodeEntry``
- ``FormationCodeEntryProtocol``
- ``FormationCodeOffer``
- ``FormationCodeOfferProtocol``
- ``FormationOutput``
- ``FormationResult``
- ``LogEntry``
- ``PreparedRecord``
- ``ReceiveOutcome``
- ``RecordKind``
- ``RosterEntry``
- ``SessionCommand``
- ``SessionCompletion``
- ``SessionException``
- ``SessionSendOutcome``
- ``SessionStep``
- ``SignerError``
- ``TransferDisposition``

### Functions

- ``admissionBlind(publicKeySpki:originAuthority:count:)``
- ``admissionFinalize(publicKeySpki:originAuthority:pending:blindSignature:)``
- ``admissionIssuanceBody(attester:issuedAt:tokenKeyId:blindedMessages:evidenceJson:)``
- ``admissionParseIssuanceResponse(responseJson:tokenKeyId:expectedCount:)``
- ``admissionRequestDigest(attester:issuedAt:tokenKeyId:blindedMessages:)``
- ``admissionTokenChallenge(originAuthority:)``
- ``admissionTokenHeader(token:)``
- ``admissionTokenKeyId(publicKeySpki:)``
- ``admissionVerifyToken(publicKeySpki:originAuthority:token:)``
- ``circlepostEdition()``
- ``codeMessageInfo(message:)``
- ``codeNameplate(code:)``
- ``uniffiEnsureCirclepostFfiInitialized()``
- ``uniffiEnsureCirclepostMlsInitialized()``
