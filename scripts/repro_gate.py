#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""repro_gate.py — W3 门禁数字复现清单执行器（2026-12-05 24h 战役）。

把 docs/acceptance-gates.md / PROGRESS.md / docs/pending-todos.md 里登记的
门禁数字做成机器可跑清单，今天逐条复跑，产出复现率报告。

用法（在 worktree 根目录跑）：
    python scripts/repro_gate.py            # 全量
    python scripts/repro_gate.py --list     # 只列清单不跑
    python scripts/repro_gate.py --only R01,R03
    python scripts/repro_gate.py --skip-heavy   # 跳过 cargo test/clippy/build 重项

环境变量（均可缺省，脚本内默认探测）：
    RGX_CORPUS_DIR   数据真源（默认 D:/roboguide-rust-data）
    RGX_BIN          rgx 可执行文件（默认 <target>/debug/rgx.exe）
    CARGO_TARGET_DIR 构建缓存（默认 D:/rgx-target）
    ROBOT_LIB_DIR    ROBOGUIDE 机器人库（默认 C:/ProgramData/FANUC/ROBOGUIDE/Robot Library）

输出：
    docs/repro-report-2026-12-05.json   机器读
    docs/repro-report-2026-12-05.md     人读（清单总表 + 复现率 + 归因）

口径：
    - 每条目 {id, doc_ref, doc_number, rerun_number, status, elapsed, note, attribution}
    - status: PASS | FAIL | SKIP
    - 复现率 = PASS/(PASS+FAIL)；SKIP 单列不进分母，报数必带分母
    - FAIL 归因三选一：环境缺真源 / 文档陈旧 / 实现退化
    - 只测量不修改：不改判据数字、不改实现/测试换绿
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from dataclasses import dataclass, field, asdict
from datetime import datetime, timezone, timedelta
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DATE_TAG = "2026-12-05"
TZ = timezone(timedelta(hours=8))

# ---------------------------------------------------------------- 环境探测


def _first_existing(*candidates: str) -> str | None:
    for c in candidates:
        if c and Path(c).exists():
            return c
    return None


CORPUS_DIR = Path(
    os.environ.get("RGX_CORPUS_DIR")
    or _first_existing("D:/roboguide-rust-data", "/d/roboguide-rust-data")
    or "D:/roboguide-rust-data"
)
TARGET_DIR = Path(
    os.environ.get("CARGO_TARGET_DIR")
    or _first_existing("D:/rgx-target", "/d/rgx-target")
    or "D:/rgx-target"
)
RGX_BIN = os.environ.get("RGX_BIN") or _first_existing(
    str(TARGET_DIR / "debug" / "rgx.exe"),
    str(TARGET_DIR / "debug" / "rgx"),
    str(ROOT / "target" / "debug" / "rgx.exe"),
    str(ROOT / "target" / "debug" / "rgx"),
)
ROBOT_LIB = os.environ.get("ROBOT_LIB_DIR") or _first_existing(
    "C:/ProgramData/FANUC/ROBOGUIDE/Robot Library",
    "/c/ProgramData/FANUC/ROBOGUIDE/Robot Library",
)
# ⚠ Windows 原生 Python 的 PATH 里 `bash` 会解析成 WSL bash（C:\Windows\System32），
# 而 WSL 侧没有 cargo/node、也看不到 Windows 环境变量 ⇒ 判据脚本必须显式走 git-bash。
GIT_BASH = _first_existing(
    "C:/Program Files/Git/bin/bash.exe",
    "C:/Program Files/Git/usr/bin/bash.exe",
    "/c/Program Files/Git/bin/bash.exe",
    "/c/Program Files/Git/usr/bin/bash.exe",
)
# 真源路径（数据政策：不入库，只引用）
BACKUP_CORPUS = _first_existing(
    "D:/ROBOGUIDE_重装前备份_20261014", "/d/ROBOGUIDE_重装前备份_20261014"
)
TPLS_DIR = _first_existing(
    "D:/ai-robot-backup-checker/src/shared", "/d/ai-robot-backup-checker/src/shared"
)
GOLDEN_DIR = _first_existing(
    str(CORPUS_DIR / "golden"), str(CORPUS_DIR / "golden").replace("D:", "/d")
)
SV_DIR = _first_existing(
    str(CORPUS_DIR / "sv_re_archive_2026-11-20"),
    str(CORPUS_DIR / "sv_re_archive_2026-11-20").replace("D:", "/d"),
)
WORKCELLS_DIR = os.environ.get("RGX_WORKCELLS_DIR") or _first_existing(
    "C:/Users/hp/Documents/My Workcells", "/c/Users/hp/Documents/My Workcells"
)

LS_PAIRS_JSONL = CORPUS_DIR / "ls_pairs_rg_all.jsonl"
TP_JSONL = CORPUS_DIR / "tpcheck_corpus.jsonl"

# G3.1①/②/T-07/T-11 真源（本机已全盘检索，确认缺失 —— 见报告归因）
BULK330L = CORPUS_DIR / "kin_calib" / "bulk330l_all.jsonl"
BULK330L_MAIN = CORPUS_DIR / "kin_calib" / "bulk330l_main.jsonl"
BULK280L = CORPUS_DIR / "kin_calib" / "bulk280l_all_clean.jsonl"
MODEL280L = CORPUS_DIR / "kin_calib" / "model_m900ib280l.json"
G13X_INPUT = CORPUS_DIR / "kin_calib" / "g13x_fit_input.jsonl"
G13X_MODEL = CORPUS_DIR / "kin_calib" / "model_g13x_1201_j4fix.json"
POSES51 = CORPUS_DIR / "kin_calib" / "selrate_samples.jsonl"
# 登记数字「49/49」的可复现口径 = 旧模型 model_m900ib330l.json + --require-arrived
# （实测 49/49）。j4fix 模型同口径给 44/44（5 行 domain_out 不进分母）——
# pending-todos T-07 表「新 49/49」一格与实测不符，已在报告提请订正。
MODEL330L = CORPUS_DIR / "kin_calib" / "model_m900ib330l.json"
MODEL330L_NEW = CORPUS_DIR / "kin_calib" / "model_m900ib330l_j4fix.json"
DEF330L = (ROBOT_LIB or "") + "/M-900iB_330L-3d.def"


def _env() -> dict:
    e = dict(os.environ)
    e["CARGO_TARGET_DIR"] = str(TARGET_DIR)
    e["CARGO_TERM_COLOR"] = "never"
    e["PYTHONIOENCODING"] = "utf-8"
    return e


def _decode(b: bytes) -> str:
    return b.decode("utf-8", errors="replace")


