#!/usr/bin/env bash
# The version of the Kotlin and Rust packages: the same in every crate and in
# kotlin/gradle.properties, and dated in CHANGELOG.md for a release.
#
#   scripts/release-version.sh          # compares and prints it
#   scripts/release-version.sh 0.1.0    # it also has to be this one, ready for a release
set -euo pipefail
cd "$(dirname "$0")/.."
versions="$({ sed -n 's/^version = "\(.*\)"$/\1/p' rust/*/Cargo.toml; sed -n 's/^circlepostVersion=//p' kotlin/gradle.properties; } | sort -u)"
[ "$(wc -l <<<"$versions")" = 1 ] || { echo "different versions:" $versions >&2; exit 1; }
if [ $# = 1 ]; then
  [ "$versions" = "$1" ] || { echo "the packages have version $versions, not $1" >&2; exit 1; }
  grep -qE "^## ${1//./\\.} \([0-9]{4}-[0-9]{2}-[0-9]{2}\)$" CHANGELOG.md || { echo "CHANGELOG.md has no dated section for $1" >&2; exit 1; }
  ! grep -q '^let bridgeRelease.*= nil$' Package.swift || { echo "Package.swift names no published bridge, see docs/releasing.md" >&2; exit 1; }
fi
echo "$versions"
