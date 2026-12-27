#!/usr/bin/env bash
# Build host musl binaries by default, or firmware / WASM targets.
# Auto-sources rust-dev / esp-dev / wasm-dev from ~/opt (or /mnt, /opt) when tools are missing.
# XIP_FLASH_MB=<4|8|16> selects the partition table and flash size of Main and Stage2.
# For S3 16 MB it also enables 8 MB octal PSRAM (XIP_PSRAM=0 opts out).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-true}"
export RUSTUP_AUTO_INSTALL=0
export IDF_COMPONENT_MANAGER=0

TARGET="${XIP_HOST_TARGET:-x86_64-unknown-linux-musl}"
RELEASE="${CARGO_TARGET_DIR:-target/crates}/$TARGET/release"

use_env() {
    local env=$1 ref=$2 check=${3:-} p
    [[ -n $check ]] && command -v "$check" >/dev/null 2>&1 && return 0
    for p in "${HOME:-}/opt/$env/bin/activate" "/mnt/$env/bin/activate" "/opt/$env/bin/activate"; do
        if [[ -r $p ]]; then . "$p"; return 0; fi
    done
    printf 'Missing %s. Setup:\n  nix build %s -o ~/opt/%s\n' "$env" "$ref" "$env" >&2
    return 1
}

USAGE='Usage: scripts/build.sh [build|dist|cfs|wasm|host|esp32|esp32s3|esp32c6|all] [PART]'

build() {
    local locked=(--locked)
    use_env rust-dev "github:costinm/ssh-mesh?dir=devenv#rust-dev" cargo
    [[ -f .cargo/config.toml ]] && grep -q '^# BEGIN LOCAL DEV OVERRIDE$' .cargo/config.toml 2>/dev/null && locked=()
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target/crates}" \
    RUSTFLAGS="${RUSTFLAGS:--C target-feature=+crt-static}" \
    CC_x86_64_unknown_linux_musl="${CC_x86_64_unknown_linux_musl:-musl-gcc}" \
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER:-musl-gcc}" \
    cargo build "${locked[@]}" --release --target "$TARGET" \
        --manifest-path crates/Cargo.toml -p dmesh-cli --bin dmesh-cli -p xip-runtime-host --bin xip-host
}

dist() {
    local dest="${1:-target/dist}"
    rm -rf "$dest"
    install -Dm755 -t "$dest/bin" "$RELEASE/dmesh-cli" "$RELEASE/xip-host"
    install -Dm644 crates/dmesh-cli/schemas/lmesh/tools.json "$dest/share/mesh/schemas/lmesh/1/tools.json"
    if [[ -d target/schemas ]]; then
        cp -a target/schemas/. "$dest/share/mesh/schemas/"
    fi
}

cfs() {
    local image="${1:-dmesh-cli}"
    dist
    PATH="$PATH:${HOME:-}/opt/cfs/bin:/mnt/cfs/bin:/opt/cfs/bin" \
        command cfs import --normalize --image "$image" target/dist
}

build_host() {
    local locked=(--locked)
    [[ -f .cargo/config.toml ]] && grep -q '^# BEGIN LOCAL DEV OVERRIDE$' .cargo/config.toml 2>/dev/null && locked=()
    if [[ $1 == all || $1 == cli ]]; then scripts/build-cli.sh; fi
    if [[ $1 == all || $1 == runtime ]]; then
        use_env rust-dev "github:costinm/ssh-mesh?dir=devenv#rust-dev" cargo
        cargo build "${locked[@]}" --manifest-path crates/xip-runtime-host/Cargo.toml --bin xip-host
    fi
    if [[ $1 == all || $1 == modules ]]; then scripts/build-host-modules.sh; fi
}

