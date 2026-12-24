#!/usr/bin/env bash
# Writes the symbol graphs of the Swift modules: docs/symbol-graphs.sh DIRECTORY
# DocC makes the reference of them. A Mac also sees the types that exist only
# on Apple systems.
set -euo pipefail
out="$1"
cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cargo build --locked --lib -p circlepost-ffi --manifest-path rust/Cargo.toml
mkdir "$work/link" && cp "${CARGO_TARGET_DIR:-rust/target}/debug/libcirclepost_ffi.a" "$work/link/"
swift package --package-path rust/circlepost-ffi/swift-smoke -Xlinker -L"$work/link" dump-symbol-graph --minimum-access-level public > "$work/log" 2>&1 ||
  { cat "$work/log"; exit 1; }
mkdir -p "$out"
cp "$(sed -n 's/^Files written to //p' "$work/log" | tail -1)"/Circle*.symbols.json "$out/"
