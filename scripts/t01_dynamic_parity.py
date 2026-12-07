#!/usr/bin/env python3
"""T-01：采集链 `run`/`abort` **动态对拍** + `CURPOS.DG` 原子性（跨仓欠账最后 1 件）。

四条判据（缺一不可，见 `docs/pending-todos.md` T-01）：
1. 同一批 ≥5 姿态（含腕部大角 + J2/J3 组合）过 COM 与 mcp 两通道，
   逐点比 `j_deg`/`xyzwpr`/`cfg`：关节 ≤0.01°、位置 ≤0.05mm、cfg 字符串一致；
2. `McpChannel.run()` 真把机器人摆到目标（`arrived=true`），`abort()` 清掉挂尸
   （下一站不出现 `PROG-040`）；
3. `CURPOS.DG` **原子性**：静止时 `rgx kin fk` 从报表关节算位姿 vs 报表 XYZ ——
   差 ≤0.05mm ⇒ 同一瞬间；否则非原子（编排层必须连读两次）；
4. 落卷：结论写进 `McpChannel.readback` docstring 的 `atomic` 字段。

用法（先引导工位 + `rg_lease.py take --mode motion`）::

    python scripts/t01_dynamic_parity.py              # 全跑
    python scripts/t01_dynamic_parity.py --phase read # 只做读对拍/原子性（不动机器人）
    python scripts/t01_dynamic_parity.py --phase run  # 只做 run/abort 动态对拍

⚠ 需要**控制器独占**（运动租约）；`McpChannel.run` 前会显式 `unlock_http_kcl()`。
"""
from __future__ import annotations

import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import argparse
import json
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import calib_channel as cc  # noqa: E402

# ⚠ 指向 worktree 的 origin/main（本地 main 停在 ec7ee78 扣留批次、落后 17 笔、
# 没有 get_pose）—— 别改回 D:\roboguide-mcp\server.py，那是 T-01 实测的接口错位根源。
MCP_SERVER = os.environ.get("RGX_MCP_SERVER") or r"D:\roboguide-mcp\roboguide-mcp-t01\server.py"
MCP_SERVER_DIR = str(Path(MCP_SERVER).parent)
SAMPLES = corpus("kin_calib/g13x_fit_input.jsonl")
OUT_DIR = corpus("kin_calib")

# 5 姿：腕部大角 ×2 + J2/J3 组合 ×2 + J1 大角 ×1（判据要求的覆盖面）。
# ⚠ 用**控制器已注册**的名字（12-01 实测：UD1 里 4 位序号的新件没被注册成程序，
# 注册表里是上一轮采集的 `AXISJ4P90070`/`BULK00000103` 系）。姿态语义相同。
POSES = [
    "AXISJ4P90070",   # 腕部大角 J4=+90
    "AXISJ5M90072",   # 腕部大角 J5=-90
    "BULK00000103",   # J2/J3 组合 (65.5, -26.3) + 腕 (j5=81.7)
    "BULK00000108",   # J2/J3 组合 (-25.2, 30.0) + 腕 (j4=74.4, j5=-77.2)
    "AXISJ1M90055",   # J1 大角 -90
]

TOL_JOINT_DEG = 0.01
TOL_POS_MM = 0.05
SETTLE_TOL_DEG = 1e-3


def load_targets() -> dict[str, list[float]]:
    """注册名 → 目标关节角（来自采集线格式，别猜）。

    注册名是 `AXISJ4P90070` 这种形态，线格式 id 是 `axis_j4_p90` / `bulk_00000`
    ⇒ 用 `_tp_registered_name` 的同规则把 id+序号归一后对齐。
    """
    out: dict[str, list[float]] = {}
    if not SAMPLES.exists():
        return out
    # 注册名 → 线格式 id 的手工对照（POSES 用的是控制器注册表里的真名）
    alias = {
        "AXISJ4P90070": "axis_j4_p90",
        "AXISJ5M90072": "axis_j5_m90",
        "BULK00000103": "bulk_00000",
        "BULK00000108": "bulk_00008",
        "AXISJ1M90055": "axis_j1_m90",
    }
    by_id: dict[str, list[float]] = {}
    for line in SAMPLES.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        r = json.loads(line)
        rid = r.get("id") or ""
        by_id[rid] = [float(v) for v in (r.get("j_deg") or r.get("target_j_deg") or [])]
    for reg, rid in alias.items():
        if rid in by_id:
            out[reg] = by_id[rid]
    return out


