#!/usr/bin/env bash
# S04/S05: runs the interop tests (swift-smoke CircleInteropTests) against a
# local Delivery Service. Every test gets a fresh service (own storage
# directory, own test clock, loopback control listener), because the test
# clock only moves forward. Usage:
#   scripts/circle-s04-interop.sh /path/to/delivery-service-checkout [filter ...]
# The checkout is CirclePost-Cloudflare for the Node harness (default,
# local-provider/; needs Node 22.5+ and npm) or CirclePost-Server for
# CIRCLE_INTEROP_PROVIDER=swift (server/, circle-provider) and
# CIRCLE_INTEROP_PROVIDER=monitor (macOS only, monitor/: a fresh Circle Monitor
# app process per test, whose in-app server prints the same start and request
# lines, --log-requests). cargo is always needed, Swift for the Swift
# client.
# A filter selects tests by substring of "Class/testMethod" (default: all).
# With CIRCLE_INTEROP_DESTINATION set to an xcodebuild destination (macOS
# only, e.g. 'platform=iOS Simulator,id=<UDID>'), the root package's tests run
# there through xcodebuild against the XCFramework (build it first); the
# service values reach the test process as TEST_RUNNER_ variables. A
# simulator shares the Mac's loopback interface.
# With CIRCLE_INTEROP_CLIENT=kotlin the Kotlin interop tests (kotlin/,
# circlepost, tag "interop") run instead of the Swift ones, against the same
# service choice; they need a JDK 17+ and load libcirclepost_ffi through JNA.
# With CIRCLE_INTEROP_CLIENT=rust the tests of rust/circlepost/tests/interop.rs
# run ("interop/test_function"); they need only cargo.
# With CIRCLE_INTEROP_CLIENT=cli several terminals run circlepost-cli: the
# ignored tests of rust/circlepost-cli/tests/cli.rs ("cli/test_function").
# With CIRCLE_INTEROP_ADMISSION=provision (or provision,activation; Swift
# provider only) the provider runs the candidate CP-CA-001 client admission
# profile with a fresh RSA 2048 issuer key (openssl) and one enrollment token,
# and only the admission interop tests run (CSDK-CA-001, PROPOSED). Without
# it those tests are left out.
# Local interop evidence only; no conformance claim, nothing is deployed.
set -euo pipefail
ds="$(cd "${1:?path to a CirclePost-Cloudflare or CirclePost-Server checkout}" && pwd)"
shift
filters=("$@")
root="$(cd "$(dirname "$0")/.." && pwd)"
origin="https://delivery.example:8443"
kind="${CIRCLE_INTEROP_PROVIDER:-node}"
scratch="$(mktemp -d)"
stage=""
provider=""
trap '[ -n "$provider" ] && kill "$provider" 2>/dev/null; rm -rf "$stage" "$scratch"' EXIT
admission="${CIRCLE_INTEROP_ADMISSION:-}"
provider_args=()
if [ -n "$admission" ]; then
  case "$admission" in
    provision) required='["provision"]' ;;
    provision,activation) required='["provision","activation"]' ;;
    *) echo "CIRCLE_INTEROP_ADMISSION must be provision or provision,activation" >&2; exit 1 ;;
  esac
  mkdir -p "$scratch/admission"
  openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$scratch/admission/issuer.pem" 2>/dev/null
  chmod 600 "$scratch/admission/issuer.pem"
  b64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }
  head -c 32 /dev/urandom > "$scratch/admission/enrollment.bin"
  CIRCLEPOST_S04_ENROLLMENT="$(b64url < "$scratch/admission/enrollment.bin")"
  enrollment_hash="$(openssl dgst -sha256 -binary "$scratch/admission/enrollment.bin" | b64url)"
  cat > "$scratch/admission/config.json" <<JSON
{"required":$required,"attesters":["enrollment-token"],
 "issuerKeys":[{"privateKey":"issuer.pem","notAfter":4102444800}],
 "issuance":{"maxTokensPerRequest":3,"tokensPerCredentialPerDay":50,"requestsPerMinute":10},
 "newCirclesPerHour":10,
 "enrollmentTokens":[{"sha256":"$enrollment_hash"}]}
JSON
  export CIRCLEPOST_S04_ENROLLMENT
  provider_args=(--admission "$scratch/admission/config.json")
