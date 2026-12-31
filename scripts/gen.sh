#!/usr/bin/env bash
# Generate FVal 1.0 schemas, tool catalogs, and C ABI header from canonical
# device protos in DMESH_PROTO_DIR (default ../dmesh/proto) and xip-abi.
#   scripts/gen.sh [--schemas-only]
#
# Outputs:
#   include/xip.h                                    C ABI header (cbindgen; skipped with --schemas-only)
#   crates/dmesh-cli/schemas/host/host.schema.fval   embedded host diagnostic schema
#   target/schemas/xip-<name>/<VERSION>/{schema.fval,schema.min.fval,tools.json,openapi.json}
#   target/schemas/lmesh/<VERSION>/{schema.fval,tools.json}
#
# Note: XIP vtable/shim/console Rust files (crates/xip-abi/src/*_vtable.rs, schema_data.rs,
# vt_shims.rs, modules/mod_*/src/{api,power}_gen.rs, crates/sys/src/{api_gen,tables}.rs) are
# maintained directly as Rust source; legacy API.md and API.manifest files are retired.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT

resolve_proto_dir() {
    if [ -n "${DMESH_PROTO_DIR:-}" ] && [ -d "$DMESH_PROTO_DIR" ]; then
        printf '%s\n' "$DMESH_PROTO_DIR"
        return 0
    fi
    for cand in "${DMESH_DIR:-}/proto" "../dmesh/proto" "/ws/dmesh/proto"; do
        if [ -n "$cand" ] && [ -d "$cand" ]; then
            printf '%s\n' "$cand"
            return 0
        fi
    done
    echo "dmesh proto directory not found: set DMESH_PROTO_DIR or place dmesh beside esp-xip-modules" >&2
    exit 1
}

resolve_gen() {
    if [ -n "${FVAL_GEN:-}" ] && [ -x "$FVAL_GEN" ]; then
        printf '%s\n' "$FVAL_GEN"
        return 0
    fi
    for cand in \
        /ws/rust/ssh-mesh/target/release/fval-gen \
        /ws/rust/ssh-mesh/target/debug/fval-gen \
        /ws/fval/target/release/fval-gen \
        /ws/fval/target/debug/fval-gen; do
        if [ -x "$cand" ]; then
            printf '%s\n' "$cand"
            return 0
        fi
    done
    local on_path
    on_path=$(command -v fval-gen || true)
    if [ -n "$on_path" ] && "$on_path" --help 2>&1 | grep -q -- --out-schema-dir; then
        printf '%s\n' "$on_path"
        return 0
    fi
    echo "fval-gen (FVal 1.0) not found: build fval-gen or set FVAL_GEN" >&2
    exit 1
}

proto_dir=$(resolve_proto_dir)
gen=$(resolve_gen)
"$gen" --help 2>&1 | grep -q -- --out-schema-dir || {
    echo "$gen is too old (missing --out-schema-dir): build /ws/fval's crates/fval-gen" >&2
    exit 1
}

if [[ ${1:-} != --schemas-only ]]; then
    if (cd crates/xip-abi && cbindgen --config cbindgen.toml --crate xip-abi 2>"$tmp/cbindgen.log") \
        | sed 's/\bxip_\([A-Z]\)/XIP_\1/g' > "$tmp/xip.h"; then
        mv "$tmp/xip.h" include/xip.h
    else
        cat "$tmp/cbindgen.log" >&2
        exit 1
    fi
fi

# Embedded host diagnostic schema used by dmesh-cli.
mkdir -p crates/dmesh-cli/schemas/host
"$gen" --proto "$proto_dir/host.proto" \
    --out-schema-dir "$tmp/host" \
    --out-schema-stem host
cp "$tmp/host/host.schema.fval" crates/dmesh-cli/schemas/host/host.schema.fval

# Unified service schema cache layout for mesh and dmesh-cli:
# `target/schemas/xip-<name>/<VERSION>/{schema.fval,schema.min.fval,tools.json,openapi.json}`.
version=${XIP_RUNTIME_VERSION:-$(( $(date +%s) - 1735689600 ))}
[[ $version =~ ^[0-9]+$ ]] || { echo "XIP_RUNTIME_VERSION must be a number (got $version)" >&2; exit 2; }
XIP_PROTOS=(berry ble disc files flash host hw lora mux nan qlink quic2 rtest sys transport wasm3 wifi)
for name in "${XIP_PROTOS[@]}"; do
    proto="$proto_dir/$name.proto"
    [ -f "$proto" ] || { echo "missing canonical device proto: $proto" >&2; exit 1; }
    dest="target/schemas/xip-$name/$version"
    mkdir -p "$dest"
    "$gen" --proto "$proto" \
        --out-schema-dir "$tmp/out-$name" \
        --out-schema-stem schema \
        --out-tools "$dest/tools.json" \
        --out-openapi "$dest/openapi.json"
    cp "$tmp/out-$name/schema.schema.fval" "$dest/schema.fval"
    cp "$tmp/out-$name/schema.min.fval" "$dest/schema.min.fval"
done

mkdir -p "target/schemas/lmesh/$version"
if [ -f crates/dmesh-cli/schemas/lmesh/schema.fval ]; then
    cp crates/dmesh-cli/schemas/lmesh/schema.fval "target/schemas/lmesh/$version/schema.fval"
fi
if [ -f crates/dmesh-cli/schemas/lmesh/tools.json ]; then
    cp crates/dmesh-cli/schemas/lmesh/tools.json "target/schemas/lmesh/$version/tools.json"
fi
