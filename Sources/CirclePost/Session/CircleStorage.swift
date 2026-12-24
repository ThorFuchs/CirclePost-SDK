// Where and how the circlepost-mls engine database lives on a device. The
// file keeps its original name `circle-mls.sqlite` so that existing installs
// keep their state (SDK-D17).
//
// The database holds live MLS secrets, cursors and pending records. It must
// never come back from a backup or move to another device: a restored MLS
// state would reuse key material and contradict the log (CP-MLS-001; restore
// is not qualified). So its directory is excluded from backups, and on iOS
// it gets a file protection class under which the app can still run Pull in
// the background after the first unlock.
import Foundation

/// Opens the engine database in a directory outside backups.
///
/// The database holds live MLS secrets. Never restore it from a backup and
/// never copy it to another device.
public enum CircleStorage {
    /// File name of the engine database inside its directory.
    public static let databaseName = "circle-mls.sqlite"

    #if os(iOS) || os(tvOS) || os(watchOS) || os(visionOS)
    /// Data protection class for the directory and every database file.
    public static let protection = FileProtectionType.completeUntilFirstUserAuthentication
    #endif

    /// Opens (or creates) the engine database in `directory`. The directory
    /// is created if needed, excluded from backups and, on iOS, protected
    /// until first unlock; the database, WAL and SHM files are protected too.
    public static func openEngine(in directory: URL) throws -> CircleMls {
        try prepare(directory)
        let database = directory.appendingPathComponent(databaseName)
        let engine = try CircleMls.open(path: database.path)
        try protectFiles(in: directory)
        return engine
    }

    /// Creates `directory` and applies backup exclusion and protection.
    public static func prepare(_ directory: URL) throws {
        let fm = FileManager.default
        #if os(iOS) || os(tvOS) || os(watchOS) || os(visionOS)
        try fm.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.protectionKey: protection])
        try fm.setAttributes([.protectionKey: protection], ofItemAtPath: directory.path)
        #else
        try fm.createDirectory(at: directory, withIntermediateDirectories: true)
        #endif
        #if canImport(Darwin)
        var url = directory
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try url.setResourceValues(values)
        #endif
    }

    /// Applies the protection class to the database files that exist.
    public static func protectFiles(in directory: URL) throws {
        #if os(iOS) || os(tvOS) || os(watchOS) || os(visionOS)
        for suffix in ["", "-wal", "-shm"] {
            let path = directory.appendingPathComponent(databaseName + suffix).path
            if FileManager.default.fileExists(atPath: path) {
                try FileManager.default.setAttributes([.protectionKey: protection], ofItemAtPath: path)
            }
        }
        #endif
    }

    #if canImport(Darwin)
    /// Whether `directory` is marked as excluded from backups.
    public static func isExcludedFromBackup(_ directory: URL) throws -> Bool {
        try directory.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup ?? false
    }
    #endif
}
