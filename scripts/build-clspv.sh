#!/usr/bin/env bash
# Install pinned (and locally patched) google/clspv into ${CLSPV_ROOT:-$HOME/opt/clspv}/bin/clspv.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
DEV_ROOT="${DEV_ROOT:-$HOME/opt}"
CLSPV_ROOT="${CLSPV_ROOT:-$DEV_ROOT/clspv}"
GPU_DEV="${GPU_DEV:-$DEV_ROOT/gpu-dev}"
CLSPV_REV="${CLSPV_REV:-386295400d012b8cc4697d4e83190e67ab87d168}"
PATCH_DIR="$REPO_DIR/tools/gpu/patches"

mkdir -p "$CLSPV_ROOT/bin"

# Verify a clspv binary is not affected by the LLVM StructurizeCFG::needPrefix dropped-PHI bug.
verify_clspv_binary() {
    local bin="$1"
    local spvdis=""
    if [[ -x "$GPU_DEV/bin/spirv-dis" ]]; then
        spvdis="$GPU_DEV/bin/spirv-dis"
    elif command -v spirv-dis >/dev/null 2>&1; then
        spvdis="$(command -v spirv-dis)"
    fi
    if [[ -z "$spvdis" ]]; then
        return 0
    fi
    local tmp
    tmp="$(mktemp -d "${TMPDIR:-/tmp}/clspv-check.XXXXXX")"
    trap 'rm -rf "$tmp"' RETURN
    cat > "$tmp/repro.cl" <<'EOF'
__kernel void k(__global uint *slots, __global uint *out, uint flag, uint target, uint n) {
    uint chosen = n;
    if (flag != 0) {
        uint k = 0;
        for (; k < n; k++) {
            if (slots[k * 16] != 0 && slots[k * 16 + 1] == target) { chosen = k; break; }
        }
        if (k >= n) { out[0] = 999; return; }
    } else {
        uint k = 0;
        for (; k < n; k++) {
            if (slots[k * 16] == 0) { chosen = k; break; }
        }
        if (k >= n) chosen = 0;
    }
    out[0] = chosen;
    slots[chosen * 16] = 1;
}
EOF
    "$bin" "$tmp/repro.cl" -o "$tmp/repro.spv" >/dev/null 2>&1 || return 1
    if "$spvdis" "$tmp/repro.spv" | grep -q "OpIAdd %uint %uint_0 %uint_1"; then
        return 1
    fi
    return 0
}

# Fast path: stage an existing local patched build if present and verified.
if [[ "${FORCE_REBUILD:-0}" != "1" ]]; then
    for candidate in \
        "$REPO_DIR/target/gpu/clspv-patched/clspv" \
        "$REPO_DIR/../mesh-gpu/target/gpu/clspv-patched/clspv" \
        "$REPO_DIR/target/gpu/clspv-build/bin/clspv" \
        "$REPO_DIR/../mesh-gpu/target/gpu/clspv-build/bin/clspv"; do
        if [[ -x "$candidate" ]] && verify_clspv_binary "$candidate"; then
            cp -f "$candidate" "$CLSPV_ROOT/bin/clspv"
            opt="$(dirname "$candidate")/clspv-opt"
            [[ -x "$opt" ]] && cp -f "$opt" "$CLSPV_ROOT/bin/clspv-opt"
            echo "INSTALLED $CLSPV_ROOT/bin/clspv (verified patched build from $candidate)"
            exit 0
        fi
    done
fi

SRC_DIR="$REPO_DIR/target/gpu/clspv-src"
BLD_DIR="$REPO_DIR/target/gpu/clspv-build"
if [[ ! -d "$SRC_DIR/.git" ]]; then
    git clone https://github.com/google/clspv.git "$SRC_DIR"
fi
git -C "$SRC_DIR" fetch origin "$CLSPV_REV" --depth 1 || true
git -C "$SRC_DIR" checkout "$CLSPV_REV"
python3 "$SRC_DIR/utils/fetch_sources.py"

if [[ -d "$PATCH_DIR" ]]; then
    for patch in "$PATCH_DIR"/*.patch; do
        [[ -f "$patch" ]] || continue
        if git -C "$SRC_DIR/third_party/llvm" apply --reverse --check "$patch" 2>/dev/null; then
            echo "Patch already applied: $(basename "$patch")"
        else
            echo "Applying LLVM patch: $(basename "$patch")"
            git -C "$SRC_DIR/third_party/llvm" apply "$patch"
        fi
    done
fi

cmake -S "$SRC_DIR" -B "$BLD_DIR" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCLSPV_SHARED_LIB=OFF \
    -DCLSPV_BUILD_TESTS=OFF \
    -DCLSPV_BUILD_SPIRV_DIS=OFF \
    -DLLVM_BUILD_TESTS=OFF \
    -DLLVM_BUILD_EXAMPLES=OFF \
    -DLLVM_BUILD_BENCHMARKS=OFF
ninja -C "$BLD_DIR" clspv
verify_clspv_binary "$BLD_DIR/bin/clspv" || {
    echo "ERROR: built clspv failed StructurizeCFG self-check" >&2
    exit 1
}
cp -f "$BLD_DIR/bin/clspv" "$CLSPV_ROOT/bin/clspv"
echo "INSTALLED $CLSPV_ROOT/bin/clspv (rev=$CLSPV_REV, patched)"
