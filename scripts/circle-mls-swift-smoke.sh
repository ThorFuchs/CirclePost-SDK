#!/usr/bin/env bash
# Builds circle-mls and runs the Swift smoke tests of its UniFFI bindings
# (rust/circle-mls/swift-smoke) against the static library. Linux or macOS.
set -euo pipefail

crate="$(cd "$(dirname "$0")/../rust/circle-mls" && pwd)"
cargo build --locked --lib --manifest-path "$crate/Cargo.toml"
# Link the static archive only: a shared library next to it would win.
link="$crate/target/swift-link"
rm -rf "$link" && mkdir -p "$link"
cp "$crate/target/debug/libcircle_mls.a" "$link/"
cd "$crate/swift-smoke"
swift test -Xlinker -L"$link"
