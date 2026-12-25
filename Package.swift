// swift-tools-version: 6.0
import Foundation
import PackageDescription

var products: [Product] = []
var targets: [Target] = []

// CirclePost: the Swift API over the Rust SDK core (circlepost-ffi). One
// module (SDK-D21 §3.7): the committed UniFFI Swift bindings of
// rust/circlepost-ffi (namespaces circlepost_mls and circlepost_ffi, symlinked
// into Sources/CirclePost/FFI) plus the Swift client, formation and session
// layers, over CirclePostFFI.xcframework. On Linux the same sources build and
// test in rust/circlepost-ffi/swift-smoke against the cargo-built library.
//
// The XCFramework comes from (SDK-D23 §2, docs/releasing.md):
// 1. the path in CIRCLEPOST_FFI_PATH, relative to this directory: for work on
//    the SDK, after scripts/build-xcframework.sh;
// 2. the published release below;
// 3. while there is no release: the output of scripts/build-xcframework.sh.
//    Without it the package has no products.
let bridgeRelease: (version: String, checksum: String)? = ("0.1.0", "2637bb89eb340739dff040a67bb51f04da366f84165675faa9d207d31b6cb8e2")

let built = "build/xcframework/CirclePostFFI.xcframework"
var core: Target?
if let path = Context.environment["CIRCLEPOST_FFI_PATH"], !path.isEmpty {
    core = .binaryTarget(name: "CirclePostFFI", path: path)
} else if let release = bridgeRelease {
    core = .binaryTarget(
        name: "CirclePostFFI",
        url: "https://github.com/ThorFuchs/CirclePost-SDK/releases/download/bridge-v\(release.version)/CirclePostFFI.xcframework.zip",
        checksum: release.checksum
    )
} else if FileManager.default.fileExists(atPath: Context.packageDirectory + "/" + built) {
    core = .binaryTarget(name: "CirclePostFFI", path: built)
}
if let core {
    // SDK-D16 owner decision 2: one product CirclePost; the chat libraries
    // stay separate (CirclePostChat, CirclePostChatSQLite).
    products.append(.library(name: "CirclePost", targets: ["CirclePost"]))
    products.append(.library(name: "CirclePostChat", targets: ["CircleChatKit"]))
    products.append(.library(name: "CirclePostChatSQLite", targets: ["CircleChatSQLite"]))
    targets += [
        core,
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