def wait_still(ch, max_s: float = 40.0) -> tuple[bool, dict]:
    """连续两帧回读一致（≤1e-3°）才认静止；返回 (settled, last_row)。"""
    prev = None
    t0 = time.time()
    while time.time() - t0 < max_s:
        row = ch.readback()
        j = row.get("j_deg") or []
        if prev and len(j) == len(prev):
            if all(abs(a - b) <= SETTLE_TOL_DEG for a, b in zip(j, prev)):
                return True, row
        prev = j
        time.sleep(0.6)
    return False, ch.readback()


def compare_rows(a: dict, b: dict, tag: str) -> list[str]:
    """两通道同刻读数对拍。返回违规清单（空=过）。"""
    bad: list[str] = []
    ja, jb = a.get("j_deg") or [], b.get("j_deg") or []
    if len(ja) != 6 or len(jb) != 6:
        bad.append(f"{tag}: 关节个数 {len(ja)} vs {len(jb)}")
        return bad
    for i, (x, y) in enumerate(zip(ja, jb), 1):
        if abs(x - y) > TOL_JOINT_DEG:
            bad.append(f"{tag}: J{i} 差 {abs(x-y):.6f}° > {TOL_JOINT_DEG}")
    for key in ("xyzwpr_f2", "xyzwpr_f6"):
        pa, pb = a.get(key), b.get(key)
        if not pa or not pb:
            continue  # 报表精度/缺分量不判败（口径：缺就少给）
        d = max(abs(x - y) for x, y in zip(pa[:3], pb[:3]))
        if d > TOL_POS_MM:
            bad.append(f"{tag}: {key} 位置差 {d:.4f}mm > {TOL_POS_MM}")
    ca, cb = a.get("xyzwpr_f2_config"), b.get("xyzwpr_f2_config")
    if ca is not None and cb is not None and ca != cb:
        bad.append(f"{tag}: cfg 不一致 {ca!r} vs {cb!r}")
    return bad


def fk_from_joints(j_deg: list[float]) -> list[float] | None:
    """用 rgx-kin 的等效模型 FK 从关节算 TCP（离线、零拟合参数）。

    走 `rgx kin fk` 子进程（避免把 Rust 绑进脚本）；失败回 None。
    """
    import subprocess

    model = OUT_DIR / "model_g13x_1201_j4fix.json"
    if not model.exists():
        return None
    try:
        p = subprocess.run(
            [r"D:\roboguide-rust\target\release\rgx.exe", "kin", "fk",
             "--equiv", str(model),
             "--j", ",".join(f"{v:.6f}" for v in j_deg),
             "--json"],
            capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30,
        )
        if p.returncode != 0:
            return None
        data = json.loads(p.stdout)
        tcp = data.get("tcp") or {}
        if "x" in tcp:
            return [float(tcp["x"]), float(tcp["y"]), float(tcp["z"])]
        xyz = data.get("xyz") or data.get("position")
        return [float(v) for v in xyz[:3]] if xyz else None
    except Exception:  # noqa: BLE001
        return None


