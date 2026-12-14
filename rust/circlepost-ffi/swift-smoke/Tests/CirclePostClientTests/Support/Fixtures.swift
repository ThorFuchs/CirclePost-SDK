import Foundation

/// A byte-exact specification fixture from the repository's Tests/Fixtures,
/// shared with the Kotlin circle-sdk tests.
func fixture(_ name: String) throws -> Data {
    let root = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    return try Data(contentsOf: root.appendingPathComponent("Tests/Fixtures/\(name)"))
}
