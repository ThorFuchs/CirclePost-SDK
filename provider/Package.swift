// swift-tools-version: 6.4
// Local CDA development provider in Swift: a port of the Node S04 local
// provider harness of Circle-Delivery-API (providers/cloudflare/
// local-provider, edition 0.1.0-draft.22) to Hummingbird and Swift-SQLite.
// It serves the CDA Core/Pull surface on the loopback interface (later: the
// local network) so the SDKs and demo apps can run against a provider without
// Node. A separate package, so that SDK consumers never inherit its server
// dependencies.
// Local development only: no conformance claim, nothing is deployed.
import PackageDescription

let package = Package(
    name: "CircleProvider",
    platforms: [.macOS(.v15)],
    products: [
        .library(name: "CircleProvider", targets: ["CircleProvider"]),
        .library(name: "CircleProviderServer", targets: ["CircleProviderServer"]),
        .executable(name: "circle-provider", targets: ["circle-provider"]),
    ],
    dependencies: [
        .package(url: "https://github.com/hummingbird-project/hummingbird.git", from: "2.0.0"),
        .package(url: "https://github.com/swift-server/swift-service-lifecycle.git", from: "2.0.0"),
        .package(url: "https://github.com/apple/swift-log.git", from: "1.5.0"),
        .package(url: "https://github.com/apple/swift-nio.git", from: "2.0.0"),
        .package(url: "https://github.com/apple/swift-http-types.git", from: "1.0.0"),
        .package(url: "https://github.com/apple/swift-crypto.git", "3.0.0" ..< "6.0.0"),
        .package(url: "https://github.com/ThorFuchs/Swift-SQLite.git", from: "1.5.1"),
        .package(url: "https://github.com/ThorFuchs/Swift-JSON.git", from: "1.11.0"),
    ],
    targets: [
        // HTTP-framework-free core: routing, request proof verification,
        // formation, the Core/Pull operations and the SQLite store.
        .target(
            name: "CircleProvider",
            dependencies: [
                .product(name: "Crypto", package: "swift-crypto"),
                .product(name: "SQLiteSwift", package: "Swift-SQLite"),
                .product(name: "JSON", package: "Swift-JSON"),
            ]
        ),
        // Hummingbird adapter (the stand-in for the TLS edge) and the test
        // control listener.
        .target(
            name: "CircleProviderServer",
            dependencies: [
                "CircleProvider",
                .product(name: "Hummingbird", package: "hummingbird"),
                .product(name: "Logging", package: "swift-log"),
                .product(name: "NIOCore", package: "swift-nio"),
                .product(name: "HTTPTypes", package: "swift-http-types"),
            ]
        ),
        .executableTarget(
            name: "circle-provider",
            dependencies: [
                "CircleProvider", "CircleProviderServer",
                .product(name: "Hummingbird", package: "hummingbird"),
                .product(name: "ServiceLifecycle", package: "swift-service-lifecycle"),
                .product(name: "Logging", package: "swift-log"),
            ]
        ),
        .testTarget(
            name: "CircleProviderTests",
            dependencies: [
                "CircleProvider", "CircleProviderServer",
                .product(name: "Crypto", package: "swift-crypto"),
                .product(name: "JSON", package: "Swift-JSON"),
                .product(name: "SQLiteSwift", package: "Swift-SQLite"),
            ],
            // Read through #filePath, so the vectors stay out of the bundle.
            exclude: ["Vectors"]
        ),
    ]
)
