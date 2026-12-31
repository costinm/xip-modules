#!/usr/bin/env bash
# Tests that need no board. Activate rust-dev (and esp-dev/wasm-dev as needed); device tests use tests/e2e/run.py.
#   scripts/test-host.sh [all|abi|generated|c|rust|runtime|ci-runtime|cli|rv32|qemu|gpu-lavapipe|python] (default: all)
# C/native regressions need gcc; Python checks need Python 3.11+. Runtime tests build native modules.
# The abi/all group compares generated files before/after regeneration in the current tree (not Git HEAD).
# Most failures stop immediately; CLI test failures are collected so all can still run Python checks.
# Any collected failure still makes the script exit nonzero.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
what="${1:-all}"
case "$what" in
    all|abi|generated|c|rust|runtime|ci-runtime|cli|rv32|qemu|gpu-lavapipe|python) ;;
    *) echo "usage: scripts/test-host.sh [all|abi|generated|c|rust|runtime|ci-runtime|cli|rv32|qemu|gpu-lavapipe|python]" >&2; exit 2 ;;
esac
FAILURES=0
mkdir -p target
if [[ $what == abi || $what == all ]]; then
    python3 tests/test_dependencies.py
fi
if [[ $what == generated || $what == abi || $what == all ]]; then
    python3 scripts/check-module-memory.py
    # regenerate and compare: a stale generated file is reported (and left regenerated). gen.sh needs cbindgen and fval-gen
    # (on PATH, both come from the flake); without them the check is skipped, the generated files are committed.
    fval_gen_ok() {
        [[ -n "${FVAL_GEN:-}" && -x "$FVAL_GEN" ]] && return 0
        [[ -x /ws/fval/target/release/fval-gen || -x /ws/fval/target/debug/fval-gen ]] && return 0
        local p; p=$(command -v fval-gen || true)
        [[ -n "$p" ]] && "$p" --help 2>&1 | grep -q -- --out-schema-dir
    }
    if command -v cbindgen >/dev/null && fval_gen_ok; then
        sums() { sha256sum include/xip.h crates/dmesh-cli/schemas/host/host.schema.fval; }
        before=$(sums); scripts/gen.sh
        [[ "$before" == "$(sums)" ]] || { echo "scripts/gen.sh changed generated files: commit them (a new runtime) or revert" >&2; exit 1; }
    elif [[ $what == generated ]]; then
        echo "ERROR: generated checks require cbindgen and fval-gen" >&2
        exit 1
    else
        echo "SKIPPED: generated files not checked (no cbindgen or fval-gen)"
    fi
fi
if [[ $what == c || $what == all ]]; then
    run_c() { local name=$1; shift; gcc -Wall -Wextra -Werror -fsanitize=address,undefined -g -o "target/$name" "$@"; "target/$name"; }
    run_c_nowerror() { local name=$1; shift; gcc -Wall -Wextra -fsanitize=address,undefined -g -o "target/$name" "$@"; "target/$name"; }
    run_c test_info_cache -I include tests/host/test_info_cache.c -lpthread
    run_c test_runtime_range tests/host/test_runtime_range.c
    run_c test_module_panic -I include tests/host/test_module_panic.c
    run_c test_panic_flash -I include tests/host/test_panic_flash.c
    run_c test_memory_files -I include tests/host/test_memory_files.c
    run_c test_module_alloc -I include -I components/xip_runtime/include tests/host/test_module_alloc.c components/xip_runtime/src/xip_pool.c
    run_c test_port_bind tests/host/test_port_bind.c
    # the envelope parser, the answer head and the table of waiting requests of the runtime's envelope handling
    run_c test_envelope -I include -I components/xip_runtime/include tests/host/test_envelope.c components/xip_runtime/src/xip_envelope.c
    run_c test_activity -I include -I components/xip_runtime/include tests/host/test_activity.c components/xip_runtime/src/xip_envelope.c
    run_c test_serial_wake -I include -I components/xip_runtime/include -I tests/host/fake_idf tests/host/test_serial_wake.c components/xip_runtime/src/xip_serial_wake.c
    run_c test_flash_hal -I include -I components/xip_runtime/include tests/host/test_flash_hal.c components/xip_runtime/src/xip_pool.c
    run_c test_socket_hal -I include -I components/xip_runtime/include tests/host/test_socket_hal.c components/xip_runtime/src/xip_pool.c -lpthread
    # the checks a device makes before it maps or installs a module
    run_c_nowerror test_check -I include -I components/xip_runtime/include -I components/xip_loader/include -I tests/host tests/host/test_check.c components/xip_loader/src/xip_check.c
    # which image of a name runs (versions, shadowed pages, RAM cells)
    run_c test_select -I include -I components/xip_loader/include tests/host/test_select.c components/xip_loader/src/xip_select.c
    # the runtime image rules shared by Stage2 and the loader (slots, versions, trial)
    run_c test_image -I components/xip_loader/include tests/host/test_image.c
    # the extent scan shared by Stage2, the loader and (through the loader) mod_flash
    run_c test_extent -I include -I components/xip_loader/include tests/host/test_extent.c
    # the packet pool
    run_c_nowerror test_pool -I components/xip_runtime/include tests/host/test_pool.c components/xip_runtime/src/xip_pool.c -lpthread
    run_c test_module_pressure tests/host/test_module_pressure.c
    # the PPP codec of the serial line, on a fake pool
    run_c test_ppp -I include -I components/xip_runtime/include -I tests/host/fake_idf -I tests/host tests/host/test_ppp.c components/xip_runtime/src/xip_ppp.c
    # the QUIC classifier, relay table and envelope fields of the common QUIC receive function (golden packets from quic-lite)
    run_c test_quic -I include -I components/xip_runtime/include tests/host/test_quic.c components/xip_runtime/src/xip_quic.c
    # NOW framing native tests remain local to crates/xip-runtime-esp/tests/.
