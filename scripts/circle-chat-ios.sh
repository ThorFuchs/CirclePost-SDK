#!/usr/bin/env bash
# Circle Chat, the iOS demo chat (S13), on a Mac.
#
#   scripts/circle-chat-ios.sh generate          # Xcode project from demo/ios/project.yml
#   scripts/circle-chat-ios.sh build             # build for the iOS simulator
#   scripts/circle-chat-ios.sh run <udid>...     # build, install and launch on simulators
#
# Needs XcodeGen and the XCFramework (scripts/build-xcframework.sh). Derived
# data lives on the system volume: codesign rejects bundles on exFAT/FAT.
# The app talks to a local provider on 127.0.0.1 (default port 8787, as the
# Circle Monitor runs it); start that first.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
project="$root/demo/ios"
derived="${CIRCLE_CHAT_DERIVED_DATA:-${TMPDIR:-/tmp}/circle-chat-derived}"
[ -d "$root/build/xcframework/CircleMLSFFI.xcframework" ] || { echo "build the XCFramework first (scripts/build-xcframework.sh)" >&2; exit 1; }

generate() { (cd "$project" && xcodegen generate --quiet); }
build() {
  generate
  xcodebuild build -project "$project/CircleChat.xcodeproj" -scheme CircleChat \
    -destination "generic/platform=iOS Simulator" -derivedDataPath "$derived" -quiet
}
app="$derived/Build/Products/Debug-iphonesimulator/CircleChat.app"

case "${1:-build}" in
  generate) generate ;;
  build) build; echo "$app" ;;
  run)
    shift
    [ $# -gt 0 ] || { echo "usage: $0 run <simulator-udid>..." >&2; exit 1; }
    build
    for udid in "$@"; do
      xcrun simctl boot "$udid" 2>/dev/null || true
      xcrun simctl install "$udid" "$app"
      xcrun simctl launch "$udid" org.circle.demo.chat
    done
    ;;
  *) echo "usage: $0 generate|build|run <udid>..." >&2; exit 1 ;;
esac