fi
case "$kind" in
  node)
    [ -x "$ds/local-provider/stage.sh" ] || { echo "node needs a CirclePost-Cloudflare checkout" >&2; exit 1; }
    stage="$("$ds/local-provider/stage.sh")"
    # Node 26 no longer knows this flag and refuses to start with it.
    node_flags=(--no-warnings)
    node --experimental-transform-types -e '' 2>/dev/null && node_flags+=(--experimental-transform-types)
    start_provider() { exec node "${node_flags[@]}" "$stage/local-provider/server.mjs" \
      --origin "$origin" --port 0 --control-port 0 --dir "$1" ${provider_args[@]+"${provider_args[@]}"}; } ;;
  swift)
    [ -d "$ds/server" ] || { echo "swift needs a CirclePost-Server checkout" >&2; exit 1; }
    pflags=(--package-path "$ds/server" --product circle-provider)
    [ "$(uname -s)" = "Darwin" ] && pflags+=(--scratch-path "$scratch/provider-build")
    swift build "${pflags[@]}"
    provider_bin="$(swift build "${pflags[@]}" --show-bin-path)/circle-provider"
    capabilities="$(ls "$ds"/vendor/*/capabilities-core.json | head -1)"
    start_provider() { exec "$provider_bin" --capabilities "$capabilities" \
      --origin "$origin" --port 0 --control-port 0 --dir "$1" ${provider_args[@]+"${provider_args[@]}"}; } ;;
  monitor)
    [ "$(uname -s)" = "Darwin" ] || { echo "CIRCLE_INTEROP_PROVIDER=monitor needs macOS" >&2; exit 1; }
    [ -d "$ds/monitor" ] || { echo "monitor needs a CirclePost-Server checkout" >&2; exit 1; }
    mflags=(--package-path "$ds/monitor" --product CircleMonitor --scratch-path "$scratch/monitor-build")
    swift build "${mflags[@]}"
    monitor_bin="$(swift build "${mflags[@]}" --show-bin-path)/CircleMonitor"
    start_provider() { exec "$monitor_bin" --start --log-requests --origin "$origin" --port 0 --control-port 0 \
      --dir "$1"; } ;;
  *) echo "CIRCLE_INTEROP_PROVIDER must be node, swift or monitor" >&2; exit 1 ;;
esac
if [ -n "$admission" ] && [ "$kind" = "monitor" ]; then echo "the monitor takes no admission configuration" >&2; exit 1; fi
echo "local Delivery Service ($kind): $origin, $(basename "$ds") $(git -C "$ds" rev-parse --short HEAD)"

client="${CIRCLE_INTEROP_CLIENT:-swift}"
list_tests() {
  case "$client" in
    swift) awk '/^final class [A-Za-z]+: XCTestCase/ {c=$3; sub(":","",c)} /func test[A-Za-z0-9]+\(/ {m=$0; sub(/.*func /,"",m); sub(/\(.*/,"",m); print c "/" m}' \
      "$root"/rust/circlepost-ffi/swift-smoke/Tests/CircleInteropTests/*.swift ;;
    kotlin) awk '/^class [A-Za-z]+InteropTest/ {c=$2; sub(/[ {].*/,"",c)} /@Test/ {t=1; next} t && /fun [A-Za-z0-9]+\(/ {m=$0; sub(/.*fun /,"",m); sub(/\(.*/,"",m); print c "/" m; t=0}' \
      "$root"/kotlin/circlepost/src/test/kotlin/org/circlepost/interop/*.kt ;;
    rust) sed -n 's|^async fn \([a-z0-9_]*\)() {$|interop/\1|p' "$root/rust/circlepost/tests/interop.rs" ;;
    cli) sed -n '/^#\[ignore/{n;s|^fn \([a-z0-9_]*\)() {$|cli/\1|p;}' "$root/rust/circlepost-cli/tests/cli.rs" ;;
    *) echo "CIRCLE_INTEROP_CLIENT must be swift, kotlin, rust or cli" >&2; exit 1 ;;
  esac
}

