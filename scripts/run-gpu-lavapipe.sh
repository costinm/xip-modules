#!/usr/bin/env bash
# Build SPIR-V GPU modules (mod_router, mod_echo, mod_fval) and run functional + Vulkan
# validation checks on Mesa Lavapipe (software Vulkan functional oracle ONLY; never a HW GPU pass).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

WASM_DEV="${WASM_DEV:-$HOME/opt/wasm-dev}"
GPU_DEV="${GPU_DEV:-$HOME/opt/gpu-dev}"
CLSPV_ROOT="${CLSPV_ROOT:-$HOME/opt/clspv}"
RUSTC_NIGHTLY="$WASM_DEV/bin/rustc"
CARGO_NIGHTLY="$WASM_DEV/bin/cargo"
VENDOR_DIR="$WASM_DEV/lib/rustlib/src/rust/library/vendor"
LVP_ICD="$GPU_DEV/share/vulkan/icd.d/lvp_icd.x86_64.json"
LAYER_DIR="$GPU_DEV/share/vulkan/explicit_layer.d"
CLSPV_BIN="$CLSPV_ROOT/bin/clspv"

for req in "$RUSTC_NIGHTLY" "$CARGO_NIGHTLY" "$CLSPV_BIN" "$GPU_DEV/bin/spirv-val" "$GPU_DEV/bin/spirv-dis"; do
    if [[ ! -x "$req" ]]; then
        echo "ERROR: missing required GPU build tool: $req (activate wasm-dev/gpu-dev or run scripts/build-clspv.sh)" >&2
        exit 1
    fi
done
for reqf in "$LVP_ICD" "$LAYER_DIR/VkLayer_khronos_validation.json"; do
    if [[ ! -f "$reqf" ]]; then
        echo "ERROR: missing Mesa Lavapipe or Khronos validation JSON: $reqf (nix build path:devenv#gpu-dev -o ~/opt/gpu-dev)" >&2
        exit 1
    fi
done
if [[ ! -d "$VENDOR_DIR" ]]; then
    echo "ERROR: missing nightly rust-src vendor dir: $VENDOR_DIR" >&2
    exit 1
fi

SPV_DIR="$ROOT/target/gpu/spv"
TDIR="$ROOT/target/gpu/cargo-target"
REPORT_DIR="$ROOT/target/gpu/reports"
CACHE_DIR="$ROOT/target/gpu/mesa-cache"
CFG="$ROOT/target/gpu/cargo-override.toml"
mkdir -p "$SPV_DIR" "$TDIR" "$REPORT_DIR" "$CACHE_DIR"

FVAL_SRC="${FVAL_DIR:-}"
if [[ -z "$FVAL_SRC" && -f "$ROOT/../fval/crates/fval/Cargo.toml" ]]; then
    FVAL_SRC="$(cd "$ROOT/../fval" && pwd -P)"
fi

{
    printf '[source.crates-io]\nreplace-with = "rust-src-vendor"\n\n'
    printf '[source.rust-src-vendor]\ndirectory = "%s"\n' "$VENDOR_DIR"
    if [[ -n "$FVAL_SRC" ]]; then
        printf '\n[patch."%s"]\n' "${FVAL_GIT_URL:-https://github.com/costinm/fval}"
        printf 'fval = { path = "%s/crates/fval" }\n' "$FVAL_SRC"
        printf 'frpc = { path = "%s/crates/frpc" }\n' "$FVAL_SRC"
        printf 'micro-cel = { path = "%s/crates/cel" }\n' "$FVAL_SRC"
    fi
} > "$CFG"

build_ir_crate() {
    local manifest="$1"
    local opt_level="$2"
    local rf="-Zunstable-options -Cpanic=immediate-abort --emit=llvm-ir -C opt-level=$opt_level -C lto=fat -C codegen-units=1 -C llvm-args=-vectorize-loops=false -C llvm-args=-vectorize-slp=false"
    CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-true}" \
    RUSTUP_AUTO_INSTALL=0 \
    RUSTC="$RUSTC_NIGHTLY" \
    CARGO_TARGET_DIR="$TDIR" \
    RUSTFLAGS="$rf" \
    "$CARGO_NIGHTLY" rustc \
        --quiet \
        --manifest-path "$manifest" \
        --lib \
        --crate-type cdylib \
        --features gpu \
        --release \
        --target x86_64-unknown-linux-gnu \
        -Z build-std=core \
        --config "$CFG"
}

