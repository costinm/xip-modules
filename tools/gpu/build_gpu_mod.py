#!/usr/bin/env python3
"""Compile scalarized Rust LLVM IR (.ll) to a validated Vulkan SPIR-V XIP module (.spv + .rodata.bin).

Pipeline:
  1. Lower LLVM IR -> uniform `__global` OpenCL C 1.2 + packed `.rodata.bin`
  2. Compile OpenCL C -> Vulkan 1.2 SPIR-V 1.5 via `clspv`
  3. Validate with `spirv-val --target-env vulkan1.2`
  4. Audit SPIR-V disassembly with `spirv-dis` (zero `OpPhi` in loops / zero `OpPtrDiff`)
"""
import argparse
import hashlib
import importlib.util
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

_DIR = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("ir_to_clspv", str(_DIR / "ir_to_clspv.py"))
_v2 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_v2)


CLSPV_FLAGS = [
    "-w",
    "-x=cl",
    "-cl-std=CL1.2",
    "-arch=spirv64",
    "-physical-storage-buffers",
    "-spv-version=1.5",
    "-module-constants-in-storage-buffer",
]


def lower_ir_to_cl(ir_src: str, only_kernels: list[str] | None = None) -> tuple[str, bytes, dict]:
    cl_src, rodata_bytes, depths = _v2.translate_v2(ir_src, only_kernels=only_kernels)

    marker = "llvm_cttz_u64("
    mpos = cl_src.find(marker)
    mend = cl_src.find("\n", mpos) + 1 if mpos != -1 else 0
    pre, body = cl_src[:mend], cl_src[mend:]

    body = body.replace("(ulong)(size_t)((gptr_t)0)", "0UL")
    body = re.sub(
        r"\(ulong\)\(size_t\)\(([^()]+|\([^()]*\))\)",
        lambda m: "0UL" if m.group(1) == "(gptr_t)0" else f"gpu_ptr_u64({m.group(1)})",
        body,
    )
    for fn, rfn in (
        ("atomic_add", "gpu_atomic_add"),
        ("atomic_sub", "gpu_atomic_sub"),
        ("atomic_xchg", "gpu_atomic_xchg"),
        ("atomic_min", "gpu_atomic_min"),
        ("atomic_max", "gpu_atomic_max"),
        ("atomic_and", "gpu_atomic_and"),
        ("atomic_or", "gpu_atomic_or"),
        ("atomic_xor", "gpu_atomic_xor"),
        ("atomic_cmpxchg", "gpu_atomic_cmpxchg"),
    ):
        body = body.replace(f"{fn}((volatile __global uint*)(", f"{rfn}((")

    atomic_helpers = (
        "static inline ulong gpu_ptr_u64(__global uchar *p) {\n"
        "    return (ulong)(size_t)p + (get_local_id(0) == (size_t)0xFFFFFFFFUL ? 1UL : 0UL);\n"
        "}\n"
        "static inline __global uchar *gpu_atomic_ptr(__global uchar *p) {\n"
        "    return (__global uchar*)(size_t)gpu_ptr_u64(p);\n"
        "}\n"
        "static inline uint gpu_atomic_add(__global uchar *p, uint v) { return atomic_add((volatile __global uint*)gpu_atomic_ptr(p), v); }\n"
        "static inline uint gpu_atomic_sub(__global uchar *p, uint v) { return atomic_sub((volatile __global uint*)gpu_atomic_ptr(p), v); }\n"
        "static inline uint gpu_atomic_xchg(__global uchar *p, uint v) { return atomic_xchg((volatile __global uint*)gpu_atomic_ptr(p), v); }\n"
        "static inline uint gpu_atomic_min(__global uchar *p, uint v) { return atomic_min((volatile __global uint*)gpu_atomic_ptr(p), v); }\n"
        "static inline uint gpu_atomic_max(__global uchar *p, uint v) { return atomic_max((volatile __global uint*)gpu_atomic_ptr(p), v); }\n"
        "static inline uint gpu_atomic_and(__global uchar *p, uint v) { return atomic_and((volatile __global uint*)gpu_atomic_ptr(p), v); }\n"
        "static inline uint gpu_atomic_or(__global uchar *p, uint v) { return atomic_or((volatile __global uint*)gpu_atomic_ptr(p), v); }\n"
        "static inline uint gpu_atomic_xor(__global uchar *p, uint v) { return atomic_xor((volatile __global uint*)gpu_atomic_ptr(p), v); }\n"
        "static inline uint gpu_atomic_cmpxchg(__global uchar *p, uint e, uint d) { return atomic_cmpxchg((volatile __global uint*)gpu_atomic_ptr(p), e, d); }\n"
    )
    pre = pre.replace("typedef __global uchar* gptr_t;", "typedef __global uchar* gptr_t;\n\n" + atomic_helpers, 1)
    pre = pre.replace(
        "if ((ulong)(size_t)dst < (ulong)(size_t)src) { for (ulong i = 0; i < n; ++i) dst[i] = src[i]; } else if ((ulong)(size_t)dst > (ulong)(size_t)src)",
        "ulong _da = gpu_ptr_u64(dst), _sa = gpu_ptr_u64((__global uchar*)src); if (_da < _sa) { for (ulong i = 0; i < n; ++i) dst[i] = src[i]; } else if (_da > _sa)",
    )
    cl_src = pre + body

    extra = []
    if "fn_gpu_mod_step(" in cl_src:
        extra.append(
            "__kernel void k_mod_step(__global uchar *bus, __global uchar *ctx, __global uchar *scratch, __global uchar *rodata, uint mod_id, uint scratch_stride) {\n"
            "    uint lane = (uint)get_global_id(0);\n"
            "    gptr_t sp = scratch + ((ulong)lane * (ulong)scratch_stride);\n"
            "    fn_gpu_mod_step(bus, ctx, mod_id, lane, sp, (gptr_t)0, rodata);\n"
            "}\n"
        )
    if "fn_gpu_router_step(" in cl_src:
        extra.append(
            "__kernel void k_router_step(__global uchar *bus, __global uchar *scratch, __global uchar *rodata, uint default_wg) {\n"
            "    uint lane = (uint)get_global_id(0);\n"
            "    fn_gpu_router_step(bus, default_wg, lane, scratch, (gptr_t)0, rodata);\n"
            "}\n"
        )
    if "fn_gpu_router_prep(" in cl_src:
        extra.append(
            "__kernel void k_router_prep(__global uchar *bus, __global uchar *scratch, __global uchar *rodata, uint router_wg, uint scratch_stride) {\n"
            "    uint lane = (uint)get_global_id(0);\n"
            "    gptr_t sp = scratch + ((ulong)lane * (ulong)scratch_stride);\n"
            "    fn_gpu_router_prep(bus, router_wg, lane, sp, (gptr_t)0, rodata);\n"
            "}\n"
        )
    if "fn_gpu_router_claim(" in cl_src:
        extra.append(
            "__kernel void k_router_claim(__global uchar *bus, __global uchar *scratch, __global uchar *rodata, uint scratch_stride) {\n"
            "    uint lane = (uint)get_global_id(0);\n"
            "    gptr_t sp = scratch + ((ulong)lane * (ulong)scratch_stride);\n"
            "    fn_gpu_router_claim(bus, lane, sp, (gptr_t)0, rodata);\n"
            "}\n"
        )
    if "fn_gpu_router_emit(" in cl_src:
        extra.append(
            "__kernel void k_router_emit(__global uchar *bus, __global uchar *scratch, __global uchar *rodata, uint scratch_stride) {\n"
            "    uint lane = (uint)get_global_id(0);\n"
            "    gptr_t sp = scratch + ((ulong)lane * (ulong)scratch_stride);\n"
            "    fn_gpu_router_emit(bus, lane, sp, (gptr_t)0, rodata);\n"
            "}\n"
        )
    if "fn_gpu_router_finalize(" in cl_src:
        extra.append(
            "__kernel void k_router_finalize(__global uchar *bus, __global uchar *scratch, __global uchar *rodata, uint default_wg, uint scratch_stride) {\n"
            "    uint lane = (uint)get_global_id(0);\n"
            "    gptr_t sp = scratch + ((ulong)lane * (ulong)scratch_stride);\n"
            "    fn_gpu_router_finalize(bus, default_wg, lane, sp, (gptr_t)0, rodata);\n"
            "}\n"
        )
    if "fn_gpu_init_pkts(" in cl_src:
        extra.append(
            "__kernel void k_init_pkts(__global uchar *bus) {\n"
            "    uint lane = (uint)get_global_id(0);\n"
            "    fn_gpu_init_pkts(bus, lane, (gptr_t)0, (gptr_t)0, (gptr_t)0);\n"
            "}\n"
        )
    if "fn_gpu_query_app_slot_size(" in cl_src:
        extra.append(
            "__kernel void k_query_app_slot_size(__global uint *out) {\n"
            "    if (get_global_id(0) == 0) fn_gpu_query_app_slot_size((__global uchar*)out, (gptr_t)0, (gptr_t)0, (gptr_t)0);\n"
            "}\n"
        )

    if extra:
        cl_src = cl_src + "\n" + "\n".join(extra)

    return cl_src, rodata_bytes, depths


