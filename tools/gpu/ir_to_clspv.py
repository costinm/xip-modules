#!/usr/bin/env python3
"""Lower scalarized panic_immediate_abort Rust LLVM IR to uniform `__global` OpenCL C 1.2 for clspv.

Supports:
- Real `.rodata` constant globals packed into `<out>.rodata.bin` addressed via `__global uchar *rodata`
- Recursive call-graph stack frame allocation (`_sp + frame_sz`) inside per-worker `__global uchar *scratch`
- Lock-free `d_heap` passed directly (eliminating program-scope mutable `__global` variables)
- Call-graph pruning (`--only step_sha256` or `step_dispatch`) so split vs megakernel `.spv`s compile cleanly
- Workgroup-size agnostic `get_global_id(0)` indexing for runtime workgroup tuning via SpecId 0
"""
import argparse
import importlib.util
import re
import struct
import sys
from pathlib import Path

_spec = importlib.util.spec_from_file_location(
    "ir_parser",
    str(Path(__file__).resolve().parent / "ir_parser.py"),
)
ir2c = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ir2c)


def decode_llvm_c_string(s: str) -> bytes:
    """Decode LLVM c\"...\" literal bytes including \\XX hex escapes."""
    assert s.startswith('c"') and s.endswith('"'), s
    inner = s[2:-1]
    out = bytearray()
    i = 0
    while i < len(inner):
        if inner[i] == "\\":
            if i + 2 < len(inner) and all(c in "0123456789ABCDEFabcdef" for c in inner[i + 1 : i + 3]):
                out.append(int(inner[i + 1 : i + 3], 16))
                i += 3
                continue
            elif i + 1 < len(inner) and inner[i + 1] == "\\":
                out.append(0x5C)
                i += 2
                continue
        out.append(ord(inner[i]))
        i += 1
    return bytes(out)


def eval_llvm_const(ty: str, init: str, ts: ir2c.TypeSys) -> bytes:
    t = ts.norm(ty)
    init = init.strip()
    sz = ts.size_of(t)
    if init in ("zeroinitializer", "undef", "poison"):
        return b"\x00" * sz
    if init.startswith('c"'):
        raw = decode_llvm_c_string(init)
        assert len(raw) == sz, f"c-string length {len(raw)} != {sz} for {t}"
        return raw
    arr = ts.is_array(t)
    if arr:
        n, elem = arr
        assert init.startswith("[") and init.endswith("]"), init
        parts = ir2c.split_top_level(init[1:-1])
        buf = bytearray()
        esz = ts.size_of(elem)
        al = ts.align_of(elem)
        stride = (esz + al - 1) // al * al
        for p in parts:
            ety, ev = ir2c.split_typed_val(p)
            b = eval_llvm_const(ety, ev, ts)
            buf.extend(b)
            if len(b) < stride:
                buf.extend(b"\x00" * (stride - len(b)))
        assert len(buf) == n * stride
        return bytes(buf)
    if ts.is_struct(t) or (init.startswith("<{") and init.endswith("}>")):
        inner = init[2:-2] if init.startswith("<{") else init[1:-1]
        packed = init.startswith("<{")
        fields = ts.parse_struct(t)
        parts = ir2c.split_top_level(inner)
        buf = bytearray()
        for fty, p in zip(fields, parts):
            _, fv = ir2c.split_typed_val(p)
            if not packed:
                al = ts.align_of(fty)
                while len(buf) % al != 0:
                    buf.append(0)
            buf.extend(eval_llvm_const(fty, fv, ts))
        while len(buf) < sz:
            buf.append(0)
        return bytes(buf)
    val = int(init, 10)
    bwidth = ts.bits(t)
    uval = val & ((1 << bwidth) - 1)
    return int(uval).to_bytes(sz, "little")


def compute_call_graph_and_stacks(funcs: list[ir2c.FuncIR], ts: ir2c.TypeSys):
    """Compute per-function alloca frames, call edges, and max static stack depth per root."""
    func_map = {f.name: f for f in funcs}
    alloca_maps: dict[str, tuple[dict[str, int], int]] = {}  # fn -> ({%var: off}, frame_bytes)
    calls_of: dict[str, set[str]] = {f.name: set() for f in funcs}

    for fn in funcs:
        cur_off = 0
        offsets: dict[str, int] = {}
        for bb in fn.blocks:
            for ln in bb.lines:
                body = ir2c.strip_md_attrs(ln)
                if "=" in body:
                    lhs, rhs = [x.strip() for x in body.split("=", 1)]
                    if rhs.startswith("tail "):
                        rhs = rhs[5:].strip()
                    if rhs.startswith("alloca "):
                        rest = rhs[7:].strip()
                        al = 16
                        m_al = re.search(r",\s*align\s+(\d+)\s*$", rest)
                        if m_al:
                            al = max(16, int(m_al.group(1)))
                            rest = rest[: m_al.start()].strip()
                        sz = max(1, ts.size_of(rest))
                        cur_off = (cur_off + al - 1) // al * al
                        offsets[lhs] = cur_off
                        cur_off += sz
                if "call " in body:
                    m_c = re.search(r"call\s+(?:spir_func\s+|fastcc\s+)?.*?\s+(@[A-Za-z0-9_$.]+)\(", body)
                    if m_c and m_c.group(1) in func_map:
                        calls_of[fn.name].add(m_c.group(1))
        frame_bytes = (cur_off + 15) // 16 * 16
        alloca_maps[fn.name] = (offsets, frame_bytes)

    def reachable(root: str) -> set[str]:
        seen: set[str] = set()
        stack = [root]
        while stack:
            n = stack.pop()
            if n in seen or n not in func_map:
                continue
            seen.add(n)
            stack.extend(calls_of[n])
        return seen

    def max_depth(fn_name: str, visiting: set[str]) -> int:
        assert fn_name not in visiting, f"recursion detected at {fn_name}"
        _, self_sz = alloca_maps[fn_name]
        nxt = visiting | {fn_name}
        child_max = max((max_depth(c, nxt) for c in calls_of[fn_name]), default=0)
        return self_sz + child_max

    return alloca_maps, calls_of, reachable, max_depth


