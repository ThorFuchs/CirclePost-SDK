// swift-tools-version:5.9
// Linux smoke test of the generated circle-mls Swift bindings. It links the
// static library built by `cargo build` (see README.md); it is not the
// distribution package, which is the XCFramework from build-xcframework.sh.
import PackageDescription

let package = Package(
    name: "CircleMLSSmoke",
    targets: [
        .systemLibrary(name: "circle_mlsFFI", path: "Sources/circle_mlsFFI"),
        .target(
            name: "CircleMLS",
            dependencies: ["circle_mlsFFI"],
            path: "Sources/CircleMLS",
            linkerSettings: [.linkedLibrary("circle_mls")]
        ),
        .testTarget(name: "CircleMLSSmokeTests", dependencies: ["CircleMLS"]),
    ]
)
