#!/usr/bin/env bash
# Builds CirclePostFFI.xcframework from rust/circlepost-ffi (the one UniFFI
# library, SDK-D21) for iOS devices, the iOS simulator and macOS (arm64 and
# x86_64 each). macOS only: requires Xcode command line tools and rustup.
#
#   scripts/build-xcframework.sh            # release build into build/xcframework
#
# The output is not committed. The Swift files are the committed bindings
# (rust/circlepost-ffi/bindings/swift); this script only verifies that they
# match the library it packages.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
crate="$root/rust/circlepost-ffi"
out="$root/build/xcframework"
# The minimums of Package.swift.
export IPHONEOS_DEPLOYMENT_TARGET=18.0
export MACOSX_DEPLOYMENT_TARGET=15.0

[ "$(uname -s)" = "Darwin" ] || { echo "build-xcframework.sh requires macOS" >&2; exit 1; }

# CARGO_TARGET_DIR may point anywhere with room for about 2 GB of artifacts.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$crate/../target}"
mkdir -p "$CARGO_TARGET_DIR"
echo "cargo target dir: $CARGO_TARGET_DIR"

# Remove AppleDouble files that an exFAT volume may have added to the checkout.
strip_appledouble() { find "$1" -name '._*' -type f -delete 2>/dev/null || true; }
strip_appledouble "$root"

targets=(aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin)
rustup target add "${targets[@]}"
# Use rustup's toolchain, whose targets were just added, even when another
# cargo/rustc (e.g. Homebrew's rust formula) comes first in PATH: that one
# has no standard library for the iOS targets (E0463 "can't find crate for core").
toolchain_bin="$(dirname "$(rustup which cargo)")"
export PATH="$toolchain_bin:$PATH"
echo "rust toolchain: $(rustc --version) ($toolchain_bin)"
for t in "${targets[@]}"; do
  cargo build --locked --release --lib --manifest-path "$crate/Cargo.toml" --target "$t"
done

# The committed bindings must describe exactly this interface.
cargo build --locked --manifest-path "$crate/Cargo.toml"
"$root/scripts/circlepost-ffi-bindings.sh" --check

rm -rf "$out"
mkdir -p "$out/lib/ios" "$out/lib/ios-sim" "$out/lib/macos" "$out/headers/circlepost_ffiFFI"
lib() { echo "$CARGO_TARGET_DIR/$1/release/libcirclepost_ffi.a"; }
cp "$(lib aarch64-apple-ios)" "$out/lib/ios/"
lipo -create "$(lib aarch64-apple-ios-sim)" "$(lib x86_64-apple-ios)" -output "$out/lib/ios-sim/libcirclepost_ffi.a"
lipo -create "$(lib aarch64-apple-darwin)" "$(lib x86_64-apple-darwin)" -output "$out/lib/macos/libcirclepost_ffi.a"

# Headers sit in a module-named subdirectory so that several XCFrameworks with
# a module.modulemap can coexist in one build's include path.
cp "$crate/bindings/swift/circlepost_ffiFFI.h" "$crate/bindings/swift/circlepost_mlsFFI.h" "$out/headers/circlepost_ffiFFI/"
cp "$crate/bindings/swift/circlepost_ffiFFI.modulemap" "$out/headers/circlepost_ffiFFI/module.modulemap"

xcodebuild -create-xcframework \
  -library "$out/lib/ios/libcirclepost_ffi.a" -headers "$out/headers" \
  -library "$out/lib/ios-sim/libcirclepost_ffi.a" -headers "$out/headers" \
  -library "$out/lib/macos/libcirclepost_ffi.a" -headers "$out/headers" \
  -output "$out/CirclePostFFI.xcframework"
cp "$crate/bindings/swift/circlepost_mls.swift" "$crate/bindings/swift/circlepost_ffi.swift" "$out/"
strip_appledouble "$out"

(cd "$out" && ditto -c -k --norsrc --noextattr --keepParent CirclePostFFI.xcframework CirclePostFFI.xcframework.zip)
echo "xcframework: $out/CirclePostFFI.xcframework"
echo "zip:         $out/CirclePostFFI.xcframework.zip"
echo "checksum:    $(swift package compute-checksum "$out/CirclePostFFI.xcframework.zip")"
