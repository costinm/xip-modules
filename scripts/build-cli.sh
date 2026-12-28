#!/usr/bin/env bash
# Build and stage this checkout's CLI and matching catalogs on the local PATH.
set -euo pipefail
export CARGO_NET_OFFLINE=true
export RUSTUP_AUTO_INSTALL=0
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
profile=debug
cargo_flags=()
case ${1:-} in
    "") ;;
    --release) profile=release; cargo_flags+=(--release) ;;
    --help) echo "scripts/build-cli.sh [--release]"; exit 0 ;;
    *) echo "scripts/build-cli.sh [--release]" >&2; exit 2 ;;
esac
if [[ -z ${OPT:-} ]]; then
    [[ -d ${HOME:-}/opt ]] && OPT="$HOME/opt" || OPT=/opt
fi

use_env() {
    local env=$1 ref=$2 check=${3:-}
    [[ -n $check ]] && command -v "$check" >/dev/null 2>&1 && return 0
    [[ -r "$OPT/$env/bin/activate" ]] && { . "$OPT/$env/bin/activate"; return 0; }
    printf 'Missing %s. Setup:\n  nix build %s -o %s/%s\n' "$env" "$ref" "$OPT" "$env" >&2
    return 1
}
use_env rust-dev "github:costinm/ssh-mesh?dir=devenv#rust-dev" cargo
_gen=$(command -v fval-gen || command -v mesh-api-gen || true)
if [ -z "$_gen" ] || ! "$_gen" --help 2>&1 | grep -q -- --out-xip-vtable || ! "$_gen" --help 2>&1 | grep -q -- --out-proto; then
    for _cand in /ws/fval/target/release /ws/fval/target/debug /ws/rust/ssh-mesh/target/x86_64-unknown-linux-musl/release /ws/rust/ssh-mesh/target/x86_64-unknown-linux-musl/debug; do
        for _bin in fval-gen mesh-api-gen; do
            if [ -x "$_cand/$_bin" ] && "$_cand/$_bin" --help 2>&1 | grep -q -- --out-xip-vtable && "$_cand/$_bin" --help 2>&1 | grep -q -- --out-proto; then
                export PATH="$_cand:$PATH"
                _gen="$_cand/$_bin"
                break 2
            fi
        done
    done
fi
if command -v cbindgen >/dev/null && [ -n "$_gen" ]; then
    if [ -f "$ROOT/api/generated/host.api.json" ]; then
        XIP_RUNTIME_VERSION="${XIP_RUNTIME_VERSION:-1}" scripts/gen.sh --schemas-only
    else
        XIP_RUNTIME_VERSION="${XIP_RUNTIME_VERSION:-1}" scripts/gen.sh
    fi
fi
locked=(--locked)
if [[ -f .cargo/config.toml ]] && grep -q '^# BEGIN LOCAL DEV OVERRIDE$' .cargo/config.toml 2>/dev/null; then
    locked=()
fi
cargo build "${locked[@]}" --manifest-path crates/dmesh-cli/Cargo.toml "${cargo_flags[@]}"
cargo_target=$(cargo metadata --no-deps --format-version 1 --manifest-path crates/Cargo.toml | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
package="$ROOT/target/local/dmesh-cli"
schemas="$package/share/mesh/schemas"
mkdir -p "$package/bin" "$schemas/lmesh/1" "$ROOT/target/nix"
install -m755 "$cargo_target/$profile/dmesh-cli" "$package/bin/.dmesh-cli-real.new"
mv "$package/bin/.dmesh-cli-real.new" "$package/bin/.dmesh-cli-real"
rm -rf "$package/etc/schemas" "$schemas"
mkdir -p "$schemas/lmesh/1"
if [ -d target/schemas ]; then
    cp -r target/schemas/. "$schemas/"
fi
cp "$ROOT/crates/dmesh-cli/schemas/lmesh/tools.json" "$schemas/lmesh/1/tools.json"
cat > "$package/bin/dmesh-cli.new" <<'WRAPPER'
#!/usr/bin/env bash
set -euo pipefail
package=$(cd "$(dirname "$0")/.." && pwd -P)
repo=$(cd "$package/../../.." && pwd -P)
# Replace only old legacy env.sh defaults, preserving explicit catalogs.
case ${MESH_SCHEMA_DIR:-} in
    ""|"$repo/target/nix/dmesh/etc/schemas") export MESH_SCHEMA_DIR="$package/share/mesh/schemas" ;;
esac
exec "$package/bin/.dmesh-cli-real" "$@"
WRAPPER
chmod +x "$package/bin/dmesh-cli.new"
mv "$package/bin/dmesh-cli.new" "$package/bin/dmesh-cli"
link="$ROOT/target/nix/dmesh-cli"
if [[ -e $link && ! -L $link ]]; then
    echo "Refusing to replace directory $link" >&2
    exit 1
fi
if [[ -L $link && ! -f $ROOT/target/local/dmesh-cli.previous-link ]]; then
    readlink "$link" > "$ROOT/target/local/dmesh-cli.previous-link"
fi
ln -sfn "$package" "$link"
printf 'CLI ready: %s\n' "$link/bin/dmesh-cli"
