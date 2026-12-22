#!/usr/bin/env bash
# macOS only: the SQLite checks of SDK-D23 §3 on a built XCFramework.
#
#   scripts/apple-sqlite-check.sh           # after scripts/build-xcframework.sh
#
# 1. No slice of the XCFramework defines an SQLite function.
# 2. Prints the SQLite versions of this macOS and of the oldest installed
#    iOS simulator runtime. Fails below 3.43.2, the oldest version the core is
#    tested with (scripts/system-sqlite-test.sh).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
framework="$root/build/xcframework/CirclePostFFI.xcframework"
[ "$(uname -s)" = "Darwin" ] || { echo "apple-sqlite-check.sh requires macOS" >&2; exit 1; }
[ -d "$framework" ] || { echo "run scripts/build-xcframework.sh first" >&2; exit 1; }

libraries="$(find "$framework" -name 'libcirclepost_ffi.a')"
[ -n "$libraries" ] || { echo "no library in $framework" >&2; exit 1; }
for lib in $libraries; do
  symbols="$(mktemp)"
  nm -gU "$lib" >"$symbols" 2>/dev/null || true
  grep -q ' T _uniffi_' "$symbols" || { echo "$lib: symbols cannot be read" >&2; exit 1; }
  if grep -E ' [TDBSC] _sqlite3_' "$symbols"; then
    echo "$lib contains its own SQLite" >&2
    exit 1
  fi
  rm -f "$symbols"
  echo "no SQLite in ${lib#"$framework/"}"
done

work="$(mktemp -d)"
simulator=""
cleanup() {
  [ -z "$simulator" ] || xcrun simctl delete "$simulator" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
cat >"$work/version.c" <<'C'
#include <sqlite3.h>
#include <stdio.h>
int main(void) {
    printf("%s\n", sqlite3_libversion());
    return sqlite3_libversion_number() >= 3043002 ? 0 : 1;
}
C

xcrun -sdk macosx clang "$work/version.c" -lsqlite3 -o "$work/version-macos"
echo "macOS $(sw_vers -productVersion): SQLite $("$work/version-macos")"

runtime="$(xcrun simctl list runtimes available | sed -n 's/^iOS \([0-9.]*\) .* - \(com\.apple\.CoreSimulator\.SimRuntime\.iOS-[0-9-]*\).*/\1 \2/p' | sort -V | head -1)"
[ -n "$runtime" ] || { echo "no iOS simulator runtime installed" >&2; exit 1; }
xcrun -sdk iphonesimulator clang -target "$(uname -m)-apple-ios18.0-simulator" "$work/version.c" -lsqlite3 -o "$work/version-ios"
device="$(xcrun simctl list devicetypes | sed -n 's/^iPhone 16 (\(.*\))$/\1/p')"
simulator="$(xcrun simctl create circlepost-sqlite-check "$device" "${runtime#* }")"
xcrun simctl boot "$simulator"
xcrun simctl bootstatus "$simulator" >/dev/null
echo "iOS ${runtime%% *} simulator: SQLite $(xcrun simctl spawn "$simulator" "$work/version-ios")"
