import Crypto
import Foundation

/// A Circle-membership HTTP authorization key (CP-AP-001 §2–3). The private
/// key never leaves the endpoint; it is separate from the MLS signing key.
/// The Rust core builds every signature base and asks this key to sign it
/// (`AuthorizationKeySigner`), so the key never enters Rust memory.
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

    /// The public half as the core's formation API takes it.
    public var publicKey: AuthorizationPublicKey {
        AuthorizationPublicKey(keyId: keyID.text, publicKey: privateKey.publicKey.rawRepresentation)
    }
}

/// An `AuthorizationKey` (Keychain or in-memory store) as the core's signer
/// (SDK-D21 §3, owner decision: the key stays on the platform).
public final class AuthorizationKeySigner: AuthorizationSigner, @unchecked Sendable {
    public let key: AuthorizationKey

    public init(_ key: AuthorizationKey) {
        self.key = key
    }

    public func keyId() -> String { key.keyID.text }

    public func sign(message: Data) throws -> Data {
        do {
            return Data(try key.privateKey.signature(for: message))
        } catch {
            throw SignerError.KeyStore(detail: "\(error)")
        }
    }
}
