#!/usr/bin/env python3
"""Static ELF32 analyzer for RV32 and Thumb embedded builds.

Parses ELF32 sections, `.symtab`, and LLVM `-Z emit-stack-sizes` `.stack_sizes`
entries, enforces ESP32-C3/C6 flash/RAM/stack budgets, and (for `EM_RISCV`)
decodes RV32IC direct/tail call edges to verify zero recursion and bound total
call-chain stack depth.
"""

from __future__ import annotations

import argparse
import json
import struct
import sys
from dataclasses import dataclass, field
from pathlib import Path

ELF_MAGIC = b"\x7fELF"
ELFCLASS32 = 1
ELFDATA2LSB = 1
EM_ARM = 40
EM_RISCV = 243

SHT_SYMTAB = 2
SHT_STRTAB = 3
SHT_NOBITS = 8
STT_FUNC = 2

SHF_WRITE = 0x1
SHF_ALLOC = 0x2
SHF_EXECINSTR = 0x4


def _sext(val: int, bits: int) -> int:
    sign = 1 << (bits - 1)
    return (val & (sign - 1)) - (val & sign)


def _read_uleb128(data: bytes, pos: int) -> tuple[int, int]:
    val = 0
    shift = 0
    while pos < len(data):
        b = data[pos]
        pos += 1
        val |= (b & 0x7F) << shift
        if (b & 0x80) == 0:
            return val, pos
        shift += 7
        if shift > 63:
            raise ValueError("ULEB128 overflow in .stack_sizes")
    raise ValueError("truncated ULEB128 in .stack_sizes")


@dataclass
class ElfSection:
    name: str
    sh_type: int
    sh_flags: int
    sh_addr: int
    sh_offset: int
    sh_size: int
    sh_link: int
    sh_entsize: int
    data: bytes = b""


@dataclass
class ElfFunc:
    name: str
    addr: int
    size: int


@dataclass
class CallGraphReport:
    cycles: list[list[str]] = field(default_factory=list)
    indirect_calls: list[tuple[str, int]] = field(default_factory=list)
    max_chain_bytes: int = 0
    critical_path: list[str] = field(default_factory=list)
    unresolved_stack_fns: list[str] = field(default_factory=list)


def parse_elf32(raw: bytes) -> tuple[int, int, list[ElfSection], dict[int, ElfFunc]]:
    if len(raw) < 52 or raw[:4] != ELF_MAGIC:
        raise ValueError("not an ELF file")
    if raw[4] != ELFCLASS32 or raw[5] != ELFDATA2LSB:
        raise ValueError("expected little-endian ELF32")

    _e_type, e_machine, _e_ver, e_entry, _e_phoff, e_shoff, _e_flags, _ehsize, _phentsize, _phnum, e_shentsize, e_shnum, e_shstrndx = struct.unpack_from(
        "<HHIIIIIHHHHHH", raw, 16
    )
    if e_shoff == 0 or e_shnum == 0:
        raise ValueError("ELF has no section headers")

    raw_secs: list[tuple[int, int, int, int, int, int, int, int]] = []
    for i in range(e_shnum):
        off = e_shoff + i * e_shentsize
        sh_name, sh_type, sh_flags, sh_addr, sh_offset, sh_size, sh_link, _sh_info, _sh_addralign, sh_entsize = struct.unpack_from(
            "<IIIIIIIIII", raw, off
        )
        raw_secs.append((sh_name, sh_type, sh_flags, sh_addr, sh_offset, sh_size, sh_link, sh_entsize))

    shstr_off, shstr_sz = raw_secs[e_shstrndx][4], raw_secs[e_shstrndx][5]
    shstr = raw[shstr_off : shstr_off + shstr_sz]

    def read_cstr(blob: bytes, idx: int) -> str:
        if idx >= len(blob):
            return ""
        end = blob.find(b"\x00", idx)
        if end == -1:
            end = len(blob)
        return blob[idx:end].decode("utf-8", errors="replace")

    sections: list[ElfSection] = []
    for sh_name, sh_type, sh_flags, sh_addr, sh_offset, sh_size, sh_link, sh_entsize in raw_secs:
        data = b"" if sh_type == SHT_NOBITS else raw[sh_offset : sh_offset + sh_size]
        sections.append(
            ElfSection(
                name=read_cstr(shstr, sh_name),
                sh_type=sh_type,
                sh_flags=sh_flags,
                sh_addr=sh_addr,
                sh_offset=sh_offset,
                sh_size=sh_size,
                sh_link=sh_link,
                sh_entsize=sh_entsize,
                data=data,
            )
        )

    funcs: dict[int, ElfFunc] = {}
    for sec in sections:
        if sec.sh_type != SHT_SYMTAB or sec.sh_entsize < 16:
            continue
        str_sec = sections[sec.sh_link] if sec.sh_link < len(sections) else None
        strtab = str_sec.data if str_sec else b""
        for off in range(0, len(sec.data) - 15, sec.sh_entsize):
            st_name, st_value, st_size, st_info, _st_other, _st_shndx = struct.unpack_from("<IIIBBH", sec.data, off)
            if (st_info & 0xF) != STT_FUNC:
                continue
            addr = st_value & ~1 if e_machine == EM_ARM else st_value
            name = read_cstr(strtab, st_name)
            if not name or name.startswith("$"):
                continue
            prev = funcs.get(addr)
            if prev is None or (st_size > prev.size):
                funcs[addr] = ElfFunc(name=name, addr=addr, size=st_size)

    return e_machine, e_entry, sections, funcs


