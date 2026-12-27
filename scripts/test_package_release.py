#!/usr/bin/env python3
"""`package-release.sh` 的打包 fail-closed 回归判据。

覆盖（均在临时迷你仓里跑真实脚本，不写本仓）：
- 默认离线打包成功，tar 成员齐全；
- `--with-compiler <目录>` 正确取目录内 ktrans.exe 入包（sha/BUNDLED.txt 一致）；
- 缺失组件 / 缺文件导致 cp 失败 / 非 executable 产物 ⇒ 非零退出；
- `--with-gui` 冒烟走 `--version`（不无参开窗），版本不符或失败 ⇒ 非零退出。

跑法::

    python3 scripts/test_package_release.py
    PACKAGE_RELEASE_SH=/path/to/old/package-release.sh python3 scripts/test_package_release.py
"""
from __future__ import annotations

import hashlib
import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

REPO = Path(__file__).resolve().parent.parent
SCRIPT = Path(os.environ.get("PACKAGE_RELEASE_SH", REPO / "scripts" / "package-release.sh"))
VER = "0.2.1"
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


def check(name: str, cond: bool, detail: str = "") -> None:
    global CHECKS
    CHECKS += 1
    if cond:
        print(f"  [OK] {name}")
    else:
        FAILED.append(name)
        print(f"  [FAIL] {name}" + (f"  —— {detail}" if detail else ""))


def write_exec(path: Path, body: str) -> None:
    path.write_text(body, encoding="utf-8", newline="\n")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


FAKE_CARGO = """#!/usr/bin/env bash
pkg="rgx-cli"
while [ $# -gt 0 ]; do
    if [ "$1" = "-p" ]; then pkg="${2:-}"; shift 2 || true; else shift; fi
done
case "$pkg" in
    rgx-cli) exe="${FAKE_RGX_BIN:?}" ;;
    rgx-viz) exe="${FAKE_GUI_BIN:?}" ;;
    *) exit 1 ;;
esac
printf '{"reason":"compiler-artifact","executable":"%s"}\\n' "$exe"
"""

FAKE_RGX = f"""#!/usr/bin/env bash
case "$1" in
    --version) echo "rgx {VER} (roboguide-rust, phase P0)"; exit 0 ;;
    emit)
        if [ "$2" = "ls" ]; then echo "usage: rgx emit ls" >&2; exit 2; fi ;;
    validate-chunk) echo "usage: rgx validate-chunk" >&2; exit 2 ;;
    check) echo "usage: rgx check <program>" >&2; exit 2 ;;
    mcp)
        cat >/dev/null
        printf '{{"jsonrpc":"2.0","id":2,"result":{{"tools":[{{"name":"emit_ls"}},{{"name":"check_program"}},{{"name":"validate_chunk"}}]}}}}\\n'
        exit 0 ;;
esac
echo "usage: rgx" >&2
exit 2
"""

FAKE_GUI = f"""#!/usr/bin/env bash
printf '%s\\n' "$*" >> "${{FAKE_GUI_LOG:?}}"
if [ "$1" = "--version" ]; then
    echo "rgx-gui {VER}"
    exit 0
fi
echo "NOARGS: refusing to open a window" >&2
exit 3
"""


def build_repo() -> tuple[Path, dict[str, str]]:
    root = Path(tempfile.mkdtemp(prefix="rgx_pkg_sh_"))
    (root / "scripts").mkdir()
    shutil.copy2(SCRIPT, root / "scripts" / "package-release.sh")
    (root / "Cargo.toml").write_text(
        f'[workspace]\n[workspace.package]\nversion = "{VER}"\n',
        encoding="utf-8",
    )
    (root / "README.md").write_text("# fake readme\n", encoding="utf-8")
    (root / "LICENSE-APACHE").write_text("apache\n", encoding="utf-8")
    (root / "LICENSE-MIT").write_text("mit\n", encoding="utf-8")

    fakebin = root / "fakebin"
    fakebin.mkdir()
    write_exec(fakebin / "cargo", FAKE_CARGO)
    rgx = root / "rgx-real"
    gui = root / "rgx-gui-real"
    write_exec(rgx, FAKE_RGX)
    write_exec(gui, FAKE_GUI)
    gui_log = root / "gui-args.log"
    env = os.environ.copy()
    env["PATH"] = f"{fakebin}{os.pathsep}{env.get('PATH', '')}"
    env["FAKE_RGX_BIN"] = str(rgx)
    env["FAKE_GUI_BIN"] = str(gui)
    env["FAKE_GUI_LOG"] = str(gui_log)
    env.pop("CARGO_TARGET_DIR", None)
    env.pop("RGX_RELEASE_BIN", None)
    return root, env


