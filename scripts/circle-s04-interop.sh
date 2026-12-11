#!/usr/bin/env bash
# S04/S05: runs the interop tests (swift-smoke CircleInteropTests) against the
# local reference provider harness of a Circle-Delivery-API checkout
# (providers/cloudflare/research/s04-local-provider). Every test gets a fresh
# harness (own storage directory, own test clock, loopback control listener),
# because the harness clock only moves forward. Needs Node 22.5+ (built-in
# SQLite), npm, cargo and Swift. Usage:
#   scripts/circle-s04-interop.sh /path/to/Circle-Delivery-API [filter ...]
# A filter selects tests by substring of "Class/testMethod" (default: all).
# With CIRCLE_INTEROP_DESTINATION set to an xcodebuild destination (macOS
# only, e.g. 'platform=iOS Simulator,id=<UDID>'), the root package's tests run
# there through xcodebuild against the XCFramework (build it first); the
# harness values reach the test process as TEST_RUNNER_ variables. A
# simulator shares the Mac's loopback interface.
# With CIRCLE_INTEROP_PROVIDER=swift the tests run against the Swift local
# provider of this repository (provider/, circle-provider) instead of the
# Node harness; it reads the capabilities fixture of the same checkout.
# With CIRCLE_INTEROP_PROVIDER=monitor (macOS only) every test gets a fresh
# Circle Monitor app process (monitor/), whose in-app provider prints the
# same start and request lines (--log-requests).
# With CIRCLE_INTEROP_CLIENT=kotlin the Kotlin interop tests (kotlin/,
# circle-core, tag "interop") run instead of the Swift ones, against the same
# provider choice; they need a JDK 17+ and load libcircle_mls through JNA.
# Local interop evidence only; no conformance claim, nothing is deployed.
set -euo pipefail
cda="$(cd "${1:?path to a Circle-Delivery-API checkout}" && pwd)"
shift
filters=("$@")
root="$(cd "$(dirname "$0")/.." && pwd)"
origin="https://provider.example:8443"
kind="${CIRCLE_INTEROP_PROVIDER:-node}"
scratch="$(mktemp -d)"
stage=""
provider=""
trap '[ -n "$provider" ] && kill "$provider" 2>/dev/null; rm -rf "$stage" "$scratch"' EXIT
case "$kind" in
  node)
    stage="$("$cda/providers/cloudflare/research/s04-local-provider/stage.sh")"
    start_provider() { exec node --no-warnings "$stage/providers/cloudflare/research/s04-local-provider/server.mjs" \
      --origin "$origin" --port 0 --control-port 0 --dir "$1"; } ;;
  swift)
    pflags=(--package-path "$root/provider" --product circle-provider)
    [ "$(uname -s)" = "Darwin" ] && pflags+=(--scratch-path "$scratch/provider-build")
    swift build "${pflags[@]}"
    provider_bin="$(swift build "${pflags[@]}" --show-bin-path)/circle-provider"
    start_provider() { exec "$provider_bin" --capabilities "$cda/protocol/fixtures/capabilities-core.json" \
      --origin "$origin" --port 0 --control-port 0 --dir "$1"; } ;;
  monitor)
    [ "$(uname -s)" = "Darwin" ] || { echo "CIRCLE_INTEROP_PROVIDER=monitor needs macOS" >&2; exit 1; }
    mflags=(--package-path "$root/monitor" --product CircleMonitor --scratch-path "$scratch/monitor-build")
    swift build "${mflags[@]}"
    monitor_bin="$(swift build "${mflags[@]}" --show-bin-path)/CircleMonitor"
    start_provider() { exec "$monitor_bin" --start --log-requests --origin "$origin" --port 0 --control-port 0 \
      --dir "$1"; } ;;
  *) echo "CIRCLE_INTEROP_PROVIDER must be node, swift or monitor" >&2; exit 1 ;;
esac
echo "local provider ($kind): $origin, CDA $(git -C "$cda" rev-parse --short HEAD)"

client="${CIRCLE_INTEROP_CLIENT:-swift}"
list_tests() {
  case "$client" in
    swift) awk '/^final class [A-Za-z]+: XCTestCase/ {c=$3; sub(":","",c)} /func test[A-Za-z0-9]+\(/ {m=$0; sub(/.*func /,"",m); sub(/\(.*/,"",m); print c "/" m}' \
      "$root"/rust/circle-mls/swift-smoke/Tests/CircleInteropTests/*.swift ;;
    kotlin) awk '/^class [A-Za-z]+InteropTest/ {c=$2; sub(/[ {].*/,"",c)} /@Test/ {t=1; next} t && /fun [A-Za-z0-9]+\(/ {m=$0; sub(/.*fun /,"",m); sub(/\(.*/,"",m); print c "/" m; t=0}' \
      "$root"/kotlin/circle-core/src/test/kotlin/org/circle/core/interop/*.kt ;;
    *) echo "CIRCLE_INTEROP_CLIENT must be swift or kotlin" >&2; exit 1 ;;
  esac
}