def parse_stack_sizes(sections: list[ElfSection], e_machine: int) -> dict[int, int]:
    sizes: dict[int, int] = {}
    for sec in sections:
        if not sec.name.startswith(".stack_sizes") or not sec.data:
            continue
        pos = 0
        while pos < len(sec.data):
            if pos + 4 > len(sec.data):
                raise ValueError(f"truncated address in {sec.name} at offset {pos}")
            (addr,) = struct.unpack_from("<I", sec.data, pos)
            pos += 4
            if e_machine == EM_ARM:
                addr &= ~1
            frame_sz, pos = _read_uleb128(sec.data, pos)
            if addr in sizes:
                sizes[addr] = max(sizes[addr], frame_sz)
            else:
                sizes[addr] = frame_sz
    return sizes


def decode_rv32ic_edges(
    text_addr: int,
    text_bytes: bytes,
    fn: ElfFunc,
    func_addrs: set[int],
) -> tuple[set[int], list[int]]:
    """Decode direct calls/tail-calls and unexpected indirect calls within one RV32IC function."""
    callees: set[int] = set()
    indirect: list[int] = []
    fn_start = fn.addr
    fn_end = fn.addr + max(fn.size, 2)
    off = fn_start - text_addr
    end_off = min(len(text_bytes), fn_end - text_addr)
    if off < 0 or off >= len(text_bytes):
        return callees, indirect

    # Track register -> address computed via AUIPC (+ ADDI) within a straight-line window.
    auipc_regs: dict[int, int] = {}

    while off + 2 <= end_off:
        pc = text_addr + off
        (h0,) = struct.unpack_from("<H", text_bytes, off)
        if (h0 & 0x3) != 0x3:
            # 16-bit compressed RV32C instruction
            quad = h0 & 0x3
            funct3 = (h0 >> 13) & 0x7
            if quad == 0b01 and funct3 in (0b001, 0b101):
                # C.JAL (001) or C.J (101)
                imm = (
                    (((h0 >> 12) & 1) << 11)
                    | (((h0 >> 11) & 1) << 4)
                    | (((h0 >> 9) & 3) << 8)
                    | (((h0 >> 8) & 1) << 10)
                    | (((h0 >> 7) & 1) << 6)
                    | (((h0 >> 6) & 1) << 7)
                    | (((h0 >> 3) & 7) << 1)
                    | (((h0 >> 2) & 1) << 5)
                )
                target = (pc + _sext(imm, 12)) & 0xFFFF_FFFE
                if funct3 == 0b001:
                    if target in func_addrs:
                        callees.add(target)
                else:
                    if (target < fn_start or target >= fn_end) and target in func_addrs:
                        callees.add(target)
                auipc_regs.clear()
            elif quad == 0b10 and funct3 == 0b100:
                bit12 = (h0 >> 12) & 1
                rs1 = (h0 >> 7) & 0x1F
                rs2 = (h0 >> 2) & 0x1F
                if rs2 == 0 and rs1 != 0:
                    if bit12 == 0:
                        # C.JR rs1
                        if rs1 == 1:
                            pass  # ret
                        elif rs1 in auipc_regs:
                            target = auipc_regs[rs1] & 0xFFFF_FFFE
                            if (target < fn_start or target >= fn_end) and target in func_addrs:
                                callees.add(target)
                        else:
                            indirect.append(pc)
                    else:
                        # C.JALR rs1
                        if rs1 in auipc_regs:
                            target = auipc_regs[rs1] & 0xFFFF_FFFE
                            if target in func_addrs:
                                callees.add(target)
                        else:
                            indirect.append(pc)
                    auipc_regs.clear()
            elif quad == 0b01 and funct3 in (0b110, 0b111):
                # C.BEQZ / C.BNEZ
                auipc_regs.clear()
            elif quad == 0b01 and funct3 == 0b000:
                rd = (h0 >> 7) & 0x1F
                if rd != 0:
                    if rd in auipc_regs:
                        nzimm = (((h0 >> 12) & 1) << 5) | ((h0 >> 2) & 0x1F)
                        auipc_regs[rd] = (auipc_regs[rd] + _sext(nzimm, 6)) & 0xFFFF_FFFF
            elif quad == 0b01 and funct3 in (0b010, 0b011):
                rd = (h0 >> 7) & 0x1F
                if rd != 0:
                    auipc_regs.pop(rd, None)
            elif quad == 0b00:
                rd = ((h0 >> 2) & 0x7) + 8
                auipc_regs.pop(rd, None)
            elif quad == 0b10 and funct3 in (0b000, 0b001, 0b010, 0b011, 0b100):
                rd = (h0 >> 7) & 0x1F
                if rd != 0:
                    auipc_regs.pop(rd, None)
            off += 2
            continue

        if off + 4 > end_off:
            break
        (inst,) = struct.unpack_from("<I", text_bytes, off)
        opcode = inst & 0x7F
        rd = (inst >> 7) & 0x1F
        funct3 = (inst >> 12) & 0x7
        rs1 = (inst >> 15) & 0x1F

        if opcode == 0x17:  # AUIPC
            imm20 = inst & 0xFFFF_F000
            if imm20 & 0x8000_0000:
                imm20 -= 0x1_0000_0000
            if rd != 0:
                auipc_regs[rd] = (pc + imm20) & 0xFFFF_FFFF
        elif opcode == 0x13 and funct3 == 0:  # ADDI
            imm12 = _sext((inst >> 20) & 0xFFF, 12)
            if rd != 0:
                if rs1 in auipc_regs:
                    auipc_regs[rd] = (auipc_regs[rs1] + imm12) & 0xFFFF_FFFF
                else:
                    auipc_regs.pop(rd, None)
        elif opcode == 0x6F:  # JAL
            imm = (
                (((inst >> 31) & 1) << 20)
                | (((inst >> 12) & 0xFF) << 12)
                | (((inst >> 20) & 1) << 11)
                | (((inst >> 21) & 0x3FF) << 1)
            )
            target = (pc + _sext(imm, 21)) & 0xFFFF_FFFE
            if rd in (1, 5):
                if target in func_addrs:
                    callees.add(target)
            elif rd == 0 and (target < fn_start or target >= fn_end) and target in func_addrs:
                callees.add(target)
            auipc_regs.clear()
        elif opcode == 0x67 and funct3 == 0:  # JALR
            imm12 = _sext((inst >> 20) & 0xFFF, 12)
            if rd == 0 and rs1 == 1 and imm12 == 0:
                pass  # ret
            elif rs1 in auipc_regs:
                target = (auipc_regs[rs1] + imm12) & 0xFFFF_FFFE
                if (rd in (1, 5) or target < fn_start or target >= fn_end) and target in func_addrs:
                    callees.add(target)
            else:
                indirect.append(pc)
            auipc_regs.clear()
        elif opcode == 0x63:  # BRANCH
            auipc_regs.clear()
        else:
            if rd != 0:
                auipc_regs.pop(rd, None)
        off += 4

    return callees, indirect