def run_cmd(cmd, timeout=1800, env_extra=None, cwd=None):
    """跑命令，返回 (rc, out, elapsed)。out 一律 UTF-8 errors=replace。"""
    e = _env()
    if env_extra:
        e.update({k: str(v) for k, v in env_extra.items()})
    t0 = time.monotonic()
    try:
        p = subprocess.run(
            cmd,
            cwd=str(cwd or ROOT),
            env=e,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=timeout,
        )
        out = _decode(p.stdout)
        rc = p.returncode
    except subprocess.TimeoutExpired as ex:
        out = _decode(ex.stdout or b"") + "\n[TIMEOUT]"
        rc = -9
    except FileNotFoundError as ex:
        out = f"[NOT FOUND] {ex}"
        rc = -127
    return rc, out, round(time.monotonic() - t0, 1)


# ---------------------------------------------------------------- 清单条目


@dataclass
class Item:
    id: str
    name: str
    doc_ref: str
    doc_number: str
    rerun_cmd: str
    # 依赖（缺 → SKIP 环境缺真源）
    requires: list = field(default_factory=list)
    # heavy 项（cargo test/clippy/build），--skip-heavy 会跳过
    heavy: bool = False
    # 温度：closure 级（release-gate 会复跑其它门）
    kind: str = "gate"


ITEMS: list[Item] = [
    Item(
        "R01",
        "cargo fmt --check（G0.1 零告警）",
        "acceptance-gates.md G0.1 / release-gate.ps1",
        "零告警（exit 0）",
        "cargo fmt --all -- --check",
    ),
    Item(
        "R02",
        "cargo clippy -D warnings（G0.1 零告警）",
        "acceptance-gates.md G0.1 / release-gate.ps1",
        "零告警（exit 0）",
        "cargo clippy --workspace --all-targets -- -D warnings",
        heavy=True,
    ),
    Item(
        "R03",
        "cargo test --workspace 全绿",
        "PROGRESS.md（2026-12-02 15:20）/ plan-2026-12-05 §5 基线",
        "386 passed（0 failed）",
        "cargo test --workspace",
        heavy=True,
    ),
    Item(
        "R04",
        "G1.1 crosscheck（release-gate 路：登记 JSONL）",
        "acceptance-gates.md G1.1 / fmt-residual.md §三",
        "pairs=1162 deferred=290 mismatch=0",
        f"rgx fmt crosscheck {LS_PAIRS_JSONL}",
        requires=[str(LS_PAIRS_JSONL)],
    ),
    Item(
        "R05",
        "G1.1 crosscheck 全链（acceptance 一键复跑原文链）",
        "acceptance-gates.md G1.1 一键复跑",
        "pairs=1162 deferred=290 mismatch=0（node 再生后）",
        "node scripts/crosscheck_tpls.mjs --corpus <备份语料> --limit 2000 --out p.jsonl && rgx fmt crosscheck p.jsonl",
        requires=[BACKUP_CORPUS, TPLS_DIR],
    ),
    Item(
        "R06",
        "G1.1 roundtrip 字节往返",
        "acceptance-gates.md G1.1 / handoff-2026-12-02-hp.md §门禁基线",
        "files=4122 programs=2928 skipped=1194 motions=36114 positions=34199 + ROUNDTRIP OK",
        "rgx fmt roundtrip <备份语料>",
        requires=[BACKUP_CORPUS],
    ),
    Item(
        "R07",
        "G1.2 tpcheck（release-gate 路：登记 JSONL）",
        "acceptance-gates.md G1.2",
        "tp-pairs=527 mismatch=0",
        f"rgx fmt tpcheck {TP_JSONL}",
        requires=[str(TP_JSONL)],
    ),
    Item(
        "R08",
        "G1.2 tpcheck 全链（acceptance 一键复跑原文链，按登记 20 源目录再生）",
        "acceptance-gates.md G1.2 一键复跑",
        "tp-pairs=527 mismatch=0（node 再生后）",
        "node scripts/crosscheck_tp.mjs（对 tpcheck_corpus.jsonl 的 20 个源目录逐一再生并合并） && rgx fmt tpcheck t.jsonl && rgx fmt tpbytes t.jsonl",
        requires=[str(TP_JSONL), TPLS_DIR],
    ),
    Item(
        "R09",
        "G1.2 tpbytes 字节回环（.tp 语料）",
        "acceptance-gates.md G1.2 / fmt-residual.md §三",
        "527 文件 1368 位置 bad=0",
        f"rgx fmt tpbytes {TP_JSONL}",
        requires=[str(TP_JSONL)],
    ),
    Item(
        "R10",
        "G1.2 tpbytes 字节回环（.ls/.tp 对语料）",
        "acceptance-gates.md G1.2（1162 文件 8474 位置）",
        "1162 文件 8474 位置 bad=0",
        f"rgx fmt tpbytes {LS_PAIRS_JSONL}",
        requires=[str(LS_PAIRS_JSONL)],
    ),
    Item(
        "R11",
        "G1.5 golden selfcheck 0 宣证",
        "acceptance-gates.md G1.5 / g15-verdict.md §一",
        "reports=5 ok=5 bad=0（max_joint_dev=0）",
        f"rgx golden selfcheck {GOLDEN_DIR}",
        requires=[str(GOLDEN_DIR)],
    ),
    Item(
        "R12",
        "G1.6 svcheck sysmast",
        "acceptance-gates.md G1.6 / fmt-residual.md §五",
        "match 率 100%",
        "rgx fmt svcheck sysmast.sv sysmast.kconvars.txt",
        requires=[f"{SV_DIR}/sysmast.sv", f"{SV_DIR}/sysmast.kconvars.txt"],
    ),
    Item(
        "R13",
        "G1.6 svcheck sysservo",
        "acceptance-gates.md G1.6",
        "match 率 100%",
        "rgx fmt svcheck sysservo.sv sysservo.kconvars.txt",
        requires=[f"{SV_DIR}/sysservo.sv", f"{SV_DIR}/sysservo.kconvars.txt"],
    ),
    Item(
        "R14",
        "G1.6 svcheck sysspot",
        "acceptance-gates.md G1.6",
        "match 率 100%",
        "rgx fmt svcheck sysspot.sv sysspot.kconvars.txt",
        requires=[f"{SV_DIR}/sysspot.sv", f"{SV_DIR}/sysspot.kconvars.txt"],
    ),
    Item(
        "R15",
        "G1.6 svcheck syspress",
        "acceptance-gates.md G1.6",
        "match 率 100%",
        "rgx fmt svcheck syspress.sv syspress.kconvars.txt",
        requires=[f"{SV_DIR}/syspress.sv", f"{SV_DIR}/syspress.kconvars.txt"],
    ),
    Item(
        "R16",
        "G1.6 svcheck sysvars",
        "acceptance-gates.md G1.6（当前 97.7%，门 ≥95%）",
        "match 率 97.7%（oracle-leaves 95777 / match 93361 口径，handoff-2026-11-20）",
        "rgx fmt svcheck sysvars.sv sysvars.kconvars.txt",
        requires=[f"{SV_DIR}/sysvars.sv", f"{SV_DIR}/sysvars.kconvars.txt"],
    ),
    Item(
        "R17",
        "G2.1 碰撞构造用例 20/20",
        "acceptance-gates.md G2.1 / rgx-geom tests/collision_cases.rs",
        "20/20 穷举 + 实时无漏报（g21_constructed_cases_20_of_20）",
        "cargo test -p rgx-geom --test collision_cases",
        heavy=True,
    ),
    Item(
        "R18",
        "syntax-coverage 词根覆盖（T-04 终值）",
        "acceptance-gates 无门 / PROGRESS.md T-04 / ADR-004③",
        "34/39 = 87.2%",
        "rgx fmt syntax-coverage",
    ),
    Item(
        "R19",
        "泛化门 def_coverage（多机型零位 FK）",
        "PROGRESS.md 里程碑 / scripts/def_coverage_gate.sh",
        "117 通过 / 156 总数 / 0 未归类（38 按轴数拒绝 + 1 结构缺失）",
        "bash scripts/def_coverage_gate.sh",
        requires=[str(ROBOT_LIB)],
    ),
    Item(
        "R20",
        "G3.1① FK 1226/1226（330L def 链独立点）",
        "acceptance-gates.md G3.1① / PROGRESS.md / handoff-2026-11-28.md §二十五",
        "1226/1226 过门（位置最差 0.03174mm / 姿态最差 0.001151°）",
        "rgx kin selrate --samples <bulk330l_all.jsonl> --model M-900iB_330L-3d.def --model-only --require-arrived --json",
        requires=[str(BULK330L), str(DEF330L)],
    ),
    Item(
        "R21",
        "G3.1② 独立留出等价类 32/32",
        "acceptance-gates.md G3.1② / scripts/g31_2_holdout.sh",
        "train 44 / test 32，test 等价类 32/32 = 100%（pass=true；严格 24/32）",
        "bash scripts/g31_2_holdout.sh",
        requires=[str(BULK280L), str(MODEL280L)],
    ),
    Item(
        "R22",
        "G13X selrate 156/156（模型自检 + branch_flip）",
        "docs/decision-queue.md / docs/pending-todos.md T-02/T-08",
        "model_ok=model_ori_ok=156/156；branch_flip_rows=23/156（--require-arrived）",
        "rgx kin selrate --samples g13x_fit_input.jsonl --equiv model_g13x_1201_j4fix.json --model-only --require-arrived --json",
        requires=[str(G13X_INPUT), str(G13X_MODEL)],
    ),
    Item(
        "R23",
        "330L 51 姿 selrate 49/49",
        "docs/pending-todos.md T-07 表（旧 49/49、新 49/49）",
        "model_ok=model_ori_ok=49/49（51 姿中 2 行 arrived:false）",
        "rgx kin selrate --samples selrate_samples.jsonl --equiv model_m900ib330l_j4fix.json --model-only --require-arrived --json",
        requires=[str(POSES51), str(MODEL330L)],
    ),
    Item(
        "R24",
        "T-07 efit 尾巴归因数字（0/1283 超门）",
        "PROGRESS.md 2026-12-02 14:10 / pending-todos.md T-07",
        "worst 0.014177mm、超门行 0/1283（剔 3 行不同刻后 max 0.001182mm）",
        "rgx kin efit --samples <bulk330l_all.jsonl> --diagnose（或 scripts/t07_residual_attribution.py）",
        requires=[str(BULK330L)],
    ),
    Item(
        "R25",
        "T-08 branch_flip 65/1226（万向锁归因）",
        "pending-todos.md T-08（终值口径）",
        "branch_flip_rows=65/1226（到位）/ 85/1283（全量）；65/65 落 |P|=90.00",
        "rgx kin selrate --samples <bulk330l_all.jsonl> --model M-900iB_330L-3d.def --model-only --require-arrived --json",
        requires=[str(BULK330L), str(DEF330L)],
    ),
    Item(
        "R26",
        "T-11 到位不同刻计数 15/1226",
        "PROGRESS.md 2026-12-02 15:20 / pending-todos.md T-11",
        "arrival_gap_rows=15/1226、max Δj 0.00093°",
        "rgx kin selrate --samples <bulk330l_all.jsonl> --model ... --model-only --require-arrived --json（读 arrival_gap_*）",
        requires=[str(BULK330L)],
    ),
    Item(
        "R27",
        "release-gate 9/9（-RequireCorpus）",
        "plan-2026-12-05 §7 / release-notes v0.1.0-dev.20261124",
        "9/9 全 PASS（0 SKIP）",
        "pwsh scripts/release-gate.ps1 -RequireCorpus",
        heavy=True,
        kind="closure",
        requires=[str(TP_JSONL), str(LS_PAIRS_JSONL), str(GOLDEN_DIR)],
    ),
]


