#!/usr/bin/env bash
# Runs the code that docs/guides shows, against a local Delivery Service:
#   scripts/guide-tests.sh /path/to/CirclePost-Server [swift|kotlin|rust ...]
# Each language gets a fresh service on the loopback interface. Needs cargo and
# Swift, and a JDK 17 or later for Kotlin. Local evidence only.
set -euo pipefail
server="$(cd "${1:?path to a CirclePost-Server checkout}" && pwd)"
shift
languages=("$@")
[ ${#languages[@]} -gt 0 ] || languages=(swift kotlin rust)
root="$(cd "$(dirname "$0")/.." && pwd)"
target="${CARGO_TARGET_DIR:-$root/rust/target}"
scratch="$(mktemp -d)"
provider=""
trap '[ -n "$provider" ] && kill "$provider" 2>/dev/null; rm -rf "$scratch"' EXIT
cd "$root"

swift build --package-path "$server/server" --product circle-provider
provider_bin="$(swift build --package-path "$server/server" --show-bin-path)/circle-provider"
cargo build --locked --lib -p circlepost-ffi --manifest-path rust/Cargo.toml

run_swift() {
  local link="$target/swift-link"
  rm -rf "$link" && mkdir -p "$link" && cp "$target/debug/libcirclepost_ffi.a" "$link/"
  swift test --package-path rust/circlepost-ffi/swift-smoke -Xlinker -L"$link" --filter CircleInteropTests.GuideTests
}
run_kotlin() {
  CIRCLEPOST_FFI_LIB_DIR="$target/debug" kotlin/gradlew --project-dir kotlin --console=plain :circlepost-chat:test --rerun --tests '*.GuideTest' -i
}
run_rust() {
  cargo test --locked --manifest-path rust/Cargo.toml -p circlepost-chat --test guide -- --ignored --nocapture
}

for language in "${languages[@]}"; do
  "$provider_bin" --capabilities "$server/vendor/circlepost-spec/capabilities-core.json" --origin https://delivery.example:8443 \
    --port 0 --dir "$scratch/$language" > "$scratch/$language.requests" 2>&1 &
  provider=$!
  for _ in $(seq 100); do grep -q '"listen"' "$scratch/$language.requests" && break; sleep 0.1; done
  export CIRCLEPOST_S04_ORIGIN=https://delivery.example:8443
  CIRCLEPOST_S04_PORT="$(sed -n 's/.*"listen":"http:[^"]*:\([0-9]*\)".*/\1/p' "$scratch/$language.requests")"
  export CIRCLEPOST_S04_PORT
  "run_$language" > "$scratch/$language.log" 2>&1 || { cat "$scratch/$language.log"; echo "FAIL $language" >&2; exit 1; }
  kill "$provider" && wait "$provider" 2>/dev/null || true
  provider=""
  # A test that was skipped or not found passes as well: the text and the requests show that it ran.
  grep -q 'stored as number 1' "$scratch/$language.log" && grep -q '/leave"' "$scratch/$language.requests" ||
    { cat "$scratch/$language.log"; echo "FAIL $language: the test did not run" >&2; exit 1; }
  echo "PASS guides in $language: $(grep -c '"kind":"request"' "$scratch/$language.requests") requests"
done
