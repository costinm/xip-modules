#!/usr/bin/env bash
# The only online step in the two-command development build.
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ $# -gt 1 || ${1:-} == --help || ${1:-} == -h ]]; then
    echo "Usage: setup-dev.sh [DIR] (default: ~/opt)"
    [[ $# -le 1 ]] && exit 0 || exit 2
fi
mkdir -p "${1:-${DEV_ROOT:-$HOME/opt}}"
export DEV_ROOT="$(cd "${1:-${DEV_ROOT:-$HOME/opt}}" && pwd)"
ssh="${SSH_MESH_DIR:-$REPO/../ssh-mesh}"
if [[ ! -f "$ssh/scripts/setup-dev.sh" ]]; then ssh="$REPO/../rust/ssh-mesh"; fi
[[ -f "$ssh/scripts/setup-dev.sh" ]] || { echo "Set SSH_MESH_DIR to an ssh-mesh checkout" >&2; exit 1; }
export SSH_MESH_DIR="$(cd "$ssh" && pwd -P)"
export DMESH_DIR="${DMESH_DIR:-$REPO/../dmesh}"
[[ -f "$DMESH_DIR/Cargo.toml" ]] || { echo "Set DMESH_DIR to a dmesh checkout" >&2; exit 1; }
export SSH_MESH_DEV="${SSH_MESH_DEV:-$DEV_ROOT/ssh-mesh-dev}"
export XIP_ESP_ROOT="${XIP_ESP_ROOT:-$DEV_ROOT/esp-idf}"
export ESP_DEV="${ESP_DEV:-$DEV_ROOT/esp-dev}"
export WASM_DEV="${WASM_DEV:-$DEV_ROOT/wasm-dev}"
export GPU_DEV="${GPU_DEV:-$DEV_ROOT/gpu-dev}"
export SIM_DEV="${SIM_DEV:-$DEV_ROOT/sim-dev}"
export CLSPV_ROOT="${CLSPV_ROOT:-$DEV_ROOT/clspv}"
bash "$SSH_MESH_DIR/scripts/setup-dev.sh" "$DEV_ROOT"
mkdir -p "$REPO/target"
{
    printf 'export DEV_ROOT=${DEV_ROOT:-%q}\n' "$DEV_ROOT"
    printf 'export SSH_MESH_DIR=${SSH_MESH_DIR:-%q}\n' "$SSH_MESH_DIR"
    printf 'export DMESH_DIR=${DMESH_DIR:-%q}\n' "$(cd "$DMESH_DIR" && pwd -P)"
    printf 'export SSH_MESH_DEV=${SSH_MESH_DEV:-%q}\n' "$SSH_MESH_DEV"
    printf 'export RUST_SDK_ROOT=${RUST_SDK_ROOT:-%q}\n' "${RUST_SDK_ROOT:-$DEV_ROOT/rust}"
    printf 'export XIP_ESP_ROOT=${XIP_ESP_ROOT:-%q}\n' "$XIP_ESP_ROOT"
    printf 'export ESP_DEV=${ESP_DEV:-%q}\n' "$ESP_DEV"
    printf 'export WASM_DEV=${WASM_DEV:-%q}\n' "$WASM_DEV"
    printf 'export GPU_DEV=${GPU_DEV:-%q}\n' "$GPU_DEV"
    printf 'export SIM_DEV=${SIM_DEV:-%q}\n' "$SIM_DEV"
    printf 'export CLSPV_ROOT=${CLSPV_ROOT:-%q}\n' "$CLSPV_ROOT"
} > "$REPO/target/setup-env.sh"
bash "$REPO/scripts/esp-deps.sh"
export NIX_CONFIG="${NIX_CONFIG:-experimental-features = nix-command flakes}"
nix build "$REPO#wasm-dev" --out-link "$WASM_DEV"
nix build "$REPO#gpu-dev" --out-link "$GPU_DEV"
# Re-run workspace setup to link the newly installed ESP Rust toolchain.
bash "$SSH_MESH_DIR/scripts/setup-dev.sh" "$DEV_ROOT"
(
    cd "$REPO"
    . ./env.sh
    export CARGO_NET_OFFLINE=false
    # Fetch only repository Rust projects, never SDKs or previous build trees.
    for manifest in crates/Cargo.toml main-rs/Cargo.toml modules/*/Cargo.toml; do
        [[ -f "$manifest" ]] || continue
        cargo fetch --manifest-path "$manifest"
    done
)
echo "Ready. Run ./scripts/build.sh."