# ---------------------------------------------------------------- 判据解析


def _match(pat: str, text: str):
    m = re.search(pat, text, re.M)
    return m


def judge_R01(rc, out):
    if rc == 0 and "Diff in" not in out:
        return "PASS", "零告警", None
    return "FAIL", f"exit={rc}", "实现退化"


def judge_R02(rc, out):
    warn = len(re.findall(r"^(warning|error)", out, re.M))
    if rc == 0:
        return "PASS", "零告警", None
    return "FAIL", f"exit={rc} warn/err 行={warn}", "实现退化"


def judge_R03(rc, out):
    results = re.findall(
        r"test result: (ok|FAILED)\.\s+(\d+) passed(?:;\s+(\d+) failed)?", out
    )
    passed = sum(int(r[1]) for r in results)
    failed = sum(int(r[2] or 0) for r in results)
    compile_err = "error[" in out or "error: could not compile" in out
    num = f"{passed} passed / {failed} failed（文档 386 passed）"
    if compile_err:
        return "FAIL", num + "（编译错误）", "实现退化"
    if rc != 0 or failed > 0:
        return "FAIL", num, "实现退化"
    if passed != 386:
        # 全绿但条数对不上：文档陈旧（给出应订正数字）
        return "FAIL", num + f"；应订正文档为 {passed}", "文档陈旧"
    return "PASS", num, None


def judge_crosscheck(rc, out):
    m = _match(
        r"pairs=(\d+) ok=(\d+) \(of which deferred=(\d+)\) mismatch=(\d+)", out
    )
    if not m:
        return "FAIL", f"无摘要行 exit={rc}", "实现退化"
    pairs, ok, deferred, mismatch = (int(x) for x in m.groups())
    num = f"pairs={pairs} ok={ok} deferred={deferred} mismatch={mismatch}"
    if pairs == 1162 and deferred == 290 and mismatch == 0 and rc == 0:
        return "PASS", num, None
    if mismatch == 0 and rc == 0:
        return "FAIL", num + "（与文档 1162/290/0 不符）", "文档陈旧"
    return "FAIL", num, "实现退化"


