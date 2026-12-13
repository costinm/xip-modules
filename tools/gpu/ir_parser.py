#!/usr/bin/env python3
"""Lower scalarized panic_immediate_abort Rust LLVM IR to OpenCL C 2.0."""
import re
import sys
from dataclasses import dataclass, field


def split_top_level(s: str, sep: str = ",") -> list[str]:
    parts: list[str] = []
    cur: list[str] = []
    depth = 0
    in_str = False
    esc = False
    for ch in s:
        if in_str:
            cur.append(ch)
            if esc:
                esc = False
            elif ch == "\\":
                esc = True
            elif ch == '"':
                in_str = False
            continue
        if ch == '"':
            in_str = True
            cur.append(ch)
        elif ch in "([{<":
            depth += 1
            cur.append(ch)
        elif ch in ")]}>":
            depth -= 1
            cur.append(ch)
        elif ch == sep and depth == 0:
            p = "".join(cur).strip()
            if p:
                parts.append(p)
            cur = []
        else:
            cur.append(ch)
    p = "".join(cur).strip()
    if p:
        parts.append(p)
    return parts


class TypeSys:
    def __init__(self) -> None:
        self.struct_defs: dict[str, str] = {}
        self.struct_order: list[str] = []
        self.struct_fields: dict[str, list[str]] = {}

    def norm(self, ty: str) -> str:
        t = ty.strip()
        t = re.sub(r"ptr addrspace\(\d+\)", "ptr", t)
        t = re.sub(r"\s+", " ", t)
        return t

    def is_struct(self, ty: str) -> bool:
        t = self.norm(ty)
        return t.startswith("{") and t.endswith("}")

    def parse_struct(self, ty: str) -> list[str]:
        t = self.norm(ty)
        inner = t[1:-1].strip()
        if not inner:
            return []
        return [self.norm(x) for x in split_top_level(inner)]

    def is_array(self, ty: str) -> tuple[int, str] | None:
        t = self.norm(ty)
        m = re.match(r"^\[(\d+)\s+x\s+(.+)\]$", t)
        if not m:
            return None
        return int(m.group(1)), self.norm(m.group(2))

    def _int_bits(self, ty: str) -> int | None:
        t = self.norm(ty)
        if t.startswith("i") and t[1:].isdigit():
            return int(t[1:])
        return None

    def align_of(self, ty: str) -> int:
        t = self.norm(ty)
        ib = self._int_bits(t)
        if ib is not None and 1 <= ib <= 64:
            if ib <= 8:
                return 1
            if ib <= 16:
                return 2
            if ib <= 32:
                return 4
            return 8
        if t == "float":
            return 4
        if t in ("ptr", "double"):
            return 8
        arr = self.is_array(t)
        if arr:
            return self.align_of(arr[1])
        if self.is_struct(t):
            fields = self.parse_struct(t)
            return max((self.align_of(f) for f in fields), default=1)
        raise ValueError(f"unsupported type align_of: {ty}")

    def size_of(self, ty: str) -> int:
        t = self.norm(ty)
        if t == "void":
            return 0
        ib = self._int_bits(t)
        if ib is not None and 1 <= ib <= 64:
            return (ib + 7) // 8
        if t == "float":
            return 4
        if t in ("ptr", "double"):
            return 8
        arr = self.is_array(t)
        if arr:
            n, elem = arr
            sz = self.size_of(elem)
            al = self.align_of(elem)
            stride = (sz + al - 1) // al * al
            return n * stride
        if self.is_struct(t):
            off = 0
            max_al = 1
            for f in self.parse_struct(t):
                al = self.align_of(f)
                sz = self.size_of(f)
                max_al = max(max_al, al)
                off = (off + al - 1) // al * al + sz
            return (off + max_al - 1) // max_al * max_al
        raise ValueError(f"unsupported type size_of: {ty}")

    def field_offset(self, struct_ty: str, idx: int) -> tuple[int, str]:
        fields = self.parse_struct(struct_ty)
        off = 0
        for i, f in enumerate(fields):
            al = self.align_of(f)
            off = (off + al - 1) // al * al
            if i == idx:
                return off, f
            off += self.size_of(f)
        raise IndexError(f"struct index {idx} out of range for {struct_ty}")

    def c_type(self, ty: str) -> str:
        t = self.norm(ty)
        if t == "void":
            return "void"
        ib = self._int_bits(t)
        if ib is not None and 1 <= ib <= 64:
            if ib <= 8:
                return "uchar"
            if ib <= 16:
                return "ushort"
            if ib <= 32:
                return "uint"
            return "ulong"
        if t == "float":
            return "uint"
        if t == "double":
            return "ulong"
        if t == "ptr":
            return "__generic uchar*"
        if self.is_struct(t):
            if t not in self.struct_defs:
                cname = f"agg_t_{len(self.struct_order)}"
                self.struct_defs[t] = cname
                fields = self.parse_struct(t)
                self.struct_fields[t] = fields
                self.struct_order.append(t)
            return self.struct_defs[t]
        arr = self.is_array(t)
        if arr:
            # Used only via alloca / globals byte storage
            return "uchar"
        raise ValueError(f"unsupported C type: {ty}")

    def c_signed(self, ty: str) -> str:
        t = self.norm(ty)
        ib = self._int_bits(t)
        if ib is not None and 1 <= ib <= 64:
            if ib <= 8:
                return "char"
            if ib <= 16:
                return "short"
            if ib <= 32:
                return "int"
            return "long"
        raise ValueError(f"unsupported signed type: {ty}")

    def bits(self, ty: str) -> int:
        t = self.norm(ty)
        ib = self._int_bits(t)
        if ib is not None and 1 <= ib <= 64:
            return ib
        if t == "float":
            return 32
        if t in ("ptr", "double"):
            return 64
        raise ValueError(f"no bitwidth for {ty}")


class NameMangler:
    def __init__(self, prefix: str) -> None:
        self.prefix = prefix
        self.map: dict[str, str] = {}
        self.used: set[str] = set()

    def get(self, raw: str) -> str:
        if raw in self.map:
            return self.map[raw]
        base = re.sub(r"[^A-Za-z0-9_]", "_", raw.lstrip("%@"))
        if not base or base[0].isdigit():
            base = "x_" + base
        cand = f"{self.prefix}{base}"
        if len(cand) > 72:
            cand = f"{self.prefix}h_{len(self.map)}_{base[-24:]}"
        while cand in self.used:
            cand = f"{cand}_{len(self.map)}"
        self.used.add(cand)
        self.map[raw] = cand
        return cand


