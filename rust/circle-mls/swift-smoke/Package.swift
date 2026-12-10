// swift-tools-version:6.0
// Linux smoke test of the generated circle-mls Swift bindings. It links the
// static library built by `cargo build` (see README.md); it is not the
// distribution package, which is the XCFramework from build-xcframework.sh.
// CircleSDK and CircleFormation are the package's own sources (symlinked), so
// the provider driver runs end to end against the real core on Linux too.
import PackageDescription

let package = Package(
    name: "CircleMLSSmoke",
    dependencies: [
        .package(url: "https://github.com/apple/swift-crypto.git", "3.0.0" ..< "6.0.0"),
    ],
    targets: [
        .systemLibrary(name: "circle_mlsFFI", path: "Sources/circle_mlsFFI"),
        .target(
            name: "CircleMLS",
            dependencies: ["circle_mlsFFI"],
            path: "Sources/CircleMLS",
            linkerSettings: [.linkedLibrary("circle_mls")]
        ),
        .target(name: "CircleSDK", dependencies: [.product(name: "Crypto", package: "swift-crypto")]),
        .target(name: "CircleFormation", dependencies: ["CircleSDK", "CircleMLS"]),
        .testTarget(name: "CircleMLSSmokeTests", dependencies: ["CircleMLS"]),
        .testTarget(name: "CircleFormationTests", dependencies: ["CircleFormation", "CircleMLS", "CircleSDK"]),
    ]
)