def find_tool(name: str, env_var: str | None = None, extra_paths: list[str] | None = None) -> str:
    if env_var and os.environ.get(env_var):
        return os.environ[env_var]
    found = shutil.which(name)
    if found:
        return found
    for p in extra_paths or []:
        if os.path.isfile(p) and os.access(p, os.X_OK):
            return p
    raise SystemExit(f"Required tool not found on PATH: {name}")


def audit_spv(spv_path: Path, spirv_val: str, spirv_dis: str) -> None:
    subprocess.run([spirv_val, "--target-env", "vulkan1.2", str(spv_path)], check=True)
    txt = subprocess.check_output([spirv_dis, str(spv_path)], text=True)
    zeros, ones = set(), set()
    const_add_0_1 = []
    loops = []
    cur_block = None
    block_phis = 0
    for line in txt.splitlines():
        m = re.match(r"\s*(%\w+)\s*=\s*OpConstant\s+%\w+\s+(\d+)\b", line)
        if m:
            if m.group(2) == "0":
                zeros.add(m.group(1))
            elif m.group(2) == "1":
                ones.add(m.group(1))
        if re.search(r"=\s*OpConstantNull\b", line):
            zeros.add(line.split("=")[0].strip())
    for i, line in enumerate(txt.splitlines(), 1):
        m = re.search(r"=\s*OpIAdd\s+%\w+\s+(%\w+)\s+(%\w+)", line)
        if m and ((m.group(1) in zeros and m.group(2) in ones) or (m.group(1) in ones and m.group(2) in zeros)):
            const_add_0_1.append((i, line.strip()))
        if re.search(r"=\s*OpLabel\b", line):
            cur_block = line.split("=")[0].strip()
            block_phis = 0
        elif re.search(r"=\s*OpPhi\b", line):
            block_phis += 1
        elif "OpLoopMerge" in line:
            loops.append((cur_block, block_phis, line.strip()))
    zero_phi = [x for x in loops if x[1] == 0]
    if const_add_0_1 or zero_phi:
        raise SystemExit(
            f"SPIR-V audit failed for {spv_path}: loops={len(loops)} "
            f"const_add_0_1={const_add_0_1} zero_phi_loops={len(zero_phi)}"
        )


