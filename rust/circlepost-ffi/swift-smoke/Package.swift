// swift-tools-version:6.0
// Linux smoke test of the generated circlepost-ffi Swift bindings (both namespaces). It links the
// static library built by `cargo build` (see README.md); it is not the
// distribution package, which is the XCFramework from build-xcframework.sh.
// CircleSDK and CircleFormation are the package's own sources (symlinked), so
// the provider driver and the Core/Pull session run end to end against the
// real core on Linux too.
import PackageDescription

let package = Package(
    name: "CircleMLSSmoke",
    // Same minimums as the root package: CircleSDK uses Regex (macOS 13+).
    platforms: [.iOS(.v18), .macOS(.v15)],
    dependencies: [
        .package(url: "https://github.com/apple/swift-crypto.git", "3.0.0" ..< "6.0.0"),
        .package(url: "https://github.com/ThorFuchs/Swift-SQLite.git", from: "1.5.1"),
    ],
    targets: [
        .systemLibrary(name: "circlepost_ffiFFI", path: "Sources/circlepost_ffiFFI"),
        .target(
            name: "CircleMLS",
            dependencies: ["circlepost_ffiFFI"],
            path: "Sources/CircleMLS",
            linkerSettings: [.linkedLibrary("circlepost_ffi")]
        ),
        .target(name: "CircleSDK", dependencies: [.product(name: "Crypto", package: "swift-crypto")]),
        .target(name: "CircleFormation", dependencies: ["CircleSDK", "CircleMLS"]),
        .target(name: "CircleCore", dependencies: ["CircleSDK", "CircleMLS", .product(name: "Crypto", package: "swift-crypto")]),
        .target(name: "CirclePost", dependencies: ["CircleCore", "CircleFormation", "CircleMLS", "CircleSDK"]),
        .testTarget(name: "CirclePostTests", dependencies: ["CirclePost"]),
        .target(
            name: "CircleChatKit",
            dependencies: ["CircleCore", "CircleFormation", "CircleMLS", "CircleSDK", .product(name: "Crypto", package: "swift-crypto")]
        ),
        .testTarget(name: "CircleMLSSmokeTests", dependencies: ["CircleMLS"]),
        .testTarget(
            name: "CircleFormationTests",
            dependencies: ["CircleCore", "CircleFormation", "CircleMLS", "CircleSDK", .product(name: "_CryptoExtras", package: "swift-crypto")]
        ),
        // The ChatStore on Swift-SQLite (macOS, Linux).
        .target(
            name: "CircleChatSQLite",
            dependencies: [
                "CircleChatKit",
                .product(name: "SQLiteSwift", package: "Swift-SQLite"),
                .product(name: "SQLiteSwiftModels", package: "Swift-SQLite"),
            ]
        ),
        .testTarget(name: "CircleChatKitTests", dependencies: ["CircleChatKit", "CircleChatSQLite", "CircleCore", "CircleMLS", "CircleSDK"]),
        // Runs only when scripts/circle-s04-interop.sh provides a local provider.
        .testTarget(
            name: "CircleInteropTests",
            dependencies: ["CircleChatKit", "CircleChatSQLite", "CircleCore", "CircleFormation", "CircleMLS", "CircleSDK", .product(name: "Crypto", package: "swift-crypto")]
        ),
    ]
)