fi
if [[ $what == ci-runtime || $what == all ]]; then
    [[ $what != ci-runtime ]] || [[ ! -f tests/test_partition_layout.py ]] || python3 tests/test_partition_layout.py
    cargo test --quiet --manifest-path crates/Cargo.toml -p xip-abi --features global-alloc --lib heap::tests
fi
if [[ $what == rust || $what == runtime || $what == ci-runtime || $what == all ]]; then
    # the crates and the Rust modules: logic on a PC (the images are built by scripts/build.sh with the esp toolchain)
    module_crates=(modules/mod_system modules/mod_lora modules/mod_nan modules/mod_disc modules/mod_quic2 modules/mod_mux)
    module_crates+=(modules/mod_flash)
    RUSTC_BOOTSTRAP=1 cargo test --quiet --manifest-path modules/mod_rtest/Cargo.toml
    for crate in "${module_crates[@]}"; do
        cargo test --quiet --manifest-path "$crate/Cargo.toml"
    done
    # the host-runtime runs the modules (built for this machine) against the host table: virtual time, fixtures
    scripts/build-host-modules.sh >/dev/null
    # crates/: one workspace, one Cargo.lock (xip-abi, both runtimes, dmesh-cli)
    cargo test --quiet --manifest-path crates/Cargo.toml --workspace --exclude dmesh-cli
fi
if [[ $what == rust || $what == cli || $what == all ]]; then
    # the catalogs the CLI resolves at runtime (the same search path as mesh-cli): regenerate with a fixed version so
    # the tests read target/schemas deterministically; without the generators the catalogs must already be there.
    if [[ -n "${FVAL_GEN:-}" && -x "$FVAL_GEN" ]] || [[ -x /ws/fval/target/release/fval-gen || -x /ws/fval/target/debug/fval-gen ]] || (command -v fval-gen >/dev/null && fval-gen --help 2>&1 | grep -q -- --out-schema-dir); then
        XIP_RUNTIME_VERSION=1 scripts/gen.sh --schemas-only
    else
        echo "SKIPPED: catalogs not regenerated (no FVal 1.0 fval-gen); dmesh-cli tests need target/schemas" >&2
    fi
    # Collect failures without hiding them behind a presumed dependency diagnosis.
    # Integration targets compile here; hardware cases remain #[ignore].
    if ! MESH_SCHEMA_DIR="$ROOT/target/schemas" cargo test --quiet --manifest-path crates/Cargo.toml -p dmesh-cli; then
        echo "FAILED: dmesh-cli checks (see failure above)" >&2
        FAILURES=1
    fi
fi
if [[ $what == rv32 || $what == all ]]; then
    WASM_DEV="${WASM_DEV:-${OPT:-$HOME/opt}/wasm-dev}"
    if [[ -x "$WASM_DEV/bin/rustc" && -d "$WASM_DEV/lib/rustlib/src/rust/library/vendor" ]]; then
        scripts/check-rv32-static.sh
    elif [[ $what == rv32 ]]; then
        echo "ERROR: rv32 checks require $WASM_DEV nightly toolchain and rust-src" >&2
        exit 1
    else
        echo "SKIPPED: rv32 static checks (no $WASM_DEV nightly toolchain/rust-src)"
    fi
fi
if [[ $what == qemu || $what == all ]]; then
    WASM_DEV="${WASM_DEV:-${OPT:-$HOME/opt}/wasm-dev}"
    if [[ -x "$WASM_DEV/bin/rustc" && -d "$WASM_DEV/lib/rustlib/src/rust/library/vendor" ]] \
        && (command -v qemu-system-riscv32 >/dev/null || [[ -x "${SIM_DEV:-${OPT:-$HOME/opt}/sim-dev}/bin/qemu-system-riscv32" ]]); then
        scripts/run-rv32-qemu.sh
    elif [[ $what == qemu ]]; then
        echo "ERROR: qemu checks require $WASM_DEV and qemu-system-riscv32" >&2
        exit 1
    else
        echo "SKIPPED: rv32 QEMU checks (no $WASM_DEV or qemu-system-riscv32)"
    fi
fi
if [[ $what == gpu-lavapipe || $what == all ]]; then
    WASM_DEV="${WASM_DEV:-${OPT:-$HOME/opt}/wasm-dev}"
    GPU_DEV="${GPU_DEV:-${OPT:-$HOME/opt}/gpu-dev}"
    CLSPV_ROOT="${CLSPV_ROOT:-${OPT:-$HOME/opt}/clspv}"
    if [[ -x "$WASM_DEV/bin/rustc" && -x "$CLSPV_ROOT/bin/clspv" && -f "$GPU_DEV/share/vulkan/icd.d/lvp_icd.x86_64.json" && -f "$GPU_DEV/share/vulkan/explicit_layer.d/VkLayer_khronos_validation.json" ]]; then
        scripts/run-gpu-lavapipe.sh
    elif [[ $what == gpu-lavapipe ]]; then
        echo "ERROR: gpu-lavapipe checks require wasm-dev, clspv, and gpu-dev Lavapipe+validation" >&2
        exit 1
    else
        echo "SKIPPED: gpu-lavapipe checks (missing wasm-dev, clspv, or gpu-dev Lavapipe/validation)"
    fi
fi
if [[ $what == python || $what == all ]]; then
    python3 -m unittest discover -s tests -p 'test_*.py'
fi
if [[ $FAILURES != 0 ]]; then
    echo "test-host: requested groups finished with failures above" >&2
    exit 1
fi