def judge_R04(rc, out):
    return judge_crosscheck(rc, out)


def judge_R05(rc, out):
    # 全链：node 再生 + crosscheck
    m = re.search(r"pairs=(\d+) emitted=(\d+)", out)
    st, num, att = judge_crosscheck(rc, out)
    pairs_gen = ""
    if m:
        pairs_gen = f"（node 产出 pairs={m.group(1)} emitted={m.group(2)}）"
    return st, num + pairs_gen, att


def judge_R06(rc, out):
    m = _match(
        r"files=(\d+) programs=(\d+) skipped\(non-program\)=(\d+) motions=(\d+) positions=(\d+)",
        out,
    )
    if not m:
        return "FAIL", f"无摘要行 exit={rc}", "实现退化"
    files, programs, skipped, motions, positions = (int(x) for x in m.groups())
    num = (
        f"files={files} programs={programs} skipped={skipped} "
        f"motions={motions} positions={positions}"
    )
    doc = (4122, 2928, 1194, 36114, 34199)
    got = (files, programs, skipped, motions, positions)
    ok_marker = "ROUNDTRIP OK" in out
    if got == doc and ok_marker and rc == 0:
        return "PASS", num, None
    if ok_marker and rc == 0:
        return "FAIL", num + f"（文档 {doc[0]}/{doc[1]}/{doc[2]}/{doc[3]}/{doc[4]}）", "文档陈旧"
    return "FAIL", num, "实现退化"


def judge_tpcheck(rc, out):
    m = _match(
        r"tp-pairs=(\d+) ok=(\d+) \(deferred=(\d+) blank=(\d+)\) mismatch=(\d+)", out
    )
    if not m:
        return "FAIL", f"无摘要行 exit={rc}", "实现退化"
    total, ok, deferred, blank, mismatch = (int(x) for x in m.groups())
    num = f"tp-pairs={total} ok={ok} deferred={deferred} blank={blank} mismatch={mismatch}"
    if total == 527 and mismatch == 0 and rc == 0:
        return "PASS", num, None
    if mismatch == 0 and rc == 0:
        return "FAIL", num + "（文档 527 对）", "文档陈旧"
    return "FAIL", num, "实现退化"


def judge_R07(rc, out):
    return judge_tpcheck(rc, out)


def judge_R08(rc, out):
    st, num, att = judge_tpcheck(rc, out)
    # 全链第三段是 tpbytes；若 tpbytes 摘要出现也纳入
    mb = _match(r"tp-files=(\d+) positions=(\d+) bad=(\d+)", out)
    if mb:
        num += f" | tpbytes files={mb.group(1)} positions={mb.group(2)} bad={mb.group(3)}"
        if int(mb.group(3)) != 0 and st == "PASS":
            return "FAIL", num, "实现退化"
    return st, num, att


def judge_tpbytes_rc(expect_files, expect_positions):
    def judge(rc, out):
        m = _match(r"tp-files=(\d+) positions=(\d+) bad=(\d+) blank=(\d+)", out)
        if not m:
            return "FAIL", f"无摘要行 exit={rc}", "实现退化"
        files, positions, bad, blank = (int(x) for x in m.groups())
        num = f"tp-files={files} positions={positions} bad={bad} blank={blank}"
        if bad == 0 and files == expect_files and positions == expect_positions:
            return "PASS", num, None
        if bad == 0:
            return (
                "FAIL",
                num + f"（文档 files={expect_files} positions={expect_positions}）",
                "文档陈旧",
            )
        return "FAIL", num, "实现退化"

    return judge


def judge_R11(rc, out):
    m = _match(r"selfcheck reports=(\d+) ok=(\d+) invalid=(\d+) bad=(\d+)", out)
    if not m:
        return "FAIL", f"无摘要行 exit={rc}", "实现退化"
    reports, ok, invalid, bad = (int(x) for x in m.groups())
    num = f"reports={reports} ok={ok} invalid={invalid} bad={bad}"
    if reports == 5 and ok == 5 and bad == 0 and rc == 0:
        return "PASS", num, None
    if bad == 0 and rc == 0:
        return "FAIL", num + "（文档 5/5）", "文档陈旧"
    return "FAIL", num, "实现退化"


def judge_sv(expect_pct: float, exact: bool):
    def judge(rc, out):
        m = _match(
            r"oracle-leaves=(\d+) match=(\d+) diff=(\d+) missing=(\d+) records=(\d+)",
            out,
        )
        if not m:
            return "FAIL", f"无摘要行 exit={rc}", "实现退化"
        leaves, match, diff, missing, records = (int(x) for x in m.groups())
        pct = (100.0 * match / leaves) if leaves else 0.0
        num = (
            f"oracle-leaves={leaves} match={match} diff={diff} "
            f"missing={missing} records={records} => {pct:.1f}%"
        )
        if exact:
            if abs(pct - expect_pct) < 0.05:
                return "PASS", num, None
            if pct >= 95.0:
                return (
                    "FAIL",
                    num + f"（文档 {expect_pct}%，请订正）",
                    "文档陈旧",
                )
            return "FAIL", num, "实现退化"
        # 非精确：四件 100%
        if abs(pct - 100.0) < 0.05:
            return "PASS", num, None
        return "FAIL", num + "（文档 100%）", "实现退化"

    return judge


def judge_R17(rc, out):
    results = re.findall(
        r"test result: (ok|FAILED)\.\s+(\d+) passed(?:;\s+(\d+) failed)?", out
    )
    passed = sum(int(r[1]) for r in results)
    failed = sum(int(r[2] or 0) for r in results)
    has_20 = "g21_constructed_cases_20_of_20" in out or passed >= 20
    num = f"{passed} passed / {failed} failed（文档：构造用例 20/20 + 实时无漏报）"
    if rc == 0 and failed == 0 and has_20:
        return "PASS", num, None
    return "FAIL", num, "实现退化"


def judge_R18(rc, out):
    m = _match(r"coverage: (\d+)/(\d+) keyword roots", out)
    if not m:
        return "FAIL", f"无摘要行 exit={rc}", "实现退化"
    a, b = int(m.group(1)), int(m.group(2))
    num = f"{a}/{b} = {100.0 * a / b if b else 0:.1f}%"
    if a == 34 and b == 39:
        return "PASS", num, None
    return "FAIL", num + "（文档 34/39）", "文档陈旧"


