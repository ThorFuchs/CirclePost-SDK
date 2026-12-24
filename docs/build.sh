#!/usr/bin/env bash
# Builds and checks the site: docs/build.sh SITE [TOUR_JSON]
# SITE must be new. Needs a clean checkout and the tools named in docs/README.md.
# TOUR_JSON is a recording of scripts/tour.py, to compare the commands with.
set -euo pipefail
cd "$(dirname "$0")/.."
site="$1"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
smoke=rust/circlepost-ffi/swift-smoke
target="${CARGO_TARGET_DIR:-$PWD/rust/target}"

python3 docs/frame/frame.py
python3 docs/check.py texts ${2:+--tour "$2"}
python3 docs/frame/run-guides.py --out "$work/runs.json" docs/guides/*.md docs/{status,roadmap,decisions,development}.md
python3 docs/frame/guides.py docs/site.json --out "$site" --runs "$work/runs.json"

# Swift
mkdir "$work/link" && cp "$target/debug/libcirclepost_ffi.a" "$work/link/"
swift package --package-path "$smoke" -Xlinker -L"$work/link" dump-symbol-graph --minimum-access-level public > "$work/graphs.log" 2>&1 ||
  { cat "$work/graphs.log"; exit 1; }
graphs="$(sed -n 's/^Files written to //p' "$work/graphs.log" | tail -1)"
python3 docs/check.py engine "$graphs/CirclePost.symbols.json"
python3 docs/references.py graphs "$graphs" "$work/graphs"
python3 docs/frame/docc.py docs/site.json --site "$site" --graphs "$work/graphs"

# Kotlin, with the Android library if there is an Android SDK
kotlin/gradlew --project-dir kotlin --console=plain -q dokkaGenerate -PdocsCommit="$(git rev-parse HEAD)"
python3 docs/references.py pages "$site" kotlin kotlin/build/dokka/html

# Rust
rm -rf "$target/doc"
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --manifest-path rust/Cargo.toml \
  -p circlepost -p circlepost-chat -p circlepost-lan -p circlepost-core
python3 docs/references.py pages "$site" rust "$target/doc"

python3 docs/frame/check.py "$site" /CirclePost-SDK/