def analyze_call_graph(
    e_machine: int,
    sections: list[ElfSection],
    funcs: dict[int, ElfFunc],
    stack_sizes: dict[int, int],
    roots: list[int],
) -> CallGraphReport:
    report = CallGraphReport()
    if e_machine != EM_RISCV:
        return report

    text_secs = [s for s in sections if (s.sh_flags & SHF_EXECINSTR) and s.sh_size > 0]
    func_addrs = set(funcs.keys())
    graph: dict[int, set[int]] = {}
    for addr, fn in funcs.items():
        callees: set[int] = set()
        for ts in text_secs:
            if ts.sh_addr <= addr < ts.sh_addr + ts.sh_size:
                c, ind = decode_rv32ic_edges(ts.sh_addr, ts.data, fn, func_addrs)
                callees |= c
                for pc in ind:
                    report.indirect_calls.append((fn.name, pc))
                break
        graph[addr] = callees

    if not roots:
        roots = sorted(funcs.keys())

    # 3-color DFS for cycles + worst-case stack chain memoization
    state: dict[int, int] = {}  # 0=unvisited, 1=visiting, 2=done
    memo: dict[int, tuple[int, list[str]]] = {}
    stack_trace: list[int] = []

    def dfs(u: int) -> tuple[int, list[str]]:
        st = state.get(u, 0)
        if st == 1:
            idx = stack_trace.index(u)
            cyc = [funcs[a].name for a in stack_trace[idx:]] + [funcs[u].name]
            report.cycles.append(cyc)
            return 0, []
        if st == 2:
            return memo[u]

        state[u] = 1
        stack_trace.append(u)
        fn = funcs[u]
        if u not in stack_sizes:
            report.unresolved_stack_fns.append(fn.name)
        self_sz = stack_sizes.get(u, 0)

        best_child = 0
        best_path: list[str] = []
        for v in sorted(graph.get(u, ())):
            csz, cpath = dfs(v)
            if csz > best_child or (csz == best_child and len(cpath) > len(best_path)):
                best_child = csz
                best_path = cpath

        stack_trace.pop()
        state[u] = 2
        res = (self_sz + best_child, [f"{fn.name}({self_sz}B)"] + best_path)
        memo[u] = res
        return res

    best_total = 0
    best_path: list[str] = []
    for r in roots:
        if r not in funcs:
            continue
        tot, path = dfs(r)
        if tot > best_total:
            best_total = tot
            best_path = path

    report.max_chain_bytes = best_total
    report.critical_path = best_path
    return report


