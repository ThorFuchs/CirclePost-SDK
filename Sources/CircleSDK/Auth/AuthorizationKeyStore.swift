// Durable storage of Circle-membership authorization keys (CDA-AP-001 §2–3,
// CDA-KL-001). One Circle has at most two keys at a time: the active key that
// signs requests, and a pending replacement that must be retained securely
// before rotation Phase 1 is sent. Keys never leave the device: the Keychain
// store is device-only and never synchronized.
//
// Keys are stored under the membership's FormationID, not its CircleID: the
// initial key is chosen during formation and must be durable before the first
// provider request, but the Provider assigns the CircleID only in its answer
// to that request (CDA-FP-001 §6.1, erratum E04). One FormationID names one
// local membership for its whole life, before and after the CircleID is pinned.
import Crypto
import Foundation
#if canImport(Security)
import Security
#endif

/// Which of a Circle's two key slots.
public enum AuthorizationKeySlot: String, Sendable, CaseIterable {
    /// The key that currently signs this Member's requests.
    case active
    /// A replacement key retained before rotation Phase 1 (CDA-KL-001).
    case pending
}

/// Persistent storage of authorization keys, per membership (FormationID).
public protocol AuthorizationKeyStore: Sendable {
    /// Stores `key` in `slot`, replacing any key there. Returns only once the
    /// key is durable.
    func save(_ key: AuthorizationKey, formationID: FormationID, slot: AuthorizationKeySlot) throws
    func load(formationID: FormationID, slot: AuthorizationKeySlot) throws -> AuthorizationKey?
    /// Removes the key in `slot`; no error if there is none.
    func delete(formationID: FormationID, slot: AuthorizationKeySlot) throws
}

public enum AuthorizationKeyStoreError: Error, Equatable {
    /// The stored bytes are not a key written by this SDK.
    case corrupt
    /// A platform keychain error (`OSStatus`).
    case keychain(Int32)
}

extension AuthorizationKey {
    /// Storage form: the 22-character keyID, then the raw 32-octet private
    /// key. Secret material: for an app's own `AuthorizationKeyStore` only.
    public var storageRepresentation: Data { Data(keyID.text.utf8) + privateKey.rawRepresentation }

    public init(storageRepresentation data: Data) throws {
        guard data.count == 54, let text = String(data: data.prefix(22), encoding: .utf8),
              let keyID = try? KeyID(text),
              let privateKey = try? Curve25519.Signing.PrivateKey(rawRepresentation: data.suffix(32))
        else { throw AuthorizationKeyStoreError.corrupt }
        self.init(keyID: keyID, privateKey: privateKey)
    }
}

/// Keys in process memory only: for tests and for platforms without a
/// keychain. Nothing survives the process.
public final class InMemoryAuthorizationKeyStore: AuthorizationKeyStore, @unchecked Sendable {
    private let lock = NSLock()
    private var keys: [String: Data] = [:]

    public init() {}

    private func name(_ formationID: FormationID, _ slot: AuthorizationKeySlot) -> String { formationID.text + "." + slot.rawValue }

    public func save(_ key: AuthorizationKey, formationID: FormationID, slot: AuthorizationKeySlot) throws {
        lock.withLock { keys[name(formationID, slot)] = key.storageRepresentation }
    }

    public func load(formationID: FormationID, slot: AuthorizationKeySlot) throws -> AuthorizationKey? {
        try lock.withLock { keys[name(formationID, slot)] }.map(AuthorizationKey.init(storageRepresentation:))
    }

    public func delete(formationID: FormationID, slot: AuthorizationKeySlot) throws {
        _ = lock.withLock { keys.removeValue(forKey: name(formationID, slot)) }
    }
}

#if canImport(Security)
/// Keys in the platform keychain as generic passwords:
/// - accessible after the first unlock, on this device only
///   (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`), so they are never
///   synchronized, never in a backup and never restored to another device;
/// - in the data protection keychain on macOS too;
/// - one item per membership (FormationID) and slot, under `service`, optionally in a shared
///   `accessGroup` (e.g. for an app extension).
public struct KeychainAuthorizationKeyStore: AuthorizationKeyStore {
    public let service: String
    public let accessGroup: String?

    public init(service: String = "org.circle.sdk.authorization-key", accessGroup: String? = nil) {
        self.service = service
        self.accessGroup = accessGroup
    }

    private func query(_ formationID: FormationID, _ slot: AuthorizationKeySlot) -> [String: Any] {
        var q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: formationID.text + "." + slot.rawValue,
            kSecUseDataProtectionKeychain as String: true,
        ]
        if let accessGroup { q[kSecAttrAccessGroup as String] = accessGroup }
        return q
    }

    public func save(_ key: AuthorizationKey, formationID: FormationID, slot: AuthorizationKeySlot) throws {
        let data = key.storageRepresentation
        let base = query(formationID, slot)
        let update: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        var status = SecItemUpdate(base as CFDictionary, update as CFDictionary)
        if status == errSecItemNotFound {
            var add = base
            add[kSecValueData as String] = data
            add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            add[kSecAttrSynchronizable as String] = false
            status = SecItemAdd(add as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw AuthorizationKeyStoreError.keychain(status) }
    }

    public func load(formationID: FormationID, slot: AuthorizationKeySlot) throws -> AuthorizationKey? {
        var q = query(formationID, slot)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = result as? Data else { throw AuthorizationKeyStoreError.keychain(status) }
        return try AuthorizationKey(storageRepresentation: data)
    }

    public func delete(formationID: FormationID, slot: AuthorizationKeySlot) throws {
        let status = SecItemDelete(query(formationID, slot) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw AuthorizationKeyStoreError.keychain(status) }
    }

    /// Removes every key under this store's service (profile deletion,
    /// CSDK-LP-001 LP-12).
    public func deleteAll() throws {
        var q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecUseDataProtectionKeychain as String: true,
        ]
        if let accessGroup { q[kSecAttrAccessGroup as String] = accessGroup }
        let status = SecItemDelete(q as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw AuthorizationKeyStoreError.keychain(status) }
    }
}
#endif
