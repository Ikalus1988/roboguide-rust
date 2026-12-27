#!/usr/bin/env python3
"""路径 API 的**跨平台**判据（离线，不接控制器）。

## 为什么有这条（2026-12-02 实测踩到的）

`rgx_com.path_for_rgx()` 第一版用 `Path(text).drive` 判盘符。本地 Windows 全过，
**CI（ubuntu）当场红**：POSIX 上 `Path("C:/x").drive` 是**空串** ⇒ 代码静默不翻译，
wsl 前缀下把 `C:\\...` 原样喂进 WSL 里的 rgx（真机上表现就是「读不到 def」）。

这类 API 的共同点：**Windows 上有值、POSIX 上退化或换语义**，而且
「本地全过、CI 才红」⇒ 不能靠人记得在两边跑。

## 判据（不是 grep，是 tokenize）

只看**代码位**（跳过注释与字符串）：出现下列任一就算命中
- `.drive` / `.anchor`（`pathlib.PurePath` 的两个 Windows 语义属性）
- `os.path.splitdrive(...)`

命中时要求**同一行的注释里写 `posix-ok:`**（说明为什么在 POSIX 上也没问题，
例如「已改成纯字符串判断，不进 pathlib」），否则判失败。

为什么用 `tokenize` 而不是正则：正则会把 docstring 里那句
`Path("C:/x").drive` 也算命中 ⇒ 第一次写就会误报，然后就被人改成 `# noqa` 关掉，
这条判据也就废了。

跑法：`python3 scripts/test_path_portability.py`（退出码 0 = 全过）
"""
import sys as _sys
if hasattr(_sys.stdout, "reconfigure"):
    _sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    _sys.stderr.reconfigure(encoding="utf-8", errors="replace")


import io
import sys
import tokenize
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except Exception:  # noqa: BLE001
        pass

#: Windows-语义的路径 API（POSIX 上要么退化、要么换语义）。
WINDOWS_ONLY_ATTRS = ("drive", "anchor")
WINDOWS_ONLY_NAMES = ("splitdrive",)
#: 豁免标记：同一行注释里出现它才算「已论证在 POSIX 上也没问题」。
EXEMPT = "posix-ok:"


def scan_file(path: Path) -> list[tuple[int, str, str]]:
    """返回 `[(行号, 命中形态, 该行原文)]`；只统计**代码位**的命中。"""
    text = path.read_text(encoding="utf-8", errors="replace")
    lines = text.splitlines()
    hits: list[tuple[int, str, str]] = []
    try:
        toks = list(tokenize.generate_tokens(io.StringIO(text).readline))
    except (tokenize.TokenError, IndentationError, SyntaxError) as e:
        # 读不了就不能报「干净」——那正是假绿的形状。
        raise SystemExit(f"✗ {path}: 无法 tokenize（{type(e).__name__}: {e}）⇒ 本条判据无法判定")
    for i, tok in enumerate(toks):
        if tok.type == tokenize.OP and tok.string == "." and i + 1 < len(toks):
            nxt = toks[i + 1]
            if nxt.type == tokenize.NAME and nxt.string in WINDOWS_ONLY_ATTRS:
                ln = tok.start[0]
                hits.append((ln, "." + nxt.string, lines[ln - 1] if ln - 1 < len(lines) else ""))
        elif tok.type == tokenize.NAME and tok.string in WINDOWS_ONLY_NAMES:
            ln = tok.start[0]
            hits.append((ln, tok.string, lines[ln - 1] if ln - 1 < len(lines) else ""))
    return hits


def main() -> int:
    root = Path(__file__).resolve().parent
    files = sorted(root.glob("*.py"))
    bad: list[str] = []
    exempted = 0
    for f in files:
        for ln, form, src in scan_file(f):
            if EXEMPT in src:
                exempted += 1
                continue
            bad.append(f"  {f.name}:{ln}  用了 {form}（POSIX 上语义不同）→ 加 `# {EXEMPT} <理由>` 或改写\n      {src.strip()}")

    if bad:
        print("✗ 跨平台判据失败：Windows-语义的路径 API 未论证 POSIX 行为")
        print("\n".join(bad))
        print(
            "\n约定（docs/agent-sop.md §4）：Windows 上有值、POSIX 上退化/换语义的 API"
            "（`.drive` / `.anchor` / `os.path.splitdrive`）要么不用，要么在同一行写"
            f"`# {EXEMPT} <为什么 POSIX 也没问题>`。"
        )
        return 1

    print(f"PASS：{len(files)} 个脚本里无未论证的 Windows-语义路径 API（已豁免 {exempted} 处）")
    print("      本判据在 CI 的 POSIX runner 上跑；本地 Windows 跑同一份脚本，两边结论必须一致。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
