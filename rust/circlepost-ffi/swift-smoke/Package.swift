// swift-tools-version:6.0
// Linux smoke test of the CirclePost Swift module over the circlepost-ffi
// bindings (both namespaces). It links the static library built by
// `cargo build` (see README.md); it is not the distribution package, which is
// the XCFramework from build-xcframework.sh. CirclePost, CircleChatKit and
// CircleChatSQLite are the package's own sources (symlinked), so formation,
// the Core/Pull session and the chat run end to end against the real core
// on Linux too.
import PackageDescription

let package = Package(
    name: "CirclePostSmoke",
    platforms: [.iOS(.v18), .macOS(.v15)],
    dependencies: [
        .package(url: "https://github.com/apple/swift-crypto.git", "3.0.0" ..< "6.0.0"),
        .package(url: "https://github.com/ThorFuchs/Swift-SQLite.git", from: "1.7.0"),
    ],
    targets: [
        .systemLibrary(name: "circlepost_ffiFFI", path: "Sources/circlepost_ffiFFI"),
        .target(
            name: "CirclePost",
            dependencies: ["circlepost_ffiFFI", .product(name: "Crypto", package: "swift-crypto")],
            linkerSettings: [.linkedLibrary("circlepost_ffi")]
        ),
        .target(name: "CircleChatKit", dependencies: ["CirclePost", .product(name: "Crypto", package: "swift-crypto")]),
        // The ChatStore on Swift-SQLite (macOS, Linux).
        .target(
            name: "CircleChatSQLite",
            dependencies: [
                "CircleChatKit",
                .product(name: "SQLiteSwift", package: "Swift-SQLite"),
                .product(name: "SQLiteSwiftModels", package: "Swift-SQLite"),
            ]
        ),
        .testTarget(name: "CirclePostTests", dependencies: ["CirclePost"]),
        // The Swift CirclePostClient over the core: mock and loopback transports.
        .testTarget(
            name: "CirclePostClientTests",
            dependencies: ["CirclePost", .product(name: "Crypto", package: "swift-crypto")]
        ),
        .testTarget(name: "CircleMLSSmokeTests", dependencies: ["CirclePost"]),
        .testTarget(
            name: "CircleFormationTests",
            dependencies: [
                "CirclePost", "CircleChatKit",
                .product(name: "Crypto", package: "swift-crypto"), .product(name: "_CryptoExtras", package: "swift-crypto"),
            ]
        ),
        .testTarget(name: "CircleChatKitTests", dependencies: ["CircleChatKit", "CircleChatSQLite", "CirclePost"]),
        // Runs only when scripts/circle-s04-interop.sh provides a local provider.
        .testTarget(
            name: "CircleInteropTests",
            dependencies: ["CircleChatKit", "CircleChatSQLite", "CirclePost", .product(name: "Crypto", package: "swift-crypto")]
        ),
    ]
)