def judge_R19(rc, out):
    m_pass = _match(r"^\s*(\d+)\s+零位 FK 通过", out)
    m_total = _match(r"def 文件总数：(\d+)", out)
    m_unexp = _match(r"^\s*(\d+)\s+\*\*未归类失败\*\*", out)
    m_axes = _match(r"^\s*(\d+)\s+按轴数正确拒绝", out)
    m_struct = _match(r"^\s*(\d+)\s+结构缺失", out)
    if not (m_pass and m_total):
        return "FAIL", f"无摘要行 exit={rc}", "实现退化"
    p, t = int(m_pass.group(1)), int(m_total.group(1))
    u = int(m_unexp.group(1)) if m_unexp else -1
    axes = int(m_axes.group(1)) if m_axes else -1
    struct = int(m_struct.group(1)) if m_struct else -1
    num = f"{p}/{t} 通过、未归类={u}、按轴数拒绝={axes}、结构缺失={struct}"
    if rc == 0 and p == 117 and t == 156 and u == 0:
        return "PASS", num, None
    if rc == 0 and u == 0 and p >= 117:
        return "FAIL", num + "（文档 117/156，通过数或总数已漂移）", "文档陈旧"
    return "FAIL", num, "实现退化"


def _load_json_tail(out: str):
    """从输出里取出第一个完整 JSON 对象（selrate --json 等）。"""
    start = out.find("{")
    if start < 0:
        raise ValueError("no json")
    dec = json.JSONDecoder()
    d, _ = dec.raw_decode(out[start:])
    return d


def judge_selrate(expect_known, expect_branch=None):
    def judge(rc, out):
        try:
            d = _load_json_tail(out)
        except Exception:
            return "FAIL", "JSON 解析失败", "实现退化"
        known = d.get("model_known")
        ok = d.get("model_ok")
        ori = d.get("model_ori_ok")
        bf = d.get("branch_flip_rows")
        gp = d.get("model_gate_pass")
        num = f"model_known={known} model_ok={ok} model_ori_ok={ori} branch_flip_rows={bf} gate_pass={gp}"
        if ok == expect_known and ori == expect_known and known == expect_known and gp:
            if expect_branch is None or bf == expect_branch:
                return "PASS", num, None
            return (
                "FAIL",
                num + f"（branch_flip 文档 {expect_branch}）",
                "文档陈旧",
            )
        return "FAIL", num + f"（文档 {expect_known}/{expect_known}）", "实现退化"

    return judge


def judge_R21(rc, out):
    # g31_2_holdout.sh 输出：train 44 / test 32、等价类 equiv/n = 100.0%  pass=true
    m_split = _match(r"切分：train (\d+) / test (\d+)", out)
    m_eq = _match(r"等价类（\*\*门禁口径\*\*）(\d+)/(\d+) = ([0-9.]+)%\s+pass=(true|false)", out)
    m_st = _match(r"严格口径\s+(\d+)/(\d+) = ([0-9.]+)%", out)
    if not m_eq:
        return "FAIL", f"无等价类摘要 exit={rc}", "实现退化"
    a, b, pct, ok = int(m_eq.group(1)), int(m_eq.group(2)), m_eq.group(3), m_eq.group(4)
    split = ""
    if m_split:
        split = f"train {m_split.group(1)}/test {m_split.group(2)}"
    strict = ""
    if m_st:
        strict = f"，严格 {m_st.group(1)}/{m_st.group(2)}"
    num = f"{split} 等价类 {a}/{b} = {pct}% pass={ok}{strict}"
    if a == 32 and b == 32 and ok == "true" and rc == 0:
        return "PASS", num, None
    if ok == "true" and rc == 0:
        return "FAIL", num + "（文档 32/32）", "文档陈旧"
    return "FAIL", num, "实现退化"


def judge_R23(rc, out):
    """R23 双跑：旧模型（登记 49/49）+ 新 j4fix（对照，表里「新 49/49」）。"""
    parts = out.split("[NEW MODEL]", 1)
    try:
        d_old = _load_json_tail(parts[0])
    except Exception:
        return "FAIL", "JSON 解析失败（旧模型）", "实现退化"
    old_num = (
        f"旧模型 samples={d_old.get('samples')} model_ok={d_old.get('model_ok')}"
        f"/{d_old.get('model_known')} ori={d_old.get('model_ori_ok')}"
        f" bf={d_old.get('branch_flip_rows')} ood={d_old.get('out_of_domain_rows')}"
    )
    new_num = ""
    if len(parts) == 2:
        try:
            d_new = _load_json_tail(parts[1])
            new_num = (
                f"；新 j4fix model_ok={d_new.get('model_ok')}/{d_new.get('model_known')}"
                f" ood={d_new.get('out_of_domain_rows')}"
            )
        except Exception:
            new_num = "；新 j4fix 解析失败"
    ok = (
        d_old.get("model_ok") == 49
        and d_old.get("model_known") == 49
        and d_old.get("model_ori_ok") == 49
        and d_old.get("model_gate_pass")
    )
    if ok and rc == 0:
        return "PASS", old_num + new_num, None
    return "FAIL", old_num + new_num + "（登记 49/49）", "文档陈旧" if ok else "实现退化"


def judge_R24(rc, out):
    m = _match(r"worst\s+([0-9.]+)mm", out)
    m2 = _match(r"超门行\s+(\d+)/(\d+)", out)
    if not m and "0.014177" not in out:
        return "FAIL", f"无摘要 exit={rc}", "实现退化"
    num = f"worst={m.group(1) if m else '?'}mm"
    if m2:
        num += f" 超门 {m2.group(1)}/{m2.group(2)}"
    if "0.014177" in out or (m and abs(float(m.group(1)) - 0.014177) < 1e-6):
        return "PASS", num, None
    return "FAIL", num + "（文档 worst 0.014177mm / 0-1283）", "文档陈旧"


def judge_R25(rc, out):
    st, num, att = judge_selrate(1226, 65)(rc, out)
    return st, num, att


def judge_R26(rc, out):
    try:
        d = _load_json_tail(out)
    except Exception:
        return "FAIL", "JSON 解析失败", "实现退化"
    n = d.get("arrival_gap_rows")
    mx = d.get("arrival_gap_max_deg")
    num = f"arrival_gap_rows={n}/1226 max_deg={mx}"
    if n == 15 and mx is not None and abs(float(mx) - 0.00093) < 1e-5:
        return "PASS", num, None
    return "FAIL", num + "（文档 15/1226、0.00093）", "文档陈旧"


def judge_R27(rc, out):
    table = re.findall(r"^(PASS|FAIL|SKIP)\s+(.+?)\s+([0-9.]+)s", out, re.M)
    npass = sum(1 for t in table if t[0] == "PASS")
    nfail = sum(1 for t in table if t[0] == "FAIL")
    nskip = sum(1 for t in table if t[0] == "SKIP")
    num = f"PASS={npass} FAIL={nfail} SKIP={nskip}（文档 9/9）"
    if nfail == 0 and nskip == 0 and npass == 9 and rc == 0:
        return "PASS", num, None
    if nfail == 0 and nskip == 0 and rc == 0:
        return "FAIL", num + "（门数不是 9）", "文档陈旧"
    return "FAIL", num, "实现退化"


