#!/usr/bin/env bash
# Builds libcirclepost_ffi.so for Android (arm64-v8a and x86_64, API 29,
# SDK-D22 §3.3) with cargo and the Android NDK. Requires rustup and
# ANDROID_NDK_HOME (NDK 28 or later on Linux or macOS).
#
#   scripts/build-android-libs.sh           # release build into build/android/jniLibs
#
# The output is not committed. Every library is checked: 16 KB page alignment,
# only system libraries of Android as dependencies, stripped of debug sections.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
crate="$root/rust/circlepost-ffi"
out="$root/build/android/jniLibs"
api=29

[ -d "${ANDROID_NDK_HOME:-}" ] || { echo "ANDROID_NDK_HOME must name an Android NDK" >&2; exit 1; }
case "$(uname -s)" in
  Linux) host=linux-x86_64 ;;
  Darwin) host=darwin-x86_64 ;;
  *) echo "unsupported host" >&2; exit 1 ;;
esac
bin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host/bin"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/rust/target}"

rm -rf "$out"
for pair in aarch64-linux-android:arm64-v8a x86_64-linux-android:x86_64; do
  target="${pair%%:*}"
  abi="${pair##*:}"
  rustup target add "$target"
  # cargo and the cc crate (bundled SQLite) read the compiler per target.
  env_target="${target//-/_}"
  env \
    "CC_${env_target}=$bin/${target}${api}-clang" \
    "AR_${env_target}=$bin/llvm-ar" \
    "CARGO_TARGET_$(echo "$env_target" | tr '[:lower:]' '[:upper:]')_LINKER=$bin/${target}${api}-clang" \
    cargo build --locked --release --lib --manifest-path "$crate/Cargo.toml" --target "$target"

  mkdir -p "$out/$abi"
  lib="$out/$abi/libcirclepost_ffi.so"
  "$bin/llvm-strip" --strip-unneeded -o "$lib" "$CARGO_TARGET_DIR/$target/release/libcirclepost_ffi.so"

  for align in $("$bin/llvm-readelf" -lW "$lib" | awk '$1 == "LOAD" { print $NF }'); do
    [ $((align)) -ge 16384 ] || { echo "$abi: load segment aligned to $align, 16 KB required" >&2; exit 1; }
  done
  needed="$("$bin/llvm-readelf" -dW "$lib" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')"
  for library in $needed; do
    case "$library" in
      libc.so|libm.so|libdl.so|liblog.so) ;;
      *) echo "$abi: unexpected dependency $library" >&2; exit 1 ;;
    esac
  done
  echo "$abi: $(wc -c < "$lib") bytes, needs $(echo $needed)"
done
