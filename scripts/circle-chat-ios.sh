#!/usr/bin/env bash
# Circle Chat, the iOS demo chat (S13), on a Mac.
#
#   scripts/circle-chat-ios.sh generate          # Xcode project from demo/ios/project.yml
#   scripts/circle-chat-ios.sh build             # build for the iOS simulator
#   scripts/circle-chat-ios.sh run <udid>...     # build, install and launch on simulators
#   scripts/circle-chat-ios.sh uitest <udid-a> <udid-b>
#                                                # two-device UI test: Anna on a, Ben on b,
#                                                # paired by QR, by code, and by
#                                                # code over the local network alone
#                                                # (CIRCLE_CHAT_FLOWS="qr code lan");
#                                                # CIRCLE_CHAT_TIMEOUT is the wait for one
#                                                # step in seconds (120)
#
# Needs XcodeGen and the XCFramework (scripts/build-xcframework.sh). Derived
# data lives on the system volume: codesign rejects bundles on exFAT/FAT.
# The app talks to a local provider on 127.0.0.1 (default port 8787, as the
# Circle Monitor runs it); for `run`, start one first. `uitest` starts the
# Node harness of CirclePost-Cloudflare on 8787 itself (CIRCLE_CHAT_CLOUDFLARE, default
# ../CirclePost-Cloudflare) and prints the requests it answered.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
project="$root/demo/ios"
derived="${CIRCLE_CHAT_DERIVED_DATA:-${TMPDIR:-/tmp}/circle-chat-derived}"
[ -d "$root/build/xcframework/CirclePostFFI.xcframework" ] || { echo "build the XCFramework first (scripts/build-xcframework.sh)" >&2; exit 1; }
# This checkout with its own core, not with the published one (Package.swift).
export CIRCLEPOST_FFI_PATH=build/xcframework/CirclePostFFI.xcframework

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
    # Without a template, mktemp on a Mac does not look at TMPDIR.
    shared="$(mktemp -d "${TMPDIR:-/tmp}/circle-chat.XXXXXX")"
    echo "shared: $shared"
    cda="${CIRCLE_CHAT_CLOUDFLARE:-$root/../CirclePost-Cloudflare}"
    stage="$("$cda/local-provider/stage.sh")"
    mkdir -p "$shared/provider"
    # Node 26 strips types by default and no longer knows the flag.
    node_flags=(--no-warnings)
    if node --experimental-transform-types -e "" 2>/dev/null; then node_flags+=(--experimental-transform-types); fi
    node "${node_flags[@]}" "$stage/local-provider/server.mjs" \
      --origin https://delivery.example:8443 --port 8787 --dir "$shared/provider" > "$shared/provider.log" 2>&1 &
    provider=$!
    trap 'kill "$provider" 2>/dev/null; rm -rf "$stage"' EXIT
    for _ in $(seq 50); do grep -q '"listen"' "$shared/provider.log" && break; sleep 0.2; done
    grep -q '"listen"' "$shared/provider.log" || { cat "$shared/provider.log" >&2; exit 1; }
    echo "local provider (node): CirclePost-Cloudflare $(git -C "$cda" rev-parse --short HEAD)"
    flags=(-project "$project/CircleChat.xcodeproj" -scheme CircleChat -derivedDataPath "$derived")
    xcodebuild build-for-testing "${flags[@]}" -destination "id=$2" -quiet
    xcrun simctl boot "$2" 2>/dev/null || true
    xcrun simctl boot "$3" 2>/dev/null || true
    t=CircleChatUITests/TwoDeviceChatUITests
    rc=0
    for flow in ${CIRCLE_CHAT_FLOWS:-qr code lan}; do
      export TEST_RUNNER_CIRCLE_CHAT_LAN_ONLY=0
      case "$flow" in
        qr) anna_test=testAnnaCreatesPairsStartsAndChats; ben_test=testBenJoinsConsentsAndChats ;;
        code) anna_test=testAnnaPairsByCodeStartsAndChats; ben_test=testBenJoinsByCodeConsentsAndChats ;;
        lan) anna_test=testAnnaPairsByCodeStartsAndChats; ben_test=testBenJoinsByCodeConsentsAndChats; TEST_RUNNER_CIRCLE_CHAT_LAN_ONLY=1 ;;
        *) echo "unknown flow $flow (qr, code, lan)" >&2; exit 1 ;;
      esac
      dir="$shared/$flow"
      mkdir -p "$dir"
      # xcodebuild hands TEST_RUNNER_* (prefix removed) to the test process.
      export TEST_RUNNER_CIRCLE_CHAT_SHARED="$dir"
      export TEST_RUNNER_CIRCLE_CHAT_TIMEOUT="${CIRCLE_CHAT_TIMEOUT:-120}"
      xcodebuild test-without-building "${flags[@]}" -destination "id=$2" -only-testing:"$t/$anna_test" \
        -resultBundlePath "$dir/anna.xcresult" > "$dir/anna.log" 2>&1 &
      anna=$!
      xcodebuild test-without-building "${flags[@]}" -destination "id=$3" -only-testing:"$t/$ben_test" \
        -resultBundlePath "$dir/ben.xcresult" > "$dir/ben.log" 2>&1 &
      ben=$!
      wait "$anna" || rc=1
      wait "$ben" || rc=1
      for who in anna ben; do
        echo "== $flow: $who"; grep -E "Test Case .*(passed|failed)|error:|skipped" "$dir/$who.log" || tail -20 "$dir/$who.log"
      done
    done
    echo "== provider-observed requests (count, status, method, target shape, code)"
    grep '"kind":"request"' "$shared/provider.log" | python3 -c '
import json, re, sys, collections
rows = collections.Counter()
for line in sys.stdin:
    r = json.loads(line)
    t = re.sub(r"[A-Za-z0-9_-]{22}", "{id}", r["target"]); t = re.sub(r"=[0-9]+", "=N", t)
    rows[(r["status"], r["method"], t, r.get("code", ""))] += 1
for (status, method, target, code), n in sorted(rows.items(), key=lambda x: (x[0][2], x[0][0])):
    print(f"{n:4}  {status} {method} {target} {code}".rstrip())
print("total", sum(rows.values()))'
    exit "$rc"
    ;;
  *) echo "usage: $0 generate|build|run <udid>...|uitest <a> <b>" >&2; exit 1 ;;
esac