# Interop tests by source: "Class/testMethod".
tests=()
while IFS= read -r t; do
  [ -n "$t" ] || continue
  # The admission tests need an admission provider, and the others need one without.
  case "$t" in AdmissionInteropTest*/* | interop/admission_* | cli/admission_*) [ -n "$admission" ] || continue ;; *) [ -z "$admission" ] || continue ;; esac
  if [ ${#filters[@]} -eq 0 ]; then tests+=("$t"); continue; fi
  for f in "${filters[@]}"; do case "$t" in *"$f"*) tests+=("$t"); break ;; esac; done
done < <(list_tests | sort)
[ ${#tests[@]} -gt 0 ] || { echo "no interop test selected" >&2; exit 1; }

destination="${CIRCLE_INTEROP_DESTINATION:-}"
if [ "$client" = "kotlin" ]; then
  [ -z "$destination" ] || { echo "CIRCLE_INTEROP_DESTINATION is for the Swift client" >&2; exit 1; }
  crate="$root/rust/circlepost-ffi"
  cargo build --locked --lib --manifest-path "$crate/Cargo.toml"
  export CIRCLEPOST_FFI_LIB_DIR="${CARGO_TARGET_DIR:-$crate/../target}/debug"
  gradle=("$root/kotlin/gradlew" --project-dir "$root/kotlin" --console=plain)
  "${gradle[@]}" -q :circlepost:testClasses
  # Prints one PASSED/SKIPPED/FAILED line per test; a skipped test fails the run.
  run_test() {
    local out
    out="$("${gradle[@]}" :circlepost:interopTest --tests "org.circlepost.interop.${1//\//.}" 2>&1)" || { echo "$out"; return 1; }
    local results
    results="$(grep -E "^[A-Za-z]+InteropTest > .* (PASSED|SKIPPED|FAILED)$" <<<"$out" || true)"
    echo "$results"
    grep -q " PASSED$" <<<"$results" && ! grep -qE " (SKIPPED|FAILED)$" <<<"$results"
  }
elif [ "$client" = "rust" ] || [ "$client" = "cli" ]; then
  [ -z "$destination" ] || { echo "CIRCLE_INTEROP_DESTINATION is for the Swift client" >&2; exit 1; }
  package=circlepost target=interop
  [ "$client" = "rust" ] || { package=circlepost-cli target=cli; }
  rust=(cargo test --locked --manifest-path "$root/rust/Cargo.toml" -p "$package" --test "$target")
  "${rust[@]}" --no-run
  # --exact with a name that does not exist passes with 0 tests.
  run_test() {
    local out
    out="$("${rust[@]}" -- --ignored --exact "${1#*/}" 2>&1)" || { echo "$out"; return 1; }
    grep -E "^test .* ok$" <<<"$out"
  }
elif [ -n "$destination" ]; then
  [ "$(uname -s)" = "Darwin" ] || { echo "CIRCLE_INTEROP_DESTINATION needs macOS" >&2; exit 1; }
  cd "$root"
  xcflags=(-scheme CirclePost-Package -destination "$destination" -derivedDataPath "$scratch/dd")
  xcodebuild build-for-testing "${xcflags[@]}" -quiet
  # xcodebuild hands its own TEST_RUNNER_* environment (prefix removed) to the
  # test process; as build-setting arguments they would not arrive.
  run_test() { TEST_RUNNER_CIRCLEPOST_S04_PORT="$CIRCLEPOST_S04_PORT" TEST_RUNNER_CIRCLEPOST_S04_ORIGIN="$CIRCLEPOST_S04_ORIGIN" \
    TEST_RUNNER_CIRCLEPOST_S04_CONTROL="$CIRCLEPOST_S04_CONTROL" \
    xcodebuild test-without-building "${xcflags[@]}" -only-testing:"CircleInteropTests/$1"; }
else
  crate="$root/rust/circlepost-ffi"
  cargo build --locked --lib --manifest-path "$crate/Cargo.toml"
  target="${CARGO_TARGET_DIR:-$crate/../target}"
  link="$target/swift-link"
  rm -rf "$link" && mkdir -p "$link"
  cp "$target/debug/libcirclepost_ffi.a" "$link/"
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
  line="$(grep '"kind":"circlepost-s04-local-provider"' "$log" | head -1)"
  [ -n "$line" ] || { echo "$class: the harness did not start within 10 s (log follows)" >&2; cat "$log" >&2; exit 1; }
  export CIRCLEPOST_S04_ORIGIN="$origin"
  CIRCLEPOST_S04_PORT="$(node -e 'console.log(new URL(JSON.parse(process.argv[1]).listen).port)' "$line")"
  CIRCLEPOST_S04_CONTROL="$(node -e 'console.log(JSON.parse(process.argv[1]).control)' "$line")"
  export CIRCLEPOST_S04_PORT CIRCLEPOST_S04_CONTROL
  echo "== $class: harness on 127.0.0.1:$CIRCLEPOST_S04_PORT, control $CIRCLEPOST_S04_CONTROL"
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
