/// The frozen F1 discovery fixture `capabilities-core.json`, byte for byte
/// (SHA-256 da258261…e063, the same bytes as the CDA repository's
/// protocol/fixtures copy and the SDK test fixture; a test compares them).
/// Embedded as source so that the app needs no resource bundle; the blank
/// line before the closing delimiter is the file's final newline.
enum CapabilitiesFixture {
    static let bytes: [UInt8] = Array(#"""
{
  "protocol": "CDA",
  "version": "0.1.0-draft.20",
  "limits": {
    "maxMembers": 8,
    "maxMessageBytes": 65536,
    "maxControlBodyBytes": 16384,
    "maxRequestTargetBytes": 4096,
    "maxRequestHeaderBytes": 16384,
    "maxPageSize": 100,
    "maxPagePayloadBytes": 524288,
    "maxRetainedMessages": 10000,
    "maxRetainedPayloadBytes": 16777216,
    "dataRequestsPerMemberPerMinute": 60,
    "controlRequestsPerMemberPerMinute": 12,
    "newAppendsPerMemberPerDay": 120,
    "maxLifetimeKeysPerMember": 64,
    "maxPushSubscriptionsPerMember": 1,
    "maxPushTokenBytes": 4096,
    "pendingFormationSeconds": 86400,
    "minimumRetentionSeconds": 7776000
  },
  "retention": {
    "policy": "time-based",
    "minimumSeconds": 7776000,
    "maximumSeconds": 7776000,
    "firstAdmissionSeconds": 86400,
    "maximumFutureIssuedSeconds": 60
  },
  "welcomeDelivery": {
    "supported": false
  },
  "push": {
    "supported": false
  },
  "supportedCoreFeatures": [
    "circle-provisioning",
    "circle-activation",
    "member-authorization",
    "ordered-log",
    "append-idempotency",
    "non-destructive-fetch",
    "retention-gap-detection",
    "circle-leave",
    "formation-abort",
    "conditional-append"
  ],
  "supportedOptionalFeatures": [],
  "formationProfiles": [
    "cda-formation-async-v1"
  ],
  "namespaceCapacity": {
    "maxLiveCircles": 100,
    "maxLifetimeCircleIDs": 10000
  }
}

"""#.utf8)
}
