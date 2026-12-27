#!/usr/bin/env bash
# Static cross-compile and ELF/stack-size/recursion verification for fval, frpc, and micro-cel
# on riscv32imc-unknown-none-elf, riscv32imac-unknown-none-elf (ESP32-C3/C6), and thumbv6m-none-eabi.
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

OUT_DIR="$ROOT/target/embedded/static"
REPORT_DIR="$ROOT/target/embedded/reports"
TARGET_DIR="$ROOT/target/embedded/cargo-target"
MANIFEST="$ROOT/tests/embedded/rv32-probe/Cargo.toml"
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

run_case() {
    local name="$1"
    local target="$2"
    local features="$3"
    local link_script="$4"
    local max_flash="$5"
    local max_ram="$6"
    local max_frame="$7"
    local max_stack="$8"
    shift 8

    local rustflags="-Z emit-stack-sizes -C jump-tables=no -C link-arg=-T$link_script -C link-arg=-nostdlib"
    if [[ "$target" == riscv32* ]]; then
        rustflags="$rustflags -C llvm-args=-enable-machine-outliner=never"
    fi

    if ! RUSTFLAGS="$rustflags" "$CARGO_NIGHTLY" build \
        --quiet \
        --manifest-path "$MANIFEST" \
        --release \
        --target "$target" \
        --no-default-features \
        --features "$features" \
        -Z build-std=core,alloc \
        -Z build-std-features=compiler-builtins-mem \
        --config "$OVERRIDE_CFG"; then
        echo "ERROR: build failed for $name ($target / $features)" >&2
        FAILURES=$((FAILURES + 1))
        return 0
    fi

    local elf="$TARGET_DIR/$target/release/rv32-probe"
    local copied="$OUT_DIR/${name}.elf"
    cp -f "$elf" "$copied"

    if ! python3 "$ROOT/tools/verify_rv32_elf.py" "$copied" \
        --max-flash "$max_flash" \
        --max-ram "$max_ram" \
        --max-frame "$max_frame" \
        --max-stack "$max_stack" \
        --entry _start \
        "$@" \
        --json "$REPORT_DIR/${name}.json"; then
        FAILURES=$((FAILURES + 1))
    fi
}

RV32_LINK="$ROOT/tests/embedded/rv32-probe/link-rv32.x"
THUMB_LINK="$ROOT/tests/embedded/rv32-probe/link-thumb.x"

# Audited 1-hop IndexedWire->Wire and Flat empty-index tail-delegation wrappers in /ws/fval.
FLAT_WRAPPERS=(--allow-wrapper-cycle 4Flat10from_bytes)
CEL_WRAPPERS=(
    --allow-wrapper-cycle 8encoding6lookup
    --allow-wrapper-cycle 8encoding7map_len
    --allow-wrapper-cycle 8encoding15map_find_scalar
)

# 1. Lean wire-codec + compat budgets on RV32IMC, Cortex-M0+ Thumb-1, and ESP32-C3/C6 (strict <=2 KiB frame, <=4 KiB chain, 0 cycles).
run_case "rv32imc-fval-wire"  "riscv32imc-unknown-none-elf"  "probe-fval-wire"                 "$RV32_LINK"  16384 0 2048 4096
run_case "thumbv6m-fval-wire" "thumbv6m-none-eabi"           "probe-fval-wire"                 "$THUMB_LINK" 16384 0 2048 4096
run_case "rv32imac-fval-wire" "riscv32imac-unknown-none-elf" "probe-fval-wire"                 "$RV32_LINK"  16384 0 2048 4096

# 2. Full fval (wire + WireIndex + Flat): Flat::from_bytes_validated uses a ~2.9 KiB frame; requires >4 KiB task stack on C3/C6.
run_case "rv32imc-fval"       "riscv32imc-unknown-none-elf"  "probe-fval"                      "$RV32_LINK"  36864 0 3072 6144 "${FLAT_WRAPPERS[@]}"
run_case "thumbv6m-fval"      "thumbv6m-none-eabi"           "probe-fval"                      "$THUMB_LINK" 36864 0 3072 6144 "${FLAT_WRAPPERS[@]}"
run_case "rv32imac-fval"      "riscv32imac-unknown-none-elf" "probe-fval"                      "$RV32_LINK"  36864 0 3072 6144 "${FLAT_WRAPPERS[@]}"

# 3. ESP32-C3 / ESP32-C6 ISA (RV32IMAC with A atomics): frpc (strict 4 KiB stack, 0 cycles), micro-cel & combined (8 KiB task stack).
run_case "rv32imac-frpc"      "riscv32imac-unknown-none-elf" "probe-frpc"                      "$RV32_LINK"  16384 0 2048 4096
run_case "rv32imac-cel"       "riscv32imac-unknown-none-elf" "probe-cel"                       "$RV32_LINK"  61440 0 3584 8192 "${CEL_WRAPPERS[@]}"
run_case "rv32imac-all"       "riscv32imac-unknown-none-elf" "probe-fval,probe-frpc,probe-cel" "$RV32_LINK"  98304 0 3584 8192 "${FLAT_WRAPPERS[@]}" "${CEL_WRAPPERS[@]}"

if [[ $FAILURES != 0 ]]; then
    echo "RV32_STATIC_CHECKS=FAIL ($FAILURES case(s))" >&2
    exit 1
fi
echo "RV32_STATIC_CHECKS=PASS"
