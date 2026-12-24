#!/usr/bin/env bash
# Writes the symbol graphs of the Swift modules: docs/symbol-graphs.sh DIRECTORY
# DocC makes the reference of them. A Mac also sees the types that exist only
# on Apple systems.
set -euo pipefail
shopt -s nullglob
out="$1"
cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cargo build --locked --lib -p circlepost-ffi --manifest-path rust/Cargo.toml
mkdir "$work/link" && cp "${CARGO_TARGET_DIR:-rust/target}/debug/libcirclepost_ffi.a" "$work/link/"
# On a Mac this ends with an error, because it also tries the test bundle, which
# is not a module. What counts is that each module of the SDK has its graph.
swift package --package-path rust/circlepost-ffi/swift-smoke -Xlinker -L"$work/link" dump-symbol-graph --minimum-access-level public > "$work/log" 2>&1 || true
graphs="$(sed -n 's/^Files written to //p' "$work/log" | tail -1)"
for module in CirclePost CircleChatKit CircleChatSQLite; do
  [ -s "$graphs/$module.symbols.json" ] || { cat "$work/log"; echo "no symbol graph of $module" >&2; exit 1; }
done
mkdir -p "$out"
cp "$graphs"/Circle{Post,ChatKit,ChatSQLite}.symbols.json "$graphs"/Circle{Post,ChatKit,ChatSQLite}@*.symbols.json "$out/"