JUDGES = {
    "R01": judge_R01,
    "R02": judge_R02,
    "R03": judge_R03,
    "R04": judge_R04,
    "R05": judge_R05,
    "R06": judge_R06,
    "R07": judge_R07,
    "R08": judge_R08,
    "R09": judge_tpbytes_rc(527, 1368),
    "R10": judge_tpbytes_rc(1162, 8474),
    "R11": judge_R11,
    "R12": judge_sv(100.0, exact=False),
    "R13": judge_sv(100.0, exact=False),
    "R14": judge_sv(100.0, exact=False),
    "R15": judge_sv(100.0, exact=False),
    "R16": judge_sv(97.7, exact=True),
    "R17": judge_R17,
    "R18": judge_R18,
    "R19": judge_R19,
    "R20": judge_selrate(1226),
    "R21": judge_R21,
    "R22": judge_selrate(156, 23),
    "R23": judge_R23,
    "R24": judge_R24,
    "R25": judge_R25,
    "R26": judge_R26,
    "R27": judge_R27,
}


# ---------------------------------------------------------------- 执行单条


def rgx(*args):
    if not RGX_BIN:
        return ["echo", "NO_RGX_BIN"]
    return [RGX_BIN, *args]


def execute(item: Item) -> dict:
    rec = {
        "id": item.id,
        "name": item.name,
        "doc_ref": item.doc_ref,
        "doc_number": item.doc_number,
        "rerun_cmd": item.rerun_cmd,
        "rerun_number": None,
        "status": "SKIP",
        "elapsed": 0.0,
        "note": "",
        "attribution": "",
    }

    # 依赖检查（None = 环境探测没找到该真源，也算缺）
    missing = [r for r in item.requires if (not r) or (not Path(r).exists())]
    if missing:
        rec["status"] = "SKIP"
        rec["note"] = f"环境缺真源：{'; '.join(missing)}"
        rec["attribution"] = "环境缺真源"
        return rec

    iid = item.id
    try:
        if iid == "R01":
            rc, out, el = run_cmd(["cargo", "fmt", "--all", "--", "--check"], 600)
        elif iid == "R02":
            rc, out, el = run_cmd(
                ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
                2400,
            )
        elif iid == "R03":
            rc, out, el = run_cmd(["cargo", "test", "--workspace"], 3600)
        elif iid == "R04":
            rc, out, el = run_cmd(rgx("fmt", "crosscheck", str(LS_PAIRS_JSONL)), 900)
        elif iid == "R05":
            outdir = ROOT / "target" / "repro_tmp"
            outdir.mkdir(parents=True, exist_ok=True)
            pj = outdir / "p.jsonl"
            rc1, out1, el1 = run_cmd(
                [
                    "node",
                    "scripts/crosscheck_tpls.mjs",
                    "--corpus",
                    str(BACKUP_CORPUS),
                    "--limit",
                    "2000",
                    "--out",
                    str(pj),
                ],
                1200,
            )
            if rc1 != 0:
                rc, out, el = rc1, out1, el1
            else:
                rc2, out2, el2 = run_cmd(rgx("fmt", "crosscheck", str(pj)), 900)
                rc, out, el = rc2, out1 + "\n" + out2, round(el1 + el2, 1)
        elif iid == "R06":
            rc, out, el = run_cmd(rgx("fmt", "roundtrip", str(BACKUP_CORPUS)), 900)
        elif iid == "R07":
            rc, out, el = run_cmd(rgx("fmt", "tpcheck", str(TP_JSONL)), 600)
        elif iid == "R08":
            # 全链再生必须对着**登记语料的 20 个源目录**逐一再生再合并：
            # 直接扫 My Workcells 根会拿到 618 个 .tp（超集），对不上登记的 527。
            outdir = ROOT / "target" / "repro_tmp"
            outdir.mkdir(parents=True, exist_ok=True)
            tj = outdir / "t.jsonl"
            src_dirs = sorted(
                {
                    str(Path(json.loads(l)["tp_path"]).parent)
                    # ⚠ 必须按 \n 切而不是 splitlines()：语料里含 U+0085(NEL)，
                    # splitlines 会把一条 JSONL 切成两半 ⇒ JSON 解析炸（R08 首跑教训）。
                    for l in TP_JSONL.read_text(encoding="utf-8").split("\n")
                    if l.strip()
                }
            )
            outs, els, rc_acc = [], 0.0, 0
            parts = []
            for i, d in enumerate(src_dirs):
                pj = outdir / f"t_part_{i:02d}.jsonl"
                rc_i, out_i, el_i = run_cmd(
                    [
                        "node",
                        "scripts/crosscheck_tp.mjs",
                        "--corpus",
                        d,
                        "--out",
                        str(pj),
                    ],
                    600,
                )
                outs.append(out_i)
                els = round(els + el_i, 1)
                if rc_i != 0:
                    rc_acc = rc_i
                else:
                    parts.append(pj)
            if rc_acc == 0:
                tj.write_text(
                    "".join(p.read_text(encoding="utf-8") for p in parts),
                    encoding="utf-8",
                )
                rc2, out2, el2 = run_cmd(rgx("fmt", "tpcheck", str(tj)), 600)
                rc3, out3, el3 = run_cmd(rgx("fmt", "tpbytes", str(tj)), 600)
                rc = rc2 or rc3
                out = "\n".join(outs) + "\n" + out2 + "\n" + out3
                el = round(els + el2 + el3, 1)
            else:
                rc, out, el = rc_acc, "\n".join(outs), els
        elif iid == "R09":
            rc, out, el = run_cmd(rgx("fmt", "tpbytes", str(TP_JSONL)), 600)
        elif iid == "R10":
            rc, out, el = run_cmd(rgx("fmt", "tpbytes", str(LS_PAIRS_JSONL)), 600)
        elif iid == "R11":
            rc, out, el = run_cmd(rgx("golden", "selfcheck", str(GOLDEN_DIR)), 300)
        elif iid in ("R12", "R13", "R14", "R15", "R16"):
            stem = {"R12": "sysmast", "R13": "sysservo", "R14": "sysspot",
                    "R15": "syspress", "R16": "sysvars"}[iid]
            rc, out, el = run_cmd(
                rgx("fmt", "svcheck", f"{SV_DIR}/{stem}.sv", f"{SV_DIR}/{stem}.kconvars.txt"),
                300,
            )
        elif iid == "R17":
            rc, out, el = run_cmd(
                ["cargo", "test", "-p", "rgx-geom", "--test", "collision_cases"], 1200
            )
        elif iid == "R18":
            rc, out, el = run_cmd(rgx("fmt", "syntax-coverage"), 300)
        elif iid == "R19":
            env = {"RGX_BIN": str(RGX_BIN), "LIB_DIR": str(ROBOT_LIB)}
            rc, out, el = run_cmd(
                [GIT_BASH, "scripts/def_coverage_gate.sh"], 1800, env_extra=env
            )
        elif iid == "R20":
            rc, out, el = run_cmd(
                rgx(
                    "kin", "selrate",
                    "--samples", str(BULK330L),
                    "--model", str(DEF330L),
                    "--model-only", "--require-arrived", "--json",
                ),
                600,
            )
        elif iid == "R21":
            env = {
                "RGX_BIN": str(RGX_BIN),
                "SAMPLES": str(BULK280L),
                "EQUIV": str(MODEL280L),
            }
            rc, out, el = run_cmd(
                [GIT_BASH, "scripts/g31_2_holdout.sh"], 900, env_extra=env
            )
        elif iid == "R22":
            rc, out, el = run_cmd(
                rgx(
                    "kin", "selrate",
                    "--samples", str(G13X_INPUT),
                    "--equiv", str(G13X_MODEL),
                    "--model-only", "--require-arrived", "--json",
                ),
                600,
            )
        elif iid == "R23":
            # 双跑：旧模型（登记 49/49 的可复现口径）+ 新 j4fix（表里另一格，实测对照）
            rc1, out1, el1 = run_cmd(
                rgx(
                    "kin", "selrate",
                    "--samples", str(POSES51),
                    "--equiv", str(MODEL330L),
                    "--model-only", "--require-arrived", "--json",
                ),
                600,
            )
            rc2, out2, el2 = run_cmd(
                rgx(
                    "kin", "selrate",
                    "--samples", str(POSES51),
                    "--equiv", str(MODEL330L_NEW),
                    "--model-only", "--require-arrived", "--json",
                ),
                600,
            )
            rc, out, el = rc1, out1 + "\n[NEW MODEL]\n" + out2, round(el1 + el2, 1)
        elif iid == "R24":
            rc, out, el = run_cmd(
                rgx("kin", "efit", "--samples", str(BULK330L), "--diagnose"), 900
            )
        elif iid == "R25":
            rc, out, el = run_cmd(
                rgx(
                    "kin", "selrate",
                    "--samples", str(BULK330L),
                    "--model", str(DEF330L),
                    "--model-only", "--require-arrived", "--json",
                ),
                600,
            )
        elif iid == "R26":
            rc, out, el = run_cmd(
                rgx(
                    "kin", "selrate",
                    "--samples", str(BULK330L),
                    "--model", str(DEF330L),
                    "--model-only", "--require-arrived", "--json",
                ),
                600,
            )
        elif iid == "R27":
            env = {
                "RGX_CORPUS_DIR": str(CORPUS_DIR),
                "CARGO_TARGET_DIR": str(TARGET_DIR),
                # artifact smoke 找的是 target/release/rgx.exe；CARGO_TARGET_DIR
                # 外置时须用 RGX_RELEASE_BIN 显式指到真实产物，否则假 FAIL。
                "RGX_RELEASE_BIN": str(TARGET_DIR / "release" / ("rgx.exe" if os.name == "nt" else "rgx")),
            }
            rc, out, el = run_cmd(
                ["pwsh", "-NoProfile", "-File", "scripts/release-gate.ps1", "-RequireCorpus"],
                3600,
                env_extra=env,
            )
        else:
            rc, out, el = -1, "no runner", 0.0
    except Exception as ex:  # 防御：单条崩溃不拖垮整卷
        rec["status"] = "FAIL"
        rec["note"] = f"runner exception: {ex}"
        rec["attribution"] = "实现退化"
        return rec

    rec["elapsed"] = el
    # 输出留痕（截断）
    tail = out if len(out) < 4000 else out[:2000] + "\n...\n" + out[-2000:]
    judge = JUDGES.get(iid)
    if judge is None:
        st, num, att = "FAIL", "no judge", "实现退化"
    else:
        st, num, att = judge(rc, out)
    rec["status"] = st
    rec["rerun_number"] = num
    rec["attribution"] = att or ""
    rec["note"] = f"exit={rc}"
    rec["stdout_tail"] = tail
    return rec


