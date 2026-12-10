#!/usr/bin/env bash
# Builds the Circle Monitor app (monitor/) as a double-clickable macOS app
# bundle with an ad-hoc signature. macOS only. Local development only: the
# bundle is neither notarized nor distributed.
#
#   scripts/build-monitor-app.sh [output directory]   # default: build/
#
# The release build itself runs on the system volume (codesign rejects
# bundles on exFAT/FAT volumes such as an external T7 drive); the bundle is
# assembled and signed there too, then copied to the output directory.
set -euo pipefail

[ "$(uname -s)" = "Darwin" ] || { echo "build-monitor-app.sh requires macOS" >&2; exit 1; }
root="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$root/build}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
scratch="${CIRCLE_MONITOR_SCRATCH:-${TMPDIR:-/tmp}/circle-monitor-release}"

swift build -c release --package-path "$root/monitor" --scratch-path "$scratch" --product CircleMonitor
bin="$(swift build -c release --package-path "$root/monitor" --scratch-path "$scratch" --show-bin-path)/CircleMonitor"

version="0.1.0"
commit="$(git -C "$root" rev-parse --short HEAD 2>/dev/null || echo unknown)"
app="$work/Circle Monitor.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/CircleMonitor"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>de</string>
  <key>CFBundleExecutable</key><string>CircleMonitor</string>
  <key>CFBundleIdentifier</key><string>org.circle.monitor</string>
  <key>CFBundleName</key><string>Circle Monitor</string>
  <key>CFBundleDisplayName</key><string>Circle Monitor</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$commit</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict "$app"

mkdir -p "$out"
rm -rf "$out/Circle Monitor.app"
# ditto keeps the signature intact; exFAT stores extended attributes as
# AppleDouble files, which do not touch the signed contents.
ditto "$app" "$out/Circle Monitor.app"
echo "built: $out/Circle Monitor.app ($version, $commit, ad-hoc signed)"
