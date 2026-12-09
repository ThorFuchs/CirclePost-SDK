#!/usr/bin/env bash
# Generates the circle-mls Swift bindings (UniFFI, library mode) into
# rust/circle-mls/bindings/swift, or with --check verifies that the committed
# bindings match the current Rust interface. Requires a prior `cargo build`.
set -euo pipefail

crate="$(cd "$(dirname "$0")/../rust/circle-mls" && pwd)"
case "$(uname -s)" in
  Darwin) lib="$crate/target/debug/libcircle_mls.dylib" ;;
  *) lib="$crate/target/debug/libcircle_mls.so" ;;
esac
test -f "$lib" || { echo "missing $lib: run cargo build first" >&2; exit 1; }

generate() {
  # uniffi-bindgen reads cargo metadata from the working directory.
  (cd "$crate" && cargo run --quiet --locked --manifest-path "$crate/Cargo.toml" --bin uniffi-bindgen -- \
    generate --no-format --library "$lib" --language swift --out-dir "$1")
}

if [ "${1:-}" = "--check" ]; then
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  generate "$tmp"
  diff -ru "$crate/bindings/swift" "$tmp"
  echo "bindings up to date"
else
  generate "$crate/bindings/swift"
fi
