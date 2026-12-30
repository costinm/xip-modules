#!/usr/bin/env bash
# Build the Rust modules for the development host as position-independent WebAssembly (target/host-modules/mod_<name>.wasm) that
# xip-runtime-host loads: the same sources that become flash images. Needs the wasm toolchain on PATH (modules/mod_wasm3/WASM.md).
#   scripts/build-host-modules.sh
set -euo pipefail
cd "$(dirname "$0")/.."
# Use the wasm-dev out-link (nix build path:devenv#wasm-dev -o ~/opt/wasm-dev) if rustc lacks wasm32-unknown-unknown.
if ! command -v rustc >/dev/null 2>&1 || [[ ! -d "$(rustc --print sysroot 2>/dev/null)/lib/rustlib/wasm32-unknown-unknown" ]]; then
    wasm_dev="${WASM_DEV:-${OPT:-$HOME/opt}/wasm-dev}"
    [[ -r "$wasm_dev/bin/activate" ]] || { printf 'Missing wasm-dev. Setup:\n  nix build path:devenv#wasm-dev -o %s\n' "$wasm_dev" >&2; exit 1; }
    . "$wasm_dev/bin/activate"
fi
out=target/host-modules
mkdir -p $out
# the `sim` feature adds the panic handler and the global allocator of a no_std library
modules=("$@")
if [ ${#modules[@]} -eq 0 ]; then modules=(rtest ble system mux qlink quic2 disc flash); fi
for m in "${modules[@]}"; do
    [[ "$m" =~ ^[a-z0-9_]+$ && -f modules/mod_$m/Cargo.toml ]] || { echo "unknown module: $m" >&2; exit 2; }
    printf 'wasm: mod_%s\n' "$m"
    scripts/build-wasm.sh mod_$m sim
    rm -f "$out/mod_$m".s*.wasm
    cp modules/mod_$m/target/wasm/wasm32-unknown-unknown/release/esp_mod_$m.wasm "$out/mod_$m.wasm"
    python3 tools/build_mod.py modules/mod_$m --host-metadata "$out/mod_$m.json"
done
