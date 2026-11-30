#!/usr/bin/env bash
# Install pinned google/clspv into ${CLSPV_ROOT:-$HOME/opt/clspv}/bin/clspv (outside disposable target/).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
DEV_ROOT="${DEV_ROOT:-$HOME/opt}"
CLSPV_ROOT="${CLSPV_ROOT:-$DEV_ROOT/clspv}"
CLSPV_REV="${CLSPV_REV:-386295400d012b8cc4697d4e83190e67ab87d168}"

mkdir -p "$CLSPV_ROOT/bin"

# Fast path: stage an existing local build if present.
if [[ "${FORCE_REBUILD:-0}" != "1" ]]; then
    for candidate in \
        "$REPO_DIR/target/gpu/clspv-build/bin/clspv" \
        "$REPO_DIR/../mesh-gpu/target/gpu/clspv-build/bin/clspv"; do
        if [[ -x "$candidate" ]]; then
            cp -f "$candidate" "$CLSPV_ROOT/bin/clspv"
            opt="$(dirname "$candidate")/clspv-opt"
            [[ -x "$opt" ]] && cp -f "$opt" "$CLSPV_ROOT/bin/clspv-opt"
            echo "INSTALLED $CLSPV_ROOT/bin/clspv (from $candidate)"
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

cmake -S "$SRC_DIR" -B "$BLD_DIR" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCLSPV_SHARED_LIB=OFF \
    -DCLSPV_BUILD_TESTS=OFF \
    -DCLSPV_BUILD_SPIRV_DIS=OFF \
    -DLLVM_BUILD_TESTS=OFF \
    -DLLVM_BUILD_EXAMPLES=OFF \
    -DLLVM_BUILD_BENCHMARKS=OFF
ninja -C "$BLD_DIR" clspv
cp -f "$BLD_DIR/bin/clspv" "$CLSPV_ROOT/bin/clspv"
echo "INSTALLED $CLSPV_ROOT/bin/clspv (rev=$CLSPV_REV)"
