// The one CirclePost product (SDK-D16 owner decision 2, SDK-D21 §3.6): the
// Rust core over CirclePostFFI and the Swift layers around it, behind one
// import. The Swift modules stay separate until the Swift CirclePost client
// retires (SDK-D21 §3.7); two UniFFI names collide with Swift ones until
// then, so qualify them: `CircleSDK.AuthorizationKey` (the private key) vs
// `CircleMLS.AuthorizationKey` (a public key bound in an acceptance), and
// `CircleSDK.CircleStatus` (the provider's) vs `CircleMLS.CircleStatus`
// (the engine's).
@_exported import CircleCore
@_exported import CircleFormation
@_exported import CircleMLS
@_exported import CircleSDK