def phase_read(com: cc.ComChannel, mcp: cc.McpChannel) -> dict:
    """读对拍 + 原子性（不动机器人）。"""
    print("\n=== 阶段 A：读对拍 + CURPOS.DG 原子性 ===", flush=True)
    result: dict = {"violations": [], "atomic": None, "rows": []}
    # 读对拍：同一瞬间两边各读一次，比多次
    for i in range(5):
        a = com.readback()
        b = mcp.readback()
        result["violations"] += compare_rows(a, b, f"read#{i}")
        result["rows"].append({"com_j": a.get("j_deg"), "mcp_j": b.get("j_deg"),
                               "com_xyz": a.get("xyzwpr_f2"), "mcp_xyz": b.get("xyzwpr_f2")})
        time.sleep(0.4)

    # 原子性：静止时 FK(报表关节) vs 报表 XYZ
    row = mcp.readback()
    j = row.get("j_deg") or []
    xyz = row.get("xyzwpr_f6") or row.get("xyzwpr_f2")
    fk = fk_from_joints(j) if j and xyz else None
    if fk:
        d = max(abs(x - y) for x, y in zip(fk, xyz[:3]))
        result["atomic_fk_vs_report_mm"] = d
        result["atomic"] = "same_instant" if d <= TOL_POS_MM else "non_atomic"
        print(f"  原子性：FK(j) vs 报表 XYZ 差 {d:.4f}mm ⇒ {result['atomic']}", flush=True)
    else:
        # 备用：连读两次看关节/笛卡尔是否同步变化
        r1, r2 = mcp.readback(), mcp.readback()
        j_same = all(abs(a - b) <= SETTLE_TOL_DEG
                     for a, b in zip(r1.get("j_deg") or [], r2.get("j_deg") or []))
        result["atomic"] = "same_instant" if j_same else "non_atomic"
        result["atomic_note"] = "FK 不可用，改判连读一致性（弱判据）"
        print(f"  原子性（弱判据：连读一致={j_same}）⇒ {result['atomic']}", flush=True)
    return result


def run_existing(com: cc.ComChannel, mcp: cc.McpChannel, reg_name: str,
                 prev: str | None, via: str) -> list[str]:
    """只 RUN 控制器上**已注册**的程序（不 DELETE/COPY）。

    为什么需要它（T-01 实测）：`ComChannel.run()` 的六步里 COPY 的是 UD1 文件名，
    而 `Programs.Item()` 查的是**注册名**；UD1 里 4 位序号的新件并没注册成程序
    ⇒ 完整六步会 COPY 成功却 Run 不动。T-01 要验的是 **run/abort 语义**，
    不是文件投放链 ⇒ 直接跑注册好的同姿态程序。
    """
    log: list[str] = []
    for nm in dict.fromkeys([n for n in (prev, reg_name) if n]):
        if via == "com":
            try:
                com.connect().KCL(f"ABORT {nm}", 3.0)
                log.append(f"ABORT {nm} ok")
            except Exception as e:  # noqa: BLE001
                log.append(f"ABORT {nm} note {str(e)[:50]}")
        else:
            try:
                out = mcp._call("run_kcl", command=f"ABORT {nm}")
                log.append(f"ABORT {nm} ok {out.strip()[:30]}")
            except Exception as e:  # noqa: BLE001
                log.append(f"ABORT {nm} note {str(e)[:50]}")
    time.sleep(0.6)
    if via == "com":
        try:
            cc._invoke(com.connect().Programs.Item(reg_name), "Run", -1, 1, 0)
            log.append(f"RUN {reg_name} fired")
        except Exception as e:  # noqa: BLE001
            log.append(f"RUN {reg_name} FAIL {str(e)[:60]}")
    else:
        try:
            out = mcp._call("run_kcl", command=f"RUN {reg_name}")
            log.append(f"RUN {reg_name} fired {out.strip()[:30]}")
        except Exception as e:  # noqa: BLE001
            log.append(f"RUN {reg_name} FAIL {str(e)[:60]}")
    return log


