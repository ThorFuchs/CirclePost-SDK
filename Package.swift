// swift-tools-version: 6.0
import Foundation
import PackageDescription

var products: [Product] = []
var targets: [Target] = []

// CirclePost: the Swift API over the Rust SDK core (circlepost-ffi). One
// module (SDK-D21 §3.7): the committed UniFFI Swift bindings of
// rust/circlepost-ffi (namespaces circlepost_mls and circlepost_ffi, symlinked
// into Sources/CirclePost/FFI) plus the Swift client, formation and session
// layers, over the CirclePostFFI.xcframework that scripts/build-xcframework.sh
// builds on a Mac. The XCFramework is not committed: until it has been built
// (and on Linux), the package has no products. On Linux the same sources build
// and test in rust/circlepost-ffi/swift-smoke against the cargo-built library.
// Consumers use this package by local path for now; a hosted, checksummed
// release artifact replaces the path once distribution is decided.
let xcframework = "build/xcframework/CirclePostFFI.xcframework"
if FileManager.default.fileExists(atPath: Context.packageDirectory + "/" + xcframework) {
    // SDK-D16 owner decision 2: one product CirclePost; the chat libraries
    // stay separate (CirclePostChat, CirclePostChatSQLite).
    products.append(.library(name: "CirclePost", targets: ["CirclePost"]))
    products.append(.library(name: "CirclePostChat", targets: ["CircleChatKit"]))
    products.append(.library(name: "CirclePostChatSQLite", targets: ["CircleChatSQLite"]))
    targets += [
        .binaryTarget(name: "CirclePostFFI", path: xcframework),
        .target(
            name: "CirclePost",
            dependencies: ["CirclePostFFI", .product(name: "Crypto", package: "swift-crypto")],
            // The Rust core uses the SQLite of the system (SDK-D23 §3).
            linkerSettings: [.linkedLibrary("sqlite3")]
        ),
        // Demo chat logic (S13): formation over a nearby carrier, archive, chat.
        .target(name: "CircleChatKit", dependencies: ["CirclePost", .product(name: "Crypto", package: "swift-crypto")]),
        // The ChatStore on Swift-SQLite (macOS, Linux; CSDK-LP-001 profiles).
        .target(
            name: "CircleChatSQLite",
            dependencies: [
                "CircleChatKit",
                .product(name: "SQLiteSwift", package: "Swift-SQLite"),
                .product(name: "SQLiteSwiftModels", package: "Swift-SQLite"),
            ]
        ),
    ]
    let smoke = "rust/circlepost-ffi/swift-smoke/Tests/"
    targets += [
        .testTarget(name: "CirclePostTests", dependencies: ["CirclePost"], path: smoke + "CirclePostTests"),
        .testTarget(
            name: "CirclePostClientTests",
            dependencies: ["CirclePost", .product(name: "Crypto", package: "swift-crypto")],
            path: smoke + "CirclePostClientTests"
        ),
        .testTarget(name: "CircleMLSSmokeTests", dependencies: ["CirclePost"], path: smoke + "CircleMLSSmokeTests"),
        .testTarget(
            name: "CircleFormationTests",
            dependencies: [
                "CirclePost", "CircleChatKit",
                .product(name: "Crypto", package: "swift-crypto"), .product(name: "_CryptoExtras", package: "swift-crypto"),
            ],
            path: smoke + "CircleFormationTests"
        ),
        .testTarget(
            name: "CircleChatKitTests",
            dependencies: ["CircleChatKit", "CircleChatSQLite", "CirclePost"],
            path: smoke + "CircleChatKitTests"
        ),
        // S04 interop; skipped unless scripts/circle-s04-interop.sh runs it.
        .testTarget(
            name: "CircleInteropTests",
            dependencies: ["CircleChatKit", "CircleChatSQLite", "CirclePost", .product(name: "Crypto", package: "swift-crypto")],
            path: smoke + "CircleInteropTests"
        ),
    ]
}

let package = Package(
    name: "CirclePost",
    // iOS 18 / macOS 15: the minimums of Swift-SQLite (CircleChatSQLite).
    platforms: [.iOS(.v18), .macOS(.v15)],
    products: products,
    dependencies: [
        // On Apple platforms `Crypto` re-exports CryptoKit; on Linux it uses BoringSSL.
        .package(url: "https://github.com/apple/swift-crypto.git", "3.0.0" ..< "6.0.0"),
        .package(url: "https://github.com/ThorFuchs/Swift-SQLite.git", from: "1.7.0"),
    ],
    targets: targets
)
