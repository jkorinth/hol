#!/usr/bin/env bash
# SPDX-FileCopyrightText: The hol authors
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Builds hol-core for iOS into ios/Generated: HolCore.xcframework (device and
# Apple-silicon simulator) and the Swift bindings. Needs macOS with Xcode.
set -euo pipefail
cd "$(dirname "$0")/.."

export IPHONEOS_DEPLOYMENT_TARGET=17.0
targets=(aarch64-apple-ios aarch64-apple-ios-sim)
rustup target add "${targets[@]}"
for t in "${targets[@]}"; do
  cargo build --locked -p hol-ffi --lib --release --target "$t"
done

# The bindings are generated from a host build of the same crate.
cargo build --locked -p hol-ffi --lib
cargo run --locked -q -p hol-ffi --features cli --bin uniffi-bindgen -- \
  generate --library target/debug/libhol_ffi.dylib --language swift \
  --out-dir target/uniffi

out=ios/Generated
rm -rf "$out"
mkdir -p "$out/headers"
cp target/uniffi/hol_ffiFFI.h "$out/headers/"
cp target/uniffi/hol_ffiFFI.modulemap "$out/headers/module.modulemap"
cp target/uniffi/hol_ffi.swift "$out/"
args=()
for t in "${targets[@]}"; do
  args+=(-library "target/$t/release/libhol_ffi.a" -headers "$out/headers")
done
xcodebuild -create-xcframework "${args[@]}" -output "$out/HolCore.xcframework"
rm -rf "$out/headers"