def strip_md_attrs(s: str) -> str:
    return re.sub(r"(?:,\s*![A-Za-z0-9_.]+\s+![A-Za-z0-9_.]+)+\s*$", "", s).strip()


def split_typed_val(s: str) -> tuple[str, str]:
    s = s.strip()
    # Handle types like `ptr addrspace(4)`, `{ i32, i32 }`, `[4 x i8]`
    if s.startswith("ptr addrspace("):
        m = re.match(r"^(ptr addrspace\(\d+\))\s+(.+)$", s)
        assert m, s
        return m.group(1), m.group(2).strip()
    if s.startswith("{"):
        depth = 0
        end = -1
        for i, ch in enumerate(s):
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    end = i
                    break
        assert end != -1, s
        return s[: end + 1].strip(), s[end + 1 :].strip()
    if s.startswith("["):
        depth = 0
        end = -1
        for i, ch in enumerate(s):
            if ch == "[":
                depth += 1
            elif ch == "]":
                depth -= 1
                if depth == 0:
                    end = i
                    break
        assert end != -1, s
        return s[: end + 1].strip(), s[end + 1 :].strip()
    m = re.match(r"^([A-Za-z0-9_]+)\s+(.+)$", s)
    assert m, f"cannot split typed val: {s!r}"
    return m.group(1), m.group(2).strip()


def clean_param_attrs(arg_str: str) -> tuple[str, str]:
    # Extract (type, name) from e.g. `ptr addrspace(4) noalias noundef %_1`
    s = arg_str.strip()
    m_name = re.search(r"(%[A-Za-z0-9_$.]+)\s*$", s)
    assert m_name, f"missing param name: {arg_str!r}"
    name = m_name.group(1)
    prefix = s[: m_name.start()].strip()
    # Remove parameter attributes
    attrs = [
        "noalias", "nofree", "noundef", "nonnull", "readonly", "writeonly",
        "writable", "nocapture", "returned", "signext", "zeroext", "inreg",
        "sret", "byval",
    ]
    # Keep only the LLVM type at the beginning
    if prefix.startswith("ptr addrspace("):
        ty = re.match(r"^ptr addrspace\(\d+\)", prefix).group(0)
    elif prefix.startswith("ptr"):
        ty = "ptr"
    elif prefix.startswith("{"):
        ty = split_typed_val(prefix + " _")[0]
    else:
        ty = prefix.split()[0]
    return ty, name


@dataclass
class BasicBlock:
    label: str
    lines: list[str] = field(default_factory=list)


@dataclass
class FuncIR:
    name: str
    ret_ty: str
    params: list[tuple[str, str]]
    blocks: list[BasicBlock]


def parse_module(ir_text: str):
    globals_list: list[tuple[str, str, int, int, str]] = []
    funcs: list[FuncIR] = []
    cur_fn: FuncIR | None = None
    cur_bb: BasicBlock | None = None

    for raw in ir_text.splitlines():
        line = raw.rstrip()
        s = line.strip()
        if not s or s.startswith(";"):
            continue
        if s.startswith("target ") or s.startswith("source_filename") or s.startswith("attributes "):
            continue
        if s.startswith("!"):
            continue

        if cur_fn is None:
            if s.startswith("declare "):
                continue
            m_g = re.match(
                r"^(@[A-Za-z0-9_$.]+)\s*=\s*(?:internal\s+|private\s+)?(?:(?:local_)?unnamed_addr\s+)?(?:addrspace\(\d+\)\s+)?(global|constant)\s+(.+)$",
                s,
            )
            if m_g:
                sym, kind, rest = m_g.groups()
                rest = strip_md_attrs(rest)
                align = 4
                m_al = re.search(r",\s*align\s+(\d+)\s*$", rest)
                if m_al:
                    align = int(m_al.group(1))
                    rest = rest[: m_al.start()].strip()
                ty, init = split_typed_val(rest)
                globals_list.append((sym, ty, align, 1 if kind == "global" else 2, init))
                continue

            if s.startswith("define "):
                if "spir_kernel" in s:
                    # skip kernel wrappers generated for SPIR-V; we emit OpenCL C __kernel wrappers
                    cur_fn = FuncIR("__SKIP__", "void", [], [])
                    continue
                m_f = re.match(
                    r"^define\s+(?:internal\s+|private\s+)?(?:spir_func\s+|fastcc\s+)?(.+?)\s+(@[A-Za-z0-9_$.]+)\((.*)\)[^{]*\{\s*$",
                    s,
                )
                assert m_f, f"cannot parse function header: {s}"
                ret_ty, fname, arg_list = m_f.groups()
                # Clean return attrs (`noundef nonnull align 8 dereferenceable(32) ptr addrspace(4)`)
                ret_ty = ret_ty.strip()
                if ret_ty.endswith("}") and "{" in ret_ty:
                    ret_ty = re.search(r"(\{[^}]+\})\s*$", ret_ty).group(1)
                elif ret_ty.endswith("ptr") or re.search(r"ptr addrspace\(\d+\)$", ret_ty):
                    ret_ty = "ptr"
                else:
                    ret_ty = ret_ty.split()[-1]
                params = [clean_param_attrs(a) for a in split_top_level(arg_list)] if arg_list.strip() else []
                cur_fn = FuncIR(fname, ret_ty, params, [])
                cur_bb = None
                continue
        else:
            if s == "}":
                if cur_fn.name != "__SKIP__":
                    funcs.append(cur_fn)
                cur_fn = None
                cur_bb = None
                continue
            if cur_fn.name == "__SKIP__":
                continue
            if not line.startswith(" ") and not line.startswith("\t"):
                m_lbl = re.match(r"^([A-Za-z0-9_$.-]+):", s)
                assert m_lbl, f"expected bb label: {line!r}"
                cur_bb = BasicBlock(m_lbl.group(1))
                cur_fn.blocks.append(cur_bb)
                continue
            assert cur_bb is not None
            if cur_bb.lines and cur_bb.lines[-1].startswith("switch ") and "]" not in cur_bb.lines[-1]:
                cur_bb.lines[-1] = cur_bb.lines[-1] + " " + s
            else:
                cur_bb.lines.append(s)

    return globals_list, funcs


