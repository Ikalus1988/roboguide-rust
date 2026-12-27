#!/usr/bin/env python3
r"""preflight 的「假绿」回归测试（2026-12-01 横扫产物）。

## 为什么单独一个脚本

2026-12-01 的横扫在这一个脚本里抓到 **4 处假绿**，全是同一类：

> **用一个可能退化的量当判断依据，且没为「退化」留分支**。

它们不该靠"下次注意"防住，必须能跑出 PASS/FAIL：

| # | 假绿 | 退化条件 | 原来会说什么 |
|---|---|---|---|
| 1 | `HOME_DIR="$REPO/.."` | 在 worktree 里 `..` 是 `.cindy-worktrees/` | 「缺今日笔记 / 缺 lessons」（假**失败**，同类） |
| 2 | `base=merge-base HEAD origin/main` | push 之后它 == HEAD | 「本轮没改 crates/」（漏掉该跑的门） |
| 3 | `base_hint` 写死 `eccb79e` | 该 ref 不存在（换仓/浅克隆） | 「改 crates/ 的提交都带了 Refs」 |
| 4 | `grep -rc ...` + `wc -l` 数**文件** | 同一文件里再增一处 Dispatch | 「COM 入口 = 1（基线 1）」 |
| 5 | `selrate_local330l*.sh` 以 `echo "EXIT=$?"` 结尾 | 任何情况 | **退出码恒 0**（判据脚本什么都没跑也报成功） |
| 6 | `git status --porcelain 2>/dev/null` + `wc -l` | **git 整体不可用**（WSL × worktree：`.git` 里是 Windows 绝对路径） | 「✓ 工作区干净」+ ③④⑧⑨ 一起空转 |

外加一条**环境级**问题：脚本被写成 CRLF 时，git-bash 能跑、**WSL/bash-on-Unix 不能**，
而 CI 从仓库取的是 LF ⇒ **CI 看不见**，只有本地 WSL 用户会撞。
⇒ 本脚本也把它做成判据。

## ⚠ 判据自己也会假绿（本文件写它时踩过）

第 5 条的**第一版判据是假的**：它给一个不存在的 `RGX_BIN`，期望「非零退出」。
但修好后的脚本会先命中「找不到二进制 ⇒ exit 2」那条守卫，**根本走不到尾部**
⇒ bug 版也能通过。**反向验证（把尾部改回 `echo`）时才暴露：测试仍然绿。**
⇒ 改成造一个 `exit 7` 的**可执行假 rgx**，要求脚本原样传出 **7**。
这样「吞掉（0）」「包装成 1」「正确（7）」三种行为可区分。

## 用法

    python scripts/test_preflight_false_green.py

需要 `bash`（Windows 上用 git-bash 的 bash 或 WSL 的 bash 均可）。
⚠ 本脚本会**临时改动** `scripts/`（加一个临时 .py）与 git dir 里的检查点文件，
全部在 `finally` 里还原；不改任何被跟踪文件的内容。
"""

from __future__ import annotations

import sys as _sys
if hasattr(_sys.stdout, "reconfigure"):
    _sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    _sys.stderr.reconfigure(encoding="utf-8", errors="replace")

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

REPO = Path(__file__).resolve().parent.parent
SCRIPTS = REPO / "scripts"

FAILED: list[str] = []
CHECKS = 0


def find_bash() -> str:
    """Windows 上优先 Git Bash：系统 PATH 里的 bash 可能是 WSL 启动器，解析不了 C:\\ 路径。"""
    if os.name == "nt":
        for cand in (
            os.environ.get("RGX_BASH"),
            r"C:\Program Files\Git\bin\bash.exe",
            r"C:\Program Files\Git\usr\bin\bash.exe",
            r"C:\Program Files (x86)\Git\bin\bash.exe",
        ):
            if cand and Path(cand).is_file():
                return cand
    return shutil.which("bash") or "bash"