def verify_elf(
    elf_path: Path,
    *,
    max_flash_bytes: int,
    max_ram_bytes: int,
    max_frame_bytes: int,
    max_stack_bytes: int,
    allow_indirect: bool = False,
    allow_wrapper_cycles: list[str] | None = None,
    entries: list[str] | None = None,
) -> dict:
    raw = elf_path.read_bytes()
    e_machine, e_entry, sections, funcs = parse_elf32(raw)
    stack_sizes = parse_stack_sizes(sections, e_machine)

    if not stack_sizes:
        raise ValueError(f"{elf_path}: missing or empty .stack_sizes (compile with -Z emit-stack-sizes)")

    text_bytes = sum(s.sh_size for s in sections if s.name == ".text" or s.name.startswith(".text."))
    rodata_bytes = sum(
        s.sh_size
        for s in sections
        if s.name in (".rodata", ".srodata") or s.name.startswith((".rodata.", ".srodata."))
    )
    data_bytes = sum(
        s.sh_size
        for s in sections
        if s.name in (".data", ".sdata") or s.name.startswith((".data.", ".sdata."))
    )
    bss_bytes = sum(
        s.sh_size
        for s in sections
        if s.name in (".bss", ".sbss") or s.name.startswith((".bss.", ".sbss."))
    )

    flash_bytes = text_bytes + rodata_bytes + data_bytes
    ram_bytes = data_bytes + bss_bytes

    frames: list[tuple[str, int, int]] = []
    for addr, sz in stack_sizes.items():
        name = funcs[addr].name if addr in funcs else f"0x{addr:08x}"
        frames.append((name, addr, sz))
    frames.sort(key=lambda x: (-x[2], x[1]))
    max_frame_name, _, max_frame_actual = frames[0]

    roots: list[int] = []
    if entries:
        by_name = {f.name: a for a, f in funcs.items()}
        for e in entries:
            if e in by_name:
                roots.append(by_name[e])
    if not roots and (e_entry in funcs):
        roots = [e_entry]

    cg = analyze_call_graph(e_machine, sections, funcs, stack_sizes, roots)

    wrapper_pats = allow_wrapper_cycles or []
    waived_cycles: list[list[str]] = []
    unexpected_cycles: list[list[str]] = []
    for cyc in cg.cycles:
        if len(cyc) == 2 and cyc[0] == cyc[1] and any(p in cyc[0] for p in wrapper_pats):
            waived_cycles.append(cyc)
        else:
            unexpected_cycles.append(cyc)

    errors: list[str] = []
    if flash_bytes > max_flash_bytes:
        errors.append(f"flash footprint {flash_bytes} B > budget {max_flash_bytes} B")
    if ram_bytes > max_ram_bytes:
        errors.append(f"static RAM (.data+.bss) {ram_bytes} B > budget {max_ram_bytes} B")
    if max_frame_actual > max_frame_bytes:
        errors.append(
            f"oversized stack frame {max_frame_name}={max_frame_actual} B > budget {max_frame_bytes} B"
        )
    if unexpected_cycles:
        errors.append(f"recursion detected: {unexpected_cycles}")
    if e_machine == EM_RISCV and cg.max_chain_bytes > max_stack_bytes:
        errors.append(
            f"call-chain stack depth {cg.max_chain_bytes} B > budget {max_stack_bytes} B "
            f"({' -> '.join(cg.critical_path)})"
        )
    if not allow_indirect and cg.indirect_calls:
        formatted = [f"{fn}@0x{pc:08x}" for fn, pc in cg.indirect_calls]
        errors.append(f"unexpected indirect call(s): {formatted}")

    report = {
        "elf": str(elf_path),
        "machine": "riscv32" if e_machine == EM_RISCV else ("thumb" if e_machine == EM_ARM else str(e_machine)),
        "sections": {
            "text": text_bytes,
            "rodata": rodata_bytes,
            "data": data_bytes,
            "bss": bss_bytes,
            "flash_total": flash_bytes,
            "ram_total": ram_bytes,
            "stack_sizes_entries": len(stack_sizes),
        },
        "stack": {
            "max_frame_bytes": max_frame_actual,
            "max_frame_fn": max_frame_name,
            "top_frames": [{"fn": n, "addr": f"0x{a:08x}", "bytes": s} for n, a, s in frames[:10]],
            "max_chain_bytes": cg.max_chain_bytes,
            "critical_path": cg.critical_path,
            "cycles": unexpected_cycles,
            "waived_self_cycles": waived_cycles,
            "indirect_calls": [{"fn": fn, "pc": f"0x{pc:08x}"} for fn, pc in cg.indirect_calls],
        },
        "budgets": {
            "max_flash_bytes": max_flash_bytes,
            "max_ram_bytes": max_ram_bytes,
            "max_frame_bytes": max_frame_bytes,
            "max_stack_bytes": max_stack_bytes,
        },
        "errors": errors,
        "status": "PASS" if not errors else "FAIL",
    }
    return report


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("elf", type=Path, help="ELF32 executable built with -Z emit-stack-sizes")
    ap.add_argument("--max-flash", type=int, default=65536, help="Max .text+.rodata+.data bytes (default 65536)")
    ap.add_argument("--max-ram", type=int, default=0, help="Max .data+.bss bytes (default 0 for XIP-clean)")
    ap.add_argument("--max-frame", type=int, default=2048, help="Max single-function stack frame bytes (default 2048)")
    ap.add_argument("--max-stack", type=int, default=4096, help="Max call-chain stack depth bytes (default 4096)")
    ap.add_argument("--allow-indirect", action="store_true", help="Allow indirect calls in call graph")
    ap.add_argument(
        "--allow-wrapper-cycle",
        action="append",
        default=[],
        help="Allow documented 1-hop [fn, fn] self-delegation cycle matching substring",
    )
    ap.add_argument("--entry", action="append", default=[], help="Entry function name(s) for call-graph root")
    ap.add_argument("--json", type=Path, help="Write JSON report to path")
    args = ap.parse_args()

    rep = verify_elf(
        args.elf,
        max_flash_bytes=args.max_flash,
        max_ram_bytes=args.max_ram,
        max_frame_bytes=args.max_frame,
        max_stack_bytes=args.max_stack,
        allow_indirect=args.allow_indirect,
        allow_wrapper_cycles=args.allow_wrapper_cycle or None,
        entries=args.entry or None,
    )
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(rep, indent=2) + "\n", encoding="utf-8")

    s = rep["sections"]
    st = rep["stack"]
    waived_note = f" waived_wrappers={len(st['waived_self_cycles'])}" if st["waived_self_cycles"] else ""
    print(
        f"{args.elf.name} [{rep['machine']}]: "
        f"text={s['text']} rodata={s['rodata']} data={s['data']} bss={s['bss']} "
        f"(flash={s['flash_total']}/{args.max_flash} ram={s['ram_total']}/{args.max_ram}) "
        f"max_frame={st['max_frame_bytes']}B({st['max_frame_fn']}) "
        f"chain_stack={st['max_chain_bytes']}B/{args.max_stack}B "
        f"cycles={len(st['cycles'])} indirect={len(st['indirect_calls'])}{waived_note} STATUS={rep['status']}"
    )
    if rep["errors"]:
        for err in rep["errors"]:
            print(f"  ERROR: {err}", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
