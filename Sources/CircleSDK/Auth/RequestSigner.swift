import Crypto
import Foundation

/// RFC 9530 `Content-Digest` with the single `sha-256` member (CP-AP-001 §7).
public enum ContentDigest {
    public static func fieldValue(for content: Data) -> String {
        "sha-256=:" + Data(SHA256.hash(data: content)).base64EncodedString() + ":"
    }
}

/// A Circle-membership HTTP authorization key (CP-AP-001 §2–3). The private
/// key never leaves the endpoint; it is separate from the MLS signing key.
public struct AuthorizationKey: Sendable {
    public let keyID: KeyID
    public let privateKey: Curve25519.Signing.PrivateKey

    public init(keyID: KeyID, privateKey: Curve25519.Signing.PrivateKey) {
        self.keyID = keyID
        self.privateKey = privateKey
    }

    /// New key pair with a fresh random keyID.
    public static func generate() -> AuthorizationKey {
        AuthorizationKey(keyID: .random(), privateKey: Curve25519.Signing.PrivateKey())
    }

    /// Raw 32-octet public key as canonical unpadded base64url (43 characters).
    public var publicKeyBase64URL: String { Base64URL.encode(privateKey.publicKey.rawRepresentation) }
}

/// A signed, ready-to-send CirclePost request. Headers are in a fixed order with
/// exactly one occurrence each.
public struct SignedRequest: Sendable, Equatable {
    public let method: String
    public let targetURI: String
    public let headers: [(name: String, value: String)]
    public let body: Data?
    /// The exact RFC 9421 signature base that was signed (diagnostics/tests only).
    public let signatureBase: String

    public static func == (lhs: SignedRequest, rhs: SignedRequest) -> Bool {
        lhs.method == rhs.method && lhs.targetURI == rhs.targetURI && lhs.body == rhs.body
            && lhs.signatureBase == rhs.signatureBase
            && lhs.headers.map { "\($0.name):\($0.value)" } == rhs.headers.map { "\($0.name):\($0.value)" }
    }

    /// A request prepared and signed elsewhere (the Rust core over the FFI,
    /// SDK-D21 §3), passed to a `CirclePostTransport` unchanged.
    /// `signatureBase` is for diagnostics only.
    public init(method: String, targetURI: String, headers: [(name: String, value: String)], body: Data?, signatureBase: String = "") {
        self.method = method
        self.targetURI = targetURI
        self.headers = headers
        self.body = body
        self.signatureBase = signatureBase
    }

    public func header(_ name: String) -> String? {
        headers.first { $0.name.caseInsensitiveCompare(name) == .orderedSame }?.value
    }
}

public enum SigningError: Error, Equatable, Sendable {
    case invalidLifetime(Int64)
    case invalidMemberID(String)
    case messageIDRequired
    case unexpectedMessageID
}

/// RFC 9421 HTTP Message Signatures for CirclePost V1 (CP-AP-001 §4–8): Ed25519,
/// no `alg` parameter, fixed component and parameter order, `tag="circlepost-v1"`.
public struct RequestSigner: Sendable {
    public static let tag = "circlepost-v1"
    public static let maxLifetimeSeconds: Int64 = 300

    /// Signature dictionary label. Not interpreted by verifiers.
    public var label: String

    public init(label: String = "sig") {
        self.label = label
    }

    /// Low-level signing over an explicit target URI and header values.
    /// `memberID` is the raw `CirclePost-Member-ID` field value.
    public func sign(
        method: String,
        targetURI: String,
        memberID: String,
        content: RequestContent,
        messageID: String?,
        key: AuthorizationKey,
        created: Int64,
        expires: Int64,
        nonce: SignatureNonce
    ) throws -> SignedRequest {
        let lifetime = expires - created
        guard lifetime > 0, lifetime <= Self.maxLifetimeSeconds else { throw SigningError.invalidLifetime(lifetime) }
        guard !memberID.isEmpty, !memberID.contains(","), memberID.utf8.allSatisfy({ $0 > 0x20 && $0 < 0x7F }) else {
            throw SigningError.invalidMemberID(memberID)
        }

        var components: [(id: String, value: String)] = [
            ("\"@method\"", method),
            ("\"@target-uri\"", targetURI),
            ("\"circlepost-member-id\"", memberID),
        ]
        var headers: [(name: String, value: String)] = [("CirclePost-Member-ID", memberID)]

        if let bytes = content.bytes, let mediaType = content.mediaType {
            let digest = ContentDigest.fieldValue(for: bytes)
            components.append(("\"content-digest\";sf", digest))
            components.append(("\"content-type\"", mediaType))
            headers.append(("Content-Type", mediaType))
            headers.append(("Content-Digest", digest))
        }
        if let messageID {
            components.append(("\"circlepost-message-id\"", messageID))
            headers.append(("CirclePost-Message-ID", messageID))
        }

        let params = "(" + components.map(\.id).joined(separator: " ") + ")"
            + ";created=\(created);expires=\(expires);keyid=\"\(key.keyID.text)\";nonce=\"\(nonce.text)\";tag=\"\(Self.tag)\""
        let base = components.map { "\($0.id): \($0.value)" }.joined(separator: "\n")
            + "\n\"@signature-params\": " + params

        let signature = try key.privateKey.signature(for: Data(base.utf8))
        headers.append(("Signature-Input", "\(label)=\(params)"))
        headers.append(("Signature", "\(label)=:\(Data(signature).base64EncodedString()):"))
        headers.append(("Cache-Control", "no-store, no-cache"))

        return SignedRequest(method: method, targetURI: targetURI, headers: headers, body: content.bytes, signatureBase: base)
    }

    /// Signs one of the 12 CirclePost operations at the pinned origin.
    public func sign(
        _ operation: CirclePostOperation,
        origin: DeliveryOrigin,
        memberID: MemberID,
        key: AuthorizationKey,
        now: Int64,
        lifetime: Int64 = 300,
        nonce: SignatureNonce = .random()
    ) throws -> SignedRequest {
        precondition(operation.isProtected, "discovery is not signed")
        return try sign(
            method: operation.method,
            targetURI: operation.target().uri(at: origin),
            memberID: memberID.text,
            content: operation.content,
            messageID: operation.messageID?.text,
            key: key,
            created: now,
            expires: now + lifetime,
            nonce: nonce
        )
    }
}