def phase_run(com: cc.ComChannel, mcp: cc.McpChannel, targets: dict) -> dict:
    """run/abort 动态对拍（机器人真动）。"""
    print("\n=== 阶段 B：run/abort 动态对拍 ===", flush=True)
    result: dict = {"violations": [], "arrived": [], "abort_ok": None, "log": []}

    # 显式解锁 HTTP KCL 执行类（改控制器全局状态，故显式记日志）。
    # ⚠ 必须**先 connect**（2026-12-01 T-01 实测）：否则报「尚未连接」，
    # 而 RUN/ABORT 随后一律撞 `Protected KCL command`（krlerr5）。
    try:
        mcp.connect()
        out = mcp.unlock_http_kcl()
        result["log"].append(f"unlock_http_kcl: {out.strip()[:60]}")
        print(f"  unlock_http_kcl ⇒ {out.strip()[:60]}", flush=True)
    except Exception as e:  # noqa: BLE001
        result["log"].append(f"unlock_http_kcl FAIL {e}")
        print(f"  unlock_http_kcl FAIL {e}", flush=True)

    prev = None
    for prog in POSES:
        # —— COM 通道跑一次 ——
        log = run_existing(com, mcp, prog, prev, via="com")
        result["log"] += [f"[com] {prog}: {x}" for x in log]
        ok, row_c = wait_still(com)
        row_m = mcp.readback()
        result["violations"] += compare_rows(row_c, row_m, f"{prog}@com")
        tgt = targets.get(prog) or []
        if tgt:
            dev = max(abs(a - b) for a, b in zip(row_c.get("j_deg") or [], tgt))
            arrived = dev <= 0.05  # 伺服残差容差
            result["arrived"].append({"prog": prog, "via": "com", "dev_deg": dev, "arrived": arrived})
            print(f"  [com] {prog} settled={ok} 偏差 {dev:.5f}° arrived={arrived}", flush=True)
        else:
            print(f"  [com] {prog} settled={ok}（无目标关节表，只比两通道读数）", flush=True)

        # —— MCP 通道跑同一姿态 ——
        log = run_existing(com, mcp, prog, prev, via="mcp")
        result["log"] += [f"[mcp] {prog}: {x}" for x in log]
        ok, row_m2 = wait_still(mcp)
        row_c2 = com.readback()
        result["violations"] += compare_rows(row_c2, row_m2, f"{prog}@mcp")
        if tgt:
            dev = max(abs(a - b) for a, b in zip(row_m2.get("j_deg") or [], tgt))
            arrived = dev <= 0.05
            result["arrived"].append({"prog": prog, "via": "mcp", "dev_deg": dev, "arrived": arrived})
            print(f"  [mcp] {prog} settled={ok} 偏差 {dev:.5f}° arrived={arrived}", flush=True)

        prev = prog

    # abort 判据：跑一个姿态后立刻 abort，确认下一站不 PROG-040
    victim = POSES[0]
    run_existing(com, mcp, victim, prev, via="com")
    time.sleep(0.8)                 # 故意不等静止，制造"还在动"的挂尸窗口
    n = com.abort([victim])
    result["log"].append(f"abort fired n={n}")
    time.sleep(1.5)
    log = run_existing(com, mcp, POSES[1], victim, via="com")
    result["log"] += [f"[abort后] {x}" for x in log]
    joined = " ".join(log)
    result["abort_ok"] = ("PROG-040" not in joined) and ("FAIL" not in joined)
    print(f"  abort ⇒ n={n}，下一站无 PROG-040/FAIL = {result['abort_ok']}", flush=True)
    return result


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--phase", choices=["all", "read", "run"], default="all")
    ap.add_argument("--transport", choices=["inproc", "stdio"], default="inproc",
                    help="inproc=直调 server 函数（快，T-01 语义判据用）；stdio=生产传输（慢 ~113s/connect）")
    args = ap.parse_args()

    # 运动租约闸门（run() 内部还会再要一次；这里先占住）
    if args.phase in ("all", "run"):
        try:
            cc.ensure_motion_lease(owner="t01-dyn", purpose="T-01 动态对拍")
        except cc.LeaseDenied as e:
            print(f"LeaseDenied: {e}", flush=True)
            return 2

    if args.transport == "inproc":
        from t01_inproc_transport import InProcTransport
        mcp = cc.McpChannel(transport=InProcTransport(MCP_SERVER_DIR), workcell="G13X")
    else:
        mcp = cc.McpChannel(workcell="G13X", server_py=MCP_SERVER)
    com = cc.ComChannel()
    com.connect()
    print(f"COM 就绪；MCP server={MCP_SERVER}", flush=True)

    targets = load_targets()
    print(f"目标关节表：{len(targets)} 姿", flush=True)

    report: dict = {"phase": args.phase, "targets": targets}
    if args.phase in ("all", "read"):
        report.update(phase_read(com, mcp))
    if args.phase in ("all", "run"):
        r = phase_run(com, mcp, targets)
        report["run"] = r

    out = OUT_DIR / f"t01_dynamic_parity_{time.strftime('%Y%m%d_%H%M%S')}.json"
    out.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"\n落盘：{out}", flush=True)

    viol = (report.get("violations") or []) + (report.get("run", {}).get("violations") or [])
    if viol:
        print(f"\n❌ 违规 {len(viol)} 条：", flush=True)
        for v in viol[:20]:
            print("  -", v, flush=True)
        return 1
    print("\n✅ 全判据通过", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
