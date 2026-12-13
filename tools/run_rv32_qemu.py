#!/usr/bin/env python3
"""Boot a bare-metal RV32 test image on qemu-system-riscv32 and validate UART/exit markers."""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

STACK_RE = re.compile(
    r"STACK_TOTAL=(?P<total>\d+)\s+STACK_HWM=(?P<hwm>\d+)\s+"
    r"STACK_HEADROOM=(?P<headroom>\d+)\s+BOOT_STACK_HWM=(?P<boot_hwm>\d+)\s+"
    r"GUARD_INTACT=(?P<guard>[01])"
)
HEAP_RE = re.compile(
    r"HEAP_MODE=(?P<mode>\S+)\s+HEAP_PEAK=(?P<peak>\d+)\s+HEAP_LIVE=(?P<live>\d+)\s+"
    r"HEAP_ALLOCS=(?P<allocs>\d+)\s+HEAP_FREES=(?P<frees>\d+)"
)
RC_RE = re.compile(r"WORKLOAD_RC=(?P<rc>\d+)")


def validate_qemu_output(
    stdout: str,
    returncode: int,
    *,
    expect_heap_mode: str | None = None,
    min_stack_headroom: int = 64,
) -> dict:
    """Validate QEMU exit status and structured UART telemetry markers."""
    errors: list[str] = []
    if returncode != 0:
        errors.append(f"qemu exited with code {returncode}")
    if "RV32_QEMU_PANIC" in stdout:
        errors.append("firmware panicked (RV32_QEMU_PANIC)")
    if "RV32_QEMU_FAIL" in stdout:
        errors.append("firmware reported RV32_QEMU_FAIL")
    if "RV32_QEMU_PASS" not in stdout:
        errors.append("missing RV32_QEMU_PASS UART marker")

    sm = STACK_RE.search(stdout)
    hm = HEAP_RE.search(stdout)
    rm = RC_RE.search(stdout)

    stack_info: dict = {}
    if not sm:
        errors.append("missing STACK_TOTAL / STACK_HWM / GUARD_INTACT telemetry")
    else:
        stack_info = {k: int(v) for k, v in sm.groupdict().items()}
        if stack_info["guard"] != 1:
            errors.append("stack bottom guard canary breached (GUARD_INTACT=0)")
        if not (4096 <= stack_info["total"] <= 8192):
            errors.append(f"unexpected stack size {stack_info['total']} B (expected 4096..8192 B)")
        if stack_info["hwm"] <= 0 or stack_info["hwm"] >= stack_info["total"]:
            errors.append(f"invalid measured stack HWM={stack_info['hwm']} B")
        if stack_info["headroom"] < min_stack_headroom:
            errors.append(f"stack headroom {stack_info['headroom']} B < {min_stack_headroom} B")

    heap_info: dict = {}
    if not hm:
        errors.append("missing HEAP_MODE / HEAP_PEAK / HEAP_LIVE telemetry")
    else:
        heap_info = {
            "mode": hm.group("mode"),
            "peak": int(hm.group("peak")),
            "live": int(hm.group("live")),
            "allocs": int(hm.group("allocs")),
            "frees": int(hm.group("frees")),
        }
        if heap_info["live"] != 0:
            errors.append(f"heap leak detected (HEAP_LIVE={heap_info['live']} B)")
        if expect_heap_mode and heap_info["mode"] != expect_heap_mode:
            errors.append(f"expected HEAP_MODE={expect_heap_mode}, got {heap_info['mode']}")
        if expect_heap_mode == "zero" and heap_info["peak"] != 0:
            errors.append(f"expected HEAP_PEAK=0 in zero-heap mode, got {heap_info['peak']}")
        if expect_heap_mode == "bounded_16k":
            if heap_info["peak"] == 0 or heap_info["allocs"] == 0:
                errors.append("bounded heap mode performed no allocations")
            if heap_info["allocs"] != heap_info["frees"]:
                errors.append(
                    f"allocation count mismatch allocs={heap_info['allocs']} frees={heap_info['frees']}"
                )

    workload_rc = int(rm.group("rc")) if rm else None
    if workload_rc is None:
        errors.append("missing WORKLOAD_RC telemetry")
    elif workload_rc != 0:
        errors.append(f"non-zero workload exit code WORKLOAD_RC={workload_rc}")

    return {
        "returncode": returncode,
        "stack": stack_info,
        "heap": heap_info,
        "workload_rc": workload_rc,
        "errors": errors,
        "status": "PASS" if not errors else "FAIL",
        "uart": stdout,
    }


def run_qemu(
    elf_path: Path,
    *,
    qemu_bin: str = "qemu-system-riscv32",
    timeout_s: float = 15.0,
    expect_heap_mode: str | None = None,
) -> dict:
    resolved = shutil.which(qemu_bin)
    if not resolved:
        raise FileNotFoundError(f"{qemu_bin} not found in PATH")
    cmd = [
        resolved,
        "-machine",
        "virt",
        "-cpu",
        "rv32",
        "-m",
        "16M",
        "-bios",
        "none",
        "-nographic",
        "-serial",
        "stdio",
        "-monitor",
        "none",
        "-no-reboot",
        "-kernel",
        str(elf_path),
    ]
    try:
        proc = subprocess.run(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout_s,
            check=False,
        )
    except subprocess.TimeoutExpired as exc:
        uart = exc.stdout.decode("utf-8", errors="replace") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
        return {
            "elf": str(elf_path),
            "cmd": cmd,
            "returncode": -1,
            "stack": {},
            "heap": {},
            "workload_rc": None,
            "errors": [f"qemu timed out after {timeout_s}s"],
            "status": "FAIL",
            "uart": uart,
        }

    rep = validate_qemu_output(proc.stdout, proc.returncode, expect_heap_mode=expect_heap_mode)
    rep["elf"] = str(elf_path)
    rep["cmd"] = cmd
    rep["stderr"] = proc.stderr
    return rep


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("elf", type=Path, help="RV32 bare-metal ELF targeting QEMU virt")
    ap.add_argument("--qemu", default="qemu-system-riscv32", help="QEMU binary name or path")
    ap.add_argument("--timeout", type=float, default=15.0, help="QEMU execution timeout seconds")
    ap.add_argument("--expect-heap-mode", help="Assert HEAP_MODE matches (e.g. zero or bounded_16k)")
    ap.add_argument("--json", type=Path, help="Write JSON report path")
    args = ap.parse_args()

    rep = run_qemu(
        args.elf,
        qemu_bin=args.qemu,
        timeout_s=args.timeout,
        expect_heap_mode=args.expect_heap_mode,
    )
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(rep, indent=2) + "\n", encoding="utf-8")

    st = rep.get("stack", {})
    hp = rep.get("heap", {})
    print(
        f"{args.elf.name} [qemu-virt]: rc={rep['returncode']} "
        f"stack_hwm={st.get('hwm', '?')}/{st.get('total', '?')}B "
        f"boot_hwm={st.get('boot_hwm', '?')}B guard={st.get('guard', '?')} "
        f"heap={hp.get('mode', '?')}(peak={hp.get('peak', '?')}B,live={hp.get('live', '?')}B) "
        f"STATUS={rep['status']}"
    )
    if rep["errors"]:
        for err in rep["errors"]:
            print(f"  ERROR: {err}", file=sys.stderr)
        if rep.get("uart"):
            print(f"--- UART ---\n{rep['uart']}------------", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