# Interop tests by source: "Class/testMethod".
tests=()
while IFS= read -r t; do
  [ -n "$t" ] || continue
  if [ ${#filters[@]} -eq 0 ]; then tests+=("$t"); continue; fi
  for f in "${filters[@]}"; do case "$t" in *"$f"*) tests+=("$t"); break ;; esac; done
done < <(list_tests | sort)
[ ${#tests[@]} -gt 0 ] || { echo "no interop test selected" >&2; exit 1; }

destination="${CIRCLE_INTEROP_DESTINATION:-}"
if [ "$client" = "kotlin" ]; then
  [ -z "$destination" ] || { echo "CIRCLE_INTEROP_DESTINATION is for the Swift client" >&2; exit 1; }
  crate="$root/rust/circle-mls"
  cargo build --locked --lib --manifest-path "$crate/Cargo.toml"
  export CIRCLE_MLS_LIB_DIR="${CARGO_TARGET_DIR:-$crate/target}/debug"
  gradle=("$root/kotlin/gradlew" --project-dir "$root/kotlin" --console=plain)
  "${gradle[@]}" -q :circle-core:testClasses
  # Prints one PASSED/SKIPPED/FAILED line per test; a skipped test fails the run.
  run_test() {
    local out
    out="$("${gradle[@]}" :circle-core:interopTest --tests "org.circle.core.interop.${1//\//.}" 2>&1)" || { echo "$out"; return 1; }
    local results
    results="$(grep -E "^[A-Za-z]+InteropTest > .* (PASSED|SKIPPED|FAILED)$" <<<"$out" || true)"
    echo "$results"
    grep -q " PASSED$" <<<"$results" && ! grep -qE " (SKIPPED|FAILED)$" <<<"$results"
  }
elif [ -n "$destination" ]; then
  [ "$(uname -s)" = "Darwin" ] || { echo "CIRCLE_INTEROP_DESTINATION needs macOS" >&2; exit 1; }
  cd "$root"
  xcflags=(-scheme CircleSDK-Package -destination "$destination" -derivedDataPath "$scratch/dd")
  xcodebuild build-for-testing "${xcflags[@]}" -quiet
  # xcodebuild hands its own TEST_RUNNER_* environment (prefix removed) to the
  # test process; as build-setting arguments they would not arrive.
  run_test() { TEST_RUNNER_CDA_S04_PORT="$CDA_S04_PORT" TEST_RUNNER_CDA_S04_ORIGIN="$CDA_S04_ORIGIN" \
    TEST_RUNNER_CDA_S04_CONTROL="$CDA_S04_CONTROL" \
    xcodebuild test-without-building "${xcflags[@]}" -only-testing:"CircleInteropTests/$1"; }
else
  crate="$root/rust/circle-mls"
  cargo build --locked --lib --manifest-path "$crate/Cargo.toml"
  target="${CARGO_TARGET_DIR:-$crate/target}"
  link="$target/swift-link"
  rm -rf "$link" && mkdir -p "$link"
  cp "$target/debug/libcircle_mls.a" "$link/"
  cd "$crate/swift-smoke"
  swiftflags=(-Xlinker -L"$link")
  # codesign rejects test bundles on exFAT/FAT volumes: build on the system volume.
  [ "$(uname -s)" = "Darwin" ] && swiftflags+=(--scratch-path "$scratch/build")
  swift build --build-tests "${swiftflags[@]}"
  run_test() { swift test --skip-build "${swiftflags[@]}" --filter "CircleInteropTests.$1\$"; }
fi

status=0
all="$scratch/all-requests.log"
: > "$all"
for test in "${tests[@]}"; do
  class="${test//\//.}"
  log="$scratch/$class.log"
  start_provider "$scratch/$class-data" > "$log" 2>&1 &
  provider=$!
  for _ in $(seq 1 50); do grep -q '"listen"' "$log" 2>/dev/null && break; sleep 0.2; done
  line="$(grep '"kind":"cda-s04-local-provider"' "$log" | head -1)"
  [ -n "$line" ] || { echo "$class: the harness did not start within 10 s (log follows)" >&2; cat "$log" >&2; exit 1; }
  export CDA_S04_ORIGIN="$origin"
  CDA_S04_PORT="$(node -e 'console.log(new URL(JSON.parse(process.argv[1]).listen).port)' "$line")"
  CDA_S04_CONTROL="$(node -e 'console.log(JSON.parse(process.argv[1]).control)' "$line")"
  export CDA_S04_PORT CDA_S04_CONTROL
  echo "== $class: harness on 127.0.0.1:$CDA_S04_PORT, control $CDA_S04_CONTROL"
  run_test "$test" || status=$?
  kill "$provider" 2>/dev/null || true
  wait "$provider" 2>/dev/null || true
  provider=""
  n="$(grep -c '"kind":"request"' "$log" || true)"
  [ "$n" -gt 0 ] || { echo "$class: no request reached the provider"; status=1; }
  grep '"kind":"request"' "$log" >> "$all" || true
  grep '"kind":"control"' "$log" | sed "s/^/$class control: /" || true
done

# Provider-side observation: every request the harnesses answered.
echo "provider observed (count status method route [code]):"
node -e '
  const lines=require("fs").readFileSync(process.argv[1],"utf8").trim().split("\n").filter(Boolean).map(JSON.parse);
  const key=r=>r.status+" "+r.method+" "+r.target.replace(/[A-Za-z0-9_-]{21}[AQgw]/g,"{id}").replace(/=\d+/g,"=N")+(r.code?" "+r.code:"");
  const counts={};for(const r of lines)counts[key(r)]=(counts[key(r)]||0)+1;
  for(const [k,n] of Object.entries(counts).sort())console.log(String(n).padStart(4)+"  "+k);
  console.log("total "+lines.length);' "$all"
exit $status
