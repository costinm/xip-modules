#!/usr/bin/env bash
# Build and stage this checkout's CLI and matching catalogs on the local PATH.
set -euo pipefail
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
use_env() {
    local env=$1 ref=$2 check=${3:-} p
    [[ -n $check ]] && command -v "$check" >/dev/null 2>&1 && return 0
    for p in "${OPT:-}" "${HOME:-}/opt" /opt; do
        [[ -n $p && -r "$p/$env/bin/activate" ]] && { . "$p/$env/bin/activate"; return 0; }
    done
    printf 'Missing %s. Setup:\n  nix build %s -o ~/opt/%s\n' "$env" "$ref" "$env" >&2
    return 1
}
use_env rust-dev "github:costinm/ssh-mesh?dir=devenv#rust-dev" cargo
_gen=$(command -v fval-gen || command -v mesh-api-gen || true)
if [ -z "$_gen" ] || ! "$_gen" --help 2>&1 | grep -q -- --out-xip-vtable || ! "$_gen" --help 2>&1 | grep -q -- --out-proto; then
    for _cand in /ws/fval/target/release /ws/fval/target/debug; do
        if [ -x "$_cand/fval-gen" ]; then
            export PATH="$_cand:$PATH"
            _gen="$_cand/fval-gen"
            break
        fi
    done
fi
if command -v cbindgen >/dev/null && [ -n "$_gen" ]; then
    if [ -f "$ROOT/api/generated/host.api.json" ]; then
        XIP_RUNTIME_VERSION="${XIP_RUNTIME_VERSION:-1}" scripts/gen.sh --schemas-only
    else
        XIP_RUNTIME_VERSION="${XIP_RUNTIME_VERSION:-1}" scripts/gen.sh
    fi
fi
cargo build --manifest-path crates/dmesh-cli/Cargo.toml "${cargo_flags[@]}"
cargo_target="${CARGO_TARGET_DIR:-$ROOT/crates/target}"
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
export MESH_SCHEMA_DIR="${MESH_SCHEMA_DIR:-$package/share/mesh/schemas}"
exec "$package/bin/.dmesh-cli-real" "$@"
WRAPPER
chmod +x "$package/bin/dmesh-cli.new"
mv "$package/bin/dmesh-cli.new" "$package/bin/dmesh-cli"
link="$ROOT/target/nix/dmesh-cli"
if [[ -e $link && ! -L $link ]]; then
    echo "Refusing to replace directory $link" >&2
    exit 1
fi
ln -sfn "$package" "$link"
printf 'CLI ready: %s\n' "$link/bin/dmesh-cli"
