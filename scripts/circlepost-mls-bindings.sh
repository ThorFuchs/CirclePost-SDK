#!/usr/bin/env bash
# Generates the circlepost-mls UniFFI bindings (library mode) into
# rust/circlepost-mls/bindings/swift and rust/circlepost-mls/bindings/kotlin, or with
# --check verifies that the committed bindings match the current Rust
# interface. Requires a prior `cargo build`.
set -euo pipefail

crate="$(cd "$(dirname "$0")/../rust/circlepost-mls" && pwd)"
target="${CARGO_TARGET_DIR:-$crate/../target}"
case "$(uname -s)" in
  Darwin) lib="$target/debug/libcirclepost_mls.dylib" ;;
  *) lib="$target/debug/libcirclepost_mls.so" ;;
esac
test -f "$lib" || { echo "missing $lib: run cargo build first" >&2; exit 1; }

generate() { # <language> <out-dir>
  # uniffi-bindgen reads cargo metadata (and uniffi.toml) from the working directory.
  (cd "$crate" && cargo run --quiet --locked --manifest-path "$crate/Cargo.toml" --bin uniffi-bindgen -- \
    generate --no-format --library "$lib" --language "$1" --out-dir "$2")
}

if [ "${1:-}" = "--check" ]; then
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  generate swift "$tmp/swift"
  generate kotlin "$tmp/kotlin"
  diff -ru -x "._*" "$crate/bindings/swift" "$tmp/swift"
  diff -ru -x "._*" "$crate/bindings/kotlin" "$tmp/kotlin"
  echo "bindings up to date"
else
  generate swift "$crate/bindings/swift"
  generate kotlin "$crate/bindings/kotlin"
fi