def translate_v2(ir_text: str, only_kernels: list[str] | None = None) -> tuple[str, bytes, dict[str, int]]:
    for bad in ("@llvm.x86.", "core9panicking", "rust_begin_unwind"):
        if bad in ir_text:
            raise RuntimeError(f"forbidden symbol in Rust LLVM IR: {bad}")

    ts = ir2c.TypeSys()
    globals_list, all_funcs = ir2c.parse_module(ir_text)
    alloca_maps, _calls_of, reachable_fn, max_depth_fn = compute_call_graph_and_stacks(all_funcs, ts)

    # Determine reachable functions & worst-case stack depth
    default_roots = [
        "@query_sizes", "@step_init_heap", "@step_nop",
        "@step_cbor", "@step_sha256", "@step_aead", "@step_big_state", "@step_dispatch",
    ]
    roots = [r for r in (only_kernels if only_kernels else default_roots) if any(f.name == r for f in all_funcs)]
    keep_set: set[str] = set()
    depths: dict[str, int] = {}
    for r in roots:
        keep_set |= reachable_fn(r)
        depths[r] = max_depth_fn(r, set())
    funcs = [f for f in all_funcs if f.name in keep_set]

    # Build .rodata blob for all LLVM `constant` globals (ignore mutable HEAP_META_LO/HI; replaced by d_heap)
    rodata = bytearray()
    rodata_offs: dict[str, int] = {}
    meta_lo_sym = None
    meta_hi_sym = None
    for sym, ty, align, kind_as, init in globals_list:
        if "HEAP_META_LO" in sym:
            meta_lo_sym = sym
            continue
        if "HEAP_META_HI" in sym:
            meta_hi_sym = sym
            continue
        assert kind_as == 2, f"unexpected mutable program-scope global for clspv: {sym}"
        al = max(16, align)
        while len(rodata) % al != 0:
            rodata.append(0)
        rodata_offs[sym] = len(rodata)
        rodata.extend(eval_llvm_const(ty, init, ts))
    while len(rodata) < 64:
        rodata.append(0)

    fmangle = ir2c.NameMangler("fn_")
    func_map = {f.name: f for f in funcs}
    func_cnames: dict[str, str] = {}
    for f in funcs:
        if f.name in ("@query_sizes", "@step_init_heap", "@step_nop") or f.name.startswith("@step_"):
            func_cnames[f.name] = "fn_" + f.name.lstrip("@")
        else:
            func_cnames[f.name] = fmangle.get(f.name)

    def ts_c_type_global(ty: str) -> str:
        t = ts.norm(ty)
        if t == "ptr":
            return "gptr_t"
        return ts.c_type(t)

    def fmt_int(ty: str, tok: str) -> str:
        t = ts.norm(ty)
        if tok in ("poison", "undef"):
            return "0UL" if t in ("i64", "double") else "0U"
        if t == "float":
            if tok.startswith("0x"):
                bits = int(tok, 16)
                uval = struct.unpack("<I", struct.pack("<f", struct.unpack(">d", struct.pack(">Q", bits))[0]))[0]
            else:
                uval = struct.unpack("<I", struct.pack("<f", float(tok)))[0]
            return f"0x{uval:08x}U"
        if t == "double":
            if tok.startswith("0x"):
                uval = int(tok, 16) & 0xFFFFFFFFFFFFFFFF
            else:
                uval = struct.unpack("<Q", struct.pack("<d", float(tok)))[0]
            return f"0x{uval:016x}UL"
        if tok == "true":
            return "1"
        if tok == "false":
            return "0"
        val = int(tok, 10)
        b = ts.bits(t)
        uval = val & ((1 << b) - 1)
        if b > 32:
            return f"0x{uval:x}UL"
        if b > 16:
            return f"0x{uval:x}U"
        if b > 8:
            return f"(ushort)0x{uval:x}U"
        return f"(uchar)0x{uval:x}U"

    def resolve_const_gep(expr: str) -> str | None:
        # getelementptr [inbounds] (ty, ptr @G, idx0, idx1, ...)
        m = re.match(r"^getelementptr\s+(?:inbounds\s+)?(?:nuw\s+|nsw\s+)?\((.+)\)$", expr)
        if not m:
            return None
        parts = ir2c.split_top_level(m.group(1))
        cur_ty = ts.norm(parts[0])
        _, btok = ir2c.split_typed_val(parts[1])
        if btok not in rodata_offs:
            return None
        off = rodata_offs[btok]
        for idx_i, ip in enumerate(parts[2:]):
            _, iv = ir2c.split_typed_val(ip)
            idx_val = int(iv, 10)
            if idx_i == 0:
                esz = ts.size_of(cur_ty)
                al = ts.align_of(cur_ty)
                stride = esz if not ts.is_struct(cur_ty) else ((esz + al - 1) // al * al)
                off += idx_val * stride
            else:
                arr = ts.is_array(cur_ty)
                if arr:
                    _, elem = arr
                    esz = ts.size_of(elem)
                    al = ts.align_of(elem)
                    stride = (esz + al - 1) // al * al
                    off += idx_val * stride
                    cur_ty = elem
                elif ts.is_struct(cur_ty):
                    foff, fty = ts.field_offset(cur_ty, idx_val)
                    off += foff
                    cur_ty = fty
                else:
                    raise RuntimeError(f"bad const gep type {cur_ty}")
        return f"(v__rodata + {off}UL)"

    def fmt_val(ty: str, tok: str, vm: ir2c.NameMangler) -> str:
        t = ts.norm(ty)
        tok = tok.strip()
        if tok in ("poison", "undef"):
            if t == "ptr":
                return "(gptr_t)0"
            if ts.is_struct(t):
                ct = ts_c_type_global(t)
                return f"(({ct}){{0}})"
            return fmt_int(t, "0")
        if tok == "null":
            return "(gptr_t)0"
        if tok.startswith("%"):
            return vm.get(tok)
        if tok.startswith("@"):
            if tok in rodata_offs:
                return f"(v__rodata + {rodata_offs[tok]}UL)"
            raise RuntimeError(f"unexpected direct global ref {tok}")
        if tok.startswith("getelementptr"):
            res = resolve_const_gep(tok)
            assert res is not None, f"unhandled constant gep: {tok}"
            return res
        m_asc = re.match(
            r"^addrspacecast\s*\(\s*ptr(?:\s+addrspace\(\d+\))?\s+(@[A-Za-z0-9_$.]+)\s+to\s+ptr(?:\s+addrspace\(\d+\))?\s*\)$",
            tok,
        )
        if m_asc:
            sym = m_asc.group(1)
            assert sym in rodata_offs, sym
            return f"(v__rodata + {rodata_offs[sym]}UL)"
        m_itp = re.match(
            r"^inttoptr\s*\(\s*(i\d+)\s+(-?\d+)\s+to\s+ptr(?:\s+addrspace\(\d+\))?\s*\)$",
            tok,
        )
        if m_itp:
            ity, iv = m_itp.groups()
            return f"(gptr_t)(size_t){fmt_int(ity, iv)}"
        if tok.startswith("{") and tok.endswith("}"):
            ct = ts_c_type_global(t)
            fields = ts.parse_struct(t)
            fvals = ir2c.split_top_level(tok[1:-1])
            inits = [fmt_val(fty, ir2c.split_typed_val(fv)[1], vm) for fty, fv in zip(fields, fvals)]
            return f"(({ct}){{ {', '.join(inits)} }})"
        return fmt_int(t, tok)

    func_bodies: list[str] = []
    func_decls: list[str] = []

    for fn in funcs:
        vm = ir2c.NameMangler("v_")
        bm = ir2c.NameMangler("bb_")
        bb_labels = {bb.label: bm.get(bb.label) for bb in fn.blocks}
        ssa_types: dict[str, str] = {}
        phis_by_block: dict[str, list[tuple[str, str, list[tuple[str, str]]]]] = {
            bb.label: [] for bb in fn.blocks
        }
        alloca_offs, frame_bytes = alloca_maps[fn.name]

        for pty, pname in fn.params:
            ssa_types[pname] = ts.norm(pty)

        for bb in fn.blocks:
            for ln in bb.lines:
                body = ir2c.strip_md_attrs(ln)
                if "=" not in body:
                    continue
                lhs, rhs = [x.strip() for x in body.split("=", 1)]
                if rhs.startswith("tail "):
                    rhs = rhs[5:].strip()
                if rhs.startswith(("alloca ", "addrspacecast ", "getelementptr ", "inttoptr ")):
                    ssa_types[lhs] = "ptr"
                elif rhs.startswith("ptrtoint "):
                    ssa_types[lhs] = ts.norm(rhs.rsplit(" to ", 1)[1])
                elif rhs.startswith("load "):
                    r = rhs[5:].strip()
                    if r.startswith("atomic "):
                        r = r[7:].strip()
                    r = re.sub(r",\s*align\s+\d+.*$", "", r)
                    ssa_types[lhs] = ts.norm(r.split(", ptr")[0].strip())
                elif rhs.startswith("atomicrmw "):
                    parts = ir2c.split_top_level(rhs)
                    ssa_types[lhs] = ts.norm(ir2c.split_typed_val(parts[1])[0])
                elif rhs.startswith("cmpxchg "):
                    parts = ir2c.split_top_level(rhs)
                    ty_val = ir2c.split_typed_val(parts[1])[0]
                    ssa_types[lhs] = ts.norm(f"{{ {ty_val}, i1 }}")
                elif rhs.startswith(("icmp ", "fcmp ")):
                    ssa_types[lhs] = "i1"
                elif rhs.startswith("select "):
                    parts = ir2c.split_top_level(rhs[7:])
                    ssa_types[lhs] = ts.norm(ir2c.split_typed_val(parts[1])[0])
                elif rhs.startswith(("trunc ", "zext ", "sext ", "bitcast ")):
                    ssa_types[lhs] = ts.norm(rhs.rsplit(" to ", 1)[1])
                elif rhs.startswith("extractvalue "):
                    p0, p1 = ir2c.split_top_level(rhs[13:].strip())
                    agg_ty, _ = ir2c.split_typed_val(p0)
                    ssa_types[lhs] = ts.parse_struct(agg_ty)[int(p1)]
                elif rhs.startswith("insertvalue "):
                    parts = ir2c.split_top_level(rhs[12:])
                    ssa_types[lhs] = ts.norm(ir2c.split_typed_val(parts[0])[0])
                elif rhs.startswith("call "):
                    m_c = re.match(r"^call\s+(?:spir_func\s+|fastcc\s+)?(.*?)\s+(@[A-Za-z0-9_$.]+)\(", rhs)
                    assert m_c, rhs
                    rty = m_c.group(1).strip()
                    if rty.endswith("}") and "{" in rty:
                        rty = re.search(r"(\{[^}]+\})\s*$", rty).group(1)
                    elif rty.endswith("ptr") or re.search(r"ptr addrspace\(\d+\)$", rty):
                        rty = "ptr"
                    else:
                        rty = rty.split()[-1]
                    ssa_types[lhs] = ts.norm(rty)
                elif rhs.startswith("freeze "):
                    ty_part, _ = ir2c.split_typed_val(rhs[7:].strip())
                    ssa_types[lhs] = ts.norm(ty_part)
                elif rhs.startswith("phi "):
                    rest = rhs[4:].strip()
                    br_pos = rest.index("[")
                    pty = ts.norm(rest[:br_pos].strip())
                    ssa_types[lhs] = pty
                    br_str = rest[br_pos:]
                    incoming = []
                    for arm in re.findall(r"\[\s*(.+?)\s*,\s*(%[A-Za-z0-9_$.-]+)\s*\]", br_str):
                        incoming.append((arm[1].lstrip("%"), arm[0].strip()))
                    phis_by_block[bb.label].append((lhs, pty, incoming))
                else:
                    r = re.sub(r"^(add|sub|mul|udiv|sdiv|urem|srem|and|or|xor|shl|lshr|ashr)\s+(?:(?:nuw|nsw|exact|disjoint)\s+)*", "", rhs)
                    ty_part, _ = ir2c.split_typed_val(ir2c.split_top_level(r)[0])
                    ssa_types[lhs] = ts.norm(ty_part)

        for sty in ssa_types.values():
            ts.c_type(sty)
        ts.c_type(fn.ret_ty)

        c_ret = ts_c_type_global(fn.ret_ty)
        plist = [f"{ts_c_type_global(pty)} {vm.get(pname)}" for pty, pname in fn.params]
        plist.extend(["gptr_t v__sp", "gptr_t v__d_heap", "gptr_t v__rodata"])
        sig = f"static {c_ret} {func_cnames[fn.name]}({', '.join(plist)})"
        func_decls.append(sig + ";")

        out_lines: list[str] = [f"{sig} {{"]
        param_names = {p for _, p in fn.params}
        for avar, aoff in sorted(alloca_offs.items()):
            out_lines.append(f"    gptr_t {vm.get(avar)} = v__sp + {aoff}UL;")

        for ssa, sty in sorted(ssa_types.items()):
            if ssa in param_names or ssa in alloca_offs:
                continue
            cname = vm.get(ssa)
            ct = ts_c_type_global(sty)
            init0 = f"({ct}){{0}}" if ts.is_struct(sty) else ("(gptr_t)0" if sty == "ptr" else "0")
            out_lines.append(f"    {ct} {cname} = {init0};")

        for bb_lbl, phi_list in phis_by_block.items():
            for p_lhs, p_ty, _ in phi_list:
                out_lines.append(f"    {ts_c_type_global(p_ty)} phi_{vm.get(p_lhs)};")

        def emit_edge(pred_lbl: str, target_lbl: str, indent: str) -> list[str]:
            stmts: list[str] = []
            plist = phis_by_block.get(target_lbl, [])
            if plist:
                for p_lhs, p_ty, incoming in plist:
                    match_val = next((v for pr, v in incoming if pr == pred_lbl), None)
                    assert match_val is not None, f"missing phi edge {pred_lbl}->{target_lbl} in {fn.name}"
                    stmts.append(f"{indent}phi_{vm.get(p_lhs)} = {fmt_val(p_ty, match_val, vm)};")
                for p_lhs, _, _ in plist:
                    stmts.append(f"{indent}{vm.get(p_lhs)} = phi_{vm.get(p_lhs)};")
            stmts.append(f"{indent}goto {bb_labels[target_lbl]};")
            return stmts

        for bb in fn.blocks:
            out_lines.append(f"{bb_labels[bb.label]}:")
            for ln in bb.lines:
                body = ir2c.strip_md_attrs(ln)
                if body.startswith("br "):
                    rest = body[3:].strip()
                    if rest.startswith("label "):
                        out_lines.extend(emit_edge(bb.label, rest[6:].strip().lstrip("%"), "    "))
                    else:
                        parts = ir2c.split_top_level(rest)
                        _, cond_tok = ir2c.split_typed_val(parts[0])
                        t_lbl = parts[1].replace("label ", "").strip().lstrip("%")
                        f_lbl = parts[2].replace("label ", "").strip().lstrip("%")
                        out_lines.append(f"    if ({fmt_val('i1', cond_tok, vm)} & 1U) {{")
                        out_lines.extend(emit_edge(bb.label, t_lbl, "        "))
                        out_lines.append("    } else {")
                        out_lines.extend(emit_edge(bb.label, f_lbl, "        "))
                        out_lines.append("    }")
                    continue

                if body.startswith("switch "):
                    head, arms_s = body.split("[", 1)
                    arms_s = arms_s.rsplit("]", 1)[0].strip()
                    hparts = ir2c.split_top_level(head[7:])
                    sty, sval = ir2c.split_typed_val(hparts[0])
                    def_lbl = hparts[1].replace("label ", "").strip().lstrip("%")
                    out_lines.append(f"    switch ({fmt_val(sty, sval, vm)}) {{")
                    for cval, albl in re.findall(r"i\d+\s+(-?\d+),\s*label\s+%([A-Za-z0-9_$.-]+)", arms_s):
                        out_lines.append(f"    case {fmt_int(sty, cval)}: {{")
                        out_lines.extend(emit_edge(bb.label, albl, "        "))
                        out_lines.append("    }")
                    out_lines.append("    default: {")
                    out_lines.extend(emit_edge(bb.label, def_lbl, "        "))
                    out_lines.append("    }")
                    out_lines.append("    }")
                    continue

                if body == "ret void":
                    out_lines.append("    return;")
                    continue
                if body.startswith("ret "):
                    rty, rval = ir2c.split_typed_val(body[4:])
                    out_lines.append(f"    return {fmt_val(rty, rval, vm)};")
                    continue
                if body == "unreachable":
                    ct = ts_c_type_global(fn.ret_ty)
                    out_lines.append("    return;" if fn.ret_ty == "void" else f"    return (({ct}){{0}});")
                    continue

                if body.startswith("store "):
                    r = body[6:].strip()
                    is_atom = False
                    if r.startswith("atomic "):
                        is_atom = True
                        r = r[7:].strip()
                    m_al = re.search(r",\s*align\s+\d+.*$", r)
                    if m_al:
                        r = r[: m_al.start()].strip()
                    if is_atom:
                        r = re.sub(r'\s+syncscope\("[^"]+"\)', "", r)
                        for ok in ("monotonic", "release", "seq_cst", "acquire", "acq_rel"):
                            if r.endswith(" " + ok):
                                r = r[: -(len(ok) + 1)].strip()
                                break
                    parts = ir2c.split_top_level(r)
                    vty, vtok = ir2c.split_typed_val(parts[0])
                    pty, ptok = ir2c.split_typed_val(parts[1])
                    ve = fmt_val(vty, vtok, vm)
                    if is_atom:
                        if meta_lo_sym and ptok == meta_lo_sym:
                            continue
                        if meta_hi_sym and ptok == meta_hi_sym:
                            continue
                        pe = fmt_val(pty, ptok, vm)
                        out_lines.append(f"    (void)atomic_xchg((volatile __global uint*)({pe}), {ve});")
                    else:
                        pe = fmt_val(pty, ptok, vm)
                        nv = ts.norm(vty)
                        sz = ts.size_of(nv)
                        if nv == "i1":
                            out_lines.append(f"    *((__global uchar*)({pe})) = ({ve}) & 1U;")
                        elif nv == "i8":
                            out_lines.append(f"    *((__global uchar*)({pe})) = {ve};")
                        elif nv == "ptr":
                            out_lines.append(f"    wr_u64({pe}, (ulong)(size_t)({ve}));")
                        elif sz == 2:
                            out_lines.append(f"    wr_u16({pe}, {ve});")
                        elif sz == 4:
                            out_lines.append(f"    wr_u32({pe}, {ve});")
                        elif sz == 8:
                            out_lines.append(f"    wr_u64({pe}, {ve});")
                        elif 1 <= sz <= 8:
                            out_lines.append(f"    wr_le_n({pe}, (ulong)({ve}), {sz}U);")
                        else:
                            raise RuntimeError(f"unsupported store size {sz} ({nv})")
                    continue

                if "=" not in body:
                    lhs, rhs = None, body
                else:
                    lhs, rhs = [x.strip() for x in body.split("=", 1)]
                if rhs.startswith("tail "):
                    rhs = rhs[5:].strip()
                if rhs.startswith(("phi ", "alloca ")):
                    continue

                if rhs.startswith("call "):
                    m_c = re.match(r"^call\s+(?:spir_func\s+|fastcc\s+)?(.*?)\s+(@[A-Za-z0-9_$.]+)\((.*)\)(?:\s*\[.*\])?(?:\s+#\d+)?$", rhs)
                    assert m_c, f"cannot parse call: {rhs}"
                    _rty, callee, args_s = m_c.groups()
                    raw_args = ir2c.split_top_level(args_s) if args_s.strip() else []
                    if callee in ("@llvm.assume", "@llvm.experimental.noalias.scope.decl") or callee.startswith("@llvm.lifetime.") or callee.startswith("@llvm.dbg."):
                        continue
                    if callee == "@llvm.trap":
                        ct = ts_c_type_global(fn.ret_ty)
                        out_lines.append("    return;" if fn.ret_ty == "void" else f"    return (({ct}){{0}});")
                        continue
                    if callee.startswith("@llvm.memcpy."):
                        _, dst = ir2c.clean_param_attrs_or_val(raw_args[0], ts)
                        _, src = ir2c.clean_param_attrs_or_val(raw_args[1], ts)
                        _, cnt = ir2c.clean_param_attrs_or_val(raw_args[2], ts)
                        out_lines.append(f"    rust_memcpy({fmt_val('ptr', dst, vm)}, {fmt_val('ptr', src, vm)}, (ulong){fmt_val('i64', cnt, vm)});")
                        continue
                    if callee.startswith("@llvm.memmove."):
                        _, dst = ir2c.clean_param_attrs_or_val(raw_args[0], ts)
                        _, src = ir2c.clean_param_attrs_or_val(raw_args[1], ts)
                        _, cnt = ir2c.clean_param_attrs_or_val(raw_args[2], ts)
                        out_lines.append(f"    rust_memmove({fmt_val('ptr', dst, vm)}, {fmt_val('ptr', src, vm)}, (ulong){fmt_val('i64', cnt, vm)});")
                        continue
                    if callee.startswith("@llvm.memset."):
                        _, dst = ir2c.clean_param_attrs_or_val(raw_args[0], ts)
                        _, bval = ir2c.clean_param_attrs_or_val(raw_args[1], ts)
                        _, cnt = ir2c.clean_param_attrs_or_val(raw_args[2], ts)
                        out_lines.append(f"    rust_memset({fmt_val('ptr', dst, vm)}, {fmt_val('i8', bval, vm)}, (ulong){fmt_val('i64', cnt, vm)});")
                        continue
                    if callee in ("@llvm.fshl.i32", "@llvm.fshr.i32", "@llvm.fshl.i64", "@llvm.fshr.i64"):
                        ity = "i32" if callee.endswith(".i32") else "i64"
                        vals = [fmt_val(ity, ir2c.clean_param_attrs_or_val(a, ts)[1], vm) for a in raw_args]
                        hname = "llvm_" + callee[len("@llvm."):].replace(".", "_")
                        out_lines.append(f"    {vm.get(lhs)} = {hname}({', '.join(vals)});")
                        continue
                    if callee in ("@llvm.bswap.i16", "@llvm.bswap.i32", "@llvm.bswap.i64"):
                        ity = "i16" if callee.endswith(".i16") else ("i32" if callee.endswith(".i32") else "i64")
                        _, xv = ir2c.clean_param_attrs_or_val(raw_args[0], ts)
                        hname = "llvm_bswap_u16" if ity == "i16" else ("llvm_bswap_u32" if ity == "i32" else "llvm_bswap_u64")
                        out_lines.append(f"    {vm.get(lhs)} = {hname}({fmt_val(ity, xv, vm)});")
                        continue
                    if callee in ("@llvm.ctlz.i32", "@llvm.ctlz.i64", "@llvm.cttz.i32", "@llvm.cttz.i64"):
                        ity = "i32" if callee.endswith(".i32") else "i64"
                        _, xv = ir2c.clean_param_attrs_or_val(raw_args[0], ts)
                        hname = "llvm_" + ("ctlz" if "ctlz" in callee else "cttz") + ("_u32" if ity == "i32" else "_u64")
                        out_lines.append(f"    {vm.get(lhs)} = {hname}({fmt_val(ity, xv, vm)});")
                        continue
                    if callee in ("@llvm.umin.i32", "@llvm.umin.i64", "@llvm.umax.i32", "@llvm.umax.i64", "@llvm.smin.i32", "@llvm.smin.i64", "@llvm.smax.i32", "@llvm.smax.i64"):
                        ity = "i32" if callee.endswith(".i32") else "i64"
                        op_cmp = "<" if "min" in callee else ">"
                        vals = [fmt_val(ity, ir2c.clean_param_attrs_or_val(a, ts)[1], vm) for a in raw_args]
                        a0, a1 = vals[0], vals[1]
                        if "smin" in callee or "smax" in callee:
                            sct = ts.c_signed(ity)
                            ct = ts.c_type(ity)
                            out_lines.append(f"    {vm.get(lhs)} = ({ct})((({sct})({a0}) {op_cmp} ({sct})({a1})) ? ({sct})({a0}) : ({sct})({a1}));")
                        else:
                            out_lines.append(f"    {vm.get(lhs)} = (({a0} {op_cmp} {a1}) ? {a0} : {a1});")
                        continue
                    if callee in ("@llvm.uadd.sat.i32", "@llvm.uadd.sat.i64", "@llvm.usub.sat.i32", "@llvm.usub.sat.i64"):
                        ity = "i32" if callee.endswith(".i32") else "i64"
                        ct = ts.c_type(ity)
                        umax = "0xffffffffU" if ity == "i32" else "0xffffffffffffffffUL"
                        vals = [fmt_val(ity, ir2c.clean_param_attrs_or_val(a, ts)[1], vm) for a in raw_args]
                        a0, a1 = vals[0], vals[1]
                        if ".uadd." in callee:
                            out_lines.append(f"    {{ {ct} _s = ({ct})({a0}) + ({ct})({a1}); {vm.get(lhs)} = (_s < ({ct})({a0})) ? ({ct}){umax} : _s; }}")
                        else:
                            out_lines.append(f"    {vm.get(lhs)} = (({ct})({a0}) >= ({ct})({a1})) ? (({ct})({a0}) - ({ct})({a1})) : ({ct})0;")
                        continue
                    if callee in ("@llvm.scmp.i8.i32", "@llvm.scmp.i8.i64", "@llvm.ucmp.i8.i32", "@llvm.ucmp.i8.i64"):
                        ity = "i32" if callee.endswith(".i32") else "i64"
                        vals = [fmt_val(ity, ir2c.clean_param_attrs_or_val(a, ts)[1], vm) for a in raw_args]
                        a0, a1 = vals[0], vals[1]
                        if callee.startswith("@llvm.scmp."):
                            sct = ts.c_signed(ity)
                            a0, a1 = f"(({sct})({a0}))", f"(({sct})({a1}))"
                        out_lines.append(f"    {vm.get(lhs)} = (uchar)((({a0}) > ({a1})) ? 1U : ((({a0}) < ({a1})) ? 255U : 0U));")
                        continue
                    if callee in (
                        "@llvm.sadd.with.overflow.i32",
                        "@llvm.sadd.with.overflow.i64",
                        "@llvm.ssub.with.overflow.i32",
                        "@llvm.ssub.with.overflow.i64",
                        "@llvm.smul.with.overflow.i32",
                    ):
                        ity = "i32" if callee.endswith(".i32") else "i64"
                        ut = ts.c_type(ity)
                        msb = "0x80000000U" if ity == "i32" else "0x8000000000000000UL"
                        agg_ct = ts_c_type_global(ssa_types[lhs])
                        vals = [fmt_val(ity, ir2c.clean_param_attrs_or_val(a, ts)[1], vm) for a in raw_args]
                        a0, a1 = vals[0], vals[1]
                        if ".sadd." in callee:
                            out_lines.append(
                                f"    {{ {ut} _a = ({ut})({a0}), _b = ({ut})({a1}), _r = _a + _b; "
                                f"uchar _ov = ((((_a ^ _b) & {msb}) == 0) && (((_r ^ _a) & {msb}) != 0)) ? 1U : 0U; "
                                f"{vm.get(lhs)} = (({agg_ct}){{ _r, _ov }}); }}"
                            )
                        elif ".ssub." in callee:
                            out_lines.append(
                                f"    {{ {ut} _a = ({ut})({a0}), _b = ({ut})({a1}), _r = _a - _b; "
                                f"uchar _ov = ((((_a ^ _b) & {msb}) != 0) && (((_r ^ _a) & {msb}) != 0)) ? 1U : 0U; "
                                f"{vm.get(lhs)} = (({agg_ct}){{ _r, _ov }}); }}"
                            )
                        else:
                            out_lines.append(
                                f"    {{ long _p = (long)(int)({a0}) * (long)(int)({a1}); "
                                f"uchar _ov = (_p < -2147483648L || _p > 2147483647L) ? 1U : 0U; "
                                f"{vm.get(lhs)} = (({agg_ct}){{ (uint)(int)_p, _ov }}); }}"
                            )
                        continue
                    if callee in ("@memcmp", "@bcmp"):
                        _, pa = ir2c.clean_param_attrs_or_val(raw_args[0], ts)
                        _, pb = ir2c.clean_param_attrs_or_val(raw_args[1], ts)
                        cnt_ty, pcnt = ir2c.clean_param_attrs_or_val(raw_args[2], ts)
                        expr = f"rust_memcmp({fmt_val('ptr', pa, vm)}, {fmt_val('ptr', pb, vm)}, (ulong){fmt_val(ts.norm(cnt_ty), pcnt, vm)})"
                        if lhs:
                            out_lines.append(f"    {vm.get(lhs)} = {expr};")
                        continue
                    assert callee in func_map, f"unhandled call target: {callee}"
                    cfn = func_map[callee]
                    cargs = [fmt_val(pty, ir2c.clean_param_attrs_or_val(ra, ts)[1], vm) for (pty, _), ra in zip(cfn.params, raw_args)]
                    cargs.extend([f"(v__sp + {frame_bytes}UL)", "v__d_heap", "v__rodata"])
                    call_expr = f"{func_cnames[callee]}({', '.join(cargs)})"
                    if lhs:
                        out_lines.append(f"    {vm.get(lhs)} = {call_expr};")
                    else:
                        out_lines.append(f"    {call_expr};")
                    continue

                assert lhs is not None
                dlhs = vm.get(lhs)

                if rhs.startswith("addrspacecast "):
                    m_ac = re.match(r"^addrspacecast\s+ptr(?:\s+addrspace\(\d+\))?\s+(%[A-Za-z0-9_$.]+)\s+to\s+", rhs)
                    out_lines.append(f"    {dlhs} = {vm.get(m_ac.group(1))};")
                elif rhs.startswith("freeze "):
                    fty, ftok = ir2c.split_typed_val(rhs[7:].strip())
                    out_lines.append(f"    {dlhs} = {fmt_val(fty, ftok, vm)};")
                elif rhs.startswith("getelementptr "):
                    r = re.sub(r"^getelementptr\s+(?:inbounds\s+)?(?:nuw\s+|nsw\s+|inrange\s+)*", "", rhs)
                    parts = ir2c.split_top_level(r)
                    cur_ty = ts.norm(parts[0])
                    pty, base_tok = ir2c.split_typed_val(parts[1])
                    expr = fmt_val(pty, base_tok, vm)
                    off_terms: list[str] = []
                    for idx_i, ipart in enumerate(parts[2:]):
                        ity, itok = ir2c.split_typed_val(ipart)
                        iv = fmt_val(ity, itok, vm)
                        if idx_i == 0:
                            esz = ts.size_of(cur_ty)
                            al = ts.align_of(cur_ty)
                            stride = esz if not ts.is_struct(cur_ty) else ((esz + al - 1) // al * al)
                            off_terms.append(f"((long){iv} * {stride}L)")
                        else:
                            arr = ts.is_array(cur_ty)
                            if arr:
                                _, elem = arr
                                esz = ts.size_of(elem)
                                al = ts.align_of(elem)
                                stride = (esz + al - 1) // al * al
                                off_terms.append(f"((long){iv} * {stride}L)")
                                cur_ty = elem
                            elif ts.is_struct(cur_ty):
                                foff, fty = ts.field_offset(cur_ty, int(itok))
                                off_terms.append(f"{foff}L")
                                cur_ty = fty
                            else:
                                raise ValueError(f"cannot index {cur_ty}")
                    off_sum = " + ".join(off_terms) if off_terms else "0L"
                    out_lines.append(f"    {dlhs} = ({expr}) + ({off_sum});")
                elif rhs.startswith("load "):
                    r = rhs[5:].strip()
                    is_atom = False
                    if r.startswith("atomic "):
                        is_atom = True
                        r = r[7:].strip()
                    r = re.sub(r",\s*align\s+\d+.*$", "", r)
                    if is_atom:
                        r = re.sub(r'\s+syncscope\("[^"]+"\)', "", r)
                        for ok in ("monotonic", "acquire", "seq_cst"):
                            if r.endswith(" " + ok):
                                r = r[: -(len(ok) + 1)].strip()
                                break
                    parts = ir2c.split_top_level(r)
                    vty = ts.norm(parts[0])
                    pty, ptok = ir2c.split_typed_val(parts[1])
                    if is_atom:
                        if meta_lo_sym and ptok == meta_lo_sym:
                            out_lines.append(f"    {dlhs} = (uint)((ulong)(size_t)v__d_heap & 0xffffffffUL);")
                            continue
                        if meta_hi_sym and ptok == meta_hi_sym:
                            out_lines.append(f"    {dlhs} = (uint)((ulong)(size_t)v__d_heap >> 32);")
                            continue
                        pe = fmt_val(pty, ptok, vm)
                        out_lines.append(f"    {dlhs} = atomic_add((volatile __global uint*)({pe}), 0U);")
                    else:
                        pe = fmt_val(pty, ptok, vm)
                        sz = ts.size_of(vty)
                        if vty == "i1":
                            out_lines.append(f"    {dlhs} = (*((__global const uchar*)({pe}))) & 1U;")
                        elif vty == "i8":
                            out_lines.append(f"    {dlhs} = *((__global const uchar*)({pe}));")
                        elif vty == "ptr":
                            out_lines.append(f"    {dlhs} = (gptr_t)(size_t)rd_u64({pe});")
                        elif sz == 2:
                            out_lines.append(f"    {dlhs} = rd_u16({pe});")
                        elif sz == 4:
                            out_lines.append(f"    {dlhs} = rd_u32({pe});")
                        elif sz == 8:
                            out_lines.append(f"    {dlhs} = rd_u64({pe});")
                        elif 1 <= sz <= 8:
                            out_lines.append(f"    {dlhs} = ({ts_c_type_global(vty)})rd_le_n({pe}, {sz}U);")
                        else:
                            raise RuntimeError(f"unsupported load size {sz} ({vty})")
                elif rhs.startswith("atomicrmw "):
                    m_ar = re.match(r"^atomicrmw\s+(\w+)\s+(.+)$", rhs)
                    op, rest = m_ar.groups()
                    rest = re.sub(r",\s*align\s+\d+.*$", "", rest).strip()
                    rest = re.sub(r'\s+syncscope\("[^"]+"\)', "", rest)
                    for ok in ("monotonic", "acquire", "release", "acq_rel", "seq_cst"):
                        if rest.endswith(" " + ok):
                            rest = rest[: -(len(ok) + 1)].strip()
                            break
                    parts = ir2c.split_top_level(rest)
                    pty, ptok = ir2c.split_typed_val(parts[0])
                    vty, vtok = ir2c.split_typed_val(parts[1])
                    fn_op = {
                        "add": "atomic_add",
                        "sub": "atomic_sub",
                        "xchg": "atomic_xchg",
                        "umin": "atomic_min",
                        "umax": "atomic_max",
                        "and": "atomic_and",
                        "or": "atomic_or",
                        "xor": "atomic_xor",
                    }[op]
                    out_lines.append(f"    {dlhs} = {fn_op}((volatile __global uint*)({fmt_val(pty, ptok, vm)}), {fmt_val(vty, vtok, vm)});")
                elif rhs.startswith("cmpxchg "):
                    rest = re.sub(r",\s*align\s+\d+.*$", "", rhs[8:]).strip()
                    rest = re.sub(r'\s+syncscope\("[^"]+"\)', "", rest)
                    for _ in range(2):
                        for ok in ("monotonic", "acquire", "release", "acq_rel", "seq_cst"):
                            if rest.endswith(" " + ok):
                                rest = rest[: -(len(ok) + 1)].strip()
                                break
                    parts = ir2c.split_top_level(rest)
                    pty, ptok = ir2c.split_typed_val(parts[0])
                    ety, etok = ir2c.split_typed_val(parts[1])
                    dty, dtok = ir2c.split_typed_val(parts[2])
                    agg_ct = ts_c_type_global(ssa_types[lhs])
                    ee = fmt_val(ety, etok, vm)
                    de = fmt_val(dty, dtok, vm)
                    pe = fmt_val(pty, ptok, vm)
                    out_lines.append(
                        f"    {{ uint _cx_old = atomic_cmpxchg((volatile __global uint*)({pe}), {ee}, {de}); "
                        f"{dlhs} = (({agg_ct}){{ _cx_old, (uchar)((_cx_old == ({ee})) ? 1 : 0) }}); }}"
                    )
                elif rhs.startswith("extractvalue "):
                    parts = ir2c.split_top_level(rhs[13:])
                    aty, atok = ir2c.split_typed_val(parts[0])
                    out_lines.append(f"    {dlhs} = {fmt_val(aty, atok, vm)}.f{int(parts[1])};")
                elif rhs.startswith("insertvalue "):
                    parts = ir2c.split_top_level(rhs[12:])
                    aty, atok = ir2c.split_typed_val(parts[0])
                    vty, vtok = ir2c.split_typed_val(parts[1])
                    out_lines.append(f"    {{ {dlhs} = {fmt_val(aty, atok, vm)}; {dlhs}.f{int(parts[2])} = {fmt_val(vty, vtok, vm)}; }}")
                elif rhs.startswith("ptrtoint "):
                    src_p, dst_t = rhs[9:].strip().rsplit(" to ", 1)
                    pty, ptok = ir2c.split_typed_val(src_p)
                    out_lines.append(f"    {dlhs} = ({ts_c_type_global(dst_t)})(size_t)({fmt_val(pty, ptok, vm)});")
                elif rhs.startswith("inttoptr "):
                    src_i, _ = rhs[9:].strip().rsplit(" to ", 1)
                    ity, itok = ir2c.split_typed_val(src_i)
                    out_lines.append(f"    {dlhs} = (gptr_t)(size_t)({fmt_val(ity, itok, vm)});")
                elif rhs.startswith(("trunc ", "zext ", "sext ", "bitcast ")):
                    op = rhs.split()[0]
                    rest_c = re.sub(r"^(?:(?:nneg|nuw|nsw)\s+)+", "", rhs[len(op) + 1 :].strip())
                    src_p, dst_t = rest_c.rsplit(" to ", 1)
                    sty, stok = ir2c.split_typed_val(src_p)
                    sn, dn = ts.norm(sty), ts.norm(dst_t)
                    se, dct = fmt_val(sn, stok, vm), ts_c_type_global(dn)
                    if op == "bitcast":
                        out_lines.append(f"    {dlhs} = ({dct})({se});")
                    elif op == "trunc":
                        db = ts.bits(dn)
                        mask_s = f"0x{(1 << db) - 1:x}" + ("UL" if db > 32 else "U")
                        out_lines.append(f"    {dlhs} = ({dct})(({se}) & {mask_s});")
                    elif op == "zext":
                        sb = ts.bits(sn)
                        mask_s = f"0x{(1 << sb) - 1:x}" + ("UL" if ts.bits(dn) > 32 or sb > 32 else "U")
                        out_lines.append(f"    {dlhs} = ({dct})(({se}) & {mask_s});")
                    else:
                        if sn == "i1":
                            out_lines.append(f"    {dlhs} = ({dct})((({se}) & 1U) ? -1L : 0L);")
                        else:
                            sb = ts.bits(sn)
                            if sb in (8, 16, 32, 64):
                                out_lines.append(f"    {dlhs} = ({dct})(long)(({ts.c_signed(sn)})({se}));")
                            else:
                                sh = 64 - sb
                                out_lines.append(f"    {dlhs} = ({dct})(((long)(((ulong)({se})) << {sh})) >> {sh});")
                elif rhs.startswith("fcmp "):
                    m_fc = re.match(r"^fcmp\s+(?:(?:nnan|ninf|nsz|arcp|contract|afn|reassoc|fast)\s+)*(\w+)\s+(.+)$", rhs)
                    assert m_fc, rhs
                    pred, rest = m_fc.groups()
                    p0, p1 = ir2c.split_top_level(rest)
                    ty, a_tok = ir2c.split_typed_val(p0)
                    tn = ts.norm(ty)
                    assert tn in ("float", "double"), f"unsupported fcmp type: {tn}"
                    ae, be = fmt_val(tn, a_tok, vm), fmt_val(tn, p1, vm)
                    if tn == "float":
                        mag_m, exp_m, sign_b = "0x7fffffffU", "0x7f800000U", "0x80000000U"
                    else:
                        mag_m, exp_m, sign_b = "0x7fffffffffffffffUL", "0x7ff0000000000000UL", "0x8000000000000000UL"
                    a_nan = f"(({ae} & {mag_m}) > {exp_m})"
                    b_nan = f"(({be} & {mag_m}) > {exp_m})"
                    if pred == "uno":
                        cond = f"({a_nan} || {b_nan})"
                    elif pred == "ord":
                        cond = f"(!{a_nan} && !{b_nan})"
                    elif pred == "oeq":
                        eq_bits = f"(({ae} == {be}) || ((({ae} | {be}) & {mag_m}) == 0))"
                        cond = f"(!{a_nan} && !{b_nan} && {eq_bits})"
                    elif pred == "une":
                        eq_bits = f"(({ae} == {be}) || ((({ae} | {be}) & {mag_m}) == 0))"
                        cond = f"({a_nan} || {b_nan} || !{eq_bits})"
                    elif pred == "false":
                        cond = "0"
                    elif pred == "true":
                        cond = "1"
                    else:
                        raise RuntimeError(f"unsupported fcmp predicate: {pred} ({ln})")
                    let_zero_guard = "" if sign_b else ""
                    out_lines.append(f"    {dlhs} = (uchar)(({cond}) ? 1U : 0U);{let_zero_guard}")
                elif rhs.startswith("icmp "):
                    m_ic = re.match(r"^icmp\s+(?:samesign\s+)?(\w+)\s+(.+)$", rhs)
                    pred, rest = m_ic.groups()
                    p0, p1 = ir2c.split_top_level(rest)
                    ty, a_tok = ir2c.split_typed_val(p0)
                    tn = ts.norm(ty)
                    ae, be = fmt_val(tn, a_tok, vm), fmt_val(tn, p1, vm)
                    if tn == "ptr":
                        ae, be = f"(ulong)(size_t)({ae})", f"(ulong)(size_t)({be})"
                    if pred in ("slt", "sle", "sgt", "sge"):
                        sct = "long" if tn == "ptr" else ts.c_signed(tn)
                        ae, be = f"(({sct})({ae}))", f"(({sct})({be}))"
                    cmp_op = {
                        "eq": "==", "ne": "!=",
                        "ult": "<", "ule": "<=", "ugt": ">", "uge": ">=",
                        "slt": "<", "sle": "<=", "sgt": ">", "sge": ">=",
                    }[pred]
                    out_lines.append(f"    {dlhs} = (uchar)(({ae} {cmp_op} {be}) ? 1U : 0U);")
                elif rhs.startswith("select "):
                    parts = ir2c.split_top_level(rhs[7:])
                    _, ctok = ir2c.split_typed_val(parts[0])
                    ty, ttok = ir2c.split_typed_val(parts[1])
                    _, ftok = ir2c.split_typed_val(parts[2])
                    out_lines.append(f"    {dlhs} = (({fmt_val('i1', ctok, vm)} & 1U) ? {fmt_val(ty, ttok, vm)} : {fmt_val(ty, ftok, vm)});")
                else:
                    m_b = re.match(r"^(add|sub|mul|udiv|sdiv|urem|srem|and|or|xor|shl|lshr|ashr)\s+(?:(?:nuw|nsw|exact|disjoint)\s+)*(.+)$", rhs)
                    assert m_b, f"unhandled LLVM instruction: {ln}"
                    op, rest = m_b.groups()
                    p0, p1 = ir2c.split_top_level(rest)
                    ty, a_tok = ir2c.split_typed_val(p0)
                    tn = ts.norm(ty)
                    ae, be, ct = fmt_val(tn, a_tok, vm), fmt_val(tn, p1, vm), ts_c_type_global(tn)
                    if op in ("sdiv", "srem", "ashr"):
                        sct = ts.c_signed(tn)
                        c_op = {"sdiv": "/", "srem": "%", "ashr": ">>"}[op]
                        out_lines.append(f"    {dlhs} = ({ct})(({sct})({ae}) {c_op} ({sct})({be}));")
                    else:
                        c_op = {"add": "+", "sub": "-", "mul": "*", "udiv": "/", "urem": "%", "and": "&", "or": "|", "xor": "^", "shl": "<<", "lshr": ">>"}[op]
                        mask = " & 1U" if tn == "i1" else ""
                        out_lines.append(f"    {dlhs} = ({ct})((({ct})({ae}) {c_op} ({ct})({be})){mask});")

        out_lines.append("}")
        func_bodies.append("\n".join(out_lines))

    hdr = [
        "// Generated from panic_immediate_abort Rust LLVM IR by async-limits/ir-to-clspv-v2.py",
        "#pragma OPENCL EXTENSION cl_khr_global_int32_base_atomics : enable",
        "#pragma OPENCL EXTENSION cl_khr_global_int32_extended_atomics : enable",
        "",
        "typedef __global uchar* gptr_t;",
        "",
        "static inline ushort rd_u16(__global const uchar *p) { return (ushort)p[0] | ((ushort)p[1] << 8); }",
        "static inline uint rd_u32(__global const uchar *p) { return (uint)p[0] | ((uint)p[1] << 8) | ((uint)p[2] << 16) | ((uint)p[3] << 24); }",
        "static inline ulong rd_u64(__global const uchar *p) { return (ulong)rd_u32(p) | ((ulong)rd_u32(p + 4) << 32); }",
        "static inline void wr_u16(__global uchar *p, ushort v) { p[0] = (uchar)(v & 0xffU); p[1] = (uchar)((v >> 8) & 0xffU); }",
        "static inline void wr_u32(__global uchar *p, uint v) { p[0] = (uchar)(v & 0xffU); p[1] = (uchar)((v >> 8) & 0xffU); p[2] = (uchar)((v >> 16) & 0xffU); p[3] = (uchar)((v >> 24) & 0xffU); }",
        "static inline void wr_u64(__global uchar *p, ulong v) { wr_u32(p, (uint)(v & 0xffffffffUL)); wr_u32(p + 4, (uint)(v >> 32)); }",
        "static inline ulong rd_le_n(__global const uchar *p, uint n) { ulong v = 0UL; for (uint i = 0; i < n; ++i) v |= ((ulong)p[i]) << (8U * i); return v; }",
        "static inline void wr_le_n(__global uchar *p, ulong v, uint n) { for (uint i = 0; i < n; ++i) p[i] = (uchar)((v >> (8U * i)) & 0xffUL); }",
        "static inline void rust_memcpy(__global uchar *dst, __global const uchar *src, ulong n) { for (ulong i = 0; i < n; ++i) dst[i] = src[i]; }",
        "static inline void rust_memmove(__global uchar *dst, __global const uchar *src, ulong n) { if ((ulong)(size_t)dst < (ulong)(size_t)src) { for (ulong i = 0; i < n; ++i) dst[i] = src[i]; } else if ((ulong)(size_t)dst > (ulong)(size_t)src) { for (ulong i = n; i > 0; --i) dst[i - 1] = src[i - 1]; } }",
        "static inline void rust_memset(__global uchar *dst, uchar val, ulong n) { for (ulong i = 0; i < n; ++i) dst[i] = val; }",
        "static inline int rust_memcmp(__global const uchar *a, __global const uchar *b, ulong n) { for (ulong i = 0; i < n; ++i) { if (a[i] != b[i]) return (a[i] < b[i]) ? -1 : 1; } return 0; }",
        "static inline uint llvm_fshl_i32(uint a, uint b, uint s) { uint sh = s & 31U; return sh == 0U ? a : ((a << sh) | (b >> (32U - sh))); }",
        "static inline uint llvm_fshr_i32(uint a, uint b, uint s) { uint sh = s & 31U; return sh == 0U ? b : ((b >> sh) | (a << (32U - sh))); }",
        "static inline ulong llvm_fshl_i64(ulong a, ulong b, ulong s) { ulong sh = s & 63UL; return sh == 0UL ? a : ((a << sh) | (b >> (64UL - sh))); }",
        "static inline ulong llvm_fshr_i64(ulong a, ulong b, ulong s) { ulong sh = s & 63UL; return sh == 0UL ? b : ((b >> sh) | (a << (64UL - sh))); }",
        "static inline ushort llvm_bswap_u16(ushort x) { return (ushort)(((x & 0x00ffU) << 8) | ((x & 0xff00U) >> 8)); }",
        "static inline uint llvm_bswap_u32(uint x) { return ((x & 0x000000ffU) << 24) | ((x & 0x0000ff00U) << 8) | ((x & 0x00ff0000U) >> 8) | ((x & 0xff000000U) >> 24); }",
        "static inline ulong llvm_bswap_u64(ulong x) { return ((x & 0x00000000000000ffUL) << 56) | ((x & 0x000000000000ff00UL) << 40) | ((x & 0x0000000000ff0000UL) << 24) | ((x & 0x00000000ff000000UL) << 8) | ((x & 0x000000ff00000000UL) >> 8) | ((x & 0x0000ff0000000000UL) >> 24) | ((x & 0x00ff000000000000UL) >> 40) | ((x & 0xff00000000000000UL) >> 56); }",
        "static inline uint llvm_ctlz_u32(uint x) { return x == 0U ? 32U : (uint)clz(x); }",
        "static inline ulong llvm_ctlz_u64(ulong x) { return x == 0UL ? 64UL : (ulong)clz(x); }",
        "static inline uint llvm_cttz_u32(uint x) { if (x == 0U) return 32U; uint n = 0U; while ((x & 1U) == 0U) { x >>= 1; n++; } return n; }",
        "static inline ulong llvm_cttz_u64(ulong x) { if (x == 0UL) return 64UL; ulong n = 0UL; while ((x & 1UL) == 0UL) { x >>= 1; n++; } return n; }",
        "",
    ]

    for t in ts.struct_order:
        cname = ts.struct_defs[t]
        fstr = " ".join(f"{ts_c_type_global(fty)} f{idx};" for idx, fty in enumerate(ts.struct_fields[t]))
        hdr.append(f"typedef struct {{ {fstr} }} {cname};")
    if ts.struct_order:
        hdr.append("")

    hdr.extend(func_decls)
    hdr.append("")
    hdr.extend(func_bodies)
    hdr.append("")

    if "@query_sizes" in func_map:
        hdr.append(
            "__kernel void k_query_sizes(__global uint *out, __global uchar *d_heap) {\n"
            "    if (get_global_id(0) == 0) fn_query_sizes((__global uchar*)out, (gptr_t)0, d_heap, (gptr_t)0);\n"
            "}\n"
        )
    if "@step_init_heap" in func_map:
        hdr.append(
            "__kernel void k_init_heap(__global uchar *base, uint cap) {\n"
            "    if (get_global_id(0) == 0) fn_step_init_heap(base, cap, (gptr_t)0, base, (gptr_t)0);\n"
            "}\n"
        )
    if "@step_nop" in func_map:
        hdr.append(
            "__kernel void k_nop(__global uint *out) {\n"
            "    uint idx = (uint)get_global_id(0);\n"
            "    fn_step_nop((__global uchar*)out, idx, (gptr_t)0, (gptr_t)0, (gptr_t)0);\n"
            "}\n"
        )

    for step in ("step_cbor", "step_sha256", "step_aead", "step_big_state", "step_dispatch"):
        if f"@{step}" in func_map:
            kname = "k_" + step[len("step_") :]
            hdr.append(
                f"__kernel void {kname}(__global uchar *wire, __global uchar *slots, __global uchar *scratch, __global uchar *d_heap, __global uchar *rodata, uint slot_stride, uint scratch_stride, uint count) {{\n"
                f"    uint idx = (uint)get_global_id(0);\n"
                f"    if (idx >= count) return;\n"
                f"    gptr_t sp = scratch + ((ulong)idx * (ulong)scratch_stride);\n"
                f"    fn_{step}(wire, slots, slot_stride, count, idx, sp, d_heap, rodata);\n"
                f"}}\n"
            )

    return "\n".join(hdr), bytes(rodata), depths


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("in_ll")
    ap.add_argument("out_cl")
    ap.add_argument("--rodata", required=True)
    ap.add_argument("--only", nargs="*", help="Filter IR roots, e.g. @step_sha256")
    args = ap.parse_args()

    src = Path(args.in_ll).read_text(encoding="utf-8")
    cl_src, rodata_bytes, depths = translate_v2(src, only_kernels=args.only)
    Path(args.out_cl).write_text(cl_src, encoding="utf-8")
    Path(args.rodata).write_bytes(rodata_bytes)
    print(f"{Path(args.out_cl).name}: rodata={len(rodata_bytes)}B max_stack_depths={depths}")


if __name__ == "__main__":
    main()
