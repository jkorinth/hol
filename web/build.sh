#!/bin/sh
# SPDX-FileCopyrightText: The hol authors
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Builds the web UI into web/dist. Needs the wasm32-unknown-unknown target and
# wasm-bindgen-cli in the version of the wasm-bindgen crate (see Cargo.lock).
# Usage: web/build.sh [--release]
set -eu
cd "$(dirname "$0")/.."

profile=dev
dir=debug
if [ "${1:-}" = "--release" ]; then
    profile=wasm-release
    dir=wasm-release
fi

cargo build -p hol-web --target wasm32-unknown-unknown --locked --profile "$profile"
rm -rf web/dist
wasm-bindgen --target web --no-typescript --out-name hol_web --out-dir web/dist \
    "target/wasm32-unknown-unknown/$dir/hol-web.wasm"
if [ "$profile" = wasm-release ] && command -v wasm-opt >/dev/null; then
    wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int \
        -o web/dist/hol_web_bg.wasm web/dist/hol_web_bg.wasm
fi
cp web/static/* web/dist/
if [ "$profile" = wasm-release ]; then
    # Served precompressed; dynamic compression of API responses is avoided
    # because they may contain secrets (BREACH).
    find web/dist -name '*.wasm' -o -name '*.js' -o -name '*.css' -o -name '*.html' |
        xargs gzip -9 -k -f
fi
echo "built web/dist ($profile)"