BASH = find_bash()


def check(name: str, cond: bool, detail: str = ""):
    global CHECKS
    CHECKS += 1
    if cond:
        print(f"  \033[32m✓\033[0m {name}")
    else:
        FAILED.append(name)
        print(f"  \033[31m✗\033[0m {name}" + (f"  —— {detail}" if detail else ""))


def git(*args: str, check_ok: bool = True) -> str:
    r = subprocess.run(["git", *args], cwd=str(REPO), capture_output=True)
    out = r.stdout.decode("utf-8", "replace")
    if check_ok and r.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {r.stderr.decode('utf-8','replace')[:300]}")
    return out


def run_preflight(extra_env: dict | None = None) -> str:
    env = dict(os.environ)
    env.pop("BASE", None)
    env.pop("BASE_HINT", None)
    if extra_env:
        env.update(extra_env)
    r = subprocess.run(
        [BASH, "scripts/preflight.sh", "--closing"],
        cwd=str(REPO), capture_output=True, env=env,
    )
    return r.stdout.decode("utf-8", "replace") + r.stderr.decode("utf-8", "replace")


def git_dir() -> Path:
    return Path(git("rev-parse", "--git-dir").strip())


def main() -> int:
    print("== 0 前提：bash 能跑这个脚本（CRLF 会让 bash 直接语法错）")
    r = subprocess.run([BASH, "-n", "scripts/preflight.sh"], cwd=str(REPO), capture_output=True)
    check(
        "bash -n scripts/preflight.sh 通过",
        r.returncode == 0,
        r.stderr.decode("utf-8", "replace")[:200],
    )
    if r.returncode != 0:
        print("\n  → 若是 `syntax error near 'do\\r'`／`$'\\r'`，说明文件被写成了 CRLF。")
        print("    这与 .gitattributes（`* text=auto eol=lf`）冲突，且**CI 看不出来**")
        print("    （CI 从仓库取的是 LF）⇒ 只有本地 WSL 用户会撞。")

    print("\n== 1 行尾：可执行脚本与 CI 配置必须无 CRLF")
    # 为何也查 .github：YAML 不由 bash 执行，但 CI 从仓库读的是 LF；
    # 工作区 CRLF 会造成 `.gitattributes` 注释里说的那种「假变更噪音」。
    targets = (
        sorted(SCRIPTS.glob("*.sh"))
        + sorted(SCRIPTS.glob("*.py"))
        + sorted((REPO / ".github" / "workflows").glob("*.yml"))
    )
    crlf = []
    for p in targets:
        if b"\r\n" in p.read_bytes():
            crlf.append(str(p.relative_to(REPO)).replace("\\", "/"))
    check(
        "scripts/*.sh、scripts/*.py、.github/workflows/*.yml 无 CRLF",
        not crlf,
        f"含 CRLF: {crlf}（Python 写文件要 newline='' 或 newline='\\n'）",
    )

    state = git_dir() / "rgx-preflight-base"
    had_state = state.exists()
    saved_state = state.read_bytes() if had_state else None
    # 文件名 test_ 前缀：不计入 preflight ⑥ py_prod；带 PID 防并发会话互删
    tmp_py = SCRIPTS / f"test__tmp_dup_dispatch_probe_{os.getpid()}.py"
    try:
        print("\n== 2 ⑥ 必须数「调用点」，不是数「文件」")
        # 先确认基线是 1 处
        out0 = run_preflight()
        check(
            "基线：COM 调用点 = 1 处",
            "COM 调用点 = 1 处" in out0,
            next((l for l in out0.splitlines() if "COM" in l), ""),
        )
        # 在**同一个文件**（新文件也算同一处新增）里加第二处 Dispatch
        # ⇒ 若实现按「文件数」数，会仍然报 1（假绿）
        # ⚠ 不要在本文件里写死那个字面量：⑥ 是按 `grep -o` 数**出现次数**，
        # 本测试文件自己也带一份的话，基线就从 1 变 2、判据立刻失效（本轮实测踩到）。
        lit = "Dispatch(" + '"FRRobot' + '.FRCRobot")'
        try:
            tmp_py.write_text(lit + "\n", encoding="utf-8")
            out1 = run_preflight()
        finally:
            tmp_py.unlink(missing_ok=True)
        check(
            "同仓再加一处 Dispatch ⇒ 必须报 >1（按文件数会漏）",
            "COM 调用点 = 2 处" in out1,
            next((l for l in out1.splitlines() if "COM 调用点" in l), ""),
        )

        print("\n== 3 ⑨ 基准 ref 不存在时，不许说「都带了 Refs」")
        # 制造「本轮改了 crates」：**临时新建一个 crates 下的文件**（未提交即算改动）。
        # ⚠ 不要用「拿较早的提交当 BASE」—— CI 的 actions/checkout 默认
        #   `fetch-depth: 1`（浅克隆），`git rev-list --max-parents=0 HEAD` 会直接
        #   返回 HEAD ⇒ 没有任何 crates 改动 ⇒ ⑨ 根本不进被检分支，判据失效。
        #   （在干净浅克隆里实测踩到：本地深历史把这个缺陷掩盖了。）
        probe_crate = REPO / "crates" / "rgx-cli" / "src" / "_tmp_refs_probe.rs"
        probe_crate.write_text("// 仅用于 preflight Refs 判据的临时文件\n", encoding="utf-8")
        rel_probe = "crates/rgx-cli/src/_tmp_refs_probe.rs"
        try:
            # ⚠ 必须 `add -N`（intent-to-add）：`git diff --name-only HEAD` **不含未跟踪文件**，
            #   光新建文件不会进 `changed`，⑨ 就仍不进被检分支（本轮实测踩到）。
            git("add", "-N", rel_probe)
            out2 = run_preflight({"BASE": "HEAD", "BASE_HINT": "deadbeefdeadbeef"})
        finally:
            git("reset", "-q", "--", rel_probe, check_ok=False)
            # `git reset` 在 intent-to-add 上可能留下空 index 项 ⇒ 用 --force-remove 清干净，
            # 否则后续 `git ls-files` 会把已删临时路径当源文件（同病横扫 FileNotFoundError）。
            git("update-index", "--force-remove", "--", rel_probe, check_ok=False)
            probe_crate.unlink(missing_ok=True)
        check(
            "BASE_HINT 不存在 ⇒ 报「无法判定」",
            "无法判定" in out2 and "Refs" in out2,
            next((l for l in out2.splitlines() if "Refs" in l), ""),
        )
        # ⚠ 不能直接判 `"都带了 Refs" not in out2` —— 提示文案里就写着
        #   「**不要**据此认为「都带了 Refs」」，子串会误命中（本轮实测踩到）。
        #   判据改成：不许有**带 ✓ 的那一行**说都带了。
        ok_lines = [l for l in out2.splitlines() if "✓" in l]
        check(
            "BASE_HINT 不存在 ⇒ **没有**任何 ✓ 行说「都带了 Refs」",
            not any("都带了 Refs" in l for l in ok_lines),
            "; ".join(l.strip() for l in ok_lines if "都带了 Refs" in l),
        )

        print("\n== 4 ⑧ 基准 == HEAD 且工作区干净时，不许说「本轮没改 crates/」")
        # ⚠ 判据只在「确无未提交改动」时才有意义：有改动时 ⑧ 说
        #   「本轮没改 crates/」可能是**对的**（改动确实不含 crates）。
        #   ⇒ 用内容判脏（不用 git status，它会因 stat 缓存报假 M），脏就诚实跳过。
        dirty = bool(git("diff", "--name-only").strip() or git("diff", "--cached", "--name-only").strip())
        if dirty:
            print("  \033[33m-\033[0m 跳过（工作区有未提交改动 ⇒ 判据无意义；CI checkout 后是干净的，会真跑）")
        else:
            state.write_text(git("rev-parse", "HEAD").strip() + "\n", encoding="utf-8")
            out3 = run_preflight()
            bad_lines = [l for l in out3.splitlines() if "本轮没改 crates/" in l]
            check(
                "检查点 == HEAD 且干净 ⇒ 不说「本轮没改 crates/」",
                not bad_lines,
                "; ".join(l.strip() for l in bad_lines),
            )

        print("\n== 5 ⑤ 记忆约定：仓内 memory/<今天>.md 存在时不许报「缺」")
        import datetime
        today = datetime.date.today().isoformat()
        note_path = REPO / "memory" / f"{today}.md"
        created = False
        if not note_path.exists():
            note_path.parent.mkdir(parents=True, exist_ok=True)
            note_path.write_text("", encoding="utf-8")
            created = True
        try:
            out4 = run_preflight()
            check(
                "仓内有今日笔记 ⇒ 不报「缺今日笔记」",
                "缺今日笔记" not in out4,
                next((l for l in out4.splitlines() if "笔记" in l), ""),
            )
        finally:
            if created:
                note_path.unlink()

        print("\n== 6 判据脚本必须把底层退出码**原样传出**（原先是恒 0 的假绿）")
        # 2026-12-01 横扫抓到：`selrate_local330l*.sh` 三个「判据脚本」都以
        # `echo "EXIT=$?"` 结尾 ⇒ **退出码恒为 0**；而它们写死的构建路径早已不存在
        # ⇒ 什么都没跑却报成功。判据脚本假绿比没有更糟（让「已过门」变成空话）。
        #
        # ⚠ 判据必须是「**可执行但故意失败**的 rgx」：用不存在的路径只能测到
        #   「找不到二进制」那条守卫（exit 2），**测不到尾部有没有传码** ——
        #   第一版就是这么写的，反向验证时没红，等于白测（已改）。
        #   ⇒ 造一个 `exit 7` 的假 rgx：脚本必须原样返回 **7**（不是 0、也不是 1）。
        fake_dir = Path(tempfile.mkdtemp(prefix="rgx_fakebin_"))
        fake = fake_dir / "rgx"
        fake.write_text("#!/bin/sh\nexit 7\n", encoding="utf-8")
        fake.chmod(0o755)
        env_fake = dict(os.environ)
        env_fake["RGX_BIN"] = str(fake).replace("\\", "/")
        try:
            for name in (
                "selrate_local330l.sh",
                "selrate_local330l_def.sh",
                "selrate_local330l_ik.sh",
            ):
                r = subprocess.run(
                    [BASH, f"scripts/{name}"],
                    cwd=str(REPO), capture_output=True, env=env_fake,
                )
                check(
                    f"{name} 底层失败 ⇒ 原样传出 7",
                    r.returncode == 7,
                    f"returncode={r.returncode}（0=吞掉；1=被包装过；应=7）",
                )
        finally:
            shutil.rmtree(fake_dir, ignore_errors=True)

        print("\n== 7 git 整体不可用时，③ 不许报「✓ 工作区干净」（2026-12-01 实测假绿）")
        # 现场：worktree 的 `.git` 里是 **Windows 绝对路径**（`gitdir: C:/...`），
        # WSL 的 git 把它当相对路径拼成 `<worktree>/C:/...` ⇒ **每条 git 命令都 fatal**。
        # 而 ③ 写的是 `git status --porcelain 2>/dev/null | wc -l`：失败 ⇒ 输出空
        # ⇒ 报「✓ 工作区干净」，③④⑧⑨ 一起空转。本仓的 Rust 门禁**只能在 WSL** 跑
        # ⇒ 这个组合是常态，不是边角场景。
        #
        # 注：用「PATH 上放一个只会失败的 git」制造退化，比真去造一个 Windows
        # worktree 便宜且平台无关；它测的正是「git 不可用」这个分支本身。
        shim = Path(tempfile.mkdtemp(prefix="rgx_fakegit_"))
        # Git Bash 启动时会把自带 /ucrt64/bin 放到 PATH 前面，只靠 PATH 放一个
        # 无扩展名的假 `git` 在 Windows 上可能被真 git.exe 抢先（Windows 实测）。
        # ⇒ 用 BASH_ENV 在脚本启动前定义 git 函数，PATH 垫片同时保留（POSIX 兼容）。
        fake_git = shim / "git"
        fake_git.write_text(
            "#!/bin/sh\necho 'fatal: not a git repository' >&2\nexit 128\n", encoding="utf-8"
        )
        fake_git.chmod(0o755)
        bash_env = shim / "fake_git_env.sh"
        bash_env.write_text(
            "git() { echo 'fatal: not a git repository' >&2; return 128; }\n",
            encoding="utf-8", newline="\n",
        )
        env_nogit = dict(os.environ)
        env_nogit["PATH"] = f"{shim}{os.pathsep}{env_nogit.get('PATH', '')}"
        try:
            out5 = run_preflight({
                "PATH": env_nogit["PATH"],
                "BASH_ENV": bash_env.as_posix(),
            })
        finally:
            shutil.rmtree(shim, ignore_errors=True)
        ok5 = [l for l in out5.splitlines() if "✓" in l]
        check(
            "git 不可用 ⇒ **没有**任何 ✓ 行说「工作区干净」",
            not any("工作区干净" in l for l in ok5),
            "; ".join(l.strip() for l in ok5 if "工作区干净" in l),
        )
        check(
            "git 不可用 ⇒ ③ 明确报「无法判定 工作区…」",
            any("无法判定" in l and "工作区" in l for l in out5.splitlines()),
            next((l for l in out5.splitlines() if "工作区" in l), ""),
        )
        check(
            "git 不可用 ⇒ **没有**任何 ✓ 行说「本轮没改 crates/」",
            not any("本轮没改 crates/" in l for l in ok5),
            "; ".join(l.strip() for l in ok5 if "本轮没改 crates/" in l),
        )
        print("\n== 8 输出文案里的反引号必须转义（否则会被当成命令替换执行）")
        # 2026-12-01 实测：`note "… `BASE=<ref> bash …` …"` 里的反引号在**双引号内**是命令替换
        # ⇒ bash 真的去执行 `BASE=<ref>`，报 `ref: No such file or directory`，
        #   同时把提示文案吃掉一半。这条分支平时走不到（要有检查点才跳过），首走到才发现。
        # 判据：`note/ok/bad/echo` 的双引号字符串里，反引号必须成对转义（\`）。
        naked = []
        for i, line in enumerate((REPO / "scripts" / "preflight.sh").read_text(
                encoding="utf-8").splitlines(), 1):
            stripped = line.lstrip()
            if not stripped.startswith(("note \"", "ok \"", "bad \"", "echo \"")):
                continue
            if "`" in line.replace("\\`", ""):
                naked.append(f"{i}: {stripped[:70]}")
        check(
            "preflight.sh 的提示文案没有未转义反引号",
            not naked,
            "; ".join(naked),
        )

    finally:
        # 还原一切
        if tmp_py.exists():
            tmp_py.unlink()
        if had_state and saved_state is not None:
            state.write_bytes(saved_state)
        elif state.exists():
            state.unlink()

    print()
    if FAILED:
        print(f"\033[31mFAIL\033[0m：{len(FAILED)}/{CHECKS} 条未过 → {FAILED}")
        return 1
    print(f"\033[32mPASS\033[0m：preflight 的 {CHECKS} 条假绿判据全过"
          f"（⑥ 数调用点 / ⑧ 基准退化 / ⑨ ref 不存在 / ⑤ 笔记路径 / 行尾 / git 不可用）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
