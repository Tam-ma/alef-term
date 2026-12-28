#!/bin/sh
# Build web/alef.wasm. Needs Rust from rustup with the wasm32-unknown-unknown
# target; wasm-opt from binaryen makes the file smaller when it is installed.
set -eu
cd "$(dirname "$0")"
cargo build --release --target wasm32-unknown-unknown --lib
built="${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/tamma_terminal_web.wasm"
if command -v wasm-opt >/dev/null; then
  wasm-opt -O3 --enable-bulk-memory --enable-sign-ext --enable-mutable-globals \
    --enable-nontrapping-float-to-int --enable-reference-types --enable-multivalue "$built" -o web/alef.wasm
else
  cp "$built" web/alef.wasm
fi
ls -l web/alef.wasm
