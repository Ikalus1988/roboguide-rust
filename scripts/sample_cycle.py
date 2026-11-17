#!/usr/bin/env python3
"""Cycle sampler for golden collection (G0.2 stage-1 driver).

Runs one program on a live ROBOGUIDE workcell and polls /MD/CURPOS.DG at a
fixed rate to record the joint trajectory. Output feeds collect_golden.py
(stage 2). Workcell discovery uses roboguide-mcp rg_core (imported, never
copied); execution uses either the HTTP KCL channel (default - console 9101
is a known dead shell on this cell) or the KCL console channel.

Usage:
  python -I scripts/sample_cycle.py --workcell R558LAB --program pushoff \
      --out /tmp/pushoff.samples.json --profiler-out /tmp/pushoff.profiler.json \
      [--rate-hz 10] [--timeout-s 120] [--channel httpkcl|console]

  # one-shot raw snapshot for parser development / calibration:
  python -I scripts/sample_cycle.py --workcell R558LAB --program X \
      --out /dev/null --profiler-out /dev/null --dump-dg /tmp/curpos.txt

Outputs:
  samples.json   [[t_ms, j1, j2, j3, j4, j5, j6], ...]
  profiler.json  {"total_s","motion_s","io_wait_s","segments"} - wall-clock
                 proxy from RUN to task end (cycle_source=sampler_wall;
                 RG Profiler export upgrades this later)

Exit codes: 0 ok / 1 run or sampling failure / 2 environment (workcell down)
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

JOINT_RE = re.compile(r"\bJ([1-6])\b\s*[:=]?\s*(-?\d+(?:\.\d+)?)")
# CURPOS.DG 实测格式（V9.40）：`Joint   1:      0.00`
JOINT_DG_RE = re.compile(r"Joint\s+([1-6])\s*:\s*(-?\d+(?:\.\d+)?)")


def http_get(port: int, name: str) -> str:
    url = f"http://127.0.0.1:{port}/{name.lstrip('/')}"
    req = urllib.request.Request(url, headers={"User-Agent": "roboguide-rust-golden"})
    with urllib.request.urlopen(req, timeout=10) as r:
        body = r.read().decode("utf-8", "replace")
    body = re.sub(r"(?s)<script.*?</script>|<style.*?</style>", " ", body)
    body = re.sub(r"<[^>]+>", " ", body)
    return "\n".join(ln.strip() for ln in body.splitlines() if ln.strip())


def http_kcl(port: int, cmd: str) -> str:
    return http_get(port, f"KCL/{urllib.parse.quote(cmd)}")


def parse_joints(text: str) -> list[float] | None:
    found: dict[int, float] = {}
    for pat in (JOINT_DG_RE, JOINT_RE):
        for m in pat.finditer(text):
            idx = int(m.group(1))
            if idx not in found:
                found[idx] = float(m.group(2))
        if all(i in found for i in range(1, 7)):
            return [found[i] for i in range(1, 7)]
    return None


def task_line(prgstate: str, program: str) -> str | None:
    pat = re.compile(rf"\b{re.escape(program)}\b", re.IGNORECASE)
    for ln in prgstate.splitlines():
        if pat.search(ln):
            return ln
    return None


def var_value(text: str) -> str | None:
    m = re.search(r"=\s*(\S+)", text)
    return m.group(1) if m else None


class Runner:
    """执行通道：httpkcl（默认）或 console。统一 cmd/abort 接口。"""

    def __init__(self, args, wc, web: int):
        self.args, self.wc, self.web = args, wc, web
        self.kcl = None
        if args.channel == "console":
            sys.path.insert(0, str(Path(args.rgmcp_dir).resolve()))
            import rg_core as rg  # noqa: PLC0415

            self.kcl = rg.KCLConsole.for_workcell(wc)
            if self.kcl is None:
                raise RuntimeError("no KCL console channel in services.txt")

    def cmd(self, c: str) -> str:
        if self.kcl is not None:
            return self.kcl.cmd(c, wait=1.2)
        return http_kcl(self.web, c)

    def prepare(self) -> None:
        if self.args.skip_unprotect:
            return
        if self.kcl is None:
            tool = str(Path(self.args.rgmcp_dir) / "tools" / "http_kcl.py")
            r = subprocess.run(
                [sys.executable, tool, self.args.workcell, "--unprotect"],
                capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
            )
            print(f"http_kcl --unprotect: rc={r.returncode}")

    def restore(self) -> None:
        if self.kcl is None and not self.args.no_restore:
            tool = str(Path(self.args.rgmcp_dir) / "tools" / "http_kcl.py")
            subprocess.run(
                [sys.executable, tool, self.args.workcell, "--restore"],
                capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
            )


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--workcell", required=True)
    p.add_argument("--program", required=True)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--profiler-out", required=True, type=Path)
    p.add_argument("--rgmcp-dir", default=r"D:\roboguide-mcp")
    p.add_argument("--rate-hz", type=float, default=10.0)
    p.add_argument("--timeout-s", type=float, default=120.0)
    p.add_argument("--channel", choices=("httpkcl", "console"), default="httpkcl")
    p.add_argument("--no-restore", action="store_true", help="keep HTTPKCL audit table unprotected")
    p.add_argument("--force", action="store_true", help="allow overwriting outputs")
    p.add_argument("--skip-unprotect", action="store_true", help="skip per-run unprotect (fast batch mode)")
    p.add_argument("--dump-dg", type=Path, default=None)
    args = p.parse_args()

    for out_path in (args.out, args.profiler_out):
        if str(out_path) not in ("/dev/null", "NUL") and out_path.exists() and not args.force:
            print(f"refusing to overwrite {out_path} (use --force)", file=sys.stderr)
            return 1

    sys.path.insert(0, str(Path(args.rgmcp_dir).resolve()))
    import rg_core as rg  # noqa: PLC0415

    try:
        wc = rg.find_workcell(args.workcell)
    except KeyError as e:
        print(f"workcell not found: {args.workcell} ({e})", file=sys.stderr)
        return 2
    if not wc.is_running():
        print(f"workcell not running: {args.workcell}", file=sys.stderr)
        return 2
    web = wc.services.web
    print(f"workcell={wc.name} web={web} channel={args.channel}")

    if args.dump_dg is not None:
        snap = http_get(web, "MD/CURPOS.DG")
        args.dump_dg.write_text(snap, encoding="utf-8")
        j = parse_joints(snap)
        print(f"dumped {args.dump_dg} ({len(snap)}B) parsed_joints={j}")
        return 0

    try:
        runner = Runner(args, wc, web)
    except RuntimeError as e:
        print(f"channel init failed: {e}", file=sys.stderr)
        return 2
    runner.prepare()

    runner.cmd("RESET")  # MCTL-003 system-in-error 会拦运动语句（INTP-313），RESET 先行
    # Gate: $RMT_MASTER must be 1 for RUN (mirror e2e_exec).
    val = var_value(runner.cmd("SHOW VAR $RMT_MASTER"))
    if val != "1":
        runner.cmd("SET VAR $RMT_MASTER=1")
        val = var_value(runner.cmd("SHOW VAR $RMT_MASTER"))
    if val != "1":
        print(f"gate failed: $RMT_MASTER={val}", file=sys.stderr)
        return 1
    print("gate $RMT_MASTER=1 OK")

    t0 = time.monotonic()
    run_out = ""
    for attempt in range(4):
        run_out = runner.cmd(f"RUN {args.program}")
        print(f"RUN echo (try {attempt + 1}): {run_out.strip()[:120]}")
        if re.search(
            r"ERROR|Too many|TP is enabled|Unable|failed|NETWORK is the master|No application data",
            run_out,
            re.IGNORECASE,
        ):
            if re.search(r"initialized|Protected|master", run_out, re.IGNORECASE):
                time.sleep(2.0)  # 启动瞬态/审查表瞬态：按经验库口径重试
                continue
            print("RUN refused", file=sys.stderr)
            runner.restore()
            return 1
        break
    else:
        print("RUN refused after retries", file=sys.stderr)
        runner.restore()
        return 1

    interval = 1.0 / max(args.rate_hz, 0.5)
    samples: list[list[float]] = []
    running_seen = False
    ended = False
    miss = 0
    while time.monotonic() - t0 < args.timeout_s:
        try:
            snap = http_get(web, "MD/CURPOS.DG")
        except OSError as e:
            print(f"CURPOS fetch failed: {e}", file=sys.stderr)
            break
        j = parse_joints(snap)
        t_ms = int((time.monotonic() - t0) * 1000)
        if j is not None:
            samples.append([t_ms] + j)
        line = task_line(http_get(web, "MD/PRGSTATE.DG"), args.program)
        if line and re.search(r"RUNNING|PAUSED", line, re.IGNORECASE):
            running_seen = True
            miss = 0
        elif running_seen and line is None:
            miss += 1  # PRGSTATE 报表有刷新延迟，连续丢线才算结束
        if running_seen and (
            re.search(r"ENDED|ABORTED", line or "", re.IGNORECASE) or miss >= 3
        ):
            ended = True
            break
        time.sleep(interval)

    wall_s = time.monotonic() - t0
    if not ended:
        print(f"timeout/exit after {wall_s:.1f}s (running_seen={running_seen})")
        runner.cmd(f"ABORT {args.program}")
    else:
        print(f"task ended after {wall_s:.1f}s")
    runner.restore()

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(samples), encoding="utf-8")
    args.profiler_out.parent.mkdir(parents=True, exist_ok=True)
    args.profiler_out.write_text(
        json.dumps(
            {
                "total_s": round(wall_s, 3),
                "motion_s": round(wall_s, 3),
                "io_wait_s": 0.0,
                "segments": [],
            }
        ),
        encoding="utf-8",
    )
    if samples:
        peak = max(max(abs(v - samples[0][j + 1]) for j, v in enumerate(row[1:])) for row in samples)
        print(f"peak_dev_vs_first={peak:.2f} deg")
    print(f"wrote {args.out} ({len(samples)} samples), {args.profiler_out}")
    if len(samples) < 5:
        print("too few samples - check parser with --dump-dg", file=sys.stderr)
        return 1
    print("SAMPLE-OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
