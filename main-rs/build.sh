#!/usr/bin/env bash
# Build the Rust main for one chip with the ESP Rust toolchain (auto-sources esp-dev from ~/opt, /mnt, /opt if needed).
#   build.sh [esp32c6|esp32|esp32s3]        default esp32c6; ELF and .bin under target/main-rs/<target>/release/
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
XIP_REPO="$(cd "$HERE/.." && pwd)"
use_env() {
    local env=$1 ref=$2 check=${3:-} p
    [[ -n $check ]] && command -v "$check" >/dev/null 2>&1 && return 0
    for p in "${HOME:-}/opt/$env/bin/activate" "/mnt/$env/bin/activate" "/opt/$env/bin/activate"; do
        if [[ -r $p ]]; then . "$p"; return 0; fi
    done
    printf 'Missing %s. Setup:\n  nix build %s -o ~/opt/%s\n' "$env" "$ref" "$env" >&2
    return 1
}
if [[ -z "${XIP_RUST_ESP_BIN:-}" || ! -x "$XIP_RUST_ESP_BIN/cargo" ]]; then
    use_env esp-dev "path:devenv#esp-dev" || exit 1
fi
export PATH="$XIP_RUST_ESP_BIN:$PATH"
for clang_lib in "$XIP_ESP_ROOT"/rustup/toolchains/esp/xtensa-esp32-elf-clang/*/esp-clang/lib/libclang.so; do
    if [ -e "$clang_lib" ]; then
        export LIBCLANG_PATH="${clang_lib%/libclang.so}"
        break
    fi
done
# Reuse the selected SDK tool installation; embuild must not bootstrap another
# SDK Python environment inside the source tree.
export ESP_IDF_TOOLS_INSTALL_DIR=fromenv
export CARGO_TARGET_DIR="${XIP_MAIN_RS_TARGET_DIR:-$XIP_REPO/target/main-rs}"
cpu="${1:-esp32c6}"
case "$cpu" in
    esp32c6) target=riscv32imac-esp-espidf ;;
    esp32) target=xtensa-esp32-espidf ;;
    esp32s3) target=xtensa-esp32s3-espidf ;;
    *) echo "usage: build.sh [esp32c6|esp32|esp32s3]" >&2; exit 2 ;;
esac
# the partition table by absolute path: ESP-IDF resolves a relative one inside its generated project
mkdir -p "$CARGO_TARGET_DIR"
printf 'CONFIG_PARTITION_TABLE_CUSTOM_FILENAME="%s"\n' "$XIP_REPO/partitions.csv" > "$CARGO_TARGET_DIR/partition.defaults"
defaults="$XIP_REPO/sdkconfig.defaults"
[ ! -f "$XIP_REPO/sdkconfig.$cpu.defaults" ] || defaults="$defaults;$XIP_REPO/sdkconfig.$cpu.defaults"
main_profile=${XIP_BLE_PROFILE:-standard}
[[ $main_profile == */* ]] && profile=$main_profile || profile=$XIP_REPO/components/xip_ble/profiles/$main_profile.defaults
[[ -f $profile ]] || { echo "missing BLE profile: $profile" >&2; exit 1; }
profile=$(realpath "$profile")
export ESP_IDF_SDKCONFIG_DEFAULTS="$defaults;$profile;$CARGO_TARGET_DIR/partition.defaults"
cd "$HERE"
cargo build --release --target "$target"
python3 -m esptool --chip "${1:-esp32c6}" elf2image --flash-mode dio --flash-freq 80m \
    --flash-size 4MB --output "$CARGO_TARGET_DIR/$target/release/xip-main.bin" \
    "$CARGO_TARGET_DIR/$target/release/xip-main"

python3 "$XIP_REPO/tools/partition_layout.py" "$XIP_REPO/partitions.csv" \
    --main-image "$CARGO_TARGET_DIR/$target/release/xip-main.bin" >/dev/null
