// Authorization keys as files, for platforms without a keychain (Linux).
// One file per membership and slot, `<FormationID>.<slot>.key`, mode 0600 inside a
// directory of mode 0700 (CSDK-LP-001 LP-7). A key is written to a fresh
// 0600 temporary file, synced and renamed over the old one, so a crash
// leaves either the old or the new key, and the secret is never readable by
// other accounts. Protection against other processes of the same account is
// the operating system's job (LP-17).
#if canImport(Darwin)
import Darwin
#elseif canImport(Glibc)
import Glibc
#elseif canImport(Musl)
import Musl
#endif
import Foundation

/// Keys in unencrypted files that only the user can read, for Linux and tests.
///
/// On Apple platforms use `KeychainAuthorizationKeyStore`.
public final class FileAuthorizationKeyStore: AuthorizationKeyStore, @unchecked Sendable {
    public let directory: URL
    private let lock = NSLock()

    public init(directory: URL) throws {
        self.directory = directory
        let fm = FileManager.default
        if !fm.fileExists(atPath: directory.path) {
            try fm.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        }
        try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: directory.path)
    }

    private func file(_ formationID: FormationID, _ slot: AuthorizationKeySlot) -> URL {
        directory.appendingPathComponent("\(formationID.text).\(slot.rawValue).key")
    }

    public func save(_ key: AuthorizationKey, formationID: FormationID, slot: AuthorizationKeySlot) throws {
        try lock.withLock {
            let target = file(formationID, slot)
            let temporary = directory.appendingPathComponent(".\(formationID.text).\(slot.rawValue).\(UInt64.random(in: 0 ... .max)).tmp")
            let fd = open(temporary.path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600)
            guard fd >= 0 else { throw FileAuthorizationKeyStoreError.io("open", errno) }
            let data = key.storageRepresentation
            let written = data.withUnsafeBytes { write(fd, $0.baseAddress, $0.count) }
            let synced = fsync(fd)
            close(fd)
            guard written == data.count, synced == 0 else {
                unlink(temporary.path)
                throw FileAuthorizationKeyStoreError.io("write", errno)
            }
            guard rename(temporary.path, target.path) == 0 else {
                let reason = errno
                unlink(temporary.path)
                throw FileAuthorizationKeyStoreError.io("rename", reason)
            }
            Self.syncDirectory(directory)
        }
    }

    public func load(formationID: FormationID, slot: AuthorizationKeySlot) throws -> AuthorizationKey? {
        try lock.withLock {
            let url = file(formationID, slot)
            guard FileManager.default.fileExists(atPath: url.path) else { return nil }
            return try AuthorizationKey(storageRepresentation: Data(contentsOf: url))
        }
    }

    public func delete(formationID: FormationID, slot: AuthorizationKeySlot) throws {
        try lock.withLock {
            let url = file(formationID, slot)
            if FileManager.default.fileExists(atPath: url.path) { try FileManager.default.removeItem(at: url) }
            Self.syncDirectory(directory)
        }
    }

    /// Removes every key of this store (profile deletion, CSDK-LP-001 LP-12).
    public func deleteAll() throws {
        try lock.withLock {
            for name in try FileManager.default.contentsOfDirectory(atPath: directory.path) where name.hasSuffix(".key") || name.hasSuffix(".tmp") {
                try FileManager.default.removeItem(at: directory.appendingPathComponent(name))
            }
            Self.syncDirectory(directory)
        }
    }

    private static func syncDirectory(_ url: URL) {
        let fd = open(url.path, O_RDONLY | O_CLOEXEC)
        if fd >= 0 { _ = fsync(fd); close(fd) }
    }
}

public enum FileAuthorizationKeyStoreError: Error, Equatable {
    case io(String, Int32)
}
