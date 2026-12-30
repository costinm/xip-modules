#!/usr/bin/env bash
# Build a module as position-independent wasm: scripts/build-wasm.sh mod_rtest [cargo features]
# The module imports shared memory, function table, __stack_pointer, __memory_base and __table_base; the host instantiates one image at any slot.
# Output: modules/<mod>/target/wasm/wasm32-unknown-unknown/release/*.wasm.  Needs the wasm-dev tools on PATH (modules/mod_wasm3/WASM.md).
set -euo pipefail
mod=$1; features=${2:-sim}
cd "$(dirname "$0")/../modules/$mod"
cargo rustc --quiet --release --lib --target wasm32-unknown-unknown --crate-type cdylib --features "$features" \
    --target-dir target/wasm -- \
    -C relocation-model=pic \
    -C link-arg=--experimental-pic -C link-arg=--pie \
    -C link-arg=--import-memory