cmd="${1:-build}"
case "$cmd" in
    --help|-h) echo "$USAGE"; exit 0 ;;
    build) [[ $# -le 1 ]] || { echo "$USAGE" >&2; exit 2; }; build; exit 0 ;;
    dist) shift; dist "$@"; exit 0 ;;
    cfs) shift; cfs "$@"; exit 0 ;;
    wasm) shift; exec scripts/build-host-modules.sh "$@" ;;
    host)
        part="${2:-all}"
        [[ $# -le 2 ]] || { echo "$USAGE" >&2; exit 2; }
        case "$part" in all|cli|runtime|modules) ;; *) echo "unknown host target: $part (all, cli, runtime or modules)" >&2; exit 2 ;; esac
        build_host "$part"
        exit 0
        ;;
    esp32|esp32s3|esp32c6|all)
        cpus="$cmd"
        part="${2:-all}"
        [[ $# -le 2 ]] || { echo "$USAGE" >&2; exit 2; }
        ;;
    *) echo "$USAGE" >&2; exit 2 ;;
esac

case "$cpus" in esp32|esp32s3|esp32c6|all) ;; *) echo "unknown chip: $cpus" >&2; exit 2 ;; esac
case "$part" in
    all|stage2|main) ;;
    mod_*)
        [[ -d modules/$part ]] || { echo "unknown module: $part" >&2; exit 2; }
        [[ -f modules/$part/Cargo.toml || -f modules/$part/$part.c ]] || { echo "no module sources: modules/$part/" >&2; exit 2; }
        ;;
    *) echo "unknown build target: $part (all, stage2, main or mod_NAME)" >&2; exit 2 ;;
esac
if [[ $cpus == all ]]; then
    # Explicit firmware subsets (all main, all stage2, all mod_NAME) stay firmware-only.
    [[ $part != all ]] || build_host all
    cpus="esp32 esp32s3 esp32c6"
fi
use_env esp-dev "path:devenv#esp-dev" idf.py

# ESP-IDF rejects a cached Python path after the SDK has moved.
prepare_idf_build() {
    python - "$1" <<'PY'
from pathlib import Path
import shutil
import sys

build = Path(sys.argv[1])
cache = build / "CMakeCache.txt"
if cache.is_file():
    for line in cache.read_text().splitlines():
        if line.startswith("PYTHON:"):
            cached = line.split("=", 1)[1]
            if cached != sys.executable:
                print(f"SDK Python changed; recreating {build}", flush=True)
                shutil.rmtree(build)
            break
PY
}

table=4mb; flashsize=""
case "${XIP_FLASH_MB:-}" in
    "") ;;
    4|8|16) table=${XIP_FLASH_MB}mb; flashsize=CONFIG_ESPTOOLPY_FLASHSIZE_${XIP_FLASH_MB}MB=y ;;
    *) echo "XIP_FLASH_MB: 4, 8 or 16 (got ${XIP_FLASH_MB})" >&2; exit 2 ;;
esac
[[ -f boot/partitions/$table.csv ]] || { echo "no partition table: boot/partitions/$table.csv" >&2; exit 2; }
[[ -n $flashsize ]] && { mkdir -p target/out; echo "$flashsize" > "target/out/flashsize-$table.defaults"; }
if [[ $table == 16mb ]]; then
    mkdir -p target/out
    printf 'CONFIG_SPIRAM=y\nCONFIG_SPIRAM_MODE_OCT=y\nCONFIG_SPIRAM_TYPE_AUTO=y\nCONFIG_SPIRAM_SPEED_80M=y\nCONFIG_SPIRAM_IGNORE_NOTFOUND=y\n' > "target/out/psram-$table.defaults"
fi

