#!/usr/bin/env bash
# Circle Chat, the iOS demo chat (S13), on a Mac.
#
#   scripts/circle-chat-ios.sh generate          # Xcode project from demo/ios/project.yml
#   scripts/circle-chat-ios.sh build             # build for the iOS simulator
#   scripts/circle-chat-ios.sh run <udid>...     # build, install and launch on simulators
#   scripts/circle-chat-ios.sh uitest <udid-a> <udid-b>
#                                                # two-device UI test: Anna on a, Ben on b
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
  uitest)
    [ $# -eq 3 ] || { echo "usage: $0 uitest <udid-anna> <udid-ben>" >&2; exit 1; }
    generate
    shared="$(mktemp -d)"
    echo "shared: $shared"
    flags=(-project "$project/CircleChat.xcodeproj" -scheme CircleChat -derivedDataPath "$derived")
    xcodebuild build-for-testing "${flags[@]}" -destination "id=$2" -quiet
    xcrun simctl boot "$2" 2>/dev/null || true
    xcrun simctl boot "$3" 2>/dev/null || true
    # xcodebuild hands TEST_RUNNER_* (prefix removed) to the test process.
    export TEST_RUNNER_CIRCLE_CHAT_SHARED="$shared"
    t=CircleChatUITests/TwoDeviceChatUITests
    xcodebuild test-without-building "${flags[@]}" -destination "id=$2" -only-testing:"$t/testAnnaCreatesPairsStartsAndChats" \
      > "$shared/anna.log" 2>&1 &
    anna=$!
    xcodebuild test-without-building "${flags[@]}" -destination "id=$3" -only-testing:"$t/testBenJoinsConsentsAndChats" \
      > "$shared/ben.log" 2>&1 &
    ben=$!
    rc=0
    wait "$anna" || rc=1
    wait "$ben" || rc=1
    for who in anna ben; do
      echo "== $who"; grep -E "Test Case .*(passed|failed)|error:|skipped" "$shared/$who.log" || tail -20 "$shared/$who.log"
    done
    exit "$rc"
    ;;
  *) echo "usage: $0 generate|build|run <udid>...|uitest <a> <b>" >&2; exit 1 ;;
esac