latest_ll() {
    local pkg="$1"
    local stem="$2"
    ls -t "$TDIR/x86_64-unknown-linux-gnu/release/build/$pkg"/*/out/"${stem}"*.ll 2>/dev/null | head -n1
}

cd "$ROOT"

echo "=== Building SPIR-V kernels (rustc -> ir_parser -> ir_to_clspv -> clspv -> spirv-val/spirv-dis) ==="
build_ir_crate "$ROOT/tests/gpu/mod_router/Cargo.toml" 3
python3 "$ROOT/tools/gpu/build_gpu_mod.py" \
    "$(latest_ll gpu-mod-router gpu_mod_router)" \
    "$SPV_DIR/mod_router.spv" \
    --rodata "$SPV_DIR/mod_router.rodata.bin" \
    --cl-out "$SPV_DIR/mod_router.cl" \
    --only @gpu_router_step @gpu_router_prep @gpu_router_claim @gpu_router_emit @gpu_router_finalize @gpu_init_pkts

build_ir_crate "$ROOT/tests/gpu/mod_echo/Cargo.toml" 3
python3 "$ROOT/tools/gpu/build_gpu_mod.py" \
    "$(latest_ll gpu-mod-echo gpu_mod_echo)" \
    "$SPV_DIR/mod_echo.spv" \
    --rodata "$SPV_DIR/mod_echo.rodata.bin" \
    --cl-out "$SPV_DIR/mod_echo.cl" \
    --only @gpu_mod_step

build_ir_crate "$ROOT/tests/gpu/mod_fval/Cargo.toml" s
python3 "$ROOT/tools/gpu/build_gpu_mod.py" \
    "$(latest_ll gpu-mod-fval gpu_mod_fval)" \
    "$SPV_DIR/mod_fval.spv" \
    --rodata "$SPV_DIR/mod_fval.rodata.bin" \
    --cl-out "$SPV_DIR/mod_fval.cl" \
    --only @gpu_mod_step

# Verify full micro-cel::eval + fval IR-to-OpenCL C lowering cleanly (clspv itself hits a CFG blowup on monolithic 59K-line micro-cel).
build_ir_crate "$ROOT/tests/gpu/mod_cel/Cargo.toml" s
python3 "$ROOT/tools/gpu/build_gpu_mod.py" \
    "$(latest_ll gpu-mod-cel gpu_mod_cel)" \
    "$SPV_DIR/mod_cel.cl" \
    --rodata "$SPV_DIR/mod_cel.rodata.bin" \
    --cl-only \
    --only @gpu_mod_step \
    --allow-1hop-self 8encoding6lookup \
    --allow-1hop-self 8encoding7map_len \
    --allow-1hop-self 8encoding15map_find_scalar

echo "=== Building host Vulkan harness (xip-gpu-probe) ==="
locked=(--locked)
if [[ -f "$ROOT/.cargo/config.toml" ]] && grep -q '^# BEGIN LOCAL DEV OVERRIDE$' "$ROOT/.cargo/config.toml" 2>/dev/null; then
    locked=()
fi
cargo test --quiet "${locked[@]}" --manifest-path "$ROOT/crates/Cargo.toml" -p xip-runtime-gpu
cargo build --quiet "${locked[@]}" --manifest-path "$ROOT/crates/Cargo.toml" -p xip-runtime-gpu --bin xip-gpu-probe --release
PROBE_BIN="$ROOT/crates/target/release/xip-gpu-probe"

echo "=== Running Vulkan tests under process-scoped Mesa Lavapipe + VK_LAYER_KHRONOS_validation ==="
LOG_FILE="$REPORT_DIR/lavapipe-run.log"
(
    export VK_DRIVER_FILES="$LVP_ICD"
    export VK_ICD_FILENAMES="$LVP_ICD"
    export VK_LAYER_PATH="$LAYER_DIR"
    export LD_LIBRARY_PATH="$GPU_DEV/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    export MESA_SHADER_CACHE_DIR="$CACHE_DIR"

    if "$PROBE_BIN" --probe-only >/dev/null 2>&1; then
        echo "ERROR: xip-gpu-probe accepted software Lavapipe without --allow-software-oracle" >&2
        exit 1
    fi
    echo "DEFAULT_HW_GUARD=PASS"

    "$PROBE_BIN" \
        --allow-software-oracle \
        --validation \
        --spv-dir "$SPV_DIR" \
        --smoke-echo 16 \
        --smoke-cel 16 \
        --cel-mod mod_fval \
        --router-mode parallel

    "$PROBE_BIN" \
        --allow-software-oracle \
        --validation \
        --spv-dir "$SPV_DIR" \
        --smoke-echo 8 \
        --smoke-cel 8 \
        --cel-mod mod_fval \
        --router-mode serial
) | tee "$LOG_FILE"

grep -q 'ORACLE_MODE=software_vulkan_lavapipe' "$LOG_FILE"
grep -q 'SMOKE_ECHO n=16 .*STATUS=PASS' "$LOG_FILE"
grep -q 'SMOKE_CRC n=16 .*STATUS=PASS' "$LOG_FILE"
grep -q 'SMOKE_CEL n=16 .*STATUS=PASS' "$LOG_FILE"
grep -q 'VK_VALIDATION errors=0 warnings=0 STATUS=PASS' "$LOG_FILE"

echo "GPU_LAVAPIPE_CHECKS=PASS"
