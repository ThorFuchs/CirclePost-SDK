#!/usr/bin/env bash
# Tests the Rust core on Linux the way Apple platforms link it: against a
# SQLite that this build did not compile (SDK-D23 §3). Uses the oldest SQLite
# version the core is tested with, built from the published amalgamation.
#
#   scripts/system-sqlite-test.sh
set -euo pipefail

version=3430200 # 3.43.2
year=2023
sha256=a17ac8792f57266847d57651c5259001d1e4e4b46be96ec0d985c953925b2a1c

root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

curl -fsSL --retry 3 -o "$work/sqlite.zip" "https://www.sqlite.org/$year/sqlite-amalgamation-$version.zip"
echo "$sha256  $work/sqlite.zip" | sha256sum -c -
unzip -q "$work/sqlite.zip" -d "$work"
sqlite="$work/sqlite-amalgamation-$version"
# The options of Apple's build that differ from the copy we compile elsewhere
# (read with PRAGMA compile_options on macOS 27.3 and iOS 27.2).
"${CC:-cc}" -O1 -fPIC -shared -DSQLITE_THREADSAFE=2 -DSQLITE_OMIT_LOAD_EXTENSION \
  -DSQLITE_DEFAULT_WAL_SYNCHRONOUS=1 -DSQLITE_DQS=3 -DSQLITE_ENABLE_API_ARMOR \
  -o "$sqlite/libsqlite3.so" "$sqlite/sqlite3.c" -ldl -lpthread -lm

# The cfg selects the Apple dependency set (rust/circlepost-mls/Cargo.toml).
# A target directory of its own keeps the normal build cache intact.
export RUSTFLAGS="${RUSTFLAGS:-} --cfg circlepost_system_sqlite"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/rust/target}/system-sqlite"
export SQLITE3_LIB_DIR="$sqlite" SQLITE3_INCLUDE_DIR="$sqlite" LD_LIBRARY_PATH="$sqlite${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cargo test --locked --manifest-path "$root/rust/Cargo.toml" -p circlepost-mls -p circlepost-ffi

# The library must take SQLite from outside: no definition of its own.
# (cargo test alone does not put the static library at this path.)
cargo build --locked --manifest-path "$root/rust/Cargo.toml" -p circlepost-ffi
lib="$CARGO_TARGET_DIR/debug/libcirclepost_ffi.a"
[ -f "$lib" ] || { echo "$lib is missing" >&2; exit 1; }
if nm -g --defined-only "$lib" 2>/dev/null | grep -E ' T sqlite3_(open|prepare|step)'; then
  echo "$lib contains its own SQLite" >&2
  exit 1
fi

# Every SQLite function the library names must exist in that version. The
# tests above cannot show this: the linker drops unused code, but a debug
# build or a test bundle on Apple keeps it and then does not load. (nm ends
# with an error for archive members that are not object files.)
{ nm "$lib" 2>/dev/null || true; } | sed -n 's/^ *U \(sqlite3_[a-z0-9_]*\)$/\1/p' | sort -u >"$work/used"
nm -D --defined-only "$sqlite/libsqlite3.so" | sed -n 's/^.* T \(sqlite3_[a-z0-9_]*\)$/\1/p' | sort -u >"$work/defined"
[ -s "$work/used" ] || { echo "$lib names no SQLite function; the check reads nothing" >&2; exit 1; }
missing="$(comm -23 "$work/used" "$work/defined")"
if [ -n "$missing" ]; then
  printf 'not in the oldest supported SQLite:\n%s\n' "$missing" >&2
  exit 1
fi
