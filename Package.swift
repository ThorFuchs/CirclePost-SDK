// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "CircleSDK",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [
        .library(name: "CircleSDK", targets: ["CircleSDK"]),
    ],
    dependencies: [
        // On Apple platforms `Crypto` re-exports CryptoKit; on Linux it uses BoringSSL.
        .package(url: "https://github.com/apple/swift-crypto.git", "3.0.0" ..< "6.0.0"),
    ],
    targets: [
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
)