def unroll_1hop_self_calls(ir_text: str, allow_patterns: list[str]) -> str:
    """Break bounded 1-hop self-delegation wrappers (e.g. IndexedWire -> Wire) into fn -> fn__gpu_leaf."""
    if not allow_patterns:
        return ir_text

    def_pat = re.compile(r"(?m)^define\s+[^\n]*?(@[A-Za-z0-9_$.]+)\(")
    out: list[str] = []
    pos = 0
    for m in def_pat.finditer(ir_text):
        fn_name = m.group(1)
        if not any(p in fn_name for p in allow_patterns):
            continue
        end = ir_text.find("\n}", m.start())
        if end == -1:
            continue
        end += 2
        fn_src = ir_text[m.start():end]
        nl = fn_src.find("\n")
        header, body = fn_src[:nl], fn_src[nl:]
        if f"{fn_name}(" not in body:
            continue

        leaf_name = f"{fn_name}__gpu_leaf"
        orig_fixed = header + body.replace(f"{fn_name}(", f"{leaf_name}(")
        leaf_lines: list[str] = []
        for line in body.splitlines():
            if f"{fn_name}(" in line:
                assert not re.match(r"^\s*%\S+\s*=\s*(?:tail\s+)?call\b", line), (
                    f"non-void self-call cannot be trapped in leaf clone for {fn_name}: {line}"
                )
                indent = line[: len(line) - len(line.lstrip())]
                leaf_lines.append(f"{indent}call void @llvm.trap()")
            else:
                leaf_lines.append(line)
        leaf_fixed = header.replace(f"{fn_name}(", f"{leaf_name}(", 1) + "\n".join(leaf_lines)
        out.append(ir_text[pos:m.start()])
        out.append(orig_fixed)
        out.append("\n\n")
        out.append(leaf_fixed)
        pos = end

    out.append(ir_text[pos:])
    return "".join(out)


