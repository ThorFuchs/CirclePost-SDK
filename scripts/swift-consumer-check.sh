#!/usr/bin/env bash
# macOS only: a new app package that depends on this one, built and run.
#
#   CIRCLEPOST_FFI_PATH=build/xcframework/CirclePostFFI.xcframework scripts/swift-consumer-check.sh
#   scripts/swift-consumer-check.sh         # with the published XCFramework
#
# With CIRCLEPOST_FFI_PATH the app takes this checkout by path. Without it the
# app loads the package by Git address at the commit that is checked out, as an
# app does with a version, and SwiftPM downloads the published XCFramework.
# The program opens the engine and the message history, so both users of SQLite
# are in one process.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
[ "$(uname -s)" = "Darwin" ] || { echo "swift-consumer-check.sh requires macOS" >&2; exit 1; }
work="$(cd "$(mktemp -d)" && pwd -P)"
trap 'rm -rf "$work"' EXIT

if [ -n "${CIRCLEPOST_FFI_PATH:-}" ]; then
  # SwiftPM names a package at a path after its directory.
  ln -s "$root" "$work/CirclePost-SDK"
  dependency=".package(path: \"$work/CirclePost-SDK\")"
else
  git clone --quiet --bare "$root" "$work/CirclePost-SDK.git"
  dependency=".package(url: \"file://$work/CirclePost-SDK.git\", revision: \"$(git -C "$root" rev-parse HEAD)\")"
fi

mkdir -p "$work/app/Sources/App"
cat >"$work/app/Package.swift" <<SWIFT
// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "App",
    platforms: [.macOS(.v15)],
    dependencies: [$dependency],
    targets: [
        .executableTarget(name: "App", dependencies: [
            .product(name: "CirclePost", package: "CirclePost-SDK"),
            .product(name: "CirclePostChat", package: "CirclePost-SDK"),
            .product(name: "CirclePostChatSQLite", package: "CirclePost-SDK"),
        ]),
    ]
)
SWIFT
cat >"$work/app/Sources/App/main.swift" <<'SWIFT'
import CircleChatKit
import CircleChatSQLite
import CirclePost
import Foundation

let directory = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let engine = try CircleStorage.openEngine(in: directory)
let history = try await SQLiteChatStore.open(path: directory.appendingPathComponent("chat.sqlite").path)
withExtendedLifetime((engine, history)) {
    print("PASS an app with key \(AuthorizationKey.generate().keyID)")
}
SWIFT
swift run --package-path "$work/app" App "$work/data"
