#!/usr/bin/env bash
# Build and boot bare-metal RV32 test images under qemu-system-riscv32 exercising fval, frpc, and micro-cel.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

WASM_DEV="${WASM_DEV:-$HOME/opt/wasm-dev}"
RUSTC_NIGHTLY="$WASM_DEV/bin/rustc"
CARGO_NIGHTLY="$WASM_DEV/bin/cargo"
VENDOR_DIR="$WASM_DEV/lib/rustlib/src/rust/library/vendor"

if [[ ! -x "$RUSTC_NIGHTLY" || ! -x "$CARGO_NIGHTLY" || ! -d "$VENDOR_DIR" ]]; then
    echo "ERROR: wasm-dev nightly rustc/cargo/rust-src not found under $WASM_DEV (nix build path:devenv#wasm-dev -o ~/opt/wasm-dev)" >&2
    exit 1
fi
if ! command -v qemu-system-riscv32 >/dev/null 2>&1; then
    echo "ERROR: qemu-system-riscv32 not found in PATH (activate sim-dev: . ~/opt/sim-dev/bin/activate)" >&2
    exit 1
fi

OUT_DIR="$ROOT/target/embedded/qemu"
REPORT_DIR="$ROOT/target/embedded/reports"
TARGET_DIR="$ROOT/target/embedded/cargo-target"
MANIFEST="$ROOT/tests/embedded/rv32-qemu/Cargo.toml"
LINK_SCRIPT="$ROOT/tests/embedded/rv32-qemu/link-virt.x"
OVERRIDE_CFG="$OUT_DIR/cargo-override.toml"

mkdir -p "$OUT_DIR" "$REPORT_DIR" "$TARGET_DIR"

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
} > "$OVERRIDE_CFG"

export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-true}"
export RUSTUP_AUTO_INSTALL=0
export RUSTC="$RUSTC_NIGHTLY"
export CARGO_TARGET_DIR="$TARGET_DIR"

FAILURES=0

run_qemu_case() {
    local name="$1"
    local target="$2"
    local features="$3"
    local heap_mode="$4"
    local stack_budget="$5"

    local rustflags="-Z emit-stack-sizes -C jump-tables=no -C link-arg=-T$LINK_SCRIPT -C link-arg=-nostdlib -C llvm-args=-enable-machine-outliner=never"
    if ! RUSTFLAGS="$rustflags" "$CARGO_NIGHTLY" build \
        --quiet \
        --manifest-path "$MANIFEST" \
        --release \
        --target "$target" \
        --no-default-features \
        ${features:+--features "$features"} \
        -Z build-std=core,alloc \
        -Z build-std-features=compiler-builtins-mem \
        --config "$OVERRIDE_CFG"; then
        echo "ERROR: build failed for $name ($target / ${features:-none})" >&2
        FAILURES=$((FAILURES + 1))
        return 0
    fi

    local elf="$TARGET_DIR/$target/release/rv32-qemu-harness"
    local copied="$OUT_DIR/${name}.elf"
    cp -f "$elf" "$copied"

    # Verify ELF static stack/recursion budgets before booting in QEMU.
    if ! python3 "$ROOT/tools/verify_rv32_elf.py" "$copied" \
        --max-flash 131072 \
        --max-ram 65536 \
        --max-frame 4096 \
        --max-stack "$stack_budget" \
        --allow-wrapper-cycle 4Flat10from_bytes \
        --allow-wrapper-cycle 8encoding6lookup \
        --allow-wrapper-cycle 8encoding7map_len \
        --allow-wrapper-cycle 8encoding15map_find_scalar \
        --json "$REPORT_DIR/${name}-elf.json"; then
        FAILURES=$((FAILURES + 1))
        return 0
    fi

    if ! python3 "$ROOT/tools/run_rv32_qemu.py" "$copied" \
        --timeout 15 \
        --expect-heap-mode "$heap_mode" \
        --json "$REPORT_DIR/${name}-qemu.json"; then
        FAILURES=$((FAILURES + 1))
    fi
}

# 1. Strict 4 KiB ESP32 task stack: fval::wire + frpc on RV32IMAC with zero heap.
run_qemu_case "rv32imac-wire-4k"           "riscv32imac-unknown-none-elf" "stack-4k,with-frpc"                    "zero"        4096

# 2. RV32IMC bare-metal (no A-extension atomics): fval wire + WireIndex + Flat on 8 KiB stack, zero heap.
run_qemu_case "rv32imc-fval-8k"            "riscv32imc-unknown-none-elf"  "with-flat"                             "zero"        8192

# 3. RV32IMAC (ESP32-C3/C6 ISA): full fval + frpc + micro-cel on 8 KiB 0xA5-painted stack, zero heap.
run_qemu_case "rv32imac-full-8k-zeroheap"  "riscv32imac-unknown-none-elf" "with-flat,with-frpc,with-cel"          "zero"        8192

# 4. RV32IMAC (ESP32-C3/C6 ISA): full fval + frpc + micro-cel on 8 KiB stack + bounded 16 KiB heap (HEAP_LIVE=0).
run_qemu_case "rv32imac-full-8k-bounded16k" "riscv32imac-unknown-none-elf" "with-flat,with-frpc,with-cel,with-alloc" "bounded_16k" 8192

if [[ $FAILURES != 0 ]]; then
    echo "RV32_QEMU_CHECKS=FAIL ($FAILURES case(s))" >&2
    exit 1
fi
echo "RV32_QEMU_CHECKS=PASS"