def translate_module(ir_text: str) -> str:
    ts = TypeSys()
    globals_list, funcs = parse_module(ir_text)

    gmangle = NameMangler("g_")
    fmangle = NameMangler("fn_")
    func_map: dict[str, FuncIR] = {f.name: f for f in funcs}
    glob_cnames: dict[str, str] = {sym: gmangle.get(sym) for sym, *_ in globals_list}
    func_cnames: dict[str, str] = {}
    for f in funcs:
        if f.name in ("@query_sizes", "@step_init_heap") or f.name.startswith("@step_"):
            func_cnames[f.name] = "fn_" + f.name.lstrip("@")
        else:
            func_cnames[f.name] = fmangle.get(f.name)

    def fmt_int(ty: str, tok: str) -> str:
        t = ts.norm(ty)
        if tok in ("poison", "undef"):
            return "0UL" if t == "i64" else "0U"
        if tok == "true":
            return "1"
        if tok == "false":
            return "0"
        val = int(tok, 10)
        b = ts.bits(t)
        uval = val & ((1 << b) - 1)
        if t == "i64":
            return f"0x{uval:x}UL"
        if t == "i32":
            return f"0x{uval:x}U"
        if t == "i16":
            return f"(ushort)0x{uval:x}U"
        if t in ("i8", "i1"):
            return f"(uchar)0x{uval:x}U"
        return str(uval)

    def fmt_val(ty: str, tok: str, vm: NameMangler) -> str:
        t = ts.norm(ty)
        tok = tok.strip()
        if tok in ("poison", "undef"):
            if t == "ptr":
                return "(__generic uchar*)0"
            if ts.is_struct(t):
                ct = ts.c_type(t)
                return f"(({ct}){{0}})"
            return fmt_int(t, "0")
        if tok == "null":
            return "(__generic uchar*)0"
        if tok.startswith("%"):
            return vm.get(tok)
        if tok.startswith("@"):
            return f"(__generic uchar*){glob_cnames[tok]}"
        # addrspacecast (ptr addrspace(1) @G to ptr addrspace(4))
        m_asc = re.match(
            r"^addrspacecast\s*\(\s*ptr(?:\s+addrspace\(\d+\))?\s+(@[A-Za-z0-9_$.]+)\s+to\s+ptr(?:\s+addrspace\(\d+\))?\s*\)$",
            tok,
        )
        if m_asc:
            return f"(__generic uchar*){glob_cnames[m_asc.group(1)]}"
        # inttoptr (i64 1 to ptr addrspace(4))
        m_itp = re.match(
            r"^inttoptr\s*\(\s*(i\d+)\s+(-?\d+)\s+to\s+ptr(?:\s+addrspace\(\d+\))?\s*\)$",
            tok,
        )
        if m_itp:
            ity, iv = m_itp.groups()
            return f"(__generic uchar*)(size_t){fmt_int(ity, iv)}"
        if tok.startswith("{") and tok.endswith("}"):
            ct = ts.c_type(t)
            fields = ts.parse_struct(t)
            fvals = split_top_level(tok[1:-1])
            inits = []
            for fty, fv in zip(fields, fvals):
                _, raw_v = split_typed_val(fv)
                inits.append(fmt_val(fty, raw_v, vm))
            return f"(({ct}){{ {', '.join(inits)} }})"
        return fmt_int(t, tok)

    func_bodies: list[str] = []
    func_decls: list[str] = []

    for fn in funcs:
        vm = NameMangler("v_")
        bm = NameMangler("bb_")
        bb_labels = {bb.label: bm.get(bb.label) for bb in fn.blocks}

        # Map each %ssa -> C type (resolved across all instructions + phis + params)
        ssa_types: dict[str, str] = {}
        alloca_info: dict[str, tuple[int, int]] = {}  # %var.raw -> (size, align)
        phis_by_block: dict[str, list[tuple[str, str, list[tuple[str, str]]]]] = {
            bb.label: [] for bb in fn.blocks
        }

        for pty, pname in fn.params:
            ssa_types[pname] = ts.norm(pty)

        # Pre-scan definitions to populate ssa_types & phis
        for bb in fn.blocks:
            for ln in bb.lines:
                body = strip_md_attrs(ln)
                if "=" not in body:
                    continue
                lhs, rhs = [x.strip() for x in body.split("=", 1)]
                if rhs.startswith("tail "):
                    rhs = rhs[5:].strip()
                if rhs.startswith("alloca "):
                    ssa_types[lhs] = "ptr"
                    rest = rhs[7:].strip()
                    al = 1
                    m_al = re.search(r",\s*align\s+(\d+)\s*$", rest)
                    if m_al:
                        al = int(m_al.group(1))
                        rest = rest[: m_al.start()].strip()
                    ssa_types[lhs] = "ptr"
                    alloca_info[lhs] = (max(1, ts.size_of(rest)), al)
                elif rhs.startswith("addrspacecast "):
                    ssa_types[lhs] = "ptr"
                elif rhs.startswith("getelementptr "):
                    ssa_types[lhs] = "ptr"
                elif rhs.startswith("inttoptr "):
                    ssa_types[lhs] = "ptr"
                elif rhs.startswith("ptrtoint "):
                    ssa_types[lhs] = ts.norm(rhs.rsplit(" to ", 1)[1])
                elif rhs.startswith("load "):
                    r = rhs[5:].strip()
                    if r.startswith("atomic "):
                        r = r[7:].strip()
                    r_no_al = re.sub(r",\s*align\s+\d+.*$", "", r)
                    # Split at `, ptr`
                    ty_part = r_no_al.split(", ptr")[0].strip()
                    ssa_types[lhs] = ts.norm(ty_part)
                elif rhs.startswith("atomicrmw "):
                    # atomicrmw op ptr, ty val ...
                    parts = split_top_level(rhs)
                    ty_val = split_typed_val(parts[1])[0]
                    ssa_types[lhs] = ts.norm(ty_val)
                elif rhs.startswith("cmpxchg "):
                    parts = split_top_level(rhs)
                    ty_val = split_typed_val(parts[1])[0]
                    ssa_types[lhs] = ts.norm(f"{{ {ty_val}, i1 }}")
                elif rhs.startswith("icmp "):
                    ssa_types[lhs] = "i1"
                elif rhs.startswith("select "):
                    parts = split_top_level(rhs[7:])
                    ty_part, _ = split_typed_val(parts[1])
                    ssa_types[lhs] = ts.norm(ty_part)
                elif rhs.startswith(("trunc ", "zext ", "sext ")):
                    ssa_types[lhs] = ts.norm(rhs.rsplit(" to ", 1)[1])
                elif rhs.startswith("extractvalue "):
                    rest = rhs[13:].strip()
                    agg_ty, _ = split_typed_val(rest.split(",")[0] if not rest.startswith("{") else re.match(r"^\{[^}]+\}\s+%[A-Za-z0-9_$.]+", rest).group(0))
                    # safer: split_top_level
                    p0, p1 = split_top_level(rest)
                    agg_ty, _ = split_typed_val(p0)
                    fields = ts.parse_struct(agg_ty)
                    ssa_types[lhs] = fields[int(p1)]
                elif rhs.startswith("insertvalue "):
                    parts = split_top_level(rhs[12:])
                    agg_ty, _ = split_typed_val(parts[0])
                    ssa_types[lhs] = ts.norm(agg_ty)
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
                elif rhs.startswith("phi "):
                    rest = rhs[4:].strip()
                    # split type before `[`
                    br_pos = rest.index("[")
                    pty = ts.norm(rest[:br_pos].strip())
                    ssa_types[lhs] = pty
                    br_str = rest[br_pos:]
                    incoming = []
                    for arm in re.findall(r"\[\s*(.+?)\s*,\s*(%[A-Za-z0-9_$.-]+)\s*\]", br_str):
                        val_s, pred_lbl = arm
                        incoming.append((pred_lbl.lstrip("%"), val_s.strip()))
                    phis_by_block[bb.label].append((lhs, pty, incoming))
                else:
                    # binops: add/sub/mul/udiv/sdiv/urem/srem/and/or/xor/shl/lshr/ashr
                    r = re.sub(r"^(add|sub|mul|udiv|sdiv|urem|srem|and|or|xor|shl|lshr|ashr)\s+(?:(?:nuw|nsw|exact|disjoint)\s+)*", "", rhs)
                    ty_part, _ = split_typed_val(split_top_level(r)[0])
                    ssa_types[lhs] = ts.norm(ty_part)

        # Register C types for all ssa_types so struct typedefs get populated
        for sty in ssa_types.values():
            ts.c_type(sty)
        ts.c_type(fn.ret_ty)

        # Build function signature
        c_ret = ts.c_type(fn.ret_ty)
        c_params = ", ".join(f"{ts.c_type(pty)} {vm.get(pname)}" for pty, pname in fn.params)
        sig = f"static {c_ret} {func_cnames[fn.name]}({c_params})"
        func_decls.append(sig + ";")

        # Declare stack allocations & locals at function top
        out_lines: list[str] = [f"{sig} {{"]
        param_names = {p for _, p in fn.params}
        for raw_raw, (asz, aal) in sorted(alloca_info.items()):
            cname = vm.get(raw_raw)
            out_lines.append(f"    uchar stk_{cname}[{asz}] __attribute__((aligned({max(1, aal)})));")
            out_lines.append(f"    __generic uchar* {cname} = (__generic uchar*)stk_{cname};")

        for ssa, sty in sorted(ssa_types.items()):
            if ssa in param_names or ssa in alloca_info:
                continue
            cname = vm.get(ssa)
            ct = ts.c_type(sty)
            init0 = f"({ct}){{0}}" if ts.is_struct(sty) else ("(__generic uchar*)0" if sty == "ptr" else "0")
            out_lines.append(f"    {ct} {cname} = {init0};")

        # Shadow temps for phi parallel updates
        for bb_lbl, phi_list in phis_by_block.items():
            for p_lhs, p_ty, _ in phi_list:
                cname = vm.get(p_lhs)
                ct = ts.c_type(p_ty)
                out_lines.append(f"    {ct} phi_{cname};")

        def emit_edge(pred_lbl: str, target_lbl: str, indent: str) -> list[str]:
            stmts: list[str] = []
            plist = phis_by_block.get(target_lbl, [])
            if plist:
                for p_lhs, p_ty, incoming in plist:
                    match_val = None
                    for inc_pred, inc_val in incoming:
                        if inc_pred == pred_lbl:
                            match_val = inc_val
                            break
                    assert match_val is not None, f"missing phi edge {pred_lbl} -> {target_lbl} for {p_lhs}"
                    cname = vm.get(p_lhs)
                    stmts.append(f"{indent}phi_{cname} = {fmt_val(p_ty, match_val, vm)};")
                for p_lhs, _, _ in plist:
                    cname = vm.get(p_lhs)
                    stmts.append(f"{indent}{cname} = phi_{cname};")
            stmts.append(f"{indent}goto {bb_labels[target_lbl]};")
            return stmts

        for bb in fn.blocks:
            out_lines.append(f"{bb_labels[bb.label]}:")
            for ln in bb.lines:
                body = strip_md_attrs(ln)
                if body.startswith("br "):
                    rest = body[3:].strip()
                    if rest.startswith("label "):
                        tgt = rest[6:].strip().lstrip("%")
                        out_lines.extend(emit_edge(bb.label, tgt, "    "))
                    else:
                        # br i1 %c, label %T, label %F
                        parts = split_top_level(rest)
                        _, cond_tok = split_typed_val(parts[0])
                        t_lbl = parts[1].replace("label ", "").strip().lstrip("%")
                        f_lbl = parts[2].replace("label ", "").strip().lstrip("%")
                        c_expr = fmt_val("i1", cond_tok, vm)
                        out_lines.append(f"    if ({c_expr} & 1U) {{")
                        out_lines.extend(emit_edge(bb.label, t_lbl, "        "))
                        out_lines.append("    } else {")
                        out_lines.extend(emit_edge(bb.label, f_lbl, "        "))
                        out_lines.append("    }")
                    continue

                if body.startswith("switch "):
                    # switch ty %val, label %def [ i32 0, label %bb ... ]
                    # Join with remaining switch block if split, parse single/multi
                    assert "[" in body and "]" in body, f"multiline switch? {body}"
                    head, arms_s = body.split("[", 1)
                    arms_s = arms_s.rsplit("]", 1)[0].strip()
                    hparts = split_top_level(head[7:])
                    sty, sval = split_typed_val(hparts[0])
                    def_lbl = hparts[1].replace("label ", "").strip().lstrip("%")
                    out_lines.append(f"    switch ({fmt_val(sty, sval, vm)}) {{")
                    arm_items = re.findall(r"i\d+\s+(-?\d+),\s*label\s+%([A-Za-z0-9_$.-]+)", arms_s)
                    assert arm_items, f"empty switch arms: {arms_s}"
                    for cval, albl in arm_items:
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
                    rty, rval = split_typed_val(body[4:])
                    out_lines.append(f"    return {fmt_val(rty, rval, vm)};")
                    continue
                if body == "unreachable":
                    if fn.ret_ty == "void":
                        out_lines.append("    return;")
                    else:
                        ct = ts.c_type(fn.ret_ty)
                        out_lines.append(f"    return (({ct}){{0}});")
                    continue

                if body.startswith("store "):
                    r = body[6:].strip()
                    is_atom = False
                    order = "memory_order_relaxed"
                    if r.startswith("atomic "):
                        is_atom = True
                        r = r[7:].strip()
                    align = 1
                    m_al = re.search(r",\s*align\s+(\d+)\s*$", r)
                    if m_al:
                        align = int(m_al.group(1))
                        r = r[: m_al.start()].strip()
                    if is_atom:
                        for ord_k, ord_v in [
                            ("monotonic", "memory_order_relaxed"),
                            ("release", "memory_order_release"),
                            ("seq_cst", "memory_order_seq_cst"),
                        ]:
                            if r.endswith(" " + ord_k):
                                order = ord_v
                                r = r[: -(len(ord_k) + 1)].strip()
                                break
                    parts = split_top_level(r)
                    vty, vtok = split_typed_val(parts[0])
                    pty, ptok = split_typed_val(parts[1])
                    pe = fmt_val(pty, ptok, vm)
                    ve = fmt_val(vty, vtok, vm)
                    if is_atom:
                        assert ts.norm(vty) == "i32"
                        out_lines.append(
                            f"    atomic_store_explicit((volatile __generic atomic_uint*)({pe}), {ve}, {order}, memory_scope_device);"
                        )
                    else:
                        nv = ts.norm(vty)
                        sz = ts.size_of(nv)
                        if nv == "i1":
                            out_lines.append(f"    *((__generic uchar*)({pe})) = ({ve}) & 1U;")
                        elif nv == "i8":
                            out_lines.append(f"    *((__generic uchar*)({pe})) = {ve};")
                        elif nv == "ptr":
                            if align >= 8:
                                out_lines.append(f"    *((__generic gptr_t*)({pe})) = ({ve});")
                            else:
                                out_lines.append(f"    wr_u64({pe}, (ulong)(size_t)({ve}));")
                        elif nv == "i64":
                            out_lines.append(f"    wr_u64({pe}, {ve});")
                        elif sz <= align:
                            ct = ts.c_type(nv)
                            out_lines.append(f"    *((__generic {ct}*)({pe})) = {ve};")
                        else:
                            out_lines.append(f"    wr_u{sz * 8}({pe}, {ve});")
                    continue

                if "=" not in body:
                    rhs = body
                    lhs = None
                else:
                    lhs, rhs = [x.strip() for x in body.split("=", 1)]
                if rhs.startswith("tail "):
                    rhs = rhs[5:].strip()

                if rhs.startswith("phi "):
                    continue
                if rhs.startswith("alloca "):
                    continue

                if rhs.startswith("call "):
                    m_c = re.match(r"^call\s+(?:spir_func\s+|fastcc\s+)?(.*?)\s+(@[A-Za-z0-9_$.]+)\((.*)\)(?:\s*\[.*\])?(?:\s+#\d+)?$", rhs)
                    assert m_c, f"cannot parse call: {rhs}"
                    _rty, callee, args_s = m_c.groups()
                    raw_args = split_top_level(args_s) if args_s.strip() else []
                    if callee in ("@llvm.assume", "@llvm.experimental.noalias.scope.decl"):
                        continue
                    if callee == "@llvm.trap":
                        if fn.ret_ty == "void":
                            out_lines.append("    return;")
                        else:
                            ct = ts.c_type(fn.ret_ty)
                            out_lines.append(f"    return (({ct}){{0}});")
                        continue
                    if callee.startswith("@llvm.memcpy."):
                        _, dst = clean_param_attrs_or_val(raw_args[0], ts)
                        _, src = clean_param_attrs_or_val(raw_args[1], ts)
                        _, cnt = clean_param_attrs_or_val(raw_args[2], ts)
                        out_lines.append(
                            f"    rust_memcpy({fmt_val('ptr', dst, vm)}, {fmt_val('ptr', src, vm)}, (ulong){fmt_val('i64', cnt, vm)});"
                        )
                        continue
                    if callee.startswith("@llvm.memset."):
                        _, dst = clean_param_attrs_or_val(raw_args[0], ts)
                        _, bval = clean_param_attrs_or_val(raw_args[1], ts)
                        _, cnt = clean_param_attrs_or_val(raw_args[2], ts)
                        out_lines.append(
                            f"    rust_memset({fmt_val('ptr', dst, vm)}, {fmt_val('i8', bval, vm)}, (ulong){fmt_val('i64', cnt, vm)});"
                        )
                        continue
                    if callee == "@llvm.fshl.i32":
                        vals = [fmt_val("i32", clean_param_attrs_or_val(a, ts)[1], vm) for a in raw_args]
                        out_lines.append(f"    {vm.get(lhs)} = llvm_fshl_u32({', '.join(vals)});")
                        continue
                    if callee == "@llvm.bswap.i64":
                        _, xv = clean_param_attrs_or_val(raw_args[0], ts)
                        out_lines.append(f"    {vm.get(lhs)} = llvm_bswap_u64({fmt_val('i64', xv, vm)});")
                        continue
                    if callee in ("@llvm.umin.i32", "@llvm.umin.i64", "@llvm.umax.i32", "@llvm.umax.i64"):
                        ity = "i32" if callee.endswith(".i32") else "i64"
                        op_cmp = "<" if "umin" in callee else ">"
                        vals = [fmt_val(ity, clean_param_attrs_or_val(a, ts)[1], vm) for a in raw_args]
                        out_lines.append(f"    {vm.get(lhs)} = ({vals[0]} {op_cmp} {vals[1]} ? {vals[0]} : {vals[1]});")
                        continue
                    assert callee in func_map, f"unhandled call target: {callee}"
                    cfn = func_map[callee]
                    cargs = []
                    for (pty, _), ra in zip(cfn.params, raw_args):
                        # Strip param attrs before value (`ptr addrspace(4) noalias ... %x`)
                        _, aval = clean_param_attrs_or_val(ra, ts)
                        cargs.append(fmt_val(pty, aval, vm))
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
                    assert m_ac, rhs
                    out_lines.append(f"    {dlhs} = {vm.get(m_ac.group(1))};")
                elif rhs.startswith("getelementptr "):
                    r = re.sub(r"^getelementptr\s+(?:inbounds\s+)?(?:nuw\s+|nsw\s+|inrange\s+)*", "", rhs)
                    parts = split_top_level(r)
                    cur_ty = ts.norm(parts[0])
                    pty, base_tok = split_typed_val(parts[1])
                    expr = fmt_val(pty, base_tok, vm)
                    off_terms: list[str] = []
                    for idx_i, ipart in enumerate(parts[2:]):
                        ity, itok = split_typed_val(ipart)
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
                    order = "memory_order_relaxed"
                    if r.startswith("atomic "):
                        is_atom = True
                        r = r[7:].strip()
                    align = 1
                    m_al = re.search(r",\s*align\s+(\d+).*$", r)
                    if m_al:
                        align = int(m_al.group(1))
                        r = r[: m_al.start()].strip()
                    if is_atom:
                        for ord_k, ord_v in [
                            ("monotonic", "memory_order_relaxed"),
                            ("acquire", "memory_order_acquire"),
                            ("seq_cst", "memory_order_seq_cst"),
                        ]:
                            if r.endswith(" " + ord_k):
                                order = ord_v
                                r = r[: -(len(ord_k) + 1)].strip()
                                break
                    parts = split_top_level(r)
                    vty = ts.norm(parts[0])
                    pty, ptok = split_typed_val(parts[1])
                    pe = fmt_val(pty, ptok, vm)
                    if is_atom:
                        assert vty == "i32"
                        out_lines.append(
                            f"    {dlhs} = atomic_load_explicit((volatile __generic atomic_uint*)({pe}), {order}, memory_scope_device);"
                        )
                    elif vty == "ptr":
                        if align >= 8:
                            out_lines.append(f"    {dlhs} = *((__generic gptr_t const *)({pe}));")
                        else:
                            out_lines.append(f"    {dlhs} = (__generic uchar*)(size_t)rd_u64({pe});")
                    elif vty == "i64":
                        out_lines.append(f"    {dlhs} = rd_u64({pe});")
                    else:
                        sz = ts.size_of(vty)
                        if vty == "i1":
                            out_lines.append(f"    {dlhs} = (*((__generic const uchar*)({pe}))) & 1U;")
                        elif sz <= align:
                            ct = ts.c_type(vty)
                            out_lines.append(f"    {dlhs} = *((__generic const {ct}*)({pe}));")
                        else:
                            out_lines.append(f"    {dlhs} = rd_u{sz * 8}({pe});")
                elif rhs.startswith("atomicrmw "):
                    # atomicrmw add/sub/xchg ptr, i32 val order, align 4
                    m_ar = re.match(r"^atomicrmw\s+(\w+)\s+(.+)$", rhs)
                    op, rest = m_ar.groups()
                    rest = re.sub(r",\s*align\s+\d+.*$", "", rest).strip()
                    order = "memory_order_relaxed"
                    for ord_k, ord_v in [
                        ("monotonic", "memory_order_relaxed"),
                        ("acquire", "memory_order_acquire"),
                        ("release", "memory_order_release"),
                        ("acq_rel", "memory_order_acq_rel"),
                        ("seq_cst", "memory_order_seq_cst"),
                    ]:
                        if rest.endswith(" " + ord_k):
                            order = ord_v
                            rest = rest[: -(len(ord_k) + 1)].strip()
                            break
                    parts = split_top_level(rest)
                    pty, ptok = split_typed_val(parts[0])
                    vty, vtok = split_typed_val(parts[1])
                    assert ts.norm(vty) == "i32"
                    pe = fmt_val(pty, ptok, vm)
                    ve = fmt_val(vty, vtok, vm)
                    fn_op = {"add": "atomic_fetch_add_explicit", "sub": "atomic_fetch_sub_explicit", "xchg": "atomic_exchange_explicit"}[op]
                    out_lines.append(
                        f"    {dlhs} = {fn_op}((volatile __generic atomic_uint*)({pe}), {ve}, {order}, memory_scope_device);"
                    )
                elif rhs.startswith("cmpxchg "):
                    rest = re.sub(r",\s*align\s+\d+.*$", "", rhs[8:]).strip()
                    # strip trailing two orders
                    ords = []
                    for _ in range(2):
                        for ord_k, ord_v in [
                            ("monotonic", "memory_order_relaxed"),
                            ("acquire", "memory_order_acquire"),
                            ("release", "memory_order_release"),
                            ("acq_rel", "memory_order_acq_rel"),
                            ("seq_cst", "memory_order_seq_cst"),
                        ]:
                            if rest.endswith(" " + ord_k):
                                ords.append(ord_v)
                                rest = rest[: -(len(ord_k) + 1)].strip()
                                break
                    fail_ord, succ_ord = ords[0], ords[1]
                    parts = split_top_level(rest)
                    pty, ptok = split_typed_val(parts[0])
                    ety, etok = split_typed_val(parts[1])
                    dty, dtok = split_typed_val(parts[2])
                    assert ts.norm(ety) == "i32"
                    agg_ct = ts.c_type(ssa_types[lhs])
                    pe = fmt_val(pty, ptok, vm)
                    ee = fmt_val(ety, etok, vm)
                    de = fmt_val(dty, dtok, vm)
                    out_lines.append(f"    {{ uint _cx_e = {ee}; int _cx_ok = atomic_compare_exchange_strong_explicit((volatile __generic atomic_uint*)({pe}), &_cx_e, {de}, {succ_ord}, {fail_ord}, memory_scope_device); {dlhs} = (({agg_ct}){{ _cx_e, (uchar)(_cx_ok ? 1 : 0) }}); }}")
                elif rhs.startswith("extractvalue "):
                    parts = split_top_level(rhs[13:])
                    aty, atok = split_typed_val(parts[0])
                    fidx = int(parts[1])
                    out_lines.append(f"    {dlhs} = {fmt_val(aty, atok, vm)}.f{fidx};")
                elif rhs.startswith("insertvalue "):
                    parts = split_top_level(rhs[12:])
                    aty, atok = split_typed_val(parts[0])
                    vty, vtok = split_typed_val(parts[1])
                    fidx = int(parts[2])
                    out_lines.append(f"    {{ {dlhs} = {fmt_val(aty, atok, vm)}; {dlhs}.f{fidx} = {fmt_val(vty, vtok, vm)}; }}")
                elif rhs.startswith("ptrtoint "):
                    r = rhs[9:].strip()
                    src_p, dst_t = r.rsplit(" to ", 1)
                    pty, ptok = split_typed_val(src_p)
                    dt = ts.c_type(dst_t)
                    out_lines.append(f"    {dlhs} = ({dt})(size_t)({fmt_val(pty, ptok, vm)});")
                elif rhs.startswith("inttoptr "):
                    r = rhs[9:].strip()
                    src_i, _ = r.rsplit(" to ", 1)
                    ity, itok = split_typed_val(src_i)
                    out_lines.append(f"    {dlhs} = (__generic uchar*)(size_t)({fmt_val(ity, itok, vm)});")
                elif rhs.startswith(("trunc ", "zext ", "sext ")):
                    op = rhs.split()[0]
                    rest_c = re.sub(r"^(?:(?:nneg|nuw|nsw)\s+)+", "", rhs[len(op) + 1 :].strip())
                    src_p, dst_t = rest_c.rsplit(" to ", 1)
                    sty, stok = split_typed_val(src_p)
                    sn = ts.norm(sty)
                    dn = ts.norm(dst_t)
                    se = fmt_val(sn, stok, vm)
                    dct = ts.c_type(dn)
                    if op == "trunc":
                        mask = "( & 1U)" if dn == "i1" else ""
                        if dn == "i1":
                            out_lines.append(f"    {dlhs} = (uchar)({se} & 1U);")
                        else:
                            out_lines.append(f"    {dlhs} = ({dct})({se});")
                    elif op == "zext":
                        if sn == "i1":
                            out_lines.append(f"    {dlhs} = ({dct})(({se}) & 1U);")
                        else:
                            out_lines.append(f"    {dlhs} = ({dct})({se});")
                    else:  # sext
                        if sn == "i1":
                            out_lines.append(f"    {dlhs} = ({dct})((({se}) & 1U) ? -1L : 0L);")
                        else:
                            sct = ts.c_signed(sn)
                            out_lines.append(f"    {dlhs} = ({dct})(long)(({sct})({se}));")
                elif rhs.startswith("icmp "):
                    m_ic = re.match(r"^icmp\s+(?:samesign\s+)?(\w+)\s+(.+)$", rhs)
                    pred, rest = m_ic.groups()
                    p0, p1 = split_top_level(rest)
                    ty, a_tok = split_typed_val(p0)
                    tn = ts.norm(ty)
                    ae = fmt_val(tn, a_tok, vm)
                    be = fmt_val(tn, p1, vm)
                    if tn == "ptr" and pred not in ("eq", "ne"):
                        ae = f"(ulong)(size_t)({ae})"
                        be = f"(ulong)(size_t)({be})"
                    if pred in ("slt", "sle", "sgt", "sge"):
                        sct = ts.c_signed(tn)
                        ae = f"(({sct})({ae}))"
                        be = f"(({sct})({be}))"
                    cmp_op = {
                        "eq": "==", "ne": "!=",
                        "ult": "<", "ule": "<=", "ugt": ">", "uge": ">=",
                        "slt": "<", "sle": "<=", "sgt": ">", "sge": ">=",
                    }[pred]
                    out_lines.append(f"    {dlhs} = (uchar)(({ae} {cmp_op} {be}) ? 1U : 0U);")
                elif rhs.startswith("select "):
                    parts = split_top_level(rhs[7:])
                    _, ctok = split_typed_val(parts[0])
                    ty, ttok = split_typed_val(parts[1])
                    _, ftok = split_typed_val(parts[2])
                    out_lines.append(
                        f"    {dlhs} = (({fmt_val('i1', ctok, vm)} & 1U) ? {fmt_val(ty, ttok, vm)} : {fmt_val(ty, ftok, vm)});"
                    )
                else:
                    m_b = re.match(
                        r"^(add|sub|mul|udiv|sdiv|urem|srem|and|or|xor|shl|lshr|ashr)\s+(?:(?:nuw|nsw|exact|disjoint)\s+)*(.+)$",
                        rhs,
                    )
                    assert m_b, f"unhandled LLVM instruction: {ln}"
                    op, rest = m_b.groups()
                    p0, p1 = split_top_level(rest)
                    ty, a_tok = split_typed_val(p0)
                    tn = ts.norm(ty)
                    ae = fmt_val(tn, a_tok, vm)
                    be = fmt_val(tn, p1, vm)
                    ct = ts.c_type(tn)
                    if op in ("sdiv", "srem", "ashr"):
                        sct = ts.c_signed(tn)
                        c_op = {"sdiv": "/", "srem": "%", "ashr": ">>"}[op]
                        out_lines.append(f"    {dlhs} = ({ct})(({sct})({ae}) {c_op} ({sct})({be}));")
                    else:
                        c_op = {
                            "add": "+", "sub": "-", "mul": "*", "udiv": "/", "urem": "%",
                            "and": "&", "or": "|", "xor": "^", "shl": "<<", "lshr": ">>",
                        }[op]
                        mask = " & 1U" if tn == "i1" else ""
                        out_lines.append(f"    {dlhs} = ({ct})((({ct})({ae}) {c_op} ({ct})({be})){mask});")

        out_lines.append("}")
        func_bodies.append("\n".join(out_lines))

    # Emit header, helpers, struct typedefs, globals, declarations, functions, and OpenCL kernels
    hdr = [
        "// Generated from panic_immediate_abort Rust LLVM IR by async-opencl/ir-to-openclc.py",
        "",
        "typedef __generic uchar* gptr_t;",
        "",
        "static inline ushort rd_u16(__generic const uchar *p) {",
        "    return (ushort)p[0] | ((ushort)p[1] << 8);",
        "}",
        "static inline uint rd_u32(__generic const uchar *p) {",
        "    return (uint)p[0] | ((uint)p[1] << 8) | ((uint)p[2] << 16) | ((uint)p[3] << 24);",
        "}",
        "static inline ulong rd_u64(__generic const uchar *p) {",
        "    return (ulong)rd_u32(p) | ((ulong)rd_u32(p + 4) << 32);",
        "}",
        "static inline void wr_u16(__generic uchar *p, ushort v) {",
        "    p[0] = (uchar)(v & 0xffU); p[1] = (uchar)((v >> 8) & 0xffU);",
        "}",
        "static inline void wr_u32(__generic uchar *p, uint v) {",
        "    p[0] = (uchar)(v & 0xffU); p[1] = (uchar)((v >> 8) & 0xffU);",
        "    p[2] = (uchar)((v >> 16) & 0xffU); p[3] = (uchar)((v >> 24) & 0xffU);",
        "}",
        "static inline void wr_u64(__generic uchar *p, ulong v) {",
        "    wr_u32(p, (uint)(v & 0xffffffffUL)); wr_u32(p + 4, (uint)(v >> 32));",
        "}",
        "static inline void rust_memcpy(__generic uchar *dst, __generic const uchar *src, ulong n) {",
        "    for (ulong i = 0; i < n; ++i) dst[i] = src[i];",
        "}",
        "static inline void rust_memset(__generic uchar *dst, uchar val, ulong n) {",
        "    for (ulong i = 0; i < n; ++i) dst[i] = val;",
        "}",
        "static inline uint llvm_fshl_u32(uint a, uint b, uint s) {",
        "    uint sh = s & 31U;",
        "    return sh == 0U ? a : ((a << sh) | (b >> (32U - sh)));",
        "}",
        "static inline ulong llvm_bswap_u64(ulong x) {",
        "    return ((x & 0x00000000000000ffUL) << 56) | ((x & 0x000000000000ff00UL) << 40) |",
        "           ((x & 0x0000000000ff0000UL) << 24) | ((x & 0x00000000ff000000UL) << 8)  |",
        "           ((x & 0x000000ff00000000UL) >> 8)  | ((x & 0x0000ff0000000000UL) >> 24) |",
        "           ((x & 0x00ff000000000000UL) >> 40) | ((x & 0xff00000000000000UL) >> 56);",
        "}",
        "",
    ]

    for t in ts.struct_order:
        cname = ts.struct_defs[t]
        fstr = " ".join(f"{ts.c_type(fty)} f{idx};" for idx, fty in enumerate(ts.struct_fields[t]))
        hdr.append(f"typedef struct {{ {fstr} }} {cname};")
    if ts.struct_order:
        hdr.append("")

    for sym, ty, align, _as, _init in globals_list:
        sz = max(1, ts.size_of(ty))
        hdr.append(f"__global uchar {glob_cnames[sym]}[{sz}] __attribute__((aligned({max(4, align)}))) = {{0}};")
    if globals_list:
        hdr.append("")

    hdr.extend(func_decls)
    hdr.append("")
    hdr.extend(func_bodies)
    hdr.append("")

    # OpenCL kernel entry points matching async-opencl-host ABI
    hdr.append(
        "__kernel void k_query_sizes(__global uint *out) {\n"
        "    if (get_group_id(0) == 0) fn_query_sizes((__generic uchar*)out);\n"
        "}\n"
    )
    if "@step_init_heap" in func_cnames:
        hdr.append(
            "__kernel void k_init_heap(__global uchar *base, uint cap) {\n"
            "    if (get_group_id(0) == 0) fn_step_init_heap((__generic uchar*)base, cap);\n"
            "}\n"
        )
    for step in ("step_basic", "step_two_await", "step_cbor", "step_self_ref", "step_alloc"):
        if f"@{step}" in func_cnames:
            kname = "k_" + step[len("step_"):]
            hdr.append(
                f"__kernel void {kname}(__global uchar *wire, __global uchar *slots, uint stride, uint count) {{\n"
                f"    uint idx = (uint)get_group_id(0);\n"
                f"    fn_{step}((__generic uchar*)wire, (__generic uchar*)slots, stride, count, idx);\n"
                f"}}\n"
            )

    return "\n".join(hdr)


