# Source from the repository root before building firmware. This file only sets build paths and environment variables;
# local sibling overrides are explicit via `scripts/dev-mode.sh on|off`. The nix tools are out-links under $ESP_DEV
# (default $HOME/opt/esp-dev); ESP-IDF and toolchains live under $HOME/opt/esp-idf (XIP_ESP_ROOT); build outputs stay under target/.

if [ -n "${BASH_SOURCE:-}" ]; then
    _em_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
else
    _em_dir="$(pwd)"
fi
export XIP_REPO="${XIP_REPO:-$_em_dir}"
if [ -f "$XIP_REPO/target/setup-env.sh" ]; then
    . "$XIP_REPO/target/setup-env.sh"
fi
export DEV_ROOT="${DEV_ROOT:-$HOME/opt}"
export RUST_SDK_ROOT="${RUST_SDK_ROOT:-$DEV_ROOT/rust}"
export WASM_DEV="${WASM_DEV:-$DEV_ROOT/wasm-dev}"
export GPU_DEV="${GPU_DEV:-$DEV_ROOT/gpu-dev}"
export SIM_DEV="${SIM_DEV:-$DEV_ROOT/sim-dev}"
export CLSPV_ROOT="${CLSPV_ROOT:-$DEV_ROOT/clspv}"
_em_target="$XIP_REPO/target"
mkdir -p "$_em_target" 2>/dev/null || true

export XIP_IDF_VERSION="v6.0.2"
# ESP-IDF and its toolchains (scripts/esp-deps.sh): one installation shared by every workspace under $HOME/opt/esp-idf, like $ESP_DEV below.
if [ -z "${XIP_ESP_ROOT:-}" ]; then
    if [ -d "$DEV_ROOT/esp-idf" ]; then
        XIP_ESP_ROOT="$DEV_ROOT/esp-idf"
    elif [ -d "$HOME/opt/esp-idf-6.0" ]; then
        XIP_ESP_ROOT="$HOME/opt/esp-idf-6.0"
    else
        XIP_ESP_ROOT="$DEV_ROOT/esp-idf"
    fi
fi
export XIP_ESP_ROOT
export IDF_SKIP_CHECK_SUBMODULES="${IDF_SKIP_CHECK_SUBMODULES:-1}"
export NIX_CONFIG="${NIX_CONFIG:-experimental-features = nix-command flakes}"
export TMPDIR="${TMPDIR:-/tmp}"

