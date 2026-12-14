// swift-tools-version: 6.0
import Foundation
import PackageDescription

var products: [Product] = [
    .library(name: "CircleSDK", targets: ["CircleSDK"]),
]

var targets: [Target] = [
    .target(
        name: "CircleSDK",
        dependencies: [.product(name: "Crypto", package: "swift-crypto")]
    ),
    .testTarget(
        name: "CircleSDKTests",
        dependencies: ["CircleSDK"],
        resources: [.copy("Fixtures")]
    ),
]

// CircleMLS: the Rust SDK core via the committed UniFFI Swift bindings of
// rust/circlepost-ffi (namespaces circlepost_mls and circlepost_ffi, SDK-D21)
// and the CirclePostFFI.xcframework that
// scripts/build-xcframework.sh builds on a Mac. The XCFramework is not
// committed: until it has been built (and on Linux), the package has no
// CircleMLS product. Consumers use this package by local path for now; a
// hosted, checksummed release artifact replaces the path once distribution is
// decided.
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
            name: "CircleMLS",
            dependencies: ["CirclePostFFI"],
            path: "rust/circlepost-ffi/bindings/swift",
            exclude: ["circlepost_ffiFFI.h", "circlepost_mlsFFI.h", "circlepost_ffiFFI.modulemap"],
            sources: ["circlepost_mls.swift", "circlepost_ffi.swift"]
        ),
        // Carries the core's CP-FP-001 provider requests over CirclePostClient.
        .target(name: "CircleFormation", dependencies: ["CircleSDK", "CircleMLS"]),
        // Core/Pull session for an active Circle: Append, Fetch, ordered receive.
        // CoreSessionDriver runs the same session in the Rust core (SDK-D21 §3).
        .target(name: "CircleCore", dependencies: ["CircleSDK", "CircleMLS", .product(name: "Crypto", package: "swift-crypto")]),
        // The one import for apps: re-exports the four modules above.
        .target(name: "CirclePost", dependencies: ["CircleCore", "CircleFormation", "CircleMLS", "CircleSDK"]),
        // Demo chat logic (S13): formation over a nearby carrier, archive, chat.
        .target(
            name: "CircleChatKit",
            dependencies: ["CircleCore", "CircleFormation", "CircleMLS", "CircleSDK", .product(name: "Crypto", package: "swift-crypto")]
        ),
        // The ChatStore on Swift-SQLite (macOS, Linux; CSDK-LP-001 profiles).
        .target(
            name: "CircleChatSQLite",
            dependencies: [
                "CircleChatKit",
                .product(name: "SQLiteSwift", package: "Swift-SQLite"),
                .product(name: "SQLiteSwiftModels", package: "Swift-SQLite"),
            ]
        ),
        .testTarget(
            name: "CircleMLSSmokeTests",
            dependencies: ["CircleMLS"],
            path: "rust/circlepost-ffi/swift-smoke/Tests/CircleMLSSmokeTests"
        ),
        .testTarget(
            name: "CircleFormationTests",
            dependencies: [
                "CircleCore", "CircleFormation", "CircleMLS", "CircleSDK",
                .product(name: "Crypto", package: "swift-crypto"), .product(name: "_CryptoExtras", package: "swift-crypto"),
            ],
            path: "rust/circlepost-ffi/swift-smoke/Tests/CircleFormationTests"
        ),
        .testTarget(
            name: "CircleChatKitTests",
            dependencies: ["CircleChatKit", "CircleChatSQLite", "CircleCore", "CircleMLS", "CircleSDK"],
            path: "rust/circlepost-ffi/swift-smoke/Tests/CircleChatKitTests"
        ),
        // S04 interop; skipped unless scripts/circle-s04-interop.sh runs it.
        .testTarget(
            name: "CircleInteropTests",
            dependencies: ["CircleChatKit", "CircleChatSQLite", "CircleCore", "CircleFormation", "CircleMLS", "CircleSDK", .product(name: "Crypto", package: "swift-crypto")],
            path: "rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests"
        ),
    ]
}

let package = Package(
    name: "CircleSDK",
    // iOS 18 / macOS 15: the minimums of Swift-SQLite (CircleChatSQLite).
    platforms: [.iOS(.v18), .macOS(.v15)],
    products: products,
    dependencies: [
        // On Apple platforms `Crypto` re-exports CryptoKit; on Linux it uses BoringSSL.
        .package(url: "https://github.com/apple/swift-crypto.git", "3.0.0" ..< "6.0.0"),
        .package(url: "https://github.com/ThorFuchs/Swift-SQLite.git", from: "1.5.1"),
    ],
    targets: targets
)