def clean_params_hack_placeholder():
    pass


def clean_param_attrs_or_val(arg_s: str, ts: TypeSys) -> tuple[str, str]:
    s = arg_s.strip()
    # Extract type from start and value from end
    if s.startswith("ptr addrspace("):
        ty = re.match(r"^ptr addrspace\(\d+\)", s).group(0)
        rest = s[len(ty) :].strip()
    elif s.startswith("ptr"):
        ty = "ptr"
        rest = s[3:].strip()
    elif s.startswith("{"):
        ty, rest = split_typed_val(s)
    else:
        ty = s.split()[0]
        rest = s[len(ty) :].strip()
    # Check for constant expr at end like `addrspacecast (...)` or `inttoptr (...)`
    for k in ("addrspacecast", "inttoptr"):
        idx = rest.find(k + " ")
        if idx != -1:
            return ty, rest[idx:].strip()
    # Otherwise strip leading parameter attributes: noundef, nonnull, noalias, nofree, readonly, writeonly, writable, nocapture, align N, range(...)
    toks = rest.split()
    return ty, toks[-1]


def main() -> None:
    if len(sys.argv) < 3:
        sys.exit("usage: ir-to-openclc.py <in.ll> <out.cl>")
    with open(sys.argv[1], "r", encoding="utf-8") as f:
        src = f.read()
    dst = translate_module(src)
    with open(sys.argv[2], "w", encoding="utf-8") as f:
        f.write(dst)


if __name__ == "__main__":
    main()
