// swift-tools-version: 6.4
// Circle Monitor: a macOS app that runs the local CDA development provider
// (../provider) and shows what happens in it: which Circles exist, their
// state and members, and every answered request. Metadata only: it never
// shows a message payload, a key or a signature, and the provider never
// hands it one. Local development only: no conformance claim.
//
// CircleMonitorKit (provider host, activity log, view model) builds on Linux
// too, so CI tests it; the SwiftUI app target exists on macOS only.
import PackageDescription

var products: [Product] = [.library(name: "CircleMonitorKit", targets: ["CircleMonitorKit"])]
var targets: [Target] = [
    .target(
        name: "CircleMonitorKit",
        dependencies: [
            .product(name: "CircleProvider", package: "provider"),
            .product(name: "CircleProviderServer", package: "provider"),
            .product(name: "ServiceLifecycle", package: "swift-service-lifecycle"),
            .product(name: "Logging", package: "swift-log"),
        ],
        resources: [.copy("Resources/capabilities-core.json")]
    ),
    .testTarget(name: "CircleMonitorKitTests", dependencies: ["CircleMonitorKit"]),
]
#if os(macOS)
products.append(.executable(name: "CircleMonitor", targets: ["CircleMonitor"]))
targets.append(.executableTarget(name: "CircleMonitor", dependencies: ["CircleMonitorKit"]))
#endif

let package = Package(
    name: "CircleMonitor",
    platforms: [.macOS(.v15)],
    products: products,
    dependencies: [
        .package(path: "../provider"),
        .package(url: "https://github.com/swift-server/swift-service-lifecycle.git", from: "2.0.0"),
        .package(url: "https://github.com/apple/swift-log.git", from: "1.5.0"),
    ],
    targets: targets
)