def run(root: Path, env: dict[str, str], *args: str) -> tuple[int, str, str]:
    r = subprocess.run(
        [BASH, "scripts/package-release.sh", "--skip-gate", *args],
        cwd=str(root),
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return r.returncode, r.stdout, r.stderr


def dist_tar(root: Path) -> Path:
    tars = list((root / "dist").glob("rgx-v*.tar.gz"))
    return tars[0] if tars else root / "dist" / "missing.tar.gz"


def tar_members(path: Path) -> dict[str, bytes]:
    with tarfile.open(path, "r:gz") as tf:
        return {
            m.name.lstrip("./"): tf.extractfile(m).read()
            for m in tf.getmembers()
            if m.isfile()
        }


def main() -> int:
    print("== 0 前提：package-release.sh 语法 OK")
    r = subprocess.run([BASH, "-n", str(SCRIPT)], capture_output=True, text=True, encoding="utf-8", errors="replace")
    check("bash -n package-release.sh 通过", r.returncode == 0, r.stderr[:200])
    if r.returncode != 0:
        return 1

    print("== 1 默认离线打包成功")
    root, env = build_repo()
    try:
        rc, out, err = run(root, env)
        check("默认打包退出码 0", rc == 0, f"rc={rc}\nSTDERR:\n{err}\nSTDOUT:\n{out[-800:]}")
        tar = dist_tar(root)
        check("生成 tar.gz", tar.is_file())
        if tar.is_file():
            members = tar_members(tar)
            for name in ("rgx", "README.md", "LICENSE-APACHE", "LICENSE-MIT"):
                check(f"tar 含 {name}", name in members)
            check("默认不含 tools/ktrans.exe", "tools/ktrans.exe" not in members)
        sums = root / "dist" / "SHA256SUMS"
        check("SHA256SUMS 存在", sums.is_file())
        v = subprocess.run(
            [BASH, "-c", "sha256sum -c SHA256SUMS"],
            cwd=str(root / "dist"),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        check("sha256sum -c 通过", v.returncode == 0, v.stdout + v.stderr)
    finally:
        shutil.rmtree(root, ignore_errors=True)

    print("== 2 --with-compiler <目录> 正确带上 ktrans.exe（原 fail-open 点）")
    root, env = build_repo()
    try:
        comp_dir = root / "winolpc"
        comp_dir.mkdir()
        payload = b"fake-ktrans-payload-19B"
        (comp_dir / "ktrans.exe").write_bytes(payload)
        expected_sha = hashlib.sha256(payload).hexdigest()
        rc, out, err = run(root, env, "--with-compiler", comp_dir.as_posix())
        check("目录输入打包退出码 0", rc == 0, f"rc={rc}\nSTDERR:\n{err}\nSTDOUT:\n{out[-800:]}")
        check("stderr 无 omitting directory", "omitting directory" not in err, err)
        tar = dist_tar(root)
        if tar.is_file():
            members = tar_members(tar)
            check("tar 含 tools/ktrans.exe", "tools/ktrans.exe" in members)
            check(
                "tools/ktrans.exe 字节一致",
                members.get("tools/ktrans.exe") == payload,
                f"got={members.get('tools/ktrans.exe')!r}",
            )
            bundled = members.get("BUNDLED.txt", b"").decode("utf-8", "replace")
            check("BUNDLED.txt 记录 sha256", expected_sha in bundled, bundled)
            check(
                "BUNDLED.txt 记录来源实际文件路径",
                (comp_dir / "ktrans.exe").as_posix() in bundled,
                bundled,
            )
    finally:
        shutil.rmtree(root, ignore_errors=True)

    print("== 3 --with-compiler <文件> 仍正常")
    root, env = build_repo()
    try:
        comp = root / "ktrans.exe"
        comp.write_bytes(b"standalone-ktrans")
        rc, out, err = run(root, env, "--with-compiler", comp.as_posix())
        check("文件输入打包退出码 0", rc == 0, f"rc={rc}\n{err}")
        if dist_tar(root).is_file():
            check("tar 含 tools/ktrans.exe", "tools/ktrans.exe" in tar_members(dist_tar(root)))
    finally:
        shutil.rmtree(root, ignore_errors=True)

    print("== 4 缺失/非可执行 ⇒ 非零失败")
    root, env = build_repo()
    try:
        rc, out, err = run(root, env, "--with-compiler", (root / "no-such-ktrans.exe").as_posix())
        check("组件路径不存在 ⇒ 非零失败", rc != 0, f"rc={rc}\n{out}\n{err}")
        empty = root / "empty-compiler-dir"
        empty.mkdir()
        rc, out, err = run(root, env, "--with-compiler", empty.as_posix())
        check("组件目录内无 ktrans(.exe) ⇒ 非零失败", rc != 0, f"rc={rc}\n{out}\n{err}")
    finally:
        shutil.rmtree(root, ignore_errors=True)

    if os.name == "nt":
        print("  [SKIP] release 二进制非可执行 ⇒ 非零失败（Windows 不保留 POSIX x 位；WSL/Linux 覆盖）")
    else:
        root, env = build_repo()
        try:
            os.chmod(env["FAKE_RGX_BIN"], 0o644)
            rc, out, err = run(root, env)
            check("release 二进制非可执行 ⇒ 非零失败", rc != 0, f"rc={rc}\n{out}\n{err}")
        finally:
            shutil.rmtree(root, ignore_errors=True)

    root, env = build_repo()
    try:
        (root / "LICENSE-MIT").unlink()
        rc, out, err = run(root, env)
        check("关键文件 cp 失败（缺 LICENSE-MIT）⇒ 非零失败", rc != 0, f"rc={rc}\n{out}\n{err}")
        check("错误信息点出 copy failed", "copy failed" in err, err)
    finally:
        shutil.rmtree(root, ignore_errors=True)

    print("== 5 --with-gui 冒烟必须走 --version（不无参开窗）")
    root, env = build_repo()
    try:
        rc, out, err = run(root, env, "--with-gui")
        check("--with-gui 退出码 0", rc == 0, f"rc={rc}\nSTDERR:\n{err}\nSTDOUT:\n{out[-800:]}")
        log = Path(env["FAKE_GUI_LOG"]).read_text(encoding="utf-8").splitlines()
        check("rgx-gui 仅以 --version 被调用", log == ["--version"], f"args={log!r}")
        if dist_tar(root).is_file():
            check("tar 含 rgx-gui", "rgx-gui" in tar_members(dist_tar(root)))
    finally:
        shutil.rmtree(root, ignore_errors=True)

    root, env = build_repo()
    try:
        bad_gui = root / "rgx-gui-bad"
        write_exec(bad_gui, "#!/usr/bin/env bash\necho 'rgx-gui 9.9.9'\nexit 0\n")
        env["FAKE_GUI_BIN"] = str(bad_gui)
        rc, out, err = run(root, env, "--with-gui")
        check("rgx-gui --version 版本不符 ⇒ 非零失败", rc != 0, f"rc={rc}\n{out}\n{err}")
    finally:
        shutil.rmtree(root, ignore_errors=True)

    root, env = build_repo()
    try:
        bad_gui = root / "rgx-gui-fail"
        write_exec(bad_gui, "#!/usr/bin/env bash\necho 'rgx-gui boom' >&2\nexit 1\n")
        env["FAKE_GUI_BIN"] = str(bad_gui)
        rc, out, err = run(root, env, "--with-gui")
        check("rgx-gui --version 非零退出 ⇒ 非零失败", rc != 0, f"rc={rc}\n{out}\n{err}")
    finally:
        shutil.rmtree(root, ignore_errors=True)

    print(f"\n== 汇总：{CHECKS - len(FAILED)}/{CHECKS} PASS")
    if FAILED:
        print("FAILED:")
        for f in FAILED:
            print("  - " + f)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