for cpu in $cpus; do
    out=target/out/$cpu
    mkdir -p "$out/modules"
    if [[ $part == all || $part == main ]]; then
        defaults="$PWD/sdkconfig.defaults"
        [[ -f sdkconfig.$cpu.defaults ]] && defaults="$defaults;$PWD/sdkconfig.$cpu.defaults"
        [[ -n $flashsize ]] && defaults="$defaults;$PWD/target/out/flashsize-$table.defaults"
        [[ $cpu == esp32s3 && $table == 16mb && ${XIP_PSRAM:-1} != 0 ]] && defaults="$defaults;$PWD/target/out/psram-$table.defaults"
        main_profile=${XIP_BLE_PROFILE:-standard}
        [[ $main_profile == */* ]] && profile=$main_profile || profile=$PWD/components/xip_ble/profiles/$main_profile.defaults
        [[ -f $profile ]] || { echo "missing BLE profile: $profile" >&2; exit 1; }
        version=${XIP_RUNTIME_VERSION:-$(( $(date +%s) - 1735689600 ))}
        [[ $version =~ ^[0-9]+$ ]] || { echo "XIP_RUNTIME_VERSION must be a number (got $version)" >&2; exit 2; }
        rm -f "$out/main.sdkconfig"
        prepare_idf_build "$out/main-build"
        IDF_TARGET=$cpu idf.py -B "$out/main-build" -D SDKCONFIG="$PWD/$out/main.sdkconfig" -D PROJECT_VER="$version" \
            -D SDKCONFIG_DEFAULTS="$defaults;$profile" app
        grep -qxF 'CONFIG_ESPTOOLPY_FLASHMODE_DIO=y' "$out/main.sdkconfig" || { echo "$cpu main: flash driver must be DIO" >&2; exit 1; }
        cp "$out/main-build/esp-xip-modules.bin" "$out/main.bin"
        python3 tools/runtime_image.py "$out/main.bin" "$out/main-initial.bin" --marker initial
        python3 tools/runtime_image.py "$out/main.bin" "$out/main-recovery.bin" --marker recovery
    fi
    if [[ $part == all || $part == stage2 ]]; then
        cfg=$out/stage2-$table.sdkconfig
        { if [[ $cpu == esp32 ]]; then cat boot/sdkconfig.defaults; else cat "boot/sdkconfig.$cpu.defaults"; fi
          if [[ -n $flashsize ]]; then
              echo "$flashsize"
              echo "CONFIG_PARTITION_TABLE_CUSTOM_FILENAME=\"partitions/$table.csv\""
          fi
        } > "$cfg"
        rm -f "$out/stage2-$table.sdkconfig.gen"
        prepare_idf_build "$out/stage2-build"
        IDF_TARGET=$cpu idf.py -C boot -B "$out/stage2-build" -D SDKCONFIG="$PWD/$out/stage2-$table.sdkconfig.gen" -D SDKCONFIG_DEFAULTS="$PWD/$cfg" bootloader partition-table
        cp "$out/stage2-build/bootloader/bootloader.bin" "$out/stage2-$table.bin"
        cp "$out/stage2-build/partition_table/partition-table.bin" "$out/partition-table-$table.bin"
    fi
    if [[ $part == all || $part == mod_* ]]; then
        if [[ $part == all ]]; then
            rm -rf "$out/modules"
            mkdir -p "$out/modules"
            : > "$out/modules.list"
        fi
        for dir in modules/mod_*/; do
            mod=$(basename "$dir")
            [[ $part == all || $part == "$mod" ]] || continue
            if [[ ! -f $dir/Cargo.toml && ! -f $dir/$mod.c ]]; then
                [[ $part == all ]] && continue
                echo "no module sources: $dir" >&2
                exit 2
            fi
            case "$mod" in mod_qlink|mod_mux) [[ $part == "$mod" ]] || continue ;; esac
            version_args=()
            for kv in ${XIP_MODULE_VERSIONS:-}; do [[ ${kv%%=*} == "$mod" ]] && version_args=(--version "${kv#*=}"); done
            if [[ -f $dir/Cargo.toml ]]; then
                python3 tools/build_mod.py "$dir" --chip "$cpu" --out "$out/modules" "${version_args[@]}"
            else
                rc=0
                python3 tools/build_c_mod.py "$dir" --chip "$cpu" --out "$out/modules/$mod.dmod" "${version_args[@]}" || rc=$?
                if [[ $rc == 3 ]]; then continue; fi
                [[ $rc == 0 ]] || exit "$rc"
            fi
            case "$mod" in mod_qlink|mod_mux) ;; *)
                [[ $part != all ]] || echo "$mod $(python3 -c "import sys; sys.path.insert(0, 'tools'); import mkmod; print(mkmod.read_slots()['$mod'])")" >> "$out/modules.list"
                ;;
            esac
        done
    fi
    if [[ $part == all ]]; then
        python3 tools/partition_layout.py "$out/partition-table-$table.bin" --main-image "$out/main.bin" --modules "$out/modules.list" \
            --images "$out/modules" --out "$out/modules.txt" >/dev/null
    fi
done
(cd target/out && find . -type f \( -name '*.bin' -o -name '*.dmod' \) | sort | xargs sha256sum > SHA256SUMS)
