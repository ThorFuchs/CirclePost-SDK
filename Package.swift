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

// CircleMLS: the CDA-MLS-001 engine (rust/circle-mls) via its committed UniFFI
// Swift bindings and the CircleMLSFFI.xcframework that
// scripts/build-xcframework.sh builds on a Mac. The XCFramework is not
// committed: until it has been built (and on Linux), the package has no
// CircleMLS product. Consumers use this package by local path for now; a
// hosted, checksummed release artifact replaces the path once distribution is
// decided.
let xcframework = "build/xcframework/CircleMLSFFI.xcframework"
if FileManager.default.fileExists(atPath: Context.packageDirectory + "/" + xcframework) {
    products.append(.library(name: "CircleMLS", targets: ["CircleMLS"]))
    products.append(.library(name: "CircleFormation", targets: ["CircleFormation"]))
    products.append(.library(name: "CircleCore", targets: ["CircleCore"]))
    products.append(.library(name: "CircleChatKit", targets: ["CircleChatKit"]))
    targets += [
        .binaryTarget(name: "CircleMLSFFI", path: xcframework),
        .target(
            name: "CircleMLS",
            dependencies: ["CircleMLSFFI"],
            path: "rust/circle-mls/bindings/swift",
            exclude: ["circle_mlsFFI.h", "circle_mlsFFI.modulemap"],
            sources: ["circle_mls.swift"]
        ),
        // Carries the core's CDA-FP-001 provider requests over CDAClient.
        .target(name: "CircleFormation", dependencies: ["CircleSDK", "CircleMLS"]),
        // Core/Pull session for an active Circle: Append, Fetch, ordered receive.
        .target(name: "CircleCore", dependencies: ["CircleSDK", "CircleMLS"]),
        // Demo chat logic (S13): formation over a nearby carrier, archive, chat.
        .target(
            name: "CircleChatKit",
            dependencies: ["CircleCore", "CircleFormation", "CircleMLS", "CircleSDK", .product(name: "Crypto", package: "swift-crypto")]
        ),
        .testTarget(
            name: "CircleMLSSmokeTests",
            dependencies: ["CircleMLS"],
            path: "rust/circle-mls/swift-smoke/Tests/CircleMLSSmokeTests"
        ),
        .testTarget(
            name: "CircleFormationTests",
            dependencies: ["CircleCore", "CircleFormation", "CircleMLS", "CircleSDK", .product(name: "Crypto", package: "swift-crypto")],
            path: "rust/circle-mls/swift-smoke/Tests/CircleFormationTests"
        ),
        .testTarget(
            name: "CircleChatKitTests",
            dependencies: ["CircleChatKit", "CircleCore", "CircleMLS", "CircleSDK"],
            path: "rust/circle-mls/swift-smoke/Tests/CircleChatKitTests"
        ),
        // S04 interop; skipped unless scripts/circle-s04-interop.sh runs it.
        .testTarget(
            name: "CircleInteropTests",
            dependencies: ["CircleChatKit", "CircleCore", "CircleFormation", "CircleMLS", "CircleSDK", .product(name: "Crypto", package: "swift-crypto")],
            path: "rust/circle-mls/swift-smoke/Tests/CircleInteropTests"
        ),
    ]
}

let package = Package(
    name: "CircleSDK",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: products,
    dependencies: [
        // On Apple platforms `Crypto` re-exports CryptoKit; on Linux it uses BoringSSL.
        .package(url: "https://github.com/apple/swift-crypto.git", "3.0.0" ..< "6.0.0"),
    ],
    targets: targets
)
