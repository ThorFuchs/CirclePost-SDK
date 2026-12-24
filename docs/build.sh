#!/usr/bin/env bash
# Builds and checks the site: docs/build.sh SITE [TOUR_JSON [GRAPHS]]
# SITE must be new. Needs a clean checkout and the tools named in docs/README.md.
# TOUR_JSON is a recording of scripts/tour.py, to compare the commands with.
# GRAPHS holds the output of docs/symbol-graphs.sh from a Mac, for the types that
# exist only on Apple systems.
set -euo pipefail
cd "$(dirname "$0")/.."
site="$1"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
target="${CARGO_TARGET_DIR:-$PWD/rust/target}"

python3 docs/frame/frame.py
python3 docs/check.py texts ${2:+--tour "$2"}
python3 docs/frame/run-guides.py --out "$work/runs.json" docs/guides/*.md docs/{status,roadmap,decisions,development}.md
python3 docs/frame/guides.py docs/site.json --out "$site" --runs "$work/runs.json"

# Swift
graphs="${3:-$work/raw}"
[ -n "${3:-}" ] || docs/symbol-graphs.sh "$graphs"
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
