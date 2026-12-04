#!/usr/bin/env python3
"""控制器租约检查/认领（多会话并发时防「抢 RGCore」）。

## 为什么需要它（2026-12-01）

同机只有**一台**活着的虚拟控制器：`ConnectEx("localhost")` 连的就是它。
所以两条会话同时想"让机器人动"时，没有排队机制就只剩互相踩：

| 别人在做 | 你会看到 | 后果 |
|---|---|---|
| `kill_controllers` / 重启工位 | 你的 COM 连接突然断 | 采集中断，数据半截 |
| 别人发 `RESET` / `ABORT` | 你的运动被中止 | 到位判据失效（假"不可达"） |
| 别人 `unprotect_http_kcl` | `[HTTPKCL] CMDS` 被清 | 你的执行类命令突然"能用/不能用"不定 |
| 别人开着 TP 客户端 | `MCTL-001 TP is enabled` | 你的远程运动全被拒 |

=> **读**可以并行（多进程连同一台控制器读状态基本无害）；**写/动**必须独占。

## 用法

    python scripts/rg_lease.py status                 # 只读：谁占着、占多久、什么模式
    python scripts/rg_lease.py take --owner cindy --mode motion --minutes 30 --purpose "T-01 动态对拍"
    python scripts/rg_lease.py release --owner cindy

判据（可脚本化）：
    status  → 退出码 0 = 空闲/已过期（可开工）；1 = 别人持有；2 = 无法判定（读不到工位/文件坏）

租约文件放在**数据目录**（不入库）：`$RGX_LEASE_FILE`，缺省
`D:\\roboguide-rust-data\\controller_lease.json`。里面只有机器状态，没有任何私有数据。

## 口径纪律

- **拿不到租约就不许发运动/执行类命令**（读可以）；
- 租约有**到期时间**：过期即视为空闲（防止崩掉的会话永久占着），但**后接手者要重新扫一遍**
  `services.txt` mtime 与进程（"过期"不等于"对方真的停了"）；
- `--mode read` 只是声明"我在读"，不阻止别人；`--mode motion` 才独占。
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import socket
import subprocess
import sys
from pathlib import Path

# GBK 控制台（zh-CN）默认 cp936 => print("⚠ …") 直接 UnicodeEncodeError 崩，
# 而租约**已经写盘**=>「认领成功却回执崩溃」看起来像失败（2026-12-01 T-01 实录）。
# 与 config_fit/selection_report 同病（经验：强制 UTF-8，别改文案绕）。
for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except Exception:  # noqa: BLE001
        pass


def _default_workcells() -> Path:
    """工位根：**不写死某台机器的用户目录**（硬编码 Eric Jia 路径=换机即
    「工位目录不存在」，kin_calib_sample 已踩过同款）。env 优先，再扫已知位。"""
    env = os.environ.get("RG_WORKCELLS_DIR")
    if env:
        return Path(env)
    for cand in (
        r"C:\Users\hp\Documents\My Workcells",
        r"D:\Documents\My Workcells",
        r"C:\Users\Eric Jia\OneDrive\Documents\My Workcells",
    ):
        if Path(cand).is_dir():
            return Path(cand)
    return Path(r"C:\Users\hp\Documents\My Workcells")


WORKCELLS = _default_workcells()
LEASE_FILE = Path(os.environ.get("RGX_LEASE_FILE",
                                 r"D:\roboguide-rust-data\controller_lease.json"))
RG_PROCS = ("RGCore.exe", "frvirtual.exe", "frrobot.exe", "FRRobotNeighborhood.exe")


def _utcnow() -> dt.datetime:
    return dt.datetime.now(dt.timezone.utc)


def _iso(t: dt.datetime) -> str:
    return t.astimezone(dt.timezone.utc).replace(microsecond=0).isoformat()


def parse_iso(text: str) -> dt.datetime:
    """解析租约里的时间。**不带时区的一律当 UTC**（不猜本地时区）。"""
    t = dt.datetime.fromisoformat(text.replace("Z", "+00:00"))
    if t.tzinfo is None:
        t = t.replace(tzinfo=dt.timezone.utc)
    return t


def lease_state(doc: dict | None, now: dt.datetime | None = None) -> tuple[str, str]:
    """租约状态：`("free"|"held"|"expired", 说明)`。

    ⚠ 三态，不许合并成两态：**文件坏/字段缺 = 无法判定**，不能落进"空闲"。
    """
    now = now or _utcnow()
    if doc is None:
        return "free", "没有租约文件"
    if not isinstance(doc, dict):
        return "bad", "租约文件不是 JSON 对象"
    for key in ("owner", "mode", "expires_at"):
        if key not in doc:
            return "bad", f"租约缺字段 {key!r}"
    try:
        exp = parse_iso(str(doc["expires_at"]))
    except ValueError as e:
        return "bad", f"expires_at 解析失败: {e}"
    who = f"{doc['owner']}（mode={doc['mode']}，到 {_iso(exp)}）"
    if doc["mode"] == "read":
        return "free", f"{who} 只是读模式，不独占"
    if exp <= now:
        return "expired", f"{who} **已过期**（不等于对方真的停了：接手前要重扫进程/服务时间）"
    return "held", who


def read_lease(path: Path | None = None) -> tuple[dict | None, str]:
    # ⚠ 不能写成 `path: Path = LEASE_FILE`：默认参数**定义时绑定**，测试里改全局
    #    `LEASE_FILE` 会失效（本轮实测踩到：4 个用例全部撞在同一份旧租约上）。
    path = path or LEASE_FILE
    if not path.exists():
        return None, ""
    try:
        return json.loads(path.read_text(encoding="utf-8")), ""
    except Exception as e:  # noqa: BLE001
        return None, f"{type(e).__name__}: {e}"


def write_lease(doc: dict, path: Path | None = None) -> None:
    path = path or LEASE_FILE
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def live_controllers() -> list[str]:
    """活着（或残留）的 ROBOGUIDE 控制器进程：`名字 pid 启动时间`。"""
    try:
        out = subprocess.run(
            ["tasklist", "/FO", "CSV", "/NH"],
            capture_output=True, text=True, encoding="gbk", errors="replace", timeout=20,
        ).stdout
    except Exception as e:  # noqa: BLE001
        return [f"(读进程失败: {type(e).__name__})"]
    rows = []
    for line in out.splitlines():
        parts = [p.strip('"') for p in line.split('","')]
        if len(parts) >= 2 and parts[0] in RG_PROCS:
            rows.append(f"{parts[0]} pid={parts[1]}")
    return rows


def running_workcell() -> tuple[str | None, str]:
    """哪台工位在跑：按 `services.txt` 里的 `ROBOGUIDE (pid)` 与活着的 RGCore 对上（pid 认领）。

    ⚠ 只探端口是错的（多台工位的 `Web:` 都是 80）—— 与 mcp `Workcell.is_running()` 同一口径。
    """
    try:
        out = subprocess.run(
            ["tasklist", "/FI", "IMAGENAME eq RGCore.exe", "/FO", "CSV", "/NH"],
            capture_output=True, text=True, encoding="gbk", errors="replace", timeout=20,
        ).stdout
    except Exception as e:  # noqa: BLE001
        return None, f"读 RGCore 失败: {type(e).__name__}"
    pids = set()
    for line in out.splitlines():
        parts = [p.strip('"') for p in line.split('","')]
        if len(parts) >= 2 and parts[0] == "RGCore.exe":
            pids.add(parts[1])
    if not pids:
        return None, "没有 RGCore 在跑"
    if not WORKCELLS.is_dir():
        return None, f"工位目录不存在：{WORKCELLS}"
    for cell in sorted(WORKCELLS.iterdir()):
        svc = cell / "Robot_1" / "services.txt"
        if not svc.exists():
            continue
        try:
            text = svc.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        for line in text.splitlines():
            if line.lower().startswith("roboguide (pid)"):
                pid = line.split(":")[-1].strip()
                if pid in pids:
                    return cell.name, f"pid {pid} 认领"
    return None, f"有 RGCore（pid={','.join(sorted(pids))}）但没有任何工位认领它"


def cmd_status(args) -> int:
    doc, err = read_lease()
    state, why = lease_state(doc)
    print(f"租约文件: {LEASE_FILE}")
    if err:
        print(f"  ⚠ 读不出来：{err}")
    cell, cell_why = running_workcell()
    print(f"活着的工位: {cell or '(无)'}  （{cell_why}）")
    print("控制器进程: " + ("; ".join(live_controllers()) or "(无)"))
    print(f"租约状态: {state} —— {why}")
    if state == "bad":
        print("=> **无法判定**（租约文件坏了）=> 不许据此开工；先手工看进程与服务时间")
        return 2
    if state == "held":
        print("=> 别人占着运动位；只能读，不许发运动/执行类命令")
        return 1
    return 0


def cmd_take(args) -> int:
    doc, err = read_lease()
    state, why = lease_state(doc)
    if err:
        print(f"⚠ 现有租约读不出来（{err}）=> 拒绝覆盖；先人工确认", file=sys.stderr)
        return 2
    if state == "held":
        print(f"拒绝：{why}", file=sys.stderr)
        return 1
    now = _utcnow()
    lease = {
        "owner": args.owner,
        "mode": args.mode,
        "purpose": args.purpose,
        "taken_at": _iso(now),
        "expires_at": _iso(now + dt.timedelta(minutes=args.minutes)),
        "host": socket.gethostname(),
            "note": "motion 模式独占运动；read 模式不独占。到期即视为空闲（接手前要重扫进程）。",
    }
    write_lease(lease)
    print(f"已认领：{args.owner} mode={args.mode} 到 {lease['expires_at']}")
    print("⚠ 认领不等于别人已停：先看一眼 `status` 里的进程与工位认领是否与你预期一致。")
    return 0


def cmd_release(args) -> int:
    doc, err = read_lease()
    if doc is None and not err:
        print("没有租约文件，无需释放")
        return 0
    if err:
        print(f"⚠ 租约读不出来（{err}）=> 删除前请人工确认", file=sys.stderr)
        return 2
    if doc.get("owner") != args.owner:
        print(f"拒绝：租约属于 {doc.get('owner')!r}，不是 {args.owner!r}", file=sys.stderr)
        return 1
    LEASE_FILE.unlink()
    print(f"已释放（owner={args.owner}）")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="控制器租约（多会话并发协调）")
    sub = ap.add_subparsers(dest="cmd", required=True)
    st = sub.add_parser("status", help="只读：谁占着运动位")
    st.set_defaults(func=cmd_status)
    tk = sub.add_parser("take", help="认领（写租约）")
    tk.add_argument("--owner", required=True)
    tk.add_argument("--mode", choices=["read", "motion"], default="motion")
    tk.add_argument("--minutes", type=int, default=30)
    tk.add_argument("--purpose", default="")
    tk.set_defaults(func=cmd_take)
    rl = sub.add_parser("release", help="释放（删租约）")
    rl.add_argument("--owner", required=True)
    rl.set_defaults(func=cmd_release)
    args = ap.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
