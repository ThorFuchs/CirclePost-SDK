#!/usr/bin/env bash
# S04: runs the two-endpoint interop tests (swift-smoke CircleInteropTests)
# against the local reference provider harness of a Circle-Delivery-API
# checkout (providers/cloudflare/research/s04-local-provider). Needs Node 22.5+
# (built-in SQLite), npm, cargo and Swift. Usage:
#   scripts/circle-s04-interop.sh /path/to/Circle-Delivery-API
# Local interop evidence only; no conformance claim, nothing is deployed.
set -euo pipefail
cda="$(cd "${1:?path to a Circle-Delivery-API checkout}" && pwd)"
root="$(cd "$(dirname "$0")/.." && pwd)"
origin="https://provider.example:8443"
stage="$("$cda/providers/cloudflare/research/s04-local-provider/stage.sh")"
log="$stage/provider.log"
node --no-warnings "$stage/providers/cloudflare/research/s04-local-provider/server.mjs" --origin "$origin" --port 0 > "$log" 2>&1 &
provider=$!
trap 'kill "$provider" 2>/dev/null || true; rm -rf "$stage"' EXIT
for _ in $(seq 1 50); do grep -q '"listen"' "$log" 2>/dev/null && break; sleep 0.2; done
listen="$(grep -o '"listen":"[^"]*"' "$log" | head -1 | sed 's/.*:\([0-9]*\)"$/\1/')"
[ -n "$listen" ] || { cat "$log"; exit 1; }
echo "local provider: $origin served on 127.0.0.1:$listen ($(git -C "$cda" rev-parse --short HEAD))"
export CDA_S04_PORT="$listen" CDA_S04_ORIGIN="$origin"
crate="$root/rust/circle-mls"
cargo build --locked --lib --manifest-path "$crate/Cargo.toml"
target="${CARGO_TARGET_DIR:-$crate/target}"
link="$target/swift-link"
rm -rf "$link" && mkdir -p "$link"
cp "$target/debug/libcircle_mls.a" "$link/"
cd "$crate/swift-smoke"
status=0
if [ "$(uname -s)" = "Darwin" ]; then
  scratch="$(mktemp -d)"
  trap 'kill "$provider" 2>/dev/null || true; rm -rf "$stage" "$scratch"' EXIT
  swift test --scratch-path "$scratch" -Xlinker -L"$link" --filter CircleInteropTests || status=$?
else
  swift test -Xlinker -L"$link" --filter CircleInteropTests || status=$?
fi
# Provider-side observation: every request the harness answered.
echo "provider observed (count status method route [code]):"
grep '"kind":"request"' "$log" | node -e '
  const lines=require("fs").readFileSync(0,"utf8").trim().split("\n").filter(Boolean).map(JSON.parse);
  const key=r=>r.status+" "+r.method+" "+r.target.replace(/[A-Za-z0-9_-]{21}[AQgw]/g,"{id}").replace(/=\d+/g,"=N")+(r.code?" "+r.code:"");
  const counts={};for(const r of lines)counts[key(r)]=(counts[key(r)]||0)+1;
  for(const [k,n] of Object.entries(counts).sort())console.log(String(n).padStart(4)+"  "+k);
  console.log("total "+lines.length);'
[ "$(grep -c '"kind":"request"' "$log")" -gt 0 ] || { echo "no request reached the provider"; status=1; }
exit $status
