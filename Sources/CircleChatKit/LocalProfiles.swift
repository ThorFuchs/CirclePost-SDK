// Local profiles (CSDK-LP-001): several local containers of Circle
// memberships under one operating-system account. A profile is a directory,
// a key namespace derived from its ProfileID and a default display name. It
// is never sent anywhere (LP-1) and it is not an identity (LP-15).
#if canImport(Darwin)
import Darwin
#elseif canImport(Glibc)
import Glibc
#elseif canImport(Musl)
import Musl
#endif
import Foundation

/// One local profile's metadata. The registry holds no secrets.
public struct LocalProfile: Codable, Equatable, Sendable, Identifiable {
    /// The ProfileID: 16 CSPRNG octets, canonical unpadded base64url.
    public let id: String
    /// The default label offered when this profile creates or joins a Circle.
    public var name: String
    public let createdAt: Date

    /// The key namespace (LP-6), e.g. a Keychain service.
    public func keyNamespace(prefix: String = "org.circle.chat") -> String { "\(prefix).\(id)" }
}

public enum ProfileError: Error, Equatable {
    /// Another process or another open handle uses this profile (LP-8).
    case inUse(String)
    case unknown(String)
    /// The name is empty or matches more than one profile.
    case invalidName(String)
    case io(String)
}

/// The exclusive single-writer lock of a profile (LP-8, LP-10): an advisory
/// `flock` on `<profile>/lock`, released by the operating system when the
/// process ends. Two handles in one process exclude each other too, because
/// each opens its own file description.
public final class ProfileLock: @unchecked Sendable {
    private var fd: Int32
    private let mutex = NSLock()

    public static func acquire(directory: URL, profileID: String) throws -> ProfileLock {
        let path = directory.appendingPathComponent("lock").path
        let fd = open(path, O_RDWR | O_CREAT | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw ProfileError.io("cannot open \(path): errno \(errno)") }
        guard flock(fd, LOCK_EX | LOCK_NB) == 0 else {
            let reason = errno
            close(fd)
            if reason == EWOULDBLOCK { throw ProfileError.inUse(profileID) }
            throw ProfileError.io("flock failed: errno \(reason)")
        }
        return ProfileLock(fd: fd)
    }

    private init(fd: Int32) { self.fd = fd }

    public func release() {
        mutex.withLock {
            guard fd >= 0 else { return }
            _ = flock(fd, LOCK_UN)
            close(fd)
            fd = -1
        }
    }

    deinit { release() }
}

/// A profile opened for use: its directory and the lock that makes this
/// handle the profile's only writer. Close it (or let it go) to release.
public final class OpenProfile: Sendable {
    public let profile: LocalProfile
    public let directory: URL
    private let lock: ProfileLock

    init(profile: LocalProfile, directory: URL, lock: ProfileLock) {
        self.profile = profile
        self.directory = directory
        self.lock = lock
    }

    public func close() { lock.release() }
}

/// The profiles of one operating-system account under `root`:
/// `profiles.json` (ProfileID, name, creation time) and one directory per
/// ProfileID, mode 0700 (LP-7).
public final class ProfileRegistry: @unchecked Sendable {
    public let root: URL
    private let mutex = NSLock()

    public init(root: URL) throws {
        self.root = root
        try Self.makePrivateDirectory(root)
    }

    private var registryFile: URL { root.appendingPathComponent("profiles.json") }

    public func directory(of profileID: String) -> URL { root.appendingPathComponent(profileID, isDirectory: true) }

    public func profiles() throws -> [LocalProfile] {
        try mutex.withLock { try read() }
    }

    /// The profile whose ProfileID is `nameOrID`, else the one profile with
    /// that display name.
    public func find(_ nameOrID: String) throws -> LocalProfile {
        let all = try profiles()
        if let byID = all.first(where: { $0.id == nameOrID }) { return byID }
        let byName = all.filter { $0.name == nameOrID }
        guard byName.count <= 1 else { throw ProfileError.invalidName(nameOrID) }
        guard let profile = byName.first else { throw ProfileError.unknown(nameOrID) }
        return profile
    }

    /// Creates a profile with a fresh ProfileID and its empty directory (LP-11).
    public func create(name: String, now: Date = Date()) throws -> LocalProfile {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw ProfileError.invalidName(name) }
        return try mutex.withLock {
            var all = try read()
            var id: String
            repeat { id = Self.newProfileID() } while all.contains { $0.id == id }
            let profile = LocalProfile(id: id, name: name, createdAt: now)
            try Self.makePrivateDirectory(directory(of: id))
            all.append(profile)
            try write(all)
            return profile
        }
    }

    /// Changes only the display name (LP-13).
    public func rename(_ profileID: String, to name: String) throws -> LocalProfile {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw ProfileError.invalidName(name) }
        return try mutex.withLock {
            var all = try read()
            guard let i = all.firstIndex(where: { $0.id == profileID }) else { throw ProfileError.unknown(profileID) }
            all[i].name = name
            try write(all)
            return all[i]
        }
    }

    /// Opens the profile for use; throws `inUse` if another handle has it.
    public func open(_ profileID: String) throws -> OpenProfile {
        guard let profile = try profiles().first(where: { $0.id == profileID }) else { throw ProfileError.unknown(profileID) }
        let directory = directory(of: profileID)
        try Self.makePrivateDirectory(directory)
        return OpenProfile(profile: profile, directory: directory, lock: try ProfileLock.acquire(directory: directory, profileID: profileID))
    }

    /// Deletes the profile's directory and, through `eraseKeys`, every entry
    /// of its key namespace (LP-12). Holds the profile's lock while doing so,
    /// so an open profile cannot be deleted. Leaving active Circles first is
    /// the caller's decision; this does not contact any provider.
    public func delete(_ profileID: String, eraseKeys: (LocalProfile) throws -> Void) throws {
        let opened = try open(profileID)
        defer { opened.close() }
        try eraseKeys(opened.profile)
        try mutex.withLock {
            try write(try read().filter { $0.id != profileID })
        }
        try FileManager.default.removeItem(at: opened.directory)
    }

    // MARK: -

    static func newProfileID() -> String {
        var generator = SystemRandomNumberGenerator()
        let bytes = (0..<16).map { _ in UInt8.random(in: .min ... .max, using: &generator) }
        return Data(bytes).base64EncodedString()
            .replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }

    static func makePrivateDirectory(_ url: URL) throws {
        let fm = FileManager.default
        if !fm.fileExists(atPath: url.path) {
            try fm.createDirectory(at: url, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        }
        try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: url.path)
    }

    private func read() throws -> [LocalProfile] {
        guard FileManager.default.fileExists(atPath: registryFile.path) else { return [] }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return try decoder.decode([LocalProfile].self, from: Data(contentsOf: registryFile))
    }

    private func write(_ profiles: [LocalProfile]) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .prettyPrinted]
        encoder.dateEncodingStrategy = .iso8601
        try encoder.encode(profiles).write(to: registryFile, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: registryFile.path)
    }
}