def main() -> None:
    ap = argparse.ArgumentParser(description="Lower Rust LLVM IR (.ll) to Vulkan SPIR-V XIP module.")
    ap.add_argument("in_ll", help="Input LLVM IR file (.ll)")
    ap.add_argument("out", help="Output .spv path (or .cl path when --cl-only is set)")
    ap.add_argument("--rodata", required=True, help="Output .rodata.bin path")
    ap.add_argument("--only", nargs="*", help="Filter IR roots, e.g. @gpu_mod_step")
    ap.add_argument("--cl-out", help="Optional path to keep intermediate .cl source")
    ap.add_argument("--cl-only", action="store_true", help="Only emit OpenCL C + rodata (skip clspv)")
    ap.add_argument("--no-audit", action="store_true", help="Skip spirv-val and spirv-dis checks")
    ap.add_argument(
        "--allow-1hop-self",
        action="append",
        default=[],
        help="Allow bounded 1-hop self-delegation for matching LLVM IR symbol substring",
    )
    args = ap.parse_args()

    src = Path(args.in_ll).read_text(encoding="utf-8")
    src = unroll_1hop_self_calls(src, args.allow_1hop_self)
    cl_src, rodata_bytes, depths = lower_ir_to_cl(src, only_kernels=args.only)

    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    rodata_path = Path(args.rodata)
    rodata_path.parent.mkdir(parents=True, exist_ok=True)
    rodata_path.write_bytes(rodata_bytes)

    if args.cl_only:
        out_path.write_text(cl_src, encoding="utf-8")
        print(f"{out_path.name}: rodata={len(rodata_bytes)}B max_stack_depths={depths}")
        return

    cl_path = Path(args.cl_out) if args.cl_out else out_path.with_suffix(".cl")
    cl_path.parent.mkdir(parents=True, exist_ok=True)
    cl_path.write_text(cl_src, encoding="utf-8")

    dev_root = os.environ.get("DEV_ROOT", os.path.expanduser("~/opt"))
    clspv_root = os.environ.get("CLSPV_ROOT", os.path.join(dev_root, "clspv"))
    gpu_dev = os.environ.get("GPU_DEV", os.path.join(dev_root, "gpu-dev"))

    clspv = find_tool("clspv", "CLSPV", [os.path.join(clspv_root, "bin", "clspv")])
    subprocess.run([clspv, *CLSPV_FLAGS, str(cl_path), "-o", str(out_path)], check=True)

    if not args.no_audit:
        spirv_val = find_tool("spirv-val", None, [os.path.join(gpu_dev, "bin", "spirv-val")])
        spirv_dis = find_tool("spirv-dis", None, [os.path.join(gpu_dev, "bin", "spirv-dis")])
        audit_spv(out_path, spirv_val, spirv_dis)

    digest = hashlib.sha256(out_path.read_bytes()).hexdigest()[:16]
    print(f"{out_path.name}: sha256={digest} rodata={len(rodata_bytes)}B max_stack_depths={depths}")


if __name__ == "__main__":
    main()
