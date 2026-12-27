#!/usr/bin/env bash
# Build the Rust modules for the development host as WebAssembly (target/host-modules/<name>.sN.wasm, one file per slot) that
# xip-runtime-host loads: the same sources that become flash images. Needs the wasm toolchain on PATH (modules/mod_wasm3/WASM.md).
#   scripts/build-host-modules.sh
set -euo pipefail
export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-true}"
export RUSTUP_AUTO_INSTALL=0
cd "$(dirname "$0")/.."
# the wasm-dev out-link (nix build path:devenv#wasm-dev -o ~/opt/wasm-dev): nightly rustc with the wasm32 targets, first on
# PATH for this script only (the other Rust tests use the activated rust-dev toolchain)
use_env() {
    local env=$1 ref=$2 check=${3:-} p
    [[ -n $check ]] && command -v "$check" >/dev/null 2>&1 && return 0
    for p in "${WASM_DEV:+${WASM_DEV}/bin/activate}" "${HOME:-}/opt/$env/bin/activate" "/mnt/$env/bin/activate" "/opt/$env/bin/activate"; do
        if [[ -n $p && -r $p ]]; then . "$p"; return 0; fi
    done
    printf 'Missing %s. Setup:\n  nix build %s -o ~/opt/%s\n' "$env" "$ref" "$env" >&2
    return 1
}
has_wasm_target() {
    local sysroot=""
    command -v rustc >/dev/null 2>&1 || return 1
    sysroot="$(rustc --print sysroot 2>/dev/null || true)"
    [[ -n $sysroot && -d "$sysroot/lib/rustlib/wasm32-unknown-unknown" ]]
}
if ! has_wasm_target; then
    use_env wasm-dev "path:devenv#wasm-dev" || exit 1
fi
out=target/host-modules
mkdir -p $out
slots=${XIP_WASM_SLOTS:-8}
# the `sim` feature adds the panic handler and the global allocator of a no_std library
modules=("$@")
if [ ${#modules[@]} -eq 0 ]; then modules=(rtest ble system mux qlink quic2 disc flash); fi
for m in "${modules[@]}"; do
    [[ "$m" =~ ^[a-z0-9_]+$ && -f modules/mod_$m/Cargo.toml ]] || { echo "unknown module: $m" >&2; exit 2; }
    for s in $(seq 1 "$slots"); do
        scripts/build-wasm.sh mod_$m $s sim
        cp modules/mod_$m/target/wasm-slot$s/wasm32-unknown-unknown/release/esp_mod_$m.wasm $out/mod_$m.s$s.wasm
    done
    python3 tools/build_mod.py modules/mod_$m --host-metadata $out/mod_$m.json
done
