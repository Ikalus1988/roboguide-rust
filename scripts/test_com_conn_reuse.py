#!/usr/bin/env python3
"""COM 连接复用的**离线**回归测试（不接控制器）。

背景：采集脚本旧写法每次回读都新建一条 COM 连接 ⇒ 一站能攒几十条 ⇒
跑 1000 点会漏几百个 `frrobot.exe`（handoff §十八 待办 #2）。
现在改成「一条连接跑完整批 + 失败才重建 + 显式释放」。

本测试用假连接工厂验证三件事：
  1. 连着回读 N 次 ⇒ **只建 1 条**连接；
  2. 连接读失败 ⇒ **只重建 1 次**（不是每次都新建）；
  3. 收尾 `close()` ⇒ 连接被释放（工厂能看见）。

跑法（不需要 pywin32 / 不需要控制器）：
    python3 scripts/test_com_conn_reuse.py
"""

import sys
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

sys.path.insert(0, str(Path(__file__).resolve().parent))

import kin_calib_sample as kcs  # noqa: E402

# 把真实的 COM 回读换成假实现（测试只关心**连接复用**逻辑，不碰控制器）。
kcs.readback = lambda conn: conn.read()


class FakeConn:
    """假 COM 连接：记录是否被释放，可设定「读多少次后开始失败」。"""

    def __init__(self, fail_after: int | None = None):
        self.calls = 0
        self.released = False
        self.fail_after = fail_after

    @property
    def _oleobj_(self):  # 供 release_conn 用（pywin32 里它是属性，不是方法）
        return self

    def Release(self):  # noqa: N802（COM 风格命名）
        self.released = True

    def read(self):
        self.calls += 1
        if self.fail_after is not None and self.calls > self.fail_after:
            raise RuntimeError("fake: 连接已失效")
        return {"j_deg": [0.0] * 6}


def main() -> int:
    failures: list[str] = []

    # --- 1) 连着回读 ⇒ 只建一条连接 -------------------------------------
    made: list[FakeConn] = []

    def factory_ok():
        c = FakeConn()
        made.append(c)
        return c

    conn = kcs.ControllerConn(factory=factory_ok)
    for _ in range(50):
        rb = kcs.readback_safe(conn)
        if not rb or "j_deg" not in rb:
            failures.append("readback_safe 没拿到 j_deg")
            break
    if len(made) != 1:
        failures.append(f"50 次回读建了 {len(made)} 条连接（应为 1）")
    if conn.created != 1:
        failures.append(f"复用器计数 created={conn.created}（应为 1）")

    # --- 2) 连接读失败 ⇒ 只重建一次 -------------------------------------
    made2: list[FakeConn] = []

    def factory_flaky():
        c = FakeConn(fail_after=1)  # 第一条连接读一次就死
        made2.append(c)
        return c

    conn2 = kcs.ControllerConn(factory=factory_flaky)
    r1 = kcs.readback_safe(conn2)     # 第一次读成功
    r2 = kcs.readback_safe(conn2)     # 第二条连接（或重建后）也成功
    if not r1 or not r2:
        failures.append("重建后回读没成功")
    if len(made2) != 2:
        failures.append(f"失效重建后共建了 {len(made2)} 条连接（应为 2：原 1 + 重建 1）")

    # --- 3) close() ⇒ 释放 ----------------------------------------------
    conn3 = kcs.ControllerConn(factory=factory_ok)
    c3 = conn3.get()
    conn3.close()
    if not getattr(c3, "released", False):
        failures.append("close() 没有释放连接")
    if conn3.created != 1:
        failures.append(f"close 前计数 created={conn3.created}（应为 1）")

    if failures:
        for f in failures:
            print(f"FAIL: {f}")
        return 1
    print("PASS: 连接复用 / 失效重建 / 显式释放 三条都成立")
    return 0


if __name__ == "__main__":
    sys.exit(main())
