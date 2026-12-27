#!/usr/bin/env python3
"""通道层抽出的**硬判据**：用 280L 的 76 个实测点对拍「新旧两层输出逐位不变」。

## 为什么这样对拍（而不是重跑一遍采集）

重跑采集**不可能**逐位一致：时序、通信抖动、到位判据都会变（本仓实测
关节回读差 0.003° 就会让假残差到 0.11mm）。所以「重跑两次比一比」这个做法
在物理上就不成立，它证明不了"代码改动没变行为"。

⇒ 正确的判据是**固定输入上比对输出**：

1. 从 `bulk280l_all_clean.jsonl`（280L 实测 76 点）逐行取出**真实回读值**
   （`j_deg` / `xyzwpr_f2` / `xyzwpr_f2_config` / `xyzwpr_f6` / `frame_ctx`）；
2. 让**旧实现**（从 git 取抽层前的 `kin_calib_sample.py`）与
   **新实现**（现在的 `kin_calib_sample.py` + `calib_channel.ComChannel`）
   各自去"读"同一个假 COM 对象 —— 假对象**原样吐回该行的实测值**；
3. 逐字段比对两者的 `readback()` 结果，要求**完全相等**（不是 1e-9 容差，
   是 Python `==`：同一份浮点数搬来搬去，任何一位不同都说明动了手脚）；
4. 同样比对 `fire_run()` 发出的 KCL 序列（这是六个坑里最容易弄错的地方）。

⇒ 76 点全部通过 = 「同一份实测输入，新旧两层输出逐位相同」。

## 用法

    python scripts/test_extraction_parity.py                # 默认 76 点
    python scripts/test_extraction_parity.py --limit 10

⚠ 需要 `bulk280l_all_clean.jsonl`（数据真源，`D:\\roboguide-rust-data\\kin_calib\\`，
**不入库**）。默认只跑只读对拍；KCL 序列对拍需要运动租约，本脚本**不自动申请/释放**
真实控制器租约：无租约/外部租约占时明确 `SKIP` 运动段（只读通过，rc=0）；
确需离线跑假机器人 KCL 段时显式设 `RGX_LEASE=off`（不会读写真实租约文件）。
数据/语料缺失同样明确 `SKIP`（rc=0，不假红）。
"""

from __future__ import annotations

import sys as _sys
if hasattr(_sys.stdout, "reconfigure"):
    _sys.stdout.reconfigure(errors="replace")
    _sys.stderr.reconfigure(errors="replace")