# Host tools (cmake, ninja, cbindgen, mesh-api-gen, ...): nix is used as a package manager here, not as a shell. scripts/esp-deps.sh builds
# the flake outputs into out-links: `nix build .#esp-dev --out-link $ESP_DEV` (default $HOME/opt/esp-dev) and, for dmesh-cli, lmesh, ...,
# `$ESP_DEV-dmesh`; their bin/ go on PATH. The Rust/wasm tools are the separate `wasm-dev` (modules/mod_wasm3/WASM.md). A project under active
# development can be put in front with XIP_DEV_BIN (colon separated, for example /ws/dmesh/target/debug), so its own build output wins.
# Older checkouts kept the out-links under target/nix/*: still used when present. A fresh clone with a shared ESP root can reuse the
# profile that sits next to it (<root>/../nix/esp32-profile or <root>/../nix/profile).
export SSH_MESH_DEV="${SSH_MESH_DEV:-$DEV_ROOT/ssh-mesh-dev}"
export CARGO_HOME="${CARGO_HOME:-$([ -d "${SSH_MESH_DEV}/cargo" ] && echo "${SSH_MESH_DEV}/cargo" || ([ -d "${HOME:-}/opt/rust/cargo" ] && echo "${HOME}/opt/rust/cargo" || ([ -d "${HOME:-}/.cargo" ] && echo "${HOME}/.cargo" || echo "$_em_target/cargo")))}"
export RUSTUP_HOME="${RUSTUP_HOME:-$([ -d "$RUST_SDK_ROOT/rustup" ] && echo "$RUST_SDK_ROOT/rustup" || ([ -d "$XIP_ESP_ROOT/rustup" ] && echo "$XIP_ESP_ROOT/rustup" || ([ -d "${HOME:-}/.rustup" ] && echo "${HOME}/.rustup" || echo "$XIP_ESP_ROOT/rustup")))}"
export ESP_DEV="${ESP_DEV:-$DEV_ROOT/esp-dev}"
_em_path=""
for _em_d in "$SSH_MESH_DEV/bin" "$SSH_MESH_DEV/nix/musl-armv7-toolchain/bin" "$SSH_MESH_DEV/nix/musl-aarch64-toolchain/bin" "$RUST_SDK_ROOT/cargo/bin" "$CARGO_HOME/bin" "$RUSTUP_HOME/toolchains/stable-x86_64-unknown-linux-gnu/bin" "$ESP_DEV/bin" "$ESP_DEV-dmesh/bin" "$XIP_ESP_ROOT/rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin" "$WASM_DEV/bin" "$GPU_DEV/bin" "$SIM_DEV/bin" "$CLSPV_ROOT/bin" "/nix/var/nix/profiles/default/bin" "$_em_target"/nix/*/bin; do
    [ -d "$_em_d" ] && _em_path="$_em_path:$_em_d"
done
if [ -z "$_em_path" ]; then
    for _em_d in "$XIP_ESP_ROOT/../nix/esp32-profile/bin" "$XIP_ESP_ROOT/../nix/profile/bin"; do
        [ -d "$_em_d" ] && { _em_path=":$(cd "$_em_d" && pwd)"; break; }
    done
fi
_em_cli_bin=""
[ ! -x "$_em_target/local/dmesh-cli/bin/dmesh-cli" ] || _em_cli_bin="$_em_target/local/dmesh-cli/bin:"
# The flake's tools (its python3 among them) come before the platform's /usr/bin: the scripts need the python the flake pins, not the distribution's.
export PATH="${XIP_DEV_BIN:+$XIP_DEV_BIN:}${_em_cli_bin}${_em_path#:}${_em_path:+:}/usr/bin:/bin:$PATH"
unset _em_cli_bin
unset _em_path _em_d
# Service catalogs (`api.cbor` / `tools.json` per component) use the unified cache layout:
# `$HOME/var/schemas` and `/var/schemas` by default, or `MESH_SCHEMA_DIR` when overridden.
# In a repo shell without an imported `xip-flash` schema in `$HOME/var/schemas`, fall back to `target/schemas`.
if [ -z "${MESH_SCHEMA_DIR:-}" ] && [ ! -d "${HOME:-}/var/schemas/xip-flash" ] && [ -d "$_em_target/schemas" ]; then
    export MESH_SCHEMA_DIR="$_em_target/schemas"
fi

# ESP-IDF: installed by scripts/esp-deps.sh. Skipped when a container or an
# outer shell already provides idf.py.
if [ -z "${IDF_PATH:-}" ] && [ -f "$XIP_ESP_ROOT/esp-idf/export.sh" ]; then
    export IDF_PATH="$XIP_ESP_ROOT/esp-idf"
    export IDF_TOOLS_PATH="$XIP_ESP_ROOT/espressif"
    # Put the install's own Python first: export.sh looks up the venv by the
    # running python3 version (the host python may be a different minor).
    for _em_venv in "$IDF_TOOLS_PATH"/python_env/idf*_env; do
        if [ -x "$_em_venv/bin/python" ]; then
            export IDF_PYTHON_ENV_PATH="$_em_venv"
            export PATH="$_em_venv/bin:$PATH"
        fi
    done
    # export.sh prints a banner; this fragment must stay silent.
    . "$IDF_PATH/export.sh" >/dev/null 2>&1
fi

# Sourcing again must keep SDK Python ahead of the host profile/system Python.
if [ -n "${IDF_PYTHON_ENV_PATH:-}" ] && [ -x "$IDF_PYTHON_ENV_PATH/bin/python" ]; then
    export PATH="$IDF_PYTHON_ENV_PATH/bin:$PATH"
fi

# Rust modules (tools/mkmod.py --cargo) need the esp toolchain (nightly + rust-src, Xtensa target): the one that
# comes with the shared ESP-IDF install, if it has it.
if [ -d "$RUSTUP_HOME/toolchains/esp/bin" ]; then
    export XIP_RUST_ESP_BIN="$RUSTUP_HOME/toolchains/esp/bin"
elif [ -d "$XIP_ESP_ROOT/rustup/toolchains/esp/bin" ]; then
    export XIP_RUST_ESP_BIN="$XIP_ESP_ROOT/rustup/toolchains/esp/bin"
fi

# Discover sibling dmesh / ssh-mesh checkouts if not already configured by setup-env.sh.
if [ -z "${SSH_MESH_DIR:-}" ]; then
    for _em_cand in "$XIP_REPO/../rust/ssh-mesh" "$XIP_REPO/../ssh-mesh"; do
        if [ -f "$_em_cand/crates/mesh/Cargo.toml" ]; then
            export SSH_MESH_DIR="$(cd "$_em_cand" && pwd -P)"
            break
        fi
    done
fi
if [ -z "${DMESH_DIR:-}" ]; then
    for _em_cand in "$XIP_REPO/../dmesh"; do
        if [ -f "$_em_cand/crates/dmesh-discovery/Cargo.toml" ]; then
            export DMESH_DIR="$(cd "$_em_cand" && pwd -P)"
            break
        fi
    done
fi

unset _em_venv _em_dir _em_target _em_cand
export XIP_ENV_LOADED=1