# ---------------------------------------------------------------- 报告


def write_reports(results: list[dict], started: str) -> dict:
    passed = [r for r in results if r["status"] == "PASS"]
    failed = [r for r in results if r["status"] == "FAIL"]
    skipped = [r for r in results if r["status"] == "SKIP"]
    denom = len(passed) + len(failed)
    rate = (100.0 * len(passed) / denom) if denom else 0.0
    summary = {
        "pass": len(passed),
        "fail": len(failed),
        "skip": len(skipped),
        "denominator": denom,
        "rate_pct": round(rate, 1),
        "rate_str": f"{len(passed)}/{denom} ({rate:.1f}%)",
        "target": ">=95% PASS (PASS/(PASS+FAIL))",
        "hit_target": rate >= 95.0,
    }
    doc = {
        "schema_version": "rgx/repro-report/v0.1",
        "date": DATE_TAG,
        "started": started,
        "finished": datetime.now(TZ).isoformat(timespec="seconds"),
        "corpus_dir": str(CORPUS_DIR),
        "rgx_bin": str(RGX_BIN),
        "summary": summary,
        "items": results,
    }
    jpath = ROOT / "docs" / f"repro-report-{DATE_TAG}.json"
    jpath.write_text(json.dumps(doc, ensure_ascii=False, indent=2), encoding="utf-8")

    # Markdown
    lines = []
    lines.append(f"# 门禁数字复现清单与复现率报告（{DATE_TAG}）")
    lines.append("")
    lines.append(f"> 生成：{doc['finished']}（Asia/Shanghai）  ")
    lines.append(f"> 执行器：`scripts/repro_gate.py`（清单 v1，共 {len(results)} 条）  ")
    lines.append(f"> 数据真源：`{CORPUS_DIR}`（RGX_CORPUS_DIR，产线数据不入库）")
    lines.append("")
    lines.append("## 一、复现率总览")
    lines.append("")
    lines.append(f"**复现率 = {summary['rate_str']}**（口径：PASS/(PASS+FAIL)；SKIP 单列不进分母）  ")
    lines.append(f"**目标 ≥95%：{'命中' if summary['hit_target'] else '未命中'}**  ")
    lines.append(
        f"另：SKIP {summary['skip']} 条（环境缺真源，单列）；"
        f"全口径 PASS/(PASS+FAIL+SKIP) = {len(passed)}/{len(results)} "
        f"({100.0 * len(passed) / len(results) if results else 0:.1f}%)"
    )
    lines.append("")
    lines.append("## 二、清单总表")
    lines.append("")
    lines.append("| id | 判据 | 文档数字 | 复跑数字 | 状态 | 归因 | 耗时s |")
    lines.append("|---|---|---|---|---|---|---|")
    for r in results:
        rn = (r.get("rerun_number") or "").replace("|", "/")
        dn = r["doc_number"].replace("|", "/")
        lines.append(
            f"| {r['id']} | {r['name']} | {dn} | {rn} | **{r['status']}** | "
            f"{r.get('attribution') or '-'} | {r['elapsed']} |"
        )
    lines.append("")
    lines.append("## 三、FAIL 逐条归因与建议")
    lines.append("")
    if not failed:
        lines.append("（无 FAIL）")
    for r in failed:
        lines.append(f"### {r['id']} {r['name']}")
        lines.append(f"- 文档位置：{r['doc_ref']}")
        lines.append(f"- 文档数字：{r['doc_number']}")
        lines.append(f"- 复跑数字：{r.get('rerun_number')}")
        lines.append(f"- 归因：**{r.get('attribution')}**")
        lines.append(f"- 建议：{_suggest(r)}")
        lines.append("")
    lines.append("## 四、SKIP 逐条归因（环境缺真源）")
    lines.append("")
    if not skipped:
        lines.append("（无 SKIP）")
    for r in skipped:
        lines.append(f"- **{r['id']} {r['name']}**：{r['note']}")
    lines.append("")
    lines.append("## 五、文档订正清单（请 Lead 裁定，本文档不擅改 acceptance-gates）")
    lines.append("")
    for line in doc_corrections(results):
        lines.append(f"- {line}")
    if not any(True for _ in doc_corrections(results)):
        lines.append("（无）")
    lines.append("")
    lines.append("## 六、条目明细（命令与留痕）")
    lines.append("")
    for r in results:
        lines.append(f"### {r['id']} — {r['status']}")
        lines.append(f"- 判据：{r['name']}")
        lines.append(f"- 复跑命令：`{r['rerun_cmd']}`")
        lines.append(f"- 复跑数字：{r.get('rerun_number') or '-'}")
        lines.append(f"- note：{r.get('note') or '-'}")
        lines.append("")
    mpath = ROOT / "docs" / f"repro-report-{DATE_TAG}.md"
    mpath.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return summary