from pathlib import Path as _P
_sys.path.insert(0, str(_P(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402

import argparse
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
sys.path.insert(0, str(HERE))

# 数据真源（不入库）；两个候选路径覆盖 WSL 与 Windows 两种跑法。
DATA = corpus("kin_calib/bulk280l_all_clean.jsonl")
ALT_DATA = DATA  # 旧 WSL 挂载点形式已收口到 RGX_CORPUS_DIR

#: 抽层前的基线版本。**从 git 取**而不是留一份 /tmp 快照：
#: - `/tmp` 在 Windows Python 下被解析成 `C:\tmp`（实测踩到，路径根本不存在）；
#: - git 里那份是**可复现**的（换机、换会话都取得到），临时文件不是。
DEFAULT_BEFORE_REF = "HEAD"

FAILED: list[str] = []
CHECKS = 0


def check(name: str, cond: bool, detail: str = ""):
    global CHECKS
    CHECKS += 1
    if not cond:
        FAILED.append(name)
        print(f"  \033[31m✗\033[0m {name}" + (f"  —— {detail}" if detail else ""))


# ---------------------------------------------------------------------------
# 假 COM：按给定的一行实测值吐回
# ---------------------------------------------------------------------------


class _IxyzWpr:
    def __init__(self, vals, config):
        (self.X, self.Y, self.Z, self.W, self.P, self.R) = vals
        self.Config = config



class _Joints:
    def __init__(self, vals):
        self._v = vals

    def Item(self, i):
        return self._v[i - 1]


class _Group:
    def __init__(self, row):
        self._row = row

    def Refresh(self):
        pass

    def Formats(self, fid):
        if fid == 9:
            return _Joints(self._row["j_deg"])
        if fid == 2:
            return _IxyzWpr(self._row["xyzwpr_f2"], self._row["xyzwpr_f2_config"])
        if fid == 6:
            return _IxyzWpr(self._row["xyzwpr_f6"], self._row["xyzwpr_f6_config"])
        raise KeyError(fid)

    def __getattr__(self, name):
        raise AttributeError(name)   # 帧上下文一律读不到 ⇒ frame_ctx=None（与原行为一致）


class _CurPosition:
    def __init__(self, g):
        self._g = g

    def Group(self, grp, fmt=0):
        return self._g


class _FakeRobot:
    """最小假机器人：KCL 记账 + 回读吐预设行。"""

    def __init__(self, row):
        self.kcl_calls: list[str] = []
        self._row = row

    def KCL(self, cmd, timeout=None):
        self.kcl_calls.append(cmd)
        return ""

    @property
    def CurPosition(self):
        return _CurPosition(_Group(self._row))

    @property
    def Programs(self):
        calls = []

        class _Ole:
            def GetIDsOfNames(self, name):
                return name

            def Invoke(self, fdesc, a, b, *args):
                calls.append(("Run", fdesc, args))
                return None

        class _Prog:
            _oleobj_ = _Ole()

        class _Progs:
            def Item(self, name):
                calls.append(("Item", name))
                return _Prog()

        return _Progs()


# ---------------------------------------------------------------------------
# 载入新旧两个实现
# ---------------------------------------------------------------------------


def load_module(path: Path, name: str):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


def _motion_lease_state() -> tuple[str, str]:
    """只读查租约状态（不 take/release，不写真实租约文件）。"""
    try:
        import rg_lease as lease
        doc, err = lease.read_lease()
        if err:
            return "bad", err
        return lease.lease_state(doc)
    except Exception as e:  # noqa: BLE001
        return "bad", f"{type(e).__name__}: {e}"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--limit", type=int, default=0, help="只比前 N 点")
    ap.add_argument("--before-ref", default=DEFAULT_BEFORE_REF,
                    help="抽层前的 git 版本；本提交之后跑要改成它的父提交")
    args = ap.parse_args()

    data = DATA if DATA.exists() else ALT_DATA
    if not data.exists():
        print(f"SKIP: 找不到 280L 实测集 {DATA}（缺语料，不做假通过/假红）")
        return 0
    # 从 git 取抽层前的实现（可复现；不依赖 /tmp 快照）
    # ⚠ `encoding="utf-8", errors="replace"` 不能省：Windows 下 subprocess 默认按
    # GBK 解码管道，源码里的中文注释会直接 UnicodeDecodeError（本轮实测踩到）。
    try:
        before_src = subprocess.run(
            ["git", "show", f"{args.before_ref}:scripts/kin_calib_sample.py"],
            cwd=str(REPO), capture_output=True, check=True,
        ).stdout.decode("utf-8", "replace")
    except subprocess.CalledProcessError as e:
        print(f"\033[31mFAIL\033[0m：取不到基线 {args.before_ref}:scripts/kin_calib_sample.py")
        print(f"  {e.stderr.strip()[:300]}")
        return 2
    tmpdir = Path(tempfile.mkdtemp(prefix="rgx_parity_"))
    before_path = tmpdir / "kin_calib_sample_before.py"
    before_path.write_text(before_src, encoding="utf-8")

    rows = [json.loads(x) for x in data.read_text(encoding="utf-8").splitlines() if x.strip()]
    rows = [r for r in rows if r.get("j_deg") and r.get("xyzwpr_f2")]
    if args.limit:
        rows = rows[: args.limit]
    print(f"对拍集：{data}")
    print(f"可用（有 j_deg + xyzwpr_f2 的）行数：{len(rows)}\n")

    lease_off = (os.environ.get("RGX_LEASE") or "").strip().lower() in ("off", "0", "no")
    if lease_off:
        allow_motion, lease_note = True, "RGX_LEASE=off（离线假机器人；不读写真实租约）"
    else:
        state, why = _motion_lease_state()
        allow_motion = False
        lease_note = f"未持有运动租约（state={state}: {why}）；不自动申请/释放真实租约"
    print(f"运动租约：{lease_note}")
    if not allow_motion:
        print("  SKIP: 运动段（fire_run KCL 序列）——只跑只读对拍；"
              "需显式 RGX_LEASE=off 才验证离线 KCL 序列")

    old = load_module(before_path, "kcs_before")
    new = load_module(HERE / "kin_calib_sample.py", "kcs_after")
    import calib_channel as ch

    print("== 1 readback：76 点逐字段完全相等（Python == 语义，不是容差）")
    diff_count = 0
    for r in rows:
        fake = _FakeRobot(r)
        a = old.readback(fake)
        b = ch.ComChannel(conn_factory=lambda f=fake: f).readback()
        if a != b:
            diff_count += 1
            if diff_count <= 3:
                keys = set(a) | set(b)
                bad = [k for k in keys if a.get(k) != b.get(k)]
                print(f"    {r.get('id')}: 差异字段 {bad}")
    check(f"readback 全部 {len(rows)} 点无差异", diff_count == 0, f"{diff_count} 点有差异")
    if diff_count == 0:
        print(f"  \033[32m✓\033[0m {len(rows)}/{len(rows)} 点 readback 逐位相同")

    print("\n== 2 字段集合与口径（不只看相等，还看有没有多/少字段）")
    r0 = rows[0]
    a0 = old.readback(_FakeRobot(r0))
    b0 = ch.ComChannel(conn_factory=lambda: _FakeRobot(r0)).readback()
    check("键集合相同", set(a0) == set(b0), f"{sorted(set(a0) ^ set(b0))}")
    check("f2_config 带三段 turn", str(b0.get("xyzwpr_f2_config", "")).count(",") == 3,
          str(b0.get("xyzwpr_f2_config")))
    check("frame_ctx 读不到就是 None（不造假）", b0.get("frame_ctx") is None,
          str(b0.get("frame_ctx")))

    if not allow_motion:
        print("\n== 3 fire_run：SKIP（无运动租约；只读对拍已覆盖 readback/字段/注册名）")
    else:
        print("\n== 3 fire_run：KCL 序列逐条相同（六个坑里最容易弄错的地方）")
        # ⚠ 旧 `fire_run` 内部**自己调 `rgx_com.connect()`**，不吃外部传入的对象
        #    ⇒ 要给旧实现注入假机器人，只能临时替掉它模块里的 `rgx_com`。
        #    这是**测试装置的适配**，不是实现差异 —— 新实现的 ComChannel 天生可注入。
        class _FakeRgxCom:
            def __init__(self, robot):
                self._robot = robot

            def connect(self, *a, **k):
                return self._robot

            def init(self):
                pass

            def fini(self):
                pass

            def __getattr__(self, name):
                raise AttributeError(f"测试假 rgx_com 未实现 {name}（别静默）")

        seq_mismatch = 0
        intentional: list[tuple] = []
        cases = [
            ("KCA", None, "KCA"),
            ("sem_arm_down_0000", "KC01", "sem_arm_down_0000"),
            ("A", "A", "A"),
            ("x", "prev_x", "REGNAME"),
        ]
        real_rgx_com = old.rgx_com
        for prog, prev, run_name in cases:
            f_old = _FakeRobot(r0)
            old.rgx_com = _FakeRgxCom(f_old)      # 注入
            try:
                old.fire_run(prog, [], prev, run_name)
            finally:
                old.rgx_com = real_rgx_com
            old_calls = list(f_old.kcl_calls)
            f_new = _FakeRobot(r0)
            ch.ComChannel(conn_factory=lambda f=f_new: f).run(prog, prev, run_name)
            new_calls = list(f_new.kcl_calls)
            # ⚠ **一处已归档的有意差异**（2026-12-01 实录，hp 线修的）：新实现会额外发一条
            # `ABORT <prev 的注册名>`。原因：文件名 ABORT 恒 "Task is not found" 静默无效
            # ⇒ 上一站 PAUSED@MOVE 挂尸杀不掉 ⇒ 下一站 MOVE 恒 "PROG-040 Already locked"（整批连坐）。
            # 旧实现 `kin_calib_sample.fire_run` 还没补这条（那是编排层文件，另算）。
            # ⇒ 判据不许放宽成"差不多就行"：**只允许这一条特定行**被剔除，其余必须逐字相同。
            allowed = None
            if prev and prev != prog:
                allowed = f"ABORT {ch._tp_registered_name(prev)}"
            trimmed = list(new_calls)
            dropped = 0
            if allowed and allowed in trimmed and allowed not in old_calls:
                trimmed.remove(allowed)
                dropped = 1
                intentional.append((prog, prev, allowed))
            if old_calls != trimmed:
                seq_mismatch += 1
                print(f"    {prog}/{prev}/{run_name}:")
                print(f"      旧 {old_calls}")
                print(f"      新 {new_calls}")
                if dropped:
                    print(f"      （已剔除允许的 1 条：{allowed}；仍不同 ⇒ 是真差异）")
        check(f"fire_run 的 {len(cases)} 组用例 KCL 序列全同", seq_mismatch == 0,
              f"{seq_mismatch} 组不同")
        if seq_mismatch == 0:
            print(f"  \033[32m✓\033[0m {len(cases)}/{len(cases)} 组 KCL 序列逐条相同"
                  + (f"（其中 {len(intentional)} 组含 1 条**已归档**的差异：prev 注册名 ABORT）"
                     if intentional else ""))

    print("\n== 4 tp 注册名规则与旧实现一致（抽层不许改这条）")
    name_ok = True
    for nm in ("sem_arm_down_0000", "KC01", "a_b_c_d_e_f_g_h", "x"):
        if old.tp_name(nm) != ch._tp_registered_name(nm):
            name_ok = False
            print(f"    {nm}: 旧 {old.tp_name(nm)!r} vs 新 {ch._tp_registered_name(nm)!r}")
    check("注册名规则逐条相同", name_ok)

    print()
    if FAILED:
        print(f"\033[31mFAIL\033[0m：{len(FAILED)}/{CHECKS} 条未过 → {FAILED}")
        return 1
    motion_txt = "fire_run KCL 序列逐条相同" if allow_motion else "fire_run KCL 序列 SKIP（无运动租约）"
    print(f"\033[32mPASS\033[0m：{len(rows)} 点实测输入下，新旧两层 readback 逐位相同、"
          f"{motion_txt}（共 {CHECKS} 条判据全过）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
