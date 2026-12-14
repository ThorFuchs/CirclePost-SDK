#!/usr/bin/env bash
# Generates the UniFFI bindings of libcirclepost_ffi (library mode, both
# namespaces: circlepost_mls and circlepost_ffi) into
# rust/circlepost-ffi/bindings/swift and rust/circlepost-ffi/bindings/kotlin,
# or with --check verifies that the committed bindings match the current Rust
# interface. Requires a prior `cargo build`.
#
# Swift: both namespaces use one C module, circlepost_ffiFFI. UniFFI writes
# one module map per namespace; this script replaces them with one module
# map over both headers (circlepost_ffiFFI.modulemap).
set -euo pipefail

crate="$(cd "$(dirname "$0")/../rust/circlepost-ffi" && pwd)"
target="${CARGO_TARGET_DIR:-$crate/../target}"
case "$(uname -s)" in
  Darwin) lib="$target/debug/libcirclepost_ffi.dylib" ;;
  *) lib="$target/debug/libcirclepost_ffi.so" ;;
esac
test -f "$lib" || { echo "missing $lib: run cargo build first" >&2; exit 1; }

generate() { # <language> <out-dir>
  # uniffi-bindgen reads cargo metadata (and each crate's uniffi.toml) from the working directory.
  (cd "$crate" && cargo run --quiet --locked --manifest-path "$crate/Cargo.toml" --bin uniffi-bindgen -- \
    generate --no-format --library "$lib" --language "$1" --out-dir "$2")
}

swift() { # <out-dir>
  generate swift "$1"
  rm -f "$1"/*.modulemap
  {
    echo "module circlepost_ffiFFI {"
    for h in "$1"/*FFI.h; do echo "    header \"$(basename "$h")\""; done
    printf '    export *\n    use "Darwin"\n    use "_Builtin_stdbool"\n    use "_Builtin_stdint"\n}\n'
  } > "$1/circlepost_ffiFFI.modulemap"
}

if [ "${1:-}" = "--check" ]; then
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  swift "$tmp/swift"
  generate kotlin "$tmp/kotlin"
  diff -ru -x "._*" "$crate/bindings/swift" "$tmp/swift"
  diff -ru -x "._*" "$crate/bindings/kotlin" "$tmp/kotlin"
  echo "bindings up to date"
else
  rm -rf "$crate/bindings/swift" "$crate/bindings/kotlin"
  swift "$crate/bindings/swift"
  generate kotlin "$crate/bindings/kotlin"
fi