def _suggest(r: dict) -> str:
    att = r.get("attribution") or ""
    if att == "文档陈旧":
        return "数字按复跑结果订正文档（acceptance-gates 判据数字由 Lead 裁定后改）"
    if att == "实现退化":
        return "先查最近改动（git log 该路径），修实现不修测试；红线门禁退化须 Lead 亲自复跑"
    if att == "环境缺真源":
        return "补齐 RGX_CORPUS_DIR 下的真源文件后复跑本条"
    return "人工复核"


def doc_corrections(results: list[dict]) -> list[str]:
    out = []
    for r in results:
        if r.get("attribution") == "文档陈旧":
            out.append(
                f"{r['id']}（{r['doc_ref']}）：文档「{r['doc_number']}」→ 建议改为「{r.get('rerun_number')}」"
            )
    # 固定观察（与复跑无关的口径不一致，一并提请）
    out.append(
        "acceptance-gates G1.1 一键复跑命令缺 `--limit`：crosscheck_tpls.mjs 默认 limit=300，"
        "按原文跑只能出 300 对；复现 1162 需 `--limit 1200+`（R05 已按修正命令跑）"
    )
    out.append(
        "fmt-residual.md §四 写「sysvars 97.5%」、acceptance-gates G1.6 写「97.7%」——两处不一致，"
        "以本次复跑数字为准请 Lead 统一"
    )
    out.append(
        "pending-todos T-07 表「新 49/49」（model_m900ib330l_j4fix.json）按 "
        "`selrate --require-arrived --model-only` 实测 **44/44**（5 行 domain_out 不进分母；"
        "不加 --require-arrived 为 46/46）；「旧 49/49」（model_m900ib330l.json）可复现。"
        "请 Lead 订正该格或补口径说明"
    )
    out.append(
        "PROGRESS.md「恢复指引」的 WSL 路径（/mnt/c/Users/" + "Eric" + " Jia/...、WSL cargo）与本机实况不符："
        "本机 Windows 侧 cargo/node 可用（D:/cargo/bin、ai-tools node），WSL 侧反而没有 cargo/node"
    )
    out.append(
        "PROGRESS.md 称「bulk330l_all.jsonl 就在采集机」、handoff-2026-12-02-hp 称「在对方机器」——"
        "本机（hp）RGX_CORPUS_DIR 与全盘检索均无此文件；G3.1①/②、T-07/08/11 数字今天无法复跑（R20/R21/R24-R26 SKIP）"
    )
    return out


# ---------------------------------------------------------------- main


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--only", default="")
    ap.add_argument("--skip-heavy", action="store_true")
    ap.add_argument("--out-tag", default=DATE_TAG)
    args = ap.parse_args()

    if args.list:
        for it in ITEMS:
            print(f"{it.id}  {it.name}")
            print(f"     doc: {it.doc_number}")
            print(f"     cmd: {it.rerun_cmd}")
        return 0

    only = {x.strip() for x in args.only.split(",") if x.strip()}
    todo = [
        it
        for it in ITEMS
        if (not only or it.id in only) and not (args.skip_heavy and it.heavy)
    ]
    print(f"repro_gate: {len(todo)}/{len(ITEMS)} items, corpus={CORPUS_DIR}")
    print(f"  rgx_bin={RGX_BIN}")
    results = []
    started = datetime.now(TZ).isoformat(timespec="seconds")
    for it in todo:
        print(f"---- {it.id} {it.name}", flush=True)
        rec = execute(it)
        results.append(rec)
        print(
            f"     {rec['status']}  {rec.get('rerun_number') or rec.get('note') or ''}",
            flush=True,
        )
    # 未跑的条目补 SKIP(未执行)
    ran_ids = {r["id"] for r in results}
    for it in ITEMS:
        if it.id not in ran_ids:
            results.append(
                {
                    "id": it.id,
                    "name": it.name,
                    "doc_ref": it.doc_ref,
                    "doc_number": it.doc_number,
                    "rerun_cmd": it.rerun_cmd,
                    "rerun_number": None,
                    "status": "SKIP",
                    "elapsed": 0.0,
                    "note": "本次 --only/--skip-heavy 未执行",
                    "attribution": "",
                }
            )
    results.sort(key=lambda r: r["id"])
    summary = write_reports(results, started)
    print()
    print("=" * 60)
    print(
        f"复现率 = {summary['rate_str']}  (目标 >=95%: "
        f"{'HIT' if summary['hit_target'] else 'MISS'})"
    )
    print(f"SKIP {summary['skip']} 条单列（不进分母）")
    print(f"报告: docs/repro-report-{args.out_tag}.md / .json")
    return 0


if __name__ == "__main__":
    sys.exit(main())
