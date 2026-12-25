#!/usr/bin/env bash
# A new Rust program that takes the crate from Git, as an app does with the tag
# of a release: no path, and no lock file of this repository. It uses the
# commit that is checked out.
#
#   scripts/rust-consumer-check.sh
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(cd "$(mktemp -d)" && pwd -P)"
trap 'rm -rf "$work"' EXIT
source="$root"
if command -v cygpath >/dev/null; then source="$(cygpath -m "$root")"; fi

mkdir -p "$work/app/src"
cat > "$work/app/Cargo.toml" <<EOF
[package]
name = "app"
version = "0.0.0"
edition = "2021"

[dependencies]
circlepost = { git = "file:///${source#/}", rev = "$(git -C "$root" rev-parse HEAD)" }
circlepost-chat = { git = "file:///${source#/}", rev = "$(git -C "$root" rev-parse HEAD)" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
EOF
cat > "$work/app/src/main.rs" <<'EOF'
use circlepost_chat as _;

#[tokio::main]
async fn main() {
    let directory = std::path::PathBuf::from(std::env::args().nth(1).expect("a directory"));
    let _engine = circlepost::CircleStorage::open_engine(directory).await.expect("the engine opens");
    println!("PASS a Rust program from Git");
}
EOF
cargo run --quiet --manifest-path "$work/app/Cargo.toml" -- "$work/data"
